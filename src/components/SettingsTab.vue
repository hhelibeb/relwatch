<script setup lang="ts">
import { computed, nextTick, onMounted, onUnmounted, ref, watch } from 'vue'
import { storeToRefs } from 'pinia'
import { version } from '../../package.json'
import {
  DEEPSEEK_MAX_CONCURRENCY_DEFAULT,
  DEEPSEEK_MAX_CONCURRENCY_MAX,
  DEEPSEEK_MAX_CONCURRENCY_MIN,
  type AppSettings,
  type AutoBackupInfo,
  type CredentialKind,
  type LocalApiCliInfo,
  testDeepseekConnection,
  exportBackup,
  importBackup,
  getAutoBackupInfo,
  pickAutoBackupDir,
  getLocalApiCliInfo,
  installLocalApiCli,
  setLocalApiCliWindowsPath,
  exportLocalApiSkill,
} from '../api/settings'
import { copyTextToClipboard, openReleaseUrl } from '../api/client'
import {
  AGENT_MAX_CONCURRENCY_LIMIT,
  AGENT_TIMEOUT_MAX,
  AGENT_TIMEOUT_MIN,
  getAgentConfig,
  saveAgentConfig,
  type AgentConfig,
} from '../api/agent'
import { t, setLocale } from '../i18n'
import { track } from '../composables/useUsageTracking'
import { applyTheme } from '../composables/useTheme'
import { applyFontScale } from '../composables/useFontScale'
import { useBilibiliLogin } from '../composables/useBilibiliLogin'
import { confirmAction, extractErrorMessage } from '../services/feedback'
import { useUiStore, type SettingsSubTab } from '../stores/ui'
import { useCatalogStore } from '../stores/catalog'
import { useSettingsStore } from '../stores/settings'
import { useAutomationStore } from '../stores/automation'
import {
  AUTOMATION_MAX_AGE_HOURS_LIMIT,
  AUTOMATION_MAX_COOLDOWN_MINUTES_LIMIT,
  AUTOMATION_MAX_RUNS_PER_DAY_LIMIT,
  defaultAutomationSettings,
  type AutomationSettings,
} from '../api/automation'
import {
  SETTINGS_TABS,
  TAB_SETTING_KEYS,
  type SettingGateState,
  type SettingSearchMatch,
} from './settings/settingsCatalog'
import SettingsSearch from './settings/SettingsSearch.vue'
import GeneralPanel from './settings/GeneralPanel.vue'
import AccountsPanel from './settings/AccountsPanel.vue'
import DataPanel from './settings/DataPanel.vue'
import AppearancePanel from './settings/AppearancePanel.vue'
import AiPanel from './settings/AiPanel.vue'
import AgentPanel, { type AgentDraftForm } from './settings/AgentPanel.vue'
import AutomationPanel from './settings/AutomationPanel.vue'
import AboutPanel from './settings/AboutPanel.vue'
import AiUsageStatsModal from './AiUsageStatsModal.vue'

const props = withDefaults(
  defineProps<{ settings: AppSettings; active?: boolean; renderUpdateModal?: boolean }>(),
  { active: true, renderUpdateModal: true },
)
const emit = defineEmits<{
  update: [pollIntervalChanged: boolean, forceReload?: boolean]
  agentConfigChanged: []
}>()

const ui = useUiStore()
const catalog = useCatalogStore()
const settingsStore = useSettingsStore()
const automationStore = useAutomationStore()
const { draft: form } = storeToRefs(settingsStore)

const settingsTab = ref<SettingsSubTab>('general')
const settingsMainRef = ref<HTMLElement | null>(null)
const settingsSearchRef = ref<InstanceType<typeof SettingsSearch> | null>(null)

watch(
  () => ui.requestedSettingsTab,
  (requested) => {
    if (!requested) return
    const tab = ui.consumeRequestedSettingsTab()
    if (tab) {
      showAiUsage.value = false
      settingsTab.value = tab
    }
  },
  { immediate: true },
)

const savingSettings = ref(false)
const deepseekApiKey = ref('')
const githubToken = ref('')
const youtubeApiKey = ref('')
const bilibiliCookie = ref('')
const testingDeepseek = ref(false)
const showAiUsage = ref(false)
const localApiCliInfo = ref<LocalApiCliInfo | null>(null)
const autoBackupInfo = ref<AutoBackupInfo | null>(null)
const installingCli = ref(false)
const updatingWindowsPath = ref(false)
const exportingSkill = ref(false)
const prevPollInterval = ref(props.settings.poll_interval_minutes)
const appearancePanelRef = ref<InstanceType<typeof AppearancePanel> | null>(null)

let lastSyncedSettings: AppSettings | null = null

function isSameSettings(a: AppSettings, b: AppSettings): boolean {
  const keys = Object.keys(a) as (keyof AppSettings)[]
  if (keys.length !== Object.keys(b).length) return false
  return keys.every((key) => a[key] === b[key])
}

