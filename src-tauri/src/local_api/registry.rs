use relwatch_ipc::{CapabilityScope, CapabilitySpec, TimeoutClass};
use serde_json::{json, Value};

struct CapabilityDef {
    method: &'static str,
    scope: CapabilityScope,
    timeout_class: TimeoutClass,
    allow_internal_agent: bool,
    summary: &'static str,
    schema: fn() -> Value,
}

fn empty_object_schema() -> Value {
    json!({
        "type": "object",
        "properties": {},
        "additionalProperties": false
    })
}

fn schema_sources_list() -> Value {
    json!({
        "type": "object",
        "properties": {
            "source_type": { "type": "string", "description": "Filter by source type (github, youtube, bilibili, huggingface, rss)" },
            "enabled": { "type": "boolean", "description": "Filter by enabled state" }
        },
        "additionalProperties": false
    })
}

fn schema_sources_add() -> Value {
    json!({
        "type": "object",
        "properties": {
            "source_type": { "type": "string", "enum": ["github", "youtube", "bilibili", "huggingface", "rss"] },
            "owner": { "type": "string", "description": "Owner, channel handle/ID, Bilibili UID, or RSS/Atom feed URL" },
            "repo": { "type": "string", "description": "Repository name (required for github and huggingface)" },
            "config": { "type": "string", "description": "Optional adapter-specific JSON config string" }
        },
        "required": ["source_type", "owner"],
        "additionalProperties": false
    })
}

fn schema_sources_update() -> Value {
    json!({
        "type": "object",
        "properties": {
            "id": { "type": "integer", "description": "Watch source ID" },
            "enabled": { "type": "boolean", "description": "Enable or pause polling for this source" },
            "muted": { "type": "boolean", "description": "Mute or unmute desktop notifications for this source" }
        },
        "required": ["id"],
        "additionalProperties": false
    })
}

fn schema_releases_list() -> Value {
    json!({
        "type": "object",
        "properties": {
            "unread": { "type": "boolean", "description": "true = unread only, false = read/ignored only" },
            "source_id": { "type": "integer", "description": "Filter by watch source ID" },
            "source_type": { "type": "string", "description": "Filter by source type" },
            "flag": { "type": "integer", "minimum": 0, "maximum": 6, "description": "Color flag (0 = unflagged, 1..6 = color)" },
            "since": { "type": "string", "description": "UTC RFC3339 or YYYY-MM-DD lower bound on published_at" },
            "limit": { "type": "integer", "minimum": 1, "maximum": 200, "description": "Page size (default 30)" },
            "offset": { "type": "integer", "minimum": 0, "description": "Pagination offset" }
        },
        "additionalProperties": false
    })
}

fn schema_releases_search() -> Value {
    json!({
        "type": "object",
        "properties": {
            "query": { "type": "string", "minLength": 1, "description": "Keyword to search" },
            "include_body": { "type": "boolean", "description": "Also search inside release notes body (default false)" },
            "unread": { "type": "boolean", "description": "Filter by unread state" },
            "source_id": { "type": "integer", "description": "Filter by watch source ID" },
            "source_type": { "type": "string", "description": "Filter by source type" },
            "limit": { "type": "integer", "minimum": 1, "maximum": 200, "description": "Page size (default 30)" },
            "offset": { "type": "integer", "minimum": 0, "description": "Pagination offset" }
        },
        "required": ["query"],
        "additionalProperties": false
    })
}

fn schema_releases_get() -> Value {
    json!({
        "type": "object",
        "properties": {
            "id": { "type": "integer", "description": "Release ID" },
            "max_chars": { "type": "integer", "minimum": 1, "maximum": 60000, "description": "Max characters for body/translation (default 8000)" },
            "include_translated": { "type": "boolean", "description": "Include AI-translated body if available" }
        },
        "required": ["id"],
        "additionalProperties": false
    })
}

