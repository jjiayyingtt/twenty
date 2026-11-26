//! Window helpers: showing, hiding and positioning. Windows are created at
//! launch (tauri.conf.json) and shown/hidden, never recreated.
//!
//! All positions here are physical pixels on the virtual desktop. Sizes are
//! kept in logical px and converted with the scale factor of the monitor a
//! window is on (or about to be on), so nothing jumps or changes size when it
//! crosses between monitors with different scale factors.
//!
//! One file per window: the break popup and the overlay behind it, the
//! widget, the context menu, the tooltip, the control panel and the
//! introduction. The Win32 calls they share are in `win32`.

use std::sync::Mutex;

use tauri::{AppHandle, Manager, WebviewWindow};

pub(crate) mod intro;
pub(crate) mod menu;
pub(crate) mod panel;
pub(crate) mod popup;
pub(crate) mod tip;
pub(crate) mod widget;
pub(crate) mod win32;

pub(crate) use menu::{show_menu, Anchor};
pub(crate) use popup::{hide_popup, init_overlay, show_popup};
pub(crate) use tip::init_tip;
pub(crate) use widget::restore_widget;

pub(crate) const WIDGET: &str = "widget";
const POPUP: &str = "popup";
const OVERLAY: &str = "overlay";
const MENU: &str = "menu";
const TIP: &str = "tip";
const PANEL: &str = "panel";
const INTRO: &str = "intro";

/// The settings store (shared with the webviews).
use crate::SETTINGS_FILE as STORE_FILE;

/// UI state that lives outside the timer.
pub struct UiState {
    /// The widget's housing width in logical px.
    widget_width: Mutex<f64>,
    /// While an edge or corner is held for resizing.
    grip: Mutex<Option<widget::Grip>>,
    menu_size: Mutex<Option<menu::MenuSize>>,
    /// Whether the panel has been placed (it is centred the first time only).
    panel_placed: Mutex<bool>,
    /// The element the tooltip is for (screen px), while one is wanted.
    tip_anchor: Mutex<Option<(Rect, bool)>>,
}

impl Default for UiState {
    fn default() -> Self {
        Self {
            widget_width: Mutex::new(widget::DEFAULT_WIDTH),
            grip: Mutex::new(None),
            menu_size: Mutex::new(None),
            panel_placed: Mutex::new(false),
            tip_anchor: Mutex::new(None),
        }
    }
}

/// A rectangle in physical pixels.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Rect {
    x: i32,
    y: i32,
    w: i32,
    h: i32,
}

impl Rect {
    fn right(&self) -> i32 {
        self.x + self.w
    }

    fn bottom(&self) -> i32 {
        self.y + self.h
    }

    pub(crate) fn contains(&self, x: i32, y: i32) -> bool {
        x >= self.x && x < self.right() && y >= self.y && y < self.bottom()
    }

    fn overlap(&self, other: &Rect) -> i64 {
        let w = (self.right().min(other.right()) - self.x.max(other.x)).max(0) as i64;
        let h = (self.bottom().min(other.bottom()) - self.y.max(other.y)).max(0) as i64;
        w * h
    }

    /// Squared distance from a point to the rectangle (0 inside it).
    fn distance2(&self, x: i32, y: i32) -> i64 {
        let dx = (self.x - x).max(x - self.right()).max(0) as i64;
        let dy = (self.y - y).max(y - self.bottom()).max(0) as i64;
        dx * dx + dy * dy
    }

    fn of_monitor(monitor: &tauri::Monitor) -> Self {
        let (p, s) = (monitor.position(), monitor.size());
        Rect {
            x: p.x,
            y: p.y,
            w: s.width as i32,
            h: s.height as i32,
        }
    }

    fn of_work_area(monitor: &tauri::Monitor) -> Self {
        let area = monitor.work_area();
        Rect {
            x: area.position.x,
            y: area.position.y,
            w: area.size.width as i32,
            h: area.size.height as i32,
        }
    }
}

/// A connected monitor.
#[derive(Clone, Copy, Debug)]
struct Screen {
    bounds: Rect,
    area: Rect,
    scale: f64,
}

impl Screen {
    fn of(monitor: &tauri::Monitor) -> Self {
        Screen {
            bounds: Rect::of_monitor(monitor),
            area: Rect::of_work_area(monitor),
            scale: monitor.scale_factor(),
        }
    }
}

