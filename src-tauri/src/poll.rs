mod ai_jobs;
mod check;
mod notify_flow;
mod settings;

use std::sync::atomic::{AtomicBool, AtomicI64, AtomicU64, Ordering};
use tauri::Manager;
use tauri_specta::Event;

use crate::db;
use crate::db::settings::{KEY_LOG_RETENTION, KEY_NEXT_POLL_AT, KEY_POLL_INTERVAL};
use crate::deepseek;
use crate::types::{AppState, PollResult};
use ai_jobs::{
    filter_ai_eligible, schedule_summaries_background_with_suppression,
    schedule_translations_background_with_locks,
};
use check::poll_all_sources_async;
use notify_flow::collect_pending_and_notify;
use settings::{load_poll_settings, PollSettings};

pub use check::{check_single_source, check_single_source_from_local_api};

const MAX_CONSECUTIVE_FAILURES: i64 = 3;
const MAX_CONCURRENCY: usize = 10;
const SOURCE_FETCH_TIMEOUT_SECS: u64 = 300;

/// 轮询与后台 AI 批的运行时状态容器（默认单例供应用使用，测试可独立实例化隔离并发）。
pub struct PollRuntime {
    pub(crate) lock: AtomicBool,
    pub(crate) running: AtomicBool,
    pub(crate) wake: tokio::sync::Notify,
    pub(crate) schedule_epoch: AtomicU64,
    pub(crate) translation_batch_running: AtomicBool,
    pub(crate) summary_batch_running: AtomicBool,
}

impl PollRuntime {
    pub const fn const_new() -> Self {
        Self {
            lock: AtomicBool::new(false),
            running: AtomicBool::new(true),
            wake: tokio::sync::Notify::const_new(),
            schedule_epoch: AtomicU64::new(0),
            translation_batch_running: AtomicBool::new(false),
            summary_batch_running: AtomicBool::new(false),
        }
    }

    pub fn is_running(&self) -> bool {
        self.running.load(Ordering::Relaxed)
    }

    pub fn notify_wake(&self) {
        self.wake.notify_waiters();
    }

    pub fn stop(&self) {
        self.running.store(false, Ordering::SeqCst);
        self.wake.notify_waiters();
    }

    pub(crate) fn acquire_lock(&self) -> Result<PollGuard<'_>, String> {
        if self
            .lock
            .compare_exchange(false, true, Ordering::Acquire, Ordering::Relaxed)
            .is_err()
        {
            return Err("err.poll_in_progress".to_string());
        }
        Ok(PollGuard { lock: &self.lock })
    }
}

pub(crate) static RUNTIME: PollRuntime = PollRuntime::const_new();

pub fn is_poll_running() -> bool {
    RUNTIME.is_running()
}

pub fn is_poll_in_progress() -> bool {
    RUNTIME.lock.load(Ordering::Relaxed)
}

pub fn notify_poll_wake() {
    RUNTIME.notify_wake();
}

pub fn stop_poll() {
    RUNTIME.stop();
    crate::services::backup_service::notify_auto_backup_wake();
}

pub(crate) struct PollGuard<'a> {
    lock: &'a AtomicBool,
}

impl Drop for PollGuard<'_> {
    fn drop(&mut self) {
        self.lock.store(false, Ordering::Release);
    }
}

pub(crate) fn acquire_lock() -> Result<PollGuard<'static>, String> {
    RUNTIME.acquire_lock()
}


pub async fn trigger_poll(app: tauri::AppHandle) -> Result<PollResult, String> {
    let _guard = acquire_lock()?;
    do_trigger_poll_async(app, crate::automation::PollTriggerKind::ManualAll, false).await
}

pub async fn trigger_poll_from_local_api(
    app: tauri::AppHandle,
    suppress_automation: bool,
) -> Result<PollResult, String> {
    let _guard = acquire_lock()?;
    do_trigger_poll_async(
        app,
        crate::automation::PollTriggerKind::LocalApiAll,
        suppress_automation,
    )
    .await
}

