mod pinch;
mod timer;
mod tray;
mod windows;

use tauri::{AppHandle, Manager, WindowEvent};

/// Launch on Windows sign-in is on by default: the first launch turns it on,
/// once. After that the Settings toggle (the autostart plugin's own state) is
/// the only thing that changes it.
// SPEC-GAP: not in dev builds. There it would register the debug executable,
// which can't run without the dev server; and marking it done there would
// stop a later release build from turning it on.
fn enable_autostart_once(app: &AppHandle) {
    #[cfg(not(debug_assertions))]
    {
        use tauri_plugin_autostart::ManagerExt;
        use tauri_plugin_store::StoreExt;
        const KEY: &str = "autostartDefaulted";
        let Ok(store) = app.store("settings.json") else {
            return;
        };
        if store.get(KEY).is_some() {
            return;
        }
        if app.autolaunch().enable().is_ok() {
            store.set(KEY, true);
            let _ = store.save();
        }
    }
    #[cfg(debug_assertions)]
    let _ = app;
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    // The widget, popup, menu and panel windows are declared in
    // tauri.conf.json, so all are created at launch; all but the widget start
    // hidden, and are shown and hidden rather than recreated.
    tauri::Builder::default()
        // Alt+F4 (or any close request) hides a window instead of destroying
        // it; the widget ignores it. Quit is in the menu.
        .on_window_event(|window, event| {
            if let WindowEvent::CloseRequested { api, .. } = event {
                api.prevent_close();
                if window.label() != "widget" {
                    if let Some(webview) = window.get_webview_window(window.label()) {
                        windows::hide(&webview);
                    }
                }
            }
        })
        .plugin(tauri_plugin_autostart::Builder::new().build())
        .plugin(tauri_plugin_store::Builder::new().build())
        .manage(timer::TimerState::default())
        .manage(windows::UiState::default())
        .manage(tray::TrayState::default())
        .setup(|app| {
            // Always launches Idle (Timer::new); only the preset is restored.
            timer::restore_preset(app.handle());
            timer::spawn(app.handle().clone());
            enable_autostart_once(app.handle());
            windows::init_overlay(app.handle());
            windows::init_tip(app.handle());
            pinch::spawn(app.handle().clone());
            windows::hide_from_alt_tab(app.handle());
            windows::restore_widget(app.handle());
            tray::create(app.handle())?;

            // Dev only: a normal window with sliders for tuning the flip.
            #[cfg(debug_assertions)]
            tauri::WebviewWindowBuilder::new(
                app,
                "dev",
                tauri::WebviewUrl::App("index.html?window=dev".into()),
            )
            .title("Flip tuning (dev only)")
            .inner_size(380.0, 640.0)
            .build()?;

            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            timer::start,
            timer::pause,
            timer::resume,
            timer::toggle,
            timer::reset,
            timer::skip_break,
            timer::snooze_break,
            timer::set_preset,
            timer::get_snapshot,
            windows::popup_exited,
            windows::set_widget_size,
            windows::set_widget_compact,
            windows::set_widget_hidden,
            windows::minimise_to_tray,
            windows::widget_anchor,
            windows::scale_widget,
            windows::grip_resize,
            windows::drag_widget,
            windows::move_widget,
            windows::snap_target,
            windows::widget_settled,
            windows::reset_widget_position,
            windows::menu_layout,
            windows::open_menu,
            windows::hide_menu,
            windows::show_tip,
            windows::hide_tip,
            windows::place_tip,
            windows::tip_hidden,
            windows::open_panel,
            windows::hide_panel,
            windows::quit,
        ])
        .run(tauri::generate_context!())
        .expect("error while running tauri application");
}
