<script setup lang="ts">
import { computed, ref, watch } from 'vue'
import { storeToRefs } from 'pinia'
import {
  type AutomationRule,
  type AutomationRuleInput,
  type AutomationRun,
} from '../api/automation'
import { t } from '../i18n'
import { formatDate, skillShortName } from '../utils'
import { confirmAction, extractErrorMessage } from '../services/feedback'
import { track } from '../composables/useUsageTracking'
import { useAutomationStore } from '../stores/automation'
import { useCatalogStore } from '../stores/catalog'
import { useUiStore } from '../stores/ui'
import { useAgentStore } from '../stores/agent'
import { useReleaseFilterStore } from '../stores/releaseFilter'
import EmptyState from './common/EmptyState.vue'
import ErrorBlock from './common/ErrorBlock.vue'
import AutomationRuleEditorModal from './automation/AutomationRuleEditorModal.vue'
import AutomationTestRunModal from './automation/AutomationTestRunModal.vue'

const props = defineProps<{ active: boolean }>()

const automation = useAutomationStore()
const catalog = useCatalogStore()
const ui = useUiStore()
const agentStore = useAgentStore()
const releaseFilter = useReleaseFilterStore()

const {
  settings,
  rules,
  rulesLoading,
  rulesError,
  runs,
  runsTotal,
  runsLoading,
  runsFilter,
  paused,
} = storeToRefs(automation)

const subtab = ref<'rules' | 'runs'>('rules')
const editingRule = ref<AutomationRule | null>(null)
const editorOpen = ref(false)
const testingRule = ref<AutomationRule | null>(null)

const skills = computed(() => catalog.agentConfig?.skills ?? [])
const agentEnabled = computed(() => catalog.agentEnabled)

watch(
  () => props.active,
  (isActive) => {
    if (!isActive) return
    void automation.loadRules()
    if (subtab.value === 'runs') {
      void automation.loadRuns()
    }
  },
  { immediate: true },
)

watch(subtab, (next) => {
  if (next === 'runs') {
    track('automation.view_runs')
    void automation.loadRuns({ offset: 0 })
  }
})

function openNewRule() {
  editingRule.value = null
  editorOpen.value = true
}

function openEditRule(rule: AutomationRule) {
  editingRule.value = rule
  editorOpen.value = true
}

async function handleSaveRule(payload: AutomationRuleInput) {
  try {
    if (editingRule.value) {
      await automation.editRule(editingRule.value.id, payload)
      track('automation.rule_edit')
      ui.showToast(t('automation.rule_updated'))
    } else {
      await automation.addRule(payload)
      track('automation.rule_create')
      ui.showToast(t('automation.rule_created'))
    }
    editorOpen.value = false
    editingRule.value = null
  } catch (e) {
    ui.showToast(extractErrorMessage(e))
  }
}

async function handleToggleRule(rule: AutomationRule) {
  try {
    await automation.toggleRule(rule.id, !rule.enabled)
    track('automation.rule_toggle')
  } catch (e) {
    ui.showToast(extractErrorMessage(e))
  }
}

async function handleDeleteRule(rule: AutomationRule) {
  const ok = await confirmAction(t('automation.delete_confirm', rule.name), {
    title: t('automation.delete_confirm_title'),
    kind: 'warning',
  })
  if (!ok) return
  try {
    await automation.removeRule(rule.id)
    track('automation.rule_delete')
    ui.showToast(t('automation.rule_deleted'))
  } catch (e) {
    ui.showToast(extractErrorMessage(e))
  }
}

async function handleTogglePaused() {
  const next = !paused.value
  try {
    await automation.togglePaused(next)
    track('automation.pause_toggle')
    ui.showToast(next ? t('automation.paused_toast') : t('automation.resumed_toast'))
  } catch (e) {
    ui.showToast(extractErrorMessage(e))
  }
}

async function handleTestRun(releaseId: number) {
  const rule = testingRule.value
  if (!rule) return
  try {
    const res = await automation.runTest(rule.id, releaseId)
    track('automation.test_run')
    testingRule.value = null
    ui.showToast(t('automation.test_started'))
    await agentStore.focusSessionByKey(res.session_key, {
      title: res.session_title,
      ruleId: rule.id,
      ruleName: rule.name,
    })
  } catch (e) {
    testingRule.value = null
    ui.showToast(extractErrorMessage(e))
  }
}

