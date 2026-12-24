// ═══════════════════════════════════════════════════════════════
// 跨平台纯函数（三平台实现共用，独立于桌面通知 API，可直接单测）
// ═══════════════════════════════════════════════════════════════

// 以下 import 供跨平台唤起逻辑使用；各平台 inner 模块内部另有各自的局部 import。
use tauri::{AppHandle, Manager};
use tauri_specta::Event;

/// Windows toast 使用的 AppUserModelID（AUMID）。
///
/// **必须与 `src-tauri/tauri.conf.json` 的 `identifier` 保持一致**：NSIS 安装器
/// 通过 `nsis/utils.nsh` 的 `SetLnkAppUserModelId` 宏把该值写进开始菜单与桌面
/// 快捷方式的 `PKEY_AppUserModel_ID`，进程侧再调用
/// `SetCurrentProcessExplicitAppUserModelID` 对齐。二者不一致会导致通知归属失效、
/// 点击主体无法唤起（症状与「库不投递 Activated」难以区分）。
/// 一致性由 `tests::aumid_matches_tauri_config` 锁定。
#[cfg_attr(not(windows), allow(dead_code))]
pub(crate) const WINDOWS_AUMID: &str = "com.relwatch";

/// 点击通知**主体**的统一处理：唤起主窗口 → 记日志 → 请求前端聚焦该 release。
///
/// 刻意**不**写 `set_notification_state`，也**不** emit `ReleaseStateChanged`：
/// 点主体的语义是「去看一眼」，不代表已处理，故保持 pending，托盘红点与未读计数不变。
///
/// 非 Windows / 非 Linux（macOS 与未知平台回退）没有通知回调，本函数无调用方，
/// 仅在这些目标上豁免 dead_code（CI 以 -D warnings 编译）。
#[cfg_attr(
    not(any(windows, all(unix, not(target_os = "macos")))),
    allow(dead_code)
)]
pub(crate) fn activate_main_window(app: &AppHandle, release_id: i64) {
    log::info!("通知主体被点击: release id={}", release_id);
    if let Some(window) = app.get_webview_window("main") {
        // 最小化态还原、显示、置前（含 Windows 前台锁兜底）统一在 focus::show_and_focus：
        // 点通知主体同样不满足 SetForegroundWindow 的前台条件，只 show + set_focus 会
        // 出现「任务栏有按钮但窗口没到最前」
        crate::focus::show_and_focus(&window);
    }
    // 记一条应用内日志：点主体是低频动作，但排查「点了没反应」时这是唯一线索
    let state = app.state::<crate::types::AppState>();
    if let Ok(conn) = state.db.get() {
        let rel = crate::db::releases::get_release(&conn, release_id)
            .ok()
            .flatten();
        crate::source::write_release_log(
            &conn,
            rel.as_ref(),
            release_id,
            "release.focus",
            "release.focus_unknown",
            None,
        );
    } else {
        log::error!("通知回调无法获取数据库连接");
    }
    crate::db::usage::record_event_buffered(&state.db, "notify.click");
    let _ = crate::events::FocusRelease(release_id).emit(app);
}

#[cfg_attr(
    not(any(windows, all(unix, not(target_os = "macos")))),
    allow(dead_code)
)]
pub(crate) fn activate_agent_session_window(app: &AppHandle, session_key: &str) {
    log::info!("自动化通知被点击: session_key={}", session_key);
    if let Some(window) = app.get_webview_window("main") {
        crate::focus::show_and_focus(&window);
    }
    if !session_key.trim().is_empty() {
        let _ = crate::events::FocusAgentSession {
            session_key: session_key.to_string(),
        }
        .emit(app);
    }
    let state = app.state::<crate::types::AppState>();
    crate::db::usage::record_event_buffered(&state.db, "notify.automation_click");
}

pub(crate) fn current_app_locale(app: &AppHandle) -> String {
    let state = app.state::<crate::types::AppState>();
    crate::i18n::current_locale_from_pool(&state.db)
}

