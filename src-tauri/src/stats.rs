//! Stats (SPEC: Stats): an append-only log of break events plus the days the
//! app was used. Everything else (protected time, counts, goal, streak, the
//! week strip) is derived from those two.
//!
//! The rules live in `Log`, which is pure and unit-tested; the functions at the
//! bottom load and save it in tauri-plugin-store (`stats.json`).

use std::collections::BTreeSet;
use std::sync::Mutex;

use chrono::{DateTime, Datelike, Days, FixedOffset, Local, NaiveDate};
use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Emitter};
use tauri_plugin_store::StoreExt;

use crate::timer::{LogKind, Preset};

const STORE_FILE: &str = "stats.json";
const KEY_EVENTS: &str = "events";
const KEY_ACTIVE_DAYS: &str = "activeDays";

/// The goal lives with the other settings.
const SETTINGS_FILE: &str = "settings.json";
const KEY_GOAL_HOURS: &str = "goalHours";
const GOAL_HOURS: [u32; 3] = [2, 4, 6];
const DEFAULT_GOAL_HOURS: u32 = 4;

/// Events and active days older than this are pruned on launch.
const KEEP_DAYS: u64 = 90;

/// Sent whenever the log changes, so an open Stats tab can refresh.
pub const EVENT_STATS: &str = "stats://changed";

/// One break, as logged. Field names follow the spec's data model.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BreakEvent {
    /// ISO 8601 with the local offset included.
    pub at: String,
    pub kind: LogKind,
    pub preset: Preset,
    /// 0 unless `kind` is completed.
    pub credited_minutes: u32,
}

/// Protected time earned by a break. A completed break credits the whole focus
/// block before it; a skipped break nothing. A snooze earns nothing itself,
/// and when the snoozed break later completes it credits the original block
/// only, never the snooze time.
pub fn credit(kind: LogKind, preset: Preset) -> u32 {
    match kind {
        LogKind::Completed => preset.minutes() as u32,
        LogKind::Skipped | LogKind::Snoozed => 0,
    }
}

pub fn event(kind: LogKind, preset: Preset, at: DateTime<FixedOffset>) -> BreakEvent {
    BreakEvent {
        at: at.to_rfc3339(),
        kind,
        preset,
        credited_minutes: credit(kind, preset),
    }
}

/// The local date an event happened on, in the offset it was logged with: the
/// break counts for the day it completed on, where the user was.
fn date_of(event: &BreakEvent) -> Option<NaiveDate> {
    DateTime::parse_from_rfc3339(&event.at)
        .ok()
        .map(|at| at.date_naive())
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum DayStatus {
    /// Protected time reached the goal.
    Hit,
    /// The app was used but the goal wasn't reached.
    Missed,
    /// No launch and no breaks: neither extends nor breaks a streak.
    Inactive,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize)]
pub struct Counts {
    pub completed: u32,
    pub skipped: u32,
    pub snoozed: u32,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Log {
    pub events: Vec<BreakEvent>,
    pub active_days: BTreeSet<NaiveDate>,
}

impl Log {
    /// Appends a break event. Its day counts as active too.
    // SPEC-GAP: the spec records an active day on each launch. A day the app
    // was used on without being launched (left running past midnight) would
    // then never be active, even with breaks logged; so logging a break also
    // marks its day active.
    pub fn record(&mut self, event: BreakEvent) {
        if let Some(day) = date_of(&event) {
            self.active_days.insert(day);
        }
        self.events.push(event);
    }

    pub fn mark_active(&mut self, day: NaiveDate) {
        self.active_days.insert(day);
    }

    /// Keeps the last 90 days (today and the 89 before it).
    pub fn prune(&mut self, today: NaiveDate) {
        let Some(first_kept) = today.checked_sub_days(Days::new(KEEP_DAYS - 1)) else {
            return;
        };
        self.events
            .retain(|e| date_of(e).is_some_and(|d| d >= first_kept));
        self.active_days.retain(|d| *d >= first_kept);
    }

    fn on(&self, day: NaiveDate) -> impl Iterator<Item = &BreakEvent> {
        self.events.iter().filter(move |e| date_of(e) == Some(day))
    }

    pub fn protected_minutes(&self, day: NaiveDate) -> u32 {
        self.on(day).map(|e| e.credited_minutes).sum()
    }

