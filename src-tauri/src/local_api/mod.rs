pub mod guard;
pub mod handlers;
pub mod registry;
pub mod transport;

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicI64, Ordering};
use std::sync::{Arc, Mutex, RwLock};

use rand::RngCore;
use relwatch_ipc::{
    remove_discovery_if_matches, write_discovery_atomic, DiscoveryInfo, LocalApiMode,
    TransportKind, DEFAULT_DISCOVERY_FILENAME, PROTOCOL_VERSION,
};
use tokio::sync::watch;

use crate::db::DbPool;
use crate::types::Emitter;

use self::guard::SourceCheckLocks;
use self::handlers::{HandlerContext, TauriPollRunner};
use self::transport::{serve_endpoint, ServerRuntime};

struct ActiveServer {
    shutdown_tx: watch::Sender<bool>,
    task: tauri::async_runtime::JoinHandle<()>,
    running: Arc<AtomicBool>,
    discovery_path: PathBuf,
    info: DiscoveryInfo,
    #[cfg(unix)]
    socket_path: PathBuf,
    #[cfg(unix)]
    owned_socket_dir: Option<PathBuf>,
}

const STARTUP_READY_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(5);

/// 主进程本地控制面生命周期管理器：支持设置热切换（off / read_only / read_write）
/// 与应用退出时的优雅停机和发现文件清理。
pub struct LocalApiManager {
    mode: Arc<RwLock<LocalApiMode>>,
    active: Mutex<Option<ActiveServer>>,
    source_locks: Arc<SourceCheckLocks>,
}

impl Default for LocalApiManager {
    fn default() -> Self {
        Self::new()
    }
}

impl LocalApiManager {
    pub fn new() -> Self {
        Self {
            mode: Arc::new(RwLock::new(LocalApiMode::Off)),
            active: Mutex::new(None),
            source_locks: Arc::new(SourceCheckLocks::default()),
        }
    }

    pub fn current_mode(&self) -> LocalApiMode {
        self.mode.read().map(|g| *g).unwrap_or(LocalApiMode::Off)
    }

    /// 按设置值热切换控制面状态（在 Tauri setup 及设置保存时调用）。
    pub fn apply_mode_for_app(
        &self,
        app: tauri::AppHandle,
        db: DbPool,
        next_poll_at: Arc<AtomicI64>,
        mode: LocalApiMode,
    ) {
        let discovery_path = crate::db::init::app_data_dir().join(DEFAULT_DISCOVERY_FILENAME);
        let ctx = Arc::new(HandlerContext {
            db,
            next_poll_at,
            emitter: Arc::new(app.clone()) as Arc<dyn Emitter>,
            poll_runner: Arc::new(TauriPollRunner::new(app)),
            source_locks: Arc::clone(&self.source_locks),
            app_version: env!("CARGO_PKG_VERSION").to_string(),
        });
        if let Err(e) = self.apply_mode_with_context(ctx, discovery_path, mode) {
            log::error!("local_api: 切换模式 {:?} 失败: {}", mode, e);
        }
    }

