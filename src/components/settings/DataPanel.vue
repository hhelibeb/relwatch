<script setup lang="ts">
import { computed } from 'vue'
import type { AppSettings } from '../../api/settings'
import { t } from '../../i18n'

const form = defineModel<AppSettings>('form', { required: true })
const props = defineProps<{
  dirtyFields: Set<string>
}>()

const emit = defineEmits<{
  exportBackup: []
  importBackup: []
}>()

const hasAnyCredentialSet = computed(
  () =>
    form.value.github_token_set ||
    form.value.youtube_api_key_set ||
    form.value.bilibili_cookie_set ||
    form.value.deepseek_api_key_set,
)
</script>

<template>
  <div class="settings-form data-panel">
    <h3 class="setting-section-title">{{ t('backup.section_title') }}</h3>
    <p class="setting-section-desc">
      {{ t('backup.section_desc') }}<template v-if="hasAnyCredentialSet"><br>{{ t('backup.token_note') }}</template>
    </p>
    <div class="setting-row backup-actions" data-setting-key="data_backup">
      <button type="button" class="btn-secondary" @click="emit('exportBackup')">{{ t('backup.export_btn') }}</button>
      <button type="button" class="btn-secondary btn-danger" @click="emit('importBackup')">{{ t('backup.import_btn') }}</button>
    </div>

    <hr class="setting-divider" />
    <div class="setting-sub-title">{{ t('settings.section_storage') }}</div>
    <label class="setting-row" data-setting-key="log_retention_days">
      <span class="setting-label" :data-dirty="props.dirtyFields.has('log_retention_days') || null">{{ t('settings.log_retention') }}</span>
      <input
        type="number"
        v-model.number="form.log_retention_days"
        min="0"
        max="3650"
        class="setting-input setting-input-narrow"
      />
    </label>
    <label class="setting-row setting-row-checkbox" data-setting-key="enable_usage_stats">
      <input type="checkbox" v-model="form.enable_usage_stats" />
      <span class="setting-label" :data-dirty="props.dirtyFields.has('enable_usage_stats') || null">{{ t('settings.enable_usage_stats') }}</span>
      <span class="setting-hint">{{ t('settings.enable_usage_stats_hint') }}</span>
    </label>
  </div>
</template>

<style scoped>
.data-panel {
  gap: 13px;
}

.backup-actions {
  display: flex;
  flex-direction: row;
  gap: 10px;
  margin-top: 4px;
}
</style>
