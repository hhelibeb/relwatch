import { describe, expect, it, vi, beforeEach, afterEach } from 'vitest'
import { mount, flushPromises } from '@vue/test-utils'
import { defineComponent } from 'vue'
import { storeToRefs } from 'pinia'
import SettingsTab from '../components/SettingsTab.vue'
import { useSettingsStore } from '../stores/settings'
import { useAutomationStore } from '../stores/automation'
import {
  defaultAutomationSettings,
  getAutomationSettings,
  saveAutomationSettings,
} from '../api/automation'
import type { AppSettings, LocalApiCliInfo } from '../api/settings'
import {
  updateSettings,
  setCredential,
  importBackup,
  getAutoBackupInfo,
  pickAutoBackupDir,
  getLocalApiCliInfo,
  installLocalApiCli,
  setLocalApiCliWindowsPath,
  exportLocalApiSkill,
} from '../api/settings'
import { copyTextToClipboard } from '../api/client'
import { confirm } from '@tauri-apps/plugin-dialog'
import { setLocale, getLocale, t } from '../i18n'

vi.mock('@tauri-apps/plugin-dialog', () => ({
  message: vi.fn(),
  confirm: vi.fn(),
}))

const { DEFAULT_CLI_INFO } = vi.hoisted(() => ({
  DEFAULT_CLI_INFO: {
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
    mcp_config_json: '{"mcpServers":{"relwatch":{"command":"C:\\\\RelWatch\\\\relwatch-cli.exe","args":["mcp"]}}}',
  } as LocalApiCliInfo,
}))

vi.mock('../api/settings', async (importOriginal) => {
  const actual = await importOriginal<typeof import('../api/settings')>()
  return {
    ...actual,
    updateSettings: vi.fn().mockResolvedValue(undefined),
    setGlobalShortcutPaused: vi.fn().mockResolvedValue(undefined),
    setCredential: vi.fn().mockResolvedValue(undefined),
    testDeepseekConnection: vi.fn().mockResolvedValue('ok'),
    exportBackup: vi.fn().mockResolvedValue('/tmp/relwatch-backup.zip'),
    importBackup: vi.fn().mockResolvedValue(undefined),
    getAutoBackupInfo: vi.fn().mockResolvedValue({ default_dir: '/tmp/backups', last_backup_at: null }),
    pickAutoBackupDir: vi.fn().mockResolvedValue(null),
    getLocalApiCliInfo: vi.fn().mockResolvedValue(DEFAULT_CLI_INFO),
    installLocalApiCli: vi.fn().mockResolvedValue({
      installed_path: '/home/user/.local/bin/relwatch-cli',
      mode: 'copied',
      in_path: true,
    }),
    setLocalApiCliWindowsPath: vi.fn().mockResolvedValue({
      cli_dir: 'C:\\RelWatch',
      in_user_path: true,
      changed: true,
    }),
    exportLocalApiSkill: vi.fn().mockResolvedValue('/tmp/SKILL.md'),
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

// i18n 为纯内存模块：不 mock，直接用真实字典
const updateSettingsMock = vi.mocked(updateSettings)
const setCredentialMock = vi.mocked(setCredential)
const importBackupMock = vi.mocked(importBackup)
const getLocalApiCliInfoMock = vi.mocked(getLocalApiCliInfo)
const installLocalApiCliMock = vi.mocked(installLocalApiCli)
const setLocalApiCliWindowsPathMock = vi.mocked(setLocalApiCliWindowsPath)
const exportLocalApiSkillMock = vi.mocked(exportLocalApiSkill)
const copyTextToClipboardMock = vi.mocked(copyTextToClipboard)
const confirmMock = vi.mocked(confirm)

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
    auto_read_detail: 'open',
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
  })
}

async function clickSidebar(wrapper: ReturnType<typeof mountSettings>, key: string) {
  const button = wrapper.findAll('.settings-sidebar button').find(btn => btn.text().includes(t(key)))
  expect(button, `sidebar button ${key} should exist`).toBeTruthy()
  await button!.trigger('click')
}

