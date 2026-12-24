<script setup lang="ts">
import { computed, nextTick, onMounted, onUnmounted, ref, watch } from 'vue'
import {
  formatAccelerator,
  type AppMenuItem,
  type MenuAnchorPosition,
} from '../../composables/useAppContextMenu'

defineOptions({ name: 'AppContextMenuPanel' })

const props = withDefaults(
  defineProps<{
    items: AppMenuItem[]
    position: MenuAnchorPosition
    /** 子菜单相对父项的水平翻转参考边界（父项左缘）；仅子菜单传入。 */
    parentLeft?: number
    /** 父级子菜单已向左翻转展开时为 true，本层优先继续向左展开以避免跳回盖住根菜单。 */
    preferLeft?: boolean
    /** 层级深度（0 = 根菜单）。 */
    depth?: number
    /** 打开后自动把键盘焦点落到首个可用项。 */
    autoFocus?: boolean
  }>(),
  {
    parentLeft: undefined,
    preferLeft: false,
    depth: 0,
    autoFocus: false,
  },
)

const emit = defineEmits<{
  closeAll: [restoreFocus: boolean]
  closeSelf: []
}>()

const VIEWPORT_MARGIN = 8
const SUBMENU_CLOSE_DELAY_MS = 120

const panelRef = ref<HTMLElement | null>(null)
const subPanelRef = ref<{ closeDeepestSubmenu: () => boolean } | null>(null)
const left = ref(props.position.x)
const top = ref(props.position.y)
const positioned = ref(false)
const expandedLeft = ref(false)

const openSubIndex = ref<number | null>(null)
const subPosition = ref<MenuAnchorPosition>({ x: 0, y: 0 })
const subParentLeft = ref<number | undefined>(undefined)
const subAutoFocus = ref(false)
let hoverCloseTimer: ReturnType<typeof setTimeout> | null = null

const itemEls = new Map<number, HTMLButtonElement>()
function setItemEl(index: number, el: unknown) {
  if (el instanceof HTMLButtonElement) itemEls.set(index, el)
  else itemEls.delete(index)
}

/** 当前层是否需要左侧 14px 图标/勾选槽位：整层无图标且无无图标 check 项时零多余左留白。 */
const hasLeadingGutter = computed(() =>
  props.items.some((item) => {
    if (item.type === 'separator' || item.type === 'header') return false
    if (item.iconHref) return true
    if (item.type === 'check') return true
    return false
  }),
)

function isItemDisabled(item: AppMenuItem): boolean {
  return item.type === 'separator' || item.type === 'header' || item.enabled === false
}

function isActionableIndex(index: number): boolean {
  const item = props.items[index]
  return Boolean(item && !isItemDisabled(item))
}

function firstActionableIndex(): number {
  return props.items.findIndex((_, i) => isActionableIndex(i))
}

function reposition() {
  const el = panelRef.value
  if (!el) return
  const rect = el.getBoundingClientRect()
  const vw = window.innerWidth
  const vh = window.innerHeight

  let x = props.position.x
  let y = props.position.y

  if (props.depth === 0) {
    if (props.position.alignRight && props.position.anchorRight !== undefined) {
      x = props.position.anchorRight - rect.width
    }
    if (x + rect.width > vw - VIEWPORT_MARGIN) {
      x = props.position.alignRight
        ? vw - rect.width - VIEWPORT_MARGIN
        : Math.max(VIEWPORT_MARGIN, props.position.x - rect.width)
    }
    x = Math.max(VIEWPORT_MARGIN, Math.min(x, Math.max(VIEWPORT_MARGIN, vw - rect.width - VIEWPORT_MARGIN)))

    if (y + rect.height > vh - VIEWPORT_MARGIN) {
      if (props.position.anchorTop !== undefined && props.position.anchorTop - rect.height >= VIEWPORT_MARGIN) {
        y = props.position.anchorTop - rect.height
      } else {
        y = Math.max(VIEWPORT_MARGIN, vh - rect.height - VIEWPORT_MARGIN)
      }
    }
    y = Math.max(VIEWPORT_MARGIN, y)
  } else {
    // 子菜单：默认贴父项右侧展开；若父级已向左翻转则优先继续向左展开，避免三级菜单跳回盖住根菜单
    if (props.preferLeft && props.parentLeft !== undefined) {
      const leftCandidate = props.parentLeft - rect.width + 2
      if (leftCandidate >= VIEWPORT_MARGIN || x + rect.width > vw - VIEWPORT_MARGIN) {
        x = leftCandidate
      }
    } else if (x + rect.width > vw - VIEWPORT_MARGIN && props.parentLeft !== undefined) {
      x = props.parentLeft - rect.width + 2
    }
    x = Math.max(VIEWPORT_MARGIN, Math.min(x, Math.max(VIEWPORT_MARGIN, vw - rect.width - VIEWPORT_MARGIN)))
    expandedLeft.value = props.parentLeft !== undefined && x < props.parentLeft
    if (y + rect.height > vh - VIEWPORT_MARGIN) {
      y = Math.max(VIEWPORT_MARGIN, vh - rect.height - VIEWPORT_MARGIN)
    }
    y = Math.max(VIEWPORT_MARGIN, y)
  }

  left.value = Math.round(x)
  top.value = Math.round(y)
  positioned.value = true
}

