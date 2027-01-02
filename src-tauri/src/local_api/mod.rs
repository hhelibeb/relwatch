pub mod cli_setup;
pub mod guard;
pub mod handlers;
pub mod registry;
pub mod transport;

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicI64, AtomicU64, Ordering};
use std::sync::{Arc, RwLock};

use rand::TryRng;
use relwatch_ipc::{
    remove_discovery_if_matches, write_discovery_atomic, DiscoveryInfo, LocalApiMode,
    TransportKind, DEFAULT_DISCOVERY_FILENAME, DEFAULT_INTERNAL_DISCOVERY_FILENAME,
    PROTOCOL_VERSION,
};
use tokio::sync::{watch, Mutex};

use crate::agent_gate::AgentRuntimeTracker;
use crate::db::DbPool;
use crate::types::Emitter;

use self::guard::{LocalApiPolicy, ReleaseTranslateLocks, SourceCheckLocks};
use self::handlers::{HandlerContext, TauriPollRunner};
use self::transport::{serve_endpoint, LocalApiAuthState, ServerRuntime};

struct ActiveServer {
    shutdown_tx: watch::Sender<bool>,
    task: tauri::async_runtime::JoinHandle<()>,
    running: Arc<AtomicBool>,
    external_discovery_path: PathBuf,
    external_info: DiscoveryInfo,
    internal_discovery_path: PathBuf,
    internal_info: DiscoveryInfo,
    #[cfg(unix)]
    socket_path: PathBuf,
    #[cfg(unix)]
    owned_socket_dir: Option<PathBuf>,
}

const STARTUP_READY_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(5);

enum PolicyUpdate {
    Full(LocalApiPolicy),
    External(LocalApiMode),
    Internal(LocalApiMode),
}

