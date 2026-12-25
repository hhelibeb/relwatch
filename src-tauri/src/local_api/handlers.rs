use std::collections::HashMap;
use std::sync::atomic::{AtomicI64, Ordering};
use std::sync::Arc;

use async_trait::async_trait;
use relwatch_ipc::dto::{
    AutomationActionConfigDto, AutomationActionConfigPatchDto, AutomationConditionsDto,
    AutomationConditionsPatchDto, AutomationCreateParams, AutomationDeleteParams,
    AutomationDeleteResult, AutomationGuardsDto, AutomationGuardsPatchDto, AutomationListParams,
    AutomationListResult, AutomationModelRefDto, AutomationRuleDto, AutomationRuleResult,
    AutomationRunDto, AutomationRunSummaryDto, AutomationRunsParams, AutomationSettingsDto,
    AutomationUpdateParams, BatchUpdateResult, CapabilitiesResult, DigestCountBucket,
    DigestSourceGroup, LogSummary, LogsSearchParams, PingResult, PollRunParams, PollRunResult,
    PollStatusResult, ReleaseDetail, ReleaseSummary, ReleasesDigestParams, ReleasesDigestResult,
    ReleasesFlagParams, ReleasesGetParams, ReleasesListParams, ReleasesMarkParams,
    ReleasesSearchParams, ReleasesTranslateParams, ReleasesTranslateResult, SourceSummary,
    SourcesAddParams, SourcesAddResult, SourcesListParams, SourcesUpdateParams,
};
use relwatch_ipc::{
    error_codes, CapabilityScope, CapabilitySpec, LocalApiMode, RpcMeta, RpcRequest, RpcResponse,
    PROTOCOL_VERSION,
};
use serde::de::DeserializeOwned;
use serde_json::{json, Value};

use crate::agent_gate::AgentRuntimeTracker;
use crate::db::agent::AgentModelRef;
use crate::db::automation::{
    AutomationConditions, AutomationGuards, AutomationRule, AutomationRuleInput, AutomationRun,
    AutomationRunFilter, AutomationRunSummary, AutomationSettings, RunAgentActionConfig,
};
use crate::db::{self, DbPool};
use crate::services::{automation_service, release_service, source_service};
use crate::types::{Emitter, PollResult};

use super::guard::{AuthorizedCall, CallerOrigin, ReleaseTranslateLocks, SourceCheckLocks};
use super::registry::all_capabilities;

const DEFAULT_LIST_LIMIT: u32 = 30;
const MAX_LIST_LIMIT: u32 = 200;
const DEFAULT_DIGEST_HOURS: u32 = 24;
const MAX_DIGEST_HOURS: u32 = 8760;
const DEFAULT_DIGEST_MAX_ITEMS: u32 = 50;
const DEFAULT_DIGEST_PER_SOURCE: u32 = 5;
const MAX_DIGEST_PER_SOURCE: u32 = 50;
const DEFAULT_BODY_MAX_CHARS: usize = 8000;
const MAX_BODY_MAX_CHARS: usize = 60_000;
const MAX_BATCH_IDS: usize = 500;
const MAX_CLIENT_NAME_CHARS: usize = 64;
const MAX_POLL_RETURN_RELEASES: usize = 200;
const VALID_RELEASE_STATUSES: &[&str] = &["pending", "clicked", "ignored"];
const VALID_LOG_LEVELS: &[&str] = &["INFO", "WARN", "ERROR", "DEBUG", "ALL"];

#[async_trait]
pub trait PollRunner: Send + Sync {
    async fn trigger_poll(&self, suppress_automation: bool) -> Result<PollResult, String>;
    async fn check_single_source(
        &self,
        source_id: i64,
        suppress_automation: bool,
    ) -> Result<PollResult, String>;
    fn is_poll_in_progress(&self) -> bool;
}

pub struct TauriPollRunner {
    app: tauri::AppHandle,
}

impl TauriPollRunner {
    pub fn new(app: tauri::AppHandle) -> Self {
        Self { app }
    }
}

#[async_trait]
impl PollRunner for TauriPollRunner {
    async fn trigger_poll(&self, suppress_automation: bool) -> Result<PollResult, String> {
        crate::poll::trigger_poll_from_local_api(self.app.clone(), suppress_automation).await
    }

    async fn check_single_source(
        &self,
        source_id: i64,
        suppress_automation: bool,
    ) -> Result<PollResult, String> {
        crate::poll::check_single_source_from_local_api(
            self.app.clone(),
            source_id,
            suppress_automation,
        )
        .await
    }

    fn is_poll_in_progress(&self) -> bool {
        crate::poll::is_poll_in_progress()
    }
}

pub struct HandlerContext {
    pub db: DbPool,
    pub next_poll_at: Arc<AtomicI64>,
    pub deepseek_semaphore: Arc<crate::agent_gate::ConcurrencyGate>,
    pub emitter: Arc<dyn Emitter>,
    pub poll_runner: Arc<dyn PollRunner>,
    pub source_locks: Arc<SourceCheckLocks>,
    pub translate_locks: Arc<ReleaseTranslateLocks>,
    pub agent_runtime: Arc<AgentRuntimeTracker>,
    pub app_version: String,
}

fn parse_params<T: DeserializeOwned>(req_id: &str, params: Value) -> Result<T, Box<RpcResponse>> {
    let normalized = if params.is_null() {
        json!({})
    } else {
        params
    };
    serde_json::from_value(normalized).map_err(|e| {
        Box::new(RpcResponse::err(
            Some(req_id.to_string()),
            error_codes::INVALID_PARAMS,
            format!("Invalid params: {e}"),
            false,
        ))
    })
}

fn to_source_summary(src: db::sources::Source) -> SourceSummary {
    SourceSummary {
        id: src.id,
        source_type: src.source_type,
        owner: src.owner,
        repo: src.repo,
        description: src.description,
        enabled: src.enabled,
        muted: src.muted,
        last_checked_at: src.last_checked_at,
        consecutive_failures: src.consecutive_failures,
        created_at: src.created_at,
    }
}

fn to_release_summary(rel: db::releases::ReleaseInfo) -> ReleaseSummary {
    ReleaseSummary {
        id: rel.id,
        source_id: rel.source_id,
        source_type: rel.source_type,
        owner: rel.owner,
        repo: rel.repo,
        source_description: rel.source_description,
        tag_name: rel.tag_name,
        release_name: rel.release_name,
        html_url: rel.html_url,
        published_at: rel.published_at,
        prerelease: rel.prerelease,
        notification_status: rel.notification_status,
        snooze_until: rel.snooze_until,
        ai_summary: rel.ai_summary,
        ai_importance: rel.ai_importance,
        flag: rel.flag,
        version_bump: rel.version_bump,
    }
}

