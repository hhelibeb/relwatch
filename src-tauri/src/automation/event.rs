#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PollTriggerKind {
    Scheduled,
    ManualAll,
    ManualSingle,
    LocalApiAll,
    LocalApiSingle,
}

impl PollTriggerKind {
    pub fn as_str(self) -> &'static str {
        match self {
            PollTriggerKind::Scheduled => "scheduled",
            PollTriggerKind::ManualAll => "manual_poll",
            PollTriggerKind::ManualSingle => "manual_source",
            PollTriggerKind::LocalApiAll => "local_api_poll",
            PollTriggerKind::LocalApiSingle => "local_api_source",
        }
    }
}

#[derive(Debug, Clone)]
pub struct DetectedReleaseItem {
    pub release_id: i64,
    pub source_id: i64,
    pub is_first_query: bool,
    pub is_latest_in_batch: bool,
}

/// 面向扩展的内部领域事件枚举：MVP 仅接入 `ReleaseDetected`（及内部 AI 摘要补全兜底
/// `ReleaseAiAnalyzed`），后续新增 `ReleaseFlagged` / `PollCompleted` 等只需追加变体与路由。
#[derive(Debug, Clone)]
pub enum DomainEvent {
    ReleaseDetected {
        poll_kind: PollTriggerKind,
        items: Vec<DetectedReleaseItem>,
        suppress_automation: bool,
    },
    ReleaseAiAnalyzed {
        release_ids: Vec<i64>,
        suppress_automation: bool,
    },
}
