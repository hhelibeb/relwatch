import { getCurrentWindow } from '@tauri-apps/api/window'

type ResolvedTheme = 'dark' | 'light' | 'paper'

export interface ApplyThemeOptions {
  /** 是否同步原生窗口主题（默认 true）；响应系统主题变更回调时传 false 避免重复 IPC */
  syncNative?: boolean
}

// 托盘菜单窗口按最小权限配置（tray-menu.json 仅含 core:default，无 set_theme 权限），
// 跳过原生窗口主题同步，避免每次弹出托盘菜单触发无意义的 ACL 拒绝 IPC。
const SKIP_NATIVE_THEME_WINDOW_LABELS = new Set(['tray-menu'])

// 记录最近一次通过 applyTheme 应用的原始主题（含设置页悬停预览与未保存草稿）。
// Windows 下 win.setTheme() 会同步修改 WebView2 PreferredColorScheme 并触发
// matchMedia('(prefers-color-scheme: dark)').onchange；watchSystemTheme 须据此判断
// 当前实际处于 system 模式时才响应，防止把未保存的夜间/白天预览反噬重置回系统主题。
let activeTheme: string | null = null

export function getActiveTheme(): string | null {
  return activeTheme
}

function resolveTheme(theme: string): ResolvedTheme {
  if (theme === 'dark') return 'dark'
  if (theme === 'light') return 'light'
  if (theme === 'paper') return 'paper'
  const prefersDark = window.matchMedia('(prefers-color-scheme: dark)').matches
  return prefersDark ? 'dark' : 'light'
}

function applyDomTheme(resolved: ResolvedTheme): void {
  const root = document.documentElement
  root.dataset.theme = resolved

  if (window.__RELWATCH_WINDOW_BACKDROP__ === 'mica' && resolved !== 'paper') {
    root.dataset.backdrop = 'mica'
  } else {
    delete root.dataset.backdrop
  }
}

function syncNativeWindowTheme(theme: string): void {
  try {
    const win = getCurrentWindow()
    if (typeof win.label === 'string' && SKIP_NATIVE_THEME_WINDOW_LABELS.has(win.label)) {
      return
    }
    if (typeof win.setTheme === 'function') {
      // 与 Rust 侧 window_theme_from_setting 保持一致：
      // system 传 null 交由系统原生跟随；dark / light / paper 显式同步深浅色。
      const nativeTheme = theme === 'dark'
        ? 'dark'
        : theme === 'light' || theme === 'paper'
          ? 'light'
          : null
      const pending = win.setTheme(nativeTheme)
      if (nativeTheme === null) {
        // 从显式 dark/light 切回 system 时，同步读取的 matchMedia 可能仍残留上一次 setTheme 的值；
        // 待 setTheme(null) 恢复系统跟随后再核对一次 DOM 主题。
        void pending
          .then(() => {
            if (activeTheme === theme) {
              applyDomTheme(resolveTheme(theme))
            }
          })
          .catch(() => {})
      } else {
        void pending.catch(() => {})
      }
    }
  } catch {
    // 非 Tauri 环境或单元测试未注入窗口对象时忽略
  }
}

/**
 * 主题应用单例：`dark` / `light` / `paper` / `system`（跟随系统 prefers-color-scheme）。
 *
 * 主题判定只有这一份实现：App.vue 启动/重载与 SettingsTab 选中、预览、恢复都调这里。
 * 同时负责联动 Windows 11 Mica 标题栏材质：仅在 `light`/`dark` 下启用，`paper` 暖纸主题自动降级回纯色。
 */
export function applyTheme(theme: string, options?: ApplyThemeOptions): void {
  activeTheme = theme
  applyDomTheme(resolveTheme(theme))
  if (options?.syncNative !== false) {
    syncNativeWindowTheme(theme)
  }
}