pub(crate) fn automation_notification_title(rule_name: &str, success: bool, locale: &str) -> String {
    let key = if success {
        "notify.automation_done"
    } else {
        "notify.automation_failed"
    };
    // 直接替换 `{name}`，避免规则名包含 `setting.xxx` 时被 `i18n::render` 二次展开
    crate::i18n::translate(key, locale).replace("{name}", rule_name)
}

pub(crate) fn automation_notification_body(
    source_name: &str,
    release_title: &str,
    success: bool,
    error: Option<&str>,
) -> String {
    let base = if source_name.is_empty() {
        release_title.to_string()
    } else {
        format!("{} - {}", source_name, release_title)
    };
    if !success {
        if let Some(err) = error.map(str::trim).filter(|s| !s.is_empty()) {
            return format!("{} | {}", base, err);
        }
    }
    base
}

/// 通知发送失败的重试上限（连续失败次数）。
///
/// 为何要有上限：`collect_pending_and_notify` 是**先标记、后派发**，所以失败后要靠
/// 清标记让下一轮重发；但若系统永久屏蔽本应用的通知（策略/权限），无上限就会每轮
/// 重试到天荒地老。超限后保持已标记（不再重发）+ 记一条 ERROR 日志，用户仍能在
/// 应用内的未读列表看到这条 release。
pub(crate) const MAX_NOTIFY_ATTEMPTS: i64 = 3;

/// 通知发送失败的统一处理：留痕 + 受限重试。
///
/// 为什么必须有它：`poll.rs` 在派发**之前**就批量写 `last_notified_at`（批量标记只需
/// 一次取连接），而 `Emitter::notify_release` 返回 `()`、分发链路的错误无处可去，
/// 于是发送失败时该 release 的桌面通知**永久丢失**：`get_pending_releases` 依靠
/// `last_notified_at IS NULL` 选条目，标记已落就再也不会重发。更糟的是失败只
/// `log::error!` 的话线索仅落在日志文件里（release 也落，但那是给排障者看的纯文本，
/// 用户在应用内的日志页既搜不到也导不出）——等于零线索。
///
/// 所以失败必须：① 写进 DB 日志（应用内日志页可见，release 版同样可见）；
/// ② 清掉 `last_notified_at`，让下一轮轮询自动重发；③ 超过上限后停手并记 ERROR。
pub(crate) fn handle_send_failure(app: &AppHandle, release_id: i64, error: &str) {
    // dev 构建下进控制台；release 下的持久痕迹靠下面的 DB 日志
    log::error!("发送通知失败: {}", error);
    let state = app.state::<crate::types::AppState>();
    let Ok(conn) = state.db.get() else {
        return;
    };
    // 计数器读失败（DB 异常）时按「已达上限」处理：不再清标记，避免无上限重试
    let attempts = crate::db::releases::record_notify_failure(&conn, release_id)
        .unwrap_or(MAX_NOTIFY_ATTEMPTS);
    if attempts < MAX_NOTIFY_ATTEMPTS {
        let _ = crate::db::releases::clear_last_notified_at(&conn, release_id);
    }
    let retrying = attempts < MAX_NOTIFY_ATTEMPTS;
    crate::db::logs::write_log_key(
        &conn,
        if retrying { "WARN" } else { "ERROR" },
        if retrying { "notify.failed" } else { "notify.failed_giveup" },
        &serde_json::json!({
            "id": release_id,
            "attempts": attempts,
            "error": error,
        })
        .to_string(),
    );
    let _ = crate::events::LogAppended.emit(app);
}

/// 通知标题：`owner / repo`；repo 为空时仅显示 owner（视频源无仓库概念）。
pub(crate) fn notification_title(owner: &str, repo: &str) -> String {
    if repo.is_empty() {
        owner.to_string()
    } else {
        format!("{} / {}", owner, repo)
    }
}

