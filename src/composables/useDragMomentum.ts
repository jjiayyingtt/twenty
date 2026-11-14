// Dragging the widget: click vs drag, a glide with friction on release, then
// a spring to the nearest screen edge. Also resizing from any edge or corner,
// and Ctrl+scroll.
//
// One requestAnimationFrame loop drives everything and calls one Rust command
// per frame. Rust does the placing, in physical pixels: it knows which
// monitor the widget is on and its scale factor, so crossing monitors with
// different scale factors doesn't make the widget jump or change size.
import { invoke } from "@tauri-apps/api/core";
import { onBeforeUnmount, ref } from "vue";
import { reducedMotion, spring } from "../motion";

/** Pointer movement under this (CSS px) between press and release is a click. */
const CLICK_SLOP = 4;
/** Release velocity is measured over about this many frames. */
const VELOCITY_FRAMES = 5;
/** Glide: velocity × 0.9 per frame (at 60 Hz), for at most 350 ms. */
const FRICTION = 0.9;
const GLIDE_MAX_MS = 350;
/** Below this speed (physical px/s) the glide hands over to the snap. */
const GLIDE_MIN_SPEED = 60;
/** Spring integration step, and when it counts as settled. */
const SPRING_STEP_S = 0.004;
const SETTLED_PX = 0.5;
const SETTLED_SPEED = 20;
/** Ctrl+scroll: wheel delta per resize step, and the pause before saving. */
const WHEEL_NOTCH = 100;
const WHEEL_SAVE_DELAY_MS = 400;

type Point = [number, number];
/** An edge or corner of the widget (compass points). */
export type Handle = "n" | "s" | "e" | "w" | "ne" | "nw" | "se" | "sw";
type Phase = "idle" | "pressed" | "dragging" | "resizing" | "gliding" | "snapping";

