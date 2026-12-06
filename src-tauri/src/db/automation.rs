use std::collections::HashMap;

use chrono::{Local, TimeZone, Utc};
use rusqlite::{params, Connection};
use serde::{Deserialize, Serialize};
use specta::Type;

use super::agent::AgentModelRef;
use super::settings::{
    get_setting_bool, get_setting_i64, set_setting, KEY_AUTOMATION_DEFAULT_COOLDOWN_MINUTES,
    KEY_AUTOMATION_DEFAULT_MAX_AGE_HOURS, KEY_AUTOMATION_DEFAULT_MAX_RUNS_PER_DAY,
    KEY_AUTOMATION_DEFAULT_ONLY_LATEST, KEY_AUTOMATION_DEFAULT_SKIP_INITIAL,
    KEY_AUTOMATION_ENABLED, KEY_AUTOMATION_PAUSED,
};
use crate::error::{DbError, DbResult};

pub const TRIGGER_RELEASE_DETECTED: &str = "release.detected";
pub const ACTION_RUN_AGENT: &str = "run_agent";
pub const SESSION_STRATEGY_PER_TRIGGER: &str = "per_trigger";

pub const MAX_AGE_HOURS_LIMIT: i64 = 8760;
pub const MAX_COOLDOWN_MINUTES_LIMIT: i64 = 10080;
pub const MAX_RUNS_PER_DAY_LIMIT: i64 = 1000;

#[derive(Debug, Serialize, Deserialize, Clone, Type, PartialEq)]
pub struct AutomationSettings {
    pub enabled: bool,
    pub paused: bool,
    pub default_skip_initial_sync: bool,
    pub default_only_latest_per_poll: bool,
    pub default_max_age_hours: i64,
    pub default_cooldown_minutes: i64,
    pub default_max_runs_per_day: i64,
}

impl Default for AutomationSettings {
    fn default() -> Self {
        Self {
            enabled: true,
            paused: false,
            default_skip_initial_sync: true,
            default_only_latest_per_poll: true,
            default_max_age_hours: 72,
            default_cooldown_minutes: 0,
            default_max_runs_per_day: 10,
        }
    }
}

impl AutomationSettings {
    pub fn default_guards(&self) -> AutomationGuards {
        AutomationGuards {
            skip_initial_sync: self.default_skip_initial_sync,
            only_latest_per_poll: self.default_only_latest_per_poll,
            max_age_hours: self.default_max_age_hours,
            cooldown_minutes: self.default_cooldown_minutes,
            max_runs_per_day: self.default_max_runs_per_day,
        }
    }
}

#[derive(Debug, Serialize, Deserialize, Clone, Type, PartialEq, Default)]
pub struct AutomationConditions {
    #[serde(default)]
    pub source_types: Vec<String>,
    #[serde(default)]
    pub source_ids: Vec<i64>,
    #[serde(default)]
    pub title_keywords: Vec<String>,
    #[serde(default)]
    pub exclude_keywords: Vec<String>,
    #[serde(default)]
    pub exclude_prerelease: bool,
    #[serde(default)]
    pub version_bumps: Vec<String>,
    #[serde(default)]
    pub video_kinds: Vec<String>,
    #[serde(default)]
    pub min_importance: Option<String>,
    #[serde(default)]
    pub hf_pipeline_tags: Vec<String>,
}

#[derive(Debug, Serialize, Deserialize, Clone, Type, PartialEq)]
pub struct RunAgentActionConfig {
    pub skill_path: Option<String>,
    pub instruction: String,
    pub model: Option<AgentModelRef>,
    #[serde(default = "default_session_strategy")]
    pub session_strategy: String,
    #[serde(default = "default_true")]
    pub notify_on_finish: bool,
    #[serde(default)]
    pub notify_only_on_failure: bool,
}

fn default_session_strategy() -> String {
    SESSION_STRATEGY_PER_TRIGGER.to_string()
}

fn default_true() -> bool {
    true
}

#[derive(Debug, Serialize, Deserialize, Clone, Type, PartialEq)]
pub struct AutomationGuards {
    #[serde(default = "default_true")]
    pub skip_initial_sync: bool,
    #[serde(default = "default_true")]
    pub only_latest_per_poll: bool,
    #[serde(default = "default_max_age_hours")]
    pub max_age_hours: i64,
    #[serde(default)]
    pub cooldown_minutes: i64,
    #[serde(default = "default_max_runs_per_day")]
    pub max_runs_per_day: i64,
}

