import { describe, it, expect, vi, beforeEach } from 'vitest'
import { mount, flushPromises, DOMWrapper } from '@vue/test-utils'
import { nextTick, ref } from 'vue'
import { t, setLocale } from '../i18n'
import type { AgentChatMessage, AgentRunSummary } from '../api/agent'

// ========== Tauri 边界 Mocks ==========
const { mockUnlisten, mockListen, rpcHandlers } = vi.hoisted(() => {
  const rpcHandlers = new Map<string, (event: { payload: unknown }) => void>()
  const mockUnlisten = vi.fn()
  const mockListen = vi.fn((event: string, handler: (event: { payload: unknown }) => void) => {
    rpcHandlers.set(event, handler)
    return Promise.resolve(mockUnlisten)
  })
  return { mockUnlisten, mockListen, rpcHandlers }
})
vi.mock('@tauri-apps/api/event', () => ({ listen: mockListen }))
// 文件/确认对话框：默认「未选择」/「确认」（各用例按需覆盖）
const { openDialog, confirmDialog } = vi.hoisted(() => ({
  openDialog: vi.fn(),
  confirmDialog: vi.fn().mockResolvedValue(true),
}))
vi.mock('@tauri-apps/plugin-dialog', () => ({
  confirm: confirmDialog,
  open: openDialog,
}))
vi.mock('../api/client', async (importOriginal) => {
  const actual = await importOriginal<typeof import('../api/client')>()
  return { ...actual, copyTextToClipboard: vi.fn().mockResolvedValue(undefined) }
})

// Agent API：默认空目录 / 空会话 / 空消息
vi.mock('../api/agent', async (importOriginal) => {
  const actual = await importOriginal<typeof import('../api/agent')>()
  return {
    ...actual,
    getAgentConfig: vi.fn().mockResolvedValue({ enabled: true, agent_type: 'pi', binary: null, model: null, working_dir: null, prompt_suffix: null, timeout_seconds: 300, skills: [], max_concurrency: 3 }),
    listAgentRuns: vi.fn().mockResolvedValue([]),
    listAgentMessages: vi.fn().mockResolvedValue([]),
    listAgentSessions: vi.fn().mockResolvedValue([]),
    getAgentQueueStatus: vi.fn().mockResolvedValue({ position: null, other_running: false, running_sessions: [], max_concurrency: 1, running_count: 0 }),
    getAgentQueue: vi.fn().mockResolvedValue([]),
    getAgentSessionUsage: vi
      .fn()
      .mockResolvedValue({ message_count: 0, total_chars: 0, file_bytes: 0, input_tokens: 0, output_tokens: 0, cache_read_tokens: 0, total_tokens: 0, cost_micros: 0, has_usage: false }),
    // pi 进程健康指示：默认「未运行」（多数用例不关心，个别用例内覆盖）
    getAgentRpcStatus: vi.fn().mockResolvedValue({ running: false, pid: null, process_count: 0, restart_pending: false }),
    restartAgentRpc: vi.fn().mockResolvedValue(true),
    exportAgentSession: vi.fn().mockResolvedValue('C:/tmp/export.md'),
    getAgentAvailableModels: vi.fn().mockResolvedValue({
      models: [
        { provider: 'deepseek', id: 'deepseek-v4-flash', name: 'DeepSeek V4 Flash' },
        { provider: 'anthropic', id: 'claude-sonnet-4', name: 'Claude Sonnet 4' },
      ],
      current: { provider: 'deepseek', id: 'deepseek-v4-flash', name: 'DeepSeek V4 Flash' },
    }),
    runAgentJob: vi.fn().mockResolvedValue(1),
    deleteAgentSession: vi.fn().mockResolvedValue(undefined),
    openAgentSession: vi.fn().mockResolvedValue(undefined),
    getAgentSessionCommand: vi.fn().mockResolvedValue('pi --session x'),
  }
})
vi.mock('../api/sources', async (importOriginal) => {
  const actual = await importOriginal<typeof import('../api/sources')>()
  return { ...actual, listSources: vi.fn().mockResolvedValue([]) }
})
vi.mock('../api/releases', async (importOriginal) => {
  const actual = await importOriginal<typeof import('../api/releases')>()
  return { ...actual, getReleaseCatalog: vi.fn().mockResolvedValue([]) }
})
vi.mock('../composables/useUsageTracking', () => ({ track: vi.fn() }))
const { mockPopupContextMenu } = vi.hoisted(() => ({
  mockPopupContextMenu: vi.fn().mockResolvedValue(true),
}))
vi.mock('../composables/useAppContextMenu', async (importOriginal) => {
  const actual = await importOriginal<typeof import('../composables/useAppContextMenu')>()
  return { ...actual, popupContextMenu: mockPopupContextMenu }
})
// jsdom 无本地化渲染，固定时间格式
vi.mock('../utils', async (importOriginal) => {
  const actual = await importOriginal<typeof import('../utils')>()
  return { ...actual, formatDate: vi.fn(() => '2025-01-01 00:00') }
})

import AgentWorkspace from '../components/AgentWorkspace.vue'

import {
  listAgentMessages,
  listAgentRuns,
  listAgentSessions,
  runAgentJob,
  getAgentConfig,
  getAgentQueueStatus,
  getAgentRpcStatus,
  restartAgentRpc,
  exportAgentSession,
  getAgentSessionUsage,
  deleteAgentSession,
} from '../api/agent'
import { listSources } from '../api/sources'
import { getReleaseCatalog } from '../api/releases'
import type { ReleaseInfo } from '../api/releases'
import type { AgentEntityRefSeed } from '../types/agent'
import { useUiStore } from '../stores/ui'
import { InvokeI18nError, copyTextToClipboard } from '../api/client'
import { dispatchFind, registerFindHandler, hasActiveOverlay } from '../composables/contextMenuBus'
import { findMenuItem, triggerMenuItem } from './helpers/contextMenuMock'
import type { AppMenuItem } from '../composables/useAppContextMenu'

function lastContextMenuItems(): AppMenuItem[] {
  const call = mockPopupContextMenu.mock.calls.at(-1)
  return (call?.[0] ?? []) as AppMenuItem[]
}

/** 等待流式合帧窗口（组件内 50ms）刷完：RPC 事件入队后须等真实 timer
 *  触发 flush，flushPromises 只清微任务等不到 50ms 定时器。 */
async function flushRpcFrame() {
  await new Promise((resolve) => setTimeout(resolve, 60))
  await flushPromises()
}

/**
 * 构造落区 dragover/drop 用的 dataTransfer 替身。
 * 必须同时提供 types 与 getData：落区用 types 探测拖拽类型（dragover 阶段浏览器
 * 禁止读 getData），真实浏览器对实体拖拽会给出自定义 MIME，对拖动选中文本只给
 * text/plain——正是这个差异决定「拦截」还是「放行给原生」。
 * 传 entity 省略 → 模拟拖动选中文本；传 entity 对象 → 模拟应用内实体拖拽。
 */
function dragDataTransfer(entity?: unknown) {
  if (entity === undefined) {
    // 拖动选中文本：浏览器只提供 text/plain，无自定义 MIME
    return {
      types: ['text/plain'],
      getData: (fmt: string) => (fmt === 'text/plain' ? '选中的对话文本' : ''),
      setData: () => {},
      effectAllowed: 'uninitialized',
      dropEffect: 'none',
    }
  }
  return {
    types: ['application/x-relwatch-entity'],
    getData: (fmt: string) => (fmt === 'application/x-relwatch-entity' ? JSON.stringify(entity) : ''),
    setData: () => {},
    effectAllowed: 'copy',
    dropEffect: 'none',
  }
}

/** Teleport 到 body 的浮层（rpc 状态菜单 / 会话 ⋯ 菜单）不在 wrapper 子树内，须以 document.body 为根查找。 */
function findTeleported(selector: string): DOMWrapper<Element> {
  return new DOMWrapper(document.body).find(selector)
}

function findTeleportedAll(selector: string): DOMWrapper<Element>[] {
  return new DOMWrapper(document.body).findAll(selector)
}

/** 构造一个 run 摘要（默认：本会话第一轮超时失败）。模块级，两个 describe 共用。 */
function makeRun(over: Record<string, unknown> = {}): AgentRunSummary {
  return {
    id: 20,
    session_key: 'test-session',
    skill_path: null,
    entities: '[]',
    instruction: '帮我总结这个版本',
    model: null,
    session_path: null,
    status: 'timeout',
    exit_code: null,
    error: 'err.agent.timeout|300',
    started_at: null,
    finished_at: null,
    created_at: '2025-01-01T00:00:00.000Z',
    files: null,
    ...over,
  } as unknown as AgentRunSummary
}

/** 构造一条 release 目录项（实体 chip 的可读名解析用；默认：GitHub 源 + 语义化 tag）。 */
function makeRelease(over: Record<string, unknown> = {}): ReleaseInfo {
  return {
    id: 7,
    source_id: 1,
    source_type: 'github',
    owner: 'earendil-works',
    repo: 'pi',
    tag_name: 'v0.86.1',
    release_name: 'v0.86.1',
    html_url: 'https://github.com/earendil-works/pi/releases/tag/v0.86.1',
    published_at: '2026-09-20T11:19:20Z',
    prerelease: false,
    body: null,
    detected_at: '2026-09-20T11:33:17Z',
    notification_status: 'pending',
    snooze_until: null,
    ai_summary: null,
    ai_importance: null,
    body_translated: null,
    extra_metadata: null,
    // GitHub 源的 description 是仓库描述，可读名走 owner/repo；此处给个可断言的特征值
    source_description: 'pi 仓库描述',
    flag: 0,
    version_bump: null,
    ...over,
  } as unknown as ReleaseInfo
}

/** 等目录刷新合帧窗口（组件内 50ms）走完：与 flushRpcFrame 同理，
 *  flushPromises 清不掉定时器，必须等真实 timer。 */
async function flushCatalogFrame() {
  await new Promise((resolve) => setTimeout(resolve, 70))
  await flushPromises()
}

function sampleMessages(): AgentChatMessage[] {
  return [
    {
      role: 'user',
      timestamp: '2025-01-01T00:00:00.000Z',
      model: null,
      blocks: [{ kind: 'text', text: '帮我总结这个版本' }],
    },
    {
      role: 'assistant',
      timestamp: '2025-01-01T00:00:01.000Z',
      model: 'claude-test',
      blocks: [
        { kind: 'thinking', text: '先看实体信息' },
        { kind: 'text', text: '**总结**：这是 v1.0.0 版本' },
        { kind: 'toolCall', id: 'call_1', name: 'bash', args: '{"cmd":"ls"}' },
      ],
    },
    {
      role: 'toolResult',
      timestamp: '2025-01-01T00:00:02.000Z',
      model: null,
      blocks: [{ kind: 'toolResult', id: 'call_1', tool_name: 'bash', text: 'src\n', is_error: false }],
    },
  ]
}

/** Agent 配置默认值。mockResolvedValue 会跨用例残留（用例内为造 skill 菜单而覆盖
 *  skills），不复位就会泄漏给后面的用例，让断言依赖执行顺序——故 beforeEach 每轮复位。 */
function agentConfig(skills: string[] = []) {
  return {
    enabled: true,
    agent_type: 'pi',
    binary: null,
    model: null,
    working_dir: null,
    prompt_suffix: null,
    timeout_seconds: 300,
    max_concurrency: 3,
    skills,
  }
}

beforeEach(() => {
  setLocale('zh-CN')
  localStorage.clear() // 会话索引走 localStorage，用例间必须隔离
  vi.mocked(listAgentMessages).mockResolvedValue(sampleMessages())
  vi.mocked(listAgentSessions).mockResolvedValue([])
  vi.mocked(getAgentConfig).mockResolvedValue(agentConfig())
  // 实体目录同理：mockResolvedValue/mockRejectedValue 跨用例残留会让断言依赖执行顺序
  vi.mocked(listSources).mockResolvedValue([])
  vi.mocked(getReleaseCatalog).mockResolvedValue([])
  vi.mocked(copyTextToClipboard).mockReset().mockResolvedValue(undefined)
})