watch(
  () => props.settings,
  (s) => {
    const prev = lastSyncedSettings
    if (prev && isSameSettings(prev, s) && isSameSettings(settingsStore.settings, s)) {
      return
    }
    // 仅在值不一致时同步 store，避免 App.vue 透传 settingsStore.settings 时回写新对象触发无限重渲染
    if (!isSameSettings(settingsStore.settings, s)) {
      settingsStore.settings = { ...s }
    }
    if (!prev) {
      settingsStore.syncDraftFromSettings(s)
    } else {
      const nextDraft = { ...form.value }
      const keys = Object.keys(s) as (keyof AppSettings)[]
      for (const key of keys) {
        if (nextDraft[key] === prev[key]) {
          ;(nextDraft as Record<string, unknown>)[key] = s[key]
        }
      }
      form.value = nextDraft
    }
    lastSyncedSettings = { ...s }
    prevPollInterval.value = s.poll_interval_minutes
  },
  { immediate: true, deep: true },
)

function defaultAgentDraft(): AgentDraftForm {
  return {
    enabled: false,
    agentType: 'pi',
    binary: '',
    model: '',
    workingDir: '',
    promptSuffix: '',
    timeout: 300,
    maxConcurrency: 3,
    skills: [],
    localApiRead: false,
    localApiWrite: false,
  }
}

const agentDraft = ref<AgentDraftForm>(defaultAgentDraft())
const agentSavedBase = ref<AgentDraftForm>(defaultAgentDraft())

function normalizedAgentTimeout(v = agentDraft.value.timeout): number {
  if (!Number.isFinite(v)) return AGENT_TIMEOUT_MIN
  return Math.min(AGENT_TIMEOUT_MAX, Math.max(AGENT_TIMEOUT_MIN, Math.floor(v)))
}

function normalizedAgentMaxConcurrency(v = agentDraft.value.maxConcurrency): number {
  if (!Number.isFinite(v)) return 1
  return Math.min(AGENT_MAX_CONCURRENCY_LIMIT, Math.max(1, Math.floor(v)))
}

function normalizedAgentRecord(d: AgentDraftForm) {
  const localApiRead = Boolean(d.localApiRead)
  return {
    enabled: d.enabled,
    agentType: d.agentType.trim() || 'pi',
    binary: d.binary.trim(),
    model: d.model.trim(),
    workingDir: d.workingDir.trim(),
    promptSuffix: d.promptSuffix.trim(),
    timeout: normalizedAgentTimeout(d.timeout),
    maxConcurrency: normalizedAgentMaxConcurrency(d.maxConcurrency),
    skills: d.skills,
    localApiRead,
    localApiWrite: localApiRead && Boolean(d.localApiWrite),
  }
}

function agentSnapshot(d: AgentDraftForm = agentDraft.value): string {
  return JSON.stringify(normalizedAgentRecord(d))
}

const agentSavedSnapshot = ref(agentSnapshot())
const agentDirty = computed(() => agentSnapshot() !== agentSavedSnapshot.value)

const agentDirtyFields = computed(() => {
  const dirty = new Set<string>()
  const cur = normalizedAgentRecord(agentDraft.value)
  const base = normalizedAgentRecord(agentSavedBase.value)
  if (cur.enabled !== base.enabled) dirty.add('enabled')
  if (cur.agentType !== base.agentType) dirty.add('agentType')
  if (cur.binary !== base.binary) dirty.add('binary')
  if (cur.model !== base.model) dirty.add('model')
  if (cur.workingDir !== base.workingDir) dirty.add('workingDir')
  if (cur.promptSuffix !== base.promptSuffix) dirty.add('promptSuffix')
  if (cur.timeout !== base.timeout) dirty.add('timeout')
  if (cur.maxConcurrency !== base.maxConcurrency) dirty.add('maxConcurrency')
  if (JSON.stringify(cur.skills) !== JSON.stringify(base.skills)) dirty.add('skills')
  if (cur.localApiRead !== base.localApiRead) dirty.add('localApiRead')
  if (cur.localApiWrite !== base.localApiWrite) dirty.add('localApiWrite')
  return dirty
})

function applyAgentConfig(cfg: AgentConfig) {
  const localApiRead = Boolean(cfg.local_api_read)
  const next: AgentDraftForm = {
    enabled: cfg.enabled,
    agentType: cfg.agent_type,
    binary: cfg.binary ?? '',
    model: cfg.model ?? '',
    workingDir: cfg.working_dir ?? '',
    promptSuffix: cfg.prompt_suffix ?? '',
    timeout: cfg.timeout_seconds,
    maxConcurrency: cfg.max_concurrency,
    skills: [...cfg.skills],
    localApiRead,
    localApiWrite: localApiRead && Boolean(cfg.local_api_write),
  }
  agentDraft.value = next
  agentSavedBase.value = { ...next, skills: [...next.skills] }
  agentSavedSnapshot.value = agentSnapshot(next)
}

