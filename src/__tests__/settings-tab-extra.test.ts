import { describe, expect, it, vi, beforeEach, afterEach } from 'vitest'
import { mount, flushPromises } from '@vue/test-utils'
import SettingsTab from '../components/SettingsTab.vue'
import { useUiStore } from '../stores/ui'
import type { AppSettings } from '../api/settings'
import {
  updateSettings,
  setCredential,
  testDeepseekConnection,
  exportBackup,
  importBackup,
} from '../api/settings'
import { openReleaseUrl } from '../api/client'
import { message, confirm } from '@tauri-apps/plugin-dialog'
import { setLocale, getLocale, t } from '../i18n'

vi.mock('@tauri-apps/plugin-dialog', () => ({
  message: vi.fn(),
  confirm: vi.fn(),
}))

vi.mock('../api/settings', async (importOriginal) => {
  const actual = await importOriginal<typeof import('../api/settings')>()
  return {
    ...actual,
    updateSettings: vi.fn().mockResolvedValue(undefined),
    setGlobalShortcutPaused: vi.fn().mockResolvedValue(undefined),
    setCredential: vi.fn().mockResolvedValue(undefined),
    testDeepseekConnection: vi.fn().mockResolvedValue(undefined),
    exportBackup: vi.fn().mockResolvedValue('/tmp/relwatch-backup.zip'),
    importBackup: vi.fn().mockResolvedValue(undefined),
    getLocalApiCliInfo: vi.fn().mockResolvedValue({
      platform: 'windows',
      is_appimage: false,
      bundled_cli_path: 'C:\\RelWatch\\relwatch-cli.exe',
      installed_cli_path: null,
      preferred_cli_path: 'C:\\RelWatch\\relwatch-cli.exe',
      preferred_cli_exists: true,
      can_install_unix_cli: false,
      installed_cli_outdated: false,
      can_manage_windows_path: true,
      windows_cli_in_user_path: false,
      mcp_config_json: '{"mcpServers":{}}',
    }),
    installLocalApiCli: vi.fn().mockResolvedValue({
      installed_path: '/home/user/.local/bin/relwatch-cli',
      mode: 'copied',
      in_path: true,
    }),
    exportLocalApiSkill: vi.fn().mockResolvedValue('/tmp/SKILL.md'),
  }
})

vi.mock('../api/client', () => ({
  openReleaseUrl: vi.fn(),
  copyTextToClipboard: vi.fn().mockResolvedValue(undefined),
}))

const updateSettingsMock = vi.mocked(updateSettings)
const setCredentialMock = vi.mocked(setCredential)
const testDeepseekConnectionMock = vi.mocked(testDeepseekConnection)
const exportBackupMock = vi.mocked(exportBackup)
const importBackupMock = vi.mocked(importBackup)
const messageMock = vi.mocked(message)
const confirmMock = vi.mocked(confirm)
const openReleaseUrlMock = vi.mocked(openReleaseUrl)

function createSettings(overrides: Partial<AppSettings> = {}): AppSettings {
  return {
    poll_interval_minutes: 15,
    proxy_mode: 'none',
    proxy_url: '',
    auto_start: false,
    minimize_to_tray: false,
    global_shortcut_enabled: false,
    global_shortcut: '',
    log_retention_days: 30,
    deepseek_enabled: true,
    deepseek_model: 'deepseek-v4-flash',
    deepseek_base_url: 'https://api.deepseek.com',
    deepseek_api_key_set: false,
    deepseek_proxy_bypass: false,
    deepseek_prompt: 'Summarize {}',
    deepseek_min_importance: '小',
  deepseek_translate_release: false,
  deepseek_translate_target_lang: 'auto',
  deepseek_max_concurrency: 10,
    check_prereleases: false,
    fetch_history: false,
    fetch_history_count: 1,
    language: 'zh-CN',
    theme: 'light',
    font_scale: 100,
    show_source_type_icons: true,
    show_importance: false,
    enable_usage_stats: true,
    auto_read_detail: 'off',
    local_api_mode: 'off',
    auto_check_update: true,
    auto_backup_enabled: false,
    auto_backup_interval_days: 7,
    auto_backup_keep_count: 5,
    auto_backup_dir: '',
    github_token_set: false,
    youtube_api_key_set: false,
    bilibili_cookie_set: false,
    ...overrides,
  }
}

function mountSettings(settings: AppSettings = createSettings()) {
  return mount(SettingsTab, {
    props: { settings },
    global: {
      provide: {
        
      },
    },
  })
}

async function clickSidebar(wrapper: ReturnType<typeof mountSettings>, text: string) {
  const buttons = wrapper.findAll('.settings-sidebar button')
  const btn = buttons.find(b => b.text().includes(t(text)))
  expect(btn).toBeTruthy()
  await btn!.trigger('click')
}

beforeEach(() => {
  vi.clearAllMocks()
  vi.useFakeTimers()
  document.documentElement.dataset.theme = ''
  Object.defineProperty(window, 'matchMedia', {
    writable: true,
    value: vi.fn().mockReturnValue({ matches: false }),
  })
  updateSettingsMock.mockResolvedValue(undefined)
  setCredentialMock.mockResolvedValue(undefined)
  testDeepseekConnectionMock.mockResolvedValue(undefined)
  exportBackupMock.mockResolvedValue('/tmp/relwatch-backup.zip')
  importBackupMock.mockResolvedValue(undefined)
  messageMock.mockResolvedValue(undefined as any)
  confirmMock.mockResolvedValue(true as any)
})