fn truncate_text(text: Option<String>, max_chars: usize) -> (Option<String>, bool) {
    let Some(s) = text else {
        return (None, false);
    };
    let mut iter = s.chars();
    let head: String = iter.by_ref().take(max_chars).collect();
    if iter.next().is_some() {
        (Some(head), true)
    } else {
        (Some(s), false)
    }
}

fn next_poll_countdown_secs(next_poll_at: &AtomicI64) -> i64 {
    let now = chrono::Utc::now().timestamp();
    (next_poll_at.load(Ordering::Relaxed) - now).max(0)
}

fn sanitize_client_name(raw: &str) -> String {
    let cleaned: String = raw
        .chars()
        .filter(|c| !c.is_control())
        .collect::<String>()
        .trim()
        .chars()
        .take(MAX_CLIENT_NAME_CHARS)
        .collect();
    if cleaned.is_empty() {
        "unknown".to_string()
    } else {
        cleaned
    }
}

fn validate_since(raw: &str) -> Result<String, &'static str> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err("since must not be empty");
    }
    if let Ok(dt) = chrono::DateTime::parse_from_rfc3339(trimmed) {
        Ok(dt.with_timezone(&chrono::Utc).to_rfc3339())
    } else if let Ok(date) = chrono::NaiveDate::parse_from_str(trimmed, "%Y-%m-%d") {
        let dt = date
            .and_hms_opt(0, 0, 0)
            .map(|naive| chrono::DateTime::<chrono::Utc>::from_naive_utc_and_offset(naive, chrono::Utc));
        match dt {
            Some(ts) => Ok(ts.to_rfc3339()),
            None => Err("since must be RFC3339 (e.g. 2026-04-01T00:00:00Z) or YYYY-MM-DD"),
        }
    } else {
        Err("since must be RFC3339 (e.g. 2026-04-01T00:00:00Z) or YYYY-MM-DD")
    }
}

fn map_app_error(id: &str, err: crate::error::AppError) -> RpcResponse {
    use crate::error::{AppError, DbError, SourceErrorKind};

    let (code, retryable) = match &err {
        AppError::Db(DbError::Validation { key, .. })
        | AppError::Validation { key, .. } => {
            if matches!(
                *key,
                "err.release_not_found"
                    | "err.source_not_found"
                    | "err.automation.rule_not_found"
            ) {
                (error_codes::NOT_FOUND, false)
            } else if matches!(
                *key,
                "err.ai_disabled" | "err.ai_key_missing" | "err.source_no_ai"
            ) {
                (error_codes::AI_UNAVAILABLE, false)
            } else if *key == "err.translate_failed" {
                (error_codes::INTERNAL_ERROR, true)
            } else {
                (error_codes::INVALID_PARAMS, false)
            }
        }
        AppError::Db(db_err) => {
            let msg = db_err.to_string().to_lowercase();
            let busy = msg.contains("locked") || msg.contains("busy");
            (error_codes::INTERNAL_ERROR, busy)
        }
        AppError::Source(se) => match &se.kind {
            SourceErrorKind::UnsupportedSource { .. } | SourceErrorKind::InvalidUrl => {
                (error_codes::INVALID_PARAMS, false)
            }
            SourceErrorKind::SourceTimeout { .. } | SourceErrorKind::SaveTimeout { .. } => {
                (error_codes::TIMEOUT, true)
            }
            _ => (error_codes::INTERNAL_ERROR, false),
        },
        _ => (error_codes::INTERNAL_ERROR, false),
    };
    let redacted = crate::redact::redact(&err.to_ipc_string());
    RpcResponse::err(Some(id.to_string()), code, redacted, retryable)
}

pub(crate) async fn write_audit_log(
    ctx: &HandlerContext,
    origin: CallerOrigin,
    client_name: &str,
    method: &str,
    ok: bool,
    error_code: Option<&str>,
) {
    let client = sanitize_client_name(client_name);
    let method = method.to_string();
    let actor = origin.audit_actor();
    let level = if ok { "INFO" } else { "WARN" };
    let key = match (origin, ok) {
        (CallerOrigin::InternalAgent, true) => "local_api.audit_internal",
        (CallerOrigin::InternalAgent, false) => "local_api.audit_internal_failed",
        (CallerOrigin::External, true) => "local_api.audit",
        (CallerOrigin::External, false) => "local_api.audit_failed",
    };
    let args = if ok {
        json!({
            "actor": actor,
            "client": client,
            "method": method,
            "ok": true,
        })
    } else {
        json!({
            "actor": actor,
            "client": client,
            "method": method,
            "ok": false,
            "error_code": error_code.unwrap_or("unknown"),
        })
    };
    let args_str = args.to_string();
    let _ = db::run_blocking(&ctx.db, move |conn| {
        db::logs::write_log_key(conn, level, key, &args_str);
        Ok(())
    })
    .await;
    ctx.emitter.emit_log_appended();
}

pub async fn dispatch_authorized(
    ctx: &HandlerContext,
    req: RpcRequest,
    auth: &AuthorizedCall,
) -> RpcResponse {
    let id = req.id.clone();
    let client_name = req.client.name.clone();
    let method = req.method.clone();
    let mode = auth.effective_mode;
    let restrict_internal_only = auth.restrict_internal_only;

    let resp = match method.as_str() {
        "system.ping" => handle_ping(ctx, &id, mode),
        "system.capabilities" => handle_capabilities(&id, mode, restrict_internal_only),
        "sources.list" => handle_sources_list(ctx, &id, req.params).await,
        "sources.add" => handle_sources_add(ctx, &id, req.params).await,
        "sources.update" => handle_sources_update(ctx, &id, req.params).await,
        "releases.list" => handle_releases_list(ctx, &id, req.params).await,
        "releases.search" => handle_releases_search(ctx, &id, req.params).await,
        "releases.get" => handle_releases_get(ctx, &id, req.params).await,
        "releases.digest" => handle_releases_digest(ctx, &id, req.params).await,
        "releases.translate" => handle_releases_translate(ctx, &id, req.params).await,
        "releases.mark" => handle_releases_mark(ctx, &id, req.params).await,
        "releases.flag" => handle_releases_flag(ctx, &id, req.params).await,
        "poll.status" => handle_poll_status(ctx, &id),
        "poll.run" => handle_poll_run(ctx, &id, req.params).await,
        "logs.search" => handle_logs_search(ctx, &id, req.params).await,
        "automation.list" => handle_automation_list(ctx, &id, req.params).await,
        "automation.runs" => handle_automation_runs(ctx, &id, req.params).await,
        "automation.create" => handle_automation_create(ctx, &id, req.params).await,
        "automation.update" => handle_automation_update(ctx, &id, req.params).await,
        "automation.delete" => handle_automation_delete(ctx, &id, req.params).await,
        _ => RpcResponse::err(
            Some(id),
            error_codes::METHOD_NOT_FOUND,
            format!("Unsupported method '{method}'"),
            false,
        ),
    };

    if resp.error.as_ref().map(|e| e.code.as_str()) != Some(error_codes::METHOD_NOT_FOUND) {
        let caller_key = match auth.origin {
            CallerOrigin::External => "local_api.caller.external",
            CallerOrigin::InternalAgent => "local_api.caller.internal",
        };
        let method_key = format!("local_api.{method}");
        db::usage::record_buffered(&ctx.db, &[(caller_key, 1), (&method_key, 1)]);
    }

    if auth.capability.scope == CapabilityScope::Write {
        write_audit_log(
            ctx,
            auth.origin,
            &client_name,
            &method,
            resp.ok,
            resp.error.as_ref().map(|e| e.code.as_str()),
        )
        .await;
    }

    resp
}