function openSession(sessionKey: string | null | undefined, ruleId?: number, ruleName?: string) {
  if (!sessionKey) return
  track('automation.open_session')
  void agentStore.focusSessionByKey(sessionKey, {
    ruleId: ruleId ?? null,
    ruleName: ruleName ?? null,
  })
}

function openRelease(releaseId: number | null) {
  if (!releaseId) return
  track('automation.open_release')
  releaseFilter.focusReleaseById(releaseId)
}

function describeWhen(rule: AutomationRule): string {
  const parts = [t('automation.trigger_release_detected')]
  const c = rule.conditions
  const sourceIds = c.source_ids ?? []
  const sourceTypes = c.source_types ?? []
  const videoKinds = c.video_kinds ?? []
  const versionBumps = c.version_bumps ?? []
  const titleKeywords = c.title_keywords ?? []
  if (sourceIds.length > 0) {
    parts.push(t('automation.scope_sources_count', String(sourceIds.length)))
  } else if (sourceTypes.length > 0) {
    parts.push(sourceTypes.join(' / '))
  } else {
    parts.push(t('automation.scope_all'))
  }
  if (videoKinds.length > 0) {
    parts.push(videoKinds.map((k) => t(`automation.video_kind_${k}`)).join('/'))
  }
  if (versionBumps.length > 0) {
    parts.push(versionBumps.join('/'))
  }
  if (c.min_importance) {
    parts.push(c.min_importance === '大' ? t('automation.importance_high') : t('automation.importance_mid'))
  }
  if (titleKeywords.length > 0) {
    parts.push(`"${titleKeywords.join(', ')}"`)
  }
  return parts.join(' · ')
}

function describeThen(rule: AutomationRule): string {
  const parts = [t('automation.action_run_agent')]
  if (rule.action_config.skill_path) {
    parts.push(t('automation.skill_label', skillShortName(rule.action_config.skill_path)))
  }
  parts.push(t('automation.session_per_trigger'))
  if (rule.action_config.notify_on_finish) {
    parts.push(t('automation.notify_enabled_tag'))
  }
  return parts.join(' · ')
}

function statusLabel(status: string): string {
  const key = `automation.status_${status}`
  const label = t(key)
  return label === key ? status : label
}

function triggerSourceLabel(src: string): string {
  const key = `automation.source_${src}`
  const label = t(key)
  return label === key ? src : label
}

function skipReasonLabel(reason: string | null): string {
  if (!reason) return ''
  const key = `automation.skip_${reason}`
  const label = t(key)
  return label === key ? reason : label
}

function onRunFilterChange(ruleIdStr: string, statusStr: string) {
  void automation.loadRuns({
    rule_id: ruleIdStr ? Number(ruleIdStr) : null,
    status: statusStr || null,
    offset: 0,
  })
}

function runStatusClass(run: AutomationRun | { status: string }): string {
  return `st-${run.status}`
}
</script>

