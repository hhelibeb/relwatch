<script setup lang="ts">
// ── 开发者统计面板（诊断用）────────────────────────────
// 仅开发模式（import.meta.env.DEV）下通过 Ctrl+Shift+U 呼出，生产构建永不加载。
// 不进入任何用户 UI；事件名映射内置在此组件，不占用产品 i18n。
import { ref, computed, onMounted } from 'vue'
import { getUsageStats, clearUsageStats, type UsageStatRow } from '../api/usage'
import { flushUsageTrackingNow, type KnownUsageEventKey } from '../composables/useUsageTracking'
import { useOverlayEscape } from '../composables/useOverlayEscape'
import { confirmAction, extractErrorMessage } from '../services/feedback'

const emit = defineEmits<{ close: [] }>()

const rows = ref<UsageStatRow[]>([])
const loading = ref(false)
const error = ref('')
const activeDomain = ref<string>('all')

const TREND_DAYS = 7

/** 汇总型或系统被动触发的诊断指标：独立展示，不参与主功能“总点击”与进度条 maxCount。 */
const AUXILIARY_KEYS = new Set<string>([
  'local_api.caller.external',
  'local_api.caller.internal',
  'release.auto_mark_read',
])

const DOMAIN_FILTERS: { id: string; label: string; prefixes: string[] }[] = [
  { id: 'all', label: '全部', prefixes: [] },
  { id: 'release', label: '版本', prefixes: ['release.', 'calendar.', 'aggregated.', 'lightbox.'] },
  { id: 'source', label: '监控源', prefixes: ['source.', 'app.'] },
  { id: 'agent', label: 'Agent', prefixes: ['agent.'] },
  { id: 'automation', label: '自动化', prefixes: ['automation.'] },
  { id: 'local_api', label: '控制面', prefixes: ['local_api.'] },
  { id: 'system', label: '导航/托盘/通知', prefixes: ['nav.', 'tray.', 'notify.'] },
  { id: 'settings', label: '设置/日志/更新', prefixes: ['settings.', 'log.', 'update.'] },
]

