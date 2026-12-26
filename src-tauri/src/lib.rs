pub mod autostart;
pub mod crypto;
pub mod credential;
pub mod db;
pub mod domain;
pub mod error;
pub mod i18n;
pub(crate) mod services;
mod commands;
mod events;
mod focus;
mod notify;
mod tray;
mod tray_menu;
mod types;
mod http;
pub(crate) mod adapters;
pub mod source;
mod deepseek;
mod poll;
mod retry;
mod net;
mod media;
mod redact;
mod url_guard;
pub mod agent;
pub mod agent_context;
pub mod agent_gate;
pub mod agent_rpc;
pub mod agent_session;
pub mod automation;
pub mod global_shortcut;
pub mod local_api;
pub mod window_state;

use std::sync::atomic::{AtomicI64, Ordering};
use std::sync::Arc;
use tauri::{Listener, Manager};
use tauri_specta::{Builder, collect_commands};

use types::AppState;
use db::settings::{KEY_POLL_INTERVAL, KEY_NEXT_POLL_AT, KEY_MINIMIZE_TO_TRAY, KEY_LOCAL_API_MODE};

/// tauri-specta Builder：为全部命令收集类型信息，供生成前端 TS 绑定。
/// 单独提取为函数，便于 `cargo test` 触发导出（CI 可复现生成）；
/// release 构建同样需要它（invoke_handler 与事件注册）。
fn specta_builder() -> Builder<tauri::Wry> {
    Builder::<tauri::Wry>::new()
        // i64 id 在 JS 侧无精度风险（SQLite rowid / 秒级时间戳均 < 2^53），保持现有 number 类型
        .dangerously_cast_bigints_to_number()
        // Throw 模式：命令失败直接 reject，与前端 invokeI18n 的异常翻译链路兼容
        .error_handling(tauri_specta::ErrorHandlingMode::Throw)
        .events(tauri_specta::collect_events![
            events::ReleaseStateChanged,
            events::PollCompleted,
            events::LogAppended,
            events::SourceAutoDisabled,
            events::Navigate,
            events::FocusRelease,
            events::AgentRunFinished,
            events::AgentRpcStream,
            events::ReleaseTranslateChunk,
            events::AutomationRunUpdated,
            events::FocusAgentSession,
            events::SourcesChanged,
            events::AutomationRulesChanged,
            tray_menu::TrayMenuShow,
        ])
        .commands(collect_commands![
        commands::add_source,
        commands::list_source_types,
        commands::remove_source,
        commands::update_source,
        commands::batch_update_sources,
        commands::batch_remove_sources,
        commands::list_sources,
        commands::get_release_catalog,
        commands::get_release_detail,
        commands::get_release_search_bodies,
        commands::get_release_search_bodies_by_ids,
        commands::set_notification_state,
        commands::set_release_flag,
        commands::delete_release,
        commands::batch_update_release_status,
        commands::batch_set_release_flag,
        commands::batch_delete_releases,
        commands::mark_source_releases_read,
        commands::translate_release,
        commands::clear_logs,
        commands::trigger_poll,
        commands::check_single_source,
        commands::get_settings,
        commands::update_settings,
        commands::set_global_shortcut_paused,
        commands::get_poll_countdown,
        commands::set_credential,
        commands::read_bilibili_login_cookie,
        commands::close_bilibili_login_window,
        commands::open_bilibili_login_window,
        commands::test_deepseek_connection,
        commands::search_logs,
        commands::report_frontend_error,
        commands::export_backup,
        commands::import_backup,
        commands::get_auto_backup_info,
        commands::pick_auto_backup_dir,
        commands::hide_to_tray,
        commands::open_release_detail_window,
        commands::fetch_url_bytes,
        commands::set_clipboard_text,
        commands::set_clipboard_image,
        commands::record_usage,
        commands::get_usage_stats,
        commands::clear_usage_stats,
        commands::get_ai_usage_stats,
        commands::save_agent_config,
        commands::get_agent_config,
        commands::get_agent_ws_width,
        commands::save_agent_ws_width,
        commands::get_agent_available_models,
        commands::run_agent_job,
        commands::list_agent_runs,
        commands::get_agent_queue_status,
        commands::get_agent_queue,
        commands::get_agent_session_usage,
        commands::list_agent_messages,
        commands::list_agent_sessions,
        commands::cancel_agent_run,
        commands::delete_agent_session,
        commands::prune_agent_sessions,
        commands::get_agent_session_command,
        commands::open_agent_session,
        commands::get_agent_rpc_status,
        commands::restart_agent_rpc,
        commands::export_agent_session,
        commands::agent_shutdown_for_update,
        commands::updater_check,
        commands::updater_download_started,
        commands::updater_download_failed,
        commands::updater_install_started,
        commands::get_automation_settings,
        commands::save_automation_settings,
        commands::set_automation_paused,
        commands::list_automation_rules,
        commands::create_automation_rule,
        commands::update_automation_rule,
        commands::set_automation_rule_enabled,
        commands::delete_automation_rule,
        commands::list_automation_runs,
        commands::preview_automation_rule,
        commands::test_run_automation_rule,
        commands::get_local_api_cli_info,
        commands::install_local_api_cli,
        commands::set_local_api_cli_windows_path,
        commands::export_local_api_skill,
        tray_menu::hide_tray_menu_window,
        tray_menu::sync_tray_menu_size,
        tray_menu::run_tray_menu_action,
    ])
}

