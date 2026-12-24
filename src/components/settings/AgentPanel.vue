<script setup lang="ts">
import { ref } from 'vue'
import { open } from '@tauri-apps/plugin-dialog'
import {
  AGENT_MAX_CONCURRENCY_LIMIT,
  AGENT_TIMEOUT_MAX,
  AGENT_TIMEOUT_MIN,
} from '../../api/agent'
import { t } from '../../i18n'
import { skillShortName } from '../../utils'
import { extractErrorMessage } from '../../services/feedback'
import { useUiStore } from '../../stores/ui'
import AppIcon from '../ui/AppIcon.vue'

export interface AgentDraftForm {
  enabled: boolean
  agentType: string
  binary: string
  model: string
  workingDir: string
  promptSuffix: string
  timeout: number
  maxConcurrency: number
  skills: string[]
  localApiRead: boolean
  localApiWrite: boolean
}

const draft = defineModel<AgentDraftForm>('draft', { required: true })
const props = defineProps<{
  dirtyFields?: Set<string>
}>()

const ui = useUiStore()
const newAgentSkill = ref('')
const pickingPath = ref(false)

function isDirty(key: string): true | null {
  return props.dirtyFields?.has(key) ? true : null
}

function addSkillPath(rawPath: string): boolean {
  const p = rawPath.trim()
  if (!p) return false
  if (draft.value.skills.includes(p)) {
    ui.showToast(t('agent.skill_duplicated'))
    return false
  }
  draft.value.skills.push(p)
  return true
}

function addAgentSkill() {
  if (addSkillPath(newAgentSkill.value)) {
    newAgentSkill.value = ''
  }
}

async function pickSinglePath(options: { directory: boolean; defaultPath?: string }): Promise<string | null> {
  if (pickingPath.value) return null
  pickingPath.value = true
  try {
    const picked = await open({
      directory: options.directory,
      multiple: false,
      defaultPath: options.defaultPath?.trim() || undefined,
    })
    if (Array.isArray(picked)) {
      return picked[0] ?? null
    }
    return picked ?? null
  } catch (e: unknown) {
    ui.showToast(extractErrorMessage(e))
    return null
  } finally {
    pickingPath.value = false
  }
}

async function browseWorkingDir() {
  const picked = await pickSinglePath({ directory: true, defaultPath: draft.value.workingDir })
  if (picked) {
    draft.value.workingDir = picked
  }
}

async function browseSkillDir() {
  const picked = await pickSinglePath({ directory: true, defaultPath: newAgentSkill.value })
  if (picked) {
    addSkillPath(picked)
  }
}

async function browseBinaryFile() {
  const picked = await pickSinglePath({ directory: false, defaultPath: draft.value.binary })
  if (picked) {
    draft.value.binary = picked
  }
}

function removeAgentSkill(index: number) {
  draft.value.skills.splice(index, 1)
}

function onLocalApiReadChange() {
  if (!draft.value.localApiRead) {
    draft.value.localApiWrite = false
  }
}
</script>

