<script setup lang="ts">
import { computed, nextTick, onMounted, ref, type Ref } from 'vue'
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
import { useOverlayEscape } from '../../composables/useOverlayEscape'
import { usePromptMentions } from '../../composables/usePromptMentions'
import { isInExternalOverlayOrPane } from '../../utils/dom'

const props = withDefaults(defineProps<{
  rule: AutomationRule | null
  sources: Source[]
  skills: string[]
  defaultSettings: AutomationSettings
  agentEnabled: boolean
  active?: boolean
}>(), {
  active: true,
})

const emit = defineEmits<{
  close: []
  save: [payload: AutomationRuleInput]
}>()

const SOURCE_TYPE_OPTIONS = [
  { value: 'github', label: 'GitHub' },
  { value: 'huggingface', label: 'HuggingFace' },
  { value: 'youtube', label: 'YouTube' },
  { value: 'bilibili', label: 'Bilibili' },
  { value: 'rss', label: 'RSS / Atom' },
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
const autoFilledName = ref<string | null>(null)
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

const legacySkillPath = ref<string>(props.rule?.action_config.skill_path ?? '')
const instruction = ref(props.rule?.action_config.instruction ?? '')
const instructionTextareaRef = ref<HTMLTextAreaElement | null>(null)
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
  return new Set(['github', 'huggingface', 'youtube', 'bilibili', 'rss'])
})

const showVideoFilter = computed(
  () => effectiveSourceTypes.value.has('youtube') || effectiveSourceTypes.value.has('bilibili'),
)
const showGithubFilter = computed(() => effectiveSourceTypes.value.has('github'))
const showImportanceFilter = computed(
  () =>
    effectiveSourceTypes.value.has('github') ||
    effectiveSourceTypes.value.has('huggingface') ||
    effectiveSourceTypes.value.has('rss'),
)

const sourceById = computed(() => new Map(props.sources.map((s) => [s.id, s])))

const filteredSources = computed(() => {
  const q = sourceSearch.value.trim().toLowerCase()
  if (!q) return props.sources
  return props.sources.filter((s) => {
    const label = sourceDisplayName(s).toLowerCase()
    return label.includes(q) || s.source_type.toLowerCase().includes(q)
  })
})

const skillsRef = computed(() => props.skills)
const sourcesRef = computed(() => props.sources)
const mentions = usePromptMentions({
  instruction,
  textareaRef: instructionTextareaRef,
  skills: skillsRef,
  sources: sourcesRef,
  includeReleases: false,
})

const {
  showSkillMenu,
  skillMenuIndex,
  showEntityMenu: showSourceMenu,
  entityMenuIndex: sourceMenuIndex,
  filteredSkills: mentionSkills,
  filteredSources: mentionSources,
  inlineSkills,
  inlineEntities,
} = mentions

// 合并正文中的多个 @skill 与老规则遗留的独立 skill_path（去重保序）
const activeSkills = computed<string[]>(() => {
  const list = [...inlineSkills.value]
  if (legacySkillPath.value && !list.includes(legacySkillPath.value)) {
    list.push(legacySkillPath.value)
  }
  return list
})

const inlineSourceRefs = computed<number[]>(() =>
  inlineEntities.value.filter((e) => e.kind === 'source').map((e) => e.id),
)

function inlineSourceLabel(id: number): string {
  const src = sourceById.value.get(id)
  return src ? `${src.source_type} | ${sourceDisplayName(src)}` : t('agent.entity_name_unavailable', String(id))
}

function removeActiveSkill(path: string) {
  mentions.removeInlineSkill(path)
  if (legacySkillPath.value === path) {
    legacySkillPath.value = ''
  }
}

function removeInlineSourceRef(id: number) {
  mentions.removeInlineEntity('source', id)
}

function handleModalPointerDown(e: PointerEvent) {
  const target = e.target as EventTarget | null
  if (!(target instanceof Element)) return
  if (
    target.closest('.auto-mention-menu') ||
    target.closest('.auto-textarea') ||
    target.closest('.auto-mention-trigger-btn')
  ) {
    return
  }
  mentions.closeMenus()
}

