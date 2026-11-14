//! Window helpers: showing, hiding and positioning. Windows are created at
//! launch (tauri.conf.json) and shown/hidden, never recreated.
//!
//! All positions here are physical pixels on the virtual desktop. Sizes are
//! kept in logical px and converted with the scale factor of the monitor a
//! window is on (or about to be on), so nothing jumps or changes size when it
//! crosses between monitors with different scale factors.

use std::ffi::c_void;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Mutex;
use std::time::Duration;

use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Emitter, Manager, PhysicalPosition, WebviewWindow};
use tauri_plugin_store::StoreExt;

use crate::timer;

const WIDGET: &str = "widget";
const POPUP: &str = "popup";
const MENU: &str = "menu";
const PANEL: &str = "panel";

/// Sent to the menu webview just before it is shown.
const EVENT_MENU_OPEN: &str = "menu://open";
/// Sent to the menu webview on a mouse press outside it: close.
const EVENT_MENU_CLOSE: &str = "menu://close";
/// Sent to the widget after an S / M / L change, for its content crossfade.
const EVENT_WIDGET_RESIZED: &str = "widget://resized";
/// Sent to the widget when it is shown again after being minimised.
const EVENT_WIDGET_SHOWN: &str = "widget://shown";

/// The popup webview reports when its exit animation has finished. If that
/// never arrives, the window is hidden after this long anyway.
const HIDE_FALLBACK: Duration = Duration::from_secs(1);

const HWND_TOPMOST: isize = -1;
const SWP_NOSIZE: u32 = 0x0001;
const SWP_NOMOVE: u32 = 0x0002;
const SWP_NOZORDER: u32 = 0x0004;
const SWP_NOACTIVATE: u32 = 0x0010;
const SWP_FRAMECHANGED: u32 = 0x0020;
const SWP_SHOWWINDOW: u32 = 0x0040;
const SW_HIDE: i32 = 0;
const SW_SHOW: i32 = 5;
const GWL_EXSTYLE: i32 = -20;
const WS_EX_TOOLWINDOW: isize = 0x0000_0080;
const WS_EX_APPWINDOW: isize = 0x0004_0000;

#[link(name = "user32")]
unsafe extern "system" {
    fn GetWindowLongPtrW(hwnd: *mut c_void, index: i32) -> isize;
    fn SetWindowLongPtrW(hwnd: *mut c_void, index: i32, value: isize) -> isize;
    fn ShowWindow(hwnd: *mut c_void, cmd: i32) -> i32;
    fn IsWindowVisible(hwnd: *mut c_void) -> i32;
    fn GetWindowRect(hwnd: *mut c_void, rect: *mut WinRect) -> i32;
    fn GetCursorPos(point: *mut WinPoint) -> i32;
    fn GetAsyncKeyState(key: i32) -> i16;
    fn SetWindowPos(
        hwnd: *mut c_void,
        insert_after: *mut c_void,
        x: i32,
        y: i32,
        cx: i32,
        cy: i32,
        flags: u32,
    ) -> i32;
}

#[repr(C)]
#[derive(Default)]
struct WinRect {
    left: i32,
    top: i32,
    right: i32,
    bottom: i32,
}

#[repr(C)]
#[derive(Default)]
struct WinPoint {
    x: i32,
    y: i32,
}

/// UI state that lives outside the timer.
pub struct UiState {
    /// The widget's housing width in logical px.
    widget_width: Mutex<f64>,
    /// While an edge or corner is held for resizing.
    grip: Mutex<Option<Grip>>,
    menu_size: Mutex<Option<MenuSize>>,
    /// Whether the panel has been placed (it is centred the first time only).
    panel_placed: Mutex<bool>,
    /// The element the tooltip is for (screen px), while one is wanted.
    tip_anchor: Mutex<Option<(Rect, bool)>>,
}

impl Default for UiState {
    fn default() -> Self {
        Self {
            widget_width: Mutex::new(DEFAULT_WIDTH),
            grip: Mutex::new(None),
            menu_size: Mutex::new(None),
            panel_placed: Mutex::new(false),
            tip_anchor: Mutex::new(None),
        }
    }
}

/// A rectangle in physical pixels.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Rect {
    x: i32,
    y: i32,
    w: i32,
    h: i32,
}

impl Rect {
    fn right(&self) -> i32 {
        self.x + self.w
    }

    fn bottom(&self) -> i32 {
        self.y + self.h
    }

    fn contains(&self, x: i32, y: i32) -> bool {
        x >= self.x && x < self.right() && y >= self.y && y < self.bottom()
    }

    fn overlap(&self, other: &Rect) -> i64 {
        let w = (self.right().min(other.right()) - self.x.max(other.x)).max(0) as i64;
        let h = (self.bottom().min(other.bottom()) - self.y.max(other.y)).max(0) as i64;
        w * h
    }

    /// Squared distance from a point to the rectangle (0 inside it).
    fn distance2(&self, x: i32, y: i32) -> i64 {
        let dx = (self.x - x).max(x - self.right()).max(0) as i64;
        let dy = (self.y - y).max(y - self.bottom()).max(0) as i64;
        dx * dx + dy * dy
    }

    fn of_monitor(monitor: &tauri::Monitor) -> Self {
        let (p, s) = (monitor.position(), monitor.size());
        Rect {
            x: p.x,
            y: p.y,
            w: s.width as i32,
            h: s.height as i32,
        }
    }

    fn of_work_area(monitor: &tauri::Monitor) -> Self {
        let area = monitor.work_area();
        Rect {
            x: area.position.x,
            y: area.position.y,
            w: area.size.width as i32,
            h: area.size.height as i32,
        }
    }
}

/// A connected monitor.
#[derive(Clone, Copy, Debug)]
struct Screen {
    bounds: Rect,
    area: Rect,
    scale: f64,
}

impl Screen {
    fn of(monitor: &tauri::Monitor) -> Self {
        Screen {
            bounds: Rect::of_monitor(monitor),
            area: Rect::of_work_area(monitor),
            scale: monitor.scale_factor(),
        }
    }
}

fn screens(app: &AppHandle) -> Vec<Screen> {
    app.available_monitors()
        .map(|ms| ms.iter().map(Screen::of).collect())
        .unwrap_or_default()
}

/// The screen a window rect is on: the one it overlaps most (the same rule
/// Windows uses to pick a window's scale factor), else the nearest one.
fn screen_for(screens: &[Screen], rect: Rect) -> Option<Screen> {
    let (cx, cy) = (rect.x + rect.w / 2, rect.y + rect.h / 2);
    screens
        .iter()
        .filter(|s| s.bounds.overlap(&rect) > 0)
        .max_by_key(|s| s.bounds.overlap(&rect))
        .or_else(|| screens.iter().min_by_key(|s| s.bounds.distance2(cx, cy)))
        .copied()
}

