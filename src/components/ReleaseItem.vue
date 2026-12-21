<script setup lang="ts">
import { computed, nextTick, onMounted, onUnmounted, ref, watch, type ComponentPublicInstance } from 'vue'
import { storeToRefs } from 'pinia'
import ImageLightbox from './common/ImageLightbox.vue'
import BaseTooltip from './ui/BaseTooltip.vue'
import ReleaseVideoCardBody from './release/ReleaseVideoCardBody.vue'
import ReleaseStandardCardBody from './release/ReleaseStandardCardBody.vue'
import { type NotificationStatus, type ReleaseInfo, setNotificationState, deleteRelease } from '../api/releases'
import { openReleaseUrl, copyTextToClipboard } from '../api/client'
import { t, getLocale } from '../i18n'
import { formatDate, formatDateNoSeconds, formatDateShort, isReadStatus, isUnreadStatus, statusClass, statusLabel, tokenizeQuery, SNOOZE_MINUTES, type BodyIndex } from '../utils'
import { collectQueryRanges, registerHighlightRanges, unregisterHighlightOwner, searchHighlightSupported, extractBodySnippet } from '../utils/searchHighlight'
import { releaseDisplayTitle, releaseImportanceText, releaseImportanceClass, canTranslateRelease, releaseTitleRedundant } from '../utils/releaseDisplay'
import { formatCompactCount, formatVideoDuration, formatViewCount, parseVideoMeta, type VideoMeta } from '../utils/releaseMeta'
import { mediaUrlOrEmpty } from '../utils/imageProxy'
import { registerCloser, unregisterCloser, isTransientUiInvalidated } from '../composables/contextMenuBus'
import {
  anchorPositionFromEvent,
  buildFlagMenuItems,
  popupContextMenu,
  type AppMenuItem,
} from '../composables/useAppContextMenu'
import { track } from '../composables/useUsageTracking'
import { useLineClamp } from '../composables/useLineClamp'
import { useReleaseActions } from '../composables/useReleaseActions'
import { useReleaseTranslate } from '../composables/useReleaseTranslate'
import { getSourceTypeDef, type HfMetaView } from '../api/source-registry'
import { extractErrorMessage } from '../services/feedback'
import { useUiStore } from '../stores/ui'
import { useSettingsStore } from '../stores/settings'
import { useCatalogStore } from '../stores/catalog'
import { useAgentStore } from '../stores/agent'
import { ENTITY_DRAG_MIME } from './agent/agentChatUtils'

const props = defineProps<{
  release: ReleaseInfo
  highlighted?: boolean
  selected?: boolean
  selectable?: boolean
  checked?: boolean
  searchQuery?: string
  bodyIndex?: BodyIndex | null
}>()

const emit = defineEmits<{
  update: []
  'open-detail': [release: ReleaseInfo]
  'toggle-select': [releaseId: number, shiftKey: boolean]
  'bulk-context-menu': [e: MouseEvent]
}>()

const ui = useUiStore()
const settingsStore = useSettingsStore()
const catalog = useCatalogStore()
const agentStore = useAgentStore()

const { aiEnabled, showImportance, autoReadDetail, showSourceTypeIcons } = storeToRefs(settingsStore)
const { agentEnabled } = storeToRefs(catalog)
const { panelOpen: agentPanelOpen } = storeToRefs(agentStore)

const showToast = (msg: string) => ui.showToast(msg)

const {
  isUpdating,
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
  openAgentWorkspace: (seed) => agentStore.openWorkspace(seed),
  onUpdated: () => emit('update'),
  onBeforeAction: () => closeMenus(),
})

function onSelectCheckboxClick(e: MouseEvent) {
  emit('toggle-select', props.release.id, e.shiftKey)
}

const { translating, handleTranslateRelease } = useReleaseTranslate({
  release: () => props.release,
  showToast,
  onStart: () => {},
  onSuccess: () => emit('update'),
})

const previewKind = computed<'summary' | 'body' | null>(() => {
  if (props.release.ai_summary) return 'summary'
  if (props.release.body_translated || props.release.body) return 'body'
  return null
})

const previewContent = computed<string | null>(() => {
  switch (previewKind.value) {
    case 'summary': return props.release.ai_summary
    case 'body': return props.release.body_translated || props.release.body
    default: return null
  }
})

const canOpenDetail = computed(() => !!(props.release.body || props.release.body_translated))

