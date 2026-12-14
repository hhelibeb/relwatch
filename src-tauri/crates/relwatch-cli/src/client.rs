use std::io::{BufRead, BufReader, Read, Write};
use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use relwatch_ipc::{
    error_codes, read_discovery, ClientInfo, DiscoveryInfo, RpcRequest, RpcResponse, TimeoutClass,
    TransportKind, MAX_FRAME_BYTES, PROTOCOL_VERSION,
};
use serde_json::Value;

const CLIENT_TIMEOUT_MARGIN_SECS: u64 = 10;
static REQ_SEQ: AtomicU64 = AtomicU64::new(1);

/// 按命令耗时类别设置客户端读超时（比服务端超时多留 10s 余量），
/// 避免短命令在服务端无响应时干等 6 分钟；`system.ping` 为纯内存探活，使用 3s 短超时。
fn read_timeout_for_method(method: &str) -> Duration {
    if method == "system.ping" {
        return Duration::from_secs(3);
    }
    let class = match method {
        "sources.add" | "poll.run" | "releases.translate" => TimeoutClass::Long,
        _ => TimeoutClass::Short,
    };
    Duration::from_secs(class.timeout_secs() + CLIENT_TIMEOUT_MARGIN_SECS)
}

pub fn exit_code_for_response(resp: &RpcResponse) -> i32 {
    if resp.ok {
        return 0;
    }
    match resp.error.as_ref().map(|e| e.code.as_str()) {
        Some(error_codes::APP_NOT_RUNNING | error_codes::STALE_IPC) => 2,
        Some(error_codes::PROTOCOL_MISMATCH) => 3,
        Some(
            error_codes::UNAUTHORIZED
            | error_codes::PERMISSION_DENIED
            | error_codes::RECURSION_BLOCKED,
        ) => 4,
        Some(error_codes::ALREADY_RUNNING | error_codes::TIMEOUT) => 5,
        _ => 1,
    }
}

pub fn call_rpc(
    discovery_path: &Path,
    method: &str,
    params: Value,
    client_name: &str,
) -> RpcResponse {
    let info = match read_discovery(discovery_path) {
        Ok(i) => i,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            return RpcResponse::err(
                None,
                error_codes::APP_NOT_RUNNING,
                format!(
                    "RelWatch local API discovery file not found at '{}'. Ensure RelWatch is running and Local Control API is enabled in Settings.",
                    discovery_path.display()
                ),
                true,
            );
        }
        Err(e) => {
            return RpcResponse::err(
                None,
                error_codes::STALE_IPC,
                format!(
                    "Failed to parse discovery file '{}': {e}",
                    discovery_path.display()
                ),
                false,
            );
        }
    };

    if info.protocol_version != PROTOCOL_VERSION {
        return RpcResponse::err(
            None,
            error_codes::PROTOCOL_MISMATCH,
            format!(
                "Protocol version mismatch: cli={}, app={} (app_version={}). Please update relwatch-cli.",
                PROTOCOL_VERSION, info.protocol_version, info.app_version
            ),
            false,
        );
    }

    let agent_depth = std::env::var("RELWATCH_AGENT_DEPTH")
        .ok()
        .and_then(|v| v.trim().parse::<u32>().ok())
        .unwrap_or(0);

    let seq = REQ_SEQ.fetch_add(1, Ordering::Relaxed);
    let req = RpcRequest {
        protocol_version: PROTOCOL_VERSION,
        id: format!("cli-{}-{seq}", std::process::id()),
        token: info.token.clone(),
        method: method.to_string(),
        params,
        client: ClientInfo {
            name: client_name.to_string(),
            version: env!("CARGO_PKG_VERSION").to_string(),
            agent_depth,
        },
    };

    send_request(&info, &req)
}