fn schema_releases_digest() -> Value {
    json!({
        "type": "object",
        "properties": {
            "since": { "type": "string", "description": "UTC RFC3339 or YYYY-MM-DD window start (overrides hours)" },
            "hours": { "type": "integer", "minimum": 1, "maximum": 8760, "description": "Lookback hours when since is omitted (default 24)" },
            "unread": { "type": "boolean", "description": "true = unread only, false = read/ignored only" },
            "source_type": { "type": "string", "description": "Filter by source type" },
            "max_items": { "type": "integer", "minimum": 1, "maximum": 200, "description": "Max total releases sampled in digest (default 50)" },
            "limit_per_source": { "type": "integer", "minimum": 1, "maximum": 50, "description": "Max releases returned per source group (default 5)" }
        },
        "additionalProperties": false
    })
}

fn schema_releases_translate() -> Value {
    json!({
        "type": "object",
        "properties": {
            "id": { "type": "integer", "description": "Release ID to translate with configured AI provider" },
            "max_chars": { "type": "integer", "minimum": 1, "maximum": 60000, "description": "Max characters returned for translated body (default 8000)" }
        },
        "required": ["id"],
        "additionalProperties": false
    })
}

fn schema_releases_mark() -> Value {
    json!({
        "type": "object",
        "properties": {
            "ids": {
                "type": "array",
                "items": { "type": "integer" },
                "minItems": 1,
                "maxItems": 500,
                "description": "Release IDs to update"
            },
            "status": { "type": "string", "enum": ["pending", "clicked", "ignored"], "description": "Target notification status" }
        },
        "required": ["ids", "status"],
        "additionalProperties": false
    })
}

fn schema_releases_flag() -> Value {
    json!({
        "type": "object",
        "properties": {
            "ids": {
                "type": "array",
                "items": { "type": "integer" },
                "minItems": 1,
                "maxItems": 500,
                "description": "Release IDs to flag"
            },
            "flag": { "type": "integer", "minimum": 0, "maximum": 6, "description": "0 clears flag; 1..6 assigns color flag" }
        },
        "required": ["ids", "flag"],
        "additionalProperties": false
    })
}

fn schema_poll_run() -> Value {
    json!({
        "type": "object",
        "properties": {
            "source_id": { "type": "integer", "description": "Optional single source ID; omit to poll all enabled sources" }
        },
        "additionalProperties": false
    })
}

fn schema_logs_search() -> Value {
    json!({
        "type": "object",
        "properties": {
            "level": { "type": "string", "enum": ["INFO", "WARN", "ERROR", "DEBUG", "ALL"] },
            "query": { "type": "string", "description": "Keyword to match in log messages" },
            "limit": { "type": "integer", "minimum": 1, "maximum": 200, "description": "Page size (default 50)" },
            "offset": { "type": "integer", "minimum": 0, "description": "Pagination offset" }
        },
        "additionalProperties": false
    })
}

fn automation_conditions_schema(allow_null_clear: bool) -> Value {
    let min_importance = if allow_null_clear {
        json!({ "type": ["string", "null"], "enum": ["大", "中", "小", null] })
    } else {
        json!({ "type": "string", "enum": ["大", "中", "小"] })
    };
    let description = if allow_null_clear {
        "Partial update to release matching criteria (resulting conditions must still specify at least one source_type in source_types or source_id in source_ids)"
    } else {
        "Filter criteria for matching releases (must specify at least one source_type in source_types or source_id in source_ids)"
    };
    json!({
        "type": "object",
        "description": description,
        "properties": {
            "source_types": { "type": "array", "items": { "type": "string" } },
            "source_ids": { "type": "array", "items": { "type": "integer" } },
            "title_keywords": { "type": "array", "items": { "type": "string" } },
            "exclude_keywords": { "type": "array", "items": { "type": "string" } },
            "exclude_prerelease": { "type": "boolean" },
            "version_bumps": { "type": "array", "items": { "type": "string" } },
            "video_kinds": { "type": "array", "items": { "type": "string" } },
            "min_importance": min_importance,
            "hf_pipeline_tags": { "type": "array", "items": { "type": "string" } }
        },
        "additionalProperties": false
    })
}

