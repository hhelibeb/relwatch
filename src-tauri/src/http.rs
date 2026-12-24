use crate::error::SourceError;

/// HTTP 客户端构建配置。
pub struct HttpClientConfig<'a> {
    pub proxy_url: &'a str,
    pub proxy_mode: &'a str,
    pub bearer_token: Option<&'a str>,
    /// 总超时秒数（覆盖建连→读完响应体全程）。**0 = 不设总超时**：流式响应
    /// （SSE）下总超时会把「持续有产出但总量大」的请求中途掐断，只能靠
    /// `read_timeout_secs` 这种空闲超时兜底。
    pub timeout_secs: u64,
    /// 空闲读超时秒数：两次成功读取之间的最大间隔（None = 不设）。
    pub read_timeout_secs: Option<u64>,
    pub content_type_json: bool,
    /// 为 true 时把 `bearer_token` 作为 client 的 **default header**（对所有域名生效）。
    /// 仅 DeepSeek 这种「所有请求都打同一 API 域名」的场景可安全设 true。
    /// GitHub 监控层与 HuggingFace 共用 client 抓取时必须设 false（默认），
    /// 否则 GitHub Token 会以 default header 形式泄露给 huggingface.co。
    /// GitHub 的 token 改由 `http::fetch_page_with_retry` / `paginated_fetch` 的
    /// `token` 参数按请求设置（仅对 github 请求生效）。
    pub set_default_auth: bool,
    /// 是否跟随 HTTP 重定向（默认 true）。SSRF 防护场景（如下载任意 URL）必须传
    /// false：reqwest 自动跟随重定向时**不会**对跳转目标重新校验，攻击者可用
    /// 302 把请求导向内网。调用方需手动跟随并每跳校验（见 commands/download.rs）。
    pub follow_redirects: bool,
}

impl<'a> Default for HttpClientConfig<'a> {
    fn default() -> Self {
        Self {
            proxy_url: "",
            proxy_mode: "none",
            bearer_token: None,
            timeout_secs: 30,
            read_timeout_secs: None,
            content_type_json: false,
            set_default_auth: false,
            follow_redirects: true,
        }
    }
}

/// 通用 HTTP 客户端构建器，供 GitHub API 和 DeepSeek API 共用。
///
/// **注意**：当 `set_default_auth=false`（默认）时，`bearer_token` **不会**被设为
/// default header；调用方必须在每个需要鉴权的请求上通过 `bearer_auth` 单独设置，
/// 避免共享 client 时 token 被发给无关域名。
/// 幂等安装 rustls 全局 CryptoProvider（ring）。
///
/// reqwest 0.13 启用 `rustls-no-provider` 以复用 tauri-plugin-updater 的 ring 依赖
/// 并避开 aws-lc-sys（需 CMake），因此必须在首次构造 `reqwest::Client` 前显式安装。
pub fn ensure_rustls_crypto_provider() {
    static INIT: std::sync::Once = std::sync::Once::new();
    INIT.call_once(|| {
        // rustls 0.23 将 ring::default_provider 标为 deprecated（缺少后量子算法支持），
        // 但 tauri-plugin-updater 仍绑定 ring；此处继续复用以避免引入 aws-lc-sys/CMake 构建链。
        #[allow(deprecated)]
        let _ = rustls::crypto::ring::default_provider().install_default();
    });
}

#[cfg(test)]
pub(crate) fn test_client() -> reqwest::Client {
    ensure_rustls_crypto_provider();
    reqwest::Client::builder().no_proxy().build().unwrap()
}

pub fn build_http_client(config: HttpClientConfig) -> Result<reqwest::Client, String> {
    build_http_client_with_dns(config, &[])
}

/// 发送给外部站点的默认 User-Agent，随 `Cargo.toml` 版本号自动更新。
pub const USER_AGENT: &str = concat!("RelWatch/", env!("CARGO_PKG_VERSION"));

/// `build_http_client` + DNS 固定（`ClientBuilder::resolve_to_addrs`）。
///
/// SSRF 场景（下载任意 URL / media 网关）使用：先把目标域名解析并校验为公网 IP，
/// 再把“校验通过的那组 IP”固定给 client。这样后续请求**不会再次发起 DNS 解析**，
/// 堵住「校验时解析 A、请求时重新解析成 B」的 DNS 重绑定（TOCTOU）绕过。
///
/// `overrides`: `(域名, 已校验公网的 IP 列表)`。固定后 reqwest 只连这些 IP；
/// 连接端口不受 override 影响——此处统一填端口 0，reqwest 实际连接的端口
/// 始终由目标 URL 决定（含显式非默认端口，如 `http://host:8080`）。
fn build_http_client_with_dns(
    config: HttpClientConfig,
    overrides: &[(&str, &[std::net::IpAddr])],
) -> Result<reqwest::Client, String> {
    ensure_rustls_crypto_provider();
    let mut headers = reqwest::header::HeaderMap::new();
    if config.set_default_auth {
        if let Some(token) = config.bearer_token {
            headers.insert(
                reqwest::header::AUTHORIZATION,
                reqwest::header::HeaderValue::from_str(&format!("Bearer {}", token))
                    .map_err(|e| format!("无效的 Bearer Token: {}", e))?,
            );
        }
    }
    if config.content_type_json {
        headers.insert(
            reqwest::header::CONTENT_TYPE,
            reqwest::header::HeaderValue::from_static("application/json"),
        );
    }
    let mut builder = reqwest::Client::builder()
        .user_agent(USER_AGENT)
        .connect_timeout(std::time::Duration::from_secs(10));
    if config.timeout_secs > 0 {
        builder = builder.timeout(std::time::Duration::from_secs(config.timeout_secs));
    }
    if let Some(secs) = config.read_timeout_secs {
        builder = builder.read_timeout(std::time::Duration::from_secs(secs));
    }
    if !config.follow_redirects {
        // SSRF 防护：禁用自动重定向，调用方手动跟随并每跳重新校验目标地址
        builder = builder.redirect(reqwest::redirect::Policy::none());
    }
    if headers.is_empty() {
        // 无 headers 时不调用 default_headers（仅 user_agent）
    } else {
        builder = builder.default_headers(headers);
    }
    for (domain, ips) in overrides {
        let addrs: Vec<std::net::SocketAddr> = ips
            .iter()
            .map(|ip| std::net::SocketAddr::new(*ip, 0))
            .collect();
        builder = builder.resolve_to_addrs(domain, &addrs);
    }
    // 三态语义唯一来源（见 net::ProxyPolicy）：none/custom+空 → 直连，
    // custom → 显式代理，system/未知 → 由 reqwest 追加系统代理。
    // 代理 URL 非法（协议不支持/解析失败）时返回 i18n 错误码，由调用方翻译。
    match crate::net::ProxyPolicy::resolve(config.proxy_mode, config.proxy_url)? {
        crate::net::ProxyDecision::NoProxy => {
            builder = builder.no_proxy();
        }
        crate::net::ProxyDecision::Proxy(url) => {
            // resolve 已保证 scheme ∈ {http,https,socks5} 且 Url 可解析；
            // Proxy::all 仅在这些约束不满足时失败，此分支实际不可达，防御性兜底。
            let proxy = reqwest::Proxy::all(url.to_string())
                .map_err(|_| "err.invalid_url".to_string())?;
            builder = builder.proxy(proxy);
        }
        crate::net::ProxyDecision::System => {
            // 不设置任何 proxy，让 reqwest 使用系统代理（Windows 默认行为）
        }
    }
    builder.build().map_err(|e| e.to_string())
}

// ── 通用分页拉取 + 重试 ──

/// 从 Link header 中提取 `rel="next"` 的 URL。
/// Link header 格式:
/// `<https://api.github.com/repos/.../releases?per_page=100&page=2>; rel="next", ...`
pub fn parse_next_link(link_header: &str) -> Option<String> {
    for part in link_header.split(',') {
        let trimmed = part.trim();
        if trimmed.contains("rel=\"next\"") {
            let start = trimmed.find('<')?;
            // 从 '<' 之后再找 '>'：畸形头（如 `x><y; rel="next"`）里 '>' 可能出现在
            // '<' 之前，跨序切片会 panic，而 panic 的 fetch task 会被 handle.await 丢弃。
            let end = trimmed[start..].find('>').map(|i| start + i)?;
            if end <= start + 1 {
                return None;
            }
            return Some(trimmed[start + 1..end].to_string());
        }
    }
    None
}

/// 单页条件请求结果：支持 ETag / Last-Modified（GitHub API 304 不消耗 Rate Limit）。
#[derive(Debug)]
pub enum PageFetch {
    NotModified,
    Ok {
        items: Vec<serde_json::Value>,
        next_url: Option<String>,
        etag: Option<String>,
        last_modified: Option<String>,
    },
}

/// 增量分页拉取结果（第 1 页带条件请求，后续按需自动补翻）。
#[derive(Debug)]
pub enum IncrementalPageFetch {
    NotModified,
    Ok {
        items: Vec<serde_json::Value>,
        etag: Option<String>,
        last_modified: Option<String>,
        /// 达到增量补翻页数上限后仍有下一页，提示调用方上游窗口被截断。
        truncated: bool,
    },
}

/// 增量轮询自动补翻的页数上限（含第 1 页），避免活跃源单页吃满漏抓，同时设硬边界防失控翻页。
pub const INCREMENTAL_BACKFILL_MAX_PAGES: usize = 5;

fn extract_header_trimmed(
    headers: &reqwest::header::HeaderMap,
    name: reqwest::header::HeaderName,
) -> Option<String> {
    headers
        .get(name)
        .and_then(|v| v.to_str().ok())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
}

/// 获取单页（支持条件请求头），`token` 按请求设置 Authorization（仅作用于
/// 本次请求的 URL，不会泄露给其它域名）。HuggingFace 等无需鉴权的源传 `None`。
async fn fetch_page_conditional(
    client: &reqwest::Client,
    url: &str,
    token: Option<&str>,
    etag: Option<&str>,
    last_modified: Option<&str>,
) -> Result<PageFetch, SourceError> {
    let mut req = client.get(url);
    if let Some(t) = token {
        req = req.bearer_auth(t);
    }
    if let Some(tag) = etag.filter(|s| !s.is_empty()) {
        req = req.header(reqwest::header::IF_NONE_MATCH, tag);
    }
    if let Some(lm) = last_modified.filter(|s| !s.is_empty()) {
        req = req.header(reqwest::header::IF_MODIFIED_SINCE, lm);
    }
    let resp = req
        .send()
        .await
        .map_err(|e| describe_request_source_error(&e))?;
    if resp.status() == reqwest::StatusCode::NOT_MODIFIED {
        return Ok(PageFetch::NotModified);
    }
    let status = resp.status().as_u16();
    if !resp.status().is_success() {
        if let Some(limited) = rate_limit_error(status, resp.headers()) {
            return Err(limited);
        }
        let reason = resp.status().canonical_reason().unwrap_or("").to_string();
        return Err(SourceError::api_error(status, reason));
    }

    let next_url = resp
        .headers()
        .get("link")
        .and_then(|v| v.to_str().ok())
        .and_then(parse_next_link);
    let resp_etag = extract_header_trimmed(resp.headers(), reqwest::header::ETAG);
    let resp_lm = extract_header_trimmed(resp.headers(), reqwest::header::LAST_MODIFIED);

    let items: Vec<serde_json::Value> = read_json_limited(resp, MAX_JSON_BYTES)
        .await
        .map_err(|e| SourceError::raw(status, e))?;

    Ok(PageFetch::Ok {
        items,
        next_url,
        etag: resp_etag,
        last_modified: resp_lm,
    })
}

