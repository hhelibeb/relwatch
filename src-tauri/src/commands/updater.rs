//! 应用内检查更新：自建 `updater_check` 命令，让代理语义与后台监控保持一致。
//!
//! ## 为什么不用插件自带的 `plugin:updater|check`
//!
//! 插件 JS API 的 `CheckOptions`（2.10.1 `dist-js/index.d.ts`）只有 `proxy`，
//! 没有任何字段能表达「强制直连」；Rust 侧 `commands::check` 的签名
//! （`headers/timeout/proxy/target/allow_downgrades`）同样没有对应参数。
//!
//! 而插件内部 `Updater::check` 用 `reqwest::ClientBuilder::new()` 建客户端，
//! reqwest 0.13.4（插件的实际依赖）默认 `auto_sys_proxy: true`
//! （`async_impl/client.rs:309`），在 `proxy` 为 `None` 时会追加
//! `ProxyMatcher::system()`（读 `HTTP_PROXY`/`HTTPS_PROXY`/`ALL_PROXY` 等
//! 环境变量 + 各平台的 OS 代理设置）。
//!
//! 结论：`proxy_mode = "none"` 在「检查更新」这条链路上静默失效，与后台监控
//! 语义相反——用户因为系统/环境变量代理坏了才选「不使用代理」，结果监控通了、
//! 检查更新仍走坏代理，且无从绕开。
//!
//! 本命令照插件 `commands::check` 抄一份，把三态显式映射到 UpdaterBuilder 上，
//! 使两条链路语义对齐。三态判定收敛在 `net::ProxyPolicy::resolve`（唯一来源），
//! `http.rs` 与 update 链路共同消费，避免判定逻辑再次分叉。
//!
//! 返回结构与插件内部的 `commands::Metadata` 同构（camelCase），前端用
//! `new Update(meta)` 构造资源对象；后续 `download` / `install` 仍走插件自带命令——
//! 它们按 rid 从 **webview** 资源表取 `Update`，并复用 check 时写入的
//! `proxy` / `no_proxy`。因此这里必须把 `Update` 放进 webview 资源表：
//! 换成 AppHandle（app 级资源表）会导致插件的 download 命令取不到资源。
//!
//! ## 为什么要在 check 阶段写入 GitHub Token
//!
//! `latest.json` 里 `platforms[*].url` 是 `api.github.com/.../releases/assets/<id>`
//! （tauri-action 的 uploadUpdaterJson 产物），未鉴权只有 60 次/小时/IP 的配额；
//! 配额耗尽时 GitHub 直接回 403 且不带 `Retry-After`，用户只能看到
//! 「Download request failed with status: 403 Forbidden」。走共享代理出口 IP 时
//! 这个配额是与他人共用的，很容易耗尽。已存 Token 时带 5000 次/小时，未存则保持
//! 匿名下载（单次更新消耗 1 次，足够）。
//!
//! 插件 `download` 用的是 check 时随 `Update` 带过去的 `headers`，所以 Token 必须在
//! 这里注入：`update.headers` 会在 download 阶段被 `self.headers.clone()` 复用。

use std::time::Duration;

use reqwest::header::{HeaderMap, HeaderValue, AUTHORIZATION};
use serde::Serialize;
use serde_json::json;
use tauri::{Manager, ResourceId, State, Webview};
use tauri_plugin_updater::UpdaterExt;

use crate::db;
use crate::redact::redact;
use crate::types::AppState;

/// 检查更新的返回结构，字段与 tauri-plugin-updater 内部的 `commands::Metadata` 一致
/// （含 camelCase 重命名），保证前端 `new Update(meta)` 直接可用。
///
/// `raw_json` 走字符串传递：specta rc.25 对 `serde_json::Value` 的 Type 实现是
/// 递归内联的枚举（Array/Object 又引用回 Value），导出 TS 时会触发 inline cycle panic。
/// 前端 `JSON.parse` 还原即可（latest.json 很小，开销可忽略）。
#[derive(Clone, Serialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct UpdaterMetadata {
    pub rid: ResourceId,
    pub current_version: String,
    pub version: String,
    pub date: Option<String>,
    pub body: Option<String>,
    pub raw_json: String,
}

