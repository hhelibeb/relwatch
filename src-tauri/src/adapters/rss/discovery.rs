use reqwest::Url;

use crate::error::SourceError;

fn strip_ascii_prefix_ignore_case<'a>(s: &'a str, prefix: &str) -> Option<&'a str> {
    if s.len() >= prefix.len()
        && s.is_char_boundary(prefix.len())
        && s[..prefix.len()].eq_ignore_ascii_case(prefix)
    {
        Some(&s[prefix.len()..])
    } else {
        None
    }
}

/// 规范化 Feed / 站点 URL：去除 `rss:` / `feed:` 前缀（大小写不敏感），校验 http/https，
/// 小写 scheme/host、去默认端口与 `#fragment`。
pub fn normalize_feed_url(raw: &str) -> Result<String, SourceError> {
    let trimmed = raw.trim();
    let stripped = strip_ascii_prefix_ignore_case(trimmed, "rss:")
        .or_else(|| strip_ascii_prefix_ignore_case(trimmed, "feed:"))
        .unwrap_or(trimmed)
        .trim();

    let mut url = Url::parse(stripped).map_err(|_| SourceError::invalid_url())?;
    if !matches!(url.scheme(), "http" | "https") {
        return Err(SourceError::invalid_url());
    }
    if url.host_str().unwrap_or_default().is_empty() {
        return Err(SourceError::invalid_url());
    }
    url.set_fragment(None);
    Ok(url.to_string())
}

pub fn host_from_url(url: &str) -> String {
    Url::parse(url)
        .ok()
        .and_then(|u| u.host_str().map(ToOwned::to_owned))
        .unwrap_or_else(|| url.to_string())
}

pub fn resolve_http_url(raw: &str, base_url: &str) -> Option<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    let resolved = if let Ok(abs) = Url::parse(trimmed) {
        abs
    } else {
        Url::parse(base_url).ok()?.join(trimmed).ok()?
    };
    if !matches!(resolved.scheme(), "http" | "https") {
        return None;
    }
    Some(resolved.to_string())
}

pub fn is_probably_html(content_type: Option<&str>, body: &str) -> bool {
    if let Some(ct) = content_type {
        let lower = ct.to_ascii_lowercase();
        if lower.contains("text/html") || lower.contains("application/xhtml+xml") {
            return true;
        }
        if lower.contains("rss+xml") || lower.contains("atom+xml") || lower.contains("xml") {
            return false;
        }
    }
    let head = body.trim_start_matches('\u{feff}').trim_start();
    let prefix: String = head.chars().take(64).collect();
    let lower = prefix.to_ascii_lowercase();
    lower.starts_with("<!doctype html") || lower.starts_with("<html")
}

