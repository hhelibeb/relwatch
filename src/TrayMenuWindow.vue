<script setup lang="ts">
import { computed, nextTick, onMounted, onUnmounted, ref } from 'vue'
import type { UnlistenFn } from '@tauri-apps/api/event'
import { commands, events } from './bindings'
import { t, setLocale } from './i18n'
import { applyTheme } from './composables/useTheme'
import type { AppMenuItem } from './composables/useAppContextMenu'
import AppContextMenuPanel from './components/common/AppContextMenuPanel.vue'

// 透明留白设为 0：窗口边界与菜单可见边界 1:1 贴合，避免周围透明阴影区拦截左/右键点击造成「所见与所操作不一致」
const PANEL_MARGIN_CSS = 0

const fontScale = ref(100)
const menuKey = ref(0)
const shellRef = ref<HTMLElement | null>(null)
const panelWrapRef = ref<HTMLElement | null>(null)

const items = computed<AppMenuItem[]>(() => {
  const list: AppMenuItem[] = [
    {
      id: 'tray_sources',
      text: t('tab.sources'),
      iconHref: '/icons.svg#sources-icon',
      action: () => runAction('tray_sources'),
    },
    {
      id: 'tray_releases',
      text: t('tab.releases'),
      iconHref: '/icons.svg#release-icon',
      action: () => runAction('tray_releases'),
    },
    {
      id: 'tray_settings',
      text: t('tab.settings'),
      iconHref: '/icons.svg#settings-icon',
      action: () => runAction('tray_settings'),
    },
    { type: 'separator' },
    {
      id: 'tray_check_now',
      text: t('app.check_now'),
      iconHref: '/icons.svg#refresh-icon',
      action: () => runAction('tray_check_now'),
    },
  ]
  if (import.meta.env.DEV) {
    list.push(
      { type: 'separator' },
      {
        id: 'tray_test_notification',
        text: t('tray.test_notification'),
        iconHref: '/icons.svg#bell-icon',
        action: () => runAction('tray_test_notification'),
      },
    )
  }
  list.push(
    { type: 'separator' },
    {
      id: 'quit',
      text: t('tray.quit'),
      iconHref: '/icons.svg#close-icon',
      danger: true,
      action: () => runAction('quit'),
    },
  )
  return list
})

const rootMenuPosition = computed(() => ({ x: 0, y: 0 }))

function applyFontScaleToShell(scale: number) {
  // 与主窗口 useFontScale 一致仅做等比缩放（项目字号均为硬编码 px，不再叠改 root font-size）
  const clamped = Math.min(150, Math.max(80, Math.round(scale || 100)))
  if (shellRef.value) {
    shellRef.value.style.setProperty('--tray-menu-font-scale', String(clamped / 100))
  }
}

async function syncAppearance() {
  try {
    const s = await commands.getSettings()
    if (disposed) return
    applyTheme(s.theme)
    setLocale(s.language || 'zh-CN')
    fontScale.value = s.font_scale || 100
    applyFontScaleToShell(fontScale.value)
    menuKey.value += 1
  } catch {
    // 首次读取失败时保留默认主题与文案，仍可正常点击
  }
  if (disposed) return
  await nextTick()
  if (disposed) return
  await reportMenuSize()
}

async function reportMenuSize() {
  await nextTick()
  const panel = panelWrapRef.value?.querySelector('.app-ctx-menu') as HTMLElement | null
  if (!panel) return
  // 用 getBoundingClientRect 取含 CSS zoom 的实际视觉尺寸，与窗口 CSS 像素坐标系一致
  const rect = panel.getBoundingClientRect()
  const w = rect.width + PANEL_MARGIN_CSS * 2
  const h = rect.height + PANEL_MARGIN_CSS * 2
  try {
    await commands.syncTrayMenuSize(Math.ceil(w), Math.ceil(h))
  } catch {
    // 非 Tauri 或窗口已隐藏时忽略
  }
}

async function runAction(id: string) {
  try {
    await commands.runTrayMenuAction(id)
  } catch (err) {
    console.error('[tray-menu] action failed:', id, err)
    void hideMenu()
  }
}

async function hideMenu() {
  try {
    await commands.hideTrayMenuWindow()
  } catch {
    // 窗口可能已隐藏
  }
}

function onGlobalKeydown(e: KeyboardEvent) {
  if (e.key !== 'Escape' || e.isComposing) return
  e.preventDefault()
  e.stopPropagation()
  void hideMenu()
}

// 面板内部 Esc 会 emit closeAll；托盘菜单是独立窗口，根菜单关闭时直接隐藏窗口
function onPanelCloseAll() {
  void hideMenu()
}

let unlisten: UnlistenFn | null = null
let systemThemeMedia: MediaQueryList | null = null
let disposed = false

onMounted(async () => {
  document.documentElement.classList.add('tray-menu-window')
  document.body.classList.add('tray-menu-window')
  window.addEventListener('keydown', onGlobalKeydown, true)
  window.addEventListener('contextmenu', onPreventContextMenu)

  applyFontScaleToShell(fontScale.value)

  // 先注册弹出监听再拉首次设置，避免启动期右键弹出事件丢失
  try {
    const off = await events.trayMenuShow.listen(() => {
      void syncAppearance()
    })
    if (disposed) {
      off()
      return
    }
    unlisten = off
  } catch {
    // 非 Tauri 环境（如浏览器直接预览）忽略事件监听失败
  }
  if (disposed) return

  systemThemeMedia = window.matchMedia('(prefers-color-scheme: dark)')
  systemThemeMedia.addEventListener('change', onSystemThemeChange)

  await syncAppearance()
})

function onSystemThemeChange() {
  void syncAppearance()
}

function onPreventContextMenu(e: Event) {
  e.preventDefault()
}

onUnmounted(() => {
  disposed = true
  document.documentElement.classList.remove('tray-menu-window')
  document.body.classList.remove('tray-menu-window')
  window.removeEventListener('keydown', onGlobalKeydown, true)
  window.removeEventListener('contextmenu', onPreventContextMenu)
  systemThemeMedia?.removeEventListener('change', onSystemThemeChange)
  unlisten?.()
})
</script>

<template>
  <div
    ref="shellRef"
    class="tray-menu-shell"
    :style="{ padding: `${PANEL_MARGIN_CSS}px` }"
    @pointerdown="hideMenu"
    @contextmenu.prevent="hideMenu"
  >
    <div ref="panelWrapRef" class="tray-menu-scaler">
      <AppContextMenuPanel
        :key="menuKey"
        :items="items"
        :position="rootMenuPosition"
        :auto-focus="false"
        @close-all="onPanelCloseAll"
        @close-self="onPanelCloseAll"
      />
    </div>
  </div>
</template>

<style scoped>
.tray-menu-shell {
  width: max-content;
  height: max-content;
  background: transparent;
}

.tray-menu-scaler {
  zoom: var(--tray-menu-font-scale, 1);
}

.tray-menu-scaler :deep(.app-ctx-menu) {
  position: relative !important;
  left: 0 !important;
  top: 0 !important;
  opacity: 1 !important;
  pointer-events: auto !important;
  max-height: none;
  min-width: 180px;
  /* 独立透明窗口不留外阴影透明死区，改用清晰描边区分前景与背景 */
  box-shadow: none;
  border-color: light-dark(rgba(0, 0, 0, 0.14), rgba(255, 255, 255, 0.14));
}
</style>

<style>
html.tray-menu-window,
body.tray-menu-window,
html.tray-menu-window #app,
body.tray-menu-window #app {
  background: transparent !important;
  margin: 0;
  overflow: hidden;
}
</style>
