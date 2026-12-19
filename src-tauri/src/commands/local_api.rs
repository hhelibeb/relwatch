use tauri_plugin_dialog::DialogExt;

use crate::local_api::cli_setup::{
    self, InstallCliResult, LocalApiCliInfo, WindowsPathResult,
};

async fn save_skill_dialog(app: &tauri::AppHandle) -> Option<tauri_plugin_dialog::FilePath> {
    let (tx, rx) = tokio::sync::oneshot::channel();
    app.dialog()
        .file()
        .add_filter("Markdown", &["md"])
        .set_file_name("SKILL.md")
        .save_file(move |path| {
            let _ = tx.send(path);
        });
    rx.await.unwrap_or(None)
}

#[tauri::command]
#[specta::specta]
pub async fn get_local_api_cli_info() -> Result<LocalApiCliInfo, String> {
    tauri::async_runtime::spawn_blocking(cli_setup::get_cli_info)
        .await
        .map_err(|e| format!("err.local_api_cli_install_failed|{e}"))
}

#[tauri::command]
#[specta::specta]
pub async fn install_local_api_cli() -> Result<InstallCliResult, String> {
    tauri::async_runtime::spawn_blocking(cli_setup::install_unix_cli)
        .await
        .map_err(|e| format!("err.local_api_cli_install_failed|{e}"))?
        .map_err(|e| e.to_ipc_string())
}

#[tauri::command]
#[specta::specta]
pub async fn set_local_api_cli_windows_path(enabled: bool) -> Result<WindowsPathResult, String> {
    tauri::async_runtime::spawn_blocking(move || cli_setup::set_windows_cli_in_user_path(enabled))
        .await
        .map_err(|e| format!("err.local_api_cli_path_update_failed|{e}"))?
        .map_err(|e| e.to_ipc_string())
}

#[tauri::command]
#[specta::specta]
pub async fn export_local_api_skill(app: tauri::AppHandle) -> Result<String, String> {
    let path = save_skill_dialog(&app)
        .await
        .ok_or_else(|| "err.local_api_skill_export_cancelled".to_string())?;
    let Some(target) = path.as_path().map(|p| p.to_path_buf()) else {
        return Err("err.local_api_skill_export_failed|path is not a filesystem path".to_string());
    };
    tauri::async_runtime::spawn_blocking(move || cli_setup::write_skill_markdown(&target))
        .await
        .map_err(|e| format!("err.local_api_skill_export_failed|{e}"))?
        .map_err(|e| e.to_ipc_string())
}