describe('AgentWorkspace 冒烟', () => {
  it('渲染标题、会话边栏、输入区', async () => {
    const wrapper = mount(AgentWorkspace, {
      
    })
    await flushPromises()
    expect(wrapper.text()).toContain(t('agent.workspace_title'))
    expect(wrapper.find('.agent-ws-sidebar').exists()).toBe(true)
    expect(wrapper.find('.agent-ws-textarea').exists()).toBe(true)
    expect(wrapper.find('.agent-ws-submit').exists()).toBe(true)
    wrapper.unmount()
  })

  it('空会话显示提示文案，不崩溃', async () => {
    vi.mocked(listAgentMessages).mockResolvedValue([])
    const wrapper = mount(AgentWorkspace, { global: { provide: {} } })
    await flushPromises()
    expect(wrapper.find('.agent-ws-hint-empty').exists()).toBe(true)
    wrapper.unmount()
  })

  it('渲染用户/助手消息气泡与工具折叠卡片', async () => {
    const wrapper = mount(AgentWorkspace, { global: { provide: {} } })
    await flushPromises()
    const text = wrapper.text()
    expect(text).toContain('帮我总结这个版本')
    expect(text).toContain('总结')
    expect(text).toContain(t('agent.thinking')) // 思考折叠标题
    expect(wrapper.findAll('.agent-ws-tool-card').length).toBeGreaterThan(0)
    expect(wrapper.findAll('.agent-ws-bubble-user').length).toBe(1)
    expect(wrapper.findAll('.agent-ws-bubble-assistant').length).toBe(1)
    wrapper.unmount()
  })

  it('assistant 消息里的 bash 块直接渲染输出（流式命令输出不再等整轮结束）', async () => {
    vi.mocked(listAgentMessages).mockResolvedValue([
      {
        role: 'assistant',
        timestamp: '2025-01-01T00:00:01.000Z',
        model: 'claude',
        blocks: [
          { kind: 'text', text: '跑一下' },
          { kind: 'bash', command: 'ls -1', output: 'src\nnode_modules', exit_code: 0, truncated: false },
        ],
      },
    ] as never)
    const wrapper = mount(AgentWorkspace, { global: { provide: {} } })
    await flushPromises()

    const live = wrapper.find('.agent-ws-bash-live')
    expect(live.exists()).toBe(true)
    expect(live.text()).toContain('$ ls -1')
    expect(live.text()).toContain('node_modules')
    wrapper.unmount()
  })

  it('seed 预置实体显示为引用 chip', async () => {
    const seed: { entities: AgentEntityRefSeed[] } = { entities: [{ kind: 'release', id: 7 }] }
    const wrapper = mount(AgentWorkspace, {
      props: { seed },
      global: { provide: {} },
    })
    await flushPromises()
    expect(wrapper.findAll('.agent-ws-chip-attached').length).toBe(1)
    wrapper.unmount()
  })

  it('关闭按钮触发 close 事件', async () => {
    const wrapper = mount(AgentWorkspace, { global: { provide: {} } })
    await flushPromises()
    await wrapper.find('.agent-ws-close').trigger('click')
    expect(wrapper.emitted('close')).toBeTruthy()
    wrapper.unmount()
  })

  it('菜单打开时 Enter 只选择菜单项，不自动提交；提交时清理 @skill 标记', async () => {
    const SKILL = 'E:\\project\\relwatch\\.pi\\skills\\commit\\SKILL.md'
    vi.mocked(getAgentConfig).mockResolvedValue(agentConfig([SKILL]))
    const wrapper = mount(AgentWorkspace, {
      
    })
    await flushPromises()
    const ta = wrapper.find('.agent-ws-textarea')

    // 输入 @ 打开 skill 菜单
    await ta.setValue('@')
    await flushPromises()
    expect(wrapper.find('.agent-ws-menu').exists()).toBe(true)

    // Enter 选择菜单项：不应提交，只插入短名
    await ta.trigger('keydown', { key: 'Enter' })
    await flushPromises()
    expect(vi.mocked(runAgentJob)).not.toHaveBeenCalled()
    expect(wrapper.find('.agent-ws-menu').exists()).toBe(false)
    expect((ta.element as HTMLTextAreaElement).value).toBe('@commit ')

    // 继续输入指令后 Enter：正常提交，instruction 不含 @skill 标记
    await ta.setValue('@commit 帮我看看')
    await ta.trigger('keydown', { key: 'Enter' })
    await flushPromises()
    expect(vi.mocked(runAgentJob)).toHaveBeenCalledTimes(1)
    expect(vi.mocked(runAgentJob)).toHaveBeenCalledWith(
      expect.objectContaining({ skillPath: SKILL, instruction: '帮我看看' }),
    )
    wrapper.unmount()
  })

  it('工作区支持多 Skill 与监控源句中编排：展示多个徽章并保留完整指令提交', async () => {
    const SKILL1 = 'C:\\skills\\skill1\\SKILL.md'
    const SKILL2 = 'C:\\skills\\skill2\\SKILL.md'
    vi.mocked(getAgentConfig).mockResolvedValue(agentConfig([SKILL1, SKILL2]))
    vi.mocked(runAgentJob).mockClear()
    const wrapper = mount(AgentWorkspace)
    await flushPromises()
    const ta = wrapper.find('.agent-ws-textarea')

    await ta.setValue('先执行@skill1，如果不成功，再尝试结合[[source:1]]使用@skill2。')
    await flushPromises()

    const badges = wrapper.findAll('.agent-ws-input .agent-ws-skill-badge')
    expect(badges.map((b) => b.text())).toEqual(['@skill1', '@skill2'])

    await ta.trigger('keydown', { key: 'Enter' })
    await flushPromises()
    expect(vi.mocked(runAgentJob)).toHaveBeenCalledTimes(1)
    expect(vi.mocked(runAgentJob)).toHaveBeenCalledWith(
      expect.objectContaining({
        skillPath: null,
        entities: [{ kind: 'source', id: 1 }],
        instruction: '先执行@skill1，如果不成功，再尝试结合监控源 #1使用@skill2。',
      }),
    )
    wrapper.unmount()
  })

  it('提交成功后输入区的引用 chip 与 skill 徽章一并清空（不带进下一轮）', async () => {
    const SKILL = 'E:\\project\\relwatch\\.pi\\skills\\commit\\SKILL.md'
    vi.mocked(getAgentConfig).mockResolvedValue(agentConfig([SKILL]))
    const seed: { entities: AgentEntityRefSeed[] } = { entities: [{ kind: 'release', id: 7 }] }
    vi.mocked(runAgentJob).mockClear() // 本 describe 的 beforeEach 不负责清 runAgentJob，调用计数会跨用例累积
    const wrapper = mount(AgentWorkspace, {
      props: { seed },
      
    })
    await flushPromises()
    const ta = wrapper.find('.agent-ws-textarea')
    expect(wrapper.findAll('.agent-ws-chip-attached').length).toBe(1) // seed 引用 chip

    // @ 打开 skill 菜单 → Enter 选中：skill 徽章出现在输入区上方
    // 选择器必须限定在输入区（.agent-ws-input）：.agent-ws-skill-badge 在消息区
    // user 气泡上也有一个（run.skill_path），全局查会让「输入区是否清空」被消息区的
    // 徽章掩盖，用例随 listAgentRuns 的 mock 变化而假通过 / 假失败
    await ta.setValue('@')
    await flushPromises()
    await ta.trigger('keydown', { key: 'Enter' })
    await flushPromises()
    expect(wrapper.find('.agent-ws-input .agent-ws-skill-badge').exists()).toBe(true)

    await ta.setValue('@commit 帮我看看')
    await ta.trigger('keydown', { key: 'Enter' })
    await flushPromises()

    expect(vi.mocked(runAgentJob)).toHaveBeenCalledTimes(1)
    // 本轮引用已由 run 承载、在消息区以 chip / 徽章展示；输入区必须清空，
    // 否则下一轮会被静默带上这一轮的选择
    expect(wrapper.find('.agent-ws-input .agent-ws-skill-badge').exists()).toBe(false)
    expect(wrapper.findAll('.agent-ws-chip-attached').length).toBe(0)
    wrapper.unmount()
  })

  it('user 消息中的 skill 全文折叠为徽章，不刷屏', async () => {
    const SKILL = 'E:\\project\\videocaption\\.agents\\skills\\youtube-caption\\SKILL.md'
    const longBody = '# 全文很长\n' + 'x'.repeat(2000)
    vi.mocked(listAgentMessages).mockResolvedValue([
      {
        role: 'user',
        timestamp: '2025-01-01T00:00:00.000Z',
        model: null,
        blocks: [
          {
            kind: 'text',
            text: `<skill name="youtube-caption" location="${SKILL}">\n${longBody}\n</skill>\n执行 请开始执行。`,
          },
        ],
      },
    ])
    vi.mocked(listAgentRuns).mockResolvedValue([
      makeRun({
        id: 1,
        session_key: 'k',
        skill_path: SKILL,
        instruction: '执行',
        status: 'success',
        exit_code: 0,
        error: null,
        started_at: '2025-01-01T00:00:00.000Z',
        finished_at: '2025-01-01T00:00:05.000Z',
      }),
    ])
    const wrapper = mount(AgentWorkspace, {
      
    })
    await flushPromises()
    const text = wrapper.text()
    expect(text).not.toContain('# 全文很长')
    expect(text).toContain('执行')
    expect(text).toContain('@youtube-caption')
    wrapper.unmount()
  })

  it('流式进行中只显示流式消息，不重复叠加全量', async () => {
    // 预置会话 key：让 RPC 事件能匹配当前会话
    localStorage.setItem(
      'relwatch.agent.sessions.v1',
      JSON.stringify([{ key: 'test-session', title: 't', updatedAt: Date.now() }]),
    )
    // 全量（JSONL）已含同轮 assistant 内容
    vi.mocked(listAgentMessages).mockResolvedValue([sampleMessages()[1]])
    const wrapper = mount(AgentWorkspace, { global: { provide: {} } })
    await flushPromises()
    const emitRpc = (event: string) => {
      const handler = rpcHandlers.get('agent-rpc-stream') as ((e: { payload: unknown }) => void) | undefined
      handler?.({ payload: { session_key: 'test-session', run_id: 1, event } })
    }
    // 流式：同轮内容以 text_delta 到达（合帧窗口内合并处理）
    emitRpc(JSON.stringify({ type: 'message_update', assistantMessageEvent: { type: 'text_delta', delta: '总结：这是 v1.0.0 版本' } }))
    await flushRpcFrame()
    const count = wrapper.text().split('总结：这是 v1.0.0 版本').length - 1
    expect(count).toBe(1) // 流式优先，全量未叠加 → 只出现一次
    // 终态：回落全量校准，仍不重复
    emitRpc(JSON.stringify({ type: 'agent_settled' }))
    await flushRpcFrame()
    expect(wrapper.text().split('总结：这是 v1.0.0 版本').length - 1).toBe(1)
    wrapper.unmount()
    localStorage.removeItem('relwatch.agent.sessions.v1')
  })

  it('[[ 引用菜单显示可读名称，并支持按频道名/标题检索', async () => {
    vi.mocked(listSources).mockResolvedValue([
      {
        id: 1,
        source_type: 'youtube',
        owner: 'UCabcdefghijklmnopqrst',
        repo: 'UULF3DnkX5QjIvH3yssXqJA',
        poll_interval_minutes: 30,
        enabled: true,
        last_checked_at: null,
        last_check_status: 'ok',
        last_check_message: null,
        consecutive_failures: 0,
        last_new_count: 0,
        muted: false,
        created_at: '2025-01-01T00:00:00Z',
        updated_at: '2025-01-01T00:00:00Z',
        description: '宁静ASMR频道',
        config: null,
      },
    ])
    vi.mocked(getReleaseCatalog).mockResolvedValue([
      {
        id: 7,
        source_id: 1,
        source_type: 'youtube',
        owner: 'UCabcdefghijklmnopqrst',
        repo: '8Pi_1HjBUPU',
        tag_name: '8Pi_1HjBUPU',
        release_name: '白袜轻蹭耳朵柔和触发音',
        html_url: 'https://www.youtube.com/watch/?v=8Pi_1HjBUPU',
        published_at: '2026-08-15T04:16:52Z',
        prerelease: false,
        body: null,
        detected_at: '2026-08-15T04:17:00Z',
        notification_status: 'pending',
        snooze_until: null,
        ai_summary: null,
        ai_importance: null,
        body_translated: null,
        extra_metadata: null,
        source_description: '宁静ASMR频道',
        flag: 0,
        version_bump: null,
      },
    ])
    const wrapper = mount(AgentWorkspace, {
      
    })
    await flushPromises()
    const ta = wrapper.find('.agent-ws-textarea')

    // 空查询：菜单显示可读名（频道名 · 标题），而非 ID 代码
    await ta.setValue('[[')
    await flushPromises()
    const menuText = wrapper.find('.agent-ws-menu').text()
    expect(menuText).toContain('宁静ASMR频道 · 白袜轻蹭耳朵柔和触发音')
    expect(menuText).not.toContain('8Pi_1HjBUPU')

    // 按频道名检索：应能过滤出该频道的视频
    await ta.setValue('[[宁静')
    await flushPromises()
    expect(wrapper.find('.agent-ws-menu').text()).toContain('宁静ASMR频道 · 白袜轻蹭耳朵柔和触发音')

    // 按标题检索
    await ta.setValue('[[白袜')
    await flushPromises()
    expect(wrapper.find('.agent-ws-menu').text()).toContain('宁静ASMR频道 · 白袜轻蹭耳朵柔和触发音')

    // 无关词：无匹配提示
    await ta.setValue('[[不存在的频道')
    await flushPromises()
    expect(wrapper.find('.agent-ws-menu-empty').exists()).toBe(true)
    wrapper.unmount()
  })

  it('GitHub 版本/源的可读名用 owner/repo，仓库描述不当名称显示', async () => {
    // GitHub 源的 description 存的是仓库描述文字（后端检查成功后刷新），不是名称：
    // 用例防「把仓库描述当频道名显示成『仓库描述 · tag』」的回归
    vi.mocked(listSources).mockResolvedValue([
      {
        id: 1,
        source_type: 'github',
        owner: 'tauri-apps',
        repo: 'tauri',
        poll_interval_minutes: 30,
        enabled: true,
        last_checked_at: null,
        last_check_status: 'ok',
        last_check_message: null,
        consecutive_failures: 0,
        last_new_count: 0,
        muted: false,
        created_at: '2025-01-01T00:00:00Z',
        updated_at: '2025-01-01T00:00:00Z',
        description: 'Build smaller, faster desktop apps',
        config: null,
      },
    ])
    vi.mocked(getReleaseCatalog).mockResolvedValue([
      {
        id: 7,
        source_id: 1,
        source_type: 'github',
        owner: 'tauri-apps',
        repo: 'tauri',
        tag_name: 'v2.0.0',
        release_name: 'Tauri 2.0.0',
        html_url: 'https://github.com/tauri-apps/tauri/releases/tag/v2.0.0',
        published_at: '2026-08-15T04:16:52Z',
        prerelease: false,
        body: null,
        detected_at: '2026-08-15T04:17:00Z',
        notification_status: 'pending',
        snooze_until: null,
        ai_summary: null,
        ai_importance: null,
        body_translated: null,
        extra_metadata: null,
        source_description: 'Build smaller, faster desktop apps',
        flag: 0,
        version_bump: null,
      },
    ])
    const wrapper = mount(AgentWorkspace, { global: { provide: {} } })
    await flushPromises()
    const ta = wrapper.find('.agent-ws-textarea')

    // [[ 菜单：版本项显示 owner/repo · 版本名；源项显示 owner/repo；均不显示仓库描述
    await ta.setValue('[[')
    await flushPromises()
    const menuText = wrapper.find('.agent-ws-menu').text()
    expect(menuText).toContain('tauri-apps/tauri · Tauri 2.0.0')
    expect(menuText).toContain('tauri-apps/tauri')
    expect(menuText).not.toContain('Build smaller')
    await ta.setValue('')

    // 拖入版本实体 → chip 同样显示 owner/repo（版本名），不显示仓库描述
    await wrapper.find('.agent-ws-main').trigger('drop', {
      dataTransfer: dragDataTransfer({ kind: 'release', id: 7 }),
    })
    await flushPromises()
    const chipText = wrapper.find('.agent-ws-chip-attached .agent-ws-chip-text').text()
    expect(chipText).toContain('tauri-apps/tauri · Tauri 2.0.0')
    expect(chipText).not.toContain('Build smaller')
    wrapper.unmount()
  })

  it('拖到标题栏：切换新会话并预置实体引用', async () => {
    const showToast = vi.spyOn(useUiStore(), 'showToast')
    // 预置一个历史会话：初始处于旧会话（非新会话状态）
    localStorage.setItem(
      'relwatch.agent.sessions.v1',
      JSON.stringify([{ key: 'old-session', title: '旧会话', updatedAt: Date.now() }]),
    )
    const wrapper = mount(AgentWorkspace, {
      
    })
    await flushPromises()
    // 初始：处于旧会话、无引用 chip、无草稿会话
    expect(wrapper.find('.agent-ws-session-item.draft').exists()).toBe(false)
    expect(wrapper.findAll('.agent-ws-chip-attached').length).toBe(0)

    const header = wrapper.find('.agent-ws-header')
    // 拖拽悬停：标题栏出现虚线框 + 提示文本，工作区主体不高亮
    await header.trigger('dragenter', { dataTransfer: dragDataTransfer({ kind: 'release', id: 7 }) })
    expect(header.classes()).toContain('drop-over')
    expect(wrapper.find('.agent-ws-drop-hint-header').exists()).toBe(true)
    expect(wrapper.find('.agent-ws-main').classes()).not.toContain('drag-over')
    // 把版本实体放到标题栏
    await header.trigger('drop', {
      dataTransfer: dragDataTransfer({ kind: 'release', id: 7 }),
    })
    await flushPromises()
    // 已切换为新建的草稿会话（新建即登记）+ 引用 chip 放入
    expect(wrapper.find('.agent-ws-session-item.draft').exists()).toBe(true)
    expect(wrapper.findAll('.agent-ws-chip-attached').length).toBe(1)
    // 不再弹 Toast（右下角 Toast 会压住发送/附件按钮并吞点击），改为 chip 高亮就地反馈
    expect(showToast).not.toHaveBeenCalled()
    expect(wrapper.find('.agent-ws-chip-attached').classes()).toContain('is-new')
    // Toast 原先承担的告知作用交给屏幕阅读器 live region
    expect(wrapper.find('.agent-ws-sr-only').text()).toBe(t('agent.attached'))
    // 拖放结束提示层消失
    expect(wrapper.find('.agent-ws-drop-hint-header').exists()).toBe(false)
    wrapper.unmount()
    localStorage.removeItem('relwatch.agent.sessions.v1')
  })

  it('拖到工作区主体：添加到当前会话（不新建）', async () => {
    const showToast = vi.spyOn(useUiStore(), 'showToast')
    // 预置一个历史会话：初始处于旧会话
    localStorage.setItem(
      'relwatch.agent.sessions.v1',
      JSON.stringify([{ key: 'old-session', title: '旧会话', updatedAt: Date.now() }]),
    )
    const wrapper = mount(AgentWorkspace, {
      
    })
    await flushPromises()
    const main = wrapper.find('.agent-ws-main')
    // 拖拽悬停：工作区主体出现虚线框 + 提示文本，标题栏不高亮
    await main.trigger('dragover', { dataTransfer: dragDataTransfer({ kind: 'source', id: 3 }) })
    expect(main.classes()).toContain('drag-over')
    expect(wrapper.find('.agent-ws-drop-hint-main').exists()).toBe(true)
    expect(wrapper.find('.agent-ws-header').classes()).not.toContain('drop-over')
    // 把监控源实体放到工作区
    await main.trigger('drop', {
      dataTransfer: dragDataTransfer({ kind: 'source', id: 3 }),
    })
    await flushPromises()
    // 仍处于旧会话（未新建）+ 引用加入当前会话 + 就地高亮（不弹 Toast）
    expect(wrapper.find('.agent-ws-session-item.draft').exists()).toBe(false)
    expect(wrapper.findAll('.agent-ws-chip-attached').length).toBe(1)
    expect(showToast).not.toHaveBeenCalled()
    expect(wrapper.find('.agent-ws-chip-attached').classes()).toContain('is-new')
    expect(wrapper.find('.agent-ws-sr-only').text()).toBe(t('agent.attached'))
    wrapper.unmount()
    localStorage.removeItem('relwatch.agent.sessions.v1')
  })

  // ── 非实体拖拽必须放行给原生（回归守卫）──
  // 拖动选中的对话文本拖入输入框，本应由 textarea 原生行为插入；若落区不判类型
  // 一律 preventDefault，就会把这层原生能力取消。
  it('拖动选中文本经过工作区：不拦截默认行为、不弹实体提示', async () => {
    const wrapper = mount(AgentWorkspace, { global: { provide: {} } })
    await flushPromises()
    const main = wrapper.find('.agent-ws-main')

    // dragover：不应 preventDefault，也不应出现实体落区高亮
    const dragOverEvent = new Event('dragover', { bubbles: true, cancelable: true })
    Object.assign(dragOverEvent, { dataTransfer: dragDataTransfer() })
    main.element.dispatchEvent(dragOverEvent)
    await nextTick()

    expect(dragOverEvent.defaultPrevented).toBe(false)
    expect(main.classes()).not.toContain('drag-over')
    expect(wrapper.find('.agent-ws-drop-hint-main').exists()).toBe(false)

    // drop：不应 preventDefault（放行给 textarea 原生插入），也不应产生引用 chip
    const dropEvent = new Event('drop', { bubbles: true, cancelable: true })
    Object.assign(dropEvent, { dataTransfer: dragDataTransfer() })
    main.element.dispatchEvent(dropEvent)
    await flushPromises()

    expect(dropEvent.defaultPrevented).toBe(false)
    expect(wrapper.findAll('.agent-ws-chip-attached').length).toBe(0)
    wrapper.unmount()
  })

  it('拖动选中文本经过标题栏：同样不拦截、不高亮', async () => {
    const wrapper = mount(AgentWorkspace, { global: { provide: {} } })
    await flushPromises()
    const header = wrapper.find('.agent-ws-header')

    const dragEnterEvent = new Event('dragenter', { bubbles: true, cancelable: true })
    Object.assign(dragEnterEvent, { dataTransfer: dragDataTransfer() })
    header.element.dispatchEvent(dragEnterEvent)
    await nextTick()

    expect(dragEnterEvent.defaultPrevented).toBe(false)
    expect(header.classes()).not.toContain('drop-over')
    expect(wrapper.find('.agent-ws-drop-hint-header').exists()).toBe(false)
    wrapper.unmount()
  })

  it('实体拖拽仍被拦截：dragover 高亮、drop 插入引用（分流未误伤正常路径）', async () => {
    const wrapper = mount(AgentWorkspace, { global: { provide: {} } })
    await flushPromises()
    const main = wrapper.find('.agent-ws-main')

    const dragOverEvent = new Event('dragover', { bubbles: true, cancelable: true })
    Object.assign(dragOverEvent, { dataTransfer: dragDataTransfer({ kind: 'source', id: 3 }) })
    main.element.dispatchEvent(dragOverEvent)
    await nextTick()

    expect(dragOverEvent.defaultPrevented).toBe(true)
    expect(main.classes()).toContain('drag-over')

    const dropEvent = new Event('drop', { bubbles: true, cancelable: true })
    Object.assign(dropEvent, { dataTransfer: dragDataTransfer({ kind: 'source', id: 3 }) })
    main.element.dispatchEvent(dropEvent)
    await flushPromises()

    expect(dropEvent.defaultPrevented).toBe(true)
    expect(wrapper.findAll('.agent-ws-chip-attached').length).toBe(1)
    wrapper.unmount()
  })

  // ── 实体目录时效性（回归）──
  // 目录若只在面板打开时拉一次快照，主列表却实时刷新，面板开着时刚采到的版本
  // 就会解析不出可读名：chip 退化成 `release #124741`，重试还会误判为已删除把引用静默剔除。
  it('面板打开后新采集的版本：release-state-changed 刷新目录，chip 从 #id 变为可读名', async () => {
    // 打开面板时该版本尚未入库（模拟「面板已开着，随后轮询才采到」）
    vi.mocked(getReleaseCatalog).mockResolvedValue([])
    const wrapper = mount(AgentWorkspace, { global: { provide: {} } })
    await flushPromises()
    await wrapper.find('.agent-ws-main').trigger('drop', {
      dataTransfer: dragDataTransfer({ kind: 'release', id: 7 }),
    })
    // 先让「拖入未知实体」触发的自愈刷新跑完（这次后端仍返回空），把两条路径分开验
    await flushCatalogFrame()
    const chip = () => wrapper.find('.agent-ws-chip-attached').text()
    expect(chip()).toContain(t('agent.entity_name_unavailable', '7'))
    expect(chip()).not.toContain('release #') // 不再有读起来像版本号的裸 id 回退

    // 后端采集到该版本并广播 release-state-changed（payload = release id）
    vi.mocked(getReleaseCatalog).mockResolvedValue([makeRelease()])
    rpcHandlers.get('release-state-changed')?.({ payload: 7 })
    await flushCatalogFrame()

    // 名称解析是响应式的：目录到手后 chip 自行变可读，无需重开面板或重新拖入
    expect(chip()).toContain('earendil-works/pi · v0.86.1')
    expect(chip()).not.toContain(t('agent.entity_name_unavailable', '7'))
    wrapper.unmount()
  })

  it('拖入目录外的实体：自动补拉目录，chip 自行变可读（订阅建立前/首载失败的兜底）', async () => {
    // 首次加载失败：面板挂载时目录为空
    vi.mocked(getReleaseCatalog).mockRejectedValue(new Error('db busy'))
    const wrapper = mount(AgentWorkspace, { global: { provide: {} } })
    await flushPromises()
    const callsAfterMount = vi.mocked(getReleaseCatalog).mock.calls.length

    // 拖入时目录里没有 → 补拉一次，此刻后端已恢复
    vi.mocked(getReleaseCatalog).mockResolvedValue([makeRelease()])
    await wrapper.find('.agent-ws-main').trigger('drop', {
      dataTransfer: dragDataTransfer({ kind: 'release', id: 7 }),
    })
    await flushCatalogFrame()

    expect(vi.mocked(getReleaseCatalog).mock.calls.length).toBeGreaterThan(callsAfterMount)
    const chip = () => wrapper.find('.agent-ws-chip-attached').text()
    expect(chip()).toContain('earendil-works/pi · v0.86.1')

    // 目录已认得它：再拖一次不再补拉（正常拖拽不该反复拉 200 行全量）
    const callsAfterSelfHeal = vi.mocked(getReleaseCatalog).mock.calls.length
    await wrapper.find('.agent-ws-main').trigger('drop', {
      dataTransfer: dragDataTransfer({ kind: 'release', id: 7 }),
    })
    await flushCatalogFrame()
    expect(vi.mocked(getReleaseCatalog).mock.calls.length).toBe(callsAfterSelfHeal)
    wrapper.unmount()
  })

  it('目录刷新部分失败：源列表拉取失败不清空已到手的版本名称映射', async () => {
    // 两条请求独立处理：源列表拉取失败不得清空已到手的版本名称映射
    vi.mocked(listSources).mockRejectedValue(new Error('db busy'))
    vi.mocked(getReleaseCatalog).mockResolvedValue([makeRelease()])
    const wrapper = mount(AgentWorkspace, { global: { provide: {} } })
    await flushPromises()
    await wrapper.find('.agent-ws-main').trigger('drop', {
      dataTransfer: dragDataTransfer({ kind: 'release', id: 7 }),
    })
    await flushCatalogFrame()
    expect(wrapper.find('.agent-ws-chip-attached').text()).toContain('earendil-works/pi · v0.86.1')
    wrapper.unmount()
  })

  it('user 消息整条被 <用户指令> 包裹时剥离标签，首轮模板折叠为可展开详情', async () => {
    vi.mocked(listAgentMessages).mockResolvedValue([
      {
        role: 'user',
        timestamp: '2025-01-01T00:00:00.000Z',
        model: null,
        blocks: [{ kind: 'text', text: '<用户指令>\n不用，有没有提到努比亚\n</用户指令>' }],
      },
      {
        role: 'user',
        timestamp: '2025-01-01T00:00:01.000Z',
        model: null,
        blocks: [
          {
            kind: 'text',
            text: '以下是你需要处理的订阅信息……\n<用户指令>\n中间指令\n</用户指令>\n以上用户指令是你本次任务的唯一权威指令',
          },
        ],
      },
    ])
    const wrapper = mount(AgentWorkspace, {
      
    })
    await flushPromises()
    const text = wrapper.text()
    // 整条包裹：标签剥离，仅内容可见
    expect(text).toContain('不用，有没有提到努比亚')
    expect(text).not.toContain('<用户指令>\n不用')
    // 首轮模板（标签在中间）：主文本仅显示用户指令，脚手架折叠进可展开详情
    expect(text).toContain('中间指令')
    expect(text).not.toContain('<用户指令>')
    expect(text).toContain('查看发送给 Agent 的完整指令')
    // 折叠内容仍在 DOM（details 内），完整上下文仍可见
    expect(text).toContain('以下是你需要处理的订阅信息')
    expect(text).toContain('以上用户指令是你本次任务的唯一权威指令')
    wrapper.unmount()
  })

  it('流式期间历史快照与本地回显同屏可见，终态回落全量校准', async () => {
    vi.mocked(runAgentJob).mockClear()
    localStorage.setItem(
      'relwatch.agent.sessions.v1',
      JSON.stringify([{ key: 'test-session', title: 't', updatedAt: Date.now() }]),
    )
    const wrapper = mount(AgentWorkspace, {
      
    })
    await flushPromises()
    // 提交：冻结历史快照 + 本地回显用户消息
    const ta = wrapper.find('.agent-ws-textarea')
    await ta.setValue('测试指令')
    await ta.trigger('keydown', { key: 'Enter' })
    await flushPromises()
    expect(vi.mocked(runAgentJob)).toHaveBeenCalledTimes(1)
    // 流式事件
    const emitRpc = (event: string) => {
      const handler = rpcHandlers.get('agent-rpc-stream') as ((e: { payload: unknown }) => void) | undefined
      handler?.({ payload: { session_key: 'test-session', run_id: 1, event } })
    }
    emitRpc(
      JSON.stringify({ type: 'message_update', assistantMessageEvent: { type: 'text_delta', delta: '流式补充' } }),
    )
    await flushRpcFrame()
    // 历史（JSONL 全量）+ 本地回显 user + 流式内容同屏可见
    expect(wrapper.text()).toContain('帮我总结这个版本')
    expect(wrapper.text()).toContain('测试指令')
    expect(wrapper.text()).toContain('流式补充')
    // 终态：清流式，回落全量校准（JSONL 无流式内容）
    emitRpc(JSON.stringify({ type: 'agent_settled' }))
    await flushRpcFrame()
    expect(wrapper.text()).not.toContain('流式补充')
    expect(wrapper.text()).toContain('帮我总结这个版本')
    wrapper.unmount()
    localStorage.removeItem('relwatch.agent.sessions.v1')
  })

  it('同一合帧窗口内的多个 delta 顺序拼接，一次 flush 后完整呈现', async () => {
    localStorage.setItem(
      'relwatch.agent.sessions.v1',
      JSON.stringify([{ key: 'test-session', title: 't', updatedAt: Date.now() }]),
    )
    const wrapper = mount(AgentWorkspace, { global: { provide: {} } })
    await flushPromises()
    const emitRpc = (event: string) => {
      const handler = rpcHandlers.get('agent-rpc-stream') as ((e: { payload: unknown }) => void) | undefined
      handler?.({ payload: { session_key: 'test-session', run_id: 1, event } })
    }
    // 三个 delta 在同一 50ms 合帧窗口内先后到达：入队不逐条渲染，
    // flush 时按到达顺序拼接进同一 text block
    emitRpc(JSON.stringify({ type: 'message_update', assistantMessageEvent: { type: 'text_delta', delta: '第一' } }))
    emitRpc(JSON.stringify({ type: 'message_update', assistantMessageEvent: { type: 'text_delta', delta: '，第二' } }))
    emitRpc(JSON.stringify({ type: 'message_update', assistantMessageEvent: { type: 'text_delta', delta: '段。' } }))
    await flushRpcFrame()
    expect(wrapper.text()).toContain('第一，第二段。')
    wrapper.unmount()
    localStorage.removeItem('relwatch.agent.sessions.v1')
  })

  it('run 终态先于合帧窗口到达：残留流式事件被丢弃，不产生幽灵流式消息', async () => {
    localStorage.setItem(
      'relwatch.agent.sessions.v1',
      JSON.stringify([{ key: 'test-session', title: 't', updatedAt: Date.now() }]),
    )
    vi.mocked(listAgentMessages).mockResolvedValue([sampleMessages()[0]])
    // 会话内有活跃 run：onRunFinished 才会走终态收尾路径
    vi.mocked(listAgentRuns).mockResolvedValue([
      makeRun({ id: 22, status: 'running', error: null, started_at: '2025-01-01T00:00:00.000Z' }),
    ])
    const wrapper = mount(AgentWorkspace, { global: { provide: {} } })
    await flushPromises()
    // delta 入队（尚未 flush），run 终态事件先到达（终态兑底路径清空流式）
    const emitRpc = (event: string) => {
      const handler = rpcHandlers.get('agent-rpc-stream') as ((e: { payload: unknown }) => void) | undefined
      handler?.({ payload: { session_key: 'test-session', run_id: 22, event } })
    }
    emitRpc(JSON.stringify({ type: 'message_update', assistantMessageEvent: { type: 'text_delta', delta: '幽灵文本' } }))
    const runFinished = rpcHandlers.get('agent-run-finished') as ((e: { payload: unknown }) => void) | undefined
    runFinished?.({
      payload: { run_id: 22, session_key: 'test-session', status: 'success', message: null },
    })
    await flushPromises()
    await flushRpcFrame()
    // 终态以 loadChat 全量校准为准：队列残留的 delta 被一并丢弃，
    // 不在清空 liveMessages 后又重建出幽灵流式消息
    expect(wrapper.text()).not.toContain('幽灵文本')
    wrapper.unmount()
    localStorage.removeItem('relwatch.agent.sessions.v1')
  })

  it('切会话隔离流式分片：旧会话 delta 不串入新会话，切回旧会话后仍保留', async () => {
    const base = Date.now()
    localStorage.setItem(
      'relwatch.agent.sessions.v1',
      JSON.stringify([
        { key: 'session-a', title: 'a', updatedAt: base },
        { key: 'session-b', title: 'b', updatedAt: base - 1000 },
      ]),
    )
    const wrapper = mount(AgentWorkspace, { global: { provide: {} } })
    await flushPromises()
    const emitRpc = (event: string) => {
      const handler = rpcHandlers.get('agent-rpc-stream') as ((e: { payload: unknown }) => void) | undefined
      handler?.({ payload: { session_key: 'session-a', run_id: 1, event } })
    }
    emitRpc(JSON.stringify({ type: 'message_update', assistantMessageEvent: { type: 'text_delta', delta: '旧会话流式文本' } }))
    const itemB = wrapper.findAll('.agent-ws-session-item').find((i) => i.text().includes('b'))
    await itemB!.trigger('click')
    await flushPromises()
    await flushRpcFrame()
    expect(wrapper.text()).not.toContain('旧会话流式文本')

    const itemA = wrapper.findAll('.agent-ws-session-item').find((i) => i.text().includes('a'))
    await itemA!.trigger('click')
    await flushPromises()
    expect(wrapper.text()).toContain('旧会话流式文本')
    wrapper.unmount()
    localStorage.removeItem('relwatch.agent.sessions.v1')
  })

  it('排队中横幅：被其他会话占用时显示可点击的「前往停止」并支持跳转', async () => {
    localStorage.setItem(
      'relwatch.agent.sessions.v1',
      JSON.stringify([{ key: 'test-session', title: 't', updatedAt: Date.now() }]),
    )
    // 当前会话 latest run 为 pending；全局队列显示其他会话 running、位置 2
    vi.mocked(listAgentRuns).mockResolvedValue([
      makeRun({
        id: 11,
        status: 'pending',
        exit_code: null,
        error: null,
      }),
    ])
    vi.mocked(getAgentQueueStatus).mockResolvedValue({
      position: 2,
      other_running: true,
      running_sessions: ['ws-other'],
      max_concurrency: 1,
      running_count: 1,
    })
    const wrapper = mount(AgentWorkspace, { global: { provide: {} } })
    await flushPromises()
    const banner = wrapper.find('.agent-ws-banner')
    expect(banner.exists()).toBe(true)
    expect(banner.text()).toContain(t('agent.status_pending'))
    // 横幅显示占用者（一键「前往停止」），替代笼统的「其他会话正在执行」
    const occupied = t('agent.queue_occupied_by', t('agent.session_untitled'))
    expect(banner.text()).toContain(occupied)
    const queue = wrapper.find('.agent-ws-banner-queue')
    expect(queue.classes()).toContain('clickable')
    // 点击 → 切换到占用会话（在那里点「停止」让路）
    await queue.trigger('click')
    expect(wrapper.vm).toBeDefined()
    wrapper.unmount()
    localStorage.removeItem('relwatch.agent.sessions.v1')
  })

  it('失败 run 在对应 user 气泡下内联显示错误原因（可追溯）', async () => {
    localStorage.setItem(
      'relwatch.agent.sessions.v1',
      JSON.stringify([{ key: 'test-session', title: 't', updatedAt: Date.now() }]),
    )
    // 两轮对话：第一轮失败（超时），第二轮成功
    const failed: AgentChatMessage[] = [
      sampleMessages()[0],
      sampleMessages()[1],
      sampleMessages()[2],
      {
        role: 'user',
        timestamp: '2025-01-01T00:01:00.000Z',
        model: null,
        blocks: [{ kind: 'text', text: '再试一次' }],
      },
    ]
    vi.mocked(listAgentMessages).mockResolvedValue(failed)
    vi.mocked(listAgentRuns).mockResolvedValue([
      makeRun({
        id: 21,
        instruction: '再试一次',
        status: 'success',
        exit_code: 0,
        error: null,
        created_at: '2025-01-01T00:01:00.000Z',
      }),
      makeRun({ id: 20, status: 'failed' }),
    ])
    const wrapper = mount(AgentWorkspace, { global: { provide: {} } })
    await flushPromises()
    const notes = wrapper.findAll('.agent-ws-run-failed')
    expect(notes.length).toBe(1)
    expect(notes[0].text()).toContain(t('agent.status_timeout'))
    expect(notes[0].text()).toContain('300')
    // 成功轮次无内联备注
    expect(notes[0].text()).not.toContain('再试一次')
    wrapper.unmount()
    localStorage.removeItem('relwatch.agent.sessions.v1')
  })

  it('磁盘发现：索引里没有的会话自动补入并标记「已恢复」', async () => {
    vi.mocked(listAgentSessions).mockResolvedValue([
      {
        session_key: 'lost-session',
        title: '上周分析 B 站那个 up 主',
        session_path: 'C:/data/agent-sessions/ws-lost-session.jsonl',
        updated_at: '2026-08-20T11:43:02.000Z',
        last_status: 'success',
        run_count: 3,
        origin: 'manual',
        automation_rule_id: null,
      },
    ])
    const showToast = vi.spyOn(useUiStore(), 'showToast')
    const wrapper = mount(AgentWorkspace, {
      
    })
    await flushPromises()
    // 侧栏出现该会话，并带「已恢复」标记（索引曾丢失，由文件重建）
    const items = wrapper.findAll('.agent-ws-session-item')
    expect(items.some((i) => i.text().includes('上周分析 B 站那个 up 主'))).toBe(true)
    expect(wrapper.find('.agent-ws-session-badge').exists()).toBe(true)
    expect(showToast).toHaveBeenCalledWith(t('agent.sessions_recovered', '1'))
    // 补入的会话已写回索引：下次启动不再重复提示
    const persisted = JSON.parse(localStorage.getItem('relwatch.agent.sessions.v1') ?? '[]') as {
      key: string
      recovered?: boolean
    }[]
    expect(persisted.some((s) => s.key === 'lost-session' && s.recovered)).toBe(true)
    wrapper.unmount()
  })

  it('磁盘发现：标题缺失时用占位文案，不渲染空白项', async () => {
    vi.mocked(listAgentSessions).mockResolvedValue([
      {
        session_key: 'untitled-session',
        title: '',
        session_path: 'C:/data/agent-sessions/ws-untitled-session.jsonl',
        updated_at: '2026-08-20T11:43:02.000Z',
        last_status: '',
        run_count: 0,
        origin: 'manual',
        automation_rule_id: null,
      },
    ])
    const wrapper = mount(AgentWorkspace, { global: { provide: {} } })
    await flushPromises()
    expect(wrapper.text()).toContain(t('agent.session_untitled'))
    wrapper.unmount()
  })

  it('磁盘发现：已在索引中的会话不被覆盖（保留用户侧标题）', async () => {
    localStorage.setItem(
      'relwatch.agent.sessions.v1',
      JSON.stringify([{ key: 'kept-session', title: '我改过的标题', updatedAt: Date.now() }]),
    )
    vi.mocked(listAgentSessions).mockResolvedValue([
      {
        session_key: 'kept-session',
        title: '从文件重建的标题',
        session_path: 'C:/data/agent-sessions/ws-kept-session.jsonl',
        updated_at: '2026-08-20T11:43:02.000Z',
        last_status: 'success',
        run_count: 1,
        origin: 'manual',
        automation_rule_id: null,
      },
    ])
    const showToast = vi.spyOn(useUiStore(), 'showToast')
    const wrapper = mount(AgentWorkspace, {
      
    })
    await flushPromises()
    expect(wrapper.text()).toContain('我改过的标题')
    expect(wrapper.find('.agent-ws-session-badge').exists()).toBe(false)
    expect(showToast).not.toHaveBeenCalled()
    wrapper.unmount()
  })

  it('失败 run 提供「重试」：点击即用原输入（指令/引用/模型）重新提交', async () => {
    vi.mocked(runAgentJob).mockClear()
    vi.mocked(getReleaseCatalog).mockResolvedValue([
      {
        id: 7,
        source_id: 1,
        source_type: 'youtube',
        owner: 'o',
        repo: 'r',
        tag_name: 'v1',
        release_name: 'v1',
        html_url: 'https://example.com',
        published_at: '2026-08-15T04:16:52Z',
        prerelease: false,
        body: null,
        detected_at: '2026-08-15T04:17:00Z',
        notification_status: 'pending',
        snooze_until: null,
        ai_summary: null,
        ai_importance: null,
        body_translated: null,
        extra_metadata: null,
        source_description: null,
        flag: 0,
        version_bump: null,
      },
    ])
    localStorage.setItem(
      'relwatch.agent.sessions.v1',
      JSON.stringify([{ key: 'test-session', title: 't', updatedAt: Date.now() }]),
    )
    vi.mocked(listAgentMessages).mockResolvedValue([sampleMessages()[0]])
    vi.mocked(listAgentRuns).mockResolvedValue([
      makeRun({
        entities: '[{"kind":"release","id":7}]',
        model: '{"provider":"anthropic","model_id":"claude-test"}',
      }),
    ])

    const wrapper = mount(AgentWorkspace, {  })
    await flushPromises()
    const note = wrapper.find('.agent-ws-run-failed')
    expect(note.exists()).toBe(true)
    const buttons = note.findAll('.agent-ws-run-failed-actions button')
    expect(buttons.length).toBe(2)

    await buttons[0].trigger('click')
    await flushPromises()
    expect(vi.mocked(runAgentJob)).toHaveBeenCalledTimes(1)
    expect(vi.mocked(runAgentJob)).toHaveBeenCalledWith(
      expect.objectContaining({
        sessionKey: 'test-session',
        instruction: '帮我总结这个版本',
        entities: [{ kind: 'release', id: 7 }],
        model: { provider: 'anthropic', model_id: 'claude-test' },
      }),
    )
    wrapper.unmount()
  })

  it('失败 run 提供「编辑后重试」：还原到输入区但不提交', async () => {
    vi.mocked(runAgentJob).mockClear()
    localStorage.setItem(
      'relwatch.agent.sessions.v1',
      JSON.stringify([{ key: 'test-session', title: 't', updatedAt: Date.now() }]),
    )
    vi.mocked(listAgentMessages).mockResolvedValue([sampleMessages()[0]])
    vi.mocked(listAgentRuns).mockResolvedValue([makeRun()])

    const wrapper = mount(AgentWorkspace, {  })
    await flushPromises()
    const buttons = wrapper.findAll('.agent-ws-run-failed-actions button')
    await buttons[1].trigger('click')
    await flushPromises()
    // 只回填，不提交——用户改完自己发
    expect(vi.mocked(runAgentJob)).not.toHaveBeenCalled()
    expect((wrapper.find('.agent-ws-textarea').element as HTMLTextAreaElement).value).toBe(
      '帮我总结这个版本',
    )
    wrapper.unmount()
  })

  it('重试时剔除已被删除的引用实体，不因实体缺失整体失败', async () => {
    vi.mocked(runAgentJob).mockClear()
    // 目录为空：run 引用的 release #7 已不存在
    vi.mocked(getReleaseCatalog).mockResolvedValue([])
    localStorage.setItem(
      'relwatch.agent.sessions.v1',
      JSON.stringify([{ key: 'test-session', title: 't', updatedAt: Date.now() }]),
    )
    vi.mocked(listAgentMessages).mockResolvedValue([sampleMessages()[0]])
    vi.mocked(listAgentRuns).mockResolvedValue([
      makeRun({ entities: '[{"kind":"release","id":7}]' }),
    ])
    const showToast = vi.spyOn(useUiStore(), 'showToast')
    const wrapper = mount(AgentWorkspace, {
      
    })
    await flushPromises()
    await wrapper.findAll('.agent-ws-run-failed-actions button')[0].trigger('click')
    await flushPromises()
    expect(showToast).toHaveBeenCalledWith(t('agent.retry_entities_dropped', '1'))
    // 指令仍提交，实体为空（后端对任一实体缺失会整体拒绝）
    expect(vi.mocked(runAgentJob)).toHaveBeenCalledWith(
      expect.objectContaining({ instruction: '帮我总结这个版本', entities: [] }),
    )
    wrapper.unmount()
  })

  it('重试：目录加载失败时不把引用当「已删除」剔除（静默丢引用比可见的拒绝更糟）', async () => {
    vi.mocked(runAgentJob).mockClear()
    // 版本目录拉取失败（DB 忙）：「查不到」源于目录不可用，不代表实体已删除
    vi.mocked(getReleaseCatalog).mockRejectedValue(new Error('db busy'))
    localStorage.setItem(
      'relwatch.agent.sessions.v1',
      JSON.stringify([{ key: 'test-session', title: 't', updatedAt: Date.now() }]),
    )
    vi.mocked(listAgentMessages).mockResolvedValue([sampleMessages()[0]])
    vi.mocked(listAgentRuns).mockResolvedValue([
      makeRun({ entities: '[{"kind":"release","id":7}]' }),
    ])
    const showToast = vi.spyOn(useUiStore(), 'showToast')
    const wrapper = mount(AgentWorkspace, {
      
    })
    await flushPromises()
    await wrapper.findAll('.agent-ws-run-failed-actions button')[0].trigger('click')
    await flushPromises()
    expect(showToast).not.toHaveBeenCalledWith(t('agent.retry_entities_dropped', '1'))
    expect(vi.mocked(runAgentJob)).toHaveBeenCalledWith(
      expect.objectContaining({ entities: [{ kind: 'release', id: 7 }] }),
    )
    wrapper.unmount()
  })

  it('被取消的 run 也可重试，且用中性样式（不是报错）', async () => {
    localStorage.setItem(
      'relwatch.agent.sessions.v1',
      JSON.stringify([{ key: 'test-session', title: 't', updatedAt: Date.now() }]),
    )
    vi.mocked(listAgentMessages).mockResolvedValue([sampleMessages()[0]])
    vi.mocked(listAgentRuns).mockResolvedValue([makeRun({ status: 'cancelled', error: null })])

    const wrapper = mount(AgentWorkspace, {  })
    await flushPromises()
    const note = wrapper.find('.agent-ws-run-failed')
    expect(note.exists()).toBe(true)
    expect(note.classes()).toContain('run-cancelled')
    expect(note.text()).toContain(t('agent.status_cancelled'))
    expect(note.findAll('.agent-ws-run-failed-actions button').length).toBe(2)
    wrapper.unmount()
  })

  it('有任务进行中时重试被拒绝，不产生第二个 run', async () => {
    vi.mocked(runAgentJob).mockClear()
    localStorage.setItem(
      'relwatch.agent.sessions.v1',
      JSON.stringify([{ key: 'test-session', title: 't', updatedAt: Date.now() }]),
    )
    // 两条 user 消息：第一条已失败，第二条仍在跑（canStop 为真）
    vi.mocked(listAgentMessages).mockResolvedValue([
      sampleMessages()[0],
      { role: 'user', timestamp: '2025-01-01T00:05:00.000Z', model: null, blocks: [{ kind: 'text', text: '继续' }] },
    ])
    vi.mocked(listAgentRuns).mockResolvedValue([
      makeRun({ id: 22, status: 'running', instruction: '继续', error: null, created_at: '2025-01-01T00:05:00.000Z' }),
      makeRun({ id: 20, created_at: '2025-01-01T00:00:00.000Z' }),
    ])
    const showToast = vi.spyOn(useUiStore(), 'showToast')
    const wrapper = mount(AgentWorkspace, {
      
    })
    await flushPromises()
    await wrapper.findAll('.agent-ws-run-failed-actions button')[0].trigger('click')
    await flushPromises()
    expect(showToast).toHaveBeenCalledWith(t('agent.retry_blocked'))
    expect(vi.mocked(runAgentJob)).not.toHaveBeenCalled()
    wrapper.unmount()
  })
})

