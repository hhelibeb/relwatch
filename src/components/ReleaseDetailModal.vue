<script setup lang="ts">
import { ref, computed, watch, nextTick, onMounted, onUnmounted } from 'vue'
import MarkdownContent from './common/MarkdownContent.vue'
import ImageLightbox from './common/ImageLightbox.vue'
import FindBar from './common/FindBar.vue'
import { useUiStore } from '../stores/ui'
import { useSettingsStore } from '../stores/settings'
import { useCatalogStore } from '../stores/catalog'
import { useAgentStore } from '../stores/agent'
import { extractErrorMessage } from '../services/feedback'
import { type ReleaseInfo } from '../api/releases'
import { openReleaseUrl, copyTextToClipboard, openReleaseDetailWindow } from '../api/client'
import { useOverlayEscape } from '../composables/useOverlayEscape'
import { registerCloser, unregisterCloser } from '../composables/contextMenuBus'
import { activeAppMenu, anchorPositionFromEvent, popupContextMenu, type AppMenuItem } from '../composables/useAppContextMenu'
import { track } from '../composables/useUsageTracking'
import { useReleaseActions } from '../composables/useReleaseActions'
import { useReleaseTranslate } from '../composables/useReleaseTranslate'
import { useElementFind } from '../composables/useElementFind'
import { t } from '../i18n'
import { formatDate, statusClass, statusLabel, isUnreadStatus } from '../utils'
import { hasOpenModalOverlay, isEditableTarget, isInExternalOverlayOrPane } from '../utils/dom'
import { releaseDisplayTitle, releaseSourceName, releaseTagOrTitle, canTranslateRelease } from '../utils/releaseDisplay'
import { FLAG_ITEMS } from '../utils/releaseFlag'
import { fromMediaUrl } from '../utils/imageProxy'
import type { ReleaseContentMode } from './releaseTypes'
import { getSourceTypeDef } from '../api/source-registry'

const props = withDefaults(defineProps<{
  release: ReleaseInfo
  position: number
  total: number
  hasPrev: boolean
  hasNext: boolean
  searchQuery?: string
  active?: boolean
  standalone?: boolean
}>(), {
  searchQuery: undefined,
  active: true,
  standalone: false,
})

const emit = defineEmits<{
  close: []
  navigate: [delta: number]
  update: []
}>()

const ui = useUiStore()
const settingsStore = useSettingsStore()
const catalogStore = useCatalogStore()
const agentStore = useAgentStore()

const showToast = (msg: string) => ui.showToast(msg)
const aiEnabled = computed(() => settingsStore.aiEnabled)
const agentEnabled = computed(() => !props.standalone && catalogStore.agentEnabled)
const openAgentWorkspace = (seed?: Parameters<typeof agentStore.openWorkspace>[0]) => agentStore.openWorkspace(seed)

// ========== 正文右键菜单 ==========
// 按右键落点区分链接 / 图片 / 文本选区 / 空白全文；划词时可一键附带当前版本上下文发送到 Agent。
function handleClose() {
  track('release.detail_close')
  emit('close')
}

const poppingOut = ref(false)
async function handlePopOut() {
  if (poppingOut.value) return
  poppingOut.value = true
  track('release.detail_popout')
  const repoPrefix = showReleaseRepo.value ? `${sourceLabel.value} ` : ''
  const title = `${repoPrefix}${releaseTagOrTitle(props.release)} - RelWatch`
  try {
    await openReleaseDetailWindow(props.release.id, title)
    emit('close')
  } catch (e: unknown) {
    showToast(t('release.open_window_failed') + extractErrorMessage(e))
  } finally {
    poppingOut.value = false
  }
}

async function copyText(text: string) {
  try {
    await copyTextToClipboard(text)
    showToast(t('release.copied'))
  } catch (e: unknown) {
    showToast(t('release.copy_failed') + extractErrorMessage(e))
  }
}

function handleSendSelectionToAgent(selection: string) {
  const trimmed = selection.trim()
  if (!trimmed || !agentEnabled.value) return
  track('agent.send_selection')
  openAgentWorkspace({
    entities: [{ kind: 'release', id: props.release.id }],
    text: trimmed,
  })
}