    /// 供生产与测试共用的可注入核心入口。
    /// 整个“更新 mode + 启停监听 + 写/删 ipc.json”串行化在 `self.active` 锁内，
    /// 避免快速热切换时并发交错删掉新实例发现文件。
    pub fn apply_mode_with_context(
        &self,
        ctx: Arc<HandlerContext>,
        discovery_path: PathBuf,
        mode: LocalApiMode,
    ) -> std::io::Result<Option<DiscoveryInfo>> {
        let mut active_guard = self.active.lock().unwrap_or_else(|e| e.into_inner());

        if let Ok(mut guard) = self.mode.write() {
            *guard = mode;
        }

        if !mode.is_enabled() {
            stop_active_locked(&mut active_guard);
            return Ok(None);
        }

        if let Some(ref active) = *active_guard {
            if active.running.load(Ordering::Acquire) {
                // 服务已在运行：仅更新 mode，若发现文件缺失则自动重写自愈
                if relwatch_ipc::read_discovery(&active.discovery_path).is_err() {
                    write_discovery_atomic(&active.discovery_path, &active.info)?;
                }
                return Ok(Some(active.info.clone()));
            }
            // 旧任务已异常退出，先清理残留记录再重建
            stop_active_locked(&mut active_guard);
        }

        let token = generate_hex_bytes(32);
        // 管道/socket 名称使用独立随机后缀，避免在全局命名空间泄露 token 前缀
        let endpoint_suffix = generate_hex_bytes(6);
        let pid = std::process::id();

        #[cfg(windows)]
        let (transport, endpoint) = (
            TransportKind::NamedPipe,
            format!(r"\\.\pipe\relwatch-ipc-{pid}-{endpoint_suffix}"),
        );

        #[cfg(unix)]
        let (transport, endpoint, socket_path, owned_socket_dir) = {
            let (sock, owned_dir) = resolve_unix_socket_path(pid, &endpoint_suffix);
            (
                TransportKind::UnixSocket,
                sock.to_string_lossy().to_string(),
                sock,
                owned_dir,
            )
        };

        let info = DiscoveryInfo {
            protocol_version: PROTOCOL_VERSION,
            app_version: ctx.app_version.clone(),
            pid,
            started_at: chrono::Utc::now().to_rfc3339(),
            transport,
            endpoint: endpoint.clone(),
            token: token.clone(),
        };

        let runtime = Arc::new(ServerRuntime {
            token,
            mode: Arc::clone(&self.mode),
            ctx,
        });
        let (shutdown_tx, shutdown_rx) = watch::channel(false);
        let running = Arc::new(AtomicBool::new(true));
        let running_for_task = Arc::clone(&running);
        let endpoint_for_task = endpoint;
        let discovery_for_task = discovery_path.clone();
        let (ready_tx, ready_rx) = std::sync::mpsc::sync_channel::<std::io::Result<()>>(1);
        #[cfg(unix)]
        let exclusive_dir_for_task = owned_socket_dir.is_some();

        // 必须走 tauri::async_runtime::spawn 而非裸 tokio::spawn：
        // Tauri v2 的 setup 钩子在主线程事件循环中同步执行，不存在线程局部 Tokio context。
        let task = tauri::async_runtime::spawn(async move {
            #[cfg(windows)]
            let res =
                serve_endpoint(endpoint_for_task.clone(), runtime, shutdown_rx, ready_tx).await;
            #[cfg(unix)]
            let res = serve_endpoint(
                endpoint_for_task.clone(),
                runtime,
                shutdown_rx,
                ready_tx,
                exclusive_dir_for_task,
            )
            .await;
            running_for_task.store(false, Ordering::Release);
            if let Err(e) = res {
                log::error!("local_api: 监听循环异常退出: {}", e);
                let _ = remove_discovery_if_matches(
                    &discovery_for_task,
                    std::process::id(),
                    Some(&endpoint_for_task),
                );
            }
        });

        // 等待首个 Named Pipe 实例创建 / UnixListener::bind 完成后再发布 ipc.json，
        // 消除启动瞬间读到未就绪端点的竞态，并让绑定失败能同步向上暴露。
        let ready_result = match ready_rx.recv_timeout(STARTUP_READY_TIMEOUT) {
            Ok(res) => res,
            Err(_) => Err(std::io::Error::new(
                std::io::ErrorKind::TimedOut,
                "Timed out waiting for local API listener to bind",
            )),
        };
        if let Err(e) = ready_result {
            let _ = shutdown_tx.send(true);
            task.abort();
            running.store(false, Ordering::Release);
            #[cfg(unix)]
            cleanup_unix_socket(&socket_path, owned_socket_dir.as_deref());
            return Err(e);
        }

        if let Err(e) = write_discovery_atomic(&discovery_path, &info) {
            let _ = shutdown_tx.send(true);
            task.abort();
            running.store(false, Ordering::Release);
            #[cfg(unix)]
            cleanup_unix_socket(&socket_path, owned_socket_dir.as_deref());
            return Err(e);
        }

        *active_guard = Some(ActiveServer {
            shutdown_tx,
            task,
            running,
            discovery_path,
            info: info.clone(),
            #[cfg(unix)]
            socket_path,
            #[cfg(unix)]
            owned_socket_dir,
        });

        Ok(Some(info))
    }

    pub async fn shutdown(&self) {
        let taken = {
            let mut active_guard = self.active.lock().unwrap_or_else(|e| e.into_inner());
            if let Ok(mut guard) = self.mode.write() {
                *guard = LocalApiMode::Off;
            }
            active_guard.take()
        };
        if let Some(active) = taken {
            let _ = active.shutdown_tx.send(true);
            let _ = tokio::time::timeout(std::time::Duration::from_millis(500), active.task).await;
            let _ = remove_discovery_if_matches(
                &active.discovery_path,
                std::process::id(),
                Some(&active.info.endpoint),
            );
            #[cfg(unix)]
            cleanup_unix_socket(&active.socket_path, active.owned_socket_dir.as_deref());
        }
    }
}

