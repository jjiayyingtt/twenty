//! The widget: size, dragging, resize grip, edge snap, persistence, compact,
//! and minimising into the tray.

use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Emitter, Manager, WebviewWindow};
use tauri_plugin_store::StoreExt;

use super::{clamp, screen_for, screens, win32, Rect, Screen, UiState, STORE_FILE, WIDGET};

/// Sent to the widget when it is shown again after being minimised.
const EVENT_WIDGET_SHOWN: &str = "widget://shown";

/// Housing width limits and default, in logical px.
const MIN_WIDTH: f64 = 140.0;
const MAX_WIDTH: f64 = 320.0;
pub(super) const DEFAULT_WIDTH: f64 = 220.0;

const STORE_KEY: &str = "widget";

/// What is saved: the window's top-left (physical) and the housing width.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
struct SavedWidget {
    x: i32,
    y: i32,
    width: f64,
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
    corner_rect(width, primary.area, primary.scale)
}

/// The widget in the default corner: bottom-right of `area`.
fn corner_rect(width: f64, area: Rect, scale: f64) -> Rect {
    let (w, h) = window_size(width, scale);
    Rect {
        x: area.right() - w,
        y: area.bottom() - h,
        w,
        h,
    }
}

fn widget(app: &AppHandle) -> Option<WebviewWindow> {
    app.get_webview_window(WIDGET)
}

/// The housing width in logical px.
pub(super) fn widget_width(app: &AppHandle) -> f64 {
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
    win32::show_at(&window, rect);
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
    win32::set_rect(&window, rect);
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
    win32::set_rect(&window, rect);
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

// ---------------------------------------------------------------------------
// Resize grip
// ---------------------------------------------------------------------------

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
pub(super) struct Grip {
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
    win32::set_rect(&window, rect);
    Some(width)
}

// ---------------------------------------------------------------------------
// Compact
// ---------------------------------------------------------------------------

/// Compact (clock face only, no key row) on or off. Called by the widget
/// webview, which animates the housing (always top-aligned in the window) and
/// saves the setting; this changes the window's height, then returns.
///
/// The window's top edge never moves while its height changes: the webview
/// draws from the window's top-left, and for a frame or two after a resize it
/// still shows the old frame, so moving the top would make the clock jump.
/// Instead the window slides (moving a window moves its content with it):
///   shrinking   the bottom comes up; then, if it was docked to the bottom
///               edge, it slides down onto it again
///   growing     if there's no room below, it first slides up just enough;
///               then the bottom goes down
// SPEC-GAP: the spec has no compact widget; added at the user's request.
#[tauri::command]
pub async fn set_widget_compact(app: AppHandle, compact: bool) {
    COMPACT.store(compact, Ordering::Relaxed);
    let worker = app.clone();
    // The slides take a moment: off the async runtime's threads.
    let _ = tauri::async_runtime::spawn_blocking(move || resize_for_mode(&worker)).await;
    persist(&app);
}

/// How long the slide onto (or away from) the docked edge takes.
const SLIDE: Duration = Duration::from_millis(220);
const SLIDE_FRAMES: u32 = 18;

fn resize_for_mode(app: &AppHandle) {
    let Some(window) = widget(app) else {
        return;
    };
    let (Some(old), Ok(scale)) = (current_rect(&window), window.scale_factor()) else {
        return;
    };
    let area = screen_for(&screens(app), old).map(|s| s.area);
    let (_, h) = window_size(widget_width(app), scale);
    let plan = height_change(old, h, area);
    if let Some(y) = plan.slide_before {
        slide(&window, old.x, old.y, y);
    }
    win32::set_rect(&window, plan.rect);
    if let Some(y) = plan.slide_after {
        slide(&window, plan.rect.x, plan.rect.y, y);
    }
}

/// A change of the widget's height without moving its top edge: where to
/// slide first (to make room), the resized rect, and where to slide after
/// (back onto the bottom edge).
#[derive(Debug, PartialEq)]
struct HeightChange {
    slide_before: Option<i32>,
    rect: Rect,
    slide_after: Option<i32>,
}

fn height_change(old: Rect, h: i32, area: Option<Rect>) -> HeightChange {
    let docked_bottom = area.is_some_and(|a| (a.bottom() - old.bottom()).abs() <= 2);
    if h > old.h {
        // Growing: room below first, if the bottom would go past the edge.
        let overflow = area.map_or(0, |a| old.y + h - a.bottom()).max(0);
        let y = old.y - overflow;
        HeightChange {
            slide_before: (overflow > 0).then_some(y),
            rect: Rect { y, h, ..old },
            slide_after: None,
        }
    } else {
        // Shrinking: the bottom comes up; back down onto a bottom dock.
        let rect = Rect { h, ..old };
        HeightChange {
            slide_before: None,
            rect,
            slide_after: area
                .filter(|_| docked_bottom && h < old.h)
                .map(|a| a.bottom() - h),
        }
    }
}

/// Slides the widget vertically from `from` to `to`, decelerating.
fn slide(window: &WebviewWindow, x: i32, from: i32, to: i32) {
    for i in 1..=SLIDE_FRAMES {
        let t = i as f64 / SLIDE_FRAMES as f64;
        let k = 1.0 - (1.0 - t).powi(3);
        let y = from + ((to - from) as f64 * k).round() as i32;
        win32::move_to(window, x, y);
        std::thread::sleep(SLIDE / SLIDE_FRAMES);
    }
}

// ---------------------------------------------------------------------------
// Minimise into the tray
// ---------------------------------------------------------------------------

/// The widget is minimised (hidden; the timer, tray and popup carry on).
static WIDGET_HIDDEN: AtomicBool = AtomicBool::new(false);

/// Whether the widget is minimised.
/// Starting twenty while it's already running (the second copy quits at
/// once): bring the clock back into view. A minimised clock flies out of the
/// tray, as Show clock does (it just appears with Reduced motion on).
pub(crate) fn bring_back(app: &AppHandle) {
    if !is_hidden() {
        return;
    }
    let reduced = app
        .store(STORE_FILE)
        .ok()
        .and_then(|store| store.get("reducedMotion"))
        .and_then(|v| v.as_bool())
        .unwrap_or(false);
    set_widget_hidden(app.clone(), false, Some(!reduced));
}

pub(super) fn is_hidden() -> bool {
    WIDGET_HIDDEN.load(Ordering::Relaxed)
}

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
        win32::move_to(window, x, y);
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
            super::hide(&window);
            win32::move_to(&window, home.x, home.y);
        } else {
            super::hide(&window);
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
        super::hide(&window);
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
            win32::move_to(&window, x, y);
        }
        win32::make_tool_window(&window);
        let _ = app.emit_to(WIDGET, EVENT_WIDGET_SHOWN, ());
        win32::show_topmost(&window, None);
        if let (Some(home), Some(tray)) = (home, tray) {
            fly(&window, home, tray, true);
            win32::move_to(&window, home.x, home.y);
        }
    });
}