function handleBodyContextMenu(e: MouseEvent) {
  const target = e.target as HTMLElement
  const position = anchorPositionFromEvent(e)
  const anchor = target.closest('a[href]') as HTMLAnchorElement | null
  if (anchor && /^https?:\/\//i.test(anchor.href)) {
    const link = anchor.href
    void popupContextMenu(
      [
        {
          id: 'detail-open-link',
          text: t('context.open'),
          iconHref: '/icons.svg#link-icon',
          action: () => {
            track('release.open_link')
            openReleaseUrl(link)
          },
        },
        {
          id: 'detail-copy-link',
          text: t('context.copy_link'),
          iconHref: '/icons.svg#copy-icon',
          action: async () => {
            track('release.copy_link')
            await copyText(link)
          },
        },
      ],
      { position },
    )
    return
  }

  const img = target.closest('img[src]') as HTMLImageElement | null
  if (img && /^https?:\/\//i.test(img.src)) {
    // 正文图片 src 已改写为 media 网关地址；右键动作应对原始图片进行
    const imgSrc = fromMediaUrl(img.src)
    void popupContextMenu(
      [
        { id: 'detail-copy-image', text: t('context.copy_image'), iconHref: '/icons.svg#copy-icon', action: () => copyImage(imgSrc) },
        {
          id: 'detail-copy-image-link',
          text: t('context.copy_image_link'),
          iconHref: '/icons.svg#copy-icon',
          action: async () => {
            track('release.copy_image_link')
            await copyText(imgSrc)
          },
        },
        {
          id: 'detail-open-image',
          text: t('context.open'),
          iconHref: '/icons.svg#link-icon',
          action: () => {
            track('release.open_image')
            openReleaseUrl(imgSrc)
          },
        },
      ],
      { position },
    )
    return
  }

  const selection = window.getSelection()?.toString() ?? ''
  if (selection.trim()) {
    const items: AppMenuItem[] = [
      {
        id: 'detail-copy-selection',
        text: t('context.copy'),
        iconHref: '/icons.svg#copy-icon',
        accelerator: 'CmdOrCtrl+C',
        action: async () => {
          track('release.copy_selection')
          await copyText(selection)
        },
      },
    ]
    if (agentEnabled.value) {
      items.push({
        id: 'detail-send-selection-agent',
        text: t('context.send_selection_to_agent'),
        iconHref: '/icons.svg#agent-icon',
        action: () => handleSendSelectionToAgent(selection),
      })
    }
    void popupContextMenu(items, { position })
    return
  }

  const items: AppMenuItem[] = []
  if (currentContent.value) {
    items.push({
      id: 'detail-copy-content',
      text: t('context.copy_content'),
      iconHref: '/icons.svg#copy-icon',
      action: () => handleCopyContent(),
    })
  }
  if (canTranslate.value) {
    items.push({
      id: 'detail-translate',
      text: t('context.translate'),
      iconHref: '/icons.svg#language-icon',
      enabled: !translating.value,
      action: () => handleTranslateRelease(),
    })
  }
  if (agentEnabled.value) {
    items.push({
      id: 'detail-send-agent',
      text: t('agent.send_to'),
      iconHref: '/icons.svg#agent-icon',
      action: () => handleSendToAgent(),
    })
  }
  void popupContextMenu(items, { position })
}

// ========== 显示模式切换：摘要 / 译文 / 原文 ==========
// 弹窗承载全部内容切换。默认视图优先全文（译文 > 原文）：摘要在卡片上已经看过，
// 「阅读全文」的意图就是读完整内容；摘要标签保留供回看。
type ViewMode = ReleaseContentMode

function defaultViewMode(): ViewMode {
  if (props.release.body_translated) return 'translated'
  if (props.release.body) return 'full'
  return 'summary'
}

// 逐版本导航时解析期望的内容模式：目标版本有对应内容则采用，否则回退默认优先级
function resolveMode(mode: ViewMode | null | undefined): ViewMode {
  switch (mode) {
    case 'summary': return props.release.ai_summary ? 'summary' : defaultViewMode()
    case 'translated': return props.release.body_translated ? 'translated' : defaultViewMode()
    case 'full': return props.release.body ? 'full' : defaultViewMode()
    default: return defaultViewMode()
  }
}

const viewMode = ref<ViewMode>(defaultViewMode())
const bodyEl = ref<HTMLElement | null>(null)