    pub fn counts(&self, day: NaiveDate) -> Counts {
        let mut counts = Counts::default();
        for e in self.on(day) {
            match e.kind {
                LogKind::Completed => counts.completed += 1,
                LogKind::Skipped => counts.skipped += 1,
                LogKind::Snoozed => counts.snoozed += 1,
            }
        }
        counts
    }

    fn is_active(&self, day: NaiveDate) -> bool {
        self.active_days.contains(&day) || self.on(day).next().is_some()
    }

    /// A day hits the goal when its protected time is at least the goal.
    pub fn status(&self, day: NaiveDate, goal_minutes: u32) -> DayStatus {
        if self.protected_minutes(day) >= goal_minutes {
            DayStatus::Hit
        } else if self.is_active(day) {
            DayStatus::Missed
        } else {
            DayStatus::Inactive
        }
    }

    /// Consecutive active days that hit the goal, counting back from today.
    /// Inactive days are skipped; an active day below the goal ends it.
    // SPEC-GAP: today isn't over, so today below the goal doesn't end the
    // streak (it would reset to 0 every morning); it only adds once it hits.
    pub fn streak(&self, today: NaiveDate, goal_minutes: u32) -> u32 {
        let mut streak = 0;
        if self.status(today, goal_minutes) == DayStatus::Hit {
            streak += 1;
        }
        let Some(oldest) = self.active_days.iter().next().copied() else {
            return streak;
        };
        let mut day = today;
        while let Some(before) = day.pred_opt() {
            day = before;
            if day < oldest {
                break;
            }
            match self.status(day, goal_minutes) {
                DayStatus::Hit => streak += 1,
                DayStatus::Missed => break,
                DayStatus::Inactive => {}
            }
        }
        streak
    }

