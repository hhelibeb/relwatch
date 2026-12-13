//! Agent 工作区：全局配置（app_settings key）+ 会话提交记录（agent_runs）。
//!
//! 数据模型（全局化设计）：
//! - Agent 配置为**全局单例**，存 app_settings 键值（不走 SETTING_SPECS 注册表，
//!   因其含 JSON 数组字段，与注册表的标量序列化规则不符）：
//!   `agent_enabled` / `agent_type` / `agent_binary` / `agent_model` /
//!   `agent_prompt_suffix` / `agent_timeout_seconds` / `agent_skills`（JSON 数组）/
//!   `agent_working_dir` / `agent_ws_width`。
//! - `agent_runs`：一次工作区提交的运行记录。同一 `session_key`（前端 UUID）的多次
//!   提交共享一个 pi 会话文件（`pi --session <path>` 继续），构成多轮对话；
//!   `entities` 固化本次提交引用的实体（JSON: `[{"kind":"source"|"release","id":N}]`）。

use rusqlite::{params, Connection};
use serde::{Deserialize, Serialize};
use specta::Type;

use super::settings::{
    get_setting_bool, get_setting_i64, get_setting_str, set_setting, KEY_AGENT_BINARY,
    KEY_AGENT_ENABLED, KEY_AGENT_LOCAL_API_READ, KEY_AGENT_LOCAL_API_WRITE,
    KEY_AGENT_MAX_CONCURRENCY, KEY_AGENT_MODEL, KEY_AGENT_PROMPT_SUFFIX, KEY_AGENT_SKILLS,
    KEY_AGENT_TIMEOUT_SECONDS, KEY_AGENT_TYPE, KEY_AGENT_WORKING_DIR, KEY_AGENT_WS_WIDTH,
};
use crate::error::{DbError, DbResult};

pub const DEFAULT_AGENT_MAX_CONCURRENCY: i64 = 3;
pub const MAX_AGENT_CONCURRENCY: i64 = 8;
pub const MIN_AGENT_TIMEOUT_SECONDS: i64 = 10;
pub const MAX_AGENT_TIMEOUT_SECONDS: i64 = 3600;

/// 全局 Agent 配置（设置页「Agent」分区读写）。
#[derive(Debug, Serialize, Deserialize, Clone, Type, PartialEq)]
pub struct AgentConfig {
    /// 总开关：关闭时唤起按钮隐藏，运行命令拒绝执行。
    pub enabled: bool,
    /// Agent 类型（"pi" = 本地 pi CLI；新类型在 agent::executor_for 登记）。
    pub agent_type: String,
    /// Agent 可执行文件显式路径（None = 按类型自动探测，如 where/which pi）。
    pub binary: Option<String>,
    /// 模型（None = 该 Agent 默认模型）。
    pub model: Option<String>,
    /// Agent 进程工作目录（None = 继承 relwatch 进程 cwd；配置后 pi 的 bash 工具
    /// 默认在该目录运行，避免打包后落在安装目录/项目根）。
    pub working_dir: Option<String>,
    /// 追加在每次提交 prompt 末尾的固定后缀（如"请输出中文"）。
    pub prompt_suffix: Option<String>,
    /// 子进程超时秒数（超时 kill）。
    pub timeout_seconds: i64,
    /// 同时执行的会话数上限（1 = 串行排队，与单进程模型等价；
    /// N > 1 = 最多 N 个会话并行，RpcManager 按需起临时进程）。
    pub max_concurrency: i64,
    /// 全局 skill 备选列表（`@` 菜单数据源；运行前校验存在性）。
    pub skills: Vec<String>,
    /// 是否允许内置 Agent（pi）通过本地控制面只读反查 RelWatch 数据（默认关闭）。
    #[serde(default)]
    pub local_api_read: bool,
    /// 是否允许内置 Agent（pi）执行安全级写操作（翻译/标已读/旗标，须开启 `local_api_read`）。
    #[serde(default)]
    pub local_api_write: bool,
}

impl AgentConfig {
    /// 计算内置 Agent 本地控制面的有效运行模式。
    /// 总开关或反查关闭时强制 Off；反查开启且安全写开启时为 ReadWrite，否则 ReadOnly。
    pub fn effective_internal_local_api_mode(&self) -> relwatch_ipc::LocalApiMode {
        if !self.enabled || !self.local_api_read {
            relwatch_ipc::LocalApiMode::Off
        } else if self.local_api_write {
            relwatch_ipc::LocalApiMode::ReadWrite
        } else {
            relwatch_ipc::LocalApiMode::ReadOnly
        }
    }
}

impl Default for AgentConfig {
    fn default() -> Self {
        AgentConfig {
            enabled: false,
            agent_type: "pi".to_string(),
            binary: None,
            model: None,
            working_dir: None,
            prompt_suffix: None,
            timeout_seconds: 300,
            max_concurrency: DEFAULT_AGENT_MAX_CONCURRENCY,
            skills: Vec::new(),
            local_api_read: false,
            local_api_write: false,
        }
    }
}

/// 一次工作区提交引用的实体（拖拽 / `[[]]` 引用统一入口）。
#[derive(Debug, Serialize, Deserialize, Clone, Type, PartialEq)]
pub struct AgentEntityRef {
    /// "source" | "release"
    pub kind: String,
    pub id: i64,
}

/// 一次提交显式选择的 pi 模型引用（provider + modelId，`set_model` 精确匹配用）。
/// `agent_runs.model` 列以 JSON 存储；None = 跟随 pi 当前/默认模型（不发送 set_model）。
#[derive(Debug, Serialize, Deserialize, Clone, Type, PartialEq)]
pub struct AgentModelRef {
    /// pi 模型提供方（如 "anthropic" / "opencode-go"）。
    pub provider: String,
    /// 模型 id（如 "deepseek-v4-flash"；注意 id 可能自带 provider 前缀如 "cline-pass/..."，
    /// 因此必须拆 provider/modelId 两字段，不能用 `provider/id` 拼接做键）。
    pub model_id: String,
}