async function loadAgentConfig() {
  if (catalog.agentConfig) {
    applyAgentConfig(catalog.agentConfig)
    return
  }
  try {
    applyAgentConfig(await getAgentConfig())
  } catch {
    // 加载失败保持默认空表单
  }
}

void loadAgentConfig()

const automationDraft = ref<AutomationSettings>(defaultAutomationSettings())
const automationSavedBase = ref<AutomationSettings>(defaultAutomationSettings())

function clampInt(v: number, min: number, max: number, fallback: number): number {
  if (!Number.isFinite(v)) return fallback
  return Math.min(max, Math.max(min, Math.floor(v)))
}

function normalizedAutomationDraft(d: AutomationSettings = automationDraft.value): AutomationSettings {
  return {
    enabled: d.enabled,
    paused: automationStore.settings.paused,
    default_skip_initial_sync: d.default_skip_initial_sync,
    default_only_latest_per_poll: d.default_only_latest_per_poll,
    default_max_age_hours: clampInt(d.default_max_age_hours, 0, AUTOMATION_MAX_AGE_HOURS_LIMIT, 72),
    default_cooldown_minutes: clampInt(d.default_cooldown_minutes, 0, AUTOMATION_MAX_COOLDOWN_MINUTES_LIMIT, 0),
    default_max_runs_per_day: clampInt(d.default_max_runs_per_day, 0, AUTOMATION_MAX_RUNS_PER_DAY_LIMIT, 10),
  }
}

function automationSnapshot(cfg: AutomationSettings): string {
  return JSON.stringify({
    enabled: cfg.enabled,
    skip: cfg.default_skip_initial_sync,
    latest: cfg.default_only_latest_per_poll,
    maxAge: cfg.default_max_age_hours,
    cooldown: cfg.default_cooldown_minutes,
    maxPerDay: cfg.default_max_runs_per_day,
  })
}

const automationSavedSnapshot = ref(automationSnapshot(automationDraft.value))
const automationDirty = computed(
  () => automationSnapshot(normalizedAutomationDraft()) !== automationSavedSnapshot.value,
)

const automationDirtyFields = computed(() => {
  const dirty = new Set<string>()
  const cur = normalizedAutomationDraft(automationDraft.value)
  const base = normalizedAutomationDraft(automationSavedBase.value)
  if (cur.enabled !== base.enabled) dirty.add('enabled')
  if (cur.default_skip_initial_sync !== base.default_skip_initial_sync) dirty.add('default_skip_initial_sync')
  if (cur.default_only_latest_per_poll !== base.default_only_latest_per_poll) dirty.add('default_only_latest_per_poll')
  if (cur.default_max_age_hours !== base.default_max_age_hours) dirty.add('default_max_age_hours')
  if (cur.default_cooldown_minutes !== base.default_cooldown_minutes) dirty.add('default_cooldown_minutes')
  if (cur.default_max_runs_per_day !== base.default_max_runs_per_day) dirty.add('default_max_runs_per_day')
  return dirty
})

function applyAutomationSettings(cfg: AutomationSettings) {
  automationDraft.value = { ...cfg }
  automationSavedBase.value = { ...cfg }
  automationSavedSnapshot.value = automationSnapshot(cfg)
}

watch(
  () => automationStore.settings,
  (cfg) => {
    if (!automationDirty.value) {
      applyAutomationSettings(cfg)
    }
  },
  { immediate: true, deep: true },
)

async function loadAutomationSettings() {
  if (!automationStore.settingsLoaded) {
    await automationStore.loadSettings()
  }
  applyAutomationSettings(automationStore.settings)
}

void loadAutomationSettings()

const { biliLoginBusy, handleBilibiliLogin, handleClearBilibiliCookie } = useBilibiliLogin({
  showToast: (msg) => ui.showToast(msg),
  onLoginSuccess: () => {
    form.value.bilibili_cookie_set = true
    settingsStore.settings.bilibili_cookie_set = true
    bilibiliCookie.value = ''
  },
  onCookieCleared: () => {
    form.value.bilibili_cookie_set = false
    settingsStore.settings.bilibili_cookie_set = false
    bilibiliCookie.value = ''
  },
})

const CREDENTIAL_LABEL_KEY: Record<Exclude<CredentialKind, 'bilibili_cookie'>, string> = {
  github_token: 'settings.github_token',
  youtube_api_key: 'settings.youtube_api_key',
  deepseek_api_key: 'settings.api_key',
}

