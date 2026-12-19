use rusqlite::{params, Connection};
use serde::Serialize;
use specta::Type;
use std::collections::HashMap;
use std::sync::{LazyLock, Mutex};
use std::time::Duration;

use crate::db::DbPool;
use crate::error::DbResult;

/// 单个事件的聚合统计行：total_count 为累计次数（SUM），daily 为按天趋势。
#[derive(Debug, Serialize, Clone, Type)]
pub struct UsageStatRow {
    pub key: String,
    pub total_count: i64,
    pub last_day: String,
    pub daily: Vec<UsageDaily>,
}

/// 单日计数（按本地时区 YYYY-MM-DD 分桶）。
#[derive(Debug, Serialize, Clone, Type)]
pub struct UsageDaily {
    pub day: String,
    pub count: i64,
}

/// 诊断统计的默认保留天数（与 `log_retention_days` 解耦：聚合行体积极小，
/// 14 天左右的操作日志保留期会误删低频功能的历史统计）。
pub const DEFAULT_USAGE_RETENTION_DAYS: i64 = 180;

/// 当前本地日期（YYYY-MM-DD），作为按天分桶的桶键。
pub fn local_today() -> String {
    chrono::Local::now().format("%Y-%m-%d").to_string()
}

/// 批量累加事件计数（UPSERT，幂等可重放）。
/// events 为 (事件 key, 本次次数) 列表，由前后端 5s 节流聚合后批量上报。
pub fn record_usage(conn: &Connection, events: &[(String, u32)]) -> DbResult<()> {
    let valid_count = events
        .iter()
        .filter(|(k, c)| !k.is_empty() && *c > 0)
        .count();
    if valid_count == 0 {
        return Ok(());
    }
    let today = local_today();
    let sql = "INSERT INTO usage_stats (key, day, count) VALUES (?1, ?2, ?3)
               ON CONFLICT(key, day) DO UPDATE SET count = count + excluded.count";
    if valid_count == 1 {
        let mut stmt = conn.prepare_cached(sql)?;
        for (key, count) in events {
            if !key.is_empty() && *count > 0 {
                stmt.execute(params![key, today, *count])?;
            }
        }
        return Ok(());
    }
    conn.execute_batch("SAVEPOINT usage_record_batch")?;
    let res = (|| -> DbResult<()> {
        let mut stmt = conn.prepare_cached(sql)?;
        for (key, count) in events {
            if key.is_empty() || *count == 0 {
                continue;
            }
            stmt.execute(params![key, today, *count])?;
        }
        Ok(())
    })();
    match res {
        Ok(()) => {
            conn.execute_batch("RELEASE SAVEPOINT usage_record_batch")?;
            Ok(())
        }
        Err(e) => {
            let _ = conn.execute_batch(
                "ROLLBACK TO SAVEPOINT usage_record_batch; RELEASE SAVEPOINT usage_record_batch",
            );
            Err(e)
        }
    }
}

pub fn get_usage_stats(conn: &Connection, days: Option<u32>) -> DbResult<Vec<UsageStatRow>> {
    let mut stmt = conn.prepare("SELECT key, day, count FROM usage_stats")?;

    let min_day = days.map(|n| {
        (chrono::Local::now() - chrono::Duration::days(n.saturating_sub(1) as i64))
            .format("%Y-%m-%d")
            .to_string()
    });

    let mut by_key: HashMap<String, (i64, String, Vec<UsageDaily>)> = HashMap::new();
    let rows = stmt.query_map([], |row| {
        Ok((
            row.get::<_, String>(0)?,
            row.get::<_, String>(1)?,
            row.get::<_, i64>(2)?,
        ))
    })?;

    for row in rows {
        let (key, day, count) = row?;
        if let Some(ref min) = min_day {
            if day.as_str() < min.as_str() {
                continue;
            }
        }
        let entry = by_key.entry(key).or_insert_with(|| (0, String::new(), Vec::new()));
        entry.0 += count;
        if day > entry.1 {
            entry.1 = day.clone();
        }
        entry.2.push(UsageDaily { day, count });
    }

    let mut result: Vec<UsageStatRow> = by_key
        .into_iter()
        .map(|(key, (total_count, last_day, mut daily))| {
            daily.sort_by(|a, b| a.day.cmp(&b.day));
            UsageStatRow {
                key,
                total_count,
                last_day,
                daily,
            }
        })
        .collect();

    result.sort_by(|a, b| b.total_count.cmp(&a.total_count).then(a.key.cmp(&b.key)));
    Ok(result)
}

