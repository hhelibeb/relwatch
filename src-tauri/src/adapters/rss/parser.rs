use chrono::{DateTime, Duration, NaiveDate, NaiveDateTime, Utc};
use sha2::{Digest, Sha256};

use super::discovery::{find_html_tag_end, parse_html_attrs, resolve_http_url};
use crate::error::SourceError;
use crate::source::{FetchedRelease, SourceExtraMetadata};

const MAX_BODY_BYTES: usize = 200 * 1024;
const MAX_TAG_LEN: usize = 256;
const MAX_ENTRIES_PARSED: usize = 200;

#[derive(Debug, Clone)]
pub struct ParsedFeed {
    pub title: String,
    #[cfg_attr(not(test), allow(dead_code))]
    pub site_url: Option<String>,
    pub entries: Vec<FetchedRelease>,
}

#[derive(Debug, Default)]
struct RawEntry {
    id: String,
    title: String,
    link: String,
    link_is_alternate: bool,
    published: String,
    updated: String,
    content: String,
    summary: String,
    authors: Vec<String>,
    dc_creators: Vec<String>,
    itunes_authors: Vec<String>,
    categories: Vec<String>,
    thumbnail: Option<String>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum FeedFormat {
    Unknown,
    Rss,
    Atom,
    Rdf,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Target {
    FeedTitle,
    FeedLink,
    FeedUpdated,
    EntryId,
    EntryTitle,
    EntryLink,
    EntryPublished,
    EntryUpdated,
    EntryContent,
    EntrySummary,
    EntryAuthor,
    EntryDcCreator,
    EntryItunesAuthor,
    EntryCategory,
}

#[derive(Debug, Clone)]
struct XmlElem {
    prefix: Option<String>,
    local: String,
}

fn split_qname(full: &str) -> (Option<&str>, &str) {
    match full.split_once(':') {
        Some((p, l)) => (Some(p), l),
        None => (None, full),
    }
}

/// 按 BOM -> XML 声明 `encoding` -> HTTP `Content-Type` charset -> UTF-8 顺序解码 Feed 字节流，
/// 支持 UTF-8 / UTF-16 / GBK / GB18030 / Shift_JIS / ISO-8859-1 等常见编码。
pub fn decode_feed_bytes(bytes: &[u8], content_type: Option<&str>) -> String {
    if let Some((enc, bom_len)) = encoding_rs::Encoding::for_bom(bytes) {
        let (cow, _, _) = enc.decode(&bytes[bom_len..]);
        return cow.into_owned();
    }

    let encoding = extract_xml_decl_encoding(bytes)
        .and_then(|label| encoding_rs::Encoding::for_label(label.trim().as_bytes()))
        .or_else(|| {
            content_type
                .and_then(extract_charset_from_content_type)
                .and_then(|label| encoding_rs::Encoding::for_label(label.trim().as_bytes()))
        })
        .unwrap_or(encoding_rs::UTF_8);

    let (cow, _, _) = encoding.decode(bytes);
    cow.into_owned()
}

fn extract_xml_decl_encoding(bytes: &[u8]) -> Option<String> {
    let head = &bytes[..bytes.len().min(512)];
    // XML 声明本身只包含 ASCII 字符，可直接按 ASCII 扫描
    let head_str: String = head
        .iter()
        .map(|&b| if b.is_ascii() { b as char } else { ' ' })
        .collect();
    let trimmed = head_str.trim_start();
    if !trimmed.starts_with("<?xml") {
        return None;
    }
    let decl_end = trimmed.find("?>")?;
    let decl_body = &trimmed[5..decl_end];
    parse_html_attrs(decl_body)
        .into_iter()
        .find(|(k, _)| k == "encoding")
        .map(|(_, v)| v)
        .filter(|v| !v.trim().is_empty())
}

fn extract_charset_from_content_type(ct: &str) -> Option<&str> {
    for part in ct.split(';').skip(1) {
        let trimmed = part.trim();
        if trimmed.len() >= 8 && trimmed[..8].eq_ignore_ascii_case("charset=") {
            let val = trimmed[8..].trim().trim_matches('"').trim_matches('\'').trim();
            if !val.is_empty() {
                return Some(val);
            }
        }
    }
    None
}

pub fn parse_feed(xml: &str, feed_url: &str) -> Result<ParsedFeed, SourceError> {
    use quick_xml::events::Event;

    let mut reader = quick_xml::Reader::from_str(xml);
    let mut buf = Vec::new();

    let mut format = FeedFormat::Unknown;
    let mut atom_prefix: Option<String> = None;
    let mut feed_title = String::new();
    let mut feed_site_url = String::new();
    let mut feed_site_is_alternate = false;
    let mut feed_updated = String::new();
    let mut raw_entries: Vec<RawEntry> = Vec::new();

    let mut stack: Vec<XmlElem> = Vec::new();
    let mut in_entry = false;
    let mut entry_depth: usize = 0;
    // (目标字段, 目标元素压栈后的栈深度)
    let mut active_target: Option<(Target, usize)> = None;
    // Atom type="xhtml" 子树捕获：(目标字段, 外层容器压栈后的栈深度)
    let mut xhtml_capture: Option<(Target, usize)> = None;
    let mut cur: Option<RawEntry> = None;

    macro_rules! collect_attrs {
        ($e:expr) => {{
            let mut out: Vec<(String, String)> = Vec::new();
            for attr in $e.attributes().flatten() {
                if let Ok(v) = attr.normalized_value(quick_xml::XmlVersion::Implicit1_0) {
                    out.push((attr.key.local_name().as_ref().to_string(), v.into_owned()));
                }
            }
            out
        }};
    }

    macro_rules! collect_raw_attrs {
        ($e:expr) => {{
            let mut out: Vec<(String, String)> = Vec::new();
            for attr in $e.attributes().flatten() {
                if let Ok(v) = attr.normalized_value(quick_xml::XmlVersion::Implicit1_0) {
                    out.push((attr.key.as_ref().to_string(), v.into_owned()));
                }
            }
            out
        }};
    }

    loop {
        let ev = reader
            .read_event_into(&mut buf)
            .map_err(|e| SourceError::coded(0, "err.rss_invalid_feed", [e.to_string()]))?;
        match ev {
            Event::Start(e) => {
                let full_name_q = e.name();
                let full_name: &str = full_name_q.as_ref();
                let (prefix_opt, local) = split_qname(full_name);

                // 若处于 Atom type="xhtml" 子树捕获模式，直接序列化子标签，不触发任何字段路由
                if let Some((xhtml_target, _)) = xhtml_capture {
                    let attrs = collect_raw_attrs!(e);
                    let serialized = serialize_html_start_tag(local, &attrs, false);
                    apply_text(
                        xhtml_target,
                        &serialized,
                        &mut feed_title,
                        &mut feed_site_url,
                        &mut feed_updated,
                        &mut cur,
                    );
                    stack.push(XmlElem {
                        prefix: prefix_opt.map(ToOwned::to_owned),
                        local: local.to_string(),
                    });
                    buf.clear();
                    continue;
                }

                if format == FeedFormat::Unknown && stack.is_empty() {
                    match local {
                        "rss" => format = FeedFormat::Rss,
                        "feed" => {
                            format = FeedFormat::Atom;
                            atom_prefix = prefix_opt.map(ToOwned::to_owned);
                        }
                        "RDF" => format = FeedFormat::Rdf,
                        _ => {}
                    }
                }

                let parent = stack.last();
                let grandparent = if stack.len() >= 2 {
                    Some(&stack[stack.len() - 2])
                } else {
                    None
                };

                let new_depth = stack.len() + 1;
                let mut set_target: Option<Target> = None;
                let mut start_xhtml: Option<Target> = None;

                match format {
                    FeedFormat::Rss | FeedFormat::Rdf => {
                        let parent_is_channel = parent
                            .is_some_and(|p| p.prefix.is_none() && p.local == "channel");
                        let parent_is_rdf_root = format == FeedFormat::Rdf
                            && parent.is_some_and(|p| p.local == "RDF");
                        let parent_is_item = in_entry && stack.len() == entry_depth;
                        let parent_is_media_group = in_entry
                            && stack.len() == entry_depth + 1
                            && parent.is_some_and(|p| {
                                p.prefix.as_deref() == Some("media") && p.local == "group"
                            });

                        if !in_entry && prefix_opt.is_none() && local == "item"
                            && (parent_is_channel || parent_is_rdf_root)
                        {
                            in_entry = true;
                            entry_depth = new_depth;
                            active_target = None;
                            cur = Some(RawEntry::default());
                        } else if !in_entry && parent_is_channel {
                            match (prefix_opt, local) {
                                (None, "title") if feed_title.is_empty() => {
                                    set_target = Some(Target::FeedTitle);
                                }
                                (None, "link") if feed_site_url.is_empty() => {
                                    set_target = Some(Target::FeedLink);
                                }
                                (None, "lastBuildDate" | "pubDate")
                                | (Some("dc"), "date")
                                    if feed_updated.is_empty() =>
                                {
                                    set_target = Some(Target::FeedUpdated);
                                }
                                _ => {}
                            }
                        } else if parent_is_item {
                            match (prefix_opt, local) {
                                (None, "title")
                                    if cur.as_ref().is_some_and(|c| c.title.is_empty()) =>
                                {
                                    set_target = Some(Target::EntryTitle);
                                }
                                (None, "link")
                                    if cur.as_ref().is_some_and(|c| c.link.is_empty()) =>
                                {
                                    set_target = Some(Target::EntryLink);
                                }
                                (Some("atom"), "link") => {
                                    if let Some(entry) = cur.as_mut() {
                                        if entry.link.is_empty() {
                                            let attrs = collect_attrs!(e);
                                            apply_atom_link(
                                                &attrs,
                                                feed_url,
                                                &mut entry.link,
                                                &mut entry.link_is_alternate,
                                            );
                                        }
                                    }
                                }
                                (None, "guid")
                                    if cur.as_ref().is_some_and(|c| c.id.is_empty()) =>
                                {
                                    set_target = Some(Target::EntryId);
                                }
                                (None, "pubDate")
                                    if cur.as_ref().is_some_and(|c| c.published.is_empty()) =>
                                {
                                    set_target = Some(Target::EntryPublished);
                                }
                                (Some("dc"), "date")
                                    if cur.as_ref().is_some_and(|c| c.updated.is_empty()) =>
                                {
                                    set_target = Some(Target::EntryUpdated);
                                }
                                (Some("content"), "encoded")
                                    if cur.as_ref().is_some_and(|c| c.content.is_empty()) =>
                                {
                                    set_target = Some(Target::EntryContent);
                                }
                                (None, "description")
                                    if cur.as_ref().is_some_and(|c| c.summary.is_empty()) =>
                                {
                                    set_target = Some(Target::EntrySummary);
                                }
                                (None, "author") => {
                                    if let Some(entry) = cur.as_mut() {
                                        entry.authors.push(String::new());
                                    }
                                    set_target = Some(Target::EntryAuthor);
                                }
                                (Some("dc"), "creator") => {
                                    if let Some(entry) = cur.as_mut() {
                                        entry.dc_creators.push(String::new());
                                    }
                                    set_target = Some(Target::EntryDcCreator);
                                }
                                (Some("itunes"), "author") => {
                                    if let Some(entry) = cur.as_mut() {
                                        entry.itunes_authors.push(String::new());
                                    }
                                    set_target = Some(Target::EntryItunesAuthor);
                                }
                                (None, "category") => {
                                    if let Some(entry) = cur.as_mut() {
                                        entry.categories.push(String::new());
                                    }
                                    set_target = Some(Target::EntryCategory);
                                }
                                (None, "enclosure")
                                | (Some("media"), "thumbnail" | "content") => {
                                    if let Some(entry) = cur.as_mut() {
                                        let attrs = collect_attrs!(e);
                                        extract_media_thumbnail(&attrs, local, feed_url, entry);
                                    }
                                }
                                _ => {}
                            }
                        } else if parent_is_media_group {
                            if let (Some("media"), "thumbnail" | "content") = (prefix_opt, local) {
                                if let Some(entry) = cur.as_mut() {
                                    let attrs = collect_attrs!(e);
                                    extract_media_thumbnail(&attrs, local, feed_url, entry);
                                }
                            }
                        }
                    }
                    FeedFormat::Atom => {
                        let is_atom_ns = prefix_opt == atom_prefix.as_deref();
                        let parent_is_feed = stack.len() == 1
                            && parent.is_some_and(|p| {
                                p.prefix == atom_prefix && p.local == "feed"
                            });
                        let parent_is_entry = in_entry && stack.len() == entry_depth;
                        let parent_is_entry_author = in_entry
                            && stack.len() == entry_depth + 1
                            && parent.is_some_and(|p| {
                                p.prefix == atom_prefix && p.local == "author"
                            })
                            && grandparent.is_some_and(|g| {
                                g.prefix == atom_prefix && g.local == "entry"
                            });
                        let parent_is_media_group = in_entry
                            && stack.len() == entry_depth + 1
                            && parent.is_some_and(|p| {
                                p.prefix.as_deref() == Some("media") && p.local == "group"
                            });

                        if !in_entry && parent_is_feed && is_atom_ns {
                            match local {
                                "entry" => {
                                    in_entry = true;
                                    entry_depth = new_depth;
                                    active_target = None;
                                    cur = Some(RawEntry::default());
                                }
                                "title" if feed_title.is_empty() => {
                                    let attrs = collect_attrs!(e);
                                    if is_xhtml_type(&attrs) {
                                        start_xhtml = Some(Target::FeedTitle);
                                    } else {
                                        set_target = Some(Target::FeedTitle);
                                    }
                                }
                                "updated" if feed_updated.is_empty() => {
                                    set_target = Some(Target::FeedUpdated);
                                }
                                "link" => {
                                    let attrs = collect_attrs!(e);
                                    apply_atom_link(
                                        &attrs,
                                        feed_url,
                                        &mut feed_site_url,
                                        &mut feed_site_is_alternate,
                                    );
                                }
                                _ => {}
                            }
                        } else if parent_is_entry {
                            if is_atom_ns {
                                match local {
                                    "id" if cur.as_ref().is_some_and(|c| c.id.is_empty()) => {
                                        set_target = Some(Target::EntryId);
                                    }
                                    "title"
                                        if cur.as_ref().is_some_and(|c| c.title.is_empty()) =>
                                    {
                                        let attrs = collect_attrs!(e);
                                        if is_xhtml_type(&attrs) {
                                            start_xhtml = Some(Target::EntryTitle);
                                        } else {
                                            set_target = Some(Target::EntryTitle);
                                        }
                                    }
                                    "published"
                                        if cur.as_ref().is_some_and(|c| c.published.is_empty()) =>
                                    {
                                        set_target = Some(Target::EntryPublished);
                                    }
                                    "updated"
                                        if cur.as_ref().is_some_and(|c| c.updated.is_empty()) =>
                                    {
                                        set_target = Some(Target::EntryUpdated);
                                    }
                                    "content"
                                        if cur.as_ref().is_some_and(|c| c.content.is_empty()) =>
                                    {
                                        let attrs = collect_attrs!(e);
                                        if is_xhtml_type(&attrs) {
                                            start_xhtml = Some(Target::EntryContent);
                                        } else {
                                            set_target = Some(Target::EntryContent);
                                        }
                                    }
                                    "summary"
                                        if cur.as_ref().is_some_and(|c| c.summary.is_empty()) =>
                                    {
                                        let attrs = collect_attrs!(e);
                                        if is_xhtml_type(&attrs) {
                                            start_xhtml = Some(Target::EntrySummary);
                                        } else {
                                            set_target = Some(Target::EntrySummary);
                                        }
                                    }
                                    "link" => {
                                        if let Some(entry) = cur.as_mut() {
                                            let attrs = collect_attrs!(e);
                                            apply_atom_link(
                                                &attrs,
                                                feed_url,
                                                &mut entry.link,
                                                &mut entry.link_is_alternate,
                                            );
                                        }
                                    }
                                    "category" => {
                                        if let Some(entry) = cur.as_mut() {
                                            let attrs = collect_attrs!(e);
                                            if let Some(cat) = extract_atom_category(&attrs) {
                                                entry.categories.push(cat);
                                            }
                                        }
                                    }
                                    // <source> 及其内部子元素有意忽略，避免聚合源污染主 entry
                                    _ => {}
                                }
                            } else if let (Some("media"), "thumbnail" | "content") =
                                (prefix_opt, local)
                            {
                                if let Some(entry) = cur.as_mut() {
                                    let attrs = collect_attrs!(e);
                                    extract_media_thumbnail(&attrs, local, feed_url, entry);
                                }
                            }
                        } else if parent_is_entry_author && is_atom_ns && local == "name" {
                            if let Some(entry) = cur.as_mut() {
                                entry.authors.push(String::new());
                            }
                            set_target = Some(Target::EntryAuthor);
                        } else if parent_is_media_group {
                            if let (Some("media"), "thumbnail" | "content") = (prefix_opt, local) {
                                if let Some(entry) = cur.as_mut() {
                                    let attrs = collect_attrs!(e);
                                    extract_media_thumbnail(&attrs, local, feed_url, entry);
                                }
                            }
                        }
                    }
                    FeedFormat::Unknown => {}
                }

                stack.push(XmlElem {
                    prefix: prefix_opt.map(ToOwned::to_owned),
                    local: local.to_string(),
                });
                if let Some(t) = start_xhtml {
                    xhtml_capture = Some((t, stack.len()));
                    active_target = None;
                } else if let Some(t) = set_target {
                    active_target = Some((t, stack.len()));
                }
            }
            Event::Empty(e) => {
                let full_name_q = e.name();
                let full_name: &str = full_name_q.as_ref();
                let (prefix_opt, local) = split_qname(full_name);

                if let Some((xhtml_target, _)) = xhtml_capture {
                    let attrs = collect_raw_attrs!(e);
                    let serialized = serialize_html_start_tag(local, &attrs, true);
                    apply_text(
                        xhtml_target,
                        &serialized,
                        &mut feed_title,
                        &mut feed_site_url,
                        &mut feed_updated,
                        &mut cur,
                    );
                    buf.clear();
                    continue;
                }

                let parent = stack.last();
                match format {
                    FeedFormat::Atom => {
                        let is_atom_ns = prefix_opt == atom_prefix.as_deref();
                        let parent_is_feed = stack.len() == 1
                            && parent.is_some_and(|p| {
                                p.prefix == atom_prefix && p.local == "feed"
                            });
                        let parent_is_entry = in_entry && stack.len() == entry_depth;
                        let parent_is_media_group = in_entry
                            && stack.len() == entry_depth + 1
                            && parent.is_some_and(|p| {
                                p.prefix.as_deref() == Some("media") && p.local == "group"
                            });

                        if !in_entry && parent_is_feed && is_atom_ns && local == "link" {
                            let attrs = collect_attrs!(e);
                            apply_atom_link(
                                &attrs,
                                feed_url,
                                &mut feed_site_url,
                                &mut feed_site_is_alternate,
                            );
                        } else if parent_is_entry && is_atom_ns {
                            match local {
                                "link" => {
                                    if let Some(entry) = cur.as_mut() {
                                        let attrs = collect_attrs!(e);
                                        apply_atom_link(
                                            &attrs,
                                            feed_url,
                                            &mut entry.link,
                                            &mut entry.link_is_alternate,
                                        );
                                    }
                                }
                                "category" => {
                                    if let Some(entry) = cur.as_mut() {
                                        let attrs = collect_attrs!(e);
                                        if let Some(cat) = extract_atom_category(&attrs) {
                                            entry.categories.push(cat);
                                        }
                                    }
                                }
                                _ => {}
                            }
                        } else if (parent_is_entry || parent_is_media_group)
                            && prefix_opt == Some("media")
                            && matches!(local, "thumbnail" | "content")
                        {
                            if let Some(entry) = cur.as_mut() {
                                let attrs = collect_attrs!(e);
                                extract_media_thumbnail(&attrs, local, feed_url, entry);
                            }
                        }
                    }
                    FeedFormat::Rss | FeedFormat::Rdf => {
                        let parent_is_item = in_entry && stack.len() == entry_depth;
                        let parent_is_media_group = in_entry
                            && stack.len() == entry_depth + 1
                            && parent.is_some_and(|p| {
                                p.prefix.as_deref() == Some("media") && p.local == "group"
                            });

                        if parent_is_item && prefix_opt == Some("atom") && local == "link" {
                            if let Some(entry) = cur.as_mut() {
                                if entry.link.is_empty() {
                                    let attrs = collect_attrs!(e);
                                    apply_atom_link(
                                        &attrs,
                                        feed_url,
                                        &mut entry.link,
                                        &mut entry.link_is_alternate,
                                    );
                                }
                            }
                        } else if (parent_is_item
                            && ((prefix_opt.is_none() && local == "enclosure")
                                || (prefix_opt == Some("media")
                                    && matches!(local, "thumbnail" | "content"))))
                            || (parent_is_media_group
                                && prefix_opt == Some("media")
                                && matches!(local, "thumbnail" | "content"))
                        {
                            if let Some(entry) = cur.as_mut() {
                                let attrs = collect_attrs!(e);
                                extract_media_thumbnail(&attrs, local, feed_url, entry);
                            }
                        }
                    }
                    FeedFormat::Unknown => {}
                }
            }
            Event::Text(t) => {
                if let Some((xhtml_target, _)) = xhtml_capture {
                    let decoded = t.xml10_content();
                    let unescaped = quick_xml::escape::unescape(&decoded)
                        .map(|c| c.into_owned())
                        .unwrap_or_else(|_| decoded.into_owned());
                    let escaped = escape_html_text(&unescaped);
                    apply_text(
                        xhtml_target,
                        &escaped,
                        &mut feed_title,
                        &mut feed_site_url,
                        &mut feed_updated,
                        &mut cur,
                    );
                } else if let Some((target, depth)) = active_target {
                    if stack.len() == depth {
                        let decoded = t.xml10_content();
                        let text = quick_xml::escape::unescape(&decoded)
                            .map(|c| c.into_owned())
                            .unwrap_or_else(|_| decoded.into_owned());
                        apply_text(
                            target,
                            &text,
                            &mut feed_title,
                            &mut feed_site_url,
                            &mut feed_updated,
                            &mut cur,
                        );
                    }
                }
            }
            Event::CData(c) => {
                if let Some((xhtml_target, _)) = xhtml_capture {
                    let escaped = escape_html_text(&c.into_inner());
                    apply_text(
                        xhtml_target,
                        &escaped,
                        &mut feed_title,
                        &mut feed_site_url,
                        &mut feed_updated,
                        &mut cur,
                    );
                } else if let Some((target, depth)) = active_target {
                    if stack.len() == depth {
                        let text = c.into_inner();
                        apply_text(
                            target,
                            &text,
                            &mut feed_title,
                            &mut feed_site_url,
                            &mut feed_updated,
                            &mut cur,
                        );
                    }
                }
            }
            Event::GeneralRef(g) => {
                if let Some((xhtml_target, _)) = xhtml_capture {
                    let raw = format!("&{};", g.into_inner());
                    let unescaped = quick_xml::escape::unescape(&raw)
                        .map(|c| c.into_owned())
                        .unwrap_or(raw);
                    let escaped = escape_html_text(&unescaped);
                    apply_text(
                        xhtml_target,
                        &escaped,
                        &mut feed_title,
                        &mut feed_site_url,
                        &mut feed_updated,
                        &mut cur,
                    );
                } else if let Some((target, depth)) = active_target {
                    if stack.len() == depth {
                        let raw = format!("&{};", g.into_inner());
                        let text = quick_xml::escape::unescape(&raw)
                            .map(|c| c.into_owned())
                            .unwrap_or(raw);
                        apply_text(
                            target,
                            &text,
                            &mut feed_title,
                            &mut feed_site_url,
                            &mut feed_updated,
                            &mut cur,
                        );
                    }
                }
            }
            Event::End(e) => {
                let full_name_q = e.name();
                let full_name: &str = full_name_q.as_ref();
                let (_, local) = split_qname(full_name);

                stack.pop();

                if let Some((xhtml_target, capture_depth)) = xhtml_capture {
                    if stack.len() < capture_depth {
                        xhtml_capture = None;
                    } else {
                        let close_tag = format!("</{}>", local);
                        apply_text(
                            xhtml_target,
                            &close_tag,
                            &mut feed_title,
                            &mut feed_site_url,
                            &mut feed_updated,
                            &mut cur,
                        );
                    }
                    buf.clear();
                    continue;
                }

                if let Some((_, target_depth)) = active_target {
                    if stack.len() < target_depth {
                        active_target = None;
                    }
                }

                if in_entry && stack.len() < entry_depth {
                    if let Some(entry) = cur.take() {
                        if raw_entries.len() < MAX_ENTRIES_PARSED {
                            raw_entries.push(entry);
                        }
                    }
                    in_entry = false;
                    entry_depth = 0;
                    active_target = None;
                }
            }
            Event::Eof => break,
            _ => {}
        }
        buf.clear();
    }

    if format == FeedFormat::Unknown {
        return Err(SourceError::coded(
            0,
            "err.rss_invalid_feed",
            ["not a valid RSS or Atom feed"],
        ));
    }

    let site_url = resolve_http_url(&feed_site_url, feed_url);
    let clean_feed_title = strip_html_tags(&feed_title).trim().to_string();
    let fallback_base_ts = parse_feed_date(&feed_updated).unwrap_or_else(Utc::now);

    let mut dated_entries: Vec<(DateTime<Utc>, FetchedRelease)> =
        Vec::with_capacity(raw_entries.len());
    for (idx, raw) in raw_entries.into_iter().enumerate() {
        if let Some(item) =
            finalize_entry(raw, feed_url, site_url.as_deref(), fallback_base_ts, idx)
        {
            dated_entries.push(item);
        }
    }
    // 截断前按发布时间降序稳定排序，防止正序/乱序 Feed 在 take(per_page) 时丢弃最新条目
    dated_entries.sort_by_key(|b| std::cmp::Reverse(b.0));
    let entries = dated_entries.into_iter().map(|(_, item)| item).collect();

    Ok(ParsedFeed {
        title: clean_feed_title,
        site_url,
        entries,
    })
}

fn is_xhtml_type(attrs: &[(String, String)]) -> bool {
    attr_value(attrs, "type").is_some_and(|t| t.trim().eq_ignore_ascii_case("xhtml"))
}

fn escape_html_text(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for ch in s.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            _ => out.push(ch),
        }
    }
    out
}

