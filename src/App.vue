<script setup lang="ts">
import { computed, ref, onMounted, onUnmounted, watch, shallowRef, nextTick, type Component, type Ref } from 'vue'
import { storeToRefs } from 'pinia'
import { readText } from '@tauri-apps/plugin-clipboard-manager'
import { syncSourceCapabilities } from './api/sources'
import { copyTextToClipboard } from './api/client'
import { mountEventBridge } from './api/event-bridge'
import { t, tm } from './i18n'
import { anchorPositionFromEvent, closeActiveContextMenu, popupContextMenu, type AppMenuItem } from './composables/useAppContextMenu'
import AppContextMenu from './components/common/AppContextMenu.vue'
import WindowTitlebar from './components/common/WindowTitlebar.vue'
import { useTransientUiGuard } from './composables/useTransientUiGuard'
import { useEscapeToTray } from './composables/useEscapeToTray'
import { useExternalLinkGuard } from './composables/useExternalLinkGuard'
import { applyTheme } from './composables/useTheme'
import { flushUsageTrackingNow, track } from './composables/useUsageTracking'
import { AGENT_DIVIDER_WIDTH, useAgentPanelLayout } from './composables/useAgentPanelLayout'
import { hasOpenModalOverlay, isEditableTarget } from './utils/dom'
import { extractErrorMessage } from './services/feedback'
import { useUiStore, type AppTab } from './stores/ui'
import { useCatalogStore } from './stores/catalog'
import { useSettingsStore } from './stores/settings'
import { useReleaseFilterStore } from './stores/releaseFilter'
import { useAgentStore } from './stores/agent'
import { useAutomationStore } from './stores/automation'
import { useAppUpdateStore } from './stores/appUpdate'
import SourceTab from './components/SourceTab.vue'
import ReleaseTab from './components/ReleaseTab.vue'
import AutomationTab from './components/AutomationTab.vue'
import LogTab from './components/LogTab.vue'
import SettingsTab from './components/SettingsTab.vue'
import AgentWorkspace from './components/AgentWorkspace.vue'
import UpdateNotesModal from './components/UpdateNotesModal.vue'

const ui = useUiStore()
const catalog = useCatalogStore()
const settingsStore = useSettingsStore()
const releaseFilter = useReleaseFilterStore()
const agentStore = useAgentStore()
const automationStore = useAutomationStore()
const appUpdate = useAppUpdateStore()

const {
  activeTab,
  logRefreshKey,
  toastMessage,
  toastVisible,
  toastStyle,
  countdown,
} = storeToRefs(ui)
const {
  sources,
  releases,
  sourcesLoading,
  sourcesError,
  releasesLoading,
  releasesError,
  agentConfig,
  polling,
  sourceChecking,
  agentEnabled,
  unreadReleaseCounts,
  totalReleaseCounts,
} = storeToRefs(catalog)
const { settings, minimizeToTray } = storeToRefs(settingsStore)
const {
  search: releaseSearch,
  statusFilter: releaseStatusFilter,
  focusTarget,
  focusToken: focusReleaseToken,
} = storeToRefs(releaseFilter)

const appMainEl = ref<HTMLElement | null>(null)
const mainScrolled = ref(false)
function onMainScroll(e: Event) {
  const el = e.currentTarget as HTMLElement
  mainScrolled.value = el.scrollTop > 0
}

const releaseDetailOpen = ref(false)
const isReleaseDetailLocked = computed(() => activeTab.value === 'releases' && releaseDetailOpen.value)
watch(isReleaseDetailLocked, (locked) => {
  if (!locked) return
  mainScrolled.value = false
  if (appMainEl.value) appMainEl.value.scrollTop = 0
})

const {
  agentPanelOpen,
  agentPanelSeed,
  agentPanelWidth,
  agentPanelVisible,
  dividerDragging,
  mainWidth,
  onDividerMouseDown,
  openAgentWorkspace,
  closeAgentPanel,
  toggleAgentWorkspace,
} = useAgentPanelLayout({
  agentEnabled,
  onError: (msg) => ui.showToast(msg),
})

