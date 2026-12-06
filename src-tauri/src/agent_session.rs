//! pi 会话 JSONL 解析 —— Agent 工作区聊天渲染的数据源。
//!
//! 工作区采用 RPC 常驻进程模型（`pi --mode rpc`，见 agent_rpc.rs），每次提交向
//! 常驻进程发 `prompt` 命令，pi 把完整对话（user / assistant / toolResult /
//! bashExecution 等）逐行 append 到会话文件（`pi --session <file>` 语义）。
//! 本模块把该 JSONL 解析为前端可渲染的结构化消息流（树结构取当前 leaf 路径）。
//! 格式依据 pi 官方文档 `docs/session-format.md`（v3：id/parentId 树形）。

use serde::{Deserialize, Serialize};
use specta::Type;
use std::path::Path;

use crate::agent_context;

/// 一条消息中的内容块（前端按 kind 渲染）。
#[derive(Debug, Clone, Serialize, Deserialize, Type, PartialEq)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum AgentChatBlock {
    /// 普通文本（用户提问 / 助手回复 / 自定义消息）。
    Text { text: String },
    /// 思考过程（assistant thinking 块，默认折叠展示）。
    Thinking { text: String },
    /// 工具调用（assistant toolCall 块，默认折叠展示参数）。
    ToolCall { id: String, name: String, args: String },
    /// 工具结果（toolResult 消息，默认折叠展示输出）。
    ToolResult {
        id: String,
        tool_name: String,
        text: String,
        is_error: bool,
    },
    /// pi 的 bash 执行消息（命令 + 输出 + 退出码）。
    Bash {
        command: String,
        output: String,
        exit_code: Option<i64>,
        truncated: bool,
    },
}

/// 一条聊天消息（时间正序，树取当前 leaf 路径）。
#[derive(Debug, Clone, Serialize, Deserialize, Type, PartialEq)]
pub struct AgentChatMessage {
    /// pi 原样透传的 role（user / assistant / toolResult / bashExecution / custom 等）。
    pub role: String,
    pub blocks: Vec<AgentChatBlock>,
    /// ISO 时间戳（entry 级别，非 message 内嵌）。
    pub timestamp: String,
    /// 生成该消息的模型（仅 assistant）。
    pub model: Option<String>,
    /// 与本次提交 run 的直连 id（仅 user 消息；由 list_agent_messages 按序对位填充，
    /// 前端据此把失败备注 / 重试入口精确挂到对应气泡，替代 60 秒时间窗猜测）。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub run_id: Option<i64>,
}

/// 解析会话文件。文件为空 → 空列表；读取失败 → Err（文件是否存在由调用方判断）。
pub fn parse_session_file(path: &Path) -> Result<Vec<AgentChatMessage>, String> {
    let content = std::fs::read_to_string(path)
        .map_err(|e| format!("err.agent.read_session|{}", e))?;
    parse_session_jsonl(&content)
}

/// 解析会话 JSONL 文本（公开以便单测）。损坏/半行容忍：解析失败的行跳过，
/// 下轮轮询读到完整行后自然补齐（pi 整行 append，读取瞬间可能截半）。
pub fn parse_session_jsonl(content: &str) -> Result<Vec<AgentChatMessage>, String> {
    // pi v3 的树由**所有**带 id 的条目串联：除首行 `type:"session"` 外，
    // model_change / thinking_level_change / compaction / context_edit / usage /
    // label / custom 都带 id+parentId 且站在消息链中间。若只为 message 建索引，
    // 回溯一旦撞上这些条目就断层——切模型或压缩之后的历史会在界面上整段消失。
    let mut parent_by_id: std::collections::HashMap<String, Option<String>> =
        std::collections::HashMap::new();
    // 只有 message 条目进消息表：其余条目是树节点而非可见消息。
    let mut message_by_id: std::collections::HashMap<String, AgentChatMessage> =
        std::collections::HashMap::new();
    let mut last_id: Option<String> = None;
    for line in content.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        let value: serde_json::Value = match serde_json::from_str(trimmed) {
            Ok(v) => v,
            Err(_) => continue, // 半行写入 / 未知扩展行，容忍
        };
        let Some(id) = value.get("id").and_then(|x| x.as_str()) else {
            continue; // 无 id 的条目不属于树
        };
        if id.is_empty() {
            continue;
        }
        let is_message = value.get("type").and_then(|t| t.as_str()) == Some("message");
        // 树节点判定：消息条目（容忍老格式缺 parentId 键）或显式带 parentId 键的条目。
        // 首行 session header 自带 id（会话 UUID）却无 parentId 键；若拿它当 leaf，
        // 回溯第一步就中断，整份历史会解析成空列表。
        if !is_message && value.get("parentId").is_none() {
            continue;
        }
        let parent = value
            .get("parentId")
            .and_then(|x| x.as_str())
            .map(|s| s.to_string());
        // 重复 id 时保留首次出现的定义（与旧实现 or_insert 语义一致）
        parent_by_id.entry(id.to_string()).or_insert(parent);
        if is_message {
            let timestamp = value
                .get("timestamp")
                .and_then(|x| x.as_str())
                .unwrap_or("")
                .to_string();
            let msg = value.get("message").cloned().unwrap_or(serde_json::Value::Null);
            message_by_id
                .entry(id.to_string())
                .or_insert_with(|| convert_message(&msg, &timestamp));
        }
        // leaf = 文件最后一条树节点（带 id 且属于树），可能是非 message（如末尾刚切完模型）
        last_id = Some(id.to_string());
    }

    let mut chain: Vec<AgentChatMessage> = Vec::new();
    let mut cur = last_id;
    let mut visited: std::collections::HashSet<String> = std::collections::HashSet::new();
    let max_depth = parent_by_id.len().max(1) * 2 + 1000;
    let mut depth = 0usize;
    while let Some(c) = cur {
        if !visited.insert(c.clone()) || depth >= max_depth {
            break;
        }
        depth += 1;
        if let Some(msg) = message_by_id.get(&c) {
            chain.push(msg.clone());
        }
        cur = match parent_by_id.get(&c) {
            Some(parent) => parent.clone(),
            None => break,
        };
    }
    chain.reverse();
    Ok(chain)
}

fn convert_message(msg: &serde_json::Value, timestamp: &str) -> AgentChatMessage {
    let role = msg
        .get("role")
        .and_then(|r| r.as_str())
        .unwrap_or("")
        .to_string();
    let model = msg
        .get("model")
        .and_then(|m| m.as_str())
        .map(|s| s.to_string());
    let blocks = match role.as_str() {
        "user" => convert_user_blocks(msg),
        "assistant" => convert_assistant_blocks(msg),
        "toolResult" => convert_tool_result_blocks(msg),
        "bashExecution" => convert_bash_block(msg),
        _ => convert_generic_blocks(msg),
    };
    AgentChatMessage {
        role,
        blocks,
        timestamp: timestamp.to_string(),
        model,
        run_id: None,
    }
}

/// user 消息：content 为字符串或块数组。
fn convert_user_blocks(msg: &serde_json::Value) -> Vec<AgentChatBlock> {
    let content = &msg["content"];
    match content {
        serde_json::Value::String(s) => vec![AgentChatBlock::Text { text: s.clone() }],
        serde_json::Value::Array(items) => items
            .iter()
            .filter_map(|b| match b.get("type").and_then(|t| t.as_str()) {
                Some("text") => b
                    .get("text")
                    .and_then(|t| t.as_str())
                    .map(|t| AgentChatBlock::Text { text: t.to_string() }),
                _ => None, // image 等暂不渲染
            })
            .collect(),
        _ => vec![],
    }
}

