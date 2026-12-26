import { describe, it, expect, vi, beforeEach, afterEach } from 'vitest'
import { readFileSync } from 'node:fs'
import { resolve } from 'node:path'
import { parse, compileStyle } from '@vue/compiler-sfc'
import { mount, flushPromises, enableAutoUnmount } from '@vue/test-utils'
import { setLocale, t } from '../i18n'
import type { AppMenuItem } from '../composables/useAppContextMenu'

type ResizedCb = () => void
type FocusCb = (event: { payload: boolean }) => void

const {
  mockGetCurrentWindow,
  mockWindow,
  mockUnlistenResized,
  mockUnlistenFocus,
  mockPopupContextMenu,
} = vi.hoisted(() => {
  const mockUnlistenResized = vi.fn()
  const mockUnlistenFocus = vi.fn()
  const mockWindow = {
    isMaximized: vi.fn().mockResolvedValue(false),
    isFocused: vi.fn().mockResolvedValue(true),
    minimize: vi.fn().mockResolvedValue(undefined),
    toggleMaximize: vi.fn().mockResolvedValue(undefined),
    close: vi.fn().mockResolvedValue(undefined),
    startResizeDragging: vi.fn().mockResolvedValue(undefined),
    onResized: vi.fn().mockResolvedValue(mockUnlistenResized),
    onFocusChanged: vi.fn().mockResolvedValue(mockUnlistenFocus),
  }
  const mockGetCurrentWindow = vi.fn(() => mockWindow)
  const mockPopupContextMenu = vi.fn().mockResolvedValue(true)
  return {
    mockGetCurrentWindow,
    mockWindow,
    mockUnlistenResized,
    mockUnlistenFocus,
    mockPopupContextMenu,
  }
})

vi.mock('@tauri-apps/api/window', () => ({
  getCurrentWindow: mockGetCurrentWindow,
}))
vi.mock('../composables/useAppContextMenu', async (importOriginal) => {
  const actual = await importOriginal<typeof import('../composables/useAppContextMenu')>()
  return {
    ...actual,
    popupContextMenu: mockPopupContextMenu,
  }
})

import WindowTitlebar from '../components/common/WindowTitlebar.vue'

const originalUserAgent = navigator.userAgent
const originalPlatform = navigator.platform

function setNavigatorEnv(userAgent: string, platform: string) {
  Object.defineProperty(navigator, 'userAgent', { value: userAgent, configurable: true })
  Object.defineProperty(navigator, 'platform', { value: platform, configurable: true })
}

enableAutoUnmount(afterEach)

beforeEach(() => {
  vi.clearAllMocks()
  setLocale('zh-CN')
  setNavigatorEnv('Mozilla/5.0 (Windows NT 10.0; Win64; x64)', 'Win32')
  mockGetCurrentWindow.mockImplementation(() => mockWindow)
  mockWindow.isMaximized.mockResolvedValue(false)
  mockWindow.isFocused.mockResolvedValue(true)
  mockWindow.minimize.mockResolvedValue(undefined)
  mockWindow.toggleMaximize.mockResolvedValue(undefined)
  mockWindow.close.mockResolvedValue(undefined)
  mockWindow.startResizeDragging.mockResolvedValue(undefined)
  mockWindow.onResized.mockResolvedValue(mockUnlistenResized)
  mockWindow.onFocusChanged.mockResolvedValue(mockUnlistenFocus)
})

afterEach(() => {
  vi.useRealTimers()
  setNavigatorEnv(originalUserAgent, originalPlatform)
  setLocale('zh-CN')
})