/// Moves `(x, y)` so a `w` x `h` box at it lies inside `area`.
fn clamp(x: i32, y: i32, w: i32, h: i32, area: Rect) -> (i32, i32) {
    (
        x.min(area.right() - w).max(area.x),
        y.min(area.bottom() - h).max(area.y),
    )
}

/// Moves and resizes a window in one step, without activating it.
fn set_rect(window: &WebviewWindow, rect: Rect, flags: u32) {
    if let Ok(hwnd) = window.hwnd() {
        unsafe {
            SetWindowPos(
                hwnd.0 as *mut c_void,
                std::ptr::null_mut(),
                rect.x,
                rect.y,
                rect.w,
                rect.h,
                SWP_NOZORDER | SWP_NOACTIVATE | flags,
            );
        }
    }
}

/// Makes a window a tool window, which keeps it out of Alt+Tab (skipping the
/// taskbar alone doesn't). tao rewrites the extended style whenever it changes
/// a window's flags (showing or hiding it through Tauri, for one), so windows
/// shown through Tauri need this again after each show.
fn make_tool_window(window: &WebviewWindow) {
    let Ok(hwnd) = window.hwnd() else {
        return;
    };
    let hwnd = hwnd.0 as *mut c_void;
    unsafe {
        let ex = GetWindowLongPtrW(hwnd, GWL_EXSTYLE);
        let want = (ex & !WS_EX_APPWINDOW) | WS_EX_TOOLWINDOW;
        if want != ex {
            SetWindowLongPtrW(hwnd, GWL_EXSTYLE, want);
            SetWindowPos(
                hwnd,
                std::ptr::null_mut(),
                0,
                0,
                0,
                0,
                SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE | SWP_FRAMECHANGED,
            );
        }
    }
}

/// At launch: the widget, popup and menu never appear in the taskbar or
/// Alt+Tab. (The panel is a normal window: it is in both.)
pub fn hide_from_alt_tab(app: &AppHandle) {
    for label in [WIDGET, POPUP, MENU, OVERLAY, TIP] {
        if let Some(window) = app.get_webview_window(label) {
            make_tool_window(&window);
        }
    }
}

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

// ---------------------------------------------------------------------------
// Break popup
// ---------------------------------------------------------------------------

/// Shows the break popup centred in the work area of the monitor under the
/// cursor, without activating it: keyboard focus stays where it was.
pub fn show_popup(app: &AppHandle) {
    let handle = app.clone();
    let _ = app.run_on_main_thread(move || {
        let Some(window) = handle.get_webview_window(POPUP) else {
            return;
        };
        let Ok(hwnd) = window.hwnd() else {
            return;
        };
        // If the monitor can't be worked out, show it where it already is.
        let ((x, y, w, h), placement) = match popup_rect(&handle, &window) {
            Some(rect) => (rect, 0),
            None => ((0, 0, 0, 0), SWP_NOMOVE | SWP_NOSIZE),
        };
        // The dim (if on) first, so the popup lands above it.
        show_overlay(&handle);
        // Tauri's `show()` activates the window, so this goes to Win32 directly.
        unsafe {
            SetWindowPos(
                hwnd.0 as *mut c_void,
                HWND_TOPMOST as *mut c_void,
                x,
                y,
                w,
                h,
                placement | SWP_NOACTIVATE | SWP_SHOWWINDOW,
            );
        }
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

/// Physical `(x, y, width, height)` for the popup on the monitor under the cursor.
fn popup_rect(app: &AppHandle, _window: &WebviewWindow) -> Option<(i32, i32, i32, i32)> {
    let cursor = app.cursor_position().ok()?;
    let monitor = app.monitor_from_point(cursor.x, cursor.y).ok()??;
    let (w, h) = popup_size(widget_width(app), monitor.scale_factor());
    let area = Rect::of_work_area(&monitor);
    let (x, y) = centred((area.x, area.y), (area.w, area.h), (w, h));
    Some((x, y, w, h))
}

/// Top-left corner that centres `size` inside the area at `origin`.
fn centred(origin: (i32, i32), area: (i32, i32), size: (i32, i32)) -> (i32, i32) {
    (
        origin.0 + (area.0 - size.0) / 2,
        origin.1 + (area.1 - size.1) / 2,
    )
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
            if let Some(Ok(hwnd)) = handle.get_webview_window(label).map(|w| w.hwnd()) {
                unsafe {
                    ShowWindow(hwnd.0 as *mut c_void, SW_HIDE);
                }
            }
        }
    });
}

// ---------------------------------------------------------------------------
// The layer behind the popup: screen dim, click outside (both optional)
// ---------------------------------------------------------------------------

const OVERLAY: &str = "overlay";
const KEY_DIM_SCREEN: &str = "dimScreen";
const KEY_CLICK_OUTSIDE: &str = "clickOutside";
const WS_EX_TRANSPARENT: isize = 0x0000_0020;
const WS_EX_LAYERED: isize = 0x0008_0000;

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
    let ex = (ex & !WS_EX_APPWINDOW) | WS_EX_TOOLWINDOW;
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
    if let Ok(hwnd) = window.hwnd() {
        unsafe {
            let hwnd = hwnd.0 as *mut c_void;
            let ex = GetWindowLongPtrW(hwnd, GWL_EXSTYLE);
            SetWindowLongPtrW(hwnd, GWL_EXSTYLE, overlay_ex_style(ex, catch_clicks));
            SetWindowPos(
                hwnd,
                HWND_TOPMOST as *mut c_void,
                all.x,
                all.y,
                all.w,
                all.h,
                SWP_NOACTIVATE | SWP_SHOWWINDOW | SWP_FRAMECHANGED,
            );
        }
    }
}

// ---------------------------------------------------------------------------
// Widget: size, dragging, edge snap, persistence
// ---------------------------------------------------------------------------

/// Housing width limits and default, in logical px.
const MIN_WIDTH: f64 = 140.0;
const MAX_WIDTH: f64 = 320.0;
const DEFAULT_WIDTH: f64 = 220.0;
/// Housing width change per Ctrl+scroll notch.
// SPEC-GAP: the spec doesn't give a step; 10 px is 18 notches end to end.
const SCROLL_STEP: f64 = 10.0;

const STORE_FILE: &str = "settings.json";
const STORE_KEY: &str = "widget";

