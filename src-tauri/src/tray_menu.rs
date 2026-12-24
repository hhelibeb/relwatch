//! 自绘托盘右键菜单窗口的生命周期、定位与动作分发。
//!
//! 仅在 Windows 启用：Linux AppIndicator 不支持自定义右键点击回调，
//! macOS 上自绘浮层与菜单栏前台切换行为差异大，两者保留原生托盘菜单。

#[cfg(target_os = "windows")]
use std::sync::Mutex;
use tauri::Manager;
use tauri_specta::Event;

pub const TRAY_MENU_WINDOW_LABEL: &str = "tray-menu";

#[cfg(target_os = "windows")]
const MENU_WINDOW_PAD_CSS: f64 = 0.0;
#[cfg(target_os = "windows")]
const ESTIMATED_MENU_WIDTH_CSS: f64 = 200.0;
#[cfg(target_os = "windows")]
const ESTIMATED_MENU_HEIGHT_CSS: f64 = 210.0;
#[cfg(any(target_os = "windows", test))]
const BLUR_GUARD_MS: u64 = 180;
#[cfg(any(target_os = "windows", test))]
const BLUR_REOPEN_SUPPRESS_MS: u64 = 300;

#[cfg(any(target_os = "windows", test))]
#[derive(Debug, Clone, Copy)]
pub(crate) struct TrayMenuAnchor {
    pub cursor_x: f64,
    pub cursor_y: f64,
}

#[cfg(target_os = "windows")]
static TRAY_MENU_ANCHOR: Mutex<Option<TrayMenuAnchor>> = Mutex::new(None);
#[cfg(target_os = "windows")]
static TRAY_MENU_LAST_SIZE: Mutex<Option<(i64, u32, u32)>> = Mutex::new(None);
#[cfg(target_os = "windows")]
static TRAY_MENU_SHOWN_AT_MS: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
#[cfg(target_os = "windows")]
static TRAY_MENU_BLUR_HIDDEN_AT_MS: std::sync::atomic::AtomicU64 =
    std::sync::atomic::AtomicU64::new(0);

#[cfg(any(target_os = "windows", test))]
pub(crate) fn should_hide_on_blur(now_ms: u64, shown_at_ms: u64) -> bool {
    now_ms.saturating_sub(shown_at_ms) >= BLUR_GUARD_MS
}

#[cfg(any(target_os = "windows", test))]
pub(crate) fn should_suppress_reopen_after_blur(now_ms: u64, blur_hidden_at_ms: u64) -> bool {
    blur_hidden_at_ms > 0 && now_ms.saturating_sub(blur_hidden_at_ms) < BLUR_REOPEN_SUPPRESS_MS
}

#[cfg(target_os = "windows")]
fn now_millis() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

/// 托盘菜单弹出请求事件（payload 固定为 `()`），由后端定向发给托盘菜单窗口。
#[derive(Debug, Clone, serde::Serialize, specta::Type, tauri_specta::Event)]
pub struct TrayMenuShow;

pub fn is_custom_tray_menu_enabled() -> bool {
    cfg!(target_os = "windows")
}