fn escape_html_attr(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for ch in s.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '"' => out.push_str("&quot;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            _ => out.push(ch),
        }
    }
    out
}

fn serialize_html_start_tag(local: &str, attrs: &[(String, String)], self_closing: bool) -> String {
    let mut out = String::with_capacity(local.len() + 16);
    out.push('<');
    out.push_str(local);
    for (k, v) in attrs {
        if k == "xmlns" || k.starts_with("xmlns:") {
            continue;
        }
        out.push(' ');
        out.push_str(k);
        out.push_str("=\"");
        out.push_str(&escape_html_attr(v));
        out.push('"');
    }
    if self_closing {
        out.push_str("/>");
    } else {
        out.push('>');
    }
    out
}

fn apply_text(
    target: Target,
    text: &str,
    feed_title: &mut String,
    feed_site_url: &mut String,
    feed_updated: &mut String,
    cur: &mut Option<RawEntry>,
) {
    match target {
        Target::FeedTitle => feed_title.push_str(text),
        Target::FeedLink => feed_site_url.push_str(text),
        Target::FeedUpdated => feed_updated.push_str(text),
        Target::EntryId => {
            if let Some(e) = cur.as_mut() {
                e.id.push_str(text);
            }
        }
        Target::EntryTitle => {
            if let Some(e) = cur.as_mut() {
                e.title.push_str(text);
            }
        }
        Target::EntryLink => {
            if let Some(e) = cur.as_mut() {
                e.link.push_str(text);
            }
        }
        Target::EntryPublished => {
            if let Some(e) = cur.as_mut() {
                e.published.push_str(text);
            }
        }
        Target::EntryUpdated => {
            if let Some(e) = cur.as_mut() {
                e.updated.push_str(text);
            }
        }
        Target::EntryContent => {
            if let Some(e) = cur.as_mut() {
                e.content.push_str(text);
            }
        }
        Target::EntrySummary => {
            if let Some(e) = cur.as_mut() {
                e.summary.push_str(text);
            }
        }
        Target::EntryAuthor => {
            if let Some(e) = cur.as_mut() {
                if let Some(last) = e.authors.last_mut() {
                    last.push_str(text);
                }
            }
        }
        Target::EntryDcCreator => {
            if let Some(e) = cur.as_mut() {
                if let Some(last) = e.dc_creators.last_mut() {
                    last.push_str(text);
                }
            }
        }
        Target::EntryItunesAuthor => {
            if let Some(e) = cur.as_mut() {
                if let Some(last) = e.itunes_authors.last_mut() {
                    last.push_str(text);
                }
            }
        }
        Target::EntryCategory => {
            if let Some(e) = cur.as_mut() {
                if let Some(last) = e.categories.last_mut() {
                    last.push_str(text);
                }
            }
        }
    }
}

