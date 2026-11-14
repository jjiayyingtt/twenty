// The motion the introduction's clips are made of: cancellable waits and
// tweens on requestAnimationFrame, and a pointer that moves the way a hand
// moves a mouse (a brisk start, a long gentle landing, a slight arc). The
// click itself is the clips' `tap`.
//
// Every step takes the clip's AbortSignal: changing page or closing the
// window aborts the clip mid-step, and the step throws `Cancelled`.

export class Cancelled extends Error {}

/** Smootherstep: the classic model of a human reaching movement. */
export const smootherstep = (t: number) => t * t * t * (t * (t * 6 - 15) + 10);
/** Decelerating (arrivals). */
export const easeOut = (t: number) => 1 - (1 - t) ** 3;
/** Accelerating (departures). */
export const easeIn = (t: number) => t * t * t;

function check(signal: AbortSignal) {
  if (signal.aborted) throw new Cancelled();
}

/** Waits `ms`, unless the clip is aborted first. */
export function wait(ms: number, signal: AbortSignal): Promise<void> {
  check(signal);
  return new Promise((resolve, reject) => {
    const timer = setTimeout(() => {
      signal.removeEventListener("abort", stop);
      resolve();
    }, ms);
    const stop = () => {
      clearTimeout(timer);
      reject(new Cancelled());
    };
    signal.addEventListener("abort", stop, { once: true });
  });
}

/** Runs `frame(k)` every animation frame for `ms`, k eased from 0 to 1. */
export function tween(
  ms: number,
  frame: (k: number) => void,
  signal: AbortSignal,
  ease: (t: number) => number = smootherstep,
): Promise<void> {
  check(signal);
  return new Promise((resolve, reject) => {
    const start = performance.now();
    let raf = 0;
    const stop = () => {
      cancelAnimationFrame(raf);
      reject(new Cancelled());
    };
    signal.addEventListener("abort", stop, { once: true });
    const step = (now: number) => {
      const t = Math.min((now - start) / ms, 1);
      frame(ease(t));
      if (t < 1) {
        raf = requestAnimationFrame(step);
      } else {
        signal.removeEventListener("abort", stop);
        resolve();
      }
    };
    raf = requestAnimationFrame(step);
  });
}

export interface Pointer {
  x: number;
  y: number;
  visible: boolean;
  /** Fades it out of the way (e.g. while the break card is up). */
  opacity: number;
  /** Mid-click: drawn slightly smaller. */
  pressed: boolean;
}

/**
 * Moves the pointer to (x, y): smootherstep along a slight arc (about 6% of
 * the distance, bowing to one side), 400 ms for a short hop up to 900 ms for
 * a long way (not proportional: short moves stay brisk, long ones calm).
 */
export function moveTo(p: Pointer, x: number, y: number, signal: AbortSignal) {
  const [x0, y0] = [p.x, p.y];
  const [dx, dy] = [x - x0, y - y0];
  const dist = Math.hypot(dx, dy);
  if (dist < 1) return Promise.resolve();
  const ms = 400 + 500 * Math.min(dist / 400, 1);
  // The bow: perpendicular to the path, peaking halfway.
  const [nx, ny] = [-dy / dist, dx / dist];
  const bow = dist * 0.06;
  return tween(
    ms,
    (k) => {
      const lift = Math.sin(Math.PI * k) * bow;
      p.x = x0 + dx * k + nx * lift;
      p.y = y0 + dy * k + ny * lift;
    },
    signal,
  );
}