<template>
  <section class="tab-content auto-tab">
    <AutomationRuleEditorModal
      v-if="editorOpen"
      :rule="editingRule"
      :sources="catalog.sources"
      :skills="skills"
      :default-settings="settings"
      :agent-enabled="agentEnabled"
      :active="props.active"
      @close="editorOpen = false"
      @save="handleSaveRule"
    />

    <template v-else>
    <div class="auto-toolbar">
      <div class="auto-subtabs">
        <button
          type="button"
          class="auto-subtab-btn"
          :class="{ active: subtab === 'rules' }"
          @click="subtab = 'rules'"
        >
          {{ t('automation.subtab_rules') }}
          <span class="auto-count-badge">{{ rules.length }}</span>
        </button>
        <button
          type="button"
          class="auto-subtab-btn"
          :class="{ active: subtab === 'runs' }"
          @click="subtab = 'runs'"
        >
          {{ t('automation.subtab_runs') }}
          <span v-if="runsTotal > 0" class="auto-count-badge">{{ runsTotal }}</span>
        </button>
      </div>

      <div class="auto-toolbar-actions">
        <button
          type="button"
          class="btn-secondary"
          :class="{ 'is-paused': paused }"
          @click="handleTogglePaused"
        >
          {{ paused ? t('automation.resume_all') : t('automation.pause_all') }}
        </button>
        <button type="button" class="btn-primary" @click="openNewRule">
          + {{ t('automation.new_rule') }}
        </button>
      </div>
    </div>

    <div v-if="!agentEnabled" class="auto-banner auto-banner-warn">
      <span>{{ t('automation.agent_disabled_banner') }}</span>
      <button type="button" class="btn-secondary" @click="ui.openSettingsSubtab('agent')">
        {{ t('automation.go_agent_settings') }}
      </button>
    </div>

    <div v-if="paused" class="auto-banner auto-banner-muted">
      <span>{{ t('automation.paused_banner') }}</span>
      <button type="button" class="btn-secondary" @click="handleTogglePaused">
        {{ t('automation.resume_all') }}
      </button>
    </div>

    <template v-if="subtab === 'rules'">
      <ErrorBlock
        v-if="rulesError"
        :message="rulesError"
        :retry-label="t('automation.refresh')"
        @retry="automation.loadRules()"
      />
      <EmptyState
        v-else-if="!rulesLoading && rules.length === 0"
        :title="t('automation.empty_rules')"
      />
      <div v-else class="auto-rule-list">
        <article
          v-for="rule in rules"
          :key="rule.id"
          class="auto-rule-card"
          :class="{ disabled: !rule.enabled }"
        >
          <div class="auto-rule-head">
            <label class="auto-switch" :title="rule.enabled ? t('automation.disable_rule') : t('automation.enable_rule')">
              <input type="checkbox" :checked="rule.enabled" @change="handleToggleRule(rule)" />
              <span class="auto-rule-name">{{ rule.name }}</span>
            </label>
            <div class="auto-rule-actions">
              <button
                type="button"
                class="btn-secondary auto-btn-sm"
                :disabled="!agentEnabled"
                @click="testingRule = rule"
              >{{ t('automation.test_run') }}</button>
              <button
                type="button"
                class="btn-secondary auto-btn-sm"
                @click="openEditRule(rule)"
              >{{ t('automation.edit') }}</button>
              <button
                type="button"
                class="btn-secondary auto-btn-sm auto-btn-danger"
                @click="handleDeleteRule(rule)"
              >{{ t('automation.delete') }}</button>
            </div>
          </div>

          <div class="auto-rule-desc">
            <div><span class="auto-desc-key">{{ t('automation.when_prefix') }}</span>{{ describeWhen(rule) }}</div>
            <div><span class="auto-desc-key">{{ t('automation.then_prefix') }}</span>{{ describeThen(rule) }}</div>
          </div>

          <div class="auto-rule-meta">
            <span>
              {{
                (rule.guards.max_runs_per_day ?? 0) > 0
                  ? t('automation.today_quota', String(rule.today_run_count), String(rule.guards.max_runs_per_day ?? 0))
                  : t('automation.today_runs', String(rule.today_run_count))
              }}
            </span>
            <span class="auto-meta-sep">·</span>
            <template v-if="rule.last_run">
              <span>{{ t('automation.last_triggered', formatDate(rule.last_run.created_at)) }}</span>
              <span class="auto-status-pill" :class="runStatusClass(rule.last_run)">
                {{ statusLabel(rule.last_run.status) }}
              </span>
              <button
                v-if="rule.last_run.session_key && rule.last_run.agent_run_id != null"
                type="button"
                class="auto-link-btn"
                @click="openSession(rule.last_run.session_key, rule.id, rule.name)"
              >{{ t('automation.view_session') }} ↗</button>
            </template>
            <span v-else>{{ t('automation.never_triggered') }}</span>
          </div>
        </article>
      </div>
    </template>

    <template v-else>
      <div class="auto-runs-filter">
        <select
          class="auto-filter-select"
          :value="runsFilter.rule_id ?? ''"
          @change="onRunFilterChange(($event.target as HTMLSelectElement).value, runsFilter.status ?? '')"
        >
          <option value="">{{ t('automation.filter_all_rules') }}</option>
          <option v-for="r in rules" :key="r.id" :value="r.id">{{ r.name }}</option>
        </select>

        <select
          class="auto-filter-select"
          :value="runsFilter.status ?? ''"
          @change="onRunFilterChange(runsFilter.rule_id ? String(runsFilter.rule_id) : '', ($event.target as HTMLSelectElement).value)"
        >
          <option value="">{{ t('automation.filter_all_status') }}</option>
          <option value="dispatched">{{ t('automation.status_dispatched') }}</option>
          <option value="success">{{ t('automation.status_success') }}</option>
          <option value="failed">{{ t('automation.status_failed') }}</option>
          <option value="timeout">{{ t('automation.status_timeout') }}</option>
          <option value="skipped">{{ t('automation.status_skipped') }}</option>
        </select>

        <button
          type="button"
          class="btn-secondary auto-btn-sm"
          :disabled="runsLoading"
          @click="automation.loadRuns()"
        >{{ t('automation.refresh') }}</button>
      </div>

      <EmptyState
        v-if="!runsLoading && runs.length === 0"
        :title="t('automation.empty_runs')"
      />

      <div v-else class="auto-runs-list">
        <div v-for="run in runs" :key="run.id" class="auto-run-row">
          <div class="auto-run-top">
            <span class="auto-status-pill" :class="runStatusClass(run)">{{ statusLabel(run.status) }}</span>
            <strong class="auto-run-rule">{{ run.rule_name_snapshot }}</strong>
            <span class="auto-run-source-tag">{{ triggerSourceLabel(run.trigger_source) }}</span>
            <span class="auto-run-time">{{ formatDate(run.created_at) }}</span>
          </div>
          <div class="auto-run-mid">
            <button
              v-if="run.release_id && run.release_title"
              type="button"
              class="auto-link-btn auto-run-release"
              :title="run.release_title"
              @click="openRelease(run.release_id)"
            >
              <span v-if="run.source_name" class="auto-run-src-name">{{ run.source_name }} · </span>
              {{ run.release_title }}
            </button>
            <span v-else class="auto-run-muted">{{ run.dedupe_key }}</span>

            <button
              v-if="run.session_key && run.agent_run_id != null"
              type="button"
              class="auto-link-btn"
              @click="openSession(run.session_key, run.rule_id, run.rule_name_snapshot)"
            >{{ t('automation.view_session') }} ↗</button>
          </div>
          <div v-if="run.skip_reason" class="auto-run-note">
            {{ skipReasonLabel(run.skip_reason) }}
          </div>
          <div v-else-if="run.error" class="auto-run-note auto-run-error">
            {{ run.error }}
          </div>
        </div>
      </div>
    </template>
    </template>

    <AutomationTestRunModal
      v-if="testingRule"
      :rule="testingRule"
      @close="testingRule = null"
      @run="handleTestRun"
    />
  </section>