fn attr_value<'a>(attrs: &'a [(String, String)], key: &str) -> Option<&'a str> {
    attrs.iter().find(|(k, _)| k == key).map(|(_, v)| v.as_str())
}

fn apply_atom_link(
    attrs: &[(String, String)],
    base_url: &str,
    dest: &mut String,
    is_alternate: &mut bool,
) {
    let Some(href) = attr_value(attrs, "href") else {
        return;
    };
    let rel = attr_value(attrs, "rel").unwrap_or("alternate");
    if rel.eq_ignore_ascii_case("self")
        || rel.eq_ignore_ascii_case("hub")
        || rel.eq_ignore_ascii_case("enclosure")
    {
        return;
    }
    let Some(resolved) = resolve_http_url(href, base_url) else {
        return;
    };
    let alt = rel.eq_ignore_ascii_case("alternate");
    if dest.is_empty() || (alt && !*is_alternate) {
        *dest = resolved;
        *is_alternate = alt;
    }
}

fn extract_atom_category(attrs: &[(String, String)]) -> Option<String> {
    let raw = attr_value(attrs, "label").or_else(|| attr_value(attrs, "term"))?;
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        None
    } else {
        Some(trimmed.to_string())
    }
}

fn extract_media_thumbnail(
    attrs: &[(String, String)],
    local: &str,
    base_url: &str,
    entry: &mut RawEntry,
) {
    if entry.thumbnail.is_some() {
        return;
    }
    let Some(url) = attr_value(attrs, "url") else {
        return;
    };
    let is_image = match local {
        "thumbnail" => true,
        "enclosure" => attr_value(attrs, "type")
            .is_some_and(|t| t.to_ascii_lowercase().starts_with("image/")),
        "content" => {
            attr_value(attrs, "medium").is_some_and(|m| m.eq_ignore_ascii_case("image"))
                || attr_value(attrs, "type")
                    .is_some_and(|t| t.to_ascii_lowercase().starts_with("image/"))
        }
        _ => false,
    };
    if is_image {
        entry.thumbnail = resolve_http_url(url, base_url);
    }
}