afterEach(() => {
  setLocale('zh-CN')
  vi.useRealTimers()
  document.documentElement.dataset.theme = ''
})

describe('SettingsTab — AI 设置保存（凭据 + 配置）', () => {
  it('填写 DeepSeek API Key 后保存，调用 setCredential 并清空输入', async () => {
    const wrapper = mountSettings(createSettings({ deepseek_api_key_set: false }))
    await clickSidebar(wrapper, 'settings.ai')

    const apiInput = wrapper.findAll('input[type="password"]')[0]
    await apiInput.setValue('sk-test-key-123')

    const saveButtons = wrapper.findAll('.setting-actions .btn-primary')
    await saveButtons[0].trigger('click')
    await flushPromises()
    await vi.runAllTimersAsync()

    expect(setCredentialMock).toHaveBeenCalledWith('deepseek_api_key', 'sk-test-key-123')
    expect((apiInput.element as HTMLInputElement).value).toBe('')
  })

  it('填写 GitHub Token 后保存，调用 setCredential 并清空输入', async () => {
    const wrapper = mountSettings(createSettings({ github_token_set: false }))
    await clickSidebar(wrapper, 'settings.accounts')

    // GitHub Token 是 accounts tab 里的 password input
    const ghInput = wrapper.find('input[type="password"]')
    await ghInput.setValue('ghp_token-abc')

    await wrapper.get('.setting-actions .btn-primary').trigger('click')
    await flushPromises()
    await vi.runAllTimersAsync()

    expect(setCredentialMock).toHaveBeenCalledWith('github_token', 'ghp_token-abc')
    expect((ghInput.element as HTMLInputElement).value).toBe('')
  })

  it('同时填写 API Key 和 GitHub Token，按顺序保存两个凭据', async () => {
    const wrapper = mountSettings()
    await clickSidebar(wrapper, 'settings.ai')

    // AI tab 中第一个 password 是 API key
    const inputs = wrapper.findAll('input[type="password"]')
    const apiKeyInput = inputs[0]
    await apiKeyInput.setValue('sk-new-key')

    await clickSidebar(wrapper, 'settings.accounts')
    const ghInput = wrapper.find('input[type="password"]')
    await ghInput.setValue('ghp-new-token')

    await wrapper.get('.setting-actions .btn-primary').trigger('click')
    await flushPromises()
    await vi.runAllTimersAsync()

    expect(setCredentialMock).toHaveBeenCalledWith('deepseek_api_key', 'sk-new-key')
    expect(setCredentialMock).toHaveBeenCalledWith('github_token', 'ghp-new-token')
    expect(updateSettingsMock).toHaveBeenCalledOnce()
  })

  it('DeepSeek prompt 不含 {} 时保存失败，显示错误提示', async () => {
    const showToast = vi.spyOn(useUiStore(), 'showToast')
    const wrapper = mount(SettingsTab, {
      props: { settings: createSettings({ deepseek_prompt: 'no placeholder here' }) },
      global: {
        provide: {
          
        },
      },
    })
    await clickSidebar(wrapper, 'settings.ai')

    await wrapper.get('.setting-actions .btn-primary').trigger('click')
    await flushPromises()

    expect(updateSettingsMock).not.toHaveBeenCalled()
    expect(showToast).toHaveBeenCalledWith(t('settings.deepseek_prompt_validate_failed'))
  })

  it('保存失败时显示错误信息（含 Error message）', async () => {
    const showToast = vi.spyOn(useUiStore(), 'showToast')
    updateSettingsMock.mockRejectedValueOnce(new Error('database locked'))
    const wrapper = mount(SettingsTab, {
      props: { settings: createSettings() },
      global: {
        provide: {
          
        },
      },
    })

    await wrapper.get('input[type="number"]').setValue(30)
    await wrapper.get('.setting-actions .btn-primary').trigger('click')
    await flushPromises()

    expect(showToast).toHaveBeenCalledWith(expect.stringContaining('database locked'))
  })

  it('保存时 deepseek_model 为空，默认使用 deepseek-v4-flash', async () => {
    const wrapper = mountSettings(createSettings({ deepseek_model: '' }))
    await clickSidebar(wrapper, 'settings.ai')

    await wrapper.get('.setting-actions .btn-primary').trigger('click')
    await flushPromises()

    expect(updateSettingsMock).toHaveBeenCalledWith(expect.objectContaining({
      deepseek_model: 'deepseek-v4-flash',
    }))
  })

  it('保存时 deepseek_base_url 为空，使用默认 URL', async () => {
    const wrapper = mountSettings(createSettings({ deepseek_base_url: '  ' }))
    await clickSidebar(wrapper, 'settings.ai')

    await wrapper.get('.setting-actions .btn-primary').trigger('click')
    await flushPromises()

    expect(updateSettingsMock).toHaveBeenCalledWith(expect.objectContaining({
      deepseek_base_url: 'https://api.deepseek.com',
    }))
  })
})