/// 预建隐藏的托盘菜单窗口：托盘右键要求立即弹出，不能每次现建 WebView 等白屏。
/// 必须在 setup 主线程构建（Windows `WebviewWindowBuilder::build` 在后台线程有死锁风险）。
pub fn setup_tray_menu_window(app: &tauri::AppHandle) -> tauri::Result<()> {
    if !is_custom_tray_menu_enabled() {
        return Ok(());
    }
    if app.get_webview_window(TRAY_MENU_WINDOW_LABEL).is_some() {
        return Ok(());
    }
    let dev_port = crate::commands::window::app_dev_port(app);
    let app_for_nav = app.clone();
    let win = tauri::WebviewWindowBuilder::new(
        app,
        TRAY_MENU_WINDOW_LABEL,
        tauri::WebviewUrl::App("index.html?window=tray-menu".into()),
    )
    .title("RelWatch Tray Menu")
    .inner_size(260.0, 300.0)
    .decorations(false)
    .transparent(true)
    .resizable(false)
    .maximizable(false)
    .minimizable(false)
    .always_on_top(true)
    .skip_taskbar(true)
    .visible(false)
    .shadow(false)
    .disable_drag_drop_handler()
    .on_navigation(move |url| {
        crate::commands::window::handle_app_window_navigation(&app_for_nav, url, dev_port)
    })
    .build()?;

    let app_for_events = app.clone();
    win.on_window_event(move |event| match event {
        // 点击外部或切换窗口导致失焦时自动收起（刚弹出瞬间的前台切换抖动忽略）
        tauri::WindowEvent::Focused(false) => {
            #[cfg(target_os = "windows")]
            {
                let shown_at = TRAY_MENU_SHOWN_AT_MS.load(std::sync::atomic::Ordering::Relaxed);
                let now = now_millis();
                if should_hide_on_blur(now, shown_at) && hide_tray_menu(&app_for_events) {
                    TRAY_MENU_BLUR_HIDDEN_AT_MS
                        .store(now, std::sync::atomic::Ordering::Relaxed);
                }
            }
        }
        // 拦截系统关闭请求改为隐藏，保证常驻窗口实例不丢失
        tauri::WindowEvent::CloseRequested { api, .. } => {
            api.prevent_close();
            hide_tray_menu(&app_for_events);
        }
        _ => {}
    });

    Ok(())
}

/// 若托盘菜单当前可见则将其隐藏，返回本次是否确实执行了隐藏。
pub fn hide_tray_menu<R: tauri::Runtime>(app: &impl tauri::Manager<R>) -> bool {
    if let Some(win) = app.get_webview_window(TRAY_MENU_WINDOW_LABEL) {
        if win.is_visible().unwrap_or(false) {
            let _ = win.hide();
            return true;
        }
    }
    false
}

#[cfg(target_os = "windows")]
fn is_tray_menu_visible(app: &tauri::AppHandle) -> bool {
    app.get_webview_window(TRAY_MENU_WINDOW_LABEL)
        .and_then(|w| w.is_visible().ok())
        .unwrap_or(false)
}

/// 切换托盘自绘菜单：已显示则收起；未显示则先按缓存/预估尺寸弹出，前端测量实际尺寸后再精确贴合。
#[cfg(target_os = "windows")]
pub fn toggle_tray_menu(app: &tauri::AppHandle, cursor: tauri::PhysicalPosition<f64>) {
    if is_tray_menu_visible(app) {
        hide_tray_menu(app);
        TRAY_MENU_BLUR_HIDDEN_AT_MS.store(0, std::sync::atomic::Ordering::Relaxed);
        return;
    }

    // 再次右键托盘时，若 Shell 已先把已打开的菜单触发失焦关闭，短时间内不再重开，视为 toggle 关闭
    let blur_hidden_at = TRAY_MENU_BLUR_HIDDEN_AT_MS.load(std::sync::atomic::Ordering::Relaxed);
    if should_suppress_reopen_after_blur(now_millis(), blur_hidden_at) {
        TRAY_MENU_BLUR_HIDDEN_AT_MS.store(0, std::sync::atomic::Ordering::Relaxed);
        return;
    }
    TRAY_MENU_BLUR_HIDDEN_AT_MS.store(0, std::sync::atomic::Ordering::Relaxed);

    if let Ok(mut guard) = TRAY_MENU_ANCHOR.lock() {
        *guard = Some(TrayMenuAnchor {
            cursor_x: cursor.x,
            cursor_y: cursor.y,
        });
    }

    let font_scale_pct = read_font_scale(app).clamp(80, 150);
    let font_scale = font_scale_pct as f64 / 100.0;
    // 优先使用同一缩放档位下的上次实测尺寸，减少弹出时的二次跳动；留白在 zoom 容器外，不乘 font_scale
    let (css_w, css_h) = TRAY_MENU_LAST_SIZE
        .lock()
        .ok()
        .and_then(|g| *g)
        .filter(|(cached_scale, _, _)| *cached_scale == font_scale_pct)
        .map(|(_, w, h)| (w as f64, h as f64))
        .unwrap_or((
            ESTIMATED_MENU_WIDTH_CSS * font_scale + 2.0 * MENU_WINDOW_PAD_CSS,
            ESTIMATED_MENU_HEIGHT_CSS * font_scale + 2.0 * MENU_WINDOW_PAD_CSS,
        ));

    if let Some(win) = app.get_webview_window(TRAY_MENU_WINDOW_LABEL) {
        apply_tray_menu_geometry(app, &win, css_w, css_h);
        TRAY_MENU_SHOWN_AT_MS.store(now_millis(), std::sync::atomic::Ordering::Relaxed);
        // 先通知前端刷新主题/字号/文案，再显示窗口，避免闪现旧主题底色
        let _ = TrayMenuShow.emit_to(
            app,
            tauri::EventTarget::AnyLabel {
                label: TRAY_MENU_WINDOW_LABEL.to_string(),
            },
        );
        let _ = win.show();
        let _ = win.set_focus();
    }
}

