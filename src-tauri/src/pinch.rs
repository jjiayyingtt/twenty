//! Touchpad pinch over the widget: normal / compact / minimised.
//!
//! A touchpad pinch never reaches the widget as an event: Windows doesn't
//! send pinches to a window without focus, and the widget never takes focus.
//! So the finger positions are read from the precision touchpad itself (raw
//! input, which also arrives in the background) on a thread of its own with
//! a hidden message-only window.
//!
//! With exactly two fingers down while the pointer is over the visible
//! widget, the distance between them is followed and streamed to the widget
//! (`widget://pinch`: start, then each change as a ratio of the starting
//! distance, then end with the last ratio when the fingers lift). The widget
//! previews the change live and decides on release: past the threshold it
//! commits, otherwise it springs back (so a pinch can be cancelled halfway by
//! reversing or just letting go). A two-finger scroll keeps the distance
//! about the same, so it previews nothing.
// SPEC-GAP: not in the spec; added at the user's request.

// Raw Win32 / HID calls throughout: the unsafe functions here are thin
// wrappers, so their bodies aren't split into separate unsafe blocks.
#![allow(unsafe_op_in_unsafe_fn)]

use std::cell::RefCell;
use std::collections::hash_map::Entry;
use std::collections::HashMap;
use std::ffi::c_void;
use std::sync::OnceLock;
use std::time::{Duration, Instant};

use serde::Serialize;
use tauri::{AppHandle, Emitter, Manager};

use crate::windows::win32::{Hwnd, Win};
use crate::windows::WIDGET;

const EVENT_PINCH: &str = "widget://pinch";

/// Ratio changes smaller than this aren't sent (a resting hand jitters).
const MIN_CHANGE: f64 = 0.005;
/// A contact not reported for this long has lifted (a missed lift report).
const STALE: Duration = Duration::from_millis(150);

/// One step of a pinch, for the widget.
#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
#[serde(tag = "phase", rename_all = "lowercase")]
pub enum Pinch {
    /// Two fingers came down over the widget.
    Start,
    /// The finger distance as a ratio of where it started (< 1: pinching in).
    Move { ratio: f64 },
    /// The fingers lifted (or a third came down), at this ratio.
    End { ratio: f64 },
}

static APP: OnceLock<AppHandle> = OnceLock::new();

/// Starts reading the touchpad. Does nothing on a machine without one.
pub fn spawn(app: AppHandle) {
    if APP.set(app).is_err() {
        return;
    }
    std::thread::spawn(|| unsafe { run() });
}

// --- Win32 and HID ------------------------------------------------------------
// (The window calls shared with the other windows are in `windows::win32`.)

const WM_INPUT: u32 = 0x00FF;
const HWND_MESSAGE: isize = -3;
const RID_INPUT: u32 = 0x1000_0003;
const RIDI_PREPARSEDDATA: u32 = 0x2000_0005;
const RIM_TYPEHID: u32 = 2;
const RIDEV_INPUTSINK: u32 = 0x0000_0100;
const HID_USAGE_PAGE_DIGITIZER: u16 = 0x0D;
const HID_USAGE_TOUCHPAD: u16 = 0x05;
const HID_USAGE_PAGE_GENERIC: u16 = 0x01;
const USAGE_X: u16 = 0x30;
const USAGE_Y: u16 = 0x31;
const USAGE_TIP_SWITCH: u16 = 0x42;
const USAGE_CONTACT_ID: u16 = 0x51;
/// Scan time: the same for every report of one frame (all fingers).
const USAGE_SCAN_TIME: u16 = 0x56;
const HIDP_INPUT: i32 = 0;
const HIDP_STATUS_SUCCESS: i32 = 0x0011_0000;

#[repr(C)]
struct WndClassExW {
    cb_size: u32,
    style: u32,
    wnd_proc: unsafe extern "system" fn(Hwnd, u32, usize, isize) -> isize,
    cls_extra: i32,
    wnd_extra: i32,
    instance: *mut c_void,
    icon: *mut c_void,
    cursor: *mut c_void,
    background: *mut c_void,
    menu_name: *const u16,
    class_name: *const u16,
    icon_sm: *mut c_void,
}

#[repr(C)]
struct Msg {
    hwnd: Hwnd,
    message: u32,
    wparam: usize,
    lparam: isize,
    time: u32,
    pt: [i32; 2],
    private: u32,
}

