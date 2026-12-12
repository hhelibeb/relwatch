<script setup lang="ts">
import type { AppSettings, CredentialKind } from '../../api/settings'
import { t } from '../../i18n'

defineProps<{
  form: AppSettings
  dirtyFields: Set<string>
  githubToken: string
  youtubeApiKey: string
  bilibiliCookie: string
  biliLoginBusy: boolean
}>()

const emit = defineEmits<{
  'update:githubToken': [value: string]
  'update:youtubeApiKey': [value: string]
  'update:bilibiliCookie': [value: string]
  bilibiliLogin: []
  clearBilibiliCookie: []
  clearCredential: [kind: Exclude<CredentialKind, 'bilibili_cookie'>]
}>()
</script>

<template>
  <div class="settings-form">
    <div class="setting-section-title">{{ t('settings.section_accounts') }}</div>
    <div class="setting-row" data-setting-key="github_token">
      <label class="setting-label" for="setting-github-token" :data-dirty="dirtyFields.has('github_token') || null">{{ t('settings.github_token') }}</label>
      <div class="credential-input-row">
        <input
          id="setting-github-token"
          type="password"
          :value="githubToken"
          :placeholder="form.github_token_set ? t('settings.github_token_set') : t('settings.github_token_input')"
          class="setting-input"
          @input="emit('update:githubToken', ($event.target as HTMLInputElement).value)"
        />
        <button
          v-if="form.github_token_set && !githubToken"
          type="button"
          class="btn-secondary credential-action-btn"
          data-testid="clear-github-token"
          @click="emit('clearCredential', 'github_token')"
        >
          {{ t('settings.credential_clear') }}
        </button>
      </div>
      <span class="setting-note">{{ t('settings.github_token_note') }}</span>
    </div>
    <div class="setting-row" data-setting-key="youtube_api_key">
      <label class="setting-label" for="setting-youtube-api-key" :data-dirty="dirtyFields.has('youtube_api_key') || null">{{ t('settings.youtube_api_key') }}</label>
      <div class="credential-input-row">
        <input
          id="setting-youtube-api-key"
          type="password"
          :value="youtubeApiKey"
          :placeholder="form.youtube_api_key_set ? t('settings.youtube_api_key_set') : t('settings.youtube_api_key_input')"
          class="setting-input"
          @input="emit('update:youtubeApiKey', ($event.target as HTMLInputElement).value)"
        />
        <button
          v-if="form.youtube_api_key_set && !youtubeApiKey"
          type="button"
          class="btn-secondary credential-action-btn"
          data-testid="clear-youtube-api-key"
          @click="emit('clearCredential', 'youtube_api_key')"
        >
          {{ t('settings.credential_clear') }}
        </button>
      </div>
      <span class="setting-note">{{ t('settings.youtube_api_key_note') }}</span>
    </div>
    <div class="setting-row" data-setting-key="bilibili_cookie">
      <label class="setting-label" for="setting-bilibili-cookie" :data-dirty="dirtyFields.has('bilibili_cookie') || null">{{ t('settings.bilibili_cookie') }}</label>
      <div class="credential-input-row">
        <input
          id="setting-bilibili-cookie"
          type="password"
          :value="bilibiliCookie"
          :placeholder="form.bilibili_cookie_set ? t('settings.bilibili_cookie_set') : t('settings.bilibili_cookie_input')"
          class="setting-input"
          @input="emit('update:bilibiliCookie', ($event.target as HTMLInputElement).value)"
        />
        <button type="button" class="btn-secondary credential-action-btn bili-login-btn" :disabled="biliLoginBusy" @click="emit('bilibiliLogin')">
          {{ biliLoginBusy ? t('settings.bilibili_login_waiting') : t('settings.bilibili_login_btn') }}
        </button>
        <button
          v-if="form.bilibili_cookie_set && !bilibiliCookie"
          type="button"
          class="btn-secondary credential-action-btn bili-clear-btn"
          @click="emit('clearBilibiliCookie')"
        >
          {{ t('settings.bilibili_cookie_clear') }}
        </button>
      </div>
      <span class="setting-note">{{ t('settings.bilibili_cookie_note') }}</span>
    </div>
  </div>
</template>