/// 一条更新操作日志的参数（尚未落库）。
///
/// 构造逻辑从各命令体中抽出为纯函数（见下方 `*_log_entry`），使单测能直接断言
/// level / message_key / args，而不必依赖 webview 与 updater 插件；命令体与测试
/// 共用同一份构造，避免两处漂移。
struct UpdateLogEntry {
    level: &'static str,
    key: &'static str,
    /// JSON 对象字符串，供 `crate::i18n::render` 填充占位符
    args: String,
}

impl UpdateLogEntry {
    fn new(level: &'static str, key: &'static str, args: String) -> Self {
        Self { level, key, args }
    }

    /// 落库。同步 SQLite I/O，调用方需放进 `spawn_blocking`。
    fn write(&self, conn: &rusqlite::Connection) {
        db::logs::write_log_key(conn, self.level, self.key, &self.args);
    }
}

/// 「检查更新」的日志参数：发现新版本 / 已是最新 → INFO，失败 → WARN。
///
/// 失败级别与下载失败一致取 WARN（而非 ERROR）：更新检查是用户可重试的非关键操作，
/// 网络抖动、代理不通都属预期内，不该与数据层故障混在同一级别。
fn check_log_entry(result: &Result<Option<UpdaterMetadata>, String>) -> UpdateLogEntry {
    match result {
        Ok(Some(meta)) => UpdateLogEntry::new(
            "INFO",
            "update.log.check_found",
            json!({ "version": &meta.version }).to_string(),
        ),
        Ok(None) => UpdateLogEntry::new("INFO", "update.log.check_success", "{}".to_string()),
        Err(e) => UpdateLogEntry::new(
            "WARN",
            "update.log.check_failed",
            json!({ "error": redact(e) }).to_string(),
        ),
    }
}

fn download_started_log_entry(version: &str) -> UpdateLogEntry {
    UpdateLogEntry::new(
        "INFO",
        "update.log.download_started",
        json!({ "version": version }).to_string(),
    )
}

/// 下载失败取 WARN，与 `check_log_entry` 的失败分支对齐（理由见其文档注释）。
fn download_failed_log_entry(version: &str, error: &str) -> UpdateLogEntry {
    UpdateLogEntry::new(
        "WARN",
        "update.log.download_failed",
        json!({ "version": version, "error": redact(error) }).to_string(),
    )
}

fn install_started_log_entry(version: &str) -> UpdateLogEntry {
    UpdateLogEntry::new(
        "INFO",
        "update.log.install_started",
        json!({ "version": version }).to_string(),
    )
}

/// 检查应用更新。返回 `None` 表示当前已是最新版本（endpoint 返回 204，或远端版本不高于当前版本）。
/// 检查结果写入操作日志（成功/发现新版本/失败均记录）。
#[tauri::command]
#[specta::specta]
pub async fn updater_check(
    webview: Webview,
    state: State<'_, AppState>,
    timeout_ms: u64,
    proxy_mode: String,
    proxy_url: String,
) -> Result<Option<UpdaterMetadata>, String> {
    // Token 读取（解密 + v1 迁移回写）是同步 SQLite I/O，放 spawn_blocking；
    // 读失败视作未配置，退回匿名下载。
    let token = {
        let pool = state.db.clone();
        tokio::task::spawn_blocking(move || {
            let conn = pool.get().ok()?;
            read_github_token(&conn)
        })
        .await
        .ok()
        .flatten()
    };

    let result = updater_check_impl(
        &webview,
        timeout_ms,
        &proxy_mode,
        &proxy_url,
        token.as_deref(),
    )
    .await;

    // 写操作日志：检查成功（发现/最新）与失败都记录；日志写入失败不阻塞更新链路。
    // 先在主线程把日志参数整理好（result 非 Copy），再 move 进 spawn_blocking 闭包。
    let entry = check_log_entry(&result);
    let pool = state.db.clone();
    let _log_result = tokio::task::spawn_blocking(move || {
        let conn = pool.get().map_err(|e| e.to_string())?;
        entry.write(&conn);
        Ok::<_, String>(())
    })
    .await;

    result
}

