// The widget's modes, normal / compact / minimised, and the animated changes
// between them. The widget owns these changes (the menu asks it via events),
// so each animates:
//   fold                the keys fold up into the display (the face stays
//                       still), then the window shrinks (and, docked to the
//                       bottom edge, slides back down onto it: Rust)
//   unfold              the window grows (sliding up first if there's no room
//                       below), then the keys unfold below the face
//   minimise            the window flies into the tray icon (Rust) while the
//                       housing shrinks to a point and fades; then it hides
//   shown again         the reverse, out of the tray
// The housing is always at the top of the window and the window's top edge
// never moves while its height changes, so nothing jumps (see Rust's
// set_widget_compact).
//
// Compact mode (the `compactClock` setting) keeps the clock folded. Normal
// mode folds it too while the mouse is away, and unfolds the keys while the
// mouse is over it; short delays keep a pointer passing over (or briefly off)
// from making it flicker.
//
// A touchpad pinch over the widget (Rust reads the touchpad: pinch.rs) drives
// the mode changes live: the housing follows the fingers, and on release it
// commits if the pinch went past the threshold, or springs back if not (so it
// can be cancelled by reversing or just letting go). Pinch in: normal ->
// compact -> minimised; pinch out: compact -> normal. A minimised widget is
// hidden, so it comes back from the tray menu (Show clock).
// SPEC-GAP: not in the spec; added at the user's request.
import { invoke } from "@tauri-apps/api/core";
import { listen, type UnlistenFn } from "@tauri-apps/api/event";
import { computed, onBeforeUnmount, onMounted, ref, watch, type Ref } from "vue";
import { reducedMotion } from "../motion";
import { setSetting, settings } from "../settings";

/** Pinch thresholds, as a ratio of the starting finger distance. */
const PINCH_IN = 0.75;
const PINCH_OUT = 1 / 0.75;
/** Changes smaller than this show nothing (a two-finger scroll wobbles). */
const DEAD = 0.03;
/** The housing's height in units, with its keys and folded (the CSS --h). */
const H_FULL = 136;
const H_COMPACT = 92;
/** How long a change or spring-back takes (as the CSS transitions). */
const MODE_MS = 220;
/** Into / out of the tray: as long as Rust's flight of the window (FLY). */
const FLY_MS = 300;
/** Normal mode: hover this long before the keys unfold; away this long
 *  before they fold. */
const UNFOLD_AFTER = 80;
const FOLD_AFTER = 300;

type Pinch = { phase: "start" } | { phase: "move" | "end"; ratio: number };

const clamp01 = (v: number) => Math.min(Math.max(v, 0), 1);
/** How far toward a commit the fingers are: 0 nothing, 1 at the threshold. */
const towardIn = (r: number) => clamp01((1 - DEAD - r) / (1 - DEAD - PINCH_IN));
const towardOut = (r: number) => clamp01((r - 1 - DEAD) / (PINCH_OUT - 1 - DEAD));

const wait = (ms: number) => new Promise((r) => setTimeout(r, reducedMotion.value ? 0 : ms));
const frame = () => new Promise((r) => requestAnimationFrame(() => r(null)));