export function useDragMomentum(onClick: () => void) {
  /** The widget is held (for the pickup / drop motion). */
  const lifted = ref(false);
  /** An edge or corner is held for resizing. */
  const resizing = ref(false);

  let phase: Phase = "idle";
  let pressedAt = { x: 0, y: 0 };
  /** Where the widget was picked up, as a fraction of the window. */
  let grab = { fx: 0, fy: 0 };
  /** The press stopped a glide or snap, so letting go isn't a click. */
  let caughtMoving = false;

  let samples: { t: number; p: Point }[] = [];
  let pos: Point = [0, 0];
  let vel: Point = [0, 0]; // physical px per second
  let glideStartedAt = 0;
  let target: Point | null = null;

  let raf = 0;
  let lastFrame = 0;
  let busy = false;

  // --- Frame loop ---------------------------------------------------------------

  function run() {
    if (raf) return;
    lastFrame = performance.now();
    raf = requestAnimationFrame(frame);
  }

  function stopLoop() {
    cancelAnimationFrame(raf);
    raf = 0;
  }

  function frame(now: number) {
    raf = requestAnimationFrame(frame);
    // One command at a time; a slow frame is skipped rather than queued.
    if (busy) return;
    const dt = Math.min(now - lastFrame, 50) / 1000;
    lastFrame = now;
    busy = true;
    step(now, dt)
      .catch((err) => console.warn("drag:", err))
      .finally(() => (busy = false));
  }

  async function step(now: number, dt: number) {
    switch (phase) {
      case "dragging": {
        const p = await invoke<Point | null>("drag_widget", grab);
        if (p) {
          pos = p;
          samples.push({ t: now, p });
          if (samples.length > VELOCITY_FRAMES + 1) samples.shift();
        }
        return;
      }
      case "resizing":
        await invoke("grip_resize", { handle: null });
        return;
      case "gliding": {
        const decay = Math.pow(FRICTION, dt * 60);
        vel = [vel[0] * decay, vel[1] * decay];
        pos = [pos[0] + vel[0] * dt, pos[1] + vel[1] * dt];
        await moveTo(pos);
        const tooLong = now - glideStartedAt > GLIDE_MAX_MS;
        if (tooLong || Math.hypot(vel[0], vel[1]) < GLIDE_MIN_SPEED) phase = "snapping";
        return;
      }
      case "snapping":
        return snapStep(dt);
      default:
        stopLoop();
    }
  }

  async function moveTo(p: Point) {
    await invoke("move_widget", { x: Math.round(p[0]), y: Math.round(p[1]) });
  }

  async function snapStep(dt: number) {
    if (!target) {
      const fromTo = await invoke<[Point, Point] | null>("snap_target");
      if (!fromTo) return settle();
      [pos, target] = fromTo;
      // Reduced motion: no spring, straight to the edge.
      if (reducedMotion.value) {
        await moveTo(target);
        return settle();
      }
    }
    for (let t = 0; t < dt; t += SPRING_STEP_S) {
      const h = Math.min(SPRING_STEP_S, dt - t);
      for (const i of [0, 1]) {
        const accel = -spring.stiffness * (pos[i] - target[i]) - spring.damping * vel[i];
        vel[i] += accel * h;
        pos[i] += vel[i] * h;
      }
    }
    const offBy = Math.hypot(pos[0] - target[0], pos[1] - target[1]);
    if (offBy < SETTLED_PX && Math.hypot(vel[0], vel[1]) < SETTLED_SPEED) {
      await moveTo(target);
      return settle();
    }
    await moveTo(pos);
  }

  /** At rest: stop the loop and save the position. */
  function settle() {
    phase = "idle";
    target = null;
    stopLoop();
    invoke("widget_settled");
  }

  /** A press catches the widget mid-glide or mid-snap. */
  function catchIt() {
    caughtMoving = phase === "gliding" || phase === "snapping";
    if (caughtMoving) {
      stopLoop();
      target = null;
    }
  }

  function startSnap(velocity: Point) {
    vel = velocity;
    target = null;
    phase = "snapping";
    run();
  }

  /** Velocity over the last few drag frames, in physical px per second. */
  function releaseVelocity(): Point {
    if (samples.length < 2) return [0, 0];
    const a = samples[0];
    const b = samples[samples.length - 1];
    const secs = (b.t - a.t) / 1000;
    if (secs <= 0) return [0, 0];
    return [(b.p[0] - a.p[0]) / secs, (b.p[1] - a.p[1]) / secs];
  }

  // --- Dragging (the housing) --------------------------------------------------------

  function onPointerDown(e: PointerEvent) {
    if (e.button !== 0) return;
    catchIt();
    phase = "pressed";
    pressedAt = { x: e.clientX, y: e.clientY };
    grab = { fx: e.clientX / innerWidth, fy: e.clientY / innerHeight };
    (e.currentTarget as Element).setPointerCapture(e.pointerId);
  }

  function onPointerMove(e: PointerEvent) {
    if (phase !== "pressed") return;
    const moved = Math.hypot(e.clientX - pressedAt.x, e.clientY - pressedAt.y);
    if (moved < CLICK_SLOP) return;
    phase = "dragging";
    lifted.value = true;
    samples = [];
    run();
  }

  function onPointerUp() {
    if (phase === "pressed") {
      phase = "idle";
      // Catching a moving widget and letting go puts it down; it isn't a click.
      if (caughtMoving) startSnap([0, 0]);
      else onClick();
      return;
    }
    if (phase !== "dragging") return;
    lifted.value = false;
    // Reduced motion: no glide.
    if (reducedMotion.value) return startSnap([0, 0]);
    vel = releaseVelocity();
    glideStartedAt = performance.now();
    phase = "gliding";
  }

  // --- Resizing from an edge or corner --------------------------------------------------

  function onEdgeDown(e: PointerEvent, handle: Handle) {
    if (e.button !== 0) return;
    e.stopPropagation();
    catchIt();
    (e.currentTarget as Element).setPointerCapture(e.pointerId);
    phase = "resizing";
    resizing.value = true;
    invoke("grip_resize", { handle });
    run();
  }

  function onGripUp(e: PointerEvent) {
    e.stopPropagation();
    if (phase !== "resizing") return;
    resizing.value = false;
    // Back onto the nearest edge, which also saves it.
    startSnap([0, 0]);
  }

  // --- Ctrl+scroll -----------------------------------------------------------------------

  let wheel = 0;
  let saveTimer: ReturnType<typeof setTimeout> | undefined;

  function onWheel(e: WheelEvent) {
    if (!e.ctrlKey) return;
    // Also keeps the webview from zooming.
    e.preventDefault();
    if (phase !== "idle") return;
    wheel += e.deltaMode === WheelEvent.DOM_DELTA_LINE ? e.deltaY * 33 : e.deltaY;
    // One step per notch; a smooth wheel or touchpad adds up to notches.
    if (Math.abs(wheel) < WHEEL_NOTCH / 2) return;
    const steps = Math.max(1, Math.round(Math.abs(wheel) / WHEEL_NOTCH));
    // Scrolling up makes it bigger.
    invoke("scale_widget", { steps: wheel < 0 ? steps : -steps });
    wheel = 0;
    clearTimeout(saveTimer);
    saveTimer = setTimeout(() => invoke("widget_settled"), WHEEL_SAVE_DELAY_MS);
  }

  onBeforeUnmount(() => {
    stopLoop();
    clearTimeout(saveTimer);
  });

  return {
    lifted,
    resizing,
    // Event name -> handler, for `v-on="..."`.
    housing: {
      pointerdown: onPointerDown,
      pointermove: onPointerMove,
      pointerup: onPointerUp,
      pointercancel: onPointerUp,
    },
    /** Handlers for one edge or corner's resize handle. */
    edge: (handle: Handle) => ({
      pointerdown: (e: PointerEvent) => onEdgeDown(e, handle),
      pointerup: onGripUp,
      pointercancel: onGripUp,
    }),
    onWheel,
  };
}
