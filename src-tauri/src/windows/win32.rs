//! The Win32 calls the windows need, behind small safe wrappers. Tauri's own
//! show, hide and focus calls activate windows or rewrite their extended
//! style, so anything that must show a window without focus, keep it out of
//! Alt+Tab or stack it goes through here instead.
//!
//! The window-level helpers do nothing for a window without a native handle.

use std::ffi::c_void;
use std::sync::OnceLock;

use tauri::WebviewWindow;

use super::Rect;

/// A raw window handle, as the Win32 API takes it.
pub(crate) type Hwnd = *mut c_void;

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
pub(super) const WS_EX_TRANSPARENT: isize = 0x0000_0020;
pub(super) const WS_EX_TOOLWINDOW: isize = 0x0000_0080;
pub(super) const WS_EX_APPWINDOW: isize = 0x0004_0000;
pub(super) const WS_EX_LAYERED: isize = 0x0008_0000;
const EVENT_SYSTEM_FOREGROUND: u32 = 0x0003;
const WINEVENT_OUTOFCONTEXT: u32 = 0x0000;
const WINEVENT_SKIPOWNPROCESS: u32 = 0x0002;

/// A WinEvent hook's callback: (hook, event, hwnd, object, child, thread, time).
type WinEventProc = unsafe extern "system" fn(Hwnd, u32, Hwnd, i32, i32, u32, u32);

/// For a position or size that SWP_NOMOVE or SWP_NOSIZE tells Windows to ignore.
const IGNORED: Rect = Rect { x: 0, y: 0, w: 0, h: 0 };

