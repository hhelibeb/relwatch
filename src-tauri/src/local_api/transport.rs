use std::sync::{Arc, RwLock};
use std::time::Duration;

use relwatch_ipc::{error_codes, RpcRequest, RpcResponse, MAX_FRAME_BYTES};
use tokio::io::{AsyncBufReadExt, AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt, BufReader};
use tokio::sync::{watch, Semaphore};

use super::guard::{authorize_request_with_policy, LocalApiPolicy};
use super::handlers::{dispatch_authorized, write_audit_log, HandlerContext};

const READ_LINE_TIMEOUT: Duration = Duration::from_secs(5);
const WRITE_RESPONSE_TIMEOUT: Duration = Duration::from_secs(10);
const ACCEPT_ERROR_BACKOFF: Duration = Duration::from_millis(50);
pub(crate) const MAX_CONCURRENT_CONNECTIONS: usize = 8;
// Windows CreateNamedPipeW 的 nMaxInstances 包含「已连接 + 监听中」的全部实例，
// 设为允许上限 254 并由 Semaphore(MAX_CONCURRENT_CONNECTIONS) 精确限流，
// 避免并发达到上限时创建下一个监听实例撞上 ERROR_PIPE_BUSY (231)。
#[cfg(windows)]
const NAMED_PIPE_MAX_INSTANCES: usize = 254;

#[derive(Debug, Clone, Default)]
pub struct LocalApiAuthState {
    pub policy: LocalApiPolicy,
    pub external_token: String,
    pub internal_token: String,
}

pub struct ServerRuntime {
    pub auth_state: Arc<RwLock<LocalApiAuthState>>,
    pub ctx: Arc<HandlerContext>,
}

/// 读取单行 JSON 请求帧并执行鉴权、超时保护、停机取消、业务分发与单行 JSON 写回。
pub async fn handle_stream<S>(
    stream: S,
    runtime: Arc<ServerRuntime>,
    mut shutdown_rx: watch::Receiver<bool>,
) where
    S: AsyncRead + AsyncWrite + Unpin,
{
    let (reader, mut writer) = tokio::io::split(stream);
    // 多预留 2 字节给 `\r\n` 换行符，避免恰好等于 MAX_FRAME_BYTES 的合法请求被误判超限
    let mut limited = BufReader::new(reader.take((MAX_FRAME_BYTES + 3) as u64));
    let mut line = String::new();

    let read_res = tokio::select! {
        res = tokio::time::timeout(READ_LINE_TIMEOUT, limited.read_line(&mut line)) => res,
        changed = shutdown_rx.changed() => {
            if changed.is_err() || *shutdown_rx.borrow() {
                return;
            }
            tokio::time::timeout(READ_LINE_TIMEOUT, limited.read_line(&mut line)).await
        }
    };
    let resp = match read_res {
        Err(_) => RpcResponse::err(None, error_codes::TIMEOUT, "Request read timeout", true),
        Ok(Err(e)) => RpcResponse::err(
            None,
            error_codes::BAD_REQUEST,
            format!("Failed to read request: {e}"),
            false,
        ),
        Ok(Ok(0)) => return,
        Ok(Ok(_)) if line.trim_end_matches(['\r', '\n']).len() > MAX_FRAME_BYTES => RpcResponse::err(
            None,
            error_codes::FRAME_TOO_LARGE,
            format!("Request exceeds {MAX_FRAME_BYTES} bytes limit"),
            false,
        ),
        Ok(Ok(_)) => {
            if *shutdown_rx.borrow() {
                return;
            }
            match process_raw_line(line.trim(), runtime, shutdown_rx).await {
                Some(resp) => resp,
                None => return,
            }
        }
    };

    let serialized = match serde_json::to_string(&resp) {
        Ok(s) if s.len() <= MAX_FRAME_BYTES => Ok(s),
        Ok(_) => serde_json::to_string(&RpcResponse::err(
            resp.id.clone(),
            error_codes::FRAME_TOO_LARGE,
            format!(
                "Response exceeded {MAX_FRAME_BYTES} bytes limit; try a smaller --limit or --max-chars"
            ),
            false,
        )),
        Err(e) => Err(e),
    };

    if let Ok(mut payload) = serialized {
        payload.push('\n');
        let _ = tokio::time::timeout(WRITE_RESPONSE_TIMEOUT, async {
            let _ = writer.write_all(payload.as_bytes()).await;
            let _ = writer.flush().await;
        })
        .await;
    }
}