#[repr(C)]
struct RawInputDevice {
    usage_page: u16,
    usage: u16,
    flags: u32,
    target: Hwnd,
}

#[repr(C)]
struct RawInputHeader {
    kind: u32,
    size: u32,
    device: *mut c_void,
    wparam: usize,
}

#[repr(C)]
#[derive(Default)]
struct HidpCaps {
    usage: u16,
    usage_page: u16,
    input_report_len: u16,
    output_report_len: u16,
    feature_report_len: u16,
    reserved: [u16; 17],
    link_collection_nodes: u16,
    input_button_caps: u16,
    input_value_caps: u16,
    input_data_indices: u16,
    output_button_caps: u16,
    output_value_caps: u16,
    output_data_indices: u16,
    feature_button_caps: u16,
    feature_value_caps: u16,
    feature_data_indices: u16,
}

/// HIDP_VALUE_CAPS (72 bytes). `usage_min` is `Usage` when not a range.
#[repr(C)]
#[derive(Clone, Copy, Default)]
struct HidpValueCaps {
    usage_page: u16,
    report_id: u8,
    is_alias: u8,
    bit_field: u16,
    link_collection: u16,
    link_usage: u16,
    link_usage_page: u16,
    is_range: u8,
    is_string_range: u8,
    is_designator_range: u8,
    is_absolute: u8,
    has_null: u8,
    reserved: u8,
    bit_size: u16,
    report_count: u16,
    reserved2: [u16; 5],
    units_exp: u32,
    units: u32,
    logical_min: i32,
    logical_max: i32,
    physical_min: i32,
    physical_max: i32,
    usage_min: u16,
    usage_max: u16,
    rest: [u16; 6],
}

#[link(name = "user32")]
unsafe extern "system" {
    fn RegisterClassExW(class: *const WndClassExW) -> u16;
    fn CreateWindowExW(
        ex_style: u32,
        class: *const u16,
        name: *const u16,
        style: u32,
        x: i32,
        y: i32,
        w: i32,
        h: i32,
        parent: isize,
        menu: *mut c_void,
        instance: *mut c_void,
        param: *mut c_void,
    ) -> Hwnd;
    fn DefWindowProcW(hwnd: Hwnd, msg: u32, wparam: usize, lparam: isize) -> isize;
    fn GetMessageW(msg: *mut Msg, hwnd: Hwnd, min: u32, max: u32) -> i32;
    fn TranslateMessage(msg: *const Msg) -> i32;
    fn DispatchMessageW(msg: *const Msg) -> isize;
    fn RegisterRawInputDevices(devices: *const RawInputDevice, count: u32, size: u32) -> i32;
    fn GetRawInputData(input: isize, command: u32, data: *mut c_void, size: *mut u32, header: u32) -> u32;
    fn GetRawInputDeviceInfoW(device: *mut c_void, command: u32, data: *mut c_void, size: *mut u32) -> u32;
}

#[link(name = "kernel32")]
unsafe extern "system" {
    fn GetModuleHandleW(name: *const u16) -> *mut c_void;
}

#[link(name = "hid")]
unsafe extern "system" {
    fn HidP_GetCaps(preparsed: *const c_void, caps: *mut HidpCaps) -> i32;
    fn HidP_GetValueCaps(
        report_type: i32,
        caps: *mut HidpValueCaps,
        len: *mut u16,
        preparsed: *const c_void,
    ) -> i32;
    fn HidP_GetUsageValue(
        report_type: i32,
        usage_page: u16,
        link_collection: u16,
        usage: u16,
        value: *mut u32,
        preparsed: *const c_void,
        report: *const u8,
        report_len: u32,
    ) -> i32;
    fn HidP_GetUsages(
        report_type: i32,
        usage_page: u16,
        link_collection: u16,
        usages: *mut u16,
        len: *mut u32,
        preparsed: *const c_void,
        report: *const u8,
        report_len: u32,
    ) -> i32;
}

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