fn default_max_age_hours() -> i64 {
    72
}

fn default_max_runs_per_day() -> i64 {
    10
}

impl Default for AutomationGuards {
    fn default() -> Self {
        Self {
            skip_initial_sync: true,
            only_latest_per_poll: true,
            max_age_hours: 72,
            cooldown_minutes: 0,
            max_runs_per_day: 10,
        }
    }
}

#[derive(Debug, Serialize, Deserialize, Clone, Type, PartialEq)]
pub struct AutomationRunSummary {
    pub id: i64,
    pub status: String,
    pub skip_reason: Option<String>,
    pub session_key: Option<String>,
    pub agent_run_id: Option<i64>,
    pub created_at: String,
    pub finished_at: Option<String>,
}

#[derive(Debug, Serialize, Deserialize, Clone, Type, PartialEq)]
pub struct AutomationRule {
    pub id: i64,
    pub name: String,
    pub enabled: bool,
    pub trigger_type: String,
    pub conditions: AutomationConditions,
    pub action_type: String,
    pub action_config: RunAgentActionConfig,
    pub guards: AutomationGuards,
    pub last_triggered_at: Option<String>,
    pub created_at: String,
    pub updated_at: String,
    pub today_run_count: i64,
    pub last_run: Option<AutomationRunSummary>,
}

#[derive(Debug, Serialize, Deserialize, Clone, Type, PartialEq)]
pub struct AutomationRuleInput {
    pub name: String,
    pub enabled: bool,
    pub trigger_type: String,
    pub conditions: AutomationConditions,
    pub action_type: String,
    pub action_config: RunAgentActionConfig,
    pub guards: AutomationGuards,
}

#[derive(Debug, Serialize, Deserialize, Clone, Type, PartialEq)]
pub struct AutomationRun {
    pub id: i64,
    pub rule_id: i64,
    pub rule_name_snapshot: String,
    pub event_type: String,
    pub trigger_source: String,
    pub dedupe_key: String,
    pub source_id: Option<i64>,
    pub release_id: Option<i64>,
    pub release_title: Option<String>,
    pub source_name: Option<String>,
    pub status: String,
    pub skip_reason: Option<String>,
    pub agent_run_id: Option<i64>,
    pub session_key: Option<String>,
    pub error: Option<String>,
    pub created_at: String,
    pub finished_at: Option<String>,
}

#[derive(Debug, Serialize, Deserialize, Clone, Type, Default)]
pub struct AutomationRunFilter {
    pub rule_id: Option<i64>,
    pub status: Option<String>,
    pub limit: Option<i64>,
    pub offset: Option<i64>,
}

#[derive(Debug, Serialize, Deserialize, Clone, Type)]
pub struct AutomationRunsPage {
    pub items: Vec<AutomationRun>,
    pub total: i64,
}

pub struct NewAutomationRun<'a> {
    pub rule_id: i64,
    pub rule_name_snapshot: &'a str,
    pub event_type: &'a str,
    pub trigger_source: &'a str,
    pub dedupe_key: &'a str,
    pub source_id: Option<i64>,
    pub release_id: Option<i64>,
    pub session_key: Option<&'a str>,
}

pub enum ClaimRunResult {
    Claimed(i64),
    Skipped { run_id: i64, reason: String },
}

pub fn load_automation_settings(conn: &Connection) -> DbResult<AutomationSettings> {
    Ok(AutomationSettings {
        enabled: get_setting_bool(conn, KEY_AUTOMATION_ENABLED, true)?,
        paused: get_setting_bool(conn, KEY_AUTOMATION_PAUSED, false)?,
        default_skip_initial_sync: get_setting_bool(conn, KEY_AUTOMATION_DEFAULT_SKIP_INITIAL, true)?,
        default_only_latest_per_poll: get_setting_bool(conn, KEY_AUTOMATION_DEFAULT_ONLY_LATEST, true)?,
        default_max_age_hours: get_setting_i64(conn, KEY_AUTOMATION_DEFAULT_MAX_AGE_HOURS, 72)?
            .clamp(0, MAX_AGE_HOURS_LIMIT),
        default_cooldown_minutes: get_setting_i64(conn, KEY_AUTOMATION_DEFAULT_COOLDOWN_MINUTES, 0)?
            .clamp(0, MAX_COOLDOWN_MINUTES_LIMIT),
        default_max_runs_per_day: get_setting_i64(conn, KEY_AUTOMATION_DEFAULT_MAX_RUNS_PER_DAY, 10)?
            .clamp(0, MAX_RUNS_PER_DAY_LIMIT),
    })
}

