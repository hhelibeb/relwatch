//! 全局快捷键唤起/隐藏主窗口管理。
//!
//! 约束与设计要点：
//! 1. 默认不启用（`global_shortcut_enabled = false`、`global_shortcut = ""`）。
//! 2. `tauri-plugin-global-shortcut` 的注册/注销内部会调用 `run_on_main_thread` 并同步等待
//!    返回，因此在 `setup()` 主线程或同步命令中直接调用必然死锁；所有对插件的调用都必须
//!    在异步 worker 线程（`tauri::async_runtime::spawn` / `tokio::task::spawn_blocking`）中执行。
//! 3. 某些桌面环境（如纯 Wayland / 无头环境）下插件 `GlobalHotKeyManager::new()` 可能初始化失败，
//!    启动阶段应容错降级而不阻断应用启动；后续操作通过 `try_state` 判定插件是否可用。
//! 4. 录制快捷键期间前端会调用 `set_paused(true)` 临时注销当前热键，避免按下已绑定的热键把
//!    窗口隐藏导致无法修改；失焦/取消/保存后恢复。

use std::str::FromStr;
use std::sync::Mutex;

use serde_json::json;
use tauri::{AppHandle, Manager, Runtime};
use tauri_plugin_global_shortcut::{Code, GlobalShortcut, Modifiers, Shortcut, ShortcutState};

use crate::db::settings::{
    get_setting_bool, get_setting_str, DEFAULT_GLOBAL_SHORTCUT, DEFAULT_GLOBAL_SHORTCUT_ENABLED,
    DEFAULT_MINIMIZE_TO_TRAY, KEY_GLOBAL_SHORTCUT, KEY_GLOBAL_SHORTCUT_ENABLED,
    KEY_MINIMIZE_TO_TRAY,
};
use crate::types::AppState;

/// 规范化配置结构（纯逻辑，便于校验与单元测试）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParsedShortcut {
    pub shortcut: Shortcut,
    pub canonical: String,
}

/// 按下全局快捷键后针对主窗口的动作决策。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ToggleAction {
    ShowAndFocus,
    HideToTray,
    Minimize,
}

/// 判定按下全局快捷键时主窗口应执行的动作：
/// - 窗口不可见、已最小化、或可见但未聚焦（被其他窗口遮挡）→ 唤起并置前；
/// - 窗口已可见且正处于前台聚焦 → 隐藏到托盘（或最小化，取决于 `minimize_to_tray`）。
pub fn decide_toggle_action(
    visible: bool,
    minimized: bool,
    focused: bool,
    minimize_to_tray: bool,
) -> ToggleAction {
    if !visible || minimized || !focused {
        ToggleAction::ShowAndFocus
    } else if minimize_to_tray {
        ToggleAction::HideToTray
    } else {
        ToggleAction::Minimize
    }
}

fn is_function_key(code: Code) -> bool {
    matches!(
        code,
        Code::F1
            | Code::F2
            | Code::F3
            | Code::F4
            | Code::F5
            | Code::F6
            | Code::F7
            | Code::F8
            | Code::F9
            | Code::F10
            | Code::F11
            | Code::F12
            | Code::F13
            | Code::F14
            | Code::F15
            | Code::F16
            | Code::F17
            | Code::F18
            | Code::F19
            | Code::F20
            | Code::F21
            | Code::F22
            | Code::F23
            | Code::F24
    )
}

fn format_code_canonical(code: Code) -> String {
    match code {
        Code::KeyA => "A".into(),
        Code::KeyB => "B".into(),
        Code::KeyC => "C".into(),
        Code::KeyD => "D".into(),
        Code::KeyE => "E".into(),
        Code::KeyF => "F".into(),
        Code::KeyG => "G".into(),
        Code::KeyH => "H".into(),
        Code::KeyI => "I".into(),
        Code::KeyJ => "J".into(),
        Code::KeyK => "K".into(),
        Code::KeyL => "L".into(),
        Code::KeyM => "M".into(),
        Code::KeyN => "N".into(),
        Code::KeyO => "O".into(),
        Code::KeyP => "P".into(),
        Code::KeyQ => "Q".into(),
        Code::KeyR => "R".into(),
        Code::KeyS => "S".into(),
        Code::KeyT => "T".into(),
        Code::KeyU => "U".into(),
        Code::KeyV => "V".into(),
        Code::KeyW => "W".into(),
        Code::KeyX => "X".into(),
        Code::KeyY => "Y".into(),
        Code::KeyZ => "Z".into(),
        Code::Digit0 => "0".into(),
        Code::Digit1 => "1".into(),
        Code::Digit2 => "2".into(),
        Code::Digit3 => "3".into(),
        Code::Digit4 => "4".into(),
        Code::Digit5 => "5".into(),
        Code::Digit6 => "6".into(),
        Code::Digit7 => "7".into(),
        Code::Digit8 => "8".into(),
        Code::Digit9 => "9".into(),
        Code::Backquote => "`".into(),
        Code::Minus => "-".into(),
        Code::Equal => "=".into(),
        Code::BracketLeft => "[".into(),
        Code::BracketRight => "]".into(),
        Code::Backslash => "\\".into(),
        Code::Semicolon => ";".into(),
        Code::Quote => "'".into(),
        Code::Comma => ",".into(),
        Code::Period => ".".into(),
        Code::Slash => "/".into(),
        Code::ArrowUp => "Up".into(),
        Code::ArrowDown => "Down".into(),
        Code::ArrowLeft => "Left".into(),
        Code::ArrowRight => "Right".into(),
        other => other.to_string(),
    }
}

