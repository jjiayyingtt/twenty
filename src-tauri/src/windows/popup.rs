//! The break popup, and the layer behind it: screen dim and click outside
//! (both optional).

use std::time::Duration;

use tauri::{AppHandle, Manager};
use tauri_plugin_store::StoreExt;

use super::win32::{self, Win};
use super::win32::{WS_EX_LAYERED, WS_EX_TRANSPARENT};
use super::{centred, screens, widget, Rect, OVERLAY, POPUP, STORE_FILE};
use crate::timer;

// ---------------------------------------------------------------------------
// Break popup
// ---------------------------------------------------------------------------

/// The popup webview reports when its exit animation has finished. If that
/// never arrives, the window is hidden after this long anyway.
const HIDE_FALLBACK: Duration = Duration::from_secs(1);

/// Shows the break popup centred in the work area of the monitor under the
/// cursor, without activating it: keyboard focus stays where it was.
pub fn show_popup(app: &AppHandle) {
    let handle = app.clone();
    let _ = app.run_on_main_thread(move || {
        let Some(window) = handle.get_webview_window(POPUP) else {
            return;
        };
        let Some(win) = Win::of(&window) else {
            return;
        };
        // If the monitor can't be worked out, show it where it already is.
        let rect = popup_rect(&handle);
        // The dim (if on) first, so the popup lands above it.
        show_overlay(&handle);
        // Tauri's `show()` activates the window, so this goes to Win32 directly.
        win.show_topmost(rect);
    });
}

/// The popup window when the widget is size M (logical px), as in
/// tauri.conf.json. Its flip card is then exactly the widget's.
const POPUP_M: (f64, f64) = (293.0, 186.0);

/// The popup's window size (physical) for the widget's housing width: it
/// scales with the widget, so its flip card is always the same size as the
/// clock's cards. (Its content is laid out in units of the window's width.)
fn popup_size(widget_width: f64, scale: f64) -> (i32, i32) {
    let k = widget_width / 220.0 * scale;
    ((POPUP_M.0 * k).round() as i32, (POPUP_M.1 * k).round() as i32)
}

/// The popup's rect (physical) on the monitor under the cursor.
fn popup_rect(app: &AppHandle) -> Option<Rect> {
    let cursor = app.cursor_position().ok()?;
    let monitor = app.monitor_from_point(cursor.x, cursor.y).ok()??;
    let (w, h) = popup_size(widget::widget_width(app), monitor.scale_factor());
    let area = Rect::of_work_area(&monitor);
    let (x, y) = centred((area.x, area.y), (area.w, area.h), (w, h));
    Some(Rect { x, y, w, h })
}

/// Called when the timer leaves the break. The popup webview plays its exit
/// animation and then calls `popup_exited`; this is only the safety net.
pub fn hide_popup(app: &AppHandle) {
    let handle = app.clone();
    std::thread::spawn(move || {
        std::thread::sleep(HIDE_FALLBACK);
        hide_popup_if_closed(&handle);
    });
}

/// The popup's exit animation has finished.
#[tauri::command]
pub fn popup_exited(app: AppHandle) {
    hide_popup_if_closed(&app);
}

fn hide_popup_if_closed(app: &AppHandle) {
    // A new break may have started since the hide was requested.
    if timer::in_break(app) {
        return;
    }
    let handle = app.clone();
    let _ = app.run_on_main_thread(move || {
        // The popup and the dim go together. Both were shown through Win32,
        // so Tauri still thinks they're hidden and its `hide()` would do
        // nothing: hide them the same way they were shown.
        for label in [POPUP, OVERLAY] {
            if let Some(window) = handle.get_webview_window(label) {
                win32::hide(&window);
            }
        }
    });
}

// ---------------------------------------------------------------------------
// The layer behind the popup: screen dim, click outside (both optional)
// ---------------------------------------------------------------------------

const KEY_DIM_SCREEN: &str = "dimScreen";
const KEY_CLICK_OUTSIDE: &str = "clickOutside";

/// Settings > Dim screen during breaks (off unless turned on).
fn dim_enabled(app: &AppHandle) -> bool {
    app.store(STORE_FILE)
        .ok()
        .and_then(|store| store.get(KEY_DIM_SCREEN))
        .and_then(|v| v.as_bool())
        .unwrap_or(false)
}

/// Settings > Click outside the popup: true if the overlay must catch clicks,
/// i.e. skip, snooze or block (the overlay webview does which; block does
/// nothing with the click); false for "nothing", the default.
fn click_outside_acts(app: &AppHandle) -> bool {
    app.store(STORE_FILE)
        .ok()
        .and_then(|store| store.get(KEY_CLICK_OUTSIDE))
        .and_then(|v| v.as_str().map(|s| matches!(s, "skip" | "snooze" | "block")))
        .unwrap_or(false)
}

