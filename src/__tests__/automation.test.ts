import { describe, it, expect, vi, beforeEach } from 'vitest'
import { createPinia, setActivePinia } from 'pinia'
import { flushPromises, mount } from '@vue/test-utils'
import { defineComponent, ref } from 'vue'
import { useAutomationStore } from '../stores/automation'
import { useAgentStore } from '../stores/agent'
import { useCatalogStore } from '../stores/catalog'
import { useUiStore } from '../stores/ui'
import { useAgentSessions } from '../components/agent/useAgentSessions'
import AutomationTab from '../components/AutomationTab.vue'
import AutomationRuleEditorModal from '../components/automation/AutomationRuleEditorModal.vue'
import {
  defaultAutomationSettings,
  getAutomationSettings,
  listAutomationRules,
  listAutomationRuns,
  previewAutomationRule,
  saveAutomationSettings,
  setAutomationPaused,
  setAutomationRuleEnabled,
  type AutomationRule,
} from '../api/automation'
import { listAgentSessions, type AgentQueueItem } from '../api/agent'

vi.mock('../api/automation', async (importOriginal) => {
  const actual = await importOriginal<typeof import('../api/automation')>()
  return {
    ...actual,
    getAutomationSettings: vi.fn(),
    saveAutomationSettings: vi.fn(),
    setAutomationPaused: vi.fn().mockResolvedValue(undefined),
    listAutomationRules: vi.fn(),
    createAutomationRule: vi.fn(),
    updateAutomationRule: vi.fn(),
    setAutomationRuleEnabled: vi.fn().mockResolvedValue(undefined),
    deleteAutomationRule: vi.fn().mockResolvedValue(undefined),
    listAutomationRuns: vi.fn(),
    previewAutomationRule: vi.fn().mockResolvedValue({ total_checked: 0, matched_count: 0, items: [] }),
    testRunAutomationRule: vi.fn(),
  }
})

vi.mock('../api/agent', async (importOriginal) => {
  const actual = await importOriginal<typeof import('../api/agent')>()
  return {
    ...actual,
    listAgentSessions: vi.fn().mockResolvedValue([]),
    getAgentQueue: vi.fn().mockResolvedValue([]),
    listAgentRuns: vi.fn().mockResolvedValue([]),
    getAgentAvailableModels: vi.fn().mockResolvedValue({ models: [], current: null }),
  }
})

function sampleRule(overrides: Partial<AutomationRule> = {}): AutomationRule {
  return {
    id: 1,
    name: 'YouTube 自动总结',
    enabled: true,
    trigger_type: 'release.detected',
    conditions: {
      source_types: ['youtube'],
      source_ids: [],
      title_keywords: [],
      exclude_keywords: [],
      exclude_prerelease: false,
      version_bumps: [],
      video_kinds: ['video'],
      min_importance: null,
      hf_pipeline_tags: [],
    },
    action_type: 'run_agent',
    action_config: {
      skill_path: null,
      instruction: '总结这个视频',
      model: null,
      session_strategy: 'per_trigger',
      notify_on_finish: true,
      notify_only_on_failure: false,
    },
    guards: {
      skip_initial_sync: true,
      only_latest_per_poll: true,
      max_age_hours: 72,
      cooldown_minutes: 0,
      max_runs_per_day: 10,
    },
    last_triggered_at: null,
    created_at: '2026-12-06T00:00:00Z',
    updated_at: '2026-12-06T00:00:00Z',
    today_run_count: 2,
    last_run: null,
    ...overrides,
  }
}