/// 将已解析的 `Shortcut` 格式化为稳定可读的规范字符串（同时可直接被 `Shortcut::from_str` 再次解析）。
pub fn format_canonical_shortcut(shortcut: &Shortcut) -> String {
    let mut parts: Vec<String> = Vec::with_capacity(5);
    if shortcut.mods.contains(Modifiers::CONTROL) {
        parts.push("Ctrl".into());
    }
    if shortcut.mods.contains(Modifiers::ALT) {
        parts.push("Alt".into());
    }
    if shortcut.mods.contains(Modifiers::SHIFT) {
        parts.push("Shift".into());
    }
    if shortcut.mods.contains(Modifiers::SUPER) {
        parts.push("Super".into());
    }
    parts.push(format_code_canonical(shortcut.key));
    parts.join("+")
}

/// 校验并规范化全局快捷键字符串。
/// 失败时返回遵循项目 IPC 约定的 `err.*` 错误码。
pub fn parse_and_validate_shortcut(raw: &str) -> Result<ParsedShortcut, String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err("err.global_shortcut_empty".to_string());
    }
    // 兼容常见别名 Meta / Win / Windows
    let normalized_input: String = trimmed
        .split('+')
        .map(|part| {
            let p = part.trim();
            match p.to_ascii_uppercase().as_str() {
                "META" | "WIN" | "WINDOWS" => "Super",
                _ => p,
            }
        })
        .collect::<Vec<_>>()
        .join("+");

    let shortcut = Shortcut::from_str(&normalized_input)
        .map_err(|_| format!("err.global_shortcut_invalid|{trimmed}"))?;

    if shortcut.mods.is_empty() && !is_function_key(shortcut.key) {
        return Err("err.global_shortcut_modifier_required".to_string());
    }

    let canonical = format_canonical_shortcut(&shortcut);
    Ok(ParsedShortcut {
        shortcut,
        canonical,
    })
}

/// 归一化待落库的快捷键字符串：非空且合法时转为规范形式，否则保留 trim 后字符串（关闭态允许留空或保留草稿）。
pub fn sanitize_shortcut_str(raw: &str) -> String {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return String::new();
    }
    match parse_and_validate_shortcut(trimmed) {
        Ok(parsed) => parsed.canonical,
        Err(_) => trimmed.to_string(),
    }
}

#[derive(Debug, Default)]
struct ManagerInner {
    /// 当前逻辑上已启用并生效的快捷键（即使处于临时暂停态仍保留，便于恢复）。
    active: Option<ParsedShortcut>,
    /// 快捷键是否实际注册在 OS 热键管理器中。
    registered: bool,
    /// 前端录制框打开期间的临时暂停标志。
    paused: bool,
}

/// 运行期全局快捷键状态管理器（托管于 `AppState`）。
pub struct GlobalShortcutManager {
    inner: Mutex<ManagerInner>,
}

impl Default for GlobalShortcutManager {
    fn default() -> Self {
        Self::new()
    }
}

impl GlobalShortcutManager {
    pub fn new() -> Self {
        Self {
            inner: Mutex::new(ManagerInner::default()),
        }
    }

