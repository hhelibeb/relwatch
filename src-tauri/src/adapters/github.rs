use std::collections::{HashMap, HashSet};
use std::sync::atomic::AtomicUsize;
use std::sync::{Arc, Mutex};

use rusqlite::Connection;

use crate::db::sources::{self, Source};
use crate::db::DbPool;
use crate::error::SourceError;
use crate::http::{self, IncrementalPageFetch};
use crate::source::{FetchedRelease, SourceAdapter, SourceExtraMetadata};

const GH_API_BASE: &str = "https://api.github.com";

struct PendingCache {
    expected_etag: Option<String>,
    expected_last_modified: Option<String>,
    new_etag: Option<String>,
    new_last_modified: Option<String>,
    check_prereleases: bool,
}

fn effective_check_prereleases(conn: &Connection, source_id: i64) -> bool {
    crate::db::sources::source_config_flag(conn, source_id, "check_prereleases")
        .or_else(|| {
            crate::db::settings::get_setting(conn, crate::db::settings::KEY_CHECK_PRERELEASES)
                .ok()
                .flatten()
                .map(|v| v == "true")
        })
        .unwrap_or(false)
}

#[derive(Default)]
pub struct GithubAdapter {
    /// fetch 阶段拿到的新 ETag / Last-Modified 暂存于此，待 `save()` 无 DB 错误且配置未漂移后再提交，
    /// 避免 save 失败或中途切换预发布开关后下一轮带着旧配置缓存头命中 304 导致漏版本。
    pending_cache: Mutex<HashMap<i64, PendingCache>>,
    /// 记录最近一次增量拉取是否撞到补翻页数上限仍有下一页，供 `check_one_source` 精准写 `check.partial`。
    last_truncated: Mutex<HashSet<i64>>,
}

impl GithubAdapter {
    #[allow(clippy::too_many_arguments)]
    async fn fetch_releases_with_cache(
        &self,
        client: &reqwest::Client,
        db: &DbPool,
        source: &Source,
        api_base: &str,
        per_page: usize,
        token: Option<&str>,
        use_cache: bool,
    ) -> Result<Vec<FetchedRelease>, SourceError> {
        let source_id = source.id;
        if let Ok(mut pending) = self.pending_cache.lock() {
            pending.remove(&source_id);
        }
        if let Ok(mut trunc) = self.last_truncated.lock() {
            trunc.remove(&source_id);
        }

        let (etag, last_modified) = if use_cache {
            crate::source::load_feed_cache_async(db, source_id).await
        } else {
            (None, None)
        };
        let check_pre = {
            let db_read = db.clone();
            tokio::task::spawn_blocking(move || {
                db_read
                    .get()
                    .ok()
                    .map(|conn| effective_check_prereleases(&conn, source_id))
                    .unwrap_or(false)
            })
            .await
            .unwrap_or(false)
        };

        let is_first_query = source.last_checked_at.is_none()
            || source.last_checked_at.as_deref() == Some("");
        let max_pages = if use_cache && !is_first_query {
            http::INCREMENTAL_BACKFILL_MAX_PAGES
        } else {
            1
        };

        let first_url = format!(
            "{}/repos/{}/{}/releases?per_page={}",
            api_base.trim_end_matches('/'),
            source.owner,
            source.repo,
            per_page,
        );
        let known_hits = Arc::new(AtomicUsize::new(0));
        let fetched = http::paginated_fetch_incremental(
            client,
            first_url,
            token,
            etag.as_deref(),
            last_modified.as_deref(),
            max_pages,
            |page_items| {
                let db = db.clone();
                let known_hits = known_hits.clone();
                // 与 save_releases_with_status 保持同一过滤口径：跳过无 published_at 或
                // 未启用时会被过滤的 prerelease，避免未入库预发布反复清零 known_hits 导致白翻满 5 页。
                let tags: Vec<String> = page_items
                    .iter()
                    .filter_map(parse_github_release)
                    .filter(|rel| (!rel.prerelease || check_pre) && !rel.tag.is_empty())
                    .map(|rel| rel.tag)
                    .collect();
                async move {
                    crate::source::page_needs_backfill(&db, source_id, tags, &known_hits).await
                }
            },
        )
        .await?;

        match fetched {
            IncrementalPageFetch::NotModified => Ok(vec![]),
            IncrementalPageFetch::Ok {
                items,
                etag: new_etag,
                last_modified: new_lm,
                truncated,
            } => {
                if truncated {
                    if let Ok(mut trunc) = self.last_truncated.lock() {
                        trunc.insert(source_id);
                    }
                    log::warn!(
                        "github {}/{} 增量自动补翻达到上限 {} 页仍有下一页（当前 {} 条）",
                        source.owner,
                        source.repo,
                        max_pages,
                        items.len()
                    );
                } else if use_cache && (new_etag != etag || new_lm != last_modified) {
                    if let Ok(mut pending) = self.pending_cache.lock() {
                        pending.insert(
                            source_id,
                            PendingCache {
                                expected_etag: etag,
                                expected_last_modified: last_modified,
                                new_etag,
                                new_last_modified: new_lm,
                                check_prereleases: check_pre,
                            },
                        );
                    }
                }
                Ok(items.iter().filter_map(parse_github_release).collect())
            }
        }
    }
}

