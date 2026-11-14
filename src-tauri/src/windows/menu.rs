//! The context menu: placement at the cursor or the tray icon, and closing
//! it on a click outside.

use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use serde::Serialize;
use tauri::{AppHandle, Emitter, Manager, PhysicalPosition};

use super::win32::{self, Win};
use super::{clamp, widget, Rect, UiState, MENU};

/// Sent to the menu webview just before it is shown.
const EVENT_MENU_OPEN: &str = "menu://open";
/// Sent to the menu webview on a mouse press outside it: close.
const EVENT_MENU_CLOSE: &str = "menu://close";

/// Which way the menu opens from its origin, so its entry slide can move away
/// from it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Opening {
    Up,
    Down,
    Left,
    Right,
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct MenuOpen {
    opening: Opening,
    /// The widget is minimised: the menu offers "Show clock".
    widget_hidden: bool,
}

/// The menu's size as its webview measured it, in logical px. Logical rather
/// than physical so it stays right if the menu is next shown on a monitor
/// with a different scale factor.
#[derive(Clone, Copy, Debug)]
pub(super) struct MenuSize {
    width: f64,
    height: f64,
    /// Transparent space around the visible menu, for its shadow.
    margin: f64,
}

/// Where the menu is opened from.
pub enum Anchor {
    /// The cursor (right-click on the widget).
    Cursor,
    /// The tray icon, with the click position that opened it.
    Tray {
        icon: tauri::Rect,
        click: PhysicalPosition<f64>,
    },
}

/// The menu webview reports its size (CSS px, and its device pixel ratio)
/// whenever its content changes size.
#[tauri::command]
pub fn menu_layout(app: AppHandle, width: f64, height: f64, margin: f64, dpr: f64) {
    let Some(scale) = app
        .get_webview_window(MENU)
        .and_then(|w| w.scale_factor().ok())
    else {
        return;
    };
    // The device pixel ratio includes the Windows text-size setting; the
    // window's scale factor doesn't. Logical size keeps the text-size part.
    let to_logical = dpr / scale;
    *app.state::<UiState>().menu_size.lock().unwrap() = Some(MenuSize {
        width: width * to_logical,
        height: height * to_logical,
        margin: margin * to_logical,
    });
}

/// Right-click on the widget.
#[tauri::command]
pub fn open_menu(app: AppHandle) {
    show_menu(&app, Anchor::Cursor);
}

/// Positions the menu at its anchor and shows it with keyboard focus (it
/// needs focus for arrow keys and to close when it loses it).
pub fn show_menu(app: &AppHandle, anchor: Anchor) {
    let handle = app.clone();
    let _ = app.run_on_main_thread(move || {
        let Some(window) = handle.get_webview_window(MENU) else {
            return;
        };
        let point = match &anchor {
            Anchor::Cursor => match handle.cursor_position() {
                Ok(p) => p,
                Err(_) => return,
            },
            Anchor::Tray { click, .. } => *click,
        };
        let Ok(Some(monitor)) = handle.monitor_from_point(point.x, point.y) else {
            return;
        };
        let scale = monitor.scale_factor();
        let size = *handle.state::<UiState>().menu_size.lock().unwrap();
        // Before the webview has reported its size, use the window as it is.
        let size = size.unwrap_or_else(|| {
            let s = window
                .outer_size()
                .unwrap_or_default()
                .to_logical::<f64>(window.scale_factor().unwrap_or(1.0));
            MenuSize {
                width: s.width,
                height: s.height,
                margin: 12.0,
            }
        });
        let px = |v: f64| (v * scale).round() as i32;
        let margin = px(size.margin);
        // The visible menu, without the shadow margin, is what gets placed.
        let (w, h) = (px(size.width) - 2 * margin, px(size.height) - 2 * margin);
        let area = Rect::of_work_area(&monitor);

        let (x, y, opening) = match anchor {
            Anchor::Cursor => place_at_point(point.x as i32, point.y as i32, w, h, area),
            Anchor::Tray { icon, .. } => {
                let pos = icon.position.to_physical::<i32>(scale);
                let size = icon.size.to_physical::<i32>(scale);
                let icon = Rect {
                    x: pos.x,
                    y: pos.y,
                    w: size.width,
                    h: size.height,
                };
                place_at_tray(icon, w, h, Rect::of_monitor(&monitor), area)
            }
        };

        win32::set_rect(
            &window,
            Rect {
                x: x - margin,
                y: y - margin,
                w: w + 2 * margin,
                h: h + 2 * margin,
            },
        );
        let _ = window.emit_to(
            MENU,
            EVENT_MENU_OPEN,
            MenuOpen {
                opening,
                widget_hidden: widget::is_hidden(),
            },
        );
        // Shown through Win32 (as the popup is) rather than Tauri's `show()`,
        // which rewrites the extended style a moment later and would put the
        // menu back in Alt+Tab. It still takes focus, for its keyboard and to
        // close when it loses it.
        win32::make_tool_window(&window);
        if let Some(win) = Win::of(&window) {
            win.show();
            // To the top of the always-on-top windows, above the widget.
            // Showing alone doesn't change the z-order, and focus (which
            // would) is often refused.
            win.raise_topmost();
            watch_outside_clicks(&handle, win, margin);
        }
        let _ = window.set_focus();
    });
}