/** `housing`: the element that shrinks, fades and flies. */
export function useWidgetMode(housing: Ref<HTMLElement | undefined>) {
  /** What the clock shows now: folded (the face only) or with its keys. */
  const compact = ref(settings.compactClock);
  /** What it should show; a change underway finishes first, then follows. */
  let want = compact.value;
  /** The mouse is over the widget. */
  let hovering = false;
  /** Following the fingers: no transitions, the housing tracks them exactly. */
  const live = ref(false);
  /** A change is animating: pinches wait for it. */
  let busy = false;

  // The transition's state. Null / 1: as the shape says.
  const previewH = ref<number | null>(null);
  const housingScale = ref(1);
  const housingOpacity = ref(1);
  const keysOpacity = ref(1);

  const rootStyle = computed(() => (previewH.value === null ? {} : { "--h": previewH.value }));
  const housingStyle = computed(() => ({
    ...(housingScale.value !== 1 && { transform: `scale(${housingScale.value})` }),
    ...(housingOpacity.value !== 1 && { opacity: housingOpacity.value }),
  }));

  function resetPreview() {
    previewH.value = null;
    housingScale.value = 1;
    housingOpacity.value = 1;
    keysOpacity.value = 1;
  }

  /** One fold or unfold, animated. */
  async function change(fold: boolean) {
    if (fold) {
      // (Already at the folded height if a pinch got it there.)
      previewH.value = H_COMPACT;
      keysOpacity.value = 0;
      await wait(MODE_MS);
      compact.value = true;
      resetPreview();
      await invoke("set_widget_compact", { compact: true });
    } else {
      // Room first, then grow into it from the folded height.
      await invoke("set_widget_compact", { compact: false });
      previewH.value = H_COMPACT;
      keysOpacity.value = 0;
      housingScale.value = 1; // drop a pinch-out's swell at once
      compact.value = false;
      await frame();
      await frame();
      resetPreview();
      await wait(MODE_MS);
    }
  }

  /** Brings the shape in line with what it should be, one change at a time. */
  async function settle() {
    want = settings.compactClock || !hovering;
    if (busy || want === compact.value) return;
    busy = true;
    try {
      while (want !== compact.value) await change(want);
    } finally {
      busy = false;
    }
  }

  /** Compact mode on or off (the menu, a pinch): saved, and the shape follows. */
  async function setCompactMode(on: boolean) {
    if (on !== settings.compactClock) await setSetting("compactClock", on);
    settle();
  }

  // Changed from elsewhere too (Settings' Reset all).
  watch(() => settings.compactClock, settle);

  // --- Normal mode: folded while the mouse is away ---

  let hoverTimer: ReturnType<typeof setTimeout> | undefined;

  /** The mouse came onto (true) or left (false) the widget. */
  function onHover(inside: boolean) {
    clearTimeout(hoverTimer);
    hoverTimer = setTimeout(
      () => {
        hovering = inside;
        settle();
      },
      inside ? UNFOLD_AFTER : FOLD_AFTER,
    );
  }

  // --- Minimise ---

  let flyAnim: Animation | undefined;

  /** Minimise: into the tray (fade only with reduced motion). */
  async function minimise() {
    const el = housing.value;
    if (busy || !el) return;
    busy = true;
    live.value = false;
    const animate = !reducedMotion.value;
    // From wherever a pinch left it.
    const from = getComputedStyle(el);
    flyAnim?.cancel();
    flyAnim = el.animate(
      [
        { transform: from.transform, opacity: from.opacity },
        { transform: animate ? "scale(0.1)" : "none", opacity: 0 },
      ],
      // Ease-in: slow to leave, fast into the tray.
      { duration: animate ? FLY_MS : MODE_MS, easing: "cubic-bezier(0.55, 0, 0.9, 0.4)", fill: "forwards" },
    );
    await invoke("minimise_to_tray", { animate });
    // Stays shrunk and faded while hidden (the animation's fill), so showing it
    // never flashes a stale frame; `onShown` brings it back.
    resetPreview();
    setTimeout(
      () => {
        busy = false;
        // It went from under the mouse: folded for when it comes back.
        clearTimeout(hoverTimer);
        hovering = false;
        settle();
      },
      animate ? FLY_MS : MODE_MS,
    );
  }

  /** Shown again (Show clock): out of the tray, growing back, decelerating. */
  function onShown() {
    live.value = false;
    resetPreview();
    const el = housing.value;
    if (!el) return;
    flyAnim?.cancel();
    const animate = !reducedMotion.value;
    flyAnim = el.animate(
      [
        { transform: animate ? "scale(0.1)" : "none", opacity: 0 },
        { transform: "none", opacity: 1 },
      ],
      { duration: animate ? FLY_MS : MODE_MS, easing: "cubic-bezier(0.1, 0.6, 0.45, 1)" },
    );
  }

  // --- The pinch ---

  /** The housing following the fingers. */
  function preview(ratio: number) {
    const pin = towardIn(ratio);
    const pout = towardOut(ratio);
    if (!compact.value) {
      // With its keys: pinching in folds them away; pinching out only gives a
      // little (there's nothing bigger), and springs back.
      previewH.value = H_FULL - (H_FULL - H_COMPACT) * pin;
      keysOpacity.value = 1 - pin;
      housingScale.value = 1 + 0.03 * pout;
    } else {
      // Folded: pinching in shrinks and fades it toward the tray; pinching
      // out swells it a little toward normal.
      housingScale.value = 1 - 0.2 * pin + 0.05 * pout;
      housingOpacity.value = 1 - 0.6 * pin;
    }
  }

  function onPinch(p: Pinch) {
    if (busy) return;
    if (p.phase === "start") return;
    if (p.phase === "move") {
      live.value = true;
      return preview(p.ratio);
    }
    // Let go: commit past the threshold, otherwise spring back.
    live.value = false;
    if (towardIn(p.ratio) >= 1) return compact.value ? minimise() : setCompactMode(true);
    if (towardOut(p.ratio) >= 1 && settings.compactClock) return setCompactMode(false);
    resetPreview();
  }

  const unlisten: UnlistenFn[] = [];
  onMounted(async () => {
    unlisten.push(
      await listen<Pinch>("widget://pinch", (e) => onPinch(e.payload)),
      await listen<boolean>("widget://compact", (e) => setCompactMode(e.payload)),
      await listen("widget://minimise", minimise),
      await listen("widget://shown", onShown),
    );
    // Normal mode starts folded until the mouse comes over it.
    settle();
  });
  onBeforeUnmount(() => {
    unlisten.forEach((stop) => stop());
    flyAnim?.cancel();
    clearTimeout(hoverTimer);
  });

  return { compact, live, rootStyle, housingStyle, keysOpacity, onHover };
}