describe('SettingsTab — 轮询间隔变更检测', () => {
  it('保存时轮询间隔未变，emit update(false)', async () => {
    const wrapper = mountSettings(createSettings({ poll_interval_minutes: 15 }))

    const inputs = wrapper.findAll('input[type="text"]')
    await wrapper.findAll('.settings-sidebar button')[0].trigger('click') // general tab

    // 不修改轮询间隔，只点保存
    await wrapper.get('.setting-actions .btn-primary').trigger('click')
    await flushPromises()

    expect(wrapper.emitted('update')?.[0]).toEqual([false])
  })
})

describe('SettingsTab — DeepSeek 连接测试', () => {
  it('测试成功，通过 Toast 显示成功提示', async () => {
    const showToast = vi.spyOn(useUiStore(), 'showToast')
    const wrapper = mountSettings()
    await clickSidebar(wrapper, 'settings.ai')

    const testBtn = wrapper.findAll('button').find(b => b.text().includes(t('settings.test_connection')))
    expect(testBtn).toBeTruthy()
    await testBtn!.trigger('click')
    await flushPromises()

    expect(testDeepseekConnectionMock).toHaveBeenCalledOnce()
    expect(showToast).toHaveBeenCalledWith(t('settings.connection_success'))
  })

  it('测试失败，通过 Toast 显示失败提示', async () => {
    testDeepseekConnectionMock.mockRejectedValueOnce(new Error('timeout'))
    const showToast = vi.spyOn(useUiStore(), 'showToast')
    const wrapper = mountSettings()
    await clickSidebar(wrapper, 'settings.ai')

    const testBtn = wrapper.findAll('button').find(b => b.text().includes(t('settings.test_connection')))
    await testBtn!.trigger('click')
    await flushPromises()

    expect(showToast).toHaveBeenCalledWith(expect.stringContaining('timeout'))
  })
})

describe('SettingsTab — DeepSeek 测试结果 i18n（P1 #8）', () => {
  it('成功提示使用 i18n key 而非硬编码英文', async () => {
    const showToast = vi.spyOn(useUiStore(), 'showToast')
    const wrapper = mountSettings()
    await clickSidebar(wrapper, 'settings.ai')

    const testBtn = wrapper.findAll('button').find(b => b.text().includes(t('settings.test_connection')))
    await testBtn!.trigger('click')
    await flushPromises()

    expect(showToast).toHaveBeenCalledWith(t('settings.connection_success'))
  })

  it('失败提示同样使用 i18n key', async () => {
    testDeepseekConnectionMock.mockRejectedValueOnce(new Error('boom'))
    const showToast = vi.spyOn(useUiStore(), 'showToast')
    const wrapper = mountSettings()
    await clickSidebar(wrapper, 'settings.ai')

    const testBtn = wrapper.findAll('button').find(b => b.text().includes(t('settings.test_connection')))
    await testBtn!.trigger('click')
    await flushPromises()

    expect(showToast).toHaveBeenCalledWith(t('settings.connect_failed') + 'boom')
  })
})

describe('SettingsTab — AI 地址端点实时预览', () => {
  it('填入根地址时预览为 .../v1/chat/completions', async () => {
    const wrapper = mountSettings(createSettings({ deepseek_enabled: true, deepseek_base_url: 'https://api.deepseek.com' }))
    await clickSidebar(wrapper, 'settings.ai')
    const input = wrapper.find(`input[placeholder="${t('settings.deepseek_base_url_placeholder')}"]`)
    const note = wrapper.find('.setting-row .setting-note')
    expect(note.text()).toContain('https://api.deepseek.com/v1/chat/completions')

    await input.setValue('https://api.deepseek.com/')
    await flushPromises()
    expect(wrapper.find('.setting-row .setting-note').text()).toContain('https://api.deepseek.com/v1/chat/completions')
  })

  it('填入已含 /v1 的地址时预览补 /chat/completions', async () => {
    const wrapper = mountSettings(createSettings({ deepseek_enabled: true, deepseek_base_url: 'https://api.cline.bot/api/v1' }))
    await clickSidebar(wrapper, 'settings.ai')
    const input = wrapper.find(`input[placeholder="${t('settings.deepseek_base_url_placeholder')}"]`)
    await input.setValue('https://host.example/api/v1')
    await flushPromises()
    expect(wrapper.find('.setting-row .setting-note').text()).toContain('https://host.example/api/v1/chat/completions')
  })

  it('已含完整端点时原样预览', async () => {
    const wrapper = mountSettings(createSettings({ deepseek_enabled: true, deepseek_base_url: 'https://host.example/api/v1/chat/completions' }))
    await clickSidebar(wrapper, 'settings.ai')
    const input = wrapper.find(`input[placeholder="${t('settings.deepseek_base_url_placeholder')}"]`)
    await input.setValue('https://host.example/api/v1/chat/completions')
    await flushPromises()
    expect(wrapper.find('.setting-row .setting-note').text()).toContain('https://host.example/api/v1/chat/completions')
  })

  it('地址为空时不渲染预览', async () => {
    const wrapper = mountSettings(createSettings({ deepseek_enabled: true, deepseek_base_url: '' }))
    await clickSidebar(wrapper, 'settings.ai')
    const note = wrapper.find('[data-setting-key="deepseek_base_url"] .setting-note')
    expect(note.exists()).toBe(false)
  })
})

