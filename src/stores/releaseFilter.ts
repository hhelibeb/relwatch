import { ref, watch } from 'vue'
import { defineStore } from 'pinia'
import type {
  ViewMode,
  ReleaseStatusFilter,
  ReleaseSourceFilter,
  ReleaseFlagFilter,
  ReleaseVersionFilter,
} from '../components/releaseTypes'
import {
  loadReleaseViewState,
  saveReleaseViewState,
  loadExpandedRepos,
  saveExpandedRepos,
} from '../utils/releaseViewStorage'
import { t } from '../i18n'
import { useUiStore } from './ui'

export const useReleaseFilterStore = defineStore('releaseFilter', () => {
  const initial = loadReleaseViewState()

  const search = ref('')
  const viewMode = ref<ViewMode>(initial.viewMode)
  const statusFilter = ref<ReleaseStatusFilter>(initial.statusFilter)
  const sourceFilter = ref<ReleaseSourceFilter>(initial.sourceFilter)
  const flagFilter = ref<ReleaseFlagFilter>(initial.flagFilter)
  const versionFilter = ref<ReleaseVersionFilter>(initial.versionFilter)
  const expandedRepos = ref<Set<string>>(loadExpandedRepos())

  // 通知下钻定位状态机
  const focusTarget = ref<number | null>(null)
  const focusToken = ref(0)
  // 跨 Tab 跳回版本列表（如源卡片「查看版本/未读」）的导航计数，用于通知 ReleaseTab 退出二级详情
  const listNavToken = ref(0)

  // 挂起持久化计数：允许批量临时重置筛选而不覆盖用户持久化的默认视图偏好
  let persistSuspendDepth = 0

  function runWithoutPersist(fn: () => void): void {
    persistSuspendDepth++
    try {
      fn()
    } finally {
      persistSuspendDepth--
    }
  }

  function hydrateFromStorage(): void {
    const saved = loadReleaseViewState()
    runWithoutPersist(() => {
      viewMode.value = saved.viewMode
      statusFilter.value = saved.statusFilter
      sourceFilter.value = saved.sourceFilter
      flagFilter.value = saved.flagFilter
      versionFilter.value = saved.versionFilter
    })
    expandedRepos.value = loadExpandedRepos()
  }

  function persistViewState(): void {
    if (persistSuspendDepth > 0) return
    saveReleaseViewState({
      viewMode: viewMode.value,
      statusFilter: statusFilter.value,
      sourceFilter: sourceFilter.value,
      flagFilter: flagFilter.value,
      versionFilter: versionFilter.value,
    })
  }

  watch(
    [viewMode, statusFilter, sourceFilter, flagFilter, versionFilter],
    () => persistViewState(),
    { flush: 'sync' },
  )

  function toggleExpandedRepo(key: string): void {
    const next = new Set(expandedRepos.value)
    if (next.has(key)) next.delete(key)
    else next.add(key)
    expandedRepos.value = next
    saveExpandedRepos(next)
  }

  function setExpandedRepo(key: string, expanded: boolean): void {
    const next = new Set(expandedRepos.value)
    if (expanded) next.add(key)
    else next.delete(key)
    expandedRepos.value = next
    saveExpandedRepos(next)
  }

  /** 整批替换展开集合（全展开 / 全折叠）：逐项 toggle 会反复落盘。 */
  function replaceExpandedRepos(keys: Iterable<string>): void {
    const next = new Set(keys)
    expandedRepos.value = next
    saveExpandedRepos(next)
  }

  function openSourceReleases(query: string): void {
    search.value = query
    statusFilter.value = 'all'
    listNavToken.value++
    useUiStore().activeTab = 'releases'
  }

  function openSourceUnreadReleases(query: string): void {
    search.value = query
    statusFilter.value = 'unread'
    listNavToken.value++
    useUiStore().activeTab = 'releases'
  }

  function focusReleaseById(id: number): void {
    focusTarget.value = id
    focusToken.value++
    useUiStore().activeTab = 'releases'
  }

  function consumeFocus(): void {
    focusTarget.value = null
  }

  function reportFocusNotFound(): void {
    if (focusTarget.value === null) return
    focusTarget.value = null
    useUiStore().showToast(t('release.focus_missing'))
  }

  return {
    search,
    viewMode,
    statusFilter,
    sourceFilter,
    flagFilter,
    versionFilter,
    expandedRepos,
    focusTarget,
    focusToken,
    listNavToken,
    runWithoutPersist,
    hydrateFromStorage,
    persistViewState,
    toggleExpandedRepo,
    setExpandedRepo,
    replaceExpandedRepos,
    openSourceReleases,
    openSourceUnreadReleases,
    focusReleaseById,
    consumeFocus,
    reportFocusNotFound,
  }
})