fn handle_ping(ctx: &HandlerContext, id: &str, mode: LocalApiMode) -> RpcResponse {
    let data = PingResult {
        app_version: ctx.app_version.clone(),
        protocol_version: PROTOCOL_VERSION,
        mode,
        pid: std::process::id(),
        poll_in_progress: ctx.poll_runner.is_poll_in_progress(),
        next_poll_in_seconds: next_poll_countdown_secs(&ctx.next_poll_at),
    };
    RpcResponse::ok(id, serde_json::to_value(data).unwrap_or_default(), None)
}

fn handle_capabilities(id: &str, mode: LocalApiMode, is_internal_agent: bool) -> RpcResponse {
    let caps: Vec<CapabilitySpec> = all_capabilities()
        .into_iter()
        .filter(|c| mode.allows_scope(c.scope))
        .filter(|c| !is_internal_agent || c.allow_internal_agent)
        .collect();
    let data = CapabilitiesResult {
        mode,
        protocol_version: PROTOCOL_VERSION,
        capabilities: caps,
    };
    RpcResponse::ok(id, serde_json::to_value(data).unwrap_or_default(), None)
}

async fn handle_sources_list(ctx: &HandlerContext, id: &str, params: Value) -> RpcResponse {
    let params: SourcesListParams = match parse_params(id, params) {
        Ok(p) => p,
        Err(resp) => return *resp,
    };
    match source_service::list_sources(&ctx.db).await {
        Ok(sources) => {
            let items: Vec<SourceSummary> = sources
                .into_iter()
                .filter(|s| {
                    params
                        .source_type
                        .as_deref()
                        .map(str::trim)
                        .filter(|t| !t.is_empty())
                        .is_none_or(|t| s.source_type.eq_ignore_ascii_case(t))
                })
                .filter(|s| params.enabled.is_none_or(|en| s.enabled == en))
                .map(to_source_summary)
                .collect();
            let total = items.len() as u64;
            RpcResponse::ok(
                id,
                json!({ "items": items }),
                Some(RpcMeta {
                    total: Some(total),
                    ..Default::default()
                }),
            )
        }
        Err(e) => map_app_error(id, e),
    }
}

async fn handle_sources_add(ctx: &HandlerContext, id: &str, params: Value) -> RpcResponse {
    let params: SourcesAddParams = match parse_params(id, params) {
        Ok(p) => p,
        Err(resp) => return *resp,
    };
    let source_type = params.source_type.trim().to_string();
    let owner = params.owner.trim().to_string();
    let repo = params.repo.trim().to_string();
    if source_type.is_empty() || owner.is_empty() {
        return RpcResponse::err(
            Some(id.into()),
            error_codes::INVALID_PARAMS,
            "source_type and owner are required",
            false,
        );
    }
    if matches!(
        source_type.to_ascii_lowercase().as_str(),
        "github" | "huggingface"
    ) && repo.is_empty()
    {
        return RpcResponse::err(
            Some(id.into()),
            error_codes::INVALID_PARAMS,
            format!("repo is required for source_type '{source_type}'"),
            false,
        );
    }

    match source_service::add_source(&ctx.db, source_type, owner, repo, params.config, &*ctx.emitter)
        .await
    {
        Ok(new_id) => {
            let data = SourcesAddResult {
                id: new_id,
                already_exists: new_id == 0,
            };
            RpcResponse::ok(id, serde_json::to_value(data).unwrap_or_default(), None)
        }
        Err(e) => map_app_error(id, e),
    }
}

async fn handle_sources_update(ctx: &HandlerContext, id: &str, params: Value) -> RpcResponse {
    let params: SourcesUpdateParams = match parse_params(id, params) {
        Ok(p) => p,
        Err(resp) => return *resp,
    };
    if params.enabled.is_none() && params.muted.is_none() {
        return RpcResponse::err(
            Some(id.into()),
            error_codes::INVALID_PARAMS,
            "At least one of 'enabled' or 'muted' must be specified",
            false,
        );
    }

    let source_id = params.id;
    match source_service::patch_source_flags(
        &ctx.db,
        source_id,
        params.enabled,
        params.muted,
        &*ctx.emitter,
    )
    .await
    {
        Ok(Some(updated)) => {
            if params.enabled.is_some() {
                crate::poll::refresh_next_poll_at_pool(&ctx.db, &ctx.next_poll_at).await;
            }
            RpcResponse::ok(
                id,
                json!({ "source": to_source_summary(updated) }),
                None,
            )
        }
        Ok(None) => RpcResponse::err(
            Some(id.into()),
            error_codes::NOT_FOUND,
            format!("Source #{source_id} not found"),
            false,
        ),
        Err(e) => map_app_error(id, e),
    }
}

