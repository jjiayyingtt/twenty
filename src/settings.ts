// Settings, kept in tauri-plugin-store (settings.json) and shared live by every
// window: a change made anywhere (the Settings tab, or Rust) reaches all of
// them through the store's change events, so settings take effect at once.
//
// Not here: the preset (owned by the timer, which saves it), the widget's
// position and size (Rust), and launch on startup (the autostart plugin).
//
// Keys of removed settings are deleted from the file on launch (OBSOLETE).
import { load, type Store } from "@tauri-apps/plugin-store";
import { reactive } from "vue";

export const CHIMES = ["bell", "glass", "wood", "soft"] as const;
export type Chime = (typeof CHIMES)[number];

/** What a click outside the break popup does. */
// "block": the click is caught and does nothing, so the screen behind the
// popup can't be clicked during a break.
export const CLICK_OUTSIDE = ["nothing", "skip", "snooze", "block"] as const;
export type ClickOutside = (typeof CLICK_OUTSIDE)[number];

/** Snooze lengths offered (minutes); the timer reads the choice when snoozing. */
export const SNOOZE_MINUTES = [2, 5, 10, 15] as const;
export type SnoozeMinutes = (typeof SNOOZE_MINUTES)[number];

export interface Settings {
  breakStartChime: Chime;
  breakEndChime: Chime;
  /** 0..1 */
  volume: number;
  muted: boolean;
  flipClack: boolean;
  /** How long Snooze puts a break off for. */
  snoozeMinutes: SnoozeMinutes;
  /** In-app reduced motion (on top of the Windows setting). */
  reducedMotion: boolean;
  /** Dim every screen while a break is up. */
  dimScreen: boolean;
  /** A click outside the popup during a break: nothing, skip, snooze, or block. */
  clickOutside: ClickOutside;
  /** When a break ends (or is skipped), the next focus block starts by itself. */
  autoStartNext: boolean;
  /** The widget shows only the clock face, without its key row. */
  compactClock: boolean;
}

export const DEFAULTS: Settings = {
  breakStartChime: "bell",
  // Softer than the break-start chime.
  breakEndChime: "soft",
  volume: 0.7, // SPEC-GAP: the spec gives no default volume.
  muted: false,
  flipClack: false,
  snoozeMinutes: 5,
  reducedMotion: false,
  // On by default: the dim makes the break hard to miss and nudges the eyes
  // away from the screen.
  dimScreen: true,
  // Nothing by default: clicks outside the popup reach the apps under it.
  clickOutside: "nothing",
  // Off by default: each block starts with a click, as before.
  autoStartNext: false,
  compactClock: false,
};

/** In the app's data folder: %APPDATA%\com.twenty.eyecare\settings.json */
export const SETTINGS_FILE = "settings.json";

const valid: { [K in keyof Settings]: (v: unknown) => boolean } = {
  breakStartChime: (v) => CHIMES.includes(v as Chime),
  breakEndChime: (v) => CHIMES.includes(v as Chime),
  volume: (v) => typeof v === "number" && v >= 0 && v <= 1,
  muted: (v) => typeof v === "boolean",
  flipClack: (v) => typeof v === "boolean",
  snoozeMinutes: (v) => SNOOZE_MINUTES.includes(v as SnoozeMinutes),
  reducedMotion: (v) => typeof v === "boolean",
  dimScreen: (v) => typeof v === "boolean",
  clickOutside: (v) => CLICK_OUTSIDE.includes(v as ClickOutside),
  autoStartNext: (v) => typeof v === "boolean",
  compactClock: (v) => typeof v === "boolean",
};

const isSetting = (key: string): key is keyof Settings => key in DEFAULTS;

/** Settings that were removed: goalHours went with the stats. */
const OBSOLETE = ["goalHours"];

/** The live settings. Defaults until `initSettings` has read the store. */
export const settings = reactive<Settings>({ ...DEFAULTS });

let store: Store | undefined;

/**
 * Reads the settings and follows changes to them. Missing keys are written
 * with their defaults so the file always lists every setting; invalid ones
 * fall back to the default.
 */
export async function initSettings() {
  store = await load(SETTINGS_FILE, { autoSave: false });
  let missing = false;
  for (const key of OBSOLETE) {
    if (await store.delete(key)) missing = true;
  }
  for (const key of Object.keys(DEFAULTS) as (keyof Settings)[]) {
    const value = await store.get(key);
    if (value === undefined) {
      await store.set(key, DEFAULTS[key]);
      missing = true;
    } else if (valid[key](value)) {
      (settings as Record<string, unknown>)[key] = value;
    }
  }
  // Saved if a default was added or an obsolete key removed.
  if (missing) await store.save();

  await store.onChange((key, value) => {
    if (isSetting(key) && value !== undefined && valid[key](value)) {
      (settings as Record<string, unknown>)[key] = value;
    }
  });
}

/**
 * Changes a setting everywhere (every window follows the store), and saves it
 * to disk unless `save` is false (a slider mid-drag saves when let go).
 */
export async function setSetting<K extends keyof Settings>(key: K, value: Settings[K], save = true) {
  if (!valid[key](value)) return;
  settings[key] = value;
  if (!store) return;
  await store.set(key, value);
  if (save) await store.save();
}

/**
 * Every setting here back to its default (saved once). `compactClock` is
 * left alone: the widget changes it (with its animation), so the caller asks
 * the widget instead.
 */
export async function resetSettings() {
  for (const key of Object.keys(DEFAULTS) as (keyof Settings)[]) {
    if (key === "compactClock") continue;
    await setSetting(key, DEFAULTS[key], false);
  }
  await store?.save();
}