// 翻译状态机（与 ReleaseItem 卡片共用同一实现）；弹窗额外打开流式分片：
// 译文边收边渲染，只有这里有位置显示增量内容
const { translating, streamText, handleTranslateRelease } = useReleaseTranslate({
  release: () => props.release,
  showToast,
  stream: true,
  onStart: () => { viewMode.value = 'translated' },
  onSuccess: () => emit('update'),
  // 失败后无任何分片时才回退视图（与卡片行为一致）；已有部分译文则留在译文视图，
  // 那是用户此刻唯一能看到的内容，切回原文等于把它藏起来
  onError: () => { if (!streamText.value) viewMode.value = 'full' },
  onTranslated: () => {
    if (viewMode.value === 'full') {
      viewMode.value = 'translated'
    }
  },
})

/** 当前显示的是失败残留的部分译文（未落库、已停止翻译）。 */
const isPartialTranslation = computed(() =>
  viewMode.value === 'translated'
  && !props.release.body_translated
  && !translating.value
  && !!streamText.value
)

/** 内容来自流式缓冲（未落库）：Markdown 渲染不写缓存——内容每个合帧批次都变，
 *  写进去只会以「内容前缀」形式冲刷掉列表/详情等静态场景的缓存条目。 */
const streamingContent = computed(() =>
  viewMode.value === 'translated'
  && !props.release.body_translated
  && !!streamText.value
)

const availableModes = computed<{ mode: ViewMode; label: string }[]>(() => {
  const modes: { mode: ViewMode; label: string }[] = []
  if (props.release.ai_summary) modes.push({ mode: 'summary', label: t('release.view_summary') })
  if (props.release.body_translated || isPartialTranslation.value) {
    modes.push({ mode: 'translated', label: t('release.view_translated') })
  } else if (translating.value) {
    modes.push({ mode: 'translated', label: t('release.view_translating') })
  }
  if (props.release.body) modes.push({ mode: 'full', label: t('release.view_full') })
  return modes
})

const currentContent = computed<string | null>(() => {
  switch (viewMode.value) {
    case 'summary': return props.release.ai_summary
    case 'translated':
      // 落库译文优先；流式进行中与失败残留走内存缓冲（尚未落库，props 里没有）
      return props.release.body_translated ?? (streamText.value || null)
    case 'full': return props.release.body
    default: return null
  }
})

function switchMode(mode: ViewMode) {
  viewMode.value = mode
  track('release.detail_mode')
}

// 切换到另一个版本时：保持当前内容模式（便于逐版本对比译文/原文），
// 目标版本没有该内容时回退默认优先级；清除翻译中状态、内容区滚动回顶部
watch(() => props.release.id, () => {
  viewMode.value = resolveMode(viewMode.value)
  translating.value = false
  nextTick(() => {
    if (!findOpen.value || findMatchCount.value === 0) bodyEl.value?.scrollTo({ top: 0 })
  })
})

// ========== 操作 ==========
// 弹窗仅在全文视图下允许翻译（卡片无视图概念，直接用基础条件）。
// 例外：失败残留的部分译文已经停在译文视图，那里也要能重试——把按钮藏起来
// 等于逼用户先切回原文再点翻译。
const canTranslate = computed(() =>
  (viewMode.value === 'full' || isPartialTranslation.value)
  && canTranslateRelease(props.release, aiEnabled.value)
)

// 流式追加时跟随到底部；用户上翻（已离开底部）后不再把视线拽走。
// 在 DOM 更新前测量：更新后 scrollHeight 已变，「是否贴底」就判不准了。
// 只在「眼前显示的就是这份缓冲」时才跟随：清空缓冲（切版本、译文落库）同样会触发
// 本 watcher，跟随会把刚切版本的「回顶部」又拽到底部。
const FOLLOW_BOTTOM_PX = 48
watch(streamText, () => {
  if (!streamingContent.value) return
  const el = bodyEl.value
  if (!el) return
  if (el.scrollHeight - el.scrollTop - el.clientHeight > FOLLOW_BOTTOM_PX) return
  nextTick(() => {
    const target = bodyEl.value
    if (target) target.scrollTop = target.scrollHeight
  })
})

async function handleCopyContent() {
  const content = currentContent.value
  if (!content) return
  track('release.copy_content')
  await copyText(content)
}

function handleOpenLink() {
  track('release.open_link')
  openReleaseUrl(props.release.html_url)
}

const flagPopoverOpen = ref(false)

