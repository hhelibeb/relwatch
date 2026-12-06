<script setup lang="ts">
import { computed, nextTick, onMounted, ref, type Ref } from 'vue'
import BaseModal from '../ui/BaseModal.vue'
import AppIcon from '../ui/AppIcon.vue'
import {
  ACTION_RUN_AGENT,
  AUTOMATION_MAX_AGE_HOURS_LIMIT,
  AUTOMATION_MAX_COOLDOWN_MINUTES_LIMIT,
  AUTOMATION_MAX_RUNS_PER_DAY_LIMIT,
  defaultGuardsFromSettings,
  previewAutomationRule,
  SESSION_STRATEGY_PER_TRIGGER,
  TRIGGER_RELEASE_DETECTED,
  type AutomationPreviewResult,
  type AutomationRule,
  type AutomationRuleInput,
  type AutomationSettings,
} from '../../api/automation'
import {
  getAgentAvailableModels,
  type AgentModelRef,
  type RpcAvailableModel,
} from '../../api/agent'
import { sourceDisplayName, type Source } from '../../api/sources'
import { t } from '../../i18n'
import { formatDate, skillShortName } from '../../utils'
import { extractErrorMessage } from '../../services/feedback'

const props = defineProps<{
  rule: AutomationRule | null
  sources: Source[]
  skills: string[]
  defaultSettings: AutomationSettings
  agentEnabled: boolean
}>()

const emit = defineEmits<{
  close: []
  save: [payload: AutomationRuleInput]
}>()

const SOURCE_TYPE_OPTIONS = [
  { value: 'github', label: 'GitHub' },
  { value: 'huggingface', label: 'HuggingFace' },
  { value: 'youtube', label: 'YouTube' },
  { value: 'bilibili', label: 'Bilibili' },
] as const

const VERSION_BUMP_OPTIONS = ['major', 'minor', 'patch'] as const

type ScopeMode = 'all' | 'types' | 'sources'

function initialScopeMode(): ScopeMode {
  if (!props.rule) return 'all'
  if ((props.rule.conditions.source_ids?.length ?? 0) > 0) return 'sources'
  if ((props.rule.conditions.source_types?.length ?? 0) > 0) return 'types'
  return 'all'
}

const name = ref(props.rule?.name ?? '')
const enabled = ref(props.rule?.enabled ?? true)
const scopeMode = ref<ScopeMode>(initialScopeMode())
const selectedTypes = ref<string[]>([...(props.rule?.conditions.source_types ?? [])])
const selectedSourceIds = ref<number[]>([...(props.rule?.conditions.source_ids ?? [])])
const sourceSearch = ref('')

const videoKinds = ref<string[]>([...(props.rule?.conditions.video_kinds ?? [])])
const excludePrerelease = ref(props.rule?.conditions.exclude_prerelease ?? false)
const versionBumps = ref<string[]>([...(props.rule?.conditions.version_bumps ?? [])])
const minImportance = ref<string>(props.rule?.conditions.min_importance ?? '')
const titleKeywordsText = ref((props.rule?.conditions.title_keywords ?? []).join(', '))
const excludeKeywordsText = ref((props.rule?.conditions.exclude_keywords ?? []).join(', '))
const preservedHfPipelineTags = [...(props.rule?.conditions.hf_pipeline_tags ?? [])]

const skillPath = ref<string>(props.rule?.action_config.skill_path ?? '')
const instruction = ref(props.rule?.action_config.instruction ?? '')
const selectedModelKey = ref<string>(
  props.rule?.action_config.model
    ? `${props.rule.action_config.model.provider}\u0000${props.rule.action_config.model.model_id}`
    : '',
)
const notifyOnFinish = ref(props.rule?.action_config.notify_on_finish ?? true)
const notifyOnlyOnFailure = ref(props.rule?.action_config.notify_only_on_failure ?? false)

const initialGuards = props.rule
  ? { ...props.rule.guards }
  : defaultGuardsFromSettings(props.defaultSettings)

const guardsExpanded = ref(false)
const filtersExpanded = ref(hasInitialFilters())
const skipInitialSync = ref<boolean>(initialGuards.skip_initial_sync ?? true)
const onlyLatestPerPoll = ref<boolean>(initialGuards.only_latest_per_poll ?? true)
const maxAgeHours = ref<number>(initialGuards.max_age_hours ?? 72)
const cooldownMinutes = ref<number>(initialGuards.cooldown_minutes ?? 0)
const maxRunsPerDay = ref<number>(initialGuards.max_runs_per_day ?? 10)

