import { recordUsage } from '../api/usage'

// ── 功能按钮点击统计（诊断用途）────────────────────────
// 模块级单例：内存聚合 + 5s 节流批量写库，避免每次点击一次 IPC。
// 写入失败静默（统计丢失可接受，绝不影响功能）；开关关闭时 track() 直接 no-op。
// 生产代码不包含任何统计展示 UI——查看请用开发模式下的 StatsDevPanel（Ctrl+Shift+U）。

/** 前端可上报的统计事件 key（纯编译期类型约束，不引入生产 bundle 体积）。 */
export type UsageEventKey =
  | 'app.check_now'
  | 'nav.tab_sources'
  | 'nav.tab_releases'
  | 'nav.tab_logs'
  | 'nav.tab_automation'
  | 'nav.tab_settings'
  | 'source.add'
  | 'source.switch_search'
  | 'source.switch_add'
  | 'source.open_url'
  | 'source.view_releases'
  | 'source.pending'
  | 'source.check'
  | 'source.pause'
  | 'source.resume'
  | 'source.mute'
  | 'source.unmute'
  | 'source.remove'
  | 'source.mark_all_read'
  | 'source.send_agent'
  | 'source.select'
  | 'source.bulk_select_all'
  | 'source.bulk_clear'
  | 'source.bulk_resume'
  | 'source.bulk_pause'
  | 'source.bulk_mute'
  | 'source.bulk_unmute'
  | 'source.bulk_delete'
  | 'source.sort'
  | 'source.yt_subscribe'
  | 'release.view_simple'
  | 'release.view_aggregated'
  | 'release.view_calendar'
  | 'release.filter_status'
  | 'release.filter_source'
  | 'release.filter_flag'
  | 'release.filter_bump'
  | 'release.filter_clear_all'
  | 'release.select'
  | 'release.bulk_select_all'
  | 'release.bulk_read'
  | 'release.bulk_ignore'
  | 'release.bulk_flag'
  | 'release.bulk_delete'
  | 'release.mark_read'
  | 'release.auto_mark_read'
  | 'release.mark_all_read'
  | 'release.mark_source_read'
  | 'release.flag'
  | 'release.send_agent'
  | 'release.open_agent_workspace'
  | 'release.collapse_agent_workspace'
  | 'release.open_link'
  | 'release.open_image'
  | 'release.ignore'
  | 'release.read_full'
  | 'release.translate'
  | 'release.delete'
  | 'release.copy_link'
  | 'release.copy_content'
  | 'release.copy_selection'
  | 'release.copy_image'
  | 'release.copy_image_link'
  | 'release.copy_code'
  | 'release.deep_search'
  | 'release.find_open'
  | 'release.nav_move'
  | 'release.nav_open'
  | 'release.detail_prev'
  | 'release.detail_next'
  | 'release.detail_close'
  | 'release.detail_mode'
  | 'release.detail_popout'
  | 'lightbox.zoom'
  | 'lightbox.rotate'
  | 'lightbox.open_original'
  | 'calendar.prev_month'
  | 'calendar.next_month'
  | 'calendar.prev_year'
  | 'calendar.next_year'
  | 'calendar.today'
  | 'calendar.jump_month'
  | 'calendar.select_date'
  | 'calendar.back'
  | 'aggregated.expand_all'
  | 'aggregated.toggle_repo'
  | 'agent.submit'
  | 'agent.cancel'
  | 'agent.retry'
  | 'agent.retry_edit'
  | 'agent.session_new'
  | 'agent.session_switch'
  | 'agent.session_rename'
  | 'agent.session_delete'
  | 'agent.session_clear'
  | 'agent.session_sidebar_toggle'
  | 'agent.session_export_md'
  | 'agent.session_export_json'
  | 'agent.model_pick'
  | 'agent.model_once_toggle'
  | 'agent.mention_skill'
  | 'agent.mention_entity'
  | 'agent.attach_file'
  | 'agent.drop_entity'
  | 'agent.drop_new_session'
  | 'agent.send_selection'
  | 'agent.rpc_restart'
  | 'agent.find_open'
  | 'agent.copy_message'
  | 'agent.copy_code'
  | 'agent.copy_tool_args'
  | 'agent.copy_tool_output'
  | 'agent.tool_toggle'
  | 'automation.view_runs'
  | 'automation.rule_create'
  | 'automation.rule_edit'
  | 'automation.rule_toggle'
  | 'automation.rule_delete'
  | 'automation.pause_toggle'
  | 'automation.test_run'
  | 'automation.open_session'
  | 'automation.open_release'
  | 'log.clear'
  | 'log.filter'
  | 'settings.save'
  | 'settings.discard'
  | 'settings.export'
  | 'settings.import'
  | 'settings.bili_login'
  | 'settings.bili_clear'
  | 'settings.test_ai'
  | 'settings.ai_usage_open'
  | 'settings.search_select'
  | 'settings.local_api_cli_install'
  | 'settings.local_api_cli_path_toggle'
  | 'settings.local_api_mcp_copy'
  | 'settings.local_api_skill_export'
  | 'settings.theme'
  | 'settings.lang'
  | 'settings.font_scale'
  | 'update.check'
  | 'update.check_auto'
  | 'update.download'
  | 'update.notes_close'
  | 'update.notes_open_browser'
  | 'update.copy_code'

