//! 主窗口位置、尺寸与最大化状态的持久化与恢复。
//!
//! 设计要点：
//! - 仅追踪 `main` 窗口，不污染动态多开的 `release-detail-*` 等临时窗口；
//! - 持久化在 SQLite `settings` 表（`main_window_state`），零额外依赖与文件碎片；
//! - 与右侧 Agent 工作区面板解耦：面板展开时会临时撑宽窗口，此处记录未展开时的主区基线宽度，
//!   避免开着面板退出后下次冷启动出现空白宽窗；
//! - 恢复前基于当前已连接显示器的 `work_area` 做可见性校验与尺寸夹紧，防止外接显示器拔除后
//!   窗口落到屏幕外或超出小屏边界。

use std::sync::Mutex;

use rusqlite::Connection;
use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Manager, PhysicalPosition, PhysicalSize, Runtime, WebviewWindow};

use crate::db::settings::{get_setting, set_setting, KEY_MAIN_WINDOW_STATE};
use crate::error::DbResult;
use crate::types::AppState;

pub const MIN_MAIN_WIDTH: f64 = 710.0;
pub const MIN_MAIN_HEIGHT: f64 = 450.0;
/// 与前端 `--titlebar-height: 32px` 保持一致的标题栏高度，用于多屏恢复可见性校验。
const TITLEBAR_HEIGHT: f64 = 32.0;

/// 前端 `useAgentPanelLayout` 同步面板展开态与主区逻辑宽度的事件名。
pub const EVENT_AGENT_PANEL_LAYOUT: &str = "relwatch://agent-panel-layout";