async function handleClearCredential(kind: Exclude<CredentialKind, 'bilibili_cookie'>) {
  const label = t(CREDENTIAL_LABEL_KEY[kind])
  const confirmed = await confirmAction(t('settings.credential_clear_confirm', label), {
    title: t('settings.credential_clear_title'),
    kind: 'warning',
  })
  if (!confirmed) return
  try {
    await settingsStore.saveCredential(kind, '')
    if (kind === 'github_token') githubToken.value = ''
    else if (kind === 'youtube_api_key') youtubeApiKey.value = ''
    else if (kind === 'deepseek_api_key') deepseekApiKey.value = ''
    ui.showToast(t('settings.credential_cleared', label))
  } catch (e: unknown) {
    ui.showToast(t('settings.save_failed') + extractErrorMessage(e))
  }
}

const dirtyFields = computed(() => {
  const dirty = new Set<string>()
  const f = form.value as unknown as Record<string, unknown>
  const base = settingsStore.settings as unknown as Record<string, unknown>
  for (const key of Object.keys(f)) {
    if (f[key] !== base[key]) dirty.add(key)
  }
  if (deepseekApiKey.value) dirty.add('deepseek_api_key')
  if (githubToken.value) dirty.add('github_token')
  if (youtubeApiKey.value) dirty.add('youtube_api_key')
  if (bilibiliCookie.value) dirty.add('bilibili_cookie')
  return dirty
})

const dirtyCount = computed(
  () => dirtyFields.value.size + agentDirtyFields.value.size + automationDirtyFields.value.size,
)

const dirtyByTab = computed<Record<SettingsSubTab, number>>(() => {
  const f = dirtyFields.value
  const counts = {} as Record<SettingsSubTab, number>
  for (const tab of SETTINGS_TABS) {
    if (tab.id === 'agent') {
      counts[tab.id] = agentDirtyFields.value.size
    } else if (tab.id === 'automation') {
      counts[tab.id] = automationDirtyFields.value.size
    } else {
      counts[tab.id] = TAB_SETTING_KEYS[tab.id].filter((k) => f.has(k)).length
    }
  }
  return counts
})

const showSaveAction = computed(
  () => !(settingsTab.value === 'ai' && showAiUsage.value)
    && (SETTINGS_TABS.find((tab) => tab.id === settingsTab.value)?.hasSaveAction ?? false),
)

const searchGateState = computed<SettingGateState>(() => ({
  form: form.value,
  agentEnabled: agentDraft.value.enabled,
  automationEnabled: automationDraft.value.enabled,
}))

let activeFlashEl: HTMLElement | null = null
let activeFlashTimer: ReturnType<typeof setTimeout> | null = null

function clearFlashHighlight() {
  if (activeFlashTimer) {
    clearTimeout(activeFlashTimer)
    activeFlashTimer = null
  }
  if (activeFlashEl) {
    activeFlashEl.classList.remove('setting-row-flash')
    activeFlashEl = null
  }
}

function flashSettingRow(el: HTMLElement, shouldFocus: boolean) {
  clearFlashHighlight()
  el.scrollIntoView?.({ block: 'center', behavior: 'smooth' })
  el.classList.add('setting-row-flash')
  activeFlashEl = el
  activeFlashTimer = setTimeout(() => {
    clearFlashHighlight()
  }, 1600)

  if (shouldFocus) {
    const focusable = el.querySelector<HTMLElement>(
      'input:not([disabled]), select:not([disabled]), textarea:not([disabled]), button.theme-select-trigger:not([disabled])',
    )
    focusable?.focus({ preventScroll: true })
  }
}

async function handleSearchSelect(match: SettingSearchMatch) {
  track('settings.search_select')
  clearFlashHighlight()
  showAiUsage.value = false
  settingsTab.value = match.entry.tab
  await nextTick()

  const root = settingsMainRef.value
  if (!root) return

  const targetEl = root.querySelector<HTMLElement>(`[data-setting-key="${match.entry.key}"]`)
  if (targetEl) {
    flashSettingRow(targetEl, !match.entry.isAction)
    return
  }

  if (match.gateKey) {
    const gateEl = root.querySelector<HTMLElement>(`[data-setting-key="${match.gateKey}"]`)
    if (gateEl) {
      flashSettingRow(gateEl, true)
    }
    ui.showToast(t('settings.search_gate_toast', match.gateLabel, match.label))
  }
}

function selectSidebarTab(tabId: SettingsSubTab) {
  clearFlashHighlight()
  showAiUsage.value = false
  settingsTab.value = tabId
}

// SettingsTab 在 App.vue 中通过 v-show 常驻挂载：
// 必须按 activeTab 守卫，且外部弹窗打开时消费按键避免穿透或误跳回版本页。
const unregisterFind = ui.registerFindHandler(() => {
  if (ui.activeTab !== 'settings') return false
  if (ui.hasActiveOverlay() && !settingsSearchRef.value?.isOpen()) return true
  settingsSearchRef.value?.focusSearch()
  return true
})

