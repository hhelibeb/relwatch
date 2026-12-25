use serde::{Deserialize, Serialize};
use specta::Type;
use std::sync::atomic::AtomicI64;
use tauri_specta::Event;

use crate::db::logs::LogEntry;
use crate::db::releases::ReleaseInfo;

/// 可测试的事件发射器抽象层。
///
/// 编排层核心函数通过 `&dyn Emitter` 依赖注入替代 `&tauri::AppHandle`，
/// 使并发/状态机/错误传播编排链路可在纯测试环境中验证。
pub trait Emitter: Send + Sync {
    /// 发送 release 桌面通知。
    /// 这是 `collect_pending_and_notify` 对 Tauri 主线程的唯一依赖。
    fn notify_release(&self, params: ReleaseNotifyParams);

    /// 通知前端刷新某条 release（后台 AI 译文落库后调用）。
    /// 真实实现 emit `release-state-changed`（前端 50ms 合帧重拉列表）；
    /// 默认空实现：测试或纯逻辑场景无需刷新 UI 时不必实现。
    fn emit_release_state_changed(&self, _release_id: i64) {}

    /// 通知前端刷新日志 tab（后台 AI 批写日志后调用）。
    /// 后台批可能远晚于发起它的那轮轮询才收尾，此时无人触发日志刷新，故需本事件。
    /// 默认空实现：测试或纯逻辑场景无需刷新 UI 时不必实现。
    fn emit_log_appended(&self) {}

    /// 通知前端刷新监控源列表（外部 Agent 或服务端修改监控源后调用）。
    fn emit_sources_changed(&self, _source_id: i64) {}

    /// 通知前端刷新自动化规则与设置。
    fn emit_automation_rules_changed(&self) {}

    fn emit_automation_event(&self, _event: crate::automation::DomainEvent) {}
}

#[derive(Clone)]
pub struct AutomationNotifyParams {
    pub session_key: String,
    pub rule_name: String,
    pub source_name: String,
    pub release_title: String,
    pub success: bool,
    pub error: Option<String>,
}

/// `Emitter::notify_release` 的参数载体：结构体形式既消除
/// `clippy::too_many_arguments` 警告，也便于扩展通知字段。
#[derive(Clone)]
pub struct ReleaseNotifyParams {
    pub release_id: i64,
    pub html_url: String,
    pub owner: String,
    pub repo: String,
    pub tag: String,
    pub name: String,
    pub importance: Option<String>,
}

/// Tauri AppHandle 实现：通过 `run_on_main_thread` 派发通知。
impl Emitter for tauri::AppHandle {
    fn notify_release(&self, params: ReleaseNotifyParams) {
        let app = self.clone();
        let fallback_app = self.clone();
        let release_id = params.release_id;
        if let Err(e) = self.run_on_main_thread(move || {
            let ReleaseNotifyParams {
                release_id,
                html_url,
                owner,
                repo,
                tag,
                name,
                importance,
            } = params;
            crate::notify::send_release_notification(
                &app, release_id, html_url, owner, repo, tag, name, importance,
            );
        }) {
            // 派发失败（主线程已退出等）意味着通知根本没人发：同样要留痕 + 允许重试，
            // 不能 `let _ =` 静默丢掉（log 只进日志文件，不进应用内日志页）。
            crate::notify::handle_send_failure(&fallback_app, release_id, &e.to_string());
        }
    }

    fn emit_release_state_changed(&self, release_id: i64) {
        // 事件 emit 不依赖主线程（notify.rs 的 spawn 闭包内也直接 emit），
        // 后台 AI 任务完成后可在此调用，通知前端刷新该条 release。
        let _ = crate::events::ReleaseStateChanged(release_id).emit(self);
    }

    fn emit_log_appended(&self) {
        let _ = crate::events::LogAppended.emit(self);
    }

    fn emit_sources_changed(&self, source_id: i64) {
        let _ = crate::events::SourcesChanged(source_id).emit(self);
    }

    fn emit_automation_rules_changed(&self) {
        let _ = crate::events::AutomationRulesChanged.emit(self);
    }

    fn emit_automation_event(&self, event: crate::automation::DomainEvent) {
        let ctx = crate::automation::AutomationRuntimeCtx::from_app(self);
        tauri::async_runtime::spawn(async move {
            crate::automation::handle_event(ctx, event).await;
        });
    }
}

/// 测试用 Noop Emitter：不发送任何通知，记录调用参数（供断言通知内容可读性）。
#[cfg(test)]
pub struct NoopEmitter {
    calls: std::sync::Mutex<Vec<ReleaseNotifyParams>>,
    state_changed: std::sync::Mutex<Vec<i64>>,
    sources_changed: std::sync::Mutex<Vec<i64>>,
    automation_rules_changed: std::sync::Mutex<usize>,
    log_appended: std::sync::Mutex<usize>,
}