/// assistant 消息：content 为 text / thinking / toolCall 块数组。
fn convert_assistant_blocks(msg: &serde_json::Value) -> Vec<AgentChatBlock> {
    let content = &msg["content"];
    let items = match content {
        serde_json::Value::Array(items) => items,
        _ => return vec![],
    };
    let mut blocks = Vec::new();
    for b in items {
        match b.get("type").and_then(|t| t.as_str()) {
            Some("text") => {
                if let Some(t) = b.get("text").and_then(|t| t.as_str()) {
                    blocks.push(AgentChatBlock::Text { text: t.to_string() });
                }
            }
            Some("thinking") => {
                if let Some(t) = b.get("thinking").and_then(|t| t.as_str()) {
                    blocks.push(AgentChatBlock::Thinking { text: t.to_string() });
                }
            }
            Some("toolCall") => {
                let id = b.get("id").and_then(|x| x.as_str()).unwrap_or("").to_string();
                let name = b.get("name").and_then(|x| x.as_str()).unwrap_or("").to_string();
                let args = b
                    .get("arguments")
                    .map(|a| serde_json::to_string(a).unwrap_or_default())
                    .unwrap_or_default();
                blocks.push(AgentChatBlock::ToolCall { id, name, args });
            }
            _ => {}
        }
    }
    blocks
}

/// toolResult 消息：content 文本块拼接为一条结果。
fn convert_tool_result_blocks(msg: &serde_json::Value) -> Vec<AgentChatBlock> {
    let id = msg
        .get("toolCallId")
        .and_then(|x| x.as_str())
        .unwrap_or("")
        .to_string();
    let tool_name = msg
        .get("toolName")
        .and_then(|x| x.as_str())
        .unwrap_or("")
        .to_string();
    let text = collect_text(&msg["content"]);
    let is_error = msg
        .get("isError")
        .and_then(|x| x.as_bool())
        .unwrap_or(false);
    vec![AgentChatBlock::ToolResult {
        id,
        tool_name,
        text,
        is_error,
    }]
}

/// bashExecution 消息（pi 的 shell 工具执行记录）。
fn convert_bash_block(msg: &serde_json::Value) -> Vec<AgentChatBlock> {
    let command = msg
        .get("command")
        .and_then(|x| x.as_str())
        .unwrap_or("")
        .to_string();
    let output = msg
        .get("output")
        .and_then(|x| x.as_str())
        .unwrap_or("")
        .to_string();
    let exit_code = msg.get("exitCode").and_then(|x| x.as_i64());
    let truncated = msg
        .get("truncated")
        .and_then(|x| x.as_bool())
        .unwrap_or(false);
    vec![AgentChatBlock::Bash {
        command,
        output,
        exit_code,
        truncated,
    }]
}

/// 其他消息（custom / compactionSummary / branchSummary 等）：文本化展示。
fn convert_generic_blocks(msg: &serde_json::Value) -> Vec<AgentChatBlock> {
    match &msg["content"] {
        serde_json::Value::String(s) => vec![AgentChatBlock::Text { text: s.clone() }],
        serde_json::Value::Array(_) => {
            let text = collect_text(&msg["content"]);
            if text.is_empty() {
                vec![]
            } else {
                vec![AgentChatBlock::Text { text }]
            }
        }
        _ => vec![],
    }
}

// ---- 会话标题重建（磁盘发现：localStorage 索引丢失后从文件重建）----

/// 标题取首条用户指令的字符上限（与前端 `SessionMeta.title` 的 40 字截断对齐）。
pub const SESSION_TITLE_MAX_CHARS: usize = 40;

/// 首条 user 消息位于文件开头（紧随 `type:session` 行之后），无需读全文件；
/// 会话文件可能累积到数 MB，逐会话全量读取会让会话列表启动变慢。
const TITLE_SCAN_BYTES: u64 = 64 * 1024;

/// 从会话文件重建标题（取首条 user 消息中的用户真实指令）。
///
/// 会话索引（localStorage）落在 WebView2 缓存目录树中，清缓存即失联；而会话文件
/// 在 Roaming 数据目录里完好无损。本函数是「磁盘发现」的语义来源：文件即索引，
/// 标题从内容重建，不依赖任何外部索引。
///
/// 文件不存在 / 无法读取 / 无 user 消息 → None（调用方用占位标题兜底）。
pub fn session_title_from_file(path: &Path) -> Option<String> {
    use std::io::Read;
    let file = std::fs::File::open(path).ok()?;
    let mut buf = Vec::new();
    // 只取头部：读取失败或提前 EOF 时按已读到的内容继续（首条 user 消息通常在前几行）
    let _ = (&file).take(TITLE_SCAN_BYTES).read_to_end(&mut buf);
    let text = String::from_utf8_lossy(&buf);
    // 截断到最后一个换行，丢弃可能截半的末行
    let head = match text.rfind('\n') {
        Some(i) => &text[..i],
        None => text.as_ref(),
    };
    session_title_from_jsonl(head)
}

/// 从会话 JSONL 文本取首条 user 消息作为标题（公开以便单测）。
pub fn session_title_from_jsonl(content: &str) -> Option<String> {
    for line in content.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        let value: serde_json::Value = match serde_json::from_str(trimmed) {
            Ok(v) => v,
            Err(_) => continue, // 半行写入 / 未知扩展行，容忍
        };
        if value.get("type").and_then(|t| t.as_str()) != Some("message") {
            continue;
        }
        let msg = value.get("message")?;
        if msg.get("role").and_then(|r| r.as_str()) != Some("user") {
            continue;
        }
        let raw = user_message_text(msg);
        let instruction = extract_user_instruction(&strip_skill_block(&raw));
        let title: String = instruction.chars().take(SESSION_TITLE_MAX_CHARS).collect();
        if !title.trim().is_empty() {
            return Some(title);
        }
        // 首条 user 消息无文本（纯附件等）→ 继续找下一条
    }
    None
}

/// 剥离 pi 展开 Skill 时注入的 `<skill name=…>…</skill>` 全文块。
///
/// 与前端 `stripSkillBlock`（agentChatUtils.ts）同语义：不剥离的话，用了 Skill 的
/// 会话标题会变成 Skill 正文的前 40 字，而不是用户的真实指令。
fn strip_skill_block(text: &str) -> String {
    let start = match text.find("<skill") {
        Some(i) => i,
        None => return text.to_string(),
    };
    // 开标签结束位置；未闭合（异常内容）时原样返回
    let tag_end = match text[start..].find('>') {
        Some(i) => start + i + 1,
        None => return text.to_string(),
    };
    let rest = &text[tag_end..];
    match rest.find("</skill>") {
        Some(i) => {
            let after = rest[i + "</skill>".len()..].trim_start();
            format!("{}{}", &text[..start], after)
        }
        None => text.to_string(),
    }
}

/// user 消息的正文文本（content 为字符串或块数组，与 `convert_user_blocks` 同口径）。
fn user_message_text(msg: &serde_json::Value) -> String {
    match &msg["content"] {
        serde_json::Value::String(s) => s.clone(),
        serde_json::Value::Array(_) => collect_text(&msg["content"]),
        _ => String::new(),
    }
}

/// 取首轮模板 `<用户指令>…</用户指令>` 内的用户真实指令。
///
/// 首轮提交的 user 消息是完整任务模板（订阅说明 / 实体上下文 / 不可信数据声明），
/// 直接截前 40 字会得到模板脚手架；无标签（旧格式 / 多轮精简消息）时整段返回。
fn extract_user_instruction(text: &str) -> String {
    const OPEN: &str = "<用户指令>";
    const CLOSE: &str = "</用户指令>";
    if let Some(s) = text.find(OPEN) {
        let from = s + OPEN.len();
        if let Some(rel) = text[from..].find(CLOSE) {
            return text[from..from + rel].trim().to_string();
        }
    }
    text.trim().to_string()
}