/// 两个 do_*_poll_async 函数的公共核心：拉取所有源 → AI 摘要 → 通知 →
/// 派发后台翻译/摘要补全批
#[allow(clippy::too_many_arguments)]
async fn do_poll_core(
    db_pool: &r2d2::Pool<crate::db::SqliteConnectionManager>,
    deepseek_semaphore: &std::sync::Arc<crate::agent_gate::ConcurrencyGate>,
    emitter: &std::sync::Arc<dyn crate::types::Emitter>,
    translate_locks: Option<std::sync::Arc<crate::local_api::guard::ReleaseTranslateLocks>>,
    sources: &[db::sources::Source],
    settings: &PollSettings,
    poll_kind: crate::automation::PollTriggerKind,
    suppress_automation: bool,
) -> (Vec<i64>, Vec<db::releases::ReleaseInfo>) {
    let is_manual = poll_kind != crate::automation::PollTriggerKind::Scheduled;
    let (all_new_ids, all_saved, detected_items) =
        poll_all_sources_async(db_pool, sources, settings).await;

    // 跳过 ai_eligible=false 的源（youtube/bilibili）后生成摘要与译文。
    // fail-closed：过滤失败（DB 错误/panic）时跳过本轮 AI 并记日志，
    // 宁可下轮重试也不放行 youtube 条目给 DeepSeek。
    match filter_ai_eligible(db_pool, &all_saved).await {
        Ok(ai_saved) if !ai_saved.is_empty() => {
            // 摘要保持同步：桌面通知正文带重要度（🔴🟡🟢），需在摘要落库后
            // 才发通知。摘要 max_tokens=800、秒回，等待成本可忽略。
            deepseek::generate_summaries_for_new(db_pool, deepseek_semaphore, &ai_saved).await;
        }
        Ok(_) => {}
        Err(e) => log::error!("err.filter_ai_eligible|{}", e),
    }

    let (_, new_releases) = collect_pending_and_notify(db_pool, &**emitter, &all_new_ids, is_manual).await;

    if !detected_items.is_empty() {
        emitter.emit_automation_event(crate::automation::DomainEvent::ReleaseDetected {
            poll_kind,
            items: detected_items,
            suppress_automation,
        });
    }

    // 译文后台批（fire-and-forget）：读 DB 中全部未完成翻译的 release
    // （= 本轮新入库 + 历史失败重试，两者此时均已入库），交给后台任务翻译，
    // 本轮回立即结束，不被翻译的最长 ~300s 超时拖累。
    // 译文成功落库后经 emitter 逐条 emit release-state-changed 刷新前端。
    schedule_translations_background_with_locks(
        db_pool,
        deepseek_semaphore,
        emitter,
        translate_locks,
    );

    // 摘要后台补全批（fire-and-forget）：补历史失败/未完成的摘要（原 retry 段
    // 的语义），不阻塞本轮；仅对本轮被抑制的新入库 release 传播 suppress_automation，
    // 避免误杀历史待补全 release 的重要度自动化规则。
    let suppressed_summary_ids: std::collections::HashSet<i64> = if suppress_automation {
        all_new_ids.iter().copied().collect()
    } else {
        std::collections::HashSet::new()
    };
    schedule_summaries_background_with_suppression(
        db_pool,
        deepseek_semaphore,
        emitter,
        suppressed_summary_ids,
    );

    (all_new_ids, new_releases)
}