fn send_request(info: &DiscoveryInfo, req: &RpcRequest) -> RpcResponse {
    let mut payload = match serde_json::to_string(req) {
        Ok(s) => s,
        Err(e) => {
            return RpcResponse::err(
                Some(req.id.clone()),
                error_codes::BAD_REQUEST,
                format!("Failed to serialize request: {e}"),
                false,
            )
        }
    };
    payload.push('\n');

    let timeout = read_timeout_for_method(&req.method);

    #[cfg(windows)]
    {
        if info.transport != TransportKind::NamedPipe {
            return RpcResponse::err(
                Some(req.id.clone()),
                error_codes::STALE_IPC,
                format!("Unsupported transport {:?} on Windows", info.transport),
                false,
            );
        }
        send_via_named_pipe(info, &req.id, payload.as_bytes(), timeout)
    }

    #[cfg(unix)]
    {
        if info.transport != TransportKind::UnixSocket {
            return RpcResponse::err(
                Some(req.id.clone()),
                error_codes::STALE_IPC,
                format!("Unsupported transport {:?} on Unix", info.transport),
                false,
            );
        }
        send_via_unix_socket(info, &req.id, payload.as_bytes(), timeout)
    }
}

#[cfg(windows)]
#[link(name = "kernel32")]
extern "system" {
    fn CancelIoEx(h_file: *mut std::ffi::c_void, lp_overlapped: *mut std::ffi::c_void) -> i32;
}

#[cfg(windows)]
struct SharedFileReader(std::sync::Arc<std::fs::File>);

#[cfg(windows)]
impl Read for SharedFileReader {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        (&*self.0).read(buf)
    }
}

#[cfg(windows)]
fn send_via_named_pipe(
    info: &DiscoveryInfo,
    req_id: &str,
    payload: &[u8],
    timeout: Duration,
) -> RpcResponse {
    use std::os::windows::io::AsRawHandle;
    use std::sync::Arc;

    const ERROR_PIPE_BUSY: i32 = 231;
    let mut attempts = 0u8;
    let file = loop {
        match std::fs::OpenOptions::new()
            .read(true)
            .write(true)
            .open(&info.endpoint)
        {
            Ok(f) => break f,
            Err(e) if e.raw_os_error() == Some(ERROR_PIPE_BUSY) && attempts < 20 => {
                attempts += 1;
                std::thread::sleep(Duration::from_millis(50));
            }
            Err(e) if e.raw_os_error() == Some(ERROR_PIPE_BUSY) => {
                return RpcResponse::err(
                    Some(req_id.to_string()),
                    error_codes::TIMEOUT,
                    format!(
                        "RelWatch local API pipe '{}' is busy (concurrent connection limit reached)",
                        info.endpoint
                    ),
                    true,
                );
            }
            Err(e) if e.kind() == std::io::ErrorKind::PermissionDenied => {
                return RpcResponse::err(
                    Some(req_id.to_string()),
                    error_codes::PERMISSION_DENIED,
                    format!(
                        "Access denied opening RelWatch pipe '{}' (pid {}): {e}. The local API pipe only allows the same Windows user account that runs RelWatch.",
                        info.endpoint, info.pid
                    ),
                    false,
                );
            }
            Err(e) => {
                return RpcResponse::err(
                    Some(req_id.to_string()),
                    error_codes::STALE_IPC,
                    format!(
                        "Cannot connect to RelWatch pipe '{}' (pid {}): {e}. RelWatch may have exited or disabled the local API.",
                        info.endpoint, info.pid
                    ),
                    true,
                );
            }
        }
    };

    let file = Arc::new(file);
    if let Err(e) = (&*file).write_all(payload).and_then(|_| (&*file).flush()) {
        return RpcResponse::err(
            Some(req_id.to_string()),
            error_codes::INTERNAL_ERROR,
            format!("Failed to write IPC request: {e}"),
            true,
        );
    }

    // 通过 Arc<File> 保证主线程调用 CancelIoEx 时句柄仍有效；
    // 超时后仅在 CancelIoEx 生效且读线程短时退出时才 join，绝不无界阻塞常驻 MCP 进程。
    let req_id_owned = req_id.to_string();
    let reader_file = Arc::clone(&file);
    let (tx, rx) = std::sync::mpsc::channel();
    let join_handle = std::thread::spawn(move || {
        let resp = read_response_line(SharedFileReader(reader_file), &req_id_owned);
        let _ = tx.send(resp);
    });
    match rx.recv_timeout(timeout) {
        Ok(resp) => {
            let _ = join_handle.join();
            resp
        }
        Err(_) => {
            let cancelled = unsafe { CancelIoEx(file.as_raw_handle(), std::ptr::null_mut()) != 0 };
            if cancelled && rx.recv_timeout(Duration::from_millis(200)).is_ok() {
                let _ = join_handle.join();
            }
            RpcResponse::err(
                Some(req_id.to_string()),
                error_codes::TIMEOUT,
                format!(
                    "Timed out waiting for RelWatch response after {}s",
                    timeout.as_secs()
                ),
                true,
            )
        }
    }
}