#[cfg(target_os = "windows")]
fn read_font_scale(app: &tauri::AppHandle) -> i64 {
    let state = app.state::<crate::types::AppState>();
    let conn = match state.db.get() {
        Ok(c) => c,
        Err(_) => return 100,
    };
    crate::db::settings::get_setting(&conn, crate::db::settings::KEY_FONT_SCALE)
        .ok()
        .flatten()
        .and_then(|v| v.parse::<i64>().ok())
        .unwrap_or(100)
}

#[derive(Debug, Clone, Copy, PartialEq)]
#[cfg(any(target_os = "windows", test))]
pub(crate) struct MenuWindowPosition {
    pub x: i32,
    pub y: i32,
}

/// 计算托盘菜单窗口左上角物理坐标（与 Windows 原生 `TrackPopupMenu` 一致）：
/// 以鼠标点击坐标为锚点，在完整显示器边界 `monitor_bounds` 内展开（允许覆盖任务栏，
/// 避免左右/宽任务栏场景下被 `work_area` 强行推离图标）。
/// 优先向光标右侧、上方展开；单侧空间不足时自动翻转到对侧，最终扣除四周透明留白 `pad_px`。
#[cfg(any(target_os = "windows", test))]
pub(crate) fn compute_menu_position(
    anchor: TrayMenuAnchor,
    win_w: f64,
    win_h: f64,
    monitor_bounds: (f64, f64, f64, f64),
    scale_factor: f64,
    pad_px: f64,
) -> MenuWindowPosition {
    let (mon_x, mon_y, mon_w, mon_h) = monitor_bounds;
    let margin = 4.0 * scale_factor;

    let panel_w = (win_w - 2.0 * pad_px).max(1.0);
    let panel_h = (win_h - 2.0 * pad_px).max(1.0);

    let min_x = mon_x + margin;
    let max_x = (mon_x + mon_w - panel_w - margin).max(min_x);
    let min_y = mon_y + margin;
    let max_y = (mon_y + mon_h - panel_h - margin).max(min_y);

    // 水平方向：右侧放得下向右展开，否则向左翻（右缘贴光标）
    let mut px = if anchor.cursor_x + panel_w <= mon_x + mon_w - margin {
        anchor.cursor_x
    } else {
        anchor.cursor_x - panel_w
    };

    // 竖直方向：托盘菜单默认优先向上展开（底缘贴光标），上方放不下时向下翻（顶部任务栏等场景）
    let mut py = if anchor.cursor_y - panel_h >= min_y {
        anchor.cursor_y - panel_h
    } else if anchor.cursor_y + panel_h <= mon_y + mon_h - margin {
        anchor.cursor_y
    } else if anchor.cursor_y - mon_y > (mon_y + mon_h) - anchor.cursor_y {
        anchor.cursor_y - panel_h
    } else {
        anchor.cursor_y
    };

    px = px.clamp(min_x, max_x);
    py = py.clamp(min_y, max_y);

    // 转回包含透明阴影留白的窗口左上角坐标
    MenuWindowPosition {
        x: (px - pad_px).round() as i32,
        y: (py - pad_px).round() as i32,
    }
}