fn automation_action_config_schema(require_instruction: bool) -> Value {
    let skill_path = if require_instruction {
        json!({ "type": "string", "description": "Configured whitelisted skill path (optional)" })
    } else {
        json!({ "type": ["string", "null"], "description": "Configured whitelisted skill path (optional; set null in update to clear)" })
    };
    let model = if require_instruction {
        json!({
            "type": "object",
            "properties": {
                "provider": { "type": "string" },
                "model_id": { "type": "string" }
            },
            "required": ["provider", "model_id"],
            "additionalProperties": false
        })
    } else {
        json!({
            "type": ["object", "null"],
            "properties": {
                "provider": { "type": "string" },
                "model_id": { "type": "string" }
            },
            "required": ["provider", "model_id"],
            "additionalProperties": false
        })
    };
    let mut obj = json!({
        "type": "object",
        "properties": {
            "skill_path": skill_path,
            "instruction": { "type": "string", "minLength": 1, "description": "Prompt instruction for the agent" },
            "model": model,
            "session_strategy": { "type": "string", "enum": ["per_trigger"] },
            "notify_on_finish": { "type": "boolean" },
            "notify_only_on_failure": { "type": "boolean" }
        },
        "additionalProperties": false
    });
    if require_instruction {
        obj["required"] = json!(["instruction"]);
    }
    obj
}

fn automation_guards_schema() -> Value {
    json!({
        "type": "object",
        "properties": {
            "skip_initial_sync": { "type": "boolean" },
            "only_latest_per_poll": { "type": "boolean" },
            "max_age_hours": { "type": "integer", "minimum": 0, "maximum": 8760 },
            "cooldown_minutes": { "type": "integer", "minimum": 0, "maximum": 10080 },
            "max_runs_per_day": { "type": "integer", "minimum": 0, "maximum": 1000 }
        },
        "additionalProperties": false
    })
}

fn schema_automation_list() -> Value {
    json!({
        "type": "object",
        "properties": {
            "enabled": { "type": "boolean", "description": "Filter rules by enabled state" }
        },
        "additionalProperties": false
    })
}

fn schema_automation_runs() -> Value {
    json!({
        "type": "object",
        "properties": {
            "rule_id": { "type": "integer", "description": "Filter runs by automation rule ID" },
            "status": {
                "type": "string",
                "enum": ["dispatched", "skipped", "running", "completed", "failed", "cancelled"],
                "description": "Filter by run status"
            },
            "limit": { "type": "integer", "minimum": 1, "maximum": 200, "description": "Page size (default 30)" },
            "offset": { "type": "integer", "minimum": 0, "description": "Pagination offset" }
        },
        "additionalProperties": false
    })
}

fn schema_automation_create() -> Value {
    json!({
        "type": "object",
        "properties": {
            "name": { "type": "string", "minLength": 1 },
            "enabled": { "type": "boolean" },
            "trigger_type": { "type": "string", "enum": ["release.detected"] },
            "conditions": automation_conditions_schema(false),
            "action_type": { "type": "string", "enum": ["run_agent"] },
            "action_config": automation_action_config_schema(true),
            "guards": automation_guards_schema()
        },
        "required": ["name", "conditions", "action_config"],
        "additionalProperties": false
    })
}

fn schema_automation_update() -> Value {
    json!({
        "type": "object",
        "properties": {
            "id": { "type": "integer", "description": "Automation rule ID" },
            "name": { "type": "string", "minLength": 1 },
            "enabled": { "type": "boolean" },
            "trigger_type": { "type": "string", "enum": ["release.detected"] },
            "conditions": automation_conditions_schema(true),
            "action_type": { "type": "string", "enum": ["run_agent"] },
            "action_config": automation_action_config_schema(false),
            "guards": automation_guards_schema()
        },
        "required": ["id"],
        "additionalProperties": false
    })
}

fn schema_automation_delete() -> Value {
    json!({
        "type": "object",
        "properties": {
            "id": { "type": "integer", "description": "Automation rule ID to delete" }
        },
        "required": ["id"],
        "additionalProperties": false
    })
}

