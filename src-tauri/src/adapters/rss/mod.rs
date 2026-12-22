pub mod discovery;
pub mod parser;

use std::collections::HashMap;
use std::sync::Mutex;

use crate::db::releases;
use crate::db::save::save_entries_generic_with_status;
use crate::db::settings::ProxyConfig;
use crate::db::sources::{self, Source};
use crate::db::DbPool;
use crate::error::SourceError;
use crate::http::{self, HttpClientConfig, PublicFeedFetch};
use crate::source::{FetchedRelease, SourceAdapter, SourceExtraMetadata};

/// 单次 Feed 响应体上限：5MB，防异常大文档或分块流打爆内存。
const MAX_FEED_BYTES: usize = 5 * 1024 * 1024;

type PendingFeedCache = (Option<String>, Option<String>);

#[derive(Default)]
pub struct RssAdapter {
    /// fetch 阶段解析到的新 ETag / Last-Modified 暂存于此，等 `save()` 成功落库后再提交，
    /// 避免 save 超时/失败后下一轮带着新缓存头命中 304 导致永久漏文章。
    pending_cache: Mutex<HashMap<i64, PendingFeedCache>>,
    /// `resolve_owner_with_proxy` 直连解析成功时缓存 `(normalized_url -> title)`，
    /// 供紧随其后的 `verify_and_describe_with_proxy` 复用，避免添加源时重复抓取同一 Feed。
    resolved_titles: Mutex<HashMap<String, String>>,
}

impl RssAdapter {
    async fn fetch_feed_entries(
        &self,
        db: &DbPool,
        proxy: &ProxyConfig,
        source: &Source,
        limit: usize,
        use_cache: bool,
    ) -> Result<Vec<FetchedRelease>, SourceError> {
        let source_id = source.id;
        if let Ok(mut pending) = self.pending_cache.lock() {
            pending.remove(&source_id);
        }

        let (etag, last_modified) = if use_cache {
            let db_read = db.clone();
            tokio::task::spawn_blocking(move || {
                db_read
                    .get()
                    .ok()
                    .and_then(|conn| sources::get_feed_cache(&conn, source_id).ok())
                    .unwrap_or((None, None))
            })
            .await
            .unwrap_or((None, None))
        } else {
            (None, None)
        };

        let fetched = http::fetch_public_feed(
            &feed_http_config(proxy),
            &source.owner,
            MAX_FEED_BYTES,
            etag.as_deref(),
            last_modified.as_deref(),
        )
        .await?;

        match fetched {
            PublicFeedFetch::NotModified => Ok(vec![]),
            PublicFeedFetch::Ok(ok) => {
                let text = parser::decode_feed_bytes(&ok.bytes, ok.content_type.as_deref());
                let parsed = parser::parse_feed(&text, &ok.final_url)?;
                let new_etag = ok.etag;
                let new_lm = ok.last_modified;
                if new_etag != etag || new_lm != last_modified {
                    if let Ok(mut pending) = self.pending_cache.lock() {
                        pending.insert(source_id, (new_etag, new_lm));
                    }
                }
                Ok(parsed.entries.into_iter().take(limit).collect())
            }
        }
    }
}

fn proxy_required_error() -> SourceError {
    // RssAdapter 为防 SSRF 需按跳解析 DNS 并重建带代理的客户端，禁止静默回退到无代理默认配置
    SourceError::raw(
        0,
        "err.rss_proxy_required|RSS adapter requires proxy-aware entrypoints",
    )
}

fn feed_http_config(proxy: &ProxyConfig) -> HttpClientConfig<'_> {
    HttpClientConfig {
        proxy_url: &proxy.url,
        proxy_mode: &proxy.mode,
        bearer_token: None,
        timeout_secs: 30,
        read_timeout_secs: None,
        content_type_json: false,
        set_default_auth: false,
        follow_redirects: false,
    }
}

fn display_name(owner: &str, description: Option<&str>) -> String {
    let d = description.unwrap_or("").trim();
    if !d.is_empty() {
        return d.to_string();
    }
    discovery::host_from_url(owner)
}