watch(
  [agentPanelVisible, agentPanelWidth],
  ([visible, width]) => {
    ui.setAgentPanelOffset(visible, width, AGENT_DIVIDER_WIDTH)
  },
  { immediate: true },
)

watch(
  agentPanelOpen,
  (open) => {
    agentStore.panelOpen = open
  },
  { immediate: true },
)

agentStore.bindPanelHandlers({
  open: (seed) => {
    void openAgentWorkspace(seed)
  },
  toggle: () => {
    void toggleAgentWorkspace()
  },
})

const releaseTab = ref<InstanceType<typeof ReleaseTab> | null>(null)
const unlisteners: (() => void)[] = []

const showStatsDev = ref(false)
const StatsDevPanelComp = shallowRef<Component | null>(null) as Ref<Component | null>

async function toggleStatsDev() {
  if (!import.meta.env.DEV) return
  if (!StatsDevPanelComp.value) {
    const mod = await import('./dev/StatsDevPanel.vue')
    StatsDevPanelComp.value = mod.default as Component
  }
  showStatsDev.value = !showStatsDev.value
}

const TAB_KEYS: Record<string, AppTab> = {
  '1': 'sources',
  '2': 'releases',
  '3': 'logs',
  '4': 'settings',
  '5': 'automation',
}

function selectTab(tab: AppTab) {
  if (activeTab.value === tab) {
    if (tab === 'releases' && !hasOpenModalOverlay()) releaseTab.value?.exitDetailView?.()
    return
  }
  activeTab.value = tab
  track(`nav.tab_${tab}`)
}

function onGlobalKeydown(e: KeyboardEvent) {
  if (e.isComposing) return
  if (import.meta.env.DEV && e.ctrlKey && e.shiftKey && (e.key === 'U' || e.key === 'u')) {
    e.preventDefault()
    void toggleStatsDev()
    return
  }
  if (!e.ctrlKey || e.altKey || e.metaKey || e.shiftKey) return
  const key = e.key.toLowerCase()
  if (key === 'f') {
    e.preventDefault()
    if (ui.dispatchFind()) return
    activeTab.value = 'releases'
    void nextTick(() => releaseTab.value?.focusSearch())
  } else if (key === 'r') {
    e.preventDefault()
    void catalog.handlePoll()
  } else if (TAB_KEYS[key]) {
    if (TAB_KEYS[key] === 'automation' && !automationStore.enabled) return
    e.preventDefault()
    selectTab(TAB_KEYS[key])
  }
}

async function handleCopySelection(text: string) {
  if (!text) return
  try {
    await copyTextToClipboard(text)
  } catch (e: unknown) {
    ui.showToast(t('release.copy_failed') + extractErrorMessage(e))
  }
}

function handleSendSelectionToAgent(text: string) {
  if (!text || !agentEnabled.value) return
  track('agent.send_selection')
  agentStore.openWorkspace({ text })
}

async function execInputAction(el: HTMLElement, actionId: 'cut' | 'copy' | 'paste' | 'selectAll') {
  el.focus()
  if (actionId === 'cut') {
    document.execCommand('cut')
  } else if (actionId === 'copy') {
    document.execCommand('copy')
  } else if (actionId === 'paste') {
    try {
      const text = await readText()
      document.execCommand('insertText', false, text)
    } catch {
      // 静默失败
    }
  } else if (actionId === 'selectAll') {
    document.execCommand('selectAll')
  }
}

function openInputContextMenu(target: HTMLElement, e: MouseEvent) {
  void popupContextMenu(
    [
      { id: 'input-cut', text: t('context.cut'), accelerator: 'CmdOrCtrl+X', action: () => execInputAction(target, 'cut') },
      { id: 'input-copy', text: t('context.copy'), accelerator: 'CmdOrCtrl+C', action: () => execInputAction(target, 'copy') },
      { id: 'input-paste', text: t('context.paste'), accelerator: 'CmdOrCtrl+V', action: () => execInputAction(target, 'paste') },
      { type: 'separator' },
      { id: 'input-select-all', text: t('context.select_all'), accelerator: 'CmdOrCtrl+A', action: () => execInputAction(target, 'selectAll') },
    ],
    { position: anchorPositionFromEvent(e) },
  )
}