pub fn clear_usage_stats(conn: &Connection) -> DbResult<()> {
    conn.execute("DELETE FROM usage_stats", [])?;
    Ok(())
}

/// 后端统计内存聚合器（与前端 5s 节流同口径）：
/// 让托盘 / 通知 / 本地控制面等高频或主线程敏感路径只做内存累加，
/// 不在回调线程或 RPC 关键路径上争抢 SQLite 写锁。
const BACKEND_FLUSH_INTERVAL: Duration = Duration::from_secs(5);

#[derive(Default)]
struct BufferState {
    pending: HashMap<String, u32>,
    scheduled: bool,
}

#[derive(Default)]
pub struct UsageBuffer {
    state: Mutex<BufferState>,
}

impl UsageBuffer {
    pub fn new() -> Self {
        Self {
            state: Mutex::new(BufferState::default()),
        }
    }

    /// 累加事件到内存缓冲；返回是否需要由调用方调度一次延迟冲刷。
    pub fn push(&self, events: &[(&str, u32)]) -> bool {
        let mut guard = self.state.lock().unwrap_or_else(|e| e.into_inner());
        let mut added = false;
        for &(key, count) in events {
            if key.is_empty() || count == 0 {
                continue;
            }
            let entry = guard.pending.entry(key.to_string()).or_insert(0);
            *entry = entry.saturating_add(count);
            added = true;
        }
        if added && !guard.scheduled {
            guard.scheduled = true;
            true
        } else {
            false
        }
    }

    fn take_pending(&self, clear_scheduled: bool) -> Vec<(String, u32)> {
        let mut guard = self.state.lock().unwrap_or_else(|e| e.into_inner());
        if clear_scheduled {
            guard.scheduled = false;
        }
        guard.pending.drain().collect()
    }

    pub fn clear(&self) {
        let mut guard = self.state.lock().unwrap_or_else(|e| e.into_inner());
        guard.pending.clear();
    }

    /// 立即将当前缓冲中的计数写入指定连接（供查询前同步或单测直接调用）。
    pub fn flush_on_conn(&self, conn: &Connection) {
        let events = self.take_pending(false);
        if events.is_empty() {
            return;
        }
        let _ = record_usage_if_enabled(conn, &events);
    }

    /// 定时器到期触发的冲刷：先复位 scheduled 标记并取出全部事件，消除新事件漏调度竞态。
    fn take_for_scheduled_flush(&self) -> Vec<(String, u32)> {
        self.take_pending(true)
    }
}

static GLOBAL_USAGE_BUFFER: LazyLock<UsageBuffer> = LazyLock::new(UsageBuffer::new);

/// 异步聚合上报入口（供托盘、通知回调、本地控制面调用，永不阻塞调用线程）。
pub fn record_buffered(pool: &DbPool, events: &[(&str, u32)]) {
    if !GLOBAL_USAGE_BUFFER.push(events) {
        return;
    }
    let pool = pool.clone();
    tauri::async_runtime::spawn(async move {
        tokio::time::sleep(BACKEND_FLUSH_INTERVAL).await;
        let pending = GLOBAL_USAGE_BUFFER.take_for_scheduled_flush();
        if pending.is_empty() {
            return;
        }
        let _ = crate::db::run_blocking(&pool, move |conn| {
            let _ = record_usage_if_enabled(conn, &pending);
            Ok(())
        })
        .await;
    });
}

/// 单事件异步聚合便捷封装。
pub fn record_event_buffered(pool: &DbPool, key: &str) {
    record_buffered(pool, &[(key, 1)]);
}

