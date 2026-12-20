use tauri::Manager;

const RELEASE_DETAIL_WIDTH: f64 = 760.0;
const RELEASE_DETAIL_HEIGHT: f64 = 720.0;
const RELEASE_DETAIL_MIN_WIDTH: f64 = 480.0;
const RELEASE_DETAIL_MIN_HEIGHT: f64 = 380.0;

pub fn release_detail_window_label(release_id: i64) -> String {
    format!("release-detail-{}", release_id)
}

pub fn is_own_origin_url(url: &tauri::Url, dev_port: Option<u16>) -> bool {
    let scheme = url.scheme();
    let host = url.host_str().unwrap_or_default();
    (scheme == "tauri" && host == "localhost")
        || (scheme == "http" && host == "tauri.localhost" && url.port().is_none())
        || (scheme == "http"
            && host == "localhost"
            && dev_port.is_some()
            && url.port() == dev_port)
}

/// 应用内 WebView 窗口共享的导航守卫：只放行自家 origin，http(s) 外链交系统浏览器，其余一律拦截。
pub fn handle_app_window_navigation(
    app: &tauri::AppHandle,
    url: &tauri::Url,
    dev_port: Option<u16>,
) -> bool {
    if is_own_origin_url(url, dev_port) {
        return true;
    }
    let scheme = url.scheme();
    let host = url.host_str().unwrap_or_default();
    if (scheme == "http" || scheme == "https") && !host.ends_with(".localhost") {
        use tauri_plugin_opener::OpenerExt;
        if let Err(e) = app.opener().open_url(url.as_str(), None::<&str>) {
            log::warn!("外链交系统浏览器失败: {} ({})", url, e);
        }
    } else {
        log::warn!("已拦截应用窗口的非自家 origin 导航: {}", url);
    }
    false
}

/// 隐藏主窗口（无 main 窗口时静默成功）。
/// 泛型化以便测试用 `tauri::test::mock_builder`（MockRuntime）直接验证。
fn hide_main_window<R: tauri::Runtime>(app: &impl tauri::Manager<R>) -> Result<(), String> {
    if let Some(window) = app.get_webview_window("main") {
        window.hide().map_err(|e| e.to_string())
    } else {
        Ok(())
    }
}

/// 将主窗口隐藏到系统托盘
///
/// 由前端的 Escape 逐层退出链最后一层触发。仅在用户开启了
/// `minimize_to_tray` 设置时才会被调用。
#[tauri::command]
#[specta::specta]
pub fn hide_to_tray(app: tauri::AppHandle) -> Result<(), String> {
    crate::window_state::persist_main_window_state(&app);
    hide_main_window(&app)
}

pub fn app_dev_port(app: &tauri::AppHandle) -> Option<u16> {
    if cfg!(debug_assertions) {
        app.config().build.dev_url.as_ref().and_then(|u| u.port())
    } else {
        None
    }
}

/// 在独立原生窗口中打开指定 release 的详情页。
///
/// 同一 release 已打开独立窗口时直接聚焦复用，不重复建窗；不同 release 允许并行多开。
/// 必须在 async + spawn_blocking 中建窗：Windows 下 WebView2 build() 的 WaitWithPump
/// 在主线程或 tokio reactor 线程执行会导致自我死锁或阻塞事件循环。
#[tauri::command]
#[specta::specta]
pub async fn open_release_detail_window(
    app: tauri::AppHandle,
    release_id: i64,
    title: String,
) -> Result<(), String> {
    if release_id <= 0 {
        return Err("err.invalid_release_id".to_string());
    }
    let label = release_detail_window_label(release_id);
    if let Some(existing) = app.get_webview_window(&label) {
        crate::focus::show_and_focus(&existing);
        return Ok(());
    }

    let window_title = if title.trim().is_empty() {
        "RelWatch".to_string()
    } else {
        title
    };
    let dev_port = app_dev_port(&app);
    let app_for_build = app.clone();
    let app_for_nav = app.clone();
    let url_path = format!("index.html?window=release-detail&releaseId={}", release_id);

    tauri::async_runtime::spawn_blocking(move || {
        match tauri::WebviewWindowBuilder::new(
            &app_for_build,
            &label,
            tauri::WebviewUrl::App(url_path.into()),
        )
        .title(window_title)
        .inner_size(RELEASE_DETAIL_WIDTH, RELEASE_DETAIL_HEIGHT)
        .min_inner_size(RELEASE_DETAIL_MIN_WIDTH, RELEASE_DETAIL_MIN_HEIGHT)
        .resizable(true)
        .center()
        .disable_drag_drop_handler()
        .on_navigation(move |url| handle_app_window_navigation(&app_for_nav, url, dev_port))
        .build()
        {
            Ok(_) => Ok(()),
            // 并发双击弹出时可能已有另一请求先完成建窗：直接聚焦复用，不报伪错误
            Err(_) if app_for_build.get_webview_window(&label).is_some() => {
                if let Some(existing) = app_for_build.get_webview_window(&label) {
                    crate::focus::show_and_focus(&existing);
                }
                Ok(())
            }
            Err(e) => Err(e.to_string()),
        }
    })
    .await
    .map_err(|e| e.to_string())?
}

#[cfg(test)]
mod tests {
    use super::*;
    use tauri::test::{mock_builder, mock_context, noop_assets};

    fn mock_app() -> tauri::App<tauri::test::MockRuntime> {
        mock_builder().build(mock_context(noop_assets())).unwrap()
    }

    #[test]
    fn test_hide_main_window_without_main_window_is_noop() {
        // mock app 默认无任何窗口：应静默成功（不报错）
        let app = mock_app();
        assert_eq!(hide_main_window(app.handle()), Ok(()));
    }

    #[test]
    fn test_hide_main_window_with_main_window_succeeds() {
        // 通过 setup 创建名为 main 的窗口，隐藏应成功
        let app = mock_builder()
            .setup(|app| {
                let _win = tauri::WebviewWindowBuilder::new(
                    app.handle(),
                    "main",
                    tauri::WebviewUrl::App("index.html".into()),
                )
                .build()
                .map_err(|e| e.to_string())?;
                Ok(())
            })
            .build(mock_context(noop_assets()))
            .unwrap();
        assert_eq!(hide_main_window(app.handle()), Ok(()));
    }

    #[test]
    fn test_release_detail_window_label_matches_capability_glob() {
        assert_eq!(release_detail_window_label(42), "release-detail-42");
    }

    #[test]
    fn test_is_own_origin_url() {
        let own_tauri = tauri::Url::parse("tauri://localhost/index.html").unwrap();
        let own_win = tauri::Url::parse("http://tauri.localhost/index.html?window=release-detail&releaseId=1").unwrap();
        let own_dev = tauri::Url::parse("http://localhost:5173/index.html").unwrap();
        let other_dev = tauri::Url::parse("http://localhost:8080/index.html").unwrap();
        let external = tauri::Url::parse("https://github.com/hhelibeb/relwatch").unwrap();
        let media = tauri::Url::parse("http://media.localhost/https%3A%2F%2Fexample.com%2Fa.png").unwrap();

        assert!(is_own_origin_url(&own_tauri, None));
        assert!(is_own_origin_url(&own_win, None));
        assert!(is_own_origin_url(&own_dev, Some(5173)));
        assert!(!is_own_origin_url(&own_dev, None));
        assert!(!is_own_origin_url(&other_dev, Some(5173)));
        assert!(!is_own_origin_url(&external, Some(5173)));
        assert!(!is_own_origin_url(&media, Some(5173)));
    }
}