function openDetail() {
  if (!canOpenDetail.value) return
  track('release.read_full')
  emit('open-detail', props.release)
}

// ── 摘要行级截断 ──
const {
  textRef: summaryTextRef,
  display: summaryDisplay,
  hasThirdLine: summaryHasThirdLine,
} = useLineClamp({
  text: () => previewContent.value,
  expandBtnSelector: '.release-expand-btn',
})

function bindSummaryTextEl(el: Element | ComponentPublicInstance | null) {
  summaryTextRef.value = el as HTMLElement | null
}

// ── 悬浮提示（均交由 BaseTooltip 防溢出与失效守卫）──
const summaryTooltip = ref<{ x: number; y: number; text: string } | null>(null)
const hfHoverTooltip = ref<{ visible: boolean; x: number; y: number } | null>(null)

function isSummaryTruncated(el: HTMLElement): boolean {
  return el.scrollHeight > el.clientHeight + 1 || el.scrollWidth > el.clientWidth + 1
}

function handleSummaryEnter(e: MouseEvent, summary: string | null) {
  if (!summary || isTransientUiInvalidated()) return
  const el = e.currentTarget as HTMLElement
  if (summaryDisplay.value === null && !isSummaryTruncated(el)) return
  summaryTooltip.value = { x: e.clientX, y: e.clientY, text: summary }
}

function handleSummaryMove(e: MouseEvent) {
  if (!summaryTooltip.value) return
  summaryTooltip.value = { x: e.clientX, y: e.clientY, text: summaryTooltip.value.text }
}

function handleSummaryFocus(e: FocusEvent, summary: string | null) {
  if (!summary || isTransientUiInvalidated()) return
  const el = e.currentTarget as HTMLElement
  if (summaryDisplay.value === null && !isSummaryTruncated(el)) return
  const rect = el.getBoundingClientRect()
  summaryTooltip.value = { x: rect.left, y: rect.bottom, text: summary }
}

function hideSummaryTooltip() {
  summaryTooltip.value = null
}

// ── 右键菜单与旗标菜单 ──
const flagButtonRef = ref<HTMLButtonElement | null>(null)

function closeMenus() {
  summaryTooltip.value = null
  hfHoverTooltip.value = null
}

const canTranslate = computed(() => canTranslateRelease(props.release, aiEnabled.value))
const DEFAULT_FLAG = 1

async function handleCopySummary() {
  const text = previewContent.value
  if (!text) return
  track('release.copy_content')
  try {
    await copyTextToClipboard(text)
  } catch (e: unknown) {
    showToast(t('release.copy_failed') + extractErrorMessage(e))
  }
}

async function handleDeleteRelease() {
  closeMenus()
  track('release.delete')
  isUpdating.value = true
  try {
    await deleteRelease(props.release.id)
    showToast(t('release.deleted_toast'))
    emit('update')
  } catch (e: unknown) {
    showToast(t('release.delete_failed') + extractErrorMessage(e))
  } finally {
    isUpdating.value = false
  }
}

function toggleFlag() {
  void applyFlag(flagged.value ? 0 : DEFAULT_FLAG)
}

function handleDragStart(e: DragEvent) {
  if (!agentEnabled.value || !agentPanelOpen.value) return
  e.dataTransfer?.setData(ENTITY_DRAG_MIME, JSON.stringify({ kind: 'release', id: props.release.id }))
  if (e.dataTransfer) e.dataTransfer.effectAllowed = 'copy'
}