// ========== P2：打磨与功能完整性 ==========
describe('AgentWorkspace P2 打磨', () => {
  beforeEach(() => {
    // 模块级 mock 跨用例累积调用记录：清空后再断言「本次提交」
    vi.mocked(runAgentJob).mockClear()
    vi.mocked(exportAgentSession).mockClear()
    vi.mocked(restartAgentRpc).mockClear()
    vi.mocked(deleteAgentSession).mockClear()
    vi.mocked(confirmDialog).mockClear()
    vi.mocked(confirmDialog).mockResolvedValue(true)
    vi.mocked(openDialog).mockReset()
    // 关键：listAgentRuns 的 mockResolvedValue 会跨用例残留。上一个用例若留下
    // running/pending run，canStop 为真 → Enter 被「请先停止」拦下，提交永不发生。
    vi.mocked(listAgentRuns).mockResolvedValue([])
    vi.mocked(getAgentQueueStatus).mockResolvedValue({ position: null, other_running: false, running_sessions: [], max_concurrency: 1, running_count: 0 })
    vi.mocked(getAgentRpcStatus).mockResolvedValue({ running: false, pid: null, process_count: 0, restart_pending: false })
    vi.mocked(getAgentSessionUsage).mockResolvedValue({
      message_count: 0,
      total_chars: 0,
      file_bytes: 0,
      input_tokens: 0,
      output_tokens: 0,
      cache_read_tokens: 0,
      total_tokens: 0,
      cost_micros: 0,
      has_usage: false,
      context_tokens: null,
      context_window: null,
      context_estimated: false,
      auto_compaction: true,
    })
  })

  /** 会话索引预置多项（供搜索/重命名/导出用例使用）。 */
  function seedSessions() {
    const base = Date.now()
    localStorage.setItem(
      'relwatch.agent.sessions.v1',
      JSON.stringify([
        { key: 's1', title: '分析 B 站 up 主的更新规律', updatedAt: base },
        { key: 's2', title: '总结 vue 3.5 的破坏性变更', updatedAt: base - 1000 },
        { key: 's3', title: '排查构建日志里的报错', updatedAt: base - 2000 },
      ]),
    )
  }

  it('会话搜索：按标题过滤侧栏，无匹配时给空态文案', async () => {
    seedSessions()
    const wrapper = mount(AgentWorkspace, { global: { provide: {} } })
    await flushPromises()
    expect(wrapper.findAll('.agent-ws-session-item').length).toBe(3)

    const input = wrapper.find('.agent-ws-session-search-input')
    await input.setValue('vue')
    expect(wrapper.findAll('.agent-ws-session-item').length).toBe(1)
    expect(wrapper.text()).toContain('总结 vue 3.5 的破坏性变更')

    // 无匹配：显示空态而非空白列表
    await input.setValue('不存在的会话')
    expect(wrapper.findAll('.agent-ws-session-item').length).toBe(0)
    expect(wrapper.text()).toContain(t('agent.session_no_match'))

    // 清空即恢复全量
    await input.setValue('')
    expect(wrapper.findAll('.agent-ws-session-item').length).toBe(3)
    wrapper.unmount()
  })

  it('会话重命名：点击 ⋯ 或右键会话弹出上下文菜单并改标题写入索引', async () => {
    seedSessions()
    const wrapper = mount(AgentWorkspace, { global: { provide: {} } })
    await flushPromises()

    const items = wrapper.findAll('.agent-ws-session-item')
    await items[1].find('.agent-ws-session-more').trigger('click')
    expect(mockPopupContextMenu).toHaveBeenCalled()
    await triggerMenuItem(lastContextMenuItems(), 'session-rename')
    await nextTick()
    const editor = wrapper.find('.agent-ws-rename-input')
    expect(editor.exists()).toBe(true)
    expect((editor.element as HTMLInputElement).value).toBe('总结 vue 3.5 的破坏性变更')

    await editor.setValue('vue 3.5 迁移清单')
    await editor.trigger('keydown.enter')
    await flushPromises()

    const stored = JSON.parse(localStorage.getItem('relwatch.agent.sessions.v1') ?? '[]') as Array<{ key: string; title: string }>
    expect(stored.find((s) => s.key === 's2')?.title).toBe('vue 3.5 迁移清单')
    expect(wrapper.text()).toContain('vue 3.5 迁移清单')

    // 整行右键同样弹出统一会话菜单
    mockPopupContextMenu.mockClear()
    await wrapper.findAll('.agent-ws-session-item')[0].trigger('contextmenu')
    expect(mockPopupContextMenu).toHaveBeenCalledTimes(1)
    expect(findMenuItem(lastContextMenuItems(), 'session-rename')).toBeTruthy()
    wrapper.unmount()
  })

  it('重命名输入框：输入法组合中的回车不提交（中文选词回车）', async () => {
    seedSessions()
    const wrapper = mount(AgentWorkspace, { global: { provide: {} } })
    await flushPromises()
    await wrapper.findAll('.agent-ws-session-item')[1].find('.agent-ws-session-more').trigger('click')
    await triggerMenuItem(lastContextMenuItems(), 'session-rename')
    await nextTick()
    const editor = wrapper.find('.agent-ws-rename-input')
    await editor.setValue('vue 3.5 迁移清单')

    editor.element.dispatchEvent(
      new KeyboardEvent('keydown', { key: 'Enter', isComposing: true, bubbles: true, cancelable: true }),
    )
    await flushPromises()

    // 仍在编辑态，且索引里的标题没被组合前的旧文本覆盖
    expect(wrapper.find('.agent-ws-rename-input').exists()).toBe(true)
    const stored = JSON.parse(localStorage.getItem('relwatch.agent.sessions.v1') ?? '[]') as Array<{ key: string; title: string }>
    expect(stored.find((s) => s.key === 's1')?.title).toBe('分析 B 站 up 主的更新规律')
    wrapper.unmount()
  })

  it('重命名 Esc：输入法组合中的 Esc 不退出重命名（取消候选框）', async () => {
    seedSessions()
    const wrapper = mount(AgentWorkspace, { global: { provide: {} } })
    await flushPromises()
    await wrapper.findAll('.agent-ws-session-item')[1].find('.agent-ws-session-more').trigger('click')
    await triggerMenuItem(lastContextMenuItems(), 'session-rename')
    await nextTick()
    const editor = wrapper.find('.agent-ws-rename-input')
    expect(editor.exists()).toBe(true)

    editor.element.dispatchEvent(
      new KeyboardEvent('keydown', { key: 'Escape', isComposing: true, bubbles: true, cancelable: true }),
    )
    await flushPromises()
    expect(wrapper.find('.agent-ws-rename-input').exists()).toBe(true)

    // 组合结束后的 Esc 仍然正常取消
    editor.element.dispatchEvent(new KeyboardEvent('keydown', { key: 'Escape', bubbles: true, cancelable: true }))
    await flushPromises()
    expect(wrapper.find('.agent-ws-rename-input').exists()).toBe(false)
    wrapper.unmount()
  })

  it('重命名 Esc 取消：标题不变', async () => {
    seedSessions()
    const wrapper = mount(AgentWorkspace, { global: { provide: {} } })
    await flushPromises()
    await wrapper.findAll('.agent-ws-session-item')[0].find('.agent-ws-session-more').trigger('click')
    await triggerMenuItem(lastContextMenuItems(), 'session-rename')
    await nextTick()
    const editor = wrapper.find('.agent-ws-rename-input')
    await editor.setValue('改坏了')
    await editor.trigger('keydown.esc')
    await flushPromises()

    const stored = JSON.parse(localStorage.getItem('relwatch.agent.sessions.v1') ?? '[]') as Array<{ key: string; title: string }>
    expect(stored.find((s) => s.key === 's1')?.title).toBe('分析 B 站 up 主的更新规律')
    expect(wrapper.find('.agent-ws-rename-input').exists()).toBe(false)
    wrapper.unmount()
  })

  it('会话导出：子菜单 md / json 两个入口各调一次后端导出', async () => {
    seedSessions()
    const wrapper = mount(AgentWorkspace, { global: { provide: {} } })
    await flushPromises()

    await wrapper.findAll('.agent-ws-session-item')[2].find('.agent-ws-session-more').trigger('click')
    const menuItems = lastContextMenuItems()
    expect(findMenuItem(menuItems, 'session-export-md')?.text).toBe(t('agent.session_export_md'))
    expect(findMenuItem(menuItems, 'session-export-json')?.text).toBe(t('agent.session_export_json'))
    await triggerMenuItem(menuItems, 'session-export-md')
    await flushPromises()
    expect(vi.mocked(exportAgentSession)).toHaveBeenCalledWith('s3', '排查构建日志里的报错', 'md')

    await wrapper.findAll('.agent-ws-session-item')[2].find('.agent-ws-session-more').trigger('click')
    await triggerMenuItem(lastContextMenuItems(), 'session-export-json')
    await flushPromises()
    expect(vi.mocked(exportAgentSession)).toHaveBeenLastCalledWith('s3', '排查构建日志里的报错', 'json')
    wrapper.unmount()
  })

  it('会话菜单的删除项：确认后调后端删除并移出侧栏', async () => {
    seedSessions()
    const wrapper = mount(AgentWorkspace, { global: { provide: {} } })
    await flushPromises()
    await wrapper.findAll('.agent-ws-session-item')[1].find('.agent-ws-session-more').trigger('click')
    const menuItems = lastContextMenuItems()
    expect(findMenuItem(menuItems, 'session-delete')?.text).toBe(t('agent.delete_session'))
    expect(vi.mocked(confirmDialog)).not.toHaveBeenCalled()
    await triggerMenuItem(menuItems, 'session-delete')
    await flushPromises()
    expect(vi.mocked(confirmDialog)).toHaveBeenCalled()
    expect(vi.mocked(deleteAgentSession)).toHaveBeenCalledWith('s2')
    expect(wrapper.text()).not.toContain('总结 vue 3.5 的破坏性变更')
    wrapper.unmount()
  })

  it('导出取消（err.agent.export_cancelled）不弹报错 toast', async () => {
    seedSessions()
    vi.mocked(exportAgentSession).mockRejectedValueOnce(
      new InvokeI18nError('err.agent.export_cancelled', [], t('err.agent.export_cancelled')),
    )
    const showToast = vi.spyOn(useUiStore(), 'showToast')
    const wrapper = mount(AgentWorkspace, {})
    await flushPromises()
    await wrapper.findAll('.agent-ws-session-item')[0].find('.agent-ws-session-more').trigger('click')
    await triggerMenuItem(lastContextMenuItems(), 'session-export-md')
    await flushPromises()
    expect(showToast).not.toHaveBeenCalled()
    wrapper.unmount()
  })

  it('seed.text：划词发送到 Agent 时以 Markdown 引用块预填并追加不覆盖现有草稿', async () => {
    const wrapper = mount(AgentWorkspace, {
      props: { seed: { text: 'Breaking Change\nRemoved old API' } },
    })
    await flushPromises()
    const textarea = wrapper.get('textarea')
    expect((textarea.element as HTMLTextAreaElement).value).toBe('> Breaking Change\n> Removed old API\n\n')

    await wrapper.setProps({ seed: { text: 'Second snippet' } })
    await flushPromises()
    expect((textarea.element as HTMLTextAreaElement).value).toBe(
      '> Breaking Change\n> Removed old API\n\n> Second snippet\n\n',
    )
    wrapper.unmount()
  })

  it('词元与成本：pi 上报用量时展示真实输入/输出与成本', async () => {
    vi.mocked(getAgentSessionUsage).mockResolvedValue({
      message_count: 6,
      total_chars: 4000,
      file_bytes: 12345,
      input_tokens: 1200,
      output_tokens: 340,
      cache_read_tokens: 2560,
      total_tokens: 4100,
      cost_micros: 41244, // 0.041244 美元
      has_usage: true,
      context_tokens: 115_915,
      context_window: 1_000_000,
      context_estimated: false,
      auto_compaction: true,
    })
    const wrapper = mount(AgentWorkspace, { global: { provide: {} } })
    await flushPromises()
    const bar = wrapper.find('.agent-ws-usage')
    expect(bar.exists()).toBe(true)
    expect(bar.text()).toContain(t('agent.context_usage_actual', '6', '1200', '340'))
    expect(bar.text()).toContain('0.0412')
    // 水位段与 pi footer 同口径：百分比 / 模型窗口 (auto)
    expect(bar.text()).toContain(t('agent.context_waterline', '11.6', '1.0M') + ` ${t('agent.context_auto_label')}`)
    // 真实用量不显示估算标记
    expect(wrapper.find('.agent-ws-usage-est').exists()).toBe(false)
    wrapper.unmount()
  })

  it('上下文水位：压缩后未知显示 `? / 窗口`，窗口查不到则不显示百分比', async () => {
    vi.mocked(getAgentSessionUsage).mockResolvedValue({
      message_count: 6,
      total_chars: 4000,
      file_bytes: 12345,
      input_tokens: 1200,
      output_tokens: 340,
      cache_read_tokens: 0,
      total_tokens: 1540,
      cost_micros: 0,
      has_usage: true,
      context_tokens: null,
      context_window: 1_000_000,
      context_estimated: false,
      auto_compaction: false,
    })
    const wrapper = mount(AgentWorkspace, { global: { provide: {} } })
    await flushPromises()
    let bar = wrapper.find('.agent-ws-usage')
    expect(bar.text()).toContain(t('agent.context_unknown', '1.0M'))
    // 自动压缩关闭：不带 (auto) 标记
    expect(bar.text()).not.toContain(t('agent.context_auto_label'))
    wrapper.unmount()

    // 窗口查不到（模型不在 pi 模型目录里）→ 不显示百分比，宁可不显示也不猜分母
    vi.mocked(getAgentSessionUsage).mockResolvedValue({
      message_count: 6,
      total_chars: 4000,
      file_bytes: 12345,
      input_tokens: 1200,
      output_tokens: 340,
      cache_read_tokens: 0,
      total_tokens: 1540,
      cost_micros: 0,
      has_usage: true,
      context_tokens: 50_000,
      context_window: null,
      context_estimated: false,
      auto_compaction: true,
    })
    const second = mount(AgentWorkspace, { global: { provide: {} } })
    await flushPromises()
    bar = second.find('.agent-ws-usage')
    expect(bar.text()).not.toContain('%')
    expect(bar.text()).toContain(t('agent.context_usage_actual', '6', '1200', '340'))
    second.unmount()
  })

  it('成本为零：pi 未配置模型价格时只展示词元，不显示 $0 成本', async () => {
    vi.mocked(getAgentSessionUsage).mockResolvedValue({
      message_count: 4,
      total_chars: 3000,
      file_bytes: 8000,
      input_tokens: 900,
      output_tokens: 120,
      cache_read_tokens: 0,
      total_tokens: 1020,
      cost_micros: 0, // models.json 自定义模型无价格 → pi 上报 cost 全 0
      has_usage: true,
      context_tokens: 12_000,
      context_window: 200_000,
      context_estimated: false,
      auto_compaction: true,
    })
    const wrapper = mount(AgentWorkspace, { global: { provide: {} } })
    await flushPromises()
    const bar = wrapper.find('.agent-ws-usage')
    expect(bar.text()).toContain(t('agent.context_usage_actual', '4', '900', '120'))
    expect(bar.text()).not.toContain('$')
    wrapper.unmount()
  })

  it('词元估算：pi 未上报用量时回落字符数估算并标 ≈', async () => {
    vi.mocked(getAgentSessionUsage).mockResolvedValue({
      message_count: 3,
      total_chars: 4000,
      file_bytes: 9000,
      input_tokens: 0,
      output_tokens: 0,
      cache_read_tokens: 0,
      total_tokens: 0,
      cost_micros: 0,
      has_usage: false,
      context_tokens: 2000,
      context_window: 1_000_000,
      context_estimated: true,
      auto_compaction: true,
    })
    const wrapper = mount(AgentWorkspace, { global: { provide: {} } })
    await flushPromises()
    expect(wrapper.find('.agent-ws-usage').text()).toContain(t('agent.context_usage', '3', '2000'))
    expect(wrapper.find('.agent-ws-usage-est').exists()).toBe(true)
    wrapper.unmount()
  })

  it('pi 进程指示灯：点灯弹菜单展示状态与 pid，菜单内重启', async () => {
    vi.mocked(getAgentRpcStatus).mockResolvedValue({ running: true, pid: 4321, process_count: 1, restart_pending: false })
    vi.mocked(restartAgentRpc).mockResolvedValue(true)
    const showToast = vi.spyOn(useUiStore(), 'showToast')
    const wrapper = mount(AgentWorkspace, {  })
    await flushPromises()

    const dot = wrapper.find('.agent-ws-rpc-dot')
    expect(dot.classes()).toContain('running')
    // 点灯开菜单（不再是点灯即重启）
    await dot.trigger('click')
    await flushPromises()
    const menu = findTeleported('.agent-ws-menu-rpc')
    expect(menu.exists()).toBe(true)
    expect(menu.text()).toContain(t('agent.rpc_running'))
    expect(menu.text()).toContain('4321')
    expect(vi.mocked(restartAgentRpc)).not.toHaveBeenCalled()

    // 菜单内点「重启」才触发
    await menu.find('.agent-ws-menu-item').trigger('click')
    await flushPromises()
    expect(vi.mocked(restartAgentRpc)).toHaveBeenCalled()
    expect(showToast).toHaveBeenCalledWith(t('agent.rpc_restart_done'))
    // 重启后菜单收起，让 toast 成为唯一反馈
    expect(findTeleported('.agent-ws-menu-rpc').exists()).toBe(false)
    wrapper.unmount()
  })

  it('未运行时菜单只显状态详情，无重启项（无物可重启，杜绝假重启）', async () => {
    vi.mocked(getAgentRpcStatus).mockResolvedValue({ running: false, pid: null, process_count: 0, restart_pending: false })
    const showToast = vi.spyOn(useUiStore(), 'showToast')
    const wrapper = mount(AgentWorkspace, {  })
    await flushPromises()

    await wrapper.find('.agent-ws-rpc-dot').trigger('click')
    await flushPromises()
    const menu = findTeleported('.agent-ws-menu-rpc')
    expect(menu.exists()).toBe(true)
    expect(menu.text()).toContain(t('agent.rpc_stopped'))
    expect(menu.text()).toContain(t('agent.rpc_not_started_hint'))
    // 未运行：不提供重启入口（点击此前会 no-op 后谎报「已重启」）
    expect(menu.find('.agent-ws-menu-item').exists()).toBe(false)
    expect(vi.mocked(restartAgentRpc)).not.toHaveBeenCalled()
    wrapper.unmount()
  })

  it('点空白处收起 pi 状态菜单', async () => {
    vi.mocked(getAgentRpcStatus).mockResolvedValue({ running: true, pid: 7, process_count: 1, restart_pending: false })
    // attachTo：outside-click 监听挂在 document（捕获阶段），游离容器的事件传播不经过它
    const wrapper = mount(AgentWorkspace, { attachTo: document.body, global: { provide: {} } })
    await flushPromises()
    await wrapper.find('.agent-ws-rpc-dot').trigger('click')
    expect(findTeleported('.agent-ws-menu-rpc').exists()).toBe(true)
    // 点菜单外的区域（如标题区）应收起
    wrapper.find('.agent-ws-title').element.dispatchEvent(new MouseEvent('pointerdown', { bubbles: true }))
    await nextTick()
    expect(findTeleported('.agent-ws-menu-rpc').exists()).toBe(false)
    wrapper.unmount()
  })

  it('有任务在跑时重启被拒：提示「请先停止」而非谎报成功', async () => {
    vi.mocked(getAgentRpcStatus).mockResolvedValue({ running: true, pid: 1, process_count: 1, restart_pending: false })
    vi.mocked(restartAgentRpc).mockResolvedValue(false)
    const showToast = vi.spyOn(useUiStore(), 'showToast')
    const wrapper = mount(AgentWorkspace, {  })
    await flushPromises()
    await wrapper.find('.agent-ws-rpc-dot').trigger('click')
    await flushPromises()
    await findTeleported('.agent-ws-menu-rpc .agent-ws-menu-item').trigger('click')
    await flushPromises()
    expect(showToast).toHaveBeenCalledWith(t('agent.rpc_restart_blocked'))
    wrapper.unmount()
  })

  it('配置推迟生效提示：restart_pending 为真时显示横幅', async () => {
    vi.mocked(getAgentRpcStatus).mockResolvedValue({ running: true, pid: 7, process_count: 1, restart_pending: true })
    const wrapper = mount(AgentWorkspace, { global: { provide: {} } })
    await flushPromises()
    expect(wrapper.find('.agent-ws-pending-restart').exists()).toBe(true)
    expect(wrapper.text()).toContain(t('agent.config_pending_restart'))
    wrapper.unmount()
  })

  it('单次模型覆盖：只作用于下一次提交，不写入会话索引', async () => {
    localStorage.setItem(
      'relwatch.agent.sessions.v1',
      JSON.stringify([{ key: 'test-session', title: 't', updatedAt: Date.now() }]),
    )
    const wrapper = mount(AgentWorkspace, { global: { provide: {} } })
    await flushPromises()

    // 打开模型菜单 → 勾「仅本次」→ 选一个模型
    await wrapper.find('.agent-ws-model-btn').trigger('click')
    await wrapper.find('.agent-ws-menu-once').trigger('click')
    await flushPromises()
    expect(wrapper.find('.agent-ws-menu-once').classes()).toContain('selected')

    const modelItems = wrapper.findAll('.agent-ws-menu-model .agent-ws-menu-item')
    await modelItems[2].trigger('click') // 第一个真实模型（index 0/1 是开关与「默认」）
    await flushPromises()

    // 按钮显示已切到该模型
    expect(wrapper.find('.agent-ws-model-label').text()).toBe('DeepSeek V4 Flash')

    await wrapper.find('textarea').setValue('这条用便宜模型')
    await wrapper.find('textarea').trigger('keydown', { key: 'Enter' })
    await flushPromises()

    // 提交时带上本次选择
    expect(vi.mocked(runAgentJob)).toHaveBeenCalled()
    expect(vi.mocked(runAgentJob).mock.calls[0][0].model).toEqual({
      provider: 'deepseek',
      model_id: 'deepseek-v4-flash',
    })
    // 关键：不落会话索引（会话长期模型仍是「默认」）
    const stored = JSON.parse(localStorage.getItem('relwatch.agent.sessions.v1') ?? '[]') as Array<{ key: string; model?: unknown }>
    expect(stored.find((s) => s.key === 'test-session')?.model ?? null).toBeNull()

    // 再提交一次：一次性覆盖已被消费，model 回落为 null（跟随 pi 默认）
    await wrapper.find('textarea').setValue('第二条消息')
    await wrapper.find('textarea').trigger('keydown', { key: 'Enter' })
    await flushPromises()
    expect(vi.mocked(runAgentJob).mock.calls[1][0].model).toBeNull()
    wrapper.unmount()
  })

  it('会话级模型选择仍然持久化（与单次覆盖互不干扰）', async () => {
    localStorage.setItem(
      'relwatch.agent.sessions.v1',
      JSON.stringify([{ key: 'test-session', title: 't', updatedAt: Date.now() }]),
    )
    const wrapper = mount(AgentWorkspace, { global: { provide: {} } })
    await flushPromises()
    await wrapper.find('.agent-ws-model-btn').trigger('click')
    // 不开「仅本次」：默认即会话级
    const modelItems = wrapper.findAll('.agent-ws-menu-model .agent-ws-menu-item')
    await modelItems[2].trigger('click')
    await flushPromises()
    const stored = JSON.parse(localStorage.getItem('relwatch.agent.sessions.v1') ?? '[]') as Array<{ key: string; model?: { model_id: string } }>
    expect(stored.find((s) => s.key === 'test-session')?.model?.model_id).toBe('deepseek-v4-flash')
    wrapper.unmount()
  })

  it('重启后会话持久化的模型恢复为当前选择（不再静默回落到默认）', async () => {
    localStorage.setItem(
      'relwatch.agent.sessions.v1',
      JSON.stringify([
        {
          key: 'test-session',
          title: 't',
          updatedAt: Date.now(),
          model: { provider: 'deepseek', model_id: 'deepseek-v4-flash' },
        },
      ]),
    )
    const wrapper = mount(AgentWorkspace, { global: { provide: {} } })
    await flushPromises()

    expect(wrapper.find('.agent-ws-model-label').text()).toBe('DeepSeek V4 Flash')
    wrapper.unmount()
  })

  it('模型菜单打开期间属于覆盖层：Esc 只关菜单，不落到最小化到托盘', async () => {
    const wrapper = mount(AgentWorkspace, { global: { provide: {} } })
    await flushPromises()
    expect(hasActiveOverlay()).toBe(false)

    await wrapper.find('.agent-ws-model-btn').trigger('click')
    await nextTick()
    expect(hasActiveOverlay()).toBe(true)

    document.body.dispatchEvent(new KeyboardEvent('keydown', { key: 'Escape', bubbles: true, cancelable: true }))
    await nextTick()
    expect(wrapper.find('.agent-ws-menu-model').exists()).toBe(false)
    expect(hasActiveOverlay()).toBe(false)
    wrapper.unmount()
  })

  it('本地文件附件：chip 只显示文件名，提交时带上路径', async () => {
    localStorage.setItem(
      'relwatch.agent.sessions.v1',
      JSON.stringify([{ key: 'test-session', title: 't', updatedAt: Date.now() }]),
    )
    vi.mocked(openDialog).mockResolvedValue(['C:/logs/app.log', 'C:/img/shot.png'])
    const wrapper = mount(AgentWorkspace, { global: { provide: {} } })
    await flushPromises()

    await wrapper.find('.agent-ws-attach-btn').trigger('click')
    await flushPromises()
    const chips = wrapper.findAll('.agent-ws-chip-file')
    expect(chips.length).toBe(2)
    // chip 显示文件名，完整路径在 title 里
    expect(chips[0].text()).toContain('app.log')
    expect(chips[0].attributes('title')).toBe('C:/logs/app.log')

    await wrapper.find('textarea').setValue('看看这个日志')
    await wrapper.find('textarea').trigger('keydown', { key: 'Enter' })
    await flushPromises()
    expect(vi.mocked(runAgentJob).mock.calls[0][0].files).toEqual(['C:/logs/app.log', 'C:/img/shot.png'])
    // 提交后附件清空（不跟着下一轮）
    expect(wrapper.findAll('.agent-ws-chip-file').length).toBe(0)
    wrapper.unmount()
  })

  it('仅附件提交：不写指令也能提交，与后端空校验口径一致', async () => {
    localStorage.setItem(
      'relwatch.agent.sessions.v1',
      JSON.stringify([{ key: 'test-session', title: 't', updatedAt: Date.now() }]),
    )
    vi.mocked(openDialog).mockResolvedValue(['C:/logs/app.log'])
    const wrapper = mount(AgentWorkspace, { global: { provide: {} } })
    await flushPromises()

    await wrapper.find('.agent-ws-attach-btn').trigger('click')
    await flushPromises()
    // 不写指令直接回车：「看看这个日志」的意图已由附件承载，不应被空校验拦下
    await wrapper.find('textarea').trigger('keydown', { key: 'Enter' })
    await flushPromises()
    expect(vi.mocked(runAgentJob)).toHaveBeenCalledTimes(1)
    const input = vi.mocked(runAgentJob).mock.calls[0][0]
    expect(input.instruction).toBe('')
    expect(input.files).toEqual(['C:/logs/app.log'])
    wrapper.unmount()
  })

  it('附件 toast 显示翻译文案而非裸键（agent.file_attached 两语言都有定义）', async () => {
    localStorage.setItem(
      'relwatch.agent.sessions.v1',
      JSON.stringify([{ key: 'test-session', title: 't', updatedAt: Date.now() }]),
    )
    vi.mocked(openDialog).mockResolvedValue(['C:/a.log'])
    const showToast = vi.spyOn(useUiStore(), 'showToast')
    const wrapper = mount(AgentWorkspace, {  })
    await flushPromises()

    await wrapper.find('.agent-ws-attach-btn').trigger('click')
    await flushPromises()
    // t() 对缺失键返回键本身：若 i18n 漏了 agent.file_attached，这里会收到裸键
    expect(showToast).toHaveBeenCalledWith(t('agent.file_attached', '1'))
    expect(showToast).not.toHaveBeenCalledWith('agent.file_attached')
    wrapper.unmount()
  })

  it('附件可移除，取消文件对话框不改变已有附件', async () => {
    localStorage.setItem(
      'relwatch.agent.sessions.v1',
      JSON.stringify([{ key: 'test-session', title: 't', updatedAt: Date.now() }]),
    )
    vi.mocked(openDialog).mockResolvedValue(['C:/a.log', 'C:/b.log'])
    const wrapper = mount(AgentWorkspace, { global: { provide: {} } })
    await flushPromises()
    await wrapper.find('.agent-ws-attach-btn').trigger('click')
    await flushPromises()
    await wrapper.findAll('.agent-ws-chip-file .agent-ws-chip-remove')[0].trigger('click')
    expect(wrapper.findAll('.agent-ws-chip-file').length).toBe(1)

    vi.mocked(openDialog).mockResolvedValue(null) // 用户取消
    await wrapper.find('.agent-ws-attach-btn').trigger('click')
    await flushPromises()
    expect(wrapper.findAll('.agent-ws-chip-file').length).toBe(1)
    wrapper.unmount()
  })

  it('重试失败 run 时一并还原本地文件附件', async () => {
    localStorage.setItem(
      'relwatch.agent.sessions.v1',
      JSON.stringify([{ key: 'test-session', title: 't', updatedAt: Date.now() }]),
    )
    vi.mocked(listAgentMessages).mockResolvedValue([sampleMessages()[0]])
    vi.mocked(listAgentRuns).mockResolvedValue([
      makeRun({ id: 30, status: 'failed', error: 'err.agent.model_error', files: JSON.stringify(['C:/logs/app.log']) }),
    ])
    const wrapper = mount(AgentWorkspace, { global: { provide: {} } })
    await flushPromises()
    // 用「编辑后重试」还原到输入区（不直接提交，便于断言附件）
    await wrapper.findAll('.agent-ws-run-failed-actions button')[1].trigger('click')
    await flushPromises()
    const chips = wrapper.findAll('.agent-ws-chip-file')
    expect(chips.length).toBe(1)
    expect(chips[0].attributes('title')).toBe('C:/logs/app.log')
    wrapper.unmount()
  })

  it('结果未知（unknown）终态：可重试且带「可能已执行完成」提示，与失败区分', async () => {
    localStorage.setItem(
      'relwatch.agent.sessions.v1',
      JSON.stringify([{ key: 'test-session', title: 't', updatedAt: Date.now() }]),
    )
    vi.mocked(listAgentMessages).mockResolvedValue([sampleMessages()[0]])
    vi.mocked(listAgentRuns).mockResolvedValue([
      makeRun({ id: 40, status: 'unknown', error: 'err.agent.end_lost' }),
    ])
    const wrapper = mount(AgentWorkspace, { global: { provide: {} } })
    await flushPromises()
    const note = wrapper.find('.agent-ws-run-failed')
    expect(note.exists()).toBe(true)
    // 独立分类：既不是 failed 也不是 cancelled 的红色/灰色，而是未知专用样式
    expect(note.classes()).toContain('run-unknown')
    expect(note.classes()).not.toContain('run-cancelled')
    expect(note.text()).toContain(t('agent.status_unknown'))
    expect(note.text()).toContain(t('agent.unknown_advice'))
    // 文案不再谎称「已按失败处理」
    expect(note.text()).not.toContain('已按失败处理')
    // 仍可重试（终点不明即值得一试，但要用户先确认）
    expect(wrapper.findAll('.agent-ws-run-failed-actions button').length).toBe(2)
    wrapper.unmount()
  })

  it('启动清理文案：已启动的 run 说「状态未知」，未启动的说「未开始执行」', async () => {
    localStorage.setItem(
      'relwatch.agent.sessions.v1',
      JSON.stringify([{ key: 'test-session', title: 't', updatedAt: Date.now() }]),
    )
    vi.mocked(listAgentMessages).mockResolvedValue([sampleMessages()[0]])
    vi.mocked(listAgentRuns).mockResolvedValue([
      makeRun({ id: 41, status: 'unknown', error: 'err.agent.startup_cleanup_running' }),
    ])
    const wrapper = mount(AgentWorkspace, { global: { provide: {} } })
    await flushPromises()
    const text = wrapper.find('.agent-ws-run-failed').text()
    expect(text).toContain('状态未知')
    expect(text).not.toContain('未完成的提交已取消')
    wrapper.unmount()
  })
})

