<script setup lang="ts">
import { computed } from 'vue'
import type { AppSettings, AutoBackupInfo } from '../../api/settings'
import { t } from '../../i18n'
import { formatDate } from '../../utils'

const form = defineModel<AppSettings>('form', { required: true })
const props = defineProps<{
  dirtyFields: Set<string>
  autoBackupInfo?: AutoBackupInfo | null
}>()

const emit = defineEmits<{
  exportBackup: []
  importBackup: []
  pickAutoBackupDir: []
}>()

const AUTO_BACKUP_INTERVAL_PRESETS = [1, 3, 7, 14, 30] as const

const hasAnyCredentialSet = computed(
  () =>
    form.value.github_token_set ||
    form.value.youtube_api_key_set ||
    form.value.bilibili_cookie_set ||
    form.value.deepseek_api_key_set,
)

const isCustomInterval = computed(
  () => !(AUTO_BACKUP_INTERVAL_PRESETS as readonly number[]).includes(form.value.auto_backup_interval_days),
)

const dirPlaceholder = computed(() =>
  props.autoBackupInfo?.default_dir
    ? t('backup.auto_dir_placeholder', props.autoBackupInfo.default_dir)
    : '',
)

const lastAutoBackupText = computed(() => {
  const ts = props.autoBackupInfo?.last_backup_at
  if (!ts) return t('backup.auto_never')
  return t('backup.auto_last_at', formatDate(new Date(ts * 1000).toISOString()))
})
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
    <div class="setting-sub-title">{{ t('backup.auto_title') }}</div>
    <label class="setting-row setting-row-checkbox" data-setting-key="auto_backup_enabled">
      <input type="checkbox" v-model="form.auto_backup_enabled" data-testid="auto-backup-enabled-checkbox" />
      <span class="setting-label" :data-dirty="props.dirtyFields.has('auto_backup_enabled') || null">{{ t('backup.auto_enabled') }}</span>
      <span class="setting-hint">{{ t('backup.auto_enabled_hint') }}</span>
    </label>
    <template v-if="form.auto_backup_enabled">
      <label class="setting-row" data-setting-key="auto_backup_interval_days">
        <span class="setting-label" :data-dirty="props.dirtyFields.has('auto_backup_interval_days') || null">{{ t('backup.auto_interval') }}</span>
        <select v-model.number="form.auto_backup_interval_days" class="select-input setting-select" data-testid="auto-backup-interval-select">
          <option :value="1">{{ t('backup.auto_interval_1d') }}</option>
          <option :value="3">{{ t('backup.auto_interval_3d') }}</option>
          <option :value="7">{{ t('backup.auto_interval_7d') }}</option>
          <option :value="14">{{ t('backup.auto_interval_14d') }}</option>
          <option :value="30">{{ t('backup.auto_interval_30d') }}</option>
          <option v-if="isCustomInterval" :value="form.auto_backup_interval_days">{{ form.auto_backup_interval_days }}</option>
        </select>
      </label>
      <label class="setting-row" data-setting-key="auto_backup_keep_count">
        <span class="setting-label" :data-dirty="props.dirtyFields.has('auto_backup_keep_count') || null">{{ t('backup.auto_keep_count') }}</span>
        <input
          type="number"
          v-model.number="form.auto_backup_keep_count"
          min="1"
          max="50"
          class="setting-input setting-input-narrow"
          data-testid="auto-backup-keep-input"
        />
        <span class="setting-hint">{{ t('backup.auto_keep_count_hint') }}</span>
      </label>
      <div class="setting-row" data-setting-key="auto_backup_dir">
        <span class="setting-label" :data-dirty="props.dirtyFields.has('auto_backup_dir') || null">{{ t('backup.auto_dir') }}</span>
        <div class="auto-backup-dir-row">
          <input
            type="text"
            v-model="form.auto_backup_dir"
            :placeholder="dirPlaceholder"
            class="setting-input"
            data-testid="auto-backup-dir-input"
          />
          <button
            type="button"
            class="btn-secondary"
            data-testid="auto-backup-dir-pick-btn"
            @click="emit('pickAutoBackupDir')"
          >{{ t('backup.auto_dir_pick') }}</button>
          <button
            v-if="form.auto_backup_dir.trim()"
            type="button"
            class="btn-secondary"
            data-testid="auto-backup-dir-reset-btn"
            @click="form.auto_backup_dir = ''"
          >{{ t('backup.auto_dir_reset') }}</button>
        </div>
        <span class="setting-note" data-testid="auto-backup-last-at">{{ lastAutoBackupText }}</span>
      </div>
    </template>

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

.auto-backup-dir-row {
  display: flex;
  align-items: center;
  gap: 8px;
  width: 100%;
}

.auto-backup-dir-row .setting-input {
  flex: 1;
  min-width: 0;
}

.auto-backup-dir-row .btn-secondary {
  flex-shrink: 0;
  white-space: nowrap;
}
</style>