const {
  isUpdating: statusUpdating,
  flagged,
  flagColor,
  flagTitle,
  applyFlag,
  updateStatus,
  sendToAgent: handleSendToAgent,
  copyImage,
} = useReleaseActions({
  release: () => props.release,
  showToast,
  openAgentWorkspace,
  onUpdated: () => emit('update'),
  onBeforeAction: () => {
    flagPopoverOpen.value = false
  },
})

const showUnreadActions = computed(() => isUnreadStatus(props.release.notification_status))

function handleModalEscape() {
  if (flagPopoverOpen.value) {
    flagPopoverOpen.value = false
    return
  }
  if (findOpen.value) {
    closeFind()
    return
  }
  handleClose()
}

function handleModalKeydown(e: KeyboardEvent) {
  if (activeAppMenu.value || isInExternalOverlayOrPane(e.target)) return
  if (e.key === 'F3' && findOpen.value) {
    e.preventDefault()
    if (e.shiftKey) prevFindMatch()
    else nextFindMatch()
  } else if (e.key === 'ArrowLeft' && e.altKey && !e.ctrlKey && !e.metaKey && !e.shiftKey && !props.standalone) {
    if (isEditableTarget(e.target)) return
    e.preventDefault()
    handleClose()
  } else if (e.key === 'ArrowLeft' && props.hasPrev && !e.altKey && !e.ctrlKey && !e.metaKey) {
    if (isEditableTarget(e.target)) return
    emit('navigate', -1)
  } else if (e.key === 'ArrowRight' && props.hasNext && !e.altKey && !e.ctrlKey && !e.metaKey) {
    if (isEditableTarget(e.target)) return
    emit('navigate', 1)
  }
}

function canHandleBackMouseButton(target: EventTarget | null): boolean {
  return !props.standalone
    && props.active
    && !lightbox.value
    && !activeAppMenu.value
    && !hasOpenModalOverlay()
    && !isInExternalOverlayOrPane(target)
}

// 用 window capture 阶段配对 pointerdown → mouseup：早于 document capture 的 AppContextMenu，
// 避免右键菜单先同步清掉 activeAppMenu 后让随后的 mouseup 误关详情页；同时防止跨区拖拽松开误触发。
let pendingBackPress = false

function resetPendingBackPress() {
  pendingBackPress = false
}

function handleBackPointerDown(e: PointerEvent) {
  if (e.button !== 3) return
  if (!canHandleBackMouseButton(e.target)) {
    pendingBackPress = false
    return
  }
  pendingBackPress = true
  e.preventDefault()
}

function handleBackMouseDown(e: MouseEvent) {
  if (e.button !== 3 || !pendingBackPress) return
  e.preventDefault()
}

function handleBackMouseUp(e: MouseEvent) {
  if (e.button !== 3 || !pendingBackPress) return
  pendingBackPress = false
  if (!canHandleBackMouseButton(e.target)) return
  e.preventDefault()
  handleClose()
}

useOverlayEscape({
  active: () => props.active && !lightbox.value && !activeAppMenu.value && !hasOpenModalOverlay() && !isInExternalOverlayOrPane(),
  onEscape: (e) => {
    if (hasOpenModalOverlay() || isInExternalOverlayOrPane(e.target)) return
    handleModalEscape()
  },
  onKeydown: handleModalKeydown,
})

function closeTransientMenus() {
  flagPopoverOpen.value = false
}

onMounted(() => {
  registerCloser(closeTransientMenus)
  window.addEventListener('pointerdown', handleBackPointerDown, true)
  window.addEventListener('mousedown', handleBackMouseDown, true)
  window.addEventListener('mouseup', handleBackMouseUp, true)
  window.addEventListener('pointercancel', resetPendingBackPress, true)
  window.addEventListener('blur', resetPendingBackPress)
})
onUnmounted(() => {
  unregisterCloser(closeTransientMenus)
  window.removeEventListener('pointerdown', handleBackPointerDown, true)
  window.removeEventListener('mousedown', handleBackMouseDown, true)
  window.removeEventListener('mouseup', handleBackMouseUp, true)
  window.removeEventListener('pointercancel', resetPendingBackPress, true)
  window.removeEventListener('blur', resetPendingBackPress)
})