/// 通知正文：`tag - name`；tag 为空（视频源 videoId/bvid 对用户无意义，标题即正文）时
/// 仅显示 name。带重要度时按当前界面语言追加本地化 label。
pub(crate) fn notification_body(
    tag: &str,
    name: &str,
    importance: Option<&str>,
    locale: &str,
) -> String {
    let base = if tag.is_empty() {
        name.to_string()
    } else {
        format!("{} - {}", tag, name)
    };
    match importance {
        Some(imp) => {
            let key = match imp {
                "大" | "high" => "notify.importance_high",
                "中" | "medium" => "notify.importance_medium",
                _ => "notify.importance_low",
            };
            let label = crate::i18n::translate(key, locale);
            format!("{}  |  {}", base, label)
        }
        None => base,
    }
}

#[cfg_attr(
    not(any(windows, all(unix, not(target_os = "macos")))),
    allow(dead_code)
)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum NotificationAction {
    Go,
    Ignore,
    Snooze,
}

#[cfg_attr(
    not(any(windows, all(unix, not(target_os = "macos")))),
    allow(dead_code)
)]
pub(crate) fn handle_notification_action(
    app: &AppHandle,
    action: NotificationAction,
    release_id: i64,
    go_url: &str,
) {
    use tauri_plugin_opener::OpenerExt;

    let state = app.state::<crate::types::AppState>();
    if let Ok(conn) = state.db.get() {
        let rel = crate::db::releases::get_release(&conn, release_id)
            .ok()
            .flatten();
        let (status, snooze_until, key, unknown_key, usage_key) = match action {
            NotificationAction::Go => (
                "clicked",
                None,
                "release.go",
                "release.go_unknown",
                "notify.go",
            ),
            NotificationAction::Ignore => (
                "ignored",
                None,
                "release.ignored",
                "release.ignored_unknown",
                "notify.ignore",
            ),
            NotificationAction::Snooze => (
                "snoozed",
                Some((chrono::Utc::now() + chrono::Duration::hours(24)).to_rfc3339()),
                "release.snoozed",
                "release.snoozed_unknown",
                "notify.snooze",
            ),
        };
        let _ = crate::db::releases::set_notification_state(
            &conn,
            release_id,
            status,
            snooze_until.as_deref(),
        );
        crate::db::usage::record_event_buffered(&state.db, usage_key);
        crate::source::write_release_log(
            &conn,
            rel.as_ref(),
            release_id,
            key,
            unknown_key,
            None,
        );
        let _ = crate::events::ReleaseStateChanged(release_id).emit(app);
        drop(conn);
    } else {
        log::error!("通知回调无法获取数据库连接");
    }

    if action == NotificationAction::Go && !go_url.is_empty() {
        match crate::url_guard::web_url_for_open(go_url) {
            Some(url) => {
                if let Err(e) = app.opener().open_url(url.as_str(), None::<&str>) {
                    log::error!("打开浏览器失败: {}", e);
                } else {
                    log::info!("打开浏览器: {}", url);
                }
            }
            None => log::warn!("通知链接协议不在白名单，已拦截: {}", go_url),
        }
    }
}

#[cfg_attr(not(windows), allow(dead_code))]
pub(crate) fn parse_win_action(action: &str) -> Option<(NotificationAction, i64)> {
    let (kind, rest) = if let Some(rest) = action.strip_prefix("go:") {
        (NotificationAction::Go, rest)
    } else if let Some(rest) = action.strip_prefix("ignore:") {
        (NotificationAction::Ignore, rest)
    } else {
        (NotificationAction::Snooze, action.strip_prefix("snooze:")?)
    };
    Some((kind, rest.parse().unwrap_or(0)))
}

// ═══════════════════════════════════════════════════════════════
// Windows 实现 (WinRT Toast 通知)
// ═══════════════════════════════════════════════════════════════
#[cfg(windows)]
mod inner {
    use tauri::AppHandle;
    use tauri_winrt_notification::Toast;

