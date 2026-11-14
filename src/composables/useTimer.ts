import { invoke } from "@tauri-apps/api/core";
import { listen, type UnlistenFn } from "@tauri-apps/api/event";
import { onMounted, onUnmounted, ref } from "vue";

export type TimerState =
  | "idle"
  | "focusing"
  | "paused"
  | "break"
  | "rested"
  | "snoozed";

export type Preset = "classic" | "steady" | "deep" | "marathon";

export interface Snapshot {
  state: TimerState;
  preset: Preset;
  /** Seconds left in the current countdown (break countdown during a break). */
  remainingSecs: number;
  /** Full length of the current countdown; 0 when rested. */
  totalSecs: number;
}

/** Thin view over the Rust timer controller. No countdown runs here. */
export function useTimer() {
  const snapshot = ref<Snapshot | null>(null);
  const unlisten: UnlistenFn[] = [];

  onMounted(async () => {
    for (const event of ["timer://tick", "timer://state"]) {
      unlisten.push(
        await listen<Snapshot>(event, (e) => (snapshot.value = e.payload)),
      );
    }
    // Asked for on load so a reloaded webview never shows a stale value.
    snapshot.value = await invoke<Snapshot>("get_snapshot");
  });

  onUnmounted(() => unlisten.forEach((stop) => stop()));

  return {
    snapshot,
    start: () => invoke<Snapshot>("start"),
    /** Start when idle, pause when focusing, resume when paused. */
    toggle: () => invoke<Snapshot>("toggle"),
    /** Back to Idle from a started block (discarded, no credit). */
    reset: () => invoke<Snapshot>("reset"),
    pause: () => invoke<Snapshot>("pause"),
    resume: () => invoke<Snapshot>("resume"),
    skipBreak: () => invoke<Snapshot>("skip_break"),
    snoozeBreak: () => invoke<Snapshot>("snooze_break"),
    setPreset: (preset: Preset) => invoke<Snapshot>("set_preset", { preset }),
  };
}
