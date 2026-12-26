<script setup lang="ts">
import { computed, onMounted, onUnmounted, ref } from 'vue'
import { getCurrentWindow } from '@tauri-apps/api/window'
import type { UnlistenFn } from '@tauri-apps/api/event'
import { t } from '../../i18n'
import { anchorPositionFromEvent, popupContextMenu } from '../../composables/useAppContextMenu'

type ResizeDirection = Parameters<ReturnType<typeof getCurrentWindow>['startResizeDragging']>[0]

const props = withDefaults(
  defineProps<{
    title?: string
    showIcon?: boolean
  }>(),
  {
    title: 'RelWatch',
    showIcon: true,
  },
)

const maximized = ref(false)
const focused = ref(true)
const unlisteners: UnlistenFn[] = []
const recheckTimers = new Set<ReturnType<typeof setTimeout>>()
let resizeRafId: number | null = null
let syncSeq = 0
let disposed = false

// Windows 由 tao 原生 WM_NCHITTEST / WS_THICKFRAME 接管边缘缩放与圆角阴影；
// Linux（尤其 Wayland CSD）无边框后缺少系统缩放热区，仅在该平台补齐边缘拖拽。
const isLinux = computed(() => {
  if (typeof navigator === 'undefined') return false
  const ua = `${navigator.userAgent ?? ''} ${navigator.platform ?? ''}`
  return /linux/i.test(ua) && !/android/i.test(ua)
})

const RESIZE_EDGES: ReadonlyArray<{ dir: ResizeDirection; cls: string }> = [
  { dir: 'North', cls: 'edge-n' },
  { dir: 'South', cls: 'edge-s' },
  { dir: 'East', cls: 'edge-e' },
  { dir: 'West', cls: 'edge-w' },
  { dir: 'NorthEast', cls: 'edge-ne' },
  { dir: 'NorthWest', cls: 'edge-nw' },
  { dir: 'SouthEast', cls: 'edge-se' },
  { dir: 'SouthWest', cls: 'edge-sw' },
]

function safeCurrentWindow() {
  try {
    return getCurrentWindow()
  } catch {
    return null
  }
}

function clearRecheckTimers() {
  for (const timer of recheckTimers) {
    clearTimeout(timer)
  }
  recheckTimers.clear()
}

async function syncMaximized() {
  const win = safeCurrentWindow()
  if (!win || typeof win.isMaximized !== 'function') return
  const seq = ++syncSeq
  try {
    const next = await win.isMaximized()
    if (!disposed && seq === syncSeq) {
      maximized.value = next
    }
  } catch {
    // 非 Tauri 环境或窗口已销毁时忽略
  }
}

// Windows 下 ShowWindow(SW_MAXIMIZE/SW_RESTORE) 异步投递窗口状态消息，
// 紧随 toggleMaximize() 的单次 isMaximized() 可能读到旧值；追加短延时复核确保图标与状态对齐。
function scheduleMaximizedRecheck() {
  clearRecheckTimers()
  for (const delay of [60, 160]) {
    const timer = setTimeout(() => {
      recheckTimers.delete(timer)
      if (!disposed) void syncMaximized()
    }, delay)
    recheckTimers.add(timer)
  }
}

function onViewportResize() {
  if (disposed || resizeRafId !== null) return
  if (typeof requestAnimationFrame === 'function') {
    resizeRafId = requestAnimationFrame(() => {
      resizeRafId = null
      if (!disposed) void syncMaximized()
    })
  } else {
    void syncMaximized()
  }
}

async function handleMinimize() {
  const win = safeCurrentWindow()
  if (!win || typeof win.minimize !== 'function') return
  try {
    await win.minimize()
  } catch {
    // 忽略窗口操作失败
  }
}

async function handleToggleMaximize() {
  const win = safeCurrentWindow()
  if (!win || typeof win.toggleMaximize !== 'function') return
  try {
    await win.toggleMaximize()
    await syncMaximized()
    scheduleMaximizedRecheck()
  } catch {
    // 忽略窗口操作失败
  }
}

async function handleClose() {
  const win = safeCurrentWindow()
  if (!win || typeof win.close !== 'function') return
  try {
    await win.close()
  } catch {
    // 忽略窗口操作失败
  }
}

async function handleResizeDrag(direction: ResizeDirection, e: MouseEvent) {
  if (e.button !== 0 || maximized.value) return
  e.preventDefault()
  const win = safeCurrentWindow()
  if (!win || typeof win.startResizeDragging !== 'function') return
  try {
    await win.startResizeDragging(direction)
  } catch {
    // 忽略不支持边缘拖拽的运行环境
  }
}

