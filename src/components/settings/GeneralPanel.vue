<script setup lang="ts">
import type { AppSettings, LocalApiCliInfo } from '../../api/settings'
import { t } from '../../i18n'

const form = defineModel<AppSettings>('form', { required: true })
defineProps<{
  dirtyFields: Set<string>
  localApiCliInfo?: LocalApiCliInfo | null
  installingCli?: boolean
  updatingWindowsPath?: boolean
  exportingSkill?: boolean
}>()

const emit = defineEmits<{
  installLocalApiCli: []
  toggleWindowsCliPath: [enabled: boolean]
  copyMcpConfig: []
  exportLocalApiSkill: []
}>()
</script>

<template>
  <div class="settings-form">
    <div class="setting-section-title">{{ t('settings.section_startup') }}</div>
    <label class="setting-row setting-row-checkbox" data-setting-key="auto_start">
      <input type="checkbox" v-model="form.auto_start" />
      <span class="setting-label" :data-dirty="dirtyFields.has('auto_start') || null">{{ t('settings.auto_start') }}</span>
    </label>
    <label class="setting-row setting-row-checkbox" data-setting-key="minimize_to_tray">
      <input type="checkbox" v-model="form.minimize_to_tray" />
      <span class="setting-label" :data-dirty="dirtyFields.has('minimize_to_tray') || null">{{ t('settings.minimize_tray') }}</span>
    </label>

    <hr class="setting-divider" />
    <div class="setting-sub-title">{{ t('settings.section_polling') }}</div>
    <label class="setting-row" data-setting-key="poll_interval_minutes">
      <span class="setting-label" :data-dirty="dirtyFields.has('poll_interval_minutes') || null">{{ t('settings.poll_interval') }}</span>
      <input
        type="number"
        v-model.number="form.poll_interval_minutes"
        min="5"
        max="1440"
        class="setting-input setting-input-narrow"
      />
    </label>
    <label class="setting-row setting-row-checkbox" data-setting-key="check_prereleases">
      <input type="checkbox" v-model="form.check_prereleases" />
      <span class="setting-label" :data-dirty="dirtyFields.has('check_prereleases') || null">{{ t('settings.check_prereleases') }}</span>
    </label>
    <label class="setting-row setting-row-checkbox" data-setting-key="fetch_history">
      <input type="checkbox" v-model="form.fetch_history" />
      <span class="setting-label" :data-dirty="dirtyFields.has('fetch_history') || null">{{ t('settings.fetch_history') }}</span>
    </label>
    <label v-if="form.fetch_history" class="setting-row" data-setting-key="fetch_history_count">
      <span class="setting-label" :data-dirty="dirtyFields.has('fetch_history_count') || null">{{ t('settings.fetch_history_count') }}</span>
      <input
        type="number"
        v-model.number="form.fetch_history_count"
        min="0"
        max="100"
        class="setting-input setting-input-narrow"
      />
      <span class="setting-note">{{ t('settings.fetch_history_count_hint') }}</span>
    </label>

    <hr class="setting-divider" />
    <div class="setting-sub-title">{{ t('settings.section_network') }}</div>
    <label class="setting-row" data-setting-key="proxy_mode">
      <span class="setting-label" :data-dirty="dirtyFields.has('proxy_mode') || null">{{ t('settings.proxy_mode') }}</span>
      <select v-model="form.proxy_mode" class="select-input setting-select">
        <option value="none">{{ t('settings.proxy_none') }}</option>
        <option value="system">{{ t('settings.proxy_system') }}</option>
        <option value="custom">{{ t('settings.proxy_custom') }}</option>
      </select>
    </label>
    <label v-if="form.proxy_mode === 'custom'" class="setting-row" data-setting-key="proxy_url">
      <span class="setting-label" :data-dirty="dirtyFields.has('proxy_url') || null">{{ t('settings.proxy') }}</span>
      <input
        type="text"
        v-model="form.proxy_url"
        :placeholder="t('settings.proxy_placeholder')"
        class="setting-input"
      />
    </label>

    <hr class="setting-divider" />
    <div class="setting-sub-title">{{ t('settings.section_reading') }}</div>
    <label class="setting-row" data-setting-key="auto_read_detail">
      <span class="setting-label" :data-dirty="dirtyFields.has('auto_read_detail') || null">{{ t('settings.auto_read_detail') }}</span>
      <select v-model="form.auto_read_detail" class="select-input setting-select">
        <option value="off">{{ t('settings.auto_read_detail_off') }}</option>
        <option value="open">{{ t('settings.auto_read_detail_open') }}</option>
        <option value="navigate">{{ t('settings.auto_read_detail_navigate') }}</option>
      </select>
      <span class="setting-hint">{{ t('settings.auto_read_detail_hint') }}</span>
    </label>

    <hr class="setting-divider" />
    <div class="setting-sub-title">{{ t('settings.section_local_api') }}</div>
    <label class="setting-row" data-setting-key="local_api_mode">
      <span class="setting-label" :data-dirty="dirtyFields.has('local_api_mode') || null">{{ t('settings.local_api_mode') }}</span>
      <select v-model="form.local_api_mode" class="select-input setting-select">
        <option value="off">{{ t('settings.local_api_mode_off') }}</option>
        <option value="read_only">{{ t('settings.local_api_mode_read_only') }}</option>
        <option value="read_write">{{ t('settings.local_api_mode_read_write') }}</option>
      </select>
      <span class="setting-hint">{{ t('settings.local_api_mode_hint') }}</span>
    </label>
    <div class="setting-row local-api-tools" data-setting-key="local_api_tools">
      <span class="setting-label">{{ t('settings.local_api_tools_title') }}</span>
      <div v-if="localApiCliInfo" class="local-api-cli-path">
        <span class="local-api-cli-path-label">{{ t('settings.local_api_cli_path') }}:</span>
        <code class="local-api-cli-code">{{ localApiCliInfo.preferred_cli_path }}</code>
      </div>
      <span
        v-if="localApiCliInfo?.is_appimage && !localApiCliInfo.preferred_cli_exists"
        class="setting-hint local-api-appimage-hint"
      >
        {{ t('settings.local_api_appimage_hint') }}
      </span>
      <span
        v-else-if="localApiCliInfo?.installed_cli_outdated"
        class="setting-hint local-api-outdated-hint"
      >
        {{ t('settings.local_api_cli_outdated_hint') }}
      </span>
      <span
        v-else-if="localApiCliInfo?.can_manage_windows_path"
        class="setting-hint local-api-win-path-hint"
      >
        {{
          localApiCliInfo.windows_cli_in_user_path
            ? t('settings.local_api_win_path_enabled_hint')
            : t('settings.local_api_win_path_disabled_hint')
        }}
      </span>
      <div class="local-api-actions">
        <button
          v-if="localApiCliInfo?.can_install_unix_cli"
          type="button"
          class="btn-secondary"
          data-testid="local-api-install-cli-btn"
          :disabled="installingCli"
          @click="emit('installLocalApiCli')"
        >
          {{
            localApiCliInfo.installed_cli_path
              ? t('settings.local_api_update_cli_btn')
              : t('settings.local_api_install_cli_btn')
          }}
        </button>
        <button
          v-if="localApiCliInfo?.can_manage_windows_path"
          type="button"
          class="btn-secondary"
          data-testid="local-api-win-path-btn"
          :disabled="updatingWindowsPath"
          @click="emit('toggleWindowsCliPath', !localApiCliInfo.windows_cli_in_user_path)"
        >
          {{
            localApiCliInfo.windows_cli_in_user_path
              ? t('settings.local_api_win_path_remove_btn')
              : t('settings.local_api_win_path_add_btn')
          }}
        </button>
        <button
          type="button"
          class="btn-secondary"
          data-testid="local-api-copy-mcp-btn"
          :disabled="!localApiCliInfo?.preferred_cli_exists"
          :title="!localApiCliInfo?.preferred_cli_exists ? t('settings.local_api_copy_mcp_disabled_hint') : undefined"
          @click="emit('copyMcpConfig')"
        >
          {{ t('settings.local_api_copy_mcp_btn') }}
        </button>
        <button
          type="button"
          class="btn-secondary"
          data-testid="local-api-export-skill-btn"
          :disabled="exportingSkill"
          @click="emit('exportLocalApiSkill')"
        >
          {{ t('settings.local_api_export_skill_btn') }}
        </button>
      </div>
    </div>
  </div>
</template>

<style scoped>
.local-api-tools {
  display: flex;
  flex-direction: column;
  gap: 8px;
}

.local-api-cli-path {
  display: flex;
  align-items: baseline;
  gap: 6px;
  font-size: var(--fs-meta);
  color: var(--text-muted);
  flex-wrap: wrap;
}

.local-api-cli-code {
  font-family: var(--font-mono, ui-monospace, SFMono-Regular, Menlo, Consolas, monospace);
  font-size: var(--fs-meta);
  word-break: break-all;
}

.local-api-actions {
  display: flex;
  flex-wrap: wrap;
  gap: 8px;
  margin-top: 2px;
}
</style>