#[link(name = "user32")]
unsafe extern "system" {
    fn GetWindowLongPtrW(hwnd: Hwnd, index: i32) -> isize;
    fn SetWindowLongPtrW(hwnd: Hwnd, index: i32, value: isize) -> isize;
    fn ShowWindow(hwnd: Hwnd, cmd: i32) -> i32;
    fn IsWindowVisible(hwnd: Hwnd) -> i32;
    fn GetWindowRect(hwnd: Hwnd, rect: *mut WinRect) -> i32;
    fn GetCursorPos(point: *mut WinPoint) -> i32;
    fn GetAsyncKeyState(key: i32) -> i16;
    fn GetClassNameW(hwnd: Hwnd, name: *mut u16, max: i32) -> i32;
    fn SetWinEventHook(
        event_min: u32,
        event_max: u32,
        module: Hwnd,
        callback: WinEventProc,
        process: u32,
        thread: u32,
        flags: u32,
    ) -> Hwnd;
    fn SetWindowPos(
        hwnd: Hwnd,
        insert_after: Hwnd,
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

/// An extended style with the window made a tool window: out of the taskbar
/// and Alt+Tab.
pub(super) fn tool_window_style(ex: isize) -> isize {
    (ex & !WS_EX_APPWINDOW) | WS_EX_TOOLWINDOW
}

/// Whether a mouse button (a virtual-key code) is down right now.
pub(super) fn button_down(key: i32) -> bool {
    unsafe { GetAsyncKeyState(key) < 0 }
}

/// The cursor's position on the virtual desktop (physical px).
pub(super) fn cursor_pos() -> Option<(i32, i32)> {
    let mut point = WinPoint::default();
    (unsafe { GetCursorPos(&mut point) } != 0).then_some((point.x, point.y))
}

/// A window's native handle.
#[derive(Clone, Copy)]
pub(crate) struct Win(Hwnd);

// SAFETY: a window handle is only an identifier; the calls made with it here
// (visibility, rect, raising it) may come from any thread.
unsafe impl Send for Win {}

impl Win {
    pub(crate) fn of(window: &WebviewWindow) -> Option<Self> {
        window.hwnd().ok().map(|hwnd| Win(hwnd.0))
    }

    fn set_pos(self, insert_after: Hwnd, rect: Rect, flags: u32) {
        unsafe {
            SetWindowPos(self.0, insert_after, rect.x, rect.y, rect.w, rect.h, flags);
        }
    }

    /// Shows the window on top of the always-on-top windows without
    /// activating it, at `rect` (or where it already is).
    pub(super) fn show_topmost(self, rect: Option<Rect>) {
        let keep = if rect.is_none() { SWP_NOMOVE | SWP_NOSIZE } else { 0 };
        let rect = rect.unwrap_or(IGNORED);
        self.set_pos(
            HWND_TOPMOST as Hwnd,
            rect,
            keep | SWP_NOACTIVATE | SWP_SHOWWINDOW,
        );
    }

    /// Moves an already visible window to the top of the always-on-top
    /// windows, without activating it.
    pub(crate) fn raise_topmost(self) {
        self.set_pos(
            HWND_TOPMOST as Hwnd,
            IGNORED,
            SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
        );
    }

    /// Shows the window (activating it, unlike `show_topmost`).
    pub(super) fn show(self) {
        unsafe {
            ShowWindow(self.0, SW_SHOW);
        }
    }

    fn hide(self) {
        unsafe {
            ShowWindow(self.0, SW_HIDE);
        }
    }

    pub(crate) fn is_visible(self) -> bool {
        unsafe { IsWindowVisible(self.0) != 0 }
    }

    /// The window's rect on the virtual desktop (physical px).
    pub(crate) fn rect(self) -> Option<Rect> {
        let mut r = WinRect::default();
        (unsafe { GetWindowRect(self.0, &mut r) } != 0).then(|| Rect {
            x: r.left,
            y: r.top,
            w: r.right - r.left,
            h: r.bottom - r.top,
        })
    }

    /// Lets clicks through the window to whatever is behind it (`true`), or
    /// catches them again. Click-through is layered + transparent; catching
    /// needs both off (see popup.rs's overlay_ex_style for why).
    pub(crate) fn set_click_through(self, on: bool) {
        let ex = self.ex_style();
        let want = if on {
            ex | WS_EX_TRANSPARENT | WS_EX_LAYERED
        } else {
            ex & !(WS_EX_TRANSPARENT | WS_EX_LAYERED)
        };
        if want != ex {
            self.set_ex_style(want);
        }
    }

    fn ex_style(self) -> isize {
        unsafe { GetWindowLongPtrW(self.0, GWL_EXSTYLE) }
    }

    fn set_ex_style(self, ex: isize) {
        unsafe {
            SetWindowLongPtrW(self.0, GWL_EXSTYLE, ex);
        }
    }
}

/// Moves and resizes a window in one step, without activating it.
pub(super) fn set_rect(window: &WebviewWindow, rect: Rect) {
    if let Some(win) = Win::of(window) {
        win.set_pos(std::ptr::null_mut(), rect, SWP_NOZORDER | SWP_NOACTIVATE);
    }
}

/// Moves a window's top-left to `(x, y)`, keeping its size, without
/// activating it.
pub(super) fn move_to(window: &WebviewWindow, x: i32, y: i32) {
    if let Some(win) = Win::of(window) {
        win.set_pos(
            std::ptr::null_mut(),
            Rect { x, y, ..IGNORED },
            SWP_NOZORDER | SWP_NOACTIVATE | SWP_NOSIZE,
        );
    }
}

/// Places a window at `rect` and shows it, without activating it or
/// changing its place in the z-order.
pub(super) fn show_at(window: &WebviewWindow, rect: Rect) {
    if let Some(win) = Win::of(window) {
        win.set_pos(
            std::ptr::null_mut(),
            rect,
            SWP_NOZORDER | SWP_NOACTIVATE | SWP_SHOWWINDOW,
        );
    }
}

/// `Win::show_topmost` for a webview window.
pub(super) fn show_topmost(window: &WebviewWindow, rect: Option<Rect>) {
    if let Some(win) = Win::of(window) {
        win.show_topmost(rect);
    }
}

/// Hides a window through Win32 alone. A window shown through Win32 is one
/// Tauri still thinks is hidden, so its `hide()` would do nothing.
pub(super) fn hide(window: &WebviewWindow) {
    if let Some(win) = Win::of(window) {
        win.hide();
    }
}

/// Makes a window a tool window, which keeps it out of Alt+Tab (skipping the
/// taskbar alone doesn't). tao rewrites the extended style whenever it changes
/// a window's flags (showing or hiding it through Tauri, for one), so windows
/// shown through Tauri need this again after each show.
pub(super) fn make_tool_window(window: &WebviewWindow) {
    let Some(win) = Win::of(window) else {
        return;
    };
    let ex = win.ex_style();
    let want = tool_window_style(ex);
    if want != ex {
        win.set_ex_style(want);
        win.set_pos(
            std::ptr::null_mut(),
            IGNORED,
            SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE | SWP_FRAMECHANGED,
        );
    }
}

/// Sets a window's extended style to `restyle` of its current one, then
/// shows it on top at `rect` without activating it (applying the new style).
pub(super) fn restyle_and_show_topmost(
    window: &WebviewWindow,
    rect: Rect,
    restyle: impl FnOnce(isize) -> isize,
) {
    if let Some(win) = Win::of(window) {
        win.set_ex_style(restyle(win.ex_style()));
        win.set_pos(
            HWND_TOPMOST as Hwnd,
            rect,
            SWP_NOACTIVATE | SWP_SHOWWINDOW | SWP_FRAMECHANGED,
        );
    }
}

/// The shell's own pop-ups (Start, search, notifications, quick settings,
/// the tray overflow, task view, the taskbar's menus). They're always-on-top
/// windows too, and coming to the front over the app's windows is what
/// they're for, so they're left there.
const SHELL_POPUPS: [&str; 10] = [
    "Windows.UI.Core.CoreWindow",
    "XamlExplorerHostIslandWindow",
    "ControlCenterWindow",
    "Shell_InputSwitchTopLevelWindow",
    "TopLevelWindowForOverflowXamlIsland",
    "NotifyIconOverflowWindow",
    "MultitaskingViewFrame",
    "ForegroundStaging",
    "TaskListThumbnailWnd",
    "Xaml_WindowedPopupClass",
];

fn class_name(hwnd: Hwnd) -> String {
    let mut buf = [0u16; 128];
    let len = unsafe { GetClassNameW(hwnd, buf.as_mut_ptr(), buf.len() as i32) };
    String::from_utf16_lossy(&buf[..len.max(0) as usize])
}

static ON_FOREGROUND: OnceLock<Box<dyn Fn() + Send + Sync>> = OnceLock::new();

unsafe extern "system" fn foreground_changed(
    _hook: Hwnd,
    _event: u32,
    hwnd: Hwnd,
    _object: i32,
    _child: i32,
    _thread: u32,
    _time: u32,
) {
    if hwnd.is_null() || SHELL_POPUPS.contains(&class_name(hwnd).as_str()) {
        return;
    }
    if let Some(callback) = ON_FOREGROUND.get() {
        callback();
    }
}

/// Calls `callback` whenever another app's window comes to the front (not
/// this app's own, nor one of the shell's pop-ups). Set once, on the main
/// thread: the hook's calls arrive through that thread's message loop.
pub(super) fn on_other_app_foreground(callback: impl Fn() + Send + Sync + 'static) {
    if ON_FOREGROUND.set(Box::new(callback)).is_err() {
        return;
    }
    unsafe {
        SetWinEventHook(
            EVENT_SYSTEM_FOREGROUND,
            EVENT_SYSTEM_FOREGROUND,
            std::ptr::null_mut(),
            foreground_changed,
            0,
            0,
            WINEVENT_OUTOFCONTEXT | WINEVENT_SKIPOWNPROCESS,
        );
    }
}