/// 获取单页，返回 (items, 下一页 URL)。`token` 按请求设置 Authorization（仅作用于
/// 本次请求的 URL，不会泄露给其它域名）。HuggingFace 等无需鉴权的源传 `None`。
/// 与 `huggingface::fetch_models_page` 行为一致。
async fn fetch_page(
    client: &reqwest::Client,
    url: &str,
    token: Option<&str>,
) -> Result<(Vec<serde_json::Value>, Option<String>), SourceError> {
    match fetch_page_conditional(client, url, token, None, None).await? {
        PageFetch::Ok { items, next_url, .. } => Ok((items, next_url)),
        PageFetch::NotModified => Ok((vec![], None)),
    }
}

fn rate_limit_error(status: u16, headers: &reqwest::header::HeaderMap) -> Option<SourceError> {
    if status == 401 {
        return Some(SourceError::credential_invalid(status));
    }
    let rate_limited = status == 429
        || (status == 403
            && headers
                .get("x-ratelimit-remaining")
                .and_then(|v| v.to_str().ok())
                .map(|v| v.trim() == "0")
                .unwrap_or(false));
    if !rate_limited {
        return None;
    }
    let wait_secs = headers
        .get("retry-after")
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.trim().parse::<i64>().ok())
        .or_else(|| {
            headers
                .get("x-ratelimit-reset")
                .and_then(|v| v.to_str().ok())
                .and_then(|v| v.trim().parse::<i64>().ok())
                .map(|reset| reset - chrono::Utc::now().timestamp())
        })
        .filter(|secs| *secs > 0);
    Some(match wait_secs {
        Some(secs) => SourceError::rate_limit_reset(status, secs),
        None => SourceError::rate_limit(status),
    })
}

async fn with_retry<T, F, Fut>(
    should_retry: impl Fn(&SourceError) -> bool,
    f: F,
) -> Result<T, SourceError>
where
    F: Fn() -> Fut,
    Fut: std::future::Future<Output = Result<T, SourceError>>,
{
    let config = crate::retry::RetryConfig::default();
    crate::retry::retry_with_backoff(&config, should_retry, f).await
}

pub fn describe_request_error(e: &reqwest::Error) -> String {
    describe_request_source_error(e).to_ipc_string()
}

pub fn describe_request_source_error(e: &reqwest::Error) -> SourceError {
    let key = if e.is_timeout() {
        "err.request_timeout"
    } else if e.is_connect() {
        "err.request_connect"
    } else {
        "err.request_failed"
    };
    let detail = match std::error::Error::source(e) {
        Some(cause) if !cause.to_string().is_empty() => format!("{} ({})", e, cause),
        _ => e.to_string(),
    };
    SourceError::coded(0, key, [detail])
}

fn default_should_retry(e: &SourceError) -> bool {
    if !e.should_retry_http() {
        if e.status() != 403 {
            log::warn!("请求失败(状态={}), 上游限流/凭据问题, 不重试: {}", e.status(), e);
        }
        return false;
    }
    log::warn!("请求失败(状态={}), 将重试: {}", e.status(), e);
    true
}

pub fn default_api_error(status: u16, _body: &str) -> SourceError {
    let reason = reqwest::StatusCode::from_u16(status)
        .map(|s| s.canonical_reason().unwrap_or("").to_string())
        .unwrap_or_default();
    SourceError::api_error(status, reason)
}

pub async fn get_text<B, M>(
    client: &reqwest::Client,
    url: &str,
    build_req: B,
    map_err: M,
) -> Result<String, SourceError>
where
    B: Fn(reqwest::RequestBuilder) -> reqwest::RequestBuilder,
    M: Fn(u16, &str) -> SourceError,
{
    let resp = build_req(client.get(url))
        .send()
        .await
        .map_err(|e| describe_request_source_error(&e))?;
    let status = resp.status();
    let text = read_text_limited(resp, MAX_TEXT_BYTES).await?;
    if !status.is_success() {
        return Err(map_err(status.as_u16(), &text));
    }
    Ok(text)
}

/// 文本响应体上限：XML/JSON/HTML 各源路径共用。正常 RSS feed / API 分页远小于此，
/// 上限只用于把「恶意超大响应」从内存耗尽降级为一次失败。
pub const MAX_TEXT_BYTES: usize = 16 * 1024 * 1024;

/// JSON 响应体上限：分页列表 / API JSON 响应共用（GitHub 单页 100 条 releases 的
/// JSON 最大数 MB；上限把恶意超大响应从内存耗尽降级为一次解析失败）。
pub const MAX_JSON_BYTES: usize = 16 * 1024 * 1024;

/// 读响应体为 JSON（流式累加，超限中断）。错误统一 `err.parse_failed|`
/// 前缀；需要自定义错误文案的调用方（如 deepseek）改用 `read_body_limited` 自行解析。
pub async fn read_json_limited<T: serde::de::DeserializeOwned>(
    resp: reqwest::Response,
    max_bytes: usize,
) -> Result<T, String> {
    let bytes = read_body_limited(resp, max_bytes).await.map_err(|e| match e {
        BodyReadError::Overflow(n) => {
            format!("err.parse_failed|body too large (exceeded {} bytes)", n)
        }
        BodyReadError::Transport(e) => e,
    })?;
    serde_json::from_slice(&bytes).map_err(|e| format!("err.parse_failed|{}", e))
}

/// 流式读取的失败原因：超限（可预期）或传输错误。
pub enum BodyReadError {
    Overflow(usize),
    Transport(String),
}

/// 流式累加响应体，超限立即中断（不用 `bytes()`：它先全量缓冲再判大小，
/// chunked 传输时内存已被吃光才轮到检查；逐块累加则超限即 drop 连接）。
pub async fn read_body_limited(
    resp: reqwest::Response,
    max_bytes: usize,
) -> Result<Vec<u8>, BodyReadError> {
    use futures_util::StreamExt;
    let mut stream = resp.bytes_stream();
    let mut buf: Vec<u8> = Vec::with_capacity(64 * 1024);
    while let Some(chunk) = stream.next().await {
        let chunk = chunk.map_err(|e| BodyReadError::Transport(describe_request_error(&e)))?;
        if buf.len() + chunk.len() > max_bytes {
            return Err(BodyReadError::Overflow(max_bytes));
        }
        buf.extend_from_slice(&chunk);
    }
    Ok(buf)
}

/// 读响应体为文本（流式累加，超限中断）。
/// 非 2xx 且超限时返回占位文本——错误映射器只需要状态码与错误要点，不需要完整 body。
async fn read_text_limited(
    resp: reqwest::Response,
    max_bytes: usize,
) -> Result<String, SourceError> {
    let status = resp.status();
    match read_body_limited(resp, max_bytes).await {
        Ok(bytes) => Ok(String::from_utf8_lossy(&bytes).into_owned()),
        Err(BodyReadError::Overflow(_)) if !status.is_success() => {
            Ok("<body too large>".to_string())
        }
        Err(BodyReadError::Overflow(n)) => Err(SourceError::coded(
            0,
            "err.parse_failed",
            [format!("body too large (exceeded {} bytes)", n)],
        )),
        Err(BodyReadError::Transport(e)) => Err(SourceError::raw(0, e)),
    }
}

pub async fn get_text_with_retry<B, M, R>(
    client: &reqwest::Client,
    url: &str,
    build_req: B,
    should_retry: R,
    map_err: M,
) -> Result<String, SourceError>
where
    B: Fn(reqwest::RequestBuilder) -> reqwest::RequestBuilder,
    M: Fn(u16, &str) -> SourceError,
    R: Fn(&SourceError) -> bool,
{
    with_retry(should_retry, || async {
        get_text(client, url, &build_req, &map_err).await
    })
    .await
}

pub async fn fetch_text(
    client: &reqwest::Client,
    url: &str,
) -> Result<String, SourceError> {
    get_text(client, url, |r| r, default_api_error).await
}

pub async fn fetch_text_with_retry(
    client: &reqwest::Client,
    url: &str,
) -> Result<String, SourceError> {
    get_text_with_retry(client, url, |r| r, default_should_retry, default_api_error).await
}

pub async fn fetch_page_with_retry(
    client: &reqwest::Client,
    url: &str,
    token: Option<&str>,
) -> Result<(Vec<serde_json::Value>, Option<String>), SourceError> {
    with_retry(default_should_retry, || async { fetch_page(client, url, token).await }).await
}

pub async fn fetch_page_conditional_with_retry(
    client: &reqwest::Client,
    url: &str,
    token: Option<&str>,
    etag: Option<&str>,
    last_modified: Option<&str>,
) -> Result<PageFetch, SourceError> {
    with_retry(default_should_retry, || async {
        fetch_page_conditional(client, url, token, etag, last_modified).await
    })
    .await
}

/// 分页上限：正常源（GitHub 100 条/页）远达不到；用于把「对端返回自引用 Link」
/// 从无限翻页降级为一次有界截断。
pub const MAX_PAGES: usize = 50;

/// 与首请求同源：scheme + host + 端口三者都一致才算，只比 host 会放过
/// `https://a/b` → `http://a/c` 的明文降级（Authorization 会跟着发出去）。
fn same_origin(a: &reqwest::Url, b: &reqwest::Url) -> bool {
    a.scheme() == b.scheme()
        && a.host_str() == b.host_str()
        && a.port_or_known_default() == b.port_or_known_default()
}