function buildReleaseMenuItems(onCover = false): AppMenuItem[] {
  const items: AppMenuItem[] = []
  if (canOpenDetail.value) {
    items.push({ id: 'readFull', text: t('release.read_full'), iconHref: '/icons.svg#documentation-icon', action: () => openDetail() })
  }
  items.push(
    { id: 'openLink', text: t('release.open_link'), iconHref: '/icons.svg#link-icon', action: () => handleOpenLink() },
    { id: 'copyLink', text: t('context.copy_link'), iconHref: '/icons.svg#copy-icon', action: () => handleCopyLink() },
    { type: 'separator' },
  )

  if (isUnreadStatus(props.release.notification_status, props.release.snooze_until)) {
    items.push({
      id: 'markRead',
      text: t('release.mark_read'),
      iconHref: '/icons.svg#check-icon',
      enabled: !isUpdating.value,
      action: () => updateReleaseStatus(props.release, 'clicked'),
    })
  }
  if (isUnreadStatus(props.release.notification_status)) {
    items.push({
      id: 'ignore',
      text: t('release.ignore'),
      iconHref: '/icons.svg#ignore-icon',
      enabled: !isUpdating.value,
      action: () => updateReleaseStatus(props.release, 'ignored'),
    })
  }
  if (isReadStatus(props.release.notification_status)) {
    items.push({
      id: 'snooze',
      text: t('release.snooze'),
      iconHref: '/icons.svg#bell-icon',
      enabled: !isUpdating.value,
      action: () => updateReleaseStatus(props.release, 'snoozed', SNOOZE_MINUTES),
    })
  }

  items.push({
    type: 'submenu',
    id: 'flag-submenu',
    text: t('release.flag'),
    iconHref: '/icons.svg#flag-tag-icon',
    iconColor: flagColor.value ?? undefined,
    enabled: !isUpdating.value,
    items: buildFlagMenuItems(props.release.flag, (f) => applyFlag(f)),
  })

  items.push({ type: 'separator' })
  if (previewContent.value) {
    items.push({ id: 'copyContent', text: t('context.copy_content'), iconHref: '/icons.svg#copy-icon', action: () => handleCopySummary() })
  }
  if (canTranslate.value) {
    items.push({
      id: 'translate',
      text: t('context.translate'),
      iconHref: '/icons.svg#language-icon',
      enabled: !translating.value,
      action: () => handleTranslateRelease(),
    })
  }
  if (agentEnabled.value) {
    items.push({ id: 'sendToAgent', text: t('agent.send_to'), iconHref: '/icons.svg#agent-icon', action: () => handleSendToAgent() })
  }

  if (onCover && coverSourceUrl.value) {
    items.push(
      { type: 'separator' },
      { id: 'openCoverImage', text: t('context.open_cover_image'), iconHref: '/icons.svg#link-icon', action: () => handleOpenCoverImage() },
      { id: 'copyCoverImage', text: t('context.copy_cover_image'), iconHref: '/icons.svg#copy-icon', action: () => handleCopyCoverImage() },
      { id: 'copyCoverLink', text: t('context.copy_cover_image_link'), iconHref: '/icons.svg#copy-icon', action: () => handleCopyCoverLink() },
    )
  }

  items.push(
    { type: 'separator' },
    {
      id: 'deleteRelease',
      text: t('context.delete_release'),
      iconHref: '/icons.svg#trash-icon',
      danger: true,
      enabled: !isUpdating.value,
      action: () => handleDeleteRelease(),
    },
  )
  return items
}

function handleCardContextMenu(e: MouseEvent, onCover = false) {
  if (window.getSelection()?.toString().trim()) return
  e.preventDefault()
  e.stopPropagation()
  if (props.selectable && props.checked) {
    emit('bulk-context-menu', e)
    return
  }
  void popupContextMenu(buildReleaseMenuItems(onCover), { position: anchorPositionFromEvent(e) })
}

function openFlagMenu(e: MouseEvent | KeyboardEvent) {
  const isKeyboard = e instanceof KeyboardEvent
  const position = anchorPositionFromEvent(e, flagButtonRef.value, { preferAnchor: isKeyboard })
  void popupContextMenu(
    buildFlagMenuItems(props.release.flag, (f) => applyFlag(f)),
    { position, returnFocusEl: isKeyboard ? flagButtonRef.value : null },
  )
}

function handleFlagTriggerKeydown(e: KeyboardEvent) {
  if (e.key !== 'ArrowDown' && e.key !== 'ContextMenu' && !(e.shiftKey && e.key === 'F10')) return
  e.preventDefault()
  e.stopPropagation()
  openFlagMenu(e)
}

async function handleCopyLink() {
  track('release.copy_link')
  try {
    await copyTextToClipboard(props.release.html_url)
  } catch (e: unknown) {
    showToast(t('release.copy_failed') + extractErrorMessage(e))
  }
}

function handleOpenLink() {
  track('release.open_link')
  void openReleaseUrl(props.release.html_url)
}

async function handleCopyCoverImage() {
  const url = coverSourceUrl.value
  closeMenus()
  await copyImage(url)
}

