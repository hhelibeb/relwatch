use std::collections::HashSet;
use std::sync::{Arc, Mutex};

use chrono::Utc;
use serde::{Deserialize, Serialize};
use specta::Type;
use tauri::Manager;
use tauri_specta::Event;

use crate::agent::{self, AgentDispatchCtx};
use crate::agent_gate::{AgentRuntimeTracker, ConcurrencyGate};
use crate::agent_rpc::RpcManager;
use crate::db;
use crate::db::agent::{self as db_agent, AgentEntityRef};
use crate::db::automation::{
    self as db_auto, AutomationRule, AutomationRuleInput, ClaimRunResult, NewAutomationRun,
    TRIGGER_RELEASE_DETECTED,
};
use crate::db::logs;
use crate::db::releases::ReleaseInfo;
use crate::error::{AppError, AppResult};
use crate::events::AutomationRunUpdated;
use crate::services::agent_service::{self, AgentJobInput};
use crate::types::{AppState, AutomationNotifyParams};

use super::event::{DetectedReleaseItem, DomainEvent};
use super::matcher::{
    build_session_title, evaluate_pre_claim_guards, matches_release_conditions,
    release_source_display_name,
};

#[derive(Clone)]
pub struct AutomationRuntimeCtx {
    pub db_pool: db::DbPool,
    pub agent_gate: Arc<ConcurrencyGate>,
    pub automation_gate: Arc<ConcurrencyGate>,
    pub agent_rpc: Arc<RpcManager>,
    pub agent_cancelled: Arc<Mutex<HashSet<i64>>>,
    pub agent_runtime: Arc<AgentRuntimeTracker>,
    pub app: Option<tauri::AppHandle>,
}

impl AutomationRuntimeCtx {
    pub fn from_app(app: &tauri::AppHandle) -> Self {
        let state = app.state::<AppState>();
        Self {
            db_pool: state.db.clone(),
            agent_gate: state.agent_gate.clone(),
            automation_gate: state.automation_gate.clone(),
            agent_rpc: state.agent_rpc.clone(),
            agent_cancelled: state.agent_cancelled.clone(),
            agent_runtime: state.agent_runtime.clone(),
            app: Some(app.clone()),
        }
    }

    fn dispatch_ctx(&self) -> AgentDispatchCtx {
        AgentDispatchCtx {
            db_pool: self.db_pool.clone(),
            gate: self.agent_gate.clone(),
            executor_override: None,
            app: self.app.clone(),
            rpc: self.agent_rpc.clone(),
            cancelled: self.agent_cancelled.clone(),
            runtime: self.agent_runtime.clone(),
        }
    }

    fn emit_updated(&self, payload: AutomationRunUpdated) {
        if let Some(app) = &self.app {
            let _ = payload.emit(app);
        }
    }

    fn emit_log_appended(&self) {
        if let Some(app) = &self.app {
            let _ = crate::events::LogAppended.emit(app);
        }
    }

    fn notify_finished(&self, params: AutomationNotifyParams) {
        if let Some(app) = &self.app {
            let app_clone = app.clone();
            let _ = app.run_on_main_thread(move || {
                crate::notify::send_automation_notification(
                    &app_clone,
                    params.session_key,
                    params.rule_name,
                    params.source_name,
                    params.release_title,
                    params.success,
                    params.error,
                );
            });
        }
    }
}

#[derive(Debug, Serialize, Deserialize, Clone, Type)]
pub struct AutomationPreviewItem {
    pub release_id: i64,
    pub source_id: i64,
    pub source_type: String,
    pub source_name: String,
    pub release_name: String,
    pub tag_name: String,
    pub published_at: String,
    pub ai_importance: Option<String>,
    pub matched: bool,
    pub would_skip_reason: Option<String>,
}

#[derive(Debug, Serialize, Deserialize, Clone, Type)]
pub struct AutomationPreviewResult {
    pub total_checked: i64,
    pub matched_count: i64,
    pub items: Vec<AutomationPreviewItem>,
}

#[derive(Debug, Serialize, Deserialize, Clone, Type)]
pub struct AutomationTestRunResult {
    pub automation_run_id: i64,
    pub agent_run_id: i64,
    pub session_key: String,
    pub session_title: String,
}

pub fn automation_gate_limit(agent_max_concurrency: i64) -> i64 {
    (agent_max_concurrency - 1).max(1)
}

fn build_automation_job_input(
    session_key: String,
    rule: &AutomationRule,
    release_id: i64,
) -> AgentJobInput {
    AgentJobInput {
        session_key,
        entities: vec![AgentEntityRef {
            kind: "release".to_string(),
            id: release_id,
        }],
        skill_path: rule.action_config.skill_path.clone(),
        instruction: rule.action_config.instruction.clone(),
        model: rule.action_config.model.clone(),
        files: None,
    }
}