fn pick_author(raw: &RawEntry) -> Option<String> {
    let clean_list = |items: &[String]| -> Vec<String> {
        let mut out = Vec::new();
        for item in items {
            let cleaned = strip_html_tags(item).trim().to_string();
            if !cleaned.is_empty() && !out.contains(&cleaned) {
                out.push(cleaned);
            }
        }
        out
    };
    for candidate in [&raw.dc_creators, &raw.authors, &raw.itunes_authors] {
        let cleaned = clean_list(candidate);
        if !cleaned.is_empty() {
            return Some(cleaned.join(", "));
        }
    }
    None
}

fn finalize_entry(
    raw: RawEntry,
    feed_url: &str,
    site_url: Option<&str>,
    fallback_base_ts: DateTime<Utc>,
    idx: usize,
) -> Option<(DateTime<Utc>, FetchedRelease)> {
    let html_url = resolve_http_url(&raw.link, feed_url)
        .or_else(|| site_url.map(ToOwned::to_owned))
        .unwrap_or_else(|| feed_url.to_string());

    let author = pick_author(&raw);

    let raw_body = if !raw.content.trim().is_empty() {
        raw.content
    } else {
        raw.summary
    };
    let body_md = html_to_markdown(&raw_body, Some(&html_url));
    let body = if body_md.is_empty() {
        None
    } else {
        Some(body_md)
    };

    let clean_title = strip_html_tags(&raw.title).trim().to_string();
    let name = if !clean_title.is_empty() {
        clean_title
    } else if let Some(b) = body.as_deref() {
        let first_line = b.lines().find(|l| !l.trim().is_empty()).unwrap_or("").trim();
        let truncated: String = first_line.chars().take(80).collect();
        if truncated.is_empty() {
            html_url.clone()
        } else {
            truncated
        }
    } else if !raw.id.trim().is_empty() {
        raw.id.trim().to_string()
    } else {
        return None;
    };

    let published_dt = parse_feed_date(&raw.published)
        .or_else(|| parse_feed_date(&raw.updated))
        .unwrap_or_else(|| fallback_base_ts - Duration::seconds(idx as i64));
    let published = published_dt.to_rfc3339();

    let raw_id = raw.id.trim();
    let tag = if !raw_id.is_empty() {
        normalize_tag(raw_id)
    } else if !raw.link.trim().is_empty() {
        normalize_tag(raw.link.trim())
    } else {
        let seed = format!("{}\0{}\0{}", name, published, html_url);
        hash_tag(&seed, 16)
    };

    let mut categories: Vec<String> = raw
        .categories
        .into_iter()
        .map(|c| strip_html_tags(&c).trim().to_string())
        .filter(|c| !c.is_empty())
        .collect();
    categories.dedup();
    categories.truncate(10);

    Some((
        published_dt,
        FetchedRelease {
            tag,
            name,
            html_url,
            published,
            prerelease: false,
            body,
            extra: SourceExtraMetadata::Rss {
                site_url: site_url.map(ToOwned::to_owned),
                author,
                categories,
                thumbnail: raw.thumbnail,
            },
        },
    ))
}