const availableModels = ref<RpcAvailableModel[]>([])
const previewLoading = ref(false)
const previewError = ref<string | null>(null)
const previewResult = ref<AutomationPreviewResult | null>(null)
const formError = ref<string | null>(null)
const previewBoxRef = ref<HTMLElement | null>(null)
const formErrorRef = ref<HTMLElement | null>(null)

function hasInitialFilters(): boolean {
  if (!props.rule) return false
  const c = props.rule.conditions
  return (
    (c.video_kinds?.length ?? 0) > 0 ||
    Boolean(c.exclude_prerelease) ||
    (c.version_bumps?.length ?? 0) > 0 ||
    Boolean(c.min_importance) ||
    (c.title_keywords?.length ?? 0) > 0 ||
    (c.exclude_keywords?.length ?? 0) > 0
  )
}

function scrollIntoViewNextTick(elRef: Ref<HTMLElement | null>) {
  void nextTick(() => {
    elRef.value?.scrollIntoView?.({ behavior: 'smooth', block: 'nearest' })
  })
}

const effectiveSourceTypes = computed<Set<string>>(() => {
  if (scopeMode.value === 'types') {
    return new Set(selectedTypes.value)
  }
  if (scopeMode.value === 'sources') {
    const idSet = new Set(selectedSourceIds.value)
    return new Set(props.sources.filter((s) => idSet.has(s.id)).map((s) => s.source_type))
  }
  return new Set(['github', 'huggingface', 'youtube', 'bilibili'])
})

const showVideoFilter = computed(
  () => effectiveSourceTypes.value.has('youtube') || effectiveSourceTypes.value.has('bilibili'),
)
const showGithubFilter = computed(() => effectiveSourceTypes.value.has('github'))
const showImportanceFilter = computed(
  () => effectiveSourceTypes.value.has('github') || effectiveSourceTypes.value.has('huggingface'),
)

const filteredSources = computed(() => {
  const q = sourceSearch.value.trim().toLowerCase()
  if (!q) return props.sources
  return props.sources.filter((s) => {
    const label = sourceDisplayName(s).toLowerCase()
    return label.includes(q) || s.source_type.toLowerCase().includes(q)
  })
})

const filtersSummary = computed(() => {
  const parts: string[] = []
  if (showVideoFilter.value && videoKinds.value.length > 0) {
    parts.push(videoKinds.value.map((k) => t(`automation.video_kind_${k}`)).join('/'))
  }
  if (showGithubFilter.value && excludePrerelease.value) {
    parts.push(t('automation.filters_exclude_prerelease_short'))
  }
  if (showGithubFilter.value && versionBumps.value.length > 0) {
    parts.push(versionBumps.value.join('/'))
  }
  if (showImportanceFilter.value && minImportance.value) {
    parts.push(minImportance.value === '大' ? t('automation.importance_high') : t('automation.importance_mid'))
  }
  const titleKw = splitKeywords(titleKeywordsText.value)
  if (titleKw.length > 0) {
    parts.push(t('automation.filters_keywords_count', String(titleKw.length)))
  }
  const excludeKw = splitKeywords(excludeKeywordsText.value)
  if (excludeKw.length > 0) {
    parts.push(t('automation.filters_exclude_keywords_count', String(excludeKw.length)))
  }
  return parts.length > 0 ? parts.join(' · ') : t('automation.filters_none')
})

const guardsSummary = computed(() => {
  const yes = t('automation.yes')
  const no = t('automation.no')
  const unlimited = t('automation.unlimited')
  return t(
    'automation.guards_summary',
    skipInitialSync.value ? yes : no,
    onlyLatestPerPoll.value ? yes : no,
    maxAgeHours.value > 0 ? String(maxAgeHours.value) : unlimited,
    maxRunsPerDay.value > 0 ? String(maxRunsPerDay.value) : unlimited,
  )
})

function toggleStringItem(list: string[], value: string) {
  const idx = list.indexOf(value)
  if (idx >= 0) list.splice(idx, 1)
  else list.push(value)
}

function toggleSourceId(id: number) {
  const idx = selectedSourceIds.value.indexOf(id)
  if (idx >= 0) selectedSourceIds.value.splice(idx, 1)
  else selectedSourceIds.value.push(id)
}