/// What is saved: the window's top-left (physical) and the housing width.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
struct SavedWidget {
    x: i32,
    y: i32,
    width: f64,
}

#[derive(Clone, Copy, Debug, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum WidgetSize {
    S,
    M,
    L,
}

impl WidgetSize {
    fn width(self) -> f64 {
        match self {
            WidgetSize::S => 160.0,
            WidgetSize::M => 220.0,
            WidgetSize::L => 300.0,
        }
    }
}

/// The window at size M (logical px): a 220 x 136 housing plus 24 px of
/// shadow padding on every side, as in tauri.conf.json.
const WINDOW_M: (f64, f64) = (268.0, 184.0);
/// Compact (no key row): a 220 x 92 housing, the same padding.
const WINDOW_COMPACT_M: (f64, f64) = (268.0, 140.0);

/// Whether the widget is compact (the clock face only). Set at launch from
/// the store and by `set_widget_compact`.
static COMPACT: AtomicBool = AtomicBool::new(false);
const KEY_COMPACT: &str = "compactClock";

/// The window at size M for the current layout.
fn window_m() -> (f64, f64) {
    window_m_for(COMPACT.load(Ordering::Relaxed))
}

fn window_m_for(compact: bool) -> (f64, f64) {
    if compact {
        WINDOW_COMPACT_M
    } else {
        WINDOW_M
    }
}

/// Window size (physical) for a housing width: the housing plus its shadow
/// padding, which scales with it. The aspect ratio is locked.
fn window_size(width: f64, scale: f64) -> (i32, i32) {
    let m = window_m();
    (
        (width * m.0 / 220.0 * scale).round() as i32,
        (width * m.1 / 220.0 * scale).round() as i32,
    )
}

/// Housing width for a window dragged out to `w` x `h` (physical), keeping
/// the aspect ratio: the drag is projected onto the window's diagonal.
fn width_for_window(w: i32, h: i32, scale: f64) -> f64 {
    let m = window_m();
    let aspect = m.0 / m.1;
    let along = (w as f64 * aspect + h as f64) / (aspect * aspect + 1.0);
    let window_w = along * aspect / scale;
    (window_w * 220.0 / m.0).clamp(MIN_WIDTH, MAX_WIDTH)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Edge {
    Left,
    Right,
    Top,
    Bottom,
}

/// Moves a window to the nearest edge of `area`, keeping it inside. The
/// window's transparent shadow padding is what touches the edge.
fn snap_to_edge(win: Rect, area: Rect) -> (i32, i32) {
    let gaps = [
        (win.x - area.x, Edge::Left),
        (area.right() - win.right(), Edge::Right),
        (win.y - area.y, Edge::Top),
        (area.bottom() - win.bottom(), Edge::Bottom),
    ];
    let edge = gaps.iter().min_by_key(|(gap, _)| *gap).unwrap().1;
    let (x, y) = match edge {
        Edge::Left => (area.x, win.y),
        Edge::Right => (area.right() - win.w, win.y),
        Edge::Top => (win.x, area.y),
        Edge::Bottom => (win.x, area.bottom() - win.h),
    };
    clamp(x, y, win.w, win.h, area)
}

/// The widget's rect with its top-left at `(x, y)`, sized for the screen it
/// would mostly be on.
fn widget_rect(
    screens: &[Screen],
    x: i32,
    y: i32,
    width: f64,
    scale_hint: f64,
) -> (Rect, Option<Screen>) {
    let (w, h) = window_size(width, scale_hint);
    let screen = screen_for(screens, Rect { x, y, w, h });
    let scale = screen.map_or(scale_hint, |s| s.scale);
    let (w, h) = window_size(width, scale);
    (Rect { x, y, w, h }, screen)
}

/// Where the widget goes on launch: where it was saved, if the middle of
/// that spot is on a connected monitor (nudged inside the work area, in case
/// the taskbar moved); otherwise the default corner, bottom-right of the
/// primary monitor's work area.
fn restore_rect(
    saved: Option<SavedWidget>,
    width: f64,
    screens: &[Screen],
    primary: Screen,
) -> Rect {
    if let Some(saved) = saved {
        for screen in screens {
            let (w, h) = window_size(width, screen.scale);
            if screen.bounds.contains(saved.x + w / 2, saved.y + h / 2) {
                let (x, y) = clamp(saved.x, saved.y, w, h, screen.area);
                return Rect { x, y, w, h };
            }
        }
    }
    let (w, h) = window_size(width, primary.scale);
    Rect {
        x: primary.area.right() - w,
        y: primary.area.bottom() - h,
        w,
        h,
    }
}

fn widget(app: &AppHandle) -> Option<WebviewWindow> {
    app.get_webview_window(WIDGET)
}

fn widget_width(app: &AppHandle) -> f64 {
    *app.state::<UiState>().widget_width.lock().unwrap()
}

fn current_rect(window: &WebviewWindow) -> Option<Rect> {
    let pos = window.outer_position().ok()?;
    let size = window.outer_size().ok()?;
    Some(Rect {
        x: pos.x,
        y: pos.y,
        w: size.width as i32,
        h: size.height as i32,
    })
}

/// Places and shows the widget at launch (it starts hidden, so it never
/// flashes at the wrong spot). Shown without taking focus.
pub fn restore_widget(app: &AppHandle) {
    let Some(window) = widget(app) else {
        return;
    };
    let store = app.store(STORE_FILE).ok();
    let saved: Option<SavedWidget> = store
        .as_ref()
        .and_then(|store| store.get(STORE_KEY))
        .and_then(|value| serde_json::from_value(value).ok());
    let compact = store
        .as_ref()
        .and_then(|store| store.get(KEY_COMPACT))
        .and_then(|value| value.as_bool())
        .unwrap_or(false);
    COMPACT.store(compact, Ordering::Relaxed);
    let width = saved.map_or(DEFAULT_WIDTH, |s| s.width.clamp(MIN_WIDTH, MAX_WIDTH));
    *app.state::<UiState>().widget_width.lock().unwrap() = width;

    let screens = screens(app);
    let primary = app
        .primary_monitor()
        .ok()
        .flatten()
        .map(|m| Screen::of(&m))
        .or_else(|| screens.first().copied());
    let Some(primary) = primary else {
        let _ = window.show();
        return;
    };
    let rect = restore_rect(saved, width, &screens, primary);
    set_rect(&window, rect, SWP_SHOWWINDOW);
}

/// Saves the widget's position and size. Called once it has settled.
fn persist(app: &AppHandle) {
    let (Some(window), Ok(store)) = (widget(app), app.store(STORE_FILE)) else {
        return;
    };
    let Some(rect) = current_rect(&window) else {
        return;
    };
    let saved = SavedWidget {
        x: rect.x,
        y: rect.y,
        width: widget_width(app),
    };
    if let Ok(value) = serde_json::to_value(saved) {
        store.set(STORE_KEY, value);
        let _ = store.save();
    }
}

/// The widget has come to rest after a drag, glide, snap or resize.
#[tauri::command]
pub fn widget_settled(app: AppHandle) {
    persist(&app);
}

/// One drag frame: puts the widget under the cursor, holding it at the same
/// relative point (`fx`, `fy`: 0..1 across the window) it was picked up by.
/// Returns the window's new top-left.
#[tauri::command]
pub fn drag_widget(app: AppHandle, fx: f64, fy: f64) -> Option<(i32, i32)> {
    let window = widget(&app)?;
    let cursor = app.cursor_position().ok()?;
    let width = widget_width(&app);
    let screens = screens(&app);
    let at = |scale: f64| {
        let (w, h) = window_size(width, scale);
        let x = cursor.x.round() as i32 - (fx * w as f64).round() as i32;
        let y = cursor.y.round() as i32 - (fy * h as f64).round() as i32;
        Rect { x, y, w, h }
    };
    // Size it for the screen it will mostly be on; that can change the size,
    // which moves the corner, so place it once more at that scale.
    let first = at(window.scale_factor().ok()?);
    let scale = screen_for(&screens, first).map_or(1.0, |s| s.scale);
    let rect = at(scale);
    set_rect(&window, rect, 0);
    Some((rect.x, rect.y))
}

/// One glide or snap frame: moves the widget's top-left to `(x, y)`.
#[tauri::command]
pub fn move_widget(app: AppHandle, x: i32, y: i32) -> Option<(i32, i32)> {
    let window = widget(&app)?;
    let (rect, _) = widget_rect(
        &screens(&app),
        x,
        y,
        widget_width(&app),
        window.scale_factor().ok()?,
    );
    set_rect(&window, rect, 0);
    Some((rect.x, rect.y))
}

/// Where the widget springs to from where it is now: the nearest edge of the
/// work area of the monitor it ended up on (or the nearest monitor, if it was
/// flung off every screen). Returns `(from, to)` top-left corners.
#[tauri::command]
pub fn snap_target(app: AppHandle) -> Option<((i32, i32), (i32, i32))> {
    let window = widget(&app)?;
    let now = current_rect(&window)?;
    let screens = screens(&app);
    let (rect, screen) = widget_rect(
        &screens,
        now.x,
        now.y,
        widget_width(&app),
        window.scale_factor().ok()?,
    );
    let to = snap_to_edge(rect, screen?.area);
    Some(((now.x, now.y), to))
}

/// An edge or corner of the widget that can be dragged to resize it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Handle {
    N,
    S,
    E,
    W,
    Ne,
    Nw,
    Se,
    Sw,
}

