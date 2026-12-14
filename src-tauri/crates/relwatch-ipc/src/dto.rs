use serde::{Deserialize, Serialize};

use crate::{CapabilitySpec, LocalApiMode};

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct PingResult {
    pub app_version: String,
    pub protocol_version: u32,
    pub mode: LocalApiMode,
    pub pid: u32,
    pub poll_in_progress: bool,
    pub next_poll_in_seconds: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct CapabilitiesResult {
    pub mode: LocalApiMode,
    pub protocol_version: u32,
    pub capabilities: Vec<CapabilitySpec>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(deny_unknown_fields)]
pub struct SourcesListParams {
    pub source_type: Option<String>,
    pub enabled: Option<bool>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct SourceSummary {
    pub id: i64,
    pub source_type: String,
    pub owner: String,
    pub repo: String,
    pub description: Option<String>,
    pub enabled: bool,
    pub muted: bool,
    pub last_checked_at: Option<String>,
    pub consecutive_failures: i64,
    pub created_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SourcesAddParams {
    pub source_type: String,
    pub owner: String,
    #[serde(default)]
    pub repo: String,
    pub config: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct SourcesAddResult {
    pub id: i64,
    pub already_exists: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SourcesUpdateParams {
    pub id: i64,
    pub enabled: Option<bool>,
    pub muted: Option<bool>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(deny_unknown_fields)]
pub struct ReleasesListParams {
    pub unread: Option<bool>,
    pub source_id: Option<i64>,
    pub source_type: Option<String>,
    pub flag: Option<i64>,
    pub since: Option<String>,
    pub limit: Option<u32>,
    pub offset: Option<u32>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ReleasesSearchParams {
    pub query: String,
    #[serde(default)]
    pub include_body: bool,
    pub unread: Option<bool>,
    pub source_id: Option<i64>,
    pub source_type: Option<String>,
    pub limit: Option<u32>,
    pub offset: Option<u32>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ReleasesGetParams {
    pub id: i64,
    pub max_chars: Option<usize>,
    #[serde(default)]
    pub include_translated: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ReleaseSummary {
    pub id: i64,
    pub source_id: i64,
    pub source_type: String,
    pub owner: String,
    pub repo: String,
    pub source_description: Option<String>,
    pub tag_name: String,
    pub release_name: String,
    pub html_url: String,
    pub published_at: String,
    pub prerelease: bool,
    pub notification_status: String,
    pub snooze_until: Option<String>,
    pub ai_summary: Option<String>,
    pub ai_importance: Option<String>,
    pub flag: i64,
    pub version_bump: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ReleaseDetail {
    #[serde(flatten)]
    pub summary: ReleaseSummary,
    pub body: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub body_translated: Option<String>,
    pub body_truncated: bool,
    #[serde(default)]
    pub body_translated_truncated: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ReleasesMarkParams {
    pub ids: Vec<i64>,
    pub status: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ReleasesFlagParams {
    pub ids: Vec<i64>,
    pub flag: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct BatchUpdateResult {
    pub updated: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(deny_unknown_fields)]
pub struct PollRunParams {
    pub source_id: Option<i64>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct PollStatusResult {
    pub poll_in_progress: bool,
    pub next_poll_in_seconds: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct PollRunResult {
    pub scope: String,
    pub source_id: Option<i64>,
    pub new_release_count: usize,
    pub new_releases: Vec<ReleaseSummary>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(deny_unknown_fields)]
pub struct LogsSearchParams {
    pub level: Option<String>,
    pub query: Option<String>,
    pub limit: Option<u32>,
    pub offset: Option<u32>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct LogSummary {
    pub id: i64,
    pub level: String,
    pub message: String,
    pub message_key: Option<String>,
    pub message_args: Option<String>,
    pub rendered_message: Option<String>,
    pub created_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(deny_unknown_fields)]
pub struct ReleasesDigestParams {
    pub since: Option<String>,
    pub hours: Option<u32>,
    pub unread: Option<bool>,
    pub source_type: Option<String>,
    pub max_items: Option<u32>,
    pub limit_per_source: Option<u32>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct DigestCountBucket {
    pub key: String,
    pub count: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct DigestSourceGroup {
    pub source_id: i64,
    pub source_type: String,
    pub owner: String,
    pub repo: String,
    pub description: Option<String>,
    pub total_in_window: u64,
    pub unread_in_window: u64,
    pub releases: Vec<ReleaseSummary>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ReleasesDigestResult {
    pub window_since: String,
    pub generated_at: String,
    pub total_matched: u64,
    pub window_unread_count: u64,
    pub global_unread_count: u64,
    pub by_source_type: Vec<DigestCountBucket>,
    pub by_importance: Vec<DigestCountBucket>,
    pub sources: Vec<DigestSourceGroup>,
    pub truncated: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ReleasesTranslateParams {
    pub id: i64,
    pub max_chars: Option<usize>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ReleasesTranslateResult {
    pub id: i64,
    pub already_translated: bool,
    pub body_translated: Option<String>,
    pub body_translated_truncated: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(deny_unknown_fields)]
pub struct AutomationListParams {
    pub enabled: Option<bool>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct AutomationSettingsDto {
    pub enabled: bool,
    pub paused: bool,
    pub default_skip_initial_sync: bool,
    pub default_only_latest_per_poll: bool,
    pub default_max_age_hours: i64,
    pub default_cooldown_minutes: i64,
    pub default_max_runs_per_day: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct AutomationModelRefDto {
    pub provider: String,
    pub model_id: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(deny_unknown_fields)]
pub struct AutomationConditionsDto {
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

fn default_session_strategy() -> String {
    "per_trigger".to_string()
}

fn default_true() -> bool {
    true
}

fn default_max_age_hours() -> i64 {
    72
}

fn default_max_runs_per_day() -> i64 {
    10
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct AutomationActionConfigDto {
    #[serde(default)]
    pub skill_path: Option<String>,
    pub instruction: String,
    #[serde(default)]
    pub model: Option<AutomationModelRefDto>,
    #[serde(default = "default_session_strategy")]
    pub session_strategy: String,
    #[serde(default = "default_true")]
    pub notify_on_finish: bool,
    #[serde(default)]
    pub notify_only_on_failure: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct AutomationGuardsDto {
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

impl Default for AutomationGuardsDto {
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

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct AutomationRunSummaryDto {
    pub id: i64,
    pub status: String,
    pub skip_reason: Option<String>,
    pub session_key: Option<String>,
    pub agent_run_id: Option<i64>,
    pub created_at: String,
    pub finished_at: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct AutomationRuleDto {
    pub id: i64,
    pub name: String,
    pub enabled: bool,
    pub trigger_type: String,
    pub conditions: AutomationConditionsDto,
    pub action_type: String,
    pub action_config: AutomationActionConfigDto,
    pub guards: AutomationGuardsDto,
    pub last_triggered_at: Option<String>,
    pub created_at: String,
    pub updated_at: String,
    pub today_run_count: i64,
    pub last_run: Option<AutomationRunSummaryDto>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct AutomationListResult {
    pub settings: AutomationSettingsDto,
    pub rules: Vec<AutomationRuleDto>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(deny_unknown_fields)]
pub struct AutomationRunsParams {
    pub rule_id: Option<i64>,
    pub status: Option<String>,
    pub limit: Option<u32>,
    pub offset: Option<u32>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct AutomationRunDto {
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

/// 反序列化三态字段：缺省为 `None`（保持原值），显式传 `null` 为 `Some(None)`（清空），传值为 `Some(Some(v))`。
fn deserialize_double_option<'de, T, D>(deserializer: D) -> Result<Option<Option<T>>, D::Error>
where
    T: Deserialize<'de>,
    D: serde::Deserializer<'de>,
{
    Deserialize::deserialize(deserializer).map(Some)
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(deny_unknown_fields)]
pub struct AutomationConditionsPatchDto {
    pub source_types: Option<Vec<String>>,
    pub source_ids: Option<Vec<i64>>,
    pub title_keywords: Option<Vec<String>>,
    pub exclude_keywords: Option<Vec<String>>,
    pub exclude_prerelease: Option<bool>,
    pub version_bumps: Option<Vec<String>>,
    pub video_kinds: Option<Vec<String>>,
    #[serde(default, deserialize_with = "deserialize_double_option")]
    pub min_importance: Option<Option<String>>,
    pub hf_pipeline_tags: Option<Vec<String>>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(deny_unknown_fields)]
pub struct AutomationActionConfigPatchDto {
    #[serde(default, deserialize_with = "deserialize_double_option")]
    pub skill_path: Option<Option<String>>,
    pub instruction: Option<String>,
    #[serde(default, deserialize_with = "deserialize_double_option")]
    pub model: Option<Option<AutomationModelRefDto>>,
    pub session_strategy: Option<String>,
    pub notify_on_finish: Option<bool>,
    pub notify_only_on_failure: Option<bool>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(deny_unknown_fields)]
pub struct AutomationGuardsPatchDto {
    pub skip_initial_sync: Option<bool>,
    pub only_latest_per_poll: Option<bool>,
    pub max_age_hours: Option<i64>,
    pub cooldown_minutes: Option<i64>,
    pub max_runs_per_day: Option<i64>,
}

fn default_trigger_type() -> String {
    "release.detected".to_string()
}

fn default_action_type() -> String {
    "run_agent".to_string()
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AutomationCreateParams {
    pub name: String,
    #[serde(default = "default_true")]
    pub enabled: bool,
    #[serde(default = "default_trigger_type")]
    pub trigger_type: String,
    #[serde(default)]
    pub conditions: AutomationConditionsDto,
    #[serde(default = "default_action_type")]
    pub action_type: String,
    pub action_config: AutomationActionConfigDto,
    #[serde(default)]
    pub guards: Option<AutomationGuardsPatchDto>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AutomationUpdateParams {
    pub id: i64,
    pub name: Option<String>,
    pub enabled: Option<bool>,
    pub trigger_type: Option<String>,
    pub conditions: Option<AutomationConditionsPatchDto>,
    pub action_type: Option<String>,
    pub action_config: Option<AutomationActionConfigPatchDto>,
    pub guards: Option<AutomationGuardsPatchDto>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct AutomationRuleResult {
    pub rule: AutomationRuleDto,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AutomationDeleteParams {
    pub id: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct AutomationDeleteResult {
    pub id: i64,
    pub deleted: bool,
}
