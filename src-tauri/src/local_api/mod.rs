pub mod cli_setup;
pub mod guard;
pub mod handlers;
pub mod registry;
pub mod transport;

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicI64, AtomicU64, Ordering};
use std::sync::{Arc, RwLock};

use rand::RngCore;
use relwatch_ipc::{
    remove_discovery_if_matches, write_discovery_atomic, DiscoveryInfo, LocalApiMode,
    TransportKind, DEFAULT_DISCOVERY_FILENAME, PROTOCOL_VERSION,
};
use tokio::sync::{watch, Mutex};

use crate::db::DbPool;
use crate::types::Emitter;

use self::guard::{ReleaseTranslateLocks, SourceCheckLocks};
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
    /// 每次显式切换或关停递增：用于作废在锁外排队的过期启动任务，并避免已退出旧监听覆盖新模式。
    epoch: Arc<AtomicU64>,
    /// 应用退出墓碑：置 true 后拒绝再拉起任何新监听，防止退出期残留指向死进程的 ipc.json。
    shutting_down: AtomicBool,
    source_locks: Arc<SourceCheckLocks>,
    translate_locks: Arc<ReleaseTranslateLocks>,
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
            epoch: Arc::new(AtomicU64::new(0)),
            shutting_down: AtomicBool::new(false),
            source_locks: Arc::new(SourceCheckLocks::default()),
            translate_locks: Arc::new(ReleaseTranslateLocks::default()),
        }
    }

    pub fn current_mode(&self) -> LocalApiMode {
        self.mode.read().map(|g| *g).unwrap_or(LocalApiMode::Off)
    }

    pub fn translate_locks(&self) -> Arc<ReleaseTranslateLocks> {
        Arc::clone(&self.translate_locks)
    }

    /// 供 Tauri 同步 `setup` 钩子调用：在后台异步启动控制面，不阻塞主 UI 线程。
    /// 若在异步任务真正进入锁之前已经发生过 `shutdown()` / 模式切换 / 应用退出，则自动放弃。
    pub fn spawn_apply_mode_for_app(
        self: &Arc<Self>,
        app: tauri::AppHandle,
        db: DbPool,
        next_poll_at: Arc<AtomicI64>,
        deepseek_semaphore: Arc<tokio::sync::Semaphore>,
        mode: LocalApiMode,
    ) {
        let expected_epoch = self.epoch.load(Ordering::Acquire);
        let manager = Arc::clone(self);
        tauri::async_runtime::spawn(async move {
            let discovery_path = crate::db::init::app_data_dir().join(DEFAULT_DISCOVERY_FILENAME);
            let ctx = Arc::new(HandlerContext {
                db,
                next_poll_at,
                deepseek_semaphore,
                emitter: Arc::new(app.clone()) as Arc<dyn Emitter>,
                poll_runner: Arc::new(TauriPollRunner::new(app)),
                source_locks: Arc::clone(&manager.source_locks),
                translate_locks: Arc::clone(&manager.translate_locks),
                app_version: env!("CARGO_PKG_VERSION").to_string(),
            });
            if let Err(e) = manager
                .apply_mode_with_context_inner(ctx, discovery_path, mode, Some(expected_epoch))
                .await
            {
                log::error!("local_api: 启动时切换模式 {:?} 失败: {}", mode, e);
            }
        });
    }

    /// 按设置值热切换控制面状态（在设置保存等异步命令中调用，失败向上暴露）。
    pub async fn apply_mode_for_app(
        &self,
        app: tauri::AppHandle,
        db: DbPool,
        next_poll_at: Arc<AtomicI64>,
        deepseek_semaphore: Arc<tokio::sync::Semaphore>,
        mode: LocalApiMode,
    ) -> std::io::Result<()> {
        let discovery_path = crate::db::init::app_data_dir().join(DEFAULT_DISCOVERY_FILENAME);
        let ctx = Arc::new(HandlerContext {
            db,
            next_poll_at,
            deepseek_semaphore,
            emitter: Arc::new(app.clone()) as Arc<dyn Emitter>,
            poll_runner: Arc::new(TauriPollRunner::new(app)),
            source_locks: Arc::clone(&self.source_locks),
            translate_locks: Arc::clone(&self.translate_locks),
            app_version: env!("CARGO_PKG_VERSION").to_string(),
        });
        self.apply_mode_with_context(ctx, discovery_path, mode)
            .await
            .map(|_| ())
    }

    /// 供生产与测试共用的可注入核心入口。
    /// 整个“更新 mode + 启停监听 + 写/删 ipc.json”串行化在异步 `self.active` 锁内，
    /// 避免快速热切换时并发交错删掉新实例发现文件，同时不阻塞 Tokio worker 线程。
    pub async fn apply_mode_with_context(
        &self,
        ctx: Arc<HandlerContext>,
        discovery_path: PathBuf,
        mode: LocalApiMode,
    ) -> std::io::Result<Option<DiscoveryInfo>> {
        self.apply_mode_with_context_inner(ctx, discovery_path, mode, None)
            .await
    }

    async fn apply_mode_with_context_inner(
        &self,
        ctx: Arc<HandlerContext>,
        discovery_path: PathBuf,
        mode: LocalApiMode,
        expected_epoch: Option<u64>,
    ) -> std::io::Result<Option<DiscoveryInfo>> {
        let mut active_guard = self.active.lock().await;

        if let Some(expected) = expected_epoch {
            if self.shutting_down.load(Ordering::Acquire)
                || self.epoch.load(Ordering::Acquire) != expected
            {
                return Ok(None);
            }
        }

        if self.shutting_down.load(Ordering::Acquire) && mode.is_enabled() {
            return Err(std::io::Error::other("Local API manager is shutting down"));
        }

        let current_epoch = self.epoch.fetch_add(1, Ordering::AcqRel) + 1;

        if !mode.is_enabled() {
            if let Ok(mut guard) = self.mode.write() {
                *guard = mode;
            }
            stop_active_locked(&mut active_guard);
            return Ok(None);
        }

        if let Some(ref active) = *active_guard {
            if active.running.load(Ordering::Acquire) {
                // 服务已在运行：仅更新 mode，若发现文件缺失则自动重写自愈
                if relwatch_ipc::read_discovery(&active.discovery_path).is_err() {
                    write_discovery_atomic(&active.discovery_path, &active.info)?;
                }
                if let Ok(mut guard) = self.mode.write() {
                    *guard = mode;
                }
                return Ok(Some(active.info.clone()));
            }
            // 旧任务已异常退出，先清理残留记录再重建
            stop_active_locked(&mut active_guard);
        }

        if let Ok(mut guard) = self.mode.write() {
            *guard = mode;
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
        let mode_for_task = Arc::clone(&self.mode);
        let epoch_for_task = Arc::clone(&self.epoch);
        let endpoint_for_task = endpoint;
        let discovery_for_task = discovery_path.clone();
        let (ready_tx, ready_rx) = tokio::sync::oneshot::channel::<std::io::Result<()>>();
        #[cfg(unix)]
        let exclusive_dir_for_task = owned_socket_dir.is_some();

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
                if epoch_for_task.load(Ordering::Acquire) == current_epoch {
                    if let Ok(mut guard) = mode_for_task.write() {
                        *guard = LocalApiMode::Off;
                    }
                }
                let _ = remove_discovery_if_matches(
                    &discovery_for_task,
                    std::process::id(),
                    Some(&endpoint_for_task),
                );
            }
        });

        // 异步等待首个 Named Pipe 实例创建 / UnixListener::bind 完成后再发布 ipc.json，
        // 消除启动瞬间读到未就绪端点的竞态，同时避免在 Tokio worker 上同步阻塞。
        let ready_result = match tokio::time::timeout(STARTUP_READY_TIMEOUT, ready_rx).await {
            Ok(Ok(res)) => res,
            Ok(Err(_)) => Err(std::io::Error::other(
                "Local API listener task exited before reporting readiness",
            )),
            Err(_) => Err(std::io::Error::new(
                std::io::ErrorKind::TimedOut,
                "Timed out waiting for local API listener to bind",
            )),
        };
        if let Err(e) = ready_result {
            let _ = shutdown_tx.send(true);
            task.abort();
            running.store(false, Ordering::Release);
            // 此时无任何活跃监听器：如实置为 Off，不回退到可能同样已不存在的旧模式。
            if let Ok(mut guard) = self.mode.write() {
                *guard = LocalApiMode::Off;
            }
            #[cfg(unix)]
            cleanup_unix_socket(&socket_path, owned_socket_dir.as_deref());
            return Err(e);
        }

        if let Err(e) = write_discovery_atomic(&discovery_path, &info) {
            let _ = shutdown_tx.send(true);
            task.abort();
            running.store(false, Ordering::Release);
            if let Ok(mut guard) = self.mode.write() {
                *guard = LocalApiMode::Off;
            }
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
        self.epoch.fetch_add(1, Ordering::AcqRel);
        let taken = {
            let mut active_guard = self.active.lock().await;
            self.epoch.fetch_add(1, Ordering::AcqRel);
            if let Ok(mut guard) = self.mode.write() {
                *guard = LocalApiMode::Off;
            }
            active_guard.take()
        };
        if let Some(active) = taken {
            let _ = active.shutdown_tx.send(true);
            let _ = tokio::time::timeout(std::time::Duration::from_millis(500), active.task).await;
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

    /// 应用退出专用关停：置位退出墓碑后关停活跃服务，防止尚未启动完成的后台任务在退出后残留 `ipc.json`。
    pub async fn shutdown_for_exit(&self) {
        self.shutting_down.store(true, Ordering::Release);
        self.shutdown().await;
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
            deepseek_semaphore: Arc::new(tokio::sync::Semaphore::new(2)),
            emitter: emitter.clone(),
            poll_runner: poll_runner.clone(),
            source_locks: Arc::clone(&manager.source_locks),
            translate_locks: Arc::clone(&manager.translate_locks),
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
            .await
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
            .await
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
        // 通过 tauri::async_runtime::spawn 调度异步启停必须正常工作而不 panic。
        let pool = init_memory_pool().expect("memory db");
        let manager = Arc::new(LocalApiManager::new());
        let ctx = Arc::new(HandlerContext {
            db: pool,
            next_poll_at: Arc::new(AtomicI64::new(0)),
            deepseek_semaphore: Arc::new(tokio::sync::Semaphore::new(2)),
            emitter: Arc::new(NoopEmitter::new()),
            poll_runner: Arc::new(MockPollRunner {
                in_progress: AtomicBool::new(false),
                fail_in_progress: AtomicBool::new(false),
            }),
            source_locks: Arc::clone(&manager.source_locks),
            translate_locks: Arc::clone(&manager.translate_locks),
            app_version: "1.24.0".into(),
        });
        let test_dir = std::env::temp_dir().join(format!(
            "relwatch-local-api-sync-{}-{}",
            std::process::id(),
            generate_hex_bytes(4)
        ));
        let discovery_path = test_dir.join("ipc.json");

        let info = tauri::async_runtime::block_on(manager.apply_mode_with_context(
            ctx.clone(),
            discovery_path.clone(),
            LocalApiMode::ReadOnly,
        ))
        .expect("start without thread-local tokio context")
        .expect("discovery written");
        assert!(discovery_path.exists());
        assert_eq!(info.protocol_version, PROTOCOL_VERSION);

        let off = tauri::async_runtime::block_on(manager.apply_mode_with_context(
            ctx,
            discovery_path.clone(),
            LocalApiMode::Off,
        ))
        .expect("stop without thread-local tokio context");
        assert!(off.is_none());
        assert!(!discovery_path.exists());
        let _ = std::fs::remove_dir_all(&test_dir);
    }

    #[tokio::test]
    async fn concurrent_connections_at_limit_do_not_kill_listener() {
        // 回归测试：并发连接数达到/超过 MAX_CONCURRENT_CONNECTIONS (8) 时，
        // Windows Named Pipe 创建下一个监听实例不得因 ERROR_PIPE_BUSY 永久退出监听循环。
        let pool = init_memory_pool().unwrap();
        let manager = LocalApiManager::new();
        let ctx = Arc::new(HandlerContext {
            db: pool,
            next_poll_at: Arc::new(AtomicI64::new(0)),
            deepseek_semaphore: Arc::new(tokio::sync::Semaphore::new(2)),
            emitter: Arc::new(NoopEmitter::new()),
            poll_runner: Arc::new(MockPollRunner {
                in_progress: AtomicBool::new(false),
                fail_in_progress: AtomicBool::new(false),
            }),
            source_locks: Arc::clone(&manager.source_locks),
            translate_locks: Arc::clone(&manager.translate_locks),
            app_version: "1.24.0".into(),
        });
        let test_dir = std::env::temp_dir().join(format!(
            "relwatch-local-api-maxconn-{}-{}",
            std::process::id(),
            generate_hex_bytes(4)
        ));
        let discovery_path = test_dir.join("ipc.json");
        let info = manager
            .apply_mode_with_context(ctx, discovery_path.clone(), LocalApiMode::ReadOnly)
            .await
            .unwrap()
            .unwrap();

        // 打开 MAX_CONCURRENT_CONNECTIONS 个长连接占满全部并发槽（暂不发请求行）
        let mut held = Vec::new();
        for _ in 0..super::transport::MAX_CONCURRENT_CONNECTIONS {
            #[cfg(windows)]
            let stream = {
                use tokio::net::windows::named_pipe::ClientOptions;
                let mut s = None;
                for _ in 0..20 {
                    match ClientOptions::new().open(&info.endpoint) {
                        Ok(c) => {
                            s = Some(c);
                            break;
                        }
                        Err(_) => tokio::time::sleep(std::time::Duration::from_millis(10)).await,
                    }
                }
                s.expect("open pipe within concurrency limit")
            };
            #[cfg(unix)]
            let stream = tokio::net::UnixStream::connect(&info.endpoint)
                .await
                .expect("open unix socket within concurrency limit");
            held.push(stream);
        }

        // 让服务端 accept 完这 8 个连接并挂起第 9 个监听实例
        tokio::time::sleep(std::time::Duration::from_millis(80)).await;

        // 再发起第 9 个连接（会被信号量拒绝关闭，但不得打挂监听循环）
        #[cfg(windows)]
        let _extra = tokio::net::windows::named_pipe::ClientOptions::new().open(&info.endpoint);
        #[cfg(unix)]
        let _extra = tokio::net::UnixStream::connect(&info.endpoint).await;
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;

        // 释放全部占位连接后，监听循环与 ipc.json 仍应健在并正常响应请求
        drop(held);
        tokio::time::sleep(std::time::Duration::from_millis(80)).await;
        assert!(discovery_path.exists());

        let ping = call_local_api(
            &info,
            &RpcRequest {
                protocol_version: PROTOCOL_VERSION,
                id: "after-burst".into(),
                token: info.token.clone(),
                method: "system.ping".into(),
                params: json!({}),
                client: ClientInfo::default(),
            },
        )
        .await;
        assert!(ping.ok, "listener died after hitting max concurrency: {:?}", ping.error);

        manager.shutdown().await;
        let _ = std::fs::remove_dir_all(&test_dir);
    }

    #[tokio::test]
    async fn end_to_end_digest_translate_and_automation_crud() {
        use wiremock::matchers::{method, path};
        use wiremock::{Mock, MockServer, ResponseTemplate};

        let mock = MockServer::start().await;
        Mock::given(method("POST"))
            .and(path("/v1/chat/completions"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({
                "choices": [{ "message": { "content": "修复了重大内存泄漏问题" } }]
            })))
            .mount(&mock)
            .await;

        crate::crypto::set_test_master_key();
        let pool = init_memory_pool().unwrap();
        let now_rfc3339 = chrono::Utc::now().to_rfc3339();
        let (src_id, rel_id, rel_read_id) = {
            let mut conn = pool.get().unwrap();
            crate::db::settings::set_setting(
                &conn,
                crate::db::settings::KEY_DEEPSEEK_ENABLED,
                "true",
            )
            .unwrap();
            crate::db::settings::set_setting(
                &conn,
                crate::db::settings::KEY_DEEPSEEK_BASE_URL,
                &mock.uri(),
            )
            .unwrap();
            crate::db::settings::set_setting(
                &conn,
                crate::db::settings::KEY_DEEPSEEK_API_KEY,
                &crate::crypto::encrypt("sk-local-api-test"),
            )
            .unwrap();
            let sid =
                crate::db::sources::add_source(&conn, "github", "org", "core", "Core repo")
                    .unwrap();
            let rid = crate::db::releases::insert_release(
                &conn,
                sid,
                "v3.0.0",
                "Major v3 release",
                "https://github.com/org/core/releases/tag/v3.0.0",
                &now_rfc3339,
                false,
                Some("Fixed a critical memory leak in worker pool"),
            )
            .unwrap();
            crate::db::releases::set_ai_summary(&conn, rid, "重大修复", "大").unwrap();
            // 额外插入一条已读记录，验证 digest 未读计数不会误把 clicked 算成未读，
            // 且 max_items=1 分页截断时统计字段仍反映全窗口真值
            let rid_read = crate::db::releases::insert_release(
                &conn,
                sid,
                "v2.9.0",
                "Older read release",
                "https://github.com/org/core/releases/tag/v2.9.0",
                &now_rfc3339,
                false,
                Some("Minor bug fix"),
            )
            .unwrap();
            crate::db::releases::set_ai_summary(&conn, rid_read, "小修", "小").unwrap();
            // 调整自动化默认 guards，验证 automation.create 会继承设置默认值
            let mut auto_settings = crate::db::automation::load_automation_settings(&conn).unwrap();
            auto_settings.default_max_age_hours = 48;
            auto_settings.default_max_runs_per_day = 5;
            crate::db::automation::save_automation_settings(&mut conn, &auto_settings).unwrap();
            (sid, rid, rid_read)
        };

        let emitter = Arc::new(NoopEmitter::new());
        let poll_runner = Arc::new(MockPollRunner {
            in_progress: AtomicBool::new(false),
            fail_in_progress: AtomicBool::new(false),
        });
        let manager = LocalApiManager::new();
        let ctx = Arc::new(HandlerContext {
            db: pool.clone(),
            next_poll_at: Arc::new(AtomicI64::new(chrono::Utc::now().timestamp() + 60)),
            deepseek_semaphore: Arc::new(tokio::sync::Semaphore::new(2)),
            emitter: emitter.clone(),
            poll_runner,
            source_locks: Arc::clone(&manager.source_locks),
            translate_locks: Arc::clone(&manager.translate_locks),
            app_version: "1.24.0".into(),
        });

        let test_dir = std::env::temp_dir().join(format!(
            "relwatch-local-api-p2-{}-{}",
            std::process::id(),
            generate_hex_bytes(4)
        ));
        let discovery_path = test_dir.join("ipc.json");
        let info = manager
            .apply_mode_with_context(ctx, discovery_path.clone(), LocalApiMode::ReadWrite)
            .await
            .unwrap()
            .unwrap();

        let mk_req = |method: &str, params: serde_json::Value| RpcRequest {
            protocol_version: PROTOCOL_VERSION,
            id: "p2-1".into(),
            token: info.token.clone(),
            method: method.into(),
            params,
            client: ClientInfo {
                name: "phase2-test".into(),
                version: "1.24.0".into(),
                agent_depth: 0,
            },
        };

        // 1. releases.digest（含已读过滤口径验证 + max_items=1 截断下的全窗口真值验证）
        let mark_read = call_local_api(
            &info,
            &mk_req("releases.mark", json!({"ids": [rel_read_id], "status": "clicked"})),
        )
        .await;
        assert!(mark_read.ok);
        let digest = call_local_api(
            &info,
            &mk_req("releases.digest", json!({"hours": 24, "max_items": 1})),
        )
        .await;
        assert!(digest.ok);
        let ddata = digest.data.unwrap();
        assert_eq!(ddata["total_matched"], 2);
        assert_eq!(ddata["window_unread_count"], 1);
        assert_eq!(ddata["global_unread_count"], 1);
        assert_eq!(ddata["truncated"], true);
        assert_eq!(ddata["sources"][0]["source_id"], src_id);
        assert_eq!(ddata["sources"][0]["total_in_window"], 2);
        assert_eq!(ddata["sources"][0]["unread_in_window"], 1);
        assert_eq!(ddata["sources"][0]["releases"].as_array().unwrap().len(), 1);

        let read_only_digest = call_local_api(
            &info,
            &mk_req("releases.digest", json!({"hours": 24, "unread": false})),
        )
        .await;
        assert!(read_only_digest.ok);
        let rd = read_only_digest.data.unwrap();
        assert_eq!(rd["total_matched"], 1);
        assert_eq!(rd["window_unread_count"], 0);
        assert_eq!(rd["sources"][0]["unread_in_window"], 0);

        // 2. releases.translate（首次翻译 + 二次幂等返回 already_translated=true）
        let tr1 = call_local_api(
            &info,
            &mk_req("releases.translate", json!({"id": rel_id, "max_chars": 100})),
        )
        .await;
        assert!(tr1.ok, "translate failed: {:?}", tr1.error);
        let tr1_data = tr1.data.unwrap();
        assert_eq!(tr1_data["already_translated"], false);
        assert_eq!(tr1_data["body_translated"], "修复了重大内存泄漏问题");
        assert_eq!(emitter.state_changed_ids(), vec![0, rel_id]);

        let tr2 = call_local_api(
            &info,
            &mk_req("releases.translate", json!({"id": rel_id, "max_chars": 4})),
        )
        .await;
        assert!(tr2.ok);
        let tr2_data = tr2.data.unwrap();
        assert_eq!(tr2_data["already_translated"], true);
        assert_eq!(tr2_data["body_translated_truncated"], true);

        // 3. automation CRUD + scope 校验 + 默认 guards + 局部 patch 合并 + 实时事件同步
        let empty_scope = call_local_api(
            &info,
            &mk_req(
                "automation.create",
                json!({
                    "name": "Overbroad rule",
                    "action_config": { "instruction": "Should be rejected" }
                }),
            ),
        )
        .await;
        assert!(!empty_scope.ok);
        assert_eq!(empty_scope.error.unwrap().code, error_codes::INVALID_PARAMS);

        let created = call_local_api(
            &info,
            &mk_req(
                "automation.create",
                json!({
                    "name": "Watch major releases",
                    "conditions": { "source_types": ["github"], "exclude_prerelease": true },
                    "action_config": {
                        "instruction": "Summarize breaking changes",
                        "model": { "provider": "deepseek", "model_id": "deepseek-chat" },
                        "notify_on_finish": false,
                        "notify_only_on_failure": true
                    }
                }),
            ),
        )
        .await;
        assert!(created.ok, "create failed: {:?}", created.error);
        let created_rule = created.data.unwrap()["rule"].clone();
        let rule_id = created_rule["id"].as_i64().unwrap();
        // 继承设置页中的默认 guards (48h / 5 runs/day)
        assert_eq!(created_rule["guards"]["max_age_hours"], 48);
        assert_eq!(created_rule["guards"]["max_runs_per_day"], 5);
        assert_eq!(emitter.automation_rules_changed_count(), 1);

        let listed = call_local_api(&info, &mk_req("automation.list", json!({"enabled": true}))).await;
        assert!(listed.ok);
        assert_eq!(listed.data.unwrap()["rules"].as_array().unwrap().len(), 1);

        // 仅切换 enabled
        let toggled = call_local_api(
            &info,
            &mk_req("automation.update", json!({"id": rule_id, "enabled": false})),
        )
        .await;
        assert!(toggled.ok);
        assert_eq!(toggled.data.unwrap()["rule"]["enabled"], false);
        assert_eq!(emitter.automation_rules_changed_count(), 2);

        // 局部更新名称、指令与 conditions：不得清空已有 model / notify_* / source_types
        let updated = call_local_api(
            &info,
            &mk_req(
                "automation.update",
                json!({
                    "id": rule_id,
                    "name": "Watch major v2",
                    "conditions": { "title_keywords": ["security"] },
                    "action_config": { "instruction": "Check security impact" }
                }),
            ),
        )
        .await;
        assert!(updated.ok, "update failed: {:?}", updated.error);
        let updated_rule = updated.data.unwrap()["rule"].clone();
        assert_eq!(updated_rule["name"], "Watch major v2");
        assert_eq!(updated_rule["action_config"]["instruction"], "Check security impact");
        assert_eq!(updated_rule["action_config"]["model"]["model_id"], "deepseek-chat");
        assert_eq!(updated_rule["action_config"]["notify_on_finish"], false);
        assert_eq!(updated_rule["action_config"]["notify_only_on_failure"], true);
        assert_eq!(updated_rule["conditions"]["source_types"], json!(["github"]));
        assert_eq!(updated_rule["conditions"]["exclude_prerelease"], true);
        assert_eq!(updated_rule["conditions"]["title_keywords"], json!(["security"]));

        // 显式传 null 可清空可选字段 model
        let cleared_model = call_local_api(
            &info,
            &mk_req(
                "automation.update",
                json!({
                    "id": rule_id,
                    "action_config": { "model": null }
                }),
            ),
        )
        .await;
        assert!(cleared_model.ok);
        assert!(cleared_model.data.unwrap()["rule"]["action_config"]["model"].is_null());

        // runs 列表查询
        let runs = call_local_api(&info, &mk_req("automation.runs", json!({"rule_id": rule_id}))).await;
        assert!(runs.ok);
        assert_eq!(runs.meta.unwrap().total, Some(0));

        // 内置 Agent (depth > 0) 不允许删改自动化规则
        let mut nested_del = mk_req("automation.delete", json!({"id": rule_id}));
        nested_del.client.agent_depth = 1;
        let blocked = call_local_api(&info, &nested_del).await;
        assert!(!blocked.ok);
        assert_eq!(blocked.error.unwrap().code, error_codes::RECURSION_BLOCKED);

        // 删除规则 + 删除不存在的规则返回 NOT_FOUND
        let deleted = call_local_api(&info, &mk_req("automation.delete", json!({"id": rule_id}))).await;
        assert!(deleted.ok);
        assert_eq!(deleted.data.unwrap()["deleted"], true);

        let missing_del = call_local_api(&info, &mk_req("automation.delete", json!({"id": rule_id}))).await;
        assert!(!missing_del.ok);
        assert_eq!(missing_del.error.unwrap().code, error_codes::NOT_FOUND);

        manager.shutdown().await;
        let _ = std::fs::remove_dir_all(&test_dir);
    }

    fn make_simple_ctx(pool: &DbPool, manager: &LocalApiManager) -> Arc<HandlerContext> {
        Arc::new(HandlerContext {
            db: pool.clone(),
            next_poll_at: Arc::new(AtomicI64::new(chrono::Utc::now().timestamp() + 120)),
            deepseek_semaphore: Arc::new(tokio::sync::Semaphore::new(2)),
            emitter: Arc::new(NoopEmitter::new()),
            poll_runner: Arc::new(MockPollRunner {
                in_progress: AtomicBool::new(false),
                fail_in_progress: AtomicBool::new(false),
            }),
            source_locks: Arc::clone(&manager.source_locks),
            translate_locks: Arc::clone(&manager.translate_locks),
            app_version: "1.24.0".into(),
        })
    }

    #[tokio::test]
    async fn stale_epoch_and_shutdown_for_exit_block_startup() {
        let pool = init_memory_pool().unwrap();
        let test_dir = std::env::temp_dir().join(format!(
            "relwatch-epoch-exit-{}-{}",
            std::process::id(),
            generate_hex_bytes(4)
        ));
        let discovery = test_dir.join("ipc.json");
        let manager = LocalApiManager::new();
        let ctx = make_simple_ctx(&pool, &manager);

        let initial_epoch = manager.epoch.load(Ordering::Acquire);
        // 模拟在 setup 异步启动拿到锁之前发生了一次 shutdown（如备份导入）
        manager.shutdown().await;
        let skipped = manager
            .apply_mode_with_context_inner(
                Arc::clone(&ctx),
                discovery.clone(),
                LocalApiMode::ReadWrite,
                Some(initial_epoch),
            )
            .await
            .unwrap();
        assert!(skipped.is_none(), "过期 epoch 启动任务必须被静默跳过");
        assert_eq!(manager.current_mode(), LocalApiMode::Off);
        assert!(!discovery.exists());

        // 退出墓碑生效后，任何启用请求必须被拒绝且不写 ipc.json
        manager.shutdown_for_exit().await;
        let err = manager
            .apply_mode_with_context(ctx, discovery.clone(), LocalApiMode::ReadOnly)
            .await
            .expect_err("shutdown_for_exit 后不得再启动控制面");
        assert!(err.to_string().contains("shutting down"));
        assert_eq!(manager.current_mode(), LocalApiMode::Off);
        assert!(!discovery.exists());

        let _ = std::fs::remove_dir_all(&test_dir);
    }

    #[tokio::test]
    async fn startup_failure_leaves_runtime_mode_off() {
        let pool = init_memory_pool().unwrap();
        let test_dir = std::env::temp_dir().join(format!(
            "relwatch-startup-fail-{}-{}",
            std::process::id(),
            generate_hex_bytes(4)
        ));
        // 将 discovery_path 指向一个已存在的目录，强制 write_discovery_atomic 失败
        let bad_discovery_path = test_dir.join("dir_as_file");
        std::fs::create_dir_all(&bad_discovery_path).unwrap();

        let manager = LocalApiManager::new();
        let ctx = make_simple_ctx(&pool, &manager);
        // 模拟旧 mode 为 ReadWrite 但无活跃监听器的状态
        if let Ok(mut g) = manager.mode.write() {
            *g = LocalApiMode::ReadWrite;
        }

        let res = manager
            .apply_mode_with_context(ctx, bad_discovery_path, LocalApiMode::ReadWrite)
            .await;
        assert!(res.is_err(), "写发现文件失败应返回 Err");
        assert_eq!(
            manager.current_mode(),
            LocalApiMode::Off,
            "启动失败且无活跃监听时，current_mode() 必须如实置为 Off"
        );

        let _ = std::fs::remove_dir_all(&test_dir);
    }
}