/// updater_check 核心逻辑（不含日志），便于单测直接验证返回语义。
async fn updater_check_impl(
    webview: &Webview,
    timeout_ms: u64,
    proxy_mode: &str,
    proxy_url: &str,
    github_token: Option<&str>,
) -> Result<Option<UpdaterMetadata>, String> {
    let mut builder = webview
        .updater_builder()
        .timeout(Duration::from_millis(timeout_ms));
    match crate::net::ProxyPolicy::resolve(proxy_mode, proxy_url)? {
        crate::net::ProxyDecision::NoProxy => builder = builder.no_proxy(),
        crate::net::ProxyDecision::Proxy(url) => builder = builder.proxy(url),
        crate::net::ProxyDecision::System => {}
    }

    let Some(mut update) = builder
        .build()
        .map_err(|e| e.to_string())?
        .check()
        .await
        .map_err(|e| e.to_string())?
    else {
        return Ok(None);
    };

    let download_host = update.download_url.host_str().map(str::to_owned);
    attach_github_token(&mut update.headers, download_host.as_deref(), github_token);

    // Update.date 是 time 0.3 的 OffsetDateTime；项目统一用 chrono（time 仅随插件传递依赖引入），
    // 这里经 unix 时间戳转换，避免为格式化再直接依赖 time。
    // 用 `SecondsFormat::Secs + use_z` 输出 `Z` 后缀，与插件内部 `time::Rfc3339` 的格式一致。
    let date = update.date.and_then(|d| {
        chrono::DateTime::from_timestamp(d.unix_timestamp(), d.nanosecond())
            .map(|dt| dt.to_rfc3339_opts(chrono::SecondsFormat::Secs, true))
    });
    let current_version = update.current_version.clone();
    let version = update.version.clone();
    let body = update.body.clone();
    let raw_json = update.raw_json.to_string();

    Ok(Some(UpdaterMetadata {
        rid: webview.resources_table().add(update),
        current_version,
        version,
        date,
        body,
        raw_json,
    }))
}

/// 读取已配置的 GitHub Token（解密后的明文）。未配置 / 解密失败 → `None`（匿名下载）。
fn read_github_token(conn: &rusqlite::Connection) -> Option<String> {
    crate::credential::read_credential(conn, db::settings::KEY_GITHUB_TOKEN)
}

/// 把已存的 GitHub Token 注入下载请求头，返回是否注入。
///
/// 只对 `api.github.com` 注入：Token 会随请求发往 `latest.json` 里声明的主机，
/// 而该 JSON 只受端点域名保护（签名只覆盖安装包本身），不加主机白名单等于把
/// Token 交给远端配置。
fn attach_github_token(headers: &mut HeaderMap, host: Option<&str>, token: Option<&str>) -> bool {
    if host != Some("api.github.com") {
        return false;
    }
    let Some(token) = token.map(str::trim).filter(|t| !t.is_empty()) else {
        return false;
    };
    let Ok(value) = HeaderValue::from_str(&format!("Bearer {token}")) else {
        return false;
    };
    headers.insert(AUTHORIZATION, value);
    true
}

/// 写「开始下载更新」操作日志。由前端在调用 `Update.downloadAndInstall()` 之前触发。
#[tauri::command]
#[specta::specta]
pub async fn updater_download_started(
    state: State<'_, AppState>,
    version: String,
) -> Result<(), String> {
    let pool = state.db.clone();
    tokio::task::spawn_blocking(move || {
        let conn = pool.get().map_err(|e| e.to_string())?;
        download_started_log_entry(&version).write(&conn);
        Ok::<_, String>(())
    })
    .await
    .map_err(|e| format!("err.task_failed|updater_download_started|{}", e))?
}