async fn do_trigger_poll_async(
    app: tauri::AppHandle,
    poll_kind: crate::automation::PollTriggerKind,
    suppress_automation: bool,
) -> Result<PollResult, String> {
    let (sources, settings);

    {
        let state = app.state::<AppState>();
        let conn = state.db.get().map_err(|e| format!("err.db_lock|{}", e))?;
        sources = db::sources::list_sources(&conn)?
            .into_iter()
            .filter(|s| s.enabled)
            .collect::<Vec<_>>();
        settings = load_poll_settings(&conn)?;
    }

    let (db_pool, deepseek_semaphore, translate_locks) = {
        let state = app.state::<AppState>();
        (
            state.db.clone(),
            state.deepseek_semaphore.clone(),
            state.local_api.translate_locks(),
        )
    };
    let emitter: std::sync::Arc<dyn crate::types::Emitter> =
        std::sync::Arc::new(app.clone());
    let (_, new_releases) = do_poll_core(
        &db_pool,
        &deepseek_semaphore,
        &emitter,
        Some(translate_locks),
        &sources,
        &settings,
        poll_kind,
        suppress_automation,
    )
    .await;

    // 手动触发特有逻辑：全部启用源刚检查完毕，按各源有效周期重算 next_poll_at 并唤醒调度器
    {
        let state = app.state::<AppState>();
        let conn = state.db.get().map_err(|e| format!("err.db_lock|{}", e))?;
        refresh_next_poll_at(&conn, &state.next_poll_at, chrono::Utc::now().timestamp(), true);
    }

    let _ = crate::events::PollCompleted.emit(&app);

    Ok(PollResult {
        new_releases: new_releases
            .into_iter()
            .filter(|r| r.notification_status == "pending")
            .collect(),
    })
}


pub fn trigger_poll_async(app: tauri::AppHandle) {
    tauri::async_runtime::spawn(async move {
        let _ = trigger_poll(app).await;
    });
}

/// 返回 `true` 表示本轮实际获取了轮询锁（无论有无到期源），`false` 表示被其它正在进行的检查占锁跳过。
async fn do_poll_async(app: tauri::AppHandle) -> bool {
    let Ok(_guard) = acquire_lock() else {
        return false;
    };

    if !is_poll_running() {
        return true;
    }

    let (sources, settings, retention_days);
    {
        let state = app.state::<AppState>();
        let conn = match state.db.get() {
            Ok(c) => c,
            Err(e) => {
                log::error!("err.db_lock|{}", e);
                return true;
            }
        };
        sources = match db::sources::list_sources(&conn) {
            Ok(list) => list,
            Err(e) => {
                log::error!("do_poll_async list_sources failed: {}", e);
                return true;
            }
        };
        settings = load_poll_settings(&conn).unwrap_or_default();
        retention_days = db::settings::get_setting(&conn, KEY_LOG_RETENTION)
            .ok()
            .flatten()
            .and_then(|v| v.parse::<i64>().ok())
            .unwrap_or(0);
        if retention_days > 0 {
            db::logs::delete_old_logs(&conn, retention_days);
        }
        // 使用统计采用独立保留期，且按自然日每天最多清理一次，避免每轮轮询全表扫删争抢写锁
        db::usage::prune_old_usage_stats_daily(&conn, db::usage::DEFAULT_USAGE_RETENTION_DAYS);
    }

    // 自动禁用连续失败过多的监控源（断路器）
    let disabled_ids: Vec<i64> = {
        let state = app.state::<AppState>();
        let mut ids = Vec::new();
        if let Ok(conn) = state.db.get() {
            for source in &sources {
                if source.enabled && source.consecutive_failures >= MAX_CONSECUTIVE_FAILURES {
                    let _ = db::sources::update_source(&conn, source.id, false, source.poll_interval_minutes);
                    let (log_owner, log_repo) = crate::source::source_log_ident(&source.source_type, &source.owner, &source.repo, source.description.as_deref());
                    db::logs::write_log_key(
                        &conn,
                        "WARN",
                        "source.log_auto_disabled",
                        &serde_json::json!({"owner": &log_owner, "repo": &log_repo, "id": source.id}).to_string(),
                    );
                    log::warn!(
                        "自动禁用 {}/{} (id={})：连续失败 {} 次",
                        source.owner,
                        source.repo,
                        source.id,
                        source.consecutive_failures
                    );
                    let _ = crate::events::SourceAutoDisabled {
                        owner: source.owner.clone(),
                        repo: source.repo.clone(),
                        id: source.id,
                        failures: source.consecutive_failures,
                    }
                    .emit(&app);
                    ids.push(source.id);
                }
            }
        }
        ids
    };

    let enabled: Vec<db::sources::Source> =
        sources.into_iter().filter(|s| s.enabled && !disabled_ids.contains(&s.id)).collect();
    if enabled.is_empty() {
        let state = app.state::<AppState>();
        if let Ok(conn) = state.db.get() {
            db::logs::write_log_key(&conn, "INFO", "check.skipped", "{}");
        }
        return true;
    }

    let global_interval = {
        let state = app.state::<AppState>();
        state
            .db
            .get()
            .ok()
            .map(|conn| load_global_poll_interval(&conn))
            .unwrap_or(DEFAULT_POLL_INTERVAL_MINUTES)
    };
    let now_ts = chrono::Utc::now().timestamp();
    let due_sources: Vec<db::sources::Source> = enabled
        .into_iter()
        .filter(|s| is_source_due(s, global_interval, now_ts))
        .collect();
    if due_sources.is_empty() {
        return true;
    }

    {
        let state = app.state::<AppState>();
        let db_pool = state.db.clone();
        let semaphore = state.deepseek_semaphore.clone();
        let translate_locks = state.local_api.translate_locks();
        let emitter: std::sync::Arc<dyn crate::types::Emitter> =
            std::sync::Arc::new(app.clone());
        do_poll_core(
            &db_pool,
            &semaphore,
            &emitter,
            Some(translate_locks),
            &due_sources,
            &settings,
            crate::automation::PollTriggerKind::Scheduled,
            false,
        )
        .await;
    }

    let _ = crate::events::PollCompleted.emit(&app);
    true
}