    /// The last seven days, oldest first, ending today.
    pub fn week(&self, today: NaiveDate, goal_minutes: u32) -> Vec<(NaiveDate, DayStatus)> {
        (0..7u64)
            .rev()
            .filter_map(|back| today.checked_sub_days(Days::new(back)))
            .map(|day| (day, self.status(day, goal_minutes)))
            .collect()
    }
}

// ---------------------------------------------------------------------------
// Store
// ---------------------------------------------------------------------------

/// Load-change-save happens from the timer thread and from commands.
static LOCK: Mutex<()> = Mutex::new(());

fn load(app: &AppHandle) -> Log {
    let Ok(store) = app.store(STORE_FILE) else {
        return Log::default();
    };
    let events = store
        .get(KEY_EVENTS)
        .and_then(|v| serde_json::from_value::<Vec<BreakEvent>>(v).ok())
        .unwrap_or_default();
    let active_days = store
        .get(KEY_ACTIVE_DAYS)
        .and_then(|v| serde_json::from_value::<Vec<String>>(v).ok())
        .unwrap_or_default()
        .iter()
        .filter_map(|d| NaiveDate::parse_from_str(d, "%Y-%m-%d").ok())
        .collect();
    Log { events, active_days }
}

fn save(app: &AppHandle, log: &Log) {
    let Ok(store) = app.store(STORE_FILE) else {
        return;
    };
    // ActiveDay is 'YYYY-MM-DD'.
    let days: Vec<String> = log.active_days.iter().map(|d| d.format("%Y-%m-%d").to_string()).collect();
    if let (Ok(events), Ok(days)) = (serde_json::to_value(&log.events), serde_json::to_value(days)) {
        store.set(KEY_EVENTS, events);
        store.set(KEY_ACTIVE_DAYS, days);
        let _ = store.save();
    }
}

fn today() -> NaiveDate {
    Local::now().date_naive()
}

/// On launch: prune anything older than 90 days and record today as active.
pub fn on_launch(app: &AppHandle) {
    let _guard = LOCK.lock().unwrap();
    let mut log = load(app);
    log.prune(today());
    log.mark_active(today());
    save(app, &log);
}

/// Logs a break event (from the timer's `Log` effect).
pub fn record(app: &AppHandle, kind: LogKind, preset: Preset) {
    {
        let _guard = LOCK.lock().unwrap();
        let mut log = load(app);
        log.record(event(kind, preset, Local::now().fixed_offset()));
        save(app, &log);
    }
    let _ = app.emit(EVENT_STATS, ());
}

fn goal_minutes(app: &AppHandle) -> u32 {
    let hours = app
        .store(SETTINGS_FILE)
        .ok()
        .and_then(|store| store.get(KEY_GOAL_HOURS))
        .and_then(|v| v.as_u64())
        .map(|h| h as u32)
        .filter(|h| GOAL_HOURS.contains(h))
        .unwrap_or(DEFAULT_GOAL_HOURS);
    hours * 60
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct WeekDay {
    /// 'YYYY-MM-DD'
    date: String,
    /// "Mon", "Tue", ...
    weekday: String,
    status: DayStatus,
}

/// Everything the Stats tab shows.
#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct StatsView {
    protected_minutes: u32,
    goal_minutes: u32,
    #[serde(flatten)]
    counts: Counts,
    streak: u32,
    week: Vec<WeekDay>,
}

#[tauri::command]
pub fn get_stats(app: AppHandle) -> StatsView {
    let log = {
        let _guard = LOCK.lock().unwrap();
        load(&app)
    };
    let (today, goal) = (today(), goal_minutes(&app));
    StatsView {
        protected_minutes: log.protected_minutes(today),
        goal_minutes: goal,
        counts: log.counts(today),
        streak: log.streak(today, goal),
        week: log
            .week(today, goal)
            .into_iter()
            .map(|(day, status)| WeekDay {
                date: day.format("%Y-%m-%d").to_string(),
                weekday: format!("{:?}", day.weekday()),
                status,
            })
            .collect(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::timer::{Effect, Timer};
    use std::time::{Duration, Instant};

    const GOAL: u32 = 4 * 60;

    fn day(s: &str) -> NaiveDate {
        NaiveDate::parse_from_str(s, "%Y-%m-%d").unwrap()
    }

    fn at(s: &str) -> DateTime<FixedOffset> {
        DateTime::parse_from_rfc3339(s).unwrap()
    }

    /// A completed Classic break at noon local time (UTC+8) on `date`.
    fn completed_on(log: &mut Log, date: &str, preset: Preset) {
        log.record(event(LogKind::Completed, preset, at(&format!("{date}T12:00:00+08:00"))));
    }

    /// Hits a 4 h goal with 12 Classic breaks (12 x 20 min).
    fn hit(log: &mut Log, date: &str) {
        for _ in 0..12 {
            completed_on(log, date, Preset::Classic);
        }
    }

    /// Runs the real timer with `actions` and logs its `Log` effects, the way
    /// the app does. Returns the log.
    fn run_timer(actions: impl FnOnce(&mut Timer, &mut Instant, &mut Vec<Effect>)) -> Log {
        let mut timer = Timer::new();
        let mut now = Instant::now();
        let mut effects = vec![];
        actions(&mut timer, &mut now, &mut effects);
        let mut log = Log::default();
        let when = at("2026-11-13T15:00:00+08:00");
        for effect in effects {
            if let Effect::Log(kind) = effect {
                log.record(event(kind, timer.snapshot(now).preset, when));
            }
        }
        log
    }

    fn tick_for(timer: &mut Timer, now: &mut Instant, dur: Duration, effects: &mut Vec<Effect>) {
        let end = *now + dur;
        while *now < end {
            *now += Duration::from_millis(250);
            effects.extend(timer.tick(*now));
        }
    }

    const FOCUS: Duration = Duration::from_secs(20 * 60);
    const BREAK: Duration = Duration::from_secs(20);
    const SNOOZE: Duration = Duration::from_secs(5 * 60);

    // --- Crediting rules ---------------------------------------------------------

    #[test]
    fn a_completed_break_credits_the_whole_focus_block() {
        assert_eq!(credit(LogKind::Completed, Preset::Classic), 20);
        assert_eq!(credit(LogKind::Completed, Preset::Steady), 30);
        assert_eq!(credit(LogKind::Completed, Preset::Deep), 45);
        assert_eq!(credit(LogKind::Completed, Preset::Marathon), 60);

        // Through the real timer: focus, break, break runs out.
        let log = run_timer(|t, now, fx| {
            t.start(*now);
            tick_for(t, now, FOCUS + BREAK, fx);
        });
        assert_eq!(log.protected_minutes(day("2026-11-13")), 20);
        assert_eq!(log.counts(day("2026-11-13")).completed, 1);
    }

    #[test]
    fn a_skipped_break_credits_nothing() {
        assert_eq!(credit(LogKind::Skipped, Preset::Marathon), 0);
        let log = run_timer(|t, now, fx| {
            t.start(*now);
            tick_for(t, now, FOCUS, fx);
            fx.extend(t.skip_break(*now));
        });
        assert_eq!(log.protected_minutes(day("2026-11-13")), 0);
        assert_eq!(log.counts(day("2026-11-13")).skipped, 1);
    }

    #[test]
    fn snoozed_then_completed_credits_the_original_block_only() {
        assert_eq!(credit(LogKind::Snoozed, Preset::Classic), 0);
        let log = run_timer(|t, now, fx| {
            t.start(*now);
            tick_for(t, now, FOCUS, fx);
            fx.extend(t.snooze_break(*now));
            tick_for(t, now, SNOOZE + BREAK, fx);
        });
        let today = day("2026-11-13");
        // 20 minutes, not 25: the snooze time is never added.
        assert_eq!(log.protected_minutes(today), 20);
        let c = log.counts(today);
        assert_eq!((c.snoozed, c.completed), (1, 1));
    }

    #[test]
    fn snoozed_then_skipped_credits_nothing() {
        let log = run_timer(|t, now, fx| {
            t.start(*now);
            tick_for(t, now, FOCUS, fx);
            fx.extend(t.snooze_break(*now));
            tick_for(t, now, SNOOZE, fx);
            fx.extend(t.skip_break(*now));
        });
        assert_eq!(log.protected_minutes(day("2026-11-13")), 0);
    }

    #[test]
    fn a_paused_block_earns_no_credit_until_it_completes() {
        // Paused partway, then left: nothing logged.
        let log = run_timer(|t, now, fx| {
            t.start(*now);
            tick_for(t, now, FOCUS / 2, fx);
            fx.extend(t.pause(*now));
            tick_for(t, now, FOCUS, fx);
        });
        assert_eq!(log.events, vec![]);
    }

    #[test]
    fn a_reset_block_earns_no_credit() {
        let log = run_timer(|t, now, fx| {
            t.start(*now);
            tick_for(t, now, FOCUS / 2, fx);
            fx.extend(t.reset(*now));
            tick_for(t, now, FOCUS, fx);
        });
        assert_eq!(log.events, vec![]);
    }

    #[test]
    fn a_block_slept_through_earns_no_credit() {
        let log = run_timer(|t, now, fx| {
            t.start(*now);
            tick_for(t, now, FOCUS / 2, fx);
            *now += Duration::from_secs(600); // asleep: no ticks for 10 minutes
            fx.extend(t.tick(*now));
            tick_for(t, now, FOCUS, fx);
        });
        assert_eq!(log.events, vec![]);
    }

    #[test]
    fn credit_goes_to_the_local_date_the_break_completed_on() {
        let mut log = Log::default();
        // Just before and just after local midnight (UTC+8).
        log.record(event(LogKind::Completed, Preset::Classic, at("2026-11-13T23:59:50+08:00")));
        log.record(event(LogKind::Completed, Preset::Deep, at("2026-11-14T00:00:10+08:00")));
        assert_eq!(log.protected_minutes(day("2026-11-13")), 20);
        // In UTC both breaks were on the 13th (15:59:50Z and 16:00:10Z); the
        // second still counts for the 14th, the local date it completed on.
        assert_eq!(log.protected_minutes(day("2026-11-14")), 45);
    }

    #[test]
    fn events_serialise_with_the_specs_field_names() {
        let e = event(LogKind::Completed, Preset::Deep, at("2026-11-13T09:30:00+08:00"));
        assert_eq!(
            serde_json::to_value(&e).unwrap(),
            serde_json::json!({
                "at": "2026-11-13T09:30:00+08:00",
                "kind": "completed",
                "preset": "deep",
                "creditedMinutes": 45
            })
        );
    }

    // --- Goal --------------------------------------------------------------------

    #[test]
    fn a_day_hits_the_goal_at_exactly_the_goal() {
        let mut log = Log::default();
        for _ in 0..11 {
            completed_on(&mut log, "2026-11-13", Preset::Classic);
        }
        assert_eq!(log.status(day("2026-11-13"), GOAL), DayStatus::Missed); // 3h 40m
        completed_on(&mut log, "2026-11-13", Preset::Classic);
        assert_eq!(log.status(day("2026-11-13"), GOAL), DayStatus::Hit); // 4h
        // A smaller goal is hit sooner.
        assert_eq!(log.status(day("2026-11-13"), 2 * 60), DayStatus::Hit);
    }

    // --- Streak ------------------------------------------------------------------

    #[test]
    fn streak_counts_consecutive_active_days_that_hit_the_goal() {
        let mut log = Log::default();
        for d in ["2026-11-10", "2026-11-11", "2026-11-12", "2026-11-13"] {
            hit(&mut log, d);
        }
        assert_eq!(log.streak(day("2026-11-13"), GOAL), 4);
    }

    #[test]
    fn streak_ignores_days_without_a_launch() {
        let mut log = Log::default();
        hit(&mut log, "2026-11-08");
        // The 9th to the 11th: never launched.
        hit(&mut log, "2026-11-12");
        hit(&mut log, "2026-11-13");
        assert_eq!(log.status(day("2026-11-10"), GOAL), DayStatus::Inactive);
        assert_eq!(log.streak(day("2026-11-13"), GOAL), 3);
    }

    #[test]
    fn streak_resets_on_an_active_day_below_the_goal() {
        let mut log = Log::default();
        hit(&mut log, "2026-11-10");
        hit(&mut log, "2026-11-11");
        // Launched on the 12th, but only one break: active, missed.
        log.mark_active(day("2026-11-12"));
        completed_on(&mut log, "2026-11-12", Preset::Classic);
        hit(&mut log, "2026-11-13");
        assert_eq!(log.status(day("2026-11-12"), GOAL), DayStatus::Missed);
        assert_eq!(log.streak(day("2026-11-13"), GOAL), 1);
        // A launch with no breaks at all also counts as a missed day, once
        // that day is over (on the day itself it is still in progress).
        let mut log = Log::default();
        hit(&mut log, "2026-11-11");
        log.mark_active(day("2026-11-12"));
        assert_eq!(log.streak(day("2026-11-12"), GOAL), 1);
        assert_eq!(log.streak(day("2026-11-13"), GOAL), 0);
    }

    #[test]
    fn today_below_the_goal_does_not_break_the_streak_yet() {
        let mut log = Log::default();
        hit(&mut log, "2026-11-11");
        hit(&mut log, "2026-11-12");
        log.mark_active(day("2026-11-13")); // launched today, no breaks yet
        assert_eq!(log.streak(day("2026-11-13"), GOAL), 2);
        hit(&mut log, "2026-11-13");
        assert_eq!(log.streak(day("2026-11-13"), GOAL), 3);
    }

    #[test]
    fn no_history_means_no_streak() {
        assert_eq!(Log::default().streak(day("2026-11-13"), GOAL), 0);
    }

    // --- Week strip --------------------------------------------------------------

    #[test]
    fn week_strip_shows_the_last_seven_days_ending_today() {
        let mut log = Log::default();
        hit(&mut log, "2026-11-07");
        log.mark_active(day("2026-11-10")); // active, missed
        hit(&mut log, "2026-11-13");
        let week = log.week(day("2026-11-13"), GOAL);
        assert_eq!(week.len(), 7);
        assert_eq!(week[0], (day("2026-11-07"), DayStatus::Hit));
        assert_eq!(week[3], (day("2026-11-10"), DayStatus::Missed));
        assert_eq!(week[4].1, DayStatus::Inactive);
        assert_eq!(week[6], (day("2026-11-13"), DayStatus::Hit));
    }

    // --- Pruning -----------------------------------------------------------------

    #[test]
    fn pruning_keeps_the_last_90_days() {
        let mut log = Log::default();
        completed_on(&mut log, "2026-08-15", Preset::Classic); // 90 days back: kept
        completed_on(&mut log, "2026-08-14", Preset::Classic); // 91 days back: gone
        log.mark_active(day("2026-08-14"));
        log.mark_active(day("2026-11-13"));
        log.prune(day("2026-11-12"));
        assert_eq!(log.events.len(), 1);
        assert_eq!(log.protected_minutes(day("2026-08-15")), 20);
        assert!(!log.active_days.contains(&day("2026-08-14")));
        assert!(log.active_days.contains(&day("2026-08-15")));
    }

    #[test]
    fn active_days_store_as_plain_dates() {
        let log = Log {
            events: vec![],
            active_days: [day("2026-11-13")].into_iter().collect(),
        };
        let days: Vec<String> = log.active_days.iter().map(|d| d.format("%Y-%m-%d").to_string()).collect();
        assert_eq!(days, vec!["2026-11-13"]);
    }
}