watch(
  () => ui.activeTab,
  (tab) => {
    if (tab !== 'settings') {
      settingsSearchRef.value?.clearSearch()
      clearFlashHighlight()
    } else {
      void refreshLocalApiCliInfo()
    }
  },
)

onUnmounted(() => {
  unregisterFind()
  clearFlashHighlight()
})

async function handleSave() {
  if (savingSettings.value) return
  savingSettings.value = true
  track('settings.save')
  const prevSettings = { ...settingsStore.settings }
  let mainSettingsSaved = false
  let pollChanged = false
  try {
    if (form.value.global_shortcut_enabled && !form.value.global_shortcut.trim()) {
      ui.showToast(t('settings.global_shortcut_required'))
      savingSettings.value = false
      return
    }
    if (form.value.deepseek_prompt && !form.value.deepseek_prompt.includes('{}')) {
      ui.showToast(t('settings.deepseek_prompt_validate_failed'))
      savingSettings.value = false
      return
    }
    const payload: AppSettings = {
      ...form.value,
      global_shortcut: form.value.global_shortcut.trim(),
      proxy_url: form.value.proxy_url.trim(),
      deepseek_model: form.value.deepseek_model.trim() || 'deepseek-v4-flash',
      deepseek_base_url: form.value.deepseek_base_url.trim() || 'https://api.deepseek.com',
      deepseek_max_concurrency: clampInt(
        Number(form.value.deepseek_max_concurrency),
        DEEPSEEK_MAX_CONCURRENCY_MIN,
        DEEPSEEK_MAX_CONCURRENCY_MAX,
        DEEPSEEK_MAX_CONCURRENCY_DEFAULT,
      ),
      fetch_history_count: clampInt(Number(form.value.fetch_history_count), 0, 100, 1),
      auto_backup_interval_days: clampInt(Number(form.value.auto_backup_interval_days), 1, 365, 7),
      auto_backup_keep_count: clampInt(Number(form.value.auto_backup_keep_count), 1, 50, 5),
      auto_backup_dir: form.value.auto_backup_dir.trim(),
    }
    const pollChangedFromStore = await settingsStore.saveSettings(payload)
    mainSettingsSaved = true
    pollChanged = pollChangedFromStore || payload.poll_interval_minutes !== prevPollInterval.value
    if (pollChanged) prevPollInterval.value = payload.poll_interval_minutes

    const credentials: Array<{
      kind: CredentialKind
      refVal: typeof deepseekApiKey
    }> = [
      { kind: 'deepseek_api_key', refVal: deepseekApiKey },
      { kind: 'github_token', refVal: githubToken },
      { kind: 'youtube_api_key', refVal: youtubeApiKey },
      { kind: 'bilibili_cookie', refVal: bilibiliCookie },
    ]
    for (const c of credentials) {
      if (c.refVal.value) {
        await settingsStore.saveCredential(c.kind, c.refVal.value)
        c.refVal.value = ''
      }
    }

    if (agentDirty.value) {
      const d = agentDraft.value
      await saveAgentConfig({
        enabled: d.enabled,
        agent_type: d.agentType.trim() || 'pi',
        binary: d.binary.trim() || null,
        model: d.model.trim() || null,
        working_dir: d.workingDir.trim() || null,
        prompt_suffix: d.promptSuffix.trim() || null,
        timeout_seconds: normalizedAgentTimeout(),
        max_concurrency: normalizedAgentMaxConcurrency(),
        skills: [...d.skills],
        local_api_read: Boolean(d.localApiRead),
        local_api_write: Boolean(d.localApiRead && d.localApiWrite),
      })
      await catalog.loadAgentConfig()
      await loadAgentConfig()
      emit('agentConfigChanged')
    }

    if (automationDirty.value) {
      const saved = await automationStore.updateSettings(normalizedAutomationDraft())
      applyAutomationSettings(saved)
    }

    ui.showToast(t('settings.saved'))
    emit('update', pollChanged)
  } catch (e: unknown) {
    if (mainSettingsSaved) {
      emit('update', pollChanged)
    } else {
      setLocale(prevSettings.language)
      applyTheme(prevSettings.theme)
      applyFontScale(prevSettings.font_scale)
    }
    ui.showToast(t('settings.save_failed') + extractErrorMessage(e))
  } finally {
    savingSettings.value = false
  }
}

function discardChanges() {
  track('settings.discard')
  const langDirty = dirtyFields.value.has('language')
  const themeDirty = dirtyFields.value.has('theme')
  const fontScaleDirty = dirtyFields.value.has('font_scale')
  settingsStore.syncDraftFromSettings()
  if (langDirty) setLocale(form.value.language)
  if (themeDirty) {
    appearancePanelRef.value?.clearThemePreview()
    applyTheme(form.value.theme)
  }
  if (fontScaleDirty) applyFontScale(form.value.font_scale)
  deepseekApiKey.value = ''
  githubToken.value = ''
  youtubeApiKey.value = ''
  bilibiliCookie.value = ''
  agentDraft.value = { ...agentSavedBase.value, skills: [...agentSavedBase.value.skills] }
  applyAutomationSettings(automationStore.settings)
}