fn screens(app: &AppHandle) -> Vec<Screen> {
    app.available_monitors()
        .map(|ms| ms.iter().map(Screen::of).collect())
        .unwrap_or_default()
}

/// The screen a window rect is on: the one it overlaps most (the same rule
/// Windows uses to pick a window's scale factor), else the nearest one.
fn screen_for(screens: &[Screen], rect: Rect) -> Option<Screen> {
    let (cx, cy) = (rect.x + rect.w / 2, rect.y + rect.h / 2);
    screens
        .iter()
        .filter(|s| s.bounds.overlap(&rect) > 0)
        .max_by_key(|s| s.bounds.overlap(&rect))
        .or_else(|| screens.iter().min_by_key(|s| s.bounds.distance2(cx, cy)))
        .copied()
}

/// Moves `(x, y)` so a `w` x `h` box at it lies inside `area`.
fn clamp(x: i32, y: i32, w: i32, h: i32, area: Rect) -> (i32, i32) {
    (
        x.min(area.right() - w).max(area.x),
        y.min(area.bottom() - h).max(area.y),
    )
}

/// Top-left corner that centres `size` inside the area at `origin`.
fn centred(origin: (i32, i32), area: (i32, i32), size: (i32, i32)) -> (i32, i32) {
    (
        origin.0 + (area.0 - size.0) / 2,
        origin.1 + (area.1 - size.1) / 2,
    )
}

/// At launch: the widget, popup and menu never appear in the taskbar or
/// Alt+Tab. (The panel is a normal window: it is in both.)
pub fn hide_from_alt_tab(app: &AppHandle) {
    for label in [WIDGET, POPUP, MENU, OVERLAY, TIP] {
        if let Some(window) = app.get_webview_window(label) {
            win32::make_tool_window(&window);
        }
    }
}

/// Keeps the clock (and the break popup with its dim) above other apps'
/// always-on-top windows. Windows stacks always-on-top windows by which was
/// brought forward last, so activating another one (the taskbar, or an app's
/// own always-on-top window) could cover the clock until it was moved. Now
/// they're raised again, without taking focus, whenever another app comes to
/// the front.
const RAISE_AFTER: [std::time::Duration; 2] = [
    std::time::Duration::from_millis(40),
    std::time::Duration::from_millis(260),
];

pub fn keep_on_top(app: &AppHandle) {
    let app = app.clone();
    win32::on_other_app_foreground(move || {
        // Bottom to top: the dim goes under the popup.
        let wins: Vec<win32::Win> = [WIDGET, OVERLAY, POPUP]
            .iter()
            .filter_map(|label| app.get_webview_window(label).as_ref().and_then(win32::Win::of))
            .filter(|win| win.is_visible())
            .collect();
        // Not straight away: Windows finishes bringing the other window
        // forward just after telling us, which would put it back on top. A
        // quick raise, then a later one in case that took longer.
        std::thread::spawn(move || {
            for wait in RAISE_AFTER {
                std::thread::sleep(wait);
                for win in &wins {
                    win.raise_topmost();
                }
            }
        });
    });
}

/// Hides a window whether it was shown through Win32 (widget, popup, menu)
/// or Tauri (panel): Tauri's `hide()` does nothing for a window it thinks is
/// already hidden.
pub fn hide(window: &WebviewWindow) {
    let _ = window.hide();
    win32::hide(window);
}

/// Test fixtures shared by the windows' tests.
#[cfg(test)]
mod fixtures {
    use super::{Rect, Screen};

    /// A 1920 x 1080 monitor at the origin.
    pub(in crate::windows) const MONITOR: Rect = Rect {
        x: 0,
        y: 0,
        w: 1920,
        h: 1080,
    };

    /// A 1920 x 1080 primary at 100% with a bottom taskbar, and a 2560 x 1440
    /// monitor at 150% to its right (also with a bottom taskbar).
    pub(in crate::windows) fn two_screens() -> Vec<Screen> {
        vec![
            Screen {
                bounds: Rect {
                    x: 0,
                    y: 0,
                    w: 1920,
                    h: 1080,
                },
                area: Rect {
                    x: 0,
                    y: 0,
                    w: 1920,
                    h: 1032,
                },
                scale: 1.0,
            },
            Screen {
                bounds: Rect {
                    x: 1920,
                    y: 0,
                    w: 2560,
                    h: 1440,
                },
                area: Rect {
                    x: 1920,
                    y: 0,
                    w: 2560,
                    h: 1368,
                },
                scale: 1.5,
            },
        ]
    }
}
