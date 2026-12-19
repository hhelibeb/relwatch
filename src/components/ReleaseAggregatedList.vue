<script setup lang="ts">
import { computed } from 'vue'
import { storeToRefs } from 'pinia'
import type { ReleaseInfo } from '../api/releases'
import type { BodyIndex } from '../utils'
import type { RepoGroup } from './releaseTypes'
import { anchorPositionFromEvent, popupContextMenu, type AppMenuItem } from '../composables/useAppContextMenu'
import { track } from '../composables/useUsageTracking'
import { t } from '../i18n'
import { formatDate, isUnreadStatus } from '../utils'
import { groupReleasesByRepo } from '../utils/releaseGroup'
import { useReleaseFilterStore } from '../stores/releaseFilter'
import { useUiStore } from '../stores/ui'
import { copyTextToClipboard, openReleaseUrl } from '../api/client'
import { extractErrorMessage } from '../services/feedback'
import { getSourceTypeDef, sourceRepoKey } from '../api/source-registry'
import EmptyState from './common/EmptyState.vue'
import ReleaseItem from './ReleaseItem.vue'
import SkeletonList from './common/SkeletonList.vue'

const props = defineProps<{
  releases: ReleaseInfo[]
  isFiltering: boolean
  hasSearchQuery?: boolean
  /** 目录加载中：仅列表为空时渲染骨架 */
  loading?: boolean
  searchQuery?: string
  bodyIndex?: BodyIndex | null
  selectable?: boolean
  selectedIds?: Set<number>
}>()

/** 分组显示名：按注册表 displayName（YouTube 频道名），其余 owner/repo。 */
function repoGroupName(group: RepoGroup): string {
  const first = group.releases[0]
  const name = getSourceTypeDef(first.source_type)?.displayName?.(first.owner, first.repo, first.source_description)
  if (name) return name
  return `${first.owner}/${first.repo}`
}

// open-detail 携带导航序列：聚合视图使用当前仓库分组内的版本序列，
// 保证弹窗「上一版本/下一版本」只在同仓库内导航，不跳到其他仓库
const emit = defineEmits<{
  update: []
  'open-detail': [release: ReleaseInfo, sequence: ReleaseInfo[]]
  'clear-search': []
  'clear-filters': []
  'toggle-select': [releaseId: number, shiftKey: boolean]
  'mark-group-read': [groupName: string, unreadIds: number[]]
  'bulk-context-menu': [e: MouseEvent]
}>()

const ui = useUiStore()

function groupUnreadIds(group: RepoGroup): number[] {
  return group.releases
    .filter(r => isUnreadStatus(r.notification_status, r.snooze_until))
    .map(r => r.id)
}

// 空态分三级：与简单视图同一套口径（首次为空 / 搜索无结果 / 筛选无结果）
const emptyTitle = computed(() =>
  props.hasSearchQuery || props.isFiltering ? t('release.no_match') : t('release.empty'),
)
const emptyDescription = computed(() =>
  props.hasSearchQuery || props.isFiltering ? t('release.no_match_desc') : t('release.empty_desc'),
)
const hasEmptyAction = computed(() => props.hasSearchQuery || props.isFiltering)

function forwardOpenDetail(release: ReleaseInfo) {
  const key = sourceRepoKey(release.source_type, release.owner, release.repo)
  const group = repoGroups.value.find(g => g.key === key)
  emit('open-detail', release, group ? group.releases : [release])
}

// 展开状态归口到 releaseFilter store：批量选择的「可见项」也依赖它，
// 组件内再存一份副本会让选择范围与界面显示不同步
const filterStore = useReleaseFilterStore()
const { expandedRepos } = storeToRefs(filterStore)

const repoGroups = computed(() => groupReleasesByRepo(props.releases))

const allExpanded = computed(() => {
  if (repoGroups.value.length === 0) return false
  return repoGroups.value.every(group => expandedRepos.value.has(group.key))
})

function toggleRepo(key: string) {
  track('aggregated.toggle_repo')
  filterStore.toggleExpandedRepo(key)
}

function expandAll() {
  filterStore.replaceExpandedRepos(repoGroups.value.map(group => group.key))
}

function toggleAllRepos() {
  track('aggregated.expand_all')
  if (allExpanded.value) {
    filterStore.replaceExpandedRepos([])
  } else {
    expandAll()
  }
}

defineExpose({ expandAll })

async function copyLink(url: string) {
  track('release.copy_link')
  try {
    await copyTextToClipboard(url)
  } catch (e: unknown) {
    ui.showToast(t('release.copy_failed') + extractErrorMessage(e))
  }
}