/// 主进程本地控制面生命周期管理器：支持外部通道与内置 Agent 通道独立热切换
/// （off / read_only / read_write），以及应用退出时的优雅停机和双发现文件清理。
pub struct LocalApiManager {
    auth_state: Arc<RwLock<LocalApiAuthState>>,
    active: Mutex<Option<ActiveServer>>,
    /// 每次显式切换或关停递增：用于作废在锁外排队的过期启动任务，并避免已退出旧监听覆盖新模式。
    epoch: Arc<AtomicU64>,
    /// 应用退出墓碑：置 true 后拒绝再拉起任何新监听，防止退出期残留指向死进程的发现文件。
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
            auth_state: Arc::new(RwLock::new(LocalApiAuthState::default())),
            active: Mutex::new(None),
            epoch: Arc::new(AtomicU64::new(0)),
            shutting_down: AtomicBool::new(false),
            source_locks: Arc::new(SourceCheckLocks::default()),
            translate_locks: Arc::new(ReleaseTranslateLocks::default()),
        }
    }

    pub fn current_policy(&self) -> LocalApiPolicy {
        self.auth_state
            .read()
            .map(|g| g.policy)
            .unwrap_or_default()
    }

    pub fn current_mode(&self) -> LocalApiMode {
        self.current_policy().external
    }

    #[cfg(test)]
    pub fn current_internal_mode(&self) -> LocalApiMode {
        self.current_policy().internal
    }

    pub fn translate_locks(&self) -> Arc<ReleaseTranslateLocks> {
        Arc::clone(&self.translate_locks)
    }

    fn build_app_context(
        &self,
        app: tauri::AppHandle,
        db: DbPool,
        next_poll_at: Arc<AtomicI64>,
        deepseek_semaphore: Arc<crate::agent_gate::ConcurrencyGate>,
        agent_runtime: Arc<AgentRuntimeTracker>,
    ) -> (Arc<HandlerContext>, PathBuf, PathBuf) {
        let data_dir = crate::db::init::app_data_dir();
        let external_path = data_dir.join(DEFAULT_DISCOVERY_FILENAME);
        let internal_path = data_dir.join(DEFAULT_INTERNAL_DISCOVERY_FILENAME);
        let ctx = Arc::new(HandlerContext {
            db,
            next_poll_at,
            deepseek_semaphore,
            emitter: Arc::new(app.clone()) as Arc<dyn Emitter>,
            poll_runner: Arc::new(TauriPollRunner::new(app)),
            source_locks: Arc::clone(&self.source_locks),
            translate_locks: Arc::clone(&self.translate_locks),
            agent_runtime,
            app_version: env!("CARGO_PKG_VERSION").to_string(),
        });
        (ctx, external_path, internal_path)
    }

    /// 供 Tauri 同步 `setup` 钩子调用：在后台异步启动控制面，不阻塞主 UI 线程。
    /// 若在异步任务真正进入锁之前已经发生过 `shutdown()` / 策略切换 / 应用退出，则自动放弃。
    pub fn spawn_apply_policy_for_app(
        self: &Arc<Self>,
        app: tauri::AppHandle,
        db: DbPool,
        next_poll_at: Arc<AtomicI64>,
        deepseek_semaphore: Arc<crate::agent_gate::ConcurrencyGate>,
        agent_runtime: Arc<AgentRuntimeTracker>,
        policy: LocalApiPolicy,
    ) {
        let expected_epoch = self.epoch.load(Ordering::Acquire);
        let manager = Arc::clone(self);
        tauri::async_runtime::spawn(async move {
            let (ctx, external_path, internal_path) = manager.build_app_context(
                app,
                db,
                next_poll_at,
                deepseek_semaphore,
                agent_runtime,
            );
            if let Err(e) = manager
                .apply_policy_update_inner(
                    ctx,
                    external_path,
                    internal_path,
                    PolicyUpdate::Full(policy),
                    Some(expected_epoch),
                )
                .await
            {
                log::error!("local_api: 启动时应用策略 {:?} 失败: {}", policy, e);
            }
        });
    }

    /// 按完整策略热切换控制面状态（例如备份失败恢复前快照）。
    pub async fn apply_policy_for_app(
        &self,
        app: tauri::AppHandle,
        db: DbPool,
        next_poll_at: Arc<AtomicI64>,
        deepseek_semaphore: Arc<crate::agent_gate::ConcurrencyGate>,
        agent_runtime: Arc<AgentRuntimeTracker>,
        policy: LocalApiPolicy,
    ) -> std::io::Result<()> {
        let (ctx, external_path, internal_path) =
            self.build_app_context(app, db, next_poll_at, deepseek_semaphore, agent_runtime);
        self.apply_policy_update_inner(
            ctx,
            external_path,
            internal_path,
            PolicyUpdate::Full(policy),
            None,
        )
        .await
        .map(|_| ())
    }

    /// 仅热切换外部控制面模式（锁内保留当前内置 Agent 通道策略）。
    pub async fn apply_external_mode_for_app(
        &self,
        app: tauri::AppHandle,
        db: DbPool,
        next_poll_at: Arc<AtomicI64>,
        deepseek_semaphore: Arc<crate::agent_gate::ConcurrencyGate>,
        agent_runtime: Arc<AgentRuntimeTracker>,
        mode: LocalApiMode,
    ) -> std::io::Result<()> {
        let (ctx, external_path, internal_path) =
            self.build_app_context(app, db, next_poll_at, deepseek_semaphore, agent_runtime);
        self.apply_policy_update_inner(
            ctx,
            external_path,
            internal_path,
            PolicyUpdate::External(mode),
            None,
        )
        .await
        .map(|_| ())
    }

    /// 仅热切换内置 Agent 本地控制面模式（锁内保留当前外部通道策略）。
    pub async fn apply_internal_mode_for_app(
        &self,
        app: tauri::AppHandle,
        db: DbPool,
        next_poll_at: Arc<AtomicI64>,
        deepseek_semaphore: Arc<crate::agent_gate::ConcurrencyGate>,
        agent_runtime: Arc<AgentRuntimeTracker>,
        mode: LocalApiMode,
    ) -> std::io::Result<()> {
        let (ctx, external_path, internal_path) =
            self.build_app_context(app, db, next_poll_at, deepseek_semaphore, agent_runtime);
        self.apply_policy_update_inner(
            ctx,
            external_path,
            internal_path,
            PolicyUpdate::Internal(mode),
            None,
        )
        .await
        .map(|_| ())
    }

    /// 供生产与测试共用的可注入核心入口（单外部通道便捷封装）。
    #[cfg(test)]
    pub async fn apply_mode_with_context(
        &self,
        ctx: Arc<HandlerContext>,
        discovery_path: PathBuf,
        mode: LocalApiMode,
    ) -> std::io::Result<Option<DiscoveryInfo>> {
        let internal_path = discovery_path.with_file_name(DEFAULT_INTERNAL_DISCOVERY_FILENAME);
        let (ext, _) = self
            .apply_policy_update_inner(
                ctx,
                discovery_path,
                internal_path,
                PolicyUpdate::Full(LocalApiPolicy {
                    external: mode,
                    internal: LocalApiMode::Off,
                }),
                None,
            )
            .await?;
        Ok(ext)
    }

    #[cfg(test)]
    pub async fn apply_policy_with_context(
        &self,
        ctx: Arc<HandlerContext>,
        external_discovery_path: PathBuf,
        internal_discovery_path: PathBuf,
        policy: LocalApiPolicy,
    ) -> std::io::Result<(Option<DiscoveryInfo>, Option<DiscoveryInfo>)> {
        self.apply_policy_update_inner(
            ctx,
            external_discovery_path,
            internal_discovery_path,
            PolicyUpdate::Full(policy),
            None,
        )
        .await
    }

    #[cfg(test)]
    pub async fn apply_external_mode_with_context(
        &self,
        ctx: Arc<HandlerContext>,
        external_discovery_path: PathBuf,
        internal_discovery_path: PathBuf,
        mode: LocalApiMode,
    ) -> std::io::Result<(Option<DiscoveryInfo>, Option<DiscoveryInfo>)> {
        self.apply_policy_update_inner(
            ctx,
            external_discovery_path,
            internal_discovery_path,
            PolicyUpdate::External(mode),
            None,
        )
        .await
    }

    #[cfg(test)]
    pub async fn apply_internal_mode_with_context(
        &self,
        ctx: Arc<HandlerContext>,
        external_discovery_path: PathBuf,
        internal_discovery_path: PathBuf,
        mode: LocalApiMode,
    ) -> std::io::Result<(Option<DiscoveryInfo>, Option<DiscoveryInfo>)> {
        self.apply_policy_update_inner(
            ctx,
            external_discovery_path,
            internal_discovery_path,
            PolicyUpdate::Internal(mode),
            None,
        )
        .await
    }

    async fn apply_policy_update_inner(
        &self,
        ctx: Arc<HandlerContext>,
        external_discovery_path: PathBuf,
        internal_discovery_path: PathBuf,
        update: PolicyUpdate,
        expected_epoch: Option<u64>,
    ) -> std::io::Result<(Option<DiscoveryInfo>, Option<DiscoveryInfo>)> {
        let mut active_guard = self.active.lock().await;

        if let Some(expected) = expected_epoch {
            if self.shutting_down.load(Ordering::Acquire)
                || self.epoch.load(Ordering::Acquire) != expected
            {
                return Ok((None, None));
            }
        }

        let prev_policy = self.current_policy();
        let next_policy = match update {
            PolicyUpdate::Full(p) => p,
            PolicyUpdate::External(external) => LocalApiPolicy {
                external,
                internal: prev_policy.internal,
            },
            PolicyUpdate::Internal(internal) => LocalApiPolicy {
                external: prev_policy.external,
                internal,
            },
        };

        if self.shutting_down.load(Ordering::Acquire) && next_policy.any_enabled() {
            return Err(std::io::Error::other("Local API manager is shutting down"));
        }

        let current_epoch = self.epoch.fetch_add(1, Ordering::AcqRel) + 1;

        if !next_policy.any_enabled() {
            if let Ok(mut guard) = self.auth_state.write() {
                *guard = LocalApiAuthState::default();
            }
            stop_active_locked(&mut active_guard);
            return Ok((None, None));
        }

        if let Some(ref mut active) = *active_guard {
            if active.running.load(Ordering::Acquire) {
                let prev_ext_token = active.external_info.token.clone();
                let prev_int_token = active.internal_info.token.clone();
                let prev_state = self
                    .auth_state
                    .read()
                    .map(|g| g.clone())
                    .unwrap_or_default();

                // 仅在通道发生 Off <-> On 开关切换时轮换对应 token，防止此前已关闭通道的旧 token 复活；
                // ReadOnly <-> ReadWrite 同通道热切保持 token 不变，避免正在连接的客户端中断。
                if prev_policy.external.is_enabled() != next_policy.external.is_enabled() {
                    active.external_info.token = generate_hex_bytes(32);
                }
                if prev_policy.internal.is_enabled() != next_policy.internal.is_enabled() {
                    active.internal_info.token = generate_hex_bytes(32);
                }

                // 先原子更新内存鉴权状态，再同步发现文件：
                // - 关闭通道立刻失效（无 fail-open 窗口）
                // - 新开启通道的新 token 落盘前无人知晓，落盘瞬间立即可用（无 UNAUTHORIZED 竞态）
                if let Ok(mut guard) = self.auth_state.write() {
                    *guard = LocalApiAuthState {
                        policy: next_policy,
                        external_token: active.external_info.token.clone(),
                        internal_token: active.internal_info.token.clone(),
                    };
                }

                if let Err(e) = sync_discovery_files(next_policy, active) {
                    // 发现文件同步失败时在同一把 active 锁内补偿回滚，绝不波及另一条已运行通道
                    active.external_info.token = prev_ext_token;
                    active.internal_info.token = prev_int_token;
                    if let Ok(mut guard) = self.auth_state.write() {
                        *guard = prev_state;
                    }
                    let _ = sync_discovery_files(prev_policy, active);
                    return Err(e);
                }

                let ext = next_policy
                    .external
                    .is_enabled()
                    .then(|| active.external_info.clone());
                let int = next_policy
                    .internal
                    .is_enabled()
                    .then(|| active.internal_info.clone());
                return Ok((ext, int));
            }
            // 旧任务已异常退出，先清理残留记录再重建
            stop_active_locked(&mut active_guard);
        }

        let external_token = generate_hex_bytes(32);
        let internal_token = generate_hex_bytes(32);
        if let Ok(mut guard) = self.auth_state.write() {
            *guard = LocalApiAuthState {
                policy: next_policy,
                external_token: external_token.clone(),
                internal_token: internal_token.clone(),
            };
        }
        // 管道/socket 名称使用独立随机后缀，避免在全局命名空间泄露 token 前缀
        let endpoint_suffix = generate_hex_bytes(6);
        let pid = std::process::id();
        let started_at = chrono::Utc::now().to_rfc3339();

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

        let external_info = DiscoveryInfo {
            protocol_version: PROTOCOL_VERSION,
            app_version: ctx.app_version.clone(),
            pid,
            started_at: started_at.clone(),
            transport,
            endpoint: endpoint.clone(),
            token: external_token.clone(),
        };
        let internal_info = DiscoveryInfo {
            protocol_version: PROTOCOL_VERSION,
            app_version: ctx.app_version.clone(),
            pid,
            started_at,
            transport,
            endpoint: endpoint.clone(),
            token: internal_token.clone(),
        };

        let runtime = Arc::new(ServerRuntime {
            auth_state: Arc::clone(&self.auth_state),
            ctx,
        });
        let (shutdown_tx, shutdown_rx) = watch::channel(false);
        let running = Arc::new(AtomicBool::new(true));
        let running_for_task = Arc::clone(&running);
        let auth_state_for_task = Arc::clone(&self.auth_state);
        let epoch_for_task = Arc::clone(&self.epoch);
        let endpoint_for_task = endpoint;
        let ext_discovery_for_task = external_discovery_path.clone();
        let int_discovery_for_task = internal_discovery_path.clone();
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
                    if let Ok(mut guard) = auth_state_for_task.write() {
                        *guard = LocalApiAuthState::default();
                    }
                }
                let _ = remove_discovery_if_matches(
                    &ext_discovery_for_task,
                    std::process::id(),
                    Some(&endpoint_for_task),
                );
                let _ = remove_discovery_if_matches(
                    &int_discovery_for_task,
                    std::process::id(),
                    Some(&endpoint_for_task),
                );
            }
        });

        // 异步等待首个 Named Pipe 实例创建 / UnixListener::bind 完成后再发布发现文件，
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
            if let Ok(mut guard) = self.auth_state.write() {
                *guard = LocalApiAuthState::default();
            }
            #[cfg(unix)]
            cleanup_unix_socket(&socket_path, owned_socket_dir.as_deref());
            return Err(e);
        }

        let active = ActiveServer {
            shutdown_tx,
            task,
            running,
            external_discovery_path,
            external_info: external_info.clone(),
            internal_discovery_path,
            internal_info: internal_info.clone(),
            #[cfg(unix)]
            socket_path,
            #[cfg(unix)]
            owned_socket_dir,
        };

        if let Err(e) = sync_discovery_files(next_policy, &active) {
            let _ = active.shutdown_tx.send(true);
            active.task.abort();
            active.running.store(false, Ordering::Release);
            let _ = remove_discovery_if_matches(
                &active.external_discovery_path,
                pid,
                Some(&active.external_info.endpoint),
            );
            let _ = remove_discovery_if_matches(
                &active.internal_discovery_path,
                pid,
                Some(&active.internal_info.endpoint),
            );
            if let Ok(mut guard) = self.auth_state.write() {
                *guard = LocalApiAuthState::default();
            }
            #[cfg(unix)]
            cleanup_unix_socket(&active.socket_path, active.owned_socket_dir.as_deref());
            return Err(e);
        }

        *active_guard = Some(active);

        let ext = next_policy.external.is_enabled().then_some(external_info);
        let int = next_policy.internal.is_enabled().then_some(internal_info);
        Ok((ext, int))
    }

    pub async fn shutdown(&self) {
        self.epoch.fetch_add(1, Ordering::AcqRel);
        let taken = {
            let mut active_guard = self.active.lock().await;
            self.epoch.fetch_add(1, Ordering::AcqRel);
            if let Ok(mut guard) = self.auth_state.write() {
                *guard = LocalApiAuthState::default();
            }
            active_guard.take()
        };
        if let Some(active) = taken {
            let _ = active.shutdown_tx.send(true);
            let _ = tokio::time::timeout(std::time::Duration::from_millis(500), active.task).await;
            active.running.store(false, Ordering::Release);
            let _ = remove_discovery_if_matches(
                &active.external_discovery_path,
                std::process::id(),
                Some(&active.external_info.endpoint),
            );
            let _ = remove_discovery_if_matches(
                &active.internal_discovery_path,
                std::process::id(),
                Some(&active.internal_info.endpoint),
            );
            #[cfg(unix)]
            cleanup_unix_socket(&active.socket_path, active.owned_socket_dir.as_deref());
        }
    }

    /// 应用退出专用关停：置位退出墓碑后关停活跃服务，防止尚未启动完成的后台任务在退出后残留发现文件。
    pub async fn shutdown_for_exit(&self) {
        self.shutting_down.store(true, Ordering::Release);
        self.shutdown().await;
    }
}