unsafe fn run() {
    let class_name = wide("TwentyPinchReader");
    let instance = GetModuleHandleW(std::ptr::null());
    let class = WndClassExW {
        cb_size: std::mem::size_of::<WndClassExW>() as u32,
        style: 0,
        wnd_proc,
        cls_extra: 0,
        wnd_extra: 0,
        instance,
        icon: std::ptr::null_mut(),
        cursor: std::ptr::null_mut(),
        background: std::ptr::null_mut(),
        menu_name: std::ptr::null(),
        class_name: class_name.as_ptr(),
        icon_sm: std::ptr::null_mut(),
    };
    if RegisterClassExW(&class) == 0 {
        return;
    }
    let hwnd = CreateWindowExW(
        0,
        class_name.as_ptr(),
        class_name.as_ptr(),
        0,
        0,
        0,
        0,
        0,
        HWND_MESSAGE,
        std::ptr::null_mut(),
        instance,
        std::ptr::null_mut(),
    );
    if hwnd.is_null() {
        return;
    }
    // Precision touchpads, in the background too.
    let device = RawInputDevice {
        usage_page: HID_USAGE_PAGE_DIGITIZER,
        usage: HID_USAGE_TOUCHPAD,
        flags: RIDEV_INPUTSINK,
        target: hwnd,
    };
    if RegisterRawInputDevices(&device, 1, std::mem::size_of::<RawInputDevice>() as u32) == 0 {
        return;
    }
    let mut msg: Msg = std::mem::zeroed();
    while GetMessageW(&mut msg, std::ptr::null_mut(), 0, 0) > 0 {
        TranslateMessage(&msg);
        DispatchMessageW(&msg);
    }
}

unsafe extern "system" fn wnd_proc(hwnd: Hwnd, msg: u32, wparam: usize, lparam: isize) -> isize {
    if msg == WM_INPUT {
        on_input(lparam);
    }
    DefWindowProcW(hwnd, msg, wparam, lparam)
}

// --- Touchpad reports -> contacts -> pinch -------------------------------------

/// What's needed to read one touchpad's reports.
struct Device {
    /// HIDP_PREPARSED_DATA (8-byte aligned).
    preparsed: Vec<u64>,
    /// Link collections holding one finger each (they have an X).
    fingers: Vec<u16>,
    /// Logical range -> physical size, so X and Y distances compare.
    x_scale: f64,
    y_scale: f64,
}

/// One finger on the touchpad.
#[derive(Clone, Copy, Debug)]
struct Contact {
    /// Physical units, so X and Y distances compare.
    pos: [f64; 2],
    /// When it was last reported (a contact not reported for STALE has lifted).
    at: Instant,
    /// The frame it was last reported in (scan time), if the touchpad says.
    /// Many touchpads report one finger per report, so two fingers' latest
    /// positions can be a frame apart; they're only compared when they match.
    scan: Option<u32>,
}

#[derive(Default)]
struct State {
    devices: HashMap<usize, Option<Device>>,
    /// Contact id -> the finger.
    contacts: HashMap<u32, Contact>,
    gesture: Option<Gesture>,
}

struct Gesture {
    start: f64,
    /// Where the fingers' midpoint started (to tell a scroll from a pinch).
    mid: [f64; 2],
    /// The last ratio sent.
    last: f64,
    /// The gap has clearly changed: a pinch, never to be taken for a scroll.
    pinching: bool,
    /// The fingers moved together: a scroll. Ignored until they lift.
    scroll: bool,
}

/// A gap change of this share of the start makes it a pinch for sure.
const PINCH_SURE: f64 = 0.1;
/// The fingers moving together more than this share of their gap, and more
/// than twice the change in the gap, is a scroll, not a pinch.
const SCROLL_TRAVEL: f64 = 0.25;

thread_local! {
    static STATE: RefCell<State> = RefCell::new(State::default());
}