</template>

<style scoped>
.auto-tab {
  display: flex;
  flex-direction: column;
  gap: 12px;
}

.auto-toolbar {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 12px;
  flex-wrap: wrap;
}

.auto-subtabs {
  display: inline-flex;
  gap: 4px;
  padding: 3px;
  border-radius: var(--radius);
  background: var(--bg-subtle);
  border: 1px solid var(--border);
}

.auto-subtab-btn {
  display: inline-flex;
  align-items: center;
  gap: 6px;
  padding: 5px 12px;
  border: none;
  border-radius: var(--radius-sm);
  background: transparent;
  color: var(--text-muted);
  font-size: var(--fs-meta);
  cursor: pointer;
}

.auto-subtab-btn.active {
  background: var(--bg);
  color: var(--text);
  font-weight: 600;
  box-shadow: 0 1px 2px rgba(0, 0, 0, 0.06);
}

.auto-count-badge {
  font-size: var(--fs-caption);
  padding: 0 6px;
  border-radius: var(--radius-pill);
  background: var(--bg-subtle);
  color: var(--text-muted);
}

.auto-toolbar-actions {
  display: flex;
  gap: 8px;
}

.auto-banner {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 12px;
  padding: 9px 14px;
  border-radius: var(--radius);
  border: 1px solid var(--border);
  font-size: var(--fs-meta);
}

.auto-banner-warn {
  background: var(--warning-soft-bg);
}

