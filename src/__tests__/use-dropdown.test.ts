import { describe, it, expect, vi, beforeEach, afterEach } from 'vitest'
import { effectScope, nextTick, ref } from 'vue'
import { useDropdown } from '../composables/useDropdown'
import {
  closeAllContextMenus,
  endTransientUiInvalidation,
  invalidateTransientUi,
} from '../composables/contextMenuBus'

beforeEach(() => {
  endTransientUiInvalidation()
})

afterEach(() => {
  endTransientUiInvalidation()
  vi.useRealTimers()
  document.body.innerHTML = ''
})

describe('useDropdown', () => {
  it('连续两次 hoverLeave 不会残留前一个定时器（重新进入后保持展开）', () => {
    vi.useFakeTimers()
    const scope = effectScope()
    const openState = ref<'status' | null>(null)
    const dd = scope.run(() =>
      useDropdown({ openState, closedKey: null, hoverOpen: true, closeDelay: 120 }),
    )!

    dd.hoverEnter('status')
    expect(openState.value).toBe('status')

    // 模拟面板与外层容器先后触发 mouseleave，再于 120ms 内移回
    dd.hoverLeave()
    vi.advanceTimersByTime(60)
    dd.hoverLeave()
    vi.advanceTimersByTime(30)
    dd.hoverEnter('status')

    // 若前一个定时器未清除，此处（60 + 30 + 40 = 130ms）会被误关闭
    vi.advanceTimersByTime(200)
    expect(openState.value).toBe('status')

    scope.stop()
  })

  it('瞬态 UI 失效期间收起已打开下拉，且忽略重放的 hoverEnter', () => {
    const scope = effectScope()
    const openState = ref<'status' | null>(null)
    const dd = scope.run(() =>
      useDropdown({ openState, closedKey: null, hoverOpen: true }),
    )!

    dd.hoverEnter('status')
    expect(openState.value).toBe('status')

    invalidateTransientUi()
    expect(openState.value).toBeNull()

    // 窗口恢复前的重放 hover 不应重新展开
    dd.hoverEnter('status')
    expect(openState.value).toBeNull()

    endTransientUiInvalidation()
    dd.hoverEnter('status')
    expect(openState.value).toBe('status')

    scope.stop()
  })

  it('右键菜单总线 closeAllContextMenus 会收起打开中的下拉', () => {
    const scope = effectScope()
    const openState = ref<boolean>(false)
    const dd = scope.run(() =>
      useDropdown({ openState, closedKey: false, hoverOpen: true }),
    )!

    dd.hoverEnter(true)
    expect(openState.value).toBe(true)

    closeAllContextMenus()
    expect(openState.value).toBe(false)

    scope.stop()
  })

  it('传入 containerRef 时点击容器外关闭，点击容器内保持打开', async () => {
    const container = document.createElement('div')
    const innerBtn = document.createElement('button')
    const outsideBtn = document.createElement('button')
    container.appendChild(innerBtn)
    document.body.append(container, outsideBtn)

    const scope = effectScope()
    const openState = ref<boolean>(false)
    const containerRef = ref<HTMLElement | null>(container)
    const dd = scope.run(() =>
      useDropdown({ openState, closedKey: false, hoverOpen: false, containerRef }),
    )!

    dd.toggle({ currentTarget: innerBtn } as unknown as MouseEvent, true)
    await nextTick()
    expect(openState.value).toBe(true)

    // 点击容器内（含非按钮区域）不关闭
    container.click()
    await nextTick()
    expect(openState.value).toBe(true)

    // 即使外部按钮 stopPropagation，捕获期仍能收到点击并关闭
    outsideBtn.addEventListener('click', (e) => e.stopPropagation())
    outsideBtn.click()
    await nextTick()
    expect(openState.value).toBe(false)

    scope.stop()
  })

  it('hover 展开时按 document 级 Escape 关闭，不抢走外部输入框焦点', async () => {
    const input = document.createElement('input')
    const container = document.createElement('div')
    const trigger = document.createElement('button')
    container.appendChild(trigger)
    document.body.append(input, container)
    input.focus()

    const scope = effectScope()
    const openState = ref<'status' | null>(null)
    const containerRef = ref<HTMLElement | null>(container)
    const dd = scope.run(() =>
      useDropdown({ openState, closedKey: null, hoverOpen: true, containerRef }),
    )!

    dd.hoverEnter('status')
    await nextTick()
    expect(openState.value).toBe('status')

    document.dispatchEvent(new KeyboardEvent('keydown', { key: 'Escape', bubbles: true }))
    await nextTick()
    expect(openState.value).toBeNull()
    expect(document.activeElement).toBe(input)

    scope.stop()
  })
})