impl Handle {
    /// Which sides move: x is -1 (left), 0 (neither) or 1 (right); y is -1
    /// (top), 0 or 1 (bottom).
    fn sides(self) -> (i32, i32) {
        match self {
            Handle::N => (0, -1),
            Handle::S => (0, 1),
            Handle::E => (1, 0),
            Handle::W => (-1, 0),
            Handle::Ne => (1, -1),
            Handle::Nw => (-1, -1),
            Handle::Se => (1, 1),
            Handle::Sw => (-1, 1),
        }
    }
}

/// A resize in progress: which handle, the window when it was picked up, and
/// the cursor's offset from the moving edge(s) at that moment.
#[derive(Clone, Copy, Debug)]
struct Grip {
    handle: Handle,
    start: Rect,
    offset: (i32, i32),
}

/// The moving edges' positions for the cursor where it was picked up.
fn grip_at(handle: Handle, start: Rect, cursor: (i32, i32)) -> Grip {
    let (sx, sy) = handle.sides();
    let edge_x = if sx > 0 { start.right() } else { start.x };
    let edge_y = if sy > 0 { start.bottom() } else { start.y };
    Grip {
        handle,
        start,
        offset: (edge_x - cursor.0, edge_y - cursor.1),
    }
}

/// The widget's rect and housing width with `grip`'s edges dragged to follow
/// `cursor`. The aspect ratio stays locked and the opposite edge (or corner)
/// stays put; dragging one edge keeps the widget centred along that edge.
fn resize_from(grip: Grip, cursor: (i32, i32), scale: f64) -> (Rect, f64) {
    let (sx, sy) = grip.handle.sides();
    let s = grip.start;
    let (ex, ey) = (cursor.0 + grip.offset.0, cursor.1 + grip.offset.1);
    let w = match sx {
        1 => ex - s.x,
        -1 => s.right() - ex,
        _ => 0,
    };
    let h = match sy {
        1 => ey - s.y,
        -1 => s.bottom() - ey,
        _ => 0,
    };
    let width = match (sx, sy) {
        (0, _) => h as f64 / scale * 220.0 / window_m().1,
        (_, 0) => w as f64 / scale * 220.0 / window_m().0,
        _ => width_for_window(w, h, scale),
    }
    .clamp(MIN_WIDTH, MAX_WIDTH);
    let (nw, nh) = window_size(width, scale);
    let x = match sx {
        1 => s.x,
        -1 => s.right() - nw,
        _ => s.x + (s.w - nw) / 2,
    };
    let y = match sy {
        1 => s.y,
        -1 => s.bottom() - nh,
        _ => s.y + (s.h - nh) / 2,
    };
    (Rect { x, y, w: nw, h: nh }, width)
}

/// Resizing by an edge or corner. Called with `handle` when it is picked up,
/// then once per frame (without it) while it is held. Returns the housing
/// width.
#[tauri::command]
pub fn grip_resize(app: AppHandle, handle: Option<Handle>) -> Option<f64> {
    let window = widget(&app)?;
    let cursor = app.cursor_position().ok()?;
    let cursor = (cursor.x.round() as i32, cursor.y.round() as i32);
    let state = app.state::<UiState>();
    let mut grip = state.grip.lock().unwrap();
    if let Some(handle) = handle {
        *grip = Some(grip_at(handle, current_rect(&window)?, cursor));
        return Some(widget_width(&app));
    }
    let (rect, width) = resize_from((*grip)?, cursor, window.scale_factor().ok()?);
    *state.widget_width.lock().unwrap() = width;
    set_rect(&window, rect, 0);
    Some(width)
}