describe('WindowTitlebar', () => {
  it('默认渲染品牌图标、标题、拖拽区与键盘可达的三枚窗口控制按钮', async () => {
    const wrapper = mount(WindowTitlebar)
    await flushPromises()

    const header = wrapper.find('.window-titlebar')
    expect(header.attributes('data-tauri-drag-region')).toBe('deep')
    expect(wrapper.find('.window-titlebar-icon').exists()).toBe(true)
    expect(wrapper.find('.window-titlebar-title').text()).toBe('RelWatch')
    expect(wrapper.find('.window-titlebar-controls').attributes('data-tauri-drag-region')).toBe('false')

    const minBtn = wrapper.find('[data-testid="window-minimize-btn"]')
    const maxBtn = wrapper.find('[data-testid="window-maximize-btn"]')
    const closeBtn = wrapper.find('[data-testid="window-close-btn"]')
    expect(minBtn.attributes('aria-label')).toBe(t('window.minimize'))
    expect(maxBtn.attributes('aria-label')).toBe(t('window.maximize'))
    expect(closeBtn.attributes('aria-label')).toBe(t('window.close'))
    // 窗口控制按钮保持键盘 Tab 可达（不设 tabindex="-1"）
    expect(minBtn.attributes('tabindex')).toBeUndefined()
    expect(maxBtn.attributes('tabindex')).toBeUndefined()
    expect(closeBtn.attributes('tabindex')).toBeUndefined()
    // Windows 下不渲染 Linux 边缘缩放热区
    expect(wrapper.findAll('.window-resize-edge')).toHaveLength(0)
  })

  it('支持自定义标题与隐藏图标', async () => {
    const wrapper = mount(WindowTitlebar, {
      props: { title: 'tauri-apps/tauri v2.0.0 - RelWatch', showIcon: false },
    })
    await flushPromises()

    expect(wrapper.find('.window-titlebar-icon').exists()).toBe(false)
    expect(wrapper.find('.window-titlebar-title').text()).toBe('tauri-apps/tauri v2.0.0 - RelWatch')
    expect(wrapper.find('.window-titlebar-brand').attributes('title')).toBe('tauri-apps/tauri v2.0.0 - RelWatch')
  })

  it('点击最小化、最大化/还原、关闭按钮调用对应窗口 API 并同步状态', async () => {
    mockWindow.isMaximized
      .mockResolvedValueOnce(false)
      .mockResolvedValueOnce(true)
      .mockResolvedValueOnce(false)

    const wrapper = mount(WindowTitlebar)
    await flushPromises()

    await wrapper.find('[data-testid="window-minimize-btn"]').trigger('click')
    expect(mockWindow.minimize).toHaveBeenCalledTimes(1)

    await wrapper.find('[data-testid="window-maximize-btn"]').trigger('click')
    await flushPromises()
    expect(mockWindow.toggleMaximize).toHaveBeenCalledTimes(1)
    expect(wrapper.find('.window-titlebar').classes()).toContain('is-maximized')
    expect(wrapper.find('[data-testid="window-maximize-btn"]').attributes('aria-label')).toBe(t('window.restore'))

    await wrapper.find('[data-testid="window-maximize-btn"]').trigger('click')
    await flushPromises()
    expect(wrapper.find('.window-titlebar').classes()).not.toContain('is-maximized')
    expect(wrapper.find('[data-testid="window-maximize-btn"]').attributes('aria-label')).toBe(t('window.maximize'))

    await wrapper.find('[data-testid="window-close-btn"]').trigger('click')
    expect(mockWindow.close).toHaveBeenCalledTimes(1)
  })

  it('toggleMaximize 立即查询仍返回旧值时，短延时复核会同步到新最大化状态', async () => {
    vi.useFakeTimers()
    mockWindow.isMaximized
      .mockResolvedValueOnce(false) // 挂载初查
      .mockResolvedValueOnce(false) // toggleMaximize 后立即查询（Windows 异步滞后旧值）
      .mockResolvedValueOnce(true)  // 60ms 复核拿到真实最大化态
      .mockResolvedValueOnce(true)  // 160ms 复核保持一致

    const wrapper = mount(WindowTitlebar)
    await flushPromises()
    expect(wrapper.find('.window-titlebar').classes()).not.toContain('is-maximized')

    await wrapper.find('[data-testid="window-maximize-btn"]').trigger('click')
    await flushPromises()
    expect(wrapper.find('.window-titlebar').classes()).not.toContain('is-maximized')

    await vi.advanceTimersByTimeAsync(65)
    await flushPromises()
    expect(wrapper.find('.window-titlebar').classes()).toContain('is-maximized')
    expect(wrapper.find('[data-testid="window-maximize-btn"]').attributes('aria-label')).toBe(t('window.restore'))
  })

  it('标题栏右键弹出自定义窗口菜单并可执行最小化、最大化与关闭', async () => {
    const wrapper = mount(WindowTitlebar)
    await flushPromises()

    await wrapper.find('.window-titlebar').trigger('contextmenu', { clientX: 120, clientY: 14 })
    expect(mockPopupContextMenu).toHaveBeenCalledTimes(1)

    const items = mockPopupContextMenu.mock.calls[0][0] as AppMenuItem[]
    const actionItems = items.filter((item): item is Extract<AppMenuItem, { id: string }> => 'id' in item)
    expect(actionItems.map((i) => i.id)).toEqual([
      'window-minimize',
      'window-toggle-maximize',
      'window-close',
    ])

    await actionItems[0].action?.()
    expect(mockWindow.minimize).toHaveBeenCalledTimes(1)

    await actionItems[1].action?.()
    expect(mockWindow.toggleMaximize).toHaveBeenCalledTimes(1)

    await actionItems[2].action?.()
    expect(mockWindow.close).toHaveBeenCalledTimes(1)
  })

  it('响应窗口 resize 与 focus 变化，并在卸载时释放监听', async () => {
    let resizedCb: ResizedCb | null = null
    let focusCb: FocusCb | null = null
    mockWindow.onResized.mockImplementation(async (cb: ResizedCb) => {
      resizedCb = cb
      return mockUnlistenResized
    })
    mockWindow.onFocusChanged.mockImplementation(async (cb: FocusCb) => {
      focusCb = cb
      return mockUnlistenFocus
    })
    mockWindow.isFocused.mockResolvedValue(false)

    const wrapper = mount(WindowTitlebar)
    await flushPromises()

    expect(wrapper.find('.window-titlebar').classes()).toContain('is-unfocused')

    focusCb!({ payload: true })
    await wrapper.vm.$nextTick()
    expect(wrapper.find('.window-titlebar').classes()).not.toContain('is-unfocused')

    mockWindow.isMaximized.mockResolvedValueOnce(true)
    resizedCb!()
    await flushPromises()
    expect(wrapper.find('.window-titlebar').classes()).toContain('is-maximized')

    wrapper.unmount()
    expect(mockUnlistenResized).toHaveBeenCalledTimes(1)
    expect(mockUnlistenFocus).toHaveBeenCalledTimes(1)
  })

  it('在异步注册未完成前卸载不会泄漏监听器', async () => {
    let resolveResized!: (fn: () => void) => void
    mockWindow.onResized.mockImplementation(
      () => new Promise<() => void>((resolve) => { resolveResized = resolve }),
    )

    const wrapper = mount(WindowTitlebar)
    await flushPromises()
    expect(mockWindow.onResized).toHaveBeenCalledTimes(1)
    wrapper.unmount()

    const lateUnlisten = vi.fn()
    resolveResized(lateUnlisten)
    await flushPromises()

    expect(lateUnlisten).toHaveBeenCalledTimes(1)
  })

  it('Linux 非最大化下渲染 8 方向边缘缩放热区并映射全部方向，最大化时隐藏', async () => {
    setNavigatorEnv('Mozilla/5.0 (X11; Linux x86_64)', 'Linux x86_64')
    let resizedCb: ResizedCb | null = null
    mockWindow.onResized.mockImplementation(async (cb: ResizedCb) => {
      resizedCb = cb
      return mockUnlistenResized
    })

    const wrapper = mount(WindowTitlebar)
    await flushPromises()

    const edges = wrapper.findAll('.window-resize-edge')
    expect(edges).toHaveLength(8)

    // 右键不触发缩放
    await wrapper.find('.edge-se').trigger('mousedown', { button: 2 })
    expect(mockWindow.startResizeDragging).not.toHaveBeenCalled()

    const expectedDirs: Array<[string, string]> = [
      ['.edge-n', 'North'],
      ['.edge-s', 'South'],
      ['.edge-e', 'East'],
      ['.edge-w', 'West'],
      ['.edge-ne', 'NorthEast'],
      ['.edge-nw', 'NorthWest'],
      ['.edge-se', 'SouthEast'],
      ['.edge-sw', 'SouthWest'],
    ]
    for (const [selector, dir] of expectedDirs) {
      await wrapper.find(selector).trigger('mousedown', { button: 0 })
      expect(mockWindow.startResizeDragging).toHaveBeenCalledWith(dir)
    }
    expect(mockWindow.startResizeDragging).toHaveBeenCalledTimes(8)

    // 最大化后隐藏全部缩放热区
    mockWindow.isMaximized.mockResolvedValueOnce(true)
    resizedCb!()
    await flushPromises()
    expect(wrapper.findAll('.window-resize-edge')).toHaveLength(0)
  })

  it('非 Tauri 环境或窗口 API 抛错时静默降级不抛异常', async () => {
    mockGetCurrentWindow.mockImplementation(() => {
      throw new Error('not in tauri')
    })

    const wrapper = mount(WindowTitlebar)
    await flushPromises()

    await wrapper.find('[data-testid="window-minimize-btn"]').trigger('click')
    await wrapper.find('[data-testid="window-maximize-btn"]').trigger('click')
    await wrapper.find('[data-testid="window-close-btn"]').trigger('click')
    expect(wrapper.find('.window-titlebar').exists()).toBe(true)
  })

  it('scoped 样式编译后保留完整的 Mica 透明标题栏与详情壳选择器，不被 :global() 截断', () => {
    const cases = [
      {
        file: resolve(process.cwd(), 'src/components/common/WindowTitlebar.vue'),
        expected: 'html[data-backdrop="mica"] .window-titlebar',
      },
      {
        file: resolve(process.cwd(), 'src/ReleaseDetailWindow.vue'),
        expected: 'html[data-backdrop="mica"] .standalone-detail-shell',
      },
    ]

    for (const { file, expected } of cases) {
      const { descriptor } = parse(readFileSync(file, 'utf8'), { filename: file })
      const compiled = descriptor.styles
        .map((style, idx) =>
          compileStyle({
            source: style.content,
            filename: file,
            id: `data-v-test-${idx}`,
            scoped: Boolean(style.scoped),
          }).code,
        )
        .join('\n')
      expect(compiled).toContain(expected)
    }
  })
})