/// 写「更新下载失败」操作日志。由前端在下载抛出异常时触发（error 分类文案已由前端生成）。
#[tauri::command]
#[specta::specta]
pub async fn updater_download_failed(
    state: State<'_, AppState>,
    version: String,
    error: String,
) -> Result<(), String> {
    let pool = state.db.clone();
    tokio::task::spawn_blocking(move || {
        let conn = pool.get().map_err(|e| e.to_string())?;
        download_failed_log_entry(&version, &error).write(&conn);
        Ok::<_, String>(())
    })
    .await
    .map_err(|e| format!("err.task_failed|updater_download_failed|{}", e))?
}

/// 写「开始安装更新并重启」操作日志。仅 Linux/macOS 路径可到达（下载安装完成后、relaunch 前）。
#[tauri::command]
#[specta::specta]
pub async fn updater_install_started(
    state: State<'_, AppState>,
    version: String,
) -> Result<(), String> {
    let pool = state.db.clone();
    tokio::task::spawn_blocking(move || {
        let conn = pool.get().map_err(|e| e.to_string())?;
        install_started_log_entry(&version).write(&conn);
        Ok::<_, String>(())
    })
    .await
    .map_err(|e| format!("err.task_failed|updater_install_started|{}", e))?
}

#[cfg(test)]
mod tests {
    use super::*;

    // ── 操作日志：驱动命令体真正使用的 `*_log_entry` 构造函数 ──
    // 这些构造与命令体共用同一份：若测试自行复述一遍 level/key，命令里写错也照样
    // 通过（自证式测试）；落库仍走内存库，端到端校验 rendered_message。

    /// 落库一条日志并返回其 rendered_message（默认 locale）。
    fn render_log(entry: &UpdateLogEntry) -> String {
        let conn = crate::db::init::init_memory_db().unwrap();
        entry.write(&conn);
        let logs = db::logs::get_logs(&conn, 10).unwrap();
        let row = logs
            .iter()
            .find(|l| l.message_key.as_deref() == Some(entry.key))
            .unwrap_or_else(|| panic!("log missing: {}", entry.key));
        assert_eq!(row.level, entry.level);
        row.rendered_message.clone().unwrap_or_default()
    }

    /// 取日志行的原始 message_args，用于断言脱敏后的入参。
    fn logged_args(entry: &UpdateLogEntry) -> String {
        let conn = crate::db::init::init_memory_db().unwrap();
        entry.write(&conn);
        let logs = db::logs::get_logs(&conn, 10).unwrap();
        logs.iter()
            .find(|l| l.message_key.as_deref() == Some(entry.key))
            .and_then(|l| l.message_args.clone())
            .unwrap_or_default()
    }

    fn meta(version: &str) -> UpdaterMetadata {
        UpdaterMetadata {
            rid: 0,
            current_version: "1.13.0".into(),
            version: version.into(),
            date: None,
            body: None,
            raw_json: "{}".into(),
        }
    }

    #[test]
    fn check_found_log_contains_version() {
        let entry = check_log_entry(&Ok(Some(meta("1.14.0"))));
        assert_eq!(entry.level, "INFO");
        assert_eq!(entry.key, "update.log.check_found");
        assert!(render_log(&entry).contains("1.14.0"));
    }

    #[test]
    fn check_success_log_has_no_version_arg() {
        let entry = check_log_entry(&Ok(None));
        assert_eq!(entry.level, "INFO");
        assert_eq!(entry.key, "update.log.check_success");
        // 无占位符残留：rendered_message 不含 {version}
        let rendered = render_log(&entry);
        assert!(!rendered.contains("{version}"));
        assert!(!rendered.is_empty());
    }

    #[test]
    fn check_failed_log_is_warn_and_keeps_error() {
        let entry = check_log_entry(&Err("connection reset".to_string()));
        assert_eq!(entry.level, "WARN");
        assert_eq!(entry.key, "update.log.check_failed");
        assert!(render_log(&entry).contains("connection reset"));
    }

    #[test]
    fn download_started_log_contains_version() {
        let entry = download_started_log_entry("1.14.0");
        assert_eq!(entry.level, "INFO");
        assert_eq!(entry.key, "update.log.download_started");
        assert!(render_log(&entry).contains("1.14.0"));
    }

