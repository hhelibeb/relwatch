use std::collections::HashSet;
use std::sync::{Arc, Mutex};

use relwatch_ipc::{
    error_codes, CapabilitySpec, LocalApiMode, RpcRequest, RpcResponse, PROTOCOL_VERSION,
};

use super::registry::find_capability;

/// 本地控制面双通道策略：外部 Agent 通道与内置 Agent（pi）通道相互独立。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct LocalApiPolicy {
    pub external: LocalApiMode,
    pub internal: LocalApiMode,
}

impl LocalApiPolicy {
    pub fn any_enabled(self) -> bool {
        self.external.is_enabled() || self.internal.is_enabled()
    }
}

/// 服务端鉴权判定的调用方来源。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CallerOrigin {
    External,
    InternalAgent,
}

impl CallerOrigin {
    pub fn audit_actor(self) -> &'static str {
        match self {
            CallerOrigin::External => "local_api",
            CallerOrigin::InternalAgent => "local_api_internal",
        }
    }
}

#[derive(Debug, Clone)]
pub struct AuthorizedCall {
    pub capability: CapabilitySpec,
    pub origin: CallerOrigin,
    pub effective_mode: LocalApiMode,
    /// 为 true 时按内部/嵌套 Agent 收敛能力清单（仅暴露 `allow_internal_agent = true`）。
    pub restrict_internal_only: bool,
}

/// 常量时间字节比较：防止本地 Token 校验暴露逐字节时序差异。
pub fn constant_time_eq(a: &str, b: &str) -> bool {
    let a_bytes = a.as_bytes();
    let b_bytes = b.as_bytes();
    if a_bytes.len() != b_bytes.len() {
        return false;
    }
    let mut diff = 0u8;
    for (&x, &y) in a_bytes.iter().zip(b_bytes.iter()) {
        diff |= x ^ y;
    }
    diff == 0
}

/// 统一请求鉴权与能力门禁（双通道策略分级）：
/// 协议版本 → 双 Token 通道判定 → 注册表 → 递归防环与各通道读写权限。
///
/// - 命中 `internal_token`：服务端强制绑定 `CallerOrigin::InternalAgent`，按 `policy.internal`
///   与 `allow_internal_agent` 裁决，不受客户端伪造 `agent_depth = 0` 影响。
/// - 命中 `external_token`：保持 `CallerOrigin::External` 并按 `policy.external` 裁决、审计归属
///   外部通道；若客户端声明 `agent_depth > 0`，额外叠加 `allow_internal_agent` 递归防环拦截，
///   避免将外部嵌套调用耦合到内置 Agent 开关或伪造内部审计来源。
pub fn authorize_request_with_policy(
    req: &RpcRequest,
    external_token: &str,
    internal_token: Option<&str>,
    policy: LocalApiPolicy,
) -> Result<AuthorizedCall, Box<RpcResponse>> {
    let req_id = Some(req.id.clone());

    if req.protocol_version != PROTOCOL_VERSION {
        return Err(Box::new(RpcResponse::err(
            req_id,
            error_codes::PROTOCOL_MISMATCH,
            format!(
                "Protocol version mismatch: client={}, server={}",
                req.protocol_version, PROTOCOL_VERSION
            ),
            false,
        )));
    }

    let matched_internal = internal_token.is_some_and(|tok| constant_time_eq(&req.token, tok));
    let matched_external = constant_time_eq(&req.token, external_token);

    let origin = if matched_internal {
        if !policy.internal.is_enabled() {
            return Err(Box::new(RpcResponse::err(
                req_id,
                error_codes::UNAUTHORIZED,
                "Built-in Agent local API access is disabled",
                false,
            )));
        }
        CallerOrigin::InternalAgent
    } else if matched_external {
        if !policy.external.is_enabled() {
            return Err(Box::new(RpcResponse::err(
                req_id,
                error_codes::UNAUTHORIZED,
                "External local API is disabled",
                false,
            )));
        }
        CallerOrigin::External
    } else {
        return Err(Box::new(RpcResponse::err(
            req_id,
            error_codes::UNAUTHORIZED,
            "Invalid local API token",
            false,
        )));
    };

    let Some(cap) = find_capability(&req.method) else {
        return Err(Box::new(RpcResponse::err(
            req_id,
            error_codes::METHOD_NOT_FOUND,
            format!("Unsupported method '{}'", req.method),
            false,
        )));
    };

    let restrict_internal_only = origin == CallerOrigin::InternalAgent || req.client.agent_depth > 0;
    if restrict_internal_only && !cap.allow_internal_agent {
        return Err(Box::new(RpcResponse::err(
            req_id,
            error_codes::RECURSION_BLOCKED,
            format!(
                "Method '{}' is blocked for nested/built-in Agent (depth={})",
                cap.method, req.client.agent_depth
            ),
            false,
        )));
    }

    match origin {
        CallerOrigin::InternalAgent => {
            if !policy.internal.allows_scope(cap.scope) {
                return Err(Box::new(RpcResponse::err(
                    req_id,
                    error_codes::PERMISSION_DENIED,
                    format!(
                        "Built-in Agent local API is in '{}' mode; method '{}' requires {:?} permission",
                        policy.internal.as_str(),
                        cap.method,
                        cap.scope
                    ),
                    false,
                )));
            }
            Ok(AuthorizedCall {
                capability: cap,
                origin,
                effective_mode: policy.internal,
                restrict_internal_only,
            })
        }
        CallerOrigin::External => {
            if !policy.external.allows_scope(cap.scope) {
                return Err(Box::new(RpcResponse::err(
                    req_id,
                    error_codes::PERMISSION_DENIED,
                    format!(
                        "Local API is in '{}' mode; method '{}' requires {:?} permission",
                        policy.external.as_str(),
                        cap.method,
                        cap.scope
                    ),
                    false,
                )));
            }
            Ok(AuthorizedCall {
                capability: cap,
                origin,
                effective_mode: policy.external,
                restrict_internal_only,
            })
        }
    }
}