/// 全局与单源轮询周期的取值范围（分钟），与设置页输入框的 min/max 一致。
/// 写入侧（`commands::setting::update_settings`、`services::source_service`）用它做边界归一。
pub const MIN_POLL_INTERVAL_MINUTES: i64 = 5;
pub const MAX_POLL_INTERVAL_MINUTES: i64 = 1440;
pub const DEFAULT_POLL_INTERVAL_MINUTES: i64 = 30;

/// 定时轮询合批窗口（秒）：同一轮检查中多个源完成时间相差几秒～几十秒，
/// 合并 60 秒内即将到期的源到同一批次执行，避免原本同批的源碎裂成多次零散唤醒。
pub const BATCH_COALESCE_SECS: i64 = 60;

/// 归一单源轮询间隔：`<= 0` 表示跟随全局（`0`），`> 0` 钳制到合法范围 `[5, 1440]`。
pub fn normalize_source_poll_interval(minutes: i64) -> i64 {
    if minutes <= 0 {
        0
    } else {
        minutes.clamp(MIN_POLL_INTERVAL_MINUTES, MAX_POLL_INTERVAL_MINUTES)
    }
}

/// 计算某源当前生效的轮询周期（分钟）：`source_interval <= 0` 时跟随全局周期。
pub fn effective_source_interval_minutes(source_interval: i64, global_interval: i64) -> i64 {
    let global = global_interval.clamp(MIN_POLL_INTERVAL_MINUTES, MAX_POLL_INTERVAL_MINUTES);
    if source_interval <= 0 {
        global
    } else {
        source_interval.clamp(MIN_POLL_INTERVAL_MINUTES, MAX_POLL_INTERVAL_MINUTES)
    }
}

/// 根据源的 `last_checked_at` 与有效周期计算下次到期时间戳（秒）；从未检查或时间非法返回 `None`。
pub fn source_due_at(source: &db::sources::Source, global_interval: i64) -> Option<i64> {
    let raw = source.last_checked_at.as_deref()?.trim();
    if raw.is_empty() {
        return None;
    }
    let last_ts = chrono::DateTime::parse_from_rfc3339(raw).ok()?.timestamp();
    let interval_secs =
        effective_source_interval_minutes(source.poll_interval_minutes, global_interval) * 60;
    Some(last_ts.saturating_add(interval_secs))
}

/// 判定单个启用源在 `now_ts` 是否已到期（含 [`BATCH_COALESCE_SECS`] 合批窗口）。
pub fn is_source_due(source: &db::sources::Source, global_interval: i64, now_ts: i64) -> bool {
    match source_due_at(source, global_interval) {
        None => true,
        Some(due) => due <= now_ts.saturating_add(BATCH_COALESCE_SECS),
    }
}

