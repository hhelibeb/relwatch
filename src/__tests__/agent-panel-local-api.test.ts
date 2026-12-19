import { describe, expect, it, vi, beforeEach } from 'vitest'
import { mount, flushPromises } from '@vue/test-utils'
import { createPinia, setActivePinia } from 'pinia'
import SettingsTab from '../components/SettingsTab.vue'
import { DEFAULT_SETTINGS, type AppSettings } from '../api/settings'
import { getAgentConfig, saveAgentConfig } from '../api/agent'
import { setLocale, t } from '../i18n'

vi.mock('@tauri-apps/plugin-dialog', () => ({
  message: vi.fn(),
  confirm: vi.fn().mockResolvedValue(true),
}))

vi.mock('../api/settings', async (importOriginal) => {
  const actual = await importOriginal<typeof import('../api/settings')>()
  return {
    ...actual,
    updateSettings: vi.fn().mockResolvedValue(undefined),
    setCredential: vi.fn().mockResolvedValue(undefined),
    testDeepseekConnection: vi.fn().mockResolvedValue(undefined),
    exportBackup: vi.fn().mockResolvedValue('/tmp/backup.db'),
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

vi.mock('../api/agent', async (importOriginal) => {
  const actual = await importOriginal<typeof import('../api/agent')>()
  return {
    ...actual,
    getAgentConfig: vi.fn(),
    saveAgentConfig: vi.fn().mockResolvedValue(undefined),
  }
})

vi.mock('../api/automation', async (importOriginal) => {
  const actual = await importOriginal<typeof import('../api/automation')>()
  return {
    ...actual,
    getAutomationSettings: vi.fn().mockResolvedValue(actual.defaultAutomationSettings()),
    saveAutomationSettings: vi.fn().mockImplementation(async (s) => s),
  }
})

vi.mock('../api/client', () => ({
  openReleaseUrl: vi.fn(),
  copyTextToClipboard: vi.fn().mockResolvedValue(undefined),
}))

function createSettings(): AppSettings {
  return {
    ...DEFAULT_SETTINGS,
    language: 'zh-CN',
    theme: 'light',
  }
}

describe('SettingsTab — 内置 Agent 本地控制面开关', () => {
  let storedAgentConfig: {
    enabled: boolean
    agent_type: string
    binary: string | null
    model: string | null
    working_dir: string | null
    prompt_suffix: string | null
    timeout_seconds: number
    max_concurrency: number
    skills: string[]
    local_api_read: boolean
    local_api_write: boolean
  }

  beforeEach(() => {
    setActivePinia(createPinia())
    vi.clearAllMocks()
    setLocale('zh-CN')
    Object.defineProperty(window, 'matchMedia', {
      writable: true,
      value: vi.fn().mockReturnValue({ matches: false }),
    })
    storedAgentConfig = {
      enabled: true,
      agent_type: 'pi',
      binary: null,
      model: null,
      working_dir: null,
      prompt_suffix: null,
      timeout_seconds: 300,
      max_concurrency: 3,
      skills: [],
      local_api_read: false,
      local_api_write: false,
    }
    vi.mocked(getAgentConfig).mockImplementation(async () => ({ ...storedAgentConfig }))
    vi.mocked(saveAgentConfig).mockImplementation(async (cfg) => {
      storedAgentConfig = {
        ...storedAgentConfig,
        ...cfg,
        local_api_read: Boolean(cfg.local_api_read),
        local_api_write: Boolean(cfg.local_api_read && cfg.local_api_write),
      }
    })
  })

  it('开启只读反查后可勾选安全级写，关闭反查时自动清空写权限并落库', async () => {
    const wrapper = mount(SettingsTab, {
      props: { settings: createSettings() },
    })
    await flushPromises()

    const agentTabBtn = wrapper
      .findAll('.settings-sidebar button')
      .find((b) => b.text().includes(t('settings.agent')))
    expect(agentTabBtn).toBeTruthy()
    await agentTabBtn!.trigger('click')
    await flushPromises()

    const readCheckbox = wrapper.get('[data-setting-key="agent.local_api_read"] input[type="checkbox"]')
    const writeCheckbox = wrapper.get('[data-setting-key="agent.local_api_write"] input[type="checkbox"]')

    // 默认两项均为关闭，且写权限开关禁用
    expect((readCheckbox.element as HTMLInputElement).checked).toBe(false)
    expect((writeCheckbox.element as HTMLInputElement).disabled).toBe(true)

    // 开启反查与安全写并保存，重载后两项保持开启
    await readCheckbox.setValue(true)
    await flushPromises()
    expect((writeCheckbox.element as HTMLInputElement).disabled).toBe(false)

    await writeCheckbox.setValue(true)
    await flushPromises()
    expect((writeCheckbox.element as HTMLInputElement).checked).toBe(true)

    await wrapper.get('.setting-actions .btn-primary').trigger('click')
    await flushPromises()

    expect(saveAgentConfig).toHaveBeenLastCalledWith(
      expect.objectContaining({
        enabled: true,
        local_api_read: true,
        local_api_write: true,
      }),
    )
    expect((readCheckbox.element as HTMLInputElement).checked).toBe(true)
    expect((writeCheckbox.element as HTMLInputElement).checked).toBe(true)
    expect((writeCheckbox.element as HTMLInputElement).disabled).toBe(false)

    // 在两项均为 true 的真实状态下关闭只读反查：安全级写必须由 onLocalApiReadChange 自动取消勾选并禁用
    await readCheckbox.setValue(false)
    await flushPromises()
    expect((writeCheckbox.element as HTMLInputElement).checked).toBe(false)
    expect((writeCheckbox.element as HTMLInputElement).disabled).toBe(true)

    // 再次保存应将两项均为 false 落库
    await wrapper.get('.setting-actions .btn-primary').trigger('click')
    await flushPromises()
    expect(saveAgentConfig).toHaveBeenLastCalledWith(
      expect.objectContaining({
        enabled: true,
        local_api_read: false,
        local_api_write: false,
      }),
    )
  })
})
