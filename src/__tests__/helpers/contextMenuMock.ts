import type { AppMenuItem } from '../../composables/useAppContextMenu'

export type ActionableAppMenuItem = Extract<AppMenuItem, { action: () => void | Promise<void> }>

export type NonSeparatorAppMenuItem = Exclude<AppMenuItem, { type: 'separator' }>

/** 深度查找指定 id 或 text 的非分隔线菜单项（穿透 submenu）。 */
export function findMenuItem(
  items: AppMenuItem[],
  predicate: string | ((item: NonSeparatorAppMenuItem) => boolean),
): NonSeparatorAppMenuItem | undefined {
  const match =
    typeof predicate === 'string'
      ? (item: NonSeparatorAppMenuItem) =>
          ('id' in item && item.id === predicate) || item.text === predicate
      : predicate

  for (const item of items) {
    if (item.type === 'separator') continue
    if (match(item)) return item
    if (item.type === 'submenu') {
      const found = findMenuItem(item.items, match)
      if (found) return found
    }
  }
  return undefined
}

/** 提取某层菜单项的展示文本列表（忽略分隔线）。 */
export function menuLabels(items: AppMenuItem[]): string[] {
  return items
    .filter((item): item is NonSeparatorAppMenuItem => item.type !== 'separator')
    .map((item) => item.text)
}

/** 触发查找到的菜单项的 action。 */
export async function triggerMenuItem(
  items: AppMenuItem[],
  predicate: string | ((item: AppMenuItem) => boolean),
): Promise<void> {
  const found = findMenuItem(items, predicate)
  if (!found || !('action' in found)) {
    throw new Error(`Context menu item not found or not actionable: ${String(predicate)}`)
  }
  await found.action()
}