#[cfg(test)]
impl NoopEmitter {
    pub const fn new() -> Self {
        NoopEmitter {
            calls: std::sync::Mutex::new(Vec::new()),
            state_changed: std::sync::Mutex::new(Vec::new()),
            sources_changed: std::sync::Mutex::new(Vec::new()),
            automation_rules_changed: std::sync::Mutex::new(0),
            log_appended: std::sync::Mutex::new(0),
        }
    }

    /// 已记录的通知调用次数。
    pub fn call_count(&self) -> usize {
        self.calls.lock().unwrap().len()
    }

    /// 全部通知参数（按调用顺序），供断言标题/正文可读性。
    pub fn params(&self) -> Vec<ReleaseNotifyParams> {
        self.calls.lock().unwrap().clone()
    }

    /// 已记录的 release-state-changed 刷新 id（后台 AI 批完成后触发）。
    pub fn state_changed_ids(&self) -> Vec<i64> {
        self.state_changed.lock().unwrap().clone()
    }

    /// 已记录的「日志已追加」通知次数（后台 AI 批收尾时触发，驱动日志 tab 刷新）。
    pub fn log_appended_count(&self) -> usize {
        *self.log_appended.lock().unwrap()
    }

    pub fn sources_changed_ids(&self) -> Vec<i64> {
        self.sources_changed.lock().unwrap().clone()
    }

    pub fn automation_rules_changed_count(&self) -> usize {
        *self.automation_rules_changed.lock().unwrap()
    }
}

#[cfg(test)]
impl Emitter for NoopEmitter {
    fn notify_release(&self, params: ReleaseNotifyParams) {
        self.calls.lock().unwrap().push(params);
    }

    fn emit_release_state_changed(&self, release_id: i64) {
        self.state_changed.lock().unwrap().push(release_id);
    }

    fn emit_log_appended(&self) {
        *self.log_appended.lock().unwrap() += 1;
    }

    fn emit_sources_changed(&self, source_id: i64) {
        self.sources_changed.lock().unwrap().push(source_id);
    }

    fn emit_automation_rules_changed(&self) {
        *self.automation_rules_changed.lock().unwrap() += 1;
    }
}

pub struct AppState {
    pub db: r2d2::Pool<crate::db::SqliteConnectionManager>,
    pub next_poll_at: std::sync::Arc<AtomicI64>,
    /// AI 摘要/翻译请求并发闸门（值来自设置页 `deepseek_max_concurrency`，保存配置/导入备份后就地调整）。
    pub deepseek_semaphore: std::sync::Arc<crate::agent_gate::ConcurrencyGate>,
    /// Agent 提交的并发闸门（值来自设置页 `agent_max_concurrency`；保存配置 /
    /// 导入备份后就地调整，无需重启应用。实现见 `agent_gate.rs`）。
    pub agent_gate: std::sync::Arc<crate::agent_gate::ConcurrencyGate>,
    /// 自动化并发闸门：上限恒为 max(1, agent_max_concurrency - 1)，避免后台任务占满工作区槽位。
    pub automation_gate: std::sync::Arc<crate::agent_gate::ConcurrencyGate>,
    /// Agent RPC 进程池管理器（1 常驻 + 最多 N-1 个临时进程）。
    pub agent_rpc: std::sync::Arc<crate::agent_rpc::RpcManager>,
    /// 用户请求取消的 run 集合（dispatch 结束写入 cancelled 状态）。
    pub agent_cancelled: std::sync::Arc<std::sync::Mutex<std::collections::HashSet<i64>>>,
    /// 内置 Agent / 自动化运行态追踪器（服务端递归防环第二道防线）。
    pub agent_runtime: std::sync::Arc<crate::agent_gate::AgentRuntimeTracker>,
    /// 本地控制面（外部 Agent + 内置 Agent 双通道，Named Pipe / Unix Socket，默认关闭，支持热切换）。
    pub local_api: std::sync::Arc<crate::local_api::LocalApiManager>,
    /// 全局快捷键唤起管理器（默认不启用，支持热切换与录制期间暂停）。
    pub global_shortcut: std::sync::Arc<crate::global_shortcut::GlobalShortcutManager>,
    /// 主窗口位置/尺寸/最大化状态追踪器（退出或隐藏到托盘时落盘，启动时恢复）。
    pub window_state: std::sync::Arc<crate::window_state::MainWindowStateTracker>,
}

#[derive(Serialize, Type)]
pub struct PollResult {
    pub new_releases: Vec<ReleaseInfo>,
}

#[derive(Serialize, Type)]
pub struct LogSearchResult {
    pub entries: Vec<LogEntry>,
    pub total: i64,
    pub page: i64,
    pub page_size: i64,
}