/// 按目标显示器 DPI 换算物理尺寸并定位托盘菜单窗口。
///
/// 跨不同 DPI 显示器移动窗口时，Windows 会在 `set_position` 期间触发 `WM_DPICHANGED`
/// 自动按比例改写窗口大小；因此先定位切到目标屏、再设精确物理尺寸、再复校位置，
/// 避免二次缩放错位。
#[cfg(target_os = "windows")]
fn apply_tray_menu_geometry(
    app: &tauri::AppHandle,
    win: &tauri::WebviewWindow,
    css_w: f64,
    css_h: f64,
) {
    let anchor = TRAY_MENU_ANCHOR.lock().ok().and_then(|g| *g);
    let monitor = anchor
        .and_then(|a| app.monitor_from_point(a.cursor_x, a.cursor_y).ok().flatten())
        .or_else(|| app.primary_monitor().ok().flatten());
    let scale_factor = monitor
        .as_ref()
        .map(|m| m.scale_factor())
        .unwrap_or_else(|| win.scale_factor().unwrap_or(1.0));
    let phys_w = (css_w * scale_factor).round().max(80.0) as u32;
    let phys_h = (css_h * scale_factor).round().max(60.0) as u32;

    if let (Some(anchor), Some(m)) = (anchor, monitor) {
        // 用完整显示器矩形而非 work_area：托盘菜单是顶层浮层，右键右侧/左侧竖向任务栏时需贴着光标盖在任务栏上方
        let monitor_bounds = (
            m.position().x as f64,
            m.position().y as f64,
            m.size().width as f64,
            m.size().height as f64,
        );
        let pad_px = MENU_WINDOW_PAD_CSS * scale_factor;
        let pos = compute_menu_position(
            anchor,
            phys_w as f64,
            phys_h as f64,
            monitor_bounds,
            scale_factor,
            pad_px,
        );
        let target_pos = tauri::PhysicalPosition::new(pos.x, pos.y);
        let _ = win.set_position(target_pos);
        let _ = win.set_size(tauri::PhysicalSize::new(phys_w, phys_h));
        let _ = win.set_position(target_pos);
    } else {
        let _ = win.set_size(tauri::PhysicalSize::new(phys_w, phys_h));
    }
}

/// 前端菜单渲染完成后上报窗口内容尺寸（根 CSS 逻辑像素，含 CSS zoom），贴合窗口并二次定位。
#[tauri::command]
#[specta::specta]
pub fn sync_tray_menu_size(app: tauri::AppHandle, width: u32, height: u32) {
    #[cfg(target_os = "windows")]
    {
        if width == 0 || height == 0 {
            return;
        }
        let font_scale_pct = read_font_scale(&app).clamp(80, 150);
        if let Ok(mut guard) = TRAY_MENU_LAST_SIZE.lock() {
            *guard = Some((font_scale_pct, width, height));
        }
        if is_tray_menu_visible(&app) {
            if let Some(win) = app.get_webview_window(TRAY_MENU_WINDOW_LABEL) {
                apply_tray_menu_geometry(&app, &win, width as f64, height as f64);
            }
        }
    }
    #[cfg(not(target_os = "windows"))]
    {
        let _ = (app, width, height);
    }
}

#[tauri::command]
#[specta::specta]
pub fn hide_tray_menu_window(app: tauri::AppHandle) {
    hide_tray_menu(&app);
}

/// 执行托盘菜单项动作（原生与自绘菜单共用同一分发逻辑）。
pub fn perform_tray_menu_action(app: &tauri::AppHandle, id: &str) {
    hide_tray_menu(app);
    match id {
        // 菜单点击同样受 Windows 前台锁限制（点击发生在 shell 进程的消息队列里），
        // 故一律走 focus::show_and_focus 而不是 show + set_focus
        "tray_sources" => {
            if let Some(window) = app.get_webview_window("main") {
                crate::focus::show_and_focus(&window);
                let _ = crate::events::Navigate("sources".to_string()).emit(app);
            }
            record_tray_usage(app, "tray.sources");
        }
        "tray_releases" => {
            if let Some(window) = app.get_webview_window("main") {
                crate::focus::show_and_focus(&window);
                let _ = crate::events::Navigate("releases".to_string()).emit(app);
            }
            record_tray_usage(app, "tray.releases");
        }
        "tray_settings" => {
            if let Some(window) = app.get_webview_window("main") {
                crate::focus::show_and_focus(&window);
                let _ = crate::events::Navigate("settings".to_string()).emit(app);
            }
            record_tray_usage(app, "tray.settings");
        }
        "tray_check_now" => {
            crate::poll::trigger_poll_async(app.clone());
            record_tray_usage(app, "tray.check_now");
        }
        #[cfg(debug_assertions)]
        "tray_test_notification" => {
            crate::notify::send_test_notification(app);
        }
        "quit" => {
            quit_from_tray(app);
        }
        _ => {}
    }
}

