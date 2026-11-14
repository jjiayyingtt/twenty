//! Tray icon: left-click starts/pauses, right-click opens the menu. The icon
//! follows the timer state and the taskbar's light/dark theme; the tooltip
//! shows the time left and the preset.

use std::ffi::c_void;
use std::sync::Mutex;
use std::time::Duration;

use tauri::image::Image;
use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};
use tauri::{AppHandle, Manager};

use crate::timer::{self, Snapshot, State};
use crate::windows::{self, Anchor};

const ID: &str = "main";

/// How often the taskbar theme is checked. Windows doesn't tell a tray icon
/// when the taskbar switches between light and dark.
const THEME_POLL: Duration = Duration::from_secs(2);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Glyph {
    Idle,
    Paused,
    Focusing,
}

fn glyph(state: State) -> Glyph {
    match state {
        State::Idle => Glyph::Idle,
        State::Paused => Glyph::Paused,
        // SPEC-GAP: icons exist for Focusing, Paused and Idle only. Snoozed
        // counts down like Focusing, and a break is part of an active block,
        // so those use the Focusing icon too.
        State::Focusing | State::Snoozed | State::Break | State::Rested => Glyph::Focusing,
    }
}

/// White glyphs for a dark taskbar, near-black for a light one.
fn icon_png(glyph: Glyph, light_taskbar: bool) -> &'static [u8] {
    match (glyph, light_taskbar) {
        (Glyph::Idle, false) => include_bytes!("../icons/tray/dark-taskbar/idle.png"),
        (Glyph::Paused, false) => include_bytes!("../icons/tray/dark-taskbar/paused.png"),
        (Glyph::Focusing, false) => include_bytes!("../icons/tray/dark-taskbar/focusing.png"),
        (Glyph::Idle, true) => include_bytes!("../icons/tray/light-taskbar/idle.png"),
        (Glyph::Paused, true) => include_bytes!("../icons/tray/light-taskbar/paused.png"),
        (Glyph::Focusing, true) => include_bytes!("../icons/tray/light-taskbar/focusing.png"),
    }
}

/// `12:34 left · Classic`, or `Idle · Classic`.
fn tooltip(snap: &Snapshot) -> String {
    let preset = snap.preset.name();
    let left = format!(
        "{:02}:{:02} left",
        snap.remaining_secs / 60,
        snap.remaining_secs % 60
    );
    match snap.state {
        State::Idle => format!("Idle · {preset}"),
        State::Focusing | State::Snoozed => format!("{left} · {preset}"),
        // SPEC-GAP: the spec gives only the running and Idle tooltips.
        State::Paused => format!("Paused · {left} · {preset}"),
        State::Break | State::Rested => format!("Break · {preset}"),
    }
}

/// The icon currently set, so it is only replaced when it changes.
#[derive(Default)]
pub struct TrayState(Mutex<Option<(Glyph, bool)>>);

pub fn create(app: &AppHandle) -> tauri::Result<()> {
    TrayIconBuilder::with_id(ID)
        .icon(Image::from_bytes(icon_png(
            Glyph::Idle,
            taskbar_is_light(),
        ))?)
        .show_menu_on_left_click(false)
        .on_tray_icon_event(|tray, event| {
            let TrayIconEvent::Click {
                button,
                button_state: MouseButtonState::Up,
                rect,
                position,
                ..
            } = event
            else {
                return;
            };
            let app = tray.app_handle();
            match button {
                MouseButton::Left => {
                    timer::toggle(app.clone());
                }
                MouseButton::Right => windows::show_menu(
                    app,
                    Anchor::Tray {
                        icon: rect,
                        click: position,
                    },
                ),
                MouseButton::Middle => {}
            }
        })
        .build(app)?;
    update(app, &timer::snapshot(app));

    let handle = app.clone();
    std::thread::spawn(move || {
        let mut light = taskbar_is_light();
        loop {
            std::thread::sleep(THEME_POLL);
            if taskbar_is_light() != light {
                light = !light;
                update(&handle, &timer::snapshot(&handle));
            }
        }
    });
    Ok(())
}

/// Brings the icon and tooltip in line with the timer.
pub fn update(app: &AppHandle, snap: &Snapshot) {
    let Some(tray) = app.tray_by_id(ID) else {
        return;
    };
    let _ = tray.set_tooltip(Some(tooltip(snap)));
    let want = (glyph(snap.state), taskbar_is_light());
    let state = app.state::<TrayState>();
    let mut shown = state.0.lock().unwrap();
    if *shown != Some(want) {
        if let Ok(icon) = Image::from_bytes(icon_png(want.0, want.1)) {
            if tray.set_icon(Some(icon)).is_ok() {
                *shown = Some(want);
            }
        }
    }
}

// --- Taskbar theme -------------------------------------------------------------

const HKEY_CURRENT_USER: isize = 0x8000_0001_u32 as i32 as isize;
const RRF_RT_REG_DWORD: u32 = 0x0000_0010;

#[link(name = "advapi32")]
unsafe extern "system" {
    fn RegGetValueW(
        key: isize,
        sub_key: *const u16,
        value: *const u16,
        flags: u32,
        kind: *mut u32,
        data: *mut c_void,
        len: *mut u32,
    ) -> i32;
}

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

/// The taskbar follows the "Windows mode" setting (`SystemUsesLightTheme`),
/// not the app mode. Missing value: Windows' default, dark.
fn taskbar_is_light() -> bool {
    let key = wide(r"Software\Microsoft\Windows\CurrentVersion\Themes\Personalize");
    let value = wide("SystemUsesLightTheme");
    let mut data: u32 = 0;
    let mut len = std::mem::size_of::<u32>() as u32;
    let status = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            key.as_ptr(),
            value.as_ptr(),
            RRF_RT_REG_DWORD,
            std::ptr::null_mut(),
            &mut data as *mut u32 as *mut c_void,
            &mut len,
        )
    };
    status == 0 && data != 0
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::timer::Preset;

    fn snap(state: State, preset: Preset, remaining_secs: u64) -> Snapshot {
        Snapshot {
            state,
            preset,
            remaining_secs,
            total_secs: 0,
        }
    }

    #[test]
    fn tooltip_shows_time_left_and_preset() {
        assert_eq!(
            tooltip(&snap(State::Focusing, Preset::Classic, 754)),
            "12:34 left · Classic"
        );
        assert_eq!(
            tooltip(&snap(State::Snoozed, Preset::Deep, 300)),
            "05:00 left · Deep focus"
        );
        assert_eq!(
            tooltip(&snap(State::Idle, Preset::Classic, 1200)),
            "Idle · Classic"
        );
        assert_eq!(
            tooltip(&snap(State::Paused, Preset::Steady, 61)),
            "Paused · 01:01 left · Steady"
        );
        assert_eq!(
            tooltip(&snap(State::Break, Preset::Marathon, 40)),
            "Break · Marathon"
        );
    }

    #[test]
    fn each_state_has_an_icon() {
        assert_eq!(glyph(State::Idle), Glyph::Idle);
        assert_eq!(glyph(State::Paused), Glyph::Paused);
        for state in [State::Focusing, State::Snoozed, State::Break, State::Rested] {
            assert_eq!(glyph(state), Glyph::Focusing);
        }
        for glyph in [Glyph::Idle, Glyph::Paused, Glyph::Focusing] {
            for light in [false, true] {
                assert!(Image::from_bytes(icon_png(glyph, light)).is_ok());
            }
        }
    }
}