pub fn load_agent_config(conn: &Connection) -> DbResult<AgentConfig> {
    let skills_raw = get_setting_str(conn, KEY_AGENT_SKILLS, "[]")?;
    let skills = serde_json::from_str::<Vec<String>>(&skills_raw)
        .unwrap_or_default()
        .into_iter()
        .filter(|s| !s.trim().is_empty())
        .collect();
    let local_api_read = get_setting_bool(conn, KEY_AGENT_LOCAL_API_READ, false)?;
    let local_api_write =
        local_api_read && get_setting_bool(conn, KEY_AGENT_LOCAL_API_WRITE, false)?;
    Ok(AgentConfig {
        enabled: get_setting_bool(conn, KEY_AGENT_ENABLED, false)?,
        agent_type: {
            let t = get_setting_str(conn, KEY_AGENT_TYPE, "pi")?;
            if t.trim().is_empty() { "pi".to_string() } else { t }
        },
        binary: non_empty(get_setting_str(conn, KEY_AGENT_BINARY, "")?),
        model: non_empty(get_setting_str(conn, KEY_AGENT_MODEL, "")?),
        working_dir: non_empty(get_setting_str(conn, KEY_AGENT_WORKING_DIR, "")?),
        prompt_suffix: non_empty(get_setting_str(conn, KEY_AGENT_PROMPT_SUFFIX, "")?),
        timeout_seconds: get_setting_i64(conn, KEY_AGENT_TIMEOUT_SECONDS, 300)?
            .clamp(MIN_AGENT_TIMEOUT_SECONDS, MAX_AGENT_TIMEOUT_SECONDS),
        max_concurrency: get_setting_i64(conn, KEY_AGENT_MAX_CONCURRENCY, DEFAULT_AGENT_MAX_CONCURRENCY)?
            .clamp(1, MAX_AGENT_CONCURRENCY),
        skills,
        local_api_read,
        local_api_write,
    })
}

pub fn save_agent_config(conn: &mut Connection, cfg: &AgentConfig) -> DbResult<()> {
    match cfg.agent_type.as_str() {
        "pi" => {}
        other => {
            return Err(DbError::validation_args(
                "err.agent.unsupported_type",
                [other],
            ));
        }
    }
    let mut skills: Vec<String> = Vec::new();
    for s in &cfg.skills {
        let t = s.trim();
        if !t.is_empty() && !skills.contains(&t.to_string()) {
            skills.push(t.to_string());
        }
    }
    let skills_json = serde_json::to_string(&skills)?;
    let timeout = cfg
        .timeout_seconds
        .clamp(MIN_AGENT_TIMEOUT_SECONDS, MAX_AGENT_TIMEOUT_SECONDS);
    let max_concurrency = cfg.max_concurrency.clamp(1, MAX_AGENT_CONCURRENCY);
    let local_api_read = cfg.local_api_read;
    let local_api_write = local_api_read && cfg.local_api_write;

    let tx = conn.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
    set_setting(&tx, KEY_AGENT_ENABLED, &cfg.enabled.to_string())?;
    set_setting(&tx, KEY_AGENT_TYPE, &cfg.agent_type)?;
    set_setting(&tx, KEY_AGENT_BINARY, cfg.binary.as_deref().unwrap_or(""))?;
    set_setting(&tx, KEY_AGENT_MODEL, cfg.model.as_deref().unwrap_or(""))?;
    set_setting(&tx, KEY_AGENT_WORKING_DIR, cfg.working_dir.as_deref().unwrap_or(""))?;
    set_setting(&tx, KEY_AGENT_PROMPT_SUFFIX, cfg.prompt_suffix.as_deref().unwrap_or(""))?;
    set_setting(&tx, KEY_AGENT_TIMEOUT_SECONDS, &timeout.to_string())?;
    set_setting(&tx, KEY_AGENT_MAX_CONCURRENCY, &max_concurrency.to_string())?;
    set_setting(&tx, KEY_AGENT_SKILLS, &skills_json)?;
    set_setting(&tx, KEY_AGENT_LOCAL_API_READ, &local_api_read.to_string())?;
    set_setting(&tx, KEY_AGENT_LOCAL_API_WRITE, &local_api_write.to_string())?;
    tx.commit()?;
    Ok(())
}

pub fn load_agent_ws_width(conn: &Connection) -> DbResult<i64> {
    get_setting_i64(conn, KEY_AGENT_WS_WIDTH, 0)
}

pub fn save_agent_ws_width(conn: &Connection, width: i64) -> DbResult<()> {
    set_setting(conn, KEY_AGENT_WS_WIDTH, &width.max(1).to_string())
}

fn non_empty(s: String) -> Option<String> {
    let t = s.trim().to_string();
    if t.is_empty() { None } else { Some(t) }
}

/// 一次工作区提交的运行记录。
#[derive(Debug, Serialize, Deserialize, Clone, Type)]
pub struct AgentRun {
    pub id: i64,
    /// 工作区会话标识（前端 UUID）；同一会话多次提交共享 pi 会话文件实现多轮继续。
    pub session_key: String,
    /// 本次提交使用的 skill 路径（未选为 None）。
    pub skill_path: Option<String>,
    /// 本次提交引用的实体（JSON 数组，`[{"kind":"source","id":1}]`）。
    pub entities: String,
    /// 用户输入文本（`[[]]` 引用已解析剥离，实体归入 entities 列）。
    pub instruction: String,
    /// 本次提交显式选择的模型（JSON `{"provider":..,"model_id":..}`；None = 跟随 pi 默认）。
    pub model: Option<String>,
    /// 本次提交落盘的 pi 会话文件（`pi --session <path>` 恢复/继续）。
    pub session_path: Option<String>,
    /// pending | running | success | failed | timeout | cancelled | unknown。
    /// `unknown` = 结果未知（终态事件丢失 / 应用重启时未落终态），**可能已执行完成**。
    pub status: String,
    pub exit_code: Option<i64>,
    pub stdout: Option<String>,
    pub stderr: Option<String>,
    /// 启动失败等非进程类错误信息。
    pub error: Option<String>,
    pub started_at: Option<String>,
    pub finished_at: Option<String>,
    pub created_at: String,
    /// 本次提交附带的本地文件绝对路径（JSON 字符串数组；无附件时 None）。
    /// 与 entities 分列：实体是应用内数据（source/release），文件是用户本地磁盘路径，
    /// 两者的校验规则与渲染方式都不同。
    pub files: Option<String>,
}

