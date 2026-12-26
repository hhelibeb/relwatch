use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;

use rusqlite::backup::Backup;
use rusqlite::Connection;
use serde::Serialize;
use serde_json::json;
use specta::Type;
use tauri::Manager;
use tauri_specta::Event;
use tokio::sync::Notify;

use crate::agent_gate::ConcurrencyGate;
use crate::db::settings::{
    self, AUTO_BACKUP_INTERVAL_MAX, AUTO_BACKUP_INTERVAL_MIN, AUTO_BACKUP_KEEP_MAX,
    AUTO_BACKUP_KEEP_MIN, DEFAULT_AUTO_BACKUP_DIR, KEY_AUTO_BACKUP_DIR, KEY_AUTO_BACKUP_ENABLED,
    KEY_AUTO_BACKUP_INTERVAL_DAYS, KEY_AUTO_BACKUP_KEEP_COUNT, KEY_LAST_AUTO_BACKUP_AT,
};
use crate::db::DbPool;
use crate::error::{AppError, AppResult, DbError};

pub const AUTO_BACKUP_FILE_PREFIX: &str = "relwatch-auto-backup.";
pub const AUTO_BACKUP_FILE_SUFFIX: &str = ".db";

/// 启动后首次检查自动备份的缓冲延迟，避开首屏初始化高峰。
const AUTO_BACKUP_STARTUP_DELAY: Duration = Duration::from_secs(60);
/// 后台自动备份挂钟检查分片（休眠唤醒后最多一个分片内补齐）。
const AUTO_BACKUP_CHECK_SLICE: Duration = Duration::from_secs(600);
/// 自动备份失败后的内存退避时长，避免目标目录不可写时高频刷日志。
const AUTO_BACKUP_FAILURE_BACKOFF_SECS: i64 = 3600;

fn auto_backup_wake() -> &'static Notify {
    static WAKE: OnceLock<Notify> = OnceLock::new();
    WAKE.get_or_init(Notify::new)
}

/// 进程级备份操作互斥锁：串行化手动导出、自动轮转备份与导入恢复，
/// 防止自动备份在页级恢复半途读取不一致快照或与手动导出抢占 WAL checkpoint。
fn backup_op_lock() -> &'static Mutex<()> {
    static LOCK: OnceLock<Mutex<()>> = OnceLock::new();
    LOCK.get_or_init(|| Mutex::new(()))
}

static TEMP_FILE_SEQ: AtomicU64 = AtomicU64::new(0);

pub fn notify_auto_backup_wake() {
    auto_backup_wake().notify_one();
}

