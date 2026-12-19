import { nextTick, type Ref } from 'vue'
import {
  cancelAgentRun,
  runAgentJob,
  type AgentModelRef,
  type AgentRunSummary,
} from '../../api/agent'
import type { Source } from '../../api/sources'
import type { ReleaseInfo } from '../../api/releases'
import type { AgentEntityRefSeed } from '../../types/agent'
import { t } from '../../i18n'
import { track } from '../../composables/useUsageTracking'
import { prepareSubmissionRefs } from '../../composables/usePromptMentions'
import { extractErrorMessage } from '../../services/feedback'
import { runEntities, runFiles, runModel } from './agentChatUtils'
import { claimStreamRun } from './agentRpcStream'
import type { SessionChatState } from './agentSessionCache'

export function parseInlineRefs(
  text: string,
  skillPath: string | null,
  allowedSkills: string[] = [],
): { entities: AgentEntityRefSeed[]; skillPath: string | null; skills: string[]; cleaned: string } {
  const catalog = allowedSkills.length > 0 ? allowedSkills : skillPath ? [skillPath] : []
  return prepareSubmissionRefs(text, catalog, skillPath)
}

export function createAgentRunActions(deps: {
  activeKey: Ref<string>
  stateOf: (key: string) => SessionChatState
  showToast: (msg: string) => void
  instruction: Ref<string>
  entities: Ref<AgentEntityRefSeed[]>
  skillPath: Ref<string | null>
  skills: Ref<string[]>
  files: Ref<string[]>
  focusAtEnd: () => void
  effectiveModel: Ref<AgentModelRef | null>
  selectedModel: Ref<AgentModelRef | null>
  oneShotModel: Ref<AgentModelRef | null>
  modelOnce: Ref<boolean>
  sessionTitle: Ref<string>
  persistSessionMeta: (key: string, title: string, model: AgentModelRef | null) => void
  showSkillMenu: Ref<boolean>
  showEntityMenu: Ref<boolean>
  sources: Ref<Source[]>
  releases: Ref<ReleaseInfo[]>
  catalogReady: Ref<{ source: boolean; release: boolean }>
  activeRunId: Ref<number | null>
  canStop: Ref<boolean>
  submitting: Ref<boolean>
  loadChat: () => Promise<void>
  startPolling: () => void
  discardPendingRpcEvents: (sessionKey?: string) => void
}) {
  function existingEntities(ents: AgentEntityRefSeed[]): AgentEntityRefSeed[] {
    return ents.filter((e) =>
      e.kind === 'source'
        ? !deps.catalogReady.value.source || deps.sources.value.some((s) => s.id === e.id)
        : !deps.catalogReady.value.release || deps.releases.value.some((r) => r.id === e.id),
    )
  }

  function applyRunToComposer(run: AgentRunSummary): void {
    deps.instruction.value = run.instruction
    const ents = runEntities(run)
    const alive = existingEntities(ents)
    if (alive.length !== ents.length) {
      deps.showToast(t('agent.retry_entities_dropped', String(ents.length - alive.length)))
    }
    deps.entities.value = alive
    deps.skillPath.value = run.skill_path || null
    if (deps.effectiveModel.value === null) deps.selectedModel.value = runModel(run)
    deps.files.value = runFiles(run)
  }

  async function handleSubmit(opts?: { trackKey?: 'agent.submit' | 'agent.retry' }): Promise<void> {
    if (deps.showSkillMenu.value || deps.showEntityMenu.value) return
    const key = deps.activeKey.value
    const st = deps.stateOf(key)
    const { entities: inline, skillPath: resolvedSkillPath, cleaned } = parseInlineRefs(
      deps.instruction.value,
      deps.skillPath.value,
      deps.skills.value,
    )
    const all = [...deps.entities.value, ...inline]
    const merged: AgentEntityRefSeed[] = []
    for (const e of all) {
      if (!merged.some((x) => x.kind === e.kind && x.id === e.id)) merged.push(e)
    }
    if (cleaned.trim() === '' && merged.length === 0 && deps.files.value.length === 0) {
      deps.showToast(t('agent.empty_job'))
      return
    }
    st.submitting = true
    // 模型必须在 await 前快照：提交在途切走会话时，selectedModel 已指向新会话
    const modelToPersist = deps.selectedModel.value
    // 旧 run 已入队未 flush 的 delta 携带的是旧 run_id，此刻 activeStreamRunId 还是旧值，
    // 一旦放行就会被拼进新气泡；旧 run 的流式内容对本次提交无用，先丢掉
    deps.discardPendingRpcEvents(key)
    try {
      st.historySnapshot = [...st.messages]
      st.liveMessages = [
        {
          role: 'user',
          blocks: [{ kind: 'text', text: cleaned.trim() }],
          timestamp: new Date().toISOString(),
          model: null,
        },
      ]
      const runId = await runAgentJob({
        sessionKey: key,
        entities: merged,
        skillPath: resolvedSkillPath,
        instruction: cleaned.trim(),
        model: deps.effectiveModel.value,
        files: deps.files.value.length > 0 ? [...deps.files.value] : null,
      })
      st.submittedRunId = runId
      claimStreamRun(st, runId)
      track(opts?.trackKey ?? 'agent.submit')
      const title = cleaned.trim() ? [...cleaned.trim()].slice(0, 40).join('') : deps.sessionTitle.value
      if (deps.activeKey.value === key) {
        deps.instruction.value = ''
        deps.oneShotModel.value = null
        deps.modelOnce.value = false
        deps.files.value = []
        deps.entities.value = []
        deps.skillPath.value = null
        deps.persistSessionMeta(key, title, modelToPersist)
        await deps.loadChat()
        // 快速失败的 run 不会再收到终态事件，此时启动轮询只会空转 120s
        if (st.runs.some((r) => r.status === 'running' || r.status === 'pending')) deps.startPolling()
      } else {
        deps.persistSessionMeta(key, title, modelToPersist)
      }
    } catch (e) {
      deps.showToast(extractErrorMessage(e))
      deps.discardPendingRpcEvents(key)
      st.liveMessages = []
      st.historySnapshot = []
    } finally {
      st.submitting = false
    }
  }

  async function handleCancel(): Promise<void> {
    const st = deps.stateOf(deps.activeKey.value)
    if (deps.activeRunId.value === null || st.cancelling) return
    st.cancelling = true
    track('agent.cancel')
    try {
      await cancelAgentRun(deps.activeRunId.value)
      deps.showToast(t('agent.cancelling'))
      deps.startPolling()
    } catch (e) {
      deps.showToast(extractErrorMessage(e))
      st.cancelling = false
    }
  }

  async function handleRetry(run: AgentRunSummary): Promise<void> {
    if (deps.canStop.value || deps.submitting.value) {
      deps.showToast(t('agent.retry_blocked'))
      return
    }
    applyRunToComposer(run)
    await handleSubmit({ trackKey: 'agent.retry' })
  }

  function handleRetryEdit(run: AgentRunSummary): void {
    if (deps.canStop.value || deps.submitting.value) {
      deps.showToast(t('agent.retry_blocked'))
      return
    }
    applyRunToComposer(run)
    track('agent.retry_edit')
    nextTick(() => deps.focusAtEnd())
  }

  return {
    handleSubmit,
    handleCancel,
    handleRetry,
    handleRetryEdit,
  }
}
