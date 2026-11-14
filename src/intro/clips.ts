// The introduction's three clips, scripted on a small "desktop" stage
// (STAGE_W x STAGE_H CSS px) with the real clock and break card on it.
//
// Each clip has one idea, holds ~1 s before and after each action, moves one
// thing at a time, and ends on its opening frame so it loops cleanly. The
// pointer rests beside its target, never on top of text.
import { reactive } from "vue";
import { windSteps } from "../composables/usePresetWind";
import { flip } from "../motion";
import { easeIn, easeOut, moveTo, tween, wait, type Pointer } from "./timeline";

// SPEC-GAP: the spec has no introduction; added at the user's request.

export const STAGE_W = 472;
export const STAGE_H = 200;

export interface Scene {
  pointer: Pointer;
  /** A short scroll cue above the pointer (0..1 opacity). */
  scrollCue: number;
  /** A faint ring where the pointer clicked; k runs 0..1, -1 when none. */
  ripple: { x: number; y: number; k: number };
  /** The desktop dimmed behind the break card, as Dim screen does (0..1). */
  dim: number;
  clock: {
    visible: boolean;
    /** Top-left on the stage (px), and its housing unit (px). */
    x: number;
    y: number;
    u: number;
    /** Offset, scale and opacity on top of that (the fly into the tray). */
    dx: number;
    dy: number;
    scale: number;
    opacity: number;
    mm: string;
    ss: string;
    quickMs: number;
    dim: boolean;
    glyph: "play" | "pause" | null;
    minutes: number;
    /** Started: the Start key shows Pause. */
    running: boolean;
    /** A key shown held down while the pointer clicks it. */
    pressed: "start" | "middle" | null;
    compact: boolean;
    /** Housing height in units while it changes; null: as `compact` says. */
    h: number | null;
    keysOpacity: number;
  };
  popup: { visible: boolean; card: string; rested: boolean };
  /** Two fingertips on the touchpad, drawn over the clock. */
  fingers: { opacity: number; a: [number, number]; b: [number, number] };
  /** A strip of taskbar with the tray icon (clip 3). */
  tray: { visible: boolean; pulse: number };
}

export function createScene(): Scene {
  return reactive({
    pointer: { x: 0, y: 0, visible: false, opacity: 1, pressed: false },
    scrollCue: 0,
    ripple: { x: 0, y: 0, k: -1 },
    dim: 0,
    clock: {
      visible: true,
      x: 0,
      y: 0,
      u: 1,
      dx: 0,
      dy: 0,
      scale: 1,
      opacity: 1,
      mm: "20",
      ss: "00",
      quickMs: 0,
      dim: true,
      glyph: "play",
      minutes: 20,
      running: false,
      pressed: null,
      compact: false,
      h: null,
      keysOpacity: 1,
    },
    popup: { visible: false, card: "20", rested: false },
    fingers: { opacity: 0, a: [0, 0], b: [0, 0] },
    tray: { visible: false, pulse: 0 },
  });
}

/** The clock idle at `minutes`:00, with everything else cleared. */
function idleClock(s: Scene, x: number, y: number, u: number, minutes = 20) {
  Object.assign(s.clock, {
    visible: true,
    x,
    y,
    u,
    dx: 0,
    dy: 0,
    scale: 1,
    opacity: 1,
    mm: String(minutes).padStart(2, "0"),
    ss: "00",
    quickMs: 0,
    dim: true,
    glyph: "play",
    minutes,
    running: false,
    pressed: null,
    compact: false,
    h: null,
    keysOpacity: 1,
  });
  Object.assign(s.popup, { visible: false, card: "20", rested: false });
  s.fingers.opacity = 0;
  s.tray.visible = false;
  s.tray.pulse = 0;
  s.scrollCue = 0;
  s.ripple.k = -1;
  s.dim = 0;
  s.pointer.visible = false;
  s.pointer.opacity = 1;
  s.pointer.pressed = false;
}

/**
 * A click, with a faint ring spreading from the pointer's tip. `key`: the
 * clock key under the pointer, shown held down while the button is.
 */
async function tap(s: Scene, signal: AbortSignal, key: "start" | "middle" | null = null) {
  await wait(200, signal);
  s.pointer.pressed = true;
  s.clock.pressed = key;
  await wait(130, signal);
  s.pointer.pressed = false;
  s.clock.pressed = null;
  Object.assign(s.ripple, { x: s.pointer.x, y: s.pointer.y, k: 0 });
  // The ring plays out on its own while the clip carries on.
  tween(420, (k) => (s.ripple.k = k), signal, easeOut)
    .then(() => (s.ripple.k = -1))
    .catch(() => {});
}

/** A full flip, start to finish (the wind's last step, a minute rollover). */
const FULL_FLIP = flip.fall + flip.land + flip.bounce + flip.rolloverDelay;