function splitKeywords(raw: string): string[] {
  return raw
    .split(/[,，\n]/)
    .map((s) => s.trim())
    .filter(Boolean)
}

function parseSelectedModel(): AgentModelRef | null {
  if (!selectedModelKey.value) return null
  const [provider, model_id] = selectedModelKey.value.split('\u0000')
  if (!provider || !model_id) return null
  return { provider, model_id }
}

function clamp(v: number, min: number, max: number, fallback: number): number {
  if (!Number.isFinite(v)) return fallback
  return Math.min(max, Math.max(min, Math.floor(v)))
}

function validateScope(): string | null {
  if (scopeMode.value === 'types' && selectedTypes.value.length === 0) {
    return t('err.automation.empty_source_types')
  }
  if (scopeMode.value === 'sources' && selectedSourceIds.value.length === 0) {
    return t('err.automation.empty_source_ids')
  }
  return null
}

function buildPayload(): AutomationRuleInput {
  return {
    name: name.value.trim(),
    enabled: enabled.value,
    trigger_type: TRIGGER_RELEASE_DETECTED,
    conditions: {
      source_types: scopeMode.value === 'types' ? [...selectedTypes.value] : [],
      source_ids: scopeMode.value === 'sources' ? [...selectedSourceIds.value] : [],
      title_keywords: splitKeywords(titleKeywordsText.value),
      exclude_keywords: splitKeywords(excludeKeywordsText.value),
      exclude_prerelease: showGithubFilter.value ? excludePrerelease.value : false,
      version_bumps: showGithubFilter.value ? [...versionBumps.value] : [],
      video_kinds: showVideoFilter.value ? [...videoKinds.value] : [],
      min_importance: showImportanceFilter.value && minImportance.value ? minImportance.value : null,
      hf_pipeline_tags: effectiveSourceTypes.value.has('huggingface')
        ? [...preservedHfPipelineTags]
        : [],
    },
    action_type: ACTION_RUN_AGENT,
    action_config: {
      skill_path: skillPath.value || null,
      instruction: instruction.value.trim(),
      model: parseSelectedModel(),
      session_strategy: SESSION_STRATEGY_PER_TRIGGER,
      notify_on_finish: notifyOnFinish.value,
      notify_only_on_failure: notifyOnFinish.value ? notifyOnlyOnFailure.value : false,
    },
    guards: {
      skip_initial_sync: skipInitialSync.value,
      only_latest_per_poll: onlyLatestPerPoll.value,
      max_age_hours: clamp(maxAgeHours.value, 0, AUTOMATION_MAX_AGE_HOURS_LIMIT, 72),
      cooldown_minutes: clamp(cooldownMinutes.value, 0, AUTOMATION_MAX_COOLDOWN_MINUTES_LIMIT, 0),
      max_runs_per_day: clamp(maxRunsPerDay.value, 0, AUTOMATION_MAX_RUNS_PER_DAY_LIMIT, 10),
    },
  }
}

async function handlePreview() {
  formError.value = null
  previewError.value = null
  const scopeErr = validateScope()
  if (scopeErr) {
    previewResult.value = null
    previewError.value = scopeErr
    scrollIntoViewNextTick(previewBoxRef)
    return
  }
  const payload = buildPayload()
  if (!payload.name) payload.name = 'preview'
  if (!payload.action_config.instruction) payload.action_config.instruction = 'preview'
  previewLoading.value = true
  try {
    previewResult.value = await previewAutomationRule(payload, props.rule?.id ?? null)
  } catch (e) {
    previewError.value = extractErrorMessage(e)
  } finally {
    previewLoading.value = false
    scrollIntoViewNextTick(previewBoxRef)
  }
}

function handleSubmit() {
  formError.value = null
  const scopeErr = validateScope()
  if (scopeErr) {
    formError.value = scopeErr
    scrollIntoViewNextTick(formErrorRef)
    return
  }
  const payload = buildPayload()
  if (!payload.name) {
    formError.value = t('err.automation.empty_name')
    scrollIntoViewNextTick(formErrorRef)
    return
  }
  if (!payload.action_config.instruction) {
    formError.value = t('err.automation.empty_instruction')
    scrollIntoViewNextTick(formErrorRef)
    return
  }
  emit('save', payload)
}