/// Resizes the widget around its centre, then keeps it on the edge it was on
/// (and inside the work area).
// SPEC-GAP: the spec doesn't say which point stays put for S / M / L or
// Ctrl+scroll. The centre does, then the widget re-snaps to its nearest edge.
fn resize_in_place(app: &AppHandle, width: f64) {
    let Some(window) = widget(app) else {
        return;
    };
    let (Some(old), Ok(scale)) = (current_rect(&window), window.scale_factor()) else {
        return;
    };
    let width = width.clamp(MIN_WIDTH, MAX_WIDTH);
    *app.state::<UiState>().widget_width.lock().unwrap() = width;
    let (w, h) = window_size(width, scale);
    let rect = Rect {
        x: old.x + (old.w - w) / 2,
        y: old.y + (old.h - h) / 2,
        w,
        h,
    };
    let (x, y) = match screen_for(&screens(app), rect) {
        Some(screen) => snap_to_edge(rect, screen.area),
        None => (rect.x, rect.y),
    };
    set_rect(&window, Rect { x, y, w, h }, 0);
}

/// Size S / M / L from the menu: applied instantly, and saved.
#[tauri::command]
pub fn set_widget_size(app: AppHandle, size: WidgetSize) {
    resize_in_place(&app, size.width());
    let _ = app.emit_to(WIDGET, EVENT_WIDGET_RESIZED, ());
    persist(&app);
}

/// Compact (clock face only, no key row) on or off, from the menu: the window
/// changes height around its centre, at once. The widget webview follows the
/// `compactClock` setting itself, which the menu saves.
// SPEC-GAP: the spec has no compact widget; added at the user's request.
#[tauri::command]
pub fn set_widget_compact(app: AppHandle, compact: bool) {
    COMPACT.store(compact, Ordering::Relaxed);
    // The widget animates the housing itself (no crossfade). The edge it is
    // docked to stays put, so the housing doesn't jump as the window changes
    // height: the webview lines the housing up with the same edge.
    if let Some(window) = widget(&app) {
        let (Some(old), Ok(scale)) = (current_rect(&window), window.scale_factor()) else {
            return;
        };
        let screen = screen_for(&screens(&app), old);
        let (w, h) = window_size(widget_width(&app), scale);
        let rect = anchored_resize(old, w, h, screen.map(|s| s.area));
        set_rect(&window, rect, 0);
    }
    persist(&app);
}

/// Which edge of its screen's work area the widget is docked to, vertically:
/// "top", "bottom", or "center" (neither: a left or right edge, or loose).
fn vertical_anchor(rect: Rect, area: Option<Rect>) -> &'static str {
    const NEAR: i32 = 2;
    match area {
        Some(a) if (a.bottom() - rect.bottom()).abs() <= NEAR => "bottom",
        Some(a) if (rect.y - a.y).abs() <= NEAR => "top",
        _ => "center",
    }
}

/// `old` resized to `w` x `h`, keeping its docked edge (or its centre) in
/// place, and inside the work area.
fn anchored_resize(old: Rect, w: i32, h: i32, area: Option<Rect>) -> Rect {
    let x = old.x + (old.w - w) / 2;
    let y = match vertical_anchor(old, area) {
        "bottom" => old.bottom() - h,
        "top" => old.y,
        _ => old.y + (old.h - h) / 2,
    };
    let (x, y) = area.map_or((x, y), |a| clamp(x, y, w, h, a));
    Rect { x, y, w, h }
}

/// The widget's vertical anchor, so its webview can line the housing up with
/// the docked edge while it animates a change of height.
#[tauri::command]
pub fn widget_anchor(app: AppHandle) -> &'static str {
    let Some(rect) = widget(&app).and_then(|w| current_rect(&w)) else {
        return "center";
    };
    let area = screen_for(&screens(&app), rect).map(|s| s.area);
    vertical_anchor(rect, area)
}

/// The widget is minimised (hidden; the timer, tray and popup carry on).
static WIDGET_HIDDEN: AtomicBool = AtomicBool::new(false);

/// Minimise into the tray: the window flies to the tray icon, accelerating,
/// while the webview shrinks and fades the housing (as long, same easing);
/// then it hides and goes back to its place, ready for Show clock, which
/// flies it back out. Without a tray position: it just hides.
const FLY: Duration = Duration::from_millis(300);
const FLY_FRAMES: u32 = 24;

/// Where the tray icon is (its centre, physical px).
fn tray_centre(app: &AppHandle) -> Option<(i32, i32)> {
    let rect = app.tray_by_id("main")?.rect().ok().flatten();
    #[cfg(debug_assertions)]
    if rect.is_none() {
        eprintln!("[fly] no tray icon position; minimising without the flight");
    }
    let rect = rect?;
    let scale = app.primary_monitor().ok()??.scale_factor();
    let pos = rect.position.to_physical::<i32>(scale);
    let size = rect.size.to_physical::<i32>(scale);
    Some((pos.x + size.width / 2, pos.y + size.height / 2))
}

/// The window's top-left at `t` (0..1) of the way from `from` toward having
/// its centre on `to`.
fn fly_point(from: Rect, to: (i32, i32), t: f64) -> (i32, i32) {
    let end = (to.0 - from.w / 2, to.1 - from.h / 2);
    (
        from.x + ((end.0 - from.x) as f64 * t).round() as i32,
        from.y + ((end.1 - from.y) as f64 * t).round() as i32,
    )
}

/// Moves the widget along the fly path; `out` reverses it (tray -> place).
fn fly(window: &WebviewWindow, home: Rect, tray: (i32, i32), out: bool) {
    let frame = FLY / FLY_FRAMES;
    for i in 1..=FLY_FRAMES {
        let t = i as f64 / FLY_FRAMES as f64;
        // In: accelerating into the tray. Out: decelerating into place.
        let k = if out { 1.0 - (1.0 - t).powi(3) } else { t * t * t };
        let along = if out { 1.0 - k } else { k };
        let (x, y) = fly_point(home, tray, along);
        set_rect(window, Rect { x, y, ..home }, SWP_NOSIZE);
        std::thread::sleep(frame);
    }
}

/// Menu > Minimise (via the widget, which animates the housing alongside):
/// fly into the tray, then hide.
#[tauri::command]
pub fn minimise_to_tray(app: AppHandle, animate: bool) {
    WIDGET_HIDDEN.store(true, Ordering::Relaxed);
    std::thread::spawn(move || {
        let Some(window) = widget(&app) else {
            return;
        };
        let home = current_rect(&window);
        if let (true, Some(home), Some(tray)) = (animate, home, tray_centre(&app)) {
            fly(&window, home, tray, false);
            hide(&window);
            set_rect(&window, home, SWP_NOSIZE);
        } else {
            hide(&window);
        }
    });
}

