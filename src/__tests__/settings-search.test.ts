import { describe, expect, it, vi, beforeEach, afterEach } from 'vitest'
import { readFileSync } from 'node:fs'
import { resolve } from 'node:path'
import { mount, flushPromises, enableAutoUnmount } from '@vue/test-utils'
import SettingsTab from '../components/SettingsTab.vue'
import {
  SETTINGS_CATALOG,
  SETTINGS_TABS,
  TAB_SETTING_KEYS,
  searchSettings,
  type SettingGateState,
} from '../components/settings/settingsCatalog'
import { useUiStore, type SettingsSubTab } from '../stores/ui'
import { DEFAULT_SETTINGS, importBackup, setCredential, updateSettings, type AppSettings } from '../api/settings'
import { confirm } from '@tauri-apps/plugin-dialog'
import { setLocale, t } from '../i18n'

enableAutoUnmount(afterEach)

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
    exportBackup: vi.fn().mockResolvedValue('/tmp/backup.db'),
    importBackup: vi.fn().mockResolvedValue(undefined),
    getAutoBackupInfo: vi.fn().mockResolvedValue({ default_dir: '/tmp/backups', last_backup_at: null }),
    pickAutoBackupDir: vi.fn().mockResolvedValue(null),
  }
})

vi.mock('../api/client', () => ({
  openReleaseUrl: vi.fn(),
}))

vi.mock('../api/automation', async (importOriginal) => {
  const actual = await importOriginal<typeof import('../api/automation')>()
  return {
    ...actual,
    getAutomationSettings: vi.fn().mockResolvedValue(actual.defaultAutomationSettings()),
    saveAutomationSettings: vi.fn().mockImplementation(async (s) => s),
  }
})

const PANEL_FILES: Record<SettingsSubTab, string> = {
  general: 'src/components/settings/GeneralPanel.vue',
  appearance: 'src/components/settings/AppearancePanel.vue',
  accounts: 'src/components/settings/AccountsPanel.vue',
  ai: 'src/components/settings/AiPanel.vue',
  agent: 'src/components/settings/AgentPanel.vue',
  automation: 'src/components/settings/AutomationPanel.vue',
  data: 'src/components/settings/DataPanel.vue',
  about: 'src/components/settings/AboutPanel.vue',
}

function createSettings(overrides: Partial<AppSettings> = {}): AppSettings {
  return {
    ...DEFAULT_SETTINGS,
    poll_interval_minutes: 15,
    language: 'zh-CN',
    theme: 'light',
    ...overrides,
  }
}

function gateState(overrides: Partial<SettingGateState> = {}): SettingGateState {
  return {
    form: {
      proxy_mode: 'none',
      fetch_history: false,
      deepseek_enabled: false,
      auto_backup_enabled: false,
      global_shortcut_enabled: false,
    },
    agentEnabled: false,
    automationEnabled: false,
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
  vi.mocked(confirm).mockResolvedValue(true)
  vi.mocked(setCredential).mockResolvedValue(undefined)
  vi.mocked(updateSettings).mockResolvedValue(undefined)
})

afterEach(() => {
  setLocale('zh-CN')
  useUiStore().activeTab = 'sources'
  vi.useRealTimers()
})