function openSelectionContextMenu(selected: string, e: MouseEvent) {
  const items: AppMenuItem[] = [
    {
      id: 'selection-copy',
      text: t('context.copy'),
      iconHref: '/icons.svg#copy-icon',
      accelerator: 'CmdOrCtrl+C',
      action: () => handleCopySelection(selected),
    },
  ]
  if (agentEnabled.value) {
    items.push({
      id: 'selection-send-agent',
      text: t('context.send_selection_to_agent'),
      iconHref: '/icons.svg#agent-icon',
      action: () => handleSendSelectionToAgent(selected),
    })
  }
  void popupContextMenu(items, { position: anchorPositionFromEvent(e) })
}

async function loadAll() {
  await Promise.allSettled([
    catalog.loadSources(),
    catalog.loadReleases(),
    settingsStore.loadSettings(),
    catalog.loadAgentConfig(),
    automationStore.loadSettings(),
    automationStore.loadRules(),
  ])
}

watch(
  () => settingsStore.loaded && settingsStore.settings.auto_check_update,
  (enabled) => {
    appUpdate.syncAutoCheckSchedule(enabled, import.meta.env.DEV)
  },
  { immediate: true },
)

async function handleInstallUpdateFromModal() {
  ui.openSettingsSubtab('about')
  await appUpdate.downloadAndInstall()
}

async function handleSettingsUpdated(pollChanged: boolean, forceReload?: boolean) {
  if (pollChanged) ui.startCountdown()
  if (forceReload) {
    await settingsStore.loadSettings()
    void catalog.loadSources()
    void catalog.loadReleases()
    void automationStore.loadSettings()
    void automationStore.loadRules()
  }
  ui.refreshLogs()
  applyTheme(settingsStore.settings.theme)
}

function handleSourceCheckResult(count: number) {
  if (count === 0) {
    ui.showToast(t('app.already_latest'))
  } else {
    ui.showToast(t('app.new_found', String(count)))
  }
}

useEscapeToTray(minimizeToTray)
useTransientUiGuard({
  onInvalidate: ui.invalidateToastHover,
})
useExternalLinkGuard()

let appDisposed = false

onMounted(async () => {
  window.addEventListener('keydown', onGlobalKeydown)
  unlisteners.push(() => window.removeEventListener('keydown', onGlobalKeydown))

  const unmountEvents = await mountEventBridge()
  if (appDisposed) {
    unmountEvents()
    return
  }
  unlisteners.push(unmountEvents)

  syncSourceCapabilities()
  await loadAll()
  if (appDisposed) return
  settingsStore.watchSystemTheme()
  ui.startCountdown()

  const handleContextMenu = (e: MouseEvent) => {
    const target = e.target as HTMLElement
    if (isEditableTarget(target)) {
      e.preventDefault()
      openInputContextMenu(target, e)
      return
    }
    const selection = window.getSelection()
    const selected = selection && selection.toString().trim()
    if (selected) {
      e.preventDefault()
      openSelectionContextMenu(selected, e)
      return
    }
    e.preventDefault()
  }
  document.addEventListener('contextmenu', handleContextMenu)
  unlisteners.push(() => document.removeEventListener('contextmenu', handleContextMenu))
})

onUnmounted(() => {
  appDisposed = true
  void closeActiveContextMenu()
  for (const unlisten of unlisteners) {
    unlisten()
  }
  unlisteners.length = 0
  agentStore.bindPanelHandlers({ open: () => {}, toggle: () => {} })
  catalog.cancelScheduled()
  automationStore.cancelScheduled()
  ui.disposeTimers()
  appUpdate.stopAutoCheckSchedule()
  settingsStore.stopWatchSystemTheme()
  void flushUsageTrackingNow()
})
</script>