fn stop_active_locked(active_guard: &mut Option<ActiveServer>) {
    if let Some(active) = active_guard.take() {
        let _ = active.shutdown_tx.send(true);
        active.task.abort();
        active.running.store(false, Ordering::Release);
        let _ = remove_discovery_if_matches(
            &active.discovery_path,
            std::process::id(),
            Some(&active.info.endpoint),
        );
        #[cfg(unix)]
        cleanup_unix_socket(&active.socket_path, active.owned_socket_dir.as_deref());
    }
}

#[cfg(unix)]
const MAX_UNIX_SOCKET_PATH_BYTES: usize = 96;

/// 为 Unix Domain Socket 选择远低于 SUN_LEN（macOS 104B / Linux 108B）上限的短路径：
/// 优先使用 `$XDG_RUNTIME_DIR/relwatch/`，否则在临时目录创建本会话独享的 0700 子目录。
#[cfg(unix)]
fn resolve_unix_socket_path(pid: u32, endpoint_suffix: &str) -> (PathBuf, Option<PathBuf>) {
    use std::os::unix::ffi::OsStrExt;

    if let Some(runtime_dir) = dirs::runtime_dir() {
        let sock = runtime_dir
            .join("relwatch")
            .join(format!("rw-{pid}-{endpoint_suffix}.sock"));
        if sock.as_os_str().as_bytes().len() <= MAX_UNIX_SOCKET_PATH_BYTES {
            return (sock, None);
        }
    }

    let tmp_dir = std::env::temp_dir().join(format!("rw-{pid}-{endpoint_suffix}"));
    let tmp_sock = tmp_dir.join("s.sock");
    if tmp_sock.as_os_str().as_bytes().len() <= MAX_UNIX_SOCKET_PATH_BYTES {
        return (tmp_sock, Some(tmp_dir));
    }

    // 极端情况下用户把 TMPDIR 设为超长路径时，兜底回落 /tmp 保证 bind 不触发 InvalidInput
    let fallback_dir = PathBuf::from("/tmp").join(format!("rw-{pid}-{endpoint_suffix}"));
    (fallback_dir.join("s.sock"), Some(fallback_dir))
}

#[cfg(unix)]
fn cleanup_unix_socket(socket_path: &std::path::Path, owned_dir: Option<&std::path::Path>) {
    let _ = std::fs::remove_file(socket_path);
    if let Some(dir) = owned_dir {
        let _ = std::fs::remove_dir(dir);
    }
}