async fn handle_releases_list(ctx: &HandlerContext, id: &str, params: Value) -> RpcResponse {
    let params: ReleasesListParams = match parse_params(id, params) {
        Ok(p) => p,
        Err(resp) => return *resp,
    };
    if let Some(flag) = params.flag {
        if !(0..=6).contains(&flag) {
            return RpcResponse::err(
                Some(id.into()),
                error_codes::INVALID_PARAMS,
                "flag must be between 0 and 6",
                false,
            );
        }
    }
    let since = match params.since.as_deref() {
        Some(raw) => match validate_since(raw) {
            Ok(valid) => Some(valid),
            Err(msg) => {
                return RpcResponse::err(Some(id.into()), error_codes::INVALID_PARAMS, msg, false)
            }
        },
        None => None,
    };
    let limit = params.limit.unwrap_or(DEFAULT_LIST_LIMIT).clamp(1, MAX_LIST_LIMIT);
    let offset = params.offset.unwrap_or(0);
    let filter = db::releases::ReleaseQueryFilter {
        unread: params.unread,
        source_id: params.source_id,
        source_type: params.source_type,
        flag: params.flag,
        since,
        query: None,
        include_body: false,
        limit,
        offset,
    };

    match db::run_blocking(&ctx.db, move |conn| {
        Ok(db::releases::query_releases_filtered(conn, &filter)?)
    })
    .await
    {
        Ok((rows, total)) => {
            let items: Vec<ReleaseSummary> = rows.into_iter().map(to_release_summary).collect();
            let truncated = total > u64::from(offset) + items.len() as u64;
            RpcResponse::ok(
                id,
                json!({ "items": items }),
                Some(RpcMeta {
                    total: Some(total),
                    limit: Some(u64::from(limit)),
                    offset: Some(u64::from(offset)),
                    truncated: Some(truncated),
                }),
            )
        }
        Err(e) => map_app_error(id, e),
    }
}

async fn handle_releases_search(ctx: &HandlerContext, id: &str, params: Value) -> RpcResponse {
    let params: ReleasesSearchParams = match parse_params(id, params) {
        Ok(p) => p,
        Err(resp) => return *resp,
    };
    let query = params.query.trim().to_string();
    if query.is_empty() {
        return RpcResponse::err(
            Some(id.into()),
            error_codes::INVALID_PARAMS,
            "query must not be empty",
            false,
        );
    }

    let limit = params.limit.unwrap_or(DEFAULT_LIST_LIMIT).clamp(1, MAX_LIST_LIMIT);
    let offset = params.offset.unwrap_or(0);
    let filter = db::releases::ReleaseQueryFilter {
        unread: params.unread,
        source_id: params.source_id,
        source_type: params.source_type,
        flag: None,
        since: None,
        query: Some(query),
        include_body: params.include_body,
        limit,
        offset,
    };

    match db::run_blocking(&ctx.db, move |conn| {
        Ok(db::releases::query_releases_filtered(conn, &filter)?)
    })
    .await
    {
        Ok((rows, total)) => {
            let items: Vec<ReleaseSummary> = rows.into_iter().map(to_release_summary).collect();
            let truncated = total > u64::from(offset) + items.len() as u64;
            RpcResponse::ok(
                id,
                json!({ "items": items }),
                Some(RpcMeta {
                    total: Some(total),
                    limit: Some(u64::from(limit)),
                    offset: Some(u64::from(offset)),
                    truncated: Some(truncated),
                }),
            )
        }
        Err(e) => map_app_error(id, e),
    }
}

async fn handle_releases_get(ctx: &HandlerContext, id: &str, params: Value) -> RpcResponse {
    let params: ReleasesGetParams = match parse_params(id, params) {
        Ok(p) => p,
        Err(resp) => return *resp,
    };
    let max_chars = params
        .max_chars
        .unwrap_or(DEFAULT_BODY_MAX_CHARS)
        .clamp(1, MAX_BODY_MAX_CHARS);

    match release_service::get_release_detail(&ctx.db, params.id).await {
        Ok(rel) => {
            let (body, body_truncated) = truncate_text(rel.body.clone(), max_chars);
            let (body_translated, tr_truncated) = if params.include_translated {
                truncate_text(rel.body_translated.clone(), max_chars)
            } else {
                (None, false)
            };
            let any_truncated = body_truncated || tr_truncated;
            let detail = ReleaseDetail {
                summary: to_release_summary(rel),
                body,
                body_translated,
                body_truncated,
                body_translated_truncated: tr_truncated,
            };
            RpcResponse::ok(
                id,
                serde_json::to_value(detail).unwrap_or_default(),
                Some(RpcMeta {
                    truncated: Some(any_truncated),
                    ..Default::default()
                }),
            )
        }
        Err(e) => map_app_error(id, e),
    }
}

async fn handle_releases_mark(ctx: &HandlerContext, id: &str, params: Value) -> RpcResponse {
    let params: ReleasesMarkParams = match parse_params(id, params) {
        Ok(p) => p,
        Err(resp) => return *resp,
    };
    if params.ids.is_empty() || params.ids.len() > MAX_BATCH_IDS {
        return RpcResponse::err(
            Some(id.into()),
            error_codes::INVALID_PARAMS,
            format!("ids must contain 1..={MAX_BATCH_IDS} items"),
            false,
        );
    }
    if !VALID_RELEASE_STATUSES.contains(&params.status.as_str()) {
        return RpcResponse::err(
            Some(id.into()),
            error_codes::INVALID_PARAMS,
            "status must be one of: pending, clicked, ignored",
            false,
        );
    }

    match release_service::batch_update_release_status(
        &ctx.db,
        params.ids,
        params.status,
        None,
        &*ctx.emitter,
    )
    .await
    {
        Ok(updated) => {
            let data = BatchUpdateResult {
                updated: u64::from(updated),
            };
            RpcResponse::ok(id, serde_json::to_value(data).unwrap_or_default(), None)
        }
        Err(e) => map_app_error(id, e),
    }
}

async fn handle_releases_flag(ctx: &HandlerContext, id: &str, params: Value) -> RpcResponse {
    let params: ReleasesFlagParams = match parse_params(id, params) {
        Ok(p) => p,
        Err(resp) => return *resp,
    };
    if params.ids.is_empty() || params.ids.len() > MAX_BATCH_IDS {
        return RpcResponse::err(
            Some(id.into()),
            error_codes::INVALID_PARAMS,
            format!("ids must contain 1..={MAX_BATCH_IDS} items"),
            false,
        );
    }
    if !(0..=6).contains(&params.flag) {
        return RpcResponse::err(
            Some(id.into()),
            error_codes::INVALID_PARAMS,
            "flag must be between 0 and 6",
            false,
        );
    }

    match release_service::batch_set_release_flag(&ctx.db, params.ids, params.flag, &*ctx.emitter)
        .await
    {
        Ok(updated) => {
            let data = BatchUpdateResult {
                updated: u64::from(updated),
            };
            RpcResponse::ok(id, serde_json::to_value(data).unwrap_or_default(), None)
        }
        Err(e) => map_app_error(id, e),
    }
}

fn handle_poll_status(ctx: &HandlerContext, id: &str) -> RpcResponse {
    let data = PollStatusResult {
        poll_in_progress: ctx.poll_runner.is_poll_in_progress(),
        next_poll_in_seconds: next_poll_countdown_secs(&ctx.next_poll_at),
    };
    RpcResponse::ok(id, serde_json::to_value(data).unwrap_or_default(), None)
}