describe('AgentWorkspace 页内查找（Ctrl+F 边界）', () => {
  /** 构造含可搜索词的消息：用户一处 alpha、助手一处 alpha（大小写一致，计数确定）。 */
  function alphaMessages(): AgentChatMessage[] {
    return [
      {
        role: 'user',
        timestamp: '2025-01-01T00:00:00.000Z',
        model: null,
        blocks: [{ kind: 'text', text: '定位 alpha 泄漏' }],
      },
      {
        role: 'assistant',
        timestamp: '2025-01-01T00:00:01.000Z',
        model: 'claude-test',
        blocks: [{ kind: 'text', text: '另一处 alpha 在这里' }],
      },
    ]
  }

  

  /** attachTo：归属判定靠 document 捕获期监听，挂载在文档树上才能收到面板内事件。 */
  function mountWs(attached = true) {
    return mount(AgentWorkspace, {
      ...(attached ? { attachTo: document.body } : {}),
      
    })
  }

  function pointerDownOn(target: EventTarget) {
    target.dispatchEvent(new Event('pointerdown', { bubbles: true }))
  }

  function findCount(wrapper: ReturnType<typeof mountWs>): string {
    return wrapper.find('.agent-ws-find-count').text().trim()
  }

  async function openFindWith(wrapper: ReturnType<typeof mountWs>, q: string) {
    expect(dispatchFind()).toBe(true)
    await nextTick()
    const input = wrapper.find('.agent-ws-find-input')
    await input.setValue(q)
    await nextTick()
    await nextTick()
    return input
  }

  beforeEach(() => {
    useUiStore().activeTab = 'releases'
  })

  it('面板内交互后 dispatchFind 打开查找栏，只搜聊天消息，支持计数/Enter/Esc', async () => {
    vi.mocked(listAgentMessages).mockResolvedValue(alphaMessages())
    const wrapper = mountWs()
    await flushPromises()

    expect(wrapper.find('.agent-ws-find').exists()).toBe(false)
    const input = await openFindWith(wrapper, 'alpha')
    expect(findCount(wrapper)).toBe('1 / 2')

    input.element.dispatchEvent(new KeyboardEvent('keydown', { key: 'Enter', bubbles: true, cancelable: true }))
    await nextTick()
    expect(findCount(wrapper)).toBe('2 / 2')

    input.element.dispatchEvent(new KeyboardEvent('keydown', { key: 'Escape', bubbles: true, cancelable: true }))
    await nextTick()
    expect(wrapper.find('.agent-ws-find').exists()).toBe(false)
    expect(wrapper.emitted('close')).toBeUndefined()

    wrapper.unmount()
  })

  it('面板打开自动聚焦输入区即接管（真实挂载路径）', async () => {
    const wrapper = mountWs()
    await flushPromises()

    // 无任何点击/滚轮：挂载里的 focusComposer() 已把焦点交给输入区，本就算「在用面板」
    expect(dispatchFind()).toBe(true)

    wrapper.unmount()
  })

  it('未收到任何面板内信号时不接管（保守缺省）；交互在主界面时让路', async () => {
    // 不挂到文档树上 = 挂载后的自动聚焦无法冒泡到 document，只剩「尚无信号」的初始态
    const wrapper = mountWs(false)
    await flushPromises()
    expect(dispatchFind()).toBe(false)

    pointerDownOn(document.body)
    expect(dispatchFind()).toBe(false)
    await nextTick()
    expect(wrapper.find('.agent-ws-find').exists()).toBe(false)

    wrapper.unmount()
  })

  it('点回面板内后重新接管 Ctrl+F（边界随最后一次交互移动）', async () => {
    const wrapper = mountWs()
    await flushPromises()

    pointerDownOn(document.body)
    expect(dispatchFind()).toBe(false)

    pointerDownOn(wrapper.find('.agent-ws-textarea').element)
    expect(dispatchFind()).toBe(true)
    await nextTick()
    expect(wrapper.find('.agent-ws-find').exists()).toBe(true)

    wrapper.unmount()
  })

  it('在面板里滚动消息也算在用面板（滚轮不产生 pointerdown）', async () => {
    const wrapper = mountWs()
    await flushPromises()

    pointerDownOn(document.body)
    expect(dispatchFind()).toBe(false)

    wrapper.find('.agent-ws-messages').element.dispatchEvent(new Event('wheel', { bubbles: true }))
    expect(dispatchFind()).toBe(true)

    wrapper.unmount()
  })

  it('拖入实体经过面板即接管（拖拽既无 pointerdown 也无 focusin）', async () => {
    const wrapper = mountWs()
    await flushPromises()

    pointerDownOn(document.body)
    expect(dispatchFind()).toBe(false)

    await wrapper.find('.agent-ws-main').trigger('dragover', {
      dataTransfer: dragDataTransfer({ kind: 'source', id: 3 }),
    })
    expect(dispatchFind()).toBe(true)

    wrapper.unmount()
  })

  it('拖拽面板宽度分隔条视为面板侧（分隔条是面板的兄弟节点）', async () => {
    const divider = document.createElement('div')
    divider.className = 'agent-divider'
    document.body.appendChild(divider)
    const wrapper = mountWs()
    try {
      await flushPromises()
      pointerDownOn(document.body)
      expect(dispatchFind()).toBe(false)

      pointerDownOn(divider)
      expect(dispatchFind()).toBe(true)
    } finally {
      wrapper.unmount()
      divider.remove()
    }
  })

  it('Teleport 到 body 的面板菜单视为面板侧', async () => {
    const menu = document.createElement('div')
    menu.className = 'agent-ws-menu agent-ws-menu-rpc'
    menu.innerHTML = '<button class="agent-ws-menu-item">重启</button>'
    document.body.appendChild(menu)
    const wrapper = mountWs()
    try {
      await flushPromises()
      pointerDownOn(document.body)
      expect(dispatchFind()).toBe(false)

      pointerDownOn(menu.querySelector('button')!)
      expect(dispatchFind()).toBe(true)
    } finally {
      wrapper.unmount()
      menu.remove()
    }
  })

  it('键盘切页签（无鼠标事件）也把 Ctrl+F 交还主界面', async () => {
    const wrapper = mountWs()
    await flushPromises()
    pointerDownOn(wrapper.find('.agent-ws-textarea').element)

    // 不先开查找栏：打开会顺带把焦点交给查找框（focusin），会掩盖归属变化本身
    useUiStore().activeTab = 'logs'
    await nextTick()
    expect(dispatchFind()).toBe(false)

    wrapper.unmount()
  })

  it('头部按钮直接打开查找栏（显式入口不依赖 Ctrl+F 归属）', async () => {
    const wrapper = mountWs()
    await flushPromises()

    pointerDownOn(document.body)
    await wrapper.find('.agent-ws-find-toggle').trigger('click')
    await nextTick()
    expect(wrapper.find('.agent-ws-find').exists()).toBe(true)

    wrapper.unmount()
  })

  it('命中落在闭合折叠块里：先展开再定位，不让计数空转', async () => {
    vi.mocked(listAgentMessages).mockResolvedValue([
      {
        role: 'toolResult',
        timestamp: '2025-01-01T00:00:00.000Z',
        model: null,
        blocks: [{ kind: 'toolResult', id: 'c1', tool_name: 'bash', text: 'zebra 输出', is_error: false }],
      },
    ])
    const wrapper = mountWs()
    await flushPromises()

    const details = () => wrapper.find('.agent-ws-tool-card details')
    expect(details().element.hasAttribute('open')).toBe(false)

    await openFindWith(wrapper, 'zebra')
    expect(findCount(wrapper)).toBe('1 / 1')
    expect(details().element.hasAttribute('open')).toBe(true)

    wrapper.unmount()
  })

  it('输入区草稿文本不参与命中（查找范围只是聊天消息）', async () => {
    vi.mocked(listAgentMessages).mockResolvedValue(alphaMessages())
    const wrapper = mountWs()
    await flushPromises()
    await wrapper.find('.agent-ws-textarea').setValue('draftword 还没发出去')

    await openFindWith(wrapper, 'draftword')
    expect(findCount(wrapper)).toBe('0 / 0')

    wrapper.unmount()
  })

  it('会话切换后重算命中（等长内容替换也不留过期计数）', async () => {
    localStorage.setItem(
      'relwatch.agent.sessions.v1',
      JSON.stringify([
        { key: 's1', title: 'A', updatedAt: Date.now() },
        { key: 's2', title: 'B', updatedAt: Date.now() - 1000 },
      ]),
    )
    // 两条文本等长（11 字符），只有内容不同：仅比较长度的签名会漏掉这次替换
    vi.mocked(listAgentMessages).mockImplementation(async (key: string) =>
      key === 's2'
        ? [{
            role: 'assistant',
            timestamp: '2025-01-01T00:00:00.000Z',
            model: 'claude-test',
            blocks: [{ kind: 'text', text: 'alpha! beta' }],
          } as AgentChatMessage]
        : [{
            role: 'assistant',
            timestamp: '2025-01-01T00:00:00.000Z',
            model: 'claude-test',
            blocks: [{ kind: 'text', text: 'alpha alpha' }],
          } as AgentChatMessage],
    )
    const wrapper = mountWs()
    await flushPromises()

    await openFindWith(wrapper, 'alpha')
    expect(findCount(wrapper)).toBe('1 / 2')

    await wrapper.findAll('.agent-ws-session-item')[1].trigger('click')
    await flushPromises()
    await nextTick()
    expect(findCount(wrapper)).toBe('1 / 1')

    wrapper.unmount()
    localStorage.removeItem('relwatch.agent.sessions.v1')
  })

  it('面板打开时，先注册的接管器（如版本详情弹窗）仍能拿到 Ctrl+F', async () => {
    const earlier = vi.fn(() => true)
    const unregister = registerFindHandler(earlier)
    const wrapper = mountWs()
    try {
      await flushPromises()

      pointerDownOn(document.body)
      expect(dispatchFind()).toBe(true)
      expect(earlier).toHaveBeenCalledTimes(1)
      await nextTick()
      expect(wrapper.find('.agent-ws-find').exists()).toBe(false)
    } finally {
      unregister()
      wrapper.unmount()
    }
  })

  it('查找栏打开期间是覆盖层：Esc 关闭查找栏（焦点不在输入框时也不会掉到托盘）', async () => {
    const wrapper = mountWs()
    await flushPromises()
    await openFindWith(wrapper, 'alpha')

    // useEscapeToTray 靠这个注册表判断「有覆盖层，别最小化到托盘」
    expect(hasActiveOverlay()).toBe(true)

    // 焦点移出输入框（点到消息文本 → activeElement 变 body）后按 Esc
    pointerDownOn(document.body)
    document.body.dispatchEvent(new KeyboardEvent('keydown', { key: 'Escape', bubbles: true, cancelable: true }))
    await nextTick()
    expect(wrapper.find('.agent-ws-find').exists()).toBe(false)
    expect(hasActiveOverlay()).toBe(false)

    wrapper.unmount()
  })

  it('F3 / Shift+F3 在焦点不在查找框时也能跳转', async () => {
    vi.mocked(listAgentMessages).mockResolvedValue(alphaMessages())
    const wrapper = mountWs()
    await flushPromises()
    await openFindWith(wrapper, 'alpha')
    expect(findCount(wrapper)).toBe('1 / 2')

    document.body.dispatchEvent(new KeyboardEvent('keydown', { key: 'F3', bubbles: true, cancelable: true }))
    await nextTick()
    expect(findCount(wrapper)).toBe('2 / 2')

    document.body.dispatchEvent(new KeyboardEvent('keydown', { key: 'F3', shiftKey: true, bubbles: true, cancelable: true }))
    await nextTick()
    expect(findCount(wrapper)).toBe('1 / 2')

    wrapper.unmount()
  })

  it('流式合帧期间不重置当前命中（不把进度拽回第 1 条）', async () => {
    localStorage.setItem(
      'relwatch.agent.sessions.v1',
      JSON.stringify([{ key: 'test-session', title: 't', updatedAt: Date.now() }]),
    )
    const wrapper = mountWs()
    await flushPromises()
    const emitRpc = (event: string) => {
      const handler = rpcHandlers.get('agent-rpc-stream') as ((e: { payload: unknown }) => void) | undefined
      handler?.({ payload: { session_key: 'test-session', run_id: 1, event } })
    }
    emitRpc(JSON.stringify({ type: 'message_update', assistantMessageEvent: { type: 'text_delta', delta: 'alpha one, ' } }))
    await flushRpcFrame()

    await openFindWith(wrapper, 'alpha')
    expect(findCount(wrapper)).toBe('1 / 1')

    // 流式仍在持续：进度保持在第 1 条（只有 1 条命中，关键是别把索引重置）
    emitRpc(JSON.stringify({ type: 'message_update', assistantMessageEvent: { type: 'text_delta', delta: 'alpha two, ' } }))
    await flushRpcFrame()
    expect(findCount(wrapper)).toBe('1 / 2')

    wrapper.find('.agent-ws-find-input').element.dispatchEvent(
      new KeyboardEvent('keydown', { key: 'Enter', bubbles: true, cancelable: true }),
    )
    await nextTick()
    expect(findCount(wrapper)).toBe('2 / 2')

    // 再一帧流式内容：命中数不变，但索引必须留在第 2 条而不是被重置
    emitRpc(JSON.stringify({ type: 'message_update', assistantMessageEvent: { type: 'text_delta', delta: 'tail ' } }))
    await flushRpcFrame()
    expect(findCount(wrapper)).toBe('2 / 2')

    wrapper.unmount()
    localStorage.removeItem('relwatch.agent.sessions.v1')
  })

  it('卸载后注销接管器，dispatchFind 不再消费（交回版本页搜索）', async () => {
    const wrapper = mountWs()
    await flushPromises()
    pointerDownOn(wrapper.find('.agent-ws-textarea').element)
    expect(dispatchFind()).toBe(true)

    wrapper.unmount()
    expect(dispatchFind()).toBe(false)
  })
})