beforeEach(() => {
  vi.clearAllMocks()
  document.documentElement.dataset.theme = ''
  Object.defineProperty(window, 'matchMedia', {
    writable: true,
    value: vi.fn().mockReturnValue({ matches: false }),
  })
  updateSettingsMock.mockResolvedValue(undefined)
  setCredentialMock.mockResolvedValue(undefined)
  importBackupMock.mockResolvedValue(undefined)
  getLocalApiCliInfoMock.mockResolvedValue(DEFAULT_CLI_INFO)
  installLocalApiCliMock.mockResolvedValue({
    installed_path: '/home/user/.local/bin/relwatch-cli',
    mode: 'copied',
    in_path: true,
  })
  setLocalApiCliWindowsPathMock.mockResolvedValue({
    cli_dir: 'C:\\RelWatch',
    in_user_path: true,
    changed: true,
  })
  exportLocalApiSkillMock.mockResolvedValue('/tmp/SKILL.md')
  copyTextToClipboardMock.mockResolvedValue(undefined)
  confirmMock.mockResolvedValue(true)
})

afterEach(() => {
  document.documentElement.dataset.theme = ''
  setLocale('zh-CN')
})

describe('SettingsTab — 表单保护性行为', () => {
  it('修改字段后出现未保存 banner', async () => {
    const wrapper = mountSettings()

    expect(wrapper.find('.settings-banner').exists()).toBe(false)
    await wrapper.get('input[type="number"]').setValue(30)

    expect(wrapper.find('.settings-banner').exists()).toBe(true)
    expect(wrapper.find('.settings-banner').text()).toContain(t('settings.unsaved_banner', '1'))
  })

  it('discard 后恢复 props 值并隐藏未保存 banner', async () => {
    const wrapper = mountSettings(createSettings({ poll_interval_minutes: 15 }))
    const pollInput = wrapper.get('input[type="number"]')

    await pollInput.setValue(45)
    expect((pollInput.element as HTMLInputElement).value).toBe('45')
    expect(wrapper.find('.settings-banner').exists()).toBe(true)

    await wrapper.get('.settings-banner .btn-secondary').trigger('click')

    expect((pollInput.element as HTMLInputElement).value).toBe('15')
    expect(wrapper.find('.settings-banner').exists()).toBe(false)
  })

  it('save 时调用 updateSettings，并把表单字段映射为后端 payload', async () => {
    const wrapper = mountSettings()

    await wrapper.get('input[type="number"]').setValue(25)
    await wrapper.get('.setting-actions .btn-primary').trigger('click')
    await flushPromises()

    expect(updateSettingsMock).toHaveBeenCalledOnce()
    expect(updateSettingsMock).toHaveBeenCalledWith(expect.objectContaining({
      poll_interval_minutes: 25,
      proxy_mode: 'none',
      deepseek_enabled: true,
      deepseek_model: 'deepseek-v4-flash',
      language: 'zh-CN',
      theme: 'light',
    }))
    expect(wrapper.emitted('update')?.[0]).toEqual([true])
  })

  it('常规分组：打开详情自动已读档位可切换，并随保存写入 payload', async () => {
    const wrapper = mountSettings()
    const autoReadSelect = wrapper.findAll('select')
      .find(s => s.findAll('option').some(o => (o.element as HTMLOptionElement).value === 'navigate'))

    expect(autoReadSelect).toBeTruthy()
    expect((autoReadSelect!.element as HTMLSelectElement).value).toBe('open')

    await autoReadSelect!.setValue('navigate')
    expect(wrapper.find('.settings-banner').exists()).toBe(true)

    await wrapper.get('.setting-actions .btn-primary').trigger('click')
    await flushPromises()

    expect(updateSettingsMock).toHaveBeenCalledWith(expect.objectContaining({ auto_read_detail: 'navigate' }))
  })

  it('常规分组：本地控制接口权限可切换，并随保存写入 payload', async () => {
    const wrapper = mountSettings()
    const localApiSelect = wrapper.findAll('select')
      .find(s => s.findAll('option').some(o => (o.element as HTMLOptionElement).value === 'read_write'))

    expect(localApiSelect).toBeTruthy()
    expect((localApiSelect!.element as HTMLSelectElement).value).toBe('off')
    expect(localApiSelect!.findAll('option').map(o => (o.element as HTMLOptionElement).value)).toEqual([
      'off',
      'read_only',
      'read_write',
    ])

    await localApiSelect!.setValue('read_write')
    expect(wrapper.find('.settings-banner').exists()).toBe(true)

    await wrapper.get('.setting-actions .btn-primary').trigger('click')
    await flushPromises()

    expect(updateSettingsMock).toHaveBeenCalledWith(expect.objectContaining({ local_api_mode: 'read_write' }))
  })

  it('常规分组：可复制 MCP 配置、导出 Skill，且 Linux AppImage 支持安装 CLI 到 ~/.local/bin', async () => {
    const appImageInfo: LocalApiCliInfo = {
      platform: 'linux',
      is_appimage: true,
      bundled_cli_path: '/tmp/.mount_RelWatch/usr/bin/relwatch-cli',
      installed_cli_path: null,
      preferred_cli_path: '/home/user/.local/bin/relwatch-cli',
      preferred_cli_exists: false,
      can_install_unix_cli: true,
      installed_cli_outdated: false,
      can_manage_windows_path: false,
      windows_cli_in_user_path: false,
      mcp_config_json: '{"mcpServers":{"relwatch":{"command":"/home/user/.local/bin/relwatch-cli","args":["mcp"]}}}',
    }
    const installedInfo: LocalApiCliInfo = {
      ...appImageInfo,
      installed_cli_path: '/home/user/.local/bin/relwatch-cli',
      preferred_cli_exists: true,
    }
    getLocalApiCliInfoMock
      .mockResolvedValueOnce(appImageInfo)
      .mockResolvedValueOnce(installedInfo)

    const wrapper = mountSettings()
    await flushPromises()

    expect(wrapper.find('.local-api-appimage-hint').exists()).toBe(true)
    expect(wrapper.get('[data-testid="local-api-copy-mcp-btn"]').attributes('disabled')).toBeDefined()
    const installBtn = wrapper.get('[data-testid="local-api-install-cli-btn"]')
    await installBtn.trigger('click')
    await flushPromises()

    expect(installLocalApiCliMock).toHaveBeenCalledOnce()
    expect(getLocalApiCliInfoMock).toHaveBeenCalledTimes(2)
    expect(wrapper.find('.local-api-appimage-hint').exists()).toBe(false)
    expect(wrapper.get('[data-testid="local-api-copy-mcp-btn"]').attributes('disabled')).toBeUndefined()

    await wrapper.get('[data-testid="local-api-copy-mcp-btn"]').trigger('click')
    await flushPromises()
    expect(copyTextToClipboardMock).toHaveBeenCalledWith(installedInfo.mcp_config_json)

    await wrapper.get('[data-testid="local-api-export-skill-btn"]').trigger('click')
    await flushPromises()
    expect(exportLocalApiSkillMock).toHaveBeenCalledOnce()
    wrapper.unmount()
  })

  it('常规分组：已安装的 CLI 副本过期时显示更新提示，取消导出 Skill 给出取消提示', async () => {
    getLocalApiCliInfoMock.mockResolvedValueOnce({
      platform: 'linux',
      is_appimage: true,
      bundled_cli_path: '/tmp/.mount_RelWatch/usr/bin/relwatch-cli',
      installed_cli_path: '/home/user/.local/bin/relwatch-cli',
      preferred_cli_path: '/home/user/.local/bin/relwatch-cli',
      preferred_cli_exists: true,
      can_install_unix_cli: true,
      installed_cli_outdated: true,
      can_manage_windows_path: false,
      windows_cli_in_user_path: false,
      mcp_config_json: '{"mcpServers":{}}',
    })
    exportLocalApiSkillMock.mockRejectedValueOnce(new Error(t('err.local_api_skill_export_cancelled')))

    const wrapper = mountSettings()
    await flushPromises()

    expect(wrapper.find('.local-api-outdated-hint').exists()).toBe(true)
    await wrapper.get('[data-testid="local-api-export-skill-btn"]').trigger('click')
    await flushPromises()
    expect(exportLocalApiSkillMock).toHaveBeenCalledOnce()
    wrapper.unmount()
  })

  it('常规分组：Windows 下可在设置页一键将 relwatch-cli 添加或移出用户 PATH', async () => {
    const addedInfo: LocalApiCliInfo = {
      ...DEFAULT_CLI_INFO,
      windows_cli_in_user_path: true,
    }
    getLocalApiCliInfoMock
      .mockResolvedValueOnce(DEFAULT_CLI_INFO)
      .mockResolvedValueOnce(addedInfo)
      .mockResolvedValueOnce(DEFAULT_CLI_INFO)
    setLocalApiCliWindowsPathMock
      .mockResolvedValueOnce({
        cli_dir: 'C:\\RelWatch',
        in_user_path: true,
        changed: true,
      })
      .mockResolvedValueOnce({
        cli_dir: 'C:\\RelWatch',
        in_user_path: false,
        changed: true,
      })

    const wrapper = mountSettings()
    await flushPromises()

    const winPathBtn = wrapper.get('[data-testid="local-api-win-path-btn"]')
    expect(winPathBtn.text()).toBe(t('settings.local_api_win_path_add_btn'))
    expect(wrapper.get('.local-api-win-path-hint').text()).toBe(
      t('settings.local_api_win_path_disabled_hint'),
    )

    await winPathBtn.trigger('click')
    await flushPromises()

    expect(setLocalApiCliWindowsPathMock).toHaveBeenNthCalledWith(1, true)
    expect(wrapper.get('[data-testid="local-api-win-path-btn"]').text()).toBe(
      t('settings.local_api_win_path_remove_btn'),
    )
    expect(wrapper.get('.local-api-win-path-hint').text()).toBe(
      t('settings.local_api_win_path_enabled_hint'),
    )

    await wrapper.get('[data-testid="local-api-win-path-btn"]').trigger('click')
    await flushPromises()

    expect(setLocalApiCliWindowsPathMock).toHaveBeenNthCalledWith(2, false)
    expect(wrapper.get('[data-testid="local-api-win-path-btn"]').text()).toBe(
      t('settings.local_api_win_path_add_btn'),
    )
    wrapper.unmount()
  })

  it('语言预览后离开恢复为当前表单语言', async () => {
    const wrapper = mountSettings(createSettings({ language: 'zh-CN' }))
    await clickSidebar(wrapper, 'settings.appearance')

    const languageSelect = wrapper.findAll('.theme-select')[0]
    await languageSelect.get('.theme-select-trigger').trigger('click')
    const englishOption = languageSelect.findAll('.theme-select-option').find(option => option.text() === 'English')
    expect(englishOption).toBeTruthy()

    await englishOption!.trigger('mouseenter')
    // 真实 i18n：语言预览立即生效
    expect(getLocale()).toBe('en-US')

    await languageSelect.trigger('mouseleave')
    expect(getLocale()).toBe('zh-CN')
  })

  it('主题预览后离开恢复为当前表单主题', async () => {
    const wrapper = mountSettings(createSettings({ theme: 'light' }))
    await clickSidebar(wrapper, 'settings.appearance')

    const themeSelect = wrapper.findAll('.theme-select')[1]
    await themeSelect.get('.theme-select-trigger').trigger('click')
    const darkOption = themeSelect.findAll('.theme-select-option').find(option => option.text() === t('settings.theme_dark'))
    expect(darkOption).toBeTruthy()

    await darkOption!.trigger('mouseenter')
    expect(document.documentElement.dataset.theme).toBe('dark')

    await themeSelect.trigger('mouseleave')
    expect(document.documentElement.dataset.theme).toBe('light')
  })

  it('AI key / GitHub token 留空时不调用对应设置接口', async () => {
    const wrapper = mountSettings(createSettings({ deepseek_api_key_set: true, github_token_set: true }))

    await wrapper.get('.setting-actions .btn-primary').trigger('click')
    await flushPromises()

    expect(updateSettingsMock).toHaveBeenCalledOnce()
    expect(setCredentialMock).not.toHaveBeenCalled()
  })

  it('导入备份成功后 emit forceReload', async () => {
    const wrapper = mountSettings()
    await clickSidebar(wrapper, 'settings.data')

    const importButton = wrapper.findAll('.backup-actions button')[1]
    await importButton.trigger('click')
    await flushPromises()

    expect(confirmMock).toHaveBeenCalledOnce()
    expect(importBackupMock).toHaveBeenCalledOnce()
    expect(wrapper.emitted('update')?.[0]).toEqual([false, true])
  })
})