fn new_automation_session_key() -> String {
    use rand::RngCore;
    let mut b = [0u8; 16];
    rand::rngs::OsRng.fill_bytes(&mut b);
    b[6] = (b[6] & 0x0f) | 0x40;
    b[8] = (b[8] & 0x3f) | 0x80;
    format!(
        "auto-{:02x}{:02x}{:02x}{:02x}-{:02x}{:02x}-{:02x}{:02x}-{:02x}{:02x}-{:02x}{:02x}{:02x}{:02x}{:02x}{:02x}",
        b[0], b[1], b[2], b[3], b[4], b[5], b[6], b[7], b[8], b[9], b[10], b[11], b[12], b[13], b[14], b[15]
    )
}

pub async fn handle_event(ctx: AutomationRuntimeCtx, event: DomainEvent) {
    match event {
        DomainEvent::ReleaseDetected {
            poll_kind,
            items,
            suppress_automation,
        } => {
            if items.is_empty() {
                return;
            }
            // 以 poll 发起时刻快照并随 DomainEvent 传播的 suppress_automation 为唯一判据，
            // 避免在异步事件到达时刻二次读取全局运行态导致双向 TOCTOU 误杀/漏判。
            handle_release_detected(ctx, poll_kind.as_str(), items, false, suppress_automation)
                .await;
        }
        DomainEvent::ReleaseAiAnalyzed {
            release_ids,
            suppress_automation,
        } => {
            if release_ids.is_empty() {
                return;
            }
            let items: Vec<DetectedReleaseItem> = release_ids
                .into_iter()
                .map(|release_id| DetectedReleaseItem {
                    release_id,
                    source_id: 0,
                    is_first_query: false,
                    is_latest_in_batch: true,
                })
                .collect();
            handle_release_detected(ctx, "ai_analyzed", items, true, suppress_automation).await;
        }
    }
}