/// 新建一次提交的全部输入。
///
/// 位置参数已超 clippy 的 too_many_arguments 阈值，收敛为结构体——与
/// `types::ReleaseNotifyParams` 同例：新增字段不必再动全部调用点，
/// 且调用处每个字段都有名字，不会把 model / session_path / files 这类
/// 同为 `Option<&str>` 的相邻参数传错位。
pub struct NewRun<'a> {
    pub session_key: &'a str,
    pub skill_path: Option<&'a str>,
    pub entities: &'a [AgentEntityRef],
    pub instruction: &'a str,
    /// 显式选择的模型（JSON 字符串）；None = 跟随 pi 当前/默认模型。
    pub model: Option<&'a str>,
    pub session_path: Option<&'a str>,
    /// 本地文件附件（JSON 字符串数组）；None = 无附件。
    pub files: Option<&'a str>,
}

pub fn create_run(conn: &Connection, run: &NewRun<'_>) -> DbResult<i64> {
    let now = chrono::Utc::now().to_rfc3339();
    let entities_json = serde_json::to_string(run.entities)?;
    conn.execute(
        "INSERT INTO agent_runs (session_key, skill_path, entities, instruction, model, session_path, status, created_at, files)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, 'pending', ?7, ?8)",
        params![
            run.session_key,
            run.skill_path,
            entities_json,
            run.instruction,
            run.model,
            run.session_path,
            now,
            run.files
        ],
    )?;
    Ok(conn.last_insert_rowid())
}

pub fn mark_run_as_automation(
    conn: &Connection,
    run_id: i64,
    rule_id: i64,
    session_title: Option<&str>,
) -> DbResult<()> {
    conn.execute(
        "UPDATE agent_runs SET origin = 'automation', automation_rule_id = ?2, session_title = ?3 WHERE id = ?1",
        params![run_id, rule_id, session_title],
    )?;
    Ok(())
}

pub fn mark_run_started(conn: &Connection, run_id: i64) -> DbResult<()> {
    let now = chrono::Utc::now().to_rfc3339();
    conn.execute(
        "UPDATE agent_runs SET status = 'running', started_at = ?2 WHERE id = ?1",
        params![run_id, now],
    )?;
    Ok(())
}

pub fn set_run_session_path(conn: &Connection, run_id: i64, session_path: &str) -> DbResult<()> {
    conn.execute(
        "UPDATE agent_runs SET session_path = ?2 WHERE id = ?1",
        params![run_id, session_path],
    )?;
    Ok(())
}

pub fn finish_run(
    conn: &Connection,
    run_id: i64,
    status: &str,
    exit_code: Option<i64>,
    stdout: Option<&str>,
    stderr: Option<&str>,
    error: Option<&str>,
) -> DbResult<()> {
    let now = chrono::Utc::now().to_rfc3339();
    conn.execute(
        "UPDATE agent_runs
         SET status = ?2, exit_code = ?3, stdout = ?4, stderr = ?5, error = ?6, finished_at = ?7
         WHERE id = ?1",
        params![run_id, status, exit_code, stdout, stderr, error, now],
    )?;
    Ok(())
}

pub fn get_run(conn: &Connection, run_id: i64) -> DbResult<Option<AgentRun>> {
    let mut stmt = conn.prepare(
        "SELECT id, session_key, skill_path, entities, instruction, model, session_path, status, exit_code,
                stdout, stderr, error, started_at, finished_at, created_at, files
         FROM agent_runs WHERE id = ?1",
    )?;
    let mut rows = stmt.query_map(params![run_id], run_from_row)?;
    match rows.next() {
        Some(Ok(r)) => Ok(Some(r)),
        Some(Err(e)) => Err(e.into()),
        None => Ok(None),
    }
}

#[derive(Debug, Serialize, Deserialize, Clone, Type)]
pub struct AgentRunSummary {
    pub id: i64,
    pub session_key: String,
    pub skill_path: Option<String>,
    pub entities: String,
    pub instruction: String,
    pub model: Option<String>,
    pub session_path: Option<String>,
    pub status: String,
    pub exit_code: Option<i64>,
    pub error: Option<String>,
    pub started_at: Option<String>,
    pub finished_at: Option<String>,
    pub created_at: String,
    pub files: Option<String>,
}

pub fn list_run_summaries(
    conn: &Connection,
    session_key: &str,
    limit: i64,
) -> DbResult<Vec<AgentRunSummary>> {
    let mut stmt = conn.prepare(
        "SELECT id, session_key, skill_path, entities, instruction, model, session_path, status, exit_code,
                error, started_at, finished_at, created_at, files
         FROM agent_runs WHERE session_key = ?1
         ORDER BY id DESC LIMIT ?2",
    )?;
    let rows = stmt.query_map(params![session_key, limit], |row| {
        Ok(AgentRunSummary {
            id: row.get(0)?,
            session_key: row.get(1)?,
            skill_path: row.get(2)?,
            entities: row.get(3)?,
            instruction: row.get(4)?,
            model: row.get(5)?,
            session_path: row.get(6)?,
            status: row.get(7)?,
            exit_code: row.get(8)?,
            error: row.get(9)?,
            started_at: row.get(10)?,
            finished_at: row.get(11)?,
            created_at: row.get(12)?,
            files: row.get(13)?,
        })
    })?;
    Ok(rows.collect::<Result<Vec<_>, _>>()?)
}

pub fn list_runs(conn: &Connection, session_key: &str, limit: i64) -> DbResult<Vec<AgentRun>> {
    let mut stmt = conn.prepare(
        "SELECT id, session_key, skill_path, entities, instruction, model, session_path, status, exit_code,
                stdout, stderr, error, started_at, finished_at, created_at, files
         FROM agent_runs WHERE session_key = ?1
         ORDER BY id DESC LIMIT ?2",
    )?;
    let rows = stmt.query_map(params![session_key, limit], run_from_row)?;
    Ok(rows.collect::<Result<Vec<_>, _>>()?)
}