function onTitlebarContextMenu(e: MouseEvent) {
  void popupContextMenu(
    [
      {
        id: 'window-minimize',
        text: t('window.minimize'),
        action: () => handleMinimize(),
      },
      {
        id: 'window-toggle-maximize',
        text: maximized.value ? t('window.restore') : t('window.maximize'),
        action: () => handleToggleMaximize(),
      },
      { type: 'separator' },
      {
        id: 'window-close',
        text: t('window.close'),
        accelerator: 'Alt+F4',
        action: () => handleClose(),
      },
    ],
    { position: anchorPositionFromEvent(e) },
  )
}

onMounted(async () => {
  window.addEventListener('resize', onViewportResize)
  unlisteners.push(() => window.removeEventListener('resize', onViewportResize))

  const win = safeCurrentWindow()
  if (!win) return

  await syncMaximized()
  if (disposed) return

  if (typeof win.isFocused === 'function') {
    try {
      const next = await win.isFocused()
      if (!disposed) focused.value = next
    } catch {
      // 忽略焦点查询失败
    }
  }
  if (disposed) return

  const register = async (factory: (() => Promise<UnlistenFn>) | undefined) => {
    if (!factory) return
    try {
      const unlisten = await factory()
      if (disposed) {
        unlisten()
      } else {
        unlisteners.push(unlisten)
      }
    } catch {
      // 忽略监听注册失败
    }
  }

  await Promise.all([
    register(
      typeof win.onResized === 'function'
        ? () => win.onResized(() => {
            void syncMaximized()
            scheduleMaximizedRecheck()
          })
        : undefined,
    ),
    register(
      typeof win.onFocusChanged === 'function'
        ? () => win.onFocusChanged(({ payload }) => {
            if (!disposed) focused.value = payload
          })
        : undefined,
    ),
  ])
})

onUnmounted(() => {
  disposed = true
  clearRecheckTimers()
  if (resizeRafId !== null && typeof cancelAnimationFrame === 'function') {
    cancelAnimationFrame(resizeRafId)
    resizeRafId = null
  }
  for (const unlisten of unlisteners) {
    unlisten()
  }
  unlisteners.length = 0
})
</script>

<template>
  <!-- 拖拽与双击最大化由 Tauri 内置 drag.js 处理 data-tauri-drag-region="deep"，不重复绑定 dblclick -->
  <header
    class="window-titlebar"
    :class="{ 'is-unfocused': !focused, 'is-maximized': maximized }"
    data-tauri-drag-region="deep"
    @contextmenu.prevent.stop="onTitlebarContextMenu"
  >
    <div class="window-titlebar-brand" :title="props.title">
      <img
        v-if="props.showIcon"
        src="/favicon.svg"
        alt=""
        class="window-titlebar-icon"
        draggable="false"
      />
      <span class="window-titlebar-title">{{ props.title }}</span>
    </div>

    <div class="window-titlebar-spacer" aria-hidden="true"></div>

    <div class="window-titlebar-controls" data-tauri-drag-region="false">
      <button
        type="button"
        class="window-control-btn"
        :title="t('window.minimize')"
        :aria-label="t('window.minimize')"
        data-testid="window-minimize-btn"
        @click="handleMinimize"
      >
        <svg class="window-control-icon" viewBox="0 0 10 10" aria-hidden="true">
          <line x1="1" y1="5" x2="9" y2="5" stroke="currentColor" stroke-width="1" />
        </svg>
      </button>

      <button
        type="button"
        class="window-control-btn"
        :title="maximized ? t('window.restore') : t('window.maximize')"
        :aria-label="maximized ? t('window.restore') : t('window.maximize')"
        data-testid="window-maximize-btn"
        @click="handleToggleMaximize"
      >
        <svg v-if="maximized" class="window-control-icon" viewBox="0 0 10 10" aria-hidden="true">
          <path
            d="M3 3V1.5h5.5V7H7"
            fill="none"
            stroke="currentColor"
            stroke-width="1"
          />
          <rect x="1.5" y="3" width="5.5" height="5.5" fill="none" stroke="currentColor" stroke-width="1" />
        </svg>
        <svg v-else class="window-control-icon" viewBox="0 0 10 10" aria-hidden="true">
          <rect x="1.5" y="1.5" width="7" height="7" fill="none" stroke="currentColor" stroke-width="1" />
        </svg>
      </button>

      <button
        type="button"
        class="window-control-btn window-control-close"
        :title="t('window.close')"
        :aria-label="t('window.close')"
        data-testid="window-close-btn"
        @click="handleClose"
      >
        <svg class="window-control-icon" viewBox="0 0 10 10" aria-hidden="true">
          <path d="M1.5 1.5l7 7M8.5 1.5l-7 7" fill="none" stroke="currentColor" stroke-width="1.1" />
        </svg>
      </button>
    </div>
  </header>

  <template v-if="isLinux && !maximized">
    <div
      v-for="edge in RESIZE_EDGES"
      :key="edge.dir"
      class="window-resize-edge"
      :class="edge.cls"
      aria-hidden="true"
      @mousedown="handleResizeDrag(edge.dir, $event)"
    ></div>
  </template>