function skipReasonLabel(reason: string): string {
  const key = `automation.skip_${reason}`
  const translated = t(key)
  return translated === key ? reason : translated
}

onMounted(async () => {
  if (!props.agentEnabled) return
  try {
    const info = await getAgentAvailableModels()
    availableModels.value = info.models
  } catch {
    availableModels.value = []
  }
})
</script>

<template>
  <BaseModal
    modal-class="auto-editor-modal"
    :aria-label="rule ? t('automation.editor_title_edit') : t('automation.editor_title_new')"
    @close="emit('close')"
  >
    <div class="auto-modal-header">
      <h3>{{ rule ? t('automation.editor_title_edit') : t('automation.editor_title_new') }}</h3>
      <button type="button" class="auto-close-btn" :title="t('automation.cancel')" @click="emit('close')">
        <AppIcon name="close-icon" :size="14" />
      </button>
    </div>

    <div class="auto-modal-body">
      <div class="auto-field-row">
        <div class="auto-field-head">
          <label class="auto-label" for="auto-rule-name-input">{{ t('automation.field_name') }}</label>
          <label class="auto-check-row auto-check-compact">
            <input v-model="enabled" type="checkbox" />
            <span>{{ t('automation.field_enabled') }}</span>
          </label>
        </div>
        <input
          id="auto-rule-name-input"
          v-model="name"
          type="text"
          class="auto-input"
          :placeholder="t('automation.field_name_placeholder')"
        />
      </div>

      <section class="auto-section">
        <div class="auto-section-head">
          <span class="auto-section-title">{{ t('automation.section_when') }}</span>
          <span class="auto-section-tag" :title="t('automation.field_trigger')">
            {{ t('automation.trigger_release_detected') }}
          </span>
        </div>

        <div class="auto-inline-field">
          <span class="auto-label">{{ t('automation.field_scope') }}</span>
          <div class="auto-seg-group">
            <button
              type="button"
              class="auto-seg-btn"
              :class="{ active: scopeMode === 'all' }"
              @click="scopeMode = 'all'"
            >{{ t('automation.scope_mode_all') }}</button>
            <button
              type="button"
              class="auto-seg-btn"
              :class="{ active: scopeMode === 'types' }"
              @click="scopeMode = 'types'"
            >{{ t('automation.scope_mode_types') }}</button>
            <button
              type="button"
              class="auto-seg-btn"
              :class="{ active: scopeMode === 'sources' }"
              @click="scopeMode = 'sources'"
            >{{ t('automation.scope_mode_sources') }}</button>
          </div>
        </div>

        <div v-if="scopeMode === 'types'" class="auto-chip-group">
          <button
            v-for="opt in SOURCE_TYPE_OPTIONS"
            :key="opt.value"
            type="button"
            class="auto-chip"
            :class="{ active: selectedTypes.includes(opt.value) }"
            @click="toggleStringItem(selectedTypes, opt.value)"
          >{{ opt.label }}</button>
        </div>

        <div v-if="scopeMode === 'sources'" class="auto-source-picker">
          <input
            v-model="sourceSearch"
            type="search"
            class="auto-input auto-input-sm"
            :placeholder="t('automation.source_search_placeholder')"
          />
          <div class="auto-source-list">
            <label
              v-for="s in filteredSources"
              :key="s.id"
              class="auto-source-opt"
            >
              <input
                type="checkbox"
                :checked="selectedSourceIds.includes(s.id)"
                @change="toggleSourceId(s.id)"
              />
              <span class="auto-source-type-tag">{{ s.source_type }}</span>
              <span class="auto-source-label">{{ sourceDisplayName(s) }}</span>
            </label>
          </div>
        </div>

        <div class="auto-subfold">
          <button
            type="button"
            class="auto-fold-toggle auto-filters-toggle"
            :aria-expanded="filtersExpanded"
            @click="filtersExpanded = !filtersExpanded"
          >
            <span class="auto-fold-title">{{ t('automation.section_filters') }}</span>
            <span class="auto-fold-summary">{{ filtersSummary }}</span>
            <AppIcon :name="filtersExpanded ? 'chevron-down-icon' : 'chevron-right-icon'" :size="12" />
          </button>

          <div v-if="filtersExpanded" class="auto-fold-body">
            <div v-if="showVideoFilter" class="auto-inline-field">
              <span class="auto-label">{{ t('automation.field_video_kinds') }}</span>
              <div class="auto-chip-group">
                <button
                  type="button"
                  class="auto-chip"
                  :class="{ active: videoKinds.includes('video') }"
                  @click="toggleStringItem(videoKinds, 'video')"
                >{{ t('automation.video_kind_video') }}</button>
                <button
                  type="button"
                  class="auto-chip"
                  :class="{ active: videoKinds.includes('live') }"
                  @click="toggleStringItem(videoKinds, 'live')"
                >{{ t('automation.video_kind_live') }}</button>
              </div>
            </div>

            <template v-if="showGithubFilter">
              <div class="auto-inline-field auto-inline-wrap">
                <span class="auto-label">{{ t('automation.field_version_bumps') }}</span>
                <div class="auto-chip-group">
                  <button
                    v-for="bump in VERSION_BUMP_OPTIONS"
                    :key="bump"
                    type="button"
                    class="auto-chip"
                    :class="{ active: versionBumps.includes(bump) }"
                    @click="toggleStringItem(versionBumps, bump)"
                  >{{ bump }}</button>
                </div>
                <label class="auto-check-row auto-check-compact">
                  <input v-model="excludePrerelease" type="checkbox" />
                  <span>{{ t('automation.field_exclude_prerelease') }}</span>
                </label>
              </div>
            </template>

            <div v-if="showImportanceFilter" class="auto-field-row">
              <div class="auto-field-head">
                <label class="auto-label">{{ t('automation.field_min_importance') }}</label>
                <span class="auto-hint">{{ t('automation.importance_hint') }}</span>
              </div>
              <select v-model="minImportance" class="select-input auto-select">
                <option value="">{{ t('automation.importance_any') }}</option>
                <option value="中">{{ t('automation.importance_mid') }}</option>
                <option value="大">{{ t('automation.importance_high') }}</option>
              </select>
            </div>

            <div class="auto-field-grid">
              <div class="auto-field-row">
                <label class="auto-label">{{ t('automation.field_title_keywords') }}</label>
                <input
                  v-model="titleKeywordsText"
                  type="text"
                  class="auto-input"
                  :placeholder="t('automation.keywords_placeholder')"
                />
              </div>
              <div class="auto-field-row">
                <label class="auto-label">{{ t('automation.field_exclude_keywords') }}</label>
                <input
                  v-model="excludeKeywordsText"
                  type="text"
                  class="auto-input"
                  :placeholder="t('automation.keywords_placeholder')"
                />
              </div>
            </div>
          </div>
        </div>
      </section>

      <section class="auto-section">
        <div class="auto-section-head">
          <span class="auto-section-title">{{ t('automation.section_then') }}</span>
          <span class="auto-section-tag" :title="t('automation.field_session_strategy')">
            {{ t('automation.session_per_trigger') }}
          </span>
        </div>

        <div class="auto-field-grid">
          <div class="auto-field-row">
            <label class="auto-label">{{ t('automation.field_skill') }}</label>
            <select v-model="skillPath" class="select-input auto-select">
              <option value="">{{ t('automation.skill_none') }}</option>
              <option v-for="sp in skills" :key="sp" :value="sp">{{ skillShortName(sp) }}</option>
            </select>
          </div>
          <div class="auto-field-row">
            <label class="auto-label">{{ t('automation.field_model') }}</label>
            <select v-model="selectedModelKey" class="select-input auto-select">
              <option value="">{{ t('automation.model_default') }}</option>
              <option
                v-for="m in availableModels"
                :key="`${m.provider}-${m.id}`"
                :value="`${m.provider}\u0000${m.id}`"
              >{{ m.name || m.id }} ({{ m.provider }})</option>
            </select>
          </div>
        </div>

        <div class="auto-field-row">
          <label class="auto-label">{{ t('automation.field_instruction') }}</label>
          <textarea
            v-model="instruction"
            rows="3"
            class="auto-textarea"
            :placeholder="t('automation.instruction_placeholder')"
          ></textarea>
          <span class="auto-hint">{{ t('automation.instruction_security_hint') }}</span>
        </div>

        <div class="auto-notify-row">
          <label class="auto-check-row">
            <input v-model="notifyOnFinish" type="checkbox" />
            <span>{{ t('automation.field_notify_on_finish') }}</span>
          </label>
          <label v-if="notifyOnFinish" class="auto-check-row auto-check-sub">
            <input v-model="notifyOnlyOnFailure" type="checkbox" />
            <span>{{ t('automation.field_notify_only_failure') }}</span>
          </label>
        </div>
      </section>

      <section class="auto-section auto-section-guards">
        <button
          type="button"
          class="auto-fold-toggle auto-guards-toggle"
          :aria-expanded="guardsExpanded"
          @click="guardsExpanded = !guardsExpanded"
        >
          <span class="auto-section-title">{{ t('automation.section_guards') }}</span>
          <span class="auto-fold-summary">{{ guardsSummary }}</span>
          <AppIcon :name="guardsExpanded ? 'chevron-down-icon' : 'chevron-right-icon'" :size="12" />
        </button>

        <div v-if="guardsExpanded" class="auto-fold-body">
          <label class="auto-check-row">
            <input v-model="skipInitialSync" type="checkbox" />
            <span>{{ t('automation.guard_skip_initial') }}</span>
          </label>
          <label class="auto-check-row">
            <input v-model="onlyLatestPerPoll" type="checkbox" />
            <span>{{ t('automation.guard_only_latest') }}</span>
          </label>
          <div class="auto-guards-nums">
            <label class="auto-field-row">
              <span class="auto-label">{{ t('automation.guard_max_age_hours') }}</span>
              <input
                v-model.number="maxAgeHours"
                type="number"
                min="0"
                :max="AUTOMATION_MAX_AGE_HOURS_LIMIT"
                class="auto-input"
              />
            </label>
            <label class="auto-field-row">
              <span class="auto-label">{{ t('automation.guard_cooldown_minutes') }}</span>
              <input
                v-model.number="cooldownMinutes"
                type="number"
                min="0"
                :max="AUTOMATION_MAX_COOLDOWN_MINUTES_LIMIT"
                class="auto-input"
              />
            </label>
            <label class="auto-field-row">
              <span class="auto-label">{{ t('automation.guard_max_runs_per_day') }}</span>
              <input
                v-model.number="maxRunsPerDay"
                type="number"
                min="0"
                :max="AUTOMATION_MAX_RUNS_PER_DAY_LIMIT"
                class="auto-input"
              />
            </label>
          </div>
        </div>
      </section>

      <section v-if="previewResult || previewError" ref="previewBoxRef" class="auto-preview-box">
        <div v-if="previewError" class="auto-error-text">{{ previewError }}</div>
        <template v-else-if="previewResult">
          <div class="auto-preview-summary">
            {{ t('automation.preview_summary', String(previewResult.total_checked), String(previewResult.matched_count)) }}
          </div>
          <div v-if="previewResult.items.length === 0" class="auto-hint">
            {{ t('automation.preview_empty') }}
          </div>
          <ul v-else class="auto-preview-list">
            <li
              v-for="item in previewResult.items.slice(0, 12)"
              :key="item.release_id"
              class="auto-preview-item"
              :class="{ matched: item.matched && !item.would_skip_reason, skipped: item.matched && !!item.would_skip_reason }"
            >
              <span class="auto-preview-badge">
                {{
                  !item.matched
                    ? t('automation.preview_unmatched')
                    : item.would_skip_reason
                      ? t('automation.preview_skipped', skipReasonLabel(item.would_skip_reason))
                      : t('automation.preview_matched')
                }}
              </span>
              <span class="auto-preview-src">{{ item.source_name }}</span>
              <span class="auto-preview-title" :title="item.release_name">{{ item.release_name }}</span>
              <span class="auto-preview-time">{{ formatDate(item.published_at) }}</span>
            </li>
          </ul>
        </template>
      </section>

      <div v-if="formError" ref="formErrorRef" class="auto-error-text">{{ formError }}</div>
    </div>

    <div class="auto-modal-footer">
      <button
        type="button"
        class="btn-secondary"
        :disabled="previewLoading"
        @click="handlePreview"
      >
        {{ previewLoading ? t('automation.preview_loading') : t('automation.preview_btn') }}
      </button>
      <div class="auto-modal-footer-right">
        <button type="button" class="btn-secondary" @click="emit('close')">{{ t('automation.cancel') }}</button>
        <button type="button" class="btn-primary" @click="handleSubmit">{{ t('settings.save') }}</button>
      </div>
    </div>
  </BaseModal>