/// 持久化的主窗口几何状态（物理像素坐标与内区尺寸，避免跨 DPI 显示器换算漂移）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SavedWindowState {
    pub x: i32,
    pub y: i32,
    pub width: u32,
    pub height: u32,
    pub maximized: bool,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AgentPanelLayoutPayload {
    pub open: bool,
    pub main_width: Option<f64>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Rect {
    pub x: i32,
    pub y: i32,
    pub width: u32,
    pub height: u32,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MonitorArea {
    pub work_area: Rect,
    pub scale_factor: f64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RestorePlan {
    pub width: u32,
    pub height: u32,
    /// `None` 表示原坐标已落出所有当前显示器工作区，应回退居中显示。
    pub position: Option<(i32, i32)>,
    pub maximized: bool,
}

#[derive(Debug, Default)]
struct TrackerInner {
    snapshot: Option<SavedWindowState>,
    agent_panel_open: bool,
    agent_panel_main_width: Option<f64>,
}

/// 内存态主窗口几何追踪器。
///
/// 窗口拖拽/缩放时仅更新内存，避免高频写 SQLite；在隐藏到托盘、关闭窗口或应用退出时统一落盘。
#[derive(Debug, Default)]
pub struct MainWindowStateTracker {
    inner: Mutex<TrackerInner>,
}

impl MainWindowStateTracker {
    pub fn new() -> Self {
        Self::default()
    }

    /// 窗口恢复/初始化后采样一次初始快照，确保用户未拖动窗口就退出时也能保留有效状态。
    pub fn seed_from_window<R: Runtime>(&self, window: &WebviewWindow<R>) {
        if window.is_minimized().unwrap_or(false) {
            return;
        }
        let Ok(pos) = window.outer_position() else {
            return;
        };
        let Ok(size) = window.inner_size() else {
            return;
        };
        if size.width == 0 || size.height == 0 {
            return;
        }
        let maximized = window.is_maximized().unwrap_or(false);
        let mut inner = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        inner.snapshot = Some(SavedWindowState {
            x: pos.x,
            y: pos.y,
            width: size.width,
            height: size.height,
            maximized,
        });
    }

    pub fn set_agent_panel_layout(&self, open: bool, main_width: Option<f64>, scale_factor: f64) {
        let mut inner = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        inner.agent_panel_open = open;
        inner.agent_panel_main_width = main_width.filter(|w| w.is_finite() && *w > 0.0);

        // 面板刚展开或用户拖完分隔线时，立刻将快照宽度收敛回主区基线宽度，
        // 避免之后无新增 resize 事件直接退出时把撑宽后的总宽度落盘。
        if open {
            if let (Some(mw), Some(snap)) = (inner.agent_panel_main_width, inner.snapshot.as_mut())
            {
                if !snap.maximized {
                    let base_px = logical_to_physical(mw.max(MIN_MAIN_WIDTH), scale_factor);
                    if base_px > 0 && base_px <= snap.width {
                        snap.width = base_px;
                    }
                }
            }
        }
    }

    /// 记录窗口移动事件（纯状态更新，便于单元测试与事件回调共用）。
    pub fn apply_moved(&self, pos: (i32, i32), maximized: bool) {
        let mut inner = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(snap) = inner.snapshot.as_mut() {
            snap.maximized = maximized;
            if !maximized {
                snap.x = pos.0;
                snap.y = pos.1;
            }
        }
    }

    /// 记录窗口尺寸变化（纯状态更新，保留最大化前尺寸与 Agent 面板未展开时的基线宽度）。
    pub fn apply_resized(
        &self,
        size: (u32, u32),
        pos: Option<(i32, i32)>,
        maximized: bool,
        scale_factor: f64,
    ) {
        if size.0 == 0 || size.1 == 0 {
            return;
        }
        let mut inner = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        let width_to_record = if inner.agent_panel_open {
            inner
                .agent_panel_main_width
                .map(|mw| logical_to_physical(mw.max(MIN_MAIN_WIDTH), scale_factor).min(size.0))
                .unwrap_or(size.0)
        } else {
            size.0
        };

        if let Some(snap) = inner.snapshot.as_mut() {
            snap.maximized = maximized;
            if !maximized {
                snap.width = width_to_record;
                snap.height = size.1;
                if let Some((x, y)) = pos {
                    snap.x = x;
                    snap.y = y;
                }
            }
        } else if !maximized {
            let (x, y) = pos.unwrap_or((0, 0));
            inner.snapshot = Some(SavedWindowState {
                x,
                y,
                width: width_to_record,
                height: size.1,
                maximized,
            });
        }
    }

    pub fn record_moved<R: Runtime>(&self, window: &WebviewWindow<R>, pos: PhysicalPosition<i32>) {
        // Windows 最小化时会报 (-32000, -32000)，隐藏/最小化态一律忽略
        if !window.is_visible().unwrap_or(false) || window.is_minimized().unwrap_or(false) {
            return;
        }
        let maximized = window.is_maximized().unwrap_or(false);
        self.apply_moved((pos.x, pos.y), maximized);
    }

    pub fn record_resized<R: Runtime>(&self, window: &WebviewWindow<R>, size: PhysicalSize<u32>) {
        if !window.is_visible().unwrap_or(false)
            || window.is_minimized().unwrap_or(false)
            || size.width == 0
            || size.height == 0
        {
            return;
        }
        let maximized = window.is_maximized().unwrap_or(false);
        let scale = window.scale_factor().unwrap_or(1.0);
        let pos = window.outer_position().ok().map(|p| (p.x, p.y));
        self.apply_resized((size.width, size.height), pos, maximized, scale);
    }

    pub fn snapshot(&self) -> Option<SavedWindowState> {
        self.inner
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .snapshot
            .clone()
    }
}

fn logical_to_physical(logical: f64, scale_factor: f64) -> u32 {
    let safe_scale = if scale_factor.is_finite() && scale_factor > 0.0 {
        scale_factor
    } else {
        1.0
    };
    (logical * safe_scale).round().max(1.0) as u32
}

fn overlap_size(a: Rect, b: Rect) -> (u32, u32) {
    let a_right = i64::from(a.x) + i64::from(a.width);
    let a_bottom = i64::from(a.y) + i64::from(a.height);
    let b_right = i64::from(b.x) + i64::from(b.width);
    let b_bottom = i64::from(b.y) + i64::from(b.height);

    let ox = (a_right.min(b_right) - i64::from(a.x).max(i64::from(b.x))).max(0) as u32;
    let oy = (a_bottom.min(b_bottom) - i64::from(a.y).max(i64::from(b.y))).max(0) as u32;
    (ox, oy)
}

fn clamp_size_for_monitor(saved: &SavedWindowState, monitor: Option<MonitorArea>) -> (u32, u32) {
    let scale = monitor.map(|m| m.scale_factor).unwrap_or(1.0);
    let min_w = logical_to_physical(MIN_MAIN_WIDTH, scale);
    let min_h = logical_to_physical(MIN_MAIN_HEIGHT, scale);

    let mut w = saved.width.max(min_w);
    let mut h = saved.height.max(min_h);

    if let Some(m) = monitor {
        if m.work_area.width > 0 {
            w = w.min(m.work_area.width.max(min_w));
        }
        if m.work_area.height > 0 {
            h = h.min(m.work_area.height.max(min_h));
        }
    }
    (w, h)
}

/// 根据当前显示器列表计算安全恢复方案。
///
/// 判定规则：窗口顶部标题栏条带在至少一台显示器工作区内有足够可见面积（避免标题栏被任务栏
/// 或屏幕边缘完全吞没、导致用户无法拖回），取重叠面积最大的显示器作为目标屏；若所有显示器
/// 均不满足（例如拔掉了外接副屏），则保留夹紧后的尺寸并回退居中。
pub fn plan_restore(
    saved: &SavedWindowState,
    monitors: &[MonitorArea],
    primary: Option<MonitorArea>,
) -> RestorePlan {
    let best_monitor = monitors
        .iter()
        .copied()
        .filter_map(|m| {
            let (cw, _) = clamp_size_for_monitor(saved, Some(m));
            let titlebar_h = logical_to_physical(TITLEBAR_HEIGHT, m.scale_factor);
            let titlebar = Rect {
                x: saved.x,
                y: saved.y,
                width: cw,
                height: titlebar_h,
            };
            let (ox, oy) = overlap_size(titlebar, m.work_area);
            let min_visible_x = logical_to_physical(100.0, m.scale_factor).clamp(1, (cw / 2).max(1));
            let min_visible_y = logical_to_physical(24.0, m.scale_factor).clamp(1, titlebar_h.max(1));
            if ox >= min_visible_x && oy >= min_visible_y {
                Some((u64::from(ox) * u64::from(oy), m))
            } else {
                None
            }
        })
        .max_by_key(|(area, _)| *area)
        .map(|(_, m)| m);

    if let Some(target) = best_monitor {
        let (w, h) = clamp_size_for_monitor(saved, Some(target));
        RestorePlan {
            width: w,
            height: h,
            position: Some((saved.x, saved.y)),
            maximized: saved.maximized,
        }
    } else {
        let fallback_monitor = primary.or_else(|| monitors.first().copied());
        let (w, h) = clamp_size_for_monitor(saved, fallback_monitor);
        RestorePlan {
            width: w,
            height: h,
            position: None,
            maximized: saved.maximized,
        }
    }
}

pub fn load_saved_state(conn: &Connection) -> Option<SavedWindowState> {
    let raw = get_setting(conn, KEY_MAIN_WINDOW_STATE).ok().flatten()?;
    match serde_json::from_str::<SavedWindowState>(&raw) {
        Ok(state) if state.width > 0 && state.height > 0 => Some(state),
        Ok(_) => None,
        Err(e) => {
            log::warn!("解析主窗口状态失败，将回退默认尺寸: {}", e);
            None
        }
    }
}

pub fn save_state_to_db(conn: &Connection, state: &SavedWindowState) -> DbResult<()> {
    let json = serde_json::to_string(state).unwrap_or_default();
    if json.is_empty() {
        return Ok(());
    }
    set_setting(conn, KEY_MAIN_WINDOW_STATE, &json)
}

/// 将内存中的主窗口状态落盘到 SQLite（容错：任何异常仅记告警，不中断隐藏或退出流程）。
pub fn persist_main_window_state<R: Runtime>(app: &AppHandle<R>) {
    let Some(state) = app.try_state::<AppState>() else {
        return;
    };
    let snapshot = state.window_state.snapshot().or_else(|| {
        let win = app.get_webview_window("main")?;
        state.window_state.seed_from_window(&win);
        state.window_state.snapshot()
    });
    let Some(snapshot) = snapshot else {
        return;
    };
    match state.db.get() {
        Ok(conn) => {
            if let Err(e) = save_state_to_db(&conn, &snapshot) {
                log::warn!("保存主窗口状态失败: {}", e);
            }
        }
        Err(e) => {
            log::warn!("保存主窗口状态时获取数据库连接失败: {}", e);
        }
    }
}

fn monitor_to_area(m: &tauri::Monitor) -> MonitorArea {
    let wa = m.work_area();
    MonitorArea {
        work_area: Rect {
            x: wa.position.x,
            y: wa.position.y,
            width: wa.size.width,
            height: wa.size.height,
        },
        scale_factor: m.scale_factor(),
    }
}

/// 在主窗口显示之前恢复上次保存的位置、尺寸与最大化状态。
pub fn restore_main_window_state<R: Runtime>(window: &WebviewWindow<R>, conn: &Connection) {
    let Some(saved) = load_saved_state(conn) else {
        return;
    };
    let monitors: Vec<MonitorArea> = window
        .available_monitors()
        .unwrap_or_default()
        .iter()
        .map(monitor_to_area)
        .collect();
    let primary = window
        .primary_monitor()
        .ok()
        .flatten()
        .map(|m| monitor_to_area(&m));

    let plan = plan_restore(&saved, &monitors, primary);
    let _ = window.set_size(PhysicalSize::new(plan.width, plan.height));
    match plan.position {
        Some((x, y)) => {
            let _ = window.set_position(PhysicalPosition::new(x, y));
        }
        None => {
            let _ = window.center();
        }
    }
    if plan.maximized {
        let _ = window.maximize();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn monitor_1080p(x: i32, y: i32, scale: f64) -> MonitorArea {
        MonitorArea {
            work_area: Rect {
                x,
                y,
                width: 1920,
                height: 1040,
            },
            scale_factor: scale,
        }
    }

    #[test]
    fn plan_restore_keeps_valid_position_and_size_on_primary_monitor() {
        let primary = monitor_1080p(0, 0, 1.0);
        let saved = SavedWindowState {
            x: 200,
            y: 120,
            width: 960,
            height: 820,
            maximized: false,
        };
        let plan = plan_restore(&saved, &[primary], Some(primary));
        assert_eq!(plan.width, 960);
        assert_eq!(plan.height, 820);
        assert_eq!(plan.position, Some((200, 120)));
        assert!(!plan.maximized);
    }

    #[test]
    fn plan_restore_supports_secondary_monitor_with_negative_coordinates() {
        let left = monitor_1080p(-1920, 0, 1.0);
        let primary = monitor_1080p(0, 0, 1.0);
        let saved = SavedWindowState {
            x: -1600,
            y: 100,
            width: 900,
            height: 760,
            maximized: true,
        };
        let plan = plan_restore(&saved, &[left, primary], Some(primary));
        assert_eq!(plan.position, Some((-1600, 100)));
        assert_eq!(plan.width, 900);
        assert_eq!(plan.height, 760);
        assert!(plan.maximized);
    }

    #[test]
    fn plan_restore_centers_and_clamps_when_external_monitor_unplugged() {
        let primary = monitor_1080p(0, 0, 1.0);
        // 原来在右侧 4K 副屏上保存的超大窗口，如今副屏已拔除
        let saved = SavedWindowState {
            x: 2400,
            y: 100,
            width: 2400,
            height: 1500,
            maximized: false,
        };
        let plan = plan_restore(&saved, &[primary], Some(primary));
        assert_eq!(plan.position, None);
        assert_eq!(plan.width, 1920);
        assert_eq!(plan.height, 1040);
    }

    #[test]
    fn plan_restore_enforces_hidpi_minimum_size() {
        let hidpi = MonitorArea {
            work_area: Rect {
                x: 0,
                y: 0,
                width: 2560,
                height: 1520,
            },
            scale_factor: 1.5,
        };
        let saved = SavedWindowState {
            x: 100,
            y: 100,
            width: 400,
            height: 300,
            maximized: false,
        };
        let plan = plan_restore(&saved, &[hidpi], Some(hidpi));
        assert_eq!(plan.width, 1065); // 710 * 1.5
        assert_eq!(plan.height, 675); // 450 * 1.5
        assert_eq!(plan.position, Some((100, 100)));
    }

    #[test]
    fn tracker_preserves_normal_bounds_when_maximized() {
        let tracker = MainWindowStateTracker::new();
        tracker.apply_resized((900, 780), Some((120, 80)), false, 1.0);
        tracker.apply_resized((1920, 1040), Some((0, 0)), true, 1.0);
        tracker.apply_moved((0, 0), true);

        let snap = tracker.snapshot().expect("snapshot should exist");
        assert_eq!(snap.x, 120);
        assert_eq!(snap.y, 80);
        assert_eq!(snap.width, 900);
        assert_eq!(snap.height, 780);
        assert!(snap.maximized);
    }

    #[test]
    fn tracker_keeps_baseline_width_while_agent_panel_is_open() {
        let tracker = MainWindowStateTracker::new();
        tracker.apply_resized((800, 760), Some((150, 90)), false, 1.0);

        // Agent 面板展开：窗口被撑宽到 1241px，但主区逻辑宽度仍为 800px
        tracker.set_agent_panel_layout(true, Some(800.0), 1.0);
        tracker.apply_resized((1241, 820), Some((150, 90)), false, 1.0);

        let snap = tracker.snapshot().expect("snapshot should exist");
        assert_eq!(snap.width, 800);
        assert_eq!(snap.height, 820);

        // 面板展开期间拖动了分隔线（主区缩为 740px），且移动了窗口位置
        tracker.set_agent_panel_layout(true, Some(740.0), 1.0);
        tracker.apply_moved((220, 110), false);
        let snap = tracker.snapshot().expect("snapshot should exist");
        assert_eq!(snap.width, 740);
        assert_eq!(snap.x, 220);
        assert_eq!(snap.y, 110);

        // 面板收起后，后续缩放直接记录窗口实际宽度
        tracker.set_agent_panel_layout(false, Some(740.0), 1.0);
        tracker.apply_resized((880, 820), Some((220, 110)), false, 1.0);
        let snap = tracker.snapshot().expect("snapshot should exist");
        assert_eq!(snap.width, 880);
    }

    #[test]
    fn db_round_trip_and_corrupted_json_fallback() {
        let conn = crate::db::init::init_memory_db().unwrap();
        assert_eq!(load_saved_state(&conn), None);

        let saved = SavedWindowState {
            x: 320,
            y: 180,
            width: 1024,
            height: 768,
            maximized: true,
        };
        save_state_to_db(&conn, &saved).unwrap();
        assert_eq!(load_saved_state(&conn), Some(saved));

        // 损坏的 JSON 或 0 尺寸应安全回退 None
        set_setting(&conn, KEY_MAIN_WINDOW_STATE, "{broken").unwrap();
        assert_eq!(load_saved_state(&conn), None);

        set_setting(
            &conn,
            KEY_MAIN_WINDOW_STATE,
            r#"{"x":0,"y":0,"width":0,"height":700,"maximized":false}"#,
        )
        .unwrap();
        assert_eq!(load_saved_state(&conn), None);
    }
}