/** 后端 Rust 侧上报的统计事件 key（供 StatsDevPanel 与测试对齐校验）。 */
export type BackendUsageEventKey =
  | 'tray.sources'
  | 'tray.releases'
  | 'tray.settings'
  | 'tray.check_now'
  | 'tray.quit'
  | 'tray.toggle_window'
  | 'shortcut.toggle_window'
  | 'notify.click'
  | 'notify.automation_click'
  | 'notify.go'
  | 'notify.ignore'
  | 'local_api.caller.external'
  | 'local_api.caller.internal'
  | 'local_api.system.ping'
  | 'local_api.system.capabilities'
  | 'local_api.sources.list'
  | 'local_api.sources.add'
  | 'local_api.sources.update'
  | 'local_api.releases.list'
  | 'local_api.releases.search'
  | 'local_api.releases.get'
  | 'local_api.releases.digest'
  | 'local_api.releases.translate'
  | 'local_api.releases.mark'
  | 'local_api.releases.flag'
  | 'local_api.poll.status'
  | 'local_api.poll.run'
  | 'local_api.logs.search'
  | 'local_api.automation.list'
  | 'local_api.automation.runs'
  | 'local_api.automation.create'
  | 'local_api.automation.update'
  | 'local_api.automation.delete'

/** 已退役但历史库中仍可能残留的旧事件 key。 */
export type LegacyUsageEventKey =
  | 'release.open'
  | 'release.copy'
  | 'release.snooze'
  | 'release.filter_importance'
  | 'notify.snooze'

export type KnownUsageEventKey = UsageEventKey | BackendUsageEventKey | LegacyUsageEventKey

const FLUSH_INTERVAL_MS = 5000

const pending = new Map<string, number>()
let flushTimer: ReturnType<typeof setTimeout> | null = null
let enabled = true

/** 由 App.vue 依据设置项 enable_usage_stats 驱动；关闭时丢弃未上报计数。 */
export function setUsageTrackingEnabled(value: boolean): void {
  enabled = value
  if (!value) {
    pending.clear()
    if (flushTimer) {
      clearTimeout(flushTimer)
      flushTimer = null
    }
  }
}

/** 记录一次功能交互。key 遵循 `<域>.<动作>` 命名（如 'source.add'、'release.translate'）。 */
export function track(key: UsageEventKey): void {
  if (!enabled || !key) return
  pending.set(key, (pending.get(key) ?? 0) + 1)
  scheduleFlush()
}

function scheduleFlush(): void {
  if (flushTimer) return
  flushTimer = setTimeout(() => {
    flushTimer = null
    void flush()
  }, FLUSH_INTERVAL_MS)
}

async function flush(): Promise<void> {
  if (pending.size === 0) return
  const events: [string, number][] = [...pending.entries()]
  pending.clear()
  try {
    await recordUsage(events)
  } catch {
    // 静默失败：统计丢失仅影响诊断数据，不影响功能
  }
}

/** 立即冲刷待上报计数（App 卸载/关闭前兜底）。返回 Promise 供调用方等待。 */
export function flushUsageTrackingNow(): Promise<void> {
  if (flushTimer) {
    clearTimeout(flushTimer)
    flushTimer = null
  }
  return flush()
}
