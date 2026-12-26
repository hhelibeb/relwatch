use rusqlite::{Connection, Result};
use std::path::PathBuf;

use crate::error::DbResult;

pub fn app_data_dir() -> PathBuf {
    dirs::data_dir()
        .expect("Failed to get app data dir")
        .join("RelWatch")
}

pub fn db_path() -> PathBuf {
    app_data_dir().join("database.db")
}

/// 仅测试使用的内存库（生产走 `db_path` + 连接池）。
#[cfg(test)]
pub fn init_memory_db() -> Result<Connection> {
    let conn = Connection::open_in_memory()?;
    conn.execute_batch("PRAGMA foreign_keys=ON;")?;
    apply_schema(&conn)?;
    migrate(&conn)?;
    Ok(conn)
}

#[cfg(test)]
pub fn init_memory_pool() -> DbResult<crate::db::DbPool> {
    use std::sync::atomic::{AtomicU64, Ordering};
    static NEXT_ID: AtomicU64 = AtomicU64::new(0);
    let name = format!(
        "file:relwatch_test_{}?mode=memory&cache=shared",
        NEXT_ID.fetch_add(1, Ordering::Relaxed)
    );
    let manager = crate::db::SqliteConnectionManager::file(&name).with_init(|conn| {
        conn.execute_batch(
            "PRAGMA foreign_keys=ON;
             PRAGMA busy_timeout=5000;",
        )
    });
    let pool = r2d2::Pool::builder().max_size(2).build(manager)?;
    {
        let conn = pool.get()?;
        apply_schema(&conn)?;
        migrate(&conn)?;
    }
    Ok(pool)
}

pub fn init_pool() -> DbResult<crate::db::DbPool> {
    let dir = app_data_dir();
    std::fs::create_dir_all(&dir).expect("Failed to create app data dir");

    let manager = crate::db::SqliteConnectionManager::file(db_path()).with_init(|conn| {
        conn.execute_batch(
            "PRAGMA journal_mode=WAL;
             PRAGMA wal_autocheckpoint=1000;
             PRAGMA foreign_keys=ON;
             PRAGMA busy_timeout=5000;",
        )
    });

    let pool = r2d2::Pool::builder().max_size(16).build(manager)?;

    {
        let conn = pool.get()?;
        apply_schema(&conn)?;
        migrate(&conn)?;
        cleanup_stale_agent_runs(&conn)?;
    }

    Ok(pool)
}

/// agent_runs 建表列定义（apply_schema 与重建型 Migration 共用，避免两份字面 SQL 脱节）。
/// status 带 CHECK 约束（防御非法状态值）；注意旧库（未走重建的）agent_runs 表没有该
/// CHECK，仅新建库与重建库生效——Migration 16 负责把存量库补齐。
///
/// `unknown` 是「结果未知」终态：终态事件丢失（`err.agent.end_lost`）或应用重启时
/// 未落终态的 run。语义上区别于 failed：任务**可能已经执行完成**，只是结果没能记录。
const AGENT_RUNS_COLUMNS: &str = "(
            id INTEGER PRIMARY KEY AUTOINCREMENT,
            session_key TEXT NOT NULL,
            skill_path TEXT,
            entities TEXT NOT NULL DEFAULT '[]',
            instruction TEXT NOT NULL DEFAULT '',
            model TEXT,
            session_path TEXT,
            status TEXT NOT NULL DEFAULT 'pending' CHECK (status IN ('pending', 'running', 'success', 'failed', 'timeout', 'cancelled', 'unknown')),
            exit_code INTEGER,
            stdout TEXT,
            stderr TEXT,
            error TEXT,
            started_at TEXT,
            finished_at TEXT,
            created_at TEXT NOT NULL,
            files TEXT,
            origin TEXT NOT NULL DEFAULT 'manual',
            automation_rule_id INTEGER,
            session_title TEXT
        )";

/// agent_runs 的全部列名（按建表顺序），重建型 Migration 据此做列交集拷贝。
const AGENT_RUNS_COLUMN_NAMES: &[&str] = &[
    "id",
    "session_key",
    "skill_path",
    "entities",
    "instruction",
    "model",
    "session_path",
    "status",
    "exit_code",
    "stdout",
    "stderr",
    "error",
    "started_at",
    "finished_at",
    "created_at",
    "files",
    "origin",
    "automation_rule_id",
    "session_title",
];

const AGENT_RUNS_SESSION_INDEX: &str =
    "CREATE INDEX IF NOT EXISTS idx_agent_runs_session ON agent_runs(session_key);";

const SECONDARY_INDEXES_SQL: &str = "
    CREATE INDEX IF NOT EXISTS idx_releases_source_published ON releases(source_id, published_at DESC);
    CREATE INDEX IF NOT EXISTS idx_notification_state_status ON notification_state(status);
    CREATE INDEX IF NOT EXISTS idx_logs_level_id ON logs(level, id DESC);
    CREATE INDEX IF NOT EXISTS idx_logs_created_at ON logs(created_at);
    CREATE INDEX IF NOT EXISTS idx_agent_runs_status_session ON agent_runs(status, session_key);
    CREATE INDEX IF NOT EXISTS idx_automation_runs_rule_created ON automation_runs(rule_id, created_at DESC);
    CREATE INDEX IF NOT EXISTS idx_automation_runs_created ON automation_runs(created_at DESC);
    CREATE UNIQUE INDEX IF NOT EXISTS idx_automation_runs_dedupe
        ON automation_runs(rule_id, dedupe_key)
        WHERE status != 'skipped' AND trigger_source != 'test_run';
";

const AUTOMATION_TABLES_SQL: &str = "
    CREATE TABLE IF NOT EXISTS automation_rules (
        id INTEGER PRIMARY KEY AUTOINCREMENT,
        name TEXT NOT NULL,
        enabled INTEGER NOT NULL DEFAULT 1,
        trigger_type TEXT NOT NULL,
        conditions_json TEXT NOT NULL,
        action_type TEXT NOT NULL DEFAULT 'run_agent',
        action_config_json TEXT NOT NULL,
        guard_config_json TEXT NOT NULL,
        last_triggered_at TEXT,
        created_at TEXT NOT NULL,
        updated_at TEXT NOT NULL
    );

    CREATE TABLE IF NOT EXISTS automation_runs (
        id INTEGER PRIMARY KEY AUTOINCREMENT,
        rule_id INTEGER NOT NULL,
        rule_name_snapshot TEXT NOT NULL,
        event_type TEXT NOT NULL,
        trigger_source TEXT NOT NULL,
        dedupe_key TEXT NOT NULL,
        source_id INTEGER,
        release_id INTEGER,
        status TEXT NOT NULL,
        skip_reason TEXT,
        agent_run_id INTEGER,
        session_key TEXT,
        error TEXT,
        created_at TEXT NOT NULL,
        finished_at TEXT,
        FOREIGN KEY (rule_id) REFERENCES automation_rules(id) ON DELETE CASCADE,
        FOREIGN KEY (agent_run_id) REFERENCES agent_runs(id) ON DELETE SET NULL
    );
";