fn collect_text(content: &serde_json::Value) -> String {
    let items = match content {
        serde_json::Value::Array(items) => items,
        _ => return String::new(),
    };
    let mut out = String::new();
    for b in items {
        if b.get("type").and_then(|t| t.as_str()) == Some("text") {
            if let Some(t) = b.get("text").and_then(|t| t.as_str()) {
                if !out.is_empty() {
                    out.push('\n');
                }
                out.push_str(t);
            }
        }
    }
    out
}

// ---- 会话水位统计（上下文水位可见性）----

/// 会话文件的水位摘要 + pi 上报的实际词元/成本。
///
/// 「水位」有两套口径，别混用：`context_*` 是**当前上下文**（对齐 pi footer 的
/// `5.2% / 1.0M`），`total_chars` / `usage.*` 是**会话累计**（旧口径与计费口径）。
#[derive(Debug, Clone, Serialize, Deserialize, Type, PartialEq)]
pub struct AgentSessionUsage {
    /// 消息总条数（含 user / assistant / tool / bash / custom）。
    pub message_count: i64,
    /// 会话内全部文本字符数（text / thinking / toolResult / bash 输出）。
    pub total_chars: i64,
    /// 会话文件字节数（磁盘占用）。
    pub file_bytes: i64,
    /// 累计输入词元（assistant 消息 `usage.input` 之和）。
    pub input_tokens: i64,
    /// 累计输出词元（`usage.output`）。
    pub output_tokens: i64,
    /// 累计缓存读取词元（`usage.cacheRead`；命中缓存通常远便宜于重新输入）。
    pub cache_read_tokens: i64,
    /// 累计计费词元（`usage.totalTokens`）。
    pub total_tokens: i64,
    /// 累计成本，单位**百万分之一美元**（`usage.cost.total` × 1e6 取整）。
    /// Agent 会烧钱，用户零感知就无法评估性价比。
    ///
    /// 用整数而非 f64：LLM 单次成本常在 1e-5 美元量级，上千条消息累加后 f64 的
    /// 表示误差会在展示的小数位上显现；且 specta 把 f64 映射成 `number | null`
    /// （NaN/Inf 序列化为 null），前端得处处兜底。整数微元两者都规避。
    pub cost_micros: i64,
    /// 是否至少有一条 assistant 消息带 `usage` 字段。
    ///
    /// false 时上述词元/成本全为 0——**是「pi 没上报」而非「没消耗」**，前端应回落
    /// 到字符数估算，不能把 0 当真实成本展示（那会让「免费」的错觉更危险）。
    pub has_usage: bool,
    /// 当前上下文的词元数（对齐 pi footer 的 tokens）。
    ///
    /// 口径与累计字段完全不同：这里是**最后一次请求的 prompt + 本次输出**，加上
    /// 其后消息的 chars/4 估算——即「还剩多少上下文」；`total_tokens` 回答的是
    /// 「一共花了多少」。None = 未知：压缩后还没有新一轮模型响应，pi footer
    /// 此时也显示 `?`（旧 usage 反映的是压缩前的上下文）。
    pub context_tokens: Option<i64>,
    /// 当前模型的上下文窗口（pi models.json 的 `contextWindow`，如 1000000）。
    /// None = 查不到（不在 pi 模型目录里 / 目录读取失败）→ 前端不显示百分比。
    pub context_window: Option<i64>,
    /// `context_tokens` 是否为 chars/4 估算（会话里没有可信 usage 时的回落口径）。
    pub context_estimated: bool,
    /// pi 是否开启自动压缩（settings.json `compaction.enabled`，缺省 true），
    /// 对应 pi footer 水位后的 `(auto)` 标记。
    pub auto_compaction: bool,
}

impl AgentSessionUsage {
    /// 空会话（文件尚未创建）：全零且 `has_usage = false`。
    /// 前端据此不显示水位条——「没有数据」与「数据为零」是两回事。
    pub fn empty() -> Self {
        AgentSessionUsage {
            message_count: 0,
            total_chars: 0,
            file_bytes: 0,
            input_tokens: 0,
            output_tokens: 0,
            cache_read_tokens: 0,
            total_tokens: 0,
            cost_micros: 0,
            has_usage: false,
            context_tokens: None,
            context_window: None,
            context_estimated: false,
            // 空会话不展示水位条，该字段无意义；取 pi 的默认值（自动压缩开启）
            auto_compaction: true,
        }
    }
}

/// 统计会话文件的水位与实际消耗：读文件一次，行级累计。
///
/// 三路数据各有用途，不互相替代：
/// - `context_tokens` / `context_window`：**当前上下文水位**（还剩多少上下文），
///   与 pi footer 的 `5.2% / 1.0M` 同口径（见 agent_context）；
/// - `total_chars`：会话文本字符数（旧口径，保留给「pi 未上报用量」时的估算显示）；
/// - `usage.*`：pi 上报的词元与成本**累计**，用于**花了多少**（计费口径，
///   含缓存命中，无法由字符数推出）。
///
/// 坏行容忍（与 parse_session_jsonl 一致）；文件不存在 / 读取失败 → None。
pub fn session_usage(path: &Path) -> Option<AgentSessionUsage> {
    let content = std::fs::read_to_string(path).ok()?;
    let file_bytes = std::fs::metadata(path).map(|m| m.len() as i64).unwrap_or(0);
    let mut message_count: i64 = 0;
    let mut total_chars: i64 = 0;
    let usage = aggregate_usage(&content);
    for line in content.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        let value: serde_json::Value = match serde_json::from_str(trimmed) {
            Ok(v) => v,
            Err(_) => continue,
        };
        if value.get("type").and_then(|t| t.as_str()) != Some("message") {
            continue;
        }
        message_count += 1;
        if let Some(msg) = value.get("message") {
            accumulate_text(&msg["content"], &mut total_chars);
            if let Some(out) = msg.get("output").and_then(|o| o.as_str()) {
                total_chars += out.chars().count() as i64;
            }
        }
    }
    let waterline = agent_context::context_tokens(&content);
    // 窗口按会话最后使用的模型查 pi 模型目录：查不到时 percentage 无从谈起，
    // 前端退化为不显示百分比（而不是猜一个默认窗口）
    let context_window = match (&waterline.provider, &waterline.model_id) {
        (Some(provider), Some(model_id)) => agent_context::model_context_window(provider, model_id),
        _ => None,
    };
    Some(AgentSessionUsage {
        message_count,
        total_chars,
        file_bytes,
        input_tokens: usage.input,
        output_tokens: usage.output,
        cache_read_tokens: usage.cache_read,
        total_tokens: usage.total,
        cost_micros: usage.cost_micros,
        has_usage: usage.count > 0,
        context_tokens: waterline.tokens,
        context_window,
        context_estimated: waterline.estimated,
        auto_compaction: agent_context::auto_compaction_enabled(),
    })
}

/// 会话累计的词元与成本。
#[derive(Debug, Default, PartialEq)]
struct UsageTotals {
    input: i64,
    output: i64,
    cache_read: i64,
    total: i64,
    cost_micros: i64,
    /// 带 usage 字段的 assistant 消息条数（0 = pi 未上报）。
    count: i64,
}