fn discovery_matches_disk(path: &std::path::Path, expected: &DiscoveryInfo) -> bool {
    let Ok(existing) = relwatch_ipc::read_discovery(path) else {
        return false;
    };
    existing.protocol_version == expected.protocol_version
        && existing.pid == expected.pid
        && existing.endpoint == expected.endpoint
        && existing.token == expected.token
}

fn sync_discovery_files(policy: LocalApiPolicy, active: &ActiveServer) -> std::io::Result<()> {
    let pid = std::process::id();
    if policy.external.is_enabled() {
        if !discovery_matches_disk(&active.external_discovery_path, &active.external_info) {
            write_discovery_atomic(&active.external_discovery_path, &active.external_info)?;
        }
    } else {
        let _ = remove_discovery_if_matches(
            &active.external_discovery_path,
            pid,
            Some(&active.external_info.endpoint),
        );
    }

    if policy.internal.is_enabled() {
        if !discovery_matches_disk(&active.internal_discovery_path, &active.internal_info) {
            write_discovery_atomic(&active.internal_discovery_path, &active.internal_info)?;
        }
    } else {
        let _ = remove_discovery_if_matches(
            &active.internal_discovery_path,
            pid,
            Some(&active.internal_info.endpoint),
        );
    }

    Ok(())
}

