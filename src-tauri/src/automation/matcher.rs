use chrono::{DateTime, Duration, Utc};

use crate::agent_session::SESSION_TITLE_MAX_CHARS;
use crate::db::automation::{AutomationConditions, AutomationGuards};
use crate::db::releases::ReleaseInfo;
use crate::domain::release_policy::importance_ge;

pub fn matches_release_conditions(cond: &AutomationConditions, rel: &ReleaseInfo) -> bool {
    if !cond.source_ids.is_empty() && !cond.source_ids.contains(&rel.source_id) {
        return false;
    }

    if !cond.source_types.is_empty()
        && !cond
            .source_types
            .iter()
            .any(|t| t.eq_ignore_ascii_case(&rel.source_type))
    {
        return false;
    }

    if cond.exclude_prerelease && rel.prerelease {
        return false;
    }

    if !cond.version_bumps.is_empty() {
        let matched = rel
            .version_bump
            .as_deref()
            .map(|b| cond.version_bumps.iter().any(|v| v.eq_ignore_ascii_case(b)))
            .unwrap_or(false);
        if !matched {
            return false;
        }
    }

    if let Some(min_imp) = cond.min_importance.as_deref() {
        let Some(actual) = rel.ai_importance.as_deref() else {
            return false;
        };
        if !importance_ge(actual, min_imp) {
            return false;
        }
    }

    if !cond.video_kinds.is_empty() || !cond.hf_pipeline_tags.is_empty() {
        let extra = rel
            .extra_metadata
            .as_deref()
            .and_then(|s| serde_json::from_str::<serde_json::Value>(s).ok());

        if !cond.video_kinds.is_empty() {
            let kind = extra
                .as_ref()
                .and_then(|v| v.get("kind"))
                .and_then(|v| v.as_str());
            let matched = kind
                .map(|k| cond.video_kinds.iter().any(|v| v.eq_ignore_ascii_case(k)))
                .unwrap_or(false);
            if !matched {
                return false;
            }
        }

        if !cond.hf_pipeline_tags.is_empty() {
            let tag = extra
                .as_ref()
                .and_then(|v| v.get("pipeline_tag"))
                .and_then(|v| v.as_str());
            let matched = tag
                .map(|t| {
                    cond.hf_pipeline_tags
                        .iter()
                        .any(|v| v.eq_ignore_ascii_case(t))
                })
                .unwrap_or(false);
            if !matched {
                return false;
            }
        }
    }

    let name_lower = rel.release_name.to_lowercase();
    let tag_lower = rel.tag_name.to_lowercase();

    if !cond.title_keywords.is_empty() {
        let any_hit = cond.title_keywords.iter().any(|kw| {
            let k = kw.to_lowercase();
            name_lower.contains(&k) || tag_lower.contains(&k)
        });
        if !any_hit {
            return false;
        }
    }

    if !cond.exclude_keywords.is_empty() {
        let any_excluded = cond.exclude_keywords.iter().any(|kw| {
            let k = kw.to_lowercase();
            name_lower.contains(&k) || tag_lower.contains(&k)
        });
        if any_excluded {
            return false;
        }
    }

    true
}

pub fn evaluate_pre_claim_guards(
    guards: &AutomationGuards,
    rel: &ReleaseInfo,
    is_first_query: bool,
    is_latest_in_batch: bool,
    now: DateTime<Utc>,
) -> Option<&'static str> {
    if guards.skip_initial_sync && is_first_query {
        return Some("initial_sync");
    }
    if guards.only_latest_per_poll && !is_latest_in_batch {
        return Some("not_latest_in_batch");
    }
    if guards.max_age_hours > 0 {
        if let Ok(published) = DateTime::parse_from_rfc3339(&rel.published_at) {
            let age = now.signed_duration_since(published.with_timezone(&Utc));
            if age > Duration::hours(guards.max_age_hours) {
                return Some("too_old");
            }
        }
    }
    None
}