const REGISTRY: &[CapabilityDef] = &[
    CapabilityDef {
        method: "system.ping",
        scope: CapabilityScope::Read,
        timeout_class: TimeoutClass::Short,
        allow_internal_agent: true,
        summary: "Health check and runtime status",
        schema: empty_object_schema,
    },
    CapabilityDef {
        method: "system.capabilities",
        scope: CapabilityScope::Read,
        timeout_class: TimeoutClass::Short,
        allow_internal_agent: true,
        summary: "List supported local API methods, schemas, and permissions",
        schema: empty_object_schema,
    },
    CapabilityDef {
        method: "sources.list",
        scope: CapabilityScope::Read,
        timeout_class: TimeoutClass::Short,
        allow_internal_agent: true,
        summary: "List configured watch sources with optional filters",
        schema: schema_sources_list,
    },
    CapabilityDef {
        method: "sources.add",
        scope: CapabilityScope::Write,
        timeout_class: TimeoutClass::Long,
        allow_internal_agent: false,
        summary: "Verify and add a new watch source",
        schema: schema_sources_add,
    },
    CapabilityDef {
        method: "sources.update",
        scope: CapabilityScope::Write,
        timeout_class: TimeoutClass::Short,
        allow_internal_agent: false,
        summary: "Enable, pause, mute, or unmute an existing watch source",
        schema: schema_sources_update,
    },
    CapabilityDef {
        method: "releases.list",
        scope: CapabilityScope::Read,
        timeout_class: TimeoutClass::Short,
        allow_internal_agent: true,
        summary: "Query release summaries with SQL filters and pagination",
        schema: schema_releases_list,
    },
    CapabilityDef {
        method: "releases.search",
        scope: CapabilityScope::Read,
        timeout_class: TimeoutClass::Short,
        allow_internal_agent: true,
        summary: "Search releases by keyword (summaries by default, optional body)",
        schema: schema_releases_search,
    },
    CapabilityDef {
        method: "releases.get",
        scope: CapabilityScope::Read,
        timeout_class: TimeoutClass::Short,
        allow_internal_agent: true,
        summary: "Get release detail and bounded release notes body by id",
        schema: schema_releases_get,
    },
    CapabilityDef {
        method: "releases.digest",
        scope: CapabilityScope::Read,
        timeout_class: TimeoutClass::Short,
        allow_internal_agent: true,
        summary: "Build a grouped digest of recent releases with counts by source and importance",
        schema: schema_releases_digest,
    },
    CapabilityDef {
        method: "releases.translate",
        scope: CapabilityScope::Write,
        timeout_class: TimeoutClass::Long,
        allow_internal_agent: true,
        summary: "Translate a single release body with the configured AI provider",
        schema: schema_releases_translate,
    },
    CapabilityDef {
        method: "releases.mark",
        scope: CapabilityScope::Write,
        timeout_class: TimeoutClass::Short,
        allow_internal_agent: true,
        summary: "Batch mark releases as pending, clicked (read), or ignored",
        schema: schema_releases_mark,
    },
    CapabilityDef {
        method: "releases.flag",
        scope: CapabilityScope::Write,
        timeout_class: TimeoutClass::Short,
        allow_internal_agent: true,
        summary: "Batch assign color flag (0..6) to releases",
        schema: schema_releases_flag,
    },
    CapabilityDef {
        method: "poll.status",
        scope: CapabilityScope::Read,
        timeout_class: TimeoutClass::Short,
        allow_internal_agent: true,
        summary: "Check current poll lock state and next scheduled poll countdown",
        schema: empty_object_schema,
    },
    CapabilityDef {
        method: "poll.run",
        scope: CapabilityScope::Write,
        timeout_class: TimeoutClass::Long,
        allow_internal_agent: false,
        summary: "Trigger an immediate poll for all sources or a single source",
        schema: schema_poll_run,
    },
    CapabilityDef {
        method: "logs.search",
        scope: CapabilityScope::Read,
        timeout_class: TimeoutClass::Short,
        allow_internal_agent: true,
        summary: "Query recent application logs with optional level and keyword",
        schema: schema_logs_search,
    },
    CapabilityDef {
        method: "automation.list",
        scope: CapabilityScope::Read,
        timeout_class: TimeoutClass::Short,
        allow_internal_agent: true,
        summary: "List automation settings and configured automation rules",
        schema: schema_automation_list,
    },
    CapabilityDef {
        method: "automation.runs",
        scope: CapabilityScope::Read,
        timeout_class: TimeoutClass::Short,
        allow_internal_agent: true,
        summary: "List recent automation rule run records with optional filters",
        schema: schema_automation_runs,
    },
    CapabilityDef {
        method: "automation.create",
        scope: CapabilityScope::Write,
        timeout_class: TimeoutClass::Short,
        allow_internal_agent: false,
        summary: "Create a new automation rule (skill_path must be whitelisted)",
        schema: schema_automation_create,
    },
    CapabilityDef {
        method: "automation.update",
        scope: CapabilityScope::Write,
        timeout_class: TimeoutClass::Short,
        allow_internal_agent: false,
        summary: "Update an existing automation rule or toggle its enabled state",
        schema: schema_automation_update,
    },
    CapabilityDef {
        method: "automation.delete",
        scope: CapabilityScope::Write,
        timeout_class: TimeoutClass::Short,
        allow_internal_agent: false,
        summary: "Delete an automation rule by id",
        schema: schema_automation_delete,
    },
];

