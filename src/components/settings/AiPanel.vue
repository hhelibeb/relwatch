<script setup lang="ts">
import { computed } from 'vue'
import {
  DEEPSEEK_MAX_CONCURRENCY_MAX,
  DEEPSEEK_MAX_CONCURRENCY_MIN,
  DEEPSEEK_PROMPT_FIXED_SUFFIX,
  TRANSLATE_TARGET_LANG_OPTIONS,
  type AppSettings,
  type CredentialKind,
} from '../../api/settings'
import { t } from '../../i18n'

const form = defineModel<AppSettings>('form', { required: true })
defineProps<{
  dirtyFields: Set<string>
  deepseekApiKey: string
  testingDeepseek: boolean
}>()

const emit = defineEmits<{
  'update:deepseekApiKey': [value: string]
  openAiUsage: []
  testConnection: []
  clearCredential: [kind: Extract<CredentialKind, 'deepseek_api_key'>]
}>()

function resolveChatCompletionUrl(baseUrl: string): string {
  const base = baseUrl.trim().replace(/\/+$/, '')
  const lower = base.toLowerCase()
  if (lower.endsWith('/chat/completions')) return base
  if (lower.endsWith('/v1')) return `${base}/chat/completions`
  return `${base}/v1/chat/completions`
}

const resolvedEndpointPreview = computed(() => {
  const url = form.value.deepseek_base_url.trim()
  if (!url) return ''
  return resolveChatCompletionUrl(url)
})
</script>