/** Winds the minutes card from `from` to `to`, as the real clock does. */
async function windTo(s: Scene, from: number, fromSs: string, to: number, signal: AbortSignal) {
  let at = 0;
  for (const step of windSteps(from, fromSs, to)) {
    await wait(step.at - at, signal);
    at = step.at;
    Object.assign(s.clock, step.frame);
  }
  await wait(FULL_FLIP, signal);
  s.clock.quickMs = 0;
}

/** A point on the clock, in housing units from its top-left. */
function on(s: Scene, ux: number, uy: number): [number, number] {
  return [s.clock.x + ux * s.clock.u, s.clock.y + uy * s.clock.u];
}

export interface Clip {
  /** About how long one play takes (ms), until the first play has been timed. */
  approxMs: number;
  /** Sets the opening frame (also the closing one: it loops). */
  reset(s: Scene): void;
  /** Plays once from the opening frame back to it. */
  play(s: Scene, signal: AbortSignal): Promise<void>;
  /** Reduced motion: one still frame that says it all. */
  still(s: Scene): void;
}

// --- 1 · Click to start; the break ---------------------------------------------------

// The clock centred; the break card rises in front of it as the desk dims.
const C1 = { x: 153, y: 49, u: 0.75, rest: [118, 166] as [number, number] };

const startAndBreak: Clip = {
  approxMs: 13000,
  reset(s) {
    idleClock(s, C1.x, C1.y, C1.u);
    Object.assign(s.pointer, { visible: true, x: C1.rest[0], y: C1.rest[1] });
  },
  async play(s, signal) {
    await wait(1000, signal);
    // To the Start key (the left key, its ▶), and click it.
    const [kx, ky] = on(s, 41, 111);
    await moveTo(s.pointer, kx, ky, signal);
    await tap(s, signal, "start");
    Object.assign(s.clock, { running: true, glyph: null, dim: false, mm: "19", ss: "59" });
    await wait(700, signal);
    // Out of the way, then the 20 minutes go by.
    await moveTo(s.pointer, C1.rest[0], C1.rest[1], signal);
    await wait(500, signal);
    await windTo(s, 19, "59", 0, signal);
    s.clock.dim = true;
    // The pointer bows out: the break is the only thing on screen.
    await tween(260, (k) => (s.pointer.opacity = 1 - k), signal, easeIn);
    await wait(150, signal);
    // The break: the desk dims and the card rises into the light.
    s.popup.visible = true;
    await tween(260, (k) => (s.dim = k), signal);
    await wait(740, signal);
    s.popup.card = "19";
    await wait(1000, signal);
    s.popup.card = "02";
    await wait(1000, signal);
    s.popup.card = "01";
    await wait(1000, signal);
    Object.assign(s.popup, { card: "✓", rested: true });
    await wait(1400, signal);
    s.popup.visible = false;
    await tween(200, (k) => (s.dim = 1 - k), signal);
    await wait(300, signal);
    // Back to idle for the next round, and the pointer back where it rests.
    Object.assign(s.clock, { running: false, mm: "20", ss: "00", glyph: "play" });
    await wait(700, signal);
    await tween(300, (k) => (s.pointer.opacity = k), signal, easeOut);
    await wait(500, signal);
    Object.assign(s.popup, { card: "20", rested: false });
  },
  still(s) {
    idleClock(s, C1.x, C1.y, C1.u);
    Object.assign(s.clock, { mm: "00", ss: "00", glyph: null });
    s.popup.visible = true;
    s.dim = 1;
  },
};

// --- 2 · Click on or scroll the minutes key ----------------------------------------

const C2 = { x: 126, y: 30, u: 1, rest: [318, 170] as [number, number] };

/** One notch of scroll: the scroll chip comes in by the pointer, the wheel
 *  rolls, and it fades once the clock has started to change. */
async function notch(s: Scene, signal: AbortSignal) {
  await tween(180, (k) => (s.scrollCue = k), signal, easeOut);
  await wait(320, signal);
}

/** The scroll chip fading away (while the clock winds). */
function notchDone(s: Scene, signal: AbortSignal) {
  tween(260, (k) => (s.scrollCue = 1 - k), signal, easeIn).catch(() => {});
}