async function handleTestDeepseek() {
  testingDeepseek.value = true
  track('settings.test_ai')
  try {
    await testDeepseekConnection({
      model: form.value.deepseek_model.trim(),
      baseUrl: form.value.deepseek_base_url.trim(),
      apiKey: deepseekApiKey.value,
      proxyBypass: form.value.deepseek_proxy_bypass,
      proxyUrl: form.value.proxy_url.trim(),
      proxyMode: form.value.proxy_mode,
    })
    ui.showToast(t('settings.connection_success'))
  } catch (e: unknown) {
    ui.showToast(t('settings.connect_failed') + extractErrorMessage(e))
  } finally {
    testingDeepseek.value = false
  }
}

async function handleExportBackup() {
  track('settings.export')
  try {
    const path = await exportBackup()
    ui.showToast(t('backup.export_success') + ': ' + path)
    emit('update', false)
  } catch (e: unknown) {
    const msg = extractErrorMessage(e)
    if (msg === t('err.backup_cancelled_export')) {
      ui.showToast(t('backup.export_cancelled'))
    } else {
      ui.showToast(t('backup.export_failed') + msg)
    }
  }
}

async function refreshLocalApiCliInfo() {
  try {
    localApiCliInfo.value = await getLocalApiCliInfo()
  } catch {
    localApiCliInfo.value = null
  }
}

async function refreshAutoBackupInfo() {
  try {
    autoBackupInfo.value = await getAutoBackupInfo()
  } catch {
    autoBackupInfo.value = null
  }
}

async function handlePickAutoBackupDir() {
  try {
    const picked = await pickAutoBackupDir(
      form.value.auto_backup_dir.trim() || autoBackupInfo.value?.default_dir,
    )
    if (picked) {
      form.value.auto_backup_dir = picked
    }
  } catch (e: unknown) {
    ui.showToast(extractErrorMessage(e))
  }
}

onMounted(() => {
  void refreshLocalApiCliInfo()
  void refreshAutoBackupInfo()
})

watch(settingsTab, (tab) => {
  if (tab === 'data') {
    void refreshAutoBackupInfo()
  }
})

async function handleInstallLocalApiCli() {
  if (installingCli.value) return
  installingCli.value = true
  track('settings.local_api_cli_install')
  try {
    const res = await installLocalApiCli()
    await refreshLocalApiCliInfo()
    ui.showToast(
      res.in_path
        ? t('settings.local_api_cli_installed', res.installed_path)
        : t('settings.local_api_cli_installed_no_path', res.installed_path),
    )
  } catch (e: unknown) {
    ui.showToast(extractErrorMessage(e) || t('settings.local_api_cli_install_failed'))
  } finally {
    installingCli.value = false
  }
}

async function handleToggleWindowsCliPath(enabled: boolean) {
  if (updatingWindowsPath.value) return
  updatingWindowsPath.value = true
  track('settings.local_api_cli_path_toggle')
  try {
    const res = await setLocalApiCliWindowsPath(enabled)
    await refreshLocalApiCliInfo()
    ui.showToast(
      res.in_user_path
        ? t('settings.local_api_win_path_added', res.cli_dir)
        : t('settings.local_api_win_path_removed', res.cli_dir),
    )
  } catch (e: unknown) {
    ui.showToast(extractErrorMessage(e) || t('settings.local_api_win_path_failed'))
  } finally {
    updatingWindowsPath.value = false
  }
}

async function handleCopyMcpConfig() {
  const snippet = localApiCliInfo.value?.mcp_config_json
  if (!snippet) return
  track('settings.local_api_mcp_copy')
  try {
    await copyTextToClipboard(snippet)
    ui.showToast(t('settings.local_api_mcp_copied'))
  } catch (e: unknown) {
    ui.showToast(t('settings.local_api_mcp_copy_failed') + extractErrorMessage(e))
  }
}

async function handleExportLocalApiSkill() {
  if (exportingSkill.value) return
  exportingSkill.value = true
  try {
    const savedPath = await exportLocalApiSkill()
    track('settings.local_api_skill_export')
    ui.showToast(t('settings.local_api_skill_exported') + savedPath)
  } catch (e: unknown) {
    const msg = extractErrorMessage(e)
    if (msg === t('err.local_api_skill_export_cancelled')) {
      ui.showToast(t('settings.local_api_skill_cancelled'))
    } else {
      ui.showToast(msg || t('settings.local_api_skill_export_failed'))
    }
  } finally {
    exportingSkill.value = false
  }
}

