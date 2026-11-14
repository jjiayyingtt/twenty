//! Timer controller: the single source of truth for state, preset and countdown.
//!
//! `Timer` is a pure state machine: every method takes the current `Instant`, so
//! it can be unit-tested without real time passing. The Tauri runtime at the
//! bottom of this file owns one `Timer`, ticks it every 250 ms and emits events.

use std::sync::Mutex;
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Emitter, Manager};

use tauri_plugin_store::StoreExt;

use crate::{stats, tray, windows};

const TICK_INTERVAL: Duration = Duration::from_millis(250);
/// The default snooze; the Settings tab can choose another.
const SNOOZE: Duration = Duration::from_secs(5 * 60);
/// The snooze lengths the Settings tab offers, in minutes.
// SPEC-GAP: the spec has a fixed 5-minute snooze; the user asked for a choice.
// These four are offered, 5 still the default.
pub const SNOOZE_MINUTES: [u64; 4] = [2, 5, 10, 15];
const RESTED_HOLD: Duration = Duration::from_millis(1200);
/// A gap between two internal ticks longer than this is treated as sleep.
const SLEEP_GAP: Duration = Duration::from_secs(120);

pub const EVENT_TICK: &str = "timer://tick";
pub const EVENT_STATE: &str = "timer://state";
/// Payload: `"breakStart"` or `"breakEnd"`. Sent to the widget window only.
pub const EVENT_CHIME: &str = "audio://chime";

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Preset {
    #[default]
    Classic,
    Steady,
    Deep,
    Marathon,
}

impl Preset {
    /// Break seconds = focus minutes.
    pub fn minutes(self) -> u64 {
        match self {
            Preset::Classic => 20,
            Preset::Steady => 30,
            Preset::Deep => 45,
            Preset::Marathon => 60,
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Preset::Classic => "Classic",
            Preset::Steady => "Steady",
            Preset::Deep => "Deep focus",
            Preset::Marathon => "Marathon",
        }
    }

    pub fn focus(self) -> Duration {
        Duration::from_secs(self.minutes() * 60)
    }

