use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;

use rusqlite::backup::Backup;
use rusqlite::Connection;
use serde_json::json;

use crate::agent_gate::ConcurrencyGate;
use crate::db::DbPool;
use crate::error::{AppError, AppResult, DbError};

fn sibling_temp_path(target: &Path) -> PathBuf {
    let mut name = target.file_name().unwrap_or_default().to_os_string();
    name.push(format!(".tmp-{}", std::process::id()));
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
    import_backup_from_path_tracked(
        pool,
        agent_gate,
        automation_gate,
        src_path,
        Arc::new(AtomicBool::new(false)),
    )
    .await
}

pub async fn import_backup_from_path_tracked(
    pool: &DbPool,
    agent_gate: &Arc<ConcurrencyGate>,
    automation_gate: &Arc<ConcurrencyGate>,
    src_path: PathBuf,
    restore_attempted: Arc<AtomicBool>,
) -> AppResult<()> {
    let path_str = src_path.to_string_lossy().to_string();
    let pool = pool.clone();
    let agent_gate = agent_gate.clone();
    let automation_gate = automation_gate.clone();

    tokio::task::spawn_blocking(move || -> AppResult<()> {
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
        crate::db::logs::write_log_key(
            &dst_conn,
            "INFO",
            "backup.imported",
            &json!({"path": &path_str}).to_string(),
        );
        Ok(())
    })
    .await
    .map_err(|e| AppError::validation_args("err.backup_restore_failed", [e.to_string()]))??;

    Ok(())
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
            .prepare("SELECT r.ai_summary, r.ai_importance, r.body_translated FROM releases r")
            .is_ok());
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
        let restore_attempted = Arc::new(AtomicBool::new(false));
        let err = import_backup_from_path_tracked(
            &dst_pool,
            &gate,
            &auto_gate,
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
}