</template>

<style scoped>
.window-titlebar {
  display: flex;
  align-items: center;
  height: var(--titlebar-height);
  padding-left: 10px;
  background: var(--bg-panel);
  border-bottom: 1px solid var(--border);
  flex-shrink: 0;
  user-select: none;
  -webkit-user-select: none;
  transition: background-color var(--dur-overlay) var(--ease-out), border-color var(--dur-overlay) var(--ease-out);
}

/* Vue scoped CSS 会丢弃 :global(...) 之后的选择器后缀，须将整条后代选择器写在 :global() 内，
   并用 html[...] 提高特异性以稳定覆盖 .window-titlebar[data-v-*]。 */
:global(html[data-backdrop="mica"] .window-titlebar) {
  background: transparent;
}

.window-titlebar-brand {
  display: flex;
  align-items: center;
  gap: 7px;
  min-width: 0;
  max-width: calc(100% - 160px);
}

.window-titlebar-icon {
  width: 15px;
  height: 15px;
  flex-shrink: 0;
  pointer-events: none;
}

.window-titlebar-title {
  font-size: var(--fs-meta);
  font-weight: 500;
  color: var(--text-muted);
  white-space: nowrap;
  overflow: hidden;
  text-overflow: ellipsis;
  pointer-events: none;
  transition: color var(--dur-state) var(--ease-out);
}

.window-titlebar.is-unfocused .window-titlebar-title {
  color: var(--text-faint);
}

.window-titlebar-spacer {
  flex: 1 1 auto;
  height: 100%;
  min-width: 16px;
}

.window-titlebar-controls {
  display: flex;
  align-items: stretch;
  height: 100%;
  flex-shrink: 0;
}

.window-control-btn {
  display: inline-flex;
  align-items: center;
  justify-content: center;
  width: 46px;
  height: 100%;
  border: none;
  border-radius: 0;
  background: transparent;
  color: var(--text-secondary);
  cursor: pointer;
  transition: background-color var(--dur-hover) var(--ease-out), color var(--dur-hover) var(--ease-out);
}

.window-titlebar.is-unfocused .window-control-btn {
  color: var(--text-faint);
}

.window-control-btn:hover {
  background: var(--hover-surface);
  color: var(--text);
}

.window-control-btn:active {
  background: var(--hover-surface-nested);
  color: var(--text);
}

.window-control-btn:focus-visible {
  outline: 2px solid var(--primary);
  outline-offset: -2px;
}

.window-control-close:hover {
  background: var(--danger);
  color: var(--on-ink);
}

.window-control-close:active {
  background: var(--danger-hover);
  color: var(--on-ink);
}

.window-control-icon {
  width: 10px;
  height: 10px;
  pointer-events: none;
}

.window-resize-edge {
  position: fixed;
  z-index: var(--z-sticky);
}

.edge-n {
  top: 0;
  left: 6px;
  right: 6px;
  height: 3px;
  cursor: n-resize;
}

.edge-s {
  bottom: 0;
  left: 6px;
  right: 6px;
  height: 4px;
  cursor: s-resize;
}

.edge-e {
  top: 6px;
  right: 0;
  bottom: 6px;
  width: 4px;
  cursor: e-resize;
}

.edge-w {
  top: 6px;
  left: 0;
  bottom: 6px;
  width: 4px;
  cursor: w-resize;
}

.edge-ne {
  top: 0;
  right: 0;
  width: 6px;
  height: 6px;
  cursor: ne-resize;
}

.edge-nw {
  top: 0;
  left: 0;
  width: 6px;
  height: 6px;
  cursor: nw-resize;
}

.edge-se {
  bottom: 0;
  right: 0;
  width: 6px;
  height: 6px;
  cursor: se-resize;
}

.edge-sw {
  bottom: 0;
  left: 0;
  width: 6px;
  height: 6px;
  cursor: sw-resize;
}
</style>