    /// 供设置保存与备份恢复使用的同步配置入口（必须在非主线程执行）。
    pub fn apply_config_blocking<R: Runtime>(
        &self,
        app: &AppHandle<R>,
        enabled: bool,
        raw_shortcut: &str,
    ) -> Result<(), String> {
        let target = if enabled {
            Some(parse_and_validate_shortcut(raw_shortcut)?)
        } else {
            None
        };

        let mut guard = self.inner.lock().unwrap_or_else(|p| p.into_inner());
        let Some(plugin) = app.try_state::<GlobalShortcut<R>>() else {
            if target.is_some() {
                return Err("err.global_shortcut_unsupported".to_string());
            }
            guard.active = None;
            guard.registered = false;
            guard.paused = false;
            return Ok(());
        };

        // 幂等快路径：配置未变且已注册
        if guard.active == target && guard.registered == target.is_some() && !guard.paused {
            return Ok(());
        }

        let prev_active = guard.active.clone();
        let prev_registered = guard.registered;

        // 禁用：注销当前已注册热键
        let Some(next) = target else {
            if prev_registered {
                if let Some(prev) = &prev_active {
                    if let Err(e) = plugin.unregister(prev.shortcut) {
                        log::warn!("global_shortcut: 注销热键 {} 失败: {}", prev.canonical, e);
                    }
                }
            }
            guard.active = None;
            guard.registered = false;
            guard.paused = false;
            return Ok(());
        };

        // 若旧热键与新热键不同（或旧热键仍注册着），先释放旧热键，避免残留双热键或自冲突
        if prev_registered {
            if let Some(prev) = &prev_active {
                if prev.shortcut == next.shortcut {
                    guard.active = Some(next);
                    guard.paused = false;
                    return Ok(());
                }
                if let Err(e) = plugin.unregister(prev.shortcut) {
                    log::warn!("global_shortcut: 切换前注销旧热键 {} 失败: {}", prev.canonical, e);
                }
            }
        }

        match plugin.register(next.shortcut) {
            Ok(()) => {
                guard.active = Some(next);
                guard.registered = true;
                guard.paused = false;
                Ok(())
            }
            Err(e) => {
                // 注册新热键失败：尽量恢复旧热键，保持系统状态与调用前一致
                let mut restored = false;
                if prev_registered {
                    if let Some(prev) = &prev_active {
                        if plugin.register(prev.shortcut).is_ok() {
                            restored = true;
                        } else {
                            log::warn!(
                                "global_shortcut: 切换失败后回滚旧热键 {} 也失败",
                                prev.canonical
                            );
                        }
                    }
                }
                guard.active = if prev_registered && restored {
                    prev_active
                } else {
                    None
                };
                guard.registered = prev_registered && restored;
                Err(format!(
                    "err.global_shortcut_register_failed|{}|{}",
                    next.canonical, e
                ))
            }
        }
    }

    /// 供 `Arc<GlobalShortcutManager>` 在异步上下文中安全调用。
    pub async fn apply_config_arc<R: Runtime>(
        self: &std::sync::Arc<Self>,
        app: AppHandle<R>,
        enabled: bool,
        raw_shortcut: String,
    ) -> Result<(), String> {
        let mgr = std::sync::Arc::clone(self);
        tokio::task::spawn_blocking(move || mgr.apply_config_blocking(&app, enabled, &raw_shortcut))
            .await
            .map_err(|e| format!("err.task_failed|global_shortcut|{e}"))?
    }

    /// 临时暂停/恢复已启用的全局快捷键（供前端快捷键录制框使用）。
    pub fn set_paused_blocking<R: Runtime>(
        &self,
        app: &AppHandle<R>,
        paused: bool,
    ) -> Result<(), String> {
        let mut guard = self.inner.lock().unwrap_or_else(|p| p.into_inner());
        if guard.paused == paused {
            return Ok(());
        }
        let Some(plugin) = app.try_state::<GlobalShortcut<R>>() else {
            guard.paused = paused;
            return Ok(());
        };

        if paused {
            if guard.registered {
                if let Some(active) = &guard.active {
                    if let Err(e) = plugin.unregister(active.shortcut) {
                        log::warn!("global_shortcut: 暂停时注销热键 {} 失败: {}", active.canonical, e);
                    }
                }
                guard.registered = false;
            }
            guard.paused = true;
        } else {
            guard.paused = false;
            if !guard.registered {
                if let Some(active) = &guard.active {
                    match plugin.register(active.shortcut) {
                        Ok(()) => {
                            guard.registered = true;
                        }
                        Err(e) => {
                            log::warn!(
                                "global_shortcut: 恢复注册热键 {} 失败: {}",
                                active.canonical,
                                e
                            );
                        }
                    }
                }
            }
        }
        Ok(())
    }