// HF 源 tag_name 已含组织名，不重复显示 owner/repo 前缀（注册表能力声明）
const sourceTypeDef = computed(() => getSourceTypeDef(props.release.source_type))
const showReleaseRepo = computed(() => sourceTypeDef.value?.showRepoInDetail !== false)
const showReleaseTag = computed(() => sourceTypeDef.value?.showTag !== false)
const sourceLabel = computed(() => releaseSourceName(props.release))

function handleFlagGlobalClick() {
  flagPopoverOpen.value = false
}

watch(flagPopoverOpen, (open) => {
  if (open) {
    document.addEventListener('click', handleFlagGlobalClick)
  } else {
    document.removeEventListener('click', handleFlagGlobalClick)
  }
})
onUnmounted(() => document.removeEventListener('click', handleFlagGlobalClick))

// ========== 正文图片灯箱 ==========
const lightbox = ref<{ src: string; originalUrl: string } | null>(null)

function handleBodyClick(e: MouseEvent) {
  const target = e.target as HTMLElement
  // 链接（含包裹图片的链接）交给外链守卫，不拦截
  if (target.closest('a[href]')) return
  const img = target.closest('img') as HTMLImageElement | null
  if (!img || !bodyEl.value?.contains(img)) return
  const src = img.getAttribute('src') ?? ''
  if (!src) return
  track('release.open_image')
  lightbox.value = { src, originalUrl: fromMediaUrl(src) }
}

const {
  open: findOpen,
  query: findQuery,
  inputEl: findInputEl,
  matchCount: findMatchCount,
  currentIndex: findCurrentIndex,
  openFind,
  closeFind,
  next: nextFindMatch,
  prev: prevFindMatch,
  handleInputKeydown: handleFindInputKeydown,
} = useElementFind({
  container: bodyEl,
  skipSelector: 'button, .md-code-lang, .release-detail-meta, .release-detail-title',
  fallbackQuery: () => props.searchQuery ?? '',
  contentSource: () => currentContent.value,
  isStreaming: () => streamingContent.value,
  isBlocked: () => !props.active || lightbox.value !== null,
})

function setFindInputEl(el: HTMLInputElement | null) {
  findInputEl.value = el
}

function toggleFind() {
  if (findOpen.value) closeFind()
  else openFind()
}
</script>

