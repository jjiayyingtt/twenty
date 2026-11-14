//! The Win32 calls the windows need, behind small safe wrappers. Tauri's own
//! show, hide and focus calls activate windows or rewrite their extended
//! style, so anything that must show a window without focus, keep it out of
//! Alt+Tab or stack it goes through here instead.
//!
//! The window-level helpers do nothing for a window without a native handle.

use std::ffi::c_void;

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
// (visibility, rect) may come from any thread.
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
    pub(super) fn raise_topmost(self) {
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
