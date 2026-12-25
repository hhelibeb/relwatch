import type { AppSettings } from '../../api/settings'
import { t, tAllLocales } from '../../i18n'
import type { SettingsSubTab } from '../../stores/ui'

export interface SettingsTabMeta {
  id: SettingsSubTab
  labelKey: string
  hasSaveAction: boolean
}

export const SETTINGS_TABS: readonly SettingsTabMeta[] = [
  { id: 'general', labelKey: 'settings.general', hasSaveAction: true },
  { id: 'appearance', labelKey: 'settings.appearance', hasSaveAction: true },
  { id: 'accounts', labelKey: 'settings.accounts', hasSaveAction: true },
  { id: 'ai', labelKey: 'settings.ai', hasSaveAction: true },
  { id: 'agent', labelKey: 'settings.agent', hasSaveAction: true },
  { id: 'automation', labelKey: 'settings.automation', hasSaveAction: true },
  { id: 'data', labelKey: 'settings.data', hasSaveAction: true },
  { id: 'about', labelKey: 'settings.about', hasSaveAction: false },
] as const

export interface SettingGateState {
  form: Pick<
    AppSettings,
    'proxy_mode' | 'fetch_history' | 'deepseek_enabled' | 'auto_backup_enabled' | 'global_shortcut_enabled'
  >
  agentEnabled: boolean
  automationEnabled: boolean
}

export interface SettingGate {
  /** 前置开关对应的 data-setting-key */
  gateKey: string
  /** 前置开关的名称 i18n key */
  gateLabelKey: string
  /** 返回 true 表示前置条件已满足、该设置项已展开可见 */
  isSatisfied: (state: SettingGateState) => boolean
}

export interface SettingCatalogEntry {
  /** 与面板 DOM 的 data-setting-key 严格一致 */
  key: string
  tab: SettingsSubTab
  sectionKey?: string
  labelKey: string
  descKey?: string
  optionKeys?: readonly string[]
  keywords?: readonly string[]
  gate?: SettingGate
  /** 仅用于定位跳转的操作/入口项（不会自动点击执行） */
  isAction?: boolean
}

const PROXY_CUSTOM_GATE: SettingGate = {
  gateKey: 'proxy_mode',
  gateLabelKey: 'settings.proxy_custom',
  isSatisfied: (s) => s.form.proxy_mode === 'custom',
}

const FETCH_HISTORY_GATE: SettingGate = {
  gateKey: 'fetch_history',
  gateLabelKey: 'settings.fetch_history',
  isSatisfied: (s) => s.form.fetch_history,
}

const AI_ENABLED_GATE: SettingGate = {
  gateKey: 'deepseek_enabled',
  gateLabelKey: 'settings.enable_ai',
  isSatisfied: (s) => s.form.deepseek_enabled,
}

const AGENT_ENABLED_GATE: SettingGate = {
  gateKey: 'agent.enabled',
  gateLabelKey: 'agent.enabled_global',
  isSatisfied: (s) => s.agentEnabled,
}

const AUTOMATION_ENABLED_GATE: SettingGate = {
  gateKey: 'automation.enabled',
  gateLabelKey: 'automation.enabled_global',
  isSatisfied: (s) => s.automationEnabled,
}

const AUTO_BACKUP_ENABLED_GATE: SettingGate = {
  gateKey: 'auto_backup_enabled',
  gateLabelKey: 'backup.auto_enabled',
  isSatisfied: (s) => s.form.auto_backup_enabled,
}

const GLOBAL_SHORTCUT_ENABLED_GATE: SettingGate = {
  gateKey: 'global_shortcut_enabled',
  gateLabelKey: 'settings.global_shortcut_enabled',
  isSatisfied: (s) => s.form.global_shortcut_enabled,
}

