pub mod engine;
pub mod event;
pub mod matcher;

pub use engine::{
    automation_gate_limit, handle_event, preview_rule, test_run_rule, AutomationPreviewItem,
    AutomationPreviewResult, AutomationRuntimeCtx, AutomationTestRunResult,
};
pub use event::{DetectedReleaseItem, DomainEvent, PollTriggerKind};