/// Puts the widget in the default corner: bottom-right of the primary
/// monitor's work area. It glides there on the same spring as the edge snap
/// (the widget runs it, moving the window frame by frame, and saves the
/// position when it settles); minimised, it just moves.
#[tauri::command]
pub fn reset_widget_position(app: AppHandle) {
    let (Some(window), Ok(Some(monitor))) = (widget(&app), app.primary_monitor()) else {
        return;
    };
    let rect = corner_rect(
        widget_width(&app),
        Rect::of_work_area(&monitor),
        monitor.scale_factor(),
    );
    match current_rect(&window).filter(|_| !is_hidden()) {
        Some(now) => {
            let glide = Glide {
                from: (now.x, now.y),
                to: (rect.x, rect.y),
            };
            let _ = app.emit_to(WIDGET, EVENT_WIDGET_GLIDE, glide);
        }
        None => {
            win32::set_rect(&window, rect);
            persist(&app);
        }
    }
}

/// Sent to the widget: glide its top-left from `from` to `to` (physical px).
const EVENT_WIDGET_GLIDE: &str = "widget://glide";

#[derive(Clone, Copy, Serialize)]
struct Glide {
    from: (i32, i32),
    to: (i32, i32),
}

// --- Click-through shadow margin ------------------------------------------------

/// The window is 268 units wide. The housing sits 24 units in from every edge
/// and its resize handles reach 6 units past it, so the outer 18 units are
/// only shadow. The webview (Widget.vue) uses the same band.
const WINDOW_UNITS: f64 = 268.0;
const SHADOW_ONLY_UNITS: f64 = 18.0;
/// How often the cursor is checked while it is in the shadow margin.
const MARGIN_POLL: Duration = Duration::from_millis(16);
/// Sent to the widget when the cursor leaves it from the shadow margin (the
/// webview gets no pointerleave then, since it's click-through).
const EVENT_WIDGET_POINTER_LEFT: &str = "widget://pointer-left";