export const SETTINGS_CATALOG: readonly SettingCatalogEntry[] = [
  // ── 常规 ──
  {
    key: 'auto_start',
    tab: 'general',
    sectionKey: 'settings.section_startup',
    labelKey: 'settings.auto_start',
    keywords: ['boot', 'startup', 'autostart', '开机', '启动'],
  },
  {
    key: 'minimize_to_tray',
    tab: 'general',
    sectionKey: 'settings.section_startup',
    labelKey: 'settings.minimize_tray',
    keywords: ['tray', 'close', 'window', '托盘', '最小化', '后台'],
  },
  {
    key: 'global_shortcut_enabled',
    tab: 'general',
    sectionKey: 'settings.section_startup',
    labelKey: 'settings.global_shortcut_enabled',
    descKey: 'settings.global_shortcut_enabled_hint',
    keywords: ['shortcut', 'hotkey', 'global', 'summon', 'wake', 'toggle', '快捷键', '热键', '全局', '唤起'],
  },
  {
    key: 'global_shortcut',
    tab: 'general',
    sectionKey: 'settings.section_startup',
    labelKey: 'settings.global_shortcut',
    descKey: 'settings.global_shortcut_hint',
    keywords: ['shortcut', 'hotkey', 'global', 'keybinding', 'combo', '快捷键', '热键', '全局', '唤起', '组合键'],
    gate: GLOBAL_SHORTCUT_ENABLED_GATE,
  },
  {
    key: 'poll_interval_minutes',
    tab: 'general',
    sectionKey: 'settings.section_polling',
    labelKey: 'settings.poll_interval',
    keywords: ['poll', 'interval', 'check', 'frequency', '轮询', '间隔', '频率', '检查'],
  },
  {
    key: 'check_prereleases',
    tab: 'general',
    sectionKey: 'settings.section_polling',
    labelKey: 'settings.check_prereleases',
    keywords: ['prerelease', 'beta', 'alpha', 'rc', '预发布', '测试版'],
  },
  {
    key: 'fetch_history',
    tab: 'general',
    sectionKey: 'settings.section_polling',
    labelKey: 'settings.fetch_history',
    keywords: ['history', 'initial', 'sync', '历史', '拉取'],
  },
  {
    key: 'fetch_history_count',
    tab: 'general',
    sectionKey: 'settings.section_polling',
    labelKey: 'settings.fetch_history_count',
    descKey: 'settings.fetch_history_count_hint',
    keywords: ['history', 'count', 'limit', '历史', '数量'],
    gate: FETCH_HISTORY_GATE,
  },
  {
    key: 'proxy_mode',
    tab: 'general',
    sectionKey: 'settings.section_network',
    labelKey: 'settings.proxy_mode',
    optionKeys: ['settings.proxy_none', 'settings.proxy_system', 'settings.proxy_custom'],
    keywords: ['proxy', 'network', 'http', 'socks', '代理', '网络'],
  },
  {
    key: 'proxy_url',
    tab: 'general',
    sectionKey: 'settings.section_network',
    labelKey: 'settings.proxy',
    keywords: ['proxy', 'url', 'http', 'socks', '代理', '地址'],
    gate: PROXY_CUSTOM_GATE,
  },
  {
    key: 'auto_read_detail',
    tab: 'general',
    sectionKey: 'settings.section_reading',
    labelKey: 'settings.auto_read_detail',
    descKey: 'settings.auto_read_detail_hint',
    optionKeys: [
      'settings.auto_read_detail_off',
      'settings.auto_read_detail_open',
      'settings.auto_read_detail_navigate',
    ],
    keywords: ['read', 'unread', 'detail', 'modal', '已读', '未读', '翻页'],
  },
  {
    key: 'auto_check_update',
    tab: 'general',
    sectionKey: 'update.section_title',
    labelKey: 'update.auto_check',
    descKey: 'update.auto_check_hint',
    keywords: ['update', 'auto', 'silent', 'check', 'upgrade', '自动', '静默', '更新', '升级'],
  },
  {
    key: 'local_api_mode',
    tab: 'general',
    sectionKey: 'settings.section_local_api',
    labelKey: 'settings.local_api_mode',
    descKey: 'settings.local_api_mode_hint',
    optionKeys: [
      'settings.local_api_mode_off',
      'settings.local_api_mode_read_only',
      'settings.local_api_mode_read_write',
    ],
    keywords: ['api', 'cli', 'ipc', 'mcp', 'agent', 'external', '外部', '接口', '本地', '命令行'],
  },
  {
    key: 'local_api_tools',
    tab: 'general',
    sectionKey: 'settings.section_local_api',
    labelKey: 'settings.local_api_tools_title',
    keywords: [
      'cli',
      'mcp',
      'skill',
      'cursor',
      'claude',
      'pi',
      'codex',
      'appimage',
      'path',
      'env',
      'install',
      'export',
      '环境变量',
      '安装',
      '复制',
      '导出',
    ],
    isAction: true,
  },

  // ── 外观 ──
  {
    key: 'language',
    tab: 'appearance',
    sectionKey: 'settings.section_appearance',
    labelKey: 'settings.language',
    optionKeys: ['lang.zh-CN', 'lang.en-US'],
    keywords: ['lang', 'i18n', 'locale', 'english', '中文', '语言'],
  },
  {
    key: 'theme',
    tab: 'appearance',
    sectionKey: 'settings.section_appearance',
    labelKey: 'settings.theme',
    optionKeys: [
      'settings.theme_system',
      'settings.theme_light',
      'settings.theme_paper',
      'settings.theme_dark',
    ],
    keywords: ['theme', 'dark', 'light', 'paper', 'night', '主题', '深色', '暗色', '夜间', '暖纸'],
  },
  {
    key: 'font_scale',
    tab: 'appearance',
    sectionKey: 'settings.section_appearance',
    labelKey: 'settings.font_scale',
    optionKeys: [
      'settings.font_scale_90',
      'settings.font_scale_100',
      'settings.font_scale_110',
      'settings.font_scale_125',
      'settings.font_scale_150',
    ],
    keywords: ['font', 'size', 'scale', 'zoom', '字体', '字号', '缩放'],
  },
  {
    key: 'show_source_type_icons',
    tab: 'appearance',
    sectionKey: 'settings.section_appearance',
    labelKey: 'settings.show_source_type_icons',
    keywords: ['icon', 'source', 'badge', '图标', '源类型'],
  },

  // ── 账号 ──
  {
    key: 'github_token',
    tab: 'accounts',
    sectionKey: 'settings.section_accounts',
    labelKey: 'settings.github_token',
    descKey: 'settings.github_token_note',
    keywords: ['github', 'token', 'pat', 'credential', 'rate limit', '令牌', '凭据'],
  },
  {
    key: 'youtube_api_key',
    tab: 'accounts',
    sectionKey: 'settings.section_accounts',
    labelKey: 'settings.youtube_api_key',
    descKey: 'settings.youtube_api_key_note',
    keywords: ['youtube', 'yt', 'api', 'key', 'google', 'rss', '油管'],
  },
  {
    key: 'bilibili_cookie',
    tab: 'accounts',
    sectionKey: 'settings.section_accounts',
    labelKey: 'settings.bilibili_cookie',
    descKey: 'settings.bilibili_cookie_note',
    keywords: ['bilibili', 'bili', 'cookie', 'sessdata', 'login', '扫码', 'b站', '哔哩哔哩'],
  },

  // ── AI ──
  {
    key: 'deepseek_enabled',
    tab: 'ai',
    sectionKey: 'settings.section_ai',
    labelKey: 'settings.enable_ai',
    keywords: ['ai', 'deepseek', 'llm', 'summary', 'translate', '摘要', '翻译'],
  },
  {
    key: 'deepseek_api_key',
    tab: 'ai',
    sectionKey: 'settings.section_ai_connection',
    labelKey: 'settings.api_key',
    keywords: ['ai', 'deepseek', 'api', 'key', 'token', 'credential', '密钥'],
    gate: AI_ENABLED_GATE,
  },
  {
    key: 'deepseek_model',
    tab: 'ai',
    sectionKey: 'settings.section_ai_connection',
    labelKey: 'settings.model',
    keywords: ['ai', 'deepseek', 'model', 'llm', '模型'],
    gate: AI_ENABLED_GATE,
  },
  {
    key: 'deepseek_base_url',
    tab: 'ai',
    sectionKey: 'settings.section_ai_connection',
    labelKey: 'settings.api_url',
    keywords: ['ai', 'deepseek', 'url', 'endpoint', 'base', 'openai', '接口', '地址'],
    gate: AI_ENABLED_GATE,
  },
  {
    key: 'deepseek_proxy_bypass',
    tab: 'ai',
    sectionKey: 'settings.section_ai_connection',
    labelKey: 'settings.deepseek_proxy_bypass',
    keywords: ['ai', 'deepseek', 'proxy', 'bypass', 'direct', '代理', '直连'],
    gate: AI_ENABLED_GATE,
  },
  {
    key: 'deepseek_max_concurrency',
    tab: 'ai',
    sectionKey: 'settings.section_ai_connection',
    labelKey: 'settings.deepseek_max_concurrency',
    descKey: 'settings.deepseek_max_concurrency_hint',
    keywords: ['ai', 'deepseek', 'concurrency', 'parallel', 'rate limit', '429', 'ollama', '并发', '限流'],
    gate: AI_ENABLED_GATE,
  },
  {
    key: 'deepseek_test_connection',
    tab: 'ai',
    sectionKey: 'settings.section_ai_connection',
    labelKey: 'settings.test_connection',
    descKey: 'settings.test_connection_hint',
    keywords: ['ai', 'deepseek', 'test', 'connection', 'ping', '测试', '连接'],
    gate: AI_ENABLED_GATE,
    isAction: true,
  },
  {
    key: 'deepseek_translate_release',
    tab: 'ai',
    sectionKey: 'settings.section_ai_features',
    labelKey: 'settings.translate_release',
    descKey: 'settings.translate_release_desc',
    keywords: ['ai', 'translate', 'translation', 'release', '全文', '翻译'],
    gate: AI_ENABLED_GATE,
  },
  {
    key: 'deepseek_translate_target_lang',
    tab: 'ai',
    sectionKey: 'settings.section_ai_features',
    labelKey: 'settings.translate_target_lang',
    descKey: 'settings.translate_target_lang_hint',
    optionKeys: [
      'settings.translate_target_lang_auto',
      'settings.translate_target_lang_zh_cn',
      'settings.translate_target_lang_zh_tw',
      'settings.translate_target_lang_en_us',
      'settings.translate_target_lang_ja_jp',
      'settings.translate_target_lang_ko_kr',
      'settings.translate_target_lang_fr_fr',
      'settings.translate_target_lang_de_de',
      'settings.translate_target_lang_es_es',
    ],
    keywords: ['ai', 'translate', 'language', 'target', 'locale', '翻译', '目标语言', '语言'],
    gate: AI_ENABLED_GATE,
  },
  {
    key: 'deepseek_prompt',
    tab: 'ai',
    sectionKey: 'settings.section_ai_features',
    labelKey: 'settings.deepseek_prompt',
    keywords: ['ai', 'deepseek', 'prompt', 'custom', '提示词'],
    gate: AI_ENABLED_GATE,
  },
  {
    key: 'deepseek_min_importance',
    tab: 'ai',
    sectionKey: 'settings.section_ai_features',
    labelKey: 'settings.notify_threshold',
    optionKeys: [
      'settings.importance_any',
      'settings.importance_medium_or_above',
      'settings.importance_high_only',
    ],
    keywords: ['ai', 'notify', 'notification', 'importance', 'threshold', '通知', '重要度'],
    gate: AI_ENABLED_GATE,
  },
  {
    key: 'show_importance',
    tab: 'ai',
    sectionKey: 'settings.section_ai_features',
    labelKey: 'settings.show_importance',
    descKey: 'settings.show_importance_hint',
    keywords: ['ai', 'importance', 'badge', '重要度', '显示'],
    gate: AI_ENABLED_GATE,
  },
  {
    key: 'ai_usage_stats',
    tab: 'ai',
    sectionKey: 'settings.section_ai_usage',
    labelKey: 'settings.ai_usage_stats',
    descKey: 'settings.ai_usage_stats_hint',
    keywords: ['ai', 'token', 'usage', 'cost', 'stats', '词元', '用量', '统计'],
    isAction: true,
  },

  // ── Agent ──
  {
    key: 'agent.enabled',
    tab: 'agent',
    sectionKey: 'agent.section_title',
    labelKey: 'agent.enabled_global',
    descKey: 'agent.section_desc',
    keywords: ['agent', 'pi', 'workspace', '工作区'],
  },
  {
    key: 'agent.model',
    tab: 'agent',
    sectionKey: 'settings.section_agent_basic',
    labelKey: 'agent.model',
    keywords: ['agent', 'pi', 'model', '模型'],
    gate: AGENT_ENABLED_GATE,
  },
  {
    key: 'agent.working_dir',
    tab: 'agent',
    sectionKey: 'settings.section_agent_basic',
    labelKey: 'agent.working_dir',
    keywords: ['agent', 'cwd', 'dir', 'directory', 'path', '工作目录'],
    gate: AGENT_ENABLED_GATE,
  },
  {
    key: 'agent.prompt_suffix',
    tab: 'agent',
    sectionKey: 'settings.section_agent_basic',
    labelKey: 'agent.prompt_suffix',
    keywords: ['agent', 'prompt', 'suffix', '提示词'],
    gate: AGENT_ENABLED_GATE,
  },
  {
    key: 'agent.skills',
    tab: 'agent',
    sectionKey: 'settings.section_agent_basic',
    labelKey: 'agent.skill_path',
    keywords: ['agent', 'skill', 'skills', '技能', '路径'],
    gate: AGENT_ENABLED_GATE,
  },
  {
    key: 'agent.type',
    tab: 'agent',
    sectionKey: 'settings.section_agent_runtime',
    labelKey: 'agent.type',
    optionKeys: ['agent.type_pi'],
    keywords: ['agent', 'pi', 'type', '类型'],
    gate: AGENT_ENABLED_GATE,
  },
  {
    key: 'agent.binary',
    tab: 'agent',
    sectionKey: 'settings.section_agent_runtime',
    labelKey: 'agent.binary_path',
    keywords: ['agent', 'pi', 'binary', 'cli', 'executable', 'path', '可执行文件'],
    gate: AGENT_ENABLED_GATE,
  },
  {
    key: 'agent.timeout',
    tab: 'agent',
    sectionKey: 'settings.section_agent_runtime',
    labelKey: 'agent.timeout_seconds',
    keywords: ['agent', 'timeout', 'seconds', '超时'],
    gate: AGENT_ENABLED_GATE,
  },
  {
    key: 'agent.max_concurrency',
    tab: 'agent',
    sectionKey: 'settings.section_agent_runtime',
    labelKey: 'agent.max_concurrency',
    descKey: 'agent.max_concurrency_hint',
    keywords: ['agent', 'concurrency', 'parallel', 'session', '并发'],
    gate: AGENT_ENABLED_GATE,
  },
  {
    key: 'agent.local_api_read',
    tab: 'agent',
    sectionKey: 'settings.section_agent_local_api',
    labelKey: 'agent.local_api_read',
    descKey: 'agent.local_api_read_hint',
    keywords: ['agent', 'pi', 'local', 'api', 'cli', 'query', '反查', '只读', '控制面'],
    gate: AGENT_ENABLED_GATE,
  },
  {
    key: 'agent.local_api_write',
    tab: 'agent',
    sectionKey: 'settings.section_agent_local_api',
    labelKey: 'agent.local_api_write',
    descKey: 'agent.local_api_write_hint',
    keywords: ['agent', 'pi', 'local', 'api', 'write', 'mark', 'flag', 'translate', '写权限', '翻译', '旗标'],
    gate: AGENT_ENABLED_GATE,
  },

  // ── 自动化 ──
  {
    key: 'automation.enabled',
    tab: 'automation',
    sectionKey: 'automation.settings_title',
    labelKey: 'automation.enabled_global',
    descKey: 'automation.settings_desc',
    keywords: ['automation', 'rule', 'trigger', 'event', '自动化', '规则', '触发'],
  },
  {
    key: 'automation.default_skip_initial_sync',
    tab: 'automation',
    sectionKey: 'automation.defaults_title',
    labelKey: 'automation.guard_skip_initial',
    keywords: ['automation', 'initial', 'sync', 'skip', '首次', '建库'],
    gate: AUTOMATION_ENABLED_GATE,
  },
  {
    key: 'automation.default_only_latest_per_poll',
    tab: 'automation',
    sectionKey: 'automation.defaults_title',
    labelKey: 'automation.guard_only_latest',
    keywords: ['automation', 'latest', 'poll', '最新'],
    gate: AUTOMATION_ENABLED_GATE,
  },
  {
    key: 'automation.default_max_age_hours',
    tab: 'automation',
    sectionKey: 'automation.defaults_title',
    labelKey: 'automation.guard_max_age_hours',
    keywords: ['automation', 'age', 'freshness', 'hours', '新鲜度', '窗口'],
    gate: AUTOMATION_ENABLED_GATE,
  },
  {
    key: 'automation.default_cooldown_minutes',
    tab: 'automation',
    sectionKey: 'automation.defaults_title',
    labelKey: 'automation.guard_cooldown_minutes',
    keywords: ['automation', 'cooldown', 'minutes', '冷却'],
    gate: AUTOMATION_ENABLED_GATE,
  },
  {
    key: 'automation.default_max_runs_per_day',
    tab: 'automation',
    sectionKey: 'automation.defaults_title',
    labelKey: 'automation.guard_max_runs_per_day',
    keywords: ['automation', 'limit', 'quota', 'daily', 'day', '每日', '上限'],
    gate: AUTOMATION_ENABLED_GATE,
  },

  // ── 数据 ──
  {
    key: 'data_backup',
    tab: 'data',
    sectionKey: 'backup.section_title',
    labelKey: 'backup.section_title',
    descKey: 'backup.section_desc',
    keywords: ['backup', 'export', 'import', 'restore', 'database', '备份', '导出', '导入', '恢复'],
    isAction: true,
  },
  {
    key: 'auto_backup_enabled',
    tab: 'data',
    sectionKey: 'backup.auto_title',
    labelKey: 'backup.auto_enabled',
    descKey: 'backup.auto_enabled_hint',
    keywords: ['backup', 'auto', 'schedule', 'rotate', '自动', '定时', '备份', '轮转'],
  },
  {
    key: 'auto_backup_interval_days',
    tab: 'data',
    sectionKey: 'backup.auto_title',
    labelKey: 'backup.auto_interval',
    optionKeys: [
      'backup.auto_interval_1d',
      'backup.auto_interval_3d',
      'backup.auto_interval_7d',
      'backup.auto_interval_14d',
      'backup.auto_interval_30d',
    ],
    keywords: ['backup', 'auto', 'interval', 'daily', 'weekly', '周期', '间隔', '备份'],
    gate: AUTO_BACKUP_ENABLED_GATE,
  },
  {
    key: 'auto_backup_keep_count',
    tab: 'data',
    sectionKey: 'backup.auto_title',
    labelKey: 'backup.auto_keep_count',
    descKey: 'backup.auto_keep_count_hint',
    keywords: ['backup', 'auto', 'keep', 'rotate', 'retention', '保留', '份数', '轮转', '备份'],
    gate: AUTO_BACKUP_ENABLED_GATE,
  },
  {
    key: 'auto_backup_dir',
    tab: 'data',
    sectionKey: 'backup.auto_title',
    labelKey: 'backup.auto_dir',
    keywords: ['backup', 'auto', 'dir', 'folder', 'path', '目录', '路径', '备份'],
    gate: AUTO_BACKUP_ENABLED_GATE,
  },
  {
    key: 'log_retention_days',
    tab: 'data',
    sectionKey: 'settings.section_storage',
    labelKey: 'settings.log_retention',
    keywords: ['log', 'retention', 'days', 'cleanup', '日志', '保留', '天数'],
  },
  {
    key: 'enable_usage_stats',
    tab: 'data',
    sectionKey: 'settings.section_storage',
    labelKey: 'settings.enable_usage_stats',
    descKey: 'settings.enable_usage_stats_hint',
    keywords: ['stats', 'usage', 'telemetry', 'diagnostics', '统计', '诊断'],
  },

  // ── 关于 ──
  {
    key: 'app_update',
    tab: 'about',
    sectionKey: 'update.section_title',
    labelKey: 'update.check',
    keywords: ['update', 'upgrade', 'version', 'release', '更新', '版本', '升级'],
    isAction: true,
  },
]