unsafe fn on_input(handle: isize) {
    let header_size = std::mem::size_of::<RawInputHeader>() as u32;
    let mut size = 0u32;
    GetRawInputData(handle, RID_INPUT, std::ptr::null_mut(), &mut size, header_size);
    if size == 0 {
        return;
    }
    let mut buf = vec![0u64; (size as usize).div_ceil(8)];
    if GetRawInputData(handle, RID_INPUT, buf.as_mut_ptr().cast(), &mut size, header_size) == u32::MAX {
        return;
    }
    let header = &*(buf.as_ptr() as *const RawInputHeader);
    if header.kind != RIM_TYPEHID {
        return;
    }
    // RAWHID: report size, report count, then the reports.
    let hid = (buf.as_ptr() as *const u8).add(header_size as usize);
    let report_size = *(hid as *const u32);
    let report_count = *(hid.add(4) as *const u32);
    let reports = hid.add(8);
    let device_key = header.device as usize;
    let device_handle = header.device;

    STATE.with(|state| {
        let mut state = state.borrow_mut();
        if let Entry::Vacant(slot) = state.devices.entry(device_key) {
            let device = load_device(device_handle);
            #[cfg(debug_assertions)]
            eprintln!(
                "[pinch] touchpad: {}",
                device.as_ref().map_or("unreadable".into(), |d| format!("{} finger slots", d.fingers.len()))
            );
            slot.insert(device);
        }
        let now = Instant::now();
        for i in 0..report_count {
            let report = reports.add((i * report_size) as usize);
            let State {
                devices, contacts, ..
            } = &mut *state;
            if let Some(Some(device)) = devices.get(&device_key) {
                read_report(device, report, report_size, contacts, now);
            }
        }
        state.contacts.retain(|_, c| now.duration_since(c.at) < STALE);
        if let (Some(pinch), Some(app)) = (follow(&mut state, pointer_over_widget), APP.get()) {
            let _ = app.emit_to(WIDGET, EVENT_PINCH, pinch);
        }
    });
}

unsafe fn load_device(handle: *mut c_void) -> Option<Device> {
    let mut size = 0u32;
    GetRawInputDeviceInfoW(handle, RIDI_PREPARSEDDATA, std::ptr::null_mut(), &mut size);
    if size == 0 {
        return None;
    }
    let mut preparsed = vec![0u64; (size as usize).div_ceil(8)];
    if GetRawInputDeviceInfoW(handle, RIDI_PREPARSEDDATA, preparsed.as_mut_ptr().cast(), &mut size)
        == u32::MAX
    {
        return None;
    }
    let pp = preparsed.as_ptr() as *const c_void;
    let mut caps = HidpCaps::default();
    if HidP_GetCaps(pp, &mut caps) != HIDP_STATUS_SUCCESS {
        return None;
    }
    let mut len = caps.input_value_caps;
    let mut values = vec![HidpValueCaps::default(); len as usize];
    if HidP_GetValueCaps(HIDP_INPUT, values.as_mut_ptr(), &mut len, pp) != HIDP_STATUS_SUCCESS {
        return None;
    }
    values.truncate(len as usize);
    let is = |v: &HidpValueCaps, usage: u16| {
        v.usage_page == HID_USAGE_PAGE_GENERIC
            && if v.is_range != 0 {
                (v.usage_min..=v.usage_max).contains(&usage)
            } else {
                v.usage_min == usage
            }
    };
    let scale = |v: &HidpValueCaps| {
        let logical = (v.logical_max - v.logical_min).max(1) as f64;
        let physical = (v.physical_max - v.physical_min) as f64;
        if physical > 0.0 {
            physical / logical
        } else {
            1.0
        }
    };
    let xs: Vec<&HidpValueCaps> = values.iter().filter(|v| is(v, USAGE_X)).collect();
    let y = values.iter().find(|v| is(v, USAGE_Y))?;
    let fingers: Vec<u16> = xs.iter().map(|v| v.link_collection).collect();
    if fingers.is_empty() {
        return None;
    }
    Some(Device {
        x_scale: scale(xs[0]),
        y_scale: scale(y),
        fingers,
        preparsed,
    })
}

unsafe fn read_report(
    device: &Device,
    report: *const u8,
    len: u32,
    contacts: &mut HashMap<u32, Contact>,
    now: Instant,
) {
    let pp = device.preparsed.as_ptr() as *const c_void;
    let value = |page: u16, lc: u16, usage: u16| {
        let mut v = 0u32;
        (HidP_GetUsageValue(HIDP_INPUT, page, lc, usage, &mut v, pp, report, len) == HIDP_STATUS_SUCCESS)
            .then_some(v)
    };
    // In the top-level collection, once per report.
    let scan = value(HID_USAGE_PAGE_DIGITIZER, 0, USAGE_SCAN_TIME);
    for &lc in &device.fingers {
        let (Some(id), Some(x), Some(y)) = (
            value(HID_USAGE_PAGE_DIGITIZER, lc, USAGE_CONTACT_ID),
            value(HID_USAGE_PAGE_GENERIC, lc, USAGE_X),
            value(HID_USAGE_PAGE_GENERIC, lc, USAGE_Y),
        ) else {
            continue;
        };
        let mut usages = [0u16; 16];
        let mut n = usages.len() as u32;
        let tip = HidP_GetUsages(
            HIDP_INPUT,
            HID_USAGE_PAGE_DIGITIZER,
            lc,
            usages.as_mut_ptr(),
            &mut n,
            pp,
            report,
            len,
        ) == HIDP_STATUS_SUCCESS
            && usages[..n as usize].contains(&USAGE_TIP_SWITCH);
        if tip {
            let pos = [x as f64 * device.x_scale, y as f64 * device.y_scale];
            contacts.insert(id, Contact { pos, at: now, scan });
        } else {
            contacts.remove(&id);
        }
    }
}