describe('settingsCatalog — 声明式索引防漂移与检索规则', () => {
  it('目录中所有设置项 key 都与对应面板的 data-setting-key 严格对齐且无重复', () => {
    const panelContents = Object.fromEntries(
      Object.entries(PANEL_FILES).map(([tab, rel]) => [
        tab,
        readFileSync(resolve(process.cwd(), rel), 'utf-8'),
      ]),
    ) as Record<SettingsSubTab, string>

    const seenKeys = new Set<string>()
    for (const entry of SETTINGS_CATALOG) {
      expect(seenKeys.has(entry.key), `重复的 catalog key: ${entry.key}`).toBe(false)
      seenKeys.add(entry.key)
      expect(
        panelContents[entry.tab],
        `${PANEL_FILES[entry.tab]} 缺少 data-setting-key="${entry.key}"`,
      ).toContain(`data-setting-key="${entry.key}"`)
    }

    // 校验 TAB_SETTING_KEYS 覆盖全部 8 个 Tab
    expect(Object.keys(TAB_SETTING_KEYS).sort()).toEqual(
      SETTINGS_TABS.map((item) => item.id).sort(),
    )
  })

  it('支持双语、空格多词 AND 匹配及主标题优先排序', () => {
    const state = gateState({
      form: {
        proxy_mode: 'custom',
        fetch_history: true,
        deepseek_enabled: true,
        auto_backup_enabled: true,
        global_shortcut_enabled: true,
      },
      agentEnabled: true,
      automationEnabled: true,
    })

    expect(searchSettings('   ', state)).toEqual([])

    // 中文界面下直接搜英文别名
    const trayHits = searchSettings('tray', state)
    expect(trayHits.map((m) => m.entry.key)).toContain('minimize_to_tray')

    // 空格多词 AND 精确命中
    const aiProxyHits = searchSettings('ai 代理', state)
    expect(aiProxyHits.map((m) => m.entry.key)).toEqual(['deepseek_proxy_bypass'])

    // 主标题直接命中排在次级文案命中之前
    const themeHits = searchSettings('主题', state)
    expect(themeHits[0].entry.key).toBe('theme')

    // 切换语言后实时输出英文标签
    setLocale('en-US')
    const enHits = searchSettings('tray', state)
    expect(enHits[0].label).toBe(t('settings.minimize_tray'))
  })

  it('前置开关关闭时仍返回条件子项并正确标注 gateBlocked', () => {
    const offHits = searchSettings('提示词', gateState())
    const deepseekPrompt = offHits.find((m) => m.entry.key === 'deepseek_prompt')
    expect(deepseekPrompt).toBeTruthy()
    expect(deepseekPrompt!.gateBlocked).toBe(true)
    expect(deepseekPrompt!.gateKey).toBe('deepseek_enabled')

    const onHits = searchSettings(
      '提示词',
      gateState({
        form: {
          proxy_mode: 'none',
          fetch_history: false,
          deepseek_enabled: true,
          auto_backup_enabled: false,
          global_shortcut_enabled: false,
        },
      }),
    )
    expect(onHits.find((m) => m.entry.key === 'deepseek_prompt')!.gateBlocked).toBe(false)
  })
})