fn resolve_next_page_url(
    first: &reqwest::Url,
    current: &reqwest::Url,
    next_raw: &str,
    seen: &mut std::collections::HashSet<String>,
) -> Result<reqwest::Url, SourceError> {
    // Link header 允许相对地址，先 join 成绝对 URL 再校验
    let mut next = current
        .join(next_raw)
        .map_err(|_| SourceError::key(0, "err.invalid_next_url"))?;
    // fragment 不参与请求也不影响资源，留着会让 `?page=1#1`、`?page=1#2`
    // 这类 next 绕过去重，空跑至页数上限
    next.set_fragment(None);
    if !same_origin(first, &next) {
        log::warn!(
            "分页拉取中断: next_url 与首请求不同源 (首={}, next={})",
            crate::redact::redact(first.as_str()),
            crate::redact::redact(next.as_str())
        );
        return Err(SourceError::key(0, "err.invalid_next_url"));
    }
    if !seen.insert(next.to_string()) {
        log::warn!(
            "分页拉取中断: next_url 重复出现，疑似循环 ({})",
            crate::redact::redact(next.as_str())
        );
        return Err(SourceError::key(0, "err.invalid_next_url"));
    }
    Ok(next)
}

pub async fn paginated_fetch(
    client: &reqwest::Client,
    first_url: String,
    max_count: Option<usize>,
    token: Option<&str>,
) -> Result<Vec<serde_json::Value>, SourceError> {
    let mut all = Vec::new();
    let first = reqwest::Url::parse(&first_url)
        .map_err(|_| SourceError::key(0, "err.invalid_url"))?;
    let mut url = first.clone();
    let mut seen: std::collections::HashSet<String> = std::collections::HashSet::new();
    seen.insert(first.to_string());

    for page in 1..=MAX_PAGES {
        let (items, next_url) = fetch_page_with_retry(client, url.as_str(), token).await?;
        let count = items.len();
        all.extend(items);
        log::info!(
            "分页拉取 {}: 获取 {} 条{}",
            url,
            count,
            next_url.as_ref().map(|_| "，还有下一页").unwrap_or("，已完成"),
        );

        if let Some(limit) = max_count {
            if all.len() >= limit {
                log::info!("已获取 {} 条，达到上限 {}，停止翻页", all.len(), limit);
                break;
            }
        }

        let Some(next) = next_url else { break };
        url = resolve_next_page_url(&first, &url, &next, &mut seen)?;

        if page == MAX_PAGES {
            log::warn!("分页拉取达到上限 {} 页，停止翻页 (当前 {} 条)", MAX_PAGES, all.len());
        }
    }

    Ok(all)
}

/// 增量分页拉取：第 1 页附带 ETag / Last-Modified（命中 304 立即返回），
/// 若第 1 页未触达已知区域且存在 `Link: rel="next"`，则在 `max_pages` 上限内自动向后补翻。
/// 后续页不携带第 1 页条件头；任意一页请求或判定回调失败直接返回 Err，确保外层不会半截提交缓存头。
pub async fn paginated_fetch_incremental<F, Fut>(
    client: &reqwest::Client,
    first_url: String,
    token: Option<&str>,
    etag: Option<&str>,
    last_modified: Option<&str>,
    max_pages: usize,
    mut should_continue: F,
) -> Result<IncrementalPageFetch, SourceError>
where
    F: FnMut(&[serde_json::Value]) -> Fut,
    Fut: std::future::Future<Output = Result<bool, SourceError>>,
{
    let first = reqwest::Url::parse(&first_url)
        .map_err(|_| SourceError::key(0, "err.invalid_url"))?;
    let max_pages = max_pages.clamp(1, MAX_PAGES);
    let mut url = first.clone();
    let mut seen: std::collections::HashSet<String> = std::collections::HashSet::new();
    seen.insert(first.to_string());

    let (first_items, mut next_url, first_etag, first_lm) = match fetch_page_conditional_with_retry(
        client,
        url.as_str(),
        token,
        etag,
        last_modified,
    )
    .await?
    {
        PageFetch::NotModified => return Ok(IncrementalPageFetch::NotModified),
        PageFetch::Ok {
            items,
            next_url,
            etag,
            last_modified,
        } => (items, next_url, etag, last_modified),
    };

    let mut all = Vec::new();
    // 仅启用自动补翻（max_pages > 1）且存在下一页时才需要查询 DB 判断是否继续；
    // 单页模式（首次建库 / 历史单页）不走补翻，也不记为增量补翻截断。
    let mut need_more = if max_pages > 1 && next_url.is_some() && !first_items.is_empty() {
        should_continue(&first_items).await?
    } else {
        false
    };
    all.extend(first_items);

    if max_pages == 1 || !need_more || next_url.is_none() {
        return Ok(IncrementalPageFetch::Ok {
            items: all,
            etag: first_etag,
            last_modified: first_lm,
            truncated: false,
        });
    }

    let mut truncated = false;
    for page in 2..=max_pages {
        let Some(next) = next_url.take() else { break };
        url = resolve_next_page_url(&first, &url, &next, &mut seen)?;
        let (items, next_after) = fetch_page_with_retry(client, url.as_str(), token).await?;
        let empty = items.is_empty();
        next_url = next_after;
        need_more = if !empty && next_url.is_some() {
            should_continue(&items).await?
        } else {
            false
        };
        all.extend(items);

        if !need_more || next_url.is_none() {
            break;
        }
        if page == max_pages {
            truncated = true;
        }
    }

    Ok(IncrementalPageFetch::Ok {
        items: all,
        etag: first_etag,
        last_modified: first_lm,
        truncated,
    })
}

/// 判断 IP 是否属于私网/回环/链路本地/保留地址（SSRF 防护用）。
///
/// 覆盖：
/// - IPv4：`0.0.0.0/8`、`10.0.0.0/8`、`100.64.0.0/10`（CGNAT）、`127.0.0.0/8`、
///   `169.254.0.0/16`（含云元数据 `169.254.169.254`）、`172.16.0.0/12`、`192.168.0.0/16`、
///   `198.18.0.0/15`、`224.0.0.0/4`（组播）与 `240.0.0.0/4`（保留）
/// - IPv6：`::`、`::1`、`fc00::/7`（ULA）、`fe80::/10`（链路本地）、`ff00::/8`（组播），
///   以及 IPv4-mapped（`::ffff:x.x.x.x`，还原为 IPv4 判定）
pub fn is_private_or_reserved(ip: std::net::IpAddr) -> bool {
    let ip = normalize_ip(ip);
    match ip {
        std::net::IpAddr::V4(v4) => {
            let o = v4.octets();
            match o[0] {
                0 => true,                                 // 0.0.0.0/8
                10 => true,                                // 10.0.0.0/8
                100 => (64..=127).contains(&o[1]),         // 100.64.0.0/10
                127 => true,                               // 127.0.0.0/8
                169 => o[1] == 254,                        // 169.254.0.0/16
                172 => (16..=31).contains(&o[1]),          // 172.16.0.0/12
                192 => o[1] == 168,                        // 192.168.0.0/16
                198 => o[1] == 18 || o[1] == 19,           // 198.18.0.0/15
                224..=255 => true,                         // 组播 + 保留
                _ => false,
            }
        }
        std::net::IpAddr::V6(v6) => {
            v6.is_unspecified()
                || v6.is_loopback()
                || v6.is_multicast()
                || (v6.segments()[0] & 0xfe00) == 0xfc00 // fc00::/7 ULA
                || (v6.segments()[0] & 0xffc0) == 0xfe80 // fe80::/10 链路本地
        }
    }
}

/// IPv4-mapped IPv6 还原为 IPv4，避免 `::ffff:192.168.1.1` 绕过判定。
pub(crate) fn normalize_ip(ip: std::net::IpAddr) -> std::net::IpAddr {
    match ip {
        std::net::IpAddr::V6(v6) => match v6.to_ipv4_mapped() {
            Some(v4) => std::net::IpAddr::V4(v4),
            None => std::net::IpAddr::V6(v6),
        },
        v4 => v4,
    }
}

/// TUN/代理客户端的 fake-ip 段（mihomo/clash、sing-box 默认 `198.18.0.0/15`）。
///
/// 开启 fake-ip 时本地 DNS 对**所有**域名都返回这一段内的虚拟地址，地址本身不携带
/// 任何目标信息——真实目标解析发生在代理/TUN 侧。因此既不能用它判私网，也不该把它
/// 固定给 reqwest（固定后连的是虚拟地址，只能靠 TUN 的反查映射还原目标）。
fn is_fake_ip(ip: std::net::IpAddr) -> bool {
    match normalize_ip(ip) {
        std::net::IpAddr::V4(v4) => {
            let o = v4.octets();
            o[0] == 198 && (o[1] == 18 || o[1] == 19)
        }
        std::net::IpAddr::V6(_) => false,
    }
}

/// 本地专用主机名：fake-ip 环境下 DNS 结果不可用时，主机名是最后一道线索。
fn is_local_host_name(host: &str) -> bool {
    let h = host.trim_end_matches('.').to_ascii_lowercase();
    h == "localhost"
        || [".localhost", ".local", ".internal", ".lan", ".home.arpa"]
            .iter()
            .any(|suffix| h.ends_with(suffix))
}

/// 已校验的目标：域名 + 应当固定给 client 的 IP。
///
/// `ips` 恒非空（解析成功但零地址、或全部被拒都返回 Err）：只有「一定有 IP 可固定」
/// 才谈得上堵住二次解析，允许空列表等于放行。
#[derive(Debug)]
pub struct PublicTarget {
    pub host: String,
    pub ips: Vec<std::net::IpAddr>,
}