<template>
  <div class="app-frame">
    <WindowTitlebar title="RelWatch" />
    <div class="app-shell">
    <div
      class="app-main-col"
      :style="agentPanelVisible ? { flex: '0 1 auto', width: mainWidth + 'px' } : undefined"
    >
      <div class="app">
        <header class="app-header">
          <div class="header-bar">
            <nav class="tabs">
              <button :class="{ active: activeTab === 'sources' }" :title="t('tab.sources') + ' (Ctrl+1)'" @click="selectTab('sources')"><svg class="tab-icon"><use href="/icons.svg#sources-icon" /></svg>{{ t('tab.sources') }}</button>
              <button :class="{ active: activeTab === 'releases' }" :title="t('tab.releases') + ' (Ctrl+2)'" @click="selectTab('releases')"><svg class="tab-icon"><use href="/icons.svg#release-icon" /></svg>{{ t('tab.releases') }}</button>
              <button :class="{ active: activeTab === 'logs' }" :title="t('tab.logs') + ' (Ctrl+3)'" @click="selectTab('logs')"><svg class="tab-icon"><use href="/icons.svg#log-icon" /></svg>{{ t('tab.logs') }}</button>
              <button :class="{ active: activeTab === 'settings' }" :title="t('tab.settings') + ' (Ctrl+4)'" @click="selectTab('settings')"><svg class="tab-icon"><use href="/icons.svg#settings-icon" /></svg>{{ t('tab.settings') }}</button>
              <button
                v-if="automationStore.enabled"
                :class="{ active: activeTab === 'automation' }"
                :title="t('tab.automation') + ' (Ctrl+5)'"
                @click="selectTab('automation')"
              >
                <svg class="tab-icon"><use href="/icons.svg#automation-icon" /></svg>
                {{ t('tab.automation') }}
                <span v-if="automationStore.hasRunning" class="tab-status-dot is-running"></span>
                <span v-else-if="automationStore.paused" class="tab-status-dot is-paused"></span>
              </button>
            </nav>
            <div class="header-top-actions">
              <button
                v-if="appUpdate.hasAvailableUpdate"
                type="button"
                class="header-update-badge"
                data-testid="header-update-badge"
                :title="tm('update.header_badge_title', { version: `v${appUpdate.notesVersion}` })"
                @click="appUpdate.openUpdateModal()"
              >
                <span class="header-update-dot" aria-hidden="true"></span>
                <span>v{{ appUpdate.notesVersion }}</span>
              </button>
              <span
                v-if="countdown"
                class="countdown-text"
                :title="t('app.next_check') + countdown"
              >
                <svg class="countdown-icon" viewBox="0 0 16 16" aria-hidden="true">
                  <circle cx="8" cy="8" r="6" fill="none" stroke="currentColor" stroke-width="1.4" />
                  <path d="M8 4.8V8l2.2 1.4" fill="none" stroke="currentColor" stroke-width="1.4" stroke-linecap="round" stroke-linejoin="round" />
                </svg>
                <span>{{ countdown }}</span>
              </span>
              <button
                v-if="agentConfig?.enabled"
                class="release-agent-btn"
                :class="{ open: agentPanelOpen }"
                :title="agentPanelOpen ? t('agent.collapse_workspace') : t('agent.expand_workspace')"
                @click="toggleAgentWorkspace"
              >
                <svg class="release-agent-btn-icon"><use href="/icons.svg#agent-icon" /></svg>
                <svg class="release-agent-btn-arrow"><use :href="agentPanelOpen ? '/icons.svg#chevron-left-icon' : '/icons.svg#chevron-right-icon'" /></svg>
              </button>
              <span v-if="agentConfig?.enabled" class="header-actions-divider"></span>
              <button class="btn-primary header-check-btn" :disabled="polling || sourceChecking" :title="t('app.check_now') + ' (Ctrl+R)'" @click="catalog.handlePoll()">
                <svg class="header-check-icon" :class="{ spinning: polling || sourceChecking }" aria-hidden="true"><use href="/icons.svg#refresh-icon" /></svg>
                <span>{{ polling || sourceChecking ? t('app.checking') : t('app.check_now') }}</span>
              </button>
            </div>
          </div>
        </header>

        <main
          ref="appMainEl"
          class="app-main"
          :class="{ 'is-scrolled': mainScrolled, 'is-detail-locked': isReleaseDetailLocked }"
          @scroll.passive="onMainScroll"
        >
          <div v-show="activeTab === 'sources'">
            <SourceTab
              :sources="sources"
              :polling="polling || sourceChecking"
              :unread-release-counts="unreadReleaseCounts"
              :total-release-counts="totalReleaseCounts"
              :show-source-type-icons="settings.show_source_type_icons"
              :loading="sourcesLoading"
              :load-error="sourcesError"
              @update="catalog.loadSources(); catalog.scheduleLoadReleases(); ui.scheduleRefreshLogs()"
              @check-result="handleSourceCheckResult"
              @check-busy="sourceChecking = $event"
              @open-releases="releaseFilter.openSourceReleases"
              @open-unread-releases="releaseFilter.openSourceUnreadReleases"
            />
          </div>
          <div v-show="activeTab === 'releases'" :class="{ 'app-tab-pane-fill': isReleaseDetailLocked }">
            <ReleaseTab
              ref="releaseTab"
              v-model:search="releaseSearch"
              v-model:statusFilter="releaseStatusFilter"
              :releases="releases"
              :active="activeTab === 'releases'"
              :focus-target="focusTarget"
              :focus-token="focusReleaseToken"
              :loading="releasesLoading"
              :load-error="releasesError"
              @focus-consumed="releaseFilter.consumeFocus"
              @focus-not-found="releaseFilter.reportFocusNotFound"
              @reload="catalog.loadReleases"
              @detail-open-change="releaseDetailOpen = $event"
              @update="catalog.scheduleLoadReleases(); ui.scheduleRefreshLogs()"
            />
          </div>
          <div v-show="activeTab === 'logs'">
            <LogTab :refresh-key="logRefreshKey" @update="ui.refreshLogs()" />
          </div>
          <div v-if="automationStore.enabled" v-show="activeTab === 'automation'">
            <AutomationTab :active="activeTab === 'automation'" />
          </div>
          <div v-show="activeTab === 'settings'">
            <SettingsTab
              :settings="settings"
              :active="activeTab === 'settings'"
              :render-update-modal="false"
              @update="handleSettingsUpdated"
              @agent-config-changed="catalog.loadAgentConfig()"
            />
          </div>
        </main>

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
        <UpdateNotesModal
          v-if="appUpdate.showNotes"
          :version="appUpdate.notesVersion"
          :date="appUpdate.notesDate"
          :body="appUpdate.notesBody"
          :can-install="appUpdate.hasAvailableUpdate"
          :busy="appUpdate.busy"
          @install="handleInstallUpdateFromModal"
          @close="appUpdate.showNotes = false"
        />
        <StatsDevPanelComp v-if="showStatsDev && StatsDevPanelComp" @close="showStatsDev = false" />
      </div>
    </div>
    <div
      v-if="agentPanelVisible"
      class="agent-divider"
      :class="{ dragging: dividerDragging }"
      :title="t('agent.resize_divider_title')"
      @mousedown="onDividerMouseDown"
    ></div>
    <AgentWorkspace v-if="agentPanelVisible" :seed="agentPanelSeed" :width="agentPanelWidth" @close="closeAgentPanel" />
    </div>
  </div>
