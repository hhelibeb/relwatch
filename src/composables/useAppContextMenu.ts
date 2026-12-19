import { shallowRef } from 'vue'
import { t } from '../i18n'
import { FLAG_ITEMS } from '../utils/releaseFlag'
import { closeAllContextMenus, registerCloser } from './contextMenuBus'

export type AppMenuItem =
  | { type: 'separator' }
  | {
      type: 'header'
      id?: string
      text: string
    }
  | {
      type?: 'item'
      id: string
      text: string
      enabled?: boolean
      accelerator?: string
      iconHref?: string
      iconColor?: string
      danger?: boolean
      action: () => void | Promise<void>
    }
  | {
      type: 'check'
      id: string
      text: string
      checked: boolean
      enabled?: boolean
      accelerator?: string
      iconHref?: string
      iconColor?: string
      action: () => void | Promise<void>
    }
  | {
      type: 'submenu'
      id?: string
      text: string
      enabled?: boolean
      iconHref?: string
      iconColor?: string
      items: AppMenuItem[]
    }

export interface MenuAnchorPosition {
  x: number
  y: number
  /** 按钮锚定模式下的上边界：下方空间不足时向上翻转到按钮上方。 */
  anchorTop?: number
  /** 按钮锚定模式下的右边界：用于与按钮右缘对齐。 */
  anchorRight?: number
  /** 按钮锚定模式下是否优先右对齐按钮。 */
  alignRight?: boolean
}

export interface AppMenuPopupOptions {
  /** 弹出坐标或按钮锚点；省略时默认取 (0, 0)。 */
  position?: MenuAnchorPosition
  /** 关闭菜单后归还焦点的元素（键盘触发场景）。 */
  returnFocusEl?: HTMLElement | null
  /** 触发按钮元素：再次点击同一触发器时执行 toggle 关闭而非重开。 */
  toggleEl?: HTMLElement | null
}

export interface ActiveAppMenuState {
  id: number
  items: AppMenuItem[]
  position: MenuAnchorPosition
  returnFocusEl: HTMLElement | null
  toggleEl: HTMLElement | null
}

/** 全局单活上下文菜单状态，由 App.vue 根部的 AppContextMenu.vue 消费渲染。 */
export const activeAppMenu = shallowRef<ActiveAppMenuState | null>(null)

let popupSeq = 0
let closingForReopen = false

/**
 * 清洗菜单项列表：递归清理空子菜单、连续分隔线与首尾分隔线，
 * 避免动态开关（如 agentEnabled / aiEnabled）过滤部分项后残留多余分隔线。
 */
export function normalizeMenuItems(items: AppMenuItem[]): AppMenuItem[] {
  const result: AppMenuItem[] = []
  for (const item of items) {
    if (item.type === 'separator') {
      if (result.length > 0 && result[result.length - 1].type !== 'separator') {
        result.push(item)
      }
      continue
    }
    if (item.type === 'submenu') {
      const children = normalizeMenuItems(item.items)
      if (children.length === 0) continue
      result.push({ ...item, items: children })
      continue
    }
    result.push(item)
  }
  while (result.length > 0 && result[result.length - 1].type === 'separator') {
    result.pop()
  }
  return result
}

/** 将 `CmdOrCtrl+X` 格式化为当前平台可读快捷键文本（Windows/Linux 显示 `Ctrl+X`，macOS 显示 `⌘X`）。 */
export function formatAccelerator(accelerator?: string): string {
  if (!accelerator) return ''
  const isMac = typeof navigator !== 'undefined' && /mac/i.test(navigator.platform || navigator.userAgent)
  if (isMac) {
    return accelerator
      .replace(/CmdOrCtrl\+/gi, '⌘')
      .replace(/Shift\+/gi, '⇧')
      .replace(/Alt\+/gi, '⌥')
  }
  return accelerator.replace(/CmdOrCtrl\+/gi, 'Ctrl+')
}

/** 关闭当前打开的统一上下文菜单，并在需要时归还键盘焦点。 */
export async function closeActiveContextMenu(opts?: { restoreFocus?: boolean }): Promise<void> {
  const prev = activeAppMenu.value
  if (!prev) return
  activeAppMenu.value = null
  if (opts?.restoreFocus && prev.returnFocusEl && document.contains(prev.returnFocusEl)) {
    prev.returnFocusEl.focus()
  }
}