// 事件 key → 开发者可读名称（由 KnownUsageEventKey 编译期强约束，无映射时兜底显示原始 key）
const EVENT_LABELS: Record<KnownUsageEventKey, string> = {
  'app.check_now': '立即检查',
  'nav.tab_sources': '切换-监控源',
  'nav.tab_releases': '切换-版本记录',
  'nav.tab_logs': '切换-日志',
  'nav.tab_automation': '切换-自动化',
  'nav.tab_settings': '切换-设置',
  'tray.sources': '托盘-监控源',
  'tray.releases': '托盘-版本列表',
  'tray.settings': '托盘-设置',
  'tray.check_now': '托盘-立即检查',
  'tray.quit': '托盘-退出',
  'tray.toggle_window': '托盘-切换窗口',
  'shortcut.toggle_window': '全局快捷键-切换窗口',
  'notify.click': '通知-点击主体',
  'notify.automation_click': '通知-点击自动化',
  'notify.go': '通知-打开链接',
  'notify.ignore': '通知-忽略',
  'notify.snooze': '通知-稍后提醒（旧）',
  'source.add': '添加源',
  'source.switch_search': '切换到搜索',
  'source.switch_add': '切换到添加',
  'source.open_url': '打开源主页',
  'source.view_releases': '查看源版本',
  'source.pending': '待更新跳转',
  'source.check': '单源检查',
  'source.pause': '暂停源',
  'source.resume': '恢复源',
  'source.mute': '静默源',
  'source.unmute': '取消静默',
  'source.remove': '删除源',
  'source.mark_all_read': '按源全部标已读',
  'source.send_agent': '源发送到 Agent',
  'source.select': '进入选择模式',
  'source.bulk_select_all': '批量全选',
  'source.bulk_clear': '批量清空选择',
  'source.bulk_resume': '批量恢复',
  'source.bulk_pause': '批量暂停',
  'source.bulk_mute': '批量静默',
  'source.bulk_unmute': '批量取消静默',
  'source.bulk_delete': '批量删除',
  'source.sort': '源排序',
  'source.yt_subscribe': 'YT 订阅配置',
  'release.view_simple': '视图-简单列表',
  'release.view_aggregated': '视图-聚合',
  'release.view_calendar': '视图-日历',
  'release.filter_status': '状态筛选',
  'release.filter_importance': '重要度筛选（旧）',
  'release.filter_source': '来源筛选',
  'release.filter_flag': '旗标筛选',
  'release.filter_bump': '变更级别筛选',
  'release.filter_clear_all': '清空筛选',
  'release.select': '进入版本选择模式',
  'release.bulk_select_all': '版本批量全选',
  'release.bulk_read': '版本批量已读',
  'release.bulk_ignore': '版本批量忽略',
  'release.bulk_flag': '版本批量旗标',
  'release.bulk_delete': '版本批量删除',
  'release.mark_read': '标为已读',
  'release.auto_mark_read': '详情自动已读',
  'release.mark_all_read': '全部标为已读',
  'release.mark_source_read': '分组全部标已读',
  'release.flag': '切换旗标',
  'release.send_agent': '版本发送到 Agent',
  'release.open_agent_workspace': '展开 Agent 工作区',
  'release.collapse_agent_workspace': '收起 Agent 工作区',
  'release.open': '打开版本链接（旧）',
  'release.open_link': '打开版本外链',
  'release.open_image': '打开图片/封面',
  'release.snooze': '稍后提醒（旧）',
  'release.ignore': '忽略版本',
  'release.read_full': '阅读全文',
  'release.translate': 'AI 翻译',
  'release.delete': '删除版本',
  'release.copy': '复制（旧）',
  'release.copy_link': '复制链接',
  'release.copy_content': '复制正文/摘要',
  'release.copy_selection': '复制选区',
  'release.copy_image': '复制图片',
  'release.copy_image_link': '复制图片链接',
  'release.copy_code': '复制代码块',
  'release.deep_search': '开启深度搜索',
  'release.find_open': '详情页内查找',
  'release.nav_move': '键盘移动（j/k）',
  'release.nav_open': '键盘打开（Enter）',
  'release.detail_prev': '详情-上一个',
  'release.detail_next': '详情-下一个',
  'release.detail_close': '关闭详情',
  'release.detail_mode': '详情-内容切换',
  'release.detail_popout': '详情-独立窗口打开',
  'lightbox.zoom': '灯箱-缩放',
  'lightbox.rotate': '灯箱-旋转',
  'lightbox.open_original': '灯箱-打开原图',
  'calendar.prev_month': '日历-上月',
  'calendar.next_month': '日历-下月',
  'calendar.prev_year': '日历-上年',
  'calendar.next_year': '日历-下年',
  'calendar.today': '日历-回今天',
  'calendar.jump_month': '日历-跳转年月',
  'calendar.select_date': '日历-选日',
  'calendar.back': '日历-返回',
  'aggregated.expand_all': '聚合-展开/收起全部',
  'aggregated.toggle_repo': '聚合-展开/收起仓库',
  'agent.submit': 'Agent-发送指令',
  'agent.cancel': 'Agent-停止任务',
  'agent.retry': 'Agent-直接重试',
  'agent.retry_edit': 'Agent-编辑后重试',
  'agent.session_new': 'Agent-新建会话',
  'agent.session_switch': 'Agent-切换会话',
  'agent.session_rename': 'Agent-重命名会话',
  'agent.session_delete': 'Agent-删除会话',
  'agent.session_clear': 'Agent-清理旧会话',
  'agent.session_sidebar_toggle': 'Agent-切换会话栏',
  'agent.session_export_md': 'Agent-导出 MD',
  'agent.session_export_json': 'Agent-导出 JSON',
  'agent.model_pick': 'Agent-切换模型',
  'agent.model_once_toggle': 'Agent-仅本次模型',
  'agent.mention_skill': 'Agent-引用 Skill',
  'agent.mention_entity': 'Agent-引用实体',
  'agent.attach_file': 'Agent-添加附件',
  'agent.drop_entity': 'Agent-拖入实体',
  'agent.drop_new_session': 'Agent-拖入新建会话',
  'agent.send_selection': 'Agent-划词发送',
  'agent.rpc_restart': 'Agent-重启进程',
  'agent.find_open': 'Agent-页内查找',
  'agent.copy_message': 'Agent-复制消息',
  'agent.copy_code': 'Agent-复制代码块',
  'agent.copy_tool_args': 'Agent-复制工具参数',
  'agent.copy_tool_output': 'Agent-复制工具输出',
  'agent.tool_toggle': 'Agent-展开/收起工具卡',
  'automation.view_runs': '自动化-查看记录',
  'automation.rule_create': '自动化-新建规则',
  'automation.rule_edit': '自动化-编辑规则',
  'automation.rule_toggle': '自动化-启停规则',
  'automation.rule_delete': '自动化-删除规则',
  'automation.pause_toggle': '自动化-全局暂停/恢复',
  'automation.test_run': '自动化-试跑规则',
  'automation.open_session': '自动化-打开会话',
  'automation.open_release': '自动化-打开版本',
  'local_api.caller.external': '控制面-外部调用',
  'local_api.caller.internal': '控制面-内置 Agent 反查',
  'local_api.system.ping': '控制面-system.ping',
  'local_api.system.capabilities': '控制面-system.capabilities',
  'local_api.sources.list': '控制面-sources.list',
  'local_api.sources.add': '控制面-sources.add',
  'local_api.sources.update': '控制面-sources.update',
  'local_api.releases.list': '控制面-releases.list',
  'local_api.releases.search': '控制面-releases.search',
  'local_api.releases.get': '控制面-releases.get',
  'local_api.releases.digest': '控制面-releases.digest',
  'local_api.releases.translate': '控制面-releases.translate',
  'local_api.releases.mark': '控制面-releases.mark',
  'local_api.releases.flag': '控制面-releases.flag',
  'local_api.poll.status': '控制面-poll.status',
  'local_api.poll.run': '控制面-poll.run',
  'local_api.logs.search': '控制面-logs.search',
  'local_api.automation.list': '控制面-automation.list',
  'local_api.automation.runs': '控制面-automation.runs',
  'local_api.automation.create': '控制面-automation.create',
  'local_api.automation.update': '控制面-automation.update',
  'local_api.automation.delete': '控制面-automation.delete',
  'log.clear': '清空日志',
  'log.filter': '日志级别筛选',
  'settings.save': '保存设置',
  'settings.discard': '放弃修改',
  'settings.export': '导出备份',
  'settings.import': '导入备份',
  'settings.bili_login': 'B 站一键登录',
  'settings.bili_clear': '清除 B 站 Cookie',
  'settings.test_ai': '测试 AI 连接',
  'settings.ai_usage_open': '查看 AI 用量',
  'settings.search_select': '搜索跳转设置',
  'settings.local_api_cli_install': '安装 relwatch-cli',
  'settings.local_api_cli_path_toggle': '切换 CLI 用户 PATH',
  'settings.local_api_mcp_copy': '复制 MCP 配置',
  'settings.local_api_skill_export': '导出控制面 Skill',
  'settings.theme': '主题选择',
  'settings.lang': '语言选择',
  'settings.font_scale': '字体缩放',
  'update.check': '检查更新',
  'update.check_auto': '自动检查更新',
  'update.download': '下载更新',
  'update.notes_close': '关闭更新日志',
  'update.notes_open_browser': '浏览器打开更新日志',
  'update.copy_code': '更新日志-复制代码块',
}