fn normalize_tag(raw: &str) -> String {
    if raw.len() <= MAX_TAG_LEN {
        raw.to_string()
    } else {
        hash_tag(raw, 32)
    }
}

fn hash_tag(seed: &str, hex_len: usize) -> String {
    let mut hasher = Sha256::new();
    hasher.update(seed.as_bytes());
    let digest = hasher.finalize();
    let hex: String = digest.iter().map(|b| format!("{:02x}", b)).collect();
    format!("hash:{}", &hex[..hex_len.min(hex.len())])
}

pub fn parse_feed_date(raw: &str) -> Option<DateTime<Utc>> {
    let s = raw.trim();
    if s.is_empty() {
        return None;
    }
    if let Ok(dt) = DateTime::parse_from_rfc3339(s) {
        return Some(dt.with_timezone(&Utc));
    }
    if let Ok(dt) = DateTime::parse_from_rfc2822(s) {
        return Some(dt.with_timezone(&Utc));
    }
    // 兼容常见非标准格式：RFC2822 带 GMT/UTC 缩写或无秒数、YYYY-MM-DD HH:MM:SS、YYYY-MM-DD
    let normalized = s
        .replace(" GMT", " +0000")
        .replace(" UTC", " +0000")
        .replace(" UT", " +0000");
    if let Ok(dt) = DateTime::parse_from_rfc2822(&normalized) {
        return Some(dt.with_timezone(&Utc));
    }
    // 兼容星期缩写写错或省略星期的 RFC2822 日期（如 "01 Dec 2026 00:00:00 +0000"）
    let without_weekday = normalized
        .split_once(',')
        .map(|(_, rest)| rest.trim())
        .unwrap_or(normalized.as_str());
    for fmt in ["%d %b %Y %H:%M:%S %z", "%d %b %Y %H:%M %z"] {
        if let Ok(dt) = DateTime::parse_from_str(without_weekday, fmt) {
            return Some(dt.with_timezone(&Utc));
        }
    }
    for fmt in [
        "%Y-%m-%d %H:%M:%S",
        "%Y-%m-%dT%H:%M:%S",
        "%Y/%m/%d %H:%M:%S",
    ] {
        if let Ok(ndt) = NaiveDateTime::parse_from_str(s, fmt) {
            return Some(ndt.and_utc());
        }
    }
    if let Ok(nd) = NaiveDate::parse_from_str(s, "%Y-%m-%d") {
        return nd.and_hms_opt(0, 0, 0).map(|ndt| ndt.and_utc());
    }
    None
}

