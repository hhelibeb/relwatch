use relwatch_ipc::{CapabilityScope, CapabilitySpec, TimeoutClass};

struct CapabilityDef {
    method: &'static str,
    scope: CapabilityScope,
    timeout_class: TimeoutClass,
    allow_internal_agent: bool,
    summary: &'static str,
}

const REGISTRY: &[CapabilityDef] = &[
    CapabilityDef {
        method: "system.ping",
        scope: CapabilityScope::Read,
        timeout_class: TimeoutClass::Short,
        allow_internal_agent: true,
        summary: "Health check and runtime status",
    },
    CapabilityDef {
        method: "system.capabilities",
        scope: CapabilityScope::Read,
        timeout_class: TimeoutClass::Short,
        allow_internal_agent: true,
        summary: "List supported local API methods and permissions",
    },
    CapabilityDef {
        method: "sources.list",
        scope: CapabilityScope::Read,
        timeout_class: TimeoutClass::Short,
        allow_internal_agent: true,
        summary: "List configured watch sources with optional filters",
    },
    CapabilityDef {
        method: "sources.add",
        scope: CapabilityScope::Write,
        timeout_class: TimeoutClass::Long,
        allow_internal_agent: false,
        summary: "Verify and add a new watch source",
    },
    CapabilityDef {
        method: "sources.update",
        scope: CapabilityScope::Write,
        timeout_class: TimeoutClass::Short,
        allow_internal_agent: false,
        summary: "Enable, pause, mute, or unmute an existing watch source",
    },
    CapabilityDef {
        method: "releases.list",
        scope: CapabilityScope::Read,
        timeout_class: TimeoutClass::Short,
        allow_internal_agent: true,
        summary: "Query release summaries with SQL filters and pagination",
    },
    CapabilityDef {
        method: "releases.search",
        scope: CapabilityScope::Read,
        timeout_class: TimeoutClass::Short,
        allow_internal_agent: true,
        summary: "Search releases by keyword (summaries by default, optional body)",
    },
    CapabilityDef {
        method: "releases.get",
        scope: CapabilityScope::Read,
        timeout_class: TimeoutClass::Short,
        allow_internal_agent: true,
        summary: "Get release detail and bounded release notes body by id",
    },
    CapabilityDef {
        method: "releases.mark",
        scope: CapabilityScope::Write,
        timeout_class: TimeoutClass::Short,
        allow_internal_agent: true,
        summary: "Batch mark releases as pending, clicked (read), or ignored",
    },
    CapabilityDef {
        method: "releases.flag",
        scope: CapabilityScope::Write,
        timeout_class: TimeoutClass::Short,
        allow_internal_agent: true,
        summary: "Batch assign color flag (0..6) to releases",
    },
    CapabilityDef {
        method: "poll.status",
        scope: CapabilityScope::Read,
        timeout_class: TimeoutClass::Short,
        allow_internal_agent: true,
        summary: "Check current poll lock state and next scheduled poll countdown",
    },
    CapabilityDef {
        method: "poll.run",
        scope: CapabilityScope::Write,
        timeout_class: TimeoutClass::Long,
        allow_internal_agent: false,
        summary: "Trigger an immediate poll for all sources or a single source",
    },
    CapabilityDef {
        method: "logs.search",
        scope: CapabilityScope::Read,
        timeout_class: TimeoutClass::Short,
        allow_internal_agent: true,
        summary: "Query recent application logs with optional level and keyword",
    },
];

fn to_spec(def: &CapabilityDef) -> CapabilitySpec {
    CapabilitySpec {
        method: def.method.to_string(),
        scope: def.scope,
        timeout_class: def.timeout_class,
        allow_internal_agent: def.allow_internal_agent,
        summary: def.summary.to_string(),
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
    fn registry_methods_are_unique_and_non_empty() {
        let caps = all_capabilities();
        assert_eq!(caps.len(), 13);
        let unique: HashSet<&str> = caps.iter().map(|c| c.method.as_str()).collect();
        assert_eq!(unique.len(), caps.len());
        assert!(find_capability("releases.list").is_some());
        assert!(find_capability("unknown.method").is_none());
        let mark = find_capability("releases.mark").unwrap();
        assert!(mark.summary.contains("ignored"));
        assert!(!mark.summary.contains("dismissed"));
    }
}