async function handleCopyCoverLink() {
  const url = coverSourceUrl.value
  closeMenus()
  if (!url) return
  track('release.copy_image_link')
  try {
    await copyTextToClipboard(url)
  } catch (e: unknown) {
    showToast(t('release.copy_failed') + extractErrorMessage(e))
  }
}

const coverLightbox = ref<{ src: string; originalUrl: string } | null>(null)
function handleOpenCoverImage() {
  const originalUrl = coverSourceUrl.value
  const src = youtubeThumb.value
  closeMenus()
  if (!originalUrl || !src) return
  track('release.open_image')
  coverLightbox.value = { src, originalUrl }
}

async function updateReleaseStatus(_release: ReleaseInfo, status: NotificationStatus, minutes?: number) {
  await updateStatus(status, minutes)
}

async function handleGoRelease(release: ReleaseInfo) {
  track('release.open_link')
  if (isReadStatus(release.notification_status) || autoReadDetail.value === 'off') {
    void openReleaseUrl(release.html_url)
    return
  }
  isUpdating.value = true
  try {
    await setNotificationState(release.id, 'clicked')
    emit('update')
    void openReleaseUrl(release.html_url)
  } catch (e: unknown) {
    showToast(t('release.status_failed') + extractErrorMessage(e))
  } finally {
    isUpdating.value = false
  }
}

// ── HuggingFace 元数据 ──
const hfMeta = computed<HfMetaView | null>(() =>
  getSourceTypeDef(props.release.source_type)?.renderMeta?.(props.release) ?? null,
)

const hfTooltip = computed<string | null>(() => {
  if (!hfMeta.value) return null
  const parts: string[] = []
  if (hfMeta.value.pipeline_tag) parts.push(`${t('release.hf_pipeline_tag')}: ${hfMeta.value.pipeline_tag}`)
  if (hfMeta.value.downloads != null) parts.push(`${t('release.hf_downloads')}: ${formatCompactCount(hfMeta.value.downloads)}`)
  if (hfMeta.value.likes != null) parts.push(`${t('release.hf_likes')}: ${formatCompactCount(hfMeta.value.likes)}`)
  if (hfMeta.value.gated) parts.push('gated')
  return parts.length ? parts.join('  ·  ') : null
})

function showHfTooltip(e: MouseEvent) {
  if (!hfTooltip.value || isTransientUiInvalidated()) return
  hfHoverTooltip.value = { visible: true, x: e.clientX, y: e.clientY }
}
function moveHfTooltip(e: MouseEvent) {
  if (!hfHoverTooltip.value) return
  hfHoverTooltip.value.x = e.clientX
  hfHoverTooltip.value.y = e.clientY
}
function hideHfTooltip() {
  hfHoverTooltip.value = null
}

// ── 源布局与视频元数据 ──
// isUnread 传入 snooze_until 用于视觉状态（到期即视为未读）；右侧忽略按钮不传 snooze_until，以便未到期时仍可取消提醒
const isUnread = computed(() => isUnreadStatus(props.release.notification_status, props.release.snooze_until))
const isRead = computed(() => isReadStatus(props.release.notification_status))
const sourceTypeDef = computed(() => getSourceTypeDef(props.release.source_type))
const sourceTypeIcon = computed(() => sourceTypeDef.value?.icon ?? '/icons.svg#github-mark')
const sourceTypeTitle = computed(() => (sourceTypeDef.value ? t(sourceTypeDef.value.titleKey) : t('source.type_github')))
const showReleaseRepo = computed(() => sourceTypeDef.value?.showRepoPrefix === true)
const isYoutube = computed(() => sourceTypeDef.value?.youtubeLayout === true)
const showReleaseTag = computed(() => sourceTypeDef.value?.showTag !== false)
const cardTitle = computed(() => {
  if (isYoutube.value) return ''
  return releaseTitleRedundant(props.release) ? '' : releaseDisplayTitle(props.release)
})
const youtubeChannelName = computed(() => {
  const def = getSourceTypeDef(props.release.source_type)
  return def?.displayName?.(props.release.owner, props.release.repo, props.release.source_description)
    ?? `${props.release.owner}/${props.release.repo}`
})
const youtubeMeta = computed<VideoMeta | null>(() =>
  isYoutube.value ? parseVideoMeta(props.release.extra_metadata) : null,
)