#[derive(Debug, Serialize, Deserialize, Clone, Type)]
pub struct AgentQueueStatus {
    pub position: Option<i64>,
    pub other_running: bool,
    pub running_sessions: Vec<String>,
    pub max_concurrency: i64,
    pub running_count: i64,
}

pub fn agent_queue_status(conn: &Connection, session_key: &str) -> DbResult<AgentQueueStatus> {
    let latest_pending: Option<i64> = conn
        .query_row(
            "SELECT id FROM agent_runs WHERE session_key = ?1 AND status = 'pending' ORDER BY id DESC LIMIT 1",
            params![session_key],
            |row| row.get(0),
        )
        .ok();
    let position = match latest_pending {
        Some(run_id) => {
            let ahead: i64 = conn.query_row(
                "SELECT COUNT(*) FROM agent_runs WHERE status IN ('pending','running') AND id < ?1",
                params![run_id],
                |row| row.get(0),
            )?;
            Some(ahead + 1)
        }
        None => None,
    };
    let mut stmt = conn.prepare(
        "SELECT DISTINCT session_key FROM agent_runs WHERE status = 'running' AND session_key != ?1",
    )?;
    let running_sessions: Vec<String> = stmt
        .query_map(params![session_key], |row| row.get(0))?
        .collect::<Result<Vec<_>, _>>()?;
    Ok(AgentQueueStatus {
        position,
        other_running: !running_sessions.is_empty(),
        running_sessions,
        max_concurrency: get_setting_i64(
            conn,
            KEY_AGENT_MAX_CONCURRENCY,
            DEFAULT_AGENT_MAX_CONCURRENCY,
        )?
        .clamp(1, MAX_AGENT_CONCURRENCY),
        running_count: conn.query_row(
            "SELECT COUNT(*) FROM agent_runs WHERE status = 'running'",
            [],
            |row| row.get(0),
        )?,
    })
}

#[derive(Debug, Serialize, Deserialize, Clone, Type)]
pub struct AgentQueueItem {
    pub run_id: i64,
    pub session_key: String,
    pub status: String,
    pub position: i64,
}

pub fn agent_queue(conn: &Connection) -> DbResult<Vec<AgentQueueItem>> {
    let mut stmt = conn.prepare(
        "SELECT id, session_key, status FROM agent_runs
         WHERE status IN ('pending','running') ORDER BY id ASC",
    )?;
    let rows = stmt.query_map([], |row| {
        Ok((row.get::<_, i64>(0)?, row.get::<_, String>(1)?, row.get::<_, String>(2)?))
    })?;
    let mut out = Vec::new();
    for (i, row) in rows.enumerate() {
        let (run_id, session_key, status) = row?;
        out.push(AgentQueueItem {
            run_id,
            session_key,
            status,
            position: i as i64 + 1,
        });
    }
    Ok(out)
}

pub fn active_runs_for_session(conn: &Connection, session_key: &str) -> DbResult<Vec<i64>> {
    let mut stmt = conn.prepare(
        "SELECT id FROM agent_runs
         WHERE session_key = ?1 AND status IN ('pending','running')
         ORDER BY id ASC",
    )?;
    let rows = stmt.query_map(params![session_key], |row| row.get::<_, i64>(0))?;
    Ok(rows.collect::<Result<Vec<_>, _>>()?)
}

pub fn active_run_count_for_session(conn: &Connection, session_key: &str) -> DbResult<i64> {
    Ok(conn.query_row(
        "SELECT COUNT(*) FROM agent_runs WHERE session_key = ?1 AND status IN ('pending','running')",
        params![session_key],
        |row| row.get(0),
    )?)
}

#[derive(Debug, Clone, Default)]
pub struct SessionRunDigest {
    pub last_status: Option<String>,
    pub last_created_at: Option<String>,
    pub run_count: i64,
    pub origin: String,
    pub automation_rule_id: Option<i64>,
    pub session_title: Option<String>,
}

pub fn latest_run_digests(
    conn: &Connection,
) -> DbResult<std::collections::HashMap<String, SessionRunDigest>> {
    let mut stmt = conn.prepare(
        "SELECT r.session_key, r.status, r.created_at, c.cnt,
                COALESCE(first_auto.origin, r.origin, 'manual'),
                COALESCE(first_auto.automation_rule_id, r.automation_rule_id),
                COALESCE(first_auto.session_title, r.session_title)
         FROM agent_runs r
         JOIN (
             SELECT session_key, MAX(id) AS mid, COUNT(*) AS cnt
             FROM agent_runs GROUP BY session_key
         ) c ON r.id = c.mid
         LEFT JOIN (
             SELECT a.session_key, a.origin, a.automation_rule_id, a.session_title
             FROM agent_runs a
             JOIN (
                 SELECT session_key, MIN(id) AS fid
                 FROM agent_runs
                 WHERE origin = 'automation'
                 GROUP BY session_key
             ) f ON a.id = f.fid
         ) first_auto ON r.session_key = first_auto.session_key",
    )?;
    let rows = stmt.query_map([], |row| {
        Ok((
            row.get::<_, String>(0)?,
            row.get::<_, String>(1)?,
            row.get::<_, String>(2)?,
            row.get::<_, i64>(3)?,
            row.get::<_, String>(4)?,
            row.get::<_, Option<i64>>(5)?,
            row.get::<_, Option<String>>(6)?,
        ))
    })?;
    let mut out = std::collections::HashMap::new();
    for row in rows {
        let (key, status, created_at, cnt, origin, automation_rule_id, session_title) = row?;
        out.insert(
            key,
            SessionRunDigest {
                last_status: Some(status),
                last_created_at: Some(created_at),
                run_count: cnt,
                origin,
                automation_rule_id,
                session_title,
            },
        );
    }
    Ok(out)
}

pub fn delete_runs_for_session(conn: &Connection, session_key: &str) -> DbResult<()> {
    conn.execute(
        "DELETE FROM agent_runs WHERE session_key = ?1",
        params![session_key],
    )?;
    Ok(())
}