#[async_trait::async_trait]
impl SourceAdapter for GithubAdapter {
    fn source_type(&self) -> &'static str {
        "github"
    }

    fn auth_kind(&self) -> crate::source::AuthKind {
        crate::source::AuthKind::GitHubToken
    }

    fn refresh_description_after_check(&self) -> bool {
        true
    }

    fn supports_incremental_backfill(&self) -> bool {
        true
    }

    fn take_incremental_truncated(&self, source_id: i64) -> bool {
        self.last_truncated
            .lock()
            .ok()
            .map(|mut set| set.remove(&source_id))
            .unwrap_or(false)
    }

    async fn fetch(
        &self,
        client: &reqwest::Client,
        source: &Source,
        per_page: usize,
        token: Option<&str>,
    ) -> Result<Vec<FetchedRelease>, SourceError> {
        fetch_releases(client, &source.owner, &source.repo, per_page, token).await
    }

    async fn fetch_with_db(
        &self,
        client: &reqwest::Client,
        db: &DbPool,
        _proxy: &crate::db::settings::ProxyConfig,
        source: &Source,
        per_page: usize,
        token: Option<&str>,
        use_cache: bool,
    ) -> Result<Vec<FetchedRelease>, SourceError> {
        self.fetch_releases_with_cache(client, db, source, GH_API_BASE, per_page, token, use_cache)
            .await
    }

    async fn fetch_all(
        &self,
        client: &reqwest::Client,
        source: &Source,
        max_count: Option<usize>,
        token: Option<&str>,
    ) -> Result<Vec<FetchedRelease>, SourceError> {
        fetch_all_releases_with_limit(client, &source.owner, &source.repo, max_count, token).await
    }

    async fn save(
        &self,
        db: &r2d2::Pool<crate::db::SqliteConnectionManager>,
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
            let (saved, had_db_error) = save_releases_with_status(&conn, source_id, &data, max_count);
            if !had_db_error {
                if let Some(cache) = pending_cache {
                    // 复查预发布配置未在 fetch→save 在途期间变更，且旧缓存头未被并发清除
                    let current_check_pre = effective_check_prereleases(&conn, source_id);
                    if current_check_pre == cache.check_prereleases {
                        if let Err(e) = sources::update_feed_cache_if_unchanged(
                            &conn,
                            source_id,
                            cache.expected_etag.as_deref(),
                            cache.expected_last_modified.as_deref(),
                            cache.new_etag.as_deref(),
                            cache.new_last_modified.as_deref(),
                        ) {
                            log::warn!("update_feed_cache failed (source_id={}): {}", source_id, e);
                        }
                    }
                }
            }
            saved
        })
        .await
        .unwrap_or_else(|e| {
            log::error!("github save spawn_blocking panic: {}", e);
            vec![]
        })
    }

    async fn verify_and_describe(
        &self,
        client: &reqwest::Client,
        owner: &str,
        repo: &str,
        token: Option<&str>,
    ) -> Result<String, SourceError> {
        fetch_repo_info(client, owner, repo, token).await
    }
}

fn parse_github_release(rel: &serde_json::Value) -> Option<FetchedRelease> {
    let published = rel["published_at"].as_str().filter(|s| !s.is_empty())?;
    Some(FetchedRelease {
        tag: rel["tag_name"].as_str().unwrap_or("").to_string(),
        name: rel["name"].as_str().unwrap_or("").to_string(),
        html_url: rel["html_url"].as_str().unwrap_or("").to_string(),
        published: published.to_string(),
        prerelease: rel["prerelease"].as_bool().unwrap_or(false),
        body: rel["body"].as_str().map(|s| s.to_string()),
        extra: SourceExtraMetadata::None,
    })
}

async fn fetch_releases_inner(
    client: &reqwest::Client,
    owner: &str,
    repo: &str,
    api_base: &str,
    per_page: usize,
    token: Option<&str>,
) -> Result<Vec<FetchedRelease>, SourceError> {
    let url = format!(
        "{}/repos/{}/{}/releases?per_page={}",
        api_base.trim_end_matches('/'),
        owner,
        repo,
        per_page,
    );
    http::fetch_page_with_retry(client, &url, token)
        .await
        .map(|(releases, _)| releases.iter().filter_map(parse_github_release).collect())
}

async fn fetch_releases_with_retry(
    client: &reqwest::Client,
    owner: &str,
    repo: &str,
    api_base: &str,
    per_page: usize,
    token: Option<&str>,
) -> Result<Vec<FetchedRelease>, SourceError> {
    fetch_releases_inner(client, owner, repo, api_base, per_page, token).await
}

pub async fn fetch_releases(
    client: &reqwest::Client,
    owner: &str,
    repo: &str,
    per_page: usize,
    token: Option<&str>,
) -> Result<Vec<FetchedRelease>, SourceError> {
    fetch_releases_with_retry(client, owner, repo, GH_API_BASE, per_page, token).await
}

pub async fn fetch_all_releases_with_limit(
    client: &reqwest::Client,
    owner: &str,
    repo: &str,
    max_count: Option<usize>,
    token: Option<&str>,
) -> Result<Vec<FetchedRelease>, SourceError> {
    fetch_all_releases_inner(client, owner, repo, GH_API_BASE, max_count, token).await
}

async fn fetch_all_releases_inner(
    client: &reqwest::Client,
    owner: &str,
    repo: &str,
    api_base: &str,
    max_count: Option<usize>,
    token: Option<&str>,
) -> Result<Vec<FetchedRelease>, SourceError> {
    let first_url = format!(
        "{}/repos/{}/{}/releases?per_page=100",
        api_base.trim_end_matches('/'),
        owner,
        repo,
    );
    let raw = http::paginated_fetch(client, first_url, max_count, token).await?;
    Ok(raw.iter().filter_map(parse_github_release).collect())
}