<template>
  <div class="release-detail-view" :class="{ 'is-standalone': standalone }">
    <div class="release-detail-top">
      <div class="release-detail-header">
        <button
          v-if="!standalone"
          type="button"
          class="release-detail-back"
          :title="`${t('release.back_list')} (Esc)`"
          @click="handleClose"
        >
          <svg viewBox="0 0 16 16" aria-hidden="true"><use href="/icons.svg#chevron-left-icon"/></svg>
          <span>{{ t('release.back_list') }}</span>
        </button>
        <div class="release-detail-heading">
          <span v-if="showReleaseRepo" class="release-detail-repo" :title="sourceLabel">{{ sourceLabel }}</span>
          <span v-if="showReleaseTag" class="release-detail-tag" :class="{ 'is-prerelease': release.prerelease }" :title="release.tag_name">{{ release.tag_name }}</span>
          <span v-if="release.prerelease" class="pre-release-badge">{{ t('release.prerelease') }}</span>
          <span class="status-inline" :class="statusClass(release.notification_status)">{{ statusLabel(release.notification_status) }}</span>
        </div>
        <button
          type="button"
          class="release-detail-close release-detail-find-toggle"
          :class="{ active: findOpen }"
          :title="`${t('release.find_in_content')} (Ctrl+F)`"
          :aria-label="t('release.find_in_content')"
          @click.stop="toggleFind"
        >
          <svg viewBox="0 0 16 16"><use href="/icons.svg#search-icon"/></svg>
        </button>
        <div class="release-detail-flag-wrap">
          <button type="button" class="release-detail-close release-detail-flag-btn" :class="{ flagged }" :style="flagColor ? { color: flagColor } : undefined" :title="flagTitle" @click.stop="flagPopoverOpen = !flagPopoverOpen">
            <svg viewBox="0 0 16 16"><use href="/icons.svg#flag-tag-icon"/></svg>
          </button>
          <div v-if="flagPopoverOpen" class="dropdown-panel filter-dropdown flag-popover" @click.stop>
            <button
              v-for="item in FLAG_ITEMS"
              :key="item.value"
              type="button"
              :class="{ selected: props.release.flag === item.value }"
              @click="applyFlag(item.value)"
            >
              <span class="flag-popover-icon" :style="{ color: item.color }"><svg><use href="/icons.svg#flag-tag-icon"/></svg></span>
              {{ t(item.labelKey) }}
              <span v-if="props.release.flag === item.value" class="flag-popover-check">✓</span>
            </button>
            <template v-if="flagged">
              <div class="flag-popover-divider"></div>
              <button type="button" @click="applyFlag(0)">{{ t('release.flag_clear') }}</button>
            </template>
          </div>
        </div>
        <button
          v-if="!standalone"
          type="button"
          class="release-detail-close release-detail-popout"
          :title="t('release.open_in_window')"
          :aria-label="t('release.open_in_window')"
          @click="handlePopOut"
        >
          <svg viewBox="0 0 16 16"><use href="/icons.svg#popout-icon"/></svg>
        </button>
      </div>
      <div v-if="availableModes.length > 1" class="release-view-tabs release-detail-tabs">
        <button
          v-for="m in availableModes"
          :key="m.mode"
          class="release-view-tab"
          :class="{ active: viewMode === m.mode }"
          @click="switchMode(m.mode)"
        >{{ m.label }}</button>
      </div>
      <FindBar
        v-if="findOpen"
        v-model="findQuery"
        class-prefix="release-detail-find"
        :match-count="findMatchCount"
        :current-index="findCurrentIndex"
        :placeholder="t('release.find_in_content')"
        :prev-label="t('release.find_prev')"
        :next-label="t('release.find_next')"
        :close-label="t('release.find_close')"
        :set-input-el="setFindInputEl"
        @prev="prevFindMatch"
        @next="nextFindMatch"
        @close="closeFind"
        @input-keydown="handleFindInputKeydown"
      />
    </div>
    <div ref="bodyEl" class="release-detail-body" @click="handleBodyClick" @contextmenu.prevent.stop="handleBodyContextMenu">
      <div class="release-detail-doc-header">
        <div class="release-detail-meta">
          <span class="release-detail-date">{{ t('release.published_at', formatDate(release.published_at)) }}</span>
        </div>
        <div v-if="releaseDisplayTitle(release)" class="release-detail-title">{{ releaseDisplayTitle(release) }}</div>
      </div>
      <div v-if="currentContent" class="release-detail-markdown">
        <MarkdownContent :content="currentContent" :no-cache="streamingContent" />
      </div>
      <div v-else-if="translating && viewMode === 'translated'" class="release-detail-translating">
        {{ t('release.translating_hint') }}
      </div>
      <div v-else class="release-detail-translating">{{ t('release.detail_empty') }}</div>
      <div v-if="isPartialTranslation" class="release-detail-interrupted">
        {{ t('release.translate_interrupted') }}
      </div>
    </div>
    <div class="release-detail-footer">
      <div v-if="!standalone" class="release-detail-nav">
        <button
          class="release-detail-icon-btn"
          :disabled="!hasPrev"
          :title="t('release.prev_release')"
          :aria-label="t('release.prev_release')"
          @click="emit('navigate', -1)"
        >
          <svg viewBox="0 0 16 16" aria-hidden="true"><use href="/icons.svg#chevron-left-icon"/></svg>
        </button>
        <span class="release-detail-position">{{ position }} / {{ total }}</span>
        <button
          class="release-detail-icon-btn"
          :disabled="!hasNext"
          :title="t('release.next_release')"
          :aria-label="t('release.next_release')"
          @click="emit('navigate', 1)"
        >
          <svg viewBox="0 0 16 16" aria-hidden="true"><use href="/icons.svg#chevron-right-icon"/></svg>
        </button>
      </div>
      <div class="release-detail-actions">
        <template v-if="showUnreadActions">
          <button class="btn-sm" :disabled="statusUpdating" @click="updateStatus('clicked')">{{ t('release.mark_read') }}</button>
          <button class="btn-sm btn-danger-soft" :disabled="statusUpdating" @click="updateStatus('ignored')">{{ t('release.ignore') }}</button>
          <span class="release-detail-actions-divider"></span>
        </template>
        <button v-if="canTranslate" class="btn-sm" :disabled="translating" @click="handleTranslateRelease">{{ t('context.translate') }}</button>
        <button class="btn-sm" :disabled="!currentContent" @click="handleCopyContent">{{ t('context.copy_content') }}</button>
        <button class="btn-sm" @click="handleOpenLink">{{ t('release.open_link') }}</button>
        <button v-if="agentEnabled" class="btn-sm" @click="handleSendToAgent">{{ t('agent.send_to') }}</button>
      </div>
    </div>
    <ImageLightbox
      v-if="lightbox"
      :src="lightbox.src"
      :original-url="lightbox.originalUrl"
      @close="lightbox = null"
    />
  </div>