</template>

<style scoped>
.app-frame {
  height: 100vh;
  display: flex;
  flex-direction: column;
  overflow: hidden;
}
.app-shell {
  flex: 1;
  min-height: 0;
  display: flex;
  overflow: hidden;
  background: var(--bg);
}
.app-main-col {
  flex: 1 1 auto;
  min-width: 710px;
  display: flex;
  overflow: hidden;
}
.app-main-col .app {
  flex: 1;
  min-width: 0;
  height: 100%;
}

.app-tab-pane-fill {
  flex: 1;
  min-height: 0;
  display: flex;
  flex-direction: column;
}

.header-top-actions {
  display: flex;
  align-items: center;
  gap: 10px;
  flex-shrink: 0;
}

.header-update-badge {
  display: inline-flex;
  align-items: center;
  gap: 5px;
  padding: 3px 8px;
  border: 1px solid color-mix(in srgb, var(--primary) 40%, var(--border));
  border-radius: var(--radius-pill);
  background: color-mix(in srgb, var(--primary) 10%, transparent);
  color: var(--primary);
  font-size: var(--fs-caption);
  font-weight: 600;
  line-height: 1.2;
  cursor: pointer;
  white-space: nowrap;
  transition: background var(--dur-state) var(--ease-out), border-color var(--dur-state) var(--ease-out);
}

