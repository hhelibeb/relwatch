import { computed, ref } from 'vue'
import { defineStore, getActivePinia } from 'pinia'
import { useQueryCache } from '@pinia/colada'
import {
  createAutomationRule,
  defaultAutomationSettings,
  deleteAutomationRule,
  getAutomationSettings,
  listAutomationRules,
  listAutomationRuns,
  saveAutomationSettings,
  setAutomationPaused,
  setAutomationRuleEnabled,
  testRunAutomationRule,
  updateAutomationRule,
  type AutomationRule,
  type AutomationRuleInput,
  type AutomationRun,
  type AutomationRunFilter,
  type AutomationSettings,
  type AutomationTestRunResult,
} from '../api/automation'
import { extractErrorMessage } from '../services/feedback'
import { useUiStore } from './ui'
import { queryKeys } from './colada'

const REFRESH_DEBOUNCE_MS = 120

export const useAutomationStore = defineStore('automation', () => {
  const ui = useUiStore()
  const queryCache = useQueryCache(getActivePinia())

  const settings = ref<AutomationSettings>(defaultAutomationSettings())
  const settingsLoaded = ref(false)
  const rules = ref<AutomationRule[]>([])
  const rulesLoading = ref(false)
  const rulesError = ref<string | null>(null)

  const runs = ref<AutomationRun[]>([])
  const runsTotal = ref(0)
  const runsLoading = ref(false)
  const runsFilter = ref<AutomationRunFilter>({
    rule_id: null,
    status: null,
    limit: 50,
    offset: 0,
  })

  const enabled = computed(() => settings.value.enabled)
  const paused = computed(() => settings.value.paused)
  const hasRunning = computed(() =>
    runs.value.some((r) => r.status === 'dispatched')
    || rules.value.some((r) => r.last_run?.status === 'dispatched'),
  )

  async function loadSettings(): Promise<void> {
    try {
      const res = await getAutomationSettings()
      if (res && typeof res.enabled === 'boolean') {
        settings.value = res
        settingsLoaded.value = true
      }
      if (!settings.value.enabled && ui.activeTab === 'automation') {
        ui.activeTab = 'sources'
      }
    } catch (e) {
      ui.showToast(extractErrorMessage(e))
    }
  }

  async function updateSettings(next: AutomationSettings): Promise<AutomationSettings> {
    const saved = await saveAutomationSettings(next)
    settings.value = saved
    settingsLoaded.value = true
    if (!saved.enabled && ui.activeTab === 'automation') {
      ui.activeTab = 'sources'
    }
    return saved
  }

  async function togglePaused(nextPaused: boolean): Promise<void> {
    await setAutomationPaused(nextPaused)
    settings.value = { ...settings.value, paused: nextPaused }
  }

  async function loadRules(): Promise<void> {
    rulesLoading.value = true
    rulesError.value = null
    try {
      const res = await listAutomationRules()
      const next = Array.isArray(res) ? res : []
      rules.value = next
      queryCache.setQueryData(queryKeys.automationRules(), next)
    } catch (e) {
      rulesError.value = extractErrorMessage(e)
    } finally {
      rulesLoading.value = false
    }
  }

  async function loadRuns(filterOverride?: Partial<AutomationRunFilter>): Promise<void> {
    if (filterOverride) {
      runsFilter.value = { ...runsFilter.value, ...filterOverride }
    }
    runsLoading.value = true
    try {
      const page = await listAutomationRuns(runsFilter.value)
      const items = Array.isArray(page?.items) ? page.items : []
      runs.value = items
      runsTotal.value = page?.total ?? 0
      queryCache.setQueryData(queryKeys.automationRuns(runsFilter.value), {
        items,
        total: runsTotal.value,
      })
    } catch (e) {
      ui.showToast(extractErrorMessage(e))
    } finally {
      runsLoading.value = false
    }
  }

  async function addRule(input: AutomationRuleInput): Promise<AutomationRule> {
    const created = await createAutomationRule(input)
    await loadRules()
    return created
  }

  async function editRule(id: number, input: AutomationRuleInput): Promise<AutomationRule> {
    const updated = await updateAutomationRule(id, input)
    await loadRules()
    return updated
  }

  async function toggleRule(id: number, nextEnabled: boolean): Promise<void> {
    const prevRule = rules.value.find((r) => r.id === id)
    if (prevRule) {
      const optimistic = rules.value.map((r) => (r.id === id ? { ...r, enabled: nextEnabled } : r))
      rules.value = optimistic
      queryCache.setQueryData(queryKeys.automationRules(), optimistic)
    }
    try {
      await setAutomationRuleEnabled(id, nextEnabled)
    } catch (err) {
      // 乐观更新失败时仅回滚目标规则状态，避免覆盖并发期间对其他规则的修改或最新拉取结果
      if (prevRule && rules.value.some((r) => r.id === id)) {
        const rolledBack = rules.value.map((r) => (r.id === id ? { ...r, enabled: prevRule.enabled } : r))
        rules.value = rolledBack
        queryCache.setQueryData(queryKeys.automationRules(), rolledBack)
      }
      throw err
    }
  }

  async function removeRule(id: number): Promise<void> {
    await deleteAutomationRule(id)
    const next = rules.value.filter((r) => r.id !== id)
    rules.value = next
    queryCache.setQueryData(queryKeys.automationRules(), next)
    if (runsFilter.value.rule_id === id) {
      runsFilter.value = { ...runsFilter.value, rule_id: null, offset: 0 }
    }
    await loadRuns()
  }

  async function runTest(ruleId: number, releaseId: number): Promise<AutomationTestRunResult> {
    const res = await testRunAutomationRule(ruleId, releaseId)
    scheduleRefresh()
    return res
  }

  let refreshTimer: ReturnType<typeof setTimeout> | null = null
  function scheduleRefresh() {
    if (refreshTimer) return
    refreshTimer = setTimeout(() => {
      refreshTimer = null
      void loadRules()
      void loadRuns()
    }, REFRESH_DEBOUNCE_MS)
  }

  function cancelScheduled() {
    if (refreshTimer) {
      clearTimeout(refreshTimer)
      refreshTimer = null
    }
  }

  return {
    settings,
    settingsLoaded,
    rules,
    rulesLoading,
    rulesError,
    runs,
    runsTotal,
    runsLoading,
    runsFilter,
    enabled,
    paused,
    hasRunning,
    loadSettings,
    updateSettings,
    togglePaused,
    loadRules,
    loadRuns,
    addRule,
    editRule,
    toggleRule,
    removeRule,
    runTest,
    scheduleRefresh,
    cancelScheduled,
  }
})
