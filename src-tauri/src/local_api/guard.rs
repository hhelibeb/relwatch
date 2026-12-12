use std::collections::HashSet;
use std::sync::{Arc, Mutex};

use relwatch_ipc::{
    error_codes, CapabilitySpec, LocalApiMode, RpcRequest, RpcResponse, PROTOCOL_VERSION,
};

use super::registry::find_capability;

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

/// 统一请求鉴权与能力门禁：协议版本 → Token → 注册表 → 读写权限 → 内部防递归。
pub fn authorize_request(
    req: &RpcRequest,
    expected_token: &str,
    mode: LocalApiMode,
) -> Result<CapabilitySpec, Box<RpcResponse>> {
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

    if !constant_time_eq(&req.token, expected_token) {
        return Err(Box::new(RpcResponse::err(
            req_id,
            error_codes::UNAUTHORIZED,
            "Invalid local API token",
            false,
        )));
    }

    let Some(cap) = find_capability(&req.method) else {
        return Err(Box::new(RpcResponse::err(
            req_id,
            error_codes::METHOD_NOT_FOUND,
            format!("Unsupported method '{}'", req.method),
            false,
        )));
    };

    if !mode.allows_scope(cap.scope) {
        return Err(Box::new(RpcResponse::err(
            req_id,
            error_codes::PERMISSION_DENIED,
            format!(
                "Local API is in '{}' mode; method '{}' requires {:?} permission",
                mode.as_str(),
                cap.method,
                cap.scope
            ),
            false,
        )));
    }

    // 防误触发护栏：阻止内置 Agent 间接递归触发写源或轮询。
    // 注意：该字段依赖客户端透传 RELWATCH_AGENT_DEPTH，不作为对抗同用户 shell 权限的强安全隔离边界。
    if req.client.agent_depth > 0 && !cap.allow_internal_agent {
        return Err(Box::new(RpcResponse::err(
            req_id,
            error_codes::RECURSION_BLOCKED,
            format!(
                "Method '{}' is blocked for nested agent depth {}",
                cap.method, req.client.agent_depth
            ),
            false,
        )));
    }

    Ok(cap)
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
    fn source_check_locks_dedup_and_release_on_drop() {
        let locks = Arc::new(SourceCheckLocks::default());
        let g1 = locks.try_acquire(7).expect("first lock succeeds");
        assert!(locks.try_acquire(7).is_none());
        assert!(locks.try_acquire(8).is_some());
        drop(g1);
        assert!(locks.try_acquire(7).is_some());
    }
}
