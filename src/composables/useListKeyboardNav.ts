import { onMounted, onUnmounted } from 'vue'
import { hasActiveOverlay } from './contextMenuBus'
import { isEditableTarget } from '../utils/dom'
import { track } from './useUsageTracking'

export function useListKeyboardNav(opts: {
  isActive: () => boolean
  onMove: (delta: number) => boolean | void
  onOpenSelected: () => boolean | void
}) {
  function onKeydown(e: KeyboardEvent) {
    if (!opts.isActive() || e.isComposing || e.ctrlKey || e.altKey || e.metaKey) return
    if (hasActiveOverlay()) return
    if (isEditableTarget(e.target)) return
    if (e.key === 'j') {
      e.preventDefault()
      // 忽略长按 repeat 计数，且仅在列表实际发生移动时记一次浏览
      if (opts.onMove(1) && !e.repeat) track('release.nav_move')
    } else if (e.key === 'k') {
      e.preventDefault()
      if (opts.onMove(-1) && !e.repeat) track('release.nav_move')
    } else if (e.key === 'Enter') {
      if (e.repeat) return
      const target = e.target instanceof HTMLElement ? e.target : null
      if (target?.closest('button, a, [role="menu"], [role="menuitem"], [role="button"], [tabindex]:not([tabindex="-1"])')) return
      if (opts.onOpenSelected()) track('release.nav_open')
    }
  }

  onMounted(() => window.addEventListener('keydown', onKeydown))
  onUnmounted(() => window.removeEventListener('keydown', onKeydown))
}