export interface SettingSearchMatch {
  entry: SettingCatalogEntry
  tabLabel: string
  sectionLabel: string
  label: string
  desc: string
  gateBlocked: boolean
  gateKey: string | null
  gateLabel: string
}

function keysForTab(tab: SettingsSubTab): readonly string[] {
  return SETTINGS_CATALOG.filter((e) => e.tab === tab && !e.isAction).map((e) => e.key)
}

/**
 * 由 SETTINGS_CATALOG 派生的各 Tab 主设置字段键（单一真相，避免增删字段时漂移）。
 * agent / automation 由各自独立草稿追踪脏态，不混入 AppSettings 键集合。
 */
export const TAB_SETTING_KEYS: Record<SettingsSubTab, readonly string[]> = {
  general: keysForTab('general'),
  appearance: keysForTab('appearance'),
  accounts: keysForTab('accounts'),
  ai: keysForTab('ai'),
  agent: [],
  automation: [],
  data: keysForTab('data'),
  about: keysForTab('about'),
}

const TAB_LABEL_KEY_MAP: Record<SettingsSubTab, string> = Object.fromEntries(
  SETTINGS_TABS.map((item) => [item.id, item.labelKey]),
) as Record<SettingsSubTab, string>

/**
 * 基于当前语言 + 全语言字典与别名的实时设置项检索。
 * 不在模块顶层缓存 t() 结果，确保外观页 hover 预览语言时结果即时刷新。
 * 排序规则：主标题直接命中优先，其次次级文案命中；同档严格保持目录声明顺序。
 */