#[derive(Debug, Clone, Serialize, Type)]
pub struct AutoBackupInfo {
    pub default_dir: String,
    pub last_backup_at: Option<i64>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AutoBackupOutcome {
    pub path: PathBuf,
    pub pruned: usize,
    pub timestamp: i64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AutoBackupConfig {
    pub enabled: bool,
    pub interval_days: i64,
    pub keep_count: usize,
    pub dir: PathBuf,
    pub last_backup_at: Option<i64>,
}

pub fn default_auto_backup_dir() -> PathBuf {
    crate::db::init::app_data_dir().join("backups")
}

pub fn resolve_auto_backup_dir(custom_dir: &str) -> PathBuf {
    let trimmed = custom_dir.trim();
    if trimmed.is_empty() {
        default_auto_backup_dir()
    } else {
        PathBuf::from(trimmed)
    }
}

/// 校验自动备份目标目录安全性：拒绝文件系统根目录以及应用数据根目录本身（内含活跃 database.db）。
pub fn validate_auto_backup_dir(dir: &Path) -> AppResult<()> {
    if dir.as_os_str().is_empty() || dir.parent().is_none() {
        return Err(AppError::validation("err.backup_invalid_dir"));
    }
    let data_dir = crate::db::init::app_data_dir();
    let normalize = |p: &Path| {
        p.canonicalize()
            .unwrap_or_else(|_| p.to_path_buf())
            .to_string_lossy()
            .trim_end_matches(['/', '\\'])
            .to_lowercase()
    };
    if normalize(dir) == normalize(&data_dir) {
        return Err(AppError::validation("err.backup_invalid_dir"));
    }
    Ok(())
}

pub fn auto_backup_file_name(now: chrono::DateTime<chrono::Local>) -> String {
    format!(
        "{}{}{}",
        AUTO_BACKUP_FILE_PREFIX,
        now.format("%Y%m%d-%H%M%S"),
        AUTO_BACKUP_FILE_SUFFIX
    )
}

fn unique_auto_backup_target(dir: &Path, base_name: &str) -> PathBuf {
    let candidate = dir.join(base_name);
    if !candidate.exists() {
        return candidate;
    }
    let stem = base_name
        .strip_suffix(AUTO_BACKUP_FILE_SUFFIX)
        .unwrap_or(base_name);
    for seq in 1u32..=9999 {
        let next = dir.join(format!("{stem}-{seq}{AUTO_BACKUP_FILE_SUFFIX}"));
        if !next.exists() {
            return next;
        }
    }
    candidate
}

/// 严格校验自动备份文件名：`relwatch-auto-backup.YYYYMMDD-HHMMSS[.db | -N.db]`，
/// 避免把用户手工改名或无关 `.db` 文件误纳入自动轮转删除范围。
pub fn is_auto_backup_file_name(name: &str) -> bool {
    let Some(rest) = name
        .strip_prefix(AUTO_BACKUP_FILE_PREFIX)
        .and_then(|s| s.strip_suffix(AUTO_BACKUP_FILE_SUFFIX))
    else {
        return false;
    };
    let (ts, suffix) = match rest.split_once('-') {
        Some((date, after_date)) if date.len() == 8 && date.bytes().all(|b| b.is_ascii_digit()) => {
            match after_date.split_once('-') {
                Some((time, seq)) => ((date, time), Some(seq)),
                None => ((date, after_date), None),
            }
        }
        _ => return false,
    };
    if ts.1.len() != 6 || !ts.1.bytes().all(|b| b.is_ascii_digit()) {
        return false;
    }
    match suffix {
        None => true,
        Some(seq) => !seq.is_empty() && seq.bytes().all(|b| b.is_ascii_digit()),
    }
}

pub fn is_auto_backup_due(last_backup_at: Option<i64>, interval_days: i64, now_ts: i64) -> bool {
    let days = interval_days.clamp(AUTO_BACKUP_INTERVAL_MIN, AUTO_BACKUP_INTERVAL_MAX);
    match last_backup_at {
        None => true,
        Some(last_ts) => {
            // 系统时钟回拨（last_ts 落在未来）同样视为到期，避免长期停摆
            now_ts < last_ts || now_ts >= last_ts.saturating_add(days.saturating_mul(86_400))
        }
    }
}

pub fn load_auto_backup_config(conn: &Connection) -> AutoBackupConfig {
    let enabled = settings::get_setting_bool(conn, KEY_AUTO_BACKUP_ENABLED, false).unwrap_or(false);
    let interval_days = settings::get_setting_i64(conn, KEY_AUTO_BACKUP_INTERVAL_DAYS, 7)
        .unwrap_or(7)
        .clamp(AUTO_BACKUP_INTERVAL_MIN, AUTO_BACKUP_INTERVAL_MAX);
    let keep_count = settings::get_setting_i64(conn, KEY_AUTO_BACKUP_KEEP_COUNT, 5)
        .unwrap_or(5)
        .clamp(AUTO_BACKUP_KEEP_MIN, AUTO_BACKUP_KEEP_MAX) as usize;
    let custom_dir = settings::get_setting_str(conn, KEY_AUTO_BACKUP_DIR, DEFAULT_AUTO_BACKUP_DIR)
        .unwrap_or_default();
    let last_backup_at = settings::get_setting(conn, KEY_LAST_AUTO_BACKUP_AT)
        .ok()
        .flatten()
        .and_then(|v| v.parse::<i64>().ok())
        .filter(|&ts| ts > 0);
    AutoBackupConfig {
        enabled,
        interval_days,
        keep_count,
        dir: resolve_auto_backup_dir(&custom_dir),
        last_backup_at,
    }
}

pub async fn get_auto_backup_info(pool: &DbPool) -> AppResult<AutoBackupInfo> {
    let pool = pool.clone();
    crate::db::run_blocking(&pool, |conn| {
        let last_backup_at = settings::get_setting(conn, KEY_LAST_AUTO_BACKUP_AT)?
            .and_then(|v| v.parse::<i64>().ok())
            .filter(|&ts| ts > 0);
        Ok(AutoBackupInfo {
            default_dir: default_auto_backup_dir().to_string_lossy().to_string(),
            last_backup_at,
        })
    })
    .await
}

/// 仅扫描 `dir` 顶层普通文件（忽略 symlink 与非自动备份文件），按文件名倒序保留最新 `keep_count` 份。
pub fn prune_old_auto_backups(dir: &Path, keep_count: usize) -> usize {
    let keep = keep_count.max(AUTO_BACKUP_KEEP_MIN as usize);
    let Ok(entries) = std::fs::read_dir(dir) else {
        return 0;
    };
    let mut files: Vec<(String, PathBuf)> = entries
        .flatten()
        .filter_map(|entry| {
            let file_type = entry.file_type().ok()?;
            if !file_type.is_file() {
                return None;
            }
            let name = entry.file_name().to_str()?.to_string();
            if !is_auto_backup_file_name(&name) {
                return None;
            }
            Some((name, entry.path()))
        })
        .collect();

    if files.len() <= keep {
        return 0;
    }
    // 文件名包含 YYYYMMDD-HHMMSS，字典降序即为最新在前
    files.sort_by(|a, b| b.0.cmp(&a.0));
    let mut pruned = 0usize;
    for (_, path) in files.into_iter().skip(keep) {
        if std::fs::remove_file(&path).is_ok() {
            pruned += 1;
        }
    }
    pruned
}

/// 后台调度入口：若当前已有导入或手动导出持锁则直接跳过本轮（返回 `Ok(None)`），绝不阻塞导入。
pub async fn try_run_auto_backup_once(
    pool: &DbPool,
    dir: PathBuf,
    keep_count: usize,
) -> AppResult<Option<AutoBackupOutcome>> {
    let now_local = chrono::Local::now();
    let now_ts = chrono::Utc::now().timestamp();
    let file_name = auto_backup_file_name(now_local);
    run_auto_backup_inner(pool, dir, file_name, keep_count, now_ts, true).await
}

#[cfg(test)]
async fn run_auto_backup_once_with_name(
    pool: &DbPool,
    dir: PathBuf,
    file_name: String,
    keep_count: usize,
    now_ts: i64,
) -> AppResult<AutoBackupOutcome> {
    run_auto_backup_inner(pool, dir, file_name, keep_count, now_ts, false)
        .await?
        .ok_or_else(|| AppError::validation("err.backup_import_busy"))
}

async fn run_auto_backup_inner(
    pool: &DbPool,
    dir: PathBuf,
    file_name: String,
    keep_count: usize,
    now_ts: i64,
    non_blocking_lock: bool,
) -> AppResult<Option<AutoBackupOutcome>> {
    let pool = pool.clone();
    tokio::task::spawn_blocking(move || -> AppResult<Option<AutoBackupOutcome>> {
        let _op_guard = if non_blocking_lock {
            match backup_op_lock().try_lock() {
                Ok(g) => g,
                Err(std::sync::TryLockError::WouldBlock) => return Ok(None),
                Err(std::sync::TryLockError::Poisoned(p)) => p.into_inner(),
            }
        } else {
            backup_op_lock()
                .lock()
                .unwrap_or_else(|p| p.into_inner())
        };
        validate_auto_backup_dir(&dir)?;
        std::fs::create_dir_all(&dir)
            .map_err(|e| AppError::validation_args("err.backup_export_failed", [e.to_string()]))?;
        let target = unique_auto_backup_target(&dir, &file_name);
        let conn = pool.get().map_err(DbError::Connect)?;
        conn.execute_batch("PRAGMA wal_checkpoint(TRUNCATE);")
            .map_err(|e| {
                AppError::validation_args("err.backup_wal_checkpoint_failed", [e.to_string()])
            })?;
        vacuum_into(&conn, &target)?;
        let pruned = prune_old_auto_backups(&dir, keep_count);
        settings::set_setting(&conn, KEY_LAST_AUTO_BACKUP_AT, &now_ts.to_string())?;
        let path_str = target.to_string_lossy().to_string();
        crate::db::logs::write_log_key(
            &conn,
            "INFO",
            "backup.auto_created",
            &json!({"path": &path_str, "pruned": pruned}).to_string(),
        );
        Ok(Some(AutoBackupOutcome {
            path: target,
            pruned,
            timestamp: now_ts,
        }))
    })
    .await
    .map_err(|e| AppError::validation_args("err.backup_export_failed", [e.to_string()]))?
}

/// 后台定时轮转备份循环：挂钟分片检查，支持休眠唤醒补齐与设置变更即时唤醒。
pub fn start_auto_backup_task(app_handle: tauri::AppHandle) {
    tauri::async_runtime::spawn(async move {
        // 避开应用冷启动阶段，同时允许设置保存或应用退出立即唤醒
        tokio::select! {
            _ = auto_backup_wake().notified() => {}
            _ = tokio::time::sleep(AUTO_BACKUP_STARTUP_DELAY) => {}
        }

        let mut retry_not_before: i64 = 0;

        loop {
            if !crate::poll::is_poll_running() {
                return;
            }

            let pool = app_handle.state::<crate::types::AppState>().db.clone();
            let cfg = tokio::task::spawn_blocking({
                let pool = pool.clone();
                move || pool.get().ok().map(|conn| load_auto_backup_config(&conn))
            })
            .await
            .ok()
            .flatten();

            if let Some(cfg) = cfg {
                let now_ts = chrono::Utc::now().timestamp();
                if cfg.enabled
                    && now_ts >= retry_not_before
                    && is_auto_backup_due(cfg.last_backup_at, cfg.interval_days, now_ts)
                {
                    match try_run_auto_backup_once(&pool, cfg.dir, cfg.keep_count).await {
                        Ok(Some(_)) => {
                            retry_not_before = 0;
                            let _ = crate::events::LogAppended.emit(&app_handle);
                        }
                        Ok(None) => {
                            // 导入或手动导出正在进行，跳过本轮并在下一个分片再检查
                        }
                        Err(e) => {
                            retry_not_before = now_ts.saturating_add(AUTO_BACKUP_FAILURE_BACKOFF_SECS);
                            let err_str = e.to_ipc_string();
                            log::warn!("auto backup failed: {}", err_str);
                            let pool_log = pool.clone();
                            let _ = tokio::task::spawn_blocking(move || {
                                if let Ok(conn) = pool_log.get() {
                                    crate::db::logs::write_log_key(
                                        &conn,
                                        "WARN",
                                        "backup.auto_failed",
                                        &json!({"error": err_str}).to_string(),
                                    );
                                }
                            })
                            .await;
                            let _ = crate::events::LogAppended.emit(&app_handle);
                        }
                    }
                }
            }

            tokio::select! {
                _ = auto_backup_wake().notified() => {
                    // 用户修改配置（例如更换了目录）后清掉失败退避，允许立即重测
                    retry_not_before = 0;
                }
                _ = tokio::time::sleep(AUTO_BACKUP_CHECK_SLICE) => {}
            }
        }
    });
}

fn sibling_temp_path(target: &Path) -> PathBuf {
    let seq = TEMP_FILE_SEQ.fetch_add(1, Ordering::Relaxed);
    let mut name = target.file_name().unwrap_or_default().to_os_string();
    name.push(format!(".tmp-{}-{}", std::process::id(), seq));
    target.with_file_name(name)
}

/// 先导出到同目录临时文件再改名覆盖：VACUUM INTO 拒绝非空目标文件，
/// 同卷 rename 保证覆盖语义且失败时保留旧备份。
fn vacuum_into(conn: &Connection, target: &Path) -> AppResult<()> {
    let tmp = sibling_temp_path(target);
    let _ = std::fs::remove_file(&tmp);

    let tmp_str = tmp.to_string_lossy();
    if let Err(e) = conn.execute("VACUUM INTO ?1", rusqlite::params![tmp_str.as_ref()]) {
        let _ = std::fs::remove_file(&tmp);
        return Err(AppError::validation_args(
            "err.backup_export_failed",
            [e.to_string()],
        ));
    }

    std::fs::rename(&tmp, target).map_err(|e| {
        let _ = std::fs::remove_file(&tmp);
        AppError::validation_args("err.backup_export_failed", [e.to_string()])
    })
}

pub fn validate_sqlite_file(path: &str) -> AppResult<()> {
    let mut file = std::fs::File::open(path)
        .map_err(|e| AppError::validation_args("err.backup_read_failed", [e.to_string()]))?;
    let mut header = [0u8; 16];
    match file.read_exact(&mut header) {
        Ok(()) => {}
        Err(e) if e.kind() == std::io::ErrorKind::UnexpectedEof => {
            return Err(AppError::validation("err.backup_invalid_file"));
        }
        Err(e) => {
            return Err(AppError::validation_args(
                "err.backup_read_failed",
                [e.to_string()],
            ));
        }
    }
    if &header != b"SQLite format 3\0" {
        return Err(AppError::validation("err.backup_invalid_file"));
    }
    Ok(())
}

pub async fn export_backup_to_path(pool: &DbPool, target: PathBuf) -> AppResult<String> {
    let path_str = target.to_string_lossy().to_string();
    let log_path = path_str.clone();
    let pool = pool.clone();

    tokio::task::spawn_blocking(move || -> AppResult<()> {
        let _op_guard = backup_op_lock()
            .lock()
            .unwrap_or_else(|p| p.into_inner());
        let conn = pool.get().map_err(DbError::Connect)?;
        conn.execute_batch("PRAGMA wal_checkpoint(TRUNCATE);")
            .map_err(|e| {
                AppError::validation_args("err.backup_wal_checkpoint_failed", [e.to_string()])
            })?;
        vacuum_into(&conn, &target)?;
        crate::db::logs::write_log_key(
            &conn,
            "INFO",
            "backup.exported",
            &json!({"path": &log_path}).to_string(),
        );
        Ok(())
    })
    .await
    .map_err(|e| AppError::validation_args("err.backup_export_failed", [e.to_string()]))??;

    Ok(path_str)
}

fn force_local_api_off_best_effort(conn: &Connection) {
    for (key, value) in [
        (
            crate::db::settings::KEY_LOCAL_API_MODE,
            crate::db::settings::DEFAULT_LOCAL_API_MODE,
        ),
        (crate::db::settings::KEY_AGENT_LOCAL_API_READ, "false"),
        (crate::db::settings::KEY_AGENT_LOCAL_API_WRITE, "false"),
        (crate::db::settings::KEY_AUTO_BACKUP_ENABLED, "false"),
        (crate::db::settings::KEY_AUTO_BACKUP_DIR, ""),
        (crate::db::settings::KEY_LAST_AUTO_BACKUP_AT, ""),
        (crate::db::settings::KEY_GLOBAL_SHORTCUT_ENABLED, "false"),
    ] {
        if let Err(e) = crate::db::settings::set_setting(conn, key, value) {
            log::warn!("导入失败后 fail-closed 重置 {} 失败: {}", key, e);
        }
    }
}

#[cfg(test)]
pub async fn import_backup_from_path(
    pool: &DbPool,
    agent_gate: &Arc<ConcurrencyGate>,
    automation_gate: &Arc<ConcurrencyGate>,
    src_path: PathBuf,
) -> AppResult<()> {
    let deepseek_gate = ConcurrencyGate::new_ai(crate::db::settings::DEEPSEEK_MAX_CONCURRENCY_DEFAULT);
    import_backup_from_path_tracked(
        pool,
        agent_gate,
        automation_gate,
        &deepseek_gate,
        src_path,
        Arc::new(AtomicBool::new(false)),
    )
    .await
}

pub async fn import_backup_from_path_tracked(
    pool: &DbPool,
    agent_gate: &Arc<ConcurrencyGate>,
    automation_gate: &Arc<ConcurrencyGate>,
    deepseek_gate: &Arc<ConcurrencyGate>,
    src_path: PathBuf,
    restore_attempted: Arc<AtomicBool>,
) -> AppResult<()> {
    let path_str = src_path.to_string_lossy().to_string();
    let pool = pool.clone();
    let agent_gate = agent_gate.clone();
    let automation_gate = automation_gate.clone();
    let deepseek_gate = deepseek_gate.clone();

    let res = tokio::task::spawn_blocking(move || -> AppResult<()> {
        let _op_guard = backup_op_lock()
            .lock()
            .unwrap_or_else(|p| p.into_inner());
        let _poll_guard = crate::poll::acquire_lock()
            .map_err(|_| AppError::validation("err.backup_import_busy"))?;

        validate_sqlite_file(&path_str)?;

        let src_conn = Connection::open(&path_str)
            .map_err(|e| AppError::validation_args("err.backup_open_failed", [e.to_string()]))?;

        let mut dst_conn = pool.get().map_err(DbError::Connect)?;

        // Backup API 为页级整库替换，不预删目标表以免中途失败丢数据
        {
            let backup = Backup::new(&src_conn, &mut dst_conn).map_err(|e| {
                AppError::validation_args("err.backup_session_failed", [e.to_string()])
            })?;
            restore_attempted.store(true, Ordering::Release);
            if let Err(e) = backup.run_to_completion(100, Duration::from_millis(250), None) {
                drop(backup);
                force_local_api_off_best_effort(&dst_conn);
                return Err(AppError::validation_args(
                    "err.backup_restore_failed",
                    [e.to_string()],
                ));
            }
        }
        drop(src_conn);

        let post_restore: AppResult<()> = (|| {
            crate::db::init::apply_schema(&dst_conn).map_err(|e| {
                AppError::validation_args("err.backup_reinit_failed", [e.to_string()])
            })?;
            crate::db::init::migrate(&dst_conn).map_err(|e| {
                AppError::validation_args("err.backup_migrate_failed", [e.to_string()])
            })?;
            // 备份里的 run 可能停在 pending/running（导出时正在跑，或导出后进程被强杀）：
            // 导入后这些行没有任何调度任务在推，不清掉就会永久占住该会话
            // （active_run_count > 0 挡住新提交）直到重启应用。清理语义与启动时一致。
            // 同时将 local_api_mode 原子重置为 off（安全 fail-closed，防止外部备份静默开启 read_write）。
            {
                let tx = dst_conn.transaction().map_err(|e| {
                    AppError::validation_args("err.backup_reinit_failed", [e.to_string()])
                })?;
                crate::db::init::cleanup_stale_agent_runs(&tx).map_err(|e| {
                    AppError::validation_args("err.backup_reinit_failed", [e.to_string()])
                })?;
                for (key, value) in [
                    (
                        crate::db::settings::KEY_LOCAL_API_MODE,
                        crate::db::settings::DEFAULT_LOCAL_API_MODE,
                    ),
                    (crate::db::settings::KEY_AGENT_LOCAL_API_READ, "false"),
                    (crate::db::settings::KEY_AGENT_LOCAL_API_WRITE, "false"),
                    // 跨设备或不可信备份中的自动备份开关、目录、时间戳与全局快捷键开关一律 fail-closed 重置，
                    // 防止导入后后台静默写入/轮转删除本机既有自动备份或静默劫持本机热键
                    (crate::db::settings::KEY_AUTO_BACKUP_ENABLED, "false"),
                    (crate::db::settings::KEY_AUTO_BACKUP_DIR, ""),
                    (crate::db::settings::KEY_LAST_AUTO_BACKUP_AT, ""),
                    (crate::db::settings::KEY_GLOBAL_SHORTCUT_ENABLED, "false"),
                ] {
                    crate::db::settings::set_setting(&tx, key, value).map_err(|e| {
                        AppError::validation_args("err.backup_reinit_failed", [e.to_string()])
                    })?;
                }
                tx.commit().map_err(|e| {
                    AppError::validation_args("err.backup_reinit_failed", [e.to_string()])
                })?;
            }
            Ok(())
        })();

        if let Err(e) = post_restore {
            // 页级替换已完成：无论 schema/migrate/事务在哪一步失败，都必须 fail-closed
            // 将 local_api_mode 重置为 off，防止备份库里的 read_write 残留到下次启动。
            force_local_api_off_best_effort(&dst_conn);
            return Err(e);
        }
        let cleared_keys = crate::crypto::verify_master_key_consistency(&dst_conn);
        if !cleared_keys.is_empty() {
            eprintln!(
                "WARNING: 导入的备份中以下加密设置无法用本机 master key 解密，已自动清空，请重新配置: {}",
                cleared_keys.join(", ")
            );
        }

        agent_gate.sync_from_db(&dst_conn);
        automation_gate.set_limit(crate::automation::automation_gate_limit(
            agent_gate.limit(),
        ));
        deepseek_gate.sync_ai_from_db(&dst_conn);
        crate::db::logs::write_log_key(
            &dst_conn,
            "INFO",
            "backup.imported",
            &json!({"path": &path_str}).to_string(),
        );
        Ok(())
    })
    .await
    .map_err(|e| AppError::validation_args("err.backup_restore_failed", [e.to_string()]))?;

    notify_auto_backup_wake();
    res
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::init::init_memory_pool;
    use std::io::Write;

    struct TempDirGuard(PathBuf);

    impl TempDirGuard {
        fn new(tag: &str) -> Self {
            let dir = std::env::temp_dir()
                .join(format!("relwatch-backup-test-{}-{}", std::process::id(), tag));
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(&dir).unwrap();
            Self(dir)
        }
        fn path(&self) -> &Path {
            &self.0
        }
    }

    impl Drop for TempDirGuard {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn seed_db() -> Connection {
        let conn = Connection::open_in_memory().unwrap();
        conn.execute_batch(
            "CREATE TABLE t (id INTEGER PRIMARY KEY, val TEXT);
             INSERT INTO t VALUES (1, 'hello');",
        )
        .unwrap();
        conn
    }

    #[test]
    fn validate_sqlite_file_checks_magic_header_and_io_errors() {
        let dir = TempDirGuard::new("validate");

        let valid = dir.path().join("valid.db");
        {
            let conn = Connection::open(&valid).unwrap();
            conn.execute_batch("CREATE TABLE t (x);").unwrap();
        }
        assert!(validate_sqlite_file(valid.to_str().unwrap()).is_ok());

        let invalid = dir.path().join("invalid.tmp");
        std::fs::File::create(&invalid)
            .unwrap()
            .write_all(b"not a sqlite database file")
            .unwrap();
        assert_eq!(
            validate_sqlite_file(invalid.to_str().unwrap())
                .unwrap_err()
                .to_ipc_string(),
            "err.backup_invalid_file"
        );

        let empty = dir.path().join("empty.tmp");
        std::fs::File::create(&empty).unwrap();
        assert_eq!(
            validate_sqlite_file(empty.to_str().unwrap())
                .unwrap_err()
                .to_ipc_string(),
            "err.backup_invalid_file"
        );

        let missing_err = validate_sqlite_file("/tmp/nonexistent_relwatch_backup_xyz.db")
            .unwrap_err()
            .to_ipc_string();
        assert!(missing_err.starts_with("err.backup_read_failed|"));
    }

    #[test]
    fn vacuum_into_handles_overwrite_quotes_and_clean_failure() {
        let dir = TempDirGuard::new("vacuum");
        let backup_path = dir.path().join("backup.db");
        std::fs::write(&backup_path, b"stale backup content".repeat(64)).unwrap();

        let conn = seed_db();
        vacuum_into(&conn, &backup_path).unwrap();
        assert!(validate_sqlite_file(backup_path.to_str().unwrap()).is_ok());
        assert!(!sibling_temp_path(&backup_path).exists());

        let quote_dir = dir.path().join("it's here");
        std::fs::create_dir_all(&quote_dir).unwrap();
        let quoted = quote_dir.join("back'up.db");
        vacuum_into(&conn, &quoted).unwrap();
        assert!(validate_sqlite_file(quoted.to_str().unwrap()).is_ok());

        let missing = dir.path().join("no_such_subdir").join("backup.db");
        let err = vacuum_into(&conn, &missing).unwrap_err().to_ipc_string();
        assert!(err.starts_with("err.backup_export_failed|"), "{err}");
        assert!(!missing.exists());
        assert!(!sibling_temp_path(&missing).exists());
    }

    // import_backup_from_path 使用进程级全局锁防并发导入，单测间须串行执行避免互撞 err.backup_import_busy
    static IMPORT_TEST_LOCK: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

    #[tokio::test]
    async fn export_then_import_roundtrip_restores_sources_and_syncs_gate() {
        let _import_guard = IMPORT_TEST_LOCK.lock().await;
        let dir = TempDirGuard::new("roundtrip");
        let backup_file = dir.path().join("roundtrip.db");

        let src_pool = init_memory_pool().unwrap();
        {
            let mut conn = src_pool.get().unwrap();
            crate::db::sources::add_source(&conn, "github", "owner-a", "repo-a", "desc").unwrap();
            let mut cfg = crate::db::agent::load_agent_config(&conn).unwrap();
            cfg.max_concurrency = 4;
            crate::db::agent::save_agent_config(&mut conn, &cfg).unwrap();
        }

        let exported = export_backup_to_path(&src_pool, backup_file.clone())
            .await
            .unwrap();
        assert_eq!(PathBuf::from(&exported), backup_file);

        let dst_pool = init_memory_pool().unwrap();
        {
            let conn = dst_pool.get().unwrap();
            crate::db::sources::add_source(&conn, "github", "stale", "stale", "").unwrap();
        }
        let gate = ConcurrencyGate::new(1);
        let auto_gate = ConcurrencyGate::new(1);
        import_backup_from_path(&dst_pool, &gate, &auto_gate, backup_file)
            .await
            .unwrap();

        let conn = dst_pool.get().unwrap();
        let sources = crate::db::sources::list_sources(&conn).unwrap();
        assert_eq!(sources.len(), 1);
        assert_eq!(sources[0].owner, "owner-a");
        assert_eq!(gate.limit(), 4);
        assert_eq!(auto_gate.limit(), 3);
        let logs = crate::db::logs::get_logs(&conn, 10).unwrap();
        assert!(logs
            .iter()
            .any(|l| l.message_key.as_deref() == Some("backup.imported")));
    }

    /// 备份里的遗留 run（导出时排队/在跑）导入后必须归入终态：这些行没有任何调度任务
    /// 在推，留着会永久占住对应会话（active_run_count > 0 挡住新提交）直到重启应用。
    #[tokio::test]
    async fn import_cleans_stale_agent_runs_from_backup() {
        let _import_guard = IMPORT_TEST_LOCK.lock().await;
        let dir = TempDirGuard::new("stale_runs");
        let backup_file = dir.path().join("stale_runs.db");

        let src_pool = init_memory_pool().unwrap();
        let (pending_id, running_id) = {
            let conn = src_pool.get().unwrap();
            let pending_id = crate::db::agent::create_run(
                &conn,
                &crate::db::agent::NewRun {
                    session_key: "ws-p",
                    skill_path: None,
                    entities: &[],
                    instruction: "排队中",
                    model: None,
                    session_path: None,
                    files: None,
                },
            )
            .unwrap();
            let running_id = crate::db::agent::create_run(
                &conn,
                &crate::db::agent::NewRun {
                    session_key: "ws-r",
                    skill_path: None,
                    entities: &[],
                    instruction: "执行中",
                    model: None,
                    session_path: None,
                    files: None,
                },
            )
            .unwrap();
            crate::db::agent::mark_run_started(&conn, running_id).unwrap();
            (pending_id, running_id)
        };
        export_backup_to_path(&src_pool, backup_file.clone())
            .await
            .unwrap();

        let dst_pool = init_memory_pool().unwrap();
        let gate = ConcurrencyGate::new(1);
        let auto_gate = ConcurrencyGate::new(1);
        import_backup_from_path(&dst_pool, &gate, &auto_gate, backup_file)
            .await
            .unwrap();

        let conn = dst_pool.get().unwrap();
        let status = |id: i64| -> String {
            conn.query_row("SELECT status FROM agent_runs WHERE id = ?1", [id], |r| {
                r.get(0)
            })
            .unwrap()
        };
        // 语义与启动清理一致：没启动过 → cancelled，启动过（结果未知）→ unknown
        assert_eq!(status(pending_id), "cancelled");
        assert_eq!(status(running_id), "unknown");
        assert_eq!(
            crate::db::agent::active_run_count_for_session(&conn, "ws-r").unwrap(),
            0,
            "遗留 run 不得继续占住会话"
        );
    }

    #[tokio::test]
    async fn import_old_schema_backup_migrates_missing_columns() {
        let _import_guard = IMPORT_TEST_LOCK.lock().await;
        let dir = TempDirGuard::new("old_schema");
        let backup_path = dir.path().join("old_schema.db");

        {
            let src = Connection::open(&backup_path).unwrap();
            src.execute_batch(
                "CREATE TABLE releases (
                    id INTEGER PRIMARY KEY AUTOINCREMENT,
                    source_id INTEGER NOT NULL,
                    tag_name TEXT NOT NULL,
                    release_name TEXT NOT NULL,
                    html_url TEXT NOT NULL,
                    published_at TEXT NOT NULL,
                    prerelease INTEGER NOT NULL DEFAULT 0,
                    body TEXT,
                    detected_at TEXT NOT NULL,
                    retry_count INTEGER NOT NULL DEFAULT 0,
                    UNIQUE(source_id, tag_name)
                );
                 INSERT INTO releases VALUES (1, 1, 'v1', 'R', 'u', '2024-01-01', 0, 'b', '2024-01-01', 0);
                 CREATE TABLE sources (
                    id INTEGER PRIMARY KEY AUTOINCREMENT,
                    source_type TEXT NOT NULL, owner TEXT NOT NULL, repo TEXT NOT NULL,
                    poll_interval_minutes INTEGER NOT NULL DEFAULT 30,
                    enabled INTEGER NOT NULL DEFAULT 1,
                    last_checked_at TEXT, last_check_status TEXT NOT NULL DEFAULT 'unknown',
                    last_check_message TEXT, consecutive_failures INTEGER NOT NULL DEFAULT 0,
                    last_new_count INTEGER NOT NULL DEFAULT 0, muted INTEGER NOT NULL DEFAULT 0,
                    created_at TEXT NOT NULL, updated_at TEXT NOT NULL,
                    UNIQUE(source_type, owner, repo)
                );
                 INSERT INTO sources VALUES (1,'github','o','r',30,1,NULL,'unknown',NULL,0,0,0,'2024','2024');",
            )
            .unwrap();
        }

        let dst_pool = init_memory_pool().unwrap();
        let gate = ConcurrencyGate::new(1);
        let auto_gate = ConcurrencyGate::new(1);
        import_backup_from_path(&dst_pool, &gate, &auto_gate, backup_path)
            .await
            .unwrap();

        let conn = dst_pool.get().unwrap();
        assert!(conn
            .prepare("SELECT r.ai_summary, r.body_translated FROM releases r")
            .is_ok());
    }

    #[tokio::test]
    async fn import_legacy_backup_with_snooze_and_importance_migrates_cleanly() {
        let _import_guard = IMPORT_TEST_LOCK.lock().await;
        let dir = TempDirGuard::new("legacy_snooze_importance");
        let backup_path = dir.path().join("legacy_v1_26.db");

        {
            let src = Connection::open(&backup_path).unwrap();
            crate::db::init::apply_schema(&src).unwrap();
            crate::db::init::migrate(&src).unwrap();
            // 模拟旧版备份库：带 snooze_until / ai_importance 列、snoozed 状态、
            // 已废弃的设置键、旧默认 prompt 以及含 min_importance 的自动化规则 JSON
            src.execute_batch(
                "ALTER TABLE notification_state ADD COLUMN snooze_until TEXT;
                 ALTER TABLE releases ADD COLUMN ai_importance TEXT;",
            )
            .unwrap();
            let sid = crate::db::sources::add_source(&src, "github", "org", "repo", "").unwrap();
            let rid = crate::db::releases::insert_release(
                &src,
                sid,
                "v1.0.0",
                "Release 1.0",
                "https://github.com/org/repo/releases/tag/v1.0.0",
                "2026-12-01T00:00:00Z",
                false,
                Some("body"),
            )
            .unwrap();
            src.execute(
                "UPDATE notification_state
                 SET status = 'snoozed', snooze_until = '2099-01-01T00:00:00Z',
                     last_notified_at = '2026-12-01T00:00:00Z', notify_failures = 2
                 WHERE release_id = ?1",
                [rid],
            )
            .unwrap();
            src.execute(
                "UPDATE releases SET ai_summary = '旧摘要', ai_importance = '大' WHERE id = ?1",
                [rid],
            )
            .unwrap();
            crate::db::settings::set_setting(&src, "deepseek_min_importance", "中").unwrap();
            crate::db::settings::set_setting(&src, "show_importance", "true").unwrap();
            crate::db::settings::set_setting(
                &src,
                crate::db::settings::KEY_DEEPSEEK_PROMPT,
                crate::db::settings::LEGACY_DEFAULT_DEEPSEEK_PROMPT_EDITABLE,
            )
            .unwrap();
            src.execute(
                "INSERT INTO automation_rules
                 (name, enabled, trigger_type, conditions_json, action_type, action_config_json, guard_config_json, created_at, updated_at)
                 VALUES ('Legacy High Only', 1, 'release.detected',
                         '{\"source_types\":[\"github\"],\"min_importance\":\"大\"}',
                         'run_agent',
                         '{\"instruction\":\"analyze\"}',
                         '{}',
                         '2026-12-01T00:00:00Z', '2026-12-01T00:00:00Z')",
                [],
            )
            .unwrap();
            src.execute(
                "INSERT INTO automation_rules
                 (name, enabled, trigger_type, conditions_json, action_type, action_config_json, guard_config_json, created_at, updated_at)
                 VALUES ('Legacy Null Importance', 1, 'release.detected',
                         '{\"source_types\":[\"github\"],\"min_importance\":null}',
                         'run_agent',
                         '{\"instruction\":\"analyze\"}',
                         '{}',
                         '2026-12-01T00:00:00Z', '2026-12-01T00:00:00Z')",
                [],
            )
            .unwrap();
        }

        let dst_pool = init_memory_pool().unwrap();
        let gate = ConcurrencyGate::new(1);
        let auto_gate = ConcurrencyGate::new(1);
        import_backup_from_path(&dst_pool, &gate, &auto_gate, backup_path)
            .await
            .unwrap();

        let conn = dst_pool.get().unwrap();
        // 1. snoozed 状态应平滑归一为 pending，且重试/通知标记重置，条目不会卡死
        let releases = crate::db::releases::get_releases_with_state(&conn).unwrap();
        assert_eq!(releases.len(), 1);
        assert_eq!(releases[0].notification_status, "pending");
        assert_eq!(releases[0].ai_summary.as_deref(), Some("旧摘要"));
        assert_eq!(crate::db::releases::get_pending_releases(&conn).unwrap().len(), 1);

        // 2. 废弃设置键已清理，旧默认 prompt 自动回落为新版默认 prompt
        assert!(crate::db::settings::get_setting(&conn, "deepseek_min_importance")
            .unwrap()
            .is_none());
        assert!(crate::db::settings::get_setting(&conn, "show_importance")
            .unwrap()
            .is_none());
        let settings = crate::services::setting_service::get_settings(&dst_pool)
            .await
            .unwrap();
        assert_eq!(
            settings.deepseek_prompt,
            crate::db::settings::DEFAULT_DEEPSEEK_PROMPT_EDITABLE
        );

        // 3. 含实质 min_importance 的启用规则应剥离旧键并 fail-closed 暂停，同时记 WARN 日志；
        //    仅含 min_importance: null 的规则剥离旧键并保持启用
        let rules = crate::db::automation::list_rules(&conn).unwrap();
        assert_eq!(rules.len(), 2);
        let high_rule = rules.iter().find(|r| r.name == "Legacy High Only").unwrap();
        let null_rule = rules.iter().find(|r| r.name == "Legacy Null Importance").unwrap();
        assert_eq!(high_rule.conditions.source_types, vec!["github"]);
        assert!(!high_rule.enabled, "原带 min_importance=大 的规则应自动暂停防放宽触发");
        assert_eq!(null_rule.conditions.source_types, vec!["github"]);
        assert!(null_rule.enabled, "原 min_importance=null 的规则应保持启用");

        // conditions_json 已剥离 min_importance，用户手动重启用后再跑 migrate 也不会被再次关闭
        let raw_count: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM automation_rules WHERE conditions_json LIKE '%min_importance%'",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(raw_count, 0);
        let warn_logs: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM logs WHERE level = 'WARN' AND message_key = 'automation.log_rule_paused_importance_removed'",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(warn_logs, 1);

        conn.execute(
            "UPDATE automation_rules SET enabled = 1 WHERE id = ?1",
            [high_rule.id],
        )
        .unwrap();
        crate::db::init::migrate(&conn).unwrap();
        let rechecked = crate::db::automation::list_rules(&conn).unwrap();
        let high_after = rechecked.iter().find(|r| r.name == "Legacy High Only").unwrap();
        assert!(high_after.enabled, "迁移应幂等，不覆盖用户后续手动重启用");
    }

    #[tokio::test]
    async fn import_resets_local_api_mode_to_off() {
        let _import_guard = IMPORT_TEST_LOCK.lock().await;
        let dir = TempDirGuard::new("reset_local_api_mode");
        let backup_file = dir.path().join("with_read_write.db");

        let src_pool = init_memory_pool().unwrap();
        {
            let conn = src_pool.get().unwrap();
            crate::db::settings::set_setting(
                &conn,
                crate::db::settings::KEY_LOCAL_API_MODE,
                "read_write",
            )
            .unwrap();
            crate::db::settings::set_setting(
                &conn,
                crate::db::settings::KEY_AGENT_LOCAL_API_READ,
                "true",
            )
            .unwrap();
            crate::db::settings::set_setting(
                &conn,
                crate::db::settings::KEY_AGENT_LOCAL_API_WRITE,
                "true",
            )
            .unwrap();
        }
        export_backup_to_path(&src_pool, backup_file.clone())
            .await
            .unwrap();

        let dst_pool = init_memory_pool().unwrap();
        let gate = ConcurrencyGate::new(1);
        let auto_gate = ConcurrencyGate::new(1);
        import_backup_from_path(&dst_pool, &gate, &auto_gate, backup_file)
            .await
            .unwrap();

        let conn = dst_pool.get().unwrap();
        let mode = crate::db::settings::get_setting(&conn, crate::db::settings::KEY_LOCAL_API_MODE)
            .unwrap();
        assert_eq!(
            mode.as_deref(),
            Some(crate::db::settings::DEFAULT_LOCAL_API_MODE),
            "导入备份后 local_api_mode 必须被强制重置为 off"
        );
        assert_eq!(
            crate::db::settings::get_setting(&conn, crate::db::settings::KEY_AGENT_LOCAL_API_READ)
                .unwrap()
                .as_deref(),
            Some("false"),
            "导入备份后 agent_local_api_read 必须被强制重置为 false"
        );
        assert_eq!(
            crate::db::settings::get_setting(&conn, crate::db::settings::KEY_AGENT_LOCAL_API_WRITE)
                .unwrap()
                .as_deref(),
            Some("false"),
            "导入备份后 agent_local_api_write 必须被强制重置为 false"
        );
    }

    #[tokio::test]
    async fn import_failure_after_restore_still_resets_local_api_mode_to_off() {
        let _import_guard = IMPORT_TEST_LOCK.lock().await;
        let dir = TempDirGuard::new("reset_local_api_mode_on_fail");
        let backup_file = dir.path().join("broken_schema_with_rw.db");

        {
            // 构造一个包含 settings(local_api_mode='read_write') 但 agent_runs 为视图的畸形库，
            // 使页级 restore 成功后在 cleanup_stale_agent_runs/UPDATE 阶段必然失败。
            let conn = Connection::open(&backup_file).unwrap();
            conn.execute_batch(
                "CREATE TABLE settings (key TEXT PRIMARY KEY, value TEXT NOT NULL);
                 INSERT INTO settings (key, value) VALUES ('local_api_mode', 'read_write');
                 INSERT INTO settings (key, value) VALUES ('agent_local_api_read', 'true');
                 INSERT INTO settings (key, value) VALUES ('agent_local_api_write', 'true');
                 CREATE VIEW agent_runs AS SELECT 1 AS id, 'running' AS status;",
            )
            .unwrap();
        }

        let dst_pool = init_memory_pool().unwrap();
        let gate = ConcurrencyGate::new(1);
        let auto_gate = ConcurrencyGate::new(1);
        let deepseek_gate = ConcurrencyGate::new_ai(10);
        let restore_attempted = Arc::new(AtomicBool::new(false));
        let err = import_backup_from_path_tracked(
            &dst_pool,
            &gate,
            &auto_gate,
            &deepseek_gate,
            backup_file,
            Arc::clone(&restore_attempted),
        )
        .await
        .expect_err("畸形备份库导入应返回错误");
        assert!(
            err.to_ipc_string().starts_with("err.backup_"),
            "错误应归属备份导入失败，实际: {}",
            err.to_ipc_string()
        );
        assert!(
            restore_attempted.load(Ordering::Acquire),
            "页替换已发生，restore_attempted 必须为 true"
        );

        let conn = dst_pool.get().unwrap();
        let mode = crate::db::settings::get_setting(&conn, crate::db::settings::KEY_LOCAL_API_MODE)
            .unwrap();
        assert_eq!(
            mode.as_deref(),
            Some(crate::db::settings::DEFAULT_LOCAL_API_MODE),
            "即使 restore 后迁移/清理失败，DB 中的 local_api_mode 也必须被 fail-closed 重置为 off"
        );
        assert_eq!(
            crate::db::settings::get_setting(&conn, crate::db::settings::KEY_AGENT_LOCAL_API_READ)
                .unwrap()
                .as_deref(),
            Some("false")
        );
        assert_eq!(
            crate::db::settings::get_setting(&conn, crate::db::settings::KEY_AGENT_LOCAL_API_WRITE)
                .unwrap()
                .as_deref(),
            Some("false")
        );
    }

    #[test]
    fn auto_backup_due_and_file_name_matching() {
        assert!(is_auto_backup_due(None, 7, 1_000_000));
        assert!(!is_auto_backup_due(Some(1_000_000), 7, 1_000_000 + 6 * 86_400));
        assert!(is_auto_backup_due(Some(1_000_000), 7, 1_000_000 + 7 * 86_400));
        // 系统时钟回拨（last_ts 在未来）视为到期，防止停摆
        assert!(is_auto_backup_due(Some(2_000_000), 7, 1_000_000));
        // interval_days 越界被 clamp 到 >= 1 天
        assert!(!is_auto_backup_due(Some(1_000_000), 0, 1_000_000 + 3600));
        assert!(is_auto_backup_due(Some(1_000_000), 0, 1_000_000 + 86_400));

        assert!(is_auto_backup_file_name("relwatch-auto-backup.20260401-120000.db"));
        assert!(is_auto_backup_file_name("relwatch-auto-backup.20260401-120000-1.db"));
        assert!(!is_auto_backup_file_name("relwatch-auto-backup.old.db"));
        assert!(!is_auto_backup_file_name("relwatch-auto-backup.20260401-120000-abc.db"));
        assert!(!is_auto_backup_file_name("relwatch-backup.20260401-120000.host.db"));
        assert!(!is_auto_backup_file_name("relwatch-auto-backup..db"));
        assert!(!is_auto_backup_file_name("relwatch-auto-backup.20260401-120000.db.tmp"));
        assert!(!is_auto_backup_file_name("notes.txt"));
    }

    #[test]
    fn validate_auto_backup_dir_rejects_root_and_app_data_dir() {
        let data_dir = crate::db::init::app_data_dir();
        assert_eq!(
            validate_auto_backup_dir(&data_dir).unwrap_err().to_ipc_string(),
            "err.backup_invalid_dir"
        );
        assert!(validate_auto_backup_dir(&data_dir.join("backups")).is_ok());

        let root = data_dir.ancestors().last().unwrap();
        assert_eq!(
            validate_auto_backup_dir(root).unwrap_err().to_ipc_string(),
            "err.backup_invalid_dir"
        );
    }

    #[tokio::test]
    async fn import_resets_auto_backup_settings_fail_closed() {
        let _import_guard = IMPORT_TEST_LOCK.lock().await;
        let dir = TempDirGuard::new("import_reset_auto_backup");
        let backup_file = dir.path().join("with_auto_backup.db");

        let src_pool = init_memory_pool().unwrap();
        {
            let conn = src_pool.get().unwrap();
            settings::set_setting(&conn, KEY_AUTO_BACKUP_ENABLED, "true").unwrap();
            settings::set_setting(&conn, KEY_AUTO_BACKUP_DIR, "/some/other/machine/backups").unwrap();
            settings::set_setting(&conn, KEY_LAST_AUTO_BACKUP_AT, "9999999999").unwrap();
        }
        export_backup_to_path(&src_pool, backup_file.clone())
            .await
            .unwrap();

        let dst_pool = init_memory_pool().unwrap();
        let gate = ConcurrencyGate::new(1);
        let auto_gate = ConcurrencyGate::new(1);
        import_backup_from_path(&dst_pool, &gate, &auto_gate, backup_file)
            .await
            .unwrap();

        let conn = dst_pool.get().unwrap();
        assert_eq!(
            settings::get_setting(&conn, KEY_AUTO_BACKUP_ENABLED).unwrap().as_deref(),
            Some("false")
        );
        assert_eq!(
            settings::get_setting(&conn, KEY_AUTO_BACKUP_DIR).unwrap().as_deref(),
            Some("")
        );
        assert_eq!(
            settings::get_setting(&conn, KEY_LAST_AUTO_BACKUP_AT).unwrap().as_deref(),
            Some("")
        );
    }

    #[tokio::test]
    async fn auto_backup_creates_valid_db_prunes_oldest_and_keeps_manual_files() {
        let dir = TempDirGuard::new("auto_rotate");
        let pool = init_memory_pool().unwrap();
        {
            let conn = pool.get().unwrap();
            crate::db::sources::add_source(&conn, "github", "org", "repo", "").unwrap();
        }

        // 放一个手动备份与一个无关文件，轮转绝对不能误删
        let manual = dir.path().join("relwatch-backup.20250101-000000.host.db");
        let other = dir.path().join("readme.txt");
        std::fs::write(&manual, b"manual").unwrap();
        std::fs::write(&other, b"other").unwrap();

        let names = [
            "relwatch-auto-backup.20260401-010000.db",
            "relwatch-auto-backup.20260402-010000.db",
            "relwatch-auto-backup.20260403-010000.db",
        ];
        let mut last_outcome = None;
        for (idx, name) in names.iter().enumerate() {
            let outcome = run_auto_backup_once_with_name(
                &pool,
                dir.path().to_path_buf(),
                (*name).to_string(),
                2,
                1_700_000_000 + idx as i64 * 86_400,
            )
            .await
            .unwrap();
            assert!(validate_sqlite_file(outcome.path.to_str().unwrap()).is_ok());
            last_outcome = Some(outcome);
        }

        let last = last_outcome.unwrap();
        assert_eq!(last.pruned, 1);
        assert!(!dir.path().join(names[0]).exists(), "最旧自动备份应被轮转删除");
        assert!(dir.path().join(names[1]).exists());
        assert!(dir.path().join(names[2]).exists());
        assert!(manual.exists(), "手动备份不得被自动轮转删除");
        assert!(other.exists(), "无关文件不得被自动轮转删除");

        let info = get_auto_backup_info(&pool).await.unwrap();
        assert_eq!(info.last_backup_at, Some(1_700_000_000 + 2 * 86_400));
        let conn = pool.get().unwrap();
        let logs = crate::db::logs::get_logs(&conn, 10).unwrap();
        assert!(logs
            .iter()
            .any(|l| l.message_key.as_deref() == Some("backup.auto_created")));
    }
}