/// Minimise (hide) or show the widget, from the menu. Brought back from the
/// tray icon's menu, the only way to reach the menu while it is hidden.
// SPEC-GAP: the spec has no minimise; added at the user's request. It isn't
// saved: the widget always shows at launch.
#[tauri::command]
pub fn set_widget_hidden(app: AppHandle, hidden: bool, animate: Option<bool>) {
    let Some(window) = widget(&app) else {
        return;
    };
    WIDGET_HIDDEN.store(hidden, Ordering::Relaxed);
    if hidden {
        hide(&window);
        return;
    }
    // Shown as at launch: on top, without taking focus, where it was. Tauri's
    // hide rewrote the extended style, so out of Alt+Tab again first. With
    // `animate`, it flies out of the tray icon to its place (the webview grows
    // the housing alongside).
    std::thread::spawn(move || {
        let home = current_rect(&window);
        let tray = tray_centre(&app).filter(|_| animate.unwrap_or(false));
        if let (Some(home), Some(tray)) = (home, tray) {
            let (x, y) = fly_point(home, tray, 1.0);
            set_rect(&window, Rect { x, y, ..home }, SWP_NOSIZE);
        }
        make_tool_window(&window);
        let _ = app.emit_to(WIDGET, EVENT_WIDGET_SHOWN, ());
        if let Ok(hwnd) = window.hwnd() {
            unsafe {
                SetWindowPos(
                    hwnd.0 as *mut c_void,
                    HWND_TOPMOST as *mut c_void,
                    0,
                    0,
                    0,
                    0,
                    SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_SHOWWINDOW,
                );
            }
        }
        if let (Some(home), Some(tray)) = (home, tray) {
            fly(&window, home, tray, true);
            set_rect(&window, home, SWP_NOSIZE);
        }
    });
}

/// Ctrl+scroll: `steps` notches bigger (positive) or smaller. The widget
/// saves once the scrolling stops (`widget_settled`).
#[tauri::command]
pub fn scale_widget(app: AppHandle, steps: i32) {
    let width = widget_width(&app) + steps as f64 * SCROLL_STEP;
    resize_in_place(&app, width);
}

/// Puts the widget in the default corner: bottom-right of the primary
/// monitor's work area.
#[tauri::command]
pub fn reset_widget_position(app: AppHandle) {
    let (Some(window), Ok(Some(monitor))) = (widget(&app), app.primary_monitor()) else {
        return;
    };
    let (w, h) = window_size(widget_width(&app), monitor.scale_factor());
    let area = Rect::of_work_area(&monitor);
    set_rect(
        &window,
        Rect {
            x: area.right() - w,
            y: area.bottom() - h,
            w,
            h,
        },
        0,
    );
    persist(&app);
}

// ---------------------------------------------------------------------------
// Context menu
// ---------------------------------------------------------------------------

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
    /// Housing width in logical px, so the menu can tick S / M / L.
    widget_width: f64,
    /// The widget is minimised: the menu offers "Show clock".
    widget_hidden: bool,
}

/// The menu's size as its webview measured it, in logical px. Logical rather
/// than physical so it stays right if the menu is next shown on a monitor
/// with a different scale factor.
#[derive(Clone, Copy, Debug)]
struct MenuSize {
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