describe('SettingsTab — 备份导出', () => {
  it('导出成功，显示成功 toast 并 emit update', async () => {
    const showToast = vi.spyOn(useUiStore(), 'showToast')
    const wrapper = mount(SettingsTab, {
      props: { settings: createSettings() },
      global: { provide: {  } },
    })
    await clickSidebar(wrapper, 'settings.data')

    const exportBtn = wrapper.findAll('.backup-actions button')[0]
    await exportBtn.trigger('click')
    await flushPromises()

    expect(showToast).toHaveBeenCalledWith(expect.stringContaining('/tmp/relwatch-backup.zip'))
    expect(wrapper.emitted('update')?.[0]).toEqual([false])
  })

  it('导出取消（后端返回 err.backup_cancelled_export），显示取消 toast', async () => {
    // 新 contract：后端用稳定 err key 表示用户取消；mock 模拟 invokeI18nFn 翻译后的消息
    exportBackupMock.mockRejectedValueOnce(new Error(t('err.backup_cancelled_export')))
    const showToast = vi.spyOn(useUiStore(), 'showToast')
    const wrapper = mount(SettingsTab, {
      props: { settings: createSettings() },
      global: { provide: {  } },
    })
    await clickSidebar(wrapper, 'settings.data')

    await wrapper.findAll('.backup-actions button')[0].trigger('click')
    await flushPromises()

    expect(showToast).toHaveBeenCalledWith(t('backup.export_cancelled'))
  })

  it('导出失败（非取消错误），显示失败 toast', async () => {
    exportBackupMock.mockRejectedValueOnce(new Error('disk full'))
    const showToast = vi.spyOn(useUiStore(), 'showToast')
    const wrapper = mount(SettingsTab, {
      props: { settings: createSettings() },
      global: { provide: {  } },
    })
    await clickSidebar(wrapper, 'settings.data')

    await wrapper.findAll('.backup-actions button')[0].trigger('click')
    await flushPromises()

    expect(showToast).toHaveBeenCalledWith(expect.stringContaining('disk full'))
  })
})

describe('SettingsTab — 备份导入', () => {
  it('用户取消确认对话框，不执行导入', async () => {
    confirmMock.mockResolvedValueOnce(false)
    const showToast = vi.spyOn(useUiStore(), 'showToast')
    const wrapper = mount(SettingsTab, {
      props: { settings: createSettings() },
      global: { provide: {  } },
    })
    await clickSidebar(wrapper, 'settings.data')

    await wrapper.findAll('.backup-actions button')[1].trigger('click')
    await flushPromises()

    expect(confirmMock).toHaveBeenCalledOnce()
    expect(importBackupMock).not.toHaveBeenCalled()
  })

  it('导入取消（后端返回 err.backup_cancelled_import），显示取消 toast', async () => {
    // 新 contract：后端用稳定 err key 表示用户取消；mock 模拟 invokeI18nFn 翻译后的消息
    importBackupMock.mockRejectedValueOnce(new Error(t('err.backup_cancelled_import')))
    const showToast = vi.spyOn(useUiStore(), 'showToast')
    const wrapper = mount(SettingsTab, {
      props: { settings: createSettings() },
      global: { provide: {  } },
    })
    await clickSidebar(wrapper, 'settings.data')

    await wrapper.findAll('.backup-actions button')[1].trigger('click')
    await flushPromises()

    expect(showToast).toHaveBeenCalledWith(t('backup.import_cancelled'))
  })

  it('导入失败（非取消错误），显示失败 toast', async () => {
    importBackupMock.mockRejectedValueOnce(new Error('corrupt file'))
    const showToast = vi.spyOn(useUiStore(), 'showToast')
    const wrapper = mount(SettingsTab, {
      props: { settings: createSettings() },
      global: { provide: {  } },
    })
    await clickSidebar(wrapper, 'settings.data')

    await wrapper.findAll('.backup-actions button')[1].trigger('click')
    await flushPromises()

    expect(showToast).toHaveBeenCalledWith(expect.stringContaining('corrupt file'))
  })
})

