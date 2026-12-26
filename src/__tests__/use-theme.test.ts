import { describe, it, expect, vi, beforeEach, afterEach } from 'vitest'

const { mockSetTheme, mockGetCurrentWindow } = vi.hoisted(() => {
  const mockSetTheme = vi.fn().mockResolvedValue(undefined)
  const mockGetCurrentWindow = vi.fn(() => ({ label: 'main', setTheme: mockSetTheme }))
  return { mockSetTheme, mockGetCurrentWindow }
})

vi.mock('@tauri-apps/api/window', () => ({
  getCurrentWindow: mockGetCurrentWindow,
}))

import { applyTheme, getActiveTheme } from '../composables/useTheme'

describe('useTheme — 主题与 Windows 11 Mica 材质联动', () => {
  beforeEach(() => {
    vi.clearAllMocks()
    delete document.documentElement.dataset.theme
    delete document.documentElement.dataset.backdrop
    delete window.__RELWATCH_WINDOW_BACKDROP__
    mockSetTheme.mockResolvedValue(undefined)
    mockGetCurrentWindow.mockImplementation(() => ({ label: 'main', setTheme: mockSetTheme }))
    Object.defineProperty(window, 'matchMedia', {
      writable: true,
      value: vi.fn().mockReturnValue({ matches: false }),
    })
  })

  afterEach(() => {
    delete document.documentElement.dataset.theme
    delete document.documentElement.dataset.backdrop
    delete window.__RELWATCH_WINDOW_BACKDROP__
  })

  it('无 Mica 能力（Win10 / Linux）时不挂载 data-backdrop，仍同步原生窗口主题', () => {
    applyTheme('dark')
    expect(document.documentElement.dataset.theme).toBe('dark')
    expect(document.documentElement.dataset.backdrop).toBeUndefined()
    expect(mockSetTheme).toHaveBeenCalledWith('dark')

    applyTheme('light')
    expect(document.documentElement.dataset.theme).toBe('light')
    expect(document.documentElement.dataset.backdrop).toBeUndefined()
    expect(mockSetTheme).toHaveBeenCalledWith('light')
  })

  it('具备 Mica 能力时 light / dark 启用 data-backdrop="mica"，paper 自动降级回纯色', () => {
    window.__RELWATCH_WINDOW_BACKDROP__ = 'mica'

    applyTheme('dark')
    expect(document.documentElement.dataset.theme).toBe('dark')
    expect(document.documentElement.dataset.backdrop).toBe('mica')
    expect(mockSetTheme).toHaveBeenCalledWith('dark')

    applyTheme('paper')
    expect(document.documentElement.dataset.theme).toBe('paper')
    expect(document.documentElement.dataset.backdrop).toBeUndefined()
    expect(mockSetTheme).toHaveBeenCalledWith('light')

    applyTheme('light')
    expect(document.documentElement.dataset.theme).toBe('light')
    expect(document.documentElement.dataset.backdrop).toBe('mica')
    expect(mockSetTheme).toHaveBeenCalledWith('light')
  })

  it('system 主题根据系统深浅色联动 Mica 材质，并将原生窗口主题设为 null 跟随系统', () => {
    window.__RELWATCH_WINDOW_BACKDROP__ = 'mica'
    window.matchMedia = vi.fn().mockReturnValue({ matches: true }) as never

    applyTheme('system')
    expect(document.documentElement.dataset.theme).toBe('dark')
    expect(document.documentElement.dataset.backdrop).toBe('mica')
    expect(mockSetTheme).toHaveBeenCalledWith(null)
  })

  it('tray-menu 窗口跳过原生 setTheme 同步，避免触发最小权限 ACL 拒绝', () => {
    mockGetCurrentWindow.mockImplementation(() => ({ label: 'tray-menu', setTheme: mockSetTheme }))

    applyTheme('dark')
    expect(document.documentElement.dataset.theme).toBe('dark')
    expect(mockSetTheme).not.toHaveBeenCalled()
  })

  it('从显式 dark 切回 system 且 setTheme(null) 恢复系统主题后，自动同步最新 DOM 主题', async () => {
    window.__RELWATCH_WINDOW_BACKDROP__ = 'mica'
    let prefersDark = true
    window.matchMedia = vi.fn(() => ({ matches: prefersDark })) as never
    mockSetTheme.mockImplementation(async (val: string | null) => {
      if (val === null) prefersDark = false
    })

    applyTheme('dark')
    expect(getActiveTheme()).toBe('dark')
    expect(document.documentElement.dataset.theme).toBe('dark')

    applyTheme('system')
    expect(getActiveTheme()).toBe('system')
    await Promise.resolve()
    await Promise.resolve()
    expect(document.documentElement.dataset.theme).toBe('light')
    expect(document.documentElement.dataset.backdrop).toBe('mica')
  })

  it('非 Tauri 环境调用 setTheme 异常时静默容错', () => {
    window.__RELWATCH_WINDOW_BACKDROP__ = 'mica'
    mockGetCurrentWindow.mockImplementation(() => {
      throw new Error('not in tauri')
    })

    expect(() => applyTheme('dark')).not.toThrow()
    expect(document.documentElement.dataset.theme).toBe('dark')
    expect(document.documentElement.dataset.backdrop).toBe('mica')
  })
})