/// Follows a two-finger gesture: what to tell the widget, if anything. A
/// gesture only starts while `over_widget()` says the pointer is over the
/// visible widget, and then follows the fingers wherever they go. A two-finger
/// scroll (the fingers moving together) is dropped: anything it previewed is
/// sent back to 1, and nothing more until the fingers lift.
fn follow(state: &mut State, over_widget: impl Fn() -> bool) -> Option<Pinch> {
    if state.contacts.len() != 2 {
        let g = state.gesture.take()?;
        return (!g.scroll).then_some(Pinch::End { ratio: g.last });
    }
    let mut fingers = state.contacts.values();
    let (a, b) = (*fingers.next().unwrap(), *fingers.next().unwrap());
    // Only positions from the same frame are compared.
    if a.scan.is_some() && a.scan != b.scan {
        return None;
    }
    let (a, b) = (a.pos, b.pos);
    let distance = (a[0] - b[0]).hypot(a[1] - b[1]);
    let mid = [(a[0] + b[0]) / 2.0, (a[1] + b[1]) / 2.0];
    match &mut state.gesture {
        None => {
            // Only over the visible widget, and not with the fingers
            // already touching (no room to pinch in).
            if distance > 0.0 && over_widget() {
                state.gesture = Some(Gesture {
                    start: distance,
                    mid,
                    last: 1.0,
                    pinching: false,
                    scroll: false,
                });
                return Some(Pinch::Start);
            }
            None
        }
        Some(g) if g.scroll => None,
        Some(g) => {
            let ratio = distance / g.start;
            let change = (distance - g.start).abs();
            let travel = (mid[0] - g.mid[0]).hypot(mid[1] - g.mid[1]);
            // Checked before a pinch can be taken as sure, so a fast scroll
            // whose gap wobbles is still caught.
            if !g.pinching && travel > SCROLL_TRAVEL * g.start && travel > 2.0 * change {
                // A scroll: undo any preview, then ignore it.
                g.scroll = true;
                return Some(Pinch::End { ratio: 1.0 });
            }
            g.pinching |= change > PINCH_SURE * g.start;
            if (ratio - g.last).abs() < MIN_CHANGE {
                return None;
            }
            g.last = ratio;
            Some(Pinch::Move { ratio })
        }
    }
}