function eventLabel(key: string): string {
  return (EVENT_LABELS as Record<string, string>)[key] ?? key
}

/** 最近 N 天的本地日期 key（YYYY-MM-DD），与后端分桶口径一致。 */
function recentDayKeys(n: number): string[] {
  const days: string[] = []
  for (let i = n - 1; i >= 0; i--) {
    const d = new Date()
    d.setDate(d.getDate() - i)
    days.push(
      `${d.getFullYear()}-${String(d.getMonth() + 1).padStart(2, '0')}-${String(d.getDate()).padStart(2, '0')}`,
    )
  }
  return days
}

const trendDays = ref<string[]>(recentDayKeys(TREND_DAYS))

const primaryRows = computed(() => rows.value.filter(r => !AUXILIARY_KEYS.has(r.key)))
const auxiliaryRows = computed(() => rows.value.filter(r => AUXILIARY_KEYS.has(r.key)))

const filteredPrimaryRows = computed(() => {
  const filter = DOMAIN_FILTERS.find(f => f.id === activeDomain.value)
  if (!filter || filter.prefixes.length === 0) return primaryRows.value
  return primaryRows.value.filter(r => filter.prefixes.some(p => r.key.startsWith(p)))
})

const totalClicks = computed(() => primaryRows.value.reduce((sum, r) => sum + r.total_count, 0))
const maxCount = computed(() => Math.max(1, ...filteredPrimaryRows.value.map(r => r.total_count)))

interface DisplayUsageRow {
  key: string
  label: string
  totalCount: number
  lastDay: string
  barWidth: string
  trend: { day: string; count: number; opacity: number }[]
}

