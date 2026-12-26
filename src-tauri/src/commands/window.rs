use std::sync::{
    atomic::{AtomicBool, Ordering},
    Arc,
};
use tauri::Manager;

const RELEASE_DETAIL_WIDTH: f64 = 760.0;
const RELEASE_DETAIL_HEIGHT: f64 = 720.0;
const RELEASE_DETAIL_MIN_WIDTH: f64 = 480.0;
const RELEASE_DETAIL_MIN_HEIGHT: f64 = 380.0;

const CLEAR_MICA_BACKDROP_SCRIPT: &str = "delete window.__RELWATCH_WINDOW_BACKDROP__; if (document.documentElement) { delete document.documentElement.dataset.backdrop; }";

/// 跟踪单窗口 Mica 启用结果的回退守卫。
///
/// `configure_borderless_window_builder` 为避免 Win11 首屏闪屏需在 `build()` 前注册
/// `initialization_script`；若随后 `apply_borderless_window_effects` 中 DWM 材质失败，
/// 仅在建窗后立即 `eval` 可能早于页面加载而被再次注入的初始化脚本覆盖。
/// 通过与 `on_page_load` 共享本守卫，在首次加载与后续刷新时均能可靠清除前端 Mica 标记。
#[derive(Clone, Default)]
pub struct BorderlessMicaGuard {
    failed: Arc<AtomicBool>,
}

impl BorderlessMicaGuard {
    pub fn is_failed(&self) -> bool {
        self.failed.load(Ordering::Acquire)
    }

    #[cfg_attr(not(target_os = "windows"), allow(dead_code))]
    pub fn mark_failed_and_fallback<R: tauri::Runtime>(&self, window: &tauri::WebviewWindow<R>) {
        self.failed.store(true, Ordering::Release);
        let _ = window.set_background_color(None);
        let _ = window.eval(CLEAR_MICA_BACKDROP_SCRIPT);
    }
}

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

#[cfg(target_os = "windows")]
fn windows_build_number() -> u32 {
    #[repr(C)]
    #[allow(non_snake_case)]
    struct OsVersionInfoW {
        dwOSVersionInfoSize: u32,
        dwMajorVersion: u32,
        dwMinorVersion: u32,
        dwBuildNumber: u32,
        dwPlatformId: u32,
        szCSDVersion: [u16; 128],
    }

    #[link(name = "ntdll")]
    extern "system" {
        fn RtlGetVersion(version_info: *mut OsVersionInfoW) -> i32;
    }

    let mut info = OsVersionInfoW {
        dwOSVersionInfoSize: std::mem::size_of::<OsVersionInfoW>() as u32,
        dwMajorVersion: 0,
        dwMinorVersion: 0,
        dwBuildNumber: 0,
        dwPlatformId: 0,
        szCSDVersion: [0; 128],
    };
    let status = unsafe { RtlGetVersion(&mut info) };
    if status == 0 && info.dwMajorVersion >= 10 {
        info.dwBuildNumber
    } else {
        0
    }
}

/// Windows 11 22H2+ (build >= 22621) 原生支持 `DWMWA_SYSTEMBACKDROP_TYPE`（Mica / Mica Alt）。
/// Windows 10 及旧版系统与非 Windows 平台返回 `false`，自动降级为纯色标题栏。
pub fn supports_windows_mica() -> bool {
    #[cfg(target_os = "windows")]
    {
        windows_build_number() >= 22621
    }
    #[cfg(not(target_os = "windows"))]
    {
        false
    }
}

/// 将用户主题设置映射到 Tauri 原生窗口主题（用于首屏同步 Mica 材质深浅色）。
pub fn window_theme_from_setting(setting: Option<&str>) -> Option<tauri::Theme> {
    match setting {
        Some("dark") => Some(tauri::Theme::Dark),
        Some("light") | Some("paper") => Some(tauri::Theme::Light),
        _ => None,
    }
}

/// 从应用数据库读取当前主题对应的初始窗口深浅色。
pub fn resolve_initial_window_theme(app: &tauri::AppHandle) -> Option<tauri::Theme> {
    let state = app.try_state::<crate::types::AppState>()?;
    let conn = state.db.get().ok()?;
    let raw = crate::db::settings::get_setting(&conn, crate::db::settings::KEY_THEME)
        .ok()
        .flatten();
    window_theme_from_setting(raw.as_deref())
}

/// 为主窗口与独立详情窗挂载统一的无边框与 Mica 预备配置。
pub fn configure_borderless_window_builder<'a, R: tauri::Runtime, M: Manager<R>>(
    mut builder: tauri::WebviewWindowBuilder<'a, R, M>,
    initial_theme: Option<tauri::Theme>,
) -> (tauri::WebviewWindowBuilder<'a, R, M>, BorderlessMicaGuard) {
    let mica_guard = BorderlessMicaGuard::default();
    builder = builder.decorations(false).theme(initial_theme);
    if supports_windows_mica() {
        let guard_for_load = mica_guard.clone();
        // 仅将 WebView2 底色设为透明而不开 transparent(true)，
        // 这样既能让 DWM Mica 材质透出标题栏，又保留 Windows 11 原生圆角与阴影。
        builder = builder
            .background_color(tauri::window::Color(0, 0, 0, 0))
            .initialization_script("window.__RELWATCH_WINDOW_BACKDROP__ = 'mica';")
            .on_page_load(move |window, payload| {
                if guard_for_load.is_failed()
                    && matches!(
                        payload.event(),
                        tauri::webview::PageLoadEvent::Started
                            | tauri::webview::PageLoadEvent::Finished
                    )
                {
                    let _ = window.eval(CLEAR_MICA_BACKDROP_SCRIPT);
                }
            });
    }
    (builder, mica_guard)
}