async fn handle_release_detected(
    ctx: AutomationRuntimeCtx,
    trigger_source: &str,
    items: Vec<DetectedReleaseItem>,
    importance_rules_only: bool,
    recursion_blocked: bool,
) {
    let trigger_source_owned = trigger_source.to_string();
    let pool = ctx.db_pool.clone();

    struct ClaimedTask {
        automation_run_id: i64,
        rule: AutomationRule,
        release: ReleaseInfo,
        session_key: String,
        session_title: String,
    }

    let eval_result = db::run_blocking_mut(&pool, move |conn| {
        let settings = db_auto::load_automation_settings(conn)?;
        if !settings.enabled || settings.paused {
            return Ok((
                Vec::<ClaimedTask>::new(),
                Vec::<AutomationRunUpdated>::new(),
                false,
            ));
        }
        let agent_cfg = db_agent::load_agent_config(conn)?;
        if !agent_cfg.enabled {
            return Ok((Vec::new(), Vec::new(), false));
        }

        let mut rules = db_auto::list_enabled_rules_for_trigger(conn, TRIGGER_RELEASE_DETECTED)?;
        if importance_rules_only {
            rules.retain(|r| r.conditions.min_importance.is_some());
        }
        if rules.is_empty() {
            return Ok((Vec::new(), Vec::new(), false));
        }

        let now = Utc::now();
        let mut tasks = Vec::new();
        let mut updates = Vec::new();
        let mut logged = false;

        for item in &items {
            let rel = match db::releases::get_release(conn, item.release_id) {
                Ok(Some(r)) => r,
                Ok(None) => continue,
                Err(e) => {
                    log::error!(
                        "automation load release {} failed: {}",
                        item.release_id,
                        e
                    );
                    continue;
                }
            };
            let dedupe_key = format!("release:{}", rel.id);

            for rule in &rules {
                if !matches_release_conditions(&rule.conditions, &rel) {
                    continue;
                }

                // 后台摘要补全兜底对已触发条目直接静默跳过，避免产生多余 duplicate 记录。
                if importance_rules_only {
                    match db_auto::has_non_skipped_run(conn, rule.id, &dedupe_key) {
                        Ok(true) => continue,
                        Ok(false) => {}
                        Err(e) => {
                            log::error!(
                                "automation dedupe check failed (rule={}, release={}): {}",
                                rule.id,
                                rel.id,
                                e
                            );
                            continue;
                        }
                    }
                }

                if recursion_blocked {
                    match db_auto::record_skipped_run(
                        conn,
                        &NewAutomationRun {
                            rule_id: rule.id,
                            rule_name_snapshot: &rule.name,
                            event_type: TRIGGER_RELEASE_DETECTED,
                            trigger_source: &trigger_source_owned,
                            dedupe_key: &dedupe_key,
                            source_id: Some(rel.source_id),
                            release_id: Some(rel.id),
                            session_key: None,
                        },
                        "recursion_blocked",
                    ) {
                        Ok(skip_id) => updates.push(AutomationRunUpdated {
                            automation_run_id: skip_id,
                            rule_id: rule.id,
                            rule_name: rule.name.clone(),
                            status: "skipped".to_string(),
                            session_key: None,
                            session_title: None,
                            agent_run_id: None,
                        }),
                        Err(e) => log::error!(
                            "automation record_skipped_run failed (rule={}, release={}): {}",
                            rule.id,
                            rel.id,
                            e
                        ),
                    }
                    logs::write_log_key(
                        conn,
                        "WARN",
                        "automation.log_recursion_blocked",
                        &serde_json::json!({
                            "rule": rule.name,
                            "release": rel.release_name,
                            "source": trigger_source_owned,
                        })
                        .to_string(),
                    );
                    logged = true;
                    continue;
                }

                if let Some(reason) = evaluate_pre_claim_guards(
                    &rule.guards,
                    &rel,
                    item.is_first_query,
                    item.is_latest_in_batch,
                    now,
                ) {
                    match db_auto::record_skipped_run(
                        conn,
                        &NewAutomationRun {
                            rule_id: rule.id,
                            rule_name_snapshot: &rule.name,
                            event_type: TRIGGER_RELEASE_DETECTED,
                            trigger_source: &trigger_source_owned,
                            dedupe_key: &dedupe_key,
                            source_id: Some(rel.source_id),
                            release_id: Some(rel.id),
                            session_key: None,
                        },
                        reason,
                    ) {
                        Ok(skip_id) => updates.push(AutomationRunUpdated {
                            automation_run_id: skip_id,
                            rule_id: rule.id,
                            rule_name: rule.name.clone(),
                            status: "skipped".to_string(),
                            session_key: None,
                            session_title: None,
                            agent_run_id: None,
                        }),
                        Err(e) => log::error!(
                            "automation record_skipped_run failed (rule={}, release={}): {}",
                            rule.id,
                            rel.id,
                            e
                        ),
                    }
                    continue;
                }

                let session_key = new_automation_session_key();
                let session_title = build_session_title(&rule.name, &rel.release_name);
                let claim = match db_auto::try_claim_run(
                    conn,
                    &NewAutomationRun {
                        rule_id: rule.id,
                        rule_name_snapshot: &rule.name,
                        event_type: TRIGGER_RELEASE_DETECTED,
                        trigger_source: &trigger_source_owned,
                        dedupe_key: &dedupe_key,
                        source_id: Some(rel.source_id),
                        release_id: Some(rel.id),
                        session_key: Some(&session_key),
                    },
                    &rule.guards,
                    false,
                ) {
                    Ok(c) => c,
                    Err(e) => {
                        log::error!(
                            "automation try_claim_run failed (rule={}, release={}): {}",
                            rule.id,
                            rel.id,
                            e
                        );
                        continue;
                    }
                };

                match claim {
                    ClaimRunResult::Claimed(auto_run_id) => {
                        tasks.push(ClaimedTask {
                            automation_run_id: auto_run_id,
                            rule: rule.clone(),
                            release: rel.clone(),
                            session_key,
                            session_title,
                        });
                    }
                    ClaimRunResult::Skipped { run_id, .. } => {
                        updates.push(AutomationRunUpdated {
                            automation_run_id: run_id,
                            rule_id: rule.id,
                            rule_name: rule.name.clone(),
                            status: "skipped".to_string(),
                            session_key: None,
                            session_title: None,
                            agent_run_id: None,
                        });
                    }
                }
            }
        }
        Ok((tasks, updates, logged))
    })
    .await;

    let (tasks, updates, logged) = match eval_result {
        Ok(triple) => triple,
        Err(e) => {
            log::error!("automation evaluate failed: {}", e);
            return;
        }
    };

    if logged {
        ctx.emit_log_appended();
    }

    for upd in updates {
        ctx.emit_updated(upd);
    }

    for task in tasks {
        let task_ctx = ctx.clone();
        tauri::async_runtime::spawn(async move {
            execute_claimed_task(
                task_ctx,
                task.automation_run_id,
                task.rule,
                task.release,
                task.session_key,
                task.session_title,
                false,
            )
            .await;
        });
    }
}