.auto-banner-muted {
  background: var(--bg-subtle);
}

.auto-rule-list {
  display: flex;
  flex-direction: column;
  gap: 10px;
}

.auto-rule-card {
  border: 1px solid var(--border);
  border-radius: var(--radius);
  background: var(--bg-subtle);
  padding: 12px 14px;
  display: flex;
  flex-direction: column;
  gap: 8px;
}

.auto-rule-card.disabled {
  opacity: 0.65;
}

.auto-rule-head {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 12px;
}

.auto-switch {
  display: inline-flex;
  align-items: center;
  gap: 8px;
  cursor: pointer;
  min-width: 0;
}

.auto-rule-name {
  font-size: var(--fs-body);
  font-weight: 600;
  color: var(--text);
}

.auto-rule-actions {
  display: flex;
  gap: 6px;
  flex-shrink: 0;
}

.auto-btn-sm {
  padding: 4px 10px;
  font-size: var(--fs-caption);
}

.auto-btn-danger:hover {
  color: var(--danger, #dc2626);
  border-color: var(--danger, #dc2626);
}

.auto-rule-desc {
  display: flex;
  flex-direction: column;
  gap: 3px;
  font-size: var(--fs-meta);
  color: var(--text);
}

.auto-desc-key {
  color: var(--text-muted);
}

.auto-rule-meta {
  display: flex;
  align-items: center;
  flex-wrap: wrap;
  gap: 6px;
  font-size: var(--fs-caption);
  color: var(--text-muted);
}

.auto-meta-sep {
  opacity: 0.5;
}

.auto-status-pill {
  display: inline-flex;
  align-items: center;
  padding: 1px 7px;
  border-radius: var(--radius-pill);
  font-size: var(--fs-caption);
  font-weight: 600;
  background: var(--bg);
  color: var(--text-muted);
}

.auto-status-pill.st-success {
  background: rgba(34, 197, 94, 0.14);
  color: #16a34a;
}

.auto-status-pill.st-dispatched {
  background: rgba(59, 130, 246, 0.14);
  color: var(--accent);
}

.auto-status-pill.st-failed,
.auto-status-pill.st-timeout {
  background: rgba(239, 68, 68, 0.14);
  color: #dc2626;
}

.auto-status-pill.st-skipped {
  background: var(--warning-soft-bg);
  color: var(--warning);
}

.auto-link-btn {
  background: transparent;
  border: none;
  padding: 0;
  color: var(--accent);
  font-size: var(--fs-caption);
  cursor: pointer;
}

.auto-link-btn:hover {
  text-decoration: underline;
}

.auto-runs-filter {
  display: flex;
  align-items: center;
  gap: 8px;
  flex-wrap: wrap;
}

.auto-filter-select {
  padding: 5px 10px;
  font-size: var(--fs-meta);
  background: var(--bg);
  color: var(--text);
  border: 1px solid var(--border);
  border-radius: var(--radius-sm);
}

.auto-runs-list {
  display: flex;
  flex-direction: column;
  gap: 8px;
}

.auto-run-row {
  border: 1px solid var(--border);
  border-radius: var(--radius-sm);
  background: var(--bg-subtle);
  padding: 10px 12px;
  display: flex;
  flex-direction: column;
  gap: 5px;
}

.auto-run-top {
  display: flex;
  align-items: center;
  gap: 8px;
  font-size: var(--fs-meta);
}

.auto-run-rule {
  font-weight: 600;
}

.auto-run-source-tag {
  font-size: var(--fs-caption);
  padding: 1px 6px;
  border-radius: var(--radius-xs);
  background: var(--bg);
  color: var(--text-muted);
}

.auto-run-time {
  margin-left: auto;
  font-size: var(--fs-caption);
  color: var(--text-muted);
}

.auto-run-mid {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 10px;
}

.auto-run-release {
  text-align: left;
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
  max-width: 75%;
}

.auto-run-src-name,
.auto-run-muted {
  color: var(--text-muted);
  font-size: var(--fs-caption);
}

.auto-run-note {
  font-size: var(--fs-caption);
  color: var(--text-muted);
}

.auto-run-error {
  color: var(--danger, #dc2626);
}
</style>