/// 为无边框窗口启用系统原生视觉细节：
/// - Windows 11：原生圆角（`DWMWCP_ROUND`）+ 22H2+ 云母材质（优先 Mica Alt，回退标准 Mica）；
/// - Windows 10 与非 Windows：静默跳过，优雅降级为纯色标题栏。
pub fn apply_borderless_window_effects<R: tauri::Runtime>(
    window: &tauri::WebviewWindow<R>,
    mica_guard: &BorderlessMicaGuard,
) {
    #[cfg(target_os = "windows")]
    {
        use windows::Win32::Foundation::HWND;
        use windows::Win32::Graphics::Dwm::{
            DwmExtendFrameIntoClientArea, DwmSetWindowAttribute, DWMSBT_MAINWINDOW,
            DWMSBT_TABBEDWINDOW, DWMWA_SYSTEMBACKDROP_TYPE, DWMWA_WINDOW_CORNER_PREFERENCE,
            DWMWCP_ROUND, DWM_SYSTEMBACKDROP_TYPE, DWM_WINDOW_CORNER_PREFERENCE,
        };
        use windows::Win32::UI::Controls::MARGINS;

        if let Ok(raw_hwnd) = window.hwnd() {
            let hwnd = HWND(raw_hwnd.0);
            let corner = DWMWCP_ROUND;
            let _ = unsafe {
                DwmSetWindowAttribute(
                    hwnd,
                    DWMWA_WINDOW_CORNER_PREFERENCE,
                    &corner as *const DWM_WINDOW_CORNER_PREFERENCE as *const core::ffi::c_void,
                    std::mem::size_of::<DWM_WINDOW_CORNER_PREFERENCE>() as u32,
                )
            };

            if supports_windows_mica() {
                let margins = MARGINS {
                    cxLeftWidth: -1,
                    cxRightWidth: -1,
                    cyTopHeight: -1,
                    cyBottomHeight: -1,
                };
                let extended = unsafe { DwmExtendFrameIntoClientArea(hwnd, &margins) }.is_ok();
                let applied = extended
                    && [DWMSBT_TABBEDWINDOW, DWMSBT_MAINWINDOW]
                        .iter()
                        .any(|backdrop| {
                            unsafe {
                                DwmSetWindowAttribute(
                                    hwnd,
                                    DWMWA_SYSTEMBACKDROP_TYPE,
                                    backdrop as *const DWM_SYSTEMBACKDROP_TYPE
                                        as *const core::ffi::c_void,
                                    std::mem::size_of::<DWM_SYSTEMBACKDROP_TYPE>() as u32,
                                )
                            }
                            .is_ok()
                        });
                if !applied {
                    mica_guard.mark_failed_and_fallback(window);
                }
            }
        } else if supports_windows_mica() {
            mica_guard.mark_failed_and_fallback(window);
        }
    }
    #[cfg(not(target_os = "windows"))]
    {
        let _ = (window, mica_guard);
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
    let initial_theme = resolve_initial_window_theme(&app);
    let app_for_build = app.clone();
    let app_for_nav = app.clone();
    let url_path = format!("index.html?window=release-detail&releaseId={}", release_id);

    tauri::async_runtime::spawn_blocking(move || {
        let (builder, mica_guard) = configure_borderless_window_builder(
            tauri::WebviewWindowBuilder::new(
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
            .on_navigation(move |url| handle_app_window_navigation(&app_for_nav, url, dev_port)),
            initial_theme,
        );
        match builder.build()
        {
            Ok(win) => {
                apply_borderless_window_effects(&win, &mica_guard);
                Ok(())
            }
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

    #[test]
    fn test_window_theme_from_setting() {
        assert_eq!(window_theme_from_setting(Some("dark")), Some(tauri::Theme::Dark));
        assert_eq!(window_theme_from_setting(Some("light")), Some(tauri::Theme::Light));
        assert_eq!(window_theme_from_setting(Some("paper")), Some(tauri::Theme::Light));
        assert_eq!(window_theme_from_setting(Some("system")), None);
        assert_eq!(window_theme_from_setting(None), None);
    }

    #[test]
    fn test_borderless_builder_and_effects_smoke_on_mock_window() {
        let app = mock_builder()
            .setup(|app| {
                let (builder, mica_guard) = configure_borderless_window_builder(
                    tauri::WebviewWindowBuilder::new(
                        app.handle(),
                        "main",
                        tauri::WebviewUrl::App("index.html".into()),
                    ),
                    Some(tauri::Theme::Dark),
                );
                let win = builder.build().map_err(|e| e.to_string())?;
                assert!(!mica_guard.is_failed());
                apply_borderless_window_effects(&win, &mica_guard);
                // MockRuntime 无真实 HWND：若运行环境声明支持 Win11 Mica，应可靠触发回退标记
                assert_eq!(mica_guard.is_failed(), supports_windows_mica());
                mica_guard.mark_failed_and_fallback(&win);
                assert!(mica_guard.is_failed());
                Ok(())
            })
            .build(mock_context(noop_assets()))
            .unwrap();
        drop(app);
    }
}