/** 预建每日计数索引，避免模板在 180 天 × 150+ 事件下反复线性扫描 daily 数组。 */
const displayRows = computed<DisplayUsageRow[]>(() => {
  const days = trendDays.value
  const peak = maxCount.value
  return filteredPrimaryRows.value.map((row) => {
    const dayMap = new Map<string, number>()
    for (const item of row.daily) {
      dayMap.set(item.day, item.count)
    }
    return {
      key: row.key,
      label: eventLabel(row.key),
      totalCount: row.total_count,
      lastDay: row.last_day,
      barWidth: `${Math.round((row.total_count / peak) * 100)}%`,
      trend: days.map((day) => {
        const count = dayMap.get(day) ?? 0
        return {
          day,
          count,
          opacity: count > 0 ? Math.min(1, 0.25 + count / peak) : 0.15,
        }
      }),
    }
  })
})

async function load() {
  loading.value = true
  error.value = ''
  trendDays.value = recentDayKeys(TREND_DAYS)
  try {
    // 先冲刷前端内存计数，保证面板数据完整
    await flushUsageTrackingNow()
    rows.value = await getUsageStats()
  } catch (e: unknown) {
    error.value = extractErrorMessage(e)
  } finally {
    loading.value = false
  }
}

async function handleClear() {
  const ok = await confirmAction('确定清空全部使用统计？此操作不可恢复。', {
    title: '清空使用统计',
    kind: 'warning',
  })
  if (!ok) return
  await clearUsageStats()
  await load()
}

useOverlayEscape({ onEscape: () => emit('close') })

onMounted(() => {
  void load()
})
</script>

<template>
  <div class="stats-dev-overlay" @click.self="emit('close')">
    <div class="stats-dev-panel" role="dialog" aria-modal="true" aria-label="功能使用统计（开发者）">
      <div class="stats-dev-header">
        <h2>功能使用统计（开发者）</h2>
        <div class="stats-dev-actions">
          <button class="btn-sm" @click="load">刷新</button>
          <button class="btn-sm btn-danger" @click="handleClear">清空</button>
          <button class="btn-sm" @click="emit('close')">关闭 (Esc)</button>
        </div>
      </div>
      <div v-if="error" class="stats-dev-error">{{ error }}</div>
      <div v-if="loading" class="stats-dev-empty">加载中...</div>
      <div v-else-if="rows.length === 0" class="stats-dev-empty">暂无统计数据</div>
      <template v-else>
        <div class="stats-dev-summary">
          <span>总点击：<b>{{ totalClicks }}</b></span>
          <span>事件种类：<b>{{ primaryRows.length }}</b></span>
          <span>统计窗口：保留近 180 天</span>
        </div>
        <div v-if="auxiliaryRows.length > 0" class="stats-dev-aux">
          <span class="stats-dev-aux-title">汇总 / 自动指标：</span>
          <span v-for="aux in auxiliaryRows" :key="aux.key" class="stats-dev-aux-item" :title="aux.key">
            {{ eventLabel(aux.key) }} <b>{{ aux.total_count }}</b>
          </span>
        </div>
        <div class="stats-dev-filters">
          <button
            v-for="f in DOMAIN_FILTERS"
            :key="f.id"
            type="button"
            class="stats-dev-filter-btn"
            :class="{ active: activeDomain === f.id }"
            @click="activeDomain = f.id"
          >{{ f.label }}</button>
        </div>
        <div class="stats-dev-table">
          <div class="stats-dev-row stats-dev-head">
            <span class="col-key">功能</span>
            <span class="col-bar">占比</span>
            <span class="col-count">次数</span>
            <span class="col-trend">近 {{ TREND_DAYS }} 天</span>
            <span class="col-last">最近点击</span>
          </div>
          <div v-if="displayRows.length === 0" class="stats-dev-empty">当前分组暂无统计数据</div>
          <div v-for="row in displayRows" :key="row.key" class="stats-dev-row">
            <span class="col-key" :title="row.key">{{ row.label }}</span>
            <span class="col-bar"><span class="bar-track"><span class="bar-fill" :style="{ width: row.barWidth }"></span></span></span>
            <span class="col-count">{{ row.totalCount }}</span>
            <span class="col-trend">
              <span
                v-for="cell in row.trend"
                :key="cell.day"
                class="trend-cell"
                :class="{ active: cell.count > 0 }"
                :style="{ opacity: cell.opacity }"
                :title="`${cell.day}: ${cell.count}`"
              ></span>
            </span>
            <span class="col-last">{{ row.lastDay }}</span>
          </div>
        </div>
        <p class="stats-dev-tip">提示：Ctrl+Shift+U 开关此面板；统计数据存于本机 SQLite（usage_stats，自动保留近 180 天），随备份导出/恢复。</p>
      </template>
    </div>
  </div>