#[cfg(unix)]
fn send_via_unix_socket(
    info: &DiscoveryInfo,
    req_id: &str,
    payload: &[u8],
    timeout: Duration,
) -> RpcResponse {
    use std::os::unix::net::UnixStream;

    let mut stream = match UnixStream::connect(&info.endpoint) {
        Ok(s) => s,
        Err(e) => {
            return RpcResponse::err(
                Some(req_id.to_string()),
                error_codes::STALE_IPC,
                format!(
                    "Cannot connect to RelWatch socket '{}' (pid {}): {e}. RelWatch may have exited or disabled the local API.",
                    info.endpoint, info.pid
                ),
                true,
            );
        }
    };
    let _ = stream.set_read_timeout(Some(timeout));
    let _ = stream.set_write_timeout(Some(Duration::from_secs(15)));

    if let Err(e) = stream.write_all(payload).and_then(|_| stream.flush()) {
        return RpcResponse::err(
            Some(req_id.to_string()),
            error_codes::INTERNAL_ERROR,
            format!("Failed to write IPC request: {e}"),
            true,
        );
    }

    read_response_line(stream, req_id)
}

fn read_response_line<R: Read>(reader: R, req_id: &str) -> RpcResponse {
    let mut limited = BufReader::new(reader.take((MAX_FRAME_BYTES + 3) as u64));
    let mut line = String::new();
    match limited.read_line(&mut line) {
        Ok(0) => RpcResponse::err(
            Some(req_id.to_string()),
            error_codes::INTERNAL_ERROR,
            "RelWatch closed connection without response",
            true,
        ),
        Ok(_) if line.trim_end_matches(['\r', '\n']).len() > MAX_FRAME_BYTES => RpcResponse::err(
            Some(req_id.to_string()),
            error_codes::FRAME_TOO_LARGE,
            "Response exceeded frame size limit",
            false,
        ),
        Ok(_) => match serde_json::from_str::<RpcResponse>(line.trim()) {
            Ok(resp) => {
                if let Some(ref resp_id) = resp.id {
                    if resp_id != req_id {
                        return RpcResponse::err(
                            Some(req_id.to_string()),
                            error_codes::INTERNAL_ERROR,
                            format!(
                                "Mismatched response id from RelWatch (expected '{req_id}', got '{resp_id}')"
                            ),
                            false,
                        );
                    }
                }
                resp
            }
            Err(e) => RpcResponse::err(
                Some(req_id.to_string()),
                error_codes::INTERNAL_ERROR,
                format!("Invalid JSON response from RelWatch: {e}"),
                false,
            ),
        },
        Err(e) => {
            let code = match e.kind() {
                std::io::ErrorKind::TimedOut | std::io::ErrorKind::WouldBlock => {
                    error_codes::TIMEOUT
                }
                _ => error_codes::INTERNAL_ERROR,
            };
            RpcResponse::err(
                Some(req_id.to_string()),
                code,
                format!("Failed to read response from RelWatch: {e}"),
                true,
            )
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use relwatch_ipc::{write_discovery_atomic, DiscoveryInfo, TransportKind};
    use serde_json::json;

    #[test]
    fn maps_exit_codes_consistently() {
        assert_eq!(exit_code_for_response(&RpcResponse::ok("1", json!({}), None)), 0);
        assert_eq!(
            exit_code_for_response(&RpcResponse::err(None, error_codes::APP_NOT_RUNNING, "x", true)),
            2
        );
        assert_eq!(
            exit_code_for_response(&RpcResponse::err(None, error_codes::PROTOCOL_MISMATCH, "x", false)),
            3
        );
        assert_eq!(
            exit_code_for_response(&RpcResponse::err(None, error_codes::PERMISSION_DENIED, "x", false)),
            4
        );
        assert_eq!(
            exit_code_for_response(&RpcResponse::err(None, error_codes::ALREADY_RUNNING, "x", true)),
            5
        );
        assert_eq!(
            exit_code_for_response(&RpcResponse::err(None, error_codes::INVALID_PARAMS, "x", false)),
            1
        );
    }

    #[test]
    fn read_response_line_handles_valid_empty_invalid_and_oversized_frames() {
        let valid = serde_json::to_string(&RpcResponse::ok("r1", json!({"pong": true}), None)).unwrap()
            + "\n";
        let ok = read_response_line(valid.as_bytes(), "r1");
        assert!(ok.ok);
        assert_eq!(ok.data.unwrap()["pong"], true);

        let closed = read_response_line(&b""[..], "r2");
        assert_eq!(closed.error.unwrap().code, error_codes::INTERNAL_ERROR);

        let bad_json = read_response_line(&b"{not-json\n"[..], "r3");
        assert_eq!(bad_json.error.unwrap().code, error_codes::INTERNAL_ERROR);

        let oversized = vec![b'a'; MAX_FRAME_BYTES + 1];
        let too_large = read_response_line(oversized.as_slice(), "r4");
        assert_eq!(too_large.error.unwrap().code, error_codes::FRAME_TOO_LARGE);

        struct ErrReader(std::io::ErrorKind);
        impl Read for ErrReader {
            fn read(&mut self, _buf: &mut [u8]) -> std::io::Result<usize> {
                Err(std::io::Error::new(self.0, "simulated io error"))
            }
        }

        let timed_out = read_response_line(ErrReader(std::io::ErrorKind::TimedOut), "r5");
        assert_eq!(timed_out.error.unwrap().code, error_codes::TIMEOUT);

        let broken = read_response_line(ErrReader(std::io::ErrorKind::BrokenPipe), "r6");
        assert_eq!(broken.error.unwrap().code, error_codes::INTERNAL_ERROR);
    }

    #[test]
    fn differentiates_short_and_long_method_timeouts() {
        assert_eq!(read_timeout_for_method("system.ping"), Duration::from_secs(3));
        assert_eq!(
            read_timeout_for_method("releases.list"),
            Duration::from_secs(25)
        );
        assert_eq!(read_timeout_for_method("poll.run"), Duration::from_secs(370));
        assert_eq!(
            read_timeout_for_method("sources.add"),
            Duration::from_secs(370)
        );
        assert_eq!(
            read_timeout_for_method("releases.translate"),
            Duration::from_secs(370)
        );
    }

    #[test]
    fn call_rpc_reports_missing_and_mismatched_discovery() {
        let tmp = std::env::temp_dir().join(format!(
            "relwatch-cli-test-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&tmp);
        std::fs::create_dir_all(&tmp).unwrap();

        let missing = tmp.join("missing.json");
        let r1 = call_rpc(&missing, "system.ping", json!({}), "test");
        assert_eq!(r1.error.unwrap().code, error_codes::APP_NOT_RUNNING);

        let mismatched = tmp.join("mismatch.json");
        write_discovery_atomic(
            &mismatched,
            &DiscoveryInfo {
                protocol_version: PROTOCOL_VERSION + 99,
                app_version: "9.9.9".into(),
                pid: 1,
                started_at: "2026-01-01T00:00:00Z".into(),
                transport: TransportKind::NamedPipe,
                endpoint: r"\\.\pipe\dummy".into(),
                token: "tok".into(),
            },
        )
        .unwrap();
        let r2 = call_rpc(&mismatched, "system.ping", json!({}), "test");
        assert_eq!(r2.error.unwrap().code, error_codes::PROTOCOL_MISMATCH);

        let _ = std::fs::remove_dir_all(&tmp);
    }
}