    /// 每个线程独立的 COM 守卫。
    /// 首次在线程上访问时调用 CoInitializeEx，线程退出时自动调用 CoUninitialize。
    struct ComGuard {
        /// 本线程是否真的持有 COM 引用（仅 S_OK / S_FALSE 才算）
        owned: bool,
    }

    impl ComGuard {
        fn new() -> Self {
            // 返回值不能忽略：线程若已被其他组件以 MTA 初始化，这里会得到
            // RPC_E_CHANGED_MODE（windows-rs 映射为 Err）——此时本线程未增加 COM
            // 引用计数，再配对 CoUninitialize 会偷走别处的引用。
            let init = unsafe {
                windows::Win32::System::Com::CoInitializeEx(
                    None,
                    windows::Win32::System::Com::COINIT_APARTMENTTHREADED,
                )
            };
            if init.is_err() {
                log::warn!("CoInitializeEx 失败（{:?}），本线程不接管 COM 生命周期", init);
            }
            ComGuard { owned: init.is_ok() }
        }
    }

    impl Drop for ComGuard {
        fn drop(&mut self) {
            if !self.owned {
                return;
            }
            unsafe {
                windows::Win32::System::Com::CoUninitialize();
            }
        }
    }

    thread_local! {
        static COM_CTX: ComGuard = ComGuard::new();
    }

    pub fn ensure_com() {
        COM_CTX.with(|_| {});
    }

    #[allow(clippy::too_many_arguments)]
    pub fn send_release_notification(
        app: &AppHandle,
        release_id: i64,
        html_url: String,
        owner: String,
        repo: String,
        tag: String,
        name: String,
        importance: Option<String>,
    ) {
        ensure_com();
        let app_handle = app.clone();
        let go_url = html_url;
        let rid = release_id;

        let result = (|| -> Result<(), Box<dyn std::error::Error>> {
            let locale = crate::notify::current_app_locale(app);
            let title = crate::notify::notification_title(&owner, &repo);
            let body = crate::notify::notification_body(&tag, &name, importance.as_deref(), &locale);
            let go_label = crate::i18n::translate("notify.action_go", &locale);
            let ignore_label = crate::i18n::translate("notify.action_ignore", &locale);
            let snooze_label = crate::i18n::translate("notify.action_snooze", &locale);
            let toast = Toast::new(crate::notify::WINDOWS_AUMID)
                .title(&title)
                .text1(&body)
                .add_button(&go_label, &format!("go:{}", rid))
                .add_button(&ignore_label, &format!("ignore:{}", rid))
                .add_button(&snooze_label, &format!("snooze:{}", rid))
                .on_activated(move |action| {
                    log::info!("通知回调: {:?}", action);
                    match action.as_deref() {
                        // 点主体：WinRT 不带 arguments（库判空后返回 None）→ 唤起窗口并
                        // 聚焦到本次通知对应的 release。rid 是本次通知绑定的 release id，
                        // 与下面按钮分支从 arguments 解析出的 rid 来源不同（后者可被伪造）。
                        None | Some("") => crate::notify::activate_main_window(&app_handle, rid),
                        Some(a) => {
                            if let Some((kind, rid)) = crate::notify::parse_win_action(a) {
                                crate::notify::handle_notification_action(&app_handle, kind, rid, &go_url);
                            }
                        }
                    }
                    Ok(())
                });

            toast.show()?;
            log::info!("通知已发送: {}/{} {}", owner, repo, tag);
            Ok(())
        })();

        if let Err(e) = result {
            // 失败不能只写 log（那只进日志文件、进不了应用内日志页）：统一走留痕 + 受限重试
            crate::notify::handle_send_failure(app, rid, &e.to_string());
        }
    }