async fn execute_claimed_task(
    ctx: AutomationRuntimeCtx,
    automation_run_id: i64,
    rule: AutomationRule,
    release: ReleaseInfo,
    session_key: String,
    session_title: String,
    is_test_run: bool,
) {
    let auto_gate = ctx.automation_gate.clone();
    let _auto_permit = match auto_gate.acquire().await {
        Ok(p) => p,
        Err(e) => {
            finalize_failed_before_dispatch(
                &ctx,
                automation_run_id,
                &rule,
                &release,
                &format!("err.agent.semaphore_closed|{}", e),
            )
            .await;
            return;
        }
    };
    let _auto_guard = ctx.agent_runtime.enter_automation_run();

    let job_input = build_automation_job_input(session_key.clone(), &rule, release.id);

    let agent_run_id = match agent_service::enqueue_automation_agent_job(
        &ctx.db_pool,
        &ctx.agent_rpc,
        job_input,
        rule.id,
        Some(session_title.clone()),
    )
    .await
    {
        Ok(id) => id,
        Err(e) => {
            finalize_failed_before_dispatch(
                &ctx,
                automation_run_id,
                &rule,
                &release,
                &e.to_ipc_string(),
            )
            .await;
            return;
        }
    };

    let _ = db::run_blocking(&ctx.db_pool, move |conn| {
        db_auto::attach_agent_run_id(conn, automation_run_id, agent_run_id)?;
        Ok(())
    })
    .await;

    ctx.emit_updated(AutomationRunUpdated {
        automation_run_id,
        rule_id: rule.id,
        rule_name: rule.name.clone(),
        status: "dispatched".to_string(),
        session_key: Some(session_key.clone()),
        session_title: Some(session_title.clone()),
        agent_run_id: Some(agent_run_id),
    });

    run_and_finalize_agent(
        ctx,
        automation_run_id,
        agent_run_id,
        rule,
        release,
        session_key,
        session_title,
        is_test_run,
    )
    .await;
}

#[allow(clippy::too_many_arguments)]
async fn run_and_finalize_agent(
    ctx: AutomationRuntimeCtx,
    automation_run_id: i64,
    agent_run_id: i64,
    rule: AutomationRule,
    release: ReleaseInfo,
    session_key: String,
    session_title: String,
    is_test_run: bool,
) {
    let dispatch_ctx = ctx.dispatch_ctx();
    agent::dispatch_run(&dispatch_ctx, agent_run_id).await;

    let final_state = db::run_blocking(&ctx.db_pool, move |conn| {
        let agent_run = db_agent::get_run(conn, agent_run_id)?;
        let (status, error) = match agent_run {
            Some(r) => (r.status, r.error),
            None => ("failed".to_string(), Some("err.agent.run_not_found".to_string())),
        };
        db_auto::finish_automation_run(conn, automation_run_id, &status, error.as_deref())?;
        Ok((status, error))
    })
    .await;

    let (status, error) = match final_state {
        Ok(v) => v,
        Err(e) => ("failed".to_string(), Some(e.to_ipc_string())),
    };

    let rule_name_for_log = rule.name.clone();
    let status_for_log = status.clone();
    let error_for_log = error.clone();
    let _ = db::run_blocking(&ctx.db_pool, move |conn| {
        let level = if status_for_log == "success" {
            "INFO"
        } else {
            "WARN"
        };
        let key = if status_for_log == "success" {
            "automation.log_run_success"
        } else {
            "automation.log_run_failed"
        };
        logs::write_log_key(
            conn,
            level,
            key,
            &serde_json::json!({
                "rule": rule_name_for_log,
                "status": status_for_log,
                "error": error_for_log.unwrap_or_default(),
            })
            .to_string(),
        );
        Ok(())
    })
    .await;

    ctx.emit_updated(AutomationRunUpdated {
        automation_run_id,
        rule_id: rule.id,
        rule_name: rule.name.clone(),
        status: status.clone(),
        session_key: Some(session_key.clone()),
        session_title: Some(session_title),
        agent_run_id: Some(agent_run_id),
    });
    ctx.emit_log_appended();

    if !is_test_run && rule.action_config.notify_on_finish {
        let is_success = status == "success";
        if !rule.action_config.notify_only_on_failure || !is_success {
            ctx.notify_finished(AutomationNotifyParams {
                session_key,
                rule_name: rule.name,
                source_name: release_source_display_name(&release),
                release_title: release.release_name,
                success: is_success,
                error,
            });
        }
    }
}

async fn finalize_failed_before_dispatch(
    ctx: &AutomationRuntimeCtx,
    automation_run_id: i64,
    rule: &AutomationRule,
    release: &ReleaseInfo,
    err_str: &str,
) {
    let err_owned = err_str.to_string();
    let rule_name = rule.name.clone();
    let _ = db::run_blocking(&ctx.db_pool, move |conn| {
        db_auto::finish_automation_run(conn, automation_run_id, "failed", Some(&err_owned))?;
        logs::write_log_key(
            conn,
            "WARN",
            "automation.log_run_failed",
            &serde_json::json!({
                "rule": rule_name,
                "status": "failed",
                "error": err_owned,
            })
            .to_string(),
        );
        Ok(())
    })
    .await;

    ctx.emit_updated(AutomationRunUpdated {
        automation_run_id,
        rule_id: rule.id,
        rule_name: rule.name.clone(),
        status: "failed".to_string(),
        session_key: None,
        session_title: None,
        agent_run_id: None,
    });
    ctx.emit_log_appended();

    if rule.action_config.notify_on_finish {
        ctx.notify_finished(AutomationNotifyParams {
            session_key: String::new(),
            rule_name: rule.name.clone(),
            source_name: release_source_display_name(release),
            release_title: release.release_name.clone(),
            success: false,
            error: Some(err_str.to_string()),
        });
    }
}