describe('SettingsTab — 搜索浮层交互、跳转定位与 Ctrl+F 双守卫', () => {
  it('输入关键词展示浮层，支持键盘导航回车跳转并高亮目标行', async () => {
    vi.useFakeTimers()
    const wrapper = mount(SettingsTab, {
      props: { settings: createSettings() },
      attachTo: document.body,
    })

    const searchInput = wrapper.get('[data-testid="settings-search-input"]')
    await searchInput.setValue('log')
    expect(wrapper.find('[data-testid="settings-search-popover"]').exists()).toBe(true)

    const items = wrapper.findAll('.settings-search-item')
    expect(items.length).toBeGreaterThan(0)
    expect(items[0].attributes('data-search-key')).toBe('log_retention_days')

    // 回车跳转到 data Tab 并高亮 log_retention_days
    await searchInput.trigger('keydown', { key: 'Enter' })
    await flushPromises()

    expect(wrapper.find('[data-testid="settings-search-popover"]').exists()).toBe(false)
    expect(wrapper.get('[data-testid="settings-tab-data"]').classes()).toContain('active')
    const targetRow = wrapper.get('[data-setting-key="log_retention_days"]')
    expect(targetRow.classes()).toContain('setting-row-flash')

    // 定时自动清除高亮
    vi.advanceTimersByTime(1700)
    expect(targetRow.classes()).not.toContain('setting-row-flash')

    wrapper.unmount()
  })

  it('搜索命中条件折叠项且前置开关关闭时，定位高亮总开关并提示用户', async () => {
    const ui = useUiStore()
    const toastSpy = vi.spyOn(ui, 'showToast')
    const wrapper = mount(SettingsTab, {
      props: { settings: createSettings({ deepseek_enabled: false }) },
    })

    const searchInput = wrapper.get('[data-testid="settings-search-input"]')
    await searchInput.setValue('自定义提示词')

    const promptItem = wrapper.get('[data-search-key="deepseek_prompt"]')
    expect(promptItem.find('.settings-search-item-gate').exists()).toBe(true)

    await promptItem.trigger('mousedown')
    await flushPromises()

    expect(wrapper.get('[data-testid="settings-tab-ai"]').classes()).toContain('active')
    expect(wrapper.get('[data-setting-key="deepseek_enabled"]').classes()).toContain('setting-row-flash')
    expect(toastSpy).toHaveBeenCalledWith(
      t('settings.search_gate_toast', t('settings.enable_ai'), t('settings.deepseek_prompt')),
    )

    wrapper.unmount()
  })

  it('搜索命中自动备份折叠子项且总开关关闭时，定位到数据页并高亮自动备份总开关', async () => {
    const ui = useUiStore()
    const toastSpy = vi.spyOn(ui, 'showToast')
    const wrapper = mount(SettingsTab, {
      props: { settings: createSettings({ auto_backup_enabled: false }) },
    })

    const searchInput = wrapper.get('[data-testid="settings-search-input"]')
    await searchInput.setValue('保留份数')

    const keepItem = wrapper.get('[data-search-key="auto_backup_keep_count"]')
    expect(keepItem.find('.settings-search-item-gate').exists()).toBe(true)

    await keepItem.trigger('mousedown')
    await flushPromises()

    expect(wrapper.get('[data-testid="settings-tab-data"]').classes()).toContain('active')
    expect(wrapper.get('[data-setting-key="auto_backup_enabled"]').classes()).toContain('setting-row-flash')
    expect(toastSpy).toHaveBeenCalledWith(
      t('settings.search_gate_toast', t('backup.auto_enabled'), t('backup.auto_keep_count')),
    )

    wrapper.unmount()
  })

  it('键盘 ArrowDown/ArrowUp 切换高亮项，Escape 清空搜索，外部点击关闭浮层', async () => {
    const wrapper = mount(SettingsTab, {
      props: { settings: createSettings({ deepseek_enabled: true }) },
      attachTo: document.body,
    })

    const searchInput = wrapper.get('[data-testid="settings-search-input"]')
    await searchInput.setValue('ai')

    const items = wrapper.findAll('.settings-search-item')
    expect(items.length).toBeGreaterThan(2)
    expect(items[0].classes()).toContain('active')

    await searchInput.trigger('keydown', { key: 'ArrowDown' })
    expect(wrapper.findAll('.settings-search-item')[1].classes()).toContain('active')

    await searchInput.trigger('keydown', { key: 'ArrowUp' })
    expect(wrapper.findAll('.settings-search-item')[0].classes()).toContain('active')

    // 外部点击关闭浮层
    document.dispatchEvent(new MouseEvent('mousedown', { bubbles: true }))
    await flushPromises()
    expect(wrapper.find('[data-testid="settings-search-popover"]').exists()).toBe(false)

    // 再次聚焦重新打开，按 Escape 清空
    await searchInput.trigger('focus')
    expect(wrapper.find('[data-testid="settings-search-popover"]').exists()).toBe(true)
    await searchInput.trigger('keydown', { key: 'Escape' })
    expect((searchInput.element as HTMLInputElement).value).toBe('')
    expect(wrapper.find('[data-testid="settings-search-popover"]').exists()).toBe(false)

    wrapper.unmount()
  })

  it('无匹配关键词时展示空态', async () => {
    const wrapper = mount(SettingsTab, {
      props: { settings: createSettings() },
    })

    await wrapper.get('[data-testid="settings-search-input"]').setValue('zzzz-nonexistent')
    expect(wrapper.find('[data-testid="settings-search-empty"]').text()).toBe(
      t('settings.search_no_match'),
    )
    wrapper.unmount()
  })

  it('Ctrl+F (dispatchFind) 双守卫：非设置页返回 false、外部弹窗存在时消费不聚焦、设置页正常聚焦', async () => {
    const ui = useUiStore()
    ui.activeTab = 'releases'

    const wrapper = mount(SettingsTab, {
      props: { settings: createSettings() },
      attachTo: document.body,
    })

    // 1. 不在设置页时让路
    expect(ui.dispatchFind()).toBe(false)

    // 2. 切到设置页但有外部 overlay（如弹窗）时消费事件、不聚焦搜索框
    ui.activeTab = 'settings'
    const releaseOverlay = ui.registerOverlayActive(() => true)
    expect(ui.dispatchFind()).toBe(true)
    const searchEl = wrapper.get('[data-testid="settings-search-input"]').element
    expect(document.activeElement).not.toBe(searchEl)
    releaseOverlay()

    // 3. 正常在设置页时聚焦搜索框
    expect(ui.dispatchFind()).toBe(true)
    await flushPromises()
    expect(document.activeElement).toBe(searchEl)

    // 4. 卸载后注销 handler
    wrapper.unmount()
    expect(ui.dispatchFind()).toBe(false)
  })

  it('IME 组合输入期间 (isComposing) 的 Enter/Escape 不会被搜索拦截', async () => {
    const wrapper = mount(SettingsTab, {
      props: { settings: createSettings() },
    })
    const searchInput = wrapper.get('[data-testid="settings-search-input"]')
    await searchInput.setValue('log')
    expect(wrapper.find('[data-testid="settings-search-popover"]').exists()).toBe(true)

    await searchInput.trigger('keydown', { key: 'Enter', isComposing: true })
    await searchInput.trigger('keydown', { key: 'Escape', isComposing: true })
    await flushPromises()

    // 浮层保持打开、未触发跳转、输入未清空
    expect(wrapper.find('[data-testid="settings-search-popover"]').exists()).toBe(true)
    expect(wrapper.get('[data-testid="settings-tab-general"]').classes()).toContain('active')
    expect((searchInput.element as HTMLInputElement).value).toBe('log')
  })

  it('焦点离开搜索组件 (focusout) 自动关闭浮层并释放 overlay 状态；卸载后清理监听器', async () => {
    const ui = useUiStore()
    const wrapper = mount(SettingsTab, {
      props: { settings: createSettings() },
      attachTo: document.body,
    })

    const searchInput = wrapper.get('[data-testid="settings-search-input"]')
    await searchInput.setValue('theme')
    expect(wrapper.find('[data-testid="settings-search-popover"]').exists()).toBe(true)
    expect(ui.hasActiveOverlay()).toBe(true)

    // 焦点移到组件外的元素（模拟 Tab 键切出）
    const outsideTarget = wrapper.get('[data-testid="settings-tab-appearance"]').element
    await wrapper.get('.settings-search').trigger('focusout', { relatedTarget: outsideTarget })
    expect(wrapper.find('[data-testid="settings-search-popover"]').exists()).toBe(false)
    expect(ui.hasActiveOverlay()).toBe(false)

    // 再次打开后卸载组件，overlay 与 document 监听器均清理
    await searchInput.trigger('focus')
    expect(ui.hasActiveOverlay()).toBe(true)
    wrapper.unmount()
    expect(ui.hasActiveOverlay()).toBe(false)
    document.dispatchEvent(new MouseEvent('mousedown', { bubbles: true }))
  })
})

