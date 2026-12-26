import { watch, onScopeDispose, type Ref } from 'vue'
import {
  isTransientUiInvalidated,
  registerCloser,
  registerOverlayActive,
  unregisterCloser,
} from './contextMenuBus'

export interface UseDropdownOptions<T> {
  /** 下拉组共享的打开状态：如 ref<'status'|'source'|null>、ref<boolean> 或 ref<number|null> */
  openState: Ref<T>
  /** 该下拉组"全部关闭"时的取值（如 null / false） */
  closedKey: T
  /** 是否支持鼠标悬停展开（筛选类下拉用 true，点击式下拉用 false） */
  hoverOpen?: boolean
  /** 移出触发区后延迟关闭的毫秒数 */
  closeDelay?: number
  /** 触发区与下拉面板的共同容器：传入后打开期间自动监听点击外部关闭 */
  containerRef?: Ref<HTMLElement | null>
}

/**
 * 下拉/菜单的通用交互逻辑，统一 SourceTab / ReleaseSearchBar / LogTab / ReleaseCalendar 四处实现：
 * - hoverOpen=true 时为纯 hover 模式：移入展开、移出延迟关闭（点击触发按钮可开关，但不锁定 hover 离开关闭）
 * - 打开期间自动监听 document 级 Escape 与（可选 containerRef）点击外部关闭
 * - 接入全局覆盖层总线（Esc 拦截）与瞬态清理总线（窗口失焦/切窗/右键菜单打开时自动收起）
 * - 触发按钮键盘：Enter/Space/ArrowDown 打开，Escape 关闭；面板键盘：ArrowUp/Down 循环移动焦点
 * - 打开时自动聚焦面板内第一个可用选项（面板需带 role="menu" 或位于触发元素父级下）
 * 共享 openState 即天然互斥：同组多个下拉（如漏斗/状态/视图）只有一个能打开。
 */
export function useDropdown<T>(options: UseDropdownOptions<T>) {
  const { openState, closedKey, hoverOpen = true, closeDelay = 120, containerRef } = options

  let hoverTimer: ReturnType<typeof setTimeout> | null = null
  let lastTriggerEl: HTMLElement | null = null
  let docListening = false

  function clearHoverTimer() {
    if (hoverTimer) {
      clearTimeout(hoverTimer)
      hoverTimer = null
    }
  }

  function close() {
    clearHoverTimer()
    openState.value = closedKey
  }

  function handleDocumentClick(e: MouseEvent) {
    if (openState.value === closedKey) return
    const container = containerRef?.value
    if (container && container.contains(e.target as Node)) return
    close()
  }

  function handleDocumentKeydown(e: KeyboardEvent) {
    if (e.key !== 'Escape' || e.defaultPrevented || e.isComposing) return
    if (openState.value === closedKey) return
    e.preventDefault()
    const triggerToFocus = lastTriggerEl
    close()
    // 仅当焦点仍在当前容器内时归还触发按钮焦点，避免 hover 态按 Esc 抢走外部输入框焦点
    if (triggerToFocus && (!containerRef?.value || containerRef.value.contains(document.activeElement))) {
      triggerToFocus.focus()
    }
  }

  function attachDocListeners() {
    if (docListening) return
    docListening = true
    if (containerRef) document.addEventListener('click', handleDocumentClick, true)
    document.addEventListener('keydown', handleDocumentKeydown)
  }

  function detachDocListeners() {
    if (!docListening) return
    docListening = false
    if (containerRef) document.removeEventListener('click', handleDocumentClick, true)
    document.removeEventListener('keydown', handleDocumentKeydown)
  }

  // 打开期间向覆盖层总线注册：下拉打开时 Esc 应优先关闭下拉而非最小化到托盘；
  // 同时注册到瞬态清理总线：窗口失焦/隐藏或右键菜单弹出时一并收起，避免下拉残留。
  const unregisterOverlay = registerOverlayActive(() => openState.value !== closedKey)
  registerCloser(close)

  watch(
    openState,
    (val) => {
      if (val !== closedKey) {
        attachDocListeners()
      } else {
        detachDocListeners()
        clearHoverTimer()
        lastTriggerEl = null
      }
    },
    { immediate: true },
  )

  /** 打开时聚焦面板内第一个可用选项；从触发元素就近定位，避免全局选择器误中其他实例 */
  function focusFirstItem(el: HTMLElement) {
    const panel = el.parentElement?.querySelector('[role="menu"]') as HTMLElement | null
    if (!panel) return
    const enabled = panel.querySelector('button:not(:disabled)') as HTMLButtonElement | null
    const any = panel.querySelector('button') as HTMLButtonElement | null
    ;(enabled ?? any)?.focus()
  }

  // openState 同步更新后，v-if 包裹的面板要到下一帧才渲染。
  // 聚焦必须等 DOM 更新后再执行；el 提前捕获，
  // 因为事件回调结束后 currentTarget 会变为 null。
  function deferFocus(el: HTMLElement) {
    const run = () => focusFirstItem(el)
    if (typeof requestAnimationFrame === 'function') requestAnimationFrame(run)
    else setTimeout(run, 0)
  }

  function hoverEnter(key: T) {
    if (!hoverOpen || isTransientUiInvalidated()) return
    clearHoverTimer()
    openState.value = key
  }

  function hoverLeave() {
    if (!hoverOpen) return
    clearHoverTimer()
    hoverTimer = setTimeout(() => {
      openState.value = closedKey
      hoverTimer = null
    }, closeDelay)
  }

  function toggle(e: MouseEvent, key: T) {
    const el = e.currentTarget as HTMLElement
    clearHoverTimer()
    if (openState.value === key) {
      openState.value = closedKey
    } else {
      lastTriggerEl = el
      openState.value = key
      deferFocus(el)
    }
  }

  function handleTriggerKeydown(e: KeyboardEvent, key: T) {
    const el = e.currentTarget as HTMLElement
    if (e.key === 'Escape') {
      if (openState.value === key) close()
      return
    }
    if (e.key === 'Enter' || e.key === ' ' || e.key === 'ArrowDown') {
      e.preventDefault()
      clearHoverTimer()
      if (openState.value !== key) {
        lastTriggerEl = el
        openState.value = key
        deferFocus(el)
      }
    }
  }

  function handleDropdownKeydown(e: KeyboardEvent) {
    const target = e.target as HTMLElement
    if (!target || target.tagName !== 'BUTTON') return
    const dropdown = target.closest('[role="menu"]') as HTMLElement | null
    if (!dropdown) return
    const buttons = Array.from(dropdown.querySelectorAll('button')) as HTMLButtonElement[]
    const index = buttons.indexOf(target as HTMLButtonElement)
    if (index < 0) return
    if (e.key === 'ArrowDown') {
      e.preventDefault()
      buttons[(index + 1) % buttons.length].focus()
    } else if (e.key === 'ArrowUp') {
      e.preventDefault()
      buttons[(index - 1 + buttons.length) % buttons.length].focus()
    } else if (e.key === 'Escape') {
      e.preventDefault()
      const triggerToFocus = lastTriggerEl
      close()
      triggerToFocus?.focus()
    }
  }

  onScopeDispose(() => {
    detachDocListeners()
    clearHoverTimer()
    unregisterCloser(close)
    unregisterOverlay()
    lastTriggerEl = null
  })

  return { toggle, close, hoverEnter, hoverLeave, handleTriggerKeydown, handleDropdownKeydown }
}