pub fn batch_active_runs_for_sessions(
    conn: &Connection,
    session_keys: &[String],
) -> DbResult<Vec<i64>> {
    if session_keys.is_empty() {
        return Ok(Vec::new());
    }
    let mut ids = Vec::new();
    for chunk in session_keys.chunks(super::BATCH_CHUNK_SIZE) {
        let placeholders = super::in_placeholders(chunk.len(), 1);
        let sql = format!(
            "SELECT id FROM agent_runs
             WHERE status IN ('pending','running') AND session_key IN ({placeholders})
             ORDER BY id ASC"
        );
        let params_ref: Vec<&dyn rusqlite::ToSql> =
            chunk.iter().map(|k| k as &dyn rusqlite::ToSql).collect();
        let mut stmt = conn.prepare(&sql)?;
        let rows = stmt.query_map(params_ref.as_slice(), |row| row.get::<_, i64>(0))?;
        for row in rows {
            ids.push(row?);
        }
    }
    ids.sort_unstable();
    Ok(ids)
}

pub fn batch_delete_runs_for_sessions(
    conn: &Connection,
    session_keys: &[String],
) -> DbResult<u32> {
    if session_keys.is_empty() {
        return Ok(0);
    }
    let mut total = 0usize;
    for chunk in session_keys.chunks(super::BATCH_CHUNK_SIZE) {
        let placeholders = super::in_placeholders(chunk.len(), 1);
        let sql = format!("DELETE FROM agent_runs WHERE session_key IN ({placeholders})");
        let params_ref: Vec<&dyn rusqlite::ToSql> =
            chunk.iter().map(|k| k as &dyn rusqlite::ToSql).collect();
        total += conn.execute(&sql, params_ref.as_slice())?;
    }
    Ok(total as u32)
}

pub fn get_session_path(conn: &Connection, session_key: &str) -> DbResult<Option<String>> {
    let mut stmt = conn.prepare(
        "SELECT session_path FROM agent_runs
         WHERE session_key = ?1 AND session_path IS NOT NULL AND session_path != ''
         ORDER BY id DESC LIMIT 1",
    )?;
    let mut rows = stmt.query_map(params![session_key], |row| row.get::<_, Option<String>>(0))?;
    match rows.next() {
        Some(Ok(p)) => Ok(p),
        Some(Err(e)) => Err(e.into()),
        None => Ok(None),
    }
}