/// 校验 URL 目标为公网地址，拒绝私网/回环/链路本地/保留地址（SSRF 防护）。
///
/// 返回「目标域名 + 已通过公网校验的全部 IP」，供调用方把 IP 固定给 reqwest client
/// （`resolve_to_addrs`），使**实际连接使用的 IP 与校验通过的 IP 是同一组**——
/// 堵住「校验时 DNS 解析一次、请求时 reqwest 再解析一次」的 DNS 重绑定（TOCTOU）绕过。
///
/// - host 为 IP 字面量：直接 `is_private_or_reserved` 判定，合法时返回该 IP；
/// - host 为域名：DNS 解析**全部**地址，任一落在私网即拒绝（fail-closed）；
/// - DNS 解析失败（故障/NXDOMAIN/无网络）：**拒绝**（fail-closed）——fail-open 会放行
///   IPv6 zone-id 等无法解析的私网形式，且解析失败时请求本身也无法成功，放行没有收益；
/// - 解析结果全在 fake-ip 段：`allow_fake_ip`（即出口可能交给代理/TUN）时照旧
///   **固定**这些虚拟地址（固定不改变连接目标，见 `collect_public_ips`），且当主机名
///   本身指向本机/内网时拒绝；直连模式下 fake-ip 段与其它保留地址一样直接拒绝。
///
/// 错误统一为 `err.*` 格式（i18n 由调用方负责）。
pub async fn resolve_public_host(
    url: &str,
    allow_fake_ip: bool,
) -> Result<PublicTarget, String> {
    let parsed = reqwest::Url::parse(url).map_err(|_| "err.invalid_url".to_string())?;
    // 仅允许 http/https
    if !matches!(parsed.scheme(), "http" | "https") {
        return Err("err.invalid_url".to_string());
    }
    let Some(host) = parsed.host_str() else {
        return Err("err.invalid_url".to_string());
    };
    // host_str() 对 IPv6 字面量返回带括号形式（如 "[::1]"），去括号后统一判定
    let host = host
        .strip_prefix('[')
        .and_then(|h| h.strip_suffix(']'))
        .unwrap_or(host);
    let host = host.to_string(); // owned，避免跨 await 借用 parsed
    // IP 字面量：无需 DNS
    if let Ok(ip) = host.parse::<std::net::IpAddr>() {
        return if is_private_or_reserved(ip) {
            Err("err.private_url_blocked".to_string())
        } else {
            Ok(PublicTarget { host, ips: vec![ip] })
        };
    }
    // 域名：解析全部地址，任一私网即拒绝（fail-closed）。
    // tokio 的 lookup_host 对纯字符串只接受 IP:port 字面量，域名需传 (host, port)
    // 元组（owned String + u16，无借用）；port 不影响解析结果。
    let port = parsed.port_or_known_default().unwrap_or(443);
    let addrs = tokio::net::lookup_host((host.clone(), port))
        .await
        .map_err(|e| format!("err.dns_resolve_failed|{}", e))?;
    let (verified, all_fake) = collect_public_ips(addrs.map(|a| a.ip()), allow_fake_ip)?;
    // fake-ip 下公网域名也解析成虚拟地址，无法再区分本地名与远端名：
    // 主机名本身明显指向本机/内网时直接拒绝，避免借 fake-ip 绕回环/内网。
    if all_fake && is_local_host_name(&host) {
        return Err("err.private_url_blocked".to_string());
    }
    Ok(PublicTarget { host, ips: verified })
}

/// 把一组 DNS 解析结果收敛为「已通过公网校验、应当固定给 client 的 IP 列表」。
///
/// - fake-ip 段地址在 `allow_fake_ip` 时**保留并固定**（理由见下），不参与私网判定；
///   **直连时不予豁免**——`198.18.0.0/15` 本就属保留段，公网权威 DNS 不应返回；
/// - 其余地址任一落在私网/保留段 → 整批拒绝，不看其余地址；
/// - 解析成功但一个地址都没返回 → 拒绝（否则会把空列表固定给 client，
///   语义上等于"校验通过"，与 fail-closed 自述不符）。
///
/// 返回值第二项为「全部答案都是 fake-ip 段」，供调用方再做主机名判定。
///
/// # fake-ip 为什么必须固定而不是丢弃
///
/// TUN 的虚拟地址本身不携带目标信息，真实目标由 TUN 按「IP → 域名」映射转发；固定与
/// 否，reqwest 最终连接的都是这个虚拟地址，固定并不改变连接目标。丢弃固定却把
/// 「首答全落 fake-ip 段 → 本函数返回空列表 → reqwest 连接前再解析一次」的窗口留给
/// 攻击者，正是 DNS 重绑定（TOCTOU）的入口。故 fake-ip 一律固定，`ips` 永不为空。
fn collect_public_ips<I: IntoIterator<Item = std::net::IpAddr>>(
    addrs: I,
    allow_fake_ip: bool,
) -> Result<(Vec<std::net::IpAddr>, bool), String> {
    let mut verified = Vec::new();
    let mut total = 0usize;
    let mut all_fake = true;
    for ip in addrs {
        total += 1;
        let ip = normalize_ip(ip);
        if allow_fake_ip && is_fake_ip(ip) {
            if !verified.contains(&ip) {
                verified.push(ip);
            }
            continue;
        }
        all_fake = false;
        if is_private_or_reserved(ip) {
            return Err("err.private_url_blocked".to_string());
        }
        if !verified.contains(&ip) {
            verified.push(ip);
        }
    }
    if total == 0 {
        return Err("err.dns_resolve_failed|no addresses".to_string());
    }
    Ok((verified, all_fake))
}

/// 带 SSRF 逐跳校验的公开资源下载核心：供「下载任意 URL」与 media:// 协议共用。
///
/// - 要求 URL 为 http/https；
/// - 手动跟随重定向（最多 10 跳），**每一跳先 `resolve_public_host` 解析并校验为
///   公网 IP，再以 `resolve_to_addrs` 把该组 IP 固定到本次请求的 client**——这样
///   实际连接的 IP 与校验通过的 IP 完全一致，堵住 DNS 重绑定（TOCTOU）绕过；
///   禁自动重定向是因为 reqwest 自动跟随不会对跳转目标重新校验，恶意服务器可用 302
///   把请求导向内网（如 169.254.169.254 云元数据）；
/// - 响应体不得超过 `max_bytes`。
///
/// 代理语义：`config` 携带 proxy_url/proxy_mode（`HttpClientConfig` 复用），每次请求
/// 都按此重新构建 client 并附加 DNS 固定；`follow_redirects` 固定为 false。
///
/// # 为什么接收配置而不是调用方建好的 client
///
/// 外部建好的 client 已固定 DNS 解析器，无法再附加 `resolve_to_addrs`，只能依赖
/// “校验后让 reqwest 再解析一次”——这正是 TOCTOU 的根因。故改为接收配置、内部重建，
/// 代价是每次下载重建一次 client（连接池/句柄开销可忽略，与 media 网关既有的
/// “每请求重建”行为一致）。
pub async fn fetch_public_bytes(
    config: &HttpClientConfig<'_>,
    url: &str,
    max_bytes: usize,
) -> Result<Vec<u8>, String> {
    let (bytes, _content_type) = fetch_public_with_headers(config, url, max_bytes).await?;
    Ok(bytes)
}

/// `fetch_public_bytes` 的带 Content-Type 版本。media:// 需要把远端响应的
/// Content-Type 原样透传给 Chromium，否则某些 `<img>` 场景可能被误判。
///
/// # custom 代理模式的边界（威胁模型）
///
/// 当 `proxy_mode=custom` 时，实际 DNS 解析发生在**代理端**：reqwest 把请求交给代理，
/// 代理再解析目标域名——本函数的 `resolve_to_addrs` 固定对代理转发不生效，恶意代理可以
/// 在转发时把目标解析到内网。这意味着 DNS 重绑定防护仅在直连（`none`/`system`）下
/// 完整成立；custom 代理下本函数仍做逐跳公网校验（fail-closed），但**无法约束代理内部
/// 的二次解析**。该限制是代理架构固有（代理本身是可信出口），无法在本函数内消除。
///
/// # fake-ip 环境（TUN + `198.18.0.0/15`）
///
/// 本机 DNS 被代理客户端的 fake-ip 接管时，任何域名都解析成 `198.18.x.x` 虚拟地址，
/// 地址与真实目标无关，因此不能据此判私网（会把全部请求误杀为
/// `err.private_url_blocked`）。这类地址在存在代理出口可能时被放行，但**照旧固定**
/// ——固定不改变连接目标（TUN 与否，最终连的都是这个虚拟地址），却保证不再发生第二次
/// 解析，攻击者无法用"首答全落 fake-ip 段"来关闭 IP 固定再重绑定到回环/内网。
/// 直连（`none` / `custom` 但 url 为空）下没有任何一侧能按域名还原目标，fake-ip 段
/// 按保留段拒绝。IP 字面量与本地主机名仍然直接拒绝。
pub async fn fetch_public_with_headers(
    config: &HttpClientConfig<'_>,
    url: &str,
    max_bytes: usize,
) -> Result<(Vec<u8>, Option<String>), String> {
    if !(url.starts_with("https://") || url.starts_with("http://")) {
        return Err("err.invalid_url".to_string());
    }
    // 只有「可能有代理出口」（custom 代理 / system 交给平台探测）才容忍 fake-ip 答案：
    // 显式直连（none / custom 空 url）下没有任何一侧能按域名还原目标，fake-ip 段按保留段
    // 拒绝。system 模式下系统代理实际为空时本判据偏宽松，但容忍它已无害——fake-ip 答案
    // 会被固定（见 collect_public_ips），不存在第二次解析可被重绑定。
    let allow_fake_ip = !matches!(
        crate::net::ProxyPolicy::resolve(config.proxy_mode, config.proxy_url)?,
        crate::net::ProxyDecision::NoProxy
    );
    let mut current = url.to_string();
    for _ in 0..10 {
        // 解析 + 公网校验，拿到校验通过的 IP 列表（fail-closed）
        let target = resolve_public_host(&current, allow_fake_ip).await?;
        // 校验过的 IP 一律固定：reqwest 因此不再二次解析，实际连接的 IP 与校验通过的
        // IP 必然同一组（含 fake-ip 段的虚拟地址，理由见 collect_public_ips）。
        // Host/SNI 仍是原始域名，证书校验与 TUN 的按域名转发都不受影响。
        let overrides: Vec<(&str, &[std::net::IpAddr])> =
            vec![(target.host.as_str(), target.ips.as_slice())];
        let client = build_http_client_with_dns(
            HttpClientConfig {
                proxy_url: config.proxy_url,
                proxy_mode: config.proxy_mode,
                bearer_token: config.bearer_token,
                timeout_secs: config.timeout_secs,
                read_timeout_secs: config.read_timeout_secs,
                content_type_json: false,
                set_default_auth: false,
                follow_redirects: false,
            },
            &overrides,
        )?;
        let resp = client
            .get(&current)
            .send()
            .await
            .map_err(|e| describe_request_error(&e))?;
        if resp.status().is_redirection() {
            if let Some(loc) = resp
                .headers()
                .get(reqwest::header::LOCATION)
                .and_then(|v| v.to_str().ok())
            {
                current = reqwest::Url::parse(&current)
                    .map_err(|_| "err.invalid_url".to_string())?
                    .join(loc)
                    .map_err(|_| "err.invalid_url".to_string())?
                    .to_string();
                // 只跟随 http/https 跳转（join 已保证绝对 URL 合法，这里再收紧 scheme）
                if !(current.starts_with("https://") || current.starts_with("http://")) {
                    return Err("err.invalid_url".to_string());
                }
                continue;
            }
        }
        return read_limited_body(resp, max_bytes).await;
    }
    Err("err.download_failed|too many redirects".to_string())
}