/// 汇总会话中全部 assistant 消息的 `usage` 字段。
///
/// 只统计 assistant（pi 只在模型返回时上报 usage；user/tool 消息没有该字段）。
/// 逐字段做容错取值：缺失或类型异常按 0 处理，不让一条畸形 usage 让整段统计失效。
fn aggregate_usage(content: &str) -> UsageTotals {
    let mut out = UsageTotals::default();
    for line in content.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        let value: serde_json::Value = match serde_json::from_str(trimmed) {
            Ok(v) => v,
            Err(_) => continue,
        };
        if value.get("type").and_then(|t| t.as_str()) != Some("message") {
            continue;
        }
        let Some(msg) = value.get("message") else {
            continue;
        };
        if msg.get("role").and_then(|r| r.as_str()) != Some("assistant") {
            continue;
        }
        let Some(usage) = msg.get("usage") else {
            continue;
        };
        out.count += 1;
        out.input += json_i64(usage.get("input"));
        out.output += json_i64(usage.get("output"));
        out.cache_read += json_i64(usage.get("cacheRead"));
        out.total += json_i64(usage.get("totalTokens"));
        // cost 是嵌套对象（{ input, output, cacheRead, cacheWrite, total }）。
        // 转微元取整：f64 → i64 的 as 转换对 NaN/Inf 是饱和的（不 UB），
        // 异常值最多让这一条记成 0 或极值，不会污染其余消息的求和。
        if let Some(total) = usage.pointer("/cost/total").and_then(|v| v.as_f64()) {
            out.cost_micros += (total * 1e6).round() as i64;
        }
    }
    out
}

/// 取 JSON 中的整数（缺失 / 非数字 / 越界一律按 0，不因单条脏数据中断统计）。
fn json_i64(value: Option<&serde_json::Value>) -> i64 {
    value.and_then(|v| v.as_i64()).unwrap_or(0)
}

// ---- 会话导出（Markdown / JSON）----

/// 导出用的一条消息（结构与渲染解耦：导出只关心 role / 文本 / 时间 / 模型）。
/// 供 JSON 导出直接序列化，Markdown 导出走 `render_markdown`。
#[derive(Debug, Clone, Serialize, Deserialize, Type, PartialEq)]
pub struct AgentExportMessage {
    pub role: String,
    pub timestamp: String,
    pub model: Option<String>,
    pub text: String,
}

/// 把解析后的消息流摊平成导出结构（每类 block 各归一行，工具结果折叠为文本）。
pub fn export_messages(messages: &[AgentChatMessage]) -> Vec<AgentExportMessage> {
    messages
        .iter()
        .map(|m| AgentExportMessage {
            role: m.role.clone(),
            timestamp: m.timestamp.clone(),
            model: m.model.clone(),
            text: blocks_to_text(&m.blocks),
        })
        .collect()
}

/// 内容块 → 导出文本（思考/工具调用/工具结果/bash 都保留，便于复盘完整过程）。
fn blocks_to_text(blocks: &[AgentChatBlock]) -> String {
    let mut parts: Vec<String> = Vec::new();
    for b in blocks {
        match b {
            AgentChatBlock::Text { text } => parts.push(text.clone()),
            AgentChatBlock::Thinking { text } => {
                parts.push(format!("[思考] {}", text));
            }
            AgentChatBlock::ToolCall { name, args, .. } => {
                parts.push(format!("[调用工具] {} {}", name, args));
            }
            AgentChatBlock::ToolResult {
                tool_name,
                text,
                is_error,
                ..
            } => {
                let tag = if *is_error { "工具出错" } else { "工具结果" };
                parts.push(format!("[{}] {}\n{}", tag, tool_name, text));
            }
            AgentChatBlock::Bash {
                command,
                output,
                exit_code,
                ..
            } => {
                parts.push(format!(
                    "[bash] $ {}\nexit {:?}\n{}",
                    command,
                    exit_code.unwrap_or(-1),
                    output
                ));
            }
        }
    }
    parts.join("\n\n")
}

/// 渲染会话为 Markdown。
///
/// 结构：标题 + 元信息（导出时间 / 消息数 / 实际消耗）+ 逐条消息（角色 · 时间 · 模型）。
/// 工具调用与 bash 输出一并保留——导出的价值就在于能复盘 Agent 到底做了什么，
/// 只留对话正文会让「它为什么给出这个结论」无从追溯。
pub fn render_markdown(title: &str, messages: &[AgentExportMessage], usage: Option<&AgentSessionUsage>) -> String {
    let mut out = String::new();
    out.push_str(&format!("# {}\n\n", if title.trim().is_empty() { "Agent 会话" } else { title }));
    out.push_str(&format!("- 导出时间：{}\n", chrono::Local::now().format("%Y-%m-%d %H:%M:%S")));
    out.push_str(&format!("- 消息数：{}\n", messages.len()));
    if let Some(u) = usage {
        if u.has_usage {
            out.push_str(&format!(
                "- 词元消耗：输入 {} · 输出 {} · 缓存读取 {} · 合计 {}\n",
                u.input_tokens, u.output_tokens, u.cache_read_tokens, u.total_tokens
            ));
            // pi 未配置模型价格时 cost 全 0，写「成本：0.000000 USD」会误导为免费，跳过成本行
            if u.cost_micros > 0 {
                out.push_str(&format!("- 成本：{:.6} USD\n", u.cost_micros as f64 / 1e6));
            }
        }
    }
    out.push_str("\n---\n\n");
    for m in messages {
        out.push_str(&format!("### {} · {}\n\n", role_label(&m.role), m.timestamp));
        if let Some(model) = &m.model {
            out.push_str(&format!("> 模型：{}\n\n", model));
        }
        let text = m.text.trim();
        if text.is_empty() {
            out.push_str("_(无文本内容)_\n\n");
        } else {
            out.push_str(text);
            out.push_str("\n\n");
        }
    }
    out
}

/// 导出 Markdown 里的角色名（中文为主，导出物面向人读）。
fn role_label(role: &str) -> &'static str {
    match role {
        "user" => "用户",
        "assistant" => "助手",
        "toolResult" | "bash" | "bashExecution" => "工具",
        _ => "其他",
    }
}

/// 累计 text / thinking 块的字符数（字符串或块数组两种形态都处理）。
fn accumulate_text(value: &serde_json::Value, count: &mut i64) {
    match value {
        serde_json::Value::String(s) => *count += s.chars().count() as i64,
        serde_json::Value::Array(items) => {
            for b in items {
                if let Some(t) = b.get("text").and_then(|x| x.as_str()) {
                    *count += t.chars().count() as i64;
                }
                if let Some(t) = b.get("thinking").and_then(|x| x.as_str()) {
                    *count += t.chars().count() as i64;
                }
            }
        }
        _ => {}
    }
}

pub fn agent_sessions_dir() -> std::path::PathBuf {
    crate::db::init::app_data_dir().join("agent-sessions")
}

pub fn session_path_for_key(session_key: &str) -> std::path::PathBuf {
    agent_sessions_dir().join(format!("ws-{}.jsonl", session_key))
}

pub fn is_valid_session_key(key: &str) -> bool {
    // 不做 trim：首尾空白会原样进入文件名（`ws- abc .jsonl`），
    // 需要 trim 的调用方（如命令层收到的用户输入）自己先 trim。
    !key.is_empty()
        && key.chars().count() <= 128
        && key.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
}

/// 会话路径是否可安全交给 pi 读写：必须直接位于 agent-sessions 目录下、
/// 文件名为 `ws-<合法 session key>.jsonl`。
///
/// 字符串前缀比较挡不住 `..`（`<dir>/../../../x.jsonl` 依然命中前缀），
/// 故先按路径组件拒绝 `..`/`.`，再要求余下部分只能是单层合法文件名。
pub fn is_safe_session_path(path: &str) -> bool {
    if Path::new(path)
        .components()
        .any(|c| matches!(c, std::path::Component::ParentDir | std::path::Component::CurDir))
    {
        return false;
    }
    let dir = agent_sessions_dir();
    // Windows/macOS 文件系统默认大小写不敏感，比较前统一小写；
    // Linux 大小写敏感，降级比较会把不同目录当成同一个。
    let norm = |p: &Path| {
        let s = p.to_string_lossy().replace('\\', "/");
        if cfg!(any(windows, target_os = "macos")) {
            s.to_lowercase()
        } else {
            s
        }
    };
    let p = norm(Path::new(path));
    // 目录末尾的斜杠会让 strip_prefix 后多出一个 `/`，先削掉
    let d = norm(&dir);
    let d = d.trim_end_matches('/');
    let Some(rest) = p.strip_prefix(d).and_then(|r| r.strip_prefix('/')) else {
        return false;
    };
    // 只接受直接子文件，不接受子目录或空剩余（空剩余 = 目录本身）
    if rest.is_empty() || rest.contains('/') {
        return false;
    }
    session_key_from_path(Path::new(rest)).is_some_and(|k| is_valid_session_key(&k))
}