/// 导出 TS 绑定到前端 src/bindings.ts（debug 构建运行时 + CI 测试两处触发）。
#[cfg(debug_assertions)]
pub fn export_bindings() {
    specta_builder()
        .export(
            specta_typescript::Typescript::default().header("/* eslint-disable */"),
            concat!(env!("CARGO_MANIFEST_DIR"), "/../src/bindings.ts"),
        )
        .expect("Failed to export typescript bindings");
}

/// 声明进程的 AppUserModelID（AUMID），使 Windows 通知归属到 RelWatch 而非 PowerShell。
///
/// 必须在**创建任何窗口之前**调用（此处位于 `tauri::Builder` 构建之前），否则任务栏
/// 分组与 toast 归属可能不生效。AUMID 值由 NSIS 安装器写入快捷方式
/// （`nsis/utils.nsh` 的 `SetLnkAppUserModelId`），与 `notify::WINDOWS_AUMID` 同源。
/// 失败时仅告警：退回当前行为（通知仍会显示，只是来源名可能不正确）。
#[cfg(windows)]
fn declare_app_user_model_id() {
    use windows::Win32::UI::Shell::SetCurrentProcessExplicitAppUserModelID;
    use windows::core::PCWSTR;

    let aumid: Vec<u16> = format!("{}\0", notify::WINDOWS_AUMID).encode_utf16().collect();
    // 此刻日志插件尚未注册（setup 中才挂载），log 宏是空操作，故用 eprintln
    if let Err(e) = unsafe { SetCurrentProcessExplicitAppUserModelID(PCWSTR(aumid.as_ptr())) } {
        eprintln!("WARNING: 设置 AppUserModelID 失败，通知来源可能显示不正确: {}", e);
    }
}

/// 退出时留给 pi RPC 常驻进程优雅收尾的时间预算。
///
/// 取 3 秒的依据：正常路径下 `RpcProcess::shutdown` 只需「关 stdin + 等 500ms」，
/// 远小于该值，因而不会拖慢退出；异常路径下它就是主线程被阻塞的**硬上限**。
const EXIT_SHUTDOWN_BUDGET: std::time::Duration = std::time::Duration::from_secs(3);

/// 有界等待一个清理 future，返回它是否在 `budget` 内完成。
///
/// **为什么不用 `tokio::time::timeout` 兜底**：它同样依赖 tokio 的 timer driver，
/// 而这里要防的恰恰是「tokio 内部不推进」这类悬挂 —— 那种情况下 timeout 自身也不会
/// 到期，等于没兜住。改走 `std::sync::mpsc::recv_timeout`（基于 OS 同步原语，与 tokio
/// 内部状态完全无关），才是真上限。
///
/// **为什么把清理 future 丢给 `async_runtime::spawn` 而不是 `block_on`**：`block_on`
/// 会占住当前线程直到 future 完成，调用方（退出路径上的 Tauri 主线程）就再没有被
/// 第三方收回控制权的机会 —— 那正是「点了退出之后永久卡死」的成因。交给线程池后，
/// 取消权始终留在调用方手里。
fn await_bounded<F>(cleanup: F, budget: std::time::Duration) -> bool
where
    F: std::future::Future<Output = ()> + Send + 'static,
{
    let (tx, rx) = std::sync::mpsc::channel();
    tauri::async_runtime::spawn(async move {
        cleanup.await;
        // 发送失败 = 调用方已超时离开；这是预期路径之一，无需处理
        let _ = tx.send(());
    });
    rx.recv_timeout(budget).is_ok()
}