</template>

<style scoped>
.stats-dev-overlay {
  position: fixed;
  inset: 0;
  z-index: var(--z-dev);
  display: flex;
  align-items: center;
  justify-content: center;
  background: rgba(0, 0, 0, 0.5);
  padding: 32px;
}

.stats-dev-panel {
  display: flex;
  flex-direction: column;
  width: min(820px, 100%);
  max-height: calc(100vh - 64px);
  background: var(--surface);
  border: 1px solid var(--border);
  border-radius: var(--radius);
  box-shadow: var(--shadow-lg);
  overflow: hidden;
}

.stats-dev-header {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 12px;
  padding: 14px 16px;
  border-bottom: 1px solid var(--border);
}

.stats-dev-header h2 {
  margin: 0;
  font-size: var(--fs-title);
  font-weight: 600;
}

.stats-dev-actions {
  display: flex;
  gap: 6px;
}

.stats-dev-error {
  padding: 12px 16px;
  color: var(--danger);
  font-size: var(--fs-body);
}

.stats-dev-empty {
  padding: 40px 16px;
  text-align: center;
  color: var(--text-muted);
  font-size: var(--fs-body);
}

.stats-dev-summary {
  display: flex;
  gap: 20px;
  padding: 12px 16px;
  font-size: var(--fs-body);
  color: var(--text-muted);
  border-bottom: 1px solid var(--border);
}

.stats-dev-summary b {
  color: var(--text);
}

.stats-dev-aux {
  display: flex;
  flex-wrap: wrap;
  align-items: center;
  gap: 12px;
  padding: 8px 16px;
  font-size: var(--fs-caption);
  color: var(--text-muted);
  background: var(--bg-subtle);
  border-bottom: 1px solid var(--border);
}

.stats-dev-aux-title {
  font-weight: 600;
}

.stats-dev-aux-item b {
  color: var(--text);
  font-variant-numeric: tabular-nums;
}

.stats-dev-filters {
  display: flex;
  flex-wrap: wrap;
  gap: 6px;
  padding: 8px 16px;
  border-bottom: 1px solid var(--border);
}

.stats-dev-filter-btn {
  padding: 2px 8px;
  font-size: var(--fs-caption);
  color: var(--text-muted);
  background: transparent;
  border: 1px solid var(--border);
  border-radius: var(--radius-sm);
  cursor: pointer;
}

.stats-dev-filter-btn.active {
  color: var(--primary);
  border-color: var(--primary);
  background: var(--bg-subtle);
  font-weight: 600;
}

.stats-dev-table {
  overflow-y: auto;
  flex: 1;
}

.stats-dev-row {
  display: grid;
  grid-template-columns: minmax(140px, 1.4fr) 2fr 64px 110px 90px;
  gap: 10px;
  align-items: center;
  padding: 6px 16px;
  font-size: var(--fs-meta);
  border-bottom: 1px solid var(--border);
}

.stats-dev-head {
  position: sticky;
  top: 0;
  background: var(--surface);
  color: var(--text-muted);
  font-weight: 600;
  z-index: var(--z-sticky);
}

.col-key {
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
  color: var(--text);
}

.col-count {
  text-align: right;
  font-variant-numeric: tabular-nums;
  font-weight: 600;
}

.col-last {
  color: var(--text-muted);
  text-align: right;
  font-variant-numeric: tabular-nums;
}

.bar-track {
  display: block;
  height: 8px;
  background: var(--bg-subtle);
  border-radius: var(--radius-sm);
  overflow: hidden;
}

.bar-fill {
  display: block;
  height: 100%;
  background: var(--primary);
  border-radius: var(--radius-sm);
  min-width: 2px;
}

.col-trend {
  display: flex;
  gap: 3px;
  align-items: flex-end;
  height: 18px;
}

.trend-cell {
  width: 9px;
  height: 100%;
  border-radius: var(--radius-xs);
  background: var(--primary);
}

.stats-dev-tip {
  margin: 0;
  padding: 10px 16px;
  font-size: var(--fs-caption);
  color: var(--text-muted);
  border-top: 1px solid var(--border);
}
</style>