async fn handle_poll_run(ctx: &HandlerContext, id: &str, params: Value) -> RpcResponse {
    let params: PollRunParams = match parse_params(id, params) {
        Ok(p) => p,
        Err(resp) => return *resp,
    };
    // 服务端递归防环第二道防线：只要当前存在活跃的自动化任务，
    // 即便调用方通过外部 ipc.json 发起 poll.run，也阻断由本次轮询触发的二次自动化；
    // 工作区交互式聊天不计入此抑制，避免用户在工作区对话时误杀外部正常轮询触发的自动化。
    let suppress_automation = ctx.agent_runtime.has_active_automation_run();

    let (scope, result) = if let Some(source_id) = params.source_id {
        let Some(_guard) = ctx.source_locks.try_acquire(source_id) else {
            return RpcResponse::err(
                Some(id.into()),
                error_codes::ALREADY_RUNNING,
                format!("Source #{source_id} check is already running"),
                true,
            );
        };
        (
            "single_source".to_string(),
            ctx.poll_runner
                .check_single_source(source_id, suppress_automation)
                .await,
        )
    } else {
        (
            "all".to_string(),
            ctx.poll_runner.trigger_poll(suppress_automation).await,
        )
    };

    match result {
        Ok(poll_result) => {
            let total_new = poll_result.new_releases.len();
            let truncated = total_new > MAX_POLL_RETURN_RELEASES;
            let new_releases: Vec<ReleaseSummary> = poll_result
                .new_releases
                .into_iter()
                .take(MAX_POLL_RETURN_RELEASES)
                .map(to_release_summary)
                .collect();
            let data = PollRunResult {
                scope,
                source_id: params.source_id,
                new_release_count: total_new,
                new_releases,
            };
            RpcResponse::ok(
                id,
                serde_json::to_value(data).unwrap_or_default(),
                Some(RpcMeta {
                    total: Some(total_new as u64),
                    limit: Some(MAX_POLL_RETURN_RELEASES as u64),
                    offset: Some(0),
                    truncated: Some(truncated),
                }),
            )
        }
        Err(msg) if msg == "err.poll_in_progress" => RpcResponse::err(
            Some(id.into()),
            error_codes::ALREADY_RUNNING,
            "Another poll is already in progress",
            true,
        ),
        Err(msg) => {
            let redacted = crate::redact::redact(&msg);
            let code = if redacted.starts_with("err.source_not_found") {
                error_codes::NOT_FOUND
            } else {
                error_codes::INTERNAL_ERROR
            };
            RpcResponse::err(Some(id.into()), code, redacted, false)
        }
    }
}

async fn handle_logs_search(ctx: &HandlerContext, id: &str, params: Value) -> RpcResponse {
    let params: LogsSearchParams = match parse_params(id, params) {
        Ok(p) => p,
        Err(resp) => return *resp,
    };
    let limit = i64::from(params.limit.unwrap_or(50).clamp(1, 200));
    let offset = i64::from(params.offset.unwrap_or(0));
    let keyword = params.query.unwrap_or_default();
    let level = match params.level.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
        Some(raw) => {
            let upper = raw.to_ascii_uppercase();
            if !VALID_LOG_LEVELS.contains(&upper.as_str()) {
                return RpcResponse::err(
                    Some(id.into()),
                    error_codes::INVALID_PARAMS,
                    "level must be one of: INFO, WARN, ERROR, DEBUG, ALL",
                    false,
                );
            }
            if upper == "ALL" {
                None
            } else {
                Some(upper)
            }
        }
        None => None,
    };

    match db::run_blocking(&ctx.db, move |conn| {
        Ok(db::logs::search_logs_with_offset(
            conn,
            keyword.trim(),
            level.as_deref(),
            limit,
            offset,
        )?)
    })
    .await
    {
        Ok((entries, total)) => {
            let total_u64 = total.max(0) as u64;
            let items: Vec<LogSummary> = entries
                .into_iter()
                .map(|e| LogSummary {
                    id: e.id,
                    level: e.level,
                    message: crate::redact::redact(&e.message),
                    message_key: e.message_key,
                    message_args: e.message_args.map(|a| crate::redact::redact(&a)),
                    rendered_message: e.rendered_message.map(|r| crate::redact::redact(&r)),
                    created_at: e.created_at,
                })
                .collect();
            let truncated = total_u64 > offset as u64 + items.len() as u64;
            RpcResponse::ok(
                id,
                json!({ "items": items }),
                Some(RpcMeta {
                    total: Some(total_u64),
                    limit: Some(limit as u64),
                    offset: Some(offset as u64),
                    truncated: Some(truncated),
                }),
            )
        }
        Err(e) => map_app_error(id, e),
    }
}

fn sorted_buckets(counts: Vec<(String, u64)>) -> Vec<DigestCountBucket> {
    let mut out: Vec<DigestCountBucket> = counts
        .into_iter()
        .map(|(key, count)| DigestCountBucket { key, count })
        .collect();
    out.sort_by(|a, b| b.count.cmp(&a.count).then_with(|| a.key.cmp(&b.key)));
    out
}