    pub async fn set_paused_arc<R: Runtime>(
        self: &std::sync::Arc<Self>,
        app: AppHandle<R>,
        paused: bool,
    ) -> Result<(), String> {
        let mgr = std::sync::Arc::clone(self);
        tokio::task::spawn_blocking(move || mgr.set_paused_blocking(&app, paused))
            .await
            .map_err(|e| format!("err.task_failed|global_shortcut|{e}"))?
    }

    /// 返回当前已启用的规范快捷键（供备份导入中止时按内存快照恢复）。
    pub fn current_active_shortcut(&self) -> Option<String> {
        self.inner
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .active
            .as_ref()
            .map(|p| p.canonical.clone())
    }

    /// 应用启动后异步从 DB 恢复全局快捷键（绝不阻断启动；失败时记警告日志）。
    pub fn spawn_init_from_db(self: &std::sync::Arc<Self>, app: AppHandle<tauri::Wry>) {
        let mgr = std::sync::Arc::clone(self);
        tauri::async_runtime::spawn(async move {
            let state = app.state::<AppState>();
            let cfg = crate::db::run_blocking(&state.db, |conn| {
                let enabled = get_setting_bool(
                    conn,
                    KEY_GLOBAL_SHORTCUT_ENABLED,
                    DEFAULT_GLOBAL_SHORTCUT_ENABLED == "true",
                )?;
                let shortcut = get_setting_str(conn, KEY_GLOBAL_SHORTCUT, DEFAULT_GLOBAL_SHORTCUT)?;
                Ok((enabled, shortcut))
            })
            .await;

            let Ok((enabled, shortcut)) = cfg else {
                return;
            };
            if !enabled || shortcut.trim().is_empty() {
                return;
            }
            if let Err(err_code) = mgr.apply_config_arc(app.clone(), true, shortcut.clone()).await {
                log::warn!("global_shortcut: 启动注册热键 {} 失败: {}", shortcut, err_code);
                let shortcut_for_log = shortcut;
                let err_for_log = err_code;
                let _ = crate::db::run_blocking(&state.db, move |conn| {
                    crate::db::logs::write_log_key(
                        conn,
                        "WARN",
                        "setting.global_shortcut_startup_failed",
                        &json!({ "shortcut": shortcut_for_log, "error": err_for_log }).to_string(),
                    );
                    Ok(())
                })
                .await;
            }
        });
    }
}

/// 插件热键回调入口：只响应 Pressed，并派发到主线程安全操作窗口。
pub fn handle_shortcut_event(app: &AppHandle<tauri::Wry>, state: ShortcutState) {
    if state != ShortcutState::Pressed {
        return;
    }
    let app_clone = app.clone();
    if let Err(e) = app.run_on_main_thread(move || {
        crate::tray_menu::hide_tray_menu(&app_clone);
        toggle_main_window(&app_clone);
    }) {
        log::warn!("global_shortcut: 派发主线程窗口切换失败: {}", e);
    }
}