pub fn apply_schema(conn: &Connection) -> Result<()> {
    conn.execute_batch(&(
        "CREATE TABLE IF NOT EXISTS sources (
            id INTEGER PRIMARY KEY AUTOINCREMENT,
            source_type TEXT NOT NULL,
            owner TEXT NOT NULL,
            repo TEXT NOT NULL,
            -- 0 = 未设置/跟随全局（调度只读全局周期，此列当前无读取方；
            -- 存量行的归一化见 Migration 20）。
            poll_interval_minutes INTEGER NOT NULL DEFAULT 0,
            enabled INTEGER NOT NULL DEFAULT 1,
            last_checked_at TEXT,
            last_check_status TEXT NOT NULL DEFAULT 'unknown',
            last_check_message TEXT,
            consecutive_failures INTEGER NOT NULL DEFAULT 0,
            last_new_count INTEGER NOT NULL DEFAULT 0,
            muted INTEGER NOT NULL DEFAULT 0,
            created_at TEXT NOT NULL,
            updated_at TEXT NOT NULL,
            UNIQUE(source_type, owner, repo)
        );

        CREATE TABLE IF NOT EXISTS releases (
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
            UNIQUE(source_id, tag_name),
            FOREIGN KEY (source_id) REFERENCES sources(id) ON DELETE CASCADE
        );

        CREATE TABLE IF NOT EXISTS notification_state (
            id INTEGER PRIMARY KEY AUTOINCREMENT,
            release_id INTEGER NOT NULL UNIQUE,
            status TEXT NOT NULL DEFAULT 'pending',
            last_notified_at TEXT,
            notify_failures INTEGER NOT NULL DEFAULT 0,
            created_at TEXT NOT NULL,
            updated_at TEXT NOT NULL,
            FOREIGN KEY (release_id) REFERENCES releases(id) ON DELETE CASCADE
        );

        CREATE TABLE IF NOT EXISTS app_settings (
            key TEXT PRIMARY KEY,
            value TEXT NOT NULL
        );

        CREATE TABLE IF NOT EXISTS logs (
            id INTEGER PRIMARY KEY AUTOINCREMENT,
            level TEXT NOT NULL,
            message TEXT NOT NULL,
            created_at TEXT NOT NULL
        );

        -- 诊断统计：功能按钮点击次数（按天分桶）。
        -- 纯本地记录，不上传；随数据库备份导出/恢复；SUM(count) 即累计，GROUP BY day 看趋势。
        CREATE TABLE IF NOT EXISTS usage_stats (
            key TEXT NOT NULL,
            day TEXT NOT NULL,
            count INTEGER NOT NULL DEFAULT 0,
            PRIMARY KEY (key, day)
        );

        -- AI（DeepSeek 兼容 API）token 用量：每次成功的 chat/completions 调用一行。
        -- 覆盖摘要 / 翻译 / 语言检测 / 连接测试；source_id 为 NULL 表示无源调用
        -- （连接测试），release_id 为 NULL 时同样可能（连接测试）。
        -- 成本预留设计：cache_hit / cache_miss 分列（DeepSeek 缓存命中单价约
        -- 为未命中的 1/10）+ model + day 已把金额核算的全部维度采齐，将来做
        -- 费用展示由前端按单价表现算，历史数据无需迁移。
        -- day 为本地日期（与 usage_stats 同口径，GROUP BY day 即日历聚合）。
        CREATE TABLE IF NOT EXISTS ai_usage (
            id INTEGER PRIMARY KEY AUTOINCREMENT,
            release_id INTEGER,
            source_id INTEGER,
            action TEXT NOT NULL,
            model TEXT,
            prompt_tokens INTEGER NOT NULL DEFAULT 0,
            completion_tokens INTEGER NOT NULL DEFAULT 0,
            cache_hit_tokens INTEGER NOT NULL DEFAULT 0,
            cache_miss_tokens INTEGER NOT NULL DEFAULT 0,
            estimated INTEGER NOT NULL DEFAULT 0,
            duration_ms INTEGER NOT NULL DEFAULT 0,
            day TEXT NOT NULL,
            created_at TEXT NOT NULL
        );

        CREATE INDEX IF NOT EXISTS idx_ai_usage_day ON ai_usage(day);
        CREATE INDEX IF NOT EXISTS idx_ai_usage_source ON ai_usage(source_id);

        CREATE TABLE IF NOT EXISTS agent_runs "
            .to_string()
            + AGENT_RUNS_COLUMNS
            + ";\n\n        "
            + AGENT_RUNS_SESSION_INDEX
            + "\n"
            + AUTOMATION_TABLES_SQL),
    )?;
    Ok(())
}

pub fn migrate(conn: &Connection) -> Result<()> {
    // 两条防线合起来保证「要么整体生效，要么下次重试」：
    //
    // 1. 事务：execute_batch 逐条 autocommit，中途失败（磁盘满、进程被杀）会留下半执行的
    //    迁移——旧版本曾因此让 releases 缺列，整表读取（query_releases / get_release）
    //    永久报错，重启也不会自愈。BEGIN IMMEDIATE 而非 DEFERRED：DEFERRED 先以读事务跑
    //    pragma_table_info 再升级为写事务，WAL 下若期间有别的连接提交过，升级会直接 BUSY
    //    （busy_timeout 对该场景无效）；备份导入路径是在应用运行中调 migrate 的。
    // 2. 逐列守卫（见 `migrate_steps`）：事务只能挡本次执行中途失败，挡不住已经被历史
    //    版本写成半迁移状态的库。
    conn.execute_batch("BEGIN IMMEDIATE")?;
    match migrate_steps(conn) {
        Ok(()) => conn.execute_batch("COMMIT"),
        Err(e) => {
            let _ = conn.execute_batch("ROLLBACK");
            Err(e)
        }
    }
}