fn is_html_tag_starter(bytes: &[u8], lt_pos: usize) -> bool {
    bytes
        .get(lt_pos + 1)
        .is_some_and(|&b| b.is_ascii_alphabetic() || matches!(b, b'/' | b'!' | b'?'))
}

pub(crate) fn strip_html_tags(input: &str) -> String {
    let bytes = input.as_bytes();
    let mut out = String::with_capacity(input.len());
    let mut i = 0usize;

    while i < bytes.len() {
        if bytes[i] == b'<' {
            if input[i..].starts_with("<!--") {
                if let Some(end_rel) = input[i + 4..].find("-->") {
                    i = i + 4 + end_rel + 3;
                    continue;
                }
                break;
            }
            if is_html_tag_starter(bytes, i) {
                if let Some(tag_end) = find_html_tag_end(input, i) {
                    i = tag_end + 1;
                    continue;
                }
            }
            // 纯文本中的 `<`（例如 "Why a < b in Rust"）：保留字符而不吞噬后续内容
            out.push('<');
            i += 1;
        } else {
            let next_lt = input[i..].find('<').map(|p| i + p).unwrap_or(bytes.len());
            out.push_str(&input[i..next_lt]);
            i = next_lt;
        }
    }
    decode_html_entities(&out)
}

fn decode_html_entities(input: &str) -> String {
    let pre = input.replace("&nbsp;", " ");
    quick_xml::escape::unescape(&pre)
        .map(|c| c.into_owned())
        .unwrap_or(pre)
}

