// The preset wind: when the Preset key changes the preset, the minutes card winds
// through the minutes in between with fast flips that slow down, then lands
// on the new time with one full flip.
import { onBeforeUnmount, ref } from "vue";
import { reducedMotion, wind } from "../motion";

export interface WindFrame {
  mm: string;
  ss: string;
  /** Quick-flip length for this step; 0 for the final, full flip. */
  quickMs: number;
}

const pad = (n: number) => String(n).padStart(2, "0");

/**
 * The steps of a wind from `fromMinutes` to `toMinutes`: when each starts
 * (ms) and what it shows. Fast flips decelerate over `wind.duration`, the
 * last step is the full flip to the new time.
 */
export function windSteps(
  fromMinutes: number,
  fromSeconds: string,
  toMinutes: number,
): { at: number; frame: WindFrame }[] {
  const diff = toMinutes - fromMinutes;
  // SPEC-GAP: the spec asks for 12-15 flips. One flip per minute in between,
  // up to 15, so Classic <-> Steady (10 minutes apart) winds in 10.
  const n = Math.min(wind.maxFlips, Math.max(1, Math.abs(diff)));
  // Ease-out start times: the gaps between flips grow, so it decelerates.
  const startAt = (i: number) =>
    n === 1 ? 0 : wind.duration * (1 - Math.pow(1 - i / (n - 1), 2));
  return Array.from({ length: n }, (_, i) => {
    const last = i === n - 1;
    const minutes = Math.round(fromMinutes + (diff * (i + 1)) / n);
    return {
      at: startAt(i),
      frame: {
        mm: pad(last ? toMinutes : minutes),
        // The seconds card flips once, with the final flip.
        ss: last ? "00" : fromSeconds,
        quickMs: last ? 0 : Math.max(16, startAt(i + 1) - startAt(i)),
      },
    };
  });
}

export function usePresetWind() {
  /** What the clock shows while winding; null when not winding. */
  const frame = ref<WindFrame | null>(null);
  let timers: ReturnType<typeof setTimeout>[] = [];

  function cancel() {
    timers.forEach(clearTimeout);
    timers = [];
    frame.value = null;
  }

  /**
   * Winds from what the clock shows now to `toMinutes`:00. `holdMs` after the
   * final flip starts, the clock goes back to showing the timer.
   */
  function start(from: { mm: string; ss: string }, toMinutes: number, holdMs: number) {
    const fromMinutes = parseInt(from.mm, 10);
    timers.forEach(clearTimeout);
    timers = [];
    // Reduced motion: straight to the new value (the card doesn't animate).
    const steps =
      reducedMotion.value || Number.isNaN(fromMinutes)
        ? [{ at: 0, frame: { mm: pad(toMinutes), ss: "00", quickMs: 0 } }]
        : windSteps(fromMinutes, from.ss, toMinutes);
    for (const { at, frame: f } of steps) {
      timers.push(setTimeout(() => (frame.value = f), at));
    }
    const end = steps[steps.length - 1].at + holdMs;
    timers.push(setTimeout(() => (frame.value = null), end));
  }

  onBeforeUnmount(cancel);
  return { frame, start, cancel };
}