.header-update-badge:hover {
  background: color-mix(in srgb, var(--primary) 18%, transparent);
  border-color: var(--primary);
}

.header-update-dot {
  width: 6px;
  height: 6px;
  border-radius: 50%;
  background: var(--primary);
  flex-shrink: 0;
}

.header-actions-divider {
  width: 1px;
  height: 16px;
  background: var(--border);
  flex-shrink: 0;
}

.header-check-btn {
  display: inline-flex;
  align-items: center;
  gap: 5px;
  padding: 5px 12px;
  white-space: nowrap;
}

.header-check-icon {
  width: 13px;
  height: 13px;
  flex-shrink: 0;
}

.header-check-icon.spinning {
  animation: header-spin 0.9s linear infinite;
}

@container (max-width: 680px) {
  .header-check-btn {
    padding: 6px 8px;
  }

  .header-check-btn span {
    display: none;
  }
}

@keyframes header-spin {
  from { transform: rotate(0deg); }
  to { transform: rotate(360deg); }
}

@media (prefers-reduced-motion: reduce) {
  .header-check-icon.spinning {
    animation: none;
  }
}

.agent-divider {
  flex: 0 0 1px;
  cursor: col-resize;
  background: transparent;
  position: relative;
  z-index: var(--z-sticky);
}
.agent-divider::before {
  content: '';
  position: absolute;
  top: 0;
  bottom: 0;
  left: 50%;
  width: 1px;
  transform: translateX(-50%);
  background: var(--border);
  transition: background var(--dur-state) var(--ease-out), width var(--dur-hover) var(--ease-out);
}
.agent-divider:hover::before,
.agent-divider.dragging::before {
  width: 2px;
  background: var(--primary);
}
.agent-divider::after {
  content: '';
  position: absolute;
  inset: 0 -3px;
}

.toast {
  position: fixed;
  bottom: 20px;
  z-index: var(--z-toast);
  padding: 9px 18px;
  background: var(--ink);
  color: var(--on-ink);
  border-radius: var(--radius);
  font-size: var(--fs-body);
  box-shadow: var(--shadow-lg);
  overflow-wrap: anywhere;
  user-select: text;
  -webkit-user-select: text;
}

.toast-enter-active {
  transition: all var(--dur-overlay) var(--ease-out);
}

.toast-leave-active {
  transition: all var(--dur-overlay) var(--ease-out);
}

.toast-enter-from {
  opacity: 0;
  transform: translateX(60px);
}

.toast-leave-to {
  opacity: 0;
  transform: translateX(60px);
}

.tab-status-dot {
  width: 6px;
  height: 6px;
  border-radius: 50%;
  margin-left: 4px;
  display: inline-block;
}

.tab-status-dot.is-running {
  background: var(--primary);
}

.tab-status-dot.is-paused {
  background: var(--text-muted);
}
</style>