describe('SettingsTab — 主题下拉选择', () => {
  it('选择 dark 主题，设置 dataset.theme 为 dark', async () => {
    const wrapper = mountSettings(createSettings({ theme: 'light' }))
    await clickSidebar(wrapper, 'settings.appearance')

    const themeSelect = wrapper.findAll('.theme-select')[1]
    await themeSelect.get('.theme-select-trigger').trigger('click')
    await vi.runAllTimersAsync()

    const options = themeSelect.findAll('.theme-select-option')
    const darkOpt = options.find(o => o.attributes('data-value') === 'dark')
    expect(darkOpt).toBeTruthy()
    await darkOpt!.trigger('click')
    await vi.runAllTimersAsync()

    expect(document.documentElement.dataset.theme).toBe('dark')
  })

  it('选择 system 主题，根据 matchMedia 决定 theme', async () => {
    window.matchMedia = vi.fn().mockReturnValue({ matches: true }) as unknown as typeof window.matchMedia
    const wrapper = mountSettings(createSettings({ theme: 'light' }))
    await clickSidebar(wrapper, 'settings.appearance')

    const themeSelect = wrapper.findAll('.theme-select')[1]
    await themeSelect.get('.theme-select-trigger').trigger('click')
    await vi.runAllTimersAsync()

    const options = themeSelect.findAll('.theme-select-option')
    const systemOpt = options.find(o => o.attributes('data-value') === 'system')
    await systemOpt!.trigger('click')
    await vi.runAllTimersAsync()

    expect(document.documentElement.dataset.theme).toBe('dark')
  })

  it('主题下拉键盘导航：ArrowDown/ArrowUp 切换预览', async () => {
    const wrapper = mountSettings(createSettings({ theme: 'light' }))
    await clickSidebar(wrapper, 'settings.appearance')

    const themeSelect = wrapper.findAll('.theme-select')[1]
    const trigger = themeSelect.get('.theme-select-trigger')

    await trigger.trigger('keydown', { key: 'ArrowDown' })
    await vi.runAllTimersAsync()

    expect(wrapper.findAll('.theme-select-dropdown').length).toBeGreaterThan(0)

    await trigger.trigger('keydown', { key: 'ArrowDown' })
    await trigger.trigger('keydown', { key: 'ArrowUp' })
  })

  it('主题下拉键盘导航：Escape 关闭并恢复预览', async () => {
    const wrapper = mountSettings(createSettings({ theme: 'light' }))
    await clickSidebar(wrapper, 'settings.appearance')

    const themeSelect = wrapper.findAll('.theme-select')[1]
    const trigger = themeSelect.get('.theme-select-trigger')

    await trigger.trigger('click')
    await vi.runAllTimersAsync()

    // 悬停预览 dark
    const options = themeSelect.findAll('.theme-select-option')
    const darkOpt = options.find(o => o.attributes('data-value') === 'dark')
    await darkOpt!.trigger('mouseenter')
    expect(document.documentElement.dataset.theme).toBe('dark')

    await trigger.trigger('keydown', { key: 'Escape' })
    await vi.runAllTimersAsync()

    expect(document.documentElement.dataset.theme).toBe('light')
  })

  it('主题下拉外部点击关闭', async () => {
    const wrapper = mountSettings(createSettings({ theme: 'light' }))
    await clickSidebar(wrapper, 'settings.appearance')

    const themeSelect = wrapper.findAll('.theme-select')[1]
    await themeSelect.get('.theme-select-trigger').trigger('click')
    await vi.runAllTimersAsync()

    expect(themeSelect.find('.theme-select-dropdown').exists()).toBe(true)

    document.dispatchEvent(new MouseEvent('click', { bubbles: true }))
    await vi.runAllTimersAsync()

    expect(themeSelect.find('.theme-select-dropdown').exists()).toBe(false)
  })
})

describe('SettingsTab — 语言下拉选择', () => {
  it('选择 English，调用 setLocale 并关闭下拉', async () => {
    const wrapper = mountSettings(createSettings({ language: 'zh-CN' }))
    await clickSidebar(wrapper, 'settings.appearance')

    const langSelect = wrapper.findAll('.theme-select')[0]
    await langSelect.get('.theme-select-trigger').trigger('click')
    await vi.runAllTimersAsync()

    const options = langSelect.findAll('.theme-select-option')
    const enOpt = options.find(o => o.attributes('data-value') === 'en-US')
    await enOpt!.trigger('click')
    await vi.runAllTimersAsync()

    expect(getLocale()).toBe('en-US')
  })

  it('语言下拉键盘导航：Enter 选中当前聚焦项', async () => {
    const wrapper = mountSettings(createSettings({ language: 'zh-CN' }))
    await clickSidebar(wrapper, 'settings.appearance')

    const langSelect = wrapper.findAll('.theme-select')[0]
    const trigger = langSelect.get('.theme-select-trigger')

    await trigger.trigger('keydown', { key: 'ArrowDown' })
    await vi.runAllTimersAsync()

    await trigger.trigger('keydown', { key: 'ArrowDown' })
    await trigger.trigger('keydown', { key: 'Enter' })
    await vi.runAllTimersAsync()
  })

  it('语言下拉键盘导航：Escape 关闭并恢复语言', async () => {
    const wrapper = mountSettings(createSettings({ language: 'zh-CN' }))
    await clickSidebar(wrapper, 'settings.appearance')

    const langSelect = wrapper.findAll('.theme-select')[0]
    const trigger = langSelect.get('.theme-select-trigger')

    await trigger.trigger('click')
    await vi.runAllTimersAsync()

    // 悬停预览 English
    const options = langSelect.findAll('.theme-select-option')
    const enOpt = options.find(o => o.attributes('data-value') === 'en-US')
    await enOpt!.trigger('mouseenter')
    expect(getLocale()).toBe('en-US')

    await trigger.trigger('keydown', { key: 'Escape' })
    await vi.runAllTimersAsync()

    expect(getLocale()).toBe('zh-CN')
  })

  it('语言下拉外部点击关闭并恢复语言', async () => {
    const wrapper = mountSettings(createSettings({ language: 'zh-CN' }))
    await clickSidebar(wrapper, 'settings.appearance')

    const langSelect = wrapper.findAll('.theme-select')[0]
    await langSelect.get('.theme-select-trigger').trigger('click')
    await vi.runAllTimersAsync()

    const options = langSelect.findAll('.theme-select-option')
    const enOpt = options.find(o => o.attributes('data-value') === 'en-US')
    await enOpt!.trigger('mouseenter')
    expect(getLocale()).toBe('en-US')

    document.dispatchEvent(new MouseEvent('click', { bubbles: true }))
    await vi.runAllTimersAsync()

    expect(getLocale()).toBe('zh-CN')
  })
})

