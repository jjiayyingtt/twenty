mod pinch;
mod timer;
mod tray;
mod updates;
mod windows;

use tauri::{AppHandle, Manager, WindowEvent};

/// The settings store (tauri-plugin-store), shared with the frontend
/// (settings.ts): settings, the preset, and the widget's position and size.
pub(crate) const SETTINGS_FILE: &str = "settings.json";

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
        let Ok(store) = app.store(SETTINGS_FILE) else {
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
    // The windows (widget, popup, overlay, tip, menu, panel, intro) are declared in
    // tauri.conf.json, so all are created at launch; all but the widget start
    // hidden, and are shown and hidden rather than recreated.
    tauri::Builder::default()
        // Only one twenty at a time: starting it again quits the new copy at
        // once and brings the running clock back into view. Registered first,
        // so the second copy stops before anything else starts.
        .plugin(tauri_plugin_single_instance::init(|app, _args, _cwd| {
            windows::widget::bring_back(app);
        }))
        // Alt+F4 (or any close request) hides a window instead of destroying
        // it; the widget ignores it. Quit is in the menu.
        .on_window_event(|window, event| {
            if let WindowEvent::CloseRequested { api, .. } = event {
                api.prevent_close();
                if window.label() != windows::WIDGET
                    && let Some(webview) = window.get_webview_window(window.label())
                {
                    windows::hide(&webview);
                }
            }
        })
        .plugin(tauri_plugin_autostart::Builder::new().build())
        .plugin(tauri_plugin_store::Builder::new().build())
        .plugin(tauri_plugin_updater::Builder::new().build())
        .manage(updates::UpdateState::default())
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
            windows::keep_on_top(app.handle());
            windows::restore_widget(app.handle());
            tray::create(app.handle())?;
            // The first launch opens the introduction.
            windows::intro::show_if_first_run(app.handle());
            // Quiet update checks (release builds; a dev build is never
            // published, so it has nothing to update to).
            #[cfg(not(debug_assertions))]
            updates::spawn(app.handle().clone());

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
            timer::toggle,
            timer::reset,
            timer::skip_break,
            timer::snooze_break,
            timer::set_preset,
            timer::get_snapshot,
            windows::popup::popup_exited,
            windows::widget::set_widget_compact,
            windows::widget::set_widget_hidden,
            windows::widget::minimise_to_tray,
            windows::widget::grip_resize,
            windows::widget::drag_widget,
            windows::widget::move_widget,
            windows::widget::snap_target,
            windows::widget::widget_settled,
            windows::widget::widget_pass_through,
            windows::widget::reset_widget_position,
            windows::menu::menu_layout,
            windows::menu::open_menu,
            windows::menu::hide_menu,
            windows::menu::quit,
            windows::tip::show_tip,
            windows::tip::hide_tip,
            windows::tip::place_tip,
            windows::tip::tip_hidden,
            windows::panel::open_panel,
            windows::panel::hide_panel,
            windows::intro::open_intro,
            windows::intro::close_intro,
            updates::check_update,
            updates::update_status,
            updates::install_update,
        ])
        .run(tauri::generate_context!())
        .expect("error while running tauri application");
}