fn stop_active_locked(active_guard: &mut Option<ActiveServer>) {
    if let Some(active) = active_guard.take() {
        let _ = active.shutdown_tx.send(true);
        active.task.abort();
        active.running.store(false, Ordering::Release);
        let _ = remove_discovery_if_matches(
            &active.external_discovery_path,
            std::process::id(),
            Some(&active.external_info.endpoint),
        );
        let _ = remove_discovery_if_matches(
            &active.internal_discovery_path,
            std::process::id(),
            Some(&active.internal_info.endpoint),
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
    rand::rngs::SysRng
        .try_fill_bytes(&mut buf)
        .expect("OS CSPRNG unavailable");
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
        last_suppress: std::sync::Mutex<Option<bool>>,
    }

    impl MockPollRunner {
        fn new(in_progress: bool, fail_in_progress: bool) -> Self {
            Self {
                in_progress: AtomicBool::new(in_progress),
                fail_in_progress: AtomicBool::new(fail_in_progress),
                last_suppress: std::sync::Mutex::new(None),
            }
        }
    }

    #[async_trait]
    impl PollRunner for MockPollRunner {
        async fn trigger_poll(&self, suppress_automation: bool) -> Result<crate::types::PollResult, String> {
            *self.last_suppress.lock().unwrap() = Some(suppress_automation);
            if self.fail_in_progress.load(Ordering::Relaxed) {
                return Err("err.poll_in_progress".into());
            }
            Ok(crate::types::PollResult {
                new_releases: vec![],
            })
        }

        async fn check_single_source(
            &self,
            _source_id: i64,
            suppress_automation: bool,
        ) -> Result<crate::types::PollResult, String> {
            *self.last_suppress.lock().unwrap() = Some(suppress_automation);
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
        let poll_runner = Arc::new(MockPollRunner::new(false, false));
        let manager = LocalApiManager::new();
        let next_poll = Arc::new(AtomicI64::new(chrono::Utc::now().timestamp() + 120));
        let ctx = Arc::new(HandlerContext {
            db: pool.clone(),
            next_poll_at: next_poll,
            deepseek_semaphore: crate::agent_gate::ConcurrencyGate::new_ai(2),
            emitter: emitter.clone(),
            poll_runner: poll_runner.clone(),
            source_locks: Arc::clone(&manager.source_locks),
            translate_locks: Arc::clone(&manager.translate_locks),
            agent_runtime: Arc::new(AgentRuntimeTracker::new()),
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

        // 外部嵌套 Agent (external token + agent_depth > 0) 即使内置通道关闭，仍按外部策略裁剪 capabilities，
        // 自动隐藏 poll.run / sources.add 等递归高危方法，避免破坏既有外部嵌套调用契约。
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
            deepseek_semaphore: crate::agent_gate::ConcurrencyGate::new_ai(2),
            emitter: Arc::new(NoopEmitter::new()),
            poll_runner: Arc::new(MockPollRunner::new(false, false)),
            source_locks: Arc::clone(&manager.source_locks),
            translate_locks: Arc::clone(&manager.translate_locks),
            agent_runtime: Arc::new(AgentRuntimeTracker::new()),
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
            deepseek_semaphore: crate::agent_gate::ConcurrencyGate::new_ai(2),
            emitter: Arc::new(NoopEmitter::new()),
            poll_runner: Arc::new(MockPollRunner::new(false, false)),
            source_locks: Arc::clone(&manager.source_locks),
            translate_locks: Arc::clone(&manager.translate_locks),
            agent_runtime: Arc::new(AgentRuntimeTracker::new()),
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
            crate::db::releases::set_ai_summary(&conn, rid, "重大修复").unwrap();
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
            crate::db::releases::set_ai_summary(&conn, rid_read, "小修").unwrap();
            // 调整自动化默认 guards，验证 automation.create 会继承设置默认值
            let mut auto_settings = crate::db::automation::load_automation_settings(&conn).unwrap();
            auto_settings.default_max_age_hours = 48;
            auto_settings.default_max_runs_per_day = 5;
            crate::db::automation::save_automation_settings(&mut conn, &auto_settings).unwrap();
            (sid, rid, rid_read)
        };

        let emitter = Arc::new(NoopEmitter::new());
        let poll_runner = Arc::new(MockPollRunner::new(false, false));
        let manager = LocalApiManager::new();
        let ctx = Arc::new(HandlerContext {
            db: pool.clone(),
            next_poll_at: Arc::new(AtomicI64::new(chrono::Utc::now().timestamp() + 60)),
            deepseek_semaphore: crate::agent_gate::ConcurrencyGate::new_ai(2),
            emitter: emitter.clone(),
            poll_runner,
            source_locks: Arc::clone(&manager.source_locks),
            translate_locks: Arc::clone(&manager.translate_locks),
            agent_runtime: Arc::new(AgentRuntimeTracker::new()),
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
            deepseek_semaphore: crate::agent_gate::ConcurrencyGate::new_ai(2),
            emitter: Arc::new(NoopEmitter::new()),
            poll_runner: Arc::new(MockPollRunner::new(false, false)),
            source_locks: Arc::clone(&manager.source_locks),
            translate_locks: Arc::clone(&manager.translate_locks),
            agent_runtime: Arc::new(AgentRuntimeTracker::new()),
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
        let internal_discovery = test_dir.join(DEFAULT_INTERNAL_DISCOVERY_FILENAME);
        let (skipped_ext, skipped_int) = manager
            .apply_policy_update_inner(
                Arc::clone(&ctx),
                discovery.clone(),
                internal_discovery.clone(),
                PolicyUpdate::Full(LocalApiPolicy {
                    external: LocalApiMode::ReadWrite,
                    internal: LocalApiMode::Off,
                }),
                Some(initial_epoch),
            )
            .await
            .unwrap();
        assert!(skipped_ext.is_none() && skipped_int.is_none(), "过期 epoch 启动任务必须被静默跳过");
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
        if let Ok(mut g) = manager.auth_state.write() {
            g.policy.external = LocalApiMode::ReadWrite;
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

    #[tokio::test]
    async fn dual_channel_internal_agent_and_runtime_recursion_guard_e2e() {
        let pool = init_memory_pool().unwrap();
        let rel_id = {
            let conn = pool.get().unwrap();
            let sid = crate::db::sources::add_source(&conn, "github", "org", "proj", "d").unwrap();
            crate::db::releases::insert_release(
                &conn,
                sid,
                "v1.0.0",
                "Release 1.0",
                "https://example.com/1",
                "2026-12-12T00:00:00Z",
                false,
                Some("body"),
            )
            .unwrap()
        };

        let poll_runner = Arc::new(MockPollRunner::new(false, false));
        let agent_runtime = Arc::new(AgentRuntimeTracker::new());
        let manager = LocalApiManager::new();
        let ctx = Arc::new(HandlerContext {
            db: pool.clone(),
            next_poll_at: Arc::new(AtomicI64::new(chrono::Utc::now().timestamp() + 60)),
            deepseek_semaphore: crate::agent_gate::ConcurrencyGate::new_ai(2),
            emitter: Arc::new(NoopEmitter::new()),
            poll_runner: poll_runner.clone(),
            source_locks: Arc::clone(&manager.source_locks),
            translate_locks: Arc::clone(&manager.translate_locks),
            agent_runtime: agent_runtime.clone(),
            app_version: "1.25.0".into(),
        });

        let test_dir = std::env::temp_dir().join(format!(
            "relwatch-dual-e2e-{}-{}",
            std::process::id(),
            generate_hex_bytes(4)
        ));
        let ext_path = test_dir.join("ipc.json");
        let int_path = test_dir.join("ipc-internal.json");

        // 1. 仅开启内置 Agent 只读反查（外部 Off）
        let (ext_info, int_info) = manager
            .apply_policy_with_context(
                ctx.clone(),
                ext_path.clone(),
                int_path.clone(),
                LocalApiPolicy {
                    external: LocalApiMode::Off,
                    internal: LocalApiMode::ReadOnly,
                },
            )
            .await
            .unwrap();
        assert!(ext_info.is_none());
        assert!(!ext_path.exists());
        let int_info = int_info.expect("internal discovery written");
        assert!(int_path.exists());

        // 内部只读可查 system.capabilities（仅含只读且允许内部 Agent 的方法）
        let caps_resp = call_local_api(
            &int_info,
            &RpcRequest {
                protocol_version: PROTOCOL_VERSION,
                id: "int-caps".into(),
                token: int_info.token.clone(),
                method: "system.capabilities".into(),
                params: json!({}),
                client: ClientInfo {
                    name: "pi".into(),
                    version: "1".into(),
                    agent_depth: 0, // 即使伪造 0 也按内部通道裁决
                },
            },
        )
        .await;
        assert!(caps_resp.ok);
        let caps_data = caps_resp.data.unwrap();
        assert_eq!(caps_data["mode"], "read_only");
        let cap_names: Vec<&str> = caps_data["capabilities"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(|c| c["method"].as_str())
            .collect();
        assert!(cap_names.contains(&"releases.list"));
        assert!(!cap_names.contains(&"releases.mark"));
        assert!(!cap_names.contains(&"poll.run"));

        // 内部只读拒绝 releases.mark
        let denied_mark = call_local_api(
            &int_info,
            &RpcRequest {
                protocol_version: PROTOCOL_VERSION,
                id: "int-mark-denied".into(),
                token: int_info.token.clone(),
                method: "releases.mark".into(),
                params: json!({ "ids": [rel_id], "status": "clicked" }),
                client: ClientInfo::default(),
            },
        )
        .await;
        assert!(!denied_mark.ok);
        assert_eq!(denied_mark.error.unwrap().code, error_codes::PERMISSION_DENIED);

        // 2. 热升级内部通道为 ReadWrite + 外部通道为 ReadWrite
        let (ext_info, int_info_rw) = manager
            .apply_policy_with_context(
                ctx.clone(),
                ext_path.clone(),
                int_path.clone(),
                LocalApiPolicy {
                    external: LocalApiMode::ReadWrite,
                    internal: LocalApiMode::ReadWrite,
                },
            )
            .await
            .unwrap();
        let ext_info = ext_info.expect("external discovery written");
        let int_info_rw = int_info_rw.expect("internal discovery preserved");
        assert!(ext_path.exists());
        assert_ne!(ext_info.token, int_info_rw.token);

        // 内部读写允许安全写 releases.mark，但仍拒绝 poll.run
        let ok_mark = call_local_api(
            &int_info_rw,
            &RpcRequest {
                protocol_version: PROTOCOL_VERSION,
                id: "int-mark-ok".into(),
                token: int_info_rw.token.clone(),
                method: "releases.mark".into(),
                params: json!({ "ids": [rel_id], "status": "clicked" }),
                client: ClientInfo::default(),
            },
        )
        .await;
        assert!(ok_mark.ok);

        let blocked_poll = call_local_api(
            &int_info_rw,
            &RpcRequest {
                protocol_version: PROTOCOL_VERSION,
                id: "int-poll-blocked".into(),
                token: int_info_rw.token.clone(),
                method: "poll.run".into(),
                params: json!({}),
                client: ClientInfo::default(),
            },
        )
        .await;
        assert!(!blocked_poll.ok);
        assert_eq!(
            blocked_poll.error.unwrap().code,
            error_codes::RECURSION_BLOCKED
        );

        // 3. 工作区交互式聊天活跃期间，外部正常 poll.run 不误杀自动化（suppress_automation = false）
        let _chat_active = agent_runtime.enter_agent_run();
        let ext_poll_chat = call_local_api(
            &ext_info,
            &RpcRequest {
                protocol_version: PROTOCOL_VERSION,
                id: "ext-poll-during-chat".into(),
                token: ext_info.token.clone(),
                method: "poll.run".into(),
                params: json!({}),
                client: ClientInfo::default(),
            },
        )
        .await;
        assert!(ext_poll_chat.ok);
        assert_eq!(*poll_runner.last_suppress.lock().unwrap(), Some(false));
        drop(_chat_active);

        // 活跃自动化任务期间，外部 token 调用 poll.run 必须向 PollRunner 传递 suppress_automation = true
        let _auto_active = agent_runtime.enter_automation_run();
        let ext_poll = call_local_api(
            &ext_info,
            &RpcRequest {
                protocol_version: PROTOCOL_VERSION,
                id: "ext-poll-suppressed".into(),
                token: ext_info.token.clone(),
                method: "poll.run".into(),
                params: json!({}),
                client: ClientInfo::default(),
            },
        )
        .await;
        assert!(ext_poll.ok);
        assert_eq!(*poll_runner.last_suppress.lock().unwrap(), Some(true));
        drop(_auto_active);

        // 无活跃自动化任务时，外部 poll.run 传递 suppress_automation = false
        let ext_poll_normal = call_local_api(
            &ext_info,
            &RpcRequest {
                protocol_version: PROTOCOL_VERSION,
                id: "ext-poll-normal".into(),
                token: ext_info.token.clone(),
                method: "poll.run".into(),
                params: json!({}),
                client: ClientInfo::default(),
            },
        )
        .await;
        assert!(ext_poll_normal.ok);
        assert_eq!(*poll_runner.last_suppress.lock().unwrap(), Some(false));

        // 4. 关闭内部通道时仅清理 ipc-internal.json，外部通道继续存活
        let (ext_still, int_gone) = manager
            .apply_policy_with_context(
                ctx,
                ext_path.clone(),
                int_path.clone(),
                LocalApiPolicy {
                    external: LocalApiMode::ReadOnly,
                    internal: LocalApiMode::Off,
                },
            )
            .await
            .unwrap();
        assert!(ext_still.is_some());
        assert!(int_gone.is_none());
        assert!(ext_path.exists());
        assert!(!int_path.exists());

        manager.shutdown().await;
        assert!(!ext_path.exists());
        let _ = std::fs::remove_dir_all(&test_dir);
    }

    #[tokio::test]
    async fn stale_discovery_files_from_crash_are_overwritten_on_startup() {
        let pool = init_memory_pool().unwrap();
        let manager = LocalApiManager::new();
        let ctx = Arc::new(HandlerContext {
            db: pool,
            next_poll_at: Arc::new(AtomicI64::new(0)),
            deepseek_semaphore: crate::agent_gate::ConcurrencyGate::new_ai(2),
            emitter: Arc::new(NoopEmitter::new()),
            poll_runner: Arc::new(MockPollRunner::new(false, false)),
            source_locks: Arc::clone(&manager.source_locks),
            translate_locks: Arc::clone(&manager.translate_locks),
            agent_runtime: Arc::new(AgentRuntimeTracker::new()),
            app_version: "1.25.0".into(),
        });

        let test_dir = std::env::temp_dir().join(format!(
            "relwatch-stale-disc-{}-{}",
            std::process::id(),
            generate_hex_bytes(4)
        ));
        let ext_path = test_dir.join("ipc.json");
        let int_path = test_dir.join("ipc-internal.json");

        // 模拟上次崩溃残留的合法发现文件（旧 pid / 旧 endpoint / 旧 token）
        let stale_ext = DiscoveryInfo {
            protocol_version: PROTOCOL_VERSION,
            app_version: "1.24.0".into(),
            pid: 999_999,
            started_at: "2026-01-01T00:00:00Z".into(),
            transport: TransportKind::NamedPipe,
            endpoint: r"\\.\pipe\relwatch-ipc-stale-ext".into(),
            token: "stale-ext-token".into(),
        };
        let stale_int = DiscoveryInfo {
            protocol_version: PROTOCOL_VERSION,
            app_version: "1.24.0".into(),
            pid: 999_999,
            started_at: "2026-01-01T00:00:00Z".into(),
            transport: TransportKind::NamedPipe,
            endpoint: r"\\.\pipe\relwatch-ipc-stale-int".into(),
            token: "stale-int-token".into(),
        };
        write_discovery_atomic(&ext_path, &stale_ext).unwrap();
        write_discovery_atomic(&int_path, &stale_int).unwrap();

        let (ext_info, int_info) = manager
            .apply_policy_with_context(
                ctx,
                ext_path.clone(),
                int_path.clone(),
                LocalApiPolicy {
                    external: LocalApiMode::ReadOnly,
                    internal: LocalApiMode::ReadOnly,
                },
            )
            .await
            .unwrap();
        let ext_info = ext_info.unwrap();
        let int_info = int_info.unwrap();

        let disk_ext = relwatch_ipc::read_discovery(&ext_path).unwrap();
        let disk_int = relwatch_ipc::read_discovery(&int_path).unwrap();
        assert_eq!(disk_ext.pid, std::process::id());
        assert_eq!(disk_ext.endpoint, ext_info.endpoint);
        assert_eq!(disk_ext.token, ext_info.token);
        assert_ne!(disk_ext.token, stale_ext.token);

        assert_eq!(disk_int.pid, std::process::id());
        assert_eq!(disk_int.endpoint, int_info.endpoint);
        assert_eq!(disk_int.token, int_info.token);
        assert_ne!(disk_int.token, stale_int.token);

        manager.shutdown().await;
        let _ = std::fs::remove_dir_all(&test_dir);
    }

    #[tokio::test]
    async fn incremental_channel_updates_isolate_each_other_and_rotate_tokens_on_toggle() {
        let pool = init_memory_pool().unwrap();
        let manager = LocalApiManager::new();
        let ctx = Arc::new(HandlerContext {
            db: pool,
            next_poll_at: Arc::new(AtomicI64::new(0)),
            deepseek_semaphore: crate::agent_gate::ConcurrencyGate::new_ai(2),
            emitter: Arc::new(NoopEmitter::new()),
            poll_runner: Arc::new(MockPollRunner::new(false, false)),
            source_locks: Arc::clone(&manager.source_locks),
            translate_locks: Arc::clone(&manager.translate_locks),
            agent_runtime: Arc::new(AgentRuntimeTracker::new()),
            app_version: "1.25.0".into(),
        });

        let test_dir = std::env::temp_dir().join(format!(
            "relwatch-inc-toggle-{}-{}",
            std::process::id(),
            generate_hex_bytes(4)
        ));
        let ext_path = test_dir.join("ipc.json");
        let int_path = test_dir.join("ipc-internal.json");

        // 1. 仅开启外部 ReadOnly
        let (ext1, int1) = manager
            .apply_external_mode_with_context(
                ctx.clone(),
                ext_path.clone(),
                int_path.clone(),
                LocalApiMode::ReadOnly,
            )
            .await
            .unwrap();
        let ext1 = ext1.unwrap();
        assert!(int1.is_none());
        assert_eq!(manager.current_mode(), LocalApiMode::ReadOnly);
        assert_eq!(manager.current_internal_mode(), LocalApiMode::Off);

        // 2. 增量开启内部 ReadOnly，不得覆盖外部模式与外部 token
        let (ext2, int2) = manager
            .apply_internal_mode_with_context(
                ctx.clone(),
                ext_path.clone(),
                int_path.clone(),
                LocalApiMode::ReadOnly,
            )
            .await
            .unwrap();
        let ext2 = ext2.unwrap();
        let int2 = int2.unwrap();
        assert_eq!(ext2.token, ext1.token);
        assert_eq!(manager.current_mode(), LocalApiMode::ReadOnly);
        assert_eq!(manager.current_internal_mode(), LocalApiMode::ReadOnly);

        // 3. 增量关闭内部通道，再重新开启内部通道 → 内部 token 必须轮换，旧内部 token 立即失效，外部 token 不变
        let (ext3, int3) = manager
            .apply_internal_mode_with_context(
                ctx.clone(),
                ext_path.clone(),
                int_path.clone(),
                LocalApiMode::Off,
            )
            .await
            .unwrap();
        assert_eq!(ext3.unwrap().token, ext1.token);
        assert!(int3.is_none());
        assert!(!int_path.exists());

        let (ext4, int4) = manager
            .apply_internal_mode_with_context(
                ctx,
                ext_path.clone(),
                int_path.clone(),
                LocalApiMode::ReadOnly,
            )
            .await
            .unwrap();
        let ext4 = ext4.unwrap();
        let int4 = int4.unwrap();
        assert_eq!(ext4.token, ext1.token);
        assert_ne!(int4.token, int2.token);

        // 旧内部 token 已被轮换，拒绝访问
        let stale_call = call_local_api(
            &int2,
            &RpcRequest {
                protocol_version: PROTOCOL_VERSION,
                id: "stale-int".into(),
                token: int2.token.clone(),
                method: "system.ping".into(),
                params: json!({}),
                client: ClientInfo::default(),
            },
        )
        .await;
        assert!(!stale_call.ok);
        assert_eq!(stale_call.error.unwrap().code, error_codes::UNAUTHORIZED);

        // 新内部 token 与未变动的外部 token 均可正常访问
        let fresh_int_call = call_local_api(
            &int4,
            &RpcRequest {
                protocol_version: PROTOCOL_VERSION,
                id: "fresh-int".into(),
                token: int4.token.clone(),
                method: "system.ping".into(),
                params: json!({}),
                client: ClientInfo::default(),
            },
        )
        .await;
        assert!(fresh_int_call.ok);

        let ext_call = call_local_api(
            &ext4,
            &RpcRequest {
                protocol_version: PROTOCOL_VERSION,
                id: "ext-ok".into(),
                token: ext4.token.clone(),
                method: "system.ping".into(),
                params: json!({}),
                client: ClientInfo::default(),
            },
        )
        .await;
        assert!(ext_call.ok);

        manager.shutdown().await;
        let _ = std::fs::remove_dir_all(&test_dir);
    }
}