async function handleImportBackup() {
  const confirmed = await confirmAction(t('backup.import_confirm'), {
    title: t('backup.import_confirm_title'),
    kind: 'warning',
  })
  if (!confirmed) return
  track('settings.import')
  try {
    await importBackup()
    deepseekApiKey.value = ''
    githubToken.value = ''
    youtubeApiKey.value = ''
    bilibiliCookie.value = ''
    ui.showToast(t('backup.import_success'))
    void refreshAutoBackupInfo()
    emit('update', false, true)
  } catch (e: unknown) {
    const msg = extractErrorMessage(e)
    if (msg === t('err.backup_cancelled_import')) {
      ui.showToast(t('backup.import_cancelled'))
    } else {
      ui.showToast(t('backup.import_failed') + msg)
    }
  }
}
</script>

<template>
  <section class="tab-content">
    <div class="settings-layout">
      <aside class="settings-sidebar">
        <SettingsSearch
          ref="settingsSearchRef"
          :gate-state="searchGateState"
          @select="handleSearchSelect"
        />
        <nav class="settings-nav">
          <button
            v-for="tab in SETTINGS_TABS"
            :key="tab.id"
            type="button"
            class="settings-nav-btn"
            :class="{ active: settingsTab === tab.id }"
            :data-testid="`settings-tab-${tab.id}`"
            @click="selectSidebarTab(tab.id)"
          >
            {{ t(tab.labelKey) }}<span v-if="dirtyByTab[tab.id]" class="sidebar-dirty-dot"></span>
          </button>
        </nav>
        <div class="version-row">
          <button type="button" class="version-github-btn" title="GitHub" @click="openReleaseUrl('https://github.com/hhelibeb/relwatch')">
            <svg viewBox="0 0 19 19" width="16" height="16" fill="currentColor">
              <path fill-rule="evenodd" d="M9.356 1.85C5.05 1.85 1.57 5.356 1.57 9.694a7.84 7.84 0 0 0 5.324 7.44c.387.079.528-.168.528-.376 0-.182-.013-.805-.013-1.454-2.165.467-2.616-.935-2.616-.935-.349-.91-.864-1.143-.864-1.143-.71-.48.051-.48.051-.48.787.051 1.2.805 1.2.805.695 1.194 1.817.857 2.268.649.064-.507.27-.857.49-1.052-1.728-.182-3.545-.857-3.545-3.87 0-.857.31-1.558.8-2.104-.078-.195-.349-1 .077-2.078 0 0 .657-.208 2.14.805a7.5 7.5 0 0 1 1.946-.26c.657 0 1.328.092 1.946.26 1.483-1.013 2.14-.805 2.14-.805.426 1.078.155 1.883.078 2.078.502.546.799 1.247.799 2.104 0 3.013-1.818 3.675-3.558 3.87.284.247.528.714.528 1.454 0 1.052-.012 1.896-.012 2.156 0 .208.142.455.528.377a7.84 7.84 0 0 0 5.324-7.441c.013-4.338-3.48-7.844-7.773-7.844"/>
            </svg>
          </button>
          <span class="version-text">v{{ version }}</span>
        </div>
      </aside>
      <div ref="settingsMainRef" class="settings-main">
        <div v-if="dirtyCount > 0" class="settings-banner">
          <span class="settings-banner-text">{{ t('settings.unsaved_banner', String(dirtyCount)) }}</span>
          <div class="settings-banner-actions">
            <button type="button" class="btn-secondary" :disabled="savingSettings" @click="discardChanges">{{ t('settings.discard') }}</button>
            <button type="button" class="btn-primary" :disabled="savingSettings" @click="handleSave">{{ t('settings.save') }}</button>
          </div>
        </div>

        <GeneralPanel
          v-if="settingsTab === 'general'"
          v-model:form="form"
          :dirty-fields="dirtyFields"
          :local-api-cli-info="localApiCliInfo"
          :installing-cli="installingCli"
          :updating-windows-path="updatingWindowsPath"
          :exporting-skill="exportingSkill"
          @install-local-api-cli="handleInstallLocalApiCli"
          @toggle-windows-cli-path="handleToggleWindowsCliPath"
          @copy-mcp-config="handleCopyMcpConfig"
          @export-local-api-skill="handleExportLocalApiSkill"
        />
        <AppearancePanel
          v-else-if="settingsTab === 'appearance'"
          ref="appearancePanelRef"
          v-model:form="form"
          :dirty-fields="dirtyFields"
        />
        <AccountsPanel
          v-else-if="settingsTab === 'accounts'"
          v-model:github-token="githubToken"
          v-model:youtube-api-key="youtubeApiKey"
          v-model:bilibili-cookie="bilibiliCookie"
          :form="form"
          :dirty-fields="dirtyFields"
          :bili-login-busy="biliLoginBusy"
          @bilibili-login="handleBilibiliLogin"
          @clear-bilibili-cookie="handleClearBilibiliCookie"
          @clear-credential="handleClearCredential"
        />
        <AiUsageStatsModal
          v-else-if="settingsTab === 'ai' && showAiUsage"
          :active="props.active"
          @close="showAiUsage = false"
        />
        <AiPanel
          v-else-if="settingsTab === 'ai'"
          v-model:form="form"
          v-model:deepseek-api-key="deepseekApiKey"
          :dirty-fields="dirtyFields"
          :testing-deepseek="testingDeepseek"
          @open-ai-usage="showAiUsage = true"
          @test-connection="handleTestDeepseek"
          @clear-credential="handleClearCredential"
        />
        <AgentPanel v-else-if="settingsTab === 'agent'" v-model:draft="agentDraft" :dirty-fields="agentDirtyFields" />
        <AutomationPanel v-else-if="settingsTab === 'automation'" v-model:draft="automationDraft" :dirty-fields="automationDirtyFields" />
        <DataPanel
          v-else-if="settingsTab === 'data'"
          v-model:form="form"
          :dirty-fields="dirtyFields"
          :auto-backup-info="autoBackupInfo"
          @export-backup="handleExportBackup"
          @import-backup="handleImportBackup"
          @pick-auto-backup-dir="handlePickAutoBackupDir"
        />
        <AboutPanel
          v-else-if="settingsTab === 'about'"
          v-model:form="form"
          :dirty-fields="dirtyFields"
          :render-modal="props.renderUpdateModal"
        />

        <div v-if="showSaveAction" class="setting-actions">
          <button type="button" class="btn-primary" :disabled="savingSettings" @click="handleSave">
            {{ savingSettings ? t('settings.saving') : t('settings.save') }}
          </button>
        </div>
      </div>
    </div>
  </section>