describe('AgentWorkspace 工具卡片摘要、完整参数与消息复制', () => {
  it('toolCall 折叠行展示语义化摘要，展开展示完整缩进参数（不截断 >120 字符）', async () => {
    const longCmd = 'echo ' + 'x'.repeat(200)
    const fullArgs = JSON.stringify({ command: longCmd, cwd: '/workspace/relwatch' })
    vi.mocked(listAgentMessages).mockResolvedValue([
      {
        role: 'assistant',
        timestamp: '2025-01-01T00:00:01.000Z',
        model: 'claude-test',
        blocks: [
          { kind: 'toolCall', id: 'c1', name: 'bash', args: fullArgs },
          { kind: 'toolCall', id: 'c2', name: 'ping', args: '{}' },
        ],
      },
    ])
    const wrapper = mount(AgentWorkspace, { attachTo: document.body })
    await flushPromises()

    const cards = wrapper.findAll('.agent-ws-tool-card')
    expect(cards.length).toBe(2)

    // 第一张卡片有参数：折叠行含精简摘要，展开体展示完整缩进 JSON（含 200 个 x）
    expect(cards[0].find('.agent-ws-tool-summary').text()).toContain('echo xxxx')
    const preText = cards[0].find('.agent-ws-fold-body').text()
    expect(preText).toContain(longCmd)
    expect(preText).toContain('"/workspace/relwatch"')
    expect(preText).toContain('\n  "command":')

    // 点击参数复制按钮：写入格式化后的完整参数
    await cards[0].find('.agent-ws-fold-copy').trigger('click')
    await flushPromises()
    expect(copyTextToClipboard).toHaveBeenCalledWith(JSON.stringify({ command: longCmd, cwd: '/workspace/relwatch' }, null, 2))
    expect(cards[0].find('.agent-ws-fold-copy').classes()).toContain('copied')

    // 第二张卡片为空对象 `{}`：不渲染无意义的空折叠区
    expect(cards[1].find('details').exists()).toBe(false)

    wrapper.unmount()
  })

  it('超大参数展示截断提示，但点击复制仍复制完整未截断参数', async () => {
    const hugeArgs = JSON.stringify({ content: 'z'.repeat(60_000) })
    vi.mocked(listAgentMessages).mockResolvedValue([
      {
        role: 'assistant',
        timestamp: '2025-01-01T00:00:01.000Z',
        model: 'claude-test',
        blocks: [{ kind: 'toolCall', id: 'c1', name: 'write', args: hugeArgs }],
      },
    ])
    const wrapper = mount(AgentWorkspace, { attachTo: document.body })
    await flushPromises()

    expect(wrapper.find('.agent-ws-fold-truncated').exists()).toBe(true)
    expect(wrapper.find('.agent-ws-fold-body').text().length).toBe(50_000)

    await wrapper.find('.agent-ws-fold-copy').trigger('click')
    await flushPromises()
    expect(copyTextToClipboard).toHaveBeenCalledWith(hugeArgs)

    wrapper.unmount()
  })

  it('用户消息复制剥离脚手架后的真实指令；助手消息仅复制 Markdown 原文；工具结果可复制输出', async () => {
    vi.mocked(listAgentMessages).mockResolvedValue([
      {
        role: 'user',
        timestamp: '2025-01-01T00:00:00.000Z',
        model: null,
        blocks: [{ kind: 'text', text: '<skill name="s">规则全文</skill>\n模板脚手架\n<用户指令>\n只复制这句\n</用户指令>' }],
      },
      {
        role: 'assistant',
        timestamp: '2025-01-01T00:00:01.000Z',
        model: 'claude-test',
        blocks: [
          { kind: 'thinking', text: '不应该被复制的思考' },
          { kind: 'text', text: '**结论**：建议升级' },
          { kind: 'toolCall', id: 'c1', name: 'read', args: '{"path":"README.md"}' },
        ],
      },
      {
        role: 'toolResult',
        timestamp: '2025-01-01T00:00:02.000Z',
        model: null,
        blocks: [{ kind: 'toolResult', id: 'c1', tool_name: 'read', text: '第一行输出\n第二行输出', is_error: false }],
      },
    ])
    const wrapper = mount(AgentWorkspace, { attachTo: document.body })
    await flushPromises()

    // 用户消息复制
    await wrapper.find('.role-user .agent-ws-copy-btn').trigger('click')
    await flushPromises()
    expect(copyTextToClipboard).toHaveBeenLastCalledWith('只复制这句')

    // 助手消息复制（排除 thinking 和 toolCall）
    await wrapper.find('.role-assistant .agent-ws-msg-actions .agent-ws-copy-btn').trigger('click')
    await flushPromises()
    expect(copyTextToClipboard).toHaveBeenLastCalledWith('**结论**：建议升级')

    // 工具结果折叠行摘要 + 输出复制
    expect(wrapper.find('.role-toolResult .agent-ws-tool-summary').text()).toBe('第一行输出')
    await wrapper.find('.role-toolResult .agent-ws-fold-copy').trigger('click')
    await flushPromises()
    expect(copyTextToClipboard).toHaveBeenLastCalledWith('第一行输出\n第二行输出')

    wrapper.unmount()
  })

  it('流式输出中的助手消息不显示复制按钮；复制失败时弹 Toast 提示', async () => {
    localStorage.setItem(
      'relwatch.agent.sessions.v1',
      JSON.stringify([{ key: 'test-session', title: 't', updatedAt: Date.now() }]),
    )
    vi.mocked(listAgentMessages).mockResolvedValue([
      {
        role: 'user',
        timestamp: '2025-01-01T00:00:00.000Z',
        model: null,
        blocks: [{ kind: 'text', text: '测试失败' }],
      },
    ])
    const wrapper = mount(AgentWorkspace, { attachTo: document.body })
    await flushPromises()

    // 复制失败时通过 Toast 提示错误
    vi.mocked(copyTextToClipboard).mockRejectedValueOnce(new Error('clipboard locked'))
    const ui = useUiStore()
    await wrapper.find('.role-user .agent-ws-copy-btn').trigger('click')
    await flushPromises()
    expect(ui.toastMessage).toContain('clipboard locked')

    // 流式输出中的 assistant 气泡下方不出现复制按钮
    const handler = rpcHandlers.get('agent-rpc-stream') as ((e: { payload: unknown }) => void) | undefined
    handler?.({
      payload: {
        session_key: 'test-session',
        run_id: 1,
        event: JSON.stringify({ type: 'message_update', assistantMessageEvent: { type: 'text_delta', delta: '流式回复中' } }),
      },
    })
    await flushRpcFrame()
    expect(wrapper.find('.role-assistant').exists()).toBe(true)
    expect(wrapper.find('.role-assistant .agent-ws-msg-actions').exists()).toBe(false)

    wrapper.unmount()
    localStorage.removeItem('relwatch.agent.sessions.v1')
  })

  it('复制反馈 1.6s 后自动复位，且卸载时清理挂起定时器', async () => {
    vi.useFakeTimers()
    try {
      vi.mocked(listAgentMessages).mockResolvedValue([
        {
          role: 'user',
          timestamp: '2025-01-01T00:00:00.000Z',
          model: null,
          blocks: [{ kind: 'text', text: '测试定时复位' }],
        },
      ])
      const wrapper = mount(AgentWorkspace, { attachTo: document.body })
      await flushPromises()

      const btn = () => wrapper.find('.role-user .agent-ws-copy-btn')
      await btn().trigger('click')
      await flushPromises()
      expect(btn().classes()).toContain('copied')

      vi.advanceTimersByTime(1600)
      await nextTick()
      expect(btn().classes()).not.toContain('copied')

      // 再次点击后立即卸载：本组件新增的挂起定时器应被清空，不遗留定时回调
      const timersBefore = vi.getTimerCount()
      await btn().trigger('click')
      await flushPromises()
      expect(btn().classes()).toContain('copied')
      expect(vi.getTimerCount()).toBe(timersBefore + 1)
      wrapper.unmount()
      expect(vi.getTimerCount()).toBe(timersBefore)
    } finally {
      vi.useRealTimers()
    }
  })

  it('切换会话后立即清空已复制状态，不串到新会话同下标消息', async () => {
    localStorage.setItem(
      'relwatch.agent.sessions.v1',
      JSON.stringify([
        { key: 's1', title: '会话一', updatedAt: Date.now() },
        { key: 's2', title: '会话二', updatedAt: Date.now() - 1000 },
      ]),
    )
    vi.mocked(listAgentMessages).mockImplementation(async (key: string) => [
      {
        role: 'user',
        timestamp: '2025-01-01T00:00:00.000Z',
        model: null,
        blocks: [{ kind: 'text', text: key === 's1' ? '会话一消息' : '会话二消息' }],
      },
    ])
    const wrapper = mount(AgentWorkspace, { attachTo: document.body })
    await flushPromises()

    await wrapper.find('.role-user .agent-ws-copy-btn').trigger('click')
    await flushPromises()
    expect(wrapper.find('.role-user .agent-ws-copy-btn').classes()).toContain('copied')

    // 打开会话列表并切到 s2
    await wrapper.find('.agent-ws-sessions-btn').trigger('click')
    await nextTick()
    const items = wrapper.findAll('.agent-ws-session-item')
    await items[1].trigger('click')
    await flushPromises()

    expect(wrapper.find('.role-user .agent-ws-msg-text').text()).toBe('会话二消息')
    expect(wrapper.find('.role-user .agent-ws-copy-btn').classes()).not.toContain('copied')

    wrapper.unmount()
    localStorage.removeItem('relwatch.agent.sessions.v1')
  })
})