/// 从 HTML 页面 `<head>` 的 `<link rel="alternate" type="application/rss+xml|atom+xml" href="...">`
/// 自动发现首个有效 Feed URL，优先 RSS/Atom MIME 类型；跳过 HTML 注释 `<!-- ... -->`。
pub fn discover_feed_url_from_html(html: &str, base_url: &str) -> Option<String> {
    // 仅扫描头部区域（上限 128KB），避免大页面全量扫描
    let limit = html.len().min(128 * 1024);
    let mut scan_end = limit;
    while scan_end > 0 && !html.is_char_boundary(scan_end) {
        scan_end -= 1;
    }
    let slice = &html[..scan_end];
    // ASCII 小写化不改变任意字符的 UTF-8 字节长度，因此 `lower` 与 `slice` 的字节索引严格一一对应
    let lower = slice.to_ascii_lowercase();
    let head_end = lower.find("</head>").unwrap_or(slice.len());
    let search_area = &slice[..head_end];
    let lower_area = &lower[..head_end];

    let mut fallback_xml: Option<String> = None;
    let mut offset = 0usize;
    let bytes = search_area.as_bytes();

    while offset < bytes.len() {
        let next_comment = lower_area[offset..].find("<!--").map(|p| offset + p);
        let next_link = lower_area[offset..].find("<link").map(|p| offset + p);

        match (next_comment, next_link) {
            (Some(c), Some(l)) if c < l => {
                if let Some(end_rel) = lower_area[c + 4..].find("-->") {
                    offset = c + 4 + end_rel + 3;
                    continue;
                }
                break;
            }
            (_, None) => break,
            (_, Some(tag_start)) => {
                // 确认 `<link` 后跟空白、`/` 或 `>`，避免误匹配 `<linkfoo`
                let after_name = tag_start + 5;
                if after_name >= search_area.len() {
                    break;
                }
                let next_ch = bytes[after_name];
                if !next_ch.is_ascii_whitespace() && next_ch != b'>' && next_ch != b'/' {
                    offset = after_name;
                    continue;
                }
                let Some(tag_end) = find_html_tag_end(search_area, tag_start) else {
                    break;
                };
                let tag_body = &search_area[after_name..tag_end];
                offset = tag_end + 1;

                let attrs = parse_html_attrs(tag_body);
                let rel = attrs
                    .iter()
                    .find(|(k, _)| k == "rel")
                    .map(|(_, v)| v.as_str())
                    .unwrap_or("");
                let has_alternate = rel
                    .split_ascii_whitespace()
                    .any(|tok| tok.eq_ignore_ascii_case("alternate"));
                if !has_alternate {
                    continue;
                }

                let mime = attrs
                    .iter()
                    .find(|(k, _)| k == "type")
                    .map(|(_, v)| v.split(';').next().unwrap_or("").trim().to_ascii_lowercase())
                    .unwrap_or_default();
                let href = attrs
                    .iter()
                    .find(|(k, _)| k == "href")
                    .map(|(_, v)| v.as_str())
                    .unwrap_or("");
                if href.is_empty() {
                    continue;
                }

                let unescaped = quick_xml::escape::unescape(href)
                    .map(|c| c.into_owned())
                    .unwrap_or_else(|_| href.to_string());
                let Some(resolved) = resolve_http_url(&unescaped, base_url) else {
                    continue;
                };

                if matches!(
                    mime.as_str(),
                    "application/rss+xml" | "application/atom+xml" | "application/rdf+xml"
                ) {
                    return Some(resolved);
                }
                if fallback_xml.is_none()
                    && matches!(mime.as_str(), "application/xml" | "text/xml")
                {
                    fallback_xml = Some(resolved);
                }
            }
        }
    }

    fallback_xml
}

/// 从 `<` 的字节偏移 `start` 出发，跳过单/双引号包裹的属性值，查找配对 `>` 的字节偏移。
pub(super) fn find_html_tag_end(s: &str, start: usize) -> Option<usize> {
    let bytes = s.as_bytes();
    let mut i = start + 1;
    let mut quote: Option<u8> = None;
    while i < bytes.len() {
        let b = bytes[i];
        match quote {
            Some(q) => {
                if b == q {
                    quote = None;
                }
            }
            None => match b {
                b'"' | b'\'' => quote = Some(b),
                b'>' => return Some(i),
                _ => {}
            },
        }
        i += 1;
    }
    None
}

pub(super) fn parse_html_attrs(raw: &str) -> Vec<(String, String)> {
    let mut attrs = Vec::new();
    let bytes = raw.as_bytes();
    let mut i = 0;

    while i < bytes.len() {
        while i < bytes.len() && (bytes[i].is_ascii_whitespace() || bytes[i] == b'/') {
            i += 1;
        }
        if i >= bytes.len() {
            break;
        }
        let name_start = i;
        while i < bytes.len()
            && !bytes[i].is_ascii_whitespace()
            && bytes[i] != b'='
            && bytes[i] != b'/'
        {
            i += 1;
        }
        let name = raw[name_start..i].to_ascii_lowercase();
        while i < bytes.len() && bytes[i].is_ascii_whitespace() {
            i += 1;
        }
        if i >= bytes.len() || bytes[i] != b'=' {
            if !name.is_empty() {
                attrs.push((name, String::new()));
            }
            continue;
        }
        i += 1; // skip '='
        while i < bytes.len() && bytes[i].is_ascii_whitespace() {
            i += 1;
        }
        if i >= bytes.len() {
            break;
        }
        let value = if bytes[i] == b'"' || bytes[i] == b'\'' {
            let quote = bytes[i];
            i += 1;
            let val_start = i;
            while i < bytes.len() && bytes[i] != quote {
                i += 1;
            }
            let v = raw[val_start..i].to_string();
            if i < bytes.len() {
                i += 1;
            }
            v
        } else {
            let val_start = i;
            while i < bytes.len() && !bytes[i].is_ascii_whitespace() && bytes[i] != b'/' {
                i += 1;
            }
            raw[val_start..i].to_string()
        };
        if !name.is_empty() {
            attrs.push((name, value));
        }
    }

    attrs
}