fn is_retryable_on_timeout(method: &str) -> bool {
    !matches!(method, "automation.create" | "sources.add")
}

async fn process_raw_line(
    raw: &str,
    runtime: Arc<ServerRuntime>,
    mut shutdown_rx: watch::Receiver<bool>,
) -> Option<RpcResponse> {
    if raw.is_empty() {
        return Some(RpcResponse::err(
            None,
            error_codes::BAD_REQUEST,
            "Empty request",
            false,
        ));
    }
    let req: RpcRequest = match serde_json::from_str(raw) {
        Ok(r) => r,
        Err(e) => {
            return Some(RpcResponse::err(
                None,
                error_codes::BAD_REQUEST,
                format!("Invalid JSON request: {e}"),
                false,
            ));
        }
    };

    let auth_state = runtime
        .auth_state
        .read()
        .map(|g| g.clone())
        .unwrap_or_default();
    let auth = match authorize_request_with_policy(
        &req,
        &auth_state.external_token,
        Some(&auth_state.internal_token),
        auth_state.policy,
    ) {
        Ok(c) => c,
        Err(resp) => return Some(*resp),
    };

    let req_id = req.id.clone();
    let client_name = req.client.name.clone();
    let timeout = Duration::from_secs(auth.capability.timeout_class.timeout_secs());
    let method_name = auth.capability.method.clone();
    let is_write = auth.capability.scope == relwatch_ipc::CapabilityScope::Write;
    let origin = auth.origin;

    // poll.run 涉及全局轮询锁与 PollCompleted 广播：将其隔离在独立任务中执行，
    // 外层超时仅放弃等待响应而不 drop 业务 future，避免提前释放锁或漏发前端刷新事件。
    if auth.capability.method == "poll.run" {
        let rt = Arc::clone(&runtime);
        let handle = tokio::spawn(async move { dispatch_authorized(&rt.ctx, req, &auth).await });
        let resp = match tokio::time::timeout(timeout, handle).await {
            Ok(Ok(resp)) => resp,
            Ok(Err(e)) => RpcResponse::err(
                Some(req_id),
                error_codes::INTERNAL_ERROR,
                format!("Method '{method_name}' panicked: {e}"),
                false,
            ),
            Err(_) => {
                write_audit_log(
                    &runtime.ctx,
                    origin,
                    &client_name,
                    &method_name,
                    false,
                    Some(error_codes::TIMEOUT),
                )
                .await;
                RpcResponse::err(
                    Some(req_id),
                    error_codes::TIMEOUT,
                    format!(
                        "Method '{method_name}' timed out after {}s (poll continues in background)",
                        timeout.as_secs()
                    ),
                    true,
                )
            }
        };
        Some(resp)
    } else {
        // 停机或切换为 Off（如导入备份重置控制面）时立即取消在途任务，防止旧译文等长写入落到新状态。
        let fut = dispatch_authorized(&runtime.ctx, req, &auth);
        tokio::select! {
            changed = shutdown_rx.changed() => {
                if changed.is_err() || *shutdown_rx.borrow() {
                    return None;
                }
                None
            }
            res = tokio::time::timeout(timeout, fut) => {
                match res {
                    Ok(resp) => Some(resp),
                    Err(_) => {
                        if is_write {
                            write_audit_log(
                                &runtime.ctx,
                                origin,
                                &client_name,
                                &method_name,
                                false,
                                Some(error_codes::TIMEOUT),
                            )
                            .await;
                        }
                        Some(RpcResponse::err(
                            Some(req_id),
                            error_codes::TIMEOUT,
                            format!(
                                "Method '{method_name}' timed out after {}s",
                                timeout.as_secs()
                            ),
                            is_retryable_on_timeout(&method_name),
                        ))
                    }
                }
            }
        }
    }
}

#[cfg(windows)]
struct OwnedSecurityDescriptor {
    raw: windows::Win32::Security::PSECURITY_DESCRIPTOR,
}

// ConvertStringSecurityDescriptorToSecurityDescriptorW 返回只读自相对安全描述符缓冲区，
// 生命周期内不修改内容，仅在 CreateNamedPipeW 中读取并在 Drop 时 LocalFree 释放，可安全跨线程转移。
#[cfg(windows)]
unsafe impl Send for OwnedSecurityDescriptor {}
#[cfg(windows)]
unsafe impl Sync for OwnedSecurityDescriptor {}