</template>

<style scoped>
:global(.auto-editor-modal) {
  width: min(620px, 100%);
  max-height: calc(100vh - 48px);
}

.auto-modal-header {
  display: flex;
  align-items: center;
  justify-content: space-between;
  flex-shrink: 0;
  padding: 12px 16px;
  border-bottom: 1px solid var(--border);
}

.auto-modal-header h3 {
  margin: 0;
  font-size: var(--fs-title);
  font-weight: 600;
}

.auto-close-btn {
  display: inline-flex;
  align-items: center;
  justify-content: center;
  width: 26px;
  height: 26px;
  background: transparent;
  border: none;
  color: var(--text-muted);
  cursor: pointer;
  padding: 0;
  border-radius: var(--radius-sm);
}

.auto-close-btn:hover {
  background: var(--hover-surface);
  color: var(--text);
}

.auto-modal-body {
  flex: 1;
  min-height: 0;
  padding: 12px 16px;
  overflow-y: auto;
  display: flex;
  flex-direction: column;
  gap: 10px;
}

.auto-section {
  border: 1px solid var(--border);
  border-radius: var(--radius);
  padding: 10px 12px;
  background: var(--bg-subtle);
  display: flex;
  flex-direction: column;
  gap: 8px;
}

.auto-section-head {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 8px;
}