/// 日志行格式化：`log::` 出口（stdout 与 `RelWatch.log`）的**唯一**文本组装点。
///
/// 独立成函数是为了可测——`tauri_plugin_log::FormatCallback` 在测试里构造不出来，
/// 但这一行就是落到用户磁盘上的全部内容，凭据脱敏必须在它上面验。格式与插件默认值
/// 等价（UTC 时间 + target + level + 消息），时间基准同插件默认的 `UseUtc`。
fn log_line(now: chrono::DateTime<chrono::Utc>, target: &str, level: &str, message: &str) -> String {
    format!(
        "[{}][{}][{}][{}] {}",
        now.format("%Y-%m-%d"),
        now.format("%H:%M:%S"),
        target,
        level,
        crate::redact::redact(message)
    )
}

/// 主窗口退场时关闭其余副窗口。
///
/// 托盘菜单窗口的 `CloseRequested` 会 `prevent_close` 改为隐藏，必须调用 `destroy()` 绕过拦截，
/// 否则主窗口关闭后托盘菜单隐藏实例仍存活，Tauri 事件循环将永远不会退出。
fn close_secondary_windows<R: tauri::Runtime>(app: &impl tauri::Manager<R>) {
    for (label, w) in app.webview_windows() {
        if label == tray_menu::TRAY_MENU_WINDOW_LABEL {
            let _ = w.destroy();
        } else if label != "main" {
            let _ = w.close();
        }
    }
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    http::ensure_rustls_crypto_provider();

    // 先声明 AUMID 再建窗口（Windows 要求在任何 UI 创建前设置）
    #[cfg(windows)]
    declare_app_user_model_id();

    if let Err(e) = crypto::initialize_master_key() {
        eprintln!(
            "FATAL: 无法初始化加密密钥: {}\n请确保 OS keyring 可用（Linux 需安装并运行 dbus 和密钥环守护进程）。\nLinux: sudo apt install gnome-keyring 或 secret-service-dbus\nmacOS / Windows: 通常无需额外操作",
            e
        );
        std::process::exit(1);
    }

    let pool = db::init::init_pool().expect("Failed to initialize database");

    // 一致性检查：确保 master key 能解密 DB 中已有的 v2 密文
    // 如果出现不匹配，自动清空对应设置项并打印警告（不阻塞启动）
    {
        let conn = pool.get().expect("Failed to get db connection");
        let cleared = crypto::verify_master_key_consistency(&conn);
        if !cleared.is_empty() {
            eprintln!(
                "WARNING: master key 无法解密以下数据，已自动清空，请重新设置：{}",
                cleared.join(", ")
            );
        }
    }

    let next_poll_val;
    {
        let conn = pool.get().expect("Failed to get db connection");
        if db::settings::get_setting(&conn, KEY_POLL_INTERVAL)
            .unwrap_or(None)
            .is_none()
        {
            let _ = db::settings::set_setting(&conn, KEY_POLL_INTERVAL, "30");
        }

        let now = chrono::Utc::now().timestamp();
        next_poll_val = db::settings::get_setting(&conn, KEY_NEXT_POLL_AT)
            .ok()
            .flatten()
            .and_then(|v| v.parse::<i64>().ok())
            .filter(|&v| v > now)
            .unwrap_or(now);
    }
    let next_poll = Arc::new(AtomicI64::new(next_poll_val));
    let deepseek_max_concurrency = {
        let conn = pool.get().expect("Failed to get db connection");
        db::settings::load_deepseek_max_concurrency(&conn)
    };
    let deepseek_semaphore = crate::agent_gate::ConcurrencyGate::new_ai(deepseek_max_concurrency);
    // Agent 提交的并发上限（= 同时执行的会话数），取自设置页 agent_max_concurrency。
    // 保存配置 / 导入备份后由 ConcurrencyGate 就地调整，无需重启应用。
    //
    // 与 RpcManager 进程池的分工：闸门在这里（pending→running 的语义边界），
    // 池只管进程生命周期（1 个常驻 + 最多 N-1 个用完即关的临时进程）。
    let agent_max_concurrency = {
        let conn = pool.get().expect("Failed to get db connection");
        db::agent::load_agent_config(&conn)
            .map(|c| c.max_concurrency)
            .unwrap_or(db::agent::DEFAULT_AGENT_MAX_CONCURRENCY)
    };
    let agent_gate = crate::agent_gate::ConcurrencyGate::new(agent_max_concurrency);
    let automation_gate = crate::agent_gate::ConcurrencyGate::new(
        crate::automation::automation_gate_limit(agent_max_concurrency),
    );

    // 开发/测试构建时把最新 TS 绑定写入前端（CI 亦可通过 cargo test 触发）
    #[cfg(debug_assertions)]
    export_bindings();

    let builder = tauri::Builder::default()
        .plugin(tauri_plugin_single_instance::init(|app, _argv, _cwd| {
            if let Some(window) = app.get_webview_window("main") {
                focus::show_and_focus(&window);
            }
        }))
        // 应用内更新（tauri.conf.json plugins.updater 配置 endpoint/pubkey）与 relaunch
        .plugin(tauri_plugin_updater::Builder::new().build())
        .plugin(tauri_plugin_process::init())
        .plugin(tauri_plugin_notification::init())
        .plugin(tauri_plugin_opener::init())
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_clipboard_manager::init())
        .plugin({
            use tauri_plugin_prevent_default::Flags;
            let keep = if cfg!(debug_assertions) {
                Flags::FIND | Flags::FOCUS_MOVE | Flags::CONTEXT_MENU
                    | Flags::DEV_TOOLS | Flags::RELOAD
            } else {
                Flags::FIND | Flags::FOCUS_MOVE | Flags::CONTEXT_MENU
            };
            tauri_plugin_prevent_default::Builder::new()
                .with_flags(Flags::all().difference(keep))
                .build()
        });

    // 开发期 UI 调试桥（mcp-server-tauri）：仅在 debug + 显式开启 `mcp-bridge` feature 时注册，
    // 且强制绑定 127.0.0.1（插件默认 0.0.0.0 且 WebSocket 无鉴权，绝不暴露到局域网或正式版）。
    #[cfg(all(debug_assertions, feature = "mcp-bridge"))]
    let builder = builder.plugin(
        tauri_plugin_mcp_bridge::Builder::new()
            .bind_address("127.0.0.1")
            .build(),
    );

    builder
        .manage(AppState {
            agent_rpc: std::sync::Arc::new(crate::agent_rpc::RpcManager::new(pool.clone())),
            agent_cancelled: std::sync::Arc::new(std::sync::Mutex::new(std::collections::HashSet::new())),
            agent_runtime: std::sync::Arc::new(crate::agent_gate::AgentRuntimeTracker::new()),
            db: pool,
            next_poll_at: next_poll.clone(),
            deepseek_semaphore,
            agent_gate,
            automation_gate,
            local_api: std::sync::Arc::new(crate::local_api::LocalApiManager::new()),
            global_shortcut: std::sync::Arc::new(
                crate::global_shortcut::GlobalShortcutManager::new(),
            ),
            window_state: std::sync::Arc::new(crate::window_state::MainWindowStateTracker::new()),
        })
        // 命令清单单一来源：invoke_handler 从同一个 specta Builder 生成，与 collect_commands! 共用一份清单。
        .invoke_handler(specta_builder().invoke_handler())
        // media 图片网关：前端把远程图片改写为 http://media.localhost/<url>，
        // 此处拦截并用已按 ProxyPolicy 构建的 reqwest client 下载返回（继承应用代理）。
        // 注册必须在使用前完成；handler 闭包在每次请求时触发，经 UriSchemeContext
        // 取 app handle（读 DB 代理设置），下载在独立线程执行后经 responder 异步返回，
        // 避免阻塞 WebView 请求线程。
        .register_asynchronous_uri_scheme_protocol("media", |ctx, request, responder| {
            let app = ctx.app_handle().clone();
            let uri = request.uri().to_string();
            tauri::async_runtime::spawn(async move {
                let path = uri
                    .split("localhost/")
                    .nth(1)
                    .map(|p| p.to_string())
                    .unwrap_or_default();
                let response = crate::media::handle_media_request(&app, &path).await;
                responder.respond(response);
            });
        })
        .setup(|app| {
            // 仅在开发期启用 mcp-bridge 时动态授予主窗口与版本详情独立窗口
            // `mcp-bridge:default` 权限，避免把调试权限写进生产 `capabilities/default.json`；
            // 需在建窗前注入，防止首屏注入的 `bridge.js` 调用 `request_script_injection` 时被 ACL 拒绝。
            // 窗口名按 glob 匹配：独立窗口由 `commands::window::release_detail_window_label` 动态建窗，
            // 漏掉该模式会导致对其 screenshot / execute_js 落 `script_result` 时被 ACL 拒绝。
            #[cfg(all(debug_assertions, feature = "mcp-bridge"))]
            app.add_capability(
                tauri::ipc::CapabilityBuilder::new("mcp-bridge")
                    .windows(["main", "release-detail-*"])
                    .permission("mcp-bridge:default"),
            )?;

            // 主窗口在 Rust 侧建窗：on_navigation 导航守卫只能在 builder 上挂载。
            // 这是纵深防御——主 webview 的五重防线（useExternalLinkGuard / DOMPurify / CSP /
            // wry 新窗拒绝 / 禁拖放）全在前端层，这道 Rust 层守卫把「任意内容
            // 成为主窗口文档」从根源排除：只放行自家 origin，http(s) 外链交给
            // 系统浏览器（与前端 useExternalLinkGuard 行为一致），其余（media
            // 等自定义协议域、file: 等）一律拦截并记日志。
            let app_handle = app.handle().clone();
            // dev server 端口仅在 debug 构建下放行，生产构建强制为 None
            let dev_port = commands::window::app_dev_port(&app_handle);
            let initial_theme = commands::window::resolve_initial_window_theme(&app_handle);
            // 先以 visible(false) 建窗，待恢复上次位置与尺寸后再按需显示，避免默认居中闪屏，
            // 同时与 --autostart 静默驻留托盘无缝衔接。
            let (main_builder, mica_guard) = commands::window::configure_borderless_window_builder(
                tauri::WebviewWindowBuilder::new(
                    app,
                    "main",
                    tauri::WebviewUrl::App("index.html".into()),
                )
                .title("RelWatch")
                .inner_size(750.0, 750.0)
                .min_inner_size(710.0, 450.0)
                .resizable(true)
                .center()
                .visible(false)
                .disable_drag_drop_handler()
                .on_navigation(move |url| {
                    commands::window::handle_app_window_navigation(&app_handle, url, dev_port)
                }),
                initial_theme,
            );
            let main_window = main_builder.build()?;
            commands::window::apply_borderless_window_effects(&main_window, &mica_guard);

            {
                let state = app.state::<AppState>();
                if let Ok(conn) = state.db.get() {
                    window_state::restore_main_window_state(&main_window, &conn);
                }
                state.window_state.seed_from_window(&main_window);
            }

            // 注册事件名映射（release 构建的 emit 同样依赖），必须在 emit 之前挂载
            specta_builder().mount_events(app);

            // 日志插件必须在 release 也挂载：Windows GUI 进程没有控制台，未注册 logger 时
            // 全部 `log::error!` 都是纯 no-op，轮询 panic、断路器自动禁用、Agent 批失败
            // 这些排障线索会整条落不了盘。
            //
            // 代价是 `log::` 成了与 DB 日志并列的第二个落盘出口，而日志文件会被用户带出去
            // 排障，所以它必须和 DB 出口一样默认脱敏（见 redact.rs 的出口清单）：错误文本
            // 常回显带凭据的 URL（YouTube 的 `&key=AIza…`、代理的 `http://user:pass@…`），
            // 不脱敏就等于把凭据明文写进用户磁盘。过滤放在根 dispatch 的格式化器里：
            // 它的产物会下发给全部 target（stdout 与 LogDir 文件），一次覆盖全仓 100+
            // 处 `log::` 调用点——散在调用点上的话，新增一行日志就可能重新开一个口子。
            //
            // 默认 target 已含 LogDir 文件输出（KeepOne 轮转）与 stdout，无需另指定；
            // 默认 40KB 上限在 Info 级下只够留存极短历史，放宽到 5MiB 才有排查价值。
            app.handle().plugin(
                tauri_plugin_log::Builder::default()
                    .level(log::LevelFilter::Info)
                    .max_file_size(5 * 1024 * 1024)
                    .format(|out, message, record| {
                        out.finish(format_args!(
                            "{}",
                            log_line(
                                chrono::Utc::now(),
                                record.target(),
                                record.level().as_str(),
                                &message.to_string(),
                            )
                        ))
                    })
                    .build(),
            )?;

            tray_menu::setup_tray_menu_window(app.handle())?;
            tray::create_tray(app.handle())?;
            tray::setup_tray_listeners(app.handle());
            tray::update_tray_badge(app.handle());
            notify::request_permission(app.handle());

            // 监听前端 Agent 面板展开/收起及主区基准宽度，避免面板撑宽的临时尺寸污染主窗口记忆
            {
                let app_for_layout = app.handle().clone();
                app.listen(window_state::EVENT_AGENT_PANEL_LAYOUT, move |event| {
                    if let Ok(payload) = serde_json::from_str::<window_state::AgentPanelLayoutPayload>(
                        event.payload(),
                    ) {
                        let scale = app_for_layout
                            .get_webview_window("main")
                            .and_then(|w| w.scale_factor().ok())
                            .unwrap_or(1.0);
                        let state = app_for_layout.state::<AppState>();
                        state.window_state.set_agent_panel_layout(
                            payload.open,
                            payload.main_width,
                            scale,
                        );
                    }
                });
            }

            // 非开机自启动（不带 --autostart 参数）时才显示主窗口；自启动则直接保持隐藏在托盘
            if !std::env::args().any(|a| a == "--autostart") {
                let _ = main_window.show();
            }

            {
                let app_clone = app.handle().clone();
                main_window.on_window_event(move |event| match event {
                    tauri::WindowEvent::Moved(pos) => {
                        if let Some(w) = app_clone.get_webview_window("main") {
                            app_clone.state::<AppState>().window_state.record_moved(&w, *pos);
                        }
                    }
                    tauri::WindowEvent::Resized(size) => {
                        if let Some(w) = app_clone.get_webview_window("main") {
                            app_clone.state::<AppState>().window_state.record_resized(&w, *size);
                        }
                    }
                    // 主窗口获得焦点时收起自绘托盘菜单（覆盖小窗因前台锁未拿到焦点时点击主窗的情况）
                    tauri::WindowEvent::Focused(true) => {
                        crate::tray_menu::hide_tray_menu(&app_clone);
                    }
                    tauri::WindowEvent::CloseRequested { api, .. } => {
                        window_state::persist_main_window_state(&app_clone);
                        let state = app_clone.state::<AppState>();
                        let conn = match state.db.get() {
                            Ok(c) => c,
                            Err(e) => {
                                log::error!("关闭窗口时数据库连接失败: {}", e);
                                poll::stop_poll();
                                close_secondary_windows(&app_clone);
                                return;
                            }
                        };
                        let minimize = db::settings::get_setting(&conn, KEY_MINIMIZE_TO_TRAY)
                            .ok()
                            .flatten()
                            .map(|v| v == "true")
                            .unwrap_or(true);
                        let next = state.next_poll_at.load(Ordering::Relaxed);
                        let _ = db::settings::set_setting(&conn, KEY_NEXT_POLL_AT, &next.to_string());
                        drop(conn);
                        if minimize {
                            api.prevent_close();
                            if let Some(w) = app_clone.get_webview_window("main") {
                                let _ = w.hide();
                            }
                        } else {
                            poll::stop_poll();
                            close_secondary_windows(&app_clone);
                        }
                    }
                    _ => {}
                });
            }

            let app_handle = app.handle().clone();
            poll::start_poll_thread(app_handle, next_poll.clone());
            services::backup_service::start_auto_backup_task(app.handle().clone());

            // 全局快捷键插件容错挂载：纯 Wayland / 无桌面环境下初始化失败不应阻断主程序启动；
            // 启动注册放进异步任务，避开插件内部 `run_on_main_thread` 在 setup 主线程阻塞死锁。
            if let Err(e) = app.handle().plugin(
                tauri_plugin_global_shortcut::Builder::new()
                    .with_handler(|app, _shortcut, event| {
                        global_shortcut::handle_shortcut_event(app, event.state);
                    })
                    .build(),
            ) {
                log::warn!(
                    "global_shortcut: 插件初始化失败（当前桌面环境可能不支持全局快捷键）: {}",
                    e
                );
            } else {
                let state = app.state::<AppState>();
                state.global_shortcut.spawn_init_from_db(app.handle().clone());
            }

            // 按已保存设置启动本地控制面（外部通道与内置 Agent 通道独立，全 off 时不监听也不写发现文件）
            {
                let state = app.state::<AppState>();
                let policy = state
                    .db
                    .get()
                    .ok()
                    .map(|conn| {
                        let external = db::settings::get_setting(&conn, KEY_LOCAL_API_MODE)
                            .ok()
                            .flatten()
                            .map(|raw| relwatch_ipc::LocalApiMode::parse_lossy(&raw))
                            .unwrap_or(relwatch_ipc::LocalApiMode::Off);
                        let internal = db::agent::load_agent_config(&conn)
                            .map(|cfg| cfg.effective_internal_local_api_mode())
                            .unwrap_or(relwatch_ipc::LocalApiMode::Off);
                        crate::local_api::guard::LocalApiPolicy { external, internal }
                    })
                    .unwrap_or_default();
                state.local_api.spawn_apply_policy_for_app(
                    app.handle().clone(),
                    state.db.clone(),
                    next_poll,
                    state.deepseek_semaphore.clone(),
                    state.agent_runtime.clone(),
                    policy,
                );
            }

            Ok(())
        })
        .build(tauri::generate_context!())
        .expect("error while building tauri application")
        .run(|app_handle, event| {
            // 应用退出：优雅关闭 pi RPC 常驻进程（关 stdin → pi 自身清理子进程）。
            //
            // 这里的等待**必须有界**。本回调跑在 Tauri 事件循环所在的**主线程**上，
            // 它返回之后才轮到 `cleanup_before_exit()`（隐窗口 / 清托盘图标）与
            // `process::exit`。若在此无限阻塞，主线程的消息循环就停摆：窗口与托盘
            // 全部无响应、进程也不会退出 —— 用户看到的就是「点了托盘退出之后卡死，
            // 只能去任务管理器强杀」（1.17.2 / Windows 11 实测发生过：长休眠唤醒后
            // 点退出，`Responding=False` 持续悬挂，WER 记 AppHangTransient）。
            if let tauri::RunEvent::Exit = event {
                let state = app_handle.state::<AppState>();
                let rpc = state.agent_rpc.clone();
                let local_api = state.local_api.clone();
                let exit_db = state.db.clone();
                let window_snapshot = state.window_state.snapshot();
                let closed = await_bounded(
                    async move {
                        local_api.shutdown_for_exit().await;
                        rpc.shutdown().await;
                        if let Some(snap) = window_snapshot {
                            if let Ok(conn) = exit_db.get() {
                                let _ = window_state::save_state_to_db(&conn, &snap);
                            }
                        }
                        db::usage::flush_buffered_async(exit_db).await;
                    },
                    EXIT_SHUTDOWN_BUDGET,
                );
                if !closed {
                    // 放弃等待是安全兜底，不需要重试也不该 panic：
                    // Windows 侧 pi 由 JobObject 兜着（ProcessScope 的
                    // JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE —— 本进程退出、句柄关闭时
                    // 内核终止整棵作业树）；Unix 侧 pi 以新进程组首领启动，
                    // kill_process_tree 同样不依赖本函数跑完。最坏后果只是 pi 少了
                    // 一个优雅收尾窗口，不会有孤儿进程残留。
                    //
                    // 留痕走降级文件而不是 DB：退出路径不该为了记一行日志去同步取
                    // DB 连接（那正是这条退出路径要避免的阻塞面，且此刻进程即将终止）。
                    // 持久化记录仍然必要 —— release 版无控制台，`eprintln!` 看不见；
                    // 日志插件虽已挂载（见 setup），但它的产物是无结构的一行纯文本，
                    // 而这里要的是与 `logs` 表列序对齐、可人工导入的 key + args 条目。
                    eprintln!(
                        "WARNING: pi RPC 进程未在 {:?} 内结束，放弃等待并继续退出（子进程由内核兜底回收）",
                        EXIT_SHUTDOWN_BUDGET
                    );
                    crate::db::logs::write_fallback_only(
                        "WARN",
                        "agent.exit_shutdown_timeout",
                        &format!("{{\"budget_secs\":{}}}", EXIT_SHUTDOWN_BUDGET.as_secs()),
                    );
                }
            }
        });
}
#[cfg(test)]
mod tests {
    /// 日志出口必须脱敏。`log::` 在 release 也落盘（`%LOCALAPPDATA%\com.relwatch\logs\
    /// RelWatch.log`），而用户会把该文件发给他人排障——错误文本里回显的 URL 一旦带
    /// 凭据，就是凭据明文外泄。这里的报文取 redact.rs 里的真实形态（YouTube Data API）。
    #[test]
    fn log_line_redacts_credentials() {
        let line = super::log_line(
            chrono::DateTime::<chrono::Utc>::from(std::time::UNIX_EPOCH),
            "app_lib::youtube",
            "WARN",
            r#"请求失败(状态=0), 将重试: err.request_failed|error sending request for url (https://youtube.googleapis.com/youtube/v3/channels?id=UC1&key=AIzaSyFAKEKEY0000000000000000000000)"#,
        );
        assert!(
            line.starts_with("[1970-01-01][00:00:00][app_lib::youtube][WARN] "),
            "格式应与插件默认值等价: {line}"
        );
        assert!(!line.contains("AIzaSy"), "凭据泄露到日志文件: {line}");
        assert!(line.contains("&key=***)"), "参数名与闭合括号应保留：{line}");
    }