    pub fn send_automation_notification(
        app: &AppHandle,
        session_key: String,
        rule_name: String,
        source_name: String,
        release_title: String,
        success: bool,
        error: Option<String>,
    ) {
        ensure_com();
        let app_handle = app.clone();
        let sk = session_key.clone();
        let locale = crate::notify::current_app_locale(app);
        let title = crate::notify::automation_notification_title(&rule_name, success, &locale);
        let body = crate::notify::automation_notification_body(
            &source_name,
            &release_title,
            success,
            error.as_deref(),
        );
        let toast = Toast::new(crate::notify::WINDOWS_AUMID)
            .title(&title)
            .text1(&body)
            .on_activated(move |_| {
                crate::notify::activate_agent_session_window(&app_handle, &sk);
                Ok(())
            });
        if let Err(e) = toast.show() {
            log::error!("发送自动化通知失败: {}", e);
        }
    }
}

// ═══════════════════════════════════════════════════════════════
// Linux 实现 (notify-rust D-Bus 通知)
// ═══════════════════════════════════════════════════════════════
#[cfg(all(unix, not(target_os = "macos")))]
mod inner {
    use tauri::AppHandle;

    #[allow(clippy::too_many_arguments)]
    pub fn send_release_notification(
        app: &AppHandle,
        release_id: i64,
        html_url: String,
        owner: String,
        repo: String,
        tag: String,
        name: String,
        importance: Option<String>,
    ) {
        let locale = crate::notify::current_app_locale(app);
        let title = crate::notify::notification_title(&owner, &repo);
        let body = crate::notify::notification_body(&tag, &name, importance.as_deref(), &locale);
        let open_label = crate::i18n::translate("notify.action_open", &locale);
        let go_label = crate::i18n::translate("notify.action_go", &locale);
        let ignore_label = crate::i18n::translate("notify.action_ignore", &locale);
        let snooze_label = crate::i18n::translate("notify.action_snooze", &locale);

        let handle = match notify_rust::Notification::new()
            .summary(&title)
            .body(&body)
            .appname("RelWatch")
            // XDG 规范下点击通知主体发出的是 ActionInvoked("default")，
            // notify-rust 将其映射为回调字符串 "default"。该 action 必须显式注册，
            // 否则服务器不会为主体点击投递（现有 __closed 分支接不到任何东西）。
            .action("default", &open_label)
            .action("go", &go_label)
            .action("ignore", &ignore_label)
            .action("snooze", &snooze_label)
            .show()
        {
            Ok(h) => h,
            Err(e) => {
                // 失败统一留痕 + 受限重试（与 Windows 分支同源）
                crate::notify::handle_send_failure(app, release_id, &e.to_string());
                return;
            }
        };

        log::info!("通知已发送: {}/{} {}", owner, repo, tag);

        let go_url = html_url;
        let rid = release_id;
        let app_handle = app.clone();

        // wait_for_action 会阻塞当前线程，在独立线程中等待用户操作
        std::thread::spawn(move || {
            let _ = handle.wait_for_action(move |action| {
                log::info!("通知按钮回调: {:?}", action);
                let app = app_handle.clone();

                match action {
                    "default" => crate::notify::activate_main_window(&app, rid),
                    "go" => crate::notify::handle_notification_action(
                        &app,
                        crate::notify::NotificationAction::Go,
                        rid,
                        &go_url,
                    ),
                    "ignore" => crate::notify::handle_notification_action(
                        &app,
                        crate::notify::NotificationAction::Ignore,
                        rid,
                        &go_url,
                    ),
                    "snooze" => crate::notify::handle_notification_action(
                        &app,
                        crate::notify::NotificationAction::Snooze,
                        rid,
                        &go_url,
                    ),
                    "__closed" => {}
                    _ => {}
                }
            });
        });
    }

    pub fn send_automation_notification(
        app: &AppHandle,
        session_key: String,
        rule_name: String,
        source_name: String,
        release_title: String,
        success: bool,
        error: Option<String>,
    ) {
        let locale = crate::notify::current_app_locale(app);
        let title = crate::notify::automation_notification_title(&rule_name, success, &locale);
        let view_label = crate::i18n::translate("notify.action_view", &locale);
        let body = crate::notify::automation_notification_body(
            &source_name,
            &release_title,
            success,
            error.as_deref(),
        );
        let Ok(handle) = notify_rust::Notification::new()
            .summary(&title)
            .body(&body)
            .appname("RelWatch")
            .action("default", &view_label)
            .show()
        else {
            return;
        };
        let app_handle = app.clone();
        std::thread::spawn(move || {
            let _ = handle.wait_for_action(move |action| {
                if action == "default" {
                    crate::notify::activate_agent_session_window(&app_handle, &session_key);
                }
            });
        });
    }
}