#[cfg(windows)]
impl Drop for OwnedSecurityDescriptor {
    fn drop(&mut self) {
        if !self.raw.0.is_null() {
            unsafe {
                let _ = windows::Win32::Foundation::LocalFree(Some(
                    windows::Win32::Foundation::HLOCAL(self.raw.0),
                ));
            }
        }
    }
}

/// 构造仅授予当前进程用户 SID 完全访问权限的受保护 DACL（`D:P(A;;GA;;;<SID>)`），
/// 防止多用户 Windows 机器上其他本地用户打开命名管道并占满连接槽。
#[cfg(windows)]
fn build_current_user_pipe_sd() -> std::io::Result<OwnedSecurityDescriptor> {
    use windows::core::{PCWSTR, PWSTR};
    use windows::Win32::Foundation::{CloseHandle, LocalFree, HANDLE, HLOCAL};
    use windows::Win32::Security::Authorization::{
        ConvertSidToStringSidW, ConvertStringSecurityDescriptorToSecurityDescriptorW,
        SDDL_REVISION_1,
    };
    use windows::Win32::Security::{
        GetTokenInformation, TokenUser, PSECURITY_DESCRIPTOR, TOKEN_QUERY, TOKEN_USER,
    };
    use windows::Win32::System::Threading::{GetCurrentProcess, OpenProcessToken};

    struct HandleGuard(HANDLE);
    impl Drop for HandleGuard {
        fn drop(&mut self) {
            unsafe {
                let _ = CloseHandle(self.0);
            }
        }
    }

    struct LocalStrGuard(PWSTR);
    impl Drop for LocalStrGuard {
        fn drop(&mut self) {
            if !self.0.is_null() {
                unsafe {
                    let _ = LocalFree(Some(HLOCAL(self.0 .0 as *mut _)));
                }
            }
        }
    }

    let mut token = HANDLE::default();
    unsafe { OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token) }
        .map_err(|e| std::io::Error::other(format!("OpenProcessToken failed: {e}")))?;
    let _token_guard = HandleGuard(token);

    let mut needed = 0u32;
    let _ = unsafe { GetTokenInformation(token, TokenUser, None, 0, &mut needed) };
    if needed == 0 {
        return Err(std::io::Error::other(
            "GetTokenInformation returned empty buffer size",
        ));
    }

    let mut buf = vec![0u8; needed as usize];
    unsafe {
        GetTokenInformation(
            token,
            TokenUser,
            Some(buf.as_mut_ptr().cast()),
            needed,
            &mut needed,
        )
    }
    .map_err(|e| std::io::Error::other(format!("GetTokenInformation failed: {e}")))?;

    let token_user = unsafe { &*(buf.as_ptr() as *const TOKEN_USER) };
    let mut sid_pwstr = PWSTR::null();
    unsafe { ConvertSidToStringSidW(token_user.User.Sid, &mut sid_pwstr) }
        .map_err(|e| std::io::Error::other(format!("ConvertSidToStringSidW failed: {e}")))?;
    let _sid_guard = LocalStrGuard(sid_pwstr);
    let sid_str = unsafe { sid_pwstr.to_string() }
        .map_err(|e| std::io::Error::other(format!("Invalid UTF-16 SID string: {e}")))?;

    let sddl_utf16: Vec<u16> = format!("D:P(A;;GA;;;{sid_str})\0").encode_utf16().collect();
    let mut sd = PSECURITY_DESCRIPTOR::default();
    unsafe {
        ConvertStringSecurityDescriptorToSecurityDescriptorW(
            PCWSTR(sddl_utf16.as_ptr()),
            SDDL_REVISION_1,
            &mut sd,
            None,
        )
    }
    .map_err(|e| {
        std::io::Error::other(format!(
            "ConvertStringSecurityDescriptorToSecurityDescriptorW failed: {e}"
        ))
    })?;

    Ok(OwnedSecurityDescriptor { raw: sd })
}