fn migrate_steps(conn: &Connection) -> Result<()> {
    // 守卫逐列判断，不用「组守卫」（只看组内首列）：组守卫对已经半迁移的库会永久跳过
    // 缺口（它已当成整组执行过），而重跑整组又会以 duplicate column 失败。
    // Migration 1–4: releases.ai_summary, logs.message_*, sources 健康状态与 description
    if !table_has_column(conn, "releases", "ai_summary") {
        conn.execute_batch("ALTER TABLE releases ADD COLUMN ai_summary TEXT")?;
    }
    if !table_has_column(conn, "logs", "message_key") {
        conn.execute_batch("ALTER TABLE logs ADD COLUMN message_key TEXT")?;
    }
    if !table_has_column(conn, "logs", "message_args") {
        conn.execute_batch("ALTER TABLE logs ADD COLUMN message_args TEXT")?;
    }
    if !table_has_column(conn, "sources", "last_checked_at") {
        conn.execute_batch("ALTER TABLE sources ADD COLUMN last_checked_at TEXT")?;
    }
    if !table_has_column(conn, "sources", "last_check_status") {
        conn.execute_batch(
            "ALTER TABLE sources ADD COLUMN last_check_status TEXT NOT NULL DEFAULT 'unknown'",
        )?;
    }
    if !table_has_column(conn, "sources", "last_check_message") {
        conn.execute_batch("ALTER TABLE sources ADD COLUMN last_check_message TEXT")?;
    }
    if !table_has_column(conn, "sources", "consecutive_failures") {
        conn.execute_batch(
            "ALTER TABLE sources ADD COLUMN consecutive_failures INTEGER NOT NULL DEFAULT 0",
        )?;
    }
    if !table_has_column(conn, "sources", "last_new_count") {
        conn.execute_batch(
            "ALTER TABLE sources ADD COLUMN last_new_count INTEGER NOT NULL DEFAULT 0",
        )?;
    }
    if !table_has_column(conn, "sources", "description") {
        conn.execute_batch("ALTER TABLE sources ADD COLUMN description TEXT")?;
    }

    // Migration 5: releases.retry_count
    if !table_has_column(conn, "releases", "retry_count") {
        conn.execute_batch(
            "ALTER TABLE releases ADD COLUMN retry_count INTEGER NOT NULL DEFAULT 0;",
        )?;
    }

    // Migration 6: notification_state.last_notified_at
    if !table_has_column(conn, "notification_state", "last_notified_at") {
        conn.execute_batch("ALTER TABLE notification_state ADD COLUMN last_notified_at TEXT;")?;
    }

    // Migration 7: sources.muted
    if !table_has_column(conn, "sources", "muted") {
        conn.execute_batch("ALTER TABLE sources ADD COLUMN muted INTEGER NOT NULL DEFAULT 0;")?;
    }

    // Migration 8: logs.rendered_message
    if !table_has_column(conn, "logs", "rendered_message") {
        conn.execute_batch("ALTER TABLE logs ADD COLUMN rendered_message TEXT;")?;

        let _ = conn.execute(
            "UPDATE logs SET rendered_message = NULL WHERE rendered_message LIKE '%{%}%'",
            [],
        );

        match super::logs::backfill_rendered_messages(conn) {
            Ok(n) if n > 0 => {
                log::info!("已回填 {} 条日志的 rendered_message", n);
            }
            Ok(_) => {}
            Err(e) => {
                log::error!("回填 rendered_message 失败: {}", e);
            }
        }
    }

    // Migration 9: releases.body_translated + translate_retry_count
    if !table_has_column(conn, "releases", "body_translated") {
        conn.execute_batch("ALTER TABLE releases ADD COLUMN body_translated TEXT;")?;
    }
    if !table_has_column(conn, "releases", "translate_retry_count") {
        conn.execute_batch(
            "ALTER TABLE releases ADD COLUMN translate_retry_count INTEGER NOT NULL DEFAULT 0;",
        )?;
    }

    // Migration 10: releases.extra_metadata
    if !table_has_column(conn, "releases", "extra_metadata") {
        conn.execute_batch("ALTER TABLE releases ADD COLUMN extra_metadata TEXT;")?;
    }

    // Migration 11: sources.config
    if !table_has_column(conn, "sources", "config") {
        conn.execute_batch("ALTER TABLE sources ADD COLUMN config TEXT;")?;
    }

    // Migration 14: Agent 全局化（移除旧绑定表与 binding_id 版 agent_runs）
    let has_bindings_table: bool = conn
        .prepare("SELECT 1 FROM sqlite_master WHERE type='table' AND name='source_agent_bindings'")
        .and_then(|mut s| s.exists([]))
        .unwrap_or(false);
    if has_bindings_table {
        conn.execute_batch("DROP TABLE source_agent_bindings;")?;
    }
    if table_has_column(conn, "agent_runs", "binding_id") {
        conn.execute_batch("DROP TABLE agent_runs;")?;
        conn.execute_batch(&format!(
            "CREATE TABLE agent_runs {};\n{}",
            AGENT_RUNS_COLUMNS, AGENT_RUNS_SESSION_INDEX
        ))?;
    }

    // Migration 15: agent_runs.model
    if !table_has_column(conn, "agent_runs", "model") {
        conn.execute_batch("ALTER TABLE agent_runs ADD COLUMN model TEXT;")?;
    }

    // ── Migration 16: agent_runs 新增 `files` 列 + `unknown` 状态 ──
    // `files`：本次提交附带的本地文件绝对路径（JSON 数组）。
    // `unknown`：结果未知终态（终态事件丢失 / 应用重启时未落终态），与 failed 区分——
    // 它**可能已经执行完成**，误标 failed 会让用户以为没跑而重复提交。
    // 两者都无法用 ALTER TABLE 表达（CHECK 约束固化在表 DDL 里），故整表重建；
    // 重建走「新建 → 列交集拷贝 → 换名」，存量数据不丢。
    if agent_runs_needs_rebuild(conn)? {
        rebuild_agent_runs(conn)?;
    }

    // ── Migration 17: releases.flag（用户旗标）+ releases.version_bump（semver 变化类型）──
    // flag：0 = 未标记，1-6 = 预设颜色（红/橙/黄/绿/蓝/紫），语义由用户自行赋予。
    // version_bump：相对同 source 上一版本（按 published_at）的 semver 变化类型
    // （major/minor/patch），新增列时对存量数据逐 source 回填（量级 = 全部 release
    // 行数，启动一次性成本）；此后由批量保存入口（db::save::save_entries_generic /
    // huggingface::insert_new_models）在该 source 本轮有新插入时统一重算一次。
    // 注意 insert_release 单条插入**不再**触发重算（避免历史模式批量插入退化为
    // O(N²)），调用方契约见 releases::recompute_version_bumps。
    if !table_has_column(conn, "releases", "flag") {
        conn.execute_batch("ALTER TABLE releases ADD COLUMN flag INTEGER NOT NULL DEFAULT 0;")?;
    }
    if !table_has_column(conn, "releases", "version_bump") {
        conn.execute_batch("ALTER TABLE releases ADD COLUMN version_bump TEXT;")?;
        match backfill_version_bumps(conn) {
            Ok(n) if n > 0 => {
                log::info!("已回填 {} 个源的 version_bump", n);
                // 结果落到 logs 表（日志页可见），避免「筛选结果偏少却无从查因」
                super::logs::write_log_key(
                    conn,
                    "INFO",
                    "migration.version_bump_backfilled",
                    &serde_json::json!({ "count": n }).to_string(),
                );
            }
            Ok(_) => {}
            Err(e) => {
                log::error!("回填 version_bump 失败: {}", e);
                super::logs::write_log_key(
                    conn,
                    "ERROR",
                    "migration.version_bump_backfill_failed",
                    &serde_json::json!({ "error": &e }).to_string(),
                );
            }
        }
    }

    // ── Migration 18: 脱敏存量日志/源状态中的明文凭据 ──
    // 新增的日志与源状态出口已默认脱敏（`db::logs::write_log*` + `poll.rs` 的失败分支），
    // 但历史行里仍是明文（日志留存 14 天、可搜索、可导出）。
    // 这里做一次性清洗，用 app_settings 标记避免
    // 每次启动全表扫描；清洗失败不阻塞启动（不写标记，下次启动重试）。
    const REDACTION_MARKER: &str = "migration.log_redaction_v1";
    let already_redacted = super::settings::get_setting(conn, REDACTION_MARKER)
        .ok()
        .flatten()
        .is_some();
    if !already_redacted {
        match redact_existing_credentials(conn) {
            Ok(count) => {
                let _ = super::settings::set_setting(conn, REDACTION_MARKER, "1");
                if count > 0 {
                    log::info!("已脱敏 {} 行历史记录中的明文凭据", count);
                    // 结果落到日志页，让用户知道历史里曾出现过明文凭据
                    super::logs::write_log_key(
                        conn,
                        "INFO",
                        "migration.log_redacted",
                        &serde_json::json!({ "count": count }).to_string(),
                    );
                }
            }
            Err(e) => log::error!("历史凭据脱敏失败（不写标记，下次启动重试）: {}", e),
        }
    }

    // Migration 19: notification_state.notify_failures（刻意不在 set_last_notified_at 清零，避免每轮重置重试上限）
    if !table_has_column(conn, "notification_state", "notify_failures") {
        conn.execute_batch(
            "ALTER TABLE notification_state ADD COLUMN notify_failures INTEGER NOT NULL DEFAULT 0;",
        )?;
    }

    // Migration 20: sources.poll_interval_minutes 归一为 0（只改历史默认 30，保留其他显式配置值）
    const SOURCE_INTERVAL_MARKER: &str = "migration.source_interval_follow_global_v1";
    let interval_normalized = super::settings::get_setting(conn, SOURCE_INTERVAL_MARKER)
        .ok()
        .flatten()
        .is_some();
    if !interval_normalized {
        match conn.execute(
            "UPDATE sources SET poll_interval_minutes = 0 WHERE poll_interval_minutes = 30",
            [],
        ) {
            Ok(count) => {
                let _ = super::settings::set_setting(conn, SOURCE_INTERVAL_MARKER, "1");
                if count > 0 {
                    log::info!("已将 {} 个源的检查间隔归一为「未设置」", count);
                    super::logs::write_log_key(
                        conn,
                        "INFO",
                        "migration.source_interval_normalized",
                        &serde_json::json!({ "count": count }).to_string(),
                    );
                }
            }
            Err(e) => log::error!("源检查间隔归一失败（不写标记，下次启动重试）: {}", e),
        }
    }

    if !table_has_column(conn, "agent_runs", "origin") {
        conn.execute_batch("ALTER TABLE agent_runs ADD COLUMN origin TEXT NOT NULL DEFAULT 'manual';")?;
    }
    if !table_has_column(conn, "agent_runs", "automation_rule_id") {
        conn.execute_batch("ALTER TABLE agent_runs ADD COLUMN automation_rule_id INTEGER;")?;
    }
    if !table_has_column(conn, "agent_runs", "session_title") {
        conn.execute_batch("ALTER TABLE agent_runs ADD COLUMN session_title TEXT;")?;
    }
    conn.execute_batch(AUTOMATION_TABLES_SQL)?;

    // Migration 21: RSS/Atom 条件请求缓存列（独立于用户可编辑的 config JSON，避免互相覆盖）
    if !table_has_column(conn, "sources", "http_etag") {
        conn.execute_batch("ALTER TABLE sources ADD COLUMN http_etag TEXT;")?;
    }
    if !table_has_column(conn, "sources", "http_last_modified") {
        conn.execute_batch("ALTER TABLE sources ADD COLUMN http_last_modified TEXT;")?;
    }

    // Migration 22: 退场「稍后提醒（snooze）」与「AI 重要度分级」后的幂等兼容迁移。
    // 同时覆盖应用升级与旧版本 SQLite 备份导入：
    // 1. 历史 snoozed 记录平滑恢复为 pending，避免变成既非未读也非已读的幽灵状态；
    // 2. 清理废弃的 app_settings 键（保留旧表列 releases.ai_importance / notification_state.snooze_until 不做破坏性 DROP）；
    // 3. 若 deepseek_prompt 恰好为旧版默认模板（未定制），自动重置以回落新版无重要度默认提示词。
    if table_has_column(conn, "notification_state", "snooze_until") {
        conn.execute(
            "UPDATE notification_state
             SET status = 'pending', snooze_until = NULL, last_notified_at = NULL, notify_failures = 0
             WHERE status = 'snoozed'",
            [],
        )?;
    } else {
        conn.execute(
            "UPDATE notification_state
             SET status = 'pending', last_notified_at = NULL, notify_failures = 0
             WHERE status = 'snoozed'",
            [],
        )?;
    }
    conn.execute(
        "DELETE FROM app_settings WHERE key IN ('deepseek_min_importance', 'show_importance')",
        [],
    )?;
    if let Ok(Some(saved_prompt)) =
        super::settings::get_setting(conn, super::settings::KEY_DEEPSEEK_PROMPT)
    {
        if super::settings::strip_prompt_suffix(&saved_prompt).trim()
            == super::settings::LEGACY_DEFAULT_DEEPSEEK_PROMPT_EDITABLE.trim()
        {
            conn.execute(
                "DELETE FROM app_settings WHERE key = ?1",
                [super::settings::KEY_DEEPSEEK_PROMPT],
            )?;
        }
    }
    // 4. 清理历史自动化规则中残留的 min_importance 条件：
    //    - 仅含 null/空/"小" 的规则直接剥离该键，保持启用状态不变；
    //    - 原本启用且设置了实质重要度过滤（如 "大"/"中"）的规则按 fail-closed 自动暂停并记 WARN 日志，
    //      避免条件消失后静默放宽触发范围。剥离键后后续启动不再命中，保证幂等。
    if table_has_column(conn, "automation_rules", "conditions_json") {
        let mut stmt = conn.prepare(
            "SELECT id, name, enabled, conditions_json
             FROM automation_rules
             WHERE conditions_json LIKE '%min_importance%'",
        )?;
        let legacy_rules: Vec<(i64, String, i64, String)> = stmt
            .query_map([], |row| {
                Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?))
            })?
            .collect::<std::result::Result<Vec<_>, _>>()?;
        drop(stmt);

        for (rule_id, rule_name, enabled, raw_json) in legacy_rules {
            let Ok(mut val) = serde_json::from_str::<serde_json::Value>(&raw_json) else {
                continue;
            };
            let Some(obj) = val.as_object_mut() else {
                continue;
            };
            let Some(removed_val) = obj.remove("min_importance") else {
                continue;
            };
            let had_restrictive_filter = removed_val
                .as_str()
                .map(str::trim)
                .is_some_and(|s| !s.is_empty() && s != "小");
            let cleaned_json = serde_json::to_string(&val).unwrap_or(raw_json);
            if enabled != 0 && had_restrictive_filter {
                conn.execute(
                    "UPDATE automation_rules SET conditions_json = ?1, enabled = 0 WHERE id = ?2",
                    rusqlite::params![cleaned_json, rule_id],
                )?;
                let args = serde_json::json!({ "rule": rule_name }).to_string();
                super::logs::write_log_key(
                    conn,
                    "WARN",
                    "automation.log_rule_paused_importance_removed",
                    &args,
                );
            } else {
                conn.execute(
                    "UPDATE automation_rules SET conditions_json = ?1 WHERE id = ?2",
                    rusqlite::params![cleaned_json, rule_id],
                )?;
            }
        }
    }

    // 建索引放在所有列迁移之后，避免旧版备份在补列前因缺列报错
    conn.execute_batch(SECONDARY_INDEXES_SQL)?;

    Ok(())
}