pub(crate) fn load_global_poll_interval(conn: &rusqlite::Connection) -> i64 {
    db::settings::get_setting(conn, KEY_POLL_INTERVAL)
        .ok()
        .flatten()
        .and_then(|v| v.parse::<i64>().ok())
        .unwrap_or(DEFAULT_POLL_INTERVAL_MINUTES)
        .clamp(MIN_POLL_INTERVAL_MINUTES, MAX_POLL_INTERVAL_MINUTES)
}

/// 根据所有启用源的到期时间计算下一次调度唤醒时间戳（秒）。
/// - 有启用源时取所有合法启用源的最早到期点；从未检查过的新源按 `now + effective_interval`
///   排队（避免连续新增多个源立即触发抢锁/打断当前倒计时），而在任意一次已到点唤醒时
///   `is_source_due` 会顺带将从未检查过的源一并纳入检查；
/// - 无启用源时退化为 `now + global_interval * 60`。
pub fn compute_next_poll_at(
    sources: &[db::sources::Source],
    global_interval: i64,
    now_ts: i64,
) -> i64 {
    let global = global_interval.clamp(MIN_POLL_INTERVAL_MINUTES, MAX_POLL_INTERVAL_MINUTES);
    let earliest = sources
        .iter()
        .filter(|s| s.enabled && crate::source::get_adapter(&s.source_type).is_ok())
        .map(|s| {
            source_due_at(s, global).unwrap_or_else(|| {
                now_ts.saturating_add(
                    effective_source_interval_minutes(s.poll_interval_minutes, global) * 60,
                )
            })
        })
        .min();
    earliest.unwrap_or_else(|| now_ts.saturating_add(global * 60))
}

/// 从数据库重算并同步 `next_poll_at`（原子变量 + `KEY_NEXT_POLL_AT`），递增调度代际并唤醒调度线程。
/// 若读取源列表失败则保留既有 `next_poll_at` 不覆盖（防瞬态 DB 异常误将唤醒点推后一个全局周期）。
/// `enforce_min_delay` 为 true 时至少延后一个 `POLL_WAIT_SLICE`，防止异常场景 tight loop。
pub(crate) fn refresh_next_poll_at(
    conn: &rusqlite::Connection,
    next_poll: &AtomicI64,
    now_ts: i64,
    enforce_min_delay: bool,
) -> Option<i64> {
    let sources = match db::sources::list_sources(conn) {
        Ok(list) => list,
        Err(e) => {
            log::warn!("refresh_next_poll_at list_sources failed: {}", e);
            return None;
        }
    };
    let global = load_global_poll_interval(conn);
    let mut next = compute_next_poll_at(&sources, global, now_ts);
    if enforce_min_delay {
        next = next.max(now_ts.saturating_add(POLL_WAIT_SLICE.as_secs() as i64));
    } else {
        next = next.max(now_ts);
    }
    RUNTIME.schedule_epoch.fetch_add(1, Ordering::AcqRel);
    next_poll.store(next, Ordering::Relaxed);
    let _ = db::settings::set_setting(conn, KEY_NEXT_POLL_AT, &next.to_string());
    notify_poll_wake();
    Some(next)
}

/// 异步便捷入口：在 `spawn_blocking` 内从连接池重算并同步 `next_poll_at`。
pub(crate) async fn refresh_next_poll_at_pool(
    pool: &db::DbPool,
    next_poll: &std::sync::Arc<AtomicI64>,
) {
    let pool = pool.clone();
    let next_poll = next_poll.clone();
    let _ = tokio::task::spawn_blocking(move || {
        if let Ok(conn) = pool.get() {
            refresh_next_poll_at(&conn, &next_poll, chrono::Utc::now().timestamp(), false);
        }
    })
    .await;
}


/// 轮询等待的分片上限：单次等待不超过这个时长，超出部分留给下一片用挂钟重算。
///
/// 取值远小于可配间隔（分钟级），既不会把一个短间隔切碎成多次无效唤醒，又把
/// 「系统休眠唤醒后恢复检查」的延迟上界压到它（详见 `start_poll_thread`）。
const POLL_WAIT_SLICE: std::time::Duration = std::time::Duration::from_secs(60);