#[cfg(windows)]
fn create_named_pipe_instance(
    endpoint: &str,
    first_instance: bool,
    sd: &OwnedSecurityDescriptor,
) -> std::io::Result<tokio::net::windows::named_pipe::NamedPipeServer> {
    use tokio::net::windows::named_pipe::ServerOptions;
    use windows::Win32::Security::SECURITY_ATTRIBUTES;

    let mut opts = ServerOptions::new();
    opts.first_pipe_instance(first_instance)
        .reject_remote_clients(true)
        .max_instances(NAMED_PIPE_MAX_INSTANCES);

    let mut sa = SECURITY_ATTRIBUTES {
        nLength: std::mem::size_of::<SECURITY_ATTRIBUTES>() as u32,
        lpSecurityDescriptor: sd.raw.0,
        bInheritHandle: false.into(),
    };

    unsafe { opts.create_with_security_attributes_raw(endpoint, (&mut sa as *mut SECURITY_ATTRIBUTES).cast()) }
}

/// accept 异常后的可取消短暂退避：防止损坏句柄或 EMFILE 触发紧循环，同时不阻塞停机信号。
/// 返回 `true` 表示已收到停机信号（或通道关闭），调用方应立即退出 accept 循环。
async fn wait_accept_backoff(shutdown_rx: &mut watch::Receiver<bool>) -> bool {
    if *shutdown_rx.borrow() {
        return true;
    }
    tokio::select! {
        changed = shutdown_rx.changed() => changed.is_err() || *shutdown_rx.borrow(),
        _ = tokio::time::sleep(ACCEPT_ERROR_BACKOFF) => *shutdown_rx.borrow(),
    }
}

#[cfg(windows)]
pub async fn serve_endpoint(
    endpoint: String,
    runtime: Arc<ServerRuntime>,
    mut shutdown_rx: watch::Receiver<bool>,
    ready_tx: tokio::sync::oneshot::Sender<std::io::Result<()>>,
) -> std::io::Result<()> {
    let conn_limit = Arc::new(Semaphore::new(MAX_CONCURRENT_CONNECTIONS));
    let pipe_sd = match build_current_user_pipe_sd() {
        Ok(sd) => sd,
        Err(e) => {
            let _ = ready_tx.send(Err(std::io::Error::new(e.kind(), e.to_string())));
            return Err(e);
        }
    };
    let mut server = match create_named_pipe_instance(&endpoint, true, &pipe_sd) {
        Ok(s) => {
            let _ = ready_tx.send(Ok(()));
            s
        }
        Err(e) => {
            let _ = ready_tx.send(Err(std::io::Error::new(e.kind(), e.to_string())));
            return Err(e);
        }
    };

    loop {
        tokio::select! {
            changed = shutdown_rx.changed() => {
                if changed.is_err() || *shutdown_rx.borrow() {
                    break;
                }
            }
            conn = server.connect() => {
                match conn {
                    Ok(()) => {
                        let connected = server;
                        let permit = conn_limit.clone().try_acquire_owned();
                        if permit.is_err() {
                            log::warn!("local_api: 并发连接数已达上限({MAX_CONCURRENT_CONNECTIONS})，拒绝新连接");
                            drop(connected);
                            server = match create_named_pipe_instance(&endpoint, false, &pipe_sd) {
                                Ok(next) => next,
                                Err(e) => {
                                    log::error!("local_api: 重建 Named Pipe 实例失败: {}", e);
                                    return Err(e);
                                }
                            };
                            continue;
                        }
                        // 立即挂起下一个管道实例，避免并发请求撞上 ERROR_PIPE_BUSY 窗口
                        server = match create_named_pipe_instance(&endpoint, false, &pipe_sd) {
                            Ok(next) => next,
                            Err(e) => {
                                log::error!("local_api: 重建 Named Pipe 实例失败: {}", e);
                                return Err(e);
                            }
                        };
                        if let Ok(permit) = permit {
                            let rt = Arc::clone(&runtime);
                            let conn_shutdown = shutdown_rx.clone();
                            tokio::spawn(async move {
                                let _permit = permit;
                                handle_stream(connected, rt, conn_shutdown).await;
                            });
                        }
                    }
                    Err(e) => {
                        log::warn!("local_api: Named Pipe accept 失败: {}", e);
                        if wait_accept_backoff(&mut shutdown_rx).await {
                            break;
                        }
                        // 重建 Named Pipe 实例，防止已断开或异常态句柄在下次 connect() 持续报错引发忙等；
                        // 先创建新实例再替换旧句柄以消除空窗，若失败再释放旧句柄兜底重试一次。
                        match create_named_pipe_instance(&endpoint, false, &pipe_sd) {
                            Ok(next) => server = next,
                            Err(first_err) => {
                                drop(server);
                                server = match create_named_pipe_instance(&endpoint, false, &pipe_sd)
                                {
                                    Ok(next) => next,
                                    Err(retry_err) => {
                                        log::error!(
                                            "local_api: accept 异常后重建 Named Pipe 实例失败: {first_err}; 释放旧实例重试仍失败: {retry_err}"
                                        );
                                        return Err(retry_err);
                                    }
                                };
                            }
                        }
                    }
                }
            }
        }
    }
    Ok(())
}

