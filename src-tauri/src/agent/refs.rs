use crate::db::agent::AgentEntityRef;

use super::skill_short_name;

#[derive(Debug, Clone, PartialEq)]
pub struct ParsedInlineRefs {
    pub entities: Vec<AgentEntityRef>,
    pub skills: Vec<String>,
    pub rendered_instruction: String,
}

fn is_skill_prefix_boundary(ch: char) -> bool {
    !ch.is_ascii_alphanumeric() && ch != '_' && ch != '.'
}

fn is_skill_name_char(ch: char) -> bool {
    ch.is_ascii_alphanumeric() || ch == '_' || ch == '-' || ch == '.'
}

/// 从指令正文中提取并渲染内联引用：
/// - `[[source:<id>]]` / `[[release:<id>]]` 提取进 `entities`（去重保序），正文替换为安全标签 `监控源 #<id>` / `版本 #<id>`；
/// - `@<short_name>` 对照 `allowed_skills` 白名单最长前缀匹配，提取完整路径（去重保序），正文保留 `@<short_name>` 原样不断句。
pub fn parse_inline_refs(instruction: &str, allowed_skills: &[String]) -> ParsedInlineRefs {
    let mut entities: Vec<AgentEntityRef> = Vec::new();
    let rendered_instruction = extract_and_replace_entities(instruction, &mut entities);
    let skills = extract_inline_skills(&rendered_instruction, allowed_skills);
    ParsedInlineRefs {
        entities,
        skills,
        rendered_instruction,
    }
}

/// 合并已提取的正文 Skill 与显式 `skill_path`（显式项按 `allowed_skills` 白名单校验，去重保序）。
pub fn merge_skill_paths(
    mut inline_skills: Vec<String>,
    explicit_skill_path: Option<&str>,
    allowed_skills: &[String],
) -> Vec<String> {
    if let Some(explicit) = explicit_skill_path.map(str::trim).filter(|s| !s.is_empty()) {
        if allowed_skills.iter().any(|s| s == explicit)
            && !inline_skills.iter().any(|s| s == explicit)
        {
            inline_skills.push(explicit.to_string());
        }
    }
    inline_skills
}

/// 合并正文中的 `@skill` 与显式 `skill_path`（全部按 `allowed_skills` 白名单校验，去重保序）。
pub fn resolve_skill_paths(
    explicit_skill_path: Option<&str>,
    instruction: &str,
    allowed_skills: &[String],
) -> Vec<String> {
    let inline = extract_inline_skills(instruction, allowed_skills);
    merge_skill_paths(inline, explicit_skill_path, allowed_skills)
}

fn extract_and_replace_entities(instruction: &str, out: &mut Vec<AgentEntityRef>) -> String {
    let mut rendered = String::with_capacity(instruction.len());
    let mut rest = instruction;

    while let Some(pos) = rest.find("[[") {
        rendered.push_str(&rest[..pos]);
        let after_open = &rest[pos + 2..];
        if let Some(close) = after_open.find("]]") {
            let inner = &after_open[..close];
            if let Some((kind, raw_id)) = inner.split_once(':') {
                if (kind == "source" || kind == "release")
                    && !raw_id.is_empty()
                    && raw_id.bytes().all(|b| b.is_ascii_digit())
                {
                    if let Ok(id) = raw_id.parse::<i64>() {
                        if !out.iter().any(|e| e.kind == kind && e.id == id) {
                            out.push(AgentEntityRef {
                                kind: kind.to_string(),
                                id,
                            });
                        }
                        let label = if kind == "source" {
                            format!("监控源 #{}", id)
                        } else {
                            format!("版本 #{}", id)
                        };
                        rendered.push_str(&label);
                        let tail = &after_open[close + 2..];
                        // 渲染后的标签以数字结尾；若紧跟 `@` 或 ASCII 字母/数字，补一个空格以保住 @skill 前缀边界并避免数字粘连
                        if tail
                            .chars()
                            .next()
                            .is_some_and(|c| c == '@' || c.is_ascii_alphanumeric())
                        {
                            rendered.push(' ');
                        }
                        rest = tail;
                        continue;
                    }
                }
            }
        }
        rendered.push_str("[[");
        rest = after_open;
    }

    rendered.push_str(rest);
    rendered
}