        set_rect(
            &window,
            Rect {
                x: x - margin,
                y: y - margin,
                w: w + 2 * margin,
                h: h + 2 * margin,
            },
            0,
        );
        let widget_width = widget_width(&handle);
        let _ = window.emit_to(
            MENU,
            EVENT_MENU_OPEN,
            MenuOpen {
                opening,
                widget_width,
                widget_hidden: WIDGET_HIDDEN.load(Ordering::Relaxed),
            },
        );
        // Shown through Win32 (as the popup is) rather than Tauri's `show()`,
        // which rewrites the extended style a moment later and would put the
        // menu back in Alt+Tab. It still takes focus, for its keyboard and to
        // close when it loses it.
        make_tool_window(&window);
        if let Ok(hwnd) = window.hwnd() {
            unsafe {
                ShowWindow(hwnd.0 as *mut c_void, SW_SHOW);
                // To the top of the always-on-top windows, above the widget.
                // Showing alone doesn't change the z-order, and focus (which
                // would) is often refused.
                SetWindowPos(
                    hwnd.0 as *mut c_void,
                    HWND_TOPMOST as *mut c_void,
                    0,
                    0,
                    0,
                    0,
                    SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
                );
            }
            watch_outside_clicks(&handle, hwnd.0 as isize, margin);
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
fn watch_outside_clicks(app: &AppHandle, hwnd: isize, margin: i32) {
    let generation = MENU_WATCH.fetch_add(1, Ordering::SeqCst) + 1;
    let app = app.clone();
    std::thread::spawn(move || {
        const BUTTONS: [i32; 3] = [0x01, 0x02, 0x04]; // left, right, middle
        let down = || BUTTONS.map(|b| unsafe { GetAsyncKeyState(b) } < 0);
        // Buttons already down (the right-click that opened it) don't count.
        let mut before = down();
        loop {
            std::thread::sleep(MENU_WATCH_POLL);
            let hwnd = hwnd as *mut c_void;
            if MENU_WATCH.load(Ordering::SeqCst) != generation
                || unsafe { IsWindowVisible(hwnd) } == 0
            {
                return;
            }
            let now = down();
            let pressed = now.iter().zip(before).any(|(&n, b)| n && !b);
            before = now;
            if !pressed {
                continue;
            }
            let (mut rect, mut point) = (WinRect::default(), WinPoint::default());
            let inside = unsafe {
                GetWindowRect(hwnd, &mut rect) != 0
                    && GetCursorPos(&mut point) != 0
                    && point.x >= rect.left + margin
                    && point.x < rect.right - margin
                    && point.y >= rect.top + margin
                    && point.y < rect.bottom - margin
            };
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
        hide(&window);
    }
}

/// Hides a window whether it was shown through Win32 (widget, popup, menu)
/// or Tauri (panel): Tauri's `hide()` does nothing for a window it thinks is
/// already hidden.
pub fn hide(window: &WebviewWindow) {
    let _ = window.hide();
    if let Ok(hwnd) = window.hwnd() {
        unsafe {
            ShowWindow(hwnd.0 as *mut c_void, SW_HIDE);
        }
    }
}

// ---------------------------------------------------------------------------
// Tooltip: its own window, so a tip can reach outside the window it is for
// ---------------------------------------------------------------------------

const TIP: &str = "tip";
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
/// window.
#[tauri::command]
/// With `prefer_below`, the tip goes below the anchor unless there's no room
/// (the anchor is then a container the tip must stay clear of).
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
    let hwnd = window.hwnd().ok()?;
    unsafe {
        SetWindowPos(
            hwnd.0 as *mut c_void,
            HWND_TOPMOST as *mut c_void,
            rect.x,
            rect.y,
            rect.w,
            rect.h,
            SWP_NOACTIVATE | SWP_SHOWWINDOW,
        );
    }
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
        if let Ok(hwnd) = window.hwnd() {
            unsafe {
                ShowWindow(hwnd.0 as *mut c_void, SW_HIDE);
            }
        }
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

// ---------------------------------------------------------------------------
// Control panel
// ---------------------------------------------------------------------------

/// Sent to the panel webview just before it is shown.
const EVENT_PANEL_OPEN: &str = "panel://open";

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
            if let Some(monitor) = monitor {
                if let Some(size) = size_on(&window, &monitor) {
                    let area = Rect::of_work_area(&monitor);
                    let (x, y) = centred((area.x, area.y), (area.w, area.h), size);
                    let _ = window.set_position(PhysicalPosition::new(x, y));
                    *placed = true;
                }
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

    const MONITOR: Rect = Rect {
        x: 0,
        y: 0,
        w: 1920,
        h: 1080,
    };
    const MENU_W: i32 = 220;
    const MENU_H: i32 = 400;

    fn inside(x: i32, y: i32, area: Rect) -> bool {
        x >= area.x && y >= area.y && x + MENU_W <= area.right() && y + MENU_H <= area.bottom()
    }

    /// A 1920 x 1080 primary at 100% with a bottom taskbar, and a 2560 x 1440
    /// monitor at 150% to its right (also with a bottom taskbar).
    fn two_screens() -> Vec<Screen> {
        vec![
            Screen {
                bounds: Rect {
                    x: 0,
                    y: 0,
                    w: 1920,
                    h: 1080,
                },
                area: Rect {
                    x: 0,
                    y: 0,
                    w: 1920,
                    h: 1032,
                },
                scale: 1.0,
            },
            Screen {
                bounds: Rect {
                    x: 1920,
                    y: 0,
                    w: 2560,
                    h: 1440,
                },
                area: Rect {
                    x: 1920,
                    y: 0,
                    w: 2560,
                    h: 1368,
                },
                scale: 1.5,
            },
        ]
    }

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

    // --- Widget size ------------------------------------------------------------

    #[test]
    fn widget_window_keeps_the_shadow_padding_in_proportion() {
        assert_eq!(window_size(220.0, 1.0), (268, 184));
        assert_eq!(window_size(160.0, 1.0), (195, 134));
        assert_eq!(window_size(300.0, 1.0), (365, 251));
        // Same logical size on a 150% monitor.
        assert_eq!(window_size(220.0, 1.5), (402, 276));
    }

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

    #[test]
    fn the_fly_path_ends_centred_on_the_tray_icon() {
        let home = Rect { x: 1600, y: 800, w: 268, h: 184 };
        let tray = (1800, 1060);
        assert_eq!(fly_point(home, tray, 0.0), (1600, 800));
        let (x, y) = fly_point(home, tray, 1.0);
        assert_eq!((x + 134, y + 92), tray);
        // Halfway is halfway.
        assert_eq!(fly_point(home, tray, 0.5), (1600 + (1666 - 1600) / 2, 800 + (968 - 800) / 2));
    }

    #[test]
    fn compact_keeps_the_docked_edge_in_place() {
        let area = Rect { x: 0, y: 0, w: 1920, h: 1040 };
        // Docked to the bottom: the bottom stays, the top comes down.
        let bottom = Rect { x: 1600, y: 1040 - 184, w: 268, h: 184 };
        assert_eq!(vertical_anchor(bottom, Some(area)), "bottom");
        let r = anchored_resize(bottom, 268, 140, Some(area));
        assert_eq!((r.y, r.bottom()), (1040 - 140, 1040));
        // Docked to the top: the top stays.
        let top = Rect { y: 0, ..bottom };
        assert_eq!(anchored_resize(top, 268, 140, Some(area)).y, 0);
        // On a side edge: about its centre.
        let side = Rect { x: 0, y: 400, ..bottom };
        assert_eq!(vertical_anchor(side, Some(area)), "center");
        assert_eq!(anchored_resize(side, 268, 140, Some(area)).y, 422);
    }

    #[test]
    fn compact_drops_the_key_row() {
        // Same width; 44 shorter (the 38-tall key row and the 6 above it).
        let (full, compact) = (window_m_for(false), window_m_for(true));
        assert_eq!(full.0, compact.0);
        assert_eq!(full.1 - compact.1, 44.0);
    }

    #[test]
    fn grip_keeps_the_aspect_ratio_and_the_limits() {
        // Exactly the M window at 200%.
        assert!((width_for_window(536, 368, 2.0) - 220.0).abs() < 0.5);
        // Dragging only sideways still resizes, along the diagonal.
        let wider = width_for_window(330, 158, 1.0);
        assert!(wider > 220.0 && wider < 320.0, "{wider}");
        // 140..320 either way.
        assert_eq!(width_for_window(10, 10, 1.0), 140.0);
        assert_eq!(width_for_window(5000, 5000, 1.0), 320.0);
    }

    /// The M widget at 100%, somewhere in the middle of a screen.
    const START: Rect = Rect {
        x: 1000,
        y: 500,
        w: 268,
        h: 184,
    };

    fn drag(handle: Handle, from: (i32, i32), to: (i32, i32)) -> (Rect, f64) {
        resize_from(grip_at(handle, START, from), to, 1.0)
    }

    fn aspect_ok(r: Rect) {
        let ratio = r.w as f64 / r.h as f64;
        assert!(
            (ratio - 268.0 / 184.0).abs() < 0.01,
            "aspect {ratio} for {r:?}"
        );
    }

    #[test]
    fn edges_resize_with_the_opposite_edge_and_the_centre_line_kept() {
        // Right edge out by 61: left edge stays, vertical centre stays.
        let (r, width) = drag(Handle::E, (1268, 592), (1329, 600));
        assert_eq!(r.x, START.x);
        assert!((r.y + r.h / 2 - 592).abs() <= 1);
        assert!(width > 220.0);
        aspect_ok(r);
        // Left edge out: right edge stays.
        let (r, _) = drag(Handle::W, (1000, 592), (939, 592));
        assert_eq!(r.right(), START.right());
        aspect_ok(r);
        // Top edge up: bottom edge stays, horizontal centre stays.
        let (r, _) = drag(Handle::N, (1134, 500), (1134, 458));
        assert_eq!(r.bottom(), START.bottom());
        assert!((r.x + r.w / 2 - 1134).abs() <= 1);
        aspect_ok(r);
        // Bottom edge up (smaller): top edge stays.
        let (r, width) = drag(Handle::S, (1134, 684), (1134, 650));
        assert_eq!(r.y, START.y);
        assert!(width < 220.0);
        aspect_ok(r);
    }

    #[test]
    fn corners_resize_with_the_opposite_corner_kept() {
        let (r, _) = drag(Handle::Sw, (1000, 684), (900, 750));
        assert_eq!((r.right(), r.y), (START.right(), START.y));
        aspect_ok(r);
        let (r, _) = drag(Handle::Ne, (1268, 500), (1300, 480));
        assert_eq!((r.x, r.bottom()), (START.x, START.bottom()));
        aspect_ok(r);
        let (r, _) = drag(Handle::Nw, (1000, 500), (1050, 540));
        assert_eq!((r.right(), r.bottom()), (START.right(), START.bottom()));
        aspect_ok(r);
    }

    #[test]
    fn any_handle_stops_at_140_and_320() {
        let (r, width) = drag(Handle::E, (1268, 592), (900, 592));
        assert_eq!((width, r.x), (140.0, START.x));
        let (_, width) = drag(Handle::Nw, (1000, 500), (-2000, -2000));
        assert_eq!(width, 320.0);
    }

    #[test]
    fn grabbing_off_the_exact_edge_does_not_jump() {
        // Picked up 5 px inside the right edge and not moved: same size.
        let (r, width) = drag(Handle::E, (1263, 592), (1263, 592));
        assert_eq!((r, (width - 220.0).abs() < 0.5), (START, true));
    }

    #[test]
    fn sizes_s_m_l_are_160_220_300() {
        assert_eq!(WidgetSize::S.width(), 160.0);
        assert_eq!(WidgetSize::M.width(), 220.0);
        assert_eq!(WidgetSize::L.width(), 300.0);
    }

    // --- Edge snap -------------------------------------------------------------

    #[test]
    fn snaps_to_the_nearest_edge_and_keeps_the_other_axis() {
        let area = Rect {
            x: 0,
            y: 0,
            w: 1920,
            h: 1032,
        };
        let near = |x, y| {
            snap_to_edge(
                Rect {
                    x,
                    y,
                    w: 268,
                    h: 158,
                },
                area,
            )
        };
        assert_eq!(near(30, 400), (0, 400)); // left
        assert_eq!(near(1600, 400), (1920 - 268, 400)); // right
        assert_eq!(near(900, 20), (900, 0)); // top
        assert_eq!(near(900, 850), (900, 1032 - 158)); // bottom
    }

    #[test]
    fn snap_never_goes_under_the_taskbar_or_off_screen() {
        let area = Rect {
            x: 0,
            y: 0,
            w: 1920,
            h: 1032,
        }; // taskbar below 1032
        // Thrown past the bottom-right corner.
        assert_eq!(
            snap_to_edge(
                Rect {
                    x: 1850,
                    y: 1000,
                    w: 268,
                    h: 158
                },
                area
            ),
            (1920 - 268, 1032 - 158)
        );
        // Thrown off the left.
        assert_eq!(
            snap_to_edge(
                Rect {
                    x: -500,
                    y: 300,
                    w: 268,
                    h: 158
                },
                area
            ),
            (0, 300)
        );
    }

    #[test]
    fn widget_is_sized_for_the_monitor_it_is_mostly_on() {
        let screens = two_screens();
        let (rect, screen) = widget_rect(&screens, 500, 500, 220.0, 1.0);
        assert_eq!((rect.w, rect.h, screen.unwrap().scale), (268, 184, 1.0));
        // Mostly on the 150% monitor: same logical size, more physical pixels.
        let (rect, screen) = widget_rect(&screens, 1900, 500, 220.0, 1.0);
        assert_eq!((rect.w, rect.h, screen.unwrap().scale), (402, 276, 1.5));
        // Its corner stays where it was put: nothing jumps.
        assert_eq!((rect.x, rect.y), (1900, 500));
    }

    #[test]
    fn widget_flung_off_every_screen_snaps_back_to_the_nearest_one() {
        let screens = two_screens();
        let (rect, screen) = widget_rect(&screens, 6000, 300, 220.0, 1.5);
        let screen = screen.unwrap();
        assert_eq!(screen.scale, 1.5);
        assert_eq!(snap_to_edge(rect, screen.area), (4480 - rect.w, 300));
    }

    // --- Restore on launch ---------------------------------------------------------

    #[test]
    fn restores_a_saved_spot_that_is_still_on_a_monitor() {
        let screens = two_screens();
        let saved = SavedWidget {
            x: 2200,
            y: 300,
            width: 160.0,
        };
        let rect = restore_rect(Some(saved), 160.0, &screens, screens[0]);
        assert_eq!(
            rect,
            Rect {
                x: 2200,
                y: 300,
                w: 292,
                h: 201
            }
        );
    }

    #[test]
    fn falls_back_to_the_default_corner_when_the_monitor_is_gone() {
        // Saved on the second monitor, which is now unplugged.
        let screens = vec![two_screens()[0]];
        let saved = SavedWidget {
            x: 2200,
            y: 300,
            width: 220.0,
        };
        let rect = restore_rect(Some(saved), 220.0, &screens, screens[0]);
        assert_eq!(
            rect,
            Rect {
                x: 1920 - 268,
                y: 1032 - 184,
                w: 268,
                h: 184
            }
        );
    }

    #[test]
    fn first_launch_uses_the_default_corner() {
        let screens = two_screens();
        let rect = restore_rect(None, 220.0, &screens, screens[0]);
        assert_eq!((rect.right(), rect.bottom()), (1920, 1032));
    }

    #[test]
    fn a_saved_spot_now_under_the_taskbar_is_nudged_back_into_the_work_area() {
        let screens = two_screens();
        let saved = SavedWidget {
            x: 100,
            y: 950,
            width: 220.0,
        };
        let rect = restore_rect(Some(saved), 220.0, &screens, screens[0]);
        assert_eq!((rect.x, rect.bottom()), (100, 1032));
    }

    // --- Context menu ----------------------------------------------------------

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