<template>
  <div class="settings-form">
    <div class="setting-section-title">{{ t('agent.section_title') }}</div>
    <p class="setting-section-desc">{{ t('agent.section_desc') }}</p>
    <label class="setting-row setting-row-checkbox" data-setting-key="agent.enabled">
      <input type="checkbox" v-model="draft.enabled" />
      <span class="setting-label" :data-dirty="isDirty('enabled')">{{ t('agent.enabled_global') }}</span>
    </label>
    <template v-if="draft.enabled">
      <hr class="setting-divider" />
      <div class="setting-sub-title">{{ t('settings.section_agent_basic') }}</div>
      <label class="setting-row" data-setting-key="agent.model">
        <span class="setting-label" :data-dirty="isDirty('model')">{{ t('agent.model') }}</span>
        <input
          type="text"
          v-model="draft.model"
          :placeholder="t('agent.model_placeholder')"
          class="setting-input"
        />
      </label>
      <div class="setting-row" data-setting-key="agent.working_dir">
        <span class="setting-label" :data-dirty="isDirty('workingDir')">{{ t('agent.working_dir') }}</span>
        <div class="agent-path-row">
          <input
            type="text"
            v-model="draft.workingDir"
            :placeholder="t('agent.working_dir_placeholder')"
            class="setting-input"
            data-testid="agent-working-dir-input"
          />
          <button
            type="button"
            class="btn-secondary"
            :disabled="pickingPath"
            data-testid="agent-working-dir-browse-btn"
            @click="browseWorkingDir"
          >{{ t('agent.browse_dir') }}</button>
        </div>
      </div>
      <label class="setting-row" data-setting-key="agent.prompt_suffix">
        <span class="setting-label" :data-dirty="isDirty('promptSuffix')">{{ t('agent.prompt_suffix') }}</span>
        <input
          type="text"
          v-model="draft.promptSuffix"
          :placeholder="t('agent.prompt_suffix_placeholder')"
          class="setting-input"
        />
      </label>
      <div class="setting-row setting-row-skills" data-setting-key="agent.skills">
        <span class="setting-label" :data-dirty="isDirty('skills')">{{ t('agent.skill_path') }}</span>
        <div class="agent-skill-list">
          <div v-for="(sp, i) in draft.skills" :key="sp" class="agent-skill-item">
            <span class="agent-skill-path" :title="sp">{{ skillShortName(sp) }}</span>
            <button type="button" class="agent-skill-remove" :title="t('agent.remove_skill')" @click="removeAgentSkill(i)">
              <AppIcon name="close-icon" :size="12" />
            </button>
          </div>
          <div class="agent-skill-add">
            <input
              v-model="newAgentSkill"
              class="setting-input"
              :placeholder="t('agent.skill_path_placeholder')"
              @keydown.enter.prevent="addAgentSkill"
            />
            <button
              type="button"
              class="btn-secondary"
              :disabled="pickingPath"
              data-testid="agent-skill-browse-btn"
              @click="browseSkillDir"
            >{{ t('agent.browse_dir') }}</button>
            <button type="button" class="btn-secondary" :disabled="!newAgentSkill.trim()" @click="addAgentSkill">{{ t('agent.add_skill') }}</button>
          </div>
        </div>
      </div>

      <hr class="setting-divider" />
      <div class="setting-sub-title">{{ t('settings.section_agent_runtime') }}</div>
      <label class="setting-row" data-setting-key="agent.type">
        <span class="setting-label" :data-dirty="isDirty('agentType')">{{ t('agent.type') }}</span>
        <select v-model="draft.agentType" class="select-input setting-select">
          <option value="pi">{{ t('agent.type_pi') }}</option>
        </select>
      </label>
      <div class="setting-row" data-setting-key="agent.binary">
        <span class="setting-label" :data-dirty="isDirty('binary')">{{ t('agent.binary_path') }}</span>
        <div class="agent-path-row">
          <input
            type="text"
            v-model="draft.binary"
            :placeholder="t('agent.binary_path_placeholder')"
            class="setting-input"
            data-testid="agent-binary-input"
          />
          <button
            type="button"
            class="btn-secondary"
            :disabled="pickingPath"
            data-testid="agent-binary-browse-btn"
            @click="browseBinaryFile"
          >{{ t('agent.browse_file') }}</button>
        </div>
      </div>
      <label class="setting-row" data-setting-key="agent.timeout">
        <span class="setting-label" :data-dirty="isDirty('timeout')">{{ t('agent.timeout_seconds') }}</span>
        <input
          type="number"
          v-model.number="draft.timeout"
          :min="AGENT_TIMEOUT_MIN"
          :max="AGENT_TIMEOUT_MAX"
          class="setting-input setting-input-narrow agent-num-input"
        />
      </label>
      <label class="setting-row" data-setting-key="agent.max_concurrency">
        <span class="setting-label" :data-dirty="isDirty('maxConcurrency')">{{ t('agent.max_concurrency') }}</span>
        <input
          type="number"
          v-model.number="draft.maxConcurrency"
          min="1"
          :max="AGENT_MAX_CONCURRENCY_LIMIT"
          class="setting-input setting-input-narrow agent-num-input"
          :title="t('agent.max_concurrency_hint')"
        />
        <span class="setting-note">{{ t('agent.max_concurrency_hint') }}</span>
      </label>

      <hr class="setting-divider" />
      <div class="setting-sub-title">{{ t('settings.section_agent_local_api') }}</div>
      <label class="setting-row setting-row-checkbox" data-setting-key="agent.local_api_read">
        <input
          type="checkbox"
          v-model="draft.localApiRead"
          @change="onLocalApiReadChange"
        />
        <span class="setting-label" :data-dirty="isDirty('localApiRead')">{{ t('agent.local_api_read') }}</span>
      </label>
      <p class="setting-section-desc">{{ t('agent.local_api_read_hint') }}</p>
      <label
        class="setting-row setting-row-checkbox"
        :class="{ 'setting-row-disabled': !draft.localApiRead }"
        data-setting-key="agent.local_api_write"
      >
        <input
          type="checkbox"
          v-model="draft.localApiWrite"
          :disabled="!draft.localApiRead"
        />
        <span class="setting-label" :data-dirty="isDirty('localApiWrite')">{{ t('agent.local_api_write') }}</span>
      </label>
      <p class="setting-section-desc">{{ t('agent.local_api_write_hint') }}</p>
    </template>
  </div>
</template>

<style scoped>
.agent-num-input {
  width: calc(8ch * 1.25);
}

.setting-row-skills {
  align-items: flex-start;
}

.setting-row-skills .setting-label {
  padding-top: 8px;
}

.agent-skill-list {
  flex: 1;
  min-width: 0;
  display: flex;
  flex-direction: column;
  gap: 6px;
}

.agent-skill-item {
  display: flex;
  align-items: center;
  gap: 6px;
  padding: 5px 8px;
  border: 1px solid var(--border);
  border-radius: var(--radius);
  background: var(--bg-subtle);
}

.agent-skill-path {
  flex: 1;
  min-width: 0;
  font-size: var(--fs-meta);
  font-family: var(--mono-font);
  white-space: nowrap;
  overflow: hidden;
  text-overflow: ellipsis;
}

.agent-skill-remove {
  flex-shrink: 0;
  display: flex;
  align-items: center;
  justify-content: center;
  width: 20px;
  height: 20px;
  padding: 0;
  border: none;
  background: transparent;
  color: var(--text-muted);
  cursor: pointer;
  border-radius: var(--radius-sm);
}

.agent-skill-remove:hover {
  color: var(--danger);
  background: var(--hover-surface);
}

.agent-skill-add {
  display: flex;
  gap: 6px;
}

.agent-skill-add .setting-input {
  flex: 1;
  min-width: 0;
}

.agent-skill-add .btn-secondary,
.agent-path-row .btn-secondary {
  flex-shrink: 0;
  white-space: nowrap;
}

.agent-path-row {
  display: flex;
  align-items: center;
  gap: 8px;
  width: 100%;
}

.agent-path-row .setting-input {
  flex: 1;
  min-width: 0;
}

.setting-row-disabled {
  opacity: 0.55;
}
</style>