export function searchSettings(query: string, gateState: SettingGateState): SettingSearchMatch[] {
  const tokens = query
    .trim()
    .toLowerCase()
    .split(/\s+/)
    .filter(Boolean)
  if (tokens.length === 0) return []

  const ranked: Array<{ rank: number; order: number; match: SettingSearchMatch }> = []

  SETTINGS_CATALOG.forEach((entry, order) => {
    const labelPool = tAllLocales(entry.labelKey).join(' ').toLowerCase()
    const secondaryParts: string[] = [
      ...tAllLocales(TAB_LABEL_KEY_MAP[entry.tab]),
      ...(entry.sectionKey ? tAllLocales(entry.sectionKey) : []),
      ...(entry.descKey ? tAllLocales(entry.descKey) : []),
      ...(entry.optionKeys ? entry.optionKeys.flatMap((k) => tAllLocales(k)) : []),
      ...(entry.keywords ?? []),
    ]
    const secondaryPool = secondaryParts.join(' ').toLowerCase()
    const combinedPool = `${labelPool} ${secondaryPool}`

    if (!tokens.every((tok) => combinedPool.includes(tok))) return

    const allInLabel = tokens.every((tok) => labelPool.includes(tok))
    const someInLabel = !allInLabel && tokens.some((tok) => labelPool.includes(tok))
    const rank = allInLabel ? 0 : someInLabel ? 1 : 2

    const gateBlocked = entry.gate ? !entry.gate.isSatisfied(gateState) : false
    const gateLabel = entry.gate ? t(entry.gate.gateLabelKey) : ''

    ranked.push({
      rank,
      order,
      match: {
        entry,
        tabLabel: t(TAB_LABEL_KEY_MAP[entry.tab]),
        sectionLabel: entry.sectionKey ? t(entry.sectionKey) : '',
        label: t(entry.labelKey),
        desc: entry.descKey ? t(entry.descKey) : '',
        gateBlocked,
        gateKey: entry.gate?.gateKey ?? null,
        gateLabel,
      },
    })
  })

  ranked.sort((a, b) => a.rank - b.rank || a.order - b.order)
  return ranked.map((r) => r.match)
}
