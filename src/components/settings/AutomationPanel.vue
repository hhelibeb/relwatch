<script setup lang="ts">
import {
  AUTOMATION_MAX_AGE_HOURS_LIMIT,
  AUTOMATION_MAX_COOLDOWN_MINUTES_LIMIT,
  AUTOMATION_MAX_RUNS_PER_DAY_LIMIT,
  type AutomationSettings,
} from '../../api/automation'
import { t } from '../../i18n'

const draft = defineModel<AutomationSettings>('draft', { required: true })
</script>

<template>
  <div class="settings-form">
    <div class="setting-section-title">{{ t('automation.settings_title') }}</div>
    <p class="setting-section-desc">{{ t('automation.settings_desc') }}</p>
    <label class="setting-row setting-row-checkbox">
      <input type="checkbox" v-model="draft.enabled" />
      <span class="setting-label">{{ t('automation.enabled_global') }}</span>
    </label>

    <template v-if="draft.enabled">
      <div class="setting-section-title automation-sub-title">{{ t('automation.defaults_title') }}</div>
      <p class="setting-section-desc">{{ t('automation.defaults_desc') }}</p>

      <label class="setting-row setting-row-checkbox">
        <input type="checkbox" v-model="draft.default_skip_initial_sync" />
        <span class="setting-label">{{ t('automation.guard_skip_initial') }}</span>
      </label>

      <label class="setting-row setting-row-checkbox">
        <input type="checkbox" v-model="draft.default_only_latest_per_poll" />
        <span class="setting-label">{{ t('automation.guard_only_latest') }}</span>
      </label>

      <label class="setting-row">
        <span class="setting-label">{{ t('automation.guard_max_age_hours') }}</span>
        <input
          type="number"
          v-model.number="draft.default_max_age_hours"
          min="0"
          :max="AUTOMATION_MAX_AGE_HOURS_LIMIT"
          class="setting-input setting-input-narrow automation-num-input"
        />
      </label>

      <label class="setting-row">
        <span class="setting-label">{{ t('automation.guard_cooldown_minutes') }}</span>
        <input
          type="number"
          v-model.number="draft.default_cooldown_minutes"
          min="0"
          :max="AUTOMATION_MAX_COOLDOWN_MINUTES_LIMIT"
          class="setting-input setting-input-narrow automation-num-input"
        />
      </label>

      <label class="setting-row">
        <span class="setting-label">{{ t('automation.guard_max_runs_per_day') }}</span>
        <input
          type="number"
          v-model.number="draft.default_max_runs_per_day"
          min="0"
          :max="AUTOMATION_MAX_RUNS_PER_DAY_LIMIT"
          class="setting-input setting-input-narrow automation-num-input"
        />
      </label>
    </template>
  </div>
</template>

<style scoped>
.automation-sub-title {
  margin-top: 16px;
}

.automation-num-input {
  width: calc(8ch * 1.25);
}
</style>