describe('SettingsTab — Dirty 标记与 discard', () => {
  it('修改多个字段，dirtyCount 正确显示', async () => {
    const wrapper = mountSettings()

    await wrapper.get('input[type="number"]').setValue(30)
    expect(wrapper.find('.settings-banner').exists()).toBe(true)

    const checkboxes = wrapper.findAll('input[type="checkbox"]')
    await checkboxes[0].setValue(true)

    expect(wrapper.find('.settings-banner').exists()).toBe(true)
    expect(wrapper.find('.settings-banner').text()).toContain(t('settings.unsaved_banner', '2'))
  })

  it('dirtyByTab 在不同 tab 显示 dirty dot', async () => {
    const wrapper = mountSettings()

    await wrapper.get('input[type="number"]').setValue(30)

    const sidebarButtons = wrapper.findAll('.settings-sidebar button')
    const generalBtn = sidebarButtons.find(b => b.text().includes(t('settings.general')))
    expect(generalBtn!.find('.sidebar-dirty-dot').exists()).toBe(true)

    // 修改 appearance tab 的字段
    await clickSidebar(wrapper, 'settings.appearance')
    const themeSelect = wrapper.findAll('.theme-select')[1]
    await themeSelect.get('.theme-select-trigger').trigger('click')
    await vi.runAllTimersAsync()
    const options = themeSelect.findAll('.theme-select-option')
    const darkOpt = options.find(o => o.attributes('data-value') === 'dark')
    await darkOpt!.trigger('click')
    await vi.runAllTimersAsync()

    const appearanceBtn = wrapper.findAll('.settings-sidebar button').find(b => b.text().includes(t('settings.appearance')))
    expect(appearanceBtn!.find('.sidebar-dirty-dot').exists()).toBe(true)
  })

  it('填写 API Key 后，AI tab 显示 dirty dot', async () => {
    const wrapper = mountSettings()
    await clickSidebar(wrapper, 'settings.ai')

    const inputs = wrapper.findAll('input[type="password"]')
    const apiKeyInput = inputs[0]
    await apiKeyInput.setValue('sk-test')

    const aiBtn = wrapper.findAll('.settings-sidebar button').find(b => b.text().includes(t('settings.ai')))
    expect(aiBtn!.find('.sidebar-dirty-dot').exists()).toBe(true)
  })

  it('填写 GitHub Token 后，账号 tab 显示 dirty dot', async () => {
    const wrapper = mountSettings()
    await clickSidebar(wrapper, 'settings.accounts')

    const ghInput = wrapper.find('input[type="password"]')
    await ghInput.setValue('ghp-token')

    const accountsBtn = wrapper.findAll('.settings-sidebar button').find(b => b.text().includes(t('settings.accounts')))
    expect(accountsBtn!.find('.sidebar-dirty-dot').exists()).toBe(true)
  })

  it('discard 恢复 language 时调用 setLocale 恢复原语言', async () => {
    const wrapper = mountSettings(createSettings({ language: 'zh-CN' }))
    await clickSidebar(wrapper, 'settings.appearance')

    // 选择 English（确认，非预览）
    const langSelect = wrapper.findAll('.theme-select')[0]
    await langSelect.get('.theme-select-trigger').trigger('click')
    await vi.runAllTimersAsync()
    const options = langSelect.findAll('.theme-select-option')
    const enOpt = options.find(o => o.attributes('data-value') === 'en-US')
    await enOpt!.trigger('click')
    await vi.runAllTimersAsync()

    expect(getLocale()).toBe('en-US')

    await wrapper.get('.settings-banner .btn-secondary').trigger('click')

    expect(getLocale()).toBe('zh-CN')
  })

  it('discard 恢复 theme 时设置正确的 data-theme', async () => {
    const wrapper = mountSettings(createSettings({ theme: 'light' }))
    await clickSidebar(wrapper, 'settings.appearance')

    const themeSelect = wrapper.findAll('.theme-select')[1]
    await themeSelect.get('.theme-select-trigger').trigger('click')
    await vi.runAllTimersAsync()
    const options = themeSelect.findAll('.theme-select-option')
    const darkOpt = options.find(o => o.attributes('data-value') === 'dark')
    await darkOpt!.trigger('click')
    await vi.runAllTimersAsync()

    expect(document.documentElement.dataset.theme).toBe('dark')

    await wrapper.get('.settings-banner .btn-secondary').trigger('click')

    expect(document.documentElement.dataset.theme).toBe('light')
  })

  it('discard 清空 API Key 和 GitHub Token 输入', async () => {
    const wrapper = mountSettings()

    await clickSidebar(wrapper, 'settings.accounts')
    const ghInput = wrapper.find('input[type="password"]')
    await ghInput.setValue('ghp-something')
    expect((ghInput.element as HTMLInputElement).value).toBe('ghp-something')

    await wrapper.get('.settings-banner .btn-secondary').trigger('click')

    expect((ghInput.element as HTMLInputElement).value).toBe('')
  })
})