.auto-section-title {
  font-size: var(--fs-meta);
  font-weight: 600;
  color: var(--text);
}

.auto-section-tag {
  padding: 1px 8px;
  border-radius: var(--radius-pill);
  background: var(--surface);
  border: 1px solid var(--border);
  font-size: var(--fs-caption);
  color: var(--text-muted);
  white-space: nowrap;
}

.auto-field-row {
  display: flex;
  flex-direction: column;
  gap: 4px;
  min-width: 0;
}

.auto-field-head {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 8px;
  flex-wrap: wrap;
}

.auto-inline-field {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 10px;
}

.auto-inline-wrap {
  flex-wrap: wrap;
  justify-content: flex-start;
}

.auto-field-grid {
  display: grid;
  grid-template-columns: 1fr 1fr;
  gap: 10px;
}

.auto-label {
  font-size: var(--fs-caption);
  color: var(--text-muted);
  flex-shrink: 0;
}

.auto-input,
.auto-textarea {
  width: 100%;
  box-sizing: border-box;
  padding: 6px 10px;
  font-size: var(--fs-body);
  color: var(--text);
  background: var(--input-bg);
  border: 1px solid var(--border);
  border-radius: var(--radius-sm);
  outline: none;
  transition: border-color var(--dur-state) var(--ease-out), box-shadow var(--dur-state) var(--ease-out);
}