/// 已校验响应的读取与限流：状态码非 2xx 拒绝、`Content-Length` 预检与流式累加
/// 实际字节数双重上限校验（后者防服务端谎报/分块传输绕过），并回传 `Content-Type`
/// （media 网关需透传给 Chromium）。
///
/// 抽成独立函数，使生产路径（`fetch_public_with_headers`）与单元测试共用**同一份**
/// 实现（若测试另用副本，生产改错时测试依然全绿）。
async fn read_limited_body(
    resp: reqwest::Response,
    max_bytes: usize,
) -> Result<(Vec<u8>, Option<String>), String> {
    let status = resp.status();
    if !status.is_success() {
        return Err(format!("err.download_failed|HTTP {}", status.as_u16()));
    }
    if let Some(len) = resp.content_length() {
        if len as usize > max_bytes {
            return Err(format!("err.download_failed|file too large ({} bytes)", len));
        }
    }
    let content_type = resp
        .headers()
        .get(reqwest::header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .map(|s| s.to_string());
    let bytes = read_body_limited(resp, max_bytes)
        .await
        .map_err(|e| match e {
            BodyReadError::Overflow(n) => {
                format!("err.download_failed|file too large (exceeded {} bytes)", n)
            }
            BodyReadError::Transport(e) => e,
        })?;
    Ok((bytes, content_type))
}

#[derive(Debug, Clone)]
pub struct PublicFeedResponse {
    pub bytes: Vec<u8>,
    pub content_type: Option<String>,
    pub final_url: String,
    pub etag: Option<String>,
    pub last_modified: Option<String>,
}

#[derive(Debug, Clone)]
pub enum PublicFeedFetch {
    NotModified,
    Ok(PublicFeedResponse),
}

/// 读取 Feed 响应（生产 `fetch_public_feed` 与 wiremock 测试共用同一份实现）。
pub(crate) async fn read_feed_response(
    resp: reqwest::Response,
    final_url: String,
    max_bytes: usize,
) -> Result<PublicFeedFetch, SourceError> {
    let status = resp.status();
    if status == reqwest::StatusCode::NOT_MODIFIED {
        return Ok(PublicFeedFetch::NotModified);
    }
    if !status.is_success() {
        return Err(SourceError::api_error(
            status.as_u16(),
            status.canonical_reason().unwrap_or("HTTP error"),
        ));
    }
    if let Some(len) = resp.content_length() {
        if len as usize > max_bytes {
            return Err(SourceError::coded(
                reqwest::StatusCode::PAYLOAD_TOO_LARGE.as_u16(),
                "err.rss_too_large",
                [max_bytes.to_string()],
            ));
        }
    }
    let content_type = resp
        .headers()
        .get(reqwest::header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .map(|s| s.to_string());
    let etag = resp
        .headers()
        .get(reqwest::header::ETAG)
        .and_then(|v| v.to_str().ok())
        .map(|s| s.to_string());
    let last_modified = resp
        .headers()
        .get(reqwest::header::LAST_MODIFIED)
        .and_then(|v| v.to_str().ok())
        .map(|s| s.to_string());
    let bytes = read_body_limited(resp, max_bytes)
        .await
        .map_err(|e| match e {
            BodyReadError::Overflow(_) => SourceError::coded(
                reqwest::StatusCode::PAYLOAD_TOO_LARGE.as_u16(),
                "err.rss_too_large",
                [max_bytes.to_string()],
            ),
            BodyReadError::Transport(msg) => SourceError::raw(0, msg),
        })?;
    Ok(PublicFeedFetch::Ok(PublicFeedResponse {
        bytes,
        content_type,
        final_url,
        etag,
        last_modified,
    }))
}

/// 带 SSRF 逐跳校验 + DNS 固定 + 条件请求（ETag / Last-Modified）的公网 Feed 抓取。
pub async fn fetch_public_feed(
    config: &HttpClientConfig<'_>,
    url: &str,
    max_bytes: usize,
    etag: Option<&str>,
    last_modified: Option<&str>,
) -> Result<PublicFeedFetch, SourceError> {
    let initial_url = reqwest::Url::parse(url.trim()).map_err(|_| SourceError::invalid_url())?;
    if !matches!(initial_url.scheme(), "http" | "https") {
        return Err(SourceError::invalid_url());
    }
    let initial_origin = initial_url.origin();
    let allow_fake_ip = !matches!(
        crate::net::ProxyPolicy::resolve(config.proxy_mode, config.proxy_url)
            .map_err(|e| SourceError::raw(0, e))?,
        crate::net::ProxyDecision::NoProxy
    );
    let mut current = initial_url.to_string();
    let mut send_conditional = true;
    for _ in 0..10 {
        let target = resolve_public_host(&current, allow_fake_ip)
            .await
            .map_err(|e| SourceError::raw(0, e))?;
        let overrides: Vec<(&str, &[std::net::IpAddr])> =
            vec![(target.host.as_str(), target.ips.as_slice())];
        let client = build_http_client_with_dns(
            HttpClientConfig {
                proxy_url: config.proxy_url,
                proxy_mode: config.proxy_mode,
                bearer_token: None,
                timeout_secs: config.timeout_secs,
                read_timeout_secs: config.read_timeout_secs,
                content_type_json: false,
                set_default_auth: false,
                follow_redirects: false,
            },
            &overrides,
        )
        .map_err(|e| SourceError::raw(0, e))?;

        let mut req = client.get(&current).header(
            reqwest::header::ACCEPT,
            "application/rss+xml, application/atom+xml, application/xml, text/xml;q=0.9, text/html;q=0.5, */*;q=0.1",
        );
        if send_conditional {
            if let Some(tag) = etag.filter(|s| !s.is_empty()) {
                req = req.header(reqwest::header::IF_NONE_MATCH, tag);
            }
            if let Some(lm) = last_modified.filter(|s| !s.is_empty()) {
                req = req.header(reqwest::header::IF_MODIFIED_SINCE, lm);
            }
        }

        let resp = req
            .send()
            .await
            .map_err(|e| SourceError::raw(0, describe_request_error(&e)))?;

        if resp.status().is_redirection() {
            if let Some(loc) = resp
                .headers()
                .get(reqwest::header::LOCATION)
                .and_then(|v| v.to_str().ok())
            {
                let next_url = reqwest::Url::parse(&current)
                    .map_err(|_| SourceError::invalid_url())?
                    .join(loc)
                    .map_err(|_| SourceError::invalid_url())?;
                if !matches!(next_url.scheme(), "http" | "https") {
                    return Err(SourceError::invalid_url());
                }
                if next_url.origin() != initial_origin {
                    // 跨 origin 重定向后不再发送原站点条件请求头，防止泄露缓存标识或误触发 304
                    send_conditional = false;
                }
                current = next_url.to_string();
                continue;
            }
        }
        return read_feed_response(resp, current, max_bytes).await;
    }
    Err(SourceError::raw(0, "err.download_failed|too many redirects"))
}

pub fn extract_og_title(html: &str) -> Option<String> {
    let needle = "<meta property=\"og:title\" content=\"";
    let idx = html.find(needle)?;
    let rest = &html[idx + needle.len()..];
    let end = rest.find('"')?;
    let raw = rest[..end].trim();
    if raw.is_empty() {
        return None;
    }
    quick_xml::escape::unescape(raw).ok().map(|s| s.into_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    // ── 测试专用薄辅助 ──────────────────────────────────────────
    // 生产路径统一走 `fetch_public_bytes` / `fetch_public_with_headers`（带 SSRF
    // 逐跳校验 + DNS 固定）。这里仅保留一个请求发送辅助：响应处理
    // （`read_limited_body`）是**生产与测试共用**的同一份实现，不再复制副本。

    /// 向 wiremock 发请求后交给生产共用的 `read_limited_body` 处理响应。
    async fn download_bytes(
        client: &reqwest::Client,
        url: &str,
        max_bytes: usize,
    ) -> Result<Vec<u8>, String> {
        let resp = client
            .get(url)
            .send()
            .await
            .map_err(|e| format!("err.request_failed|{}", e))?;
        read_limited_body(resp, max_bytes).await.map(|(b, _ct)| b)
    }

    #[test]
    fn test_parse_next_link_found() {
        let header = "<https://api.github.com/repos/o/r/releases?per_page=100&page=2>; rel=\"next\", \
                       <https://api.github.com/repos/o/r/releases?per_page=100&page=4>; rel=\"last\"";
        assert_eq!(
            parse_next_link(header).as_deref(),
            Some("https://api.github.com/repos/o/r/releases?per_page=100&page=2")
        );
    }

    #[test]
    fn test_parse_next_link_found_hf_format() {
        let header = "<https://huggingface.co/api/models?author=org&sort=createdAt&direction=-1&limit=100&p=2>; rel=\"next\", \
                       <https://huggingface.co/api/models?author=org&p=5>; rel=\"last\"";
        assert_eq!(
            parse_next_link(header).as_deref(),
            Some("https://huggingface.co/api/models?author=org&sort=createdAt&direction=-1&limit=100&p=2")
        );
    }

    #[test]
    fn test_parse_next_link_not_found() {
        let header = "<https://api.github.com/repos/o/r/releases?per_page=100&page=1>; rel=\"last\"";
        assert!(parse_next_link(header).is_none());
    }

    #[test]
    fn test_parse_next_link_empty() {
        assert!(parse_next_link("").is_none());
    }

    #[test]
    fn test_parse_next_link_no_brackets() {
        let header = "rel=\"next\"";
        assert!(parse_next_link(header).is_none());
    }

    #[test]
    fn test_parse_next_link_malformed_bracket_order() {
        // '>' 出现在 '<' 之前：未校验下标顺序时 `trimmed[start + 1..end]` 直接 panic
        // （slice index starts at N but ends at M），而该 panic 会被 fetch task 静默吞掉。
        assert!(parse_next_link("x><y; rel=\"next\"").is_none());
        assert!(parse_next_link(">broken<; rel=\"next\", <https://api.github.com/x?page=2>; rel=\"next\"").is_none());
    }

    #[test]
    fn test_parse_next_link_empty_url() {
        // 空 URL（`<>`）不是可用的下一页，不能当成翻页目标
        assert!(parse_next_link("<>; rel=\"next\"").is_none());
    }

    // ── Token 泄露防护回归测试 ──
    // 守护"GitHub Token 不得随 HF 请求泄露"的契约：
    // token=None 时请求**不携带** Authorization header（HF 场景）；
    // token=Some 时**携带** Authorization（GitHub 场景），且按请求设置、不依赖 default header。
    use wiremock::{Mock, MockServer, ResponseTemplate};
    use wiremock::matchers::{method, path, header_exists, query_param};

    #[tokio::test]
    async fn test_fetch_page_no_token_omits_authorization() {
        // 反证：挂一个"只在 Authorization header 存在时才返回 200"的 mock。
        // token=None 的请求只要不带 Authorization，就会落到 wiremock 默认的未匹配响应（非 2xx），
        // fetch_page_with_retry 以错误返回，从而证明没有携带 Authorization。
        let mock = MockServer::start().await;
        Mock::given(method("GET"))
            .and(path("/api/models"))
            .and(header_exists("authorization"))
            .respond_with(
                ResponseTemplate::new(200).set_body_json(serde_json::json!([])),
            )
            .mount(&mock)
            .await;

        let client = super::test_client();
        let url = format!("{}/api/models", mock.uri());
        let result = fetch_page_with_retry(&client, &url, None).await;
        assert!(result.is_err(), "token=None 不应携带 Authorization，故不应命中要求该 header 的 mock");
    }

    fn hdrs(pairs: &[(&str, &str)]) -> reqwest::header::HeaderMap {
        let mut h = reqwest::header::HeaderMap::new();
        for (k, v) in pairs {
            h.insert(
                k.parse::<reqwest::header::HeaderName>().unwrap(),
                reqwest::header::HeaderValue::from_str(v).unwrap(),
            );
        }
        h
    }

    #[test]
    fn test_rate_limit_error_classification() {
        let e = rate_limit_error(403, &hdrs(&[("x-ratelimit-remaining", "0")])).unwrap();
        assert_eq!((e.status(), e.to_ipc_string().as_str()), (403, "err.rate_limit"));

        let e = rate_limit_error(
            403,
            &hdrs(&[("x-ratelimit-remaining", "0"), ("retry-after", "120")]),
        )
        .unwrap();
        assert_eq!(e.to_ipc_string(), "err.rate_limit_reset|120");

        let reset = chrono::Utc::now().timestamp() + 3600;
        let e = rate_limit_error(429, &hdrs(&[("x-ratelimit-reset", &reset.to_string())])).unwrap();
        let secs: i64 = e
            .to_ipc_string()
            .strip_prefix("err.rate_limit_reset|")
            .unwrap_or("0")
            .parse()
            .unwrap();
        assert!(
            (3595..=3600).contains(&secs),
            "应折算为约 3600 秒，实得 {}",
            secs
        );

        assert!(rate_limit_error(403, &hdrs(&[("x-ratelimit-remaining", "4999")])).is_none());
        assert!(rate_limit_error(403, &hdrs(&[])).is_none());
        assert!(rate_limit_error(404, &hdrs(&[])).is_none());

        assert_eq!(
            rate_limit_error(401, &hdrs(&[])).unwrap().to_ipc_string(),
            "err.credential_invalid"
        );
    }

    #[test]
    fn test_rate_limit_errors_are_not_retried() {
        assert!(!default_should_retry(&SourceError::rate_limit_reset(429, 120)));
        assert!(!default_should_retry(&SourceError::credential_invalid(401)));
        assert!(!default_should_retry(&SourceError::rate_limit(403)));
        assert!(!default_should_retry(&SourceError::api_error(403, "Forbidden")));
        assert!(default_should_retry(&SourceError::rate_limit(429)));
        assert!(default_should_retry(&SourceError::api_error(429, "Too Many Requests")));
    }

    #[tokio::test]
    async fn test_fetch_page_reports_github_rate_limit() {
        let mock = MockServer::start().await;
        Mock::given(method("GET"))
            .and(path("/repos/o/r/releases"))
            .respond_with(
                ResponseTemplate::new(403)
                    .insert_header("x-ratelimit-remaining", "0")
                    .insert_header("retry-after", "1800")
                    .set_body_json(serde_json::json!({"message": "API rate limit exceeded"})),
            )
            .expect(1)
            .mount(&mock)
            .await;

        let client = super::test_client();
        let url = format!("{}/repos/o/r/releases", mock.uri());
        let err = fetch_page_with_retry(&client, &url, Some("t"))
            .await
            .expect_err("限流响应应为 Err");
        assert_eq!(err.to_ipc_string(), "err.rate_limit_reset|1800");
    }

    #[tokio::test]
    async fn test_download_bytes_success() {
        let mock = MockServer::start().await;
        Mock::given(method("GET"))
            .and(path("/img.png"))
            .respond_with(ResponseTemplate::new(200).set_body_bytes(vec![1u8, 2, 3, 255]))
            .mount(&mock)
            .await;

        let client = super::test_client();
        let url = format!("{}/img.png", mock.uri());
        let result = download_bytes(&client, &url, 1024).await;
        assert_eq!(result.unwrap(), vec![1u8, 2, 3, 255]);
    }

    #[tokio::test]
    async fn test_download_bytes_http_error() {
        let mock = MockServer::start().await;
        Mock::given(method("GET"))
            .and(path("/missing.png"))
            .respond_with(ResponseTemplate::new(404))
            .mount(&mock)
            .await;

        let client = super::test_client();
        let url = format!("{}/missing.png", mock.uri());
        let err = download_bytes(&client, &url, 1024).await.unwrap_err();
        assert!(err.starts_with("err.download_failed|"), "意外的错误格式: {}", err);
    }

    #[tokio::test]
    async fn test_download_bytes_too_large() {
        let mock = MockServer::start().await;
        Mock::given(method("GET"))
            .and(path("/big.bin"))
            .respond_with(ResponseTemplate::new(200).set_body_bytes(vec![0u8; 2048]))
            .mount(&mock)
            .await;

        let client = super::test_client();
        let url = format!("{}/big.bin", mock.uri());
        let err = download_bytes(&client, &url, 1024).await.unwrap_err();
        assert!(err.contains("too large"), "应报大小超限: {}", err);
    }

    /// `read_limited_body` 的两道上限校验之一：响应**未声明** `content-length`
    /// （分块传输等）时必须靠实际读到的字节数拦下。上面 `test_download_bytes_too_large`
    /// 走的是头部声明分支（wiremock 自动带 content-length），本用例覆盖另一分支。
    #[tokio::test]
    async fn test_read_limited_body_enforces_actual_size_when_unchunked_unknown() {
        let mock = MockServer::start().await;
        // 分块传输：不携带 content-length，只能读取后按实际大小判定
        Mock::given(method("GET"))
            .and(path("/chunked.bin"))
            .respond_with(
                ResponseTemplate::new(200)
                    .insert_header("transfer-encoding", "chunked")
                    .set_body_bytes(vec![0u8; 2048]),
            )
            .mount(&mock)
            .await;

        let client = super::test_client();
        let url = format!("{}/chunked.bin", mock.uri());
        let err = download_bytes(&client, &url, 1024).await.unwrap_err();
        assert!(
            err.starts_with("err.download_failed|") && err.contains("too large"),
            "无 content-length 时也应按实际字节数拦下: {}",
            err
        );
    }

    #[tokio::test]
    async fn test_fetch_page_with_token_sends_authorization() {
        let mock = MockServer::start().await;
        Mock::given(method("GET"))
            .and(path("/repos/o/r/releases"))
            .and(header_exists("authorization"))
            .respond_with(
                ResponseTemplate::new(200).set_body_json(serde_json::json!([])),
            )
            .mount(&mock)
            .await;

        let client = super::test_client();
        let url = format!("{}/repos/o/r/releases", mock.uri());
        let result = fetch_page_with_retry(&client, &url, Some("ghp_secret")).await;
        assert!(result.is_ok(), "token=Some 时应带 Authorization 命中要求该 header 的 mock");
    }

    // ── 翻页安全回归测试：next_url 必须与首请求同 host ──

    #[tokio::test]
    async fn test_paginated_fetch_same_host_follows_next() {
        let mock = MockServer::start().await;
        // page1：返回 1 条 + Link rel=next 指向同 host 的 page2
        Mock::given(method("GET"))
            .and(path("/api/v1/items"))
            .and(query_param("page", "1"))
            .respond_with(
                ResponseTemplate::new(200)
                    .set_body_json(serde_json::json!([{"id": 1}]))
                    .insert_header(
                        "link",
                        format!("<{}/api/v1/items?page=2>; rel=\"next\"", mock.uri()),
                    ),
            )
            .mount(&mock)
            .await;
        // page2：返回 1 条，无 Link header → 翻页结束
        Mock::given(method("GET"))
            .and(path("/api/v1/items"))
            .and(query_param("page", "2"))
            .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!([{"id": 2}])))
            .mount(&mock)
            .await;

        let client = super::test_client();
        let first_url = format!("{}/api/v1/items?page=1", mock.uri());
        let result = paginated_fetch(&client, first_url, None, None).await;
        let items = result.expect("同 host 翻页应成功");
        assert_eq!(items.len(), 2, "应拉取 page1+page2 共 2 条");
    }

    #[tokio::test]
    async fn test_paginated_fetch_rejects_cross_host_next() {
        // 恶意场景：server A 的 Link header 指向不同 host 的 server B。
        // wiremock 只能绑 127.0.0.1，这里用原生 TCP listener 绑 127.0.0.2（回环段）
        // 充当 evil 地址，靠连接计数断言请求（含 token）从未外发。
        use std::net::Ipv4Addr;
        let evil_listener = std::net::TcpListener::bind((Ipv4Addr::new(127, 0, 0, 2), 0)).unwrap();
        let evil_port = evil_listener.local_addr().unwrap().port();
        let evil_url = format!("http://127.0.0.2:{}/api/v1/items?page=2", evil_port);
        let mock = MockServer::start().await;
        // server A 返回 Link rel=next 指向不同 host 的 evil 地址
        Mock::given(method("GET"))
            .and(path("/api/v1/items"))
            .respond_with(
                ResponseTemplate::new(200)
                    .set_body_json(serde_json::json!([{"id": 1}]))
                    .insert_header("link", format!("<{}>; rel=\"next\"", evil_url)),
            )
            .mount(&mock)
            .await;

        let client = super::test_client();
        let first_url = format!("{}/api/v1/items?page=1", mock.uri());
        let result = paginated_fetch(&client, first_url, None, Some("ghp_secret")).await;
        assert!(result.is_err(), "跨 host next_url 应 fail-closed 返回错误");

        // 关键断言：evil 地址未收到任何连接（token 未随恶意 next_url 外发）
        evil_listener.set_nonblocking(true).unwrap();
        match evil_listener.accept() {
            Ok(_) => panic!("evil 地址不应收到任何连接"),
            Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {}
            Err(e) => panic!("accept 出错: {}", e),
        }
    }

    #[tokio::test]
    async fn test_paginated_fetch_follows_relative_next() {
        // Link header 允许相对地址（RFC 8288）。相对 next 需对当前 URL join 后再校验，
        // 而不是当成非法 URL 直接报错。
        let mock = MockServer::start().await;
        Mock::given(method("GET"))
            .and(path("/api/v1/items"))
            .and(query_param("page", "1"))
            .respond_with(
                ResponseTemplate::new(200)
                    .set_body_json(serde_json::json!([{"id": 1}]))
                    .insert_header("link", "</api/v1/items?page=2>; rel=\"next\""),
            )
            .mount(&mock)
            .await;
        Mock::given(method("GET"))
            .and(path("/api/v1/items"))
            .and(query_param("page", "2"))
            .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!([{"id": 2}])))
            .mount(&mock)
            .await;

        let client = super::test_client();
        let first_url = format!("{}/api/v1/items?page=1", mock.uri());
        let items = paginated_fetch(&client, first_url, None, Some("ghp_secret"))
            .await
            .expect("相对 next 应能 join 后继续翻页");
        assert_eq!(items.len(), 2);
    }

    #[tokio::test]
    async fn test_paginated_fetch_rejects_scheme_downgrade() {
        // 同 host 同端口但 https → http：只比 host 会放过这种降级，
        // Authorization 就会跟着明文发出去。
        let mock = MockServer::start().await;
        let evil = format!(
            "https://{}/api/v1/items?page=2",
            mock.uri().trim_start_matches("http://")
        );
        Mock::given(method("GET"))
            .and(path("/api/v1/items"))
            .respond_with(
                ResponseTemplate::new(200)
                    .set_body_json(serde_json::json!([{"id": 1}]))
                    .insert_header("link", format!("<{}>; rel=\"next\"", evil)),
            )
            .mount(&mock)
            .await;

        let client = super::test_client();
        let first_url = format!("{}/api/v1/items?page=1", mock.uri());
        let err = paginated_fetch(&client, first_url, None, Some("ghp_secret"))
            .await
            .unwrap_err();
        assert!(
            err.to_ipc_string().contains("err.invalid_next_url"),
            "{}",
            err
        );
    }

    #[tokio::test]
    async fn test_paginated_fetch_rejects_self_referencing_next() {
        // 自引用 Link 会无限翻页（内存持续增长）。重复 URL 必须 fail-closed。
        let mock = MockServer::start().await;
        Mock::given(method("GET"))
            .and(path("/api/v1/items"))
            .respond_with(|req: &wiremock::Request| {
                ResponseTemplate::new(200)
                    .set_body_json(serde_json::json!([{"id": 1}]))
                    .insert_header("link", format!("<{}>; rel=\"next\"", req.url))
            })
            .mount(&mock)
            .await;

        let client = super::test_client();
        let first_url = format!("{}/api/v1/items?page=1", mock.uri());
        let err = paginated_fetch(&client, first_url, None, None)
            .await
            .unwrap_err();
        assert!(
            err.to_ipc_string().contains("err.invalid_next_url"),
            "{}",
            err
        );
    }

    #[tokio::test]
    async fn test_paginated_fetch_rejects_unparseable_next() {
        let mock = MockServer::start().await;
        // Link header 里的 next 不是合法 URL
        Mock::given(method("GET"))
            .and(path("/api/v1/items"))
            .respond_with(
                ResponseTemplate::new(200)
                    .set_body_json(serde_json::json!([{"id": 1}]))
                    .insert_header("link", "<not-a-url>; rel=\"next\""),
            )
            .mount(&mock)
            .await;

        let client = super::test_client();
        let first_url = format!("{}/api/v1/items?page=1", mock.uri());
        let result = paginated_fetch(&client, first_url, None, Some("ghp_secret")).await;
        assert!(result.is_err(), "无法解析的 next_url 应 fail-closed 返回错误");
    }

    // ── SSRF 防护：私网/回环/链路本地/保留地址判定 ──

    #[test]
    fn test_is_private_or_reserved() {
        use std::net::{IpAddr, Ipv4Addr};

        let private: &[IpAddr] = &[
            IpAddr::V4(Ipv4Addr::new(0, 0, 0, 0)),
            IpAddr::V4(Ipv4Addr::new(10, 0, 0, 1)),
            IpAddr::V4(Ipv4Addr::new(100, 64, 0, 1)),          // CGNAT 下界
            IpAddr::V4(Ipv4Addr::new(100, 127, 255, 254)),     // CGNAT 上界
            IpAddr::V4(Ipv4Addr::new(127, 0, 0, 1)),
            IpAddr::V4(Ipv4Addr::new(169, 254, 169, 254)),     // 云元数据
            IpAddr::V4(Ipv4Addr::new(172, 16, 0, 0)),          // 172.16/12 下界
            IpAddr::V4(Ipv4Addr::new(172, 31, 255, 255)),      // 172.16/12 上界
            IpAddr::V4(Ipv4Addr::new(192, 168, 1, 1)),
            IpAddr::V4(Ipv4Addr::new(198, 18, 0, 1)),
            IpAddr::V4(Ipv4Addr::new(224, 0, 0, 1)),           // 组播
            IpAddr::V4(Ipv4Addr::new(255, 255, 255, 255)),     // 保留
            "::1".parse().unwrap(),
            "::".parse().unwrap(),
            "fc00::1".parse().unwrap(),
            "fd12:3456::1".parse().unwrap(),
            "fe80::1".parse().unwrap(),
            "ff02::1".parse().unwrap(),
            // IPv4-mapped 私网应被还原为 IPv4 判定
            "::ffff:192.168.1.1".parse().unwrap(),
            "::ffff:10.0.0.1".parse().unwrap(),
        ];
        for ip in private {
            assert!(is_private_or_reserved(*ip), "应判为私网/保留: {}", ip);
        }

        let public: &[IpAddr] = &[
            IpAddr::V4(Ipv4Addr::new(8, 8, 8, 8)),
            IpAddr::V4(Ipv4Addr::new(1, 1, 1, 1)),
            IpAddr::V4(Ipv4Addr::new(104, 16, 1, 1)),
            IpAddr::V4(Ipv4Addr::new(93, 184, 216, 34)),
            "2606:4700::1111".parse().unwrap(),
            "2001:4860:4860::8888".parse().unwrap(),
            "::ffff:8.8.8.8".parse().unwrap(),
        ];
        for ip in public {
            assert!(!is_private_or_reserved(*ip), "不应判为私网: {}", ip);
        }
    }

    #[tokio::test]
    async fn test_resolve_public_host_ip_literal_returns_pinned_ip() {
        // IP 字面量：直接放行，返回的固定 IP 就是该字面量（无需再解析）
        let target = resolve_public_host("https://8.8.8.8/x", false).await.unwrap();
        assert_eq!(target.host, "8.8.8.8");
        assert_eq!(
            target.ips,
            vec!["8.8.8.8".parse::<std::net::IpAddr>().unwrap()]
        );
    }

    #[tokio::test]
    async fn test_resolve_public_host_rejects_private_ip_literal() {
        // 私网/回环/链路本地/保留地址逐一拦截（含 IPv4-mapped IPv6 绕过形式）。
        // 这里以列表形式集中断言，避免与单例测试重复。
        let blocked = [
            "http://127.0.0.1:8080/x",
            "http://10.0.0.5/x",
            "http://192.168.1.1/x",
            "https://169.254.169.254/latest/meta-data",
            "https://[::1]:443/x",
            "https://[::ffff:192.168.1.1]/x",
            "http://localhost:8080/x",
        ];
        for url in blocked {
            let err = resolve_public_host(url, false).await.unwrap_err();
            assert!(
                err.contains("err.private_url_blocked"),
                "{} 错误码不正确: {}",
                url,
                err
            );
        }
    }

    #[tokio::test]
    async fn test_resolve_public_host_dns_failure_fails_closed() {
        // .invalid 保留域名不得产出「看似可用的公网固定 IP」。两种环境的失败形态不同：
        // 真实 DNS 返回解析失败（fail-closed），TUN fake-ip 下则返回虚拟地址（照样固定，
        // 但该地址只对 TUN 有意义）。直连（allow_fake_ip=false）下 fake-ip 段视同保留地址，
        // 一律拒绝。
        for allow_fake_ip in [true, false] {
            match resolve_public_host("https://ssrf-test.invalid/x", allow_fake_ip).await {
                Err(e) => assert!(
                    e.contains("err.dns_resolve_failed") || e.contains("err.private_url_blocked"),
                    "{}",
                    e
                ),
                Ok(target) => {
                    assert!(allow_fake_ip, "直连不得放行不存在的域名");
                    assert!(
                        target.ips.iter().all(|ip| is_fake_ip(*ip)),
                        "不存在的域名只可能得到 fake-ip 虚拟地址 (allow_fake_ip={}): {:?}",
                        allow_fake_ip,
                        target.ips
                    );
                }
            }
        }
    }

    #[tokio::test]
    async fn test_resolve_public_host_rejects_invalid() {
        for url in ["not-a-url", "ftp://example.com/x", "file:///etc/passwd"] {
            assert!(
                resolve_public_host(url, false).await.is_err(),
                "{} 应拒绝",
                url
            );
        }
    }

    #[tokio::test]
    async fn test_resolve_public_host_ipv6_literal() {
        // IPv6 字面量同样返回去重后的固定 IP（公网）
        let target = resolve_public_host("https://[2606:4700::1111]/x", false)
            .await
            .unwrap();
        assert_eq!(target.host, "2606:4700::1111");
        assert_eq!(
            target.ips,
            vec!["2606:4700::1111".parse::<std::net::IpAddr>().unwrap()]
        );
    }

    #[tokio::test]
    async fn test_resolve_public_host_rejects_private_ipv6_literal() {
        let err = resolve_public_host("https://[::1]:443/x", false)
            .await
            .unwrap_err();
        assert!(err.contains("err.private_url_blocked"), "{}", err);
    }

    #[test]
    fn test_collect_public_ips_rejects_empty() {
        // 解析「成功但零地址」不能当成校验通过：否则会把空列表固定给 client，
        // 语义上等于放行（与 fail-closed 自述不符）
        let err = collect_public_ips(Vec::new(), false).unwrap_err();
        assert!(err.contains("err.dns_resolve_failed"), "{}", err);
    }

    #[test]
    fn test_collect_public_ips_rejects_private_among_public() {
        // 任一私网即整批拒绝：不允许「挑出公网地址继续用」
        let ips: Vec<std::net::IpAddr> = vec![
            "93.184.216.34".parse().unwrap(),
            "127.0.0.1".parse().unwrap(),
            "8.8.8.8".parse().unwrap(),
        ];
        let err = collect_public_ips(ips, false).unwrap_err();
        assert!(err.contains("err.private_url_blocked"), "{}", err);
    }

    #[test]
    fn test_is_fake_ip_range() {
        for ip in [
            "198.18.0.1",
            "198.18.0.213",
            "198.19.255.255",
            "::ffff:198.18.0.1",
        ] {
            assert!(is_fake_ip(ip.parse().unwrap()), "应判为 fake-ip: {}", ip);
        }
        for ip in ["198.17.255.255", "198.20.0.1", "8.8.8.8", "2606:4700::1111"] {
            assert!(!is_fake_ip(ip.parse().unwrap()), "不应判为 fake-ip: {}", ip);
        }
    }

    #[test]
    fn test_collect_public_ips_pins_fake_ip_instead_of_dropping() {
        // TUN fake-ip 下所有域名都解析成 198.18.x：不能当私网拒绝（会掐断全部图片请求），
        // 也不能丢弃固定——丢弃会让 reqwest 连接前再解析一次，那是 DNS 重绑定的入口。
        let ips: Vec<std::net::IpAddr> = vec!["198.18.0.213".parse().unwrap()];
        let (verified, all_fake) = collect_public_ips(ips, true).unwrap();
        assert_eq!(
            verified,
            vec!["198.18.0.213".parse::<std::net::IpAddr>().unwrap()]
        );
        assert!(all_fake);

        // 混合（真实 IP + fake-ip）：两者都固定，绝不返回空列表
        let ips: Vec<std::net::IpAddr> = vec![
            "198.18.0.213".parse().unwrap(),
            "93.184.216.34".parse().unwrap(),
        ];
        let (verified, all_fake) = collect_public_ips(ips, true).unwrap();
        assert_eq!(verified.len(), 2);
        assert!(!all_fake);

        // fake-ip 与真实私网共存：真实私网仍整批拒绝，fake-ip 不是绕过通道
        let ips: Vec<std::net::IpAddr> = vec![
            "198.18.0.213".parse().unwrap(),
            "192.168.1.1".parse().unwrap(),
        ];
        let err = collect_public_ips(ips, true).unwrap_err();
        assert!(err.contains("err.private_url_blocked"), "{}", err);
    }

    #[test]
    fn test_collect_public_ips_rejects_fake_ip_when_direct() {
        // 直连时没有任何一侧能按域名还原目标：fake-ip 段按保留段拒绝
        let fake: std::net::IpAddr = "198.18.0.1".parse().unwrap();
        let err = collect_public_ips(vec![fake], false).unwrap_err();
        assert!(err.contains("err.private_url_blocked"), "{}", err);

        // 混入真实公网 IP 也不豁免 fake-ip
        let ips: Vec<std::net::IpAddr> = vec!["198.19.0.1".parse().unwrap(), "8.8.8.8".parse().unwrap()];
        assert!(collect_public_ips(ips, false).is_err());

        // 全公网则正常固定
        let ips: Vec<std::net::IpAddr> = vec!["8.8.8.8".parse().unwrap()];
        let (verified, all_fake) = collect_public_ips(ips, false).unwrap();
        assert_eq!(verified.len(), 1);
        assert!(!all_fake);
    }

    #[test]
    fn test_is_local_host_name() {
        for host in [
            "localhost",
            "LOCALHOST.",
            "foo.localhost",
            "printer.local",
            "api.internal",
            "nas.lan",
            "router.home.arpa",
        ] {
            assert!(is_local_host_name(host), "应判为本地名: {}", host);
        }
        for host in ["i.ytimg.com", "localhost.example.com", "notlocal.example"] {
            assert!(!is_local_host_name(host), "不应判为本地名: {}", host);
        }
    }

    #[tokio::test]
    async fn test_dns_override_pins_request_to_verified_ip() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        // 本地起一个极简 HTTP 服务，把一个域名固定到 127.0.0.1。
        // 若 `resolve_to_addrs` 未生效，`pinned.invalid` 会走真实 DNS 直接失败——
        // 因此「请求成功」即证明实际连接用的是被固定的 IP，没有发生二次解析。
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        tokio::spawn(async move {
            let (mut sock, _) = listener.accept().await.unwrap();
            let mut acc = Vec::new();
            let mut buf = [0u8; 1024];
            while !acc.windows(4).any(|w| w == b"\r\n\r\n") {
                let n = sock.read(&mut buf).await.unwrap();
                if n == 0 {
                    break;
                }
                acc.extend_from_slice(&buf[..n]);
            }
            let resp = b"HTTP/1.1 200 OK\r\ncontent-length: 6\r\n\r\npinned";
            sock.write_all(resp).await.unwrap();
            sock.flush().await.unwrap();
        });

        let pinned: std::net::IpAddr = "127.0.0.1".parse().unwrap();
        let pinned_addrs: [std::net::IpAddr; 1] = [pinned];
        let overrides: [(&str, &[std::net::IpAddr]); 1] = [("pinned.invalid", &pinned_addrs)];
        let client = build_http_client_with_dns(
            HttpClientConfig {
                timeout_secs: 5,
                follow_redirects: false,
                ..Default::default()
            },
            &overrides,
        )
        .unwrap();
        let resp = client
            .get(format!("http://pinned.invalid:{}/x", port))
            .send()
            .await
            .expect("请求应命中被固定的 127.0.0.1，而不是重新解析 DNS");
        assert_eq!(resp.status().as_u16(), 200);
        assert_eq!(resp.text().await.unwrap(), "pinned");
    }

    #[test]
    fn test_extract_og_title_trims_unescapes_and_handles_missing() {
        assert_eq!(
            extract_og_title(r#"<meta property="og:title" content="  A &amp; B  ">"#).as_deref(),
            Some("A & B")
        );
        assert_eq!(
            extract_og_title(r#"<meta property="og:title" content="   ">"#),
            None
        );
        assert_eq!(extract_og_title("<html><title>no og</title></html>"), None);
    }

    #[tokio::test]
    async fn test_user_agent_matches_cargo_pkg_version() {
        use wiremock::matchers::{header, method, path};
        use wiremock::{Mock, MockServer, ResponseTemplate};

        assert_eq!(USER_AGENT, format!("RelWatch/{}", env!("CARGO_PKG_VERSION")));
        assert_ne!(USER_AGENT, "RelWatch/0.4");

        let mock = MockServer::start().await;
        Mock::given(method("GET"))
            .and(path("/ua"))
            .and(header("user-agent", USER_AGENT))
            .respond_with(ResponseTemplate::new(200).set_body_string("ok"))
            .expect(1)
            .mount(&mock)
            .await;

        let client = build_http_client(HttpClientConfig::default()).unwrap();
        let text = fetch_text(&client, &format!("{}/ua", mock.uri())).await.unwrap();
        assert_eq!(text, "ok");
    }

    #[tokio::test]
    async fn test_paginated_fetch_incremental_304_and_backfill() {
        use wiremock::matchers::{header, method, path, query_param};
        use wiremock::{Mock, MockServer, ResponseTemplate};

        let mock = MockServer::start().await;
        Mock::given(method("GET"))
            .and(path("/items"))
            .and(query_param("page", "1"))
            .and(header("if-none-match", "\"etag-1\""))
            .respond_with(ResponseTemplate::new(304))
            .expect(1)
            .mount(&mock)
            .await;

        let client = test_client();
        let res = paginated_fetch_incremental(
            &client,
            format!("{}/items?page=1", mock.uri()),
            None,
            Some("\"etag-1\""),
            None,
            3,
            |_| async { Ok(true) },
        )
        .await
        .unwrap();
        assert!(matches!(res, IncrementalPageFetch::NotModified));

        // 活跃源补翻：第 1 页带条件头返回 200 + 新 ETag + Link next，第 2 页不带 If-None-Match
        let mock2 = MockServer::start().await;
        let page2_url = format!("{}/items?page=2", mock2.uri());
        Mock::given(method("GET"))
            .and(path("/items"))
            .and(query_param("page", "1"))
            .and(header("if-none-match", "\"etag-old\""))
            .respond_with(
                ResponseTemplate::new(200)
                    .insert_header("etag", "\"etag-new\"")
                    .insert_header("last-modified", "Tue, 01 Jan 2026 00:00:00 GMT")
                    .insert_header("link", format!("<{}>; rel=\"next\"", page2_url))
                    .set_body_json(serde_json::json!([{"id": "a"}, {"id": "b"}])),
            )
            .expect(1)
            .mount(&mock2)
            .await;
        Mock::given(method("GET"))
            .and(path("/items"))
            .and(query_param("page", "2"))
            .respond_with(
                ResponseTemplate::new(200)
                    .set_body_json(serde_json::json!([{"id": "c"}, {"id": "d"}])),
            )
            .expect(1)
            .mount(&mock2)
            .await;

        let mut pages_seen = 0usize;
        let res2 = paginated_fetch_incremental(
            &client,
            format!("{}/items?page=1", mock2.uri()),
            None,
            Some("\"etag-old\""),
            None,
            3,
            |_| {
                pages_seen += 1;
                let keep_going = pages_seen == 1;
                async move { Ok(keep_going) }
            },
        )
        .await
        .unwrap();
        match res2 {
            IncrementalPageFetch::Ok {
                items,
                etag,
                last_modified,
                truncated,
            } => {
                assert_eq!(items.len(), 4);
                assert_eq!(etag.as_deref(), Some("\"etag-new\""));
                assert_eq!(last_modified.as_deref(), Some("Tue, 01 Jan 2026 00:00:00 GMT"));
                assert!(!truncated);
            }
            IncrementalPageFetch::NotModified => panic!("expected 200 ok"),
        }
        // 核验第 2 页未携带第 1 页的条件请求头
        let reqs = mock2.received_requests().await.unwrap();
        assert_eq!(reqs.len(), 2);
        assert!(reqs[0].headers.contains_key("if-none-match"));
        assert!(!reqs[1].headers.contains_key("if-none-match"));

        // 达到 max_pages 仍有下一页时标记 truncated = true
        let mock3 = MockServer::start().await;
        let p2 = format!("{}/items?page=2", mock3.uri());
        let p3 = format!("{}/items?page=3", mock3.uri());
        Mock::given(method("GET"))
            .and(path("/items"))
            .and(query_param("page", "1"))
            .respond_with(
                ResponseTemplate::new(200)
                    .insert_header("link", format!("<{}>; rel=\"next\"", p2))
                    .set_body_json(serde_json::json!([{"id": "1"}])),
            )
            .mount(&mock3)
            .await;
        Mock::given(method("GET"))
            .and(path("/items"))
            .and(query_param("page", "2"))
            .respond_with(
                ResponseTemplate::new(200)
                    .insert_header("link", format!("<{}>; rel=\"next\"", p3))
                    .set_body_json(serde_json::json!([{"id": "2"}])),
            )
            .mount(&mock3)
            .await;

        let res3 = paginated_fetch_incremental(
            &client,
            format!("{}/items?page=1", mock3.uri()),
            None,
            None,
            None,
            2,
            |_| async { Ok(true) },
        )
        .await
        .unwrap();
        match res3 {
            IncrementalPageFetch::Ok { items, truncated, .. } => {
                assert_eq!(items.len(), 2);
                assert!(truncated);
            }
            IncrementalPageFetch::NotModified => panic!("expected ok"),
        }
    }
}