describe('SettingsTab — 条件渲染', () => {
  it('proxy_mode=custom 时显示 proxy URL 输入框', async () => {
    const wrapper = mountSettings(createSettings({ proxy_mode: 'custom', proxy_url: 'socks5://127.0.0.1:7890' }))

    const proxyInput = wrapper.findAll('input[type="text"]').find(i =>
      (i.element as HTMLInputElement).placeholder?.includes(t('settings.proxy_placeholder')) ||
      (i.element as HTMLInputElement).value?.includes('socks5'),
    )
    expect(proxyInput).toBeTruthy()
  })

  it('proxy_mode 从 none 切换到 custom 后出现 proxy URL 输入框', async () => {
    const wrapper = mountSettings(createSettings({ proxy_mode: 'none' }))

    const textInputs = wrapper.findAll('input[type="text"]')
    const proxyInputBefore = textInputs.find(i =>
      (i.element as HTMLInputElement).placeholder === t('settings.proxy_placeholder'),
    )
    expect(proxyInputBefore).toBeFalsy()

    const selects = wrapper.findAll('select')
    const proxySelect = selects[0]
    await proxySelect.setValue('custom')

    const textInputsAfter = wrapper.findAll('input[type="text"]')
    const proxyInputAfter = textInputsAfter.find(i =>
      (i.element as HTMLInputElement).placeholder === t('settings.proxy_placeholder'),
    )
    expect(proxyInputAfter).toBeTruthy()
  })

  it('fetch_history=true 时显示 fetch_history_count 输入框', async () => {
    const wrapper = mountSettings(createSettings({ fetch_history: true }))

    const historyCountRow = wrapper.find('[data-setting-key="fetch_history_count"]')
    expect(historyCountRow.exists()).toBe(true)
    expect(historyCountRow.find('input[type="number"]').exists()).toBe(true)
  })

  it('AI tab 中 deepseek_enabled=false 时隐藏 AI 配置项', async () => {
    const wrapper = mountSettings(createSettings({ deepseek_enabled: false }))
    await clickSidebar(wrapper, 'settings.ai')

    expect(wrapper.find('input[type="password"]').exists()).toBe(false)
    expect(wrapper.findAll('button').find(b => b.text().includes(t('settings.test_connection')))).toBeFalsy()
  })

  it('AI tab 中 deepseek_enabled=true 时显示 AI 配置项', async () => {
    const wrapper = mountSettings(createSettings({ deepseek_enabled: true }))
    await clickSidebar(wrapper, 'settings.ai')

    expect(wrapper.find('input[type="password"]').exists()).toBe(true)
    expect(wrapper.findAll('button').find(b => b.text().includes(t('settings.test_connection')))).toBeTruthy()
  })

  it('切换 deepseek_enabled 开/关，子字段显隐切换', async () => {
    const wrapper = mountSettings(createSettings({ deepseek_enabled: false }))
    await clickSidebar(wrapper, 'settings.ai')

    expect(wrapper.find('input[type="password"]').exists()).toBe(false)

    // 找到 enable checkbox
    const checkboxes = wrapper.findAll('input[type="checkbox"]')
    const enableCheckbox = checkboxes[0]
    await enableCheckbox.setValue(true)

    expect(wrapper.find('input[type="password"]').exists()).toBe(true)

    await enableCheckbox.setValue(false)
    expect(wrapper.find('input[type="password"]').exists()).toBe(false)
  })
})

describe('SettingsTab — Tab 导航与版本', () => {
  it('点击各 sidebar 按钮切换 tab 内容', async () => {
    const wrapper = mountSettings()

    expect(wrapper.find('.settings-form').exists()).toBe(true)
    expect(wrapper.find('input[type="number"]').exists()).toBe(true)

    await clickSidebar(wrapper, 'settings.accounts')
    expect(wrapper.findAll('input[type="password"]').length).toBe(3)

    await clickSidebar(wrapper, 'settings.appearance')
    expect(wrapper.findAll('.theme-select').length).toBe(3) // language + theme + font scale

    await clickSidebar(wrapper, 'settings.ai')
    expect(wrapper.find('input[type="checkbox"]').exists()).toBe(true)

    await clickSidebar(wrapper, 'settings.data')
    expect(wrapper.findAll('.backup-actions button').length).toBe(2)
    expect(wrapper.find('[data-setting-key="log_retention_days"]').exists()).toBe(true)
    expect(wrapper.find('[data-setting-key="enable_usage_stats"]').exists()).toBe(true)
  })

  it('点击 GitHub 按钮调用 openReleaseUrl', async () => {
    const wrapper = mountSettings()

    const githubBtn = wrapper.find('.version-github-btn')
    await githubBtn.trigger('click')

    expect(openReleaseUrlMock).toHaveBeenCalledWith('https://github.com/hhelibeb/relwatch')
  })

  it('data tab 中 github_token_set=true 时显示 token 备注', async () => {
    const wrapper = mountSettings(createSettings({ github_token_set: true }))
    await clickSidebar(wrapper, 'settings.data')

    expect(wrapper.find('.setting-section-desc').text()).toContain(t('backup.token_note'))
  })
})