// ═══════════════════════════════════════════════════════════════
// macOS 实现 (osascript 通知)
// ═══════════════════════════════════════════════════════════════
#[cfg(target_os = "macos")]
mod inner {
    use tauri::AppHandle;

    /// 使用 osascript display notification 发送 macOS 通知。
    ///
    /// 注意: osascript 不支持动作按钮，因此与 Windows/Linux 不同，
    /// 本实现不包含「前往」「忽略」「稍后提醒」按钮。
    /// TODO: 未来可改用 UNUserNotificationCenter 或 notify-rust 以获得按钮支持。
    #[allow(clippy::too_many_arguments)]
    pub fn send_release_notification(
        app: &AppHandle,
        release_id: i64,
        _html_url: String,
        owner: String,
        repo: String,
        tag: String,
        name: String,
        importance: Option<String>,
    ) {
        use std::process::Command;

        fn escape_apple(s: &str) -> String {
            s.replace('\\', "\\\\")
                .replace('"', "\\\"")
                .replace('\n', " ")
                .replace('\r', " ")
        }

        let locale = crate::notify::current_app_locale(app);
        let title = crate::notify::notification_title(&owner, &repo);
        let body = crate::notify::notification_body(&tag, &name, importance.as_deref(), &locale);

        let script = format!(
            r#"display notification "{}" with title "{}" subtitle "RelWatch""#,
            escape_apple(&body),
            escape_apple(&title),
        );

        match Command::new("osascript").arg("-e").arg(&script).output() {
            Ok(out) if out.status.success() => {
                log::info!("通知已发送: {} / {} {}", owner, repo, tag);
            }
            Ok(out) => {
                let stderr = String::from_utf8_lossy(&out.stderr);
                crate::notify::handle_send_failure(app, release_id, &stderr);
            }
            Err(e) => {
                crate::notify::handle_send_failure(app, release_id, &e.to_string());
            }
        }
    }

    pub fn send_automation_notification(
        app: &AppHandle,
        _session_key: String,
        rule_name: String,
        source_name: String,
        release_title: String,
        success: bool,
        error: Option<String>,
    ) {
        use std::process::Command;
        let escape_apple = |s: &str| {
            s.replace('\\', "\\\\")
                .replace('"', "\\\"")
                .replace('\n', " ")
                .replace('\r', " ")
        };
        let locale = crate::notify::current_app_locale(app);
        let title = crate::notify::automation_notification_title(&rule_name, success, &locale);
        let body = crate::notify::automation_notification_body(
            &source_name,
            &release_title,
            success,
            error.as_deref(),
        );
        let script = format!(
            r#"display notification "{}" with title "{}" subtitle "RelWatch""#,
            escape_apple(&body),
            escape_apple(&title),
        );
        let _ = Command::new("osascript").arg("-e").arg(&script).output();
    }
}

// ═══════════════════════════════════════════════════════════════
// 未知平台回退（仅记录日志，无桌面通知）
// ═══════════════════════════════════════════════════════════════
#[cfg(not(any(windows, target_os = "macos", all(unix, not(target_os = "macos")))))]
mod inner {
    use tauri::AppHandle;

    #[allow(clippy::too_many_arguments)]
    pub fn send_release_notification(
        _app: &AppHandle,
        _release_id: i64,
        _html_url: String,
        _owner: String,
        _repo: String,
        _tag: String,
        _name: String,
        _importance: Option<String>,
    ) {
        log::info!("通知: 当前平台不支持桌面通知");
    }

