<script setup lang="ts">
import { storeToRefs } from 'pinia'
import { t } from '../../i18n'
import { formatDate } from '../../utils'
import { useAgentStore } from '../../stores/agent'
import AppIcon from '../ui/AppIcon.vue'

const agent = useAgentStore()
const {
  sidebarOpen,
  sessions,
  visibleSessions,
  activeKey,
  sessionQuery,
  sessionOriginFilter,
  hasAutomationSessions,
  renamingKey,
  renameInput,
} = storeToRefs(agent)

function onSessionContextMenu(e: MouseEvent, key: string): void {
  if (renamingKey.value === key) return
  if (window.getSelection()?.toString().trim()) return
  e.preventDefault()
  e.stopPropagation()
  agent.openSessionMenu(key, e)
}

function onMoreKeydown(e: KeyboardEvent, key: string): void {
  if (e.key === 'ArrowDown' || e.key === 'ContextMenu' || (e.shiftKey && e.key === 'F10')) {
    e.preventDefault()
    e.stopPropagation()
    agent.openSessionMenu(key, e, true)
  }
}

/** 重命名输入框的回车确认。
 *  必须放过输入法组合中的回车（中文选词确认）：此刻 v-model 还没拿到候选词，
 *  直接提交会把组合前的旧文本存下并关掉输入框。Vue 的 @keydown.enter 不过滤组合态。 */
function onRenameEnter(e: KeyboardEvent): void {
  if (e.isComposing) return
  e.preventDefault()
  agent.commitRename()
}

/** 重命名输入框的 Esc 取消。
 *  组词中的 Esc 属于输入法（取消候选框），不该顺手退出重命名——与 useEscapeToTray
 *  第 1 层（isComposing 直接放过）保持同一口径。 */
function onRenameEscape(e: KeyboardEvent): void {
  if (e.isComposing) return
  e.preventDefault()
  agent.cancelRename()
}
</script>

<template>
  <aside class="agent-ws-sidebar" :class="{ collapsed: !sidebarOpen }">
    <div class="agent-ws-sidebar-title">{{ t('agent.session_list') }}</div>
    <div v-if="sessions.length > 1" class="agent-ws-session-search">
      <input
        v-model="sessionQuery"
        class="agent-ws-session-search-input"
        type="search"
        :placeholder="t('agent.session_search_placeholder')"
        :aria-label="t('agent.session_search')"
      />
    </div>
    <div v-if="hasAutomationSessions" class="agent-ws-session-filter">
      <button
        type="button"
        class="agent-ws-filter-pill"
        :class="{ active: sessionOriginFilter === 'all' }"
        @click="sessionOriginFilter = 'all'"
      >{{ t('agent.session_filter_all') }}</button>
      <button
        type="button"
        class="agent-ws-filter-pill"
        :class="{ active: sessionOriginFilter === 'manual' }"
        @click="sessionOriginFilter = 'manual'"
      >{{ t('agent.session_filter_manual') }}</button>
      <button
        type="button"
        class="agent-ws-filter-pill"
        :class="{ active: sessionOriginFilter === 'auto' }"
        @click="sessionOriginFilter = 'auto'"
      >{{ t('agent.session_filter_auto') }}</button>
    </div>
    <ul class="agent-ws-session-list">
      <li
        v-for="s in visibleSessions"
        :key="s.key"
        class="agent-ws-session-item"
        :class="{ active: s.key === activeKey, draft: s.draft }"
        :title="s.title"
        @click="agent.switchSession(s.key)"
        @contextmenu="onSessionContextMenu($event, s.key)"
      >
        <input
          v-if="renamingKey === s.key"
          :ref="(el) => agent.setRenameEl(el, s.key)"
          v-model="renameInput"
          class="agent-ws-rename-input"
          type="text"
          data-esc-local
          :placeholder="t('agent.session_rename_placeholder')"
          @click.stop
          @keydown.enter="onRenameEnter"
          @keydown.esc="onRenameEscape"
          @blur="agent.commitRename()"
        />
        <template v-else>
          <span class="agent-ws-session-name">
            {{ s.title }}
            <span
              v-if="s.state"
              class="agent-ws-session-dot"
              :class="`st-${s.state.status}`"
              :title="s.state.status === 'running' ? t('agent.session_running_hint') : t('agent.session_queued_hint', String(s.state.position))"
            >{{ s.state.status === 'running' ? t('agent.status_running') : t('agent.queue_position', String(s.state.position)) }}</span>
            <span v-if="s.recovered" class="agent-ws-session-badge" :title="t('agent.session_recovered_hint')">
              {{ t('agent.session_recovered') }}
            </span>
            <span
              v-else-if="s.origin === 'automation'"
              class="agent-ws-session-badge agent-ws-session-badge-auto"
              :title="s.automationRuleName || t('agent.session_auto_hint')"
            >
              {{ t('agent.session_auto_badge') }}
            </span>
          </span>
          <span class="agent-ws-session-time">{{ formatDate(new Date(s.updatedAt).toISOString()) }}</span>
          <button
            class="agent-ws-session-more"
            aria-haspopup="menu"
            :title="t('agent.session_menu')"
            @click.stop="agent.openSessionMenu(s.key, $event, true)"
            @keydown="onMoreKeydown($event, s.key)"
          >
            <svg viewBox="0 0 16 16"><circle cx="3.5" cy="8" r="1.1" fill="currentColor"/><circle cx="8" cy="8" r="1.1" fill="currentColor"/><circle cx="12.5" cy="8" r="1.1" fill="currentColor"/></svg>
          </button>
        </template>
      </li>
      <li v-if="sessions.length === 0" class="agent-ws-session-empty">{{ t('agent.session_empty') }}</li>
      <li v-else-if="visibleSessions.length === 0" class="agent-ws-session-empty">{{ t('agent.session_no_match') }}</li>
    </ul>
    <button v-if="sessions.length > 1" class="agent-ws-session-clear" :title="t('agent.session_clear')" @click="agent.handleClearSessions()">
      <AppIcon name="close-icon" :size="10" />
      {{ t('agent.session_clear') }}
    </button>
  </aside>