function clearHoverTimer() {
  if (hoverCloseTimer) {
    clearTimeout(hoverCloseTimer)
    hoverCloseTimer = null
  }
}

function openSubmenuFor(index: number, focusSub: boolean) {
  clearHoverTimer()
  const item = props.items[index]
  if (!item || item.type !== 'submenu' || item.enabled === false) return
  const btn = itemEls.get(index)
  if (btn) {
    const rect = btn.getBoundingClientRect()
    subPosition.value = { x: rect.right - 2, y: rect.top - 4 }
    subParentLeft.value = rect.left
  }
  subAutoFocus.value = focusSub
  openSubIndex.value = index
}

function onItemMouseEnter(index: number) {
  const item = props.items[index]
  if (!item || isItemDisabled(item)) return
  if (item.type === 'submenu') {
    openSubmenuFor(index, false)
  } else if (openSubIndex.value !== null) {
    // 短暂延时再收起子菜单，允许鼠标斜向移入已展开的子菜单而不被中途滑过的普通项误关
    clearHoverTimer()
    hoverCloseTimer = setTimeout(() => {
      openSubIndex.value = null
      hoverCloseTimer = null
    }, SUBMENU_CLOSE_DELAY_MS)
  }
}

function onSubmenuMouseEnter() {
  clearHoverTimer()
}

function onItemClick(index: number) {
  clearHoverTimer()
  const item = props.items[index]
  if (!item || item.type === 'separator' || item.type === 'header' || item.enabled === false) return
  if (item.type === 'submenu') {
    openSubmenuFor(index, true)
    return
  }
  emit('closeAll', false)
  void Promise.resolve(item.action()).catch((err) => {
    console.error('[app-menu] action failed:', item.id, err)
  })
}

function moveFocus(delta: 1 | -1) {
  const actionable = props.items
    .map((_, i) => i)
    .filter((i) => isActionableIndex(i))
  if (actionable.length === 0) return

  const activeEl = document.activeElement
  const currentPos = actionable.findIndex((i) => itemEls.get(i) === activeEl)
  const nextPos =
    currentPos === -1
      ? delta > 0
        ? 0
        : actionable.length - 1
      : (currentPos + delta + actionable.length) % actionable.length
  const targetIdx = actionable[nextPos]
  itemEls.get(targetIdx)?.focus()
  if (openSubIndex.value !== null && openSubIndex.value !== targetIdx) {
    clearHoverTimer()
    openSubIndex.value = null
  }
}

function activeItemIndex(): number {
  const activeEl = document.activeElement
  for (const [idx, el] of itemEls.entries()) {
    if (el === activeEl) return idx
  }
  return -1
}

function handleKeydown(e: KeyboardEvent) {
  if (e.key === 'ArrowDown') {
    e.preventDefault()
    e.stopPropagation()
    moveFocus(1)
  } else if (e.key === 'ArrowUp') {
    e.preventDefault()
    e.stopPropagation()
    moveFocus(-1)
  } else if (e.key === 'ArrowRight') {
    e.preventDefault()
    e.stopPropagation()
    const idx = activeItemIndex()
    const item = idx >= 0 ? props.items[idx] : undefined
    if (item && item.type === 'submenu' && item.enabled !== false) {
      openSubmenuFor(idx, true)
    }
  } else if (e.key === 'ArrowLeft') {
    e.preventDefault()
    e.stopPropagation()
    if (props.depth > 0) {
      emit('closeSelf')
    }
  } else if (e.key === 'Escape') {
    e.preventDefault()
    e.stopPropagation()
    if (props.depth > 0) emit('closeSelf')
    else emit('closeAll', true)
  } else if (e.key === 'Tab') {
    e.preventDefault()
    e.stopPropagation()
    moveFocus(e.shiftKey ? -1 : 1)
  }
}

