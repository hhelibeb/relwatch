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
import type { Source } from '../api/sources'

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

function sampleSource(overrides: Partial<Source> = {}): Source {
  return {
    id: 10,
    source_type: 'github',
    owner: 'vuejs',
    repo: 'core',
    poll_interval_minutes: 60,
    enabled: true,
    last_checked_at: null,
    last_check_status: 'ok',
    last_check_message: null,
    consecutive_failures: 0,
    last_new_count: 0,
    muted: false,
    created_at: '2026-12-06T00:00:00Z',
    updated_at: '2026-12-06T00:00:00Z',
    description: null,
    config: null,
    ...overrides,
  }
}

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
    const testRunSrc = readFileSync(
      resolve(process.cwd(), 'src/components/automation/AutomationTestRunModal.vue'),
      'utf8',
    )
    expect(testRunSrc).toContain(':global(.auto-test-modal)')
    expect(testRunSrc).not.toContain(':deep(.auto-test-modal)')

    const editorSrc = readFileSync(
      resolve(process.cwd(), 'src/components/automation/AutomationRuleEditorModal.vue'),
      'utf8',
    )
    expect(editorSrc).not.toContain('BaseModal')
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

  it('auto-fills empty rule name from selected source and preserves manual edits', async () => {
    const sources = [
      sampleSource({ id: 10, owner: 'vuejs', repo: 'core' }),
      sampleSource({ id: 11, owner: 'vitejs', repo: 'vite' }),
    ]
    const wrapper = mount(AutomationRuleEditorModal, {
      props: {
        rule: null,
        sources,
        skills: [],
        defaultSettings: defaultAutomationSettings(),
        agentEnabled: false,
      },
      global: { stubs: { teleport: true } },
    })

    const getNameValue = () => (wrapper.get('#auto-rule-name-input').element as HTMLInputElement).value
    expect(getNameValue()).toBe('')

    // 切到「指定监控源」并勾选第一个源：自动预填名称
    await wrapper.findAll('.auto-seg-btn')[2].trigger('click')
    await wrapper.findAll('.auto-source-opt input[type="checkbox"]')[0].trigger('change')
    expect(getNameValue()).toBe('vuejs/core')

    // 未手动修改前取消勾选：恢复为空
    await wrapper.findAll('.auto-source-opt input[type="checkbox"]')[0].trigger('change')
    expect(getNameValue()).toBe('')

    // 重新勾选第一个源并在后面追加文字，再勾选/取消其他源不会覆盖用户输入
    await wrapper.findAll('.auto-source-opt input[type="checkbox"]')[0].trigger('change')
    expect(getNameValue()).toBe('vuejs/core')
    await wrapper.get('#auto-rule-name-input').setValue('vuejs/core 自动分析')
    await wrapper.findAll('.auto-source-opt input[type="checkbox"]')[1].trigger('change')
    expect(getNameValue()).toBe('vuejs/core 自动分析')
    await wrapper.findAll('.auto-source-opt input[type="checkbox"]')[0].trigger('change')
    expect(getNameValue()).toBe('vuejs/core 自动分析')

    wrapper.unmount()
  })

  it('supports @ skill and [[ source mention menus in prompt instruction', async () => {
    const sources = [
      sampleSource({ id: 10, owner: 'vuejs', repo: 'core' }),
      sampleSource({ id: 11, source_type: 'youtube', owner: 'UC123', repo: '', description: 'Tech Channel' }),
    ]
    const skills = ['C:/skills/summarize-release/SKILL.md', 'C:/skills/triage-bug/SKILL.md']

    const wrapper = mount(AutomationRuleEditorModal, {
      props: {
        rule: null,
        sources,
        skills,
        defaultSettings: defaultAutomationSettings(),
        agentEnabled: false,
      },
      global: { stubs: { teleport: true } },
    })

    const getTextarea = () => wrapper.get('#auto-rule-instruction-input')
    const getTextareaVal = () => (getTextarea().element as HTMLTextAreaElement).value
    const typeInstruction = async (val: string) => {
      const ta = getTextarea()
      const el = ta.element as HTMLTextAreaElement
      el.value = val
      el.setSelectionRange(val.length, val.length)
      await ta.trigger('input')
    }

    // 输入 @sum 触发 Skill 补全并用 Enter 选中（正文保留 @shortName 不断句）
    await typeInstruction('请按 @sum')
    expect(wrapper.find('.auto-mention-menu').exists()).toBe(true)
    expect(wrapper.findAll('.auto-mention-menu-item')).toHaveLength(1)

    await getTextarea().trigger('keydown', { key: 'Enter' })
    expect(wrapper.find('.auto-mention-menu').exists()).toBe(false)
    expect(getTextareaVal()).toBe('请按 @summarize-release ')
    expect(wrapper.get('.auto-ref-chip-skill').text()).toContain('@summarize-release')

    // 输入 [[vue 触发监控源补全，测试 Esc 只关闭菜单不关闭弹窗，再重新输入并选中
    await typeInstruction('先执行 @summarize-release，如果不成功，再尝试结合 [[vue')
    expect(wrapper.find('.auto-mention-menu').exists()).toBe(true)

    await getTextarea().trigger('keydown', { key: 'Escape' })
    expect(wrapper.find('.auto-mention-menu').exists()).toBe(false)
    expect(wrapper.emitted('close')).toBeUndefined()

    await typeInstruction('先执行 @summarize-release，如果不成功，再尝试结合 [[vue')
    expect(wrapper.find('.auto-mention-menu').exists()).toBe(true)
    await getTextarea().trigger('keydown', { key: 'Enter' })
    expect(getTextareaVal()).toBe('先执行 @summarize-release，如果不成功，再尝试结合 [[source:10]] ')
    expect(wrapper.findAll('.auto-ref-chip')).toHaveLength(2)
    expect(wrapper.text()).toContain('github | vuejs/core')

    // 继续通过快捷按钮追加第二个 Skill：同时展示 2 个 Skill 徽章 + 1 个监控源徽章，保存时 skill_path 为 null 交由后端多 Skill 解析
    const triggerBtns = wrapper.findAll('.auto-mention-trigger-btn')
    expect(triggerBtns).toHaveLength(2)
    await triggerBtns[0].trigger('click')
    expect(wrapper.find('.auto-mention-menu').exists()).toBe(true)
    await wrapper.findAll('.auto-mention-menu-item')[1].trigger('mousedown')
    expect(wrapper.findAll('.auto-ref-chip-skill')).toHaveLength(2)
    expect(getTextareaVal()).toContain('@triage-bug')

    await wrapper.get('#auto-rule-name-input').setValue('多 Skill 规则')
    await wrapper.get('.auto-modal-footer .btn-primary').trigger('click')
    expect(wrapper.emitted('save')).toHaveLength(1)
    expect(wrapper.emitted('save')![0][0]).toMatchObject({
      name: '多 Skill 规则',
      action_config: {
        skill_path: null,
        instruction: '先执行 @summarize-release，如果不成功，再尝试结合 [[source:10]] @triage-bug',
      },
    })

    // 点击移除按钮只移除对应的 Skill 或监控源，不影响另一项
    await wrapper.findAll('.auto-ref-chip-remove')[0].trigger('click')
    expect(wrapper.findAll('.auto-ref-chip-skill')).toHaveLength(1)
    expect(getTextareaVal()).not.toContain('@summarize-release')
    expect(getTextareaVal()).toContain('@triage-bug')

    // 单 Skill 保存时重新写入 skill_path
    await wrapper.get('.auto-modal-footer .btn-primary').trigger('click')
    expect(wrapper.emitted('save')![1][0]).toMatchObject({
      action_config: {
        skill_path: 'C:/skills/triage-bug/SKILL.md',
      },
    })

    await wrapper.findAll('.auto-ref-chip-remove')[1].trigger('click')
    expect(getTextareaVal()).not.toContain('[[source:10]]')

    await triggerBtns[1].trigger('click')
    expect(wrapper.find('.auto-mention-menu').exists()).toBe(true)
    await wrapper.findAll('.auto-mention-menu-item')[1].trigger('mousedown')
    expect(getTextareaVal()).toContain('[[source:11]]')

    wrapper.unmount()
  })

  it('materializes legacy skill_path into instruction when adding a second inline skill', async () => {
    const skills = ['C:/skills/skill-a/SKILL.md', 'C:/skills/skill-b/SKILL.md']
    const legacyRule = sampleRule({
      action_config: {
        skill_path: skills[0],
        instruction: '先分析变更内容',
        model: null,
        session_strategy: 'per_trigger',
        notify_on_finish: true,
        notify_only_on_failure: false,
      },
    })
    const wrapper = mount(AutomationRuleEditorModal, {
      props: {
        rule: legacyRule,
        sources: [],
        skills,
        defaultSettings: defaultAutomationSettings(),
        agentEnabled: false,
      },
      global: { stubs: { teleport: true } },
    })

    // 初始展示老规则的 legacy skill 徽章
    expect(wrapper.findAll('.auto-ref-chip-skill')).toHaveLength(1)
    expect(wrapper.get('.auto-ref-chip-skill').text()).toContain('@skill-a')

    // 通过正文追加第二个 Skill @skill-b：展示两个徽章
    const ta = wrapper.get('#auto-rule-instruction-input')
    const el = ta.element as HTMLTextAreaElement
    el.value = '先分析变更内容，必要时调用 @skill-b'
    el.setSelectionRange(el.value.length, el.value.length)
    await ta.trigger('input')
    expect(wrapper.findAll('.auto-ref-chip-skill')).toHaveLength(2)

    // 保存时 skill_path 置 null，但老规则的 @skill-a 被材化进 instruction，不会静默丢失
    await wrapper.get('.auto-modal-footer .btn-primary').trigger('click')
    expect(wrapper.emitted('save')).toHaveLength(1)
    expect(wrapper.emitted('save')![0][0]).toMatchObject({
      action_config: {
        skill_path: null,
        instruction: '@skill-a 先分析变更内容，必要时调用 @skill-b',
      },
    })

    wrapper.unmount()
  })
})