    #[test]
    fn download_failed_log_is_warn_and_keeps_error() {
        let entry = download_failed_log_entry("1.14.0", "connection reset");
        // 与检查失败同级：更新链路属可重试的非关键操作
        assert_eq!(entry.level, "WARN");
        assert_eq!(entry.key, "update.log.download_failed");
        assert!(render_log(&entry).contains("connection reset"));
    }

    #[test]
    fn install_started_log_contains_version() {
        let entry = install_started_log_entry("1.14.0");
        assert_eq!(entry.level, "INFO");
        assert_eq!(entry.key, "update.log.install_started");
        assert!(render_log(&entry).contains("1.14.0"));
    }

    #[test]
    fn download_failed_log_redacts_proxy_credentials() {
        // 端到端：带凭据的代理 URL 不得以明文落库
        let entry = download_failed_log_entry(
            "1.14.0",
            "error sending request for url (http://user:secret@proxy.example.com:8080)",
        );
        let args = logged_args(&entry);
        assert!(!args.contains("secret"), "凭据泄露到日志: {args}");
        assert!(!args.contains("user:"), "用户名泄露到日志: {args}");
        assert!(args.contains("***:***@proxy.example.com:8080"));
    }

    #[test]
    fn check_failed_log_redacts_proxy_credentials() {
        let entry = check_log_entry(&Err(
            "proxy connect failed: http://admin:hunter2@10.0.0.1:3128".to_string(),
        ));
        let args = logged_args(&entry);
        assert!(!args.contains("hunter2"), "凭据泄露到日志: {args}");
        assert!(args.contains("***:***@10.0.0.1:3128"));
    }

    // ── GitHub Token 注入（下载阶段 403 的主要成因，见模块头注释）──

    /// 落一条加密 Token 后走真实凭据管道读取，验证「有则用、无则匿名」。
    fn token_from_memory_db(token: Option<&str>) -> Option<String> {
        let conn = crate::db::init::init_memory_db().unwrap();
        crate::crypto::set_test_master_key();
        if let Some(t) = token {
            let encrypted = crate::crypto::encrypt(t);
            db::settings::set_setting(&conn, db::settings::KEY_GITHUB_TOKEN, &encrypted).unwrap();
        }
        read_github_token(&conn)
    }

    #[test]
    fn stored_token_is_attached_as_bearer() {
        let token = token_from_memory_db(Some("ghp_stored"));
        let mut headers = HeaderMap::new();
        assert!(attach_github_token(
            &mut headers,
            Some("api.github.com"),
            token.as_deref()
        ));
        assert_eq!(
            headers.get(AUTHORIZATION).and_then(|v| v.to_str().ok()),
            Some("Bearer ghp_stored")
        );
    }

    #[test]
    fn missing_token_keeps_anonymous_download() {
        // 未配置 Token（含空值）→ 不注入头部，仍走未鉴权下载
        for stored in [None, Some("")] {
            let mut headers = HeaderMap::new();
            assert!(!attach_github_token(
                &mut headers,
                Some("api.github.com"),
                token_from_memory_db(stored).as_deref()
            ));
            assert!(headers.is_empty(), "stored={stored:?}");
        }
    }

    #[test]
    fn token_is_not_leaked_to_other_hosts() {
        let mut headers = HeaderMap::new();
        assert!(!attach_github_token(
            &mut headers,
            Some("example.com"),
            Some("ghp_stored")
        ));
        assert!(headers.is_empty());
        // 浏览器下载地址（releases/download）不需要也不应该有 Authorization
        assert!(!attach_github_token(
            &mut headers,
            Some("github.com"),
            Some("ghp_stored")
        ));
        assert!(headers.is_empty());
    }

    #[test]
    fn blank_token_is_not_attached() {
        let mut headers = HeaderMap::new();
        assert!(!attach_github_token(
            &mut headers,
            Some("api.github.com"),
            Some("   ")
        ));
        assert!(headers.is_empty());
    }
}