/// 立即把全局后端缓冲写入给定连接（`get_usage_stats` 查询前调用，确保视图实时）。
pub fn flush_buffered_on_conn(conn: &Connection) {
    GLOBAL_USAGE_BUFFER.flush_on_conn(conn);
}

/// 立即异步冲刷全局后端缓冲（用于应用退出时的有界收尾）。
pub async fn flush_buffered_async(pool: DbPool) {
    let pending = GLOBAL_USAGE_BUFFER.take_pending(false);
    if pending.is_empty() {
        return;
    }
    let _ = crate::db::run_blocking(&pool, move |conn| {
        let _ = record_usage_if_enabled(conn, &pending);
        Ok(())
    })
    .await;
}

/// 丢弃全局后端缓冲中的未落盘计数（`clear_usage_stats` 清空前调用）。
pub fn clear_buffered() {
    GLOBAL_USAGE_BUFFER.clear();
}

/// 受 `enable_usage_stats` 开关保护的写入入口，供前后端所有统计上报路径复用。
pub fn record_usage_if_enabled(conn: &Connection, events: &[(String, u32)]) -> DbResult<()> {
    if !crate::db::settings::get_setting_bool(conn, crate::db::settings::KEY_ENABLE_USAGE_STATS, true)? {
        return Ok(());
    }
    record_usage(conn, events)
}

/// 单事件便捷封装，写失败时静默忽略（诊断统计绝不影响主流程）。
#[cfg_attr(not(test), allow(dead_code))]
pub fn record_event_if_enabled(conn: &Connection, key: &str) {
    let _ = record_usage_if_enabled(conn, &[(key.to_string(), 1)]);
}

/// 按保留天数清理过期分桶（使用独立默认保留期，不再随 log_retention_days 截短）。
/// 语义与 delete_old_logs 对齐：`days <= 0` 表示不清理。
/// 保留最近 `days` 个自然日（含今天），如 days=7 保留今天往前共 7 天，
/// 删除更早的 (key, day) 行；与 get_usage_stats(days) 的窗口口径一致。
pub fn prune_old_usage_stats(conn: &Connection, days: i64) {
    if days <= 0 {
        return;
    }
    let cutoff = (chrono::Local::now() - chrono::Duration::days(days.saturating_sub(1)))
        .format("%Y-%m-%d")
        .to_string();
    let _ = conn.execute("DELETE FROM usage_stats WHERE day < ?1", params![cutoff]);
}

