use std::sync::{Arc, RwLock};
use std::time::Duration;

use relwatch_ipc::{error_codes, LocalApiMode, RpcRequest, RpcResponse, MAX_FRAME_BYTES};
use tokio::io::{AsyncBufReadExt, AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt, BufReader};
use tokio::sync::{watch, Semaphore};

use super::guard::authorize_request;
use super::handlers::{dispatch_authorized, write_audit_log, HandlerContext};

const READ_LINE_TIMEOUT: Duration = Duration::from_secs(5);
const WRITE_RESPONSE_TIMEOUT: Duration = Duration::from_secs(10);
const MAX_CONCURRENT_CONNECTIONS: usize = 8;

pub struct ServerRuntime {
    pub token: String,
    pub mode: Arc<RwLock<LocalApiMode>>,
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

    let mode = runtime
        .mode
        .read()
        .map(|g| *g)
        .unwrap_or(LocalApiMode::Off);
    let cap = match authorize_request(&req, &runtime.token, mode) {
        Ok(c) => c,
        Err(resp) => return Some(*resp),
    };

    let req_id = req.id.clone();
    let client_name = req.client.name.clone();
    let timeout = Duration::from_secs(cap.timeout_class.timeout_secs());
    let method_name = cap.method.clone();
    let is_write = cap.scope == relwatch_ipc::CapabilityScope::Write;

    // poll.run 涉及全局轮询锁与 PollCompleted 广播：将其隔离在独立任务中执行，
    // 外层超时仅放弃等待响应而不 drop 业务 future，避免提前释放锁或漏发前端刷新事件。
    if cap.method == "poll.run" {
        let rt = Arc::clone(&runtime);
        let handle = tokio::spawn(async move { dispatch_authorized(&rt.ctx, req, &cap, mode).await });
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
        let fut = dispatch_authorized(&runtime.ctx, req, &cap, mode);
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
pub async fn serve_endpoint(
    endpoint: String,
    runtime: Arc<ServerRuntime>,
    mut shutdown_rx: watch::Receiver<bool>,
    ready_tx: std::sync::mpsc::SyncSender<std::io::Result<()>>,
) -> std::io::Result<()> {
    use tokio::net::windows::named_pipe::ServerOptions;

    let conn_limit = Arc::new(Semaphore::new(MAX_CONCURRENT_CONNECTIONS));
    let mut server = match ServerOptions::new()
        .first_pipe_instance(true)
        .reject_remote_clients(true)
        .max_instances(MAX_CONCURRENT_CONNECTIONS)
        .create(&endpoint)
    {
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
                        // 立即挂起下一个管道实例，避免并发请求撞上 ERROR_PIPE_BUSY 窗口
                        server = match ServerOptions::new()
                            .reject_remote_clients(true)
                            .max_instances(MAX_CONCURRENT_CONNECTIONS)
                            .create(&endpoint)
                        {
                            Ok(next) => next,
                            Err(e) => {
                                log::error!("local_api: 重建 Named Pipe 实例失败: {}", e);
                                break;
                            }
                        };
                        match conn_limit.clone().try_acquire_owned() {
                            Ok(permit) => {
                                let rt = Arc::clone(&runtime);
                                let conn_shutdown = shutdown_rx.clone();
                                tokio::spawn(async move {
                                    let _permit = permit;
                                    handle_stream(connected, rt, conn_shutdown).await;
                                });
                            }
                            Err(_) => {
                                log::warn!("local_api: 并发连接数已达上限({MAX_CONCURRENT_CONNECTIONS})，拒绝新连接");
                                drop(connected);
                            }
                        }
                    }
                    Err(e) => {
                        log::warn!("local_api: Named Pipe accept 失败: {}", e);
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
    ready_tx: std::sync::mpsc::SyncSender<std::io::Result<()>>,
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