</template>

<style scoped>
/* 会话侧栏：位于聊天区右侧（次要内容靠边，不挡主界面与对话之间）
 * collapsed 时宽度收缩为 0，聊天区占满整个工作区 */
.agent-ws-sidebar {
  width: 140px;
  flex-shrink: 0;
  border-left: 1px solid var(--border);
  background: var(--bg-subtle);
  display: flex;
  flex-direction: column;
  min-height: 0;
  overflow: hidden;
  transition: width var(--dur-state) var(--ease-out), opacity var(--dur-state) var(--ease-out), border-left-width var(--dur-state) var(--ease-out);
}
.agent-ws-sidebar.collapsed {
  width: 0;
  opacity: 0;
  border-left-width: 0;
}
.agent-ws-sidebar > * {
  flex-shrink: 0;
}
.agent-ws-sidebar .agent-ws-session-list {
  flex: 1;
  min-height: 0;
}
.agent-ws-sidebar-title {
  padding: 10px 12px 6px;
  font-size: var(--fs-caption);
  font-weight: 600;
  color: var(--text-muted);
  letter-spacing: 0.04em;
}
.agent-ws-session-filter {
  display: flex;
  gap: 2px;
  padding: 0 6px 4px;
}
.agent-ws-filter-pill {
  flex: 1;
  border: 1px solid transparent;
  background: transparent;
  color: var(--text-muted);
  font-size: var(--fs-caption);
  padding: 2px 4px;
  border-radius: var(--radius-xs);
  cursor: pointer;
}
.agent-ws-filter-pill:hover {
  background: var(--bg-hover);
  color: var(--text);
}
.agent-ws-filter-pill.active {
  background: var(--bg);
  border-color: var(--border);
  color: var(--text);
  font-weight: 600;
}
.agent-ws-session-badge-auto {
  background: var(--accent-soft, rgba(59, 130, 246, 0.14));
  color: var(--accent);
}
.agent-ws-session-list {
  list-style: none;
  margin: 0;
  padding: 4px 6px 10px;
  overflow-y: auto;
  flex: 1;
  display: flex;
  flex-direction: column;
  gap: 2px;
}
.agent-ws-session-item {
  position: relative;
  padding: 7px 8px;
  border-radius: var(--radius);
  cursor: pointer;
  display: flex;
  flex-direction: column;
  gap: 2px;
  border: 1px solid transparent;
}
.agent-ws-session-item:hover {
  background: var(--bg-hover);
}
.agent-ws-session-item.active {
  background: var(--primary-soft-bg);
  border-color: var(--primary-soft-border);
}
.agent-ws-session-name {
  font-size: var(--fs-meta);
  white-space: nowrap;
  overflow: hidden;
  text-overflow: ellipsis;
  padding-right: 16px;
}
/* 未提交草稿会话（新建即登记）：弱化样式以示「还没对话」 */
.agent-ws-session-item.draft .agent-ws-session-name {
  color: var(--text-muted);
  font-style: italic;
}
/* 运行状态点：执行中（蓝）/ 排队第 N 位（橙），全局队列驱动 */
.agent-ws-session-dot {
  display: inline-block;
  margin-left: 4px;
  padding: 0 4px;
  font-size: var(--fs-caption);
  line-height: 14px;
  border-radius: var(--radius-xs);
  vertical-align: 1px;
  white-space: nowrap;
}
.agent-ws-session-dot.st-running {
  color: var(--primary-soft-text);
  background: var(--primary-soft-bg);
}
.agent-ws-session-dot.st-pending {
  color: var(--warning-soft-text);
  background: var(--warning-soft-bg);
}
/* 「已恢复」标记：磁盘发现补入的会话（localStorage 索引曾丢失） */
.agent-ws-session-badge {
  display: inline-block;
  margin-left: 4px;
  padding: 0 4px;
  font-size: var(--fs-caption);
  line-height: 14px;
  vertical-align: 1px;
  color: var(--warning-soft-text);
  background: var(--warning-soft-bg);
  border-radius: var(--radius-xs);
  white-space: nowrap;
}
.agent-ws-session-time {
  font-size: var(--fs-caption);
  color: var(--text-muted);
}
.agent-ws-session-empty {
  padding: 12px 8px;
  font-size: var(--fs-meta);
  color: var(--text-muted);
  text-align: center;
}