async fn handle_releases_digest(ctx: &HandlerContext, id: &str, params: Value) -> RpcResponse {
    let params: ReleasesDigestParams = match parse_params(id, params) {
        Ok(p) => p,
        Err(resp) => return *resp,
    };
    let now = chrono::Utc::now();
    let window_since = match params.since.as_deref() {
        Some(raw) => match validate_since(raw) {
            Ok(valid) => valid,
            Err(msg) => {
                return RpcResponse::err(Some(id.into()), error_codes::INVALID_PARAMS, msg, false)
            }
        },
        None => {
            let hours = params
                .hours
                .unwrap_or(DEFAULT_DIGEST_HOURS)
                .clamp(1, MAX_DIGEST_HOURS);
            (now - chrono::Duration::hours(i64::from(hours))).to_rfc3339()
        }
    };

    let max_items = params
        .max_items
        .unwrap_or(DEFAULT_DIGEST_MAX_ITEMS)
        .clamp(1, MAX_LIST_LIMIT);
    let limit_per_source = params
        .limit_per_source
        .unwrap_or(DEFAULT_DIGEST_PER_SOURCE)
        .clamp(1, MAX_DIGEST_PER_SOURCE);

    let filter = db::releases::ReleaseQueryFilter {
        unread: params.unread,
        source_id: None,
        source_type: params.source_type,
        flag: None,
        since: Some(window_since.clone()),
        query: None,
        include_body: false,
        limit: max_items,
        offset: 0,
    };

    match db::run_blocking(&ctx.db, move |conn| {
        let rows = db::releases::query_digest_releases(conn, &filter, max_items, limit_per_source)?;
        let stats = db::releases::query_digest_window_stats(conn, &filter)?;
        let global_unread = db::releases::count_unread_releases(conn)?;
        Ok((rows, stats, global_unread))
    })
    .await
    {
        Ok((rows, stats, global_unread_count)) => {
            let mut source_order: Vec<i64> = Vec::new();
            let mut source_map: HashMap<i64, DigestSourceGroup> = HashMap::new();
            let mut returned_count = 0u64;

            for rel in rows {
                let summary = to_release_summary(rel);
                let sid = summary.source_id;
                let (total_in_window, unread_in_window) = stats
                    .source_counts
                    .get(&sid)
                    .copied()
                    .unwrap_or((0, 0));
                let group = source_map.entry(sid).or_insert_with(|| {
                    source_order.push(sid);
                    DigestSourceGroup {
                        source_id: sid,
                        source_type: summary.source_type.clone(),
                        owner: summary.owner.clone(),
                        repo: summary.repo.clone(),
                        description: summary.source_description.clone(),
                        total_in_window,
                        unread_in_window,
                        releases: Vec::new(),
                    }
                });
                group.releases.push(summary);
                returned_count += 1;
            }

            let sources: Vec<DigestSourceGroup> = source_order
                .into_iter()
                .filter_map(|sid| source_map.remove(&sid))
                .collect();
            let total_matched = stats.total_matched;
            let truncated = total_matched > returned_count;

            let data = ReleasesDigestResult {
                window_since,
                generated_at: now.to_rfc3339(),
                total_matched,
                window_unread_count: stats.window_unread_count,
                global_unread_count,
                by_source_type: sorted_buckets(stats.by_source_type),
                by_importance: sorted_buckets(stats.by_importance),
                sources,
                truncated,
            };

            RpcResponse::ok(
                id,
                serde_json::to_value(data).unwrap_or_default(),
                Some(RpcMeta {
                    total: Some(total_matched),
                    limit: Some(u64::from(max_items)),
                    offset: Some(0),
                    truncated: Some(truncated),
                }),
            )
        }
        Err(e) => map_app_error(id, e),
    }
}

async fn handle_releases_translate(ctx: &HandlerContext, id: &str, params: Value) -> RpcResponse {
    let params: ReleasesTranslateParams = match parse_params(id, params) {
        Ok(p) => p,
        Err(resp) => return *resp,
    };
    let max_chars = params
        .max_chars
        .unwrap_or(DEFAULT_BODY_MAX_CHARS)
        .clamp(1, MAX_BODY_MAX_CHARS);

    let Some(_translate_guard) = ctx.translate_locks.try_acquire(params.id) else {
        return RpcResponse::err(
            Some(id.into()),
            error_codes::ALREADY_RUNNING,
            format!("Translation for release #{} is already in progress", params.id),
            true,
        );
    };

    let before = match release_service::get_release_detail(&ctx.db, params.id).await {
        Ok(rel) => rel,
        Err(e) => return map_app_error(id, e),
    };
    let already_translated = before.body_translated.is_some();

    if !already_translated {
        if let Err(e) = release_service::translate_release(
            &ctx.db,
            &ctx.deepseek_semaphore,
            params.id,
            None,
            &*ctx.emitter,
        )
        .await
        {
            return map_app_error(id, e);
        }
    }

    match release_service::get_release_detail(&ctx.db, params.id).await {
        Ok(after) => {
            let (body_translated, body_translated_truncated) =
                truncate_text(after.body_translated, max_chars);
            let data = ReleasesTranslateResult {
                id: params.id,
                already_translated,
                body_translated,
                body_translated_truncated,
            };
            RpcResponse::ok(
                id,
                serde_json::to_value(data).unwrap_or_default(),
                Some(RpcMeta {
                    truncated: Some(body_translated_truncated),
                    ..Default::default()
                }),
            )
        }
        Err(e) => map_app_error(id, e),
    }
}

fn to_automation_settings_dto(s: AutomationSettings) -> AutomationSettingsDto {
    AutomationSettingsDto {
        enabled: s.enabled,
        paused: s.paused,
        default_skip_initial_sync: s.default_skip_initial_sync,
        default_only_latest_per_poll: s.default_only_latest_per_poll,
        default_max_age_hours: s.default_max_age_hours,
        default_cooldown_minutes: s.default_cooldown_minutes,
        default_max_runs_per_day: s.default_max_runs_per_day,
    }
}

fn to_automation_conditions_dto(c: AutomationConditions) -> AutomationConditionsDto {
    AutomationConditionsDto {
        source_types: c.source_types,
        source_ids: c.source_ids,
        title_keywords: c.title_keywords,
        exclude_keywords: c.exclude_keywords,
        exclude_prerelease: c.exclude_prerelease,
        version_bumps: c.version_bumps,
        video_kinds: c.video_kinds,
        min_importance: c.min_importance,
        hf_pipeline_tags: c.hf_pipeline_tags,
    }
}

fn from_automation_conditions_dto(c: AutomationConditionsDto) -> AutomationConditions {
    AutomationConditions {
        source_types: c.source_types,
        source_ids: c.source_ids,
        title_keywords: c.title_keywords,
        exclude_keywords: c.exclude_keywords,
        exclude_prerelease: c.exclude_prerelease,
        version_bumps: c.version_bumps,
        video_kinds: c.video_kinds,
        min_importance: c.min_importance,
        hf_pipeline_tags: c.hf_pipeline_tags,
    }
}

fn to_automation_action_dto(a: RunAgentActionConfig) -> AutomationActionConfigDto {
    AutomationActionConfigDto {
        skill_path: a.skill_path,
        instruction: a.instruction,
        model: a.model.map(|m| AutomationModelRefDto {
            provider: m.provider,
            model_id: m.model_id,
        }),
        session_strategy: a.session_strategy,
        notify_on_finish: a.notify_on_finish,
        notify_only_on_failure: a.notify_only_on_failure,
    }
}

fn from_automation_action_dto(a: AutomationActionConfigDto) -> RunAgentActionConfig {
    RunAgentActionConfig {
        skill_path: a.skill_path,
        instruction: a.instruction,
        model: a.model.map(|m| AgentModelRef {
            provider: m.provider,
            model_id: m.model_id,
        }),
        session_strategy: a.session_strategy,
        notify_on_finish: a.notify_on_finish,
        notify_only_on_failure: a.notify_only_on_failure,
    }
}

