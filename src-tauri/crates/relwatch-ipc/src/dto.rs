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