#[async_trait::async_trait]
impl SourceAdapter for RssAdapter {
    fn source_type(&self) -> &'static str {
        "rss"
    }

    fn notification_source_name(
        &self,
        owner: &str,
        _repo: &str,
        description: Option<&str>,
    ) -> String {
        display_name(owner, description)
    }

    fn notification_source_label(&self) -> Option<&'static str> {
        Some("RSS")
    }

    fn notification_show_tag(&self) -> bool {
        false
    }

    fn log_source_ident(
        &self,
        owner: &str,
        _repo: &str,
        description: Option<&str>,
    ) -> (String, String) {
        (display_name(owner, description), String::new())
    }

    fn log_release_tag<'a>(&self, _tag_name: &'a str, release_name: &'a str) -> &'a str {
        release_name
    }

    fn release_body_label(&self) -> &'static str {
        "Article"
    }

    async fn fetch(
        &self,
        _client: &reqwest::Client,
        _source: &Source,
        _per_page: usize,
        _token: Option<&str>,
    ) -> Result<Vec<FetchedRelease>, SourceError> {
        Err(proxy_required_error())
    }

    async fn fetch_all(
        &self,
        _client: &reqwest::Client,
        _source: &Source,
        _max_count: Option<usize>,
        _token: Option<&str>,
    ) -> Result<Vec<FetchedRelease>, SourceError> {
        Err(proxy_required_error())
    }

    async fn fetch_with_db(
        &self,
        _client: &reqwest::Client,
        db: &DbPool,
        proxy: &ProxyConfig,
        source: &Source,
        per_page: usize,
        _token: Option<&str>,
        use_cache: bool,
    ) -> Result<Vec<FetchedRelease>, SourceError> {
        self.fetch_feed_entries(db, proxy, source, per_page, use_cache)
            .await
    }

    async fn fetch_all_with_db(
        &self,
        _client: &reqwest::Client,
        db: &DbPool,
        proxy: &ProxyConfig,
        source: &Source,
        max_count: Option<usize>,
        _token: Option<&str>,
    ) -> Result<Vec<FetchedRelease>, SourceError> {
        // 历史全量拉取跳过条件请求头，避免因已有 ETag 命中 304 无法回补历史条目
        self.fetch_feed_entries(db, proxy, source, max_count.unwrap_or(usize::MAX), false)
            .await
    }

    async fn save(
        &self,
        db: &DbPool,
        source: &Source,
        data: &[FetchedRelease],
        max_count: usize,
        _client: &reqwest::Client,
    ) -> Vec<(i64, Option<String>)> {
        let db = db.clone();
        let source_id = source.id;
        let data = data.to_vec();
        let pending_cache = self
            .pending_cache
            .lock()
            .ok()
            .and_then(|mut map| map.remove(&source_id));
        tokio::task::spawn_blocking(move || {
            let conn = match db.get() {
                Ok(c) => c,
                Err(e) => {
                    log::error!("err.db_lock|{}", e);
                    return vec![];
                }
            };
            let (saved, had_db_error) = save_rss_entries_with_status(&conn, source_id, &data, max_count);
            if !had_db_error {
                if let Some((etag, lm)) = pending_cache {
                    if let Err(e) =
                        sources::update_feed_cache(&conn, source_id, etag.as_deref(), lm.as_deref())
                    {
                        log::warn!("update_feed_cache failed (source_id={}): {}", source_id, e);
                    }
                }
            }
            saved
        })
        .await
        .unwrap_or_else(|e| {
            log::error!("rss save spawn_blocking panic: {}", e);
            vec![]
        })
    }

    async fn verify_and_describe(
        &self,
        _client: &reqwest::Client,
        _owner: &str,
        _repo: &str,
        _token: Option<&str>,
    ) -> Result<String, SourceError> {
        Err(proxy_required_error())
    }

    async fn verify_and_describe_with_proxy(
        &self,
        _client: &reqwest::Client,
        proxy: &ProxyConfig,
        owner: &str,
        _repo: &str,
        _token: Option<&str>,
    ) -> Result<String, SourceError> {
        let normalized = discovery::normalize_feed_url(owner)?;
        if let Some(cached_title) = self
            .resolved_titles
            .lock()
            .ok()
            .and_then(|mut map| map.remove(&normalized))
        {
            return Ok(cached_title);
        }
        let fetched = http::fetch_public_feed(
            &feed_http_config(proxy),
            &normalized,
            MAX_FEED_BYTES,
            None,
            None,
        )
        .await?;
        let PublicFeedFetch::Ok(ok) = fetched else {
            return Ok(discovery::host_from_url(&normalized));
        };
        let text = parser::decode_feed_bytes(&ok.bytes, ok.content_type.as_deref());
        let parsed = parser::parse_feed(&text, &ok.final_url)?;
        if parsed.title.is_empty() {
            Ok(discovery::host_from_url(&ok.final_url))
        } else {
            Ok(parsed.title)
        }
    }

    async fn resolve_owner(
        &self,
        _client: &reqwest::Client,
        _owner: &str,
        _token: Option<&str>,
    ) -> Result<String, SourceError> {
        Err(proxy_required_error())
    }

    async fn resolve_owner_with_proxy(
        &self,
        _client: &reqwest::Client,
        proxy: &ProxyConfig,
        owner: &str,
        _token: Option<&str>,
    ) -> Result<String, SourceError> {
        let normalized = discovery::normalize_feed_url(owner)?;
        let fetched = http::fetch_public_feed(
            &feed_http_config(proxy),
            &normalized,
            MAX_FEED_BYTES,
            None,
            None,
        )
        .await?;
        let PublicFeedFetch::Ok(ok) = fetched else {
            return Ok(normalized);
        };
        let text = parser::decode_feed_bytes(&ok.bytes, ok.content_type.as_deref());
        if let Ok(parsed) = parser::parse_feed(&text, &ok.final_url) {
            let resolved = discovery::normalize_feed_url(&ok.final_url).unwrap_or(normalized);
            let title = if parsed.title.is_empty() {
                discovery::host_from_url(&ok.final_url)
            } else {
                parsed.title
            };
            if let Ok(mut titles) = self.resolved_titles.lock() {
                titles.insert(resolved.clone(), title);
            }
            return Ok(resolved);
        }
        if discovery::is_probably_html(ok.content_type.as_deref(), &text) {
            if let Some(discovered) =
                discovery::discover_feed_url_from_html(&text, &ok.final_url)
            {
                return discovery::normalize_feed_url(&discovered);
            }
            return Err(SourceError::key(0, "err.rss_discovery_not_found"));
        }
        Err(SourceError::coded(
            0,
            "err.rss_invalid_feed",
            ["unsupported document format"],
        ))
    }
}