/// 设置读写共用同一结构：get_settings 返回它，update_settings 直接接收它。
/// 前端 payload 与后端结构字段一一对应（snake_case），
/// 新增设置项只需改 AppSettings 一处 + get_settings/apply_settings 两处。
#[derive(Serialize, Deserialize, Type)]
pub struct AppSettings {
    pub poll_interval_minutes: i64,
    pub proxy_url: String,
    pub proxy_mode: String,
    pub auto_start: bool,
    pub minimize_to_tray: bool,
    /// 是否启用全局快捷键唤起/隐藏主窗口（默认不启用）。
    pub global_shortcut_enabled: bool,
    /// 全局唤起快捷键字符串（如 `Ctrl+Alt+R`，默认空串）。
    pub global_shortcut: String,
    pub log_retention_days: i64,
    pub deepseek_enabled: bool,
    pub deepseek_model: String,
    pub deepseek_base_url: String,
    /// 派生只读标志（凭据是否已设置），update_settings 忽略其值。
    pub deepseek_api_key_set: bool,
    pub deepseek_proxy_bypass: bool,
    pub deepseek_prompt: String,
    pub deepseek_min_importance: String,
    pub deepseek_translate_release: bool,
    /// AI 翻译目标语言：`auto`（默认，跟随界面语言）或显式语言码（`zh-CN`/`zh-TW`/`en-US`/`ja-JP`/`ko-KR`/`fr-FR`/`de-DE`/`es-ES`）。
    pub deepseek_translate_target_lang: String,
    /// AI 请求最大并发数（1–50，默认 10），保存后立即生效。
    pub deepseek_max_concurrency: i64,

    pub check_prereleases: bool,
    pub fetch_history: bool,
    pub fetch_history_count: i64,
    pub language: String,
    pub theme: String,
    /// 界面缩放百分比（80–150，100 = 默认），应用为 WebView 页面缩放（set_zoom）。
    pub font_scale: i64,
    pub show_source_type_icons: bool,
    /// 是否显示 AI 重要度（大/中/小）徽标与筛选（默认关闭）：仅控制 UI 展示，
    /// 不影响 ai_importance 的生成与「按重要度通知」阈值逻辑。
    pub show_importance: bool,
    pub enable_usage_stats: bool,
    /// 自动标为已读的档位：`open`（默认：从列表打开详情弹窗时）/ `navigate`（打开与 ←/→ 翻页
    /// 都标记）/ `off`（不自动标记，打开发布页也不标）。未知值按 `off` 处理
    /// （见 `db::settings::normalize_auto_read_detail`）。仅改写未读条目，已读/已忽略/
    /// 未到期的稍后提醒不动。
    pub auto_read_detail: String,
    /// 本地外部 Agent 控制面模式：`off`（默认关闭）/ `read_only` / `read_write`。
    pub local_api_mode: String,
    /// 启动延迟与定期静默检查应用更新（默认开启）。
    pub auto_check_update: bool,
    /// 是否启用定时自动轮转本地备份（默认关闭）。
    pub auto_backup_enabled: bool,
    /// 自动备份间隔天数（1–365，默认 7）。
    pub auto_backup_interval_days: i64,
    /// 自动备份保留份数（1–50，默认 5）。
    pub auto_backup_keep_count: i64,
    /// 自动备份目录（空表示使用应用数据目录下的 backups/）。
    pub auto_backup_dir: String,
    pub github_token_set: bool,
    pub youtube_api_key_set: bool,
    pub bilibili_cookie_set: bool,
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn sample_app_settings() -> AppSettings {
        AppSettings {
            poll_interval_minutes: 30,
            proxy_url: "http://127.0.0.1:7890".into(),
            proxy_mode: "manual".into(),
            auto_start: true,
            minimize_to_tray: true,
            global_shortcut_enabled: false,
            global_shortcut: String::new(),
            log_retention_days: 7,
            deepseek_enabled: true,
            deepseek_model: "deepseek-chat".into(),
            deepseek_base_url: "https://api.deepseek.com".into(),
            deepseek_api_key_set: true,
            deepseek_proxy_bypass: false,
            deepseek_prompt: "请用中文总结".into(),
            deepseek_min_importance: "中".into(),
            deepseek_translate_release: true,
            deepseek_translate_target_lang: "auto".into(),
            deepseek_max_concurrency: 10,
            check_prereleases: true,
            fetch_history: false,
            fetch_history_count: 100,
            language: "zh-CN".into(),
            theme: "system".into(),
            font_scale: 100,
            show_source_type_icons: true,
            show_importance: false,
            enable_usage_stats: true,
            auto_read_detail: "open".into(),
            local_api_mode: "off".into(),
            auto_check_update: true,
            auto_backup_enabled: false,
            auto_backup_interval_days: 7,
            auto_backup_keep_count: 5,
            auto_backup_dir: String::new(),
            github_token_set: true,
            youtube_api_key_set: true,
            bilibili_cookie_set: true,
        }
    }

