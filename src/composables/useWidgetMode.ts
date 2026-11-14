// The widget's three modes, normal / compact / minimised, and the animated
// changes between them. The widget owns these changes (the menu asks it via
// events), so each one animates:
//   normal -> compact   the housing shrinks to the display and the keys fade,
//                       then the window shrinks
//   compact -> normal   the window grows, then the housing and keys grow in
//   minimise            the window flies into the tray icon (Rust) while the
//                       housing shrinks to a point and fades; then it hides
//   shown again         the reverse, out of the tray
// While the height changes, the housing sits against the screen edge the
// widget is docked to (Rust keeps that edge in place), so nothing jumps.
//
// A touchpad pinch over the widget (Rust reads the touchpad: pinch.rs) drives
// the same change live: the housing follows the fingers, and on release it
// commits if the pinch went past the threshold, or springs back if not (so it
// can be cancelled by reversing or just letting go). Pinch in: normal ->
// compact -> minimised; pinch out: compact -> normal. A minimised widget is
// hidden, so it comes back from the tray menu (Show clock).
// SPEC-GAP: not in the spec; added at the user's request.
import { invoke } from "@tauri-apps/api/core";
import { listen, type UnlistenFn } from "@tauri-apps/api/event";
import { computed, onBeforeUnmount, onMounted, ref, type Ref } from "vue";
import { reducedMotion } from "../motion";
import { setSetting, settings } from "../settings";

/** Pinch thresholds, as a ratio of the starting finger distance. */
const PINCH_IN = 0.75;
const PINCH_OUT = 1 / 0.75;
/** Changes smaller than this show nothing (a two-finger scroll wobbles). */
const DEAD = 0.03;
/** The housing's height in units, normal and compact (the CSS --h). */
const H_NORMAL = 136;
const H_COMPACT = 92;
/** How long a commit or spring-back takes (as the CSS transitions). */
const MODE_MS = 220;
/** Into / out of the tray: as long as Rust's flight of the window (FLY). */
const FLY_MS = 300;

export type Anchor = "top" | "bottom" | "center";
type Pinch = { phase: "start" } | { phase: "move" | "end"; ratio: number };

const clamp01 = (v: number) => Math.min(Math.max(v, 0), 1);
/** How far toward a commit the fingers are: 0 nothing, 1 at the threshold. */
const towardIn = (r: number) => clamp01((1 - DEAD - r) / (1 - DEAD - PINCH_IN));
const towardOut = (r: number) => clamp01((r - 1 - DEAD) / (PINCH_OUT - 1 - DEAD));

const wait = (ms: number) => new Promise((r) => setTimeout(r, reducedMotion.value ? 0 : ms));
const frame = () => new Promise((r) => requestAnimationFrame(() => r(null)));

/** `housing`: the element that shrinks, fades and flies. */
export function useWidgetMode(housing: Ref<HTMLElement | undefined>) {
  /** The docked screen edge the housing keeps to while its height changes. */
  const anchor = ref<Anchor>("center");
  /** Following the fingers: no transitions, the housing tracks them exactly. */
  const live = ref(false);
  /** A change is animating: pinches and requests wait for it. */
  let busy = false;

  // The transition's state. Null / 1: as the mode says.
  const previewH = ref<number | null>(null);
  const housingScale = ref(1);
  const housingOpacity = ref(1);
  const keysOpacity = ref(1);

  const rootStyle = computed(() => (previewH.value === null ? {} : { "--h": previewH.value }));
  const housingStyle = computed(() => ({
    ...(housingScale.value !== 1 && { transform: `scale(${housingScale.value})` }),
    ...(housingOpacity.value !== 1 && { opacity: housingOpacity.value }),
  }));

  async function readAnchor() {
    anchor.value = await invoke<Anchor>("widget_anchor").catch(() => "center" as Anchor);
  }

  function resetPreview() {
    previewH.value = null;
    housingScale.value = 1;
    housingOpacity.value = 1;
    keysOpacity.value = 1;
  }

  /** Compact on or off. `collapsed`: the housing is already at compact height. */
  async function setCompact(on: boolean, collapsed = false) {
    if (busy || on === settings.compactClock) return resetPreview();
    busy = true;
    try {
      await readAnchor();
      if (on) {
        if (!collapsed) {
          previewH.value = H_COMPACT;
          keysOpacity.value = 0;
          await wait(MODE_MS);
        }
        await setSetting("compactClock", true);
        resetPreview();
        await invoke("set_widget_compact", { compact: true });
      } else {
        // Room first, then grow into it from the compact height.
        await invoke("set_widget_compact", { compact: false });
        previewH.value = H_COMPACT;
        keysOpacity.value = 0;
        housingScale.value = 1; // drop a pinch-out's swell at once
        await setSetting("compactClock", false);
        await frame();
        await frame();
        resetPreview();
        await wait(MODE_MS);
      }
    } finally {
      busy = false;
    }
  }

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
    setTimeout(() => (busy = false), animate ? FLY_MS : MODE_MS);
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

  /** The housing following the fingers. */
  function preview(ratio: number) {
    const pin = towardIn(ratio);
    const pout = towardOut(ratio);
    if (!settings.compactClock) {
      // Normal: pinching in folds the keys away; pinching out only gives a
      // little (there's nothing bigger), and springs back.
      previewH.value = H_NORMAL - (H_NORMAL - H_COMPACT) * pin;
      keysOpacity.value = 1 - pin;
      housingScale.value = 1 + 0.03 * pout;
    } else {
      // Compact: pinching in shrinks and fades it toward minimised; pinching
      // out swells it a little toward normal.
      housingScale.value = 1 - 0.2 * pin + 0.05 * pout;
      housingOpacity.value = 1 - 0.6 * pin;
    }
  }

  function onPinch(p: Pinch) {
    if (busy) return;
    if (p.phase === "start") return void readAnchor();
    if (p.phase === "move") {
      live.value = true;
      return preview(p.ratio);
    }
    // Let go: commit past the threshold, otherwise spring back.
    live.value = false;
    const compact = settings.compactClock;
    if (towardIn(p.ratio) >= 1) return compact ? minimise() : setCompact(true, true);
    if (towardOut(p.ratio) >= 1 && compact) return setCompact(false);
    resetPreview();
  }

  const unlisten: UnlistenFn[] = [];
  onMounted(async () => {
    unlisten.push(
      await listen<Pinch>("widget://pinch", (e) => onPinch(e.payload)),
      await listen<boolean>("widget://compact", (e) => setCompact(e.payload)),
      await listen("widget://minimise", minimise),
      await listen("widget://shown", onShown),
    );
  });
  onBeforeUnmount(() => {
    unlisten.forEach((stop) => stop());
    flyAnim?.cancel();
  });

  return { anchor, live, rootStyle, housingStyle, keysOpacity };
}