fn pointer_over_widget() -> bool {
    let Some(app) = APP.get() else {
        return false;
    };
    let (Some(window), Ok(cursor)) = (app.get_webview_window(WIDGET), app.cursor_position()) else {
        return false;
    };
    let Some(win) = Win::of(&window) else {
        return false;
    };
    let (x, y) = (cursor.x.round() as i32, cursor.y.round() as i32);
    win.is_visible() && win.rect().is_some_and(|rect| rect.contains(x, y))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hid_structs_have_the_windows_layout() {
        assert_eq!(std::mem::size_of::<HidpCaps>(), 64);
        assert_eq!(std::mem::size_of::<HidpValueCaps>(), 72);
        assert_eq!(std::mem::size_of::<RawInputHeader>(), 24);
        assert_eq!(std::mem::size_of::<RawInputDevice>(), 16);
    }

    /// Fingers at `points`, all reported in the same frame.
    fn contacts(points: &[[f64; 2]]) -> HashMap<u32, Contact> {
        let now = Instant::now();
        points
            .iter()
            .enumerate()
            .map(|(i, p)| (i as u32, Contact { pos: *p, at: now, scan: Some(7) }))
            .collect()
    }

    /// Two fingers put down over the widget, `start` apart.
    fn started(start: f64) -> State {
        let mut state = State {
            contacts: contacts(&[[0.0, 0.0], [start, 0.0]]),
            ..State::default()
        };
        assert_eq!(follow(&mut state, || true), Some(Pinch::Start));
        state
    }

    fn at(state: &mut State, a: f64, b: f64) -> Option<Pinch> {
        state.contacts = contacts(&[[a, 0.0], [b, 0.0]]);
        follow(state, || true)
    }

    #[test]
    fn a_pinch_streams_its_ratio_and_ends_where_it_was_let_go() {
        let mut state = started(40.0);
        assert_eq!(at(&mut state, 5.0, 35.0), Some(Pinch::Move { ratio: 0.75 }));
        assert_eq!(at(&mut state, 10.0, 30.0), Some(Pinch::Move { ratio: 0.5 }));
        // Reversing (cancelling) streams too.
        assert_eq!(at(&mut state, 0.0, 38.0), Some(Pinch::Move { ratio: 0.95 }));
        state.contacts = contacts(&[[0.0, 0.0]]);
        assert_eq!(follow(&mut state, || true), Some(Pinch::End { ratio: 0.95 }));
        assert!(state.gesture.is_none());
        // Nothing more until two fingers come down again.
        state.contacts.clear();
        assert_eq!(follow(&mut state, || true), None);
    }

    #[test]
    fn a_two_finger_scroll_is_dropped() {
        let mut state = started(20.0);
        // Both fingers moved down together: same distance apart. Dropped
        // (sent back to 1, in case anything was previewed)...
        state.contacts = contacts(&[[0.0, 30.0], [20.0, 30.0]]);
        assert_eq!(follow(&mut state, || true), Some(Pinch::End { ratio: 1.0 }));
        // ...then ignored, even if the gap changes, until the fingers lift.
        state.contacts = contacts(&[[0.0, 40.0], [10.0, 40.0]]);
        assert_eq!(follow(&mut state, || true), None);
        state.contacts = contacts(&[[0.0, 40.0]]);
        assert_eq!(follow(&mut state, || true), None);
        assert!(state.gesture.is_none());
    }

    #[test]
    fn a_fast_scroll_with_a_wobbling_gap_is_still_a_scroll() {
        // The gap wobbles by 15% while the fingers travel 3x their gap.
        let mut state = started(20.0);
        state.contacts = contacts(&[[0.0, 60.0], [17.0, 60.0]]);
        assert_eq!(follow(&mut state, || true), Some(Pinch::End { ratio: 1.0 }));
    }

    #[test]
    fn a_pinch_that_drifts_a_little_is_still_a_pinch() {
        let mut state = started(40.0);
        // Closed to 70% while the midpoint drifted 4.
        assert_eq!(at(&mut state, 10.0, 38.0), Some(Pinch::Move { ratio: 0.7 }));
        // Now sure it's a pinch: a larger drift later doesn't drop it.
        state.contacts = contacts(&[[10.0, 20.0], [38.0, 20.0]]);
        assert_eq!(follow(&mut state, || true), None); // same gap: no change
        assert!(!state.gesture.as_ref().unwrap().scroll);
    }

    #[test]
    fn fingers_from_different_frames_are_not_compared() {
        let mut state = started(40.0);
        // One finger's latest report is a frame behind the other's.
        state.contacts = contacts(&[[5.0, 0.0], [30.0, 0.0]]);
        state.contacts.get_mut(&1).unwrap().scan = Some(8);
        assert_eq!(follow(&mut state, || true), None);
    }

    #[test]
    fn only_over_the_widget() {
        let mut state = State {
            contacts: contacts(&[[0.0, 0.0], [40.0, 0.0]]),
            ..State::default()
        };
        assert_eq!(follow(&mut state, || false), None);
        assert!(state.gesture.is_none());
    }

    #[test]
    fn pinch_events_carry_their_phase() {
        let json = serde_json::to_value(Pinch::Move { ratio: 0.5 }).unwrap();
        assert_eq!(json, serde_json::json!({ "phase": "move", "ratio": 0.5 }));
        let json = serde_json::to_value(Pinch::Start).unwrap();
        assert_eq!(json, serde_json::json!({ "phase": "start" }));
    }
}