/// Bumped on every open, so only the latest open's watcher runs.
static MENU_WATCH: AtomicU64 = AtomicU64::new(0);
const MENU_WATCH_POLL: Duration = Duration::from_millis(15);

/// Closes the menu on a mouse press (any button) outside it, while it is open.
/// Closing on blur isn't enough: Windows often won't give the menu focus
/// (the widget never takes it, so the app isn't in the foreground), and a
/// menu that never had focus never loses it. "Outside" is outside the visible
/// menu: the window's transparent shadow margin (`margin`, physical px) counts
/// as outside.
fn watch_outside_clicks(app: &AppHandle, win: Win, margin: i32) {
    let generation = MENU_WATCH.fetch_add(1, Ordering::SeqCst) + 1;
    let app = app.clone();
    std::thread::spawn(move || {
        const BUTTONS: [i32; 3] = [0x01, 0x02, 0x04]; // left, right, middle
        let down = || BUTTONS.map(win32::button_down);
        // Buttons already down (the right-click that opened it) don't count.
        let mut before = down();
        loop {
            std::thread::sleep(MENU_WATCH_POLL);
            if MENU_WATCH.load(Ordering::SeqCst) != generation || !win.is_visible() {
                return;
            }
            let now = down();
            let pressed = now.iter().zip(before).any(|(&n, b)| n && !b);
            before = now;
            if !pressed {
                continue;
            }
            let inside = win.rect().is_some_and(|rect| {
                win32::cursor_pos().is_some_and(|(x, y)| {
                    x >= rect.x + margin
                        && x < rect.right() - margin
                        && y >= rect.y + margin
                        && y < rect.bottom() - margin
                })
            });
            if !inside {
                let _ = app.emit_to(MENU, EVENT_MENU_CLOSE, ());
                return;
            }
        }
    });
}

/// The menu's close animation has finished.
#[tauri::command]
pub fn hide_menu(app: AppHandle) {
    if let Some(window) = app.get_webview_window(MENU) {
        super::hide(&window);
    }
}

/// The menu's Quit item.
#[tauri::command]
pub fn quit(app: AppHandle) {
    app.exit(0);
}

/// Context menu at a point (the cursor): it opens down and to the right of
/// the point, and flips up or left where that would leave the work area, so
/// near a bottom taskbar it opens upward. Returns the menu's top-left corner.
fn place_at_point(px: i32, py: i32, w: i32, h: i32, area: Rect) -> (i32, i32, Opening) {
    let x = if px + w > area.right() { px - w } else { px };
    let (y, opening) = if py + h > area.bottom() {
        (py - h, Opening::Up)
    } else {
        (py, Opening::Down)
    };
    let (x, y) = clamp(x, y, w, h, area);
    (x, y, opening)
}