describe('SettingsTab — 保存原子性（P0 #2）', () => {
  it('updateSettings 失败时不写入凭据，凭据输入与未设置标记保持不变', async () => {
    const wrapper = mountSettings(createSettings({ deepseek_api_key_set: false, github_token_set: false }))
    await clickSidebar(wrapper, 'settings.ai')

    const apiKeyInput = wrapper.find('input[type="password"]')
    await apiKeyInput.setValue('sk-new-key')

    updateSettingsMock.mockRejectedValueOnce(new Error('db locked'))

    await wrapper.get('.setting-actions .btn-primary').trigger('click')
    await flushPromises()

    expect(updateSettingsMock).toHaveBeenCalledOnce()
    // 凭据在 updateSettings 之后才写入；updateSettings 失败 → 凭据不应被调用
    expect(setCredentialMock).not.toHaveBeenCalled()
    // 输入未清空、标记未被误置为 true（避免“凭据已存但 UI 以为未存”的反向不一致）
    expect((apiKeyInput.element as HTMLInputElement).value).toBe('sk-new-key')
    // placeholder 仍为「未设置」提示（真实 i18n 文案）
    expect((apiKeyInput.element as HTMLInputElement).placeholder).toBe(t('settings.api_key_input'))
  })

  it('updateSettings 成功后才写入凭据（调用顺序：先主设置后凭据）', async () => {
    const wrapper = mountSettings(createSettings({ deepseek_api_key_set: false }))
    await clickSidebar(wrapper, 'settings.ai')

    await wrapper.find('input[type="password"]').setValue('sk-new-key')
    await wrapper.get('.setting-actions .btn-primary').trigger('click')
    await flushPromises()

    expect(updateSettingsMock).toHaveBeenCalledOnce()
    expect(setCredentialMock).toHaveBeenCalledWith('deepseek_api_key', 'sk-new-key')
    // 严格校验调用顺序：updateSettings 必须早于 setCredential
    const settingsOrder = vi.mocked(updateSettings).mock.invocationCallOrder[0]
    const credOrder = vi.mocked(setCredential).mock.invocationCallOrder[0]
    expect(settingsOrder).toBeLessThan(credOrder)
  })

  it('主设置保存成功后若凭据写入失败，不回滚已落盘的主题且仍 emit update 同步轮询间隔', async () => {
    const wrapper = mountSettings(createSettings({ theme: 'light', poll_interval_minutes: 15 }))

    await wrapper.get('input[type="number"]').setValue(30)
    await clickSidebar(wrapper, 'settings.appearance')
    const themeSelect = wrapper.findAll('.theme-select')[1]
    await themeSelect.get('.theme-select-trigger').trigger('click')
    const darkOption = themeSelect.findAll('.theme-select-option').find(option => option.text() === t('settings.theme_dark'))
    await darkOption!.trigger('click')
    expect(document.documentElement.dataset.theme).toBe('dark')

    await clickSidebar(wrapper, 'settings.ai')
    const apiKeyInput = wrapper.find('input[type="password"]')
    await apiKeyInput.setValue('sk-bad')
    setCredentialMock.mockRejectedValueOnce(new Error('keyring denied'))

    await wrapper.get('.setting-actions .btn-primary').trigger('click')
    await flushPromises()

    expect(updateSettingsMock).toHaveBeenCalledOnce()
    expect(document.documentElement.dataset.theme).toBe('dark')
    expect(wrapper.emitted('update')?.[0]).toEqual([true])
    expect((apiKeyInput.element as HTMLInputElement).value).toBe('sk-bad')
  })

  it('父组件透传 settingsStore.settings 时不会触发无限递归更新', async () => {
    const warnSpy = vi.spyOn(console, 'warn').mockImplementation(() => {})
    try {
      const Host = defineComponent({
        components: { SettingsTab },
        setup() {
          const settingsStore = useSettingsStore()
          const { settings } = storeToRefs(settingsStore)
          return { settings, settingsStore }
        },
        template: '<SettingsTab :settings="settings" />',
      })

      const wrapper = mount(Host)
      await flushPromises()

      wrapper.vm.settingsStore.setSettings(createSettings({ poll_interval_minutes: 45 }))
      await flushPromises()

      expect(warnSpy).not.toHaveBeenCalledWith(expect.stringContaining('Maximum recursive updates exceeded'))
      expect((wrapper.get('input[type="number"]').element as HTMLInputElement).value).toBe('45')
      wrapper.unmount()
    } finally {
      warnSpy.mockRestore()
    }
  })

  it('自动化设置子页追踪 dirty 并在保存时保留 store 中的 paused 状态', async () => {
    const initial = { ...defaultAutomationSettings(), paused: true }
    vi.mocked(getAutomationSettings).mockResolvedValueOnce(initial)
    const automationStore = useAutomationStore()
    await automationStore.loadSettings()

    const wrapper = mountSettings()
    await flushPromises()
    await clickSidebar(wrapper, 'settings.automation')

    const maxAgeInput = wrapper.findAll('input[type="number"]')[0]
    await maxAgeInput.setValue('24')
    await flushPromises()

    const saveBtn = wrapper.get('.setting-actions .btn-primary')
    expect((saveBtn.element as HTMLButtonElement).disabled).toBe(false)
    await saveBtn.trigger('click')
    await flushPromises()

    expect(saveAutomationSettings).toHaveBeenCalledWith(
      expect.objectContaining({
        enabled: true,
        paused: true,
        default_max_age_hours: 24,
      }),
    )
    wrapper.unmount()
  })

  it('数据页开启定时自动备份后可配置周期、保留份数与目录并保存', async () => {
    vi.mocked(getAutoBackupInfo).mockResolvedValue({
      default_dir: '/data/RelWatch/backups',
      last_backup_at: null,
    })
    vi.mocked(pickAutoBackupDir).mockResolvedValue('/custom/backups')

    const wrapper = mountSettings()
    await flushPromises()
    await clickSidebar(wrapper, 'settings.data')
    await flushPromises()

    expect(wrapper.find('[data-testid="auto-backup-interval-select"]').exists()).toBe(false)

    await wrapper.get('[data-testid="auto-backup-enabled-checkbox"]').setValue(true)
    await flushPromises()

    await wrapper.get('[data-testid="auto-backup-interval-select"]').setValue('14')
    await wrapper.get('[data-testid="auto-backup-keep-input"]').setValue('8')
    await wrapper.get('[data-testid="auto-backup-dir-pick-btn"]').trigger('click')
    await flushPromises()

    expect((wrapper.get('[data-testid="auto-backup-dir-input"]').element as HTMLInputElement).value).toBe(
      '/custom/backups',
    )

    await wrapper.get('.setting-actions .btn-primary').trigger('click')
    await flushPromises()

    expect(updateSettingsMock).toHaveBeenCalledWith(
      expect.objectContaining({
        auto_backup_enabled: true,
        auto_backup_interval_days: 14,
        auto_backup_keep_count: 8,
        auto_backup_dir: '/custom/backups',
      }),
    )
    wrapper.unmount()
  })

  it('常规页可切换自动检查更新开关并保存，关于页不展示保存按钮与该开关', async () => {
    const wrapper = mountSettings(createSettings({ auto_check_update: true }))
    await flushPromises()

    const checkbox = wrapper.get('[data-testid="auto-check-update-checkbox"]')
    expect((checkbox.element as HTMLInputElement).checked).toBe(true)

    await checkbox.setValue(false)
    await flushPromises()

    await wrapper.get('.setting-actions .btn-primary').trigger('click')
    await flushPromises()

    expect(updateSettingsMock).toHaveBeenCalledWith(
      expect.objectContaining({
        auto_check_update: false,
      }),
    )

    await clickSidebar(wrapper, 'settings.about')
    await flushPromises()
    expect(wrapper.find('[data-testid="auto-check-update-checkbox"]').exists()).toBe(false)
    expect(wrapper.find('.setting-actions').exists()).toBe(false)
    wrapper.unmount()
  })
})