#[cfg_attr(not(test), allow(dead_code))]
pub(crate) fn save_rss_entries(
    conn: &rusqlite::Connection,
    source_id: i64,
    data: &[FetchedRelease],
    max_count: usize,
) -> Vec<(i64, Option<String>)> {
    save_rss_entries_with_status(conn, source_id, data, max_count).0
}

pub(crate) fn save_rss_entries_with_status(
    conn: &rusqlite::Connection,
    source_id: i64,
    data: &[FetchedRelease],
    max_count: usize,
) -> (Vec<(i64, Option<String>)>, bool) {
    if let Some(site_url) = data.iter().find_map(|item| match &item.extra {
        SourceExtraMetadata::Rss { site_url, .. } => site_url.as_deref(),
        _ => None,
    }) {
        if let Err(e) =
            sources::set_source_config_str_if_absent(conn, source_id, "site_url", site_url)
        {
            log::warn!(
                "set_source_config_str_if_absent failed (source_id={}): {}",
                source_id,
                e
            );
        }
    }

    let entries: Vec<_> = data.iter().map(FetchedRelease::to_save_entry).collect();
    save_entries_generic_with_status(
        conn,
        source_id,
        &entries,
        max_count,
        |c, id, entry| {
            if entry.metadata.is_some() {
                let _ = releases::set_release_body_and_metadata(
                    c,
                    id,
                    entry.body.as_deref(),
                    entry.metadata.as_deref(),
                );
            }
        },
        |c, sid, entry| {
            if entry.metadata.is_some() {
                let _ = releases::update_release_metadata(
                    c,
                    sid,
                    &entry.tag,
                    entry.body.as_deref(),
                    entry.metadata.as_deref(),
                );
            }
        },
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::init::init_memory_db;

    fn make_url(scheme: &str, host: &str, path: &str) -> String {
        format!("{scheme}://{host}{path}")
    }

    fn sample_rss_20(base: &str) -> String {
        format!(
            r#"<?xml version="1.0" encoding="UTF-8"?>
<rss version="2.0" xmlns:content="urn:rss:content" xmlns:dc="urn:rss:dc" xmlns:media="urn:rss:media">
  <channel>
    <title>Example Blog</title>
    <link>{base}/</link>
    <lastBuildDate>Mon, 21 Dec 2026 10:00:00 GMT</lastBuildDate>
    <item>
      <title>Announcing Release 1.95.0</title>
      <link>/2026/12/21/release-1.95.0.html</link>
      <guid isPermaLink="false">rel-1.95.0</guid>
      <pubDate>Mon, 21 Dec 2026 09:00:00 +0000</pubDate>
      <dc:creator>Release Team</dc:creator>
      <category>Releases</category>
      <media:thumbnail url="{base}/images/cover.png" />
      <content:encoded><![CDATA[<h2>Highlights</h2><p>Read <a href="/docs/notes">notes</a> &amp; more.</p><script>alert(1)</script>]]></content:encoded>
    </item>
  </channel>
</rss>"#
        )
    }

    fn sample_atom_10(base: &str) -> String {
        format!(
            r#"<?xml version="1.0" encoding="utf-8"?>
<feed xmlns="urn:atom">
  <title>Example Atom Feed</title>
  <link href="{base}/feed.atom" rel="self"/>
  <link href="{base}/" rel="alternate"/>
  <updated>2026-12-21T12:00:00Z</updated>
  <entry>
    <id>urn:uuid:1225c695-cfb8-4ebb-aaaa-80da344efa6a</id>
    <title>Atom Entry Title</title>
    <link rel="alternate" href="/posts/atom-entry"/>
    <published>2026-12-21T11:30:00Z</published>
    <author><name>Alice</name></author>
    <category term="tech" label="Tech"/>
    <summary type="html">&lt;p&gt;Hello &lt;strong&gt;world&lt;/strong&gt;&lt;/p&gt;</summary>
  </entry>
</feed>"#
        )
    }

    #[test]
    fn test_normalize_feed_url() {
        let raw = format!("  rss:{}  ", make_url("HTTPS", "Example.COM:443", "/feed.xml#top"));
        let expected = make_url("https", "example.com", "/feed.xml");
        assert_eq!(discovery::normalize_feed_url(&raw).unwrap(), expected);
        assert!(discovery::normalize_feed_url(&make_url("ftp", "example.com", "/feed.xml")).is_err());
        assert!(discovery::normalize_feed_url("not a url").is_err());
    }

    #[test]
    fn test_discover_feed_url_from_html() {
        let html = r#"<!doctype html>
<html>
  <head>
    <link rel="stylesheet" href="/app.css">
    <link rel="alternate" type="application/atom+xml" title="Atom" href="/atom.xml">
  </head>
  <body>Hello</body>
</html>"#;
        let base = make_url("https", "example.com", "/posts/1");
        let expected = make_url("https", "example.com", "/atom.xml");
        assert_eq!(
            discovery::discover_feed_url_from_html(html, &base).as_deref(),
            Some(expected.as_str())
        );
        assert_eq!(
            discovery::discover_feed_url_from_html("<html><head></head></html>", &base),
            None
        );
    }

    #[test]
    fn test_parse_rss_20_and_html_to_markdown() {
        let base = make_url("https", "example.com", "");
        let feed_url = format!("{base}/feed.xml");
        let xml = sample_rss_20(&base);
        let parsed = parser::parse_feed(&xml, &feed_url).unwrap();
        assert_eq!(parsed.title, "Example Blog");
        assert_eq!(parsed.site_url.as_deref(), Some(format!("{base}/").as_str()));
        assert_eq!(parsed.entries.len(), 1);
        let e = &parsed.entries[0];
        assert_eq!(e.tag, "rel-1.95.0");
        assert_eq!(e.name, "Announcing Release 1.95.0");
        assert_eq!(e.html_url, format!("{base}/2026/12/21/release-1.95.0.html"));
        assert_eq!(e.published, "2026-12-21T09:00:00+00:00");
        let body = e.body.as_deref().unwrap();
        assert!(body.contains("## Highlights"));
        assert!(body.contains(&format!("[notes]({base}/docs/notes)")));
        assert!(!body.contains("alert(1)"));
        match &e.extra {
            SourceExtraMetadata::Rss { author, categories, thumbnail, .. } => {
                assert_eq!(author.as_deref(), Some("Release Team"));
                assert_eq!(categories, &vec!["Releases".to_string()]);
                assert_eq!(thumbnail.as_deref(), Some(format!("{base}/images/cover.png").as_str()));
            }
            _ => panic!("expected SourceExtraMetadata::Rss"),
        }
    }

    #[test]
    fn test_parse_atom_10() {
        let base = make_url("https", "example.com", "");
        let feed_url = format!("{base}/feed.atom");
        let xml = sample_atom_10(&base);
        let parsed = parser::parse_feed(&xml, &feed_url).unwrap();
        assert_eq!(parsed.title, "Example Atom Feed");
        assert_eq!(parsed.site_url.as_deref(), Some(format!("{base}/").as_str()));
        assert_eq!(parsed.entries.len(), 1);
        let e = &parsed.entries[0];
        assert_eq!(e.tag, "urn:uuid:1225c695-cfb8-4ebb-aaaa-80da344efa6a");
        assert_eq!(e.name, "Atom Entry Title");
        assert_eq!(e.html_url, format!("{base}/posts/atom-entry"));
        assert!(e.body.as_deref().unwrap().contains("**world**"));
    }

    #[test]
    fn test_save_rss_entries_persists_site_url_and_dedups() {
        let base = make_url("https", "example.com", "");
        let feed_url = format!("{base}/feed.xml");
        let conn = init_memory_db().unwrap();
        let sid = sources::add_source(&conn, "rss", &feed_url, "", "Example Blog").unwrap();
        let parsed = parser::parse_feed(&sample_rss_20(&base), &feed_url).unwrap();

        let saved = save_rss_entries(&conn, sid, &parsed.entries, 10);
        assert_eq!(saved.len(), 1);

        let src = sources::get_source(&conn, sid).unwrap().unwrap();
        let cfg: serde_json::Value = serde_json::from_str(src.config.as_deref().unwrap()).unwrap();
        assert_eq!(cfg["site_url"], format!("{base}/"));

        let saved_again = save_rss_entries(&conn, sid, &parsed.entries, 10);
        assert!(saved_again.is_empty());
    }

    #[tokio::test]
    async fn test_fetch_public_feed_blocks_loopback_ssrf() {
        let proxy = ProxyConfig::default();
        let loopback = make_url("http", "127.0.0.1:8080", "/feed.xml");
        let err = http::fetch_public_feed(
            &feed_http_config(&proxy),
            &loopback,
            MAX_FEED_BYTES,
            None,
            None,
        )
        .await
        .unwrap_err();
        assert!(err.to_ipc_string().contains("private_url_blocked"));
    }

    #[tokio::test]
    async fn test_read_feed_response_304_and_etag() {
        use wiremock::matchers::{header, method, path};
        use wiremock::{Mock, MockServer, ResponseTemplate};

        let server = MockServer::start().await;
        Mock::given(method("GET"))
            .and(path("/feed.xml"))
            .and(header("If-None-Match", "\"v1\""))
            .respond_with(ResponseTemplate::new(304))
            .mount(&server)
            .await;

        let client = http::test_client();
        let url = format!("{}/feed.xml", server.uri());
        let resp = client
            .get(&url)
            .header(reqwest::header::IF_NONE_MATCH, "\"v1\"")
            .send()
            .await
            .unwrap();
        let res = http::read_feed_response(resp, url, MAX_FEED_BYTES)
            .await
            .unwrap();
        assert!(matches!(res, PublicFeedFetch::NotModified));
    }

    #[test]
    fn test_normalize_feed_url_mixed_case_prefixes() {
        let target = make_url("https", "example.com", "/feed.xml");
        assert_eq!(
            discovery::normalize_feed_url(&format!("Rss:{target}")).unwrap(),
            target
        );
        assert_eq!(
            discovery::normalize_feed_url(&format!("Feed:{target}")).unwrap(),
            target
        );
    }

    #[test]
    fn test_discover_feed_url_skips_html_comments() {
        let html = r#"<html><head>
<!-- <link rel="alternate" type="application/rss+xml" href="/commented.xml"> -->
<link rel="alternate" type="application/atom+xml" href="/real.atom">
</head></html>"#;
        let base = make_url("https", "example.com", "/");
        assert_eq!(
            discovery::discover_feed_url_from_html(html, &base).as_deref(),
            Some(make_url("https", "example.com", "/real.atom").as_str())
        );
    }

    #[test]
    fn test_parse_feed_sorts_newest_first_before_truncation() {
        let base = make_url("https", "example.com", "");
        let feed_url = format!("{base}/feed.xml");
        // 按时间正序输出（旧在前、新在后）
        let xml = format!(
            r#"<?xml version="1.0" encoding="UTF-8"?>
<rss version="2.0"><channel><title>Asc Blog</title>
  <item><title>Oldest</title><guid>1</guid><link>{base}/1</link><pubDate>Tue, 01 Dec 2026 00:00:00 GMT</pubDate></item>
  <item><title>Middle</title><guid>2</guid><link>{base}/2</link><pubDate>Wed, 02 Dec 2026 00:00:00 GMT</pubDate></item>
  <item><title>Newest</title><guid>3</guid><link>{base}/3</link><pubDate>Thu, 03 Dec 2026 00:00:00 GMT</pubDate></item>
</channel></rss>"#
        );
        let parsed = parser::parse_feed(&xml, &feed_url).unwrap();
        let top2: Vec<&str> = parsed.entries.iter().take(2).map(|e| e.name.as_str()).collect();
        assert_eq!(top2, vec!["Newest", "Middle"]);
    }

    #[test]
    fn test_parse_atom_xhtml_and_source_isolation() {
        let base = make_url("https", "example.com", "");
        let feed_url = format!("{base}/atom.xml");
        let xml = format!(
            r#"<?xml version="1.0" encoding="utf-8"?>
<feed xmlns="http://www.w3.org/2005/Atom">
  <title>Aggregated Feed</title>
  <entry>
    <id>entry-main-1</id>
    <title>Main Entry</title>
    <link rel="alternate" href="{base}/main-1"/>
    <published>2026-12-21T12:00:00Z</published>
    <source>
      <id>upstream-feed-id</id>
      <title>Upstream Source Title</title>
      <updated>2020-01-01T00:00:00Z</updated>
      <link rel="alternate" href="{base}/upstream"/>
    </source>
    <content type="xhtml">
      <div xmlns="http://www.w3.org/1999/xhtml">
        <p>Intro <a href="/doc">Doc</a></p>
        <title>Inner XHTML Title</title>
        <p>After inner title tag</p>
      </div>
    </content>
  </entry>
</feed>"#
        );
        let parsed = parser::parse_feed(&xml, &feed_url).unwrap();
        assert_eq!(parsed.entries.len(), 1);
        let e = &parsed.entries[0];
        assert_eq!(e.tag, "entry-main-1");
        assert_eq!(e.name, "Main Entry");
        assert_eq!(e.html_url, format!("{base}/main-1"));
        let body = e.body.as_deref().unwrap();
        assert!(body.contains(&format!("[Doc]({base}/doc)")));
        assert!(body.contains("After inner title tag"));
    }

    #[test]
    fn test_parse_rss_namespace_textinput_and_author_isolation() {
        let base = make_url("https", "example.com", "");
        let feed_url = format!("{base}/rss.xml");
        let xml = format!(
            r#"<?xml version="1.0" encoding="UTF-8"?>
<rss version="2.0" xmlns:dc="http://purl.org/dc/elements/1.1/" xmlns:media="http://search.yahoo.com/mrss/" xmlns:itunes="http://www.itunes.com/dtds/podcast-1.0.dtd">
  <channel>
    <textInput>
      <title>Search Box</title>
      <link>{base}/search</link>
    </textInput>
    <title>Real Channel</title>
    <link>{base}/home</link>
    <item>
      <title>Real Post</title>
      <link>{base}/post/1</link>
      <guid>post-1</guid>
      <author>author@example.com</author>
      <dc:creator>Alice</dc:creator>
      <itunes:author>Podcast Host</itunes:author>
      <description>Real summary</description>
      <media:group>
        <media:title>Video Mirror Title</media:title>
        <media:description>Video Mirror Desc</media:description>
        <media:thumbnail url="{base}/thumb.jpg"/>
      </media:group>
    </item>
  </channel>
</rss>"#
        );
        let parsed = parser::parse_feed(&xml, &feed_url).unwrap();
        assert_eq!(parsed.title, "Real Channel");
        assert_eq!(parsed.site_url.as_deref(), Some(format!("{base}/home").as_str()));
        let e = &parsed.entries[0];
        assert_eq!(e.name, "Real Post");
        assert_eq!(e.body.as_deref(), Some("Real summary"));
        match &e.extra {
            SourceExtraMetadata::Rss { author, thumbnail, .. } => {
                assert_eq!(author.as_deref(), Some("Alice"));
                assert_eq!(thumbnail.as_deref(), Some(format!("{base}/thumb.jpg").as_str()));
            }
            _ => panic!("expected rss metadata"),
        }
    }

    #[test]
    fn test_html_to_markdown_and_strip_html_edge_cases() {
        let base = make_url("https", "example.com", "");
        // 1. 纯文本 `<` 不截断标题
        assert_eq!(
            parser::strip_html_tags("Why a < b in Rust &amp; <b>C++</b>"),
            "Why a < b in Rust & C++"
        );
        // 2. 自闭合 script/iframe 不吞噬后续正文
        let html_self_close = r#"<p>Before</p><script src="x.js"/><iframe src="y.html" /><p>After</p>"#;
        let md1 = parser::html_to_markdown(html_self_close, Some(&base));
        assert!(md1.contains("Before"));
        assert!(md1.contains("After"));
        // 3. 注释内含 `>` 不泄露；属性内含 `href=` 不误匹配；等号带空格正常解析；URL 括号与链接文本 `]` 转义
        let evil = make_url("https", "evil.example", "/bad");
        let wiki = make_url("https", "example.com", "/wiki/Rust_(lang)");
        let html_attrs = format!(
            r#"<!-- a > b --><p><a title="use href='{evil}'" href = "{wiki}">Read [v1]</a></p>"#
        );
        let md2 = parser::html_to_markdown(&html_attrs, Some(&base));
        assert!(!md2.contains("b -->"));
        assert!(!md2.contains("evil.example"));
        assert!(md2.contains(&format!(r#"[Read \[v1\]]({base}/wiki/Rust_%28lang%29)"#)));
        // 4. 缺失 `</a>` 不残留孤立 `[`
        let html_unclosed = format!(r#"<a href="{base}/p">Unclosed link text"#);
        let md3 = parser::html_to_markdown(&html_unclosed, Some(&base));
        assert_eq!(md3, "Unclosed link text");
    }

    #[test]
    fn test_decode_feed_bytes_non_utf8_encodings() {
        // GBK with XML encoding declaration
        let gbk_xml = "<?xml version=\"1.0\" encoding=\"GBK\"?><rss><channel><title>中文订阅</title></channel></rss>";
        let (encoded_gbk, _, _) = encoding_rs::GBK.encode(gbk_xml);
        let decoded_gbk = parser::decode_feed_bytes(&encoded_gbk, None);
        assert!(decoded_gbk.contains("中文订阅"));

        // Shift_JIS via Content-Type charset
        let sjis_xml = "<rss><channel><title>テスト記事</title></channel></rss>";
        let (encoded_sjis, _, _) = encoding_rs::SHIFT_JIS.encode(sjis_xml);
        let decoded_sjis = parser::decode_feed_bytes(&encoded_sjis, Some("application/xml; charset=Shift_JIS"));
        assert!(decoded_sjis.contains("テスト記事"));

        // UTF-16LE with BOM
        let mut utf16 = vec![0xFF, 0xFE];
        for unit in "Hello".encode_utf16() {
            utf16.extend_from_slice(&unit.to_le_bytes());
        }
        assert_eq!(parser::decode_feed_bytes(&utf16, None), "Hello");
    }

    #[tokio::test]
    async fn test_read_feed_response_overflow_and_content_length_same_status() {
        use wiremock::matchers::{method, path};
        use wiremock::{Mock, MockServer, ResponseTemplate};

        let server = MockServer::start().await;
        Mock::given(method("GET"))
            .and(path("/big"))
            .respond_with(ResponseTemplate::new(200).set_body_bytes(vec![b'a'; 128]))
            .mount(&server)
            .await;

        let client = http::test_client();
        let url = format!("{}/big", server.uri());
        let resp = client.get(&url).send().await.unwrap();
        let err = http::read_feed_response(resp, url, 64).await.unwrap_err();
        assert_eq!(err.status(), 413);
        assert!(err.to_ipc_string().contains("err.rss_too_large"));
    }

    #[tokio::test]
    async fn test_legacy_non_proxy_methods_fail_closed() {
        let adapter = RssAdapter::default();
        let client = http::test_client();
        let conn = init_memory_db().unwrap();
        let sid = sources::add_source(&conn, "rss", "https://example.com/feed.xml", "", "").unwrap();
        let src = sources::get_source(&conn, sid).unwrap().unwrap();
        assert!(adapter.fetch(&client, &src, 10, None).await.is_err());
        assert!(adapter.fetch_all(&client, &src, Some(10), None).await.is_err());
        assert!(adapter.verify_and_describe(&client, "https://example.com/feed.xml", "", None).await.is_err());
        assert!(adapter.resolve_owner(&client, "https://example.com/feed.xml", None).await.is_err());
    }

    #[tokio::test]
    async fn test_rss_adapter_defers_cache_commit_until_save_and_reuses_resolved_title() {
        let adapter = RssAdapter::default();
        let feed_url = make_url("https", "example.com", "/feed.xml");
        let pool = crate::db::init::init_memory_pool().unwrap();
        let sid = {
            let conn = pool.get().unwrap();
            sources::add_source(&conn, "rss", &feed_url, "", "").unwrap()
        };
        let src = {
            let conn = pool.get().unwrap();
            sources::get_source(&conn, sid).unwrap().unwrap()
        };

        // 1. 模拟 fetch 暂存新 ETag，在 save() 之前数据库仍应为 None
        adapter
            .pending_cache
            .lock()
            .unwrap()
            .insert(sid, (Some("\"etag-v2\"".to_string()), Some("Mon, 21 Dec 2026 00:00:00 GMT".to_string())));
        {
            let conn = pool.get().unwrap();
            assert_eq!(sources::get_feed_cache(&conn, sid).unwrap(), (None, None));
        }

        // 2. 调用 save() 成功后才落库 ETag
        let parsed = parser::parse_feed(&sample_rss_20(&make_url("https", "example.com", "")), &feed_url).unwrap();
        let client = http::test_client();
        let saved = adapter.save(&pool, &src, &parsed.entries, 10, &client).await;
        assert_eq!(saved.len(), 1);
        {
            let conn = pool.get().unwrap();
            assert_eq!(
                sources::get_feed_cache(&conn, sid).unwrap(),
                (Some("\"etag-v2\"".to_string()), Some("Mon, 21 Dec 2026 00:00:00 GMT".to_string()))
            );
        }

        // 3. resolved_titles 命中时 verify_and_describe_with_proxy 零网络请求直接返回缓存标题
        adapter
            .resolved_titles
            .lock()
            .unwrap()
            .insert(feed_url.clone(), "Cached Feed Title".to_string());
        let title = adapter
            .verify_and_describe_with_proxy(&client, &ProxyConfig::default(), &feed_url, "", None)
            .await
            .unwrap();
        assert_eq!(title, "Cached Feed Title");
    }
}