describe('automation feature', () => {
  beforeEach(() => {
    setActivePinia(createPinia())
    localStorage.clear()
    vi.clearAllMocks()
    vi.mocked(getAutomationSettings).mockResolvedValue(defaultAutomationSettings())
    vi.mocked(saveAutomationSettings).mockImplementation(async (s) => s)
    vi.mocked(listAutomationRules).mockResolvedValue([sampleRule()])
    vi.mocked(listAutomationRuns).mockResolvedValue({ items: [], total: 0 })
  })

  it('disabling automation in settings leaves automation tab safely', async () => {
    const ui = useUiStore()
    const automation = useAutomationStore()
    ui.activeTab = 'automation'

    await automation.updateSettings({ ...defaultAutomationSettings(), enabled: false })
    expect(automation.enabled).toBe(false)
    expect(ui.activeTab).toBe('sources')
  })

  it('toggles pause and individual rule enabled state', async () => {
    const automation = useAutomationStore()
    await automation.loadRules()
    expect(automation.rules).toHaveLength(1)

    await automation.togglePaused(true)
    expect(setAutomationPaused).toHaveBeenCalledWith(true)
    expect(automation.paused).toBe(true)

    await automation.toggleRule(1, false)
    expect(setAutomationRuleEnabled).toHaveBeenCalledWith(1, false)
    expect(automation.rules[0].enabled).toBe(false)
  })

  it('renders rule card in AutomationTab and supports subtab switch', async () => {
    const wrapper = mount(AutomationTab, {
      props: { active: true },
    })
    await flushPromises()
    expect(wrapper.text()).toContain('YouTube 自动总结')
    expect(wrapper.text()).toContain('今日 2/10 次')
    wrapper.unmount()
  })

  it('discovers automation sessions without marking them recovered and filters by origin', async () => {
    vi.mocked(listAgentSessions).mockResolvedValue([
      {
        session_key: 'auto-1',
        title: '[YouTube 自动总结] 新视频',
        session_path: 'C:/data/ws-auto-1.jsonl',
        updated_at: '2026-12-06T01:00:00Z',
        last_status: 'success',
        run_count: 1,
        origin: 'automation',
        automation_rule_id: 1,
      },
    ])

    let api!: ReturnType<typeof useAgentSessions>
    const Host = defineComponent({
      setup() {
        api = useAgentSessions({
          showToast: vi.fn(),
          queueActive: ref<AgentQueueItem[]>([]),
          onActiveDeleted: vi.fn().mockResolvedValue(undefined),
        })
        return () => null
      },
    })
    const wrapper = mount(Host)
    await api.discoverSessions()

    const autoSession = api.sessions.value.find((s) => s.key === 'auto-1')
    expect(autoSession).toBeDefined()
    expect(autoSession?.origin).toBe('automation')
    expect(autoSession?.recovered).toBe(false)

    api.sessionOriginFilter.value = 'auto'
    expect(api.visibleSessions.value.map((s) => s.key)).toEqual(['auto-1'])
    api.sessionOriginFilter.value = 'manual'
    expect(api.visibleSessions.value.some((s) => s.key === 'auto-1')).toBe(false)
    wrapper.unmount()
  })

  it('blocks saving and previewing when specific scope is empty and preserves hf_pipeline_tags', async () => {
    const hfRule = sampleRule({
      conditions: {
        source_types: ['huggingface'],
        source_ids: [],
        title_keywords: [],
        exclude_keywords: [],
        exclude_prerelease: false,
        version_bumps: [],
        video_kinds: [],
        min_importance: null,
        hf_pipeline_tags: ['text-generation'],
      },
    })

    const wrapper = mount(AutomationRuleEditorModal, {
      props: {
        rule: hfRule,
        sources: [],
        skills: [],
        defaultSettings: defaultAutomationSettings(),
        agentEnabled: false,
      },
      global: { stubs: { teleport: true } },
    })

    await wrapper.get('.auto-modal-footer .btn-primary').trigger('click')
    expect(wrapper.emitted('save')).toHaveLength(1)
    expect(wrapper.emitted('save')![0][0]).toMatchObject({
      conditions: {
        source_types: ['huggingface'],
        hf_pipeline_tags: ['text-generation'],
      },
    })

    const scopeButtons = wrapper.findAll('.auto-seg-btn')
    await scopeButtons[2].trigger('click')
    await wrapper.get('.auto-modal-footer > .btn-secondary').trigger('click')
    await flushPromises()
    expect(previewAutomationRule).not.toHaveBeenCalled()

    await wrapper.get('.auto-modal-footer .btn-primary').trigger('click')
    expect(wrapper.emitted('save')).toHaveLength(1)
    expect(wrapper.get('.auto-error-text').text()).toContain('请至少选择一个监控源')
    wrapper.unmount()
  })

  it('collapses optional filters by default when creating a rule and auto-expands when editing a rule with filters', async () => {
    const newWrapper = mount(AutomationRuleEditorModal, {
      props: {
        rule: null,
        sources: [],
        skills: [],
        defaultSettings: defaultAutomationSettings(),
        agentEnabled: false,
      },
      global: { stubs: { teleport: true } },
    })

    const newToggle = newWrapper.get('.auto-filters-toggle')
    expect(newToggle.attributes('aria-expanded')).toBe('false')
    expect(newToggle.text()).toContain('不限')
    expect(newWrapper.find('.auto-subfold .auto-fold-body').exists()).toBe(false)

    await newToggle.trigger('click')
    expect(newWrapper.get('.auto-filters-toggle').attributes('aria-expanded')).toBe('true')
    expect(newWrapper.find('.auto-subfold .auto-fold-body').exists()).toBe(true)
    newWrapper.unmount()

    const editWrapper = mount(AutomationRuleEditorModal, {
      props: {
        rule: sampleRule({
          conditions: {
            source_types: ['github'],
            source_ids: [],
            title_keywords: ['release', 'security'],
            exclude_keywords: [],
            exclude_prerelease: true,
            version_bumps: ['major'],
            video_kinds: [],
            min_importance: null,
            hf_pipeline_tags: [],
          },
        }),
        sources: [],
        skills: [],
        defaultSettings: defaultAutomationSettings(),
        agentEnabled: false,
      },
      global: { stubs: { teleport: true } },
    })

    const editToggle = editWrapper.get('.auto-filters-toggle')
    expect(editToggle.attributes('aria-expanded')).toBe('true')
    expect(editToggle.text()).toContain('排除预发布')
    expect(editToggle.text()).toContain('major')
    expect(editToggle.text()).toContain('含 2 个关键词')
    expect(editWrapper.find('.auto-subfold .auto-fold-body').exists()).toBe(true)
    editWrapper.unmount()
  })

  it('automation modals use :global() rather than :deep() for teleported BaseModal sizing', async () => {
    const { readFileSync } = await import('node:fs')
    const { resolve } = await import('node:path')
    for (const [file, cls] of [
      ['src/components/automation/AutomationRuleEditorModal.vue', '.auto-editor-modal'],
      ['src/components/automation/AutomationTestRunModal.vue', '.auto-test-modal'],
    ] as const) {
      const src = readFileSync(resolve(process.cwd(), file), 'utf8')
      expect(src).toContain(`:global(${cls})`)
      expect(src).not.toContain(`:deep(${cls})`)
    }
  })

  it('focusSessionByKey does not create a ghost session when notification target is missing', async () => {
    const catalog = useCatalogStore()
    catalog.agentConfig = {
      enabled: true,
      agent_type: 'pi',
      binary: null,
      model: null,
      working_dir: null,
      prompt_suffix: null,
      timeout_seconds: 300,
      max_concurrency: 2,
      skills: [],
    }
    const agent = useAgentStore()
    const openSpy = vi.fn()
    agent.bindPanelHandlers({ open: openSpy, toggle: vi.fn() })

    vi.mocked(listAgentSessions).mockResolvedValue([])
    await agent.focusSessionByKey('auto-deleted')
    expect(openSpy).not.toHaveBeenCalled()
    expect(agent.sessions.some((s) => s.key === 'auto-deleted')).toBe(false)

    vi.mocked(listAgentSessions).mockResolvedValue([
      {
        session_key: 'auto-real',
        title: '[Rule] Item',
        session_path: 'C:/data/ws-auto-real.jsonl',
        updated_at: '2026-12-06T01:00:00Z',
        last_status: 'success',
        run_count: 1,
        origin: 'automation',
        automation_rule_id: 1,
      },
    ])
    await agent.focusSessionByKey('auto-real')
    expect(openSpy).toHaveBeenCalledOnce()
    expect(agent.activeKey).toBe('auto-real')
  })
})