fn escape_markdown_url(url: &str) -> String {
    let mut out = String::with_capacity(url.len());
    for ch in url.chars() {
        match ch {
            '(' => out.push_str("%28"),
            ')' => out.push_str("%29"),
            '\\' => out.push_str("%5C"),
            c if c.is_whitespace() => out.push_str("%20"),
            c => out.push(c),
        }
    }
    out
}

fn push_body_text(out: &mut String, text: &str, in_pre: bool, escape_brackets: bool) {
    if in_pre {
        out.push_str(text);
        return;
    }
    // 非代码块折叠连续空白为单空格，避免 HTML 缩进触发 Markdown 4 空格代码块
    let mut prev_space = out.ends_with([' ', '\n']);
    for ch in text.chars() {
        if ch.is_whitespace() {
            if !prev_space {
                out.push(' ');
                prev_space = true;
            }
        } else {
            if escape_brackets && matches!(ch, '[' | ']') {
                out.push('\\');
            }
            out.push(ch);
            prev_space = false;
        }
    }
}

/// 轻量 HTML → Markdown 清洗器：
/// - 剥离注释与 script/style/iframe/noscript（正确处理自闭合标签）
/// - 转换标题、段落、换行、列表、引用、代码块、链接与图片（相对路径补全、URL 括号转义）
/// - 压缩多余空行并限制最大体积（200KB）
pub fn html_to_markdown(raw: &str, base_url: Option<&str>) -> String {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return String::new();
    }
    if !trimmed.contains('<') {
        return truncate_utf8(&decode_html_entities(trimmed), MAX_BODY_BYTES)
            .trim()
            .to_string();
    }

    let mut out = String::with_capacity(trimmed.len().min(MAX_BODY_BYTES));
    let mut i = 0usize;
    let bytes = trimmed.as_bytes();
    let mut skip_tag: Option<&'static str> = None;
    let mut in_pre = false;
    // 记录活动链接：(resolved_href, 写入 `[` 时的 out 字节偏移)
    let mut link_stack: Vec<Option<(String, usize)>> = Vec::new();

    while i < bytes.len() && out.len() < MAX_BODY_BYTES {
        if bytes[i] == b'<' {
            // HTML 注释内可含 `>`（如 `<!-- a > b -->`），必须匹配到 `-->`
            if trimmed[i..].starts_with("<!--") {
                if let Some(end_rel) = trimmed[i + 4..].find("-->") {
                    i = i + 4 + end_rel + 3;
                    continue;
                }
                break;
            }

            let tag_end_opt = if is_html_tag_starter(bytes, i) {
                find_html_tag_end(trimmed, i)
            } else {
                None
            };

            let Some(tag_end) = tag_end_opt else {
                if skip_tag.is_none() {
                    let in_active_link = link_stack.iter().any(Option::is_some);
                    push_body_text(&mut out, "<", in_pre, in_active_link);
                }
                i += 1;
                continue;
            };

            let tag_raw = &trimmed[i + 1..tag_end];
            i = tag_end + 1;

            let tag_trimmed = tag_raw.trim();
            if tag_trimmed.starts_with('!') || tag_trimmed.starts_with('?') {
                continue;
            }
            let is_close = tag_trimmed.starts_with('/');
            let is_self_closing = !is_close && tag_trimmed.ends_with('/');
            let body = tag_trimmed.trim_start_matches('/').trim_end_matches('/').trim();
            let name_end = body
                .find(|c: char| c.is_ascii_whitespace() || c == '/')
                .unwrap_or(body.len());
            let tag_name = body[..name_end].to_ascii_lowercase();
            let attrs_str = &body[name_end..];

            if let Some(skip) = skip_tag {
                if is_close && tag_name == skip {
                    skip_tag = None;
                }
                continue;
            }

            if !is_close {
                match tag_name.as_str() {
                    "script" => {
                        if !is_self_closing {
                            skip_tag = Some("script");
                        }
                        continue;
                    }
                    "style" => {
                        if !is_self_closing {
                            skip_tag = Some("style");
                        }
                        continue;
                    }
                    "iframe" => {
                        if !is_self_closing {
                            skip_tag = Some("iframe");
                        }
                        continue;
                    }
                    "noscript" => {
                        if !is_self_closing {
                            skip_tag = Some("noscript");
                        }
                        continue;
                    }
                    "h1" => out.push_str("\n\n# "),
                    "h2" => out.push_str("\n\n## "),
                    "h3" => out.push_str("\n\n### "),
                    "h4" | "h5" | "h6" => out.push_str("\n\n#### "),
                    "p" | "div" | "section" | "article" | "tr" => out.push_str("\n\n"),
                    "br" => out.push('\n'),
                    "hr" => out.push_str("\n\n"),
                    "li" => out.push_str("\n- "),
                    "blockquote" => out.push_str("\n\n> "),
                    "pre" if !is_self_closing => {
                        in_pre = true;
                        out.push_str("\n\n```\n");
                    }
                    "code" if !in_pre && !is_self_closing => out.push('`'),
                    "strong" | "b" if !is_self_closing => out.push_str("**"),
                    "em" | "i" if !is_self_closing => out.push('*'),
                    "a" if !is_self_closing => {
                        let attrs = parse_html_attrs(attrs_str);
                        let href = attr_value(&attrs, "href").and_then(|h| {
                            let h = decode_html_entities(h);
                            match base_url {
                                Some(base) => resolve_http_url(&h, base),
                                None => resolve_http_url(&h, "https://invalid.local"),
                            }
                        });
                        if let Some(resolved) = href {
                            let bracket_pos = out.len();
                            out.push('[');
                            link_stack.push(Some((resolved, bracket_pos)));
                        } else {
                            link_stack.push(None);
                        }
                    }
                    "img" => {
                        let attrs = parse_html_attrs(attrs_str);
                        if let Some(src) = attr_value(&attrs, "src").and_then(|s| {
                            let s = decode_html_entities(s);
                            match base_url {
                                Some(base) => resolve_http_url(&s, base),
                                None => resolve_http_url(&s, "https://invalid.local"),
                            }
                        }) {
                            let alt = attr_value(&attrs, "alt")
                                .map(|a| decode_html_entities(a).replace(['[', ']'], ""))
                                .unwrap_or_default();
                            out.push_str(&format!("\n\n![{}]({})\n\n", alt, escape_markdown_url(&src)));
                        }
                    }
                    _ => {}
                }
            } else {
                match tag_name.as_str() {
                    "h1" | "h2" | "h3" | "h4" | "h5" | "h6" | "p" | "blockquote" | "ul" | "ol" => {
                        out.push_str("\n\n");
                    }
                    "pre" if in_pre => {
                        in_pre = false;
                        out.push_str("\n```\n\n");
                    }
                    "code" if !in_pre => out.push('`'),
                    "strong" | "b" => out.push_str("**"),
                    "em" | "i" => out.push('*'),
                    "a" => {
                        if let Some(Some((href, _))) = link_stack.pop() {
                            out.push_str(&format!("]({})", escape_markdown_url(&href)));
                        }
                    }
                    _ => {}
                }
            }
        } else {
            let next_lt = trimmed[i..].find('<').map(|p| i + p).unwrap_or(bytes.len());
            if skip_tag.is_none() {
                let text = decode_html_entities(&trimmed[i..next_lt]);
                let in_active_link = link_stack.iter().any(Option::is_some);
                push_body_text(&mut out, &text, in_pre, in_active_link);
            }
            i = next_lt;
        }
    }

    // 逆序移除因提前截断或源 HTML 缺失 `</a>` 残留的孤立 `[`
    while let Some(entry) = link_stack.pop() {
        if let Some((_, bracket_pos)) = entry {
            if out.as_bytes().get(bracket_pos) == Some(&b'[') {
                out.remove(bracket_pos);
            }
        }
    }
    if in_pre {
        out.push_str("\n```\n");
    }

    // 清理多余空行（最多连续 1 个空行）并去除每行首尾多余空格（非代码块）
    let mut cleaned = String::with_capacity(out.len());
    let mut blank_run = 0usize;
    let mut in_fence = false;
    for line in out.lines() {
        let is_fence = line.trim_start().starts_with("```");
        if is_fence {
            in_fence = !in_fence;
            blank_run = 0;
            cleaned.push_str(line.trim());
            cleaned.push('\n');
            continue;
        }
        if in_fence {
            cleaned.push_str(line);
            cleaned.push('\n');
            continue;
        }
        let l = line.trim();
        if l.is_empty() {
            blank_run += 1;
            if blank_run <= 1 && !cleaned.is_empty() {
                cleaned.push('\n');
            }
        } else {
            blank_run = 0;
            cleaned.push_str(l);
            cleaned.push('\n');
        }
    }

    truncate_utf8(cleaned.trim(), MAX_BODY_BYTES).to_string()
}

fn truncate_utf8(s: &str, max_bytes: usize) -> &str {
    if s.len() <= max_bytes {
        return s;
    }
    let mut end = max_bytes;
    while end > 0 && !s.is_char_boundary(end) {
        end -= 1;
    }
    &s[..end]
}