/// 一次性清洗历史明文凭据（Migration 18）：`logs` 三列 + `sources.last_check_message`。
///
/// 只更新真正变化的行（大多数行不含 `://`，脱敏后与原文相同），返回受影响行数。
/// `rendered_message` 由 `message_args` 渲染而来，同一 URL 文本在两侧被同等替换，
/// 因此无需重新渲染即可保持两列一致。
///
/// **内存约束**：`logs` 按 `id` 游标**分批**读取（每批 [`REDACT_BATCH`] 行），不一次性
/// `collect` 全表。当前现网仅约 3 千行（默认 `log_retention_days=14` 自动清理），
/// 但 `log_retention_days` 可被用户设为 0（不清理），届时表可无界增长；而本函数跑在
/// **启动路径**上，全表读内存会把启动时间和内存占用一起放大。游标分页稳定：
/// 循环内只 UPDATE 不改 id、也不 INSERT（`migration.log_redacted` 日志在循环结束后才写），
/// 故 `WHERE id > ?` 不会漏行也不会重复。
///
/// `sources` 不分批：其行数由用户手动添加的监控源决定（现网 14，量级为十位数），
/// 不是随运行时间增长的表。
fn redact_existing_credentials(conn: &Connection) -> std::result::Result<usize, String> {
    /// 单批读取行数：兼顾启动延迟与内存（约 3 千行现网数据一轮即可全部覆盖）。
    const REDACT_BATCH: i64 = 500;

    let mut updated = 0usize;
    let mut last_id = 0i64;

    loop {
        let batch: Vec<(i64, String, Option<String>, Option<String>)> = {
            let mut stmt = conn
                .prepare(
                    "SELECT id, message, message_args, rendered_message FROM logs \
                     WHERE id > ?1 ORDER BY id LIMIT ?2",
                )
                .map_err(|e| e.to_string())?;
            let rows = stmt
                .query_map(rusqlite::params![last_id, REDACT_BATCH], |row| {
                    Ok((
                        row.get::<_, i64>(0)?,
                        row.get::<_, String>(1)?,
                        row.get::<_, Option<String>>(2)?,
                        row.get::<_, Option<String>>(3)?,
                    ))
                })
                .map_err(|e| e.to_string())?
                .collect::<std::result::Result<Vec<_>, _>>()
                .map_err(|e| e.to_string())?;
            rows
        };
        if batch.is_empty() {
            break;
        }

        for (id, message, args, rendered) in batch {
            last_id = id;
            let new_message = crate::redact::redact(&message);
            let new_args = args.as_deref().map(crate::redact::redact);
            let new_rendered = rendered.as_deref().map(crate::redact::redact);
            if new_message == message
                && new_args.as_deref() == args.as_deref()
                && new_rendered.as_deref() == rendered.as_deref()
            {
                continue;
            }
            conn.execute(
                "UPDATE logs SET message = ?1, message_args = ?2, rendered_message = ?3 WHERE id = ?4",
                rusqlite::params![new_message, new_args, new_rendered, id],
            )
            .map_err(|e| e.to_string())?;
            updated += 1;
        }
    }

    // sources.last_check_message：不经过 `write_log_key` 的第二个凭据出口
    let source_rows: Vec<(i64, String)> = {
        let mut stmt = conn
            .prepare(
                "SELECT id, last_check_message FROM sources WHERE last_check_message IS NOT NULL",
            )
            .map_err(|e| e.to_string())?;
        let rows = stmt
            .query_map([], |row| {
                Ok((row.get::<_, i64>(0)?, row.get::<_, String>(1)?))
            })
            .map_err(|e| e.to_string())?
            .collect::<std::result::Result<Vec<_>, _>>()
            .map_err(|e| e.to_string())?;
        rows
    };

    for (id, message) in source_rows {
        let redacted = crate::redact::redact(&message);
        if redacted == message {
            continue;
        }
        conn.execute(
            "UPDATE sources SET last_check_message = ?1 WHERE id = ?2",
            rusqlite::params![redacted, id],
        )
        .map_err(|e| e.to_string())?;
        updated += 1;
    }

    Ok(updated)
}

/// 对所有 source 重算 version_bump（Migration 17 存量数据一次性回填）。
/// 失败不中断迁移（与 Migration 8 的 rendered_message 回填同策略）：flag 列已就位，
/// version_bump 缺失只影响版本类型筛选的完整性，由日志暴露问题。
fn backfill_version_bumps(conn: &Connection) -> std::result::Result<usize, String> {
    let ids: Vec<i64> = {
        let mut stmt = conn.prepare("SELECT id FROM sources").map_err(|e| e.to_string())?;
        let rows = stmt
            .query_map([], |r| r.get(0))
            .map_err(|e| e.to_string())?
            .collect::<std::result::Result<Vec<_>, _>>()
            .map_err(|e| e.to_string())?;
        rows
    };
    for id in &ids {
        super::releases::recompute_version_bumps(conn, *id)?;
    }
    Ok(ids.len())
}

/// agent_runs 是否需要重建（缺 `files` 列，或 status CHECK 未含 `unknown`）。
///
/// CHECK 约束不进 `pragma_table_info`，只能从 `sqlite_master.sql` 的建表 DDL 里
/// 做字面检测；DDL 读不到（表不存在）时按无需重建处理（apply_schema 后续会建新表）。
fn agent_runs_needs_rebuild(conn: &Connection) -> Result<bool> {
    let ddl: Option<String> = conn
        .query_row(
            "SELECT sql FROM sqlite_master WHERE type='table' AND name='agent_runs'",
            [],
            |row| row.get(0),
        )
        .ok();
    let Some(ddl) = ddl else {
        return Ok(false);
    };
    Ok(!ddl.contains("'unknown'") || !table_has_column(conn, "agent_runs", "files"))
}

