use crate::automation::{
    AutomationPreviewResult, AutomationRuntimeCtx, AutomationTestRunResult,
};
use crate::db::automation::{
    AutomationRule, AutomationRuleInput, AutomationRunFilter, AutomationRunsPage,
    AutomationSettings,
};
use crate::services::automation_service;
use crate::types::AppState;

#[tauri::command]
#[specta::specta]
pub async fn get_automation_settings(
    state: tauri::State<'_, AppState>,
) -> Result<AutomationSettings, String> {
    automation_service::get_automation_settings(&state.db)
        .await
        .map_err(|e| e.to_ipc_string())
}

#[tauri::command]
#[specta::specta]
pub async fn save_automation_settings(
    app: tauri::AppHandle,
    state: tauri::State<'_, AppState>,
    settings: AutomationSettings,
) -> Result<AutomationSettings, String> {
    automation_service::save_automation_settings(&state.db, settings, &app)
        .await
        .map_err(|e| e.to_ipc_string())
}

#[tauri::command]
#[specta::specta]
pub async fn set_automation_paused(
    app: tauri::AppHandle,
    state: tauri::State<'_, AppState>,
    paused: bool,
) -> Result<(), String> {
    automation_service::set_automation_paused(&state.db, paused, &app)
        .await
        .map_err(|e| e.to_ipc_string())
}

#[tauri::command]
#[specta::specta]
pub async fn list_automation_rules(
    state: tauri::State<'_, AppState>,
) -> Result<Vec<AutomationRule>, String> {
    automation_service::list_rules(&state.db)
        .await
        .map_err(|e| e.to_ipc_string())
}

#[tauri::command]
#[specta::specta]
pub async fn create_automation_rule(
    app: tauri::AppHandle,
    state: tauri::State<'_, AppState>,
    input: AutomationRuleInput,
) -> Result<AutomationRule, String> {
    automation_service::create_rule(&state.db, input, &app)
        .await
        .map_err(|e| e.to_ipc_string())
}

#[tauri::command]
#[specta::specta]
pub async fn update_automation_rule(
    app: tauri::AppHandle,
    state: tauri::State<'_, AppState>,
    id: i64,
    input: AutomationRuleInput,
) -> Result<AutomationRule, String> {
    automation_service::update_rule(&state.db, id, input, &app)
        .await
        .map_err(|e| e.to_ipc_string())
}

#[tauri::command]
#[specta::specta]
pub async fn set_automation_rule_enabled(
    app: tauri::AppHandle,
    state: tauri::State<'_, AppState>,
    id: i64,
    enabled: bool,
) -> Result<(), String> {
    automation_service::set_rule_enabled(&state.db, id, enabled, &app)
        .await
        .map_err(|e| e.to_ipc_string())
}

#[tauri::command]
#[specta::specta]
pub async fn delete_automation_rule(
    app: tauri::AppHandle,
    state: tauri::State<'_, AppState>,
    id: i64,
) -> Result<(), String> {
    automation_service::delete_rule(&state.db, id, &app)
        .await
        .map_err(|e| e.to_ipc_string())
}

#[tauri::command]
#[specta::specta]
pub async fn list_automation_runs(
    state: tauri::State<'_, AppState>,
    filter: AutomationRunFilter,
) -> Result<AutomationRunsPage, String> {
    automation_service::list_runs(&state.db, filter)
        .await
        .map_err(|e| e.to_ipc_string())
}

#[tauri::command]
#[specta::specta]
pub async fn preview_automation_rule(
    state: tauri::State<'_, AppState>,
    input: AutomationRuleInput,
    rule_id: Option<i64>,
) -> Result<AutomationPreviewResult, String> {
    automation_service::preview_rule(&state.db, input, rule_id)
        .await
        .map_err(|e| e.to_ipc_string())
}

#[tauri::command]
#[specta::specta]
pub async fn test_run_automation_rule(
    app: tauri::AppHandle,
    rule_id: i64,
    release_id: i64,
) -> Result<AutomationTestRunResult, String> {
    let ctx = AutomationRuntimeCtx::from_app(&app);
    automation_service::test_run_rule(ctx, rule_id, release_id)
        .await
        .map_err(|e| e.to_ipc_string())
}
