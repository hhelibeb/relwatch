import { describe, expect, it, vi, beforeEach, afterEach } from 'vitest'
import { mount, flushPromises, enableAutoUnmount } from '@vue/test-utils'
import {
  captureShortcutFromEvent,
  formatPendingModifiers,
  formatShortcutDisplay,
} from '../utils/shortcut'
import SettingsTab from '../components/SettingsTab.vue'
import {
  DEFAULT_SETTINGS,
  setGlobalShortcutPaused,
  updateSettings,
  type AppSettings,
} from '../api/settings'
import { useUiStore } from '../stores/ui'
import { setLocale, t } from '../i18n'

enableAutoUnmount(afterEach)

vi.mock('@tauri-apps/plugin-dialog', () => ({
  message: vi.fn(),
  confirm: vi.fn().mockResolvedValue(true),
}))

vi.mock('../api/settings', async (importOriginal) => {
  const actual = await importOriginal<typeof import('../api/settings')>()
  return {
    ...actual,
    updateSettings: vi.fn().mockResolvedValue(undefined),
    setGlobalShortcutPaused: vi.fn().mockResolvedValue(undefined),
    setCredential: vi.fn().mockResolvedValue(undefined),
    testDeepseekConnection: vi.fn().mockResolvedValue(undefined),
    exportBackup: vi.fn().mockResolvedValue('/tmp/backup.db'),
    importBackup: vi.fn().mockResolvedValue(undefined),
    getAutoBackupInfo: vi.fn().mockResolvedValue({ default_dir: '/tmp/backups', last_backup_at: null }),
    pickAutoBackupDir: vi.fn().mockResolvedValue(null),
    getLocalApiCliInfo: vi.fn().mockResolvedValue(null),
  }
})

vi.mock('../api/client', () => ({
  openReleaseUrl: vi.fn(),
  copyTextToClipboard: vi.fn().mockResolvedValue(undefined),
}))

vi.mock('../api/automation', async (importOriginal) => {
  const actual = await importOriginal<typeof import('../api/automation')>()
  return {
    ...actual,
    getAutomationSettings: vi.fn().mockResolvedValue(actual.defaultAutomationSettings()),
    saveAutomationSettings: vi.fn().mockImplementation(async (s) => s),
  }
})

function createSettings(overrides: Partial<AppSettings> = {}): AppSettings {
  return {
    ...DEFAULT_SETTINGS,
    ...overrides,
  }
}

beforeEach(() => {
  vi.clearAllMocks()
  setLocale('zh-CN')
  Object.defineProperty(window, 'matchMedia', {
    writable: true,
    value: vi.fn().mockReturnValue({ matches: false }),
  })
})

afterEach(() => {
  setLocale('zh-CN')
})

describe('shortcut 工具函数', () => {
  it('默认设置关闭全局快捷键且热键为空', () => {
    expect(DEFAULT_SETTINGS.global_shortcut_enabled).toBe(false)
    expect(DEFAULT_SETTINGS.global_shortcut).toBe('')
  })

  it('按固定修饰键顺序捕获组合键并支持功能键', () => {
    expect(
      captureShortcutFromEvent({
        code: 'KeyR',
        key: 'r',
        ctrlKey: true,
        altKey: true,
        shiftKey: false,
        metaKey: false,
        isComposing: false,
      }),
    ).toEqual({ kind: 'shortcut', value: 'Ctrl+Alt+R' })

    expect(
      captureShortcutFromEvent({
        code: 'Digit5',
        key: '%',
        ctrlKey: false,
        altKey: false,
        shiftKey: true,
        metaKey: true,
        isComposing: false,
      }),
    ).toEqual({ kind: 'shortcut', value: 'Shift+Super+5' })

    expect(
      captureShortcutFromEvent({
        code: 'F8',
        key: 'F8',
        ctrlKey: false,
        altKey: false,
        shiftKey: false,
        metaKey: false,
        isComposing: false,
      }),
    ).toEqual({ kind: 'shortcut', value: 'F8' })

    // 缺少 code 时可回退到 key
    expect(
      captureShortcutFromEvent({
        code: '',
        key: 'k',
        ctrlKey: true,
        altKey: false,
        shiftKey: true,
        metaKey: false,
        isComposing: false,
      }),
    ).toEqual({ kind: 'shortcut', value: 'Ctrl+Shift+K' })
  })

  it('正确处理取消、清空、修饰键、IME 及无效裸键', () => {
    const base = {
      ctrlKey: false,
      altKey: false,
      shiftKey: false,
      metaKey: false,
      isComposing: false,
    }
    expect(captureShortcutFromEvent({ ...base, code: 'Escape', key: 'Escape' })).toEqual({
      kind: 'cancel',
    })
    expect(captureShortcutFromEvent({ ...base, code: 'Backspace', key: 'Backspace' })).toEqual({
      kind: 'clear',
    })
    expect(captureShortcutFromEvent({ ...base, code: 'ControlLeft', key: 'Control', ctrlKey: true })).toEqual({
      kind: 'ignore',
    })
    expect(captureShortcutFromEvent({ ...base, code: 'KeyR', key: 'r', ctrlKey: true, isComposing: true })).toEqual({
      kind: 'ignore',
    })
    expect(captureShortcutFromEvent({ ...base, code: 'KeyR', key: 'r' })).toEqual({
      kind: 'invalid',
      reason: 'modifier_required',
    })
    expect(captureShortcutFromEvent({ ...base, code: 'Unidentified', key: 'Dead', ctrlKey: true })).toEqual({
      kind: 'invalid',
      reason: 'unsupported',
    })
  })

  it('按平台格式化快捷键展示与录制修饰键预览', () => {
    expect(formatShortcutDisplay('Ctrl+Alt+R', 'windows')).toBe('Ctrl + Alt + R')
    expect(formatShortcutDisplay('Super+Alt+R', 'mac')).toBe('Cmd + Option + R')
    expect(formatShortcutDisplay('Super+Shift+R', 'windows')).toBe('Win + Shift + R')
    expect(formatShortcutDisplay('Super+Shift+R', 'other')).toBe('Super + Shift + R')
    expect(formatShortcutDisplay('')).toBe('')

    expect(
      formatPendingModifiers({ ctrlKey: true, altKey: true, shiftKey: false, metaKey: false }),
    ).toContain('Ctrl')
    expect(
      formatPendingModifiers({ ctrlKey: false, altKey: false, shiftKey: false, metaKey: false }),
    ).toBe('')
  })
})