/* 会话搜索框 */
.agent-ws-session-search {
  padding: 0 8px 6px;
}
.agent-ws-session-search-input {
  width: 100%;
  box-sizing: border-box;
  height: 24px;
  padding: 0 8px;
  font-size: var(--fs-caption);
  font-family: inherit;
  color: var(--text);
  background: var(--bg);
  border: 1px solid var(--border);
  border-radius: var(--radius);
  outline: none;
}
.agent-ws-session-search-input:focus {
  border-color: var(--primary);
  box-shadow: var(--focus-ring);
}
.agent-ws-session-search-input::placeholder {
  color: var(--text-muted);
}

/* 会话 ⋯ 更多菜单（重命名 / 导出 / 删除）*/
.agent-ws-session-more {
  position: absolute;
  top: 6px;
  right: 6px;
  width: 16px;
  height: 16px;
  display: none;
  align-items: center;
  justify-content: center;
  border: none;
  background: transparent;
  color: var(--text-muted);
  cursor: pointer;
  border-radius: 50%;
  padding: 0;
}
.agent-ws-session-item:hover .agent-ws-session-more {
  display: flex;
}
.agent-ws-session-more:hover {
  color: var(--text);
  background: var(--bg-hover);
}
.agent-ws-session-more svg {
  width: 12px;
  height: 12px;
}
.agent-ws-rename-input {
  width: 100%;
  box-sizing: border-box;
  height: 22px;
  padding: 0 6px;
  font-size: var(--fs-meta);
  font-family: inherit;
  color: var(--text);
  background: var(--bg);
  border: 1px solid var(--primary);
  border-radius: var(--radius-sm);
  outline: none;
}
.agent-ws-session-clear {
  margin: 2px 8px 10px;
  padding: 6px 8px;
  font-size: var(--fs-caption);
  border: 1px solid var(--border);
  border-radius: var(--radius);
  background: transparent;
  color: var(--text-muted);
  cursor: pointer;
  display: flex;
  align-items: center;
  justify-content: center;
  gap: 5px;
  flex-shrink: 0;
}
.agent-ws-session-clear:hover {
  color: var(--danger);
  border-color: color-mix(in srgb, var(--danger) 40%, transparent);
  background: var(--bg-hover);
}
.agent-ws-session-clear svg {
  width: 10px;
  height: 10px;
}
</style>