pub fn build_session_title(rule_name: &str, release_name: &str) -> String {
    let raw = format!("[{}] {}", rule_name.trim(), release_name.trim());
    let chars: Vec<char> = raw.chars().collect();
    if chars.len() <= SESSION_TITLE_MAX_CHARS {
        raw
    } else {
        let mut s: String = chars
            .into_iter()
            .take(SESSION_TITLE_MAX_CHARS.saturating_sub(1))
            .collect();
        s.push('…');
        s
    }
}

pub fn release_source_display_name(rel: &ReleaseInfo) -> String {
    let adapter = crate::source::get_adapter(&rel.source_type).ok();
    adapter
        .as_ref()
        .map(|a| {
            a.notification_source_name(
                &rel.owner,
                &rel.repo,
                rel.source_description.as_deref(),
            )
        })
        .unwrap_or_else(|| {
            if rel.repo.is_empty() {
                rel.owner.clone()
            } else {
                format!("{}/{}", rel.owner, rel.repo)
            }
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_release() -> ReleaseInfo {
        ReleaseInfo {
            id: 10,
            source_id: 2,
            source_type: "youtube".to_string(),
            owner: "UC123".to_string(),
            repo: "".to_string(),
            tag_name: "vid001".to_string(),
            release_name: "Rust Async Deep Dive".to_string(),
            html_url: "https://www.youtube.com/watch?v=vid001".to_string(),
            published_at: Utc::now().to_rfc3339(),
            prerelease: false,
            body: Some("desc".to_string()),
            detected_at: Utc::now().to_rfc3339(),
            notification_status: "pending".to_string(),
            snooze_until: None,
            ai_summary: None,
            ai_importance: None,
            body_translated: None,
            extra_metadata: Some(r#"{"kind":"video","duration":"PT15M"}"#.to_string()),
            source_description: Some("Tech Channel".to_string()),
            flag: 0,
            version_bump: None,
        }
    }

    #[test]
    fn matches_youtube_conditions_and_keywords() {
        let rel = sample_release();
        let cond = AutomationConditions {
            source_types: vec!["youtube".to_string()],
            video_kinds: vec!["video".to_string()],
            title_keywords: vec!["rust".to_string()],
            exclude_keywords: vec!["shorts".to_string()],
            ..Default::default()
        };
        assert!(matches_release_conditions(&cond, &rel));

        let blocked = AutomationConditions {
            exclude_keywords: vec!["deep".to_string()],
            ..cond.clone()
        };
        assert!(!matches_release_conditions(&blocked, &rel));

        let live_only = AutomationConditions {
            video_kinds: vec!["live".to_string()],
            ..cond
        };
        assert!(!matches_release_conditions(&live_only, &rel));
    }

    #[test]
    fn matches_github_importance_and_semver_bump() {
        let mut rel = sample_release();
        rel.source_type = "github".to_string();
        rel.prerelease = true;
        rel.version_bump = Some("major".to_string());
        rel.ai_importance = Some("大".to_string());

        let cond = AutomationConditions {
            source_types: vec!["github".to_string()],
            exclude_prerelease: true,
            version_bumps: vec!["major".to_string()],
            min_importance: Some("中".to_string()),
            ..Default::default()
        };
        assert!(!matches_release_conditions(&cond, &rel));

        rel.prerelease = false;
        assert!(matches_release_conditions(&cond, &rel));

        rel.ai_importance = Some("小".to_string());
        assert!(!matches_release_conditions(&cond, &rel));
    }

    #[test]
    fn guards_block_initial_batch_and_old_items() {
        let mut rel = sample_release();
        let guards = AutomationGuards::default();
        let now = Utc::now();

        assert_eq!(
            evaluate_pre_claim_guards(&guards, &rel, true, true, now),
            Some("initial_sync")
        );
        assert_eq!(
            evaluate_pre_claim_guards(&guards, &rel, false, false, now),
            Some("not_latest_in_batch")
        );
        assert_eq!(
            evaluate_pre_claim_guards(&guards, &rel, false, true, now),
            None
        );

        rel.published_at = (now - Duration::hours(100)).to_rfc3339();
        assert_eq!(
            evaluate_pre_claim_guards(&guards, &rel, false, true, now),
            Some("too_old")
        );
    }
}