</template>

<style src="./settings/settings-shared.css"></style>
<style scoped>
.settings-layout {
  display: flex;
  gap: 16px;
  align-items: flex-start;
}

.settings-sidebar {
  display: flex;
  flex-direction: column;
  width: 168px;
  flex-shrink: 0;
  position: sticky;
  top: 0;
  /* sticky 自成层叠上下文；不抬高则搜索浮层（absolute）会被右侧 settings-main 中的定位元素（如下拉框）盖住 */
  z-index: var(--z-menu);
  align-self: flex-start;
  padding: 0 12px 0 0;
}

.settings-nav {
  display: flex;
  flex-direction: column;
  gap: 2px;
}

.settings-nav-btn {
  position: relative;
  padding: 7px 10px;
  border: none;
  background: transparent;
  color: var(--text-muted);
  font-size: var(--fs-body);
  border-radius: var(--radius-sm);
  cursor: pointer;
  text-align: left;
  transition: background var(--dur-state) var(--ease-out), color var(--dur-state) var(--ease-out);
}

.sidebar-dirty-dot {
  position: absolute;
  right: 10px;
  top: 50%;
  transform: translateY(-50%);
  width: 6px;
  height: 6px;
  border-radius: 50%;
  background: var(--warning);
}

.settings-nav-btn:hover {
  background: var(--hover-surface);
  color: var(--text);
}

.settings-nav-btn.active {
  background: var(--bg-subtle);
  color: var(--text);
  font-weight: 600;
}

.version-row {
  margin-top: 10px;
  padding: 8px 14px 4px 11px;
  border-top: 1px solid var(--border);
  display: flex;
  align-items: center;
  gap: 6px;
}

.version-text {
  font-size: var(--fs-caption);
  color: var(--text-muted);
}

.version-github-btn {
  display: inline-flex;
  align-items: center;
  justify-content: center;
  width: 24px;
  height: 24px;
  padding: 0;
  border: none;
  background: transparent;
  color: var(--text-muted);
  cursor: pointer;
  border-radius: var(--radius-xs);
  transition: color var(--dur-state) var(--ease-out), background var(--dur-state) var(--ease-out);
}

.version-github-btn:hover {
  color: var(--text);
  background: var(--hover-surface);
}

.version-github-btn svg {
  width: 18px;
  height: 18px;
}

.settings-main {
  flex: 1;
  min-width: 0;
}

.settings-banner {
  position: sticky;
  top: 0;
  z-index: var(--z-sticky);
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 12px;
  padding: 7px 14px;
  margin-bottom: 12px;
  background: var(--warning-soft-bg);
  border: 1px solid var(--border);
  border-radius: var(--radius);
  box-shadow: var(--shadow-sticky);
}

.settings-banner-text {
  font-size: var(--fs-body);
  color: var(--text);
  line-height: 1.4;
}

.settings-banner-actions {
  display: flex;
  gap: 8px;
  flex-shrink: 0;
}

.settings-banner-actions .btn-primary,
.settings-banner-actions .btn-secondary {
  padding: 6px 14px;
  font-size: var(--fs-meta);
  white-space: nowrap;
}

.setting-actions {
  display: flex;
  gap: 8px;
  align-items: center;
  margin-top: 16px;
}
</style>