.auto-input:focus,
.auto-textarea:focus {
  border-color: var(--primary);
  box-shadow: var(--focus-ring);
}

.auto-select {
  width: 100%;
  box-sizing: border-box;
}

.auto-textarea {
  resize: vertical;
  font-family: inherit;
  line-height: 1.45;
}

.auto-hint {
  font-size: var(--fs-caption);
  color: var(--text-muted);
}

.auto-check-row {
  display: inline-flex;
  align-items: center;
  gap: 6px;
  font-size: var(--fs-body);
  cursor: pointer;
}

.auto-check-compact {
  font-size: var(--fs-meta);
  color: var(--text-secondary);
}

.auto-notify-row {
  display: flex;
  align-items: center;
  flex-wrap: wrap;
  gap: 8px 16px;
}

.auto-check-sub {
  color: var(--text-secondary);
}

.auto-seg-group {
  display: inline-flex;
  gap: 4px;
  flex-wrap: wrap;
}

.auto-seg-btn {
  padding: 4px 10px;
  border: 1px solid var(--border);
  border-radius: var(--radius-sm);
  background: var(--surface);
  color: var(--text-muted);
  font-size: var(--fs-meta);
  cursor: pointer;
}

.auto-seg-btn:hover:not(.active) {
  background: var(--hover-surface);
  color: var(--text);
}

.auto-seg-btn.active {
  background: var(--primary);
  border-color: var(--primary);
  color: var(--on-primary);
}

.auto-chip-group {
  display: flex;
  flex-wrap: wrap;
  gap: 6px;
}

.auto-chip {
  padding: 3px 10px;
  border: 1px solid var(--border);
  border-radius: var(--radius-pill);
  background: var(--surface);
  color: var(--text-muted);
  font-size: var(--fs-caption);
  cursor: pointer;
}