/// 按自然日去重的清理入口（供高频轮询调用）：同一本地自然日只执行一次 DELETE，
/// 避免每轮轮询对无 `day` 索引的 `usage_stats` 全表扫删并争抢写锁。
pub fn prune_old_usage_stats_daily(conn: &Connection, days: i64) {
    if days <= 0 {
        return;
    }
    static LAST_PRUNE_DAY: LazyLock<Mutex<String>> = LazyLock::new(|| Mutex::new(String::new()));
    let today = local_today();
    {
        let mut last = LAST_PRUNE_DAY.lock().unwrap_or_else(|e| e.into_inner());
        if *last == today {
            return;
        }
        *last = today;
    }
    prune_old_usage_stats(conn, days);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::init::init_memory_db;

    #[test]
    fn test_record_usage_upserts_same_day() {
        let conn = init_memory_db().unwrap();
        record_usage(&conn, &[("source.add".into(), 1)]).unwrap();
        // 同 key 同日再次写入应累加而非覆盖
        record_usage(&conn, &[("source.add".into(), 2)]).unwrap();
        let rows = get_usage_stats(&conn, None).unwrap();
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].key, "source.add");
        assert_eq!(rows[0].total_count, 3);
        assert_eq!(rows[0].daily.len(), 1);
        assert_eq!(rows[0].daily[0].count, 3);
    }

    #[test]
    fn test_record_usage_empty_or_blank_keys() {
        let conn = init_memory_db().unwrap();
        record_usage(&conn, &[]).unwrap();
        record_usage(&conn, &[("".into(), 5)]).unwrap();
        record_usage(&conn, &[("source.check".into(), 0)]).unwrap();
        let rows = get_usage_stats(&conn, None).unwrap();
        assert!(rows.is_empty());
    }

    #[test]
    fn test_get_usage_stats_sorted_by_total_desc() {
        let conn = init_memory_db().unwrap();
        record_usage(&conn, &[("a".into(), 1)]).unwrap();
        record_usage(&conn, &[("b".into(), 5)]).unwrap();
        record_usage(&conn, &[("c".into(), 3)]).unwrap();
        let rows = get_usage_stats(&conn, None).unwrap();
        let keys: Vec<&str> = rows.iter().map(|r| r.key.as_str()).collect();
        assert_eq!(keys, vec!["b", "c", "a"]);
    }

    #[test]
    fn test_get_usage_stats_days_window_filters_old() {
        let conn = init_memory_db().unwrap();
        // 手工插入一条"昨天"的旧数据，模拟跨天
        let yesterday = (chrono::Local::now() - chrono::Duration::days(1))
            .format("%Y-%m-%d")
            .to_string();
        let today = local_today();
        conn.execute(
            "INSERT INTO usage_stats (key, day, count) VALUES (?1, ?2, ?3)",
            params!["old.event", yesterday, 10],
        )
        .unwrap();
        record_usage(&conn, &[("today.event".into(), 2)]).unwrap();

        let all = get_usage_stats(&conn, None).unwrap();
        let all_total: i64 = all.iter().map(|r| r.total_count).sum();
        assert_eq!(all_total, 12, "无窗口时应包含全部数据");

        let recent = get_usage_stats(&conn, Some(1)).unwrap();
        let recent_total: i64 = recent.iter().map(|r| r.total_count).sum();
        assert_eq!(recent_total, 2, "窗口 1 天应只含今天的记录");
        assert_eq!(recent[0].key, "today.event");
        assert_eq!(recent[0].last_day, today);
    }

    #[test]
    fn test_prune_old_usage_stats_respects_days() {
        let conn = init_memory_db().unwrap();
        // 手工插入跨天数据：今天 / 昨天 / 8 天前
        let today = local_today();
        let yesterday = (chrono::Local::now() - chrono::Duration::days(1))
            .format("%Y-%m-%d")
            .to_string();
        let old_day = (chrono::Local::now() - chrono::Duration::days(8))
            .format("%Y-%m-%d")
            .to_string();
        conn.execute(
            "INSERT INTO usage_stats (key, day, count) VALUES (?1, ?2, ?3)",
            params!["today.event", today, 1],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO usage_stats (key, day, count) VALUES (?1, ?2, ?3)",
            params!["yesterday.event", yesterday, 1],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO usage_stats (key, day, count) VALUES (?1, ?2, ?3)",
            params!["old.event", old_day, 1],
        )
        .unwrap();

        // days=1：只保留今天
        prune_old_usage_stats(&conn, 1);
        let rows = get_usage_stats(&conn, None).unwrap();
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].key, "today.event");

        // 重新写入昨天与 8 天前，days=7：保留最近 7 个自然日（今天+昨天），删 8 天前
        conn.execute(
            "INSERT INTO usage_stats (key, day, count) VALUES (?1, ?2, ?3)",
            params!["yesterday.event", yesterday, 1],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO usage_stats (key, day, count) VALUES (?1, ?2, ?3)",
            params!["old.event", old_day, 1],
        )
        .unwrap();
        prune_old_usage_stats(&conn, 7);
        let rows = get_usage_stats(&conn, None).unwrap();
        let keys: Vec<&str> = rows.iter().map(|r| r.key.as_str()).collect();
        assert_eq!(keys, vec!["today.event", "yesterday.event"]);
    }

    #[test]
    fn test_prune_old_usage_stats_zero_or_negative_noop() {
        let conn = init_memory_db().unwrap();
        record_usage(&conn, &[("source.add".into(), 1)]).unwrap();

        prune_old_usage_stats(&conn, 0);
        prune_old_usage_stats(&conn, -1);
        prune_old_usage_stats(&conn, -100);

        assert_eq!(get_usage_stats(&conn, None).unwrap().len(), 1, "days<=0 不应清理");
    }

    #[test]
    fn test_clear_usage_stats_empties_table() {
        let conn = init_memory_db().unwrap();
        record_usage(&conn, &[("source.add".into(), 1)]).unwrap();
        assert_eq!(get_usage_stats(&conn, None).unwrap().len(), 1);
        clear_usage_stats(&conn).unwrap();
        assert!(get_usage_stats(&conn, None).unwrap().is_empty());
        record_usage(&conn, &[("source.add".into(), 1)]).unwrap();
        assert_eq!(get_usage_stats(&conn, None).unwrap().len(), 1);
    }

    #[test]
    fn test_local_today_format() {
        let today = local_today();
        assert_eq!(today.len(), 10, "YYYY-MM-DD 应为 10 字符");
        assert!(today.chars().nth(4) == Some('-') && today.chars().nth(7) == Some('-'));
    }

    #[test]
    fn test_record_event_if_enabled_respects_setting() {
        let conn = init_memory_db().unwrap();
        record_event_if_enabled(&conn, "tray.check_now");
        assert_eq!(get_usage_stats(&conn, None).unwrap()[0].total_count, 1);

        crate::db::settings::set_setting(
            &conn,
            crate::db::settings::KEY_ENABLE_USAGE_STATS,
            "false",
        )
        .unwrap();
        record_event_if_enabled(&conn, "tray.check_now");
        assert_eq!(get_usage_stats(&conn, None).unwrap()[0].total_count, 1);
    }

    #[test]
    fn test_default_usage_retention_exceeds_typical_log_retention() {
        let conn = init_memory_db().unwrap();
        let old_30d = (chrono::Local::now() - chrono::Duration::days(30))
            .format("%Y-%m-%d")
            .to_string();
        conn.execute(
            "INSERT INTO usage_stats (key, day, count) VALUES (?1, ?2, ?3)",
            params!["release.read_full", old_30d, 3],
        )
        .unwrap();
        prune_old_usage_stats(&conn, DEFAULT_USAGE_RETENTION_DAYS);
        assert_eq!(get_usage_stats(&conn, None).unwrap().len(), 1);
    }

    #[test]
    fn test_usage_buffer_aggregates_flushes_and_clears() {
        let conn = init_memory_db().unwrap();
        let buf = UsageBuffer::new();

        assert!(buf.push(&[("tray.toggle_window", 1)]));
        // 已调度时再次 push 不重复要求调度，且同 key 聚合累加
        assert!(!buf.push(&[("tray.toggle_window", 2), ("local_api.system.ping", 1)]));
        // 空 key / 0 次数被忽略
        assert!(!buf.push(&[("", 5), ("tray.quit", 0)]));

        buf.flush_on_conn(&conn);
        let rows = get_usage_stats(&conn, None).unwrap();
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0].key, "tray.toggle_window");
        assert_eq!(rows[0].total_count, 3);
        assert_eq!(rows[1].key, "local_api.system.ping");
        assert_eq!(rows[1].total_count, 1);

        // 定时器到期时复位 scheduled 标记后，后续 push 重新返回 true
        assert!(buf.take_for_scheduled_flush().is_empty());
        assert!(buf.push(&[("tray.check_now", 1)]));
        buf.clear();
        buf.flush_on_conn(&conn);
        assert_eq!(get_usage_stats(&conn, None).unwrap().len(), 2);
    }

    #[test]
    fn test_record_usage_multi_events_atomic_savepoint() {
        let conn = init_memory_db().unwrap();
        // 外层已处于事务中时，SAVEPOINT 仍可安全嵌套提交
        conn.execute_batch("BEGIN").unwrap();
        record_usage(
            &conn,
            &[
                ("a".into(), 2),
                ("b".into(), 3),
                ("".into(), 1),
                ("c".into(), 0),
            ],
        )
        .unwrap();
        conn.execute_batch("COMMIT").unwrap();

        let rows = get_usage_stats(&conn, None).unwrap();
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0].key, "b");
        assert_eq!(rows[0].total_count, 3);
        assert_eq!(rows[1].key, "a");
        assert_eq!(rows[1].total_count, 2);
    }
}