pub fn session_key_from_path(path: &Path) -> Option<String> {
    let name = path.file_name()?.to_string_lossy().to_string();
    let stem = name.strip_suffix(".jsonl")?;
    let key = stem.strip_prefix("ws-")?;
    if key.is_empty() {
        None
    } else {
        Some(key.to_string())
    }
}

pub fn millis_to_rfc3339(ms: i64) -> String {
    chrono::DateTime::from_timestamp_millis(ms)
        .map(|d| d.to_rfc3339())
        .unwrap_or_default()
}

pub fn rfc3339_to_millis(s: &str) -> Option<i64> {
    chrono::DateTime::parse_from_rfc3339(s)
        .ok()
        .map(|d| d.timestamp_millis())
}

pub fn align_run_ids(
    messages: &mut [AgentChatMessage],
    runs: &[crate::db::agent::AgentRunSummary],
) {
    let mut run_idx = 0usize;
    for m in messages.iter_mut() {
        if m.role != "user" {
            continue;
        }
        let msg_ms = rfc3339_to_millis(&m.timestamp).unwrap_or(0);
        while run_idx < runs.len() {
            let r = &runs[run_idx];
            let Some(start_ms) = r.started_at.as_deref().and_then(rfc3339_to_millis) else {
                // 从未启动的 run（排队后取消）没有可对齐的时间点，跳过
                run_idx += 1;
                continue;
            };
            if (msg_ms - start_ms).unsigned_abs() < 60_000 {
                m.run_id = Some(r.id);
                run_idx += 1;
                break;
            }
            if start_ms + 60_000 < msg_ms {
                // 这个 run 明显早于当前消息：它若对应某条消息，那条消息已在前面被处理过
                run_idx += 1;
                continue;
            }
            // run 晚于当前消息且超出窗口：当前消息没有对应 run，游标必须留着给后面的消息。
            // 若在这里继续推进，一条对不上的消息就会把其后所有消息的 run 归属一起吃掉
            // （会话里最早的 run 与消息时间不吻合时尤其明显）。
            break;
        }
    }
}

#[derive(Debug, Serialize, Deserialize, Clone, Type)]
pub struct AgentSessionInfo {
    pub session_key: String,
    pub title: String,
    pub session_path: String,
    pub updated_at: String,
    pub last_status: String,
    pub run_count: i64,
    pub origin: String,
    pub automation_rule_id: Option<i64>,
}

pub fn discover_disk_sessions(
    dir: &Path,
    digests: &std::collections::HashMap<String, crate::db::agent::SessionRunDigest>,
) -> Vec<AgentSessionInfo> {
    let entries = match std::fs::read_dir(dir) {
        Ok(e) => e,
        Err(_) => return Vec::new(),
    };
    let mut out = Vec::new();
    for entry in entries.flatten() {
        let path = entry.path();
        let Some(session_key) = session_key_from_path(&path) else {
            continue;
        };
        if !is_valid_session_key(&session_key) {
            continue;
        }
        let file_ms = entry
            .metadata()
            .ok()
            .and_then(|m| m.modified().ok())
            .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
            .map(|d| d.as_millis() as i64)
            .unwrap_or(0);
        let digest = digests.get(&session_key);
        let run_ms = digest
            .and_then(|d| d.last_created_at.as_deref())
            .and_then(rfc3339_to_millis)
            .unwrap_or(0);
        let title = digest
            .and_then(|d| d.session_title.as_deref())
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToOwned::to_owned)
            .or_else(|| session_title_from_file(&path))
            .unwrap_or_default();
        let origin = digest
            .map(|d| d.origin.as_str())
            .filter(|s| !s.is_empty())
            .unwrap_or("manual")
            .to_string();
        out.push(AgentSessionInfo {
            title,
            session_key,
            session_path: path.to_string_lossy().to_string(),
            updated_at: millis_to_rfc3339(file_ms.max(run_ms)),
            last_status: digest
                .and_then(|d| d.last_status.clone())
                .unwrap_or_default(),
            run_count: digest.map(|d| d.run_count).unwrap_or(0),
            origin,
            automation_rule_id: digest.and_then(|d| d.automation_rule_id),
        });
    }
    out.sort_by(|a, b| b.updated_at.cmp(&a.updated_at));
    out
}

pub fn remove_session_file_in(dir: &Path, session_key: &str) -> Result<(), std::io::Error> {
    let path = dir.join(format!("ws-{}.jsonl", session_key));
    if path.exists() {
        std::fs::remove_file(&path)?;
    }
    Ok(())
}

#[derive(Debug, Serialize, Deserialize, Clone, Type, PartialEq, Eq)]
pub struct PruneAgentSessionsResult {
    pub deleted: u32,
    pub failed: u32,
    pub failed_keys: Vec<String>,
}

pub fn partition_session_keys(session_keys: Vec<String>) -> (Vec<String>, Vec<String>) {
    let mut seen = std::collections::HashSet::with_capacity(session_keys.len());
    let mut valid_keys = Vec::with_capacity(session_keys.len());
    let mut invalid_keys = Vec::new();
    for key in session_keys {
        if !seen.insert(key.clone()) {
            continue;
        }
        if is_valid_session_key(&key) {
            valid_keys.push(key);
        } else {
            invalid_keys.push(key);
        }
    }
    (valid_keys, invalid_keys)
}