pub fn save_automation_settings(conn: &mut Connection, cfg: &AutomationSettings) -> DbResult<()> {
    let max_age = cfg.default_max_age_hours.clamp(0, MAX_AGE_HOURS_LIMIT);
    let cooldown = cfg.default_cooldown_minutes.clamp(0, MAX_COOLDOWN_MINUTES_LIMIT);
    let max_per_day = cfg.default_max_runs_per_day.clamp(0, MAX_RUNS_PER_DAY_LIMIT);

    let tx = conn.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
    set_setting(&tx, KEY_AUTOMATION_ENABLED, &cfg.enabled.to_string())?;
    set_setting(&tx, KEY_AUTOMATION_PAUSED, &cfg.paused.to_string())?;
    set_setting(
        &tx,
        KEY_AUTOMATION_DEFAULT_SKIP_INITIAL,
        &cfg.default_skip_initial_sync.to_string(),
    )?;
    set_setting(
        &tx,
        KEY_AUTOMATION_DEFAULT_ONLY_LATEST,
        &cfg.default_only_latest_per_poll.to_string(),
    )?;
    set_setting(&tx, KEY_AUTOMATION_DEFAULT_MAX_AGE_HOURS, &max_age.to_string())?;
    set_setting(
        &tx,
        KEY_AUTOMATION_DEFAULT_COOLDOWN_MINUTES,
        &cooldown.to_string(),
    )?;
    set_setting(
        &tx,
        KEY_AUTOMATION_DEFAULT_MAX_RUNS_PER_DAY,
        &max_per_day.to_string(),
    )?;
    tx.commit()?;
    Ok(())
}

pub fn set_automation_paused(conn: &Connection, paused: bool) -> DbResult<()> {
    set_setting(conn, KEY_AUTOMATION_PAUSED, &paused.to_string())
}

fn validation(key: &'static str) -> DbError {
    DbError::Validation {
        key,
        args: Vec::new(),
    }
}

pub fn validate_and_normalize_rule_input(input: &AutomationRuleInput) -> DbResult<AutomationRuleInput> {
    let name = input.name.trim().to_string();
    if name.is_empty() {
        return Err(validation("err.automation.empty_name"));
    }
    if input.trigger_type != TRIGGER_RELEASE_DETECTED {
        return Err(DbError::validation_args(
            "err.automation.unsupported_trigger",
            [input.trigger_type.as_str()],
        ));
    }
    if input.action_type != ACTION_RUN_AGENT {
        return Err(DbError::validation_args(
            "err.automation.unsupported_action",
            [input.action_type.as_str()],
        ));
    }
    let instruction = input.action_config.instruction.trim().to_string();
    if instruction.is_empty() {
        return Err(validation("err.automation.empty_instruction"));
    }
    let trimmed_strategy = input.action_config.session_strategy.trim();
    let session_strategy = if trimmed_strategy.is_empty()
        || trimmed_strategy == SESSION_STRATEGY_PER_TRIGGER
    {
        SESSION_STRATEGY_PER_TRIGGER.to_string()
    } else {
        return Err(DbError::validation_args(
            "err.automation.unsupported_session_strategy",
            [input.action_config.session_strategy.as_str()],
        ));
    };

    let clean_vec = |items: &[String]| -> Vec<String> {
        let mut out = Vec::new();
        for s in items {
            let trimmed = s.trim();
            if !trimmed.is_empty() && !out.iter().any(|x: &String| x == trimmed) {
                out.push(trimmed.to_string());
            }
        }
        out
    };

    let mut source_ids = input.conditions.source_ids.clone();
    source_ids.sort_unstable();
    source_ids.dedup();

    let min_importance = input
        .conditions
        .min_importance
        .as_deref()
        .map(str::trim)
        .filter(|s| matches!(*s, "大" | "中" | "小"))
        .map(ToOwned::to_owned);

    let skill_path = input
        .action_config
        .skill_path
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToOwned::to_owned);

    Ok(AutomationRuleInput {
        name,
        enabled: input.enabled,
        trigger_type: input.trigger_type.clone(),
        conditions: AutomationConditions {
            source_types: clean_vec(&input.conditions.source_types),
            source_ids,
            title_keywords: clean_vec(&input.conditions.title_keywords),
            exclude_keywords: clean_vec(&input.conditions.exclude_keywords),
            exclude_prerelease: input.conditions.exclude_prerelease,
            version_bumps: clean_vec(&input.conditions.version_bumps),
            video_kinds: clean_vec(&input.conditions.video_kinds),
            min_importance,
            hf_pipeline_tags: clean_vec(&input.conditions.hf_pipeline_tags),
        },
        action_type: input.action_type.clone(),
        action_config: RunAgentActionConfig {
            skill_path,
            instruction,
            model: input.action_config.model.clone(),
            session_strategy,
            notify_on_finish: input.action_config.notify_on_finish,
            notify_only_on_failure: input.action_config.notify_only_on_failure,
        },
        guards: AutomationGuards {
            skip_initial_sync: input.guards.skip_initial_sync,
            only_latest_per_poll: input.guards.only_latest_per_poll,
            max_age_hours: input.guards.max_age_hours.clamp(0, MAX_AGE_HOURS_LIMIT),
            cooldown_minutes: input
                .guards
                .cooldown_minutes
                .clamp(0, MAX_COOLDOWN_MINUTES_LIMIT),
            max_runs_per_day: input
                .guards
                .max_runs_per_day
                .clamp(0, MAX_RUNS_PER_DAY_LIMIT),
        },
    })
}