    pub fn send_automation_notification(
        _app: &AppHandle,
        _session_key: String,
        _rule_name: String,
        _source_name: String,
        _release_title: String,
        _success: bool,
        _error: Option<String>,
    ) {
    }
}

// ── Re-export ─────────────────────────────────────────
pub use inner::{send_automation_notification, send_release_notification};

// ── 权限请求（跨平台空操作）─────────────────────────
pub fn request_permission(_app: &tauri::AppHandle) {}

/// 仅 debug 构建：立即弹出一条测试通知，用于人工验证「点击通知主体」链路。
///
/// 背景：Windows 上「点主体是否触发 Activated 事件」无法自动断言（需真人点击），
/// 而真实通知只在轮询发现新版本时产生，等待成本不可控。托盘菜单「发送测试通知」
/// 调用本函数，取最新一条 release 复刻一次通知，使验证随时可做。
/// 该函数不注册为 Tauri 命令，release 构建中不存在。
#[cfg(debug_assertions)]
pub fn send_test_notification(app: &tauri::AppHandle) {
    use tauri::Manager as _;

    let state = app.state::<crate::types::AppState>();
    let conn = match state.db.get() {
        Ok(c) => c,
        Err(e) => {
            log::error!("测试通知：数据库连接失败: {}", e);
            return;
        }
    };
    // 用目录投影（正文为预览）而非全量：这里只要第一条，没必要把全库正文读进内存
    let tier1 = crate::source::tier1_body_source_types();
    let releases = crate::db::releases::get_release_catalog(&conn, &tier1).unwrap_or_default();
    let Some(r) = releases.into_iter().next() else {
        log::warn!("测试通知：库中暂无 release，无法发送");
        return;
    };
    let html_url = r.html_url.clone();
    let owner = r.owner.clone();
    let repo = r.repo.clone();
    let tag = r.tag_name.clone();
    let name = r.release_name.clone();
    let importance = r.ai_importance.clone();
    let rid = r.id;
    drop(conn);

    log::info!("发送测试通知: id={} {}/{} {}", rid, owner, repo, tag);
    send_release_notification(app, rid, html_url, owner, repo, tag, name, importance);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn notification_title_owner_repo() {
        assert_eq!(notification_title("torvalds", "linux"), "torvalds / linux");
    }

    #[test]
    fn notification_title_empty_repo_owner_only() {
        // 视频源（YouTube/B 站）无仓库概念，repo 为空 → 仅显示可读源名
        assert_eq!(notification_title("某频道", ""), "某频道");
        assert_eq!(notification_title("频道名", ""), "频道名");
    }

    #[test]
    fn notification_body_without_importance() {
        assert_eq!(notification_body("v1.0.0", "Release v1", None, "zh-CN"), "v1.0.0 - Release v1");
    }

    #[test]
    fn notification_body_empty_tag_name_only() {
        // 视频源 tag（videoId/bvid）无意义 → 正文仅显示视频标题
        assert_eq!(notification_body("", "视频标题", None, "zh-CN"), "视频标题");
    }

    #[test]
    fn notification_body_empty_tag_with_importance() {
        assert_eq!(
            notification_body("", "视频标题", Some("大"), "zh-CN"),
            "视频标题  |  重要度: 🔴 大"
        );
    }

    #[test]
    fn notification_body_importance_high() {
        assert_eq!(
            notification_body("v1.0.0", "Release v1", Some("大"), "zh-CN"),
            "v1.0.0 - Release v1  |  重要度: 🔴 大"
        );
        assert_eq!(
            notification_body("v1.0.0", "Release v1", Some("大"), "en-US"),
            "v1.0.0 - Release v1  |  Importance: 🔴 High"
        );
    }

    #[test]
    fn notification_body_importance_medium() {
        assert_eq!(
            notification_body("v1.0.0", "Release v1", Some("中"), "zh-CN"),
            "v1.0.0 - Release v1  |  重要度: 🟡 中"
        );
        assert_eq!(
            notification_body("v1.0.0", "Release v1", Some("中"), "en-US"),
            "v1.0.0 - Release v1  |  Importance: 🟡 Medium"
        );
    }

    #[test]
    fn notification_body_importance_low_and_unknown_fallback() {
        assert_eq!(
            notification_body("v1.0.0", "Release v1", Some("小"), "zh-CN"),
            "v1.0.0 - Release v1  |  重要度: 🟢 小"
        );
        assert_eq!(
            notification_body("v1.0.0", "Release v1", Some("小"), "en-US"),
            "v1.0.0 - Release v1  |  Importance: 🟢 Low"
        );
        // 未知重要度值兜底为“小”
        assert_eq!(
            notification_body("v1.0.0", "Release v1", Some("未知"), "zh-CN"),
            "v1.0.0 - Release v1  |  重要度: 🟢 小"
        );
    }

    #[test]
    fn automation_notification_title_localized() {
        assert_eq!(
            automation_notification_title("Digest", true, "zh-CN"),
            "自动化完成 · Digest"
        );
        assert_eq!(
            automation_notification_title("Digest", false, "zh-CN"),
            "自动化失败 · Digest"
        );
        assert_eq!(
            automation_notification_title("Digest", true, "en-US"),
            "Automation completed · Digest"
        );
        assert_eq!(
            automation_notification_title("Digest", false, "en-US"),
            "Automation failed · Digest"
        );
    }

    #[test]
    fn notification_body_escapes_nothing_but_keeps_empty_fields() {
        // tag/name 为空时保留占位格式（不 panic、不吞字段）；tag 空则仅显示 name
        assert_eq!(notification_body("", "", None, "zh-CN"), "");
        assert_eq!(notification_body("", "Release v1", None, "zh-CN"), "Release v1");
        assert_eq!(notification_body("v1.0.0", "", None, "zh-CN"), "v1.0.0 - ");
    }

    #[test]
    fn parse_win_action_go_ignore_snooze() {
        assert_eq!(
            parse_win_action("go:42"),
            Some((NotificationAction::Go, 42))
        );
        assert_eq!(
            parse_win_action("ignore:7"),
            Some((NotificationAction::Ignore, 7))
        );
        assert_eq!(
            parse_win_action("snooze:99"),
            Some((NotificationAction::Snooze, 99))
        );
    }

    #[test]
    fn parse_win_action_invalid_rid_falls_back_to_zero() {
        assert_eq!(
            parse_win_action("go:abc"),
            Some((NotificationAction::Go, 0))
        );
        assert_eq!(parse_win_action("ignore:"), Some((NotificationAction::Ignore, 0)));
    }

    #[test]
    fn parse_win_action_unknown_returns_none() {
        assert_eq!(parse_win_action("__closed"), None);
        assert_eq!(parse_win_action(""), None);
        assert_eq!(parse_win_action("open:1"), None);
        assert_eq!(parse_win_action("go"), None);
    }

    #[test]
    fn parse_win_action_negative_rid() {
        assert_eq!(parse_win_action("go:-1"), Some((NotificationAction::Go, -1)));
    }

    /// AUMID 与 `tauri.conf.json` 的 `identifier` 必须一致：
    /// NSIS 安装器用 identifier 写快捷方式的 AUMID，进程侧用本常量声明，
    /// 二者漂移会导致通知归属与点击激活静默失效。
    #[test]
    fn aumid_matches_tauri_config() {
        let raw = std::fs::read_to_string(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/tauri.conf.json"
        ))
        .expect("读取 tauri.conf.json 失败");
        let config: serde_json::Value =
            serde_json::from_str(&raw).expect("解析 tauri.conf.json 失败");
        let identifier = config["identifier"]
            .as_str()
            .expect("tauri.conf.json 缺少 identifier");
        assert_eq!(
            WINDOWS_AUMID, identifier,
            "notify.rs 的 WINDOWS_AUMID 与 tauri.conf.json 的 identifier 不一致，\
             会导致 Windows 通知归属与点击激活失效（须同步 NSIS 写入的快捷方式 AUMID）"
        );
    }
}