pub fn prune_session_files_and_db(
    conn: &mut rusqlite::Connection,
    sessions_dir: &Path,
    valid_keys: Vec<String>,
    mut failed_keys: Vec<String>,
) -> Result<PruneAgentSessionsResult, String> {
    let mut succeeded_keys = Vec::with_capacity(valid_keys.len());
    for key in valid_keys {
        if let Err(e) = remove_session_file_in(sessions_dir, &key) {
            log::warn!("failed to remove agent session file for {}: {}", key, e);
            failed_keys.push(key);
            continue;
        }
        succeeded_keys.push(key);
    }

    if !succeeded_keys.is_empty() {
        let tx = conn.transaction().map_err(|e| e.to_string())?;
        crate::db::agent::batch_delete_runs_for_sessions(&tx, &succeeded_keys)?;
        tx.commit().map_err(|e| e.to_string())?;
    }

    Ok(PruneAgentSessionsResult {
        deleted: succeeded_keys.len() as u32,
        failed: failed_keys.len() as u32,
        failed_keys,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn safe_session_path_accepts_only_direct_session_files() {
        let dir = agent_sessions_dir();
        let ok = dir.join("ws-abc-123.jsonl");
        assert!(
            is_safe_session_path(&ok.to_string_lossy()),
            "目录内的 ws-<key>.jsonl 应通过"
        );

        // 前缀比较能命中，但 `..` 会把实际路径抛出目录外
        let escape = dir.join("..").join("..").join("evil.jsonl");
        assert!(
            !is_safe_session_path(&escape.to_string_lossy()),
            "含 .. 的路径必须拒绝"
        );

        assert!(!is_safe_session_path(&dir.join("notes.jsonl").to_string_lossy()));
        assert!(!is_safe_session_path(&dir.join("ws-a b.jsonl").to_string_lossy()));
        // key 首尾空白不得靠 trim 蒙混过关
        assert!(!is_safe_session_path(&dir.join("ws- abc .jsonl").to_string_lossy()));
        assert!(!is_valid_session_key(" abc"));
        assert!(!is_valid_session_key("abc "));
        assert!(!is_safe_session_path(
            &dir.join("sub").join("ws-a.jsonl").to_string_lossy()
        ));
        assert!(
            !is_safe_session_path(&dir.to_string_lossy()),
            "目录本身不是会话文件"
        );
    }

    /// 构造一条 message entry 的 JSON 行（直接拼字符串便于测试）。
    fn entry(id: &str, parent: Option<&str>, message: serde_json::Value) -> String {
        let parent = match parent {
            Some(p) => format!("\"parentId\":\"{}\",", p),
            None => "\"parentId\":null,".to_string(),
        };
        format!(
            "{{\"type\":\"message\",\"id\":\"{}\",{}\"timestamp\":\"2025-01-01T00:00:00.000Z\",\"message\":{}}}",
            id,
            parent,
            message
        )
    }

    fn user_msg(text: &str) -> serde_json::Value {
        serde_json::json!({ "role": "user", "content": text })
    }

    fn assistant_msg(blocks: serde_json::Value) -> serde_json::Value {
        serde_json::json!({
            "role": "assistant",
            "content": blocks,
            "provider": "anthropic",
            "model": "claude-test",
            "stopReason": "stop"
        })
    }

    #[test]
    fn parses_linear_conversation() {
        let content = [
            r#"{"type":"session","version":3,"id":"u1","timestamp":"2025-01-01T00:00:00.000Z","cwd":"/work"}"#.to_string(),
            entry("a", None, user_msg("总结这个版本")),
            entry(
                "b",
                Some("a"),
                assistant_msg(serde_json::json!([
                    { "type": "thinking", "thinking": "先看实体" },
                    { "type": "text", "text": "好的，这是总结：" },
                    { "type": "toolCall", "id": "call_1", "name": "bash", "arguments": { "cmd": "ls" } }
                ])),
            ),
            entry(
                "c",
                Some("b"),
                serde_json::json!({
                    "role": "toolResult", "toolCallId": "call_1", "toolName": "bash",
                    "content": [{ "type": "text", "text": "src\n" }], "isError": false
                }),
            ),
            entry(
                "d",
                Some("c"),
                serde_json::json!({
                    "role": "bashExecution", "command": "ls", "output": "src\n",
                    "exitCode": 0, "cancelled": false, "truncated": false
                }),
            ),
        ]
        .join("\n");

        let messages = parse_session_jsonl(&content).unwrap();
        assert_eq!(messages.len(), 4);
        assert_eq!(messages[0].role, "user");
        assert_eq!(messages[0].blocks, vec![AgentChatBlock::Text { text: "总结这个版本".into() }]);
        // assistant：thinking + text + toolCall 三个块
        assert_eq!(messages[1].role, "assistant");
        assert_eq!(messages[1].model.as_deref(), Some("claude-test"));
        assert_eq!(messages[1].blocks.len(), 3);
        assert!(matches!(&messages[1].blocks[0], AgentChatBlock::Thinking { text } if text == "先看实体"));
        assert!(matches!(&messages[1].blocks[2], AgentChatBlock::ToolCall { name, id, .. } if name == "bash" && id == "call_1"));
        // toolResult
        assert!(matches!(&messages[2].blocks[0], AgentChatBlock::ToolResult { tool_name, text, is_error, .. }
            if tool_name == "bash" && text == "src\n" && !is_error));
        // bashExecution
        assert!(matches!(&messages[3].blocks[0], AgentChatBlock::Bash { command, exit_code, .. }
            if command == "ls" && *exit_code == Some(0)));
    }

    #[test]
    fn branch_takes_leaf_path() {
        // a → b1（主分支）与 a → b2（分支），文件末尾是 b2 → c
        let content = [
            entry("a", None, user_msg("问题一")),
            entry("b1", Some("a"), assistant_msg(serde_json::json!([{ "type": "text", "text": "回答一" }]))),
            entry("b2", Some("a"), assistant_msg(serde_json::json!([{ "type": "text", "text": "回答二" }]))),
            entry("c", Some("b2"), user_msg("追问二")),
        ]
        .join("\n");
        let messages = parse_session_jsonl(&content).unwrap();
        // leaf 路径：a → b2 → c（b1 不在路径上）
        let texts: Vec<String> = messages
            .iter()
            .flat_map(|m| m.blocks.iter())
            .filter_map(|b| match b {
                AgentChatBlock::Text { text } => Some(text.clone()),
                _ => None,
            })
            .collect();
        assert_eq!(texts, vec!["问题一".to_string(), "回答二".to_string(), "追问二".to_string()]);
    }

    /// 构造一条非 message 的树节点行（model_change / compaction / context_edit 等）。
    fn tree_entry(id: &str, parent: Option<&str>, kind: &str) -> String {
        let parent = match parent {
            Some(p) => format!("\"parentId\":\"{}\"", p),
            None => "\"parentId\":null".to_string(),
        };
        format!(
            "{{\"type\":\"{}\",\"id\":\"{}\",{},\"timestamp\":\"2025-01-01T00:00:00.000Z\"}}",
            kind, id, parent
        )
    }

    fn text_of(messages: &[AgentChatMessage]) -> Vec<String> {
        messages
            .iter()
            .flat_map(|m| m.blocks.iter())
            .filter_map(|b| match b {
                AgentChatBlock::Text { text } => Some(text.clone()),
                _ => None,
            })
            .collect()
    }

    #[test]
    fn chain_passes_through_non_message_entries() {
        // 真实会话形状：切模型 / 压缩 / 上下文编辑节点插在消息链中间
        let content = [
            entry("a", None, user_msg("第一轮")),
            tree_entry("m1", Some("a"), "model_change"),
            entry(
                "b",
                Some("m1"),
                assistant_msg(serde_json::json!([{ "type": "text", "text": "切模型前" }])),
            ),
            tree_entry("c1", Some("b"), "compaction"),
            entry("c", Some("c1"), user_msg("压缩后追问")),
            tree_entry("e1", Some("c"), "context_edit"),
            entry(
                "d",
                Some("e1"),
                assistant_msg(serde_json::json!([{ "type": "text", "text": "压缩后回答" }])),
            ),
        ]
        .join("\n");

        let messages = parse_session_jsonl(&content).unwrap();
        assert_eq!(
            text_of(&messages),
            vec!["第一轮", "切模型前", "压缩后追问", "压缩后回答"],
            "链上的非 message 节点不能截断历史"
        );
        // 非 message 节点本身不进入渲染流
        assert_eq!(messages.len(), 4);
    }

    #[test]
    fn chain_rooted_at_model_change_keeps_full_history() {
        // 首行 session 之后紧接 model_change（无 parentId → 根），再 thinking_level_change，
        // 然后才是消息：这是本机真实会话文件最常见的开头
        let content = [
            r#"{"type":"session","version":3,"id":"uuid","timestamp":"2025-01-01T00:00:00.000Z","cwd":"/work"}"#.to_string(),
            tree_entry("m0", None, "model_change"),
            tree_entry("t0", Some("m0"), "thinking_level_change"),
            entry("a", Some("t0"), user_msg("总结这个版本")),
            entry(
                "b",
                Some("a"),
                assistant_msg(serde_json::json!([{ "type": "text", "text": "好的" }])),
            ),
        ]
        .join("\n");

        let messages = parse_session_jsonl(&content).unwrap();
        assert_eq!(text_of(&messages), vec!["总结这个版本", "好的"]);
    }

    #[test]
    fn leaf_may_be_non_message_entry() {
        // 末尾刚切完模型（还没说话）：leaf 是 model_change，历史仍完整
        let content = [
            entry("a", None, user_msg("旧问题")),
            entry(
                "b",
                Some("a"),
                assistant_msg(serde_json::json!([{ "type": "text", "text": "旧回答" }])),
            ),
            tree_entry("m1", Some("b"), "model_change"),
        ]
        .join("\n");

        let messages = parse_session_jsonl(&content).unwrap();
        assert_eq!(text_of(&messages), vec!["旧问题", "旧回答"]);
    }

    #[test]
    fn trailing_entry_without_parent_does_not_truncate() {
        // 末尾追加了一条自带 id 但不属于树的元信息（如 session header 变体）：
        // 不能把它当 leaf，否则回溯第一步就中断
        let content = [
            r#"{"type":"session","version":3,"id":"uuid","timestamp":"2025-01-01T00:00:00.000Z"}"#.to_string(),
            entry("a", None, user_msg("历史问题")),
            entry(
                "b",
                Some("a"),
                assistant_msg(serde_json::json!([{ "type": "text", "text": "历史回答" }])),
            ),
            r#"{"type":"session_info","id":"meta","timestamp":"2025-01-01T00:00:02.000Z","name":"重命名"}"#.to_string(),
        ]
        .join("\n");

        let messages = parse_session_jsonl(&content).unwrap();
        assert_eq!(text_of(&messages), vec!["历史问题", "历史回答"]);
    }

    #[test]
    fn session_header_alone_yields_no_messages() {
        let content = r#"{"type":"session","version":3,"id":"uuid","timestamp":"2025-01-01T00:00:00.000Z"}"#;
        assert!(parse_session_jsonl(content).unwrap().is_empty());
    }

    #[test]
    fn tolerates_corrupt_lines() {
        let content = format!(
            "{}\n{}\n{}",
            entry("a", None, user_msg("你好")),
            r#"{"type":"message","id":"b","parentId":"a","timestamp":"2025-01-01T00:00:01.000Z","message":{"role":"assistant","content":"半"#,
            entry("c", Some("a"), assistant_msg(serde_json::json!([{ "type": "text", "text": "完整回复" }]))),
        );
        let messages = parse_session_jsonl(&content).unwrap();
        assert_eq!(messages.len(), 2);
        assert!(matches!(&messages[1].blocks[0], AgentChatBlock::Text { text } if text == "完整回复"));
    }

    #[test]
    fn empty_and_missing_handled() {
        assert!(parse_session_jsonl("").unwrap().is_empty());
        assert!(parse_session_jsonl("not json\n").unwrap().is_empty());
        assert!(parse_session_jsonl("{\"type\":\"custom\",\"id\":\"x\"}\n").unwrap().is_empty());
    }

    #[test]
    fn title_from_first_user_message() {
        let content = [
            r#"{"type":"session","version":3,"id":"u1","timestamp":"2025-01-01T00:00:00.000Z","cwd":"/work"}"#.to_string(),
            entry("a", None, user_msg("总结这个版本的变更")),
            entry("b", Some("a"), assistant_msg(serde_json::json!([{ "type": "text", "text": "好的" }]))),
        ]
        .join("\n");
        assert_eq!(session_title_from_jsonl(&content).as_deref(), Some("总结这个版本的变更"));
    }

    #[test]
    fn title_strips_skill_block_and_template() {
        // 用了 Skill 的会话：首条 user 消息被 pi 展开为 skill 全文 + 任务模板
        let skill_text = format!(
            "<skill name=\"review\">\n{}\n</skill>\n<subscription>订阅说明</subscription>\n<用户指令>\n  {}\n</用户指令>",
            "x".repeat(300),
            "帮我评审这次发版"
        );
        let content = [
            r#"{"type":"session","version":3}"#.to_string(),
            entry("a", None, serde_json::json!({ "role": "user", "content": skill_text })),
        ]
        .join("\n");
        assert_eq!(session_title_from_jsonl(&content).as_deref(), Some("帮我评审这次发版"));
    }

    #[test]
    fn title_truncates_to_40_chars() {
        let long = "指".repeat(60);
        let content = entry("a", None, user_msg(&long));
        let title = session_title_from_jsonl(&content).expect("title");
        assert_eq!(title.chars().count(), SESSION_TITLE_MAX_CHARS);
    }

    #[test]
    fn title_none_when_no_user_message() {
        let content = [
            entry("a", None, assistant_msg(serde_json::json!([{ "type": "text", "text": "hi" }]))),
        ]
        .join("\n");
        assert_eq!(session_title_from_jsonl(&content), None);
        assert_eq!(session_title_from_jsonl(""), None);
        assert_eq!(session_title_from_jsonl("not json"), None);
    }

    #[test]
    fn title_from_file_reads_only_head() {
        let dir = std::env::temp_dir().join(format!("relwatch-title-test-{}", std::process::id()));
        let _ = std::fs::create_dir_all(&dir);
        let path = dir.join("ws-test.jsonl");
        let content = format!(
            "{}\n{}\n",
            entry("a", None, user_msg("来自文件的标题")),
            entry("b", Some("a"), assistant_msg(serde_json::json!([{ "type": "text", "text": "回复" }]))),
        );
        std::fs::write(&path, &content).unwrap();
        assert_eq!(session_title_from_file(&path).as_deref(), Some("来自文件的标题"));
        let _ = std::fs::remove_file(&path);
        let _ = std::fs::remove_dir(&dir);
    }

    #[test]
    fn session_usage_counts_messages_and_chars() {
        let content = [
            entry("a", None, user_msg("第一轮问题")),
            entry("b", Some("a"), assistant_msg(serde_json::json!([
                { "type": "thinking", "thinking": "思考中" },
                { "type": "text", "text": "这是回答" }
            ]))),
            entry(
                "c",
                Some("b"),
                serde_json::json!({
                    "role": "bashExecution", "command": "ls", "output": "file1\nfile2\n",
                    "exitCode": 0, "cancelled": false, "truncated": false
                }),
            ),
        ]
        .join("\n");
        let dir = std::env::temp_dir().join(format!("relwatch-usage-test-{}", std::process::id()));
        let _ = std::fs::create_dir_all(&dir);
        let path = dir.join("ws-usage.jsonl");
        std::fs::write(&path, &content).unwrap();

        let usage = session_usage(&path).expect("usage");
        assert_eq!(usage.message_count, 3);
        // 第一轮问题(5) + 思考中(3) + 这是回答(4) + file1\nfile2\n(12)
        assert_eq!(usage.total_chars, 5 + 3 + 4 + 12);
        assert!(usage.file_bytes > 0);
        // 文件不存在 → None
        assert!(session_usage(&dir.join("ws-none.jsonl")).is_none());
        let _ = std::fs::remove_file(&path);
        let _ = std::fs::remove_dir(&dir);
    }

    #[test]
    fn message_run_id_defaults_to_none() {
        let content = entry("a", None, user_msg("你好"));
        let messages = parse_session_jsonl(&content).unwrap();
        assert_eq!(messages[0].run_id, None);
    }

    /// 构造一条带 usage 的 assistant 消息（pi 在模型返回时上报）。
    fn assistant_with_usage(usage: serde_json::Value) -> serde_json::Value {
        serde_json::json!({
            "role": "assistant",
            "content": [{ "type": "text", "text": "回复" }],
            "model": "claude-test",
            "usage": usage
        })
    }

    fn usage_obj(input: i64, output: i64, total: i64, cost: f64) -> serde_json::Value {
        serde_json::json!({
            "input": input,
            "output": output,
            "cacheRead": 2560,
            "cacheWrite": 0,
            "totalTokens": total,
            "cost": { "input": 0.0, "output": cost, "cacheRead": 0.0, "cacheWrite": 0.0, "total": cost }
        })
    }

    #[test]
    fn session_usage_aggregates_tokens_and_cost() {
        let content = [
            entry("a", None, user_msg("问题")),
            entry("b", Some("a"), assistant_with_usage(usage_obj(48, 245, 2853, 4.1244e-05))),
            entry("c", Some("b"), assistant_with_usage(usage_obj(52, 100, 2712, 2.0e-05))),
        ]
        .join("\n");
        let dir = std::env::temp_dir().join(format!("relwatch-usage2-{}", std::process::id()));
        let _ = std::fs::create_dir_all(&dir);
        let path = dir.join("ws-usage2.jsonl");
        std::fs::write(&path, &content).unwrap();

        let u = session_usage(&path).expect("usage");
        assert!(u.has_usage, "有 usage 字段时应标记为已上报");
        assert_eq!(u.input_tokens, 100);
        assert_eq!(u.output_tokens, 345);
        assert_eq!(u.cache_read_tokens, 5120); // 两条消息各 2560
        assert_eq!(u.total_tokens, 5565);
        // 4.1244e-05 + 2.0e-05 美元 = 61.244 微元（round 后 61）
        assert_eq!(u.cost_micros, 61);
        // 字符数统计不受影响（水位口径独立）
        assert_eq!(u.message_count, 3);

        let _ = std::fs::remove_file(&path);
        let _ = std::fs::remove_dir(&dir);
    }

    #[test]
    fn session_usage_without_usage_field_reports_has_usage_false() {
        // pi 未上报 usage（老版本 / 非计费后端）：词元与成本全 0，但 has_usage=false，
        // 前端据此回落到字符数估算——不能把「没上报」显示成「没花钱」。
        let content = [
            entry("a", None, user_msg("问题")),
            entry("b", Some("a"), assistant_msg(serde_json::json!([{ "type": "text", "text": "回复" }]))),
        ]
        .join("\n");
        let dir = std::env::temp_dir().join(format!("relwatch-usage3-{}", std::process::id()));
        let _ = std::fs::create_dir_all(&dir);
        let path = dir.join("ws-usage3.jsonl");
        std::fs::write(&path, &content).unwrap();

        let u = session_usage(&path).expect("usage");
        assert!(!u.has_usage);
        assert_eq!(u.total_tokens, 0);
        assert_eq!(u.cost_micros, 0);

        let _ = std::fs::remove_file(&path);
        let _ = std::fs::remove_dir(&dir);
    }

    #[test]
    fn aggregate_usage_tolerates_malformed_fields() {
        // 单条畸形 usage 不应让整段统计失效：缺失字段按 0，非数字按 0
        let content = [
            entry("a", None, assistant_with_usage(usage_obj(10, 20, 30, 1.5))),
            entry(
                "b",
                Some("a"),
                assistant_with_usage(serde_json::json!({ "input": "oops", "cost": "nope" })),
            ),
            entry("c", Some("b"), assistant_with_usage(serde_json::json!({}))),
        ]
        .join("\n");
        let u = aggregate_usage(&content);
        assert_eq!(u.count, 3, "三条 assistant 都计入（后两条缺字段）");
        // 仅第一条字段完整；后两条的缺失/非数字字段按 0 处理，不中断统计
        assert_eq!(u.input, 10);
        assert_eq!(u.output, 20);
        assert_eq!(u.cache_read, 2560);
        assert_eq!(u.total, 30);
        assert_eq!(u.cost_micros, 1_500_000);
    }

    #[test]
    fn export_messages_flattens_all_block_kinds() {
        let content = [
            entry("a", None, user_msg("问题")),
            entry(
                "b",
                Some("a"),
                assistant_msg(serde_json::json!([
                    { "type": "thinking", "thinking": "想一想" },
                    { "type": "text", "text": "答案" }
                ])),
            ),
            entry(
                "c",
                Some("b"),
                serde_json::json!({
                    "role": "toolResult", "toolCallId": "t1", "toolName": "bash",
                    "content": [{ "type": "text", "text": "src\n" }], "isError": false
                }),
            ),
        ]
        .join("\n");
        let messages = parse_session_jsonl(&content).unwrap();
        let exported = export_messages(&messages);
        assert_eq!(exported.len(), 3);
        assert_eq!(exported[0].role, "user");
        assert_eq!(exported[0].text, "问题");
        // 思考与正文都保留（复盘需要完整过程）
        assert!(exported[1].text.contains("[思考] 想一想"));
        assert!(exported[1].text.contains("答案"));
        assert_eq!(exported[1].model.as_deref(), Some("claude-test"));
        assert!(exported[2].text.contains("[工具结果] bash"));
    }

    #[test]
    fn render_markdown_includes_title_meta_and_messages() {
        let messages = vec![
            AgentExportMessage {
                role: "user".into(),
                timestamp: "2025-01-01T00:00:00.000Z".into(),
                model: None,
                text: "问题".into(),
            },
            AgentExportMessage {
                role: "assistant".into(),
                timestamp: "2025-01-01T00:00:01.000Z".into(),
                model: Some("claude-test".into()),
                text: "答案".into(),
            },
        ];
        let usage = AgentSessionUsage {
            message_count: 2,
            total_chars: 4,
            file_bytes: 100,
            input_tokens: 48,
            output_tokens: 245,
            cache_read_tokens: 2560,
            total_tokens: 2853,
            cost_micros: 41,
            has_usage: true,
            // 其余字段（上下文水位等）与本用例无关，取空会话默认
            ..AgentSessionUsage::empty()
        };
        let md = render_markdown("我的会话", &messages, Some(&usage));
        assert!(md.starts_with("# 我的会话"));
        assert!(md.contains("- 消息数：2"));
        assert!(md.contains("输入 48"));
        assert!(md.contains("4.1244e-5") || md.contains("0.000041"), "应含成本: {}", md);
        assert!(md.contains("### 用户 · "));
        assert!(md.contains("### 助手 · "));
        assert!(md.contains("> 模型：claude-test"));
        assert!(md.contains("答案"));
    }

    #[test]
    fn render_markdown_handles_empty_title_and_no_usage() {
        let messages = vec![AgentExportMessage {
            role: "user".into(),
            timestamp: "2025-01-01T00:00:00.000Z".into(),
            model: None,
            text: "".into(),
        }];
        let md = render_markdown("  ", &messages, None);
        assert!(md.starts_with("# Agent 会话"), "空标题应有占位");
        assert!(md.contains("_(无文本内容)_"), "空消息不应留空白块");
        assert!(!md.contains("词元消耗"), "无 usage 数据时不输出消耗行");
    }

    #[test]
    fn render_markdown_skips_cost_line_when_cost_is_zero() {
        // pi 未配置模型价格时 cost 全 0：不应输出「成本：0.000000 USD」误导为免费
        let messages = vec![AgentExportMessage {
            role: "assistant".into(),
            timestamp: "2025-01-01T00:00:01.000Z".into(),
            model: Some("custom-model".into()),
            text: "答案".into(),
        }];
        let usage = AgentSessionUsage {
            message_count: 1,
            total_chars: 2,
            file_bytes: 50,
            input_tokens: 48,
            output_tokens: 245,
            cache_read_tokens: 0,
            total_tokens: 293,
            cost_micros: 0,
            has_usage: true,
            ..AgentSessionUsage::empty()
        };
        let md = render_markdown("无价格会话", &messages, Some(&usage));
        assert!(md.contains("词元消耗"), "词元行照常输出: {}", md);
        assert!(!md.contains("成本："), "cost=0 时不应输出成本行: {}", md);
    }
}
