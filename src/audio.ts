// All audio plays here, in the widget webview, from bundled files. Everything
// is preloaded at launch so a chime can start the moment it is asked for.
//
// Preloading at launch is not enough on its own: Chromium suspends a media
// player that has sat idle for a while (measured: a chime idle for ~30 s
// started ~460 ms late instead of ~45 ms). So each sound is also reloaded
// shortly before it can be needed, which keeps it ready.
//
// Chime choice, volume, mute and the flip clack come from the live settings,
// so a change in the Settings tab applies to the next sound.
import { listen } from "@tauri-apps/api/event";
import bell from "./assets/audio/bell.mp3";
import clackFile from "./assets/audio/clack.mp3";
import glass from "./assets/audio/glass.mp3";
import soft from "./assets/audio/soft.mp3";
import wood from "./assets/audio/wood.mp3";
import type { Snapshot } from "./composables/useTimer";
import { settings, type Chime } from "./settings";

const CHIME_FILES: Record<Chime, string> = { bell, glass, wood, soft };

/** Sent by the timer controller when a chime is due. */
const EVENT_CHIME = "audio://chime";
/** Sent by the Settings tab's preview buttons. */
export const EVENT_PREVIEW = "audio://preview";
/** Sent by the popup when one of its card flips lands. */
export const EVENT_CLACK = "audio://clack";

/** How many seconds before a chime is due its player is reloaded. */
const WARM_AT_SECS = 3;

let chimes: Record<Chime, HTMLAudioElement> | undefined;
// Two clack players, so the MM card's clack doesn't cut off the SS card's
// when both flip at a minute rollover.
let clacks: HTMLAudioElement[] = [];
let nextClack = 0;

function preload(url: string) {
  const el = new Audio(url);
  el.preload = "auto";
  el.load();
  return el;
}

function play(el: HTMLAudioElement, { ignoreMute = false } = {}) {
  if (settings.muted && !ignoreMute) return;
  el.volume = settings.volume;
  el.currentTime = 0;
  el.play().catch((err) => console.warn("audio: play failed", err));
}

/** Preloads every sound and starts listening for chimes. Widget window only. */
export async function initAudio() {
  const loaded = Object.fromEntries(
    Object.entries(CHIME_FILES).map(([name, url]) => [name, preload(url)]),
  ) as Record<Chime, HTMLAudioElement>;
  chimes = loaded;
  clacks = [preload(clackFile), preload(clackFile)];

  // Reload the chime that is about to be due.
  await listen<Snapshot>("timer://tick", ({ payload: snap }) => {
    if (snap.remainingSecs !== WARM_AT_SECS) return;
    if (snap.state === "focusing" || snap.state === "snoozed") {
      loaded[settings.breakStartChime].load();
    } else if (snap.state === "break") {
      loaded[settings.breakEndChime].load();
    }
  });
  // Reload the clack players on every state or preset change: each is
  // followed by flips (a countdown starting, a preset wind, the clock going
  // back to the full time), possibly after the players have sat idle.
  await listen<Snapshot>("timer://state", () => {
    if (settings.flipClack) clacks.forEach((el) => el.load());
  });

  // The popup's countdown card: it has no audio of its own.
  await listen(EVENT_CLACK, () => clack());

  await listen<"breakStart" | "breakEnd">(EVENT_CHIME, (e) =>
    play(loaded[e.payload === "breakStart" ? settings.breakStartChime : settings.breakEndChime]),
  );

  // SPEC-GAP: a preview is something you asked to hear, so it plays even
  // while muted (at the current volume).
  await listen<Chime>(EVENT_PREVIEW, (e) => {
    const el = loaded[e.payload];
    if (el) play(el, { ignoreMute: true });
  });
}

/** A quiet mechanical click for one card flip. Off unless enabled in settings. */
export function clack() {
  if (!settings.flipClack || !chimes || clacks.length === 0) return;
  play(clacks[nextClack]);
  nextClack = (nextClack + 1) % clacks.length;
}