/// 单通道兼容鉴权入口（供既有单测调用）。
#[cfg(test)]
pub fn authorize_request(
    req: &RpcRequest,
    expected_token: &str,
    mode: LocalApiMode,
) -> Result<CapabilitySpec, Box<RpcResponse>> {
    authorize_request_with_policy(
        req,
        expected_token,
        None,
        LocalApiPolicy {
            external: mode,
            internal: mode,
        },
    )
    .map(|auth| auth.capability)
}

/// 单源检查去重锁：防止并发重复触发同一 `source_id`。
#[derive(Default)]
pub struct SourceCheckLocks {
    in_flight: Mutex<HashSet<i64>>,
}

pub struct SourceCheckGuard {
    locks: Arc<SourceCheckLocks>,
    source_id: i64,
}

impl Drop for SourceCheckGuard {
    fn drop(&mut self) {
        if let Ok(mut guard) = self.locks.in_flight.lock() {
            guard.remove(&self.source_id);
        }
    }
}

impl SourceCheckLocks {
    pub fn try_acquire(self: &Arc<Self>, source_id: i64) -> Option<SourceCheckGuard> {
        let mut guard = self.in_flight.lock().ok()?;
        if !guard.insert(source_id) {
            return None;
        }
        Some(SourceCheckGuard {
            locks: Arc::clone(self),
            source_id,
        })
    }
}

/// 单条版本 AI 翻译去重锁：防止并发请求对同一 `release_id` 重复发起模型调用与计费。
#[derive(Default)]
pub struct ReleaseTranslateLocks {
    in_flight: Mutex<HashSet<i64>>,
}

pub struct ReleaseTranslateGuard {
    locks: Arc<ReleaseTranslateLocks>,
    release_id: i64,
}

impl Drop for ReleaseTranslateGuard {
    fn drop(&mut self) {
        if let Ok(mut guard) = self.locks.in_flight.lock() {
            guard.remove(&self.release_id);
        }
    }
}