<template>
  <div class="settings-form">
    <div class="setting-section-title">{{ t('settings.section_ai') }}</div>
    <label class="setting-row setting-row-checkbox" data-setting-key="deepseek_enabled">
      <input type="checkbox" v-model="form.deepseek_enabled" />
      <span class="setting-label" :data-dirty="dirtyFields.has('deepseek_enabled') || null">{{ t('settings.enable_ai') }}</span>
    </label>

    <template v-if="form.deepseek_enabled">
      <hr class="setting-divider" />
      <div class="setting-sub-title">{{ t('settings.section_ai_connection') }}</div>
      <div class="setting-row" data-setting-key="deepseek_api_key">
        <label class="setting-label" for="setting-deepseek-api-key" :data-dirty="dirtyFields.has('deepseek_api_key') || null">{{ t('settings.api_key') }}</label>
        <div class="credential-input-row">
          <input
            id="setting-deepseek-api-key"
            type="password"
            :value="deepseekApiKey"
            :placeholder="form.deepseek_api_key_set ? t('settings.api_key_set') : t('settings.api_key_input')"
            class="setting-input"
            @input="emit('update:deepseekApiKey', ($event.target as HTMLInputElement).value)"
          />
          <button
            v-if="form.deepseek_api_key_set && !deepseekApiKey"
            type="button"
            class="btn-secondary credential-action-btn"
            data-testid="clear-deepseek-api-key"
            @click="emit('clearCredential', 'deepseek_api_key')"
          >
            {{ t('settings.credential_clear') }}
          </button>
        </div>
      </div>
      <label class="setting-row" data-setting-key="deepseek_model">
        <span class="setting-label" :data-dirty="dirtyFields.has('deepseek_model') || null">{{ t('settings.model') }}</span>
        <input
          type="text"
          v-model="form.deepseek_model"
          :placeholder="t('settings.deepseek_model_placeholder')"
          class="setting-input"
        />
      </label>
      <label class="setting-row" data-setting-key="deepseek_base_url">
        <span class="setting-label" :data-dirty="dirtyFields.has('deepseek_base_url') || null">{{ t('settings.api_url') }}</span>
        <input
          type="text"
          v-model="form.deepseek_base_url"
          :placeholder="t('settings.deepseek_base_url_placeholder')"
          class="setting-input"
        />
        <span v-if="resolvedEndpointPreview" class="setting-note">{{ t('settings.endpoint_preview', resolvedEndpointPreview) }}</span>
      </label>
      <label class="setting-row setting-row-checkbox" data-setting-key="deepseek_proxy_bypass">
        <input type="checkbox" v-model="form.deepseek_proxy_bypass" />
        <span class="setting-label" :data-dirty="dirtyFields.has('deepseek_proxy_bypass') || null">{{ t('settings.deepseek_proxy_bypass') }}</span>
      </label>
      <label class="setting-row" data-setting-key="deepseek_max_concurrency">
        <span class="setting-label" :data-dirty="dirtyFields.has('deepseek_max_concurrency') || null">{{ t('settings.deepseek_max_concurrency') }}</span>
        <input
          type="number"
          v-model.number="form.deepseek_max_concurrency"
          :min="DEEPSEEK_MAX_CONCURRENCY_MIN"
          :max="DEEPSEEK_MAX_CONCURRENCY_MAX"
          class="setting-input setting-input-narrow ai-num-input"
          data-testid="deepseek-max-concurrency-input"
        />
        <span class="setting-note">{{ t('settings.deepseek_max_concurrency_hint') }}</span>
      </label>
      <div class="setting-row" data-setting-key="deepseek_test_connection">
        <button type="button" class="btn-secondary ai-inline-btn" :disabled="testingDeepseek" @click="emit('testConnection')">
          {{ testingDeepseek ? t('settings.testing') : t('settings.test_connection') }}
        </button>
        <span class="setting-hint">{{ t('settings.test_connection_hint') }}</span>
      </div>

      <hr class="setting-divider" />
      <div class="setting-sub-title">{{ t('settings.section_ai_features') }}</div>
      <label class="setting-row setting-row-checkbox" data-setting-key="deepseek_translate_release">
        <input type="checkbox" v-model="form.deepseek_translate_release" />
        <span class="setting-label" :data-dirty="dirtyFields.has('deepseek_translate_release') || null">{{ t('settings.translate_release') }}</span>
        <span class="setting-hint">{{ t('settings.translate_release_desc') }}</span>
      </label>
      <label class="setting-row" data-setting-key="deepseek_translate_target_lang">
        <span class="setting-label" :data-dirty="dirtyFields.has('deepseek_translate_target_lang') || null">{{ t('settings.translate_target_lang') }}</span>
        <select
          v-model="form.deepseek_translate_target_lang"
          class="select-input setting-select"
          data-testid="deepseek-translate-target-lang-select"
        >
          <option
            v-for="opt in TRANSLATE_TARGET_LANG_OPTIONS"
            :key="opt.value"
            :value="opt.value"
          >{{ t(opt.labelKey) }}</option>
        </select>
        <span class="setting-note">{{ t('settings.translate_target_lang_hint') }}</span>
      </label>
      <label class="setting-row setting-row-textarea" data-setting-key="deepseek_prompt">
        <span class="setting-label" :data-dirty="dirtyFields.has('deepseek_prompt') || null">{{ t('settings.deepseek_prompt') }}</span>
        <textarea
          v-model="form.deepseek_prompt"
          :placeholder="t('settings.deepseek_prompt_placeholder')"
          class="setting-input setting-textarea"
          rows="10"
        />
        <div class="setting-prompt-fixed">
          <code>{{ DEEPSEEK_PROMPT_FIXED_SUFFIX }}</code>
        </div>
      </label>
      <label class="setting-row" data-setting-key="deepseek_min_importance">
        <span class="setting-label" :data-dirty="dirtyFields.has('deepseek_min_importance') || null">{{ t('settings.notify_threshold') }}</span>
        <select v-model="form.deepseek_min_importance" class="select-input setting-select">
          <option value="小">{{ t('settings.importance_any') }}</option>
          <option value="中">{{ t('settings.importance_medium_or_above') }}</option>
          <option value="大">{{ t('settings.importance_high_only') }}</option>
        </select>
      </label>
      <label class="setting-row setting-row-checkbox" data-setting-key="show_importance">
        <input type="checkbox" v-model="form.show_importance" />
        <span class="setting-label" :data-dirty="dirtyFields.has('show_importance') || null">{{ t('settings.show_importance') }}</span>
        <span class="setting-hint">{{ t('settings.show_importance_hint') }}</span>
      </label>
    </template>

    <hr class="setting-divider" />
    <div class="setting-sub-title">{{ t('settings.section_ai_usage') }}</div>
    <div class="setting-row" data-setting-key="ai_usage_stats">
      <button type="button" class="btn-secondary ai-inline-btn" @click="emit('openAiUsage')">{{ t('settings.ai_usage_stats') }}</button>
      <span class="setting-hint">{{ t('settings.ai_usage_stats_hint') }}</span>
    </div>
  </div>
</template>

<style scoped>
.ai-inline-btn {
  align-self: flex-start;
}

.ai-num-input {
  width: 96px;
}

.setting-textarea {
  width: 100%;
  min-height: 120px;
  resize: vertical;
  font-family: var(--mono-font);
  font-size: var(--fs-meta);
  line-height: 1.5;
}

.setting-row-textarea {
  flex-direction: column;
  align-items: flex-start;
  gap: 6px;
}

.setting-row-textarea .setting-label {
  margin-bottom: 2px;
}

.setting-prompt-fixed {
  width: 100%;
  padding: 8px 12px;
  background: var(--bg-subtle);
  border: 1px dashed var(--border-strong);
  border-radius: var(--radius-sm);
  font-family: var(--mono-font);
  font-size: var(--fs-meta);
  line-height: 1.5;
  color: var(--text-muted);
  user-select: none;
  cursor: not-allowed;
  white-space: pre-wrap;
  opacity: 0.85;
}

.setting-prompt-fixed code {
  display: block;
  background: transparent;
  padding: 0;
  color: inherit;
}
</style>