function handleGroupHeaderContextMenu(e: MouseEvent, group: RepoGroup) {
  if (window.getSelection()?.toString().trim()) return
  e.preventDefault()
  e.stopPropagation()
  const expanded = expandedRepos.value.has(group.key)
  const unreadIds = groupUnreadIds(group)
  const latestUrl = group.releases[0].html_url
  const items: AppMenuItem[] = [
    {
      id: 'group-toggle',
      text: expanded ? t('context.collapse_group') : t('context.expand_group'),
      iconHref: '/icons.svg#chevron-down-icon',
      action: () => toggleRepo(group.key),
    },
  ]
  if (unreadIds.length > 0) {
    items.push({
      id: 'group-mark-read',
      text: t('source.mark_all_read', String(unreadIds.length)),
      iconHref: '/icons.svg#check-double-icon',
      action: () => emit('mark-group-read', repoGroupName(group), unreadIds),
    })
  }
  items.push(
    { type: 'separator' },
    { id: 'group-open-latest', text: t('release.open_link'), iconHref: '/icons.svg#link-icon', action: () => handleOpenUrl(latestUrl) },
    { id: 'group-copy-latest', text: t('context.copy_link'), iconHref: '/icons.svg#copy-icon', action: () => copyLink(latestUrl) },
  )
  void popupContextMenu(items, { position: anchorPositionFromEvent(e) })
}

function handleOpenUrl(url: string) {
  track('release.open_link')
  openReleaseUrl(url)
}
</script>

<template>
  <SkeletonList
    v-if="props.loading && repoGroups.length === 0"
    variant="card"
    :rows="2"
    :label="t('common.loading')"
  />
  <EmptyState
    v-else-if="repoGroups.length === 0"
    :title="emptyTitle"
    :description="emptyDescription"
  >
    <template v-if="hasEmptyAction" #actions>
      <button
        v-if="props.hasSearchQuery"
        type="button"
        class="btn-sm"
        @click="emit('clear-search')"
      >{{ t('common.clear_search') }}</button>
      <button
        v-else-if="props.isFiltering"
        type="button"
        class="btn-sm"
        @click="emit('clear-filters')"
      >{{ t('release.filter_clear_all') }}</button>
    </template>
  </EmptyState>
  <div v-else class="repo-toolbar">
    <button class="btn-sm" @click="toggleAllRepos">
      <svg class="toggle-all-icon" :class="{ 'icon-collapse': allExpanded }"><use href="/icons.svg#chevron-down-icon"/></svg>
      {{ allExpanded ? t('release.collapse_all') : t('release.expand_all') }}
    </button>
  </div>
  <div v-for="group in repoGroups" :key="group.key" class="repo-group">
    <div
      class="repo-group-header"
      @click="toggleRepo(group.key)"
      @contextmenu="handleGroupHeaderContextMenu($event, group)"
    >
      <button class="repo-group-toggle" :class="{ expanded: expandedRepos.has(group.key) }" @click.stop="toggleRepo(group.key)">
        <svg><use href="/icons.svg#chevron-down-icon"/></svg>
      </button>
      <span class="repo-name" :title="repoGroupName(group)">{{ repoGroupName(group) }}</span>
      <span class="repo-latest-tag" :class="{ 'is-prerelease': group.releases[0].prerelease }" :title="group.releases[0].tag_name">{{ group.releases[0].tag_name }}</span>
      <button class="btn-icon-link" @click.stop="handleOpenUrl(group.releases[0].html_url)" :title="t('release.open_link')">
        <svg><use href="/icons.svg#link-icon"/></svg>
      </button>
      <span class="repo-latest-date">{{ formatDate(group.releases[0].published_at) }}</span>
      <button
        v-if="groupUnreadIds(group).length > 0"
        type="button"
        class="btn-icon-link repo-mark-read-btn"
        :title="t('release.mark_source_read_tip', repoGroupName(group), String(groupUnreadIds(group).length))"
        :aria-label="t('release.mark_source_read_tip', repoGroupName(group), String(groupUnreadIds(group).length))"
        @click.stop="emit('mark-group-read', repoGroupName(group), groupUnreadIds(group))"
      >
        <svg><use href="/icons.svg#check-double-icon"/></svg>
      </button>
      <span class="repo-meta">{{ t('release.versions', String(group.releases.length)) }}</span>
    </div>
    <div v-if="expandedRepos.has(group.key)" class="repo-group-body">
      <ReleaseItem
        v-for="release in group.releases"
        :key="release.id"
        :release="release"
        :selectable="props.selectable"
        :checked="props.selectedIds?.has(release.id)"
        :search-query="props.searchQuery"
        :body-index="props.bodyIndex"
        @update="emit('update')"
        @open-detail="forwardOpenDetail"
        @toggle-select="(id, shift) => emit('toggle-select', id, shift)"
        @bulk-context-menu="emit('bulk-context-menu', $event)"
      />
    </div>
  </div>