#[cfg(unix)]
pub async fn serve_endpoint(
    endpoint: String,
    runtime: Arc<ServerRuntime>,
    mut shutdown_rx: watch::Receiver<bool>,
    ready_tx: tokio::sync::oneshot::Sender<std::io::Result<()>>,
    exclusive_socket_dir: bool,
) -> std::io::Result<()> {
    use std::os::unix::fs::{DirBuilderExt, PermissionsExt};
    use tokio::net::UnixListener;

    let path = std::path::PathBuf::from(&endpoint);
    let bind_res = (|| -> std::io::Result<UnixListener> {
        if let Some(parent) = path.parent() {
            if exclusive_socket_dir {
                // 回落到临时目录时原子创建 0700 独享子目录，既防多用户抢占又消除 bind 前后权限窗口
                std::fs::DirBuilder::new().mode(0o700).create(parent)?;
            } else {
                std::fs::DirBuilder::new()
                    .recursive(true)
                    .mode(0o700)
                    .create(parent)?;
                let _ = std::fs::set_permissions(parent, std::fs::Permissions::from_mode(0o700));
            }
        }
        let _ = std::fs::remove_file(&path);
        let listener = UnixListener::bind(&path)?;
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600))?;
        Ok(listener)
    })();

    let listener = match bind_res {
        Ok(l) => {
            let _ = ready_tx.send(Ok(()));
            l
        }
        Err(e) => {
            let _ = ready_tx.send(Err(std::io::Error::new(e.kind(), e.to_string())));
            return Err(e);
        }
    };

    let conn_limit = Arc::new(Semaphore::new(MAX_CONCURRENT_CONNECTIONS));

    loop {
        tokio::select! {
            changed = shutdown_rx.changed() => {
                if changed.is_err() || *shutdown_rx.borrow() {
                    break;
                }
            }
            accepted = listener.accept() => {
                match accepted {
                    Ok((stream, _)) => {
                        match conn_limit.clone().try_acquire_owned() {
                            Ok(permit) => {
                                let rt = Arc::clone(&runtime);
                                let conn_shutdown = shutdown_rx.clone();
                                tokio::spawn(async move {
                                    let _permit = permit;
                                    handle_stream(stream, rt, conn_shutdown).await;
                                });
                            }
                            Err(_) => {
                                log::warn!("local_api: 并发连接数已达上限({MAX_CONCURRENT_CONNECTIONS})，拒绝新连接");
                                drop(stream);
                            }
                        }
                    }
                    Err(e) => {
                        log::warn!("local_api: Unix socket accept 失败: {}", e);
                        if wait_accept_backoff(&mut shutdown_rx).await {
                            break;
                        }
                    }
                }
            }
        }
    }

    let _ = std::fs::remove_file(&path);
    if exclusive_socket_dir {
        if let Some(parent) = path.parent() {
            let _ = std::fs::remove_dir(parent);
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn wait_accept_backoff_returns_false_after_delay_and_cancels_on_shutdown() {
        let (tx, mut rx) = watch::channel(false);
        let t0 = std::time::Instant::now();
        assert!(!wait_accept_backoff(&mut rx).await);
        assert!(t0.elapsed() >= Duration::from_millis(30));

        // 退避期间收到停机信号应立即返回 true
        let tx_clone = tx.clone();
        let waiter = tokio::spawn(async move {
            let mut rx_inner = rx;
            wait_accept_backoff(&mut rx_inner).await
        });
        let _ = tx_clone.send(true);
        assert!(waiter.await.unwrap());

        // 停机状态已置位时立即返回 true，不额外等待
        let mut rx_already = tx.subscribe();
        let t1 = std::time::Instant::now();
        assert!(wait_accept_backoff(&mut rx_already).await);
        assert!(t1.elapsed() < Duration::from_millis(20));
    }
}