/// Menu against the tray icon. It opens away from the taskbar, taken to be on
/// whichever edge of the monitor the icon is nearest (this also works when the
/// taskbar auto-hides and the work area is the whole monitor).
fn place_at_tray(icon: Rect, w: i32, h: i32, monitor: Rect, area: Rect) -> (i32, i32, Opening) {
    let (cx, cy) = (icon.x + icon.w / 2, icon.y + icon.h / 2);
    let edges = [
        (monitor.bottom() - cy, Opening::Up),
        (cy - monitor.y, Opening::Down),
        (cx - monitor.x, Opening::Right),
        (monitor.right() - cx, Opening::Left),
    ];
    let opening = edges.iter().min_by_key(|(d, _)| *d).unwrap().1;
    let (x, y) = match opening {
        Opening::Up => (cx - w / 2, icon.y - h),
        Opening::Down => (cx - w / 2, icon.bottom()),
        Opening::Right => (icon.right(), cy - h / 2),
        Opening::Left => (icon.x - w, cy - h / 2),
    };
    let (x, y) = clamp(x, y, w, h, area);
    (x, y, opening)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::windows::fixtures::MONITOR;

    const MENU_W: i32 = 220;
    const MENU_H: i32 = 400;

    fn inside(x: i32, y: i32, area: Rect) -> bool {
        x >= area.x && y >= area.y && x + MENU_W <= area.right() && y + MENU_H <= area.bottom()
    }

    #[test]
    fn cursor_menu_opens_down_and_right_with_room() {
        let area = Rect {
            x: 0,
            y: 0,
            w: 1920,
            h: 1032,
        };
        assert_eq!(
            place_at_point(500, 300, MENU_W, MENU_H, area),
            (500, 300, Opening::Down)
        );
    }

    #[test]
    fn cursor_menu_near_a_bottom_taskbar_opens_upward() {
        let area = Rect {
            x: 0,
            y: 0,
            w: 1920,
            h: 1032,
        };
        let (x, y, opening) = place_at_point(500, 1000, MENU_W, MENU_H, area);
        assert_eq!(opening, Opening::Up);
        // Its bottom edge sits at the cursor.
        assert_eq!((x, y + MENU_H), (500, 1000));
    }

    #[test]
    fn cursor_menu_near_the_right_edge_opens_leftward() {
        let area = Rect {
            x: 0,
            y: 0,
            w: 1920,
            h: 1032,
        };
        let (x, y, _) = place_at_point(1900, 300, MENU_W, MENU_H, area);
        assert_eq!((x + MENU_W, y), (1900, 300));
    }

    #[test]
    fn cursor_menu_stays_inside_the_work_area_everywhere() {
        // Taskbars on each edge, plus a monitor left of the primary.
        let areas = [
            Rect {
                x: 0,
                y: 0,
                w: 1920,
                h: 1032,
            },
            Rect {
                x: 0,
                y: 48,
                w: 1920,
                h: 1032,
            },
            Rect {
                x: 48,
                y: 0,
                w: 1872,
                h: 1080,
            },
            Rect {
                x: 0,
                y: 0,
                w: 1872,
                h: 1080,
            },
            Rect {
                x: -2560,
                y: 0,
                w: 2560,
                h: 1392,
            },
        ];
        for area in areas {
            for px in (area.x..area.right()).step_by(37) {
                for py in (area.y..area.bottom()).step_by(41) {
                    let (x, y, _) = place_at_point(px, py, MENU_W, MENU_H, area);
                    assert!(inside(x, y, area), "{area:?} at ({px}, {py}) -> ({x}, {y})");
                }
            }
        }
    }

    #[test]
    fn tray_menu_opens_away_from_the_taskbar_on_every_edge() {
        // (taskbar edge, work area, tray icon, expected opening)
        let cases = [
            (
                "bottom",
                Rect {
                    x: 0,
                    y: 0,
                    w: 1920,
                    h: 1032,
                },
                Rect {
                    x: 1800,
                    y: 1040,
                    w: 32,
                    h: 32,
                },
                Opening::Up,
            ),
            (
                "top",
                Rect {
                    x: 0,
                    y: 48,
                    w: 1920,
                    h: 1032,
                },
                Rect {
                    x: 1800,
                    y: 8,
                    w: 32,
                    h: 32,
                },
                Opening::Down,
            ),
            (
                "left",
                Rect {
                    x: 48,
                    y: 0,
                    w: 1872,
                    h: 1080,
                },
                Rect {
                    x: 8,
                    y: 1000,
                    w: 32,
                    h: 32,
                },
                Opening::Right,
            ),
            (
                "right",
                Rect {
                    x: 0,
                    y: 0,
                    w: 1872,
                    h: 1080,
                },
                Rect {
                    x: 1880,
                    y: 1000,
                    w: 32,
                    h: 32,
                },
                Opening::Left,
            ),
        ];
        for (edge, area, icon, expected) in cases {
            let (x, y, opening) = place_at_tray(icon, MENU_W, MENU_H, MONITOR, area);
            assert_eq!(opening, expected, "taskbar on the {edge}");
            assert!(inside(x, y, area), "taskbar on the {edge}: ({x}, {y})");
            // Flush against the taskbar.
            match edge {
                "bottom" => assert_eq!(y + MENU_H, area.bottom()),
                "top" => assert_eq!(y, area.y),
                "left" => assert_eq!(x, area.x),
                _ => assert_eq!(x + MENU_W, area.right()),
            }
        }
    }

    #[test]
    fn tray_menu_with_an_auto_hidden_taskbar_still_opens_away_from_it() {
        // Auto-hide: the work area is the whole monitor.
        let icon = Rect {
            x: 1800,
            y: 1045,
            w: 32,
            h: 32,
        };
        let (x, y, opening) = place_at_tray(icon, MENU_W, MENU_H, MONITOR, MONITOR);
        assert_eq!(opening, Opening::Up);
        assert!(inside(x, y, MONITOR));
        assert!(y + MENU_H <= icon.y);
    }
}