fn generate_hex_bytes(len: usize) -> String {
    let mut buf = vec![0u8; len];
    rand::rngs::OsRng.fill_bytes(&mut buf);
    let mut out = String::with_capacity(len * 2);
    for b in buf {
        out.push_str(&format!("{b:02x}"));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::handlers::PollRunner;
    use super::*;
    use crate::db::init::init_memory_pool;
    use crate::types::NoopEmitter;
    use async_trait::async_trait;
    use relwatch_ipc::{error_codes, ClientInfo, RpcRequest, RpcResponse};
    use serde_json::json;
    use std::sync::atomic::{AtomicBool, Ordering};
    use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};

    struct MockPollRunner {
        in_progress: AtomicBool,
        fail_in_progress: AtomicBool,
    }

    #[async_trait]
    impl PollRunner for MockPollRunner {
        async fn trigger_poll(&self) -> Result<crate::types::PollResult, String> {
            if self.fail_in_progress.load(Ordering::Relaxed) {
                return Err("err.poll_in_progress".into());
            }
            Ok(crate::types::PollResult {
                new_releases: vec![],
            })
        }

        async fn check_single_source(&self, _source_id: i64) -> Result<crate::types::PollResult, String> {
            Ok(crate::types::PollResult {
                new_releases: vec![],
            })
        }

        fn is_poll_in_progress(&self) -> bool {
            self.in_progress.load(Ordering::Relaxed)
        }
    }

    async fn call_local_api(info: &DiscoveryInfo, req: &RpcRequest) -> RpcResponse {
        let mut line = serde_json::to_string(req).unwrap();
        line.push('\n');

        #[cfg(windows)]
        let stream = {
            use tokio::net::windows::named_pipe::ClientOptions;
            // apply_mode_with_context 已保证返回前完成首个管道实例创建，无需重试等待就绪
            ClientOptions::new()
                .open(&info.endpoint)
                .expect("named pipe should be ready immediately after apply_mode")
        };

        #[cfg(unix)]
        let stream = tokio::net::UnixStream::connect(&info.endpoint)
            .await
            .expect("unix socket should be ready immediately after apply_mode");

        let (reader, mut writer) = tokio::io::split(stream);
        writer.write_all(line.as_bytes()).await.unwrap();
        writer.flush().await.unwrap();

        let mut buf_reader = BufReader::new(reader);
        let mut resp_line = String::new();
        buf_reader.read_line(&mut resp_line).await.unwrap();
        serde_json::from_str(&resp_line).unwrap()
    }

    #[tokio::test]
    async fn end_to_end_local_api_read_write_search_and_mode_switch() {
        let pool = init_memory_pool().unwrap();
        let (src_id, rel1_id, rel2_id) = {
            let conn = pool.get().unwrap();
            let s = crate::db::sources::add_source(&conn, "github", "org", "alpha", "Alpha repo")
                .unwrap();
            let r1 = crate::db::releases::insert_release(
                &conn,
                s,
                "v1.0.0",
                "Initial 100%_release",
                "https://github.com/org/alpha/releases/tag/v1.0.0",
                "2026-12-10T00:00:00Z",
                false,
                Some("Body line 1 with secret keyword needle and long trailing text"),
            )
            .unwrap();
            let r2 = crate::db::releases::insert_release(
                &conn,
                s,
                "v2.0.0",
                "Major update",
                "https://github.com/org/alpha/releases/tag/v2.0.0",
                "2026-12-12T00:00:00Z",
                false,
                Some("Breaking changes"),
            )
            .unwrap();
            (s, r1, r2)
        };

        let emitter = Arc::new(NoopEmitter::new());
        let poll_runner = Arc::new(MockPollRunner {
            in_progress: AtomicBool::new(false),
            fail_in_progress: AtomicBool::new(false),
        });
        let manager = LocalApiManager::new();
        let next_poll = Arc::new(AtomicI64::new(chrono::Utc::now().timestamp() + 120));
        let ctx = Arc::new(HandlerContext {
            db: pool.clone(),
            next_poll_at: next_poll,
            emitter: emitter.clone(),
            poll_runner: poll_runner.clone(),
            source_locks: Arc::clone(&manager.source_locks),
            app_version: "1.24.0".into(),
        });

        let test_dir = std::env::temp_dir().join(format!(
            "relwatch-local-api-e2e-{}-{}",
            std::process::id(),
            generate_hex_bytes(4)
        ));
        let discovery_path = test_dir.join("ipc.json");

        // 1. ReadOnly 模式启动
        let info = manager
            .apply_mode_with_context(ctx.clone(), discovery_path.clone(), LocalApiMode::ReadOnly)
            .unwrap()
            .expect("discovery created");
        assert!(discovery_path.exists());
        // 管道/socket 名称不应包含 token 前缀
        assert!(!info.endpoint.contains(&info.token[..12]));

        let mk_req = |method: &str, params: serde_json::Value| RpcRequest {
            protocol_version: PROTOCOL_VERSION,
            id: "1".into(),
            token: info.token.clone(),
            method: method.into(),
            params,
            client: ClientInfo {
                name: "test-agent".into(),
                version: "1.0".into(),
                agent_depth: 0,
            },
        };

        // ping + capabilities
        let ping = call_local_api(&info, &mk_req("system.ping", json!({}))).await;
        assert!(ping.ok);
        assert_eq!(ping.data.unwrap()["mode"], "read_only");

        let caps = call_local_api(&info, &mk_req("system.capabilities", json!({}))).await;
        assert!(caps.ok);
        let cap_list = caps.data.unwrap()["capabilities"].as_array().unwrap().clone();
        assert!(cap_list.iter().all(|c| c["scope"] == "read"));

        // sources.list
        let srcs = call_local_api(&info, &mk_req("sources.list", json!({}))).await;
        assert!(srcs.ok);
        assert_eq!(srcs.meta.unwrap().total, Some(1));

        // releases.list (unread) + 非法参数校验 + LIKE 通配符转义搜索 + include_body
        let list = call_local_api(
            &info,
            &mk_req("releases.list", json!({"unread": true, "limit": 1})),
        )
        .await;
        assert!(list.ok);
        let list_meta = list.meta.unwrap();
        assert_eq!(list_meta.total, Some(2));
        assert_eq!(list_meta.truncated, Some(true));
        let first = &list.data.unwrap()["items"][0];
        assert!(first.get("body").is_none());

        let bad_since = call_local_api(
            &info,
            &mk_req("releases.list", json!({"since": "yesterday"})),
        )
        .await;
        assert!(!bad_since.ok);
        assert_eq!(bad_since.error.unwrap().code, error_codes::INVALID_PARAMS);

        let bad_flag = call_local_api(&info, &mk_req("releases.list", json!({"flag": 9}))).await;
        assert!(!bad_flag.ok);
        assert_eq!(bad_flag.error.unwrap().code, error_codes::INVALID_PARAMS);

        let search_wild = call_local_api(
            &info,
            &mk_req("releases.search", json!({"query": "100%_release"})),
        )
        .await;
        assert!(search_wild.ok);
        assert_eq!(search_wild.meta.unwrap().total, Some(1));

        let search_body = call_local_api(
            &info,
            &mk_req(
                "releases.search",
                json!({"query": "needle", "include_body": true}),
            ),
        )
        .await;
        assert!(search_body.ok);
        assert_eq!(search_body.meta.unwrap().total, Some(1));

        // releases.get 带截断
        let detail = call_local_api(
            &info,
            &mk_req("releases.get", json!({"id": rel1_id, "max_chars": 12})),
        )
        .await;
        assert!(detail.ok);
        assert_eq!(detail.meta.unwrap().truncated, Some(true));
        assert_eq!(detail.data.unwrap()["body_truncated"], true);

        // ReadOnly 模式下写操作被拒
        let denied = call_local_api(
            &info,
            &mk_req("releases.mark", json!({"ids": [rel1_id], "status": "clicked"})),
        )
        .await;
        assert!(!denied.ok);
        assert_eq!(denied.error.unwrap().code, error_codes::PERMISSION_DENIED);

        // 2. 模拟 ipc.json 意外丢失后热切换到 ReadWrite，应自愈重建发现文件且保持同一 token
        let _ = std::fs::remove_file(&discovery_path);
        assert!(!discovery_path.exists());
        let info2 = manager
            .apply_mode_with_context(ctx.clone(), discovery_path.clone(), LocalApiMode::ReadWrite)
            .unwrap()
            .unwrap();
        assert_eq!(info2.token, info.token);
        assert!(discovery_path.exists());

        // ReadWrite 下内置 Agent (agent_depth > 0) 查询 capabilities 应自动隐藏不可调用方法
        let mut nested_caps_req = mk_req("system.capabilities", json!({}));
        nested_caps_req.client.agent_depth = 1;
        let nested_caps = call_local_api(&info, &nested_caps_req).await;
        assert!(nested_caps.ok);
        let nested_list = nested_caps.data.unwrap()["capabilities"]
            .as_array()
            .unwrap()
            .clone();
        assert!(nested_list
            .iter()
            .all(|c| c["allow_internal_agent"] == true));
        assert!(!nested_list.iter().any(|c| c["method"] == "poll.run"));
        assert!(!nested_list.iter().any(|c| c["method"] == "sources.add"));

        // 外部 Agent (agent_depth = 0) 应可见 poll.run
        let ext_caps = call_local_api(&info, &mk_req("system.capabilities", json!({}))).await;
        assert!(ext_caps.ok);
        assert!(ext_caps.data.unwrap()["capabilities"]
            .as_array()
            .unwrap()
            .iter()
            .any(|c| c["method"] == "poll.run"));

        // 含换行符的 client.name 应被清洗，且 ignored 状态必须与 DB 枚举对齐
        let mut mark_ignored_req =
            mk_req("releases.mark", json!({"ids": [rel1_id], "status": "ignored"}));
        mark_ignored_req.client.name = "agent\nforged\r\tname".into();
        let marked = call_local_api(&info, &mark_ignored_req).await;
        assert!(marked.ok);
        assert_eq!(marked.data.unwrap()["updated"], 1);
        assert_eq!(emitter.state_changed_ids(), vec![0]);

        let invalid_status = call_local_api(
            &info,
            &mk_req("releases.mark", json!({"ids": [rel1_id], "status": "dismissed"})),
        )
        .await;
        assert!(!invalid_status.ok);
        assert_eq!(
            invalid_status.error.unwrap().code,
            error_codes::INVALID_PARAMS
        );

        let flagged = call_local_api(
            &info,
            &mk_req("releases.flag", json!({"ids": [rel2_id], "flag": 3})),
        )
        .await;
        assert!(flagged.ok);
        assert_eq!(flagged.data.unwrap()["updated"], 1);

        let src_upd = call_local_api(
            &info,
            &mk_req("sources.update", json!({"id": src_id, "muted": true})),
        )
        .await;
        assert!(src_upd.ok);
        assert_eq!(emitter.sources_changed_ids(), vec![src_id]);

        let poll_res = call_local_api(&info, &mk_req("poll.run", json!({"source_id": src_id}))).await;
        assert!(poll_res.ok);
        assert_eq!(poll_res.data.unwrap()["scope"], "single_source");

        // poll_in_progress 映射为 already_running
        poll_runner.fail_in_progress.store(true, Ordering::Relaxed);
        let busy = call_local_api(&info, &mk_req("poll.run", json!({}))).await;
        assert!(!busy.ok);
        assert_eq!(busy.error.unwrap().code, error_codes::ALREADY_RUNNING);

        // logs.search 应包含成功的 local_api.audit（INFO，client 已去除控制字符，ok=true）
        let logs = call_local_api(
            &info,
            &mk_req("logs.search", json!({"level": "info", "limit": 20, "offset": 0})),
        )
        .await;
        assert!(logs.ok);
        let log_items = logs.data.unwrap()["items"].as_array().unwrap().clone();
        let audit = log_items
            .iter()
            .find(|l| l["message_key"] == "local_api.audit")
            .expect("audit log recorded");
        let audit_args = audit["message_args"].as_str().unwrap_or("");
        assert!(!audit_args.contains("\\n"));
        assert!(audit_args.contains("\"ok\":true"));

        // 失败的写调用（如 INVALID_PARAMS / ALREADY_RUNNING）应记为 WARN 的 local_api.audit_failed
        let warn_logs = call_local_api(
            &info,
            &mk_req("logs.search", json!({"level": "warn", "limit": 20, "offset": 0})),
        )
        .await;
        assert!(warn_logs.ok);
        let warn_items = warn_logs.data.unwrap()["items"].as_array().unwrap().clone();
        let failed_audit = warn_items
            .iter()
            .find(|l| {
                l["message_key"] == "local_api.audit_failed"
                    && l["message_args"]
                        .as_str()
                        .unwrap_or("")
                        .contains("already_running")
            })
            .expect("failed audit log recorded with error_code");
        assert!(failed_audit["message_args"]
            .as_str()
            .unwrap_or("")
            .contains("\"ok\":false"));

        let wild_logs = call_local_api(
            &info,
            &mk_req("logs.search", json!({"query": "%_no_such_literal_%"})),
        )
        .await;
        assert!(wild_logs.ok);
        assert_eq!(wild_logs.meta.unwrap().total, Some(0));

        // 3. 停机并验证发现文件已清理
        manager.shutdown().await;
        assert!(!discovery_path.exists());
        let _ = std::fs::remove_dir_all(&test_dir);
    }

    #[test]
    fn apply_mode_works_outside_tokio_runtime() {
        // 回归测试：Tauri v2 的 setup 钩子在无 Tokio context 的主线程中同步执行，
        // 必须能正常启停控制面而不触发 "no reactor running / outside Tokio runtime" panic。
        let pool = init_memory_pool().expect("memory db");
        let manager = LocalApiManager::new();
        let ctx = Arc::new(HandlerContext {
            db: pool,
            next_poll_at: Arc::new(AtomicI64::new(0)),
            emitter: Arc::new(NoopEmitter::new()),
            poll_runner: Arc::new(MockPollRunner {
                in_progress: AtomicBool::new(false),
                fail_in_progress: AtomicBool::new(false),
            }),
            source_locks: Arc::clone(&manager.source_locks),
            app_version: "1.24.0".into(),
        });
        let test_dir = std::env::temp_dir().join(format!(
            "relwatch-local-api-sync-{}-{}",
            std::process::id(),
            generate_hex_bytes(4)
        ));
        let discovery_path = test_dir.join("ipc.json");

        let info = manager
            .apply_mode_with_context(ctx.clone(), discovery_path.clone(), LocalApiMode::ReadOnly)
            .expect("start without tokio context")
            .expect("discovery written");
        assert!(discovery_path.exists());
        assert_eq!(info.protocol_version, PROTOCOL_VERSION);

        let off = manager
            .apply_mode_with_context(ctx, discovery_path.clone(), LocalApiMode::Off)
            .expect("stop without tokio context");
        assert!(off.is_none());
        assert!(!discovery_path.exists());
        let _ = std::fs::remove_dir_all(&test_dir);
    }
}