fn to_spec(def: &CapabilityDef) -> CapabilitySpec {
    CapabilitySpec {
        method: def.method.to_string(),
        scope: def.scope,
        timeout_class: def.timeout_class,
        allow_internal_agent: def.allow_internal_agent,
        summary: def.summary.to_string(),
        input_schema: Some((def.schema)()),
    }
}

pub fn all_capabilities() -> Vec<CapabilitySpec> {
    REGISTRY.iter().map(to_spec).collect()
}

pub fn find_capability(method: &str) -> Option<CapabilitySpec> {
    REGISTRY.iter().find(|c| c.method == method).map(to_spec)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;

    #[test]
    fn registry_methods_are_unique_and_have_object_schemas() {
        let caps = all_capabilities();
        assert_eq!(caps.len(), 20);
        let unique: HashSet<&str> = caps.iter().map(|c| c.method.as_str()).collect();
        assert_eq!(unique.len(), caps.len());
        for cap in &caps {
            let schema = cap.input_schema.as_ref().expect("input_schema present");
            assert_eq!(schema["type"], "object", "method {}", cap.method);
        }
        assert!(find_capability("releases.digest").is_some());
        assert!(find_capability("releases.translate").is_some());
        assert!(find_capability("automation.list").is_some());
        assert!(find_capability("automation.create").is_some());
        assert!(find_capability("unknown.method").is_none());
        let mark = find_capability("releases.mark").unwrap();
        assert!(mark.summary.contains("ignored"));
        assert!(!mark.summary.contains("dismissed"));
        // 自动化写操作不允许内置 Agent 递归调用
        assert!(!find_capability("automation.create").unwrap().allow_internal_agent);
        assert!(!find_capability("automation.update").unwrap().allow_internal_agent);
        assert!(!find_capability("automation.delete").unwrap().allow_internal_agent);
        // automation.create/update 的 conditions 描述必须与服务端 scope 校验一致
        let create_schema = find_capability("automation.create")
            .unwrap()
            .input_schema
            .unwrap();
        let create_desc = create_schema["properties"]["conditions"]["description"]
            .as_str()
            .unwrap();
        assert!(!create_desc.contains("leaving both empty"));
        assert!(create_desc.contains("at least one"));
        let update_schema = find_capability("automation.update")
            .unwrap()
            .input_schema
            .unwrap();
        let update_desc = update_schema["properties"]["conditions"]["description"]
            .as_str()
            .unwrap();
        assert!(update_desc.contains("at least one"));
    }
}
