import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { mount } from '@vue/test-utils'
import { nextTick } from 'vue'
import AppContextMenu from '../components/common/AppContextMenu.vue'
import {
  activeAppMenu,
  anchorPositionFromEvent,
  buildFlagMenuItems,
  closeActiveContextMenu,
  formatAccelerator,
  normalizeMenuItems,
  popupContextMenu,
  type AppMenuItem,
} from '../composables/useAppContextMenu'
import { closeAllContextMenus, hasActiveOverlay } from '../composables/contextMenuBus'
import { t } from '../i18n'

describe('useAppContextMenu & AppContextMenu', () => {
  beforeEach(() => {
    vi.clearAllMocks()
    activeAppMenu.value = null
    document.body.innerHTML = ''
  })

  afterEach(async () => {
    vi.useRealTimers()
    await closeActiveContextMenu()
    document.body.innerHTML = ''
  })

  it('normalizeMenuItems：移除首尾分隔线、连续分隔线与空子菜单', () => {
    const items: AppMenuItem[] = [
      { type: 'separator' },
      { id: 'a', text: 'A', action: () => {} },
      { type: 'separator' },
      { type: 'separator' },
      { type: 'submenu', text: 'Empty', items: [{ type: 'separator' }] },
      {
        type: 'submenu',
        text: 'Sub',
        items: [
          { type: 'separator' },
          { id: 's1', text: 'S1', action: () => {} },
          { type: 'separator' },
        ],
      },
      { type: 'separator' },
    ]
    const normalized = normalizeMenuItems(items)
    expect(normalized).toHaveLength(3)
    expect(normalized[0]).toMatchObject({ id: 'a', text: 'A' })
    expect(normalized[1]).toEqual({ type: 'separator' })
    expect(normalized[2]).toMatchObject({ type: 'submenu', text: 'Sub' })
    if (normalized[2].type === 'submenu') {
      expect(normalized[2].items).toHaveLength(1)
      expect(normalized[2].items[0]).toMatchObject({ id: 's1', text: 'S1' })
    }
  })

  it('popupContextMenu：清洗后为空时不打开菜单', async () => {
    const ok = await popupContextMenu([{ type: 'separator' }])
    expect(ok).toBe(false)
    expect(activeAppMenu.value).toBeNull()
  })

  it('formatAccelerator：将 CmdOrCtrl 格式化为当前平台可读快捷键', () => {
    expect(formatAccelerator('CmdOrCtrl+C')).toMatch(/^(Ctrl\+C|⌘C)$/)
    expect(formatAccelerator(undefined)).toBe('')
  })

  it('anchorPositionFromEvent：右键取鼠标坐标，按钮点击/键盘取元素锚点', () => {
    const btn = document.createElement('button')
    btn.getBoundingClientRect = () => ({
      left: 120,
      bottom: 64,
      top: 40,
      right: 150,
      width: 30,
      height: 24,
      x: 120,
      y: 40,
      toJSON: () => {},
    })

    const ctxEvent = new MouseEvent('contextmenu', { clientX: 210, clientY: 180 })
    expect(anchorPositionFromEvent(ctxEvent, btn)).toEqual({ x: 210, y: 180 })

    const clickAnchor = anchorPositionFromEvent(new MouseEvent('click', { detail: 1 }), btn, { alignRight: true, preferAnchor: true })
    expect(clickAnchor).toEqual({ x: 120, y: 68, anchorTop: 36, anchorRight: 150, alignRight: true })

    const keyEvent = new KeyboardEvent('keydown', { key: 'ArrowDown' })
    expect(anchorPositionFromEvent(keyEvent, btn)).toEqual({ x: 120, y: 68, anchorTop: 36, anchorRight: 150, alignRight: false })
  })

  it('buildFlagMenuItems：带彩色旗标图标与当前勾选态，已标记时附带取消项', () => {
    const onPick = vi.fn()
    const unflagged = buildFlagMenuItems(0, onPick)
    expect(unflagged.every((i) => i.type === 'check' && i.iconHref === '/icons.svg#flag-tag-icon')).toBe(true)
    expect(unflagged.find((i) => 'id' in i && i.id === 'flag-clear')).toBeUndefined()

    const redFlagged = buildFlagMenuItems(1, onPick)
    expect(redFlagged[0]).toMatchObject({ type: 'check', id: 'flag-1', checked: true, iconHref: '/icons.svg#flag-tag-icon' })
    expect(redFlagged[1]).toMatchObject({ type: 'check', id: 'flag-2', checked: false })
    const clearItem = redFlagged[redFlagged.length - 1]
    expect(clearItem).toMatchObject({ id: 'flag-clear', text: t('release.flag_clear') })
    if ('action' in clearItem) clearItem.action()
    expect(onPick).toHaveBeenCalledWith(0)

    const bulk = buildFlagMenuItems(null, onPick)
    expect(bulk[0]).toMatchObject({ id: 'flag-1', iconHref: '/icons.svg#flag-tag-icon' })
    expect(bulk[bulk.length - 1]).toMatchObject({ id: 'flag-clear' })
  })

  it('AppContextMenu 渲染：区分显式 header 与普通禁用项，支持快捷键/危险态/勾选态/级联子菜单', async () => {
    const onCut = vi.fn()
    const onDelete = vi.fn()
    const onSub = vi.fn()

    const wrapper = mount(AppContextMenu, { attachTo: document.body })

    // 1. 纯文本 + 快捷键菜单：无前导图标槽
    await popupContextMenu(
      [
        { id: 'cut', text: '剪切', accelerator: 'CmdOrCtrl+X', action: onCut },
        { id: 'copy', text: '复制', accelerator: 'CmdOrCtrl+C', action: () => {} },
      ],
      { position: { x: 50, y: 60 } },
    )
    await nextTick()
    await nextTick()

    expect(document.body.querySelectorAll('.app-ctx-lead')).toHaveLength(0)
    expect(document.body.querySelector('.app-ctx-accel')?.textContent).toMatch(/Ctrl\+X|⌘X/)
    expect(hasActiveOverlay()).toBe(true)

    // 点击执行并自动关闭
    ;(document.body.querySelectorAll('.app-ctx-item')[0] as HTMLButtonElement).click()
    await nextTick()
    expect(onCut).toHaveBeenCalledTimes(1)
    expect(activeAppMenu.value).toBeNull()

    // 2. 显式 header 与普通禁用项互斥，带图标/危险态/多级子菜单
    await popupContextMenu(
      [
        { type: 'header', id: 'bulk-title', text: '已选 2 项' },
        { type: 'separator' },
        { id: 'disabled-btn', text: '检查中', enabled: false, action: () => {} },
        { type: 'check', id: 'mute', text: '静默', checked: true, action: () => {} },
        {
          type: 'submenu',
          id: 'more',
          text: '源设置',
          iconHref: '/icons.svg#settings-icon',
          items: [{ id: 'sub-1', text: '开启', type: 'check', checked: true, action: onSub }],
        },
        { type: 'separator' },
        { id: 'del', text: '删除', iconHref: '/icons.svg#trash-icon', danger: true, action: onDelete },
      ],
      { position: { x: 80, y: 100 } },
    )
    await nextTick()
    await nextTick()

    const header = document.body.querySelector('.app-ctx-header')
    expect(header?.textContent).toBe('已选 2 项')

    const rootItems = Array.from(document.body.querySelectorAll<HTMLButtonElement>('.app-ctx-menu > .app-ctx-item'))
    expect(rootItems).toHaveLength(4)
    expect(rootItems[0].classList.contains('is-disabled')).toBe(true)
    expect(rootItems[0].classList.contains('is-header')).toBe(false)
    expect(rootItems[3].classList.contains('is-danger')).toBe(true)

    // 悬停子菜单项展开子菜单并点击子项
    rootItems[2].dispatchEvent(new MouseEvent('mouseenter', { bubbles: true }))
    await nextTick()
    await nextTick()

    const menus = document.body.querySelectorAll('.app-ctx-menu')
    expect(menus).toHaveLength(2)
    const subBtn = menus[1].querySelector('.app-ctx-item') as HTMLButtonElement
    expect(subBtn.textContent).toContain('开启')
    subBtn.click()
    await nextTick()
    expect(onSub).toHaveBeenCalledTimes(1)
    expect(activeAppMenu.value).toBeNull()

    wrapper.unmount()
  })

  it('AppContextMenu 交互：Esc 逐级关闭子菜单不穿透、toggleEl 再次点击收起、外部点击与总线关闭', async () => {
    const bubbleEscape = vi.fn()
    window.addEventListener('keydown', bubbleEscape)

    const returnBtn = document.createElement('button')
    document.body.appendChild(returnBtn)
    const focusSpy = vi.spyOn(returnBtn, 'focus')

    const wrapper = mount(AppContextMenu, { attachTo: document.body })

    // 1. 含子菜单时第一次 Esc 仅收起子菜单并聚焦父项，第二次 Esc 关闭整个菜单并归还焦点
    await popupContextMenu(
      [
        {
          type: 'submenu',
          id: 'sub',
          text: '导出',
          items: [{ id: 'sub-md', text: 'Markdown', action: () => {} }],
        },
      ],
      { position: { x: 20, y: 30 }, returnFocusEl: returnBtn },
    )
    await nextTick()
    await nextTick()

    const rootMenu = document.body.querySelector('.app-ctx-menu') as HTMLElement
    const subTrigger = rootMenu.querySelector('.app-ctx-item') as HTMLButtonElement
    rootMenu.dispatchEvent(new KeyboardEvent('keydown', { key: 'ArrowRight', bubbles: true, cancelable: true }))
    await nextTick()
    await nextTick()
    expect(document.body.querySelectorAll('.app-ctx-menu')).toHaveLength(2)

    window.dispatchEvent(new KeyboardEvent('keydown', { key: 'Escape', cancelable: true }))
    await nextTick()
    await nextTick()
    expect(activeAppMenu.value).not.toBeNull()
    expect(document.body.querySelectorAll('.app-ctx-menu')).toHaveLength(1)
    expect(document.activeElement).toBe(subTrigger)
    expect(bubbleEscape).not.toHaveBeenCalled()

    window.dispatchEvent(new KeyboardEvent('keydown', { key: 'Escape', cancelable: true }))
    await nextTick()
    expect(activeAppMenu.value).toBeNull()
    expect(bubbleEscape).not.toHaveBeenCalled()
    expect(focusSpy).toHaveBeenCalledTimes(1)

    // 2. toggleEl：点击同一触发按钮（pointerdown + click）收起菜单而非重开
    const opened = await popupContextMenu(
      [{ id: 'b', text: 'Item B', action: () => {} }],
      { position: { x: 20, y: 30 }, toggleEl: returnBtn },
    )
    expect(opened).toBe(true)
    await nextTick()
    returnBtn.dispatchEvent(new Event('pointerdown', { bubbles: true }))
    await nextTick()
    expect(activeAppMenu.value).not.toBeNull()
    const toggled = await popupContextMenu(
      [{ id: 'b', text: 'Item B', action: () => {} }],
      { position: { x: 20, y: 30 }, toggleEl: returnBtn },
    )
    expect(toggled).toBe(false)
    expect(activeAppMenu.value).toBeNull()

    // 3. 外部点击关闭
    await popupContextMenu([{ id: 'b', text: 'Item B', action: () => {} }], { position: { x: 20, y: 30 } })
    await nextTick()
    document.body.dispatchEvent(new Event('pointerdown', { bubbles: true }))
    await nextTick()
    expect(activeAppMenu.value).toBeNull()

    // 4. 总线统一关闭
    await popupContextMenu([{ id: 'c', text: 'Item C', action: () => {} }], { position: { x: 20, y: 30 } })
    await nextTick()
    closeAllContextMenus()
    await nextTick()
    expect(activeAppMenu.value).toBeNull()

    window.removeEventListener('keydown', bubbleEscape)
    wrapper.unmount()
  })

  it('AppContextMenu 键盘导航与子菜单悬停缓冲：方向键不冒泡穿透、同级子菜单切换重置焦点', async () => {
    vi.useFakeTimers()
    const windowKeydown = vi.fn()
    window.addEventListener('keydown', windowKeydown)

    const wrapper = mount(AppContextMenu, { attachTo: document.body })

    await popupContextMenu(
      [
        { type: 'header', id: 'hdr', text: '已选 2 项' },
        { type: 'separator' },
        { id: 'first', text: '第一项', action: () => {} },
        {
          type: 'submenu',
          id: 'sub1',
          text: '子菜单一',
          items: [{ id: 'child1', text: '子项一', action: () => {} }],
        },
        {
          type: 'submenu',
          id: 'sub2',
          text: '子菜单二',
          items: [{ id: 'child2', text: '子项二', action: () => {} }],
        },
      ],
      { position: { x: 30, y: 30 }, returnFocusEl: document.body },
    )
    await nextTick()
    await nextTick()

    const rootMenu = document.body.querySelector('.app-ctx-menu') as HTMLElement
    const rootButtons = Array.from(rootMenu.querySelectorAll<HTMLButtonElement>(':scope > .app-ctx-item'))
    // 自动跳过 header，聚焦「第一项」
    expect(document.activeElement).toBe(rootButtons[0])

    // 根层普通项按 ArrowLeft / ArrowRight 不应冒泡到 window（避免弹窗翻页穿透）
    rootMenu.dispatchEvent(new KeyboardEvent('keydown', { key: 'ArrowLeft', bubbles: true, cancelable: true }))
    rootMenu.dispatchEvent(new KeyboardEvent('keydown', { key: 'ArrowRight', bubbles: true, cancelable: true }))
    expect(windowKeydown).not.toHaveBeenCalled()

    rootMenu.dispatchEvent(new KeyboardEvent('keydown', { key: 'ArrowDown', bubbles: true, cancelable: true }))
    await nextTick()
    expect(document.activeElement).toBe(rootButtons[1])

    // ArrowRight 展开子菜单一并聚焦子项一
    rootMenu.dispatchEvent(new KeyboardEvent('keydown', { key: 'ArrowRight', bubbles: true, cancelable: true }))
    await nextTick()
    await nextTick()
    const subMenu1 = document.body.querySelectorAll('.app-ctx-menu')[1] as HTMLElement
    expect(document.activeElement).toBe(subMenu1.querySelector('.app-ctx-item'))

    // 悬停普通项触发延迟关闭，若延迟内进入子菜单则取消关闭；超时后才关闭
    rootButtons[0].dispatchEvent(new MouseEvent('mouseenter', { bubbles: true }))
    vi.advanceTimersByTime(60)
    expect(document.body.querySelectorAll('.app-ctx-menu')).toHaveLength(2)
    subMenu1.dispatchEvent(new MouseEvent('mouseenter', { bubbles: true }))
    vi.advanceTimersByTime(200)
    expect(document.body.querySelectorAll('.app-ctx-menu')).toHaveLength(2)

    rootButtons[0].dispatchEvent(new MouseEvent('mouseenter', { bubbles: true }))
    vi.advanceTimersByTime(150)
    await nextTick()
    expect(document.body.querySelectorAll('.app-ctx-menu')).toHaveLength(1)

    // 展开子菜单一后直接切换到子菜单二，通过 :key 重新挂载并聚焦子项二
    rootButtons[1].focus()
    rootMenu.dispatchEvent(new KeyboardEvent('keydown', { key: 'ArrowRight', bubbles: true, cancelable: true }))
    await nextTick()
    await nextTick()
    rootButtons[2].click()
    await nextTick()
    await nextTick()
    const subMenu2 = document.body.querySelectorAll('.app-ctx-menu')[1] as HTMLElement
    expect(subMenu2.textContent).toContain('子项二')
    expect(document.activeElement).toBe(subMenu2.querySelector('.app-ctx-item'))

    // ArrowLeft 收起子菜单二并归还焦点给父项
    subMenu2.dispatchEvent(new KeyboardEvent('keydown', { key: 'ArrowLeft', bubbles: true, cancelable: true }))
    await nextTick()
    await nextTick()
    expect(document.body.querySelectorAll('.app-ctx-menu')).toHaveLength(1)
    expect(document.activeElement).toBe(rootButtons[2])

    window.removeEventListener('keydown', windowKeydown)
    wrapper.unmount()
  })

  it('三级子菜单在父级向左翻转后继续向左展开，不跳回右侧盖住根菜单', async () => {
    const origInnerWidth = window.innerWidth
    Object.defineProperty(window, 'innerWidth', { value: 750, configurable: true })

    // 模拟菜单面板宽度 160px、按钮跟随其所在面板位置
    const origGetRect = HTMLElement.prototype.getBoundingClientRect
    const rectSpy = vi.spyOn(HTMLElement.prototype, 'getBoundingClientRect').mockImplementation(function (this: HTMLElement) {
      if (this.classList.contains('app-ctx-menu')) {
        const left = parseFloat(this.style.left || '0') || 0
        const top = parseFloat(this.style.top || '0') || 0
        return { left, top, right: left + 160, bottom: top + 120, width: 160, height: 120, x: left, y: top, toJSON: () => ({}) } as DOMRect
      }
      if (this.classList.contains('app-ctx-item')) {
        const menu = this.closest('.app-ctx-menu') as HTMLElement | null
        const left = parseFloat(menu?.style.left || '0') || 0
        const top = parseFloat(menu?.style.top || '0') || 0
        return { left, top: top + 8, right: left + 160, bottom: top + 36, width: 160, height: 28, x: left, y: top + 8, toJSON: () => ({}) } as DOMRect
      }
      return origGetRect.call(this)
    })

    const wrapper = mount(AppContextMenu, { attachTo: document.body })
    try {
      await popupContextMenu(
        [
          {
            type: 'submenu',
            id: 'lvl1',
            text: '源设置',
            items: [
              {
                type: 'submenu',
                id: 'lvl2',
                text: '轮询间隔',
                items: [{ id: 'opt', text: '每 15 分钟', action: () => {} }],
              },
            ],
          },
        ],
        { position: { x: 560, y: 100 } },
      )
      await nextTick()
      await nextTick()

      const rootMenu = document.body.querySelectorAll<HTMLElement>('.app-ctx-menu')[0]
      const rootLeft = parseFloat(rootMenu.style.left)
      expect(rootLeft).toBe(560)

      // 展开二级菜单（右侧 560+160+160 > 742，应向左翻转至根菜单左侧）
      rootMenu.querySelector<HTMLButtonElement>(':scope > .app-ctx-item')!.click()
      await nextTick()
      await nextTick()
      await nextTick()
      const sub1 = document.body.querySelectorAll<HTMLElement>('.app-ctx-menu')[1]
      const sub1Left = parseFloat(sub1.style.left)
      expect(sub1Left).toBeLessThan(rootLeft)

      // 展开三级菜单（父级已向左翻转，三级应继续向左展开而不是跳回覆盖 rootMenu）
      sub1.querySelector<HTMLButtonElement>(':scope > .app-ctx-item')!.click()
      await nextTick()
      await nextTick()
      await nextTick()
      const sub2 = document.body.querySelectorAll<HTMLElement>('.app-ctx-menu')[2]
      const sub2Left = parseFloat(sub2.style.left)
      expect(sub2Left).toBeLessThan(sub1Left)
    } finally {
      rectSpy.mockRestore()
      Object.defineProperty(window, 'innerWidth', { value: origInnerWidth, configurable: true })
      wrapper.unmount()
    }
  })
})