/// The overlay's extended style: always a tool window (out of Alt+Tab), and
/// click-through unless clicks outside the popup are to be caught.
///
/// Click-through is layered + transparent (as tao sets it up). Catching clicks
/// needs both off: a layered window that was never given layered content
/// (WebView2 draws through DirectComposition instead) has nothing for Windows
/// to hit-test, so clicks go straight through it even without the
/// transparent flag. Without either it is like the popup and widget, which do
/// get clicks on their transparent parts.
fn overlay_ex_style(ex: isize, catch_clicks: bool) -> isize {
    let ex = win32::tool_window_style(ex);
    if catch_clicks {
        ex & !(WS_EX_TRANSPARENT | WS_EX_LAYERED)
    } else {
        ex | WS_EX_TRANSPARENT | WS_EX_LAYERED
    }
}

/// The smallest rectangle covering every screen (the virtual desktop).
fn union(rects: impl IntoIterator<Item = Rect>) -> Option<Rect> {
    rects.into_iter().reduce(|a, b| {
        let (x, y) = (a.x.min(b.x), a.y.min(b.y));
        let (r, bottom) = (a.right().max(b.right()), a.bottom().max(b.bottom()));
        Rect { x, y, w: r - x, h: bottom - y }
    })
}

/// At launch: makes the overlay a layered, click-through window (tao sets
/// it up so the webview still draws). Whether it then catches clicks is
/// switched at each show, in Win32 alone, so tao never rewrites the style.
pub fn init_overlay(app: &AppHandle) {
    if let Some(window) = app.get_webview_window(OVERLAY) {
        let _ = window.set_ignore_cursor_events(true);
    }
}

/// Shows the layer over every screen, without focus, if the dim or the
/// click-outside setting needs it. Called just before the popup is shown, so
/// the popup lands on top of it.
fn show_overlay(app: &AppHandle) {
    let (dim, catch_clicks) = (dim_enabled(app), click_outside_acts(app));
    if !dim && !catch_clicks {
        return;
    }
    let (Some(window), Some(all)) = (
        app.get_webview_window(OVERLAY),
        union(screens(app).iter().map(|s| s.bounds)),
    ) else {
        return;
    };
    win32::restyle_and_show_topmost(&window, all, |ex| overlay_ex_style(ex, catch_clicks));
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::windows::fixtures::two_screens;
    use crate::windows::win32::{WS_EX_APPWINDOW, WS_EX_TOOLWINDOW};

    #[test]
    fn the_overlay_catches_clicks_only_when_asked() {
        // As tao leaves it: layered and click-through, on the taskbar list.
        let start = WS_EX_LAYERED | WS_EX_TRANSPARENT | WS_EX_APPWINDOW;
        // Catching: neither layered nor transparent (either alone would let
        // clicks through).
        let catching = overlay_ex_style(start, true);
        assert_eq!(catching & (WS_EX_TRANSPARENT | WS_EX_LAYERED), 0);
        // And back to click-through.
        let passing = overlay_ex_style(catching, false);
        assert_eq!(passing & (WS_EX_TRANSPARENT | WS_EX_LAYERED), WS_EX_TRANSPARENT | WS_EX_LAYERED);
        for ex in [catching, passing] {
            // Always a tool window: never on the taskbar or in Alt+Tab.
            assert_ne!(ex & WS_EX_TOOLWINDOW, 0);
            assert_eq!(ex & WS_EX_APPWINDOW, 0);
        }
    }

    #[test]
    fn the_dim_covers_every_screen() {
        // The two-monitor layout: 1920 x 1080 primary, 2560 x 1440 to its right.
        let all = union(two_screens().iter().map(|s| s.bounds)).unwrap();
        assert_eq!(all, Rect { x: 0, y: 0, w: 4480, h: 1440 });
        // A monitor to the left (negative origin) and one above.
        let all = union([
            Rect { x: 0, y: 0, w: 1920, h: 1080 },
            Rect { x: -2560, y: 200, w: 2560, h: 1440 },
            Rect { x: 0, y: -1080, w: 1920, h: 1080 },
        ])
        .unwrap();
        assert_eq!(all, Rect { x: -2560, y: -1080, w: 4480, h: 2720 });
        assert_eq!(union([]), None);
    }

    #[test]
    fn popup_scales_with_the_widget() {
        // At size M it is its designed size; its card is ~1.3x the widget's.
        assert_eq!(popup_size(220.0, 1.0), (293, 186));
        // Same proportion at any widget size and scale factor.
        assert_eq!(popup_size(160.0, 1.0), (213, 135));
        assert_eq!(popup_size(220.0, 2.0), (586, 372));
        assert_eq!(popup_size(300.0, 1.5), (599, 380));
    }

    #[test]
    fn popup_is_centred_in_the_work_area() {
        // Primary monitor, taskbar at the bottom.
        assert_eq!(centred((0, 0), (1920, 1032), (468, 348)), (726, 342));
        // A monitor to the left of the primary one has a negative origin.
        assert_eq!(centred((-2560, 0), (2560, 1392), (702, 522)), (-1631, 435));
    }
}