pub async fn preview_rule(
    pool: &db::DbPool,
    input: AutomationRuleInput,
    rule_id: Option<i64>,
) -> AppResult<AutomationPreviewResult> {
    let norm = db_auto::validate_and_normalize_rule_input(&input)?;
    db::run_blocking(pool, move |conn| {
        let recent = db::releases::list_recent_releases_for_preview(
            conn,
            &norm.conditions.source_ids,
            &norm.conditions.source_types,
            30,
        )?;
        let now = Utc::now();

        let mut items = Vec::with_capacity(recent.len());
        let mut matched_count = 0i64;

        for rel in &recent {
            let matched = matches_release_conditions(&norm.conditions, rel);
            let mut would_skip_reason = None;
            if matched {
                matched_count += 1;
                if let Some(reason) = evaluate_pre_claim_guards(&norm.guards, rel, false, true, now) {
                    would_skip_reason = Some(reason.to_string());
                } else if let Some(rid) = rule_id {
                    let dedupe_key = format!("release:{}", rel.id);
                    if db_auto::has_non_skipped_run(conn, rid, &dedupe_key)? {
                        would_skip_reason = Some("duplicate".to_string());
                    }
                }
            }

            items.push(AutomationPreviewItem {
                release_id: rel.id,
                source_id: rel.source_id,
                source_type: rel.source_type.clone(),
                source_name: release_source_display_name(rel),
                release_name: rel.release_name.clone(),
                tag_name: rel.tag_name.clone(),
                published_at: rel.published_at.clone(),
                ai_importance: rel.ai_importance.clone(),
                matched,
                would_skip_reason,
            });
        }

        Ok(AutomationPreviewResult {
            total_checked: recent.len() as i64,
            matched_count,
            items,
        })
    })
    .await
}