pub fn create_rule(conn: &Connection, input: &AutomationRuleInput) -> DbResult<AutomationRule> {
    let norm = validate_and_normalize_rule_input(input)?;
    let now = Utc::now().to_rfc3339();
    let cond_json = serde_json::to_string(&norm.conditions)?;
    let action_json = serde_json::to_string(&norm.action_config)?;
    let guard_json = serde_json::to_string(&norm.guards)?;

    conn.execute(
        "INSERT INTO automation_rules
         (name, enabled, trigger_type, conditions_json, action_type, action_config_json, guard_config_json, created_at, updated_at)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?8)",
        params![
            norm.name,
            norm.enabled as i64,
            norm.trigger_type,
            cond_json,
            norm.action_type,
            action_json,
            guard_json,
            now,
        ],
    )?;
    let id = conn.last_insert_rowid();
    get_rule(conn, id)?.ok_or_else(|| validation("err.automation.rule_not_found"))
}

pub fn update_rule(
    conn: &Connection,
    id: i64,
    input: &AutomationRuleInput,
) -> DbResult<AutomationRule> {
    let norm = validate_and_normalize_rule_input(input)?;
    let now = Utc::now().to_rfc3339();
    let cond_json = serde_json::to_string(&norm.conditions)?;
    let action_json = serde_json::to_string(&norm.action_config)?;
    let guard_json = serde_json::to_string(&norm.guards)?;

    let changed = conn.execute(
        "UPDATE automation_rules
         SET name = ?2, enabled = ?3, trigger_type = ?4, conditions_json = ?5,
             action_type = ?6, action_config_json = ?7, guard_config_json = ?8, updated_at = ?9
         WHERE id = ?1",
        params![
            id,
            norm.name,
            norm.enabled as i64,
            norm.trigger_type,
            cond_json,
            norm.action_type,
            action_json,
            guard_json,
            now,
        ],
    )?;
    if changed == 0 {
        return Err(validation("err.automation.rule_not_found"));
    }
    get_rule(conn, id)?.ok_or_else(|| validation("err.automation.rule_not_found"))
}

pub fn set_rule_enabled(conn: &Connection, id: i64, enabled: bool) -> DbResult<()> {
    let now = Utc::now().to_rfc3339();
    let changed = conn.execute(
        "UPDATE automation_rules SET enabled = ?2, updated_at = ?3 WHERE id = ?1",
        params![id, enabled as i64, now],
    )?;
    if changed == 0 {
        return Err(validation("err.automation.rule_not_found"));
    }
    Ok(())
}

pub fn delete_rule(conn: &Connection, id: i64) -> DbResult<()> {
    let changed = conn.execute("DELETE FROM automation_rules WHERE id = ?1", params![id])?;
    if changed == 0 {
        return Err(validation("err.automation.rule_not_found"));
    }
    Ok(())
}

