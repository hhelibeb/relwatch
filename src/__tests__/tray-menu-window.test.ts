import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { mount } from '@vue/test-utils'
import { nextTick } from 'vue'
import TrayMenuWindow from '../TrayMenuWindow.vue'
import { DEFAULT_SETTINGS } from '../api/settings'

const mocks = vi.hoisted(() => ({
  getSettings: vi.fn(),
  runTrayMenuAction: vi.fn(),
  syncTrayMenuSize: vi.fn(),
  hideTrayMenuWindow: vi.fn(),
  listen: vi.fn(),
}))

vi.mock('../bindings', () => ({
  commands: {
    getSettings: (...args: unknown[]) => mocks.getSettings(...args),
    runTrayMenuAction: (...args: unknown[]) => mocks.runTrayMenuAction(...args),
    syncTrayMenuSize: (...args: unknown[]) => mocks.syncTrayMenuSize(...args),
    hideTrayMenuWindow: (...args: unknown[]) => mocks.hideTrayMenuWindow(...args),
  },
  events: {
    trayMenuShow: { listen: mocks.listen },
  },
}))

let mediaChangeCb: (() => void) | null = null

describe('TrayMenuWindow', () => {
  beforeEach(() => {
    vi.clearAllMocks()
    mediaChangeCb = null
    document.documentElement.removeAttribute('data-theme')
    document.documentElement.style.fontSize = ''
    mocks.getSettings.mockResolvedValue({ ...DEFAULT_SETTINGS, theme: 'paper', font_scale: 125 })
    mocks.runTrayMenuAction.mockResolvedValue(undefined)
    mocks.syncTrayMenuSize.mockResolvedValue(undefined)
    mocks.hideTrayMenuWindow.mockResolvedValue(undefined)
    mocks.listen.mockResolvedValue(vi.fn())
    vi.spyOn(Element.prototype, 'getBoundingClientRect').mockReturnValue({
      width: 200, height: 240, x: 0, y: 0, top: 0, left: 0, bottom: 240, right: 200, toJSON: () => ({}),
    })
    window.matchMedia = vi.fn().mockImplementation(() => ({
      matches: false,
      addEventListener: (_ev: string, cb: () => void) => { mediaChangeCb = cb },
      removeEventListener: vi.fn(),
      addListener: vi.fn(),
      removeListener: vi.fn(),
    }))
  })

  afterEach(() => {
    document.body.innerHTML = ''
  })

  it('挂载后应用设置中的主题与语言，渲染带图标和危险项的菜单并同步窗口尺寸', async () => {
    const wrapper = mount(TrayMenuWindow)
    await vi.waitFor(() => expect(mocks.syncTrayMenuSize).toHaveBeenCalled())

    expect(document.documentElement.dataset.theme).toBe('paper')
    expect(document.documentElement.style.fontSize).toBe('')
    expect(document.documentElement.classList.contains('tray-menu-window')).toBe(true)
    expect(document.body.classList.contains('tray-menu-window')).toBe(true)
    // mock rect 为 200x240，无外部透明留白 => 200x240，且字号变更时只上报一次（无 watch 重复上报）
    expect(mocks.syncTrayMenuSize).toHaveBeenCalledTimes(1)
    expect(mocks.syncTrayMenuSize).toHaveBeenCalledWith(200, 240)
    expect((wrapper.find('.tray-menu-shell').element as HTMLElement).style.getPropertyValue('--tray-menu-font-scale')).toBe('1.25')

    const labels = wrapper.findAll('.app-ctx-label').map((el) => el.text())
    expect(labels).toContain('监控源')
    expect(labels).toContain('版本列表')
    expect(labels).toContain('设置')
    expect(labels).toContain('立即检查')
    expect(labels).toContain('退出')
    expect(labels).toContain('发送测试通知（debug）')
    expect(wrapper.find('.app-ctx-item.is-danger').exists()).toBe(true)
    expect(wrapper.findAll('.app-ctx-icon').length).toBeGreaterThanOrEqual(5)

    wrapper.unmount()
    expect(document.documentElement.classList.contains('tray-menu-window')).toBe(false)
  })

  it('点击菜单项调用对应托盘动作 id', async () => {
    const wrapper = mount(TrayMenuWindow)
    await vi.waitFor(() => expect(mocks.getSettings).toHaveBeenCalled())

    const buttons = wrapper.findAll('button.app-ctx-item')
    await buttons[0].trigger('click')
    expect(mocks.runTrayMenuAction).toHaveBeenCalledWith('tray_sources')

    const quitBtn = buttons[buttons.length - 1]
    await quitBtn.trigger('click')
    expect(mocks.runTrayMenuAction).toHaveBeenCalledWith('quit')

    wrapper.unmount()
  })

  it('动作调用失败时兜底隐藏托盘菜单窗口', async () => {
    mocks.runTrayMenuAction.mockRejectedValue(new Error('boom'))
    const wrapper = mount(TrayMenuWindow)
    await vi.waitFor(() => expect(mocks.getSettings).toHaveBeenCalled())

    await wrapper.find('button.app-ctx-item').trigger('click')
    await vi.waitFor(() => expect(mocks.hideTrayMenuWindow).toHaveBeenCalled())
    wrapper.unmount()
  })

  it('按 Escape 隐藏窗口；收到托盘重开事件或系统主题变化时刷新设置', async () => {
    const wrapper = mount(TrayMenuWindow)
    await vi.waitFor(() => expect(mocks.listen).toHaveBeenCalled())
    expect(mocks.getSettings).toHaveBeenCalledTimes(1)

    window.dispatchEvent(new KeyboardEvent('keydown', { key: 'Escape' }))
    await vi.waitFor(() => expect(mocks.hideTrayMenuWindow).toHaveBeenCalled())

    const handler = mocks.listen.mock.calls[0][0] as () => void
    mocks.getSettings.mockResolvedValue({ ...DEFAULT_SETTINGS, theme: 'dark', language: 'en-US' })
    handler()
    await vi.waitFor(() => expect(document.documentElement.dataset.theme).toBe('dark'))

    mediaChangeCb?.()
    await vi.waitFor(() => expect(mocks.getSettings.mock.calls.length).toBeGreaterThanOrEqual(3))

    await nextTick()
    const labels = wrapper.findAll('.app-ctx-label').map((el) => el.text())
    expect(labels).toContain('Quit')

    // 面板根节点自身发出 closeAll 时同样收起
    wrapper.findComponent({ name: 'AppContextMenuPanel' }).vm.$emit('closeAll', false)
    await vi.waitFor(() => expect(mocks.hideTrayMenuWindow.mock.calls.length).toBeGreaterThanOrEqual(2))

    wrapper.unmount()
  })

  it('点击面板外的 shell 区域会立即收起菜单', async () => {
    const wrapper = mount(TrayMenuWindow)
    await vi.waitFor(() => expect(mocks.syncTrayMenuSize).toHaveBeenCalled())

    await wrapper.find('.tray-menu-shell').trigger('pointerdown')
    await vi.waitFor(() => expect(mocks.hideTrayMenuWindow).toHaveBeenCalledTimes(1))

    await wrapper.find('.tray-menu-shell').trigger('contextmenu')
    await vi.waitFor(() => expect(mocks.hideTrayMenuWindow).toHaveBeenCalledTimes(2))

    wrapper.unmount()
  })

  it('设置读取失败时仍渲染默认菜单，且不阻断后续交互', async () => {
    mocks.getSettings.mockRejectedValue(new Error('db busy'))
    const wrapper = mount(TrayMenuWindow)
    await vi.waitFor(() => expect(mocks.syncTrayMenuSize).toHaveBeenCalled())
    expect(wrapper.findAll('button.app-ctx-item').length).toBeGreaterThan(0)
    wrapper.unmount()
  })

  it('挂载期间若在事件监听就绪前卸载，会立即清理监听且不再上报尺寸', async () => {
    let resolveListen!: (off: () => void) => void
    const offFn = vi.fn()
    mocks.listen.mockReturnValue(
      new Promise<() => void>((resolve) => {
        resolveListen = resolve
      }),
    )

    const wrapper = mount(TrayMenuWindow)
    wrapper.unmount()
    resolveListen(offFn)
    await nextTick()
    await Promise.resolve()

    expect(offFn).toHaveBeenCalledTimes(1)
    expect(mocks.syncTrayMenuSize).not.toHaveBeenCalled()
  })
})