fn to_automation_guards_dto(g: AutomationGuards) -> AutomationGuardsDto {
    AutomationGuardsDto {
        skip_initial_sync: g.skip_initial_sync,
        only_latest_per_poll: g.only_latest_per_poll,
        max_age_hours: g.max_age_hours,
        cooldown_minutes: g.cooldown_minutes,
        max_runs_per_day: g.max_runs_per_day,
    }
}

fn apply_conditions_patch(
    mut base: AutomationConditions,
    patch: AutomationConditionsPatchDto,
) -> AutomationConditions {
    if let Some(v) = patch.source_types {
        base.source_types = v;
    }
    if let Some(v) = patch.source_ids {
        base.source_ids = v;
    }
    if let Some(v) = patch.title_keywords {
        base.title_keywords = v;
    }
    if let Some(v) = patch.exclude_keywords {
        base.exclude_keywords = v;
    }
    if let Some(v) = patch.exclude_prerelease {
        base.exclude_prerelease = v;
    }
    if let Some(v) = patch.version_bumps {
        base.version_bumps = v;
    }
    if let Some(v) = patch.video_kinds {
        base.video_kinds = v;
    }
    if let Some(v) = patch.min_importance {
        base.min_importance = v;
    }
    if let Some(v) = patch.hf_pipeline_tags {
        base.hf_pipeline_tags = v;
    }
    base
}

fn apply_action_config_patch(
    mut base: RunAgentActionConfig,
    patch: AutomationActionConfigPatchDto,
) -> RunAgentActionConfig {
    if let Some(v) = patch.skill_path {
        base.skill_path = v;
    }
    if let Some(v) = patch.instruction {
        base.instruction = v;
    }
    if let Some(v) = patch.model {
        base.model = v.map(|m| AgentModelRef {
            provider: m.provider,
            model_id: m.model_id,
        });
    }
    if let Some(v) = patch.session_strategy {
        base.session_strategy = v;
    }
    if let Some(v) = patch.notify_on_finish {
        base.notify_on_finish = v;
    }
    if let Some(v) = patch.notify_only_on_failure {
        base.notify_only_on_failure = v;
    }
    base
}

fn apply_guards_patch(
    mut base: AutomationGuards,
    patch: AutomationGuardsPatchDto,
) -> AutomationGuards {
    if let Some(v) = patch.skip_initial_sync {
        base.skip_initial_sync = v;
    }
    if let Some(v) = patch.only_latest_per_poll {
        base.only_latest_per_poll = v;
    }
    if let Some(v) = patch.max_age_hours {
        base.max_age_hours = v;
    }
    if let Some(v) = patch.cooldown_minutes {
        base.cooldown_minutes = v;
    }
    if let Some(v) = patch.max_runs_per_day {
        base.max_runs_per_day = v;
    }
    base
}

fn has_valid_automation_scope(conditions: &AutomationConditions) -> bool {
    let has_type = conditions.source_types.iter().any(|s| !s.trim().is_empty());
    has_type || !conditions.source_ids.is_empty()
}

fn to_automation_run_summary_dto(r: AutomationRunSummary) -> AutomationRunSummaryDto {
    AutomationRunSummaryDto {
        id: r.id,
        status: r.status,
        skip_reason: r.skip_reason,
        session_key: r.session_key,
        agent_run_id: r.agent_run_id,
        created_at: r.created_at,
        finished_at: r.finished_at,
    }
}

fn to_automation_rule_dto(r: AutomationRule) -> AutomationRuleDto {
    AutomationRuleDto {
        id: r.id,
        name: r.name,
        enabled: r.enabled,
        trigger_type: r.trigger_type,
        conditions: to_automation_conditions_dto(r.conditions),
        action_type: r.action_type,
        action_config: to_automation_action_dto(r.action_config),
        guards: to_automation_guards_dto(r.guards),
        last_triggered_at: r.last_triggered_at,
        created_at: r.created_at,
        updated_at: r.updated_at,
        today_run_count: r.today_run_count,
        last_run: r.last_run.map(to_automation_run_summary_dto),
    }
}

fn to_automation_run_dto(r: AutomationRun) -> AutomationRunDto {
    AutomationRunDto {
        id: r.id,
        rule_id: r.rule_id,
        rule_name_snapshot: r.rule_name_snapshot,
        event_type: r.event_type,
        trigger_source: r.trigger_source,
        dedupe_key: r.dedupe_key,
        source_id: r.source_id,
        release_id: r.release_id,
        release_title: r.release_title,
        source_name: r.source_name,
        status: r.status,
        skip_reason: r.skip_reason,
        agent_run_id: r.agent_run_id,
        session_key: r.session_key,
        error: r.error.map(|e| crate::redact::redact(&e)),
        created_at: r.created_at,
        finished_at: r.finished_at,
    }
}

async fn handle_automation_list(ctx: &HandlerContext, id: &str, params: Value) -> RpcResponse {
    let params: AutomationListParams = match parse_params(id, params) {
        Ok(p) => p,
        Err(resp) => return *resp,
    };
    let settings = match automation_service::get_automation_settings(&ctx.db).await {
        Ok(s) => s,
        Err(e) => return map_app_error(id, e),
    };
    let rules = match automation_service::list_rules(&ctx.db).await {
        Ok(r) => r,
        Err(e) => return map_app_error(id, e),
    };
    let filtered: Vec<AutomationRuleDto> = rules
        .into_iter()
        .filter(|r| params.enabled.is_none_or(|en| r.enabled == en))
        .map(to_automation_rule_dto)
        .collect();
    let total = filtered.len() as u64;
    let data = AutomationListResult {
        settings: to_automation_settings_dto(settings),
        rules: filtered,
    };
    RpcResponse::ok(
        id,
        serde_json::to_value(data).unwrap_or_default(),
        Some(RpcMeta {
            total: Some(total),
            ..Default::default()
        }),
    )
}

async fn handle_automation_runs(ctx: &HandlerContext, id: &str, params: Value) -> RpcResponse {
    let params: AutomationRunsParams = match parse_params(id, params) {
        Ok(p) => p,
        Err(resp) => return *resp,
    };
    let limit = i64::from(params.limit.unwrap_or(DEFAULT_LIST_LIMIT).clamp(1, MAX_LIST_LIMIT));
    let offset = i64::from(params.offset.unwrap_or(0));
    let filter = AutomationRunFilter {
        rule_id: params.rule_id,
        status: params.status.map(|s| s.trim().to_string()).filter(|s| !s.is_empty()),
        limit: Some(limit),
        offset: Some(offset),
    };

    match automation_service::list_runs(&ctx.db, filter).await {
        Ok(page) => {
            let total = page.total.max(0) as u64;
            let items: Vec<AutomationRunDto> =
                page.items.into_iter().map(to_automation_run_dto).collect();
            let truncated = total > offset as u64 + items.len() as u64;
            RpcResponse::ok(
                id,
                json!({ "items": items }),
                Some(RpcMeta {
                    total: Some(total),
                    limit: Some(limit as u64),
                    offset: Some(offset as u64),
                    truncated: Some(truncated),
                }),
            )
        }
        Err(e) => map_app_error(id, e),
    }
}