/// Whether the shadow margin is passing clicks through right now.
static PASSING_THROUGH: AtomicBool = AtomicBool::new(false);

/// The part of the widget window that catches clicks: the housing and its
/// resize handles. One physical pixel inside the webview's band, so the two
/// never disagree at the boundary and flip back and forth.
fn clickable_rect(window: Rect) -> Rect {
    let inset = (window.w as f64 * SHADOW_ONLY_UNITS / WINDOW_UNITS).round() as i32 + 1;
    Rect {
        x: window.x + inset,
        y: window.y + inset,
        w: (window.w - 2 * inset).max(0),
        h: (window.h - 2 * inset).max(0),
    }
}

/// The cursor came into the shadow margin (the webview saw it): clicks there
/// go to whatever is behind the widget. The cursor is checked until it moves
/// onto the clock or off the window, and the widget catches clicks again.
/// Nothing is checked while the cursor is anywhere else.
#[tauri::command]
pub fn widget_pass_through(app: AppHandle) {
    let Some(win) = app.get_webview_window(WIDGET).and_then(|w| win32::Win::of(&w)) else {
        return;
    };
    if PASSING_THROUGH.swap(true, Ordering::SeqCst) {
        return;
    }
    win.set_click_through(true);
    std::thread::spawn(move || {
        let left = loop {
            std::thread::sleep(MARGIN_POLL);
            let (Some(rect), Some((x, y))) = (win.rect(), win32::cursor_pos()) else {
                break false;
            };
            if !win.is_visible() || clickable_rect(rect).contains(x, y) {
                break false;
            }
            if !rect.contains(x, y) {
                break true;
            }
        };
        win.set_click_through(false);
        PASSING_THROUGH.store(false, Ordering::SeqCst);
        if left {
            let _ = app.emit_to(WIDGET, EVENT_WIDGET_POINTER_LEFT, ());
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::windows::fixtures::two_screens;

    // --- Click-through shadow margin -----------------------------------------------

    #[test]
    fn only_the_housing_and_its_handles_catch_clicks() {
        // Size M at 100%: 268 x 184, an 18 px shadow-only band, plus 1 px.
        let window = Rect { x: 100, y: 50, w: 268, h: 184 };
        let clickable = clickable_rect(window);
        assert_eq!(clickable, Rect { x: 119, y: 69, w: 230, h: 146 });
        // The housing's corner and the resize band just outside it catch clicks.
        assert!(clickable.contains(100 + 24, 50 + 24));
        assert!(clickable.contains(100 + 20, 50 + 20));
        // The outer shadow doesn't.
        assert!(!clickable.contains(100 + 10, 50 + 100));
        assert!(!clickable.contains(100 + 134, 50 + 184 - 5));
        // It scales with the window (200%: a 36 px band).
        let big = clickable_rect(Rect { x: 0, y: 0, w: 536, h: 368 });
        assert_eq!((big.x, big.y), (37, 37));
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
    fn a_height_change_never_moves_the_top_edge() {
        let area = Rect { x: 0, y: 0, w: 1920, h: 1040 };
        // Docked to the bottom, shrinking: the top stays while the window
        // shrinks, then it slides back down onto the edge.
        let bottom = Rect { x: 1600, y: 1040 - 184, w: 268, h: 184 };
        let plan = height_change(bottom, 140, Some(area));
        assert_eq!(plan.slide_before, None);
        assert_eq!((plan.rect.y, plan.rect.h), (bottom.y, 140));
        assert_eq!(plan.slide_after, Some(1040 - 140));
        // Growing back from there: no room below, so up first, then taller.
        let compact = Rect { y: 1040 - 140, h: 140, ..bottom };
        let plan = height_change(compact, 184, Some(area));
        assert_eq!(plan.slide_before, Some(1040 - 184));
        assert_eq!((plan.rect.y, plan.rect.bottom()), (1040 - 184, 1040));
        assert_eq!(plan.slide_after, None);
        // Docked to the top (or loose): nothing slides, the top stays.
        let top = Rect { y: 0, ..bottom };
        assert_eq!(
            height_change(top, 140, Some(area)),
            HeightChange { slide_before: None, rect: Rect { h: 140, ..top }, slide_after: None }
        );
        let loose = Rect { y: 400, h: 140, ..bottom };
        assert_eq!(height_change(loose, 184, Some(area)).rect, Rect { h: 184, ..loose });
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
}