pub async fn test_run_rule(
    ctx: AutomationRuntimeCtx,
    rule_id: i64,
    release_id: i64,
) -> AppResult<AutomationTestRunResult> {
    let session_key = new_automation_session_key();
    let dedupe_key = format!("test:{}", session_key);

    let sk_for_db = session_key.clone();
    let dk_for_db = dedupe_key.clone();
    let (automation_run_id, rule, release, session_title) = db::run_blocking_mut(
        &ctx.db_pool,
        move |conn| {
            let agent_cfg = db_agent::load_agent_config(conn)?;
            if !agent_cfg.enabled {
                return Err(AppError::validation("err.agent.disabled"));
            }
            let rule = db_auto::get_rule(conn, rule_id)?
                .ok_or_else(|| AppError::validation("err.automation.rule_not_found"))?;
            let release = db::releases::get_release(conn, release_id)?
                .ok_or_else(|| AppError::validation("err.agent.entity_missing"))?;
            let session_title = build_session_title(&rule.name, &release.release_name);
            let claim = db_auto::try_claim_run(
                conn,
                &NewAutomationRun {
                    rule_id: rule.id,
                    rule_name_snapshot: &rule.name,
                    event_type: &rule.trigger_type,
                    trigger_source: "test_run",
                    dedupe_key: &dk_for_db,
                    source_id: Some(release.source_id),
                    release_id: Some(release.id),
                    session_key: Some(&sk_for_db),
                },
                &rule.guards,
                true,
            )?;
            let auto_run_id = match claim {
                ClaimRunResult::Claimed(id) => id,
                ClaimRunResult::Skipped { .. } => {
                    return Err(AppError::validation("err.automation.test_run_failed"));
                }
            };
            Ok((auto_run_id, rule, release, session_title))
        },
    )
    .await?;

    let job_input = build_automation_job_input(session_key.clone(), &rule, release.id);

    let agent_run_id = match agent_service::enqueue_automation_agent_job(
        &ctx.db_pool,
        &ctx.agent_rpc,
        job_input,
        rule.id,
        Some(session_title.clone()),
    )
    .await
    {
        Ok(id) => id,
        Err(e) => {
            let err_str = e.to_ipc_string();
            let _ = db::run_blocking(&ctx.db_pool, move |conn| {
                db_auto::finish_automation_run(conn, automation_run_id, "failed", Some(&err_str))?;
                Ok(())
            })
            .await;
            return Err(e);
        }
    };

    let _ = db::run_blocking(&ctx.db_pool, move |conn| {
        db_auto::attach_agent_run_id(conn, automation_run_id, agent_run_id)?;
        Ok(())
    })
    .await;

    ctx.emit_updated(AutomationRunUpdated {
        automation_run_id,
        rule_id: rule.id,
        rule_name: rule.name.clone(),
        status: "dispatched".to_string(),
        session_key: Some(session_key.clone()),
        session_title: Some(session_title.clone()),
        agent_run_id: Some(agent_run_id),
    });

    let bg_ctx = ctx.clone();
    let bg_sk = session_key.clone();
    let bg_title = session_title.clone();
    tauri::async_runtime::spawn(async move {
        let _auto_guard = bg_ctx.agent_runtime.enter_automation_run();
        run_and_finalize_agent(
            bg_ctx,
            automation_run_id,
            agent_run_id,
            rule,
            release,
            bg_sk,
            bg_title,
            true,
        )
        .await;
    });

    Ok(AutomationTestRunResult {
        automation_run_id,
        agent_run_id,
        session_key,
        session_title,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::automation::event::PollTriggerKind;
    use crate::db::agent::{save_agent_config, AgentConfig};
    use crate::db::automation::{
        create_rule, list_automation_runs, save_automation_settings, AutomationConditions,
        AutomationGuards, AutomationRuleInput, AutomationRunFilter, AutomationSettings,
        RunAgentActionConfig, ACTION_RUN_AGENT, SESSION_STRATEGY_PER_TRIGGER,
    };
    use crate::db::init::init_memory_pool;

    fn make_ctx(pool: db::DbPool) -> AutomationRuntimeCtx {
        AutomationRuntimeCtx {
            db_pool: pool.clone(),
            agent_gate: ConcurrencyGate::new(2),
            automation_gate: ConcurrencyGate::new(1),
            agent_rpc: Arc::new(RpcManager::new(pool)),
            agent_cancelled: Arc::new(Mutex::new(HashSet::new())),
            agent_runtime: Arc::new(AgentRuntimeTracker::new()),
            app: None,
        }
    }

    fn seed_youtube_release(pool: &db::DbPool) -> (i64, i64) {
        let mut conn = pool.get().unwrap();
        save_agent_config(
            &mut conn,
            &AgentConfig {
                enabled: true,
                ..Default::default()
            },
        )
        .unwrap();
        let src_id = db::sources::add_source(&conn, "youtube", "UCtest", "", "Tech Channel").unwrap();
        let rel_id = db::releases::insert_release(
            &conn,
            src_id,
            "vid123",
            "Rust Automation Video",
            "https://www.youtube.com/watch?v=vid123",
            &Utc::now().to_rfc3339(),
            false,
            Some("video body"),
        )
        .unwrap();
        (src_id, rel_id)
    }

    fn seed_rule(pool: &db::DbPool) -> AutomationRule {
        let conn = pool.get().unwrap();
        create_rule(
            &conn,
            &AutomationRuleInput {
                name: "YT Auto".to_string(),
                enabled: true,
                trigger_type: TRIGGER_RELEASE_DETECTED.to_string(),
                conditions: AutomationConditions {
                    source_types: vec!["youtube".to_string()],
                    ..Default::default()
                },
                action_type: ACTION_RUN_AGENT.to_string(),
                action_config: RunAgentActionConfig {
                    skill_path: None,
                    instruction: "Summarize this video".to_string(),
                    model: None,
                    session_strategy: SESSION_STRATEGY_PER_TRIGGER.to_string(),
                    notify_on_finish: false,
                    notify_only_on_failure: false,
                },
                guards: AutomationGuards::default(),
            },
        )
        .unwrap()
    }

    #[tokio::test]
    async fn handle_event_respects_global_enabled_and_initial_sync_guard() {
        let pool = init_memory_pool().unwrap();
        let (src_id, rel_id) = seed_youtube_release(&pool);
        let rule = seed_rule(&pool);
        let ctx = make_ctx(pool.clone());

        {
            let mut conn = pool.get().unwrap();
            save_automation_settings(
                &mut conn,
                &AutomationSettings {
                    enabled: false,
                    ..Default::default()
                },
            )
            .unwrap();
        }
        handle_event(
            ctx.clone(),
            DomainEvent::ReleaseDetected {
                poll_kind: PollTriggerKind::Scheduled,
                items: vec![DetectedReleaseItem {
                    release_id: rel_id,
                    source_id: src_id,
                    is_first_query: false,
                    is_latest_in_batch: true,
                }],
                suppress_automation: false,
            },
        )
        .await;
        {
            let conn = pool.get().unwrap();
            let page = list_automation_runs(&conn, &AutomationRunFilter::default()).unwrap();
            assert_eq!(page.total, 0);
        }

        {
            let mut conn = pool.get().unwrap();
            save_automation_settings(&mut conn, &AutomationSettings::default()).unwrap();
        }
        handle_event(
            ctx.clone(),
            DomainEvent::ReleaseDetected {
                poll_kind: PollTriggerKind::Scheduled,
                items: vec![DetectedReleaseItem {
                    release_id: rel_id,
                    source_id: src_id,
                    is_first_query: true,
                    is_latest_in_batch: true,
                }],
                suppress_automation: false,
            },
        )
        .await;
        {
            let conn = pool.get().unwrap();
            let page = list_automation_runs(&conn, &AutomationRunFilter::default()).unwrap();
            assert_eq!(page.total, 1);
            assert_eq!(page.items[0].rule_id, rule.id);
            assert_eq!(page.items[0].status, "skipped");
            assert_eq!(page.items[0].skip_reason.as_deref(), Some("initial_sync"));
        }
    }

    #[tokio::test]
    async fn handle_event_blocks_local_api_recursion_when_suppressed() {
        let pool = init_memory_pool().unwrap();
        let (src_id, rel_id) = seed_youtube_release(&pool);
        let rule = seed_rule(&pool);
        let ctx = make_ctx(pool.clone());

        handle_event(
            ctx.clone(),
            DomainEvent::ReleaseDetected {
                poll_kind: PollTriggerKind::LocalApiAll,
                items: vec![DetectedReleaseItem {
                    release_id: rel_id,
                    source_id: src_id,
                    is_first_query: false,
                    is_latest_in_batch: true,
                }],
                suppress_automation: true,
            },
        )
        .await;

        let conn = pool.get().unwrap();
        let page = list_automation_runs(&conn, &AutomationRunFilter::default()).unwrap();
        assert_eq!(page.total, 1);
        assert_eq!(page.items[0].rule_id, rule.id);
        assert_eq!(page.items[0].status, "skipped");
        assert_eq!(
            page.items[0].skip_reason.as_deref(),
            Some("recursion_blocked")
        );
        assert_eq!(page.items[0].trigger_source, "local_api_poll");
    }

    #[tokio::test]
    async fn handle_event_blocks_suppressed_ai_analyzed_event() {
        let pool = init_memory_pool().unwrap();
        let (_src_id, rel_id) = seed_youtube_release(&pool);
        {
            let conn = pool.get().unwrap();
            db::releases::set_ai_summary(&conn, rel_id, "summary", "大").unwrap();
        }
        let conn = pool.get().unwrap();
        let rule = create_rule(
            &conn,
            &AutomationRuleInput {
                name: "High Imp".to_string(),
                enabled: true,
                trigger_type: TRIGGER_RELEASE_DETECTED.to_string(),
                conditions: AutomationConditions {
                    min_importance: Some("大".to_string()),
                    ..Default::default()
                },
                action_type: ACTION_RUN_AGENT.to_string(),
                action_config: RunAgentActionConfig {
                    skill_path: None,
                    instruction: "Analyze".to_string(),
                    model: None,
                    session_strategy: SESSION_STRATEGY_PER_TRIGGER.to_string(),
                    notify_on_finish: false,
                    notify_only_on_failure: false,
                },
                guards: AutomationGuards::default(),
            },
        )
        .unwrap();
        drop(conn);

        let ctx = make_ctx(pool.clone());
        handle_event(
            ctx,
            DomainEvent::ReleaseAiAnalyzed {
                release_ids: vec![rel_id],
                suppress_automation: true,
            },
        )
        .await;

        let conn = pool.get().unwrap();
        let page = list_automation_runs(&conn, &AutomationRunFilter::default()).unwrap();
        assert_eq!(page.total, 1);
        assert_eq!(page.items[0].rule_id, rule.id);
        assert_eq!(page.items[0].status, "skipped");
        assert_eq!(
            page.items[0].skip_reason.as_deref(),
            Some("recursion_blocked")
        );
    }

    #[tokio::test]
    async fn preview_rule_reports_matches_and_guards() {
        let pool = init_memory_pool().unwrap();
        let (_src_id, rel_id) = seed_youtube_release(&pool);
        let res = preview_rule(
            &pool,
            AutomationRuleInput {
                name: "Preview".to_string(),
                enabled: true,
                trigger_type: TRIGGER_RELEASE_DETECTED.to_string(),
                conditions: AutomationConditions {
                    source_types: vec!["youtube".to_string()],
                    title_keywords: vec!["rust".to_string()],
                    ..Default::default()
                },
                action_type: ACTION_RUN_AGENT.to_string(),
                action_config: RunAgentActionConfig {
                    skill_path: None,
                    instruction: "Do something".to_string(),
                    model: None,
                    session_strategy: SESSION_STRATEGY_PER_TRIGGER.to_string(),
                    notify_on_finish: false,
                    notify_only_on_failure: false,
                },
                guards: AutomationGuards::default(),
            },
            None,
        )
        .await
        .unwrap();
        assert_eq!(res.total_checked, 1);
        assert_eq!(res.matched_count, 1);
        assert_eq!(res.items[0].release_id, rel_id);
        assert!(res.items[0].matched);
        assert!(res.items[0].would_skip_reason.is_none());
    }

    #[tokio::test]
    async fn preview_rule_scopes_sample_window_to_target_sources() {
        let pool = init_memory_pool().unwrap();
        let (yt_src_id, yt_rel_id) = seed_youtube_release(&pool);

        {
            let conn = pool.get().unwrap();
            let gh_src_id = db::sources::add_source(&conn, "github", "org", "busy-repo", "").unwrap();
            let base = Utc::now();
            for i in 1..=35 {
                let ts = (base + chrono::Duration::seconds(i)).to_rfc3339();
                db::releases::insert_release(
                    &conn,
                    gh_src_id,
                    &format!("v0.0.{i}"),
                    &format!("Busy Release {i}"),
                    &format!("https://github.com/org/busy-repo/releases/tag/v0.0.{i}"),
                    &ts,
                    false,
                    Some("notes"),
                )
                .unwrap();
            }
        }

        let res = preview_rule(
            &pool,
            AutomationRuleInput {
                name: "Scoped Preview".to_string(),
                enabled: true,
                trigger_type: TRIGGER_RELEASE_DETECTED.to_string(),
                conditions: AutomationConditions {
                    source_ids: vec![yt_src_id],
                    ..Default::default()
                },
                action_type: ACTION_RUN_AGENT.to_string(),
                action_config: RunAgentActionConfig {
                    skill_path: None,
                    instruction: "Summarize".to_string(),
                    model: None,
                    session_strategy: SESSION_STRATEGY_PER_TRIGGER.to_string(),
                    notify_on_finish: false,
                    notify_only_on_failure: false,
                },
                guards: AutomationGuards::default(),
            },
            None,
        )
        .await
        .unwrap();

        assert_eq!(res.total_checked, 1);
        assert_eq!(res.matched_count, 1);
        assert_eq!(res.items[0].release_id, yt_rel_id);
    }

    #[tokio::test]
    async fn enqueue_automation_job_resolves_inline_sources_and_multi_skills() {
        let pool = init_memory_pool().unwrap();
        let (yt_src_id, yt_rel_id) = seed_youtube_release(&pool);
        let gh_src_id = {
            let mut conn = pool.get().unwrap();
            save_agent_config(
                &mut conn,
                &AgentConfig {
                    enabled: true,
                    skills: vec![
                        "C:/skills/skill1/SKILL.md".to_string(),
                        "C:/skills/skill2/SKILL.md".to_string(),
                    ],
                    ..Default::default()
                },
            )
            .unwrap();
            db::sources::add_source(&conn, "github", "vuejs", "core", "").unwrap()
        };

        let rule = {
            let conn = pool.get().unwrap();
            create_rule(
                &conn,
                &AutomationRuleInput {
                    name: "Multi Skill Rule".to_string(),
                    enabled: true,
                    trigger_type: TRIGGER_RELEASE_DETECTED.to_string(),
                    conditions: AutomationConditions::default(),
                    action_type: ACTION_RUN_AGENT.to_string(),
                    action_config: RunAgentActionConfig {
                        skill_path: None,
                        instruction: format!(
                            "先执行@skill1，如果不成功，再尝试结合[[source:{}]]和[[source:999999]]使用@skill2",
                            gh_src_id
                        ),
                        model: None,
                        session_strategy: SESSION_STRATEGY_PER_TRIGGER.to_string(),
                        notify_on_finish: false,
                        notify_only_on_failure: false,
                    },
                    guards: AutomationGuards::default(),
                },
            )
            .unwrap()
        };

        let rpc = Arc::new(RpcManager::new(pool.clone()));
        let job_input = build_automation_job_input("auto-multi".to_string(), &rule, yt_rel_id);
        let run_id = agent_service::enqueue_automation_agent_job(
            &pool,
            &rpc,
            job_input,
            rule.id,
            Some("title".to_string()),
        )
        .await
        .unwrap();

        let conn = pool.get().unwrap();
        let run = db_agent::get_run(&conn, run_id).unwrap().unwrap();
        let entities: Vec<AgentEntityRef> = serde_json::from_str(&run.entities).unwrap();
        assert_eq!(entities.len(), 2);
        assert_eq!(entities[0].kind, "release");
        assert_eq!(entities[0].id, yt_rel_id);
        assert_eq!(entities[1].kind, "source");
        assert_eq!(entities[1].id, gh_src_id);
        // 多 Skill 不在 DB 只存单个 skill_path，交由 executor 按正文解析注入完整路径清单
        assert!(run.skill_path.is_none());
        assert_eq!(
            run.instruction,
            format!(
                "先执行@skill1，如果不成功，再尝试结合监控源 #{}和监控源 #999999使用@skill2",
                gh_src_id
            )
        );
        let _ = yt_src_id;
    }
}