pub fn get_rule(conn: &Connection, id: i64) -> DbResult<Option<AutomationRule>> {
    let mut stmt = conn.prepare(
        "SELECT id, name, enabled, trigger_type, conditions_json, action_type,
                action_config_json, guard_config_json, last_triggered_at, created_at, updated_at
         FROM automation_rules WHERE id = ?1",
    )?;
    let mut rows = stmt.query_map(params![id], rule_from_row)?;
    match rows.next() {
        Some(Ok(mut rule)) => {
            let counts = count_today_runs_by_rule(conn)?;
            let latest = latest_runs_by_rule(conn)?;
            rule.today_run_count = *counts.get(&rule.id).unwrap_or(&0);
            rule.last_run = latest.get(&rule.id).cloned();
            Ok(Some(rule))
        }
        Some(Err(e)) => Err(e.into()),
        None => Ok(None),
    }
}

pub fn list_rules(conn: &Connection) -> DbResult<Vec<AutomationRule>> {
    let mut stmt = conn.prepare(
        "SELECT id, name, enabled, trigger_type, conditions_json, action_type,
                action_config_json, guard_config_json, last_triggered_at, created_at, updated_at
         FROM automation_rules ORDER BY id DESC",
    )?;
    let mut rules: Vec<AutomationRule> = stmt
        .query_map([], rule_from_row)?
        .collect::<Result<Vec<_>, _>>()?;
    let counts = count_today_runs_by_rule(conn)?;
    let latest = latest_runs_by_rule(conn)?;
    for rule in &mut rules {
        rule.today_run_count = *counts.get(&rule.id).unwrap_or(&0);
        rule.last_run = latest.get(&rule.id).cloned();
    }
    Ok(rules)
}

pub fn list_enabled_rules_for_trigger(
    conn: &Connection,
    trigger_type: &str,
) -> DbResult<Vec<AutomationRule>> {
    let mut stmt = conn.prepare(
        "SELECT id, name, enabled, trigger_type, conditions_json, action_type,
                action_config_json, guard_config_json, last_triggered_at, created_at, updated_at
         FROM automation_rules
         WHERE enabled = 1 AND trigger_type = ?1
         ORDER BY id ASC",
    )?;
    let rules = stmt
        .query_map(params![trigger_type], rule_from_row)?
        .collect::<Result<Vec<_>, _>>()?;
    Ok(rules)
}

fn rule_from_row(row: &rusqlite::Row) -> rusqlite::Result<AutomationRule> {
    let cond_raw: String = row.get(4)?;
    let action_raw: String = row.get(6)?;
    let guard_raw: String = row.get(7)?;
    let conditions = serde_json::from_str(&cond_raw).unwrap_or_default();
    let action_config = serde_json::from_str(&action_raw).unwrap_or(RunAgentActionConfig {
        skill_path: None,
        instruction: String::new(),
        model: None,
        session_strategy: SESSION_STRATEGY_PER_TRIGGER.to_string(),
        notify_on_finish: true,
        notify_only_on_failure: false,
    });
    let guards = serde_json::from_str(&guard_raw).unwrap_or_default();
    Ok(AutomationRule {
        id: row.get(0)?,
        name: row.get(1)?,
        enabled: row.get::<_, i64>(2)? != 0,
        trigger_type: row.get(3)?,
        conditions,
        action_type: row.get(5)?,
        action_config,
        guards,
        last_triggered_at: row.get(8)?,
        created_at: row.get(9)?,
        updated_at: row.get(10)?,
        today_run_count: 0,
        last_run: None,
    })
}

pub fn local_today_start_utc_rfc3339() -> String {
    let today = Local::now().date_naive();
    let naive_midnight = today.and_hms_opt(0, 0, 0).expect("valid midnight");
    let local_dt = Local
        .from_local_datetime(&naive_midnight)
        .earliest()
        .unwrap_or_else(Local::now);
    local_dt.with_timezone(&Utc).to_rfc3339()
}

pub fn count_today_runs_by_rule(conn: &Connection) -> DbResult<HashMap<i64, i64>> {
    let since = local_today_start_utc_rfc3339();
    let mut stmt = conn.prepare(
        "SELECT rule_id, COUNT(*)
         FROM automation_runs
         WHERE status != 'skipped' AND trigger_source != 'test_run' AND created_at >= ?1
         GROUP BY rule_id",
    )?;
    let rows = stmt.query_map(params![since], |row| {
        Ok((row.get::<_, i64>(0)?, row.get::<_, i64>(1)?))
    })?;
    let mut out = HashMap::new();
    for row in rows {
        let (rid, cnt) = row?;
        out.insert(rid, cnt);
    }
    Ok(out)
}