impl ReleaseTranslateLocks {
    pub fn try_acquire(self: &Arc<Self>, release_id: i64) -> Option<ReleaseTranslateGuard> {
        let mut guard = self.in_flight.lock().ok()?;
        if !guard.insert(release_id) {
            return None;
        }
        Some(ReleaseTranslateGuard {
            locks: Arc::clone(self),
            release_id,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use relwatch_ipc::ClientInfo;

    fn sample_req(method: &str) -> RpcRequest {
        RpcRequest {
            protocol_version: PROTOCOL_VERSION,
            id: "req-1".into(),
            token: "secret-token".into(),
            method: method.into(),
            params: serde_json::json!({}),
            client: ClientInfo::default(),
        }
    }

    #[test]
    fn authorize_enforces_protocol_token_scope_and_recursion() {
        let mut req = sample_req("releases.list");
        req.protocol_version = 99;
        let err = authorize_request(&req, "secret-token", LocalApiMode::ReadOnly).unwrap_err();
        assert_eq!(err.error.unwrap().code, error_codes::PROTOCOL_MISMATCH);

        let mut req = sample_req("releases.list");
        req.token = "wrong".into();
        let err = authorize_request(&req, "secret-token", LocalApiMode::ReadOnly).unwrap_err();
        assert_eq!(err.error.unwrap().code, error_codes::UNAUTHORIZED);

        let req = sample_req("unknown.op");
        let err = authorize_request(&req, "secret-token", LocalApiMode::ReadWrite).unwrap_err();
        assert_eq!(err.error.unwrap().code, error_codes::METHOD_NOT_FOUND);

        let req = sample_req("releases.mark");
        let err = authorize_request(&req, "secret-token", LocalApiMode::ReadOnly).unwrap_err();
        assert_eq!(err.error.unwrap().code, error_codes::PERMISSION_DENIED);

        let mut req = sample_req("poll.run");
        req.client.agent_depth = 1;
        let err = authorize_request(&req, "secret-token", LocalApiMode::ReadWrite).unwrap_err();
        assert_eq!(err.error.unwrap().code, error_codes::RECURSION_BLOCKED);

        let req = sample_req("releases.list");
        assert!(authorize_request(&req, "secret-token", LocalApiMode::ReadOnly).is_ok());
    }

    #[test]
    fn authorize_with_policy_isolates_external_and_internal_tokens() {
        let policy = LocalApiPolicy {
            external: LocalApiMode::Off,
            internal: LocalApiMode::ReadOnly,
        };

        // 外部关闭时，外部 token 不可用
        let mut ext_req = sample_req("releases.list");
        ext_req.token = "ext-token".into();
        let err =
            authorize_request_with_policy(&ext_req, "ext-token", Some("int-token"), policy)
                .unwrap_err();
        assert_eq!(err.error.unwrap().code, error_codes::UNAUTHORIZED);

        // 内部只读开启时，内部 token 即使伪造 agent_depth=0 也被强制锁定为 InternalAgent
        let mut int_read = sample_req("releases.list");
        int_read.token = "int-token".into();
        int_read.client.agent_depth = 0;
        let auth =
            authorize_request_with_policy(&int_read, "ext-token", Some("int-token"), policy)
                .unwrap();
        assert_eq!(auth.origin, CallerOrigin::InternalAgent);
        assert_eq!(auth.effective_mode, LocalApiMode::ReadOnly);

        // 内部只读禁止安全写
        let mut int_mark = sample_req("releases.mark");
        int_mark.token = "int-token".into();
        let err =
            authorize_request_with_policy(&int_mark, "ext-token", Some("int-token"), policy)
                .unwrap_err();
        assert_eq!(err.error.unwrap().code, error_codes::PERMISSION_DENIED);

        // 内部读写允许安全写（releases.mark/flag/translate），但高危方法始终 RECURSION_BLOCKED
        let rw_policy = LocalApiPolicy {
            external: LocalApiMode::Off,
            internal: LocalApiMode::ReadWrite,
        };
        let auth =
            authorize_request_with_policy(&int_mark, "ext-token", Some("int-token"), rw_policy)
                .unwrap();
        assert_eq!(auth.origin, CallerOrigin::InternalAgent);
        assert_eq!(auth.effective_mode, LocalApiMode::ReadWrite);

        for blocked in ["poll.run", "sources.add", "sources.update", "automation.create"] {
            let mut req = sample_req(blocked);
            req.token = "int-token".into();
            req.client.agent_depth = 0; // 即使伪造 0 也无法绕过
            let err = authorize_request_with_policy(&req, "ext-token", Some("int-token"), rw_policy)
                .unwrap_err();
            assert_eq!(
                err.error.unwrap().code,
                error_codes::RECURSION_BLOCKED,
                "expected RECURSION_BLOCKED for {blocked}"
            );
        }

        // 外部开启 ReadWrite 但内部关闭时，外部嵌套调用（ext-token + depth=1）仍按外部策略裁剪：
        // 允许安全写且审计保持 External，同时阻断 poll.run 等递归高危方法。
        let ext_only = LocalApiPolicy {
            external: LocalApiMode::ReadWrite,
            internal: LocalApiMode::Off,
        };
        let mut nested_ext_mark = sample_req("releases.mark");
        nested_ext_mark.token = "ext-token".into();
        nested_ext_mark.client.agent_depth = 1;
        let auth = authorize_request_with_policy(
            &nested_ext_mark,
            "ext-token",
            Some("int-token"),
            ext_only,
        )
        .unwrap();
        assert_eq!(auth.origin, CallerOrigin::External);
        assert_eq!(auth.effective_mode, LocalApiMode::ReadWrite);
        assert!(auth.restrict_internal_only);

        let mut nested_ext_poll = sample_req("poll.run");
        nested_ext_poll.token = "ext-token".into();
        nested_ext_poll.client.agent_depth = 1;
        let err = authorize_request_with_policy(
            &nested_ext_poll,
            "ext-token",
            Some("int-token"),
            ext_only,
        )
        .unwrap_err();
        assert_eq!(err.error.unwrap().code, error_codes::RECURSION_BLOCKED);
    }

    #[test]
    fn source_check_locks_dedup_and_release_on_drop() {
        let locks = Arc::new(SourceCheckLocks::default());
        let g1 = locks.try_acquire(7).expect("first lock succeeds");
        assert!(locks.try_acquire(7).is_none());
        assert!(locks.try_acquire(8).is_some());
        drop(g1);
        assert!(locks.try_acquire(7).is_some());
    }
}
