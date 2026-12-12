use serde::{Deserialize, Serialize};
use serde_json::Value;

pub const PROTOCOL_VERSION: u32 = 1;
pub const MAX_FRAME_BYTES: usize = 1024 * 1024;

pub mod error_codes {
    pub const APP_NOT_RUNNING: &str = "app_not_running";
    pub const STALE_IPC: &str = "stale_ipc";
    pub const PROTOCOL_MISMATCH: &str = "protocol_mismatch";
    pub const UNAUTHORIZED: &str = "unauthorized";
    pub const PERMISSION_DENIED: &str = "permission_denied";
    pub const METHOD_NOT_FOUND: &str = "method_not_found";
    pub const INVALID_PARAMS: &str = "invalid_params";
    pub const NOT_FOUND: &str = "not_found";
    pub const ALREADY_RUNNING: &str = "already_running";
    pub const TIMEOUT: &str = "timeout";
    pub const FRAME_TOO_LARGE: &str = "frame_too_large";
    pub const BAD_REQUEST: &str = "bad_request";
    pub const RECURSION_BLOCKED: &str = "recursion_blocked";
    pub const AI_UNAVAILABLE: &str = "ai_unavailable";
    pub const INTERNAL_ERROR: &str = "internal_error";
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum LocalApiMode {
    #[default]
    Off,
    ReadOnly,
    ReadWrite,
}

impl LocalApiMode {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Off => "off",
            Self::ReadOnly => "read_only",
            Self::ReadWrite => "read_write",
        }
    }

    /// 未知值统一安全回落到 `Off`（fail-closed）。
    pub fn parse_lossy(raw: &str) -> Self {
        match raw.trim() {
            "read_only" => Self::ReadOnly,
            "read_write" => Self::ReadWrite,
            _ => Self::Off,
        }
    }

    pub fn is_enabled(self) -> bool {
        !matches!(self, Self::Off)
    }

    pub fn allows_scope(self, scope: CapabilityScope) -> bool {
        match (self, scope) {
            (Self::Off, _) => false,
            (Self::ReadOnly, CapabilityScope::Read) => true,
            (Self::ReadOnly, CapabilityScope::Write) => false,
            (Self::ReadWrite, _) => true,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CapabilityScope {
    Read,
    Write,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TimeoutClass {
    Short,
    Long,
}

impl TimeoutClass {
    pub fn timeout_secs(self) -> u64 {
        match self {
            Self::Short => 15,
            // 严格大于内部单源 300s 抓取上限，避免服务端提前超时
            Self::Long => 360,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct CapabilitySpec {
    pub method: String,
    pub scope: CapabilityScope,
    pub timeout_class: TimeoutClass,
    pub allow_internal_agent: bool,
    pub summary: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub input_schema: Option<Value>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq, Eq)]
pub struct ClientInfo {
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub version: String,
    #[serde(default)]
    pub agent_depth: u32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RpcRequest {
    pub protocol_version: u32,
    pub id: String,
    pub token: String,
    pub method: String,
    #[serde(default)]
    pub params: Value,
    #[serde(default)]
    pub client: ClientInfo,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct RpcError {
    pub code: String,
    pub message: String,
    pub retryable: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq, Eq)]
pub struct RpcMeta {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub total: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub limit: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub offset: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub truncated: Option<bool>,
}

impl RpcMeta {
    pub fn is_empty(&self) -> bool {
        self.total.is_none()
            && self.limit.is_none()
            && self.offset.is_none()
            && self.truncated.is_none()
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RpcResponse {
    pub ok: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub data: Option<Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub meta: Option<RpcMeta>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<RpcError>,
}

impl RpcResponse {
    pub fn ok(id: impl Into<String>, data: Value, meta: Option<RpcMeta>) -> Self {
        let meta = meta.filter(|m| !m.is_empty());
        Self {
            ok: true,
            id: Some(id.into()),
            data: Some(data),
            meta,
            error: None,
        }
    }

    pub fn err(
        id: Option<String>,
        code: impl Into<String>,
        message: impl Into<String>,
        retryable: bool,
    ) -> Self {
        Self {
            ok: false,
            id,
            data: None,
            meta: None,
            error: Some(RpcError {
                code: code.into(),
                message: message.into(),
                retryable,
            }),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn local_api_mode_defaults_fail_closed() {
        assert_eq!(LocalApiMode::parse_lossy(""), LocalApiMode::Off);
        assert_eq!(LocalApiMode::parse_lossy("unknown"), LocalApiMode::Off);
        assert_eq!(LocalApiMode::parse_lossy("read_only"), LocalApiMode::ReadOnly);
        assert_eq!(LocalApiMode::parse_lossy("read_write"), LocalApiMode::ReadWrite);
        assert!(!LocalApiMode::Off.allows_scope(CapabilityScope::Read));
        assert!(LocalApiMode::ReadOnly.allows_scope(CapabilityScope::Read));
        assert!(!LocalApiMode::ReadOnly.allows_scope(CapabilityScope::Write));
        assert!(LocalApiMode::ReadWrite.allows_scope(CapabilityScope::Write));
    }

    #[test]
    fn rpc_response_envelope_omits_empty_meta() {
        let resp = RpcResponse::ok("1", serde_json::json!({"pong": true}), Some(RpcMeta::default()));
        let serialized = serde_json::to_string(&resp).unwrap();
        assert!(!serialized.contains("\"meta\""));
        assert!(!serialized.contains("\"error\""));

        let err = RpcResponse::err(Some("2".into()), error_codes::PERMISSION_DENIED, "denied", false);
        let serialized = serde_json::to_string(&err).unwrap();
        assert!(serialized.contains("\"ok\":false"));
        assert!(serialized.contains("permission_denied"));
    }
}