function handleChildCloseSelf() {
  clearHoverTimer()
  const prevIdx = openSubIndex.value
  openSubIndex.value = null
  if (prevIdx !== null) {
    void nextTick(() => itemEls.get(prevIdx)?.focus())
  }
}

/** 递归关闭当前最深层展开的子菜单；若无子菜单展开返回 false。 */
function closeDeepestSubmenu(): boolean {
  if (openSubIndex.value === null) return false
  if (subPanelRef.value?.closeDeepestSubmenu()) return true
  handleChildCloseSelf()
  return true
}

defineExpose({ closeDeepestSubmenu })

onMounted(async () => {
  await nextTick()
  reposition()
  if (props.autoFocus) {
    const first = firstActionableIndex()
    if (first >= 0) itemEls.get(first)?.focus()
    else panelRef.value?.focus()
  } else if (props.depth === 0) {
    panelRef.value?.focus({ preventScroll: true })
  }
})

watch(
  () => [props.position.x, props.position.y, props.items] as const,
  async () => {
    clearHoverTimer()
    openSubIndex.value = null
    await nextTick()
    reposition()
  },
)

onUnmounted(() => {
  clearHoverTimer()
})
</script>

<template>
  <div
    ref="panelRef"
    class="app-ctx-menu"
    :class="{ 'is-ready': positioned }"
    role="menu"
    tabindex="-1"
    :style="{ left: `${left}px`, top: `${top}px` }"
    @click.stop
    @pointerdown.stop
    @contextmenu.prevent.stop
    @keydown="handleKeydown"
  >
    <template v-for="(item, index) in items" :key="item.type === 'separator' ? `sep-${index}` : (item.id || `item-${index}`)">
      <div v-if="item.type === 'separator'" class="app-ctx-sep" role="separator" />
      <div v-else-if="item.type === 'header'" class="app-ctx-header" role="presentation">{{ item.text }}</div>
      <button
        v-else
        :ref="(el) => setItemEl(index, el)"
        type="button"
        class="app-ctx-item"
        :class="{
          'is-danger': 'danger' in item && item.danger,
          'is-disabled': item.enabled === false,
          'is-sub-open': openSubIndex === index,
        }"
        :role="item.type === 'check' ? 'menuitemcheckbox' : 'menuitem'"
        :aria-checked="item.type === 'check' ? item.checked : undefined"
        :aria-haspopup="item.type === 'submenu' ? 'menu' : undefined"
        :aria-expanded="item.type === 'submenu' ? openSubIndex === index : undefined"
        :disabled="item.enabled === false"
        tabindex="-1"
        @mouseenter="onItemMouseEnter(index)"
        @click="onItemClick(index)"
      >
        <span v-if="hasLeadingGutter" class="app-ctx-lead" aria-hidden="true">
          <svg
            v-if="item.iconHref"
            class="app-ctx-icon"
            :style="item.iconColor ? { color: item.iconColor } : undefined"
          >
            <use :href="item.iconHref" />
          </svg>
          <svg
            v-else-if="item.type === 'check' && item.checked"
            class="app-ctx-check-icon"
          >
            <use href="/icons.svg#check-icon" />
          </svg>
        </span>
        <span class="app-ctx-label">{{ item.text }}</span>
        <span
          v-if="item.type === 'check' && item.iconHref && item.checked"
          class="app-ctx-tail-check"
          aria-hidden="true"
        >
          <svg><use href="/icons.svg#check-icon" /></svg>
        </span>
        <span
          v-else-if="'accelerator' in item && item.accelerator"
          class="app-ctx-accel"
        >{{ formatAccelerator(item.accelerator) }}</span>
        <span
          v-else-if="item.type === 'submenu'"
          class="app-ctx-arrow"
          aria-hidden="true"
        >
          <svg><use href="/icons.svg#chevron-right-icon" /></svg>
        </span>
      </button>
    </template>

    <AppContextMenuPanel
      v-if="openSubIndex !== null && items[openSubIndex]?.type === 'submenu'"
      ref="subPanelRef"
      :key="openSubIndex"
      :items="(items[openSubIndex] as Extract<AppMenuItem, { type: 'submenu' }>).items"
      :position="subPosition"
      :parent-left="subParentLeft"
      :prefer-left="expandedLeft"
      :depth="depth + 1"
      :auto-focus="subAutoFocus"
      @mouseenter="onSubmenuMouseEnter"
      @close-all="(restore) => emit('closeAll', restore)"
      @close-self="handleChildCloseSelf"
    />
  </div>
