//! Updates. Releases are published on GitHub (jjiayyingtt/twenty) by the
//! release workflow, each signed with the update key; the app reads the
//! latest release's `latest.json` (the endpoint in tauri.conf.json) and only
//! installs what that key signed.
//!
//! A quiet check a little after launch, then once a day; or Settings > About >
//! Check for updates. An update is never installed on its own: the menu and
//! About offer "Update to vX", which downloads it, installs it and restarts.
// SPEC-GAP: not in the spec; added at the user's request.

use std::sync::Mutex;
use std::time::Duration;

use serde::Serialize;
use tauri::{AppHandle, Emitter, Manager};
use tauri_plugin_updater::UpdaterExt;

/// Sent to every window whenever the status changes.
const EVENT_UPDATE: &str = "update://status";
/// The first quiet check waits until the app has settled in.
const FIRST_CHECK_AFTER: Duration = Duration::from_secs(20);
const CHECK_EVERY: Duration = Duration::from_secs(24 * 60 * 60);

#[derive(Clone, Debug, Default, PartialEq, Serialize)]
#[serde(tag = "state", rename_all = "camelCase")]
pub enum Status {
    /// Not checked yet.
    #[default]
    Idle,
    Checking,
    UpToDate,
    Available {
        version: String,
    },
    /// Downloading and installing (the app restarts at the end).
    Installing,
    /// Couldn't check or install (offline, say).
    Failed,
}

#[derive(Default)]
pub struct UpdateState(Mutex<Status>);

fn set(app: &AppHandle, status: Status) {
    *app.state::<UpdateState>().0.lock().unwrap() = status.clone();
    let _ = app.emit(EVENT_UPDATE, status);
}

fn current(app: &AppHandle) -> Status {
    app.state::<UpdateState>().0.lock().unwrap().clone()
}

/// Asks the release endpoint whether there's a newer version.
async fn check(app: &AppHandle) -> Status {
    // Never interrupt an install.
    if current(app) == Status::Installing {
        return Status::Installing;
    }
    set(app, Status::Checking);
    let status = match app.updater() {
        Ok(updater) => match updater.check().await {
            Ok(Some(update)) => Status::Available {
                version: update.version,
            },
            Ok(None) => Status::UpToDate,
            Err(_) => Status::Failed,
        },
        Err(_) => Status::Failed,
    };
    set(app, status.clone());
    status
}

/// The quiet checks: once a little after launch, then daily. Release builds
/// only (lib.rs).
#[cfg_attr(debug_assertions, allow(dead_code))]
pub fn spawn(app: AppHandle) {
    std::thread::spawn(move || {
        std::thread::sleep(FIRST_CHECK_AFTER);
        loop {
            tauri::async_runtime::block_on(check(&app));
            std::thread::sleep(CHECK_EVERY);
        }
    });
}

/// Settings > About > Check for updates.
#[tauri::command]
pub async fn check_update(app: AppHandle) -> Status {
    check(&app).await
}

/// The status now (a window opening asks; it then follows the event).
#[tauri::command]
pub fn update_status(app: AppHandle) -> Status {
    current(&app)
}

/// "Update to vX": download, install (Windows runs the installer, which
/// closes the app) and restart.
#[tauri::command]
pub async fn install_update(app: AppHandle) {
    set(&app, Status::Installing);
    let update = match app.updater() {
        Ok(updater) => updater.check().await.ok().flatten(),
        Err(_) => None,
    };
    let Some(update) = update else {
        set(&app, Status::Failed);
        return;
    };
    if update.download_and_install(|_, _| {}, || {}).await.is_err() {
        set(&app, Status::Failed);
        return;
    }
    app.restart();
}