const scrollPreset: Clip = {
  approxMs: 10000,
  reset(s) {
    idleClock(s, C2.x, C2.y, C2.u);
    Object.assign(s.pointer, { visible: true, x: C2.rest[0], y: C2.rest[1] });
  },
  async play(s, signal) {
    await wait(900, signal);
    // Onto the minutes key (the middle key, below its label).
    const [kx, ky] = on(s, 116, 124);
    await moveTo(s.pointer, kx, ky, signal);
    // A click steps it on...
    await tap(s, signal, "middle");
    s.clock.minutes = 30;
    await windTo(s, 20, "00", 30, signal);
    await wait(700, signal);
    // ...and so does a notch of scroll.
    await notch(s, signal);
    s.clock.minutes = 45;
    notchDone(s, signal);
    await windTo(s, 30, "00", 45, signal);
    await wait(700, signal);
    // And back down to where it started.
    await notch(s, signal);
    s.clock.minutes = 20;
    notchDone(s, signal);
    await windTo(s, 45, "00", 20, signal);
    await wait(500, signal);
    await moveTo(s.pointer, C2.rest[0], C2.rest[1], signal);
    await wait(600, signal);
  },
  still(s) {
    idleClock(s, C2.x, C2.y, C2.u, 30);
  },
};

// --- 3 · Pinch: compact, into the tray, and back ---------------------------------------

// Centred in the space above the taskbar strip.
const C3 = { x: 137, y: 27, u: 0.9 };
/** The tray icon's centre, on the taskbar strip along the bottom. */
export const TRAY: [number, number] = [442, STAGE_H - 12];

/** Fingertips centred on the clock face, `gap` px apart. */
function fingersAt(s: Scene, gap: number) {
  const [cx, cy] = on(s, 110, 46);
  s.fingers.a = [cx - gap / 2, cy];
  s.fingers.b = [cx + gap / 2, cy];
}

/** Fingers down, pinch from `from` to `to` px apart (k: 0..1 along), up. */
async function pinch(
  s: Scene,
  from: number,
  to: number,
  along: (k: number) => void,
  signal: AbortSignal,
) {
  fingersAt(s, from);
  await tween(220, (k) => (s.fingers.opacity = k), signal, easeOut);
  await wait(250, signal);
  await tween(
    700,
    (k) => {
      fingersAt(s, from + (to - from) * k);
      along(k);
    },
    signal,
  );
  await wait(150, signal);
  await tween(200, (k) => (s.fingers.opacity = 1 - k), signal, easeIn);
}

/** The clock's centre, for the fly to and from the tray. */
function clockCentre(s: Scene): [number, number] {
  const h = s.clock.compact ? 92 : 136;
  return on(s, 110, h / 2);
}

const pinchModes: Clip = {
  approxMs: 9500,
  reset(s) {
    idleClock(s, C3.x, C3.y, C3.u);
    s.tray.visible = true;
  },
  async play(s, signal) {
    await wait(900, signal);
    // Pinch in: the keys fold up into the face; let go: compact.
    await pinch(
      s,
      110,
      50,
      (k) => {
        s.clock.h = 136 - 44 * k;
        s.clock.keysOpacity = 1 - k;
      },
      signal,
    );
    Object.assign(s.clock, { compact: true, h: null, keysOpacity: 1 });
    await wait(900, signal);
    // Pinch in again: it shrinks toward the tray; let go: it flies in.
    await pinch(
      s,
      110,
      55,
      (k) => {
        s.clock.scale = 1 - 0.2 * k;
        s.clock.opacity = 1 - 0.4 * k;
      },
      signal,
    );
    const [cx, cy] = clockCentre(s);
    const [sx, so] = [s.clock.scale, s.clock.opacity];
    await tween(
      320,
      (k) => {
        s.clock.dx = (TRAY[0] - cx) * k;
        s.clock.dy = (TRAY[1] - cy) * k;
        s.clock.scale = sx + (0.08 - sx) * k;
        s.clock.opacity = so * (1 - k);
      },
      signal,
      easeIn,
    );
    s.clock.visible = false;
    await tween(360, (k) => (s.tray.pulse = Math.sin(Math.PI * k)), signal);
    await wait(1000, signal);
    // Show clock: it flies back out, still compact.
    s.clock.visible = true;
    await tween(
      360,
      (k) => {
        s.clock.dx = (TRAY[0] - cx) * (1 - k);
        s.clock.dy = (TRAY[1] - cy) * (1 - k);
        s.clock.scale = 0.08 + 0.92 * k;
        s.clock.opacity = k;
      },
      signal,
      easeOut,
    );
    await wait(900, signal);
    // Pinch out: back to normal, the keys unfold below the face.
    await pinch(s, 50, 110, (k) => (s.clock.scale = 1 + 0.05 * k), signal);
    Object.assign(s.clock, { compact: false, h: 92, keysOpacity: 0 });
    await tween(
      280,
      (k) => {
        s.clock.h = 92 + 44 * k;
        s.clock.keysOpacity = k;
        s.clock.scale = 1.05 - 0.05 * k;
      },
      signal,
      easeOut,
    );
    s.clock.h = null;
    await wait(1000, signal);
  },
  still(s) {
    idleClock(s, C3.x, C3.y, C3.u);
    Object.assign(s.clock, { compact: true });
    s.tray.visible = true;
  },
};

export const CLIPS: Clip[] = [startAndBreak, scrollPreset, pinchModes];