/// 表是否含指定列（`pragma_table_info` 探测；迁移期表结构不定，故不缓存）。
fn table_has_column(conn: &Connection, table: &str, column: &str) -> bool {
    conn.prepare(&format!(
        "SELECT 1 FROM pragma_table_info('{table}') WHERE name='{column}'"
    ))
    .and_then(|mut s| s.exists([]))
    .unwrap_or(false)
}

/// 重建 agent_runs（保留数据）：新表 → 列交集拷贝 → 删旧表 → 改名 → 重建索引。
///
/// 拷贝只取「新旧表都存在的列」：新增列（如 files）留 NULL，删除的列自然丢弃，
/// 因此对任意历史版本的表结构都安全。
fn rebuild_agent_runs(conn: &Connection) -> Result<()> {
    let shared: Vec<&str> = AGENT_RUNS_COLUMN_NAMES
        .iter()
        .copied()
        .filter(|c| table_has_column(conn, "agent_runs", c))
        .collect();
    if !shared.contains(&"id") {
        return Ok(()); // 结构异常（无 id 列）：放弃重建，交由上层报错
    }
    let cols = shared.join(", ");
    // 原子性由 migrate() 的外层事务提供：此处不能再开事务（SQLite 不允许嵌套 BEGIN）。
    // 「建表 + 拷贝 + 换名 + 建索引」中途失败会随外层事务一起回滚，半重建的 agent_runs
    // （旧表已删、新表未就位的中间态）不会被提交出去。
    conn.execute_batch(&format!("CREATE TABLE agent_runs_new {}", AGENT_RUNS_COLUMNS))?;
    conn.execute_batch(&format!(
        "INSERT INTO agent_runs_new ({cols}) SELECT {cols} FROM agent_runs;"
    ))?;
    conn.execute_batch("DROP TABLE agent_runs;")?;
    conn.execute_batch("ALTER TABLE agent_runs_new RENAME TO agent_runs;")?;
    conn.execute_batch(AGENT_RUNS_SESSION_INDEX)?;
    conn.execute_batch(
        "CREATE INDEX IF NOT EXISTS idx_agent_runs_status_session ON agent_runs(status, session_key);",
    )?;
    Ok(())
}