const LOW_TIER_THUMB = /\/vi\/[^/]+\/(?:default|mqdefault|hqdefault)\.jpg$/i
const maxresCoverUrl = computed<string | null>(() => {
  if (props.release.source_type !== 'youtube') return null
  const id = (props.release.tag_name ?? '').trim()
  return /^[A-Za-z0-9_-]{6,32}$/.test(id) ? `https://i.ytimg.com/vi/${id}/maxresdefault.jpg` : null
})
const coverDisplayUrl = computed<string | null>(() => {
  const stored = youtubeMeta.value?.thumbnail ?? null
  const upgraded = maxresCoverUrl.value
  if (!upgraded) return stored
  if (stored && !LOW_TIER_THUMB.test(stored)) return stored
  return upgraded
})
const youtubeThumb = computed(() => mediaUrlOrEmpty(coverDisplayUrl.value))
const coverSourceUrl = computed(() => youtubeMeta.value?.thumbnail ?? maxresCoverUrl.value)
const youtubeIsLive = computed(() => youtubeMeta.value?.kind === 'live')
const youtubeDuration = computed(() => formatVideoDuration(youtubeMeta.value?.duration ?? null))
const youtubeViewCount = computed(() => youtubeMeta.value?.viewCount ?? null)
const youtubeViewText = computed(() => {
  const n = youtubeViewCount.value
  if (n == null) return null
  return t('release.yt_views', formatViewCount(n, getLocale()))
})
const youtubeViewTitle = computed(() =>
  youtubeViewCount.value != null ? String(youtubeViewCount.value) : '',
)

// ── 搜索命中高亮 ──
const cardEl = ref<HTMLElement | null>(null)
const highlightOwner = {}
const HIGHLIGHT_SKIP = 'button, time, .status-inline, .release-source-badge, .release-importance-chip, .release-flag-chip, .release-header-right, .release-hit-snippet, .md-code-lang'

function applySearchHighlight() {
  const tokens = tokenizeQuery(props.searchQuery ?? '')
  if (tokens.length === 0 || !searchHighlightSupported()) {
    unregisterHighlightOwner(highlightOwner)
    return
  }
  void nextTick(() => {
    const el = cardEl.value
    if (!el) return
    registerHighlightRanges(highlightOwner, collectQueryRanges(el, tokens, HIGHLIGHT_SKIP))
  })
}

watch(
  [
    () => props.searchQuery,
    previewContent,
    summaryDisplay,
    cardTitle,
    youtubeChannelName,
    () => props.release.tag_name,
    () => props.release.owner,
    () => props.release.repo,
  ],
  applySearchHighlight,
  { immediate: true },
)

const renderedPreview = computed(() =>
  previewKind.value === 'summary' ? (summaryDisplay.value ?? previewContent.value) : previewContent.value,
)

const bodyHitSnippet = computed(() => {
  const q = props.searchQuery ?? ''
  if (!q.trim()) return null
  const visible = `${props.release.owner}/${props.release.repo} ${props.release.tag_name} ${cardTitle.value} ${youtubeChannelName.value} ${renderedPreview.value ?? ''}`
  const indexed = props.bodyIndex?.get(props.release.id)
  const fullSummary = previewKind.value === 'summary' ? previewContent.value : null
  return extractBodySnippet(
    visible,
    [props.release.body_translated, props.release.body, indexed?.[1], indexed?.[0], fullSummary],
    q,
  )
})

onMounted(() => {
  registerCloser(closeMenus)
  document.addEventListener('click', closeMenus)
})
onUnmounted(() => {
  unregisterCloser(closeMenus)
  document.removeEventListener('click', closeMenus)
  unregisterHighlightOwner(highlightOwner)
})
</script>

