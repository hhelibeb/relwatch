use tauri::Manager;
use tauri_plugin_dialog::DialogExt;

use crate::services::backup_service::{self, AutoBackupInfo};

async fn pick_folder_dialog(
    app: &tauri::AppHandle,
    initial_dir: Option<&str>,
) -> Option<tauri_plugin_dialog::FilePath> {
    let (tx, rx) = tokio::sync::oneshot::channel();
    let mut builder = app.dialog().file();
    if let Some(dir) = initial_dir.map(str::trim).filter(|s| !s.is_empty()) {
        let p = std::path::PathBuf::from(dir);
        if p.is_dir() {
            builder = builder.set_directory(p);
        }
    }
    builder.pick_folder(move |path| {
        let _ = tx.send(path);
    });
    rx.await.unwrap_or(None)
}

async fn save_file_dialog(app: &tauri::AppHandle) -> Option<tauri_plugin_dialog::FilePath> {
    let (tx, rx) = tokio::sync::oneshot::channel();
    app.dialog()
        .file()
        .add_filter("Database", &["db"])
        .set_file_name(format!(
            "relwatch-backup.{}.{}.db",
            chrono::Local::now().format("%Y%m%d-%H%M%S"),
            hostname::get()
                .map(|h| h.to_string_lossy().to_string())
                .unwrap_or_else(|_| "unknown".to_string())
        ))
        .save_file(move |path| {
            let _ = tx.send(path);
        });
    rx.await.unwrap_or(None)
}

async fn open_file_dialog(app: &tauri::AppHandle) -> Option<tauri_plugin_dialog::FilePath> {
    let (tx, rx) = tokio::sync::oneshot::channel();
    app.dialog()
        .file()
        .add_filter("Database", &["db"])
        .pick_file(move |path| {
            let _ = tx.send(path);
        });
    rx.await.unwrap_or(None)
}

#[tauri::command]
#[specta::specta]
pub async fn get_auto_backup_info(
    state: tauri::State<'_, crate::types::AppState>,
) -> Result<AutoBackupInfo, String> {
    backup_service::get_auto_backup_info(&state.db)
        .await
        .map_err(|e| e.to_ipc_string())
}

#[tauri::command]
#[specta::specta]
pub async fn pick_auto_backup_dir(
    app: tauri::AppHandle,
    initial_dir: Option<String>,
) -> Result<Option<String>, String> {
    let Some(path) = pick_folder_dialog(&app, initial_dir.as_deref()).await else {
        return Ok(None);
    };
    let Some(dir) = path.as_path().map(|p| p.to_string_lossy().to_string()) else {
        return Err("err.backup_export_failed|path is not a filesystem path".to_string());
    };
    Ok(Some(dir))
}

#[tauri::command]
#[specta::specta]
pub async fn export_backup(app: tauri::AppHandle) -> Result<String, String> {
    let path = save_file_dialog(&app)
        .await
        .ok_or_else(|| "err.backup_cancelled_export".to_string())?;
    let Some(target) = path.as_path().map(|p| p.to_path_buf()) else {
        return Err("err.backup_export_failed|path is not a filesystem path".to_string());
    };
    let state = app.state::<crate::types::AppState>();
    backup_service::export_backup_to_path(&state.db, target)
        .await
        .map_err(|e| e.to_ipc_string())
}

#[tauri::command]
#[specta::specta]
pub async fn import_backup(app: tauri::AppHandle) -> Result<(), String> {
    let path = open_file_dialog(&app)
        .await
        .ok_or_else(|| "err.backup_cancelled_import".to_string())?;
    let Some(src_path) = path.as_path().map(|p| p.to_path_buf()) else {
        return Err("err.backup_open_failed|path is not a filesystem path".to_string());
    };

    // 在关停本地控制面之前先校验文件是否为合法 SQLite，避免选错文件时白白断开在途 IPC 客户端。
    let precheck_path = src_path.to_string_lossy().to_string();
    tokio::task::spawn_blocking(move || backup_service::validate_sqlite_file(&precheck_path))
        .await
        .map_err(|e| format!("err.backup_read_failed|{e}"))?
        .map_err(|e| e.to_ipc_string())?;

    let state = app.state::<crate::types::AppState>();
    // 在替换数据库前先关停本地控制面并释放全局快捷键，防止旧写请求落到新库，
    // 同时也落实导入后 fail-closed（backup_service 事务内会同步把 DB 中的控制面与全局快捷键开关重置关闭）。
    let prev_policy = state.local_api.current_policy();
    let prev_shortcut = state.global_shortcut.current_active_shortcut();
    state.local_api.shutdown().await;
    let _ = state
        .global_shortcut
        .apply_config_arc(app.clone(), false, String::new())
        .await;

    let restore_attempted = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    if let Err(e) = backup_service::import_backup_from_path_tracked(
        &state.db,
        &state.agent_gate,
        &state.automation_gate,
        &state.deepseek_semaphore,
        src_path,
        std::sync::Arc::clone(&restore_attempted),
    )
    .await
    {
        if !restore_attempted.load(std::sync::atomic::Ordering::Acquire) {
            // 尚未开始页级替换（例如轮询忙或源文件打不开）：库原封不动，按导入前进程内快照恢复控制面，
            // 绝不从数据库回读，避免误启用任何外部备份值。
            if prev_policy.any_enabled() {
                let _ = state
                    .local_api
                    .apply_policy_for_app(
                        app.clone(),
                        state.db.clone(),
                        state.next_poll_at.clone(),
                        state.deepseek_semaphore.clone(),
                        state.agent_runtime.clone(),
                        prev_policy,
                    )
                    .await;
            }
            if let Some(shortcut) = prev_shortcut {
                let _ = state
                    .global_shortcut
                    .apply_config_arc(app.clone(), true, shortcut)
                    .await;
            }
        } else {
            // 页级替换已发生：严格 fail-closed，不重启控制面，并兜底确保 DB 中外部/内置控制面开关均已关闭。
            if let Err(reset_err) = crate::db::run_blocking(&state.db, |conn| {
                crate::db::settings::set_setting(
                    conn,
                    crate::db::settings::KEY_LOCAL_API_MODE,
                    crate::db::settings::DEFAULT_LOCAL_API_MODE,
                )?;
                crate::db::settings::set_setting(
                    conn,
                    crate::db::settings::KEY_AGENT_LOCAL_API_READ,
                    "false",
                )?;
                crate::db::settings::set_setting(
                    conn,
                    crate::db::settings::KEY_AGENT_LOCAL_API_WRITE,
                    "false",
                )?;
                crate::db::settings::set_setting(
                    conn,
                    crate::db::settings::KEY_AUTO_BACKUP_ENABLED,
                    "false",
                )?;
                crate::db::settings::set_setting(
                    conn,
                    crate::db::settings::KEY_AUTO_BACKUP_DIR,
                    "",
                )?;
                crate::db::settings::set_setting(
                    conn,
                    crate::db::settings::KEY_LAST_AUTO_BACKUP_AT,
                    "",
                )?;
                crate::db::settings::set_setting(
                    conn,
                    crate::db::settings::KEY_GLOBAL_SHORTCUT_ENABLED,
                    "false",
                )?;
                Ok(())
            })
            .await
            {
                log::warn!(
                    "backup import: fail-closed 重置本地控制面开关失败: {}",
                    reset_err
                );
            }
            backup_service::notify_auto_backup_wake();
        }
        return Err(e.to_ipc_string());
    }
    crate::tray::refresh_tray_menu_locale(&app);
    Ok(())
}