fn extract_inline_skills(instruction: &str, allowed_skills: &[String]) -> Vec<String> {
    if allowed_skills.is_empty() || !instruction.contains('@') {
        return Vec::new();
    }

    // 短名降序排列，防止 `skill1` 提前截断 `skill1-pro`
    let mut candidates: Vec<(String, &str)> = allowed_skills
        .iter()
        .filter_map(|path| {
            let short = skill_short_name(path);
            if short.is_empty() {
                None
            } else {
                Some((short, path.as_str()))
            }
        })
        .collect();
    candidates.sort_by_key(|c| std::cmp::Reverse(c.0.len()));

    let mut found: Vec<String> = Vec::new();
    let mut prev_char: Option<char> = None;

    for (byte_idx, ch) in instruction.char_indices() {
        if ch == '@' && prev_char.is_none_or(is_skill_prefix_boundary) {
            let after_at = &instruction[byte_idx + 1..];
            for (short, path) in &candidates {
                if let Some(tail) = after_at.strip_prefix(short.as_str()) {
                    let valid_end = tail.chars().next().is_none_or(|c| !is_skill_name_char(c));
                    if valid_end {
                        if !found.iter().any(|p| p == path) {
                            found.push((*path).to_string());
                        }
                        break;
                    }
                }
            }
        }
        prev_char = Some(ch);
    }

    found
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_multiple_skills_and_entities_in_order_without_breaking_sentence() {
        let allowed = vec![
            "C:/skills/skill1/SKILL.md".to_string(),
            "C:/skills/skill1-pro/SKILL.md".to_string(),
            "C:/skills/skill2/SKILL.md".to_string(),
        ];
        let parsed = parse_inline_refs(
            "先执行@skill1，如果不成功，再尝试结合[[source:12]]与[[release:9]]使用@skill2，也支持@skill1-pro和user@skill1.com",
            &allowed,
        );

        assert_eq!(
            parsed.skills,
            vec![
                "C:/skills/skill1/SKILL.md",
                "C:/skills/skill2/SKILL.md",
                "C:/skills/skill1-pro/SKILL.md",
            ]
        );
        assert_eq!(
            parsed.entities,
            vec![
                AgentEntityRef {
                    kind: "source".to_string(),
                    id: 12,
                },
                AgentEntityRef {
                    kind: "release".to_string(),
                    id: 9,
                },
            ]
        );
        assert_eq!(
            parsed.rendered_instruction,
            "先执行@skill1，如果不成功，再尝试结合监控源 #12与版本 #9使用@skill2，也支持@skill1-pro和user@skill1.com"
        );
    }

    #[test]
    fn ignores_unconfigured_skills_and_malformed_entity_tokens() {
        let allowed = vec!["C:/skills/commit/SKILL.md".to_string()];
        let parsed = parse_inline_refs(
            "调用 @unknown 和 @commit，跳过 [[source:abc]] [[other:1]] [[source:]]",
            &allowed,
        );
        assert_eq!(parsed.skills, vec!["C:/skills/commit/SKILL.md"]);
        assert!(parsed.entities.is_empty());
        assert_eq!(
            parsed.rendered_instruction,
            "调用 @unknown 和 @commit，跳过 [[source:abc]] [[other:1]] [[source:]]"
        );
    }

    #[test]
    fn resolve_skill_paths_merges_explicit_and_inline_with_whitelist() {
        let allowed = vec![
            "/s/a/SKILL.md".to_string(),
            "/s/b/SKILL.md".to_string(),
        ];
        assert_eq!(
            resolve_skill_paths(Some("/s/a/SKILL.md"), "用 @b 配合处理", &allowed),
            vec!["/s/b/SKILL.md", "/s/a/SKILL.md"]
        );
        assert_eq!(
            resolve_skill_paths(Some("/s/a/SKILL.md"), "用 @a 总结", &allowed),
            vec!["/s/a/SKILL.md"]
        );
        assert_eq!(
            resolve_skill_paths(Some("/s/unlisted/SKILL.md"), "普通指令", &allowed),
            Vec::<String>::new()
        );
    }

    #[test]
    fn adjacent_entity_and_skill_preserves_boundary_across_reparse() {
        let allowed = vec![
            "C:/skills/skill1/SKILL.md".to_string(),
            "C:/skills/skill2/SKILL.md".to_string(),
        ];
        let parsed = parse_inline_refs("结合[[source:1]]@skill1处理，失败再@skill2", &allowed);
        assert_eq!(
            parsed.rendered_instruction,
            "结合监控源 #1 @skill1处理，失败再@skill2"
        );
        assert_eq!(
            parsed.skills,
            vec![
                "C:/skills/skill1/SKILL.md",
                "C:/skills/skill2/SKILL.md",
            ]
        );
        // executor 执行时会从落库的 rendered_instruction 二次提取，必须完全幂等
        assert_eq!(
            resolve_skill_paths(None, &parsed.rendered_instruction, &allowed),
            parsed.skills
        );
    }
}