pub async fn fetch_repo_info(
    client: &reqwest::Client,
    owner: &str,
    repo: &str,
    token: Option<&str>,
) -> Result<String, SourceError> {
    let url = format!("https://api.github.com/repos/{}/{}", owner, repo);
    let mut req = client.get(&url);
    if let Some(t) = token {
        req = req.bearer_auth(t);
    }
    let resp = req
        .send()
        .await
        .map_err(|e| SourceError::coded(0, "err.repo_verify_failed", [e.to_string()]))?;
    if resp.status() == 404 {
        return Err(SourceError::coded(404, "err.repo_not_found", [owner, repo]));
    }
    if !resp.status().is_success() {
        let code = resp.status().as_u16();
        return Err(SourceError::coded(code, "err.repo_api_error", [code.to_string()]));
    }
    let info: serde_json::Value = crate::http::read_json_limited(resp, crate::http::MAX_JSON_BYTES)
        .await
        .map_err(|e| SourceError::raw(0, e))?;
    Ok(info["description"].as_str().unwrap_or("").to_string())
}

#[cfg(test)]
pub fn save_releases(
    conn: &Connection,
    source_id: i64,
    gh_releases: &[FetchedRelease],
    max_count: usize,
) -> Vec<(i64, Option<String>)> {
    save_releases_with_status(conn, source_id, gh_releases, max_count).0
}