fn run_from_row(row: &rusqlite::Row) -> rusqlite::Result<AgentRun> {
    Ok(AgentRun {
        id: row.get(0)?,
        session_key: row.get(1)?,
        skill_path: row.get(2)?,
        entities: row.get(3)?,
        instruction: row.get(4)?,
        model: row.get(5)?,
        session_path: row.get(6)?,
        status: row.get(7)?,
        exit_code: row.get(8)?,
        stdout: row.get(9)?,
        stderr: row.get(10)?,
        error: row.get(11)?,
        started_at: row.get(12)?,
        finished_at: row.get(13)?,
        created_at: row.get(14)?,
        files: row.get(15)?,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::init::init_memory_db;

    #[test]
    fn config_round_trip_and_defaults() {
        let mut conn = init_memory_db().unwrap();
        // 默认值
        let cfg = load_agent_config(&conn).unwrap();
        assert!(!cfg.enabled);
        assert_eq!(cfg.agent_type, "pi");
        assert!(cfg.binary.is_none());
        assert_eq!(cfg.timeout_seconds, 300);
        assert_eq!(cfg.max_concurrency, DEFAULT_AGENT_MAX_CONCURRENCY);
        assert!(cfg.skills.is_empty());

        // 保存（含重复/空 skill 归一化）
        save_agent_config(
            &mut conn,
            &AgentConfig {
                enabled: true,
                agent_type: "pi".into(),
                binary: Some("C:/pi.cmd".into()),
                model: Some("m1".into()),
                working_dir: None,
                prompt_suffix: Some("请输出中文".into()),
                timeout_seconds: 120,
                max_concurrency: 4,
                skills: vec!["/s1".into(), "/s1".into(), "  /s2  ".into(), "".into()],
                local_api_read: true,
                local_api_write: true,
            },
        )
        .unwrap();

        let loaded = load_agent_config(&conn).unwrap();
        assert!(loaded.enabled);
        assert_eq!(loaded.agent_type, "pi");
        assert_eq!(loaded.binary.as_deref(), Some("C:/pi.cmd"));
        assert_eq!(loaded.skills, vec!["/s1", "/s2"]);
        assert_eq!(loaded.timeout_seconds, 120);
        assert_eq!(loaded.max_concurrency, 4);
        assert!(loaded.local_api_read);
        assert!(loaded.local_api_write);
        assert_eq!(
            loaded.effective_internal_local_api_mode(),
            relwatch_ipc::LocalApiMode::ReadWrite
        );

        // 关闭只读反查时，安全写开关自动归一为 false
        save_agent_config(
            &mut conn,
            &AgentConfig {
                local_api_read: false,
                local_api_write: true,
                ..loaded
            },
        )
        .unwrap();
        let normalized = load_agent_config(&conn).unwrap();
        assert!(!normalized.local_api_read);
        assert!(!normalized.local_api_write);
        assert_eq!(
            normalized.effective_internal_local_api_mode(),
            relwatch_ipc::LocalApiMode::Off
        );
    }

    #[test]
    fn run_lifecycle_pending_running_finished() {
        let conn = init_memory_db().unwrap();
        let entities = vec![
            AgentEntityRef { kind: "source".into(), id: 1 },
            AgentEntityRef { kind: "release".into(), id: 42 },
        ];
        let run_id = create_run(&conn, &NewRun { session_key: "ws-abc", skill_path: Some("/tmp/my-skill"), entities: &entities, instruction: "帮我总结", model: None, session_path: None, files: None })
        .unwrap();

        let run = get_run(&conn, run_id).unwrap().unwrap();
        assert_eq!(run.status, "pending");
        assert_eq!(run.session_key, "ws-abc");
        assert_eq!(run.skill_path.as_deref(), Some("/tmp/my-skill"));
        assert_eq!(run.instruction, "帮我总结");
        assert!(run.files.is_none(), "未带附件时 files 为 None");
        let parsed: Vec<AgentEntityRef> = serde_json::from_str(&run.entities).unwrap();
        assert_eq!(parsed, entities);

        mark_run_started(&conn, run_id).unwrap();
        assert_eq!(get_run(&conn, run_id).unwrap().unwrap().status, "running");

        set_run_session_path(&conn, run_id, "C:/data/agent-sessions/ws-abc.jsonl").unwrap();
        finish_run(&conn, run_id, "success", Some(0), Some("out"), Some("err"), None).unwrap();
        let done = get_run(&conn, run_id).unwrap().unwrap();
        assert_eq!(done.status, "success");
        assert_eq!(done.exit_code, Some(0));
        assert_eq!(done.session_path.as_deref(), Some("C:/data/agent-sessions/ws-abc.jsonl"));
        assert!(done.finished_at.is_some());

        // 同一会话第二次提交 → 倒序列表 + 会话路径可继续
        let run2 = create_run(&conn, &NewRun { session_key: "ws-abc", skill_path: None, entities: &[], instruction: "继续", model: Some("C:/data/agent-sessions/ws-abc.jsonl"), session_path: None, files: None })
        .unwrap();
        let runs = list_runs(&conn, "ws-abc", 10).unwrap();
        assert_eq!(runs.len(), 2);
        assert_eq!(runs[0].id, run2);
        assert_eq!(runs[1].id, run_id);
        assert_eq!(list_runs(&conn, "ws-abc", 1).unwrap().len(), 1);
        // 其他会话不可见
        assert!(list_runs(&conn, "ws-other", 10).unwrap().is_empty());

        // 会话路径：取最近一次
        assert_eq!(
            get_session_path(&conn, "ws-abc").unwrap().as_deref(),
            Some("C:/data/agent-sessions/ws-abc.jsonl")
        );
        assert!(get_session_path(&conn, "ws-none").unwrap().is_none());
    }

    #[test]
    fn run_persists_local_file_attachments() {
        // 本地文件附件独立于 entities（应用内实体）存储，并随摘要回传供重试/历史还原
        let conn = init_memory_db().unwrap();
        let files_json = serde_json::to_string(&vec!["C:/logs/app.log", "C:/img/shot.png"]).unwrap();
        let run_id = create_run(&conn, &NewRun { session_key: "ws-files", skill_path: None, entities: &[], instruction: "看看这个日志", model: None, session_path: None, files: Some(&files_json) })
        .unwrap();

        let run = get_run(&conn, run_id).unwrap().unwrap();
        assert_eq!(run.files.as_deref(), Some(files_json.as_str()));
        let parsed: Vec<String> = serde_json::from_str(run.files.as_deref().unwrap()).unwrap();
        assert_eq!(parsed, vec!["C:/logs/app.log", "C:/img/shot.png"]);
        // 摘要同样带 files（历史面板/重试还原用）
        let summaries = list_run_summaries(&conn, "ws-files", 10).unwrap();
        assert_eq!(summaries[0].files.as_deref(), Some(files_json.as_str()));
    }

    #[test]
    fn active_runs_for_session_lists_all_active_ids() {
        // 按状态直接查询：不依赖 LIMIT，活跃 run 无论多少条都不漏
        let conn = init_memory_db().unwrap();
        assert!(active_runs_for_session(&conn, "ws-a").unwrap().is_empty());

        let r1 = create_run(&conn, &NewRun { session_key: "ws-a", skill_path: None, entities: &[], instruction: "A1", model: None, session_path: None, files: None }).unwrap();
        let r2 = create_run(&conn, &NewRun { session_key: "ws-a", skill_path: None, entities: &[], instruction: "A2", model: None, session_path: None, files: None }).unwrap();
        let other = create_run(&conn, &NewRun { session_key: "ws-b", skill_path: None, entities: &[], instruction: "B", model: None, session_path: None, files: None }).unwrap();
        mark_run_started(&conn, r1).unwrap();

        // 升序返回（创建顺序 = 执行顺序）
        assert_eq!(active_runs_for_session(&conn, "ws-a").unwrap(), vec![r1, r2]);
        assert_eq!(active_runs_for_session(&conn, "ws-b").unwrap(), vec![other]);

        // r1 结束后只剩 r2 —— 与 active_run_count_for_session 口径一致
        finish_run(&conn, r1, "success", Some(0), Some(""), None, None).unwrap();
        assert_eq!(active_runs_for_session(&conn, "ws-a").unwrap(), vec![r2]);
        assert_eq!(active_run_count_for_session(&conn, "ws-a").unwrap(), 1);

        // 全部结束 → 空
        finish_run(&conn, r2, "cancelled", None, None, None, None).unwrap();
        assert!(active_runs_for_session(&conn, "ws-a").unwrap().is_empty());
    }

    #[test]
    fn max_concurrency_clamped_on_save_and_load() {
        let mut conn = init_memory_db().unwrap();
        let mut cfg = load_agent_config(&conn).unwrap();

        cfg.max_concurrency = 0;
        save_agent_config(&mut conn, &cfg).unwrap();
        assert_eq!(load_agent_config(&conn).unwrap().max_concurrency, 1);

        cfg.max_concurrency = 999;
        save_agent_config(&mut conn, &cfg).unwrap();
        assert_eq!(
            load_agent_config(&conn).unwrap().max_concurrency,
            MAX_AGENT_CONCURRENCY
        );

        set_setting(&conn, KEY_AGENT_MAX_CONCURRENCY, "-5").unwrap();
        assert_eq!(load_agent_config(&conn).unwrap().max_concurrency, 1);
    }

    #[test]
    fn timeout_seconds_clamped_on_save_and_load() {
        let mut conn = init_memory_db().unwrap();
        let mut cfg = load_agent_config(&conn).unwrap();

        cfg.timeout_seconds = 1;
        save_agent_config(&mut conn, &cfg).unwrap();
        assert_eq!(
            load_agent_config(&conn).unwrap().timeout_seconds,
            MIN_AGENT_TIMEOUT_SECONDS
        );

        cfg.timeout_seconds = 99999;
        save_agent_config(&mut conn, &cfg).unwrap();
        assert_eq!(
            load_agent_config(&conn).unwrap().timeout_seconds,
            MAX_AGENT_TIMEOUT_SECONDS
        );

        set_setting(&conn, KEY_AGENT_TIMEOUT_SECONDS, "0").unwrap();
        assert_eq!(
            load_agent_config(&conn).unwrap().timeout_seconds,
            MIN_AGENT_TIMEOUT_SECONDS
        );
    }

    #[test]
    fn queue_status_exposes_concurrency_limit() {
        let mut conn = init_memory_db().unwrap();
        let mut cfg = load_agent_config(&conn).unwrap();
        cfg.max_concurrency = 3;
        save_agent_config(&mut conn, &cfg).unwrap();

        let ra = create_run(&conn, &NewRun { session_key: "ws-a", skill_path: None, entities: &[], instruction: "A", model: None, session_path: None, files: None }).unwrap();
        mark_run_started(&conn, ra).unwrap();
        let rb = create_run(&conn, &NewRun { session_key: "ws-b", skill_path: None, entities: &[], instruction: "B", model: None, session_path: None, files: None }).unwrap();
        mark_run_started(&conn, rb).unwrap();

        let st = agent_queue_status(&conn, "ws-a").unwrap();
        assert_eq!(st.max_concurrency, 3);
        assert_eq!(st.running_count, 2);
        // 另一个会话在跑（other_running），但上限未满 → 本会话不必排队
        assert!(st.other_running);
    }

    #[test]
    fn queue_status_reports_position_and_other_running() {
        let conn = init_memory_db().unwrap();
        // 空：无 pending
        let st = agent_queue_status(&conn, "ws-a").unwrap();
        assert_eq!(st.position, None);
        assert!(!st.other_running);
        assert!(st.running_sessions.is_empty());
        assert_eq!(st.running_count, 0);

        // 会话 A 先建 run（running），会话 B 建 pending → B 队列位置 2、other_running
        let ra = create_run(&conn, &NewRun { session_key: "ws-a", skill_path: None, entities: &[], instruction: "任务A", model: None, session_path: None, files: None }).unwrap();
        mark_run_started(&conn, ra).unwrap();
        let rb = create_run(&conn, &NewRun { session_key: "ws-b", skill_path: None, entities: &[], instruction: "任务B", model: None, session_path: None, files: None }).unwrap();
        let st = agent_queue_status(&conn, "ws-b").unwrap();
        assert_eq!(st.position, Some(2));
        assert!(st.other_running);
        assert_eq!(st.running_sessions, vec!["ws-a"]);
        assert_eq!(st.running_count, 1);

        // A 自己视角：无其他会话 running
        let st = agent_queue_status(&conn, "ws-a").unwrap();
        assert!(!st.other_running);
        assert!(st.running_sessions.is_empty());

        // 第三个会话 pending：位置 3
        let _rc = create_run(&conn, &NewRun { session_key: "ws-c", skill_path: None, entities: &[], instruction: "任务C", model: None, session_path: None, files: None }).unwrap();
        let st = agent_queue_status(&conn, "ws-c").unwrap();
        assert_eq!(st.position, Some(3));

        // A 结束、B 开始执行 → B 无 pending（position None）；C 位置 2、other_running
        finish_run(&conn, ra, "success", Some(0), Some(""), None, None).unwrap();
        mark_run_started(&conn, rb).unwrap();
        let st = agent_queue_status(&conn, "ws-b").unwrap();
        assert_eq!(st.position, None);
        assert!(!st.other_running);
        let st = agent_queue_status(&conn, "ws-c").unwrap();
        assert_eq!(st.position, Some(2));
        assert!(st.other_running);
        assert_eq!(st.running_sessions, vec!["ws-b"]);

        // 本会话自己的 pending 不算 other_running
        let st = agent_queue_status(&conn, "ws-c").unwrap();
        assert_eq!(st.running_sessions, vec!["ws-b"]);
        // 无 pending 的会话：position None
        let st = agent_queue_status(&conn, "ws-none").unwrap();
        assert_eq!(st.position, None);
    }

    #[test]
    fn queue_lists_active_runs_in_execution_order() {
        let conn = init_memory_db().unwrap();
        assert!(agent_queue(&conn).unwrap().is_empty());

        // A 先建 run（running 占用执行位），B、C 排队（pending）
        let ra = create_run(&conn, &NewRun { session_key: "ws-a", skill_path: None, entities: &[], instruction: "A", model: None, session_path: None, files: None }).unwrap();
        mark_run_started(&conn, ra).unwrap();
        let rb = create_run(&conn, &NewRun { session_key: "ws-b", skill_path: None, entities: &[], instruction: "B", model: None, session_path: None, files: None }).unwrap();
        let rc = create_run(&conn, &NewRun { session_key: "ws-c", skill_path: None, entities: &[], instruction: "C", model: None, session_path: None, files: None }).unwrap();

        let q = agent_queue(&conn).unwrap();
        assert_eq!(q.len(), 3);
        assert_eq!(q[0].run_id, ra);
        assert_eq!(q[0].status, "running");
        assert_eq!(q[0].position, 1);
        assert_eq!(q[1].run_id, rb);
        assert_eq!(q[1].status, "pending");
        assert_eq!(q[1].position, 2);
        assert_eq!(q[2].run_id, rc);
        assert_eq!(q[2].position, 3);

        // A 结束、B 开始执行 → 队列只剩 B/C，B 位置 1
        finish_run(&conn, ra, "success", Some(0), Some(""), None, None).unwrap();
        mark_run_started(&conn, rb).unwrap();
        let q = agent_queue(&conn).unwrap();
        assert_eq!(q.len(), 2);
        assert_eq!(q[0].run_id, rb);
        assert_eq!(q[0].position, 1);
        assert_eq!(q[1].run_id, rc);
        assert_eq!(q[1].position, 2);
    }

    #[test]
    fn active_run_count_guards_per_session() {
        let conn = init_memory_db().unwrap();
        assert_eq!(active_run_count_for_session(&conn, "ws-a").unwrap(), 0);
        let ra = create_run(&conn, &NewRun { session_key: "ws-a", skill_path: None, entities: &[], instruction: "A", model: None, session_path: None, files: None }).unwrap();
        assert_eq!(active_run_count_for_session(&conn, "ws-a").unwrap(), 1);
        // 其他会话不受影响
        assert_eq!(active_run_count_for_session(&conn, "ws-b").unwrap(), 0);
        // 排队中的同会话第二个 run 也计数
        let _ra2 = create_run(&conn, &NewRun { session_key: "ws-a", skill_path: None, entities: &[], instruction: "A2", model: None, session_path: None, files: None }).unwrap();
        assert_eq!(active_run_count_for_session(&conn, "ws-a").unwrap(), 2);
        // 结束（终态）后不再计数
        finish_run(&conn, ra, "success", Some(0), Some(""), None, None).unwrap();
        assert_eq!(active_run_count_for_session(&conn, "ws-a").unwrap(), 1);
    }

    #[test]
    fn latest_run_digests_picks_newest_per_session() {
        let conn = init_memory_db().unwrap();
        assert!(latest_run_digests(&conn).unwrap().is_empty());

        let a1 = create_run(&conn, &NewRun { session_key: "ws-a", skill_path: None, entities: &[], instruction: "A1", model: None, session_path: None, files: None }).unwrap();
        create_run(&conn, &NewRun { session_key: "ws-b", skill_path: None, entities: &[], instruction: "B1", model: None, session_path: None, files: None }).unwrap();
        let a2 = create_run(&conn, &NewRun { session_key: "ws-a", skill_path: None, entities: &[], instruction: "A2", model: None, session_path: None, files: None }).unwrap();
        mark_run_started(&conn, a2).unwrap();

        let digests = latest_run_digests(&conn).unwrap();
        assert_eq!(digests.len(), 2);
        let a = digests.get("ws-a").expect("ws-a");
        // 最新一条（a2）而非首条（a1）
        assert_eq!(a.last_status.as_deref(), Some("running"));
        assert_eq!(a.run_count, 2);
        let b = digests.get("ws-b").expect("ws-b");
        assert_eq!(b.last_status.as_deref(), Some("pending"));
        assert_eq!(b.run_count, 1);
        assert!(b.last_created_at.is_some());

        // 状态变化反映到摘要
        finish_run(&conn, a2, "success", Some(0), Some("out"), None, None).unwrap();
        finish_run(&conn, a1, "failed", None, None, None, Some("err.agent.boom")).unwrap();
        let digests = latest_run_digests(&conn).unwrap();
        assert_eq!(digests["ws-a"].last_status.as_deref(), Some("success"));
    }

    #[test]
    fn run_serializes_for_specta() {
        let conn = init_memory_db().unwrap();
        let run_id = create_run(&conn, &NewRun { session_key: "ws-x", skill_path: Some("/s"), entities: &[], instruction: "指令", model: None, session_path: None, files: None }).unwrap();
        let run = get_run(&conn, run_id).unwrap().unwrap();
        let v = serde_json::to_value(&run).unwrap();
        assert_eq!(v["status"], "pending");
        assert_eq!(v["session_key"], "ws-x");
        assert_eq!(v["instruction"], "指令");
    }

    #[test]
    fn batch_active_and_delete_runs_for_sessions() {
        let conn = init_memory_db().unwrap();
        let r1 = create_run(&conn, &NewRun { session_key: "s1", skill_path: None, entities: &[], instruction: "a", model: None, session_path: None, files: None }).unwrap();
        let r2 = create_run(&conn, &NewRun { session_key: "s2", skill_path: None, entities: &[], instruction: "b", model: None, session_path: None, files: None }).unwrap();
        let r3 = create_run(&conn, &NewRun { session_key: "s3", skill_path: None, entities: &[], instruction: "c", model: None, session_path: None, files: None }).unwrap();
        mark_run_started(&conn, r2).unwrap();
        finish_run(&conn, r3, "success", Some(0), None, None, None).unwrap();

        let keys = vec!["s1".to_string(), "s2".to_string()];
        assert_eq!(batch_active_runs_for_sessions(&conn, &keys).unwrap(), vec![r1, r2]);

        let deleted = batch_delete_runs_for_sessions(&conn, &keys).unwrap();
        assert_eq!(deleted, 2);
        assert!(list_runs(&conn, "s1", 10).unwrap().is_empty());
        assert!(list_runs(&conn, "s2", 10).unwrap().is_empty());
        assert_eq!(list_runs(&conn, "s3", 10).unwrap().len(), 1);
    }

    #[test]
    fn latest_run_digests_preserves_automation_origin_after_manual_followup() {
        let conn = init_memory_db().unwrap();
        let auto_run = create_run(
            &conn,
            &NewRun {
                session_key: "auto-1",
                skill_path: None,
                entities: &[],
                instruction: "auto summarize",
                model: None,
                session_path: None,
                files: None,
            },
        )
        .unwrap();
        mark_run_as_automation(&conn, auto_run, 42, Some("[YT] Video")).unwrap();
        finish_run(&conn, auto_run, "success", Some(0), Some("ok"), None, None).unwrap();

        let followup = create_run(
            &conn,
            &NewRun {
                session_key: "auto-1",
                skill_path: None,
                entities: &[],
                instruction: "user follow-up",
                model: None,
                session_path: None,
                files: None,
            },
        )
        .unwrap();
        mark_run_started(&conn, followup).unwrap();

        let manual = create_run(
            &conn,
            &NewRun {
                session_key: "ws-manual",
                skill_path: None,
                entities: &[],
                instruction: "manual chat",
                model: None,
                session_path: None,
                files: None,
            },
        )
        .unwrap();
        finish_run(&conn, manual, "success", Some(0), Some("ok"), None, None).unwrap();

        let digests = latest_run_digests(&conn).unwrap();
        let auto_digest = digests.get("auto-1").expect("auto-1");
        assert_eq!(auto_digest.origin, "automation");
        assert_eq!(auto_digest.automation_rule_id, Some(42));
        assert_eq!(auto_digest.session_title.as_deref(), Some("[YT] Video"));
        assert_eq!(auto_digest.last_status.as_deref(), Some("running"));
        assert_eq!(auto_digest.run_count, 2);

        let manual_digest = digests.get("ws-manual").expect("ws-manual");
        assert_eq!(manual_digest.origin, "manual");
        assert_eq!(manual_digest.automation_rule_id, None);
        assert_eq!(manual_digest.session_title, None);
    }
}
