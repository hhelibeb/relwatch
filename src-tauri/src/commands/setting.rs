use std::sync::OnceLock;

use tauri::Manager;

use crate::services::setting_service;
pub use crate::services::setting_service::TestDeepseekPayload;
use crate::types::{AppSettings, AppState};

fn settings_update_lock() -> &'static tokio::sync::Mutex<()> {
    static LOCK: OnceLock<tokio::sync::Mutex<()>> = OnceLock::new();
    LOCK.get_or_init(|| tokio::sync::Mutex::new(()))
}

#[tauri::command]
#[specta::specta]
pub async fn get_settings(state: tauri::State<'_, AppState>) -> Result<AppSettings, String> {
    setting_service::get_settings(&state.db)
        .await
        .map_err(|e| e.to_ipc_string())
}

#[tauri::command]
#[specta::specta]
pub async fn update_settings(
    app: tauri::AppHandle,
    payload: AppSettings,
) -> Result<(), String> {
    // 串行化“读旧值 → 落库 → 切换本地控制面 → 失败回滚”，避免并发保存时旧请求的回滚覆盖新保存的模式。
    let _update_guard = settings_update_lock().lock().await;
    let next_local_api_mode = relwatch_ipc::LocalApiMode::parse_lossy(&payload.local_api_mode);
    let next_deepseek_max_concurrency =
        crate::db::settings::clamp_deepseek_max_concurrency(payload.deepseek_max_concurrency);
    let next_shortcut_enabled = payload.global_shortcut_enabled;
    let next_shortcut_raw = payload.global_shortcut.clone();
    let state = app.state::<AppState>();
    let prev_local_api_mode = crate::db::run_blocking(&state.db, |conn| {
        Ok(crate::db::settings::get_setting_str(
            conn,
            crate::db::settings::KEY_LOCAL_API_MODE,
            crate::db::settings::DEFAULT_LOCAL_API_MODE,
        )?)
    })
    .await
    .unwrap_or_else(|_| crate::db::settings::DEFAULT_LOCAL_API_MODE.to_string());

    // 先应用全局快捷键注册/注销：若格式非法、热键被占用或环境不支持，直接失败且不污染 DB
    let prev_active_shortcut = state.global_shortcut.current_active_shortcut();
    state
        .global_shortcut
        .apply_config_arc(app.clone(), next_shortcut_enabled, next_shortcut_raw)
        .await?;

    if let Err(e) = setting_service::update_settings(&state.db, &state.next_poll_at, payload).await
    {
        let (prev_enabled, prev_str) = match prev_active_shortcut {
            Some(s) => (true, s),
            None => (false, String::new()),
        };
        let _ = state
            .global_shortcut
            .apply_config_arc(app.clone(), prev_enabled, prev_str)
            .await;
        return Err(e.to_ipc_string());
    }
    state
        .deepseek_semaphore
        .set_limit(next_deepseek_max_concurrency);

    if let Err(e) = state
        .local_api
        .apply_external_mode_for_app(
            app.clone(),
            state.db.clone(),
            state.next_poll_at.clone(),
            state.deepseek_semaphore.clone(),
            state.agent_runtime.clone(),
            next_local_api_mode,
        )
        .await
    {
        log::error!("local_api: 切换模式 {:?} 失败，回滚设置: {}", next_local_api_mode, e);
        let rollback_val = prev_local_api_mode;
        let _ = crate::db::run_blocking(&state.db, move |conn| {
            crate::db::settings::set_setting(
                conn,
                crate::db::settings::KEY_LOCAL_API_MODE,
                &rollback_val,
            )?;
            Ok(())
        })
        .await;
        return Err(format!("err.local_api_apply_failed|{e}"));
    }
    crate::tray::refresh_tray_menu_locale(&app);
    Ok(())
}

#[tauri::command]
#[specta::specta]
pub async fn set_global_shortcut_paused(
    app: tauri::AppHandle,
    paused: bool,
) -> Result<(), String> {
    let state = app.state::<AppState>();
    state
        .global_shortcut
        .set_paused_arc(app.clone(), paused)
        .await
}

#[tauri::command]
#[specta::specta]
pub async fn set_credential(
    state: tauri::State<'_, AppState>,
    kind: String,
    value: String,
) -> Result<(), String> {
    setting_service::set_credential(&state.db, kind, value)
        .await
        .map_err(|e| e.to_ipc_string())
}

#[tauri::command]
#[specta::specta]
pub async fn test_deepseek_connection(
    state: tauri::State<'_, AppState>,
    payload: Option<TestDeepseekPayload>,
) -> Result<(), String> {
    setting_service::test_deepseek_connection(&state.db, payload)
        .await
        .map_err(|e| e.to_ipc_string())
}