fn save_releases_with_status(
    conn: &Connection,
    source_id: i64,
    gh_releases: &[FetchedRelease],
    max_count: usize,
) -> (Vec<(i64, Option<String>)>, bool) {
    let check_pre = effective_check_prereleases(conn, source_id);

    let entries: Vec<crate::db::save::SaveEntry> = gh_releases
        .iter()
        .filter(|rel| !rel.prerelease || check_pre)
        .filter(|rel| !rel.published.is_empty())
        .map(FetchedRelease::to_save_entry)
        .collect();

    crate::db::save::save_entries_generic_with_status(
        conn,
        source_id,
        &entries,
        max_count,
        |_, _, _| {},
        |_, _, _| {},
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db;
    use wiremock::matchers::{method, path, query_param, query_param_is_missing};
    use wiremock::{Mock, MockServer, ResponseTemplate};

    fn sample_releases() -> serde_json::Value {
        serde_json::json!([{
            "tag_name": "v1.0.0",
            "name": "Version 1.0.0",
            "html_url": "https://github.com/owner/repo/releases/tag/v1.0.0",
            "published_at": "2024-01-01T00:00:00Z",
            "prerelease": false,
            "body": "Some release notes"
        }])
    }

    #[tokio::test]
    async fn test_fetch_inner_200_success() {
        let mock = MockServer::start().await;
        Mock::given(method("GET"))
            .and(path("/repos/owner/repo/releases"))
            .and(query_param("per_page", "10"))
            .respond_with(ResponseTemplate::new(200).set_body_json(sample_releases()))
            .mount(&mock)
            .await;

        let client = crate::http::test_client();
        let result = fetch_releases_inner(&client, "owner", "repo", &mock.uri(), 10, None).await;
        assert!(result.is_ok());
        let releases = result.unwrap();
        assert_eq!(releases.len(), 1);
        assert_eq!(releases[0].tag, "v1.0.0");
    }

    #[tokio::test]
    async fn test_fetch_inner_403() {
        let mock = MockServer::start().await;
        Mock::given(method("GET"))
            .and(path("/repos/owner/repo/releases"))
            .respond_with(ResponseTemplate::new(403))
            .mount(&mock)
            .await;

        let client = crate::http::test_client();
        let result = fetch_releases_inner(&client, "owner", "repo", &mock.uri(), 10, None).await;

        assert!(result.is_err());
        assert_eq!(result.unwrap_err().status(), 403);
    }

    #[tokio::test]
    async fn test_fetch_with_retry_429_then_200() {
        let mock = MockServer::start().await;
        Mock::given(method("GET"))
            .and(path("/repos/owner/repo/releases"))
            .respond_with(ResponseTemplate::new(429))
            .up_to_n_times(1)
            .mount(&mock)
            .await;
        Mock::given(method("GET"))
            .and(path("/repos/owner/repo/releases"))
            .respond_with(ResponseTemplate::new(200).set_body_json(sample_releases()))
            .mount(&mock)
            .await;

        let client = crate::http::test_client();
        let result = fetch_releases_with_retry(&client, "owner", "repo", &mock.uri(), 10, None).await;
        assert!(result.is_ok());
    }

    #[tokio::test]
    async fn test_fetch_with_retry_403_no_retry() {
        let mock = MockServer::start().await;
        Mock::given(method("GET"))
            .and(path("/repos/owner/repo/releases"))
            .respond_with(ResponseTemplate::new(403))
            .mount(&mock)
            .await;

        let client = crate::http::test_client();
        let result = fetch_releases_with_retry(&client, "owner", "repo", &mock.uri(), 10, None).await;
        assert!(result.is_err());
        assert_eq!(result.unwrap_err().status(), 403);
    }

    #[tokio::test]
    async fn test_fetch_with_retry_429_exhausted() {
        let mock = MockServer::start().await;
        Mock::given(method("GET"))
            .and(path("/repos/owner/repo/releases"))
            .respond_with(ResponseTemplate::new(429))
            .mount(&mock)
            .await;

        let client = crate::http::test_client();
        let result = fetch_releases_with_retry(&client, "owner", "repo", &mock.uri(), 10, None).await;
        assert!(result.is_err());
        assert_eq!(result.unwrap_err().status(), 429);
    }

    fn releases_page(start: u32, count: u32) -> serde_json::Value {
        let items: Vec<serde_json::Value> = (start..start + count)
            .map(|i| {
                serde_json::json!({
                    "tag_name": format!("v{}", i),
                    "name": format!("Version {}", i),
                    "html_url": format!("https://github.com/o/r/releases/tag/v{}", i),
                    "published_at": format!("2024-01-{:02}T00:00:00Z", i),
                    "prerelease": false,
                    "body": format!("Release notes for v{}", i),
                })
            })
            .collect();
        serde_json::json!(items)
    }

    fn build_next_link(next_url: &str) -> String {
        format!("<{}>; rel=\"next\"", next_url)
    }

    #[tokio::test]
    async fn test_fetch_all_releases_single_page() {
        let mock = MockServer::start().await;
        Mock::given(method("GET"))
            .and(path("/repos/o/r/releases"))
            .and(query_param("per_page", "100"))
            .and(query_param_is_missing("page"))
            .respond_with(ResponseTemplate::new(200).set_body_json(releases_page(1, 3)))
            .mount(&mock)
            .await;

        let client = crate::http::test_client();
        let result = fetch_all_releases_inner(&client, "o", "r", &mock.uri(), None, None).await;
        assert!(result.is_ok());
        let releases = result.unwrap();
        assert_eq!(releases.len(), 3);
        assert_eq!(releases[0].tag, "v1");
        assert_eq!(releases[2].tag, "v3");
    }

    #[tokio::test]
    async fn test_fetch_all_releases_with_limit() {
        let mock = MockServer::start().await;
        let page2_url = format!("{}/repos/o/r/releases?per_page=100&page=2", mock.uri());

        Mock::given(method("GET"))
            .and(path("/repos/o/r/releases"))
            .and(query_param("per_page", "100"))
            .and(query_param_is_missing("page"))
            .respond_with(
                ResponseTemplate::new(200)
                    .set_body_json(releases_page(1, 3))
                    .insert_header("link", build_next_link(&page2_url)),
            )
            .mount(&mock)
            .await;

        Mock::given(method("GET"))
            .and(path("/repos/o/r/releases"))
            .and(query_param("per_page", "100"))
            .and(query_param("page", "2"))
            .respond_with(ResponseTemplate::new(200).set_body_json(releases_page(4, 3)))
            .mount(&mock)
            .await;

        let client = crate::http::test_client();
        let result = fetch_all_releases_inner(&client, "o", "r", &mock.uri(), Some(4), None).await;
        assert!(result.is_ok());
        let releases = result.unwrap();
        assert!(releases.len() >= 4, "应至少获取 4 条，实际 {}", releases.len());
        assert_eq!(releases[0].tag, "v1");
        assert_eq!(releases[3].tag, "v4");
    }

    #[tokio::test]
    async fn test_fetch_all_releases_multi_page() {
        let mock = MockServer::start().await;
        let page2_url = format!("{}/repos/o/r/releases?per_page=100&page=2", mock.uri());

        Mock::given(method("GET"))
            .and(path("/repos/o/r/releases"))
            .and(query_param("per_page", "100"))
            .and(query_param_is_missing("page"))
            .respond_with(
                ResponseTemplate::new(200)
                    .set_body_json(releases_page(1, 2))
                    .insert_header("link", build_next_link(&page2_url)),
            )
            .mount(&mock)
            .await;

        Mock::given(method("GET"))
            .and(path("/repos/o/r/releases"))
            .and(query_param("per_page", "100"))
            .and(query_param("page", "2"))
            .respond_with(ResponseTemplate::new(200).set_body_json(releases_page(3, 2)))
            .mount(&mock)
            .await;

        let client = crate::http::test_client();
        let result = fetch_all_releases_inner(&client, "o", "r", &mock.uri(), None, None).await;
        assert!(result.is_ok());
        let releases = result.unwrap();
        assert_eq!(releases.len(), 4);
        assert_eq!(releases[0].tag, "v1");
        assert_eq!(releases[3].tag, "v4");
    }

    #[tokio::test]
    async fn test_fetch_all_releases_three_pages() {
        let mock = MockServer::start().await;
        let page2_url = format!("{}/repos/o/r/releases?per_page=100&page=2", mock.uri());
        let page3_url = format!("{}/repos/o/r/releases?per_page=100&page=3", mock.uri());

        Mock::given(method("GET"))
            .and(path("/repos/o/r/releases"))
            .and(query_param("per_page", "100"))
            .and(query_param_is_missing("page"))
            .respond_with(
                ResponseTemplate::new(200)
                    .set_body_json(releases_page(1, 2))
                    .insert_header("link", build_next_link(&page2_url)),
            )
            .mount(&mock)
            .await;

        Mock::given(method("GET"))
            .and(path("/repos/o/r/releases"))
            .and(query_param("per_page", "100"))
            .and(query_param("page", "2"))
            .respond_with(
                ResponseTemplate::new(200)
                    .set_body_json(releases_page(3, 2))
                    .insert_header("link", build_next_link(&page3_url)),
            )
            .mount(&mock)
            .await;

        Mock::given(method("GET"))
            .and(path("/repos/o/r/releases"))
            .and(query_param("per_page", "100"))
            .and(query_param("page", "3"))
            .respond_with(ResponseTemplate::new(200).set_body_json(releases_page(5, 2)))
            .mount(&mock)
            .await;

        let client = crate::http::test_client();
        let result = fetch_all_releases_inner(&client, "o", "r", &mock.uri(), None, None).await;
        assert!(result.is_ok());
        let releases = result.unwrap();
        assert_eq!(releases.len(), 6);
        assert_eq!(releases[0].tag, "v1");
        assert_eq!(releases[5].tag, "v6");
    }

    #[tokio::test]
    async fn test_fetch_all_releases_api_error_stops() {
        let mock = MockServer::start().await;
        let page2_url = format!("{}/repos/o/r/releases?per_page=100&page=2", mock.uri());

        Mock::given(method("GET"))
            .and(path("/repos/o/r/releases"))
            .and(query_param("per_page", "100"))
            .and(query_param_is_missing("page"))
            .respond_with(
                ResponseTemplate::new(200)
                    .set_body_json(releases_page(1, 2))
                    .insert_header("link", build_next_link(&page2_url)),
            )
            .mount(&mock)
            .await;

        Mock::given(method("GET"))
            .and(path("/repos/o/r/releases"))
            .and(query_param("per_page", "100"))
            .and(query_param("page", "2"))
            .respond_with(ResponseTemplate::new(403))
            .mount(&mock)
            .await;

        let client = crate::http::test_client();
        let result = fetch_all_releases_inner(&client, "o", "r", &mock.uri(), None, None).await;
        assert!(result.is_err());
        assert_eq!(result.unwrap_err().status(), 403);
    }

    fn rel(tag: &str, date: &str, pre: bool, body: Option<&str>) -> FetchedRelease {
        FetchedRelease {
            tag: tag.to_string(),
            name: tag.to_string(),
            html_url: format!("https://github.com/o/r/releases/tag/{}", tag),
            published: date.to_string(),
            prerelease: pre,
            body: body.map(|s| s.to_string()),
            extra: SourceExtraMetadata::None,
        }
    }

    #[test]
    fn test_save_releases_max_count_1() {
        let conn = db::init::init_memory_db().unwrap();
        db::settings::set_setting(&conn, db::settings::KEY_CHECK_PRERELEASES, "false").unwrap();
        let sid = db::sources::add_source(&conn, "github", "o", "r", "").unwrap();

        let data = vec![
            rel("v3.0.0", "2024-03-01T00:00:00Z", false, Some("v3 body")),
            rel("v2.0.0", "2024-02-01T00:00:00Z", false, Some("v2 body")),
        ];
        let result = save_releases(&conn, sid, &data, 1);
        assert_eq!(result.len(), 1);
        assert_eq!(result[0].1.as_deref(), Some("v3 body"));
    }

    #[test]
    fn test_save_releases_max_count_3() {
        let conn = db::init::init_memory_db().unwrap();
        db::settings::set_setting(&conn, db::settings::KEY_CHECK_PRERELEASES, "false").unwrap();
        let sid = db::sources::add_source(&conn, "github", "o", "r", "").unwrap();

        let data = vec![
            rel("v3.0.0", "2024-03-01T00:00:00Z", false, Some("v3 body")),
            rel("v2.0.0", "2024-02-01T00:00:00Z", false, Some("v2 body")),
            rel("v1.0.0", "2024-01-01T00:00:00Z", false, Some("v1 body")),
        ];
        let result = save_releases(&conn, sid, &data, 3);
        assert_eq!(result.len(), 3);
        assert_eq!(result[0].1.as_deref(), Some("v3 body"));
        assert_eq!(result[1].1.as_deref(), Some("v2 body"));
        assert_eq!(result[2].1.as_deref(), Some("v1 body"));
    }

    #[test]
    fn test_save_releases_write_cap_backfills_older_unsaved_release() {
        let conn = db::init::init_memory_db().unwrap();
        db::settings::set_setting(&conn, db::settings::KEY_CHECK_PRERELEASES, "false").unwrap();
        let sid = db::sources::add_source(&conn, "github", "o", "r", "").unwrap();

        let data = vec![
            rel("v3.0.0", "2024-03-01T00:00:00Z", false, Some("v3 body")),
            rel("v2.0.0", "2024-02-01T00:00:00Z", false, Some("v2 body")),
        ];
        let result = save_releases(&conn, sid, &data, 1);
        assert_eq!(result.len(), 1);

        let result = save_releases(&conn, sid, &data, 1);
        assert_eq!(result.len(), 1);
        let mut tags: Vec<String> = db::releases::get_releases_with_state(&conn)
            .unwrap()
            .into_iter()
            .map(|r| r.tag_name)
            .collect();
        tags.sort();
        assert_eq!(tags, vec!["v2.0.0".to_string(), "v3.0.0".to_string()]);
    }

    #[test]
    fn test_save_releases_historical_skips_existing_and_continues() {
        let conn = db::init::init_memory_db().unwrap();
        db::settings::set_setting(&conn, db::settings::KEY_CHECK_PRERELEASES, "false").unwrap();
        let sid = db::sources::add_source(&conn, "github", "o", "r", "").unwrap();

        let data = vec![
            rel("v3.0.0", "2024-03-01T00:00:00Z", false, Some("v3 body")),
            rel("v2.0.0", "2024-02-01T00:00:00Z", false, Some("v2 body")),
            rel("v1.0.0", "2024-01-01T00:00:00Z", false, Some("v1 body")),
        ];
        let result = save_releases(&conn, sid, &data, 1);
        assert_eq!(result.len(), 1);

        let result = save_releases(&conn, sid, &data, 2);
        assert_eq!(result.len(), 2);
        assert_eq!(result[0].1.as_deref(), Some("v2 body"));
        assert_eq!(result[1].1.as_deref(), Some("v1 body"));
    }

    #[test]
    fn test_save_releases_skips_prerelease_when_disabled() {
        let conn = db::init::init_memory_db().unwrap();
        db::settings::set_setting(&conn, db::settings::KEY_CHECK_PRERELEASES, "false").unwrap();
        let sid = db::sources::add_source(&conn, "github", "o", "r", "").unwrap();

        let data = vec![
            rel("v4.0.0-pre", "2024-04-01T00:00:00Z", true, Some("pre body")),
            rel("v3.0.0", "2024-03-01T00:00:00Z", false, Some("v3 body")),
            rel("v2.0.0", "2024-02-01T00:00:00Z", false, Some("v2 body")),
        ];
        let result = save_releases(&conn, sid, &data, 2);
        assert_eq!(result.len(), 2);
        assert_eq!(result[0].1.as_deref(), Some("v3 body"));
        assert_eq!(result[1].1.as_deref(), Some("v2 body"));
    }

    #[test]
    fn test_save_releases_includes_prerelease_when_enabled() {
        let conn = db::init::init_memory_db().unwrap();
        db::settings::set_setting(&conn, db::settings::KEY_CHECK_PRERELEASES, "true").unwrap();
        let sid = db::sources::add_source(&conn, "github", "o", "r", "").unwrap();

        let data = vec![
            rel("v4.0.0-pre", "2024-04-01T00:00:00Z", true, Some("pre body")),
            rel("v3.0.0", "2024-03-01T00:00:00Z", false, Some("v3 body")),
            rel("v2.0.0", "2024-02-01T00:00:00Z", false, Some("v2 body")),
        ];
        let result = save_releases(&conn, sid, &data, 2);
        assert_eq!(result.len(), 2);
        assert_eq!(result[0].1.as_deref(), Some("pre body"));
        assert_eq!(result[1].1.as_deref(), Some("v3 body"));
    }

    #[test]
    fn test_intermediate_versions_all_saved_and_marked_read() {
        let conn = db::init::init_memory_db().unwrap();
        db::settings::set_setting(&conn, db::settings::KEY_CHECK_PRERELEASES, "false").unwrap();
        let sid = db::sources::add_source(&conn, "github", "example-org", "example-repo", "").unwrap();

        let data1 = vec![rel("v1.15.6", "2024-06-01T00:00:00Z", false, Some("v1.15.6 body"))];
        let r1 = save_releases(&conn, sid, &data1, 1);
        assert_eq!(r1.len(), 1);

        let data2 = vec![
            rel("v1.15.10", "2024-06-05T00:00:00Z", false, Some("v1.15.10 body")),
            rel("v1.15.9", "2024-06-04T00:00:00Z", false, Some("v1.15.9 body")),
            rel("v1.15.8", "2024-06-03T00:00:00Z", false, Some("v1.15.8 body")),
            rel("v1.15.7", "2024-06-02T00:00:00Z", false, Some("v1.15.7 body")),
            rel("v1.15.6", "2024-06-01T00:00:00Z", false, Some("v1.15.6 body")),
        ];
        let r2 = save_releases(&conn, sid, &data2, 4);
        assert_eq!(r2.len(), 4);
        assert_eq!(r2[0].1.as_deref(), Some("v1.15.10 body"));
        assert_eq!(r2[1].1.as_deref(), Some("v1.15.9 body"));
        assert_eq!(r2[2].1.as_deref(), Some("v1.15.8 body"));
        assert_eq!(r2[3].1.as_deref(), Some("v1.15.7 body"));

        if r2.len() > 1 {
            for (id, _) in r2.iter().skip(1) {
                db::releases::set_notification_state(&conn, *id, "clicked", None).unwrap();
            }
        }

        let releases = db::releases::get_releases_with_state(&conn).unwrap();
        assert_eq!(releases.len(), 5);
        let get_status = |tag: &str| -> String {
            releases
                .iter()
                .find(|r| r.tag_name == tag)
                .map(|r| r.notification_status.clone())
                .unwrap()
        };
        assert_eq!(get_status("v1.15.10"), "pending");
        assert_eq!(get_status("v1.15.9"), "clicked");
        assert_eq!(get_status("v1.15.8"), "clicked");
        assert_eq!(get_status("v1.15.7"), "clicked");
        assert_eq!(get_status("v1.15.6"), "pending");
    }

    #[test]
    fn test_intermediate_versions_not_notified_when_newer_exists() {
        let conn = db::init::init_memory_db().unwrap();
        db::settings::set_setting(&conn, db::settings::KEY_CHECK_PRERELEASES, "false").unwrap();
        let sid = db::sources::add_source(&conn, "github", "example-org", "example-repo", "").unwrap();

        let data1 = vec![rel("v1.15.10", "2024-06-05T00:00:00Z", false, Some("v1.15.10 body"))];
        let r1 = save_releases(&conn, sid, &data1, 1);
        assert_eq!(r1.len(), 1);
        assert!(!db::releases::has_newer_release(&conn, sid, "2024-06-05T00:00:00Z").unwrap_or(true));

        let data2 = vec![
            rel("v1.15.9", "2024-06-04T00:00:00Z", false, Some("v1.15.9 body")),
            rel("v1.15.7", "2024-06-02T00:00:00Z", false, Some("v1.15.7 body")),
        ];
        let r2 = save_releases(&conn, sid, &data2, 2);
        assert_eq!(r2.len(), 2);

        let latest_id = r2[0].0;
        let has_newer = db::releases::get_release(&conn, latest_id)
            .unwrap()
            .and_then(|r| db::releases::has_newer_release(&conn, sid, &r.published_at).ok())
            .unwrap_or(false);
        assert!(has_newer);

        for (id, _) in &r2 {
            db::releases::set_notification_state(&conn, *id, "clicked", None).unwrap();
        }

        let releases = db::releases::get_releases_with_state(&conn).unwrap();
        let get_status = |tag: &str| -> String {
            releases
                .iter()
                .find(|r| r.tag_name == tag)
                .map(|r| r.notification_status.clone())
                .unwrap()
        };
        assert_eq!(get_status("v1.15.9"), "clicked");
        assert_eq!(get_status("v1.15.7"), "clicked");
        assert_eq!(get_status("v1.15.10"), "pending");
        assert_eq!(releases.len(), 3);
    }

    #[tokio::test]
    async fn test_github_conditional_304_and_incremental_backfill() {
        use wiremock::matchers::header;

        let pool = db::init::init_memory_pool().unwrap();
        let source_id = {
            let conn = pool.get().unwrap();
            db::sources::add_source(&conn, "github", "owner", "repo", "").unwrap()
        };
        let client = crate::http::test_client();
        let adapter = GithubAdapter::default();

        let make_gh_json = |tags: &[(&str, &str)]| -> serde_json::Value {
            serde_json::Value::Array(
                tags.iter()
                    .map(|(tag, pub_at)| {
                        serde_json::json!({
                            "tag_name": tag,
                            "name": tag,
                            "html_url": format!("https://github.com/owner/repo/releases/tag/{}", tag),
                            "published_at": pub_at,
                            "prerelease": false,
                            "body": "notes"
                        })
                    })
                    .collect(),
            )
        };

        // 第 1 轮（首次查询）：写入 3 条已知版本，提交 ETag，不触发补翻
        let mock = MockServer::start().await;
        let page2_url = format!("{}/repos/owner/repo/releases?per_page=3&page=2", mock.uri());
        Mock::given(method("GET"))
            .and(path("/repos/owner/repo/releases"))
            .and(query_param("per_page", "3"))
            .and(query_param_is_missing("page"))
            .respond_with(
                ResponseTemplate::new(200)
                    .insert_header("etag", "W/\"gh-etag-1\"")
                    .insert_header("link", format!("<{}>; rel=\"next\"", page2_url))
                    .set_body_json(make_gh_json(&[
                        ("v1.0.3", "2025-01-03T00:00:00Z"),
                        ("v1.0.2", "2025-01-02T00:00:00Z"),
                        ("v1.0.1", "2025-01-01T00:00:00Z"),
                    ])),
            )
            .expect(1)
            .mount(&mock)
            .await;

        let src_first = {
            let conn = pool.get().unwrap();
            db::sources::get_source(&conn, source_id).unwrap().unwrap()
        };
        let first_fetched = adapter
            .fetch_releases_with_cache(&client, &pool, &src_first, &mock.uri(), 3, None, true)
            .await
            .unwrap();
        assert_eq!(first_fetched.len(), 3, "首次查询不自动补翻，只取第 1 页");
        let saved1 = adapter.save(&pool, &src_first, &first_fetched, usize::MAX, &client).await;
        assert_eq!(saved1.len(), 3);
        {
            let conn = pool.get().unwrap();
            db::sources::record_check_success(&conn, source_id, 3).unwrap();
            let (etag, _) = db::sources::get_feed_cache(&conn, source_id).unwrap();
            assert_eq!(etag.as_deref(), Some("W/\"gh-etag-1\""));
        }

        // 第 2 轮（增量，命中 304）：带 If-None-Match，零新条目且保留原 ETag
        let mock_304 = MockServer::start().await;
        Mock::given(method("GET"))
            .and(path("/repos/owner/repo/releases"))
            .and(query_param("per_page", "3"))
            .and(header("if-none-match", "W/\"gh-etag-1\""))
            .respond_with(ResponseTemplate::new(304))
            .expect(1)
            .mount(&mock_304)
            .await;

        let src_second = {
            let conn = pool.get().unwrap();
            db::sources::get_source(&conn, source_id).unwrap().unwrap()
        };
        let second_fetched = adapter
            .fetch_releases_with_cache(&client, &pool, &src_second, &mock_304.uri(), 3, None, true)
            .await
            .unwrap();
        assert!(second_fetched.is_empty());

        // 第 3 轮（增量，一口气发了 4 个新版本超过 per_page=3）：
        // 第 1 页 3 条全为新 → 自动补翻第 2 页（含 1 条新 + 2 条旧），第 3 页撞到第 3 条已知停止
        let mock_bf = MockServer::start().await;
        let bf_p2 = format!("{}/repos/owner/repo/releases?per_page=3&page=2", mock_bf.uri());
        let bf_p3 = format!("{}/repos/owner/repo/releases?per_page=3&page=3", mock_bf.uri());
        Mock::given(method("GET"))
            .and(path("/repos/owner/repo/releases"))
            .and(query_param("per_page", "3"))
            .and(query_param_is_missing("page"))
            .and(header("if-none-match", "W/\"gh-etag-1\""))
            .respond_with(
                ResponseTemplate::new(200)
                    .insert_header("etag", "W/\"gh-etag-2\"")
                    .insert_header("link", format!("<{}>; rel=\"next\"", bf_p2))
                    .set_body_json(make_gh_json(&[
                        ("v1.0.7", "2025-01-07T00:00:00Z"),
                        ("v1.0.6", "2025-01-06T00:00:00Z"),
                        ("v1.0.5", "2025-01-05T00:00:00Z"),
                    ])),
            )
            .expect(1)
            .mount(&mock_bf)
            .await;
        Mock::given(method("GET"))
            .and(path("/repos/owner/repo/releases"))
            .and(query_param("per_page", "3"))
            .and(query_param("page", "2"))
            .respond_with(
                ResponseTemplate::new(200)
                    .insert_header("link", format!("<{}>; rel=\"next\"", bf_p3))
                    .set_body_json(make_gh_json(&[
                        ("v1.0.4", "2025-01-04T00:00:00Z"),
                        ("v1.0.3", "2025-01-03T00:00:00Z"),
                        ("v1.0.2", "2025-01-02T00:00:00Z"),
                    ])),
            )
            .expect(1)
            .mount(&mock_bf)
            .await;
        Mock::given(method("GET"))
            .and(path("/repos/owner/repo/releases"))
            .and(query_param("per_page", "3"))
            .and(query_param("page", "3"))
            .respond_with(ResponseTemplate::new(200).set_body_json(make_gh_json(&[
                ("v1.0.1", "2025-01-01T00:00:00Z"),
            ])))
            .expect(1)
            .mount(&mock_bf)
            .await;

        let third_fetched = adapter
            .fetch_releases_with_cache(&client, &pool, &src_second, &mock_bf.uri(), 3, None, true)
            .await
            .unwrap();
        assert_eq!(third_fetched.len(), 7);
        let saved3 = adapter.save(&pool, &src_second, &third_fetched, usize::MAX, &client).await;
        assert_eq!(saved3.len(), 4, "被挤到第 2 页的 v1.0.4 应被自动补抓入库");
        {
            let conn = pool.get().unwrap();
            let (etag, _) = db::sources::get_feed_cache(&conn, source_id).unwrap();
            assert_eq!(etag.as_deref(), Some("W/\"gh-etag-2\""));
        }
    }

    #[tokio::test]
    async fn test_github_prerelease_does_not_reset_known_hits_and_cas_guards_etag() {
        let pool = db::init::init_memory_pool().unwrap();
        let source_id = {
            let conn = pool.get().unwrap();
            db::settings::set_setting(&conn, db::settings::KEY_CHECK_PRERELEASES, "false").unwrap();
            let sid = db::sources::add_source(&conn, "github", "owner", "repo", "").unwrap();
            let existing = vec![
                rel("v1.0.3", "2025-01-03T00:00:00Z", false, Some("n")),
                rel("v1.0.2", "2025-01-02T00:00:00Z", false, Some("n")),
                rel("v1.0.1", "2025-01-01T00:00:00Z", false, Some("n")),
            ];
            save_releases(&conn, sid, &existing, usize::MAX);
            db::sources::record_check_success(&conn, sid, 3).unwrap();
            db::sources::update_feed_cache(&conn, sid, Some("W/\"old\""), None).unwrap();
            sid
        };
        let src = {
            let conn = pool.get().unwrap();
            db::sources::get_source(&conn, source_id).unwrap().unwrap()
        };
        let client = crate::http::test_client();
        let adapter = GithubAdapter::default();

        // 稳定版之间穿插未入库的预发布：check_prereleases=false 时应忽略预发布，
        // 第 1 页内即凑满 3 条已知稳定版并停止，绝不请求第 2 页
        let mock = MockServer::start().await;
        let p2_url = format!("{}/repos/owner/repo/releases?per_page=5&page=2", mock.uri());
        Mock::given(method("GET"))
            .and(path("/repos/owner/repo/releases"))
            .and(query_param("per_page", "5"))
            .and(query_param_is_missing("page"))
            .respond_with(
                ResponseTemplate::new(200)
                    .insert_header("etag", "W/\"new\"")
                    .insert_header("link", format!("<{}>; rel=\"next\"", p2_url))
                    .set_body_json(serde_json::json!([
                        {"tag_name": "v1.0.3", "name": "v1.0.3", "html_url": "https://github.com/o/r/1", "published_at": "2025-01-03T00:00:00Z", "prerelease": false},
                        {"tag_name": "v1.0.3-rc1", "name": "rc1", "html_url": "https://github.com/o/r/rc1", "published_at": "2025-01-02T12:00:00Z", "prerelease": true},
                        {"tag_name": "v1.0.2", "name": "v1.0.2", "html_url": "https://github.com/o/r/2", "published_at": "2025-01-02T00:00:00Z", "prerelease": false},
                        {"tag_name": "v1.0.2-rc1", "name": "rc2", "html_url": "https://github.com/o/r/rc2", "published_at": "2025-01-01T12:00:00Z", "prerelease": true},
                        {"tag_name": "v1.0.1", "name": "v1.0.1", "html_url": "https://github.com/o/r/3", "published_at": "2025-01-01T00:00:00Z", "prerelease": false}
                    ])),
            )
            .expect(1)
            .mount(&mock)
            .await;

        let fetched = adapter
            .fetch_releases_with_cache(&client, &pool, &src, &mock.uri(), 5, None, true)
            .await
            .unwrap();
        assert_eq!(fetched.len(), 5);
        assert!(!adapter.take_incremental_truncated(source_id));

        // 模拟 fetch→save 在途期间用户开启全局 check_prereleases 并清空缓存：
        // save() 必须检测到配置/缓存漂移，不得将旧配置下的 W/"new" 写回库中
        {
            let conn = pool.get().unwrap();
            db::settings::set_setting(&conn, db::settings::KEY_CHECK_PRERELEASES, "true").unwrap();
            db::sources::clear_feed_cache_by_type(&conn, "github").unwrap();
        }
        adapter.save(&pool, &src, &fetched, usize::MAX, &client).await;
        {
            let conn = pool.get().unwrap();
            assert_eq!(
                db::sources::get_feed_cache(&conn, source_id).unwrap(),
                (None, None),
                "并发清缓存后 save() 不得回写旧配置对应的 ETag"
            );
        }
    }
}