    #[test]
    fn app_settings_round_trip_json() {
        let original = sample_app_settings();
        let value = serde_json::to_value(&original).unwrap();
        let restored: AppSettings = serde_json::from_value(value.clone()).unwrap();

        // 序列化结果使用 snake_case 字段名，且反序列化后信息不丢失
        assert_eq!(serde_json::to_value(&restored).unwrap(), value);
        assert_eq!(restored.poll_interval_minutes, 30);
        assert_eq!(restored.language, "zh-CN");
        assert!(restored.deepseek_api_key_set);
    }

    #[test]
    fn app_settings_serializes_snake_case_keys() {
        let value = serde_json::to_value(sample_app_settings()).unwrap();
        let obj = value.as_object().unwrap();
        assert!(obj.contains_key("poll_interval_minutes"));
        assert!(obj.contains_key("minimize_to_tray"));
        assert!(obj.contains_key("show_source_type_icons"));
        assert!(obj.contains_key("show_importance"));
        assert_eq!(obj["proxy_mode"], "manual");
        assert_eq!(obj["deepseek_min_importance"], "中");
    }

    #[test]
    fn poll_result_serializes_release_list() {
        let release = ReleaseInfo {
            id: 1,
            source_id: 2,
            source_type: "github".into(),
            owner: "vuejs".into(),
            repo: "core".into(),
            tag_name: "v1.0.0".into(),
            release_name: "v1.0.0".into(),
            html_url: "https://github.com/vuejs/core/releases/tag/v1.0.0".into(),
            published_at: "2025-01-01T00:00:00Z".into(),
            prerelease: false,
            body: Some("release body".into()),
            detected_at: "2025-01-02T00:00:00Z".into(),
            notification_status: "unread".into(),
            snooze_until: None,
            ai_summary: Some("摘要".into()),
            ai_importance: Some("大".into()),
            body_translated: None,
            extra_metadata: None,
            source_description: None,
            flag: 0,
            version_bump: None,
        };
        let value = serde_json::to_value(PollResult {
            new_releases: vec![release],
        })
        .unwrap();

        assert_eq!(value["new_releases"][0]["owner"], "vuejs");
        assert_eq!(value["new_releases"][0]["tag_name"], "v1.0.0");
        assert_eq!(value["new_releases"][0]["ai_importance"], "大");
        assert_eq!(value["new_releases"][0]["snooze_until"], json!(null));
    }

    #[test]
    fn log_search_result_serializes_entries() {
        let entry = LogEntry {
            id: 9,
            level: "error".into(),
            message: "boom".into(),
            created_at: "2025-06-01T00:00:00Z".into(),
            message_key: Some("err.poll_failed".into()),
            message_args: Some("github|vuejs/core".into()),
            rendered_message: None,
        };
        let value = serde_json::to_value(LogSearchResult {
            entries: vec![entry],
            total: 1,
            page: 1,
            page_size: 50,
        })
        .unwrap();

        assert_eq!(value["total"], 1);
        assert_eq!(value["page_size"], 50);
        assert_eq!(value["entries"][0]["message_key"], "err.poll_failed");
        assert_eq!(value["entries"][0]["rendered_message"], json!(null));
    }

    #[test]
    fn release_notify_params_clones_independently() {
        let params = ReleaseNotifyParams {
            release_id: 42,
            html_url: "https://example.com/r".into(),
            owner: "o".into(),
            repo: "r".into(),
            tag: "v1".into(),
            name: "release".into(),
            importance: Some("小".into()),
        };
        let cloned = params.clone();

        assert_eq!(cloned.release_id, 42);
        assert_eq!(cloned.owner, "o");
        assert_eq!(cloned.tag, "v1");
        assert_eq!(cloned.importance, Some("小".into()));
    }

    #[test]
    fn noop_emitter_counts_calls() {
        let emitter = NoopEmitter::new();
        emitter.notify_release(ReleaseNotifyParams {
            release_id: 1,
            html_url: "u".into(),
            owner: "o".into(),
            repo: "r".into(),
            tag: "t".into(),
            name: "n".into(),
            importance: None,
        });
        emitter.notify_release(ReleaseNotifyParams {
            release_id: 2,
            html_url: "u".into(),
            owner: "o".into(),
            repo: "r".into(),
            tag: "t".into(),
            name: "n".into(),
            importance: None,
        });

        assert_eq!(emitter.call_count(), 2);
    }
}