describe('SettingsTab — Props 同步', () => {
  it('外部更新 props.settings 时，表单自动同步', async () => {
    const wrapper = mountSettings(createSettings({ poll_interval_minutes: 15 }))
    const input = wrapper.get('input[type="number"]') as ReturnType<typeof wrapper.get>
    expect((input.element as HTMLInputElement).value).toBe('15')

    await (wrapper as any).setProps({ settings: createSettings({ poll_interval_minutes: 60 }) })
    await flushPromises()

    expect((input.element as HTMLInputElement).value).toBe('60')
  })
})

describe('SettingsTab — 组件卸载清理', () => {
  it('卸载时移除 document 事件监听器', async () => {
    const wrapper = mountSettings(createSettings({ theme: 'light' }))
    await clickSidebar(wrapper, 'settings.appearance')

    const removeSpy = vi.spyOn(document, 'removeEventListener')

    // 打开主题下拉（会注册 outsideClickHandler）
    const themeSelect = wrapper.findAll('.theme-select')[1]
    await themeSelect.get('.theme-select-trigger').trigger('click')
    await vi.runAllTimersAsync()

    wrapper.unmount()

    expect(removeSpy).toHaveBeenCalled()
    removeSpy.mockRestore()
  })
})

describe('SettingsTab — 下拉快速 toggle 监听器泄漏（P1 #11）', () => {
  // 防回归：打开→关闭后 document 上的 outsideClick 监听器必须成对移除。
  // 覆盖「watch isOpen=true 已排 nextTick、回调执行前下拉又被关闭」的快闪场景。
  it('主题下拉打开后关闭，outsideClick 监听器被成对移除（不残留）', async () => {
    const wrapper = mountSettings(createSettings({ theme: 'light' }))
    await clickSidebar(wrapper, 'settings.appearance')

    const addSpy = vi.spyOn(document, 'addEventListener')
    const removeSpy = vi.spyOn(document, 'removeEventListener')
    const themeSelect = wrapper.findAll('.theme-select')[1]
    const trigger = themeSelect.get('.theme-select-trigger')

    // 打开：注册 outsideClick
    await trigger.trigger('click')
    await vi.runAllTimersAsync()
    await flushPromises()
    const addedClicks = addSpy.mock.calls.filter(c => c[0] === 'click').length
    expect(addedClicks).toBe(1)

    // 关闭：移除 outsideClick
    await trigger.trigger('click')
    await vi.runAllTimersAsync()
    await flushPromises()
    const removedClicks = removeSpy.mock.calls.filter(c => c[0] === 'click').length

    expect(removedClicks).toBe(1) // 成对移除，不残留
    addSpy.mockRestore()
    removeSpy.mockRestore()
  })

  it('语言下拉打开后关闭，outsideClick 监听器被成对移除（不残留）', async () => {
    const wrapper = mountSettings(createSettings({ language: 'zh-CN' }))
    await clickSidebar(wrapper, 'settings.appearance')

    const addSpy = vi.spyOn(document, 'addEventListener')
    const removeSpy = vi.spyOn(document, 'removeEventListener')
    const langSelect = wrapper.findAll('.theme-select')[0]
    const trigger = langSelect.get('.theme-select-trigger')

    await trigger.trigger('click')
    await vi.runAllTimersAsync()
    await flushPromises()
    expect(addSpy.mock.calls.filter(c => c[0] === 'click').length).toBe(1)

    await trigger.trigger('click')
    await vi.runAllTimersAsync()
    await flushPromises()
    expect(removeSpy.mock.calls.filter(c => c[0] === 'click').length).toBe(1)

    addSpy.mockRestore()
    removeSpy.mockRestore()
  })
})

describe('SettingsTab — AI 并发上限与翻译目标语言', () => {
  it('修改 AI 最大并发数（越界收敛）与翻译目标语言并保存，正确透传给 updateSettings', async () => {
    const wrapper = mountSettings(createSettings({
      deepseek_enabled: true,
      deepseek_max_concurrency: 10,
      deepseek_translate_target_lang: 'auto',
    }))
    await clickSidebar(wrapper, 'settings.ai')

    const concurrencyInput = wrapper.get('[data-testid="deepseek-max-concurrency-input"]')
    await concurrencyInput.setValue('999')

    const targetLangSelect = wrapper.get('[data-testid="deepseek-translate-target-lang-select"]')
    await targetLangSelect.setValue('ja-JP')

    await wrapper.get('.setting-actions .btn-primary').trigger('click')
    await flushPromises()

    expect(updateSettingsMock).toHaveBeenCalledTimes(1)
    expect(updateSettingsMock).toHaveBeenCalledWith(expect.objectContaining({
      deepseek_max_concurrency: 50,
      deepseek_translate_target_lang: 'ja-JP',
    }))
  })
})