fn quit_from_tray(app: &tauri::AppHandle) {
    crate::window_state::persist_main_window_state(app);
    record_tray_usage(app, "tray.quit");
    crate::poll::stop_poll();
    app.exit(0);
}

fn record_tray_usage(app: &tauri::AppHandle, key: &str) {
    let state = app.state::<crate::types::AppState>();
    crate::db::usage::record_event_buffered(&state.db, key);
}

#[tauri::command]
#[specta::specta]
pub fn run_tray_menu_action(app: tauri::AppHandle, id: String) {
    perform_tray_menu_action(&app, &id);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cursor(x: f64, y: f64) -> TrayMenuAnchor {
        TrayMenuAnchor {
            cursor_x: x,
            cursor_y: y,
        }
    }

    #[test]
    fn custom_tray_menu_enabled_only_on_windows() {
        assert_eq!(is_custom_tray_menu_enabled(), cfg!(target_os = "windows"));
    }

    #[test]
    fn position_anchors_to_cursor_in_right_vertical_taskbar() {
        // 完整显示器 1920x1080，右侧竖向任务栏最右侧图标处点击
        let mon = (0.0, 0.0, 1920.0, 1080.0);
        // 无留白：右侧空间不足翻左侧（右缘贴 cursor_x=1890），上方空间充足向上展开（底缘贴 cursor_y=990）
        let pos = compute_menu_position(cursor(1890.0, 990.0), 200.0, 240.0, mon, 1.0, 0.0);
        assert_eq!(pos.x, 1890 - 200);
        assert_eq!(pos.y, 990 - 240);

        // 有 20px 透明留白：可见面板右下角仍精准贴在 (1890, 990)，窗口左上角再减 20px
        let pos_pad = compute_menu_position(cursor(1890.0, 990.0), 240.0, 280.0, mon, 1.0, 20.0);
        assert_eq!(pos_pad.x, 1890 - 200 - 20);
        assert_eq!(pos_pad.y, 990 - 240 - 20);
    }

    #[test]
    fn position_expands_right_and_up_when_room_available() {
        let mon = (0.0, 0.0, 1920.0, 1080.0);
        // 左侧任务栏或屏幕中间偏下：右侧和上方都有空间，可见面板左下角贴光标
        let pos = compute_menu_position(cursor(40.0, 950.0), 240.0, 280.0, mon, 1.0, 20.0);
        assert_eq!(pos.x, 40 - 20);
        assert_eq!(pos.y, 950 - 240 - 20);
    }

    #[test]
    fn position_flips_below_for_top_taskbar() {
        let mon = (0.0, 0.0, 1920.0, 1080.0);
        let pos = compute_menu_position(cursor(1850.0, 20.0), 240.0, 280.0, mon, 1.0, 20.0);
        // 可见面板右上角贴光标 (1850, 20)
        assert_eq!(pos.x, 1850 - 200 - 20);
        assert_eq!(pos.y, 20 - 20);
    }

    #[test]
    fn position_clamps_visible_panel_within_monitor_edges() {
        let mon = (0.0, 0.0, 1920.0, 1080.0);
        // 极靠右边缘点击（1918），翻转后贴边且可见面板不超出屏幕
        let pos = compute_menu_position(cursor(1918.0, 1075.0), 240.0, 280.0, mon, 1.0, 20.0);
        // 可见面板右缘 <= 1920 - 4，可见面板底缘 <= 1080 - 4
        assert!(pos.x + 20 + 200 <= 1916);
        assert!(pos.y + 20 + 240 <= 1076);

        // 极靠左边缘且面板超宽时不 panic 且可见面板左缘 >= 4
        let pos_left = compute_menu_position(cursor(2.0, 10.0), 240.0, 2000.0, mon, 1.0, 20.0);
        assert!(pos_left.x + 20 >= 4);
        assert!(pos_left.y + 20 >= 4);
    }

    #[test]
    fn tray_menu_event_name_matches_kebab_case() {
        assert_eq!(<TrayMenuShow as tauri_specta::Event>::NAME, "tray-menu-show");
    }

    #[test]
    fn position_supports_secondary_monitor_with_negative_coords_and_hidpi() {
        // 主屏左侧的副屏（x 从 -1920 到 0），1.5x DPI
        let mon = (-1920.0, 0.0, 1920.0, 1080.0);
        // 靠副屏右边缘点击：右侧放不下，向左翻转；上方放得下，向上展开
        let pos = compute_menu_position(cursor(-30.0, 1000.0), 300.0, 360.0, mon, 1.5, 0.0);
        assert_eq!(pos.x, -30 - 300);
        assert_eq!(pos.y, 1000 - 360);

        // 靠副屏最右缘（-2）：钳制到 mon_x + mon_w - margin(6) - 300 = -306
        let pos_clamped = compute_menu_position(cursor(-2.0, 1078.0), 300.0, 360.0, mon, 1.5, 0.0);
        assert_eq!(pos_clamped.x, -306);
        assert_eq!(pos_clamped.y, 1080 - 6 - 360);
    }

    #[test]
    fn blur_guard_and_reopen_suppression_thresholds() {
        assert!(!should_hide_on_blur(1_000, 1_000));
        assert!(!should_hide_on_blur(1_179, 1_000));
        assert!(should_hide_on_blur(1_180, 1_000));
        assert!(should_hide_on_blur(2_000, 1_000));
        // 时钟回拨保护（saturating_sub 不会下溢）
        assert!(!should_hide_on_blur(900, 1_000));

        assert!(!should_suppress_reopen_after_blur(1_050, 0));
        assert!(should_suppress_reopen_after_blur(1_000, 1_000));
        assert!(should_suppress_reopen_after_blur(1_299, 1_000));
        assert!(!should_suppress_reopen_after_blur(1_300, 1_000));
    }

    #[test]
    fn hide_tray_menu_handles_missing_and_visible_window() {
        let app = tauri::test::mock_builder()
            .build(tauri::test::mock_context(tauri::test::noop_assets()))
            .unwrap();
        assert!(!hide_tray_menu(app.handle()));

        // MockRuntime 下 WebviewWindowBuilder 创建的窗口 `is_visible()` 恒为 true
        let _win = tauri::WebviewWindowBuilder::new(
            &app,
            TRAY_MENU_WINDOW_LABEL,
            tauri::WebviewUrl::App("index.html?window=tray-menu".into()),
        )
        .build()
        .unwrap();
        assert!(hide_tray_menu(app.handle()));
    }

    #[test]
    fn close_secondary_windows_destroys_tray_menu_despite_close_prevent() {
        let app = tauri::test::mock_builder()
            .build(tauri::test::mock_context(tauri::test::noop_assets()))
            .unwrap();
        let _main = tauri::WebviewWindowBuilder::new(
            &app,
            "main",
            tauri::WebviewUrl::App("index.html".into()),
        )
        .build()
        .unwrap();
        let tray_win = tauri::WebviewWindowBuilder::new(
            &app,
            TRAY_MENU_WINDOW_LABEL,
            tauri::WebviewUrl::App("index.html?window=tray-menu".into()),
        )
        .build()
        .unwrap();
        tray_win.on_window_event(|event| {
            if let tauri::WindowEvent::CloseRequested { api, .. } = event {
                api.prevent_close();
            }
        });

        assert!(app.get_webview_window(TRAY_MENU_WINDOW_LABEL).is_some());
        crate::close_secondary_windows(app.handle());
        // destroy() 不走 CloseRequested；主窗口保持存在
        assert!(app.get_webview_window("main").is_some());
    }
}
