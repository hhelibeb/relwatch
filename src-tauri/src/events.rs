//! 跨进程事件类型（tauri-specta 类型化事件）。
//!
//! 事件名默认取结构体名的 kebab-case（`ReleaseStateChanged` → `release-state-changed`），
//! 前端经 `src/bindings.ts` 的 `events` 对象类型化监听——**改名会静默断链**。

use serde::Serialize;
use specta::Type;
use tauri_specta::Event;

/// release 状态变更（新增/已读/忽略/删除等），payload 为 release id（0 表示批量变更）。
#[derive(Debug, Clone, Serialize, Type, Event)]
pub struct ReleaseStateChanged(pub i64);

/// 一次轮询完成（手动或定时），前端据此刷新列表与倒计时。
#[derive(Debug, Clone, Serialize, Type, Event)]
pub struct PollCompleted;

/// 日志表写入了新条目，前端据此刷新日志 tab。
///
/// 存在意义：后台 AI 批（摘要补全/翻译）是 fire-and-forget，可能在发起它的那轮
/// 轮询结束几分钟后才收尾写日志，仅靠 `PollCompleted` 驱动刷新会漏掉这些延迟
/// 到达的日志——用户不切走再切回日志 tab 就看不到。
#[derive(Debug, Clone, Serialize, Type, Event)]
pub struct LogAppended;

/// 源因连续失败被自动禁用，payload 携带源信息供前端提示。
#[derive(Debug, Clone, Serialize, Type, Event)]
pub struct SourceAutoDisabled {
    pub owner: String,
    pub repo: String,
    pub id: i64,
    pub failures: i64,
}

/// 托盘菜单请求前端切换标签页，payload 为目标标签名。
#[derive(Debug, Clone, Serialize, Type, Event)]
pub struct Navigate(pub String);

/// 点击桌面通知**主体**请求前端聚焦某条 release，payload 为 release id。
/// 与「前往」按钮区分：点主体只唤起窗口并定位，**不改通知状态**（语义为「去看一眼」，
/// 不代表已处理），因此不 emit ReleaseStateChanged，托盘红点与未读计数保持不变。
#[derive(Debug, Clone, Serialize, Type, Event)]
pub struct FocusRelease(pub i64);

/// 一次 Agent 提交运行结束（成功/失败/超时/取消），前端据此刷新工作区记录。
#[derive(Debug, Clone, Serialize, Type, Event)]
pub struct AgentRunFinished {
    pub run_id: i64,
    /// 所属工作区会话标识（前端按 session_key 过滤刷新）。
    pub session_key: String,
    /// success | failed | timeout | cancelled
    pub status: String,
    /// 失败/超时的人类可读原因（成功时 null）。
    pub message: Option<String>,
}

/// pi RPC 事件流实时转发（打字机文本 / 工具状态 / 流式 bash 输出）。
/// `event` 为 pi RPC 协议的原始事件 JSON 序列化字符串（前端 JSON.parse 还原）。
#[derive(Debug, Clone, Serialize, Type, Event)]
pub struct AgentRpcStream {
    pub session_key: String,
    pub run_id: i64,
    pub event: String,
}

/// 单条 release 的流式翻译分片（用户在详情弹窗点「翻译」期间的增量译文）。
///
/// 只在手动单条翻译时发出：后台自动翻译批没有观察者，逐片发事件纯属白耗 IPC。
/// 前端按 `release_id` 过滤，只喂给当前正在展示的那条（并行时可能多条同时出字）。
#[derive(Debug, Clone, Serialize, Type, Event)]
pub struct ReleaseTranslateChunk {
    pub release_id: i64,
    /// 本次新增的译文片段（**非全量**，前端累加）。
    pub delta: String,
}

#[derive(Debug, Clone, Serialize, Type, Event)]
pub struct AutomationRunUpdated {
    pub automation_run_id: i64,
    pub rule_id: i64,
    pub rule_name: String,
    pub status: String,
    pub session_key: Option<String>,
    pub session_title: Option<String>,
    pub agent_run_id: Option<i64>,
}

#[derive(Debug, Clone, Serialize, Type, Event)]
pub struct FocusAgentSession {
    pub session_key: String,
}

/// 监控源列表发生变更（新增/更新/删除/批量操作），payload 为 source id（0 表示批量变更）。
#[derive(Debug, Clone, Serialize, Type, Event)]
pub struct SourcesChanged(pub i64);

/// 自动化规则或全局状态发生变更（创建/修改/开关/删除/暂停），前端据此刷新自动化页。
#[derive(Debug, Clone, Serialize, Type, Event)]
pub struct AutomationRulesChanged;

#[cfg(test)]
mod tests {
    use super::*;

    /// 事件名由 tauri-specta 从结构体名推导（kebab-case）。
    /// 前端 `src/bindings.ts` 依赖此名监听，改名会静默断链，故锁在这里。
    #[test]
    fn focus_release_event_name_is_kebab_case() {
        assert_eq!(<FocusRelease as tauri_specta::Event>::NAME, "focus-release");
    }

    /// 对照：其它事件同样按 kebab-case 推导。
    #[test]
    fn navigate_event_name_unchanged() {
        assert_eq!(<Navigate as tauri_specta::Event>::NAME, "navigate");
    }

    /// 流式翻译分片事件名同样锁住：前端 `events.releaseTranslateChunk` 监听它。
    #[test]
    fn release_translate_chunk_event_name_is_kebab_case() {
        assert_eq!(
            <ReleaseTranslateChunk as tauri_specta::Event>::NAME,
            "release-translate-chunk"
        );
    }

    #[test]
    fn sources_and_automation_changed_event_names_are_kebab_case() {
        assert_eq!(<SourcesChanged as tauri_specta::Event>::NAME, "sources-changed");
        assert_eq!(
            <AutomationRulesChanged as tauri_specta::Event>::NAME,
            "automation-rules-changed"
        );
    }
}