/// 切换主窗口显示/置前/隐藏。
fn toggle_main_window<R: Runtime>(app: &AppHandle<R>) {
    // 若使用 Wry 运行时，先关闭自绘托盘菜单并持久化窗口状态
    let Some(window) = app.get_webview_window("main") else {
        return;
    };
    let visible = window.is_visible().unwrap_or(false);
    let minimized = window.is_minimized().unwrap_or(false);
    let focused = window.is_focused().unwrap_or(false);

    let state = app.state::<AppState>();
    let minimize_to_tray = state
        .db
        .get()
        .ok()
        .and_then(|conn| {
            get_setting_bool(
                &conn,
                KEY_MINIMIZE_TO_TRAY,
                DEFAULT_MINIMIZE_TO_TRAY == "true",
            )
            .ok()
        })
        .unwrap_or(true);

    let action = decide_toggle_action(visible, minimized, focused, minimize_to_tray);
    match action {
        ToggleAction::ShowAndFocus => {
            crate::focus::show_and_focus(&window);
        }
        ToggleAction::HideToTray => {
            if let Ok(conn) = state.db.get() {
                if let Some(snap) = state.window_state.snapshot() {
                    let _ = crate::window_state::save_state_to_db(&conn, &snap);
                }
            }
            let _ = window.hide();
        }
        ToggleAction::Minimize => {
            if let Ok(conn) = state.db.get() {
                if let Some(snap) = state.window_state.snapshot() {
                    let _ = crate::window_state::save_state_to_db(&conn, &snap);
                }
            }
            let _ = window.minimize();
        }
    }

    crate::db::usage::record_event_buffered(&state.db, "shortcut.toggle_window");
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_and_validate_accepts_modifiers_and_canonicalizes() {
        let p = parse_and_validate_shortcut("alt + ctrl + keyr").unwrap();
        assert_eq!(p.canonical, "Ctrl+Alt+R");

        let p2 = parse_and_validate_shortcut("shift+meta+digit5").unwrap();
        assert_eq!(p2.canonical, "Shift+Super+5");

        let p3 = parse_and_validate_shortcut("Win+Alt+Space").unwrap();
        assert_eq!(p3.canonical, "Alt+Super+Space");

        let p4 = parse_and_validate_shortcut("ctrl+shift+arrowup").unwrap();
        assert_eq!(p4.canonical, "Ctrl+Shift+Up");

        // 规范化结果自身必须可再次解析且幂等
        let reparsed = parse_and_validate_shortcut(&p.canonical).unwrap();
        assert_eq!(reparsed, p);
    }

    #[test]
    fn parse_and_validate_accepts_standalone_function_keys() {
        let f8 = parse_and_validate_shortcut("f8").unwrap();
        assert_eq!(f8.canonical, "F8");

        let f12 = parse_and_validate_shortcut("F12").unwrap();
        assert_eq!(f12.canonical, "F12");
    }

    #[test]
    fn parse_and_validate_rejects_empty_bare_and_invalid_shortcuts() {
        assert_eq!(
            parse_and_validate_shortcut("   ").unwrap_err(),
            "err.global_shortcut_empty"
        );
        assert_eq!(
            parse_and_validate_shortcut("R").unwrap_err(),
            "err.global_shortcut_modifier_required"
        );
        assert_eq!(
            parse_and_validate_shortcut("Space").unwrap_err(),
            "err.global_shortcut_modifier_required"
        );
        assert_eq!(
            parse_and_validate_shortcut("Escape").unwrap_err(),
            "err.global_shortcut_modifier_required"
        );
        assert!(parse_and_validate_shortcut("Ctrl+NotAKey")
            .unwrap_err()
            .starts_with("err.global_shortcut_invalid|"));
        assert!(parse_and_validate_shortcut("Ctrl+Alt+")
            .unwrap_err()
            .starts_with("err.global_shortcut_invalid|"));
    }

    #[test]
    fn sanitize_shortcut_str_handles_empty_valid_and_invalid() {
        assert_eq!(sanitize_shortcut_str("  "), "");
        assert_eq!(sanitize_shortcut_str("alt+ctrl+r"), "Ctrl+Alt+R");
        assert_eq!(sanitize_shortcut_str(" bad+key "), "bad+key");
    }

    #[test]
    fn decide_toggle_action_covers_all_window_states() {
        // 隐藏 → 唤起
        assert_eq!(
            decide_toggle_action(false, false, false, true),
            ToggleAction::ShowAndFocus
        );
        // 最小化（即使 visible 为 true）→ 唤起
        assert_eq!(
            decide_toggle_action(true, true, false, true),
            ToggleAction::ShowAndFocus
        );
        // 可见但被其他窗口遮挡未聚焦 → 唤起置前而非隐藏
        assert_eq!(
            decide_toggle_action(true, false, false, true),
            ToggleAction::ShowAndFocus
        );
        // 可见且聚焦 + minimize_to_tray=true → 隐藏到托盘
        assert_eq!(
            decide_toggle_action(true, false, true, true),
            ToggleAction::HideToTray
        );
        // 可见且聚焦 + minimize_to_tray=false → 最小化
        assert_eq!(
            decide_toggle_action(true, false, true, false),
            ToggleAction::Minimize
        );
    }

    #[test]
    fn manager_handles_unsupported_environment_gracefully() {
        let app = tauri::test::mock_builder()
            .build(tauri::test::mock_context(tauri::test::noop_assets()))
            .unwrap();
        let mgr = GlobalShortcutManager::new();

        // mock runtime 未挂载 GlobalShortcut 插件：禁用态应成功，启用态应返回 unsupported
        assert_eq!(mgr.apply_config_blocking(app.handle(), false, ""), Ok(()));
        assert_eq!(
            mgr.apply_config_blocking(app.handle(), true, "Ctrl+Alt+R"),
            Err("err.global_shortcut_unsupported".to_string())
        );
        assert_eq!(mgr.set_paused_blocking(app.handle(), true), Ok(()));
        assert_eq!(mgr.set_paused_blocking(app.handle(), false), Ok(()));
        assert_eq!(mgr.current_active_shortcut(), None);
    }
}