    /// 触发 TS 绑定导出：`cargo test` 即重新生成 src/bindings.ts，CI 可据此检查同步。
    #[test]
    #[cfg(debug_assertions)]
    fn export_typescript_bindings() {
        super::export_bindings();
    }

    /// 清理在预算内完成时立即返回 true，不空等到预算用尽。
    #[test]
    fn await_bounded_returns_true_when_cleanup_finishes() {
        let budget = std::time::Duration::from_secs(10);
        let t0 = std::time::Instant::now();
        let finished = super::await_bounded(async {}, budget);
        let elapsed = t0.elapsed();
        assert!(finished, "清理立即完成时应报告已结束");
        assert!(
            elapsed < std::time::Duration::from_secs(2),
            "不应等到 {budget:?} 预算耗尽，实际 {elapsed:?}"
        );
    }

    /// 清理永不完成时必须在预算处放弃（返回 false），而不是把调用方永久挂住
    /// —— 这是「点退出后卡死」的回归护栏：把实现换回 `block_on` 本用例会挂死。
    #[test]
    fn await_bounded_gives_up_at_budget() {
        let budget = std::time::Duration::from_millis(300);
        let t0 = std::time::Instant::now();
        let finished = super::await_bounded(std::future::pending(), budget);
        let elapsed = t0.elapsed();
        assert!(!finished, "清理卡住时不应报告已结束");
        assert!(elapsed >= budget, "应至少等满预算，实际 {elapsed:?}");
        assert!(
            elapsed < std::time::Duration::from_secs(5),
            "放弃等待必须及时（硬上限），实际 {elapsed:?}"
        );
    }
}