pub fn latest_runs_by_rule(conn: &Connection) -> DbResult<HashMap<i64, AutomationRunSummary>> {
    let mut stmt = conn.prepare(
        "SELECT r.rule_id, r.id, r.status, r.skip_reason, r.session_key, r.agent_run_id, r.created_at, r.finished_at
         FROM automation_runs r
         JOIN (
             SELECT rule_id, MAX(id) AS mid
             FROM automation_runs
             GROUP BY rule_id
         ) latest ON r.id = latest.mid",
    )?;
    let rows = stmt.query_map([], |row| {
        Ok((
            row.get::<_, i64>(0)?,
            AutomationRunSummary {
                id: row.get(1)?,
                status: row.get(2)?,
                skip_reason: row.get(3)?,
                session_key: row.get(4)?,
                agent_run_id: row.get(5)?,
                created_at: row.get(6)?,
                finished_at: row.get(7)?,
            },
        ))
    })?;
    let mut out = HashMap::new();
    for row in rows {
        let (rid, summary) = row?;
        out.insert(rid, summary);
    }
    Ok(out)
}

pub fn has_non_skipped_run(conn: &Connection, rule_id: i64, dedupe_key: &str) -> DbResult<bool> {
    let exists: bool = conn.query_row(
        "SELECT EXISTS(
            SELECT 1 FROM automation_runs
            WHERE rule_id = ?1 AND dedupe_key = ?2
              AND status != 'skipped' AND trigger_source != 'test_run'
        )",
        params![rule_id, dedupe_key],
        |row| row.get::<_, i64>(0).map(|v| v != 0),
    )?;
    Ok(exists)
}

pub fn record_skipped_run(
    conn: &Connection,
    run: &NewAutomationRun<'_>,
    skip_reason: &str,
) -> DbResult<i64> {
    let now = Utc::now().to_rfc3339();
    conn.execute(
        "INSERT INTO automation_runs
         (rule_id, rule_name_snapshot, event_type, trigger_source, dedupe_key, source_id, release_id,
          status, skip_reason, session_key, created_at, finished_at)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, 'skipped', ?8, NULL, ?9, ?9)",
        params![
            run.rule_id,
            run.rule_name_snapshot,
            run.event_type,
            run.trigger_source,
            run.dedupe_key,
            run.source_id,
            run.release_id,
            skip_reason,
            now,
        ],
    )?;
    Ok(conn.last_insert_rowid())
}

pub fn try_claim_run(
    conn: &mut Connection,
    run: &NewAutomationRun<'_>,
    guards: &AutomationGuards,
    is_test_run: bool,
) -> DbResult<ClaimRunResult> {
    let tx = conn.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
    let now = Utc::now();
    let now_str = now.to_rfc3339();

    if !is_test_run {
        if has_non_skipped_run(&tx, run.rule_id, run.dedupe_key)? {
            let skip_id = record_skipped_run(&tx, run, "duplicate")?;
            tx.commit()?;
            return Ok(ClaimRunResult::Skipped {
                run_id: skip_id,
                reason: "duplicate".to_string(),
            });
        }

        if guards.cooldown_minutes > 0 {
            let last_ts: Option<String> = tx
                .query_row(
                    "SELECT created_at FROM automation_runs
                     WHERE rule_id = ?1 AND status != 'skipped' AND trigger_source != 'test_run'
                     ORDER BY id DESC LIMIT 1",
                    params![run.rule_id],
                    |row| row.get(0),
                )
                .ok();
            if let Some(ts) = last_ts {
                if let Ok(dt) = chrono::DateTime::parse_from_rfc3339(&ts) {
                    let elapsed = now.signed_duration_since(dt.with_timezone(&Utc));
                    if elapsed < chrono::Duration::minutes(guards.cooldown_minutes) {
                        let skip_id = record_skipped_run(&tx, run, "cooldown")?;
                        tx.commit()?;
                        return Ok(ClaimRunResult::Skipped {
                            run_id: skip_id,
                            reason: "cooldown".to_string(),
                        });
                    }
                }
            }
        }

        if guards.max_runs_per_day > 0 {
            let since = local_today_start_utc_rfc3339();
            let count: i64 = tx.query_row(
                "SELECT COUNT(*) FROM automation_runs
                 WHERE rule_id = ?1 AND status != 'skipped' AND trigger_source != 'test_run'
                   AND created_at >= ?2",
                params![run.rule_id, since],
                |row| row.get(0),
            )?;
            if count >= guards.max_runs_per_day {
                let skip_id = record_skipped_run(&tx, run, "daily_limit")?;
                tx.commit()?;
                return Ok(ClaimRunResult::Skipped {
                    run_id: skip_id,
                    reason: "daily_limit".to_string(),
                });
            }
        }
    }

    tx.execute(
        "INSERT INTO automation_runs
         (rule_id, rule_name_snapshot, event_type, trigger_source, dedupe_key, source_id, release_id,
          status, session_key, created_at)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, 'dispatched', ?8, ?9)",
        params![
            run.rule_id,
            run.rule_name_snapshot,
            run.event_type,
            run.trigger_source,
            run.dedupe_key,
            run.source_id,
            run.release_id,
            run.session_key,
            now_str,
        ],
    )?;
    let run_id = tx.last_insert_rowid();

    if !is_test_run {
        tx.execute(
            "UPDATE automation_rules SET last_triggered_at = ?2 WHERE id = ?1",
            params![run.rule_id, now_str],
        )?;
    }

    tx.commit()?;
    Ok(ClaimRunResult::Claimed(run_id))
}