/// 本轮轮询还需等待多久；`None` = 已到点（含已过期），应当立即检查。
///
/// 返回值按 [`POLL_WAIT_SLICE`] 截断，调用方据此分段等待。判定用**挂钟**
/// （`chrono::Utc::now`）而不是单调时钟，正是为了让系统休眠唤醒后能立刻发现
/// 「已经过期」—— 单调时钟在休眠期间不推进，一次睡到底时它看不出时间已经走过。
fn poll_wait_slice(target_ts: i64, now_ts: i64) -> Option<std::time::Duration> {
    if target_ts <= now_ts {
        return None;
    }
    Some(std::time::Duration::from_secs((target_ts - now_ts) as u64).min(POLL_WAIT_SLICE))
}

pub fn start_poll_thread(app_handle: tauri::AppHandle, next_poll: std::sync::Arc<AtomicI64>) {
    tauri::async_runtime::spawn(async move {
        // Save the initial next_poll_at so restart can restore it
        let initial = next_poll.load(Ordering::Relaxed);
        if let Ok(conn) = app_handle.state::<AppState>().db.get() {
            let _ = db::settings::set_setting(&conn, KEY_NEXT_POLL_AT, &initial.to_string());
        }

        loop {
            // 等待到下一个轮询点。**分段重算，而非一次睡到底**：tokio 的 sleep 基于
            // 单调时钟（Windows 为 QPC），而系统休眠期间单调时钟不推进 —— 一次睡到底时，
            // 唤醒后仍要「补等」休眠前剩余的时长。分段后每片醒来都用挂钟重算，休眠
            // 唤醒后最多一个分片（`POLL_WAIT_SLICE`）内就会立即检查。
            //
            // `is_poll_running` 放在内层循环开头：`stop_poll()` 也是经 `POLL_WAKE`
            // 唤醒的，必须让它能在一段分片内就退出，而不是先白等到本轮到点。
            loop {
                if !is_poll_running() {
                    return;
                }
                let Some(slice) = poll_wait_slice(
                    next_poll.load(Ordering::Relaxed),
                    chrono::Utc::now().timestamp(),
                ) else {
                    break;
                };
                // 设置变更（update_settings 改间隔）、手动触发或 stop_poll 都经
                // POLL_WAKE 提前唤醒重算，替代逐秒 sleep 轮询。
                tokio::select! {
                    _ = RUNTIME.wake.notified() => {}
                    _ = tokio::time::sleep(slice) => {}
                }
            }

            let ran = do_poll_async(app_handle.clone()).await;
            if !ran {
                // 未抢到锁说明手动检查/单源检查正在进行，收尾会自行刷新 next_poll 并 notify_wake；
                // 此处短暂让出，避免用旧 DB 快照覆盖并发写入的新唤醒点。
                tokio::select! {
                    _ = RUNTIME.wake.notified() => {}
                    _ = tokio::time::sleep(std::time::Duration::from_secs(1)) => {}
                }
                continue;
            }

            let epoch_before = RUNTIME.schedule_epoch.load(Ordering::Acquire);
            let now = chrono::Utc::now().timestamp();
            if let Ok(conn) = app_handle.state::<AppState>().db.get() {
                match db::sources::list_sources(&conn) {
                    Ok(sources) => {
                        let global = load_global_poll_interval(&conn);
                        let next = compute_next_poll_at(&sources, global, now)
                            .max(now.saturating_add(POLL_WAIT_SLICE.as_secs() as i64));
                        // 仅当期间无外部并发刷新（如改单源/全局周期）时才写入，防旧快照覆写新唤醒点
                        if RUNTIME.schedule_epoch.load(Ordering::Acquire) == epoch_before {
                            next_poll.store(next, Ordering::Relaxed);
                            let _ =
                                db::settings::set_setting(&conn, KEY_NEXT_POLL_AT, &next.to_string());
                        }
                    }
                    Err(e) => {
                        log::warn!("start_poll_thread list_sources failed: {}", e);
                    }
                }
            }
        }
    });
}


#[cfg(test)]
mod tests;
