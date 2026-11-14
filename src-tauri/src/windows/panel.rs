//! The control panel: a normal window, shown and focused through Tauri.

use tauri::{AppHandle, Emitter, Manager, PhysicalPosition, WebviewWindow};

use super::{centred, Rect, UiState, PANEL};

/// Sent to the panel webview just before it is shown.
const EVENT_PANEL_OPEN: &str = "panel://open";

/// A window's size, kept at its logical size but converted to `monitor`'s
/// scale factor (for placing it on a monitor it may not be on yet).
fn size_on(window: &WebviewWindow, monitor: &tauri::Monitor) -> Option<(i32, i32)> {
    let size = window
        .outer_size()
        .ok()?
        .to_logical::<f64>(window.scale_factor().ok()?)
        .to_physical::<i32>(monitor.scale_factor());
    Some((size.width, size.height))
}

/// The menu's Settings item: open the settings panel.
#[tauri::command]
pub fn open_panel(app: AppHandle) {
    let handle = app.clone();
    let _ = app.run_on_main_thread(move || {
        let Some(window) = handle.get_webview_window(PANEL) else {
            return;
        };
        // SPEC-GAP: the spec doesn't place the panel. The first time it opens
        // it is centred on the monitor under the cursor; after that it stays
        // where it was last moved to.
        let state = handle.state::<UiState>();
        let mut placed = state.panel_placed.lock().unwrap();
        if !*placed {
            let monitor = handle
                .cursor_position()
                .ok()
                .and_then(|c| handle.monitor_from_point(c.x, c.y).ok().flatten());
            if let Some(monitor) = monitor
                && let Some(size) = size_on(&window, &monitor)
            {
                let area = Rect::of_work_area(&monitor);
                let (x, y) = centred((area.x, area.y), (area.w, area.h), size);
                let _ = window.set_position(PhysicalPosition::new(x, y));
                *placed = true;
            }
        }
        let _ = window.emit_to(PANEL, EVENT_PANEL_OPEN, ());
        let _ = window.unminimize();
        let _ = window.show();
        let _ = window.set_focus();
    });
}

/// The panel's close button and Esc.
#[tauri::command]
pub fn hide_panel(app: AppHandle) {
    if let Some(window) = app.get_webview_window(PANEL) {
        let _ = window.hide();
    }
}