pub fn attach_agent_run_id(conn: &Connection, automation_run_id: i64, agent_run_id: i64) -> DbResult<()> {
    conn.execute(
        "UPDATE automation_runs SET agent_run_id = ?2 WHERE id = ?1",
        params![automation_run_id, agent_run_id],
    )?;
    Ok(())
}

pub fn finish_automation_run(
    conn: &Connection,
    automation_run_id: i64,
    status: &str,
    error: Option<&str>,
) -> DbResult<()> {
    let now = Utc::now().to_rfc3339();
    conn.execute(
        "UPDATE automation_runs
         SET status = ?2, error = ?3, finished_at = ?4
         WHERE id = ?1",
        params![automation_run_id, status, error, now],
    )?;
    Ok(())
}

pub fn list_automation_runs(
    conn: &Connection,
    filter: &AutomationRunFilter,
) -> DbResult<AutomationRunsPage> {
    let limit = filter.limit.unwrap_or(50).clamp(1, 200);
    let offset = filter.offset.unwrap_or(0).max(0);

    let mut where_parts: Vec<String> = Vec::new();
    let mut sql_params: Vec<rusqlite::types::Value> = Vec::new();

    if let Some(rule_id) = filter.rule_id {
        sql_params.push(rusqlite::types::Value::Integer(rule_id));
        where_parts.push(format!("ar.rule_id = ?{}", sql_params.len()));
    }
    if let Some(status) = filter.status.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
        sql_params.push(rusqlite::types::Value::Text(status.to_string()));
        where_parts.push(format!("ar.status = ?{}", sql_params.len()));
    }

    let where_clause = if where_parts.is_empty() {
        String::new()
    } else {
        format!("WHERE {}", where_parts.join(" AND "))
    };

    let count_sql = format!("SELECT COUNT(*) FROM automation_runs ar {where_clause}");
    let total: i64 = conn.query_row(
        &count_sql,
        rusqlite::params_from_iter(sql_params.iter()),
        |row| row.get(0),
    )?;

    let limit_idx = sql_params.len() + 1;
    let offset_idx = sql_params.len() + 2;
    let query_sql = format!(
        "SELECT ar.id, ar.rule_id, ar.rule_name_snapshot, ar.event_type, ar.trigger_source,
                ar.dedupe_key, ar.source_id, ar.release_id,
                r.release_name,
                CASE
                    WHEN s.id IS NULL THEN NULL
                    WHEN s.repo = '' THEN COALESCE(NULLIF(s.description, ''), s.owner)
                    ELSE s.owner || '/' || s.repo
                END AS source_name,
                ar.status, ar.skip_reason, ar.agent_run_id, ar.session_key, ar.error,
                ar.created_at, ar.finished_at
         FROM automation_runs ar
         LEFT JOIN releases r ON ar.release_id = r.id
         LEFT JOIN sources s ON ar.source_id = s.id
         {where_clause}
         ORDER BY ar.id DESC
         LIMIT ?{limit_idx} OFFSET ?{offset_idx}"
    );
    let mut query_params = sql_params;
    query_params.push(rusqlite::types::Value::Integer(limit));
    query_params.push(rusqlite::types::Value::Integer(offset));

    let mut stmt = conn.prepare(&query_sql)?;
    let items = stmt
        .query_map(rusqlite::params_from_iter(query_params.iter()), |row| {
            Ok(AutomationRun {
                id: row.get(0)?,
                rule_id: row.get(1)?,
                rule_name_snapshot: row.get(2)?,
                event_type: row.get(3)?,
                trigger_source: row.get(4)?,
                dedupe_key: row.get(5)?,
                source_id: row.get(6)?,
                release_id: row.get(7)?,
                release_title: row.get(8)?,
                source_name: row.get(9)?,
                status: row.get(10)?,
                skip_reason: row.get(11)?,
                agent_run_id: row.get(12)?,
                session_key: row.get(13)?,
                error: row.get(14)?,
                created_at: row.get(15)?,
                finished_at: row.get(16)?,
            })
        })?
        .collect::<Result<Vec<_>, _>>()?;

    Ok(AutomationRunsPage { items, total })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::init::init_memory_db;

    fn sample_rule_input(name: &str) -> AutomationRuleInput {
        AutomationRuleInput {
            name: name.to_string(),
            enabled: true,
            trigger_type: TRIGGER_RELEASE_DETECTED.to_string(),
            conditions: AutomationConditions {
                source_types: vec!["youtube".to_string()],
                ..Default::default()
            },
            action_type: ACTION_RUN_AGENT.to_string(),
            action_config: RunAgentActionConfig {
                skill_path: None,
                instruction: "总结这个视频".to_string(),
                model: None,
                session_strategy: SESSION_STRATEGY_PER_TRIGGER.to_string(),
                notify_on_finish: true,
                notify_only_on_failure: false,
            },
            guards: AutomationGuards::default(),
        }
    }

    #[test]
    fn settings_round_trip_and_defaults() {
        let mut conn = init_memory_db().unwrap();
        let def = load_automation_settings(&conn).unwrap();
        assert!(def.enabled);
        assert!(!def.paused);
        assert_eq!(def.default_max_age_hours, 72);
        assert_eq!(def.default_max_runs_per_day, 10);

        let updated = AutomationSettings {
            enabled: false,
            paused: true,
            default_skip_initial_sync: false,
            default_only_latest_per_poll: false,
            default_max_age_hours: 48,
            default_cooldown_minutes: 15,
            default_max_runs_per_day: 20,
        };
        save_automation_settings(&mut conn, &updated).unwrap();
        assert_eq!(load_automation_settings(&conn).unwrap(), updated);
    }

    #[test]
    fn rule_crud_and_claim_dedupe_and_daily_limit() {
        let mut conn = init_memory_db().unwrap();
        let mut input = sample_rule_input("YT 总结");
        input.guards.max_runs_per_day = 2;
        let rule = create_rule(&conn, &input).unwrap();
        assert_eq!(rule.name, "YT 总结");
        assert_eq!(list_rules(&conn).unwrap().len(), 1);

        let new_run = |dedupe: &'static str, session: &'static str| NewAutomationRun {
            rule_id: rule.id,
            rule_name_snapshot: "YT 总结",
            event_type: TRIGGER_RELEASE_DETECTED,
            trigger_source: "scheduled",
            dedupe_key: dedupe,
            source_id: None,
            release_id: None,
            session_key: Some(session),
        };

        assert!(matches!(
            try_claim_run(&mut conn, &new_run("release:1", "s1"), &rule.guards, false).unwrap(),
            ClaimRunResult::Claimed(_)
        ));
        assert!(matches!(
            try_claim_run(&mut conn, &new_run("release:1", "s2"), &rule.guards, false).unwrap(),
            ClaimRunResult::Skipped { ref reason, .. } if reason == "duplicate"
        ));
        assert!(matches!(
            try_claim_run(&mut conn, &new_run("release:2", "s3"), &rule.guards, false).unwrap(),
            ClaimRunResult::Claimed(_)
        ));
        assert!(matches!(
            try_claim_run(&mut conn, &new_run("release:3", "s4"), &rule.guards, false).unwrap(),
            ClaimRunResult::Skipped { ref reason, .. } if reason == "daily_limit"
        ));
        // test_run bypasses dedupe and daily_limit
        assert!(matches!(
            try_claim_run(
                &mut conn,
                &NewAutomationRun {
                    trigger_source: "test_run",
                    ..new_run("test:abc", "s5")
                },
                &rule.guards,
                true
            )
            .unwrap(),
            ClaimRunResult::Claimed(_)
        ));
    }
}