describe('SettingsTab — 跨 Tab 迁移与凭据清除', () => {
  it('minimize_to_tray 在常规 Tab，log_retention_days / enable_usage_stats 在数据 Tab 且支持脏态与保存', async () => {
    const wrapper = mount(SettingsTab, {
      props: { settings: createSettings() },
    })

    expect(wrapper.find('[data-setting-key="minimize_to_tray"]').exists()).toBe(true)
    expect(wrapper.find('[data-setting-key="log_retention_days"]').exists()).toBe(false)

    await wrapper.get('[data-testid="settings-tab-data"]').trigger('click')
    expect(wrapper.find('[data-setting-key="log_retention_days"]').exists()).toBe(true)
    expect(wrapper.find('[data-setting-key="enable_usage_stats"]').exists()).toBe(true)
    expect(wrapper.find('.setting-actions .btn-primary').exists()).toBe(true)

    await wrapper.get('[data-setting-key="log_retention_days"] input').setValue(90)
    expect(wrapper.find('[data-testid="settings-tab-data"] .sidebar-dirty-dot').exists()).toBe(true)

    await wrapper.get('.setting-actions .btn-primary').trigger('click')
    await flushPromises()
    expect(updateSettings).toHaveBeenCalledWith(expect.objectContaining({ log_retention_days: 90 }))

    wrapper.unmount()
  })

  it('任意平台/AI 凭据已配置时，数据备份均展示凭据安全提示', async () => {
    const wrapper = mount(SettingsTab, {
      props: { settings: createSettings({ github_token_set: false, youtube_api_key_set: true }) },
    })
    await wrapper.get('[data-testid="settings-tab-data"]').trigger('click')
    expect(wrapper.find('.setting-section-desc').text()).toContain(t('backup.token_note'))
    wrapper.unmount()
  })

  it('清除 GitHub Token 需二次确认：确认后调用 setCredential 空串，取消则不调用', async () => {
    const wrapper = mount(SettingsTab, {
      props: { settings: createSettings({ github_token_set: true }) },
    })
    await wrapper.get('[data-testid="settings-tab-accounts"]').trigger('click')

    // 取消不调用
    vi.mocked(confirm).mockResolvedValueOnce(false)
    await wrapper.get('[data-testid="clear-github-token"]').trigger('click')
    await flushPromises()
    expect(setCredential).not.toHaveBeenCalled()

    // 确认后清空
    vi.mocked(confirm).mockResolvedValueOnce(true)
    await wrapper.get('[data-testid="clear-github-token"]').trigger('click')
    await flushPromises()
    expect(setCredential).toHaveBeenCalledWith('github_token', '')
    expect(wrapper.find('[data-testid="clear-github-token"]').exists()).toBe(false)
  })

  it('导入备份成功后清空未保存的凭据草稿，避免旧密钥覆盖恢复数据', async () => {
    const wrapper = mount(SettingsTab, {
      props: { settings: createSettings() },
    })
    await wrapper.get('[data-testid="settings-tab-accounts"]').trigger('click')
    await wrapper.get('#setting-github-token').setValue('ghp-unsaved-draft')
    expect(wrapper.find('.settings-banner').exists()).toBe(true)

    await wrapper.get('[data-testid="settings-tab-data"]').trigger('click')
    await wrapper.findAll('.backup-actions button')[1].trigger('click')
    await flushPromises()

    expect(importBackup).toHaveBeenCalledOnce()
    expect(wrapper.find('.settings-banner').exists()).toBe(false)
  })

  it('保存进行中重复点击横幅保存按钮不会并发触发 updateSettings', async () => {
    let resolveSave: (() => void) | null = null
    vi.mocked(updateSettings).mockImplementationOnce(
      () => new Promise<void>((resolve) => { resolveSave = resolve }),
    )

    const wrapper = mount(SettingsTab, {
      props: { settings: createSettings() },
    })
    await wrapper.get('[data-setting-key="poll_interval_minutes"] input').setValue(30)

    const bannerSaveBtn = wrapper.get('.settings-banner .btn-primary')
    await bannerSaveBtn.trigger('click')
    await bannerSaveBtn.trigger('click')
    expect(updateSettings).toHaveBeenCalledTimes(1)

    resolveSave!()
    await flushPromises()
  })
})