registerCloser(() => {
  if (closingForReopen) return
  activeAppMenu.value = null
})

/**
 * 弹出全局统一自绘上下文菜单（100% 跟随 RelWatch light/paper/dark 主题与 font_scale）。
 * 当指定 `toggleEl` 且当前已由同一触发元素打开菜单时，执行关闭并返回 `false`。
 */
export async function popupContextMenu(
  items: AppMenuItem[],
  options?: AppMenuPopupOptions,
): Promise<boolean> {
  if (options?.toggleEl && activeAppMenu.value?.toggleEl === options.toggleEl) {
    await closeActiveContextMenu({ restoreFocus: Boolean(options.returnFocusEl) })
    return false
  }

  const normalized = normalizeMenuItems(items)
  if (normalized.length === 0) return false

  closingForReopen = true
  try {
    closeAllContextMenus()
  } finally {
    closingForReopen = false
  }

  activeAppMenu.value = {
    id: ++popupSeq,
    items: normalized,
    position: options?.position ?? { x: 0, y: 0 },
    returnFocusEl: options?.returnFocusEl ?? null,
    toggleEl: options?.toggleEl ?? null,
  }
  return true
}

/**
 * 从鼠标 / 键盘事件推导菜单弹出位置：
 * - 右键菜单（鼠标触发）：取指针坐标 (clientX, clientY)
 * - 按钮点击或键盘唤出（`...` / `⋯` / ArrowDown / Shift+F10 / ContextMenu）：锚定到元素下方并支持右对齐与向上翻转
 */
export function anchorPositionFromEvent(
  e: Event,
  anchorEl?: HTMLElement | null,
  opts?: { alignRight?: boolean; preferAnchor?: boolean },
): MenuAnchorPosition | undefined {
  const isKeyboard = e instanceof KeyboardEvent || (e instanceof MouseEvent && e.detail === 0 && e.type !== 'contextmenu')
  const isMouseContextMenu =
    e instanceof MouseEvent
    && e.type === 'contextmenu'
    && !(e.clientX === 0 && e.clientY === 0)

  if (isMouseContextMenu && !opts?.preferAnchor) {
    return { x: e.clientX, y: e.clientY }
  }

  const target = anchorEl ?? (e.currentTarget instanceof HTMLElement ? e.currentTarget : null)
  if ((isKeyboard || opts?.preferAnchor || e.type === 'click') && target) {
    const rect = target.getBoundingClientRect()
    return {
      x: rect.left,
      y: rect.bottom + 4,
      anchorTop: rect.top - 4,
      anchorRight: rect.right,
      alignRight: opts?.alignRight ?? false,
    }
  }

  if (e instanceof MouseEvent) {
    return { x: e.clientX, y: e.clientY }
  }
  return undefined
}

/** 构造版本旗标子菜单项（含彩色旗标图标与当前勾选态）。 */
export function buildFlagMenuItems(
  currentFlag: number | null,
  onPick: (flag: number) => void | Promise<void>,
  options?: { includeClear?: boolean },
): AppMenuItem[] {
  const items: AppMenuItem[] = FLAG_ITEMS.map((f) =>
    currentFlag !== null
      ? {
          type: 'check',
          id: `flag-${f.value}`,
          text: t(f.labelKey),
          checked: currentFlag === f.value,
          iconHref: '/icons.svg#flag-tag-icon',
          iconColor: f.color,
          action: () => onPick(f.value),
        }
      : {
          id: `flag-${f.value}`,
          text: t(f.labelKey),
          iconHref: '/icons.svg#flag-tag-icon',
          iconColor: f.color,
          action: () => onPick(f.value),
        },
  )
  const shouldIncludeClear = options?.includeClear ?? (currentFlag === null || currentFlag > 0)
  if (shouldIncludeClear) {
    items.push({ type: 'separator' })
    items.push({
      id: 'flag-clear',
      text: t('release.flag_clear'),
      action: () => onPick(0),
    })
  }
  return items
}