    pub fn break_len(self) -> Duration {
        Duration::from_secs(self.minutes())
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum State {
    Idle,
    Focusing,
    Paused,
    Break,
    Rested,
    Snoozed,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum LogKind {
    Completed,
    Skipped,
    Snoozed,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum Chime {
    BreakStart,
    BreakEnd,
}

/// Side effects from the state table, returned by each transition for the
/// runtime to carry out.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Effect {
    ShowPopup,
    HidePopup,
    Chime(Chime),
    Log(LogKind),
}

/// What every window renders from. Payload of both timer events and of
/// `get_snapshot`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Snapshot {
    pub state: State,
    pub preset: Preset,
    /// Seconds left in the current countdown, rounded up. Idle reports the
    /// preset's full focus time; Break reports the break countdown (the widget
    /// holds 00:00 itself); Rested reports 0.
    pub remaining_secs: u64,
    /// Full length of the current countdown, for progress bars. 0 when Rested.
    pub total_secs: u64,
}

#[derive(Debug)]
pub struct Timer {
    state: State,
    preset: Preset,
    /// Deadline of the running countdown (Focusing, Snoozed, Break, Rested).
    ends_at: Option<Instant>,
    /// Time left on the focus block while Paused.
    paused_remaining: Duration,
    last_tick: Option<Instant>,
    /// Debug builds only (`TWENTY_DEV_FAST=1`): focus blocks and snoozes last
    /// 5 s so the break popup can be tested without waiting 20 minutes.
    dev_fast: bool,
    /// Debug builds only (`TWENTY_DEV_BREAK_SECS=600`): breaks last this long,
    /// so the popup stays up while it is being worked on.
    dev_break: Option<Duration>,
    /// Snooze length.
    snooze: Duration,
}

impl Default for Timer {
    fn default() -> Self {
        Self::new()
    }
}

impl Timer {
    /// The app always launches Idle on the default preset.
    pub fn new() -> Self {
        Self {
            state: State::Idle,
            preset: Preset::default(),
            ends_at: None,
            paused_remaining: Duration::ZERO,
            last_tick: None,
            dev_fast: false,
            dev_break: None,
            snooze: SNOOZE,
        }
    }

    fn break_len(&self) -> Duration {
        self.dev_break.unwrap_or_else(|| self.preset.break_len())
    }

    fn focus_len(&self) -> Duration {
        if self.dev_fast {
            Duration::from_secs(5)
        } else {
            self.preset.focus()
        }
    }

    fn snooze_len(&self) -> Duration {
        if self.dev_fast {
            Duration::from_secs(5)
        } else {
            self.snooze
        }
    }

    /// How long the next snooze lasts (the Settings tab's snooze length).
    pub fn set_snooze(&mut self, length: Duration) {
        self.snooze = length;
    }

    pub fn snapshot(&self, now: Instant) -> Snapshot {
        let remaining = self.remaining(now);
        let total = match self.state {
            State::Idle | State::Focusing | State::Paused => self.focus_len(),
            State::Snoozed => self.snooze_len(),
            State::Break => self.break_len(),
            State::Rested => Duration::ZERO,
        };
        Snapshot {
            state: self.state,
            preset: self.preset,
            remaining_secs: remaining.as_millis().div_ceil(1000) as u64,
            total_secs: total.as_secs(),
        }
    }

    fn remaining(&self, now: Instant) -> Duration {
        match self.state {
            State::Idle => self.focus_len(),
            State::Paused => self.paused_remaining,
            State::Rested => Duration::ZERO,
            State::Focusing | State::Snoozed | State::Break => self
                .ends_at
                .map_or(Duration::ZERO, |end| end.saturating_duration_since(now)),
        }
    }

    fn expired(&self, now: Instant) -> bool {
        self.ends_at.is_some_and(|end| now >= end)
    }

    fn go_idle(&mut self) {
        self.state = State::Idle;
        self.ends_at = None;
    }

    // SPEC-GAP: the spec doesn't say what a command does in a state where the
    // table has no row for it. Such commands are ignored (no change, no effects).

    /// Idle → Focusing.
    pub fn start(&mut self, now: Instant) -> Vec<Effect> {
        if self.state == State::Idle {
            self.state = State::Focusing;
            self.ends_at = Some(now + self.focus_len());
        }
        vec![]
    }

    /// Focusing → Paused.
    pub fn pause(&mut self, now: Instant) -> Vec<Effect> {
        if self.state == State::Focusing {
            self.paused_remaining = self.remaining(now);
            self.state = State::Paused;
            self.ends_at = None;
        }
        vec![]
    }

    /// Paused → Focusing.
    pub fn resume(&mut self, now: Instant) -> Vec<Effect> {
        if self.state == State::Paused {
            self.state = State::Focusing;
            self.ends_at = Some(now + self.paused_remaining);
        }
        vec![]
    }

    /// The one-click start/pause used by the clock face, the tray icon and the
    /// menu: start when Idle, pause when Focusing, resume when Paused.
    /// Anything else (a break, or a snooze) is left alone.
    pub fn toggle(&mut self, now: Instant) -> Vec<Effect> {
        match self.state {
            State::Idle => self.start(now),
            State::Focusing => self.pause(now),
            State::Paused => self.resume(now),
            State::Break | State::Rested | State::Snoozed => vec![],
        }
    }

    /// Focusing / Paused / Snoozed → Idle: the partial block is discarded and
    /// nothing is logged (a reset block earns no credit). A break is left to
    /// the popup's Skip / Snooze.
    pub fn reset(&mut self, _now: Instant) -> Vec<Effect> {
        if matches!(self.state, State::Focusing | State::Paused | State::Snoozed) {
            self.go_idle();
        }
        vec![]
    }

    /// Break → Idle.
    pub fn skip_break(&mut self, _now: Instant) -> Vec<Effect> {
        if self.state != State::Break {
            return vec![];
        }
        self.go_idle();
        vec![Effect::Log(LogKind::Skipped), Effect::HidePopup]
    }

    /// Break → Snoozed.
    pub fn snooze_break(&mut self, now: Instant) -> Vec<Effect> {
        if self.state != State::Break {
            return vec![];
        }
        self.state = State::Snoozed;
        self.ends_at = Some(now + self.snooze_len());
        vec![Effect::Log(LogKind::Snoozed), Effect::HidePopup]
    }

    /// Presets only change while Idle or Paused. Changing while Paused resets
    /// the countdown to the new preset's full focus time.
    pub fn set_preset(&mut self, preset: Preset) -> Vec<Effect> {
        if matches!(self.state, State::Idle | State::Paused) && preset != self.preset {
            self.preset = preset;
            if self.state == State::Paused {
                self.paused_remaining = self.focus_len();
            }
        }
        vec![]
    }

    /// Advances the machine to `now`. Called every 250 ms by the runtime.
    pub fn tick(&mut self, now: Instant) -> Vec<Effect> {
        let slept = self
            .last_tick
            .is_some_and(|last| now.saturating_duration_since(last) > SLEEP_GAP);
        self.last_tick = Some(now);
        if slept {
            return self.sleep();
        }

        if !self.expired(now) {
            return vec![];
        }
        match self.state {
            State::Focusing | State::Snoozed => {
                self.state = State::Break;
                self.ends_at = Some(now + self.break_len());
                vec![Effect::ShowPopup, Effect::Chime(Chime::BreakStart)]
            }
            State::Break => {
                self.state = State::Rested;
                self.ends_at = Some(now + RESTED_HOLD);
                vec![
                    Effect::Log(LogKind::Completed),
                    Effect::Chime(Chime::BreakEnd),
                ]
            }
            State::Rested => {
                self.go_idle();
                vec![Effect::HidePopup]
            }
            State::Idle | State::Paused => vec![],
        }
    }

    /// any → Idle: discard the partial block, hide the popup. Nothing is logged.
    fn sleep(&mut self) -> Vec<Effect> {
        if self.state == State::Idle {
            return vec![];
        }
        self.go_idle();
        vec![Effect::HidePopup]
    }
}

/// Which events a change from the last emitted snapshot to the new one needs:
/// `(timer://state, timer://tick)`.
fn events_for(prev: &Snapshot, next: &Snapshot) -> (bool, bool) {
    // SPEC-GAP: the spec emits `timer://state` "on every transition" and names no
    // event for a preset change. A preset change also emits `timer://state`,
    // since the snapshot it carries includes the preset.
    let state = prev.state != next.state || prev.preset != next.preset;
    let tick = prev.remaining_secs != next.remaining_secs;
    (state, tick)
}

// ---------------------------------------------------------------------------
// Tauri runtime
// ---------------------------------------------------------------------------

struct Controller {
    timer: Timer,
    /// The snapshot the windows last heard about.
    emitted: Snapshot,
}

pub struct TimerState(Mutex<Controller>);

impl Default for TimerState {
    fn default() -> Self {
        // `Instant` is monotonic. On Windows it keeps counting through sleep,
        // which is what makes the tick-gap sleep detection work.
        #[allow(unused_mut)]
        let mut timer = Timer::new();
        #[cfg(debug_assertions)]
        {
            timer.dev_fast = std::env::var_os("TWENTY_DEV_FAST").is_some();
            timer.dev_break = std::env::var("TWENTY_DEV_BREAK_SECS")
                .ok()
                .and_then(|s| s.parse().ok())
                .map(Duration::from_secs);
        }
        let emitted = timer.snapshot(Instant::now());
        Self(Mutex::new(Controller { timer, emitted }))
    }
}

/// Runs one operation on the timer, emits whatever events it caused, and
/// returns the resulting snapshot. Events are emitted under the lock so
/// windows receive them in the order the changes happened.
fn apply(app: &AppHandle, op: impl FnOnce(&mut Timer, Instant) -> Vec<Effect>) -> Snapshot {
    let state = app.state::<TimerState>();
    let (next, effects, changed) = {
        let mut controller = state.0.lock().unwrap();
        let now = Instant::now();

        let effects = op(&mut controller.timer, now);
        let next = controller.timer.snapshot(now);
        let (state_changed, second_changed) = events_for(&controller.emitted, &next);
        if state_changed {
            let _ = app.emit(EVENT_STATE, &next);
        }
        if second_changed {
            let _ = app.emit(EVENT_TICK, &next);
        }
        controller.emitted = next.clone();
        (next, effects, state_changed || second_changed)
    };

    // Everything below runs after the lock is released: window and tray calls
    // go through the main thread, which may itself be waiting on this lock
    // inside a command.
    if changed {
        tray::update(app, &next);
    }
    for effect in effects {
        match effect {
            Effect::ShowPopup => windows::show_popup(app),
            Effect::HidePopup => windows::hide_popup(app),
            Effect::Chime(chime) => play_chime(app, chime),
            // The preset can't change during a break or snooze, so the current
            // one is the preset of the block the break followed.
            Effect::Log(kind) => stats::record(app, kind, next.preset),
        }
    }
    next
}

/// Asks the widget webview, which owns all audio, to play a chime.
///
/// Queued on the main thread rather than emitted straight away: `ShowPopup`
/// is queued there just before this, so the chime goes out right after the
/// popup window is shown, which is when its entry animation starts.
fn play_chime(app: &AppHandle, chime: Chime) {
    let handle = app.clone();
    let _ = app.run_on_main_thread(move || {
        let _ = handle.emit_to("widget", EVENT_CHIME, chime);
    });
}

/// Whether the break popup should be on screen (Break, or the Rested hold).
pub fn in_break(app: &AppHandle) -> bool {
    let state = app.state::<TimerState>();
    let controller = state.0.lock().unwrap();
    matches!(controller.timer.state, State::Break | State::Rested)
}

/// Starts the 250 ms internal tick.
pub fn spawn(app: AppHandle) {
    std::thread::spawn(move || {
        loop {
            std::thread::sleep(TICK_INTERVAL);
            apply(&app, Timer::tick);
        }
    });
}

/// The latest snapshot, without changing anything.
pub fn snapshot(app: &AppHandle) -> Snapshot {
    apply(app, |_timer, _now| vec![])
}

#[tauri::command]
pub fn start(app: AppHandle) -> Snapshot {
    apply(&app, Timer::start)
}

#[tauri::command]
pub fn toggle(app: AppHandle) -> Snapshot {
    apply(&app, Timer::toggle)
}

#[tauri::command]
pub fn reset(app: AppHandle) -> Snapshot {
    apply(&app, Timer::reset)
}

#[tauri::command]
pub fn pause(app: AppHandle) -> Snapshot {
    apply(&app, Timer::pause)
}

#[tauri::command]
pub fn resume(app: AppHandle) -> Snapshot {
    apply(&app, Timer::resume)
}

#[tauri::command]
pub fn skip_break(app: AppHandle) -> Snapshot {
    apply(&app, Timer::skip_break)
}

#[tauri::command]
pub fn snooze_break(app: AppHandle) -> Snapshot {
    // Read at the moment of snoozing, so a change in Settings applies at once.
    let length = Duration::from_secs(snooze_minutes(&app) * 60);
    apply(&app, |timer, now| {
        timer.set_snooze(length);
        timer.snooze_break(now)
    })
}

/// Where the chosen preset is kept between launches (the Settings tab's
/// preset; the knob, menu and Settings all change the same one).
const SETTINGS_FILE: &str = "settings.json";
const KEY_PRESET: &str = "preset";
const KEY_SNOOZE_MINUTES: &str = "snoozeMinutes";

/// The Settings tab's snooze length (5 minutes unless changed).
fn snooze_minutes(app: &AppHandle) -> u64 {
    app.store(SETTINGS_FILE)
        .ok()
        .and_then(|store| store.get(KEY_SNOOZE_MINUTES))
        .and_then(|v| v.as_u64())
        .filter(|m| SNOOZE_MINUTES.contains(m))
        .unwrap_or(SNOOZE.as_secs() / 60)
}

#[tauri::command]
pub fn set_preset(app: AppHandle, preset: Preset) -> Snapshot {
    let snap = apply(&app, |timer, _now| timer.set_preset(preset));
    // Only saved if the timer accepted it (Idle or Paused).
    if snap.preset == preset {
        if let (Ok(store), Ok(value)) = (app.store(SETTINGS_FILE), serde_json::to_value(preset)) {
            store.set(KEY_PRESET, value);
            let _ = store.save();
        }
    }
    snap
}

/// At launch: the preset chosen last time (the app always launches Idle).
pub fn restore_preset(app: &AppHandle) {
    let saved = app
        .store(SETTINGS_FILE)
        .ok()
        .and_then(|store| store.get(KEY_PRESET))
        .and_then(|value| serde_json::from_value::<Preset>(value).ok());
    if let Some(preset) = saved {
        apply(app, |timer, _now| timer.set_preset(preset));
    }
}

#[tauri::command]
pub fn get_snapshot(app: AppHandle) -> Snapshot {
    apply(&app, |_timer, _now| vec![])
}

#[cfg(test)]
mod tests {
    use super::*;

    const ALL_PRESETS: [Preset; 4] = [
        Preset::Classic,
        Preset::Steady,
        Preset::Deep,
        Preset::Marathon,
    ];

    /// Ticks every 250 ms for `dur`, like the runtime does, and returns every
    /// effect produced along the way.
    fn advance(timer: &mut Timer, now: &mut Instant, dur: Duration) -> Vec<Effect> {
        let end = *now + dur;
        let mut effects = vec![];
        while *now < end {
            *now = (*now + TICK_INTERVAL).min(end);
            effects.extend(timer.tick(*now));
        }
        effects
    }

    fn secs(n: u64) -> Duration {
        Duration::from_secs(n)
    }

    /// A Classic timer that has just entered Break.
    fn in_break(now: &mut Instant) -> Timer {
        let mut timer = Timer::new();
        timer.start(*now);
        advance(&mut timer, now, Preset::Classic.focus());
        assert_eq!(timer.state, State::Break);
        timer
    }

    /// A timer in each non-Idle state, for the "any" row.
    fn in_state(state: State, now: &mut Instant) -> Timer {
        let mut timer = Timer::new();
        timer.start(*now);
        match state {
            State::Idle => timer = Timer::new(),
            State::Focusing => {}
            State::Paused => {
                timer.pause(*now);
            }
            State::Break => timer = in_break(now),
            State::Rested => {
                timer = in_break(now);
                advance(&mut timer, now, Preset::Classic.break_len());
            }
            State::Snoozed => {
                timer = in_break(now);
                timer.snooze_break(*now);
            }
        }
        assert_eq!(timer.state, state);
        timer
    }

    // --- Presets -----------------------------------------------------------

    #[test]
    fn presets_match_the_table() {
        let expected = [(20, 20), (30, 30), (45, 45), (60, 60)];
        for (preset, (focus_min, break_s)) in ALL_PRESETS.into_iter().zip(expected) {
            assert_eq!(preset.focus(), secs(focus_min * 60));
            assert_eq!(preset.break_len(), secs(break_s));
        }
        assert_eq!(Preset::default(), Preset::Classic);
    }

    #[test]
    fn launches_idle_showing_full_focus_time() {
        let timer = Timer::new();
        let snap = timer.snapshot(Instant::now());
        assert_eq!(snap.state, State::Idle);
        assert_eq!(snap.preset, Preset::Classic);
        assert_eq!(snap.remaining_secs, 20 * 60);
    }

    // --- State table, one test per row --------------------------------------

    #[test]
    fn row_idle_start_goes_to_focusing_with_full_focus_time() {
        let now = Instant::now();
        let mut timer = Timer::new();
        let effects = timer.start(now);
        assert_eq!(timer.state, State::Focusing);
        assert_eq!(timer.ends_at, Some(now + Preset::Classic.focus()));
        assert_eq!(effects, vec![]);
    }

    #[test]
    fn row_focusing_pause_goes_to_paused_and_stores_remaining() {
        let mut now = Instant::now();
        let mut timer = Timer::new();
        timer.start(now);
        advance(&mut timer, &mut now, secs(90));
        let effects = timer.pause(now);
        assert_eq!(timer.state, State::Paused);
        assert_eq!(timer.paused_remaining, secs(20 * 60 - 90));
        assert_eq!(effects, vec![]);

        // The stored time does not run down while paused.
        advance(&mut timer, &mut now, secs(60));
        assert_eq!(timer.state, State::Paused);
        assert_eq!(timer.snapshot(now).remaining_secs, 20 * 60 - 90);
    }

    #[test]
    fn row_paused_resume_goes_to_focusing_with_stored_remaining() {
        let mut now = Instant::now();
        let mut timer = Timer::new();
        timer.start(now);
        advance(&mut timer, &mut now, secs(90));
        timer.pause(now);
        advance(&mut timer, &mut now, secs(60));

        let effects = timer.resume(now);
        assert_eq!(timer.state, State::Focusing);
        assert_eq!(timer.ends_at, Some(now + secs(20 * 60 - 90)));
        assert_eq!(effects, vec![]);
    }

    #[test]
    fn row_focusing_countdown_hits_zero_goes_to_break() {
        let mut now = Instant::now();
        let mut timer = Timer::new();
        timer.start(now);

        // Still focusing one tick before the end.
        let early = advance(
            &mut timer,
            &mut now,
            Preset::Classic.focus() - TICK_INTERVAL,
        );
        assert_eq!(timer.state, State::Focusing);
        assert_eq!(early, vec![]);

        let effects = advance(&mut timer, &mut now, TICK_INTERVAL);
        assert_eq!(timer.state, State::Break);
        assert_eq!(
            effects,
            vec![Effect::ShowPopup, Effect::Chime(Chime::BreakStart)]
        );
        assert_eq!(timer.snapshot(now).remaining_secs, 20);
    }

    #[test]
    fn row_break_countdown_hits_zero_goes_to_rested() {
        let mut now = Instant::now();
        let mut timer = in_break(&mut now);

        let early = advance(&mut timer, &mut now, secs(20) - TICK_INTERVAL);
        assert_eq!(timer.state, State::Break);
        assert_eq!(early, vec![]);

        let effects = advance(&mut timer, &mut now, TICK_INTERVAL);
        assert_eq!(timer.state, State::Rested);
        assert_eq!(
            effects,
            vec![
                Effect::Log(LogKind::Completed),
                Effect::Chime(Chime::BreakEnd)
            ]
        );
    }

    #[test]
    fn row_rested_goes_to_idle_after_1200_ms() {
        let mut now = Instant::now();
        let mut timer = in_state(State::Rested, &mut now);

        let early = advance(&mut timer, &mut now, Duration::from_millis(1000));
        assert_eq!(timer.state, State::Rested);
        assert_eq!(early, vec![]);

        let effects = advance(&mut timer, &mut now, Duration::from_millis(200));
        assert_eq!(timer.state, State::Idle);
        assert_eq!(effects, vec![Effect::HidePopup]);
        // Never starts on its own after a break.
        assert_eq!(advance(&mut timer, &mut now, secs(60)), vec![]);
        assert_eq!(timer.state, State::Idle);
        assert_eq!(timer.snapshot(now).remaining_secs, 20 * 60);
    }

    #[test]
    fn row_break_skip_goes_to_idle() {
        let mut now = Instant::now();
        let mut timer = in_break(&mut now);
        advance(&mut timer, &mut now, secs(5));

        let effects = timer.skip_break(now);
        assert_eq!(timer.state, State::Idle);
        assert_eq!(
            effects,
            vec![Effect::Log(LogKind::Skipped), Effect::HidePopup]
        );
    }

    #[test]
    fn snooze_uses_the_chosen_length() {
        for minutes in SNOOZE_MINUTES {
            let mut now = Instant::now();
            let mut timer = in_break(&mut now);
            timer.set_snooze(secs(minutes * 60));
            timer.snooze_break(now);
            assert_eq!(timer.snapshot(now).remaining_secs, minutes * 60);
            assert_eq!(timer.snapshot(now).total_secs, minutes * 60);
            // The break comes back when that runs out, not before.
            assert_eq!(advance(&mut timer, &mut now, secs(minutes * 60) - TICK_INTERVAL), vec![]);
            assert_eq!(timer.state, State::Snoozed);
            advance(&mut timer, &mut now, TICK_INTERVAL);
            assert_eq!(timer.state, State::Break);
        }
    }

    #[test]
    fn row_break_snooze_goes_to_snoozed_for_five_minutes() {
        let mut now = Instant::now();
        let mut timer = in_break(&mut now);
        advance(&mut timer, &mut now, secs(5));

        let effects = timer.snooze_break(now);
        assert_eq!(timer.state, State::Snoozed);
        assert_eq!(timer.ends_at, Some(now + secs(5 * 60)));
        assert_eq!(
            effects,
            vec![Effect::Log(LogKind::Snoozed), Effect::HidePopup]
        );
        // The 5:00 countdown is what the widget shows.
        assert_eq!(timer.snapshot(now).remaining_secs, 5 * 60);
    }

    #[test]
    fn row_snoozed_countdown_hits_zero_goes_to_break() {
        let mut now = Instant::now();
        let mut timer = in_state(State::Snoozed, &mut now);

        let early = advance(&mut timer, &mut now, SNOOZE - TICK_INTERVAL);
        assert_eq!(timer.state, State::Snoozed);
        assert_eq!(early, vec![]);

        // Same as Focusing → Break, with a full-length break.
        let effects = advance(&mut timer, &mut now, TICK_INTERVAL);
        assert_eq!(timer.state, State::Break);
        assert_eq!(
            effects,
            vec![Effect::ShowPopup, Effect::Chime(Chime::BreakStart)]
        );
        assert_eq!(timer.snapshot(now).remaining_secs, 20);
    }

    #[test]
    fn row_any_state_sleep_goes_to_idle_without_logging() {
        for state in [
            State::Focusing,
            State::Paused,
            State::Break,
            State::Rested,
            State::Snoozed,
        ] {
            let mut now = Instant::now();
            let mut timer = in_state(state, &mut now);
            timer.tick(now);

            now += SLEEP_GAP + secs(1);
            let effects = timer.tick(now);
            assert_eq!(timer.state, State::Idle, "from {state:?}");
            assert_eq!(effects, vec![Effect::HidePopup], "from {state:?}");
            // The partial block is discarded: back to the full focus time.
            assert_eq!(timer.snapshot(now).remaining_secs, 20 * 60);
        }
    }

    // --- Sleep detection edges ----------------------------------------------

    #[test]
    fn sleep_while_idle_changes_nothing() {
        let mut now = Instant::now();
        let mut timer = Timer::new();
        timer.tick(now);
        now += SLEEP_GAP + secs(1);
        assert_eq!(timer.tick(now), vec![]);
        assert_eq!(timer.state, State::Idle);
    }

    #[test]
    fn a_gap_of_exactly_120_s_is_not_sleep() {
        let mut now = Instant::now();
        let mut timer = Timer::new();
        timer.start(now);
        timer.tick(now);
        now += SLEEP_GAP;
        assert_eq!(timer.tick(now), vec![]);
        assert_eq!(timer.state, State::Focusing);
    }

    #[test]
    fn sleep_past_the_end_of_a_block_does_not_start_a_break() {
        let mut now = Instant::now();
        let mut timer = Timer::new();
        timer.start(now);
        timer.tick(now);
        now += Preset::Classic.focus() + secs(600);
        assert_eq!(timer.tick(now), vec![Effect::HidePopup]);
        assert_eq!(timer.state, State::Idle);
    }

    // --- Preset rules --------------------------------------------------------

    #[test]
    fn preset_changes_while_idle() {
        let now = Instant::now();
        let mut timer = Timer::new();
        timer.set_preset(Preset::Deep);
        assert_eq!(timer.preset, Preset::Deep);
        assert_eq!(timer.state, State::Idle);
        assert_eq!(timer.snapshot(now).remaining_secs, 45 * 60);
    }

    #[test]
    fn preset_change_while_paused_resets_to_full_focus_time() {
        let mut now = Instant::now();
        let mut timer = in_state(State::Paused, &mut now);
        timer.set_preset(Preset::Steady);
        assert_eq!(timer.state, State::Paused);
        assert_eq!(timer.preset, Preset::Steady);
        assert_eq!(timer.snapshot(now).remaining_secs, 30 * 60);

        timer.resume(now);
        assert_eq!(timer.ends_at, Some(now + Preset::Steady.focus()));
    }

    #[test]
    fn selecting_the_current_preset_while_paused_keeps_the_countdown() {
        let mut now = Instant::now();
        let mut timer = Timer::new();
        timer.start(now);
        advance(&mut timer, &mut now, secs(90));
        timer.pause(now);
        timer.set_preset(Preset::Classic);
        assert_eq!(timer.snapshot(now).remaining_secs, 20 * 60 - 90);
    }

    #[test]
    fn preset_is_locked_outside_idle_and_paused() {
        for state in [State::Focusing, State::Break, State::Rested, State::Snoozed] {
            let mut now = Instant::now();
            let mut timer = in_state(state, &mut now);
            let before = timer.snapshot(now);
            assert_eq!(timer.set_preset(Preset::Marathon), vec![]);
            assert_eq!(timer.snapshot(now), before, "in {state:?}");
        }
    }

    #[test]
    fn break_length_follows_the_preset() {
        for preset in ALL_PRESETS {
            let mut now = Instant::now();
            let mut timer = Timer::new();
            timer.set_preset(preset);
            timer.start(now);
            advance(&mut timer, &mut now, preset.focus());
            assert_eq!(timer.state, State::Break);
            assert_eq!(
                timer.snapshot(now).remaining_secs,
                preset.break_len().as_secs()
            );
        }
    }

    // --- Commands with no row in the table are ignored ------------------------

    #[test]
    fn toggle_starts_pauses_and_resumes_and_leaves_breaks_alone() {
        let expected = [
            (State::Idle, State::Focusing),
            (State::Focusing, State::Paused),
            (State::Paused, State::Focusing),
            (State::Break, State::Break),
            (State::Rested, State::Rested),
            (State::Snoozed, State::Snoozed),
        ];
        for (from, to) in expected {
            let mut now = Instant::now();
            let mut timer = in_state(from, &mut now);
            assert_eq!(timer.toggle(now), vec![], "from {from:?}");
            assert_eq!(timer.state, to, "from {from:?}");
        }
    }

    #[test]
    fn row_reset_goes_to_idle_from_a_started_block_without_logging() {
        for state in [State::Focusing, State::Paused, State::Snoozed] {
            let mut now = Instant::now();
            let mut timer = in_state(state, &mut now);
            advance(&mut timer, &mut now, secs(2));
            assert_eq!(timer.reset(now), vec![], "from {state:?}");
            assert_eq!(timer.state, State::Idle, "from {state:?}");
            // Back to the full focus time; nothing keeps counting.
            assert_eq!(timer.snapshot(now).remaining_secs, 20 * 60);
            assert_eq!(advance(&mut timer, &mut now, secs(60)), vec![]);
            assert_eq!(timer.state, State::Idle);
        }
    }

    #[test]
    fn reset_leaves_idle_and_breaks_alone() {
        for state in [State::Idle, State::Break, State::Rested] {
            let mut now = Instant::now();
            let mut timer = in_state(state, &mut now);
            let before = timer.snapshot(now);
            assert_eq!(timer.reset(now), vec![], "in {state:?}");
            assert_eq!(timer.snapshot(now), before, "in {state:?}");
        }
    }

    #[test]
    fn commands_are_ignored_in_states_with_no_matching_row() {
        type Command = fn(&mut Timer, Instant) -> Vec<Effect>;
        let commands: [(&str, Command, State); 5] = [
            ("start", Timer::start, State::Idle),
            ("pause", Timer::pause, State::Focusing),
            ("resume", Timer::resume, State::Paused),
            ("skip_break", Timer::skip_break, State::Break),
            ("snooze_break", Timer::snooze_break, State::Break),
        ];
        let states = [
            State::Idle,
            State::Focusing,
            State::Paused,
            State::Break,
            State::Rested,
            State::Snoozed,
        ];
        for (name, command, valid_in) in commands {
            for state in states.into_iter().filter(|s| *s != valid_in) {
                let mut now = Instant::now();
                let mut timer = in_state(state, &mut now);
                let before = timer.snapshot(now);
                assert_eq!(command(&mut timer, now), vec![], "{name} in {state:?}");
                assert_eq!(timer.snapshot(now), before, "{name} in {state:?}");
            }
        }
    }

    // --- Countdown and events -------------------------------------------------

    #[test]
    fn a_60_minute_block_stays_exact_with_uneven_ticks() {
        // Marathon: 60 minutes. Ticks arrive every 250 ms give or take up to
        // 200 ms (a busy or throttled machine), never 120 s apart (sleep).
        let start = Instant::now();
        let mut now = start;
        let mut timer = Timer::new();
        timer.set_preset(Preset::Marathon);
        timer.start(now);
        let mut seed: u64 = 42;
        let mut break_at = None;
        while break_at.is_none() {
            seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
            let jitter = (seed >> 33) % 400; // 0..400 ms
            now += Duration::from_millis(50 + jitter);
            let effects = timer.tick(now);
            if timer.state == State::Focusing {
                // Shown time = the real time left, rounded up: never off by a second.
                let left = (Duration::from_secs(3600) - (now - start)).as_millis().div_ceil(1000);
                assert_eq!(timer.snapshot(now).remaining_secs as u128, left);
            }
            if effects.contains(&Effect::ShowPopup) {
                break_at = Some(now - start);
            }
        }
        // The break starts at 60:00, within one (late) tick.
        let late = break_at.unwrap() - Duration::from_secs(3600);
        assert!(late < Duration::from_millis(450), "{late:?}");
    }

    #[test]
    fn countdown_derives_from_the_deadline_not_from_tick_count() {
        let now = Instant::now();
        let mut timer = Timer::new();
        timer.start(now);
        // No ticks at all in between: the remaining time is still right.
        assert_eq!(
            timer.snapshot(now + secs(100)).remaining_secs,
            20 * 60 - 100
        );
    }

    #[test]
    fn displayed_seconds_round_up() {
        let now = Instant::now();
        let mut timer = Timer::new();
        timer.start(now);
        let at = |ms: u64| {
            timer
                .snapshot(now + Duration::from_millis(ms))
                .remaining_secs
        };
        assert_eq!(at(0), 1200);
        assert_eq!(at(1), 1200);
        assert_eq!(at(1000), 1199);
        assert_eq!(at(1001), 1199);
    }

    #[test]
    fn tick_event_fires_once_per_displayed_second() {
        let mut now = Instant::now();
        let mut timer = Timer::new();
        timer.start(now);
        let mut emitted = timer.snapshot(now);
        let mut ticks = 0;
        for _ in 0..40 {
            now += TICK_INTERVAL;
            timer.tick(now);
            let next = timer.snapshot(now);
            let (state, tick) = events_for(&emitted, &next);
            assert!(!state);
            ticks += u32::from(tick);
            emitted = next;
        }
        // 40 internal ticks = 10 s = 10 tick events.
        assert_eq!(ticks, 10);
    }

    #[test]
    fn state_event_fires_on_transitions_and_preset_changes() {
        let now = Instant::now();
        let mut timer = Timer::new();
        let idle = timer.snapshot(now);

        timer.set_preset(Preset::Deep);
        let deep = timer.snapshot(now);
        assert_eq!(events_for(&idle, &deep), (true, true));

        timer.start(now);
        let focusing = timer.snapshot(now);
        assert_eq!(events_for(&deep, &focusing), (true, false));

        assert_eq!(events_for(&focusing, &focusing), (false, false));
    }

    #[test]
    fn total_secs_is_the_full_length_of_the_current_countdown() {
        let expected = [
            (State::Idle, 20 * 60),
            (State::Focusing, 20 * 60),
            (State::Paused, 20 * 60),
            (State::Break, 20),
            (State::Rested, 0),
            (State::Snoozed, 5 * 60),
        ];
        for (state, total) in expected {
            let mut now = Instant::now();
            let timer = in_state(state, &mut now);
            assert_eq!(timer.snapshot(now).total_secs, total, "in {state:?}");
        }
    }

    #[test]
    fn snapshot_serialises_for_the_frontend() {
        let json = serde_json::to_value(Timer::new().snapshot(Instant::now())).unwrap();
        assert_eq!(
            json,
            serde_json::json!({
                "state": "idle",
                "preset": "classic",
                "remainingSecs": 1200,
                "totalSecs": 1200
            })
        );
        let preset: Preset = serde_json::from_str("\"marathon\"").unwrap();
        assert_eq!(preset, Preset::Marathon);
    }
}