<template>
  <div
    ref="cardEl"
    class="release-item"
    :class="[
      {
        'is-prerelease': release.prerelease,
        'is-unread': isUnread,
        'is-read': isRead,
        'release-highlight': props.highlighted,
        'release-selected': props.selected,
        'release-checked': props.selectable && props.checked,
      },
      showImportance ? releaseImportanceClass(release) : '',
    ]"
    :draggable="agentEnabled && agentPanelOpen && !props.selectable"
    @dragstart="handleDragStart"
    @contextmenu="handleCardContextMenu($event)"
  >
    <div class="release-header">
      <div class="release-heading">
        <label v-if="props.selectable" class="release-select-box" @click.stop>
          <input
            type="checkbox"
            :checked="props.checked"
            :aria-label="`${release.owner}/${release.repo} ${release.tag_name}`"
            @click="onSelectCheckboxClick"
          />
        </label>
        <span
          v-if="showSourceTypeIcons"
          class="release-source-badge"
          :class="release.source_type"
          :title="sourceTypeTitle"
          aria-hidden="true"
        >
          <svg><use :href="sourceTypeIcon" /></svg>
        </span>
        <span v-if="showReleaseRepo" class="release-repo" :title="`${release.owner}/${release.repo}`">{{ release.owner }}/{{ release.repo }}</span>
        <span v-else-if="isYoutube" class="release-repo release-repo-yt" :title="youtubeChannelName">{{ youtubeChannelName }}</span>
        <span
          v-if="showReleaseTag"
          class="release-tag"
          :class="{ 'release-tag-hf': !showReleaseRepo }"
          :title="hfTooltip ? undefined : release.tag_name"
          @mouseenter="showHfTooltip($event)"
          @mousemove="moveHfTooltip($event)"
          @mouseleave="hideHfTooltip"
        >{{ release.tag_name }}</span>
        <span v-if="flagColor" class="release-flag-chip" :style="{ color: flagColor }" :title="flagTitle">
          <svg><use href="/icons.svg#flag-tag-icon" /></svg>
        </span>
        <span v-if="showImportance && releaseImportanceText(release)" class="release-importance-chip" :class="releaseImportanceClass(release)">
          {{ releaseImportanceText(release) }}
        </span>
        <span v-if="!isRead" class="status-inline" :class="statusClass(release.notification_status, release.snooze_until)">
          {{ statusLabel(release.notification_status, release.snooze_until) }}
        </span>
      </div>
      <div class="release-header-right">
        <span v-if="release.notification_status === 'snoozed' && release.snooze_until && !isUnread" class="release-status-meta">
          {{ t('release.snooze_until', formatDate(release.snooze_until)) }}
        </span>
        <button
          v-if="isReadStatus(release.notification_status)"
          class="btn-sm release-snooze-btn"
          :disabled="isUpdating"
          @click="updateReleaseStatus(release, 'snoozed', SNOOZE_MINUTES)"
        >{{ t('release.snooze') }}</button>
        <button
          v-if="isUnreadStatus(release.notification_status)"
          class="btn-sm btn-danger-soft"
          :disabled="isUpdating"
          @click="updateReleaseStatus(release, 'ignored')"
        >{{ t('release.ignore') }}</button>
        <button
          ref="flagButtonRef"
          class="btn-icon-link release-flag-action"
          :class="{ flagged }"
          :style="flagColor ? { color: flagColor } : undefined"
          :disabled="isUpdating"
          :title="flagTitle"
          aria-haspopup="menu"
          @click="toggleFlag"
          @contextmenu.prevent.stop="openFlagMenu"
          @keydown="handleFlagTriggerKeydown"
        >
          <svg><use href="/icons.svg#flag-tag-icon" /></svg>
        </button>
        <button
          class="btn-icon-link release-link-action"
          :disabled="isUpdating"
          :title="t('release.open_link')"
          @click="handleGoRelease(release)"
        >
          <svg><use href="/icons.svg#link-icon" /></svg>
        </button>
        <time class="release-date" :datetime="release.published_at" :title="t('release.published_at', formatDate(release.published_at))">
          <span class="release-date-full">{{ t('release.published_at', formatDate(release.published_at)) }}</span>
          <span class="release-date-mid">{{ formatDateNoSeconds(release.published_at) }}</span>
          <span class="release-date-short">{{ formatDateShort(release.published_at) }}</span>
        </time>
      </div>
    </div>

    <ReleaseVideoCardBody
      v-if="isYoutube"
      :title="releaseDisplayTitle(release)"
      :preview-content="previewContent"
      :thumb-src="youtubeThumb"
      :duration="youtubeDuration"
      :is-live="youtubeIsLive"
      :view-text="youtubeViewText"
      :view-title="youtubeViewTitle"
      :can-open-detail="canOpenDetail"
      :is-updating="isUpdating"
      @open-link="handleGoRelease(release)"
      @cover-context-menu="handleCardContextMenu($event, true)"
      @open-detail="openDetail"
    />

    <ReleaseStandardCardBody
      v-else
      :card-title="cardTitle"
      :preview-kind="previewKind"
      :preview-content="previewContent"
      :summary-display="summaryDisplay"
      :summary-has-third-line="summaryHasThirdLine"
      :translating="translating"
      :can-open-detail="canOpenDetail"
      :bind-summary-text-el="bindSummaryTextEl"
      @summary-enter="handleSummaryEnter"
      @summary-move="handleSummaryMove"
      @summary-leave="hideSummaryTooltip"
      @summary-focus="handleSummaryFocus"
      @summary-blur="hideSummaryTooltip"
      @open-detail="openDetail"
    />

    <div
      v-if="bodyHitSnippet && canOpenDetail"
      class="release-hit-snippet"
      :title="t('release.read_full')"
      @click="openDetail"
    >
      <svg class="release-hit-snippet-icon"><use href="/icons.svg#search-icon" /></svg>
      <span class="release-hit-snippet-label">{{ t('release.search_hit_body') }}</span>
      <span class="release-hit-snippet-text">
        <template v-for="(seg, i) in bodyHitSnippet" :key="i"><mark v-if="seg.hit" class="search-hit">{{ seg.text }}</mark><template v-else>{{ seg.text }}</template></template>
      </span>
    </div>
  </div>

  <ImageLightbox
    v-if="coverLightbox"
    :src="coverLightbox.src"
    :original-url="coverLightbox.originalUrl"
    @close="coverLightbox = null"
  />

  <BaseTooltip
    :visible="summaryTooltip !== null"
    :x="summaryTooltip?.x"
    :y="summaryTooltip?.y"
    :max-width="520"
    tooltip-class="release-summary-tooltip"
    :text="summaryTooltip?.text ?? ''"
  />

  <BaseTooltip
    :visible="Boolean(hfHoverTooltip?.visible && hfTooltip)"
    :x="hfHoverTooltip?.x"
    :y="hfHoverTooltip?.y"
    :max-width="520"
    tooltip-class="release-summary-tooltip release-hf-tooltip"
    :text="hfTooltip ?? ''"
  />