describe('SettingsTab — 全局快捷键唤起设置交互', () => {
  it('默认不启用时不展示快捷键录入框；勾选后可录制并保存', async () => {
    const wrapper = mount(SettingsTab, {
      props: { settings: createSettings() },
      attachTo: document.body,
    })

    expect(wrapper.find('[data-testid="global-shortcut-input"]').exists()).toBe(false)

    // 勾选启用
    const checkbox = wrapper.get('[data-setting-key="global_shortcut_enabled"] input[type="checkbox"]')
    await checkbox.setValue(true)

    const input = wrapper.get('[data-testid="global-shortcut-input"]')
    expect(input.attributes('data-esc-local')).toBeDefined()

    // 聚焦录制框：通知后端暂停当前热键
    await input.trigger('focus')
    expect(setGlobalShortcutPaused).toHaveBeenCalledWith(true)

    // 按无修饰键字母：显示行内提示，不更新快捷键
    await input.trigger('keydown', { code: 'KeyR', key: 'r' })
    expect(wrapper.find('[data-testid="global-shortcut-error"]').text()).toBe(
      t('settings.global_shortcut_modifier_required'),
    )

    // 按合法组合键：填入规范快捷键并自动结束录制恢复热键
    await input.trigger('keydown', { code: 'KeyR', key: 'r', ctrlKey: true, altKey: true })
    expect(wrapper.find('[data-testid="global-shortcut-error"]').exists()).toBe(false)
    expect((input.element as HTMLInputElement).value).toBe('Ctrl + Alt + R')
    expect(setGlobalShortcutPaused).toHaveBeenCalledWith(false)

    // 保存设置
    await wrapper.get('.setting-actions .btn-primary').trigger('click')
    await flushPromises()
    expect(updateSettings).toHaveBeenCalledWith(
      expect.objectContaining({
        global_shortcut_enabled: true,
        global_shortcut: 'Ctrl+Alt+R',
      }),
    )

    wrapper.unmount()
  })

  it('勾选启用但未设置快捷键时阻止保存并提示用户', async () => {
    const ui = useUiStore()
    const toastSpy = vi.spyOn(ui, 'showToast')
    const wrapper = mount(SettingsTab, {
      props: { settings: createSettings({ global_shortcut_enabled: false, global_shortcut: '' }) },
    })

    await wrapper
      .get('[data-setting-key="global_shortcut_enabled"] input[type="checkbox"]')
      .setValue(true)
    await wrapper.get('.setting-actions .btn-primary').trigger('click')
    await flushPromises()

    expect(updateSettings).not.toHaveBeenCalled()
    expect(toastSpy).toHaveBeenCalledWith(t('settings.global_shortcut_required'))

    wrapper.unmount()
  })

  it('支持清除按钮、Backspace 清空与 Esc 取消录制', async () => {
    const wrapper = mount(SettingsTab, {
      props: {
        settings: createSettings({
          global_shortcut_enabled: true,
          global_shortcut: 'Ctrl+Alt+R',
        }),
      },
      attachTo: document.body,
    })

    const input = wrapper.get('[data-testid="global-shortcut-input"]')
    await input.trigger('focus')
    await input.trigger('keydown', { code: 'Escape', key: 'Escape' })
    expect((input.element as HTMLInputElement).value).toBe('Ctrl + Alt + R')
    expect(setGlobalShortcutPaused).toHaveBeenLastCalledWith(false)

    // 点击清除按钮
    await wrapper.get('[data-testid="global-shortcut-clear-btn"]').trigger('click')
    expect((input.element as HTMLInputElement).value).toBe('')
    expect(wrapper.find('[data-testid="global-shortcut-clear-btn"]').exists()).toBe(false)

    wrapper.unmount()
  })
})