.auto-chip:hover:not(.active) {
  background: var(--hover-surface);
  color: var(--text);
}

.auto-chip.active {
  border-color: var(--primary-soft-border);
  background: var(--primary-soft-bg);
  color: var(--primary-soft-text);
  font-weight: 600;
}

.auto-source-picker {
  display: flex;
  flex-direction: column;
  gap: 6px;
}

.auto-source-list {
  max-height: 132px;
  overflow-y: auto;
  border: 1px solid var(--border);
  border-radius: var(--radius-sm);
  background: var(--surface);
  padding: 4px 6px;
  display: flex;
  flex-direction: column;
  gap: 2px;
}

.auto-source-opt {
  display: flex;
  align-items: center;
  gap: 8px;
  padding: 4px 6px;
  border-radius: var(--radius-xs);
  cursor: pointer;
  font-size: var(--fs-meta);
}

.auto-source-opt:hover {
  background: var(--hover-surface);
}

.auto-source-type-tag {
  font-size: var(--fs-caption);
  padding: 1px 5px;
  border-radius: var(--radius-xs);
  background: var(--bg-subtle);
  color: var(--text-muted);
  text-transform: uppercase;
}

.auto-source-label {
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
}

.auto-subfold {
  border-top: 1px dashed var(--border);
  padding-top: 8px;
  display: flex;
  flex-direction: column;
  gap: 8px;
}

.auto-fold-toggle {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 8px;
  width: 100%;
  background: transparent;
  border: none;
  padding: 0;
  cursor: pointer;
  text-align: left;
  color: var(--text);
}

.auto-fold-title {
  font-size: var(--fs-meta);
  font-weight: 500;
  color: var(--text-secondary);
  flex-shrink: 0;
}

.auto-fold-summary {
  flex: 1;
  min-width: 0;
  font-size: var(--fs-caption);
  color: var(--text-muted);
  text-align: right;
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
}

.auto-fold-body {
  display: flex;
  flex-direction: column;
  gap: 8px;
  padding-top: 6px;
  border-top: 1px dashed var(--border);
}

.auto-subfold .auto-fold-body {
  border-top: none;
  padding-top: 2px;
}

.auto-guards-nums {
  display: grid;
  grid-template-columns: repeat(3, 1fr);
  gap: 8px;
  /* 三列标签折行数不同，顶对齐会让输入框高低错落，改为底对齐 */
  align-items: end;
}

.auto-preview-box {
  border: 1px solid var(--border);
  border-radius: var(--radius);
  padding: 10px 12px;
  background: var(--bg-subtle);
  display: flex;
  flex-direction: column;
  gap: 8px;
}

.auto-preview-summary {
  font-size: var(--fs-meta);
  font-weight: 600;
}

.auto-preview-list {
  list-style: none;
  margin: 0;
  padding: 0;
  max-height: 160px;
  overflow-y: auto;
  display: flex;
  flex-direction: column;
  gap: 4px;
}

.auto-preview-item {
  display: flex;
  align-items: center;
  gap: 8px;
  font-size: var(--fs-caption);
  padding: 4px 6px;
  border-radius: var(--radius-xs);
  background: var(--surface);
}

.auto-preview-badge {
  flex-shrink: 0;
  padding: 1px 6px;
  border-radius: var(--radius-xs);
  background: var(--bg-subtle);
  color: var(--text-muted);
}

.auto-preview-item.matched .auto-preview-badge {
  background: var(--success-soft-bg);
  color: var(--success-soft-text);
}

.auto-preview-item.skipped .auto-preview-badge {
  background: var(--warning-soft-bg);
  color: var(--warning-soft-text);
}

.auto-preview-src {
  flex-shrink: 0;
  max-width: 120px;
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
  color: var(--text-muted);
}

.auto-preview-title {
  flex: 1;
  min-width: 0;
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
}

.auto-preview-time {
  flex-shrink: 0;
  color: var(--text-muted);
}

.auto-error-text {
  color: var(--danger);
  font-size: var(--fs-meta);
}

.auto-modal-footer {
  display: flex;
  align-items: center;
  justify-content: space-between;
  flex-shrink: 0;
  gap: 10px;
  padding: 10px 16px;
  border-top: 1px solid var(--border);
  background: var(--bg-subtle);
}

.auto-modal-footer-right {
  display: flex;
  gap: 8px;
}
</style>