</template>

<style scoped>
.release-item {
  position: relative;
  padding: 12px 14px;
  background: var(--surface);
  border-radius: var(--radius);
  border: 1px solid var(--border);
  box-shadow: var(--shadow-card);
  transition: background-color var(--dur-hover) var(--ease-out);
  container-type: inline-size;
  content-visibility: auto;
  contain-intrinsic-size: auto 116px;
}

.release-item:hover {
  background: var(--hover-surface);
}

.release-item.is-unread::before {
  content: '';
  position: absolute;
  left: 0;
  top: 7px;
  bottom: 7px;
  width: 3px;
  border-radius: 0 var(--radius-xs) var(--radius-xs) 0;
  background: var(--primary);
}

.release-item.is-read .release-repo:not(.release-repo-yt) {
  color: var(--text-secondary);
  font-weight: 500;
}

.release-item.release-highlight {
  border-color: var(--primary);
  box-shadow: 0 0 0 3px color-mix(in srgb, var(--primary) 25%, transparent);
  animation: release-focus-pulse 1.2s ease-out 2;
}

.release-item.release-selected {
  border-color: var(--primary);
  box-shadow: 0 0 0 3px color-mix(in srgb, var(--primary) 25%, transparent);
}

.release-item.release-checked {
  background: var(--primary-soft-bg);
  border-color: var(--primary-soft-border);
}

.release-item.release-checked:hover {
  background: var(--primary-soft-bg);
}

.release-select-box {
  display: inline-flex;
  align-items: center;
  justify-content: center;
  flex-shrink: 0;
  cursor: pointer;
  padding: 2px;
  margin-left: -2px;
}

@keyframes release-focus-pulse {
  0%, 100% { box-shadow: 0 0 0 3px color-mix(in srgb, var(--primary) 25%, transparent); }
  50% { box-shadow: 0 0 0 6px color-mix(in srgb, var(--primary) 45%, transparent); }
}

.release-header {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 8px;
  min-width: 0;
  margin-bottom: 6px;
}

.release-header-right {
  display: flex;
  align-items: center;
  gap: 6px;
  flex-shrink: 0;
}

.release-heading {
  display: flex;
  align-items: center;
  gap: 6px;
  min-width: 0;
  flex: 1;
}

.release-source-badge {
  display: inline-flex;
  align-items: center;
  justify-content: center;
  flex-shrink: 0;
  width: 16px;
  height: 16px;
  border-radius: 50%;
}

