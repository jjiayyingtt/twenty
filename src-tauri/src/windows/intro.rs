//! The introduction: a short welcome with three demo clips, shown on the
//! first launch and again from Settings > Introduction. A normal window,
//! centred on the primary monitor and focused.

use tauri::{AppHandle, Emitter, Manager};
use tauri_plugin_store::StoreExt;

use super::{hide, INTRO, STORE_FILE};

/// Sent to the intro webview just before it is shown (it starts at page 1).
const EVENT_INTRO_OPEN: &str = "intro://open";
/// Set once the introduction has been closed: it isn't shown at launch again.
const KEY_INTRO_SEEN: &str = "introSeen";

/// At launch: the introduction, unless it has been seen before.
pub fn show_if_first_run(app: &AppHandle) {
    let seen = app
        .store(STORE_FILE)
        .ok()
        .and_then(|store| store.get(KEY_INTRO_SEEN))
        .and_then(|v| v.as_bool())
        .unwrap_or(false);
    if !seen {
        show(app);
    }
}

fn show(app: &AppHandle) {
    let handle = app.clone();
    let _ = app.run_on_main_thread(move || {
        let Some(window) = handle.get_webview_window(INTRO) else {
            return;
        };
        let _ = window.center();
        let _ = window.emit_to(INTRO, EVENT_INTRO_OPEN, ());
        let _ = window.unminimize();
        let _ = window.show();
        let _ = window.set_focus();
    });
}

/// Settings > Introduction: show it again.
#[tauri::command]
pub fn open_intro(app: AppHandle) {
    show(&app);
}

/// Done, Skip, the close button or Esc: hide it, and don't show it at launch
/// again.
#[tauri::command]
pub fn close_intro(app: AppHandle) {
    if let Ok(store) = app.store(STORE_FILE) {
        store.set(KEY_INTRO_SEEN, true);
        let _ = store.save();
    }
    if let Some(window) = app.get_webview_window(INTRO) {
        hide(&window);
    }
}
