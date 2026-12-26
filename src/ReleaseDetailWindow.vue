<script setup lang="ts">
import { onMounted, onUnmounted, ref } from 'vue'
import { storeToRefs } from 'pinia'
import { getCurrentWindow } from '@tauri-apps/api/window'
import type { UnlistenFn } from '@tauri-apps/api/event'
import { events } from './bindings'
import { getReleaseDetail, type ReleaseInfo } from './api/releases'
import { useUiStore } from './stores/ui'
import { useSettingsStore } from './stores/settings'
import { applyTheme } from './composables/useTheme'
import { applyFontScale } from './composables/useFontScale'
import { useExternalLinkGuard } from './composables/useExternalLinkGuard'
import { extractErrorMessage } from './services/feedback'
import { setLocale, t } from './i18n'
import ReleaseDetailModal from './components/ReleaseDetailModal.vue'
import AppContextMenu from './components/common/AppContextMenu.vue'
import WindowTitlebar from './components/common/WindowTitlebar.vue'
import EmptyState from './components/common/EmptyState.vue'
import ErrorBlock from './components/common/ErrorBlock.vue'
import SkeletonList from './components/common/SkeletonList.vue'

const ui = useUiStore()
const settingsStore = useSettingsStore()
const { toastMessage, toastVisible, toastStyle } = storeToRefs(ui)

const releaseId = Number(new URLSearchParams(window.location.search).get('releaseId') ?? '')
const release = ref<ReleaseInfo | null>(null)
const windowTitle = ref('RelWatch')
const loading = ref(true)
const loadError = ref('')
const unlisteners: UnlistenFn[] = []
let disposed = false

useExternalLinkGuard()

async function loadRelease() {
  if (!Number.isInteger(releaseId) || releaseId <= 0) {
    loadError.value = t('release.detail_not_found')
    loading.value = false
    return
  }
  loadError.value = ''
  try {
    const next = await getReleaseDetail(releaseId)
    if (disposed) return
    release.value = next
  } catch (e: unknown) {
    if (disposed) return
    // 已有已加载版本时，后台刷新偶发失败不卸载当前详情页，保留阅读状态
    if (!release.value) {
      loadError.value = extractErrorMessage(e)
    }
  } finally {
    if (!disposed) {
      loading.value = false
    }
  }
}

async function closeWindow() {
  try {
    await getCurrentWindow().close()
  } catch {
    // 窗口已关闭或非 Tauri 环境
  }
}

function onGlobalKeydown(e: KeyboardEvent) {
  if (e.isComposing) return
  if ((e.ctrlKey || e.metaKey) && !e.altKey && !e.shiftKey && e.key.toLowerCase() === 'f') {
    if (ui.dispatchFind()) e.preventDefault()
  }
}

onMounted(async () => {
  window.addEventListener('keydown', onGlobalKeydown)
  try {
    const title = await getCurrentWindow().title()
    if (!disposed && title.trim()) {
      windowTitle.value = title
    }
  } catch {
    // 非 Tauri 环境回退默认标题
  }
  await settingsStore.loadSettings()
  if (disposed) return
  applyTheme(settingsStore.settings.theme)
  applyFontScale(settingsStore.settings.font_scale)
  if (settingsStore.settings.language) {
    setLocale(settingsStore.settings.language)
  }
  settingsStore.watchSystemTheme()

  await loadRelease()
  if (disposed) return

  const offs = await Promise.all([
    events.releaseStateChanged.listen((ev) => {
      if (ev.payload === 0 || ev.payload === releaseId) {
        void loadRelease()
      }
    }),
    events.pollCompleted.listen(() => {
      void loadRelease()
    }),
  ])
  if (disposed) {
    for (const off of offs) off()
    return
  }
  unlisteners.push(...offs)
})

onUnmounted(() => {
  disposed = true
  window.removeEventListener('keydown', onGlobalKeydown)
  for (const off of unlisteners) off()
  unlisteners.length = 0
  settingsStore.stopWatchSystemTheme()
  ui.disposeTimers()
})
</script>

<template>
  <div class="standalone-detail-shell">
    <WindowTitlebar :title="windowTitle" />
    <div v-if="loading" class="standalone-detail-state">
      <SkeletonList variant="card" :rows="3" :label="t('common.loading')" />
    </div>
    <div v-else-if="loadError" class="standalone-detail-state">
      <ErrorBlock :message="loadError" :retry-label="t('common.retry')" @retry="loadRelease" />
    </div>
    <div v-else-if="!release" class="standalone-detail-state">
      <EmptyState :title="t('release.detail_not_found')" />
    </div>
    <ReleaseDetailModal
      v-else
      :release="release"
      :position="1"
      :total="1"
      :has-prev="false"
      :has-next="false"
      :standalone="true"
      @close="closeWindow"
      @update="loadRelease"
    />

    <Transition name="toast">
      <div
        v-if="toastVisible"
        class="toast"
        :style="toastStyle"
        role="status"
        aria-live="polite"
        @mouseenter="ui.handleToastMouseEnter"
        @mouseleave="ui.handleToastMouseLeave"
      >{{ toastMessage }}</div>
    </Transition>
    <AppContextMenu />
  </div>
</template>

<style scoped>
.standalone-detail-shell {
  height: 100vh;
  display: flex;
  flex-direction: column;
  background: var(--surface);
  overflow: hidden;
}

/* Vue scoped CSS 会丢弃 :global(...) 之后的选择器后缀，须将整条后代选择器写在 :global() 内，
   并用 html[...] 提高特异性以稳定覆盖 .standalone-detail-shell[data-v-*]。 */
:global(html[data-backdrop="mica"] .standalone-detail-shell) {
  background: transparent;
}

.standalone-detail-state {
  flex: 1;
  min-height: 0;
  padding: 24px;
  background: var(--surface);
}
</style>