.release-source-badge svg {
  width: 11px;
  height: 11px;
}

.release-source-badge.github {
  background: #181717;
  color: #ffffff;
}

.release-source-badge.huggingface {
  background: #ffffff;
  color: #ffd21e;
  border: 1px solid var(--border);
}

.release-source-badge.youtube {
  background: #ff0000;
  color: #ffffff;
}

.release-source-badge.bilibili {
  background: #fb7299;
  color: #ffffff;
}

.release-repo {
  font-size: var(--fs-body);
  font-weight: 600;
  color: var(--text);
  min-width: 0;
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
}

.release-tag {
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

.is-prerelease .release-tag:not(.release-tag-hf) {
  background: var(--neutral-soft-bg);
  border: 1px dashed var(--border-strong);
  color: var(--neutral-soft-text);
}

.release-repo-yt {
  color: var(--text-muted);
  font-weight: 500;
}

.release-date {
  font-size: var(--fs-meta);
  color: var(--text-muted);
  white-space: nowrap;
}

.release-date-mid,
.release-date-short {
  display: none;
}

@container (max-width: 709px) {
  .release-date-full { display: none; }
  .release-date-mid { display: inline; }
}

@container (max-width: 619px) {
  .release-date-mid { display: none; }
  .release-date-short { display: inline; }
}

.release-tag-hf {
  cursor: help;
  font-family: inherit;
  font-size: var(--fs-body);
  padding: 0;
  background: transparent;
  border: none;
  color: var(--primary);
  text-decoration: underline dotted var(--primary-soft-border);
}

:global(.release-summary-tooltip) {
  padding: 8px 12px;
  font-size: var(--fs-body);
  line-height: 1.6;
  box-shadow: var(--shadow-lg);
  white-space: pre-wrap;
}

:global(.release-hf-tooltip) {
  white-space: nowrap;
}

@media (hover: hover) {
  .release-item .release-snooze-btn,
  .release-item :deep(.release-expand-btn) {
    opacity: 0;
    pointer-events: none;
    transition: opacity var(--dur-hover) var(--ease-out) var(--delay-hover-out);
  }

  .release-item:hover .release-snooze-btn,
  .release-item:hover :deep(.release-expand-btn),
  .release-item:has(:focus-visible) .release-snooze-btn,
  .release-item:has(:focus-visible) :deep(.release-expand-btn) {
    opacity: 1;
    pointer-events: auto;
    transition: opacity var(--dur-hover) var(--ease-out);
  }

  body:has(.release-item:hover) .release-item:not(:hover) .release-snooze-btn,
  body:has(.release-item:hover) .release-item:not(:hover) :deep(.release-expand-btn) {
    transition: opacity calc(var(--dur-hover) / 2) var(--ease-out);
  }
}

.release-item .btn-sm:hover,
.release-item :deep(.btn-sm:hover) {
  background: var(--hover-surface-nested);
}

.release-status-meta {
  font-size: var(--fs-meta);
  color: var(--text-muted);
}

.release-link-action {
  width: 28px;
  height: 28px;
  margin: 0;
  border-radius: var(--radius);
}

.release-flag-chip {
  display: inline-flex;
  align-items: center;
  flex-shrink: 0;
}

.release-flag-chip svg {
  width: 13px;
  height: 13px;
}

.release-flag-action svg {
  width: 16px;
  height: 16px;
  color: var(--text-muted);
}

.release-flag-action.flagged svg {
  color: inherit;
}

.release-link-action svg {
  width: 16px;
  height: 16px;
}

.release-link-action:hover {
  background: var(--hover-surface-nested);
}

.release-hit-snippet {
  display: flex;
  align-items: center;
  gap: 6px;
  margin-top: 6px;
  padding: 4px 8px;
  background: var(--bg-subtle);
  border-radius: var(--radius-sm);
  font-size: var(--fs-meta);
  color: var(--text-muted);
  line-height: 1.5;
  cursor: pointer;
  transition: background var(--dur-hover) var(--ease-out);
}

.release-hit-snippet:hover {
  background: var(--hover-surface-nested);
}

.release-hit-snippet-icon {
  width: 12px;
  height: 12px;
  flex-shrink: 0;
}

.release-hit-snippet-label {
  flex-shrink: 0;
  font-weight: 600;
}

.release-hit-snippet-text {
  min-width: 0;
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
}
</style>
