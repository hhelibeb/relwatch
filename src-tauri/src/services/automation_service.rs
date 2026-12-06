use crate::automation::{
    self, AutomationPreviewResult, AutomationRuntimeCtx, AutomationTestRunResult,
};
use crate::db;
use crate::db::agent as db_agent;
use crate::db::automation::{
    self as db_auto, AutomationRule, AutomationRuleInput, AutomationRunFilter, AutomationRunsPage,
    AutomationSettings,
};
use crate::db::logs;
use crate::error::{AppError, AppResult};

pub async fn get_automation_settings(pool: &db::DbPool) -> AppResult<AutomationSettings> {
    db::run_blocking(pool, |conn| Ok(db_auto::load_automation_settings(conn)?)).await
}

pub async fn save_automation_settings(
    pool: &db::DbPool,
    settings: AutomationSettings,
) -> AppResult<AutomationSettings> {
    db::run_blocking_mut(pool, move |conn| {
        db_auto::save_automation_settings(conn, &settings)?;
        let saved = db_auto::load_automation_settings(conn)?;
        logs::write_log_key(
            conn,
            "INFO",
            "automation.log_settings_saved",
            &serde_json::json!({
                "enabled": saved.enabled,
                "paused": saved.paused,
            })
            .to_string(),
        );
        Ok(saved)
    })
    .await
}

pub async fn set_automation_paused(pool: &db::DbPool, paused: bool) -> AppResult<()> {
    db::run_blocking(pool, move |conn| {
        db_auto::set_automation_paused(conn, paused)?;
        logs::write_log_key(
            conn,
            "INFO",
            if paused {
                "automation.log_paused"
            } else {
                "automation.log_resumed"
            },
            "{}",
        );
        Ok(())
    })
    .await
}

pub async fn list_rules(pool: &db::DbPool) -> AppResult<Vec<AutomationRule>> {
    db::run_blocking(pool, |conn| Ok(db_auto::list_rules(conn)?)).await
}

pub async fn create_rule(
    pool: &db::DbPool,
    input: AutomationRuleInput,
) -> AppResult<AutomationRule> {
    db::run_blocking(pool, move |conn| {
        validate_skill_in_whitelist(conn, input.action_config.skill_path.as_deref())?;
        let rule = db_auto::create_rule(conn, &input)?;
        logs::write_log_key(
            conn,
            "INFO",
            "automation.log_rule_created",
            &serde_json::json!({ "rule": &rule.name }).to_string(),
        );
        Ok(rule)
    })
    .await
}

pub async fn update_rule(
    pool: &db::DbPool,
    id: i64,
    input: AutomationRuleInput,
) -> AppResult<AutomationRule> {
    db::run_blocking(pool, move |conn| {
        validate_skill_in_whitelist(conn, input.action_config.skill_path.as_deref())?;
        let rule = db_auto::update_rule(conn, id, &input)?;
        logs::write_log_key(
            conn,
            "INFO",
            "automation.log_rule_updated",
            &serde_json::json!({ "rule": &rule.name }).to_string(),
        );
        Ok(rule)
    })
    .await
}

pub async fn set_rule_enabled(pool: &db::DbPool, id: i64, enabled: bool) -> AppResult<()> {
    db::run_blocking(pool, move |conn| {
        db_auto::set_rule_enabled(conn, id, enabled)?;
        Ok(())
    })
    .await
}

pub async fn delete_rule(pool: &db::DbPool, id: i64) -> AppResult<()> {
    db::run_blocking(pool, move |conn| {
        let name = db_auto::get_rule(conn, id)?.map(|r| r.name);
        db_auto::delete_rule(conn, id)?;
        if let Some(rule_name) = name {
            logs::write_log_key(
                conn,
                "INFO",
                "automation.log_rule_deleted",
                &serde_json::json!({ "rule": rule_name }).to_string(),
            );
        }
        Ok(())
    })
    .await
}

pub async fn list_runs(
    pool: &db::DbPool,
    filter: AutomationRunFilter,
) -> AppResult<AutomationRunsPage> {
    db::run_blocking(pool, move |conn| Ok(db_auto::list_automation_runs(conn, &filter)?)).await
}

pub async fn preview_rule(
    pool: &db::DbPool,
    input: AutomationRuleInput,
    rule_id: Option<i64>,
) -> AppResult<AutomationPreviewResult> {
    automation::preview_rule(pool, input, rule_id).await
}

pub async fn test_run_rule(
    ctx: AutomationRuntimeCtx,
    rule_id: i64,
    release_id: i64,
) -> AppResult<AutomationTestRunResult> {
    automation::test_run_rule(ctx, rule_id, release_id).await
}

fn validate_skill_in_whitelist(
    conn: &rusqlite::Connection,
    skill_path: Option<&str>,
) -> AppResult<()> {
    let Some(path) = skill_path.map(str::trim).filter(|s| !s.is_empty()) else {
        return Ok(());
    };
    let agent_cfg = db_agent::load_agent_config(conn)?;
    if !agent_cfg.skills.iter().any(|s| s == path) {
        return Err(AppError::validation("err.agent.skill_not_configured"));
    }
    Ok(())
}