</template>

<style scoped>
.release-detail-view {
  flex: 1;
  min-height: 0;
  display: flex;
  flex-direction: column;
  background: var(--surface);
  border: 1px solid var(--border);
  border-radius: var(--radius);
  overflow: hidden;
  opacity: 1;
  transform: translateY(0);
  transition: opacity var(--dur-state) var(--ease-out), transform var(--dur-state) var(--ease-out);
}

@starting-style {
  .release-detail-view:not(.is-standalone) {
    opacity: 0;
    transform: translateY(6px);
  }
}

@media (prefers-reduced-motion: reduce) {
  .release-detail-view {
    transition: none;
  }
}

.release-detail-view.is-standalone {
  border: none;
  border-radius: 0;
}

.release-detail-top {
  flex-shrink: 0;
  display: flex;
  flex-direction: column;
  position: relative;
  z-index: var(--z-sticky);
  padding-bottom: 10px;
  border-bottom: 1px solid var(--border);
}

.release-detail-header {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 8px;
  padding: 10px 16px 0;
}

.release-detail-back {
  display: inline-flex;
  align-items: center;
  gap: 4px;
  padding: 4px 10px;
  border: none;
  background: var(--bg-subtle);
  color: var(--text);
  border-radius: var(--radius-sm);
  cursor: pointer;
  font-size: var(--fs-meta);
  flex-shrink: 0;
  transition: background var(--dur-hover) var(--ease-out);
}

.release-detail-back:hover {
  background: var(--bg-hover);
}

.release-detail-back svg {
  width: 14px;
  height: 14px;
}

.release-detail-heading {
  display: flex;
  align-items: center;
  gap: 6px;
  min-width: 0;
  flex: 1;
}

/* 仓库名/版本号：与卡片同一套策略——等权收缩、不设 min-width 保底
   （min-width 会把短内容反而撑宽），完整值靠 title */
.release-detail-repo {
  font-size: var(--fs-body);
  font-weight: 600;
  color: var(--text);
  min-width: 0;
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
}

.release-detail-tag {
  font-family: var(--mono-font);
  font-weight: 600;
  font-size: var(--fs-meta);
  line-height: 1.45;
  padding: 1px 7px;
  border-radius: var(--radius-sm);
  background: var(--primary-soft-bg);
  border: 1px solid var(--primary-soft-border);
  color: var(--primary-soft-text);
  min-width: 0;
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
}

.release-detail-tag.is-prerelease {
  background: var(--neutral-soft-bg);
  border: 1px dashed var(--border-strong);
  color: var(--neutral-soft-text);
}

.release-detail-close {
  display: inline-flex;
  align-items: center;
  justify-content: center;
  width: 28px;
  height: 28px;
  padding: 0;
  border: none;
  border-radius: var(--radius);
  background: transparent;
  color: var(--text-muted);
  cursor: pointer;
  flex-shrink: 0;
}

.release-detail-close:hover {
  background: var(--bg-hover);
  color: var(--text);
}

/* 旗标：header 按钮（复用 close 底座样式）+ 色板弹层 */
.release-detail-flag-wrap {
  position: relative;
  display: inline-flex;
  flex-shrink: 0;
  margin-right: 6px;
}

.release-detail-flag-btn svg {
  color: var(--text-muted);
}

/* 已标记时图标用按钮的 color（style 内联了旗标色） */
.release-detail-flag-btn.flagged svg {
  color: inherit;
}

.flag-popover {
  top: calc(100% + 6px);
  left: auto;
  right: 0;
  transform: none;
  min-width: 150px;
  padding: 4px;
}

.flag-popover button {
  display: flex;
  align-items: center;
  gap: 6px;
  width: 100%;
  padding: 5px 10px;
  border: none;
  background: transparent;
  color: var(--text);
  font-size: var(--fs-meta);
  line-height: 1.4;
  cursor: pointer;
  text-align: left;
  border-radius: var(--radius-sm);
}