</template>

<style scoped>
.app-ctx-menu {
  position: fixed;
  z-index: var(--z-popover-modal);
  min-width: 156px;
  max-width: 280px;
  max-height: calc(100vh - 16px);
  overflow-y: auto;
  padding: 4px;
  background: var(--surface);
  border: 1px solid var(--border);
  border-radius: var(--radius-lg);
  box-shadow: var(--shadow-lg);
  display: flex;
  flex-direction: column;
  gap: 1px;
  outline: none;
  user-select: none;
  -webkit-user-select: none;
}

.app-ctx-menu:not(.is-ready) {
  opacity: 0;
  pointer-events: none;
}

.app-ctx-sep {
  height: 1px;
  margin: 4px 6px;
  background: var(--border);
  flex-shrink: 0;
}

.app-ctx-header {
  color: var(--text-muted);
  font-size: var(--fs-caption);
  font-weight: 600;
  line-height: 1.35;
  padding: 4px 10px;
  white-space: nowrap;
  overflow: hidden;
  text-overflow: ellipsis;
}

.app-ctx-item {
  display: flex;
  align-items: center;
  gap: 8px;
  width: 100%;
  padding: 6px 10px;
  border: none;
  border-radius: var(--radius-sm);
  background: transparent;
  color: var(--text);
  font-family: inherit;
  font-size: var(--fs-body);
  font-weight: 400;
  line-height: 1.35;
  text-align: left;
  cursor: pointer;
  white-space: nowrap;
  transition: background-color var(--dur-hover) var(--ease-out), color var(--dur-hover) var(--ease-out);
}

.app-ctx-item:hover:not(:disabled),
.app-ctx-item:focus-visible:not(:disabled),
.app-ctx-item.is-sub-open:not(:disabled) {
  background: var(--hover-surface);
  outline: none;
}

.app-ctx-item.is-danger {
  color: var(--danger);
}

.app-ctx-item.is-danger:hover:not(:disabled),
.app-ctx-item.is-danger:focus-visible:not(:disabled) {
  background: var(--danger-soft-bg);
}

.app-ctx-item.is-disabled {
  opacity: 0.45;
  cursor: default;
}

.app-ctx-lead {
  display: inline-flex;
  align-items: center;
  justify-content: center;
  width: 14px;
  height: 14px;
  flex-shrink: 0;
  color: var(--text-muted);
}

.app-ctx-item.is-danger .app-ctx-lead {
  color: var(--danger);
}

.app-ctx-icon {
  width: 14px;
  height: 14px;
}

.app-ctx-check-icon {
  width: 13px;
  height: 13px;
  color: var(--primary);
}

.app-ctx-label {
  flex: 1;
  min-width: 0;
  overflow: hidden;
  text-overflow: ellipsis;
}

.app-ctx-accel {
  margin-left: auto;
  padding-left: 18px;
  font-size: var(--fs-caption);
  font-family: var(--mono-font);
  color: var(--text-muted);
  flex-shrink: 0;
}

.app-ctx-tail-check {
  margin-left: auto;
  padding-left: 12px;
  display: inline-flex;
  align-items: center;
  color: var(--primary);
  flex-shrink: 0;
}

.app-ctx-tail-check svg {
  width: 13px;
  height: 13px;
}

.app-ctx-arrow {
  margin-left: auto;
  padding-left: 12px;
  display: inline-flex;
  align-items: center;
  color: var(--text-muted);
  flex-shrink: 0;
}

.app-ctx-arrow svg {
  width: 12px;
  height: 12px;
}
</style>