</template>

<style scoped>
.repo-group {
  background: transparent;
  margin-bottom: 4px;
}

.repo-group-header {
  display: flex;
  align-items: center;
  gap: 8px;
  padding: 8px;
  cursor: pointer;
  user-select: none;
  border-radius: var(--radius-sm);
  transition: background var(--dur-hover) var(--ease-out);
}

.repo-group-header:hover {
  background: var(--hover-surface);
}

.repo-group-header .repo-name {
  font-weight: 600;
  font-size: var(--fs-title);
  flex: 1;
  /* 组头宽度不足时用省略号收尾（它自身的完整值靠 title）：长仓库名会把
     右侧的最新版本号/日期/计数整体挤出容器。不设 min-width 保底——
     flex 里它会把短仓库名反而撑宽，多出一段空白 */
  min-width: 0;
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
}

.repo-group-header .repo-latest-tag {
  font-family: var(--mono-font);
  font-weight: 600;
  font-size: var(--fs-meta);
  line-height: 1.45;
  padding: 1px 7px;
  border-radius: var(--radius-sm);
  background: var(--primary-soft-bg);
  border: 1px solid var(--primary-soft-border);
  color: var(--primary-soft-text);
  /* 与卡片同一策略：等权收缩 + 省略号，不设 min-width（它会撑宽短版本号） */
  min-width: 0;
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
}

.repo-group-header .repo-latest-tag.is-prerelease {
  background: var(--neutral-soft-bg);
  border: 1px dashed var(--border-strong);
  color: var(--neutral-soft-text);
}

.repo-group-header .repo-latest-date {
  font-size: var(--fs-meta);
  color: var(--text-muted);
  white-space: nowrap;
}

.repo-group-header .repo-meta {
  font-size: var(--fs-meta);
  color: var(--text-muted);
  white-space: nowrap;
}

.repo-mark-read-btn {
  width: 24px;
  height: 24px;
  margin: 0;
  border-radius: var(--radius-sm);
  flex-shrink: 0;
}

.repo-mark-read-btn:hover {
  background: var(--hover-surface-nested);
  color: var(--primary);
}

@media (hover: hover) {
  .repo-group-header .repo-mark-read-btn {
    opacity: 0;
    pointer-events: none;
    transition: opacity var(--dur-hover) var(--ease-out), background var(--dur-hover) var(--ease-out), color var(--dur-hover) var(--ease-out);
  }

  .repo-group-header:hover .repo-mark-read-btn,
  .repo-group-header:has(:focus-visible) .repo-mark-read-btn {
    opacity: 1;
    pointer-events: auto;
  }
}

.repo-group-toggle {
  display: inline-flex;
  align-items: center;
  justify-content: center;
  width: 24px;
  height: 24px;
  padding: 0;
  border: none;
  background: transparent;
  color: var(--text-muted);
  cursor: pointer;
  transition: transform var(--dur-overlay) var(--ease-out);
}

.repo-group-toggle svg {
  width: 14px;
  height: 14px;
}

.repo-group-toggle.expanded {
  transform: rotate(180deg);
}

.repo-toolbar {
  display: flex;
  justify-content: flex-end;
  margin-bottom: 6px;
}

.repo-toolbar .btn-sm {
  display: inline-flex;
  align-items: center;
  gap: 4px;
}

.toggle-all-icon {
  width: 12px;
  height: 12px;
  transition: transform var(--dur-overlay) var(--ease-out);
}

.icon-collapse {
  transform: rotate(180deg);
}

.repo-group-body {
  border-top: 1px solid var(--border);
  padding: 2px 0 6px;
}

.repo-group-body .release-item {
  border: none;
  border-bottom: 1px solid var(--border);
  border-radius: 0;
  padding: 10px 8px;
  background: transparent;
}

.repo-group-body .release-item:hover {
  background: var(--hover-surface);
}

.repo-group-body .release-item:last-child {
  border-bottom: none;
}
</style>
