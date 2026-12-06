//! 浏览器类出口的协议白名单：`open_url`（拉起系统协议处理器）与登录窗导航守卫共用一份判据。
//!
//! 只比对 host 不比对 scheme 会让 `media://bilibili.com/...` 这类自定义协议借 host 通过，
//! 而 `http://` 降级又会把 cookie 放到明文链路，所以判据统一收在这里。

use tauri::Url;

fn parse(raw: &str) -> Option<Url> {
    Url::parse(raw).ok()
}

/// 仅 https：用于需要保住凭据链路的原生 webview 窗口。
pub(crate) fn is_https_url(raw: &str) -> bool {
    parse(raw).is_some_and(|u| u.scheme() == "https")
}

/// 交给系统浏览器前用：返回解析器规范化后的 URL 而非原始字符串。
///
/// `Url::parse` 会吞掉首尾空白与全串的 `\t`/`\r`/`\n`，直接透传原始串会让
/// ShellExecuteW 拿到与校验时不同的字节。本机目标（`localhost` 家族与回环/链路本地
/// 地址）不外开，与 lib.rs 主窗导航守卫的判定保持一致（这些域在本应用里是 media 等
/// 自定义协议域）。
pub(crate) fn web_url_for_open(raw: &str) -> Option<String> {
    let url = parse(raw)?;
    if !matches!(url.scheme(), "http" | "https") {
        return None;
    }
    let host = url.host_str().unwrap_or_default();
    if is_internal_host(host) {
        return None;
    }
    Some(url.as_str().to_string())
}

/// 目标是否落在本机/链路本地。
///
/// 只认判据明确的形态：主机名（`localhost` 及其子域，含末尾带点的绝对 FQDN 写法）与 IP
/// 字面量（回环、未指定、链路本地，含 `[::1]` 与 IPv4-mapped 写法）。不把整个私网段拉进来
/// ——内网地址（`192.168.x`、`*.lan`）是用户可能真要外开的正常目标，不属"打着本地旗号的
/// 绕过"。
fn is_internal_host(host: &str) -> bool {
    // `http://localhost./` 的 host_str() 是 `localhost.`：末尾点只是绝对 FQDN 写法，
    // 浏览器仍解析到本机，必须先归一化再比对。
    let name = host.trim_end_matches('.').to_ascii_lowercase();
    let bare = name
        .strip_prefix('[')
        .and_then(|h| h.strip_suffix(']'))
        .unwrap_or(&name);
    if let Ok(ip) = bare.parse::<std::net::IpAddr>() {
        return match crate::http::normalize_ip(ip) {
            std::net::IpAddr::V4(v4) => {
                v4.is_loopback() || v4.is_unspecified() || v4.is_link_local()
            }
            std::net::IpAddr::V6(v6) => {
                v6.is_loopback() || v6.is_unspecified() || v6.is_unicast_link_local()
            }
        };
    }
    name == "localhost" || name.ends_with(".localhost")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_https_url_accepts_https() {
        assert!(is_https_url("https://passport.bilibili.com/login"));
    }

    #[test]
    fn test_https_url_rejects_downgrade_and_custom_schemes() {
        for raw in [
            "http://passport.bilibili.com/login",
            "media://bilibili.com/https://evil.example/a.png",
            "tauri://localhost/index.html",
            "file:///C:/Windows/System32/calc.exe",
            "javascript:alert(1)",
            "",
        ] {
            assert!(!is_https_url(raw), "raw={:?}", raw);
        }
    }

    #[test]
    fn test_web_url_for_open_accepts_both_web_schemes() {
        assert_eq!(
            web_url_for_open("https://github.com/o/r/releases/tag/v1").as_deref(),
            Some("https://github.com/o/r/releases/tag/v1")
        );
        assert_eq!(
            web_url_for_open("http://example.com").as_deref(),
            Some("http://example.com/")
        );
    }

    #[test]
    fn test_web_url_for_open_returns_normalized_url() {
        assert_eq!(
            web_url_for_open("  https://github.com/o/r\n").as_deref(),
            Some("https://github.com/o/r")
        );
        assert_eq!(
            web_url_for_open("https://git\thub.com/o/r").as_deref(),
            Some("https://github.com/o/r")
        );
    }

    #[test]
    fn test_web_url_for_open_rejects_localhost_domains() {
        for raw in [
            "http://localhost:5173/",
            "http://media.localhost/https://i.ytimg.com/a.jpg",
            "https://evil.localhost/",
            // 绝对 FQDN 写法（末尾点）在浏览器里仍解析到本机
            "http://localhost./",
            "http://media.localhost./https://i.ytimg.com/a.jpg",
            "HTTP://LOCALHOST/",
        ] {
            assert!(web_url_for_open(raw).is_none(), "raw={:?}", raw);
        }
    }

    #[test]
    fn test_web_url_for_open_rejects_loopback_and_link_local_literals() {
        for raw in [
            "http://127.0.0.1:5173/",
            "http://127.1.2.3/",
            "http://0.0.0.0:8080/",
            "http://[::1]:5173/",
            "http://[::ffff:127.0.0.1]/",
            "http://169.254.169.254/latest/meta-data",
        ] {
            assert!(web_url_for_open(raw).is_none(), "raw={:?}", raw);
        }
    }

    #[test]
    fn test_web_url_for_open_allows_public_and_intranet_targets() {
        // 内网地址是用户可能真要外开的正常目标，不属本机目标
        for raw in [
            "http://192.168.1.10:8080/wiki",
            "http://nas.lan/",
            "https://8.8.8.8/x",
            "http://localhost.example.com/",
        ] {
            assert!(web_url_for_open(raw).is_some(), "raw={:?}", raw);
        }
    }

    #[test]
    fn test_web_url_for_open_rejects_system_handler_schemes() {
        for raw in [
            "file:///C:/Windows/System32/calc.exe",
            "ms-settings:privacy",
            "search-ms:query=secret",
            "media://localhost/https://i.ytimg.com/a.jpg",
            "javascript:alert(1)",
            "C:\\Windows\\System32\\calc.exe",
            "",
        ] {
            assert!(web_url_for_open(raw).is_none(), "raw={:?}", raw);
        }
    }
}
