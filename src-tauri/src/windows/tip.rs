//! The tooltip: its own window, so a tip can reach outside the window it is
//! for.

use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Emitter, Manager, WebviewWindow};

use super::win32::{self, Win};
use super::{clamp, screen_for, screens, Rect, UiState, TIP};

/// To the tip webview: the text and size to lay out (then it calls
/// `place_tip`).
const EVENT_TIP_SHOW: &str = "tip://show";
/// To the tip webview: fade out (then it calls `tip_hidden`).
const EVENT_TIP_HIDE: &str = "tip://hide";
/// Between the element and the tip (logical px).
const TIP_GAP: f64 = 6.0;

/// The tip window never takes the pointer: it is click-through.
pub fn init_tip(app: &AppHandle) {
    if let Some(window) = app.get_webview_window(TIP) {
        let _ = window.set_ignore_cursor_events(true);
    }
}

/// The element a tip is for, in physical px from the top-left of its
/// window's client area.
#[derive(Clone, Copy, Debug, Deserialize)]
pub struct TipAnchor {
    x: f64,
    y: f64,
    w: f64,
    h: f64,
}

#[derive(Clone, Serialize)]
struct TipShow {
    text: String,
    /// Font size in physical px (the tip converts it to its own CSS px).
    size: f64,
}

/// Hovered long enough: show `text` by the element at `anchor` in the calling
/// window. With `prefer_below`, the tip goes below the anchor unless there's
/// no room (the anchor is then a container the tip must stay clear of).
#[tauri::command]
pub fn show_tip(
    app: AppHandle,
    window: WebviewWindow,
    text: String,
    size: f64,
    anchor: TipAnchor,
    prefer_below: bool,
) {
    let Ok(origin) = window.inner_position() else {
        return;
    };
    let rect = Rect {
        x: origin.x + anchor.x.round() as i32,
        y: origin.y + anchor.y.round() as i32,
        w: anchor.w.round() as i32,
        h: anchor.h.round() as i32,
    };
    *app.state::<UiState>().tip_anchor.lock().unwrap() = Some((rect, prefer_below));
    let _ = app.emit_to(TIP, EVENT_TIP_SHOW, TipShow { text, size });
}

/// The pointer has left (or pressed): fade the tip out.
#[tauri::command]
pub fn hide_tip(app: AppHandle) {
    *app.state::<UiState>().tip_anchor.lock().unwrap() = None;
    let _ = app.emit_to(TIP, EVENT_TIP_HIDE, ());
}

/// The tip webview has laid out the text: `w` x `h` physical px, including a
/// transparent `margin` for the shadow. Places the window by the element and
/// shows it, on top, without focus. Returns whether it went below the element
/// (no room above), or nothing if the tip was hidden meanwhile.
#[tauri::command]
pub fn place_tip(app: AppHandle, w: i32, h: i32, margin: i32) -> Option<bool> {
    let (anchor, prefer_below) = (*app.state::<UiState>().tip_anchor.lock().unwrap())?;
    let window = app.get_webview_window(TIP)?;
    let screen = screen_for(&screens(&app), anchor)?;
    let gap = (TIP_GAP * screen.scale).round() as i32;
    let (rect, below) = tip_rect(anchor, w, h, margin, gap, screen.area, prefer_below);
    Win::of(&window)?.show_topmost(Some(rect));
    Some(below)
}

/// The tip has faded out: hide its window, unless another tip has been asked
/// for since.
#[tauri::command]
pub fn tip_hidden(app: AppHandle) {
    if app.state::<UiState>().tip_anchor.lock().unwrap().is_some() {
        return;
    }
    if let Some(window) = app.get_webview_window(TIP) {
        win32::hide(&window);
    }
}

/// The tip window's rect: the visible pill (the window less `margin`) centred
/// on `anchor`, `gap` above it, or below it if there's no room above (with
/// `prefer_below`: below, or above if there's no room below); kept inside
/// `area`. Also returns whether it is below.
fn tip_rect(
    anchor: Rect,
    w: i32,
    h: i32,
    margin: i32,
    gap: i32,
    area: Rect,
    prefer_below: bool,
) -> (Rect, bool) {
    let (pw, ph) = (w - 2 * margin, h - 2 * margin);
    let above = anchor.y - gap - ph;
    let under = anchor.bottom() + gap;
    let fits_above = above >= area.y;
    let fits_below = under + ph <= area.bottom();
    let below = if prefer_below {
        fits_below || !fits_above
    } else {
        !fits_above
    };
    let py = if below { under } else { above };
    let px = anchor.x + anchor.w / 2 - pw / 2;
    let (px, py) = clamp(px, py, pw, ph, area);
    (
        Rect {
            x: px - margin,
            y: py - margin,
            w,
            h,
        },
        below,
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::windows::fixtures::MONITOR;

    #[test]
    fn the_tip_sits_above_its_element_inside_the_screen() {
        let key = Rect { x: 500, y: 500, w: 40, h: 30 };
        // Window 120 x 40 with an 8 margin: the pill is 104 x 24.
        let (rect, below) = tip_rect(key, 120, 40, 8, 6, MONITOR, false);
        assert!(!below);
        // Centred over the key, its bottom 6 above the key's top.
        assert_eq!((rect.x + 8 + 52, rect.y + 8 + 24), (520, 494));
        // No room above (top of the screen): below it.
        let top = Rect { y: 5, ..key };
        let (rect, below) = tip_rect(top, 120, 40, 8, 6, MONITOR, false);
        assert!(below);
        assert_eq!(rect.y + 8, 41);
        // At the right edge: pulled in so the pill stays on screen.
        let edge = Rect { x: 1900, ..key };
        let (rect, _) = tip_rect(edge, 120, 40, 8, 6, MONITOR, false);
        assert_eq!(rect.x + 8 + 104, 1920);
    }

    #[test]
    fn a_widget_key_tip_stays_clear_of_the_clock() {
        // The anchor is the whole housing (the tip must not cover it).
        let housing = Rect { x: 500, y: 500, w: 220, h: 136 };
        let (rect, below) = tip_rect(housing, 120, 40, 8, 6, MONITOR, true);
        assert!(below);
        assert_eq!(rect.y + 8, housing.bottom() + 6);
        // In the bottom corner (the default spot): above the housing instead.
        let corner = Rect { y: 1080 - 136, ..housing };
        let (rect, below) = tip_rect(corner, 120, 40, 8, 6, MONITOR, true);
        assert!(!below);
        assert_eq!(rect.y + 8 + 24, corner.y - 6);
    }
}