async fn handle_automation_create(ctx: &HandlerContext, id: &str, params: Value) -> RpcResponse {
    let params: AutomationCreateParams = match parse_params(id, params) {
        Ok(p) => p,
        Err(resp) => return *resp,
    };
    let conditions = from_automation_conditions_dto(params.conditions);
    if !has_valid_automation_scope(&conditions) {
        return RpcResponse::err(
            Some(id.into()),
            error_codes::INVALID_PARAMS,
            "At least one source_type or source_id must be specified in conditions",
            false,
        );
    }

    let default_guards = match db::run_blocking(&ctx.db, |conn| {
        Ok(db::automation::load_automation_settings(conn)?.default_guards())
    })
    .await
    {
        Ok(g) => g,
        Err(e) => return map_app_error(id, e),
    };
    let guards = match params.guards {
        Some(patch) => apply_guards_patch(default_guards, patch),
        None => default_guards,
    };

    let input = AutomationRuleInput {
        name: params.name,
        enabled: params.enabled,
        trigger_type: params.trigger_type,
        conditions,
        action_type: params.action_type,
        action_config: from_automation_action_dto(params.action_config),
        guards,
    };
    match automation_service::create_rule(&ctx.db, input, &*ctx.emitter).await {
        Ok(rule) => RpcResponse::ok(
            id,
            serde_json::to_value(AutomationRuleResult {
                rule: to_automation_rule_dto(rule),
            })
            .unwrap_or_default(),
            None,
        ),
        Err(e) => map_app_error(id, e),
    }
}

async fn handle_automation_update(ctx: &HandlerContext, id: &str, params: Value) -> RpcResponse {
    let params: AutomationUpdateParams = match parse_params(id, params) {
        Ok(p) => p,
        Err(resp) => return *resp,
    };
    if params.name.is_none()
        && params.enabled.is_none()
        && params.trigger_type.is_none()
        && params.conditions.is_none()
        && params.action_type.is_none()
        && params.action_config.is_none()
        && params.guards.is_none()
    {
        return RpcResponse::err(
            Some(id.into()),
            error_codes::INVALID_PARAMS,
            "At least one field to update must be specified",
            false,
        );
    }

    let rule_id = params.id;
    let existing = match db::run_blocking(&ctx.db, move |conn| {
        Ok(db::automation::get_rule(conn, rule_id)?)
    })
    .await
    {
        Ok(Some(r)) => r,
        Ok(None) => {
            return RpcResponse::err(
                Some(id.into()),
                error_codes::NOT_FOUND,
                format!("Automation rule #{rule_id} not found"),
                false,
            );
        }
        Err(e) => return map_app_error(id, e),
    };

    let only_enabled = params.enabled.is_some()
        && params.name.is_none()
        && params.trigger_type.is_none()
        && params.conditions.is_none()
        && params.action_type.is_none()
        && params.action_config.is_none()
        && params.guards.is_none();

    if let (true, Some(next_enabled)) = (only_enabled, params.enabled) {
        if let Err(e) =
            automation_service::set_rule_enabled(&ctx.db, rule_id, next_enabled, &*ctx.emitter)
                .await
        {
            return map_app_error(id, e);
        }
        return match db::run_blocking(&ctx.db, move |conn| {
            Ok(db::automation::get_rule(conn, rule_id)?)
        })
        .await
        {
            Ok(Some(rule)) => RpcResponse::ok(
                id,
                serde_json::to_value(AutomationRuleResult {
                    rule: to_automation_rule_dto(rule),
                })
                .unwrap_or_default(),
                None,
            ),
            Ok(None) => RpcResponse::err(
                Some(id.into()),
                error_codes::NOT_FOUND,
                format!("Automation rule #{rule_id} not found"),
                false,
            ),
            Err(e) => map_app_error(id, e),
        };
    }

    let merged_conditions = match params.conditions {
        Some(patch) => apply_conditions_patch(existing.conditions, patch),
        None => existing.conditions,
    };
    if !has_valid_automation_scope(&merged_conditions) {
        return RpcResponse::err(
            Some(id.into()),
            error_codes::INVALID_PARAMS,
            "At least one source_type or source_id must be specified in conditions",
            false,
        );
    }

    let merged = AutomationRuleInput {
        name: params.name.unwrap_or(existing.name),
        enabled: params.enabled.unwrap_or(existing.enabled),
        trigger_type: params.trigger_type.unwrap_or(existing.trigger_type),
        conditions: merged_conditions,
        action_type: params.action_type.unwrap_or(existing.action_type),
        action_config: match params.action_config {
            Some(patch) => apply_action_config_patch(existing.action_config, patch),
            None => existing.action_config,
        },
        guards: match params.guards {
            Some(patch) => apply_guards_patch(existing.guards, patch),
            None => existing.guards,
        },
    };

    match automation_service::update_rule(&ctx.db, rule_id, merged, &*ctx.emitter).await {
        Ok(rule) => RpcResponse::ok(
            id,
            serde_json::to_value(AutomationRuleResult {
                rule: to_automation_rule_dto(rule),
            })
            .unwrap_or_default(),
            None,
        ),
        Err(e) => map_app_error(id, e),
    }
}

async fn handle_automation_delete(ctx: &HandlerContext, id: &str, params: Value) -> RpcResponse {
    let params: AutomationDeleteParams = match parse_params(id, params) {
        Ok(p) => p,
        Err(resp) => return *resp,
    };
    let rule_id = params.id;
    let existing = match db::run_blocking(&ctx.db, move |conn| {
        Ok(db::automation::get_rule(conn, rule_id)?)
    })
    .await
    {
        Ok(Some(r)) => r,
        Ok(None) => {
            return RpcResponse::err(
                Some(id.into()),
                error_codes::NOT_FOUND,
                format!("Automation rule #{rule_id} not found"),
                false,
            );
        }
        Err(e) => return map_app_error(id, e),
    };
    let _ = existing;

    match automation_service::delete_rule(&ctx.db, rule_id, &*ctx.emitter).await {
        Ok(()) => RpcResponse::ok(
            id,
            serde_json::to_value(AutomationDeleteResult {
                id: rule_id,
                deleted: true,
            })
            .unwrap_or_default(),
            None,
        ),
        Err(e) => map_app_error(id, e),
    }
}