function toggleSkillMenuFromBtn() {
  if (showSkillMenu.value) {
    mentions.closeMenus()
    return
  }
  mentions.openSkillMenu()
}

function toggleSourceMenuFromBtn() {
  if (showSourceMenu.value) {
    mentions.closeMenus()
    return
  }
  mentions.openEntityMenu()
}

function handleInstructionInput() {
  mentions.handleInput()
}

function pickMentionSkill(path: string) {
  mentions.pickSkill(path)
  // 若此前仅在旧规则独立字段挂过同一个 Skill，正文已有 @shortName 后不再重复挂 legacy
  if (legacySkillPath.value === path) {
    legacySkillPath.value = ''
  }
}

function pickMentionSource(id: number) {
  mentions.pickEntity('source', id)
}

function handleInstructionKeydown(e: KeyboardEvent) {
  mentions.handleMenuKeydown(e)
}

useOverlayEscape({
  active: () => props.active && !isInExternalOverlayOrPane(),
  preventDefault: true,
  onEscape: (e) => {
    if (isInExternalOverlayOrPane(e.target)) return
    if (showSkillMenu.value || showSourceMenu.value) {
      mentions.closeMenus()
      return
    }
    emit('close')
  },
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
  if (idx >= 0) {
    selectedSourceIds.value.splice(idx, 1)
    // 仅当规则名称仍是此前自动预填且未被用户改动时，同步回退或清空
    if (autoFilledName.value !== null && name.value === autoFilledName.value) {
      const nextId = selectedSourceIds.value[0]
      const nextSrc = nextId !== undefined ? sourceById.value.get(nextId) : undefined
      const nextLabel = nextSrc ? sourceDisplayName(nextSrc) : ''
      name.value = nextLabel
      autoFilledName.value = nextLabel || null
    }
    return
  }
  selectedSourceIds.value.push(id)
  if (name.value.trim() === '') {
    const src = sourceById.value.get(id)
    if (src) {
      const label = sourceDisplayName(src)
      name.value = label
      autoFilledName.value = label
    }
  }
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
  let finalInstruction = instruction.value.trim()
  // 老规则携带独立 legacySkillPath 且本次新增了其他 @skill（进入多 Skill 模式）时，
  // 必须把未写入正文的 legacySkillPath 材化为 @shortName，否则 skill_path 置空后会静默丢失老 Skill
  if (
    activeSkills.value.length > 1 &&
    legacySkillPath.value &&
    !inlineSkills.value.includes(legacySkillPath.value)
  ) {
    const legacyTag = `@${skillShortName(legacySkillPath.value)}`
    finalInstruction = finalInstruction ? `${legacyTag} ${finalInstruction}` : legacyTag
  }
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
      // 仅在命中唯一 Skill 时写入 skill_path；多 Skill 时留空，交由后端按正文顺序解析注入
      skill_path: activeSkills.value.length === 1 ? activeSkills.value[0] : null,
      instruction: finalInstruction,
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
  <div class="auto-editor-view">
    <div class="auto-modal-header">
      <button type="button" class="auto-back-btn" @click="emit('close')">
        <svg viewBox="0 0 16 16" aria-hidden="true"><use href="/icons.svg#chevron-left-icon" /></svg>
        <span>{{ t('automation.back_rules') }}</span>
      </button>
      <h3>{{ rule ? t('automation.editor_title_edit') : t('automation.editor_title_new') }}</h3>
    </div>

    <div class="auto-modal-body" @pointerdown="handleModalPointerDown">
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

        <div class="auto-field-row">
          <div class="auto-field-head">
            <label class="auto-label" for="auto-rule-instruction-input">{{ t('automation.field_instruction') }}</label>
            <div class="auto-mention-triggers">
              <button
                type="button"
                class="auto-mention-trigger-btn"
                :class="{ active: showSkillMenu }"
                :title="t('agent.skill_pick')"
                @click="toggleSkillMenuFromBtn"
              >{{ t('automation.insert_skill_btn') }}</button>
              <button
                type="button"
                class="auto-mention-trigger-btn"
                :class="{ active: showSourceMenu }"
                :title="t('automation.source_mention_pick')"
                @click="toggleSourceMenuFromBtn"
              >{{ t('automation.insert_source_btn') }}</button>
            </div>
          </div>
          <div v-if="activeSkills.length > 0 || inlineSourceRefs.length > 0" class="auto-instruction-chips">
            <span
              v-for="sp in activeSkills"
              :key="sp"
              class="auto-ref-chip auto-ref-chip-skill"
              :title="sp"
            >
              <span class="auto-ref-chip-text">@{{ skillShortName(sp) }}</span>
              <button
                type="button"
                class="auto-ref-chip-remove"
                :title="t('agent.clear_skill')"
                @click="removeActiveSkill(sp)"
              >
                <AppIcon name="close-icon" :size="10" />
              </button>
            </span>
            <span
              v-for="sid in inlineSourceRefs"
              :key="sid"
              class="auto-ref-chip"
              :title="`${t('agent.entity_source')} · ${inlineSourceLabel(sid)}`"
            >
              <span class="auto-ref-chip-text">{{ t('agent.entity_source') }} · {{ inlineSourceLabel(sid) }}</span>
              <button
                type="button"
                class="auto-ref-chip-remove"
                :title="t('agent.remove_entity')"
                @click="removeInlineSourceRef(sid)"
              >
                <AppIcon name="close-icon" :size="10" />
              </button>
            </span>
          </div>
          <div class="auto-instruction-wrap">
            <textarea
              id="auto-rule-instruction-input"
              ref="instructionTextareaRef"
              v-model="instruction"
              rows="3"
              class="auto-textarea"
              :placeholder="t('automation.instruction_placeholder')"
              @input="handleInstructionInput"
              @keydown="handleInstructionKeydown"
            ></textarea>

            <div v-if="showSkillMenu" class="auto-mention-menu">
              <div class="auto-mention-menu-title">{{ t('agent.skill_pick') }}</div>
              <button
                v-for="(s, i) in mentionSkills"
                :key="s"
                type="button"
                class="auto-mention-menu-item"
                :class="{ selected: i === skillMenuIndex }"
                @mouseenter="skillMenuIndex = i"
                @mousedown.prevent="pickMentionSkill(s)"
              >
                <span class="auto-mention-menu-main">@{{ skillShortName(s) }}</span>
                <span class="auto-mention-menu-sub">{{ s }}</span>
              </button>
              <div v-if="mentionSkills.length === 0" class="auto-mention-menu-empty">
                {{ skills.length === 0 ? t('agent.no_skills') : t('agent.no_match') }}
              </div>
            </div>

            <div v-if="showSourceMenu" class="auto-mention-menu">
              <div class="auto-mention-menu-title">{{ t('automation.source_mention_pick') }}</div>
              <button
                v-for="(s, i) in mentionSources"
                :key="s.id"
                type="button"
                class="auto-mention-menu-item"
                :class="{ selected: i === sourceMenuIndex }"
                @mouseenter="sourceMenuIndex = i"
                @mousedown.prevent="pickMentionSource(s.id)"
              >
                <span class="auto-mention-menu-main">{{ sourceDisplayName(s) }}</span>
                <span class="auto-mention-menu-sub">{{ s.source_type }} · #{{ s.id }}</span>
              </button>
              <div v-if="mentionSources.length === 0" class="auto-mention-menu-empty">
                {{ t('agent.no_match') }}
              </div>
            </div>
          </div>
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
  </div>
</template>

<style scoped>
.auto-editor-view {
  display: flex;
  flex-direction: column;
  background: var(--surface);
  border: 1px solid var(--border);
  border-radius: var(--radius);
  overflow: hidden;
}

.auto-modal-header {
  display: flex;
  align-items: center;
  gap: 10px;
  flex-shrink: 0;
  padding: 10px 14px;
  border-bottom: 1px solid var(--border);
}

.auto-back-btn {
  display: inline-flex;
  align-items: center;
  gap: 4px;
  padding: 4px 10px;
  border: none;
  background: var(--bg-subtle);
  color: var(--text);
  border-radius: var(--radius-sm);
  cursor: pointer;
  font-size: var(--fs-meta);
  transition: background var(--dur-hover) var(--ease-out);
}

.auto-back-btn:hover {
  background: var(--bg-hover);
}

.auto-back-btn svg {
  width: 14px;
  height: 14px;
}

.auto-modal-header h3 {
  margin: 0;
  font-size: var(--fs-title);
  font-weight: 600;
}

.auto-modal-body {
  padding: 14px 16px;
  display: flex;
  flex-direction: column;
  gap: 12px;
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

.auto-instruction-wrap {
  position: relative;
}

.auto-mention-triggers {
  display: inline-flex;
  align-items: center;
  gap: 6px;
}

.auto-mention-trigger-btn {
  padding: 1px 8px;
  font-size: var(--fs-caption);
  color: var(--text-muted);
  background: var(--surface);
  border: 1px solid var(--border);
  border-radius: var(--radius-pill);
  cursor: pointer;
  transition: border-color var(--dur-hover) var(--ease-out), background var(--dur-hover) var(--ease-out), color var(--dur-hover) var(--ease-out);
}

.auto-mention-trigger-btn:hover {
  color: var(--text);
  background: var(--hover-surface);
}

.auto-mention-trigger-btn.active {
  border-color: var(--primary-soft-border);
  background: var(--primary-soft-bg);
  color: var(--primary-soft-text);
}

.auto-instruction-chips {
  display: flex;
  flex-wrap: wrap;
  gap: 5px;
}

.auto-ref-chip {
  display: inline-flex;
  align-items: center;
  gap: 4px;
  max-width: 240px;
  padding: 2px 8px;
  font-size: var(--fs-caption);
  border: 1px solid var(--border);
  border-radius: var(--radius-pill);
  background: var(--surface);
  color: var(--text);
}

.auto-ref-chip-skill {
  border-color: var(--primary-soft-border);
  background: var(--primary-soft-bg);
  color: var(--primary-soft-text);
}

.auto-ref-chip-text {
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
}

.auto-ref-chip-remove {
  display: inline-flex;
  align-items: center;
  justify-content: center;
  width: 14px;
  height: 14px;
  padding: 0;
  border: none;
  background: transparent;
  color: var(--text-muted);
  cursor: pointer;
  border-radius: 50%;
  flex-shrink: 0;
}

.auto-ref-chip-remove:hover {
  color: var(--danger);
  background: var(--hover-surface);
}

.auto-mention-menu {
  position: absolute;
  bottom: calc(100% + 4px);
  left: 0;
  right: 0;
  max-height: 220px;
  overflow-y: auto;
  background: var(--surface);
  border: 1px solid var(--border);
  border-radius: var(--radius);
  box-shadow: var(--shadow-lg);
  padding: 6px;
  display: flex;
  flex-direction: column;
  gap: 2px;
  z-index: var(--z-menu);
}

.auto-mention-menu-title {
  font-size: var(--fs-caption);
  font-weight: 600;
  color: var(--text-muted);
  padding: 2px 8px 4px;
}

.auto-mention-menu-item {
  display: flex;
  flex-direction: column;
  gap: 1px;
  text-align: left;
  padding: 6px 8px;
  font-size: var(--fs-meta);
  border: none;
  background: transparent;
  color: var(--text);
  cursor: pointer;
  border-radius: var(--radius-sm);
}

.auto-mention-menu-item:hover,
.auto-mention-menu-item.selected {
  background: var(--hover-surface);
}

.auto-mention-menu-main {
  white-space: nowrap;
  overflow: hidden;
  text-overflow: ellipsis;
}

.auto-mention-menu-sub {
  font-size: var(--fs-caption);
  color: var(--text-muted);
  white-space: nowrap;
  overflow: hidden;
  text-overflow: ellipsis;
  font-family: var(--mono-font);
}

.auto-mention-menu-empty {
  padding: 10px 8px;
  font-size: var(--fs-meta);
  color: var(--text-muted);
  text-align: center;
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