/// 启动清理：把上次进程遗留的 pending / running run 批量置终态。
/// 调度器随进程消亡，这些 run 不会有终态写入，不清理则永远挂着。
/// 在应用启动（init_pool）时调用一次。
///
/// **两类遗留 run 的真实语义不同，分开归类**：
/// - **pending（无 started_at）**：从未被调度执行过 —— 确定没跑，置 `cancelled`。
/// - **running（有 started_at）**：已在 pi 里跑起来了，进程被强杀时**可能已经跑完**，
///   只是终态没来得及落库 —— 置 `unknown`（结果未知），而非「已取消」。
///
/// 若一律置 cancelled 并显示「已取消」，用户会以为任务没执行而重跑（重复烧词元、
/// 重复副作用）；`unknown` + 对应文案把这份不确定性如实交还给用户，由他确认后再决定。
pub fn cleanup_stale_agent_runs(conn: &Connection) -> Result<()> {
    let now = chrono::Utc::now().to_rfc3339();
    // pending（未启动）→ cancelled
    conn.execute(
        "UPDATE agent_runs
         SET status = 'cancelled', error = 'err.agent.startup_cleanup_pending', finished_at = ?1
         WHERE status IN ('pending', 'running') AND (started_at IS NULL OR started_at = '')",
        [&now],
    )?;
    // running（已启动，结果未知）→ unknown
    conn.execute(
        "UPDATE agent_runs
         SET status = 'unknown', error = 'err.agent.startup_cleanup_running', finished_at = ?1
         WHERE status IN ('pending', 'running') AND started_at IS NOT NULL AND started_at != ''",
        [&now],
    )?;
    conn.execute(
        "UPDATE automation_runs
         SET status = COALESCE((SELECT ar.status FROM agent_runs ar WHERE ar.id = automation_runs.agent_run_id), 'cancelled'),
             error = COALESCE((SELECT ar.error FROM agent_runs ar WHERE ar.id = automation_runs.agent_run_id), 'err.agent.startup_cleanup_pending'),
             finished_at = ?1
         WHERE status = 'dispatched'",
        [&now],
    )?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::agent::NewRun;

    /// 验证 migrate() 可重复调用（幂等性）
    #[test]
    fn test_migrate_idempotent() {
        let conn = Connection::open_in_memory().unwrap();
        conn.execute_batch("PRAGMA foreign_keys=ON;").unwrap();
        apply_schema(&conn).unwrap();
        migrate(&conn).unwrap();
        // 第二次调用不应报错
        migrate(&conn).unwrap();
    }

    /// 逐列守卫：上次进程在两条 ALTER 之间被杀（message_key 已加、message_args 未加）的库，
    /// 本次启动应把缺的列补上。用「只看组内首列」的组守卫时，这一步会被永久跳过，
    /// 而重跑整组又会以 duplicate column 失败。
    #[test]
    fn test_migrate_repairs_half_applied_step() {
        let conn = Connection::open_in_memory().unwrap();
        conn.execute_batch("PRAGMA foreign_keys=ON;").unwrap();
        apply_schema(&conn).unwrap();
        migrate(&conn).unwrap();
        conn.execute_batch("ALTER TABLE logs DROP COLUMN message_args;")
            .unwrap();
        assert!(!has_column(&conn, "logs", "message_args"));

        migrate(&conn).unwrap();

        assert!(has_column(&conn, "logs", "message_key"));
        assert!(has_column(&conn, "logs", "message_args"));
    }

    /// 迁移中途失败必须整体回滚。否则会留下「守卫为 true、后续列没补上」的库：
    /// 缺列让 query_releases / get_release 永久报错，重启也不会自愈。
    #[test]
    fn test_migrate_rolls_back_on_failure() {
        let conn = Connection::open_in_memory().unwrap();
        conn.execute_batch("PRAGMA foreign_keys=ON;").unwrap();
        apply_schema(&conn).unwrap();
        migrate(&conn).unwrap();
        // 让 Migration 6（notification_state.last_notified_at）失败——它排在 ai_summary 之后
        conn.execute_batch(
            "ALTER TABLE releases DROP COLUMN ai_summary;
             DROP TABLE notification_state;",
        )
        .unwrap();

        assert!(migrate(&conn).is_err());

        assert!(
            !has_column(&conn, "releases", "ai_summary"),
            "失败前已执行的 ALTER 应随事务回滚"
        );
    }

    /// 验证所有 migration 添加的列在初始化后均存在
    #[test]
    fn test_all_migration_columns_exist() {
        let conn = init_memory_db().unwrap();

        // Migration 1: releases.ai_summary
        assert!(has_column(&conn, "releases", "ai_summary"));

        // Migration 2: logs.message_key, logs.message_args
        assert!(has_column(&conn, "logs", "message_key"));
        assert!(has_column(&conn, "logs", "message_args"));

        // Migration 3: sources.last_checked_at, last_check_status, etc.
        assert!(has_column(&conn, "sources", "last_checked_at"));
        assert!(has_column(&conn, "sources", "last_check_status"));
        assert!(has_column(&conn, "sources", "last_check_message"));
        assert!(has_column(&conn, "sources", "consecutive_failures"));
        assert!(has_column(&conn, "sources", "last_new_count"));

        // Migration 4: sources.description
        assert!(has_column(&conn, "sources", "description"));

        // Migration 5: releases.retry_count
        assert!(has_column(&conn, "releases", "retry_count"));

        // Migration 6: notification_state.last_notified_at
        assert!(has_column(&conn, "notification_state", "last_notified_at"));

        // Migration 7: sources.muted
        assert!(has_column(&conn, "sources", "muted"));

        // Migration 8: logs.rendered_message
        assert!(has_column(&conn, "logs", "rendered_message"));

        // Migration 9: releases.body_translated, releases.translate_retry_count
        assert!(has_column(&conn, "releases", "body_translated"));
        assert!(has_column(&conn, "releases", "translate_retry_count"));

        // Migration 10: releases.extra_metadata
        assert!(has_column(&conn, "releases", "extra_metadata"));

        // Migration 11: sources.config
        assert!(has_column(&conn, "sources", "config"));

        // Migration 19: notification_state.notify_failures（通知失败留痕 + 受限重试）
        assert!(has_column(&conn, "notification_state", "notify_failures"));

        // Migration 14: Agent 全局化 —— 旧绑定表已删除，agent_runs 为工作区提交记录
        let has_bindings_table: bool = conn
            .prepare("SELECT 1 FROM sqlite_master WHERE type='table' AND name='source_agent_bindings'")
            .and_then(|mut s| s.exists([]))
            .unwrap_or(false);
        assert!(!has_bindings_table, "source_agent_bindings 表应已删除");
        assert!(has_column(&conn, "agent_runs", "session_key"));
        assert!(has_column(&conn, "agent_runs", "entities"));
        assert!(has_column(&conn, "agent_runs", "instruction"));
        // Migration 15: agent_runs.model（提交可选模型）
        assert!(has_column(&conn, "agent_runs", "model"));
        assert!(!has_column(&conn, "agent_runs", "binding_id"));
        // Migration 16: agent_runs.files（本地文件附件）+ status 支持 'unknown'
        assert!(has_column(&conn, "agent_runs", "files"));
        // Migration 17: releases.flag（用户旗标）+ releases.version_bump（semver 变化类型）
        assert!(has_column(&conn, "releases", "flag"));
        assert!(has_column(&conn, "releases", "version_bump"));
        let ddl: String = conn
            .query_row(
                "SELECT sql FROM sqlite_master WHERE type='table' AND name='agent_runs'",
                [],
                |row| row.get(0),
            )
            .expect("agent_runs DDL");
        assert!(ddl.contains("'unknown'"), "status CHECK 应含 'unknown'");

        // usage_stats 表（Migration 12：诊断统计）
        let has_table: bool = conn
            .prepare("SELECT 1 FROM sqlite_master WHERE type='table' AND name='usage_stats'")
            .and_then(|mut s| s.exists([]))
            .unwrap_or(false);
        assert!(has_table, "usage_stats 表应存在");
        assert!(has_column(&conn, "usage_stats", "key"));
        assert!(has_column(&conn, "usage_stats", "day"));
        assert!(has_column(&conn, "usage_stats", "count"));
    }

    fn has_column(conn: &Connection, table: &str, column: &str) -> bool {
        conn
            .prepare(&format!("SELECT 1 FROM pragma_table_info('{}') WHERE name='{}'", table, column))
            .and_then(|mut s| s.exists([]))
            .unwrap_or(false)
    }

    /// 验证 init_memory_pool 正常创建可用的连接池
    #[test]
    fn test_init_memory_pool_usable() {
        let pool = init_memory_pool().unwrap();
        let conn = pool.get().unwrap();
        let count: i64 = conn
            .query_row("SELECT COUNT(*) FROM sources", [], |row| row.get(0))
            .unwrap();
        assert_eq!(count, 0);
    }

    /// 验证 Migration 14：旧绑定模型库 → 新工作区模型，旧表被清理重建
    #[test]
    fn test_migration_14_drops_old_binding_schema() {
        let conn = Connection::open_in_memory().unwrap();
        conn.execute_batch("PRAGMA foreign_keys=ON;").unwrap();
        apply_schema(&conn).unwrap();
        // 模拟旧版库结构：binding 表 + 旧 agent_runs（含 binding_id）
        conn.execute_batch(
            "CREATE TABLE source_agent_bindings (
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                source_id INTEGER NOT NULL UNIQUE,
                agent_type TEXT NOT NULL DEFAULT 'pi',
                skill_paths TEXT NOT NULL DEFAULT '[]',
                trigger_mode TEXT NOT NULL DEFAULT 'manual',
                delay_seconds INTEGER NOT NULL DEFAULT 0,
                timeout_seconds INTEGER NOT NULL DEFAULT 300,
                working_dir TEXT,
                extra_args TEXT,
                enabled INTEGER NOT NULL DEFAULT 1,
                save_session INTEGER NOT NULL DEFAULT 1,
                created_at TEXT NOT NULL,
                updated_at TEXT NOT NULL
            );
            DROP TABLE agent_runs;
            CREATE TABLE agent_runs (
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                binding_id INTEGER NOT NULL,
                source_id INTEGER NOT NULL,
                release_id INTEGER,
                skill_path TEXT,
                session_path TEXT,
                trigger TEXT NOT NULL,
                status TEXT NOT NULL DEFAULT 'pending',
                exit_code INTEGER,
                stdout TEXT,
                stderr TEXT,
                error TEXT,
                started_at TEXT,
                finished_at TEXT,
                created_at TEXT NOT NULL
            );",
        )
        .unwrap();

        migrate(&conn).unwrap();

        let has_bindings: bool = conn
            .prepare("SELECT 1 FROM sqlite_master WHERE type='table' AND name='source_agent_bindings'")
            .and_then(|mut s| s.exists([]))
            .unwrap_or(false);
        assert!(!has_bindings);
        assert!(has_column(&conn, "agent_runs", "session_key"));
        assert!(has_column(&conn, "agent_runs", "entities"));
        assert!(!has_column(&conn, "agent_runs", "binding_id"));
    }

    /// 验证 Migration 16：旧版 agent_runs（无 files 列、status 无 'unknown'）
    /// 被重建为新结构，且**存量数据保留**。
    #[test]
    fn test_migration_16_rebuilds_agent_runs_keeping_rows() {
        let conn = Connection::open_in_memory().unwrap();
        conn.execute_batch("PRAGMA foreign_keys=ON;").unwrap();
        apply_schema(&conn).unwrap();
        // 旧结构：无 files 列、CHECK 不含 'unknown'（模拟 1.12.0 及更早）
        conn.execute_batch(
            "DROP TABLE agent_runs;
             CREATE TABLE agent_runs (
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                session_key TEXT NOT NULL,
                skill_path TEXT,
                entities TEXT NOT NULL DEFAULT '[]',
                instruction TEXT NOT NULL DEFAULT '',
                model TEXT,
                session_path TEXT,
                status TEXT NOT NULL DEFAULT 'pending' CHECK (status IN ('pending', 'running', 'success', 'failed', 'timeout', 'cancelled')),
                exit_code INTEGER,
                stdout TEXT,
                stderr TEXT,
                error TEXT,
                started_at TEXT,
                finished_at TEXT,
                created_at TEXT NOT NULL
            );
            INSERT INTO agent_runs (session_key, instruction, status, created_at)
            VALUES ('ws-old', '历史提交', 'success', '2025-01-01T00:00:00Z');",
        )
        .unwrap();

        migrate(&conn).unwrap();

        // 新结构：files 列 + status 含 'unknown'
        assert!(has_column(&conn, "agent_runs", "files"));
        let ddl: String = conn
            .query_row(
                "SELECT sql FROM sqlite_master WHERE type='table' AND name='agent_runs'",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert!(ddl.contains("'unknown'"));
        // 存量数据保留
        let (instruction, files): (String, Option<String>) = conn
            .query_row(
                "SELECT instruction, files FROM agent_runs WHERE session_key='ws-old'",
                [],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .unwrap();
        assert_eq!(instruction, "历史提交");
        assert!(files.is_none(), "新增列在旧行上应为 NULL");
        // 新状态可写入（CHECK 已放开）
        conn.execute(
            "UPDATE agent_runs SET status='unknown' WHERE session_key='ws-old'",
            [],
        )
        .expect("unknown 状态应可写入");
    }

    /// Migration 16 幂等：已含 files 与 unknown 的库不触发重建（数据不受影响）。
    #[test]
    fn test_migration_16_idempotent() {
        let conn = init_memory_db().unwrap();
        conn.execute(
            "INSERT INTO agent_runs (session_key, instruction, status, created_at)
             VALUES ('ws-1', '指令', 'success', '2025-01-01T00:00:00Z')",
            [],
        )
        .unwrap();
        migrate(&conn).unwrap();
        migrate(&conn).unwrap();
        let n: i64 = conn
            .query_row("SELECT COUNT(*) FROM agent_runs", [], |r| r.get(0))
            .unwrap();
        assert_eq!(n, 1, "重复迁移不应丢数据也不应重复插入");
    }

    /// 启动清理按语义分流：未启动 → cancelled，已启动 → unknown。
    #[test]
    fn test_cleanup_stale_agent_runs_splits_by_started_at() {
        let conn = init_memory_db().unwrap();
        let pending = crate::db::agent::create_run(&conn, &NewRun { session_key: "ws-p", skill_path: None, entities: &[], instruction: "排队中", model: None, session_path: None, files: None })
        .unwrap();
        let started = crate::db::agent::create_run(&conn, &NewRun { session_key: "ws-r", skill_path: None, entities: &[], instruction: "执行中", model: None, session_path: None, files: None })
        .unwrap();
        crate::db::agent::mark_run_started(&conn, started).unwrap();

        cleanup_stale_agent_runs(&conn).unwrap();

        let (p_status, p_err): (String, Option<String>) = conn
            .query_row(
                "SELECT status, error FROM agent_runs WHERE id=?1",
                [pending],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .unwrap();
        // 从未启动：确定没跑 → cancelled
        assert_eq!(p_status, "cancelled");
        assert_eq!(p_err.as_deref(), Some("err.agent.startup_cleanup_pending"));

        let (s_status, s_err): (String, Option<String>) = conn
            .query_row(
                "SELECT status, error FROM agent_runs WHERE id=?1",
                [started],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .unwrap();
        // 已启动：可能已跑完 → unknown（而非「已取消」，避免用户误以为没执行而重跑）
        assert_eq!(s_status, "unknown");
        assert_eq!(s_err.as_deref(), Some("err.agent.startup_cleanup_running"));

        // 两者都带终态时间，不再悬挂
        let hanging: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM agent_runs WHERE status IN ('pending','running')",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(hanging, 0);
    }
    // ── Migration 18：历史明文凭据一次性清洗 ─────────────

    #[test]
    fn test_redact_existing_credentials_cleans_logs_and_sources() {
        let conn = init_memory_db().unwrap();
        let key_url = "err.request_failed|error sending request for url (https://youtube.googleapis.com/youtube/v3/channels?id=UC1&key=AIzaSyFAKEKEY0000000000000000000000)";

        // 直接写入明文（绕过 write_log_key 的默认脱敏，模拟历史行）
        conn.execute(
            "INSERT INTO logs (level, message, message_key, message_args, rendered_message, created_at)
             VALUES ('WARN', 'check.failed', 'check.failed', ?1, ?1, '2026-09-11T00:00:00Z')",
            rusqlite::params![format!("{{\"error\":\"{key_url}\"}}", key_url = key_url)],
        )
        .unwrap();
        // 与凭据无关的普通行不应被改动
        conn.execute(
            "INSERT INTO logs (level, message, created_at) VALUES ('INFO', 'check auto: 3 new', '2026-09-11T00:00:01Z')",
            [],
        )
        .unwrap();

        let source_id = crate::db::sources::add_source(&conn, "youtube", "UC1", "", "").unwrap();
        conn.execute(
            "UPDATE sources SET last_check_message = ?1 WHERE id = ?2",
            rusqlite::params![key_url, source_id],
        )
        .unwrap();

        let cleaned = redact_existing_credentials(&conn).unwrap();
        assert_eq!(cleaned, 2, "日志与源状态各命中一行");

        let (args, rendered): (String, String) = conn
            .query_row(
                "SELECT message_args, rendered_message FROM logs WHERE message_key = 'check.failed'",
                [],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .unwrap();
        assert!(!args.contains("AIzaSy"), "message_args 仍有明文: {args}");
        assert!(!rendered.contains("AIzaSy"), "rendered_message 仍有明文: {rendered}");
        assert!(args.contains("&key=***)"));

        let msg: String = conn
            .query_row(
                "SELECT last_check_message FROM sources WHERE id = ?1",
                [source_id],
                |r| r.get(0),
            )
            .unwrap();
        assert!(!msg.contains("AIzaSy"), "last_check_message 仍有明文: {msg}");

        let untouched: String = conn
            .query_row(
                "SELECT message FROM logs WHERE message = 'check auto: 3 new'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(untouched, "check auto: 3 new");

        // 幂等：再跑一次不再命中
        assert_eq!(redact_existing_credentials(&conn).unwrap(), 0);
    }

    #[test]
    fn test_migration_redaction_marker_prevents_rescan() {
        let conn = init_memory_db().unwrap();
        // init_memory_db 已跑过 migrate：首次清洗已执行、标记已落库
        let marker = crate::db::settings::get_setting(&conn, "migration.log_redaction_v1").unwrap();
        assert_eq!(marker.as_deref(), Some("1"));

        // 直接插入一行含明文凭据的新日志（绕过 write_log_key 的默认脱敏）
        let plaintext = "err.request_failed|url (https://h/p?token=SECRETVALUE)";
        conn.execute(
            "INSERT INTO logs (level, message, created_at) VALUES ('ERROR', ?1, '2026-09-11T00:00:00Z')",
            rusqlite::params![plaintext],
        )
        .unwrap();
        let before: i64 = conn
            .query_row("SELECT count(*) FROM logs", [], |r| r.get(0))
            .unwrap();

        // 再次 migrate：标记已存在 ⇒ 应当**跳过**重扫，该行保持原样
        migrate(&conn).unwrap();

        let after: i64 = conn
            .query_row("SELECT count(*) FROM logs", [], |r| r.get(0))
            .unwrap();
        let msg: String = conn
            .query_row(
                "SELECT message FROM logs WHERE message LIKE '%SECRETVALUE%'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(msg, plaintext, "带标记时第二次 migrate 不应重扫日志表");
        assert_eq!(before, after, "带标记时第二次 migrate 不得增删日志行");
        // 附带：不重复写 `migration.log_redacted` 提示行
        let notices: i64 = conn
            .query_row(
                "SELECT count(*) FROM logs WHERE message_key = 'migration.log_redacted'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(notices, 0, "首次清洗无命中时不应写提示行，重扫更不应写");
    }

    /// 游标分批跨 REDACT_BATCH 边界不漏行：首、尾行各含一处明文，两行都必须被清洗。
    #[test]
    fn redact_existing_credentials_scans_in_batches_across_boundary() {
        let conn = init_memory_db().unwrap();
        // 造 1200 行（> REDACT_BATCH=500），其中首、尾各一行含明文，验证游标分批不漏行
        for i in 0..1200 {
            let msg = if i == 0 || i == 1199 {
                "url (https://h/p?token=SECRETVALUE)".to_string()
            } else {
                format!("check auto: {i} new")
            };
            conn.execute(
                "INSERT INTO logs (level, message, created_at) VALUES ('INFO', ?1, '2026-09-11T00:00:00Z')",
                rusqlite::params![msg],
            )
            .unwrap();
        }

        let cleaned = redact_existing_credentials(&conn).unwrap();
        assert_eq!(cleaned, 2, "首行与尾行（跮批边界之外）都应被清洗");
        let left: i64 = conn
            .query_row(
                "SELECT count(*) FROM logs WHERE message LIKE '%SECRETVALUE%'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(left, 0);
        let total: i64 = conn
            .query_row("SELECT count(*) FROM logs", [], |r| r.get(0))
            .unwrap();
        assert_eq!(total, 1200, "清洗只 UPDATE，不得增删行");
    }

    /// 新库的建表默认值必须是 0（未设置）：退回 30 会让每个新源凭空带上
    /// 一个「30 分钟间隔」，而调度只读全局周期，这个值只会误导读取方。
    #[test]
    fn test_sources_poll_interval_default_is_unset() {
        let conn = Connection::open_in_memory().unwrap();
        apply_schema(&conn).unwrap();
        conn.execute(
            "INSERT INTO sources (source_type, owner, repo, created_at, updated_at)
             VALUES ('github', 'o', 'r', '2026-01-01T00:00:00Z', '2026-01-01T00:00:00Z')",
            [],
        )
        .unwrap();
        let iv: i64 = conn
            .query_row("SELECT poll_interval_minutes FROM sources", [], |r| r.get(0))
            .unwrap();
        assert_eq!(iv, 0, "建表默认值应为 0 = 未设置");
    }

    /// Migration 20：建表默认值来源的 30 → 0，显式值保留，标记保证只跑一次。
    #[test]
    fn test_migration_20_normalizes_stale_source_interval() {
        let conn = init_memory_db().unwrap();
        // 模拟存量库：两行是建表默认值 30，一行是显式选择 10
        conn.execute_batch(
            "INSERT INTO sources (source_type, owner, repo, poll_interval_minutes, created_at, updated_at)
             VALUES ('github','a','a',30,'2026-01-01T00:00:00Z','2026-01-01T00:00:00Z'),
                    ('github','b','b',30,'2026-01-01T00:00:00Z','2026-01-01T00:00:00Z'),
                    ('github','c','c',10,'2026-01-01T00:00:00Z','2026-01-01T00:00:00Z');",
        )
        .unwrap();
        // init_memory_db 已跑过 migrate（当时 sources 为空，未写提示行），
        // 去掉标记以模拟「存量库首次升级」
        conn.execute(
            "DELETE FROM app_settings WHERE key = 'migration.source_interval_follow_global_v1'",
            [],
        )
        .unwrap();

        migrate(&conn).unwrap();

        let mut stmt = conn
            .prepare("SELECT owner, poll_interval_minutes FROM sources ORDER BY owner")
            .unwrap();
        let rows: Vec<(String, i64)> = stmt
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))
            .unwrap()
            .map(|r| r.unwrap())
            .collect();
        assert_eq!(
            rows,
            vec![
                ("a".to_string(), 0),
                ("b".to_string(), 0),
                ("c".to_string(), 10),
            ],
            "30（建表默认值来源）应归一为 0，显式值 10 应保留"
        );

        let marker =
            crate::db::settings::get_setting(&conn, "migration.source_interval_follow_global_v1")
                .unwrap();
        assert_eq!(marker.as_deref(), Some("1"), "成功后应落标记");
        let notices: i64 = conn
            .query_row(
                "SELECT count(*) FROM logs WHERE message_key = 'migration.source_interval_normalized'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(notices, 1, "有命中时写一条提示行，且不重复写");

        // 标记已存在 ⇒ 再 migrate 不重跑（把一行改回 30 不应被再次归一）
        conn.execute(
            "UPDATE sources SET poll_interval_minutes = 30 WHERE owner = 'c'",
            [],
        )
        .unwrap();
        migrate(&conn).unwrap();
        let c: i64 = conn
            .query_row(
                "SELECT poll_interval_minutes FROM sources WHERE owner = 'c'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(c, 30, "带标记时不得重跑归一化");
    }

    #[test]
    fn test_secondary_indexes_exist_and_used_by_hot_queries() {
        let conn = init_memory_db().unwrap();
        for idx in [
            "idx_releases_source_published",
            "idx_notification_state_status",
            "idx_logs_level_id",
            "idx_logs_created_at",
            "idx_agent_runs_status_session",
        ] {
            let exists: bool = conn
                .prepare("SELECT 1 FROM sqlite_master WHERE type='index' AND name=?1")
                .and_then(|mut s| s.exists([idx]))
                .unwrap();
            assert!(exists, "缺少预期二级索引: {idx}");
        }

        let explain = |sql: &str| -> String {
            let mut stmt = conn.prepare(&format!("EXPLAIN QUERY PLAN {sql}")).unwrap();
            stmt.query_map([], |r| r.get::<_, String>(3))
                .unwrap()
                .map(|r| r.unwrap())
                .collect::<Vec<_>>()
                .join(" | ")
        };

        assert!(explain("SELECT 1 FROM releases WHERE source_id = 1 ORDER BY published_at DESC")
            .contains("idx_releases_source_published"));
        assert!(explain("SELECT release_id FROM notification_state WHERE status = 'pending'")
            .contains("idx_notification_state_status"));
        assert!(explain("SELECT 1 FROM notification_state ns JOIN releases r ON r.id = ns.release_id JOIN sources s ON r.source_id = s.id WHERE ns.status = 'pending' AND s.muted = 0 LIMIT 1")
            .contains("idx_notification_state_status"));
        assert!(explain("SELECT id FROM logs WHERE level = 'ERROR' ORDER BY id DESC LIMIT 20")
            .contains("idx_logs_level_id"));
        assert!(explain("DELETE FROM logs WHERE created_at < '2025-01-01T00:00:00Z'")
            .contains("idx_logs_created_at"));
        assert!(explain("SELECT id FROM agent_runs WHERE status = 'running' AND session_key = 'ws-1'")
            .contains("idx_agent_runs_status_session"));
    }

    #[test]
    fn test_apply_schema_and_migrate_succeed_on_legacy_backup_without_altered_columns() {
        let conn = Connection::open_in_memory().unwrap();
        conn.execute_batch(
            "CREATE TABLE sources (
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                source_type TEXT NOT NULL,
                owner TEXT NOT NULL,
                repo TEXT NOT NULL,
                poll_interval_minutes INTEGER NOT NULL DEFAULT 30,
                enabled INTEGER NOT NULL DEFAULT 1,
                created_at TEXT NOT NULL,
                updated_at TEXT NOT NULL
            );
            CREATE TABLE releases (
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                source_id INTEGER NOT NULL,
                tag_name TEXT NOT NULL,
                release_name TEXT NOT NULL,
                html_url TEXT NOT NULL,
                published_at TEXT NOT NULL,
                prerelease INTEGER NOT NULL DEFAULT 0,
                body TEXT,
                detected_at TEXT NOT NULL
            );
            CREATE TABLE notification_state (
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                release_id INTEGER NOT NULL UNIQUE,
                status TEXT NOT NULL DEFAULT 'pending',
                snooze_until TEXT,
                created_at TEXT NOT NULL,
                updated_at TEXT NOT NULL
            );
            CREATE TABLE app_settings (key TEXT PRIMARY KEY, value TEXT NOT NULL);
            CREATE TABLE logs (
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                level TEXT NOT NULL,
                message TEXT NOT NULL,
                created_at TEXT NOT NULL
            );",
        )
        .unwrap();

        apply_schema(&conn).unwrap();
        migrate(&conn).unwrap();

        assert!(has_column(&conn, "notification_state", "last_notified_at"));
        assert!(has_column(&conn, "notification_state", "notify_failures"));
        assert!(has_column(&conn, "releases", "version_bump"));
    }

    #[test]
    fn cleanup_stale_agent_runs_finalizes_dispatched_automation_runs() {
        let conn = init_memory_db().unwrap();
        let rule = crate::db::automation::create_rule(
            &conn,
            &crate::db::automation::AutomationRuleInput {
                name: "R".to_string(),
                enabled: true,
                trigger_type: crate::db::automation::TRIGGER_RELEASE_DETECTED.to_string(),
                conditions: Default::default(),
                action_type: crate::db::automation::ACTION_RUN_AGENT.to_string(),
                action_config: crate::db::automation::RunAgentActionConfig {
                    skill_path: None,
                    instruction: "go".to_string(),
                    model: None,
                    session_strategy: crate::db::automation::SESSION_STRATEGY_PER_TRIGGER
                        .to_string(),
                    notify_on_finish: false,
                    notify_only_on_failure: false,
                },
                guards: Default::default(),
            },
        )
        .unwrap();

        let pending_agent = crate::db::agent::create_run(
            &conn,
            &NewRun {
                session_key: "auto-p",
                skill_path: None,
                entities: &[],
                instruction: "p",
                model: None,
                session_path: None,
                files: None,
            },
        )
        .unwrap();
        let running_agent = crate::db::agent::create_run(
            &conn,
            &NewRun {
                session_key: "auto-r",
                skill_path: None,
                entities: &[],
                instruction: "r",
                model: None,
                session_path: None,
                files: None,
            },
        )
        .unwrap();
        crate::db::agent::mark_run_started(&conn, running_agent).unwrap();

        let insert_auto = |dedupe: &str, agent_id: Option<i64>| -> i64 {
            conn.execute(
                "INSERT INTO automation_runs
                 (rule_id, rule_name_snapshot, event_type, trigger_source, dedupe_key,
                  status, session_key, agent_run_id, created_at)
                 VALUES (?1, 'R', 'release.detected', 'scheduled', ?2, 'dispatched', 'auto-k', ?3, '2026-12-06T00:00:00Z')",
                rusqlite::params![rule.id, dedupe, agent_id],
            )
            .unwrap();
            conn.last_insert_rowid()
        };

        let auto_pending = insert_auto("release:1", Some(pending_agent));
        let auto_running = insert_auto("release:2", Some(running_agent));
        let auto_unattached = insert_auto("release:3", None);

        cleanup_stale_agent_runs(&conn).unwrap();

        let fetch = |id: i64| -> (String, Option<String>, Option<String>) {
            conn.query_row(
                "SELECT status, error, finished_at FROM automation_runs WHERE id = ?1",
                [id],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )
            .unwrap()
        };

        let (st_p, err_p, fin_p) = fetch(auto_pending);
        assert_eq!(st_p, "cancelled");
        assert_eq!(err_p.as_deref(), Some("err.agent.startup_cleanup_pending"));
        assert!(fin_p.is_some());

        let (st_r, err_r, fin_r) = fetch(auto_running);
        assert_eq!(st_r, "unknown");
        assert_eq!(err_r.as_deref(), Some("err.agent.startup_cleanup_running"));
        assert!(fin_r.is_some());

        let (st_u, err_u, fin_u) = fetch(auto_unattached);
        assert_eq!(st_u, "cancelled");
        assert_eq!(err_u.as_deref(), Some("err.agent.startup_cleanup_pending"));
        assert!(fin_u.is_some());
    }
}