.flag-popover button:hover {
  background: var(--hover-surface);
}

.flag-popover button.selected {
  font-weight: 600;
  color: var(--primary);
}

.flag-popover-icon {
  display: inline-flex;
  align-items: center;
  flex-shrink: 0;
}

.flag-popover-icon svg {
  width: 12px;
  height: 12px;
}

.flag-popover-check {
  margin-left: auto;
  padding-left: 12px;
  color: var(--primary);
}

.flag-popover-divider {
  height: 1px;
  margin: 3px 6px;
  background: var(--border);
}

.release-detail-close svg {
  width: 14px;
  height: 14px;
}

.release-detail-doc-header {
  margin-bottom: 10px;
}

.release-detail-meta {
  padding: 0;
}

.release-detail-date {
  font-size: var(--fs-meta);
  color: var(--text-muted);
}

.release-detail-title {
  margin-top: 4px;
  padding: 0;
  font-size: var(--fs-title);
  font-weight: 600;
  color: var(--text);
}

.release-detail-tabs {
  align-self: flex-start;
  margin: 8px 16px 0;
}

.release-detail-find-toggle.active {
  color: var(--primary);
  background: var(--primary-soft-bg);
}

.release-detail-icon-btn {
  display: inline-flex;
  align-items: center;
  justify-content: center;
  width: 24px;
  height: 24px;
  padding: 0;
  border: none;
  border-radius: var(--radius-sm);
  background: transparent;
  color: var(--text-muted);
  cursor: pointer;
  flex-shrink: 0;
  transition: background var(--dur-hover) var(--ease-out), color var(--dur-hover) var(--ease-out);
}

.release-detail-icon-btn:hover:not(:disabled) {
  background: var(--hover-surface);
  color: var(--text);
}

.release-detail-icon-btn:disabled {
  opacity: 0.4;
  cursor: default;
}

.release-detail-icon-btn svg {
  width: 14px;
  height: 14px;
}

.release-detail-body {
  flex: 1;
  min-height: 0;
  overflow-y: auto;
  padding: 12px 16px 16px;
}

.release-detail-markdown {
  color: var(--text);
  font-size: var(--fs-body);
  line-height: 1.6;
}

.release-detail-markdown :deep(img) {
  cursor: zoom-in;
}

.release-detail-translating {
  padding: 24px 12px;
  color: var(--text-muted);
  font-size: var(--fs-body);
  text-align: center;
  background: var(--bg-subtle);
  border-radius: var(--radius-sm);
}

/* 流式译文被中断的残留提示：贴在正文末尾，与正文一起滚动 */
.release-detail-interrupted {
  margin: 12px 0 4px;
  padding: 8px 10px;
  background: var(--danger-soft-bg);
  color: var(--danger-soft-text);
  border-radius: var(--radius-xs);
  font-size: var(--fs-meta);
  line-height: 1.5;
}

.release-detail-footer {
  flex-shrink: 0;
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 8px;
  padding: 10px 16px;
  border-top: 1px solid var(--border);
  flex-wrap: wrap;
}

.release-detail-nav {
  display: flex;
  align-items: center;
  gap: 4px;
}

.release-detail-position {
  font-size: var(--fs-meta);
  color: var(--text-muted);
  white-space: nowrap;
  padding: 0 4px;
}

.release-detail-actions {
  display: flex;
  align-items: center;
  gap: 6px;
  flex-wrap: wrap;
}

/* 状态操作与阅读操作之间的细分割：两类动作语义不同，靠间距区分不够明确 */
.release-detail-actions-divider {
  width: 1px;
  height: 14px;
  margin: 0 2px;
  background: var(--border);
}

.release-view-tabs {
  display: inline-flex;
  gap: 2px;
  padding: 2px;
  background: var(--bg-subtle);
  border-radius: var(--radius-sm);
}

.release-view-tab {
  padding: 2px 10px;
  border: none;
  background: transparent;
  color: var(--text-muted);
  font-size: var(--fs-caption);
  border-radius: var(--radius-sm);
  cursor: pointer;
  transition: background var(--dur-state) var(--ease-out), color var(--dur-state) var(--ease-out);
}

.release-view-tab:hover {
  color: var(--text);
}

.release-view-tab.active {
  background: var(--control-active);
  color: var(--text);
  font-weight: 600;
}
</style>
