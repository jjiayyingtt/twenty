<script setup lang="ts">
// The flip-clock widget: one soft-touch plastic housing with a recessed
// display well ([MM] [SS], state glyph on the hinge) and a row of three keys
// (Start/Pause · Preset · Menu). The preset label shows below it.
//
// Geometry, in housing units (`--u`; the housing is 220 x 136 at size M):
//   housing    220 x 136, corner radius 20, gap 6 between all parts
//   well       208 x 80 at (6, 6), radius 14 (= 20 - 6: concentric)
//   cards      inside the well, 4 in from its edge, 4 apart, radius 10
//   keys       208 x 38 at (6, 92), bottom radius 14 (concentric)
// The window adds 24 units of shadow padding on every side (268 x 184 at M).
// Compact (from the menu): no key row, so the housing is 220 x 92 (the well
// plus 6 all round) and the window 268 x 140. Click the face to start/pause;
// everything else is in the right-click menu.
// Everything is in `--u`, derived from the window width, so it all scales
// together. Not px: WebView2 enlarges px by the Windows text-size setting,
// which would push the housing past the window's edges.
import { invoke } from "@tauri-apps/api/core";
import { listen, type UnlistenFn } from "@tauri-apps/api/event";
import { getCurrentWindow } from "@tauri-apps/api/window";
import { computed, onBeforeUnmount, onMounted, ref, watch } from "vue";
import { clack } from "../audio";
import FlipCard from "../components/FlipCard.vue";
import Key from "../components/Key.vue";
import { useDragMomentum, type Handle } from "../composables/useDragMomentum";
import { usePresetWind } from "../composables/usePresetWind";
import { useTimer, type Preset } from "../composables/useTimer";
import { flip, presetLabel, reducedMotion, wiggle } from "../motion";
import { PRESETS, presetById } from "../presets";
import { setSetting, settings } from "../settings";

const { snapshot, toggle, setPreset, reset } = useTimer();

// Click the clock face: start / pause. Drag it: move it.
const drag = useDragMomentum(toggle);
const { lifted } = drag;

// Resize from any edge or corner: invisible handles straddling the housing's
// edge, half on its outer plastic margin and half just outside it.
const HANDLES: Handle[] = ["n", "s", "e", "w", "ne", "nw", "se", "sw"];

// S / M / L from the menu is applied instantly; the content fades in at the
// new size, which also hides the frame where the window has resized but the
// page hasn't yet.
// SPEC-GAP: the spec asks for a 120 ms crossfade. The old size can't be shown
// once the window has resized, so the new content fades in over 120 ms.
const housing = ref<HTMLElement>();
let unlistenResize: UnlistenFn | undefined;
onMounted(async () => {
  unlistenResize = await listen("widget://resized", () => {
    housing.value?.animate([{ opacity: 0 }, { opacity: 1 }], {
      duration: 120,
      easing: "linear",
    });
  });
});
onBeforeUnmount(() => unlistenResize?.());

const state = computed(() => snapshot.value?.state ?? "idle");

const timerCards = computed(() => {
  const snap = snapshot.value;
  if (!snap) return { mm: "--", ss: "--" };
  // During Break the widget holds 00:00.
  const secs =
    snap.state === "break" || snap.state === "rested" ? 0 : snap.remainingSecs;
  const pad = (n: number) => String(n).padStart(2, "0");
  return { mm: pad(Math.floor(secs / 60)), ss: pad(secs % 60) };
});

// Focusing and Snoozed are full brightness; everything else is dimmed.
// SPEC-GAP: Rested isn't listed for the widget; it stays dim like Break.
const dim = computed(() => state.value !== "focusing" && state.value !== "snoozed");

// The state glyph, on a small hub at the centre of the hinge line.
const glyph = computed(() =>
  state.value === "idle" ? "play" : state.value === "paused" ? "pause" : null,
);

// --- Presets: the Preset key (press or scroll) and the wind ------------------------

const wind = usePresetWind();

/** What the cards show: the wind while it runs, otherwise the timer. */
const cards = computed(() => wind.frame.value ?? { ...timerCards.value, quickMs: 0 });

/**
 * The preset to step from. Set as soon as the preset is changed here, before
 * the timer confirms it, so several quick notches each step once.
 */
const changedTo = ref<Preset | null>(null);
const currentIndex = computed(() =>
  PRESETS.findIndex((p) => p.id === (changedTo.value ?? snapshot.value?.preset ?? "classic")),
);
/** The preset the Preset key shows (updates at once on a change). */
const shownPreset = computed(() => PRESETS[Math.max(currentIndex.value, 0)]);

// The middle key is the Preset key while Idle. Once the clock has started it
// becomes the Reset key, so pressing or scrolling it for a preset is blocked
// (Paused can still change preset from the menu). Scrolling wraps round at
// either end.
const presetMode = computed(() => state.value === "idle");
const canChangePreset = presetMode;

/** Changes the preset, with the wind on the minutes card. */
function changePreset(index: number) {
  const next = PRESETS[index];
  changedTo.value = next.id;
  setPreset(next.id);
  // Hold the wind's last frame until the final flip has finished.
  const fullFlip = flip.fall + flip.land + flip.bounce + flip.rolloverDelay;
  wind.start(cards.value, next.minutes, fullFlip + 50);
}

const presetKey = ref<InstanceType<typeof Key>>();
let wiggleAnim: Animation | undefined;

/** Blocked: the Preset key's icon wiggles +-4deg, 2 cycles; nothing changes. */
function blocked() {
  const icon = (presetKey.value?.$el as HTMLElement | undefined)?.querySelector(".preset-mins, svg");
  if (!icon) return;
  wiggleAnim?.cancel();
  const w = wiggle.angle;
  wiggleAnim = icon.animate(
    [0, w, -w, w, -w, 0].map((deg) => ({ transform: `rotate(${deg}deg)` })),
    { duration: wiggle.duration, easing: "ease-in-out" },
  );
}

// Press while Idle: the next preset, wrapping round after the last.
// Press once started: reset to Idle.
function onMiddleKey() {
  if (!presetMode.value) return reset();
  changePreset((currentIndex.value + 1) % PRESETS.length);
}

// SPEC-GAP: during a break (and the "Eyes rested" hold) the popup owns the
// break, so the Reset key is shown but disabled.
const resetDisabled = computed(() => state.value === "break" || state.value === "rested");

// Scroll over the Preset key: one preset per notch, up = longer, wrapping
// round at either end (endless). Ctrl+scroll
// is left to the widget, which swallows it (so the page never zooms).
const WHEEL_NOTCH = 100;
let wheel = 0;
function onPresetWheel(e: WheelEvent) {
  if (e.ctrlKey) return;
  e.preventDefault();
  e.stopPropagation();
  wheel += e.deltaMode === WheelEvent.DOM_DELTA_LINE ? e.deltaY * 33 : e.deltaY;
  if (Math.abs(wheel) < WHEEL_NOTCH / 2) return;
  const notches = Math.max(1, Math.round(Math.abs(wheel) / WHEEL_NOTCH));
  const step = wheel < 0 ? 1 : -1;
  wheel = 0;
  if (!canChangePreset.value) return blocked();
  for (let i = 0; i < notches; i++) {
    // Endless: past the last preset it wraps to the first, and back.
    changePreset((currentIndex.value + step + PRESETS.length) % PRESETS.length);
  }
}

// Anything else that changes the state (a press, say) ends the wind.
watch(state, () => {
  wind.cancel();
  changedTo.value = null;
});
watch(
  () => snapshot.value?.preset,
  (preset) => {
    if (preset === changedTo.value) changedTo.value = null;
  },
);

// --- Keys ----------------------------------------------------------------------------

/** The Start/Pause key shows what it will do. */
const startKey = computed(() =>
  state.value === "focusing" || state.value === "snoozed"
    ? { icon: "pause", label: "Pause" }
    : { icon: "play", label: state.value === "paused" ? "Resume" : "Start" },
);
// SPEC-GAP: during a break or snooze start/pause doesn't apply, so the key is
// disabled (as the menu's Start/Pause item is).
const startDisabled = computed(
  () => !["idle", "focusing", "paused"].includes(state.value),
);

// Right-click or the Menu key: the context menu, at the cursor.
const openMenu = () => invoke("open_menu");

// --- Normal / compact / minimised ---------------------------------------------------
//
// The widget owns these changes (the menu asks it), so each one animates:
//   normal -> compact   the housing shrinks to the display and the keys fade,
//                       then the window shrinks
//   compact -> normal   the window grows, then the housing and keys grow in
//   minimise            the housing shrinks and fades, then the window hides
//   shown again         it grows and fades back in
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

type Anchor = "top" | "bottom" | "center";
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

const wait = (ms: number) => new Promise((r) => setTimeout(r, reducedMotion.value ? 0 : ms));
const frame = () => new Promise((r) => requestAnimationFrame(() => r(null)));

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
      housingScale.value = 1;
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

/** Sucked into the tray: as long as Rust's flight of the window (FLY). */
const FLY_MS = 300;
let flyAnim: Animation | undefined;

/** Minimise: the window flies into the tray icon (Rust) while the housing
 *  shrinks away to a point and fades, both accelerating; then it hides. With
 *  reduced motion it just fades. */
async function minimise() {
  if (busy || !housing.value) return;
  busy = true;
  live.value = false;
  const animate = !reducedMotion.value;
  // From wherever a pinch left it.
  const from = getComputedStyle(housing.value);
  flyAnim?.cancel();
  flyAnim = housing.value.animate(
    [
      { transform: from.transform === "none" ? "none" : from.transform, opacity: from.opacity },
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
  if (!housing.value) return;
  flyAnim?.cancel();
  const animate = !reducedMotion.value;
  flyAnim = housing.value.animate(
    [
      { transform: animate ? "scale(0.1)" : "none", opacity: 0 },
      { transform: "none", opacity: 1 },
    ],
    { duration: animate ? FLY_MS : MODE_MS, easing: "cubic-bezier(0.1, 0.6, 0.45, 1)" },
  );
}

// --- The pinch ---

const clamp01 = (v: number) => Math.min(Math.max(v, 0), 1);
/** How far toward a commit the fingers are: 0 nothing, 1 at the threshold. */
const towardIn = (r: number) => clamp01((1 - DEAD - r) / (1 - DEAD - PINCH_IN));
const towardOut = (r: number) => clamp01((r - 1 - DEAD) / (PINCH_OUT - 1 - DEAD));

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

async function onPinch(p: { phase: "start" } | { phase: "move" | "end"; ratio: number }) {
  if (busy) return;
  if (p.phase === "start") {
    readAnchor();
    return;
  }
  if (p.phase === "move") {
    live.value = true;
    return preview(p.ratio);
  }
  // Let go: commit past the threshold, otherwise spring back.
  live.value = false;
  const compact = settings.compactClock;
  if (towardIn(p.ratio) >= 1) {
    if (compact) return minimise();
    return setCompact(true, true);
  }
  if (towardOut(p.ratio) >= 1 && compact) return setCompact(false);
  resetPreview();
}

const unlistenMode: UnlistenFn[] = [];
onMounted(async () => {
  unlistenMode.push(
    await listen<Parameters<typeof onPinch>[0]>("widget://pinch", (e) => onPinch(e.payload)),
    await listen<boolean>("widget://compact", (e) => setCompact(e.payload)),
    await listen("widget://minimise", minimise),
    await listen("widget://shown", onShown),
  );
});
onBeforeUnmount(() => unlistenMode.forEach((stop) => stop()));

// --- Preset label ----------------------------------------------------------------

/** Shown below the clock for a moment whenever the preset changes. */
const labelText = ref("");
const labelShown = ref(false);
let labelTimer: ReturnType<typeof setTimeout> | undefined;

watch(
  () => snapshot.value?.preset,
  (preset, before) => {
    if (!preset || !before || preset === before) return;
    const p = presetById(preset);
    labelText.value = `${p.label} · ${p.minutes}s break`;
    labelShown.value = true;
    clearTimeout(labelTimer);
    // Fade in, hold 1.5 s, then fade out.
    labelTimer = setTimeout(() => (labelShown.value = false), presetLabel.in + presetLabel.hold);
  },
);

// Below 180 px wide there is no room to spare, so the label only shows while
// the pointer is over the widget.
const hovered = ref(false);
const housingWidth = ref(220);
async function measure() {
  const scale = await getCurrentWindow().scaleFactor();
  // CSS px -> logical px, then the housing's share of the window (220 / 268).
  housingWidth.value = ((innerWidth * devicePixelRatio) / scale) * (220 / 268);
}
onMounted(() => {
  measure();
  window.addEventListener("resize", measure);
});
onBeforeUnmount(() => {
  window.removeEventListener("resize", measure);
  wiggleAnim?.cancel();
  clearTimeout(labelTimer);
});
const labelVisible = computed(
  () => labelShown.value && (housingWidth.value >= 180 || hovered.value),
);
</script>

<template>
  <!-- Ctrl+scroll is swallowed (the page never zooms). A touchpad pinch,
       read by Rust, switches normal / compact / minimised. -->
  <div
    class="root"
    :class="{ compact: settings.compactClock, live }"
    :data-anchor="anchor"
    :style="rootStyle"
    @wheel="drag.onWheel"
    @pointerenter="hovered = true"
    @pointerleave="hovered = false"
  >
    <div
      ref="housing"
      class="housing plastic raised"
      :class="{ lifted }"
      :style="housingStyle"
      data-tip-avoid
      v-on="drag.housing"
      @contextmenu.prevent="openMenu"
    >
      <!-- The display: two flip cards recessed into the housing. -->
      <div class="well recessed">
        <!-- Minute rollover: MM starts a beat after SS. -->
        <!-- SPEC-GAP: audio lives in the widget webview; the popup's
             countdown card asks it to clack (audio://clack). -->
        <FlipCard
          class="card"
          :value="cards.mm"
          :dim="dim"
          :delay="flip.rolloverDelay"
          :quick-ms="cards.quickMs"
          @land="clack"
        />
        <FlipCard class="card" :value="cards.ss" :dim="dim" @land="clack" />

        <!-- SPEC-GAP: the spec doesn't place the state glyph. It sits on a
             small hub at the centre of the hinge line, between the cards. -->
        <Transition name="glyph">
          <div v-if="glyph" :key="glyph" class="hub plastic">
            <svg v-if="glyph === 'play'" viewBox="0 0 24 24">
              <path d="M9 6.5v11l8.5-5.5z" />
            </svg>
            <svg v-else viewBox="0 0 24 24">
              <path d="M9.5 7v10M14.5 7v10" />
            </svg>
          </div>
        </Transition>
      </div>

      <div v-if="!settings.compactClock" class="keyrow" :style="{ opacity: keysOpacity }">
        <Key :label="startKey.label" :disabled="startDisabled" @press="toggle">
          <svg v-if="startKey.icon === 'play'" viewBox="0 0 24 24">
            <path d="M8.5 6v12l9.5-6z" />
          </svg>
          <svg v-else viewBox="0 0 24 24">
            <path d="M9 6v12M15 6v12" />
          </svg>
        </Key>
        <!-- Preset while Idle; Reset once the clock has started. -->
        <Key
          ref="presetKey"
          :label="presetMode ? `${shownPreset.label} preset · press or scroll to change` : 'Reset'"
          :disabled="!presetMode && resetDisabled"
          @press="onMiddleKey"
          @wheel="onPresetWheel"
        >
          <!-- Preset: the current preset's focus minutes ("20m"), which a
               press steps on. Reset: a counter-clockwise arrow, back. -->
          <span v-if="presetMode" class="preset-mins">{{ shownPreset.minutes }}m</span>
          <svg v-else viewBox="0 0 24 24">
            <path d="M5.5 12a6.5 6.5 0 1 0 1.9-4.6M6.5 4v3.9h3.9" />
          </svg>
        </Key>
        <Key label="Menu" @press="openMenu">
          <!-- ⋯ drawn as round-capped strokes, so the dots have the same light
               weight as the other keys' line art (filled circles looked heavy;
               three lines looked like a square at this size). -->
          <svg class="dots" viewBox="0 0 24 24">
            <path d="M6 12h.01M12 12h.01M18 12h.01" />
          </svg>
        </Key>
      </div>
    </div>

    <!-- Resize handles on every edge and corner (invisible; the cursor shows
         the direction). -->
    <div v-for="h in HANDLES" :key="h" class="handle" :class="h" v-on="drag.edge(h)"></div>

    <Transition name="label">
      <div v-if="labelVisible" class="preset-label plastic">{{ labelText }}</div>
    </Transition>
  </div>
</template>

<style scoped>
/* The housing's height in units, registered so it can animate (normal <->
   compact). */
@property --h {
  syntax: "<number>";
  inherits: true;
  initial-value: 136;
}

.root {
  /* One housing unit: the housing is 220 of them wide (82.09vw = 220/268). */
  --u: calc(82.09vw / 220);
  /* The housing's height in units: 136, or 92 when compact. */
  --h: 136;
  /* Tooltips scale with the widget. */
  --tip-size: calc(var(--u) * 12);
  position: relative;
  display: flex;
  width: 100%;
  height: 100%;
  align-items: center;
  justify-content: center;
  transition: --h 220ms var(--ease-settle);
}

.root.compact {
  --h: 92;
}

/* While the height changes, the housing keeps to the screen edge the widget
   is docked to (the window keeps that edge in place too). */
.root[data-anchor="bottom"] {
  align-items: flex-end;
  padding-bottom: calc(var(--u) * 24);
}

.root[data-anchor="top"] {
  align-items: flex-start;
  padding-top: calc(var(--u) * 24);
}

.housing {
  position: relative;
  width: calc(var(--u) * 220);
  height: calc(var(--u) * var(--h));
  border-radius: calc(var(--u) * 20);
  /* The keys are cut off by the housing as it shrinks to the display. */
  overflow: hidden;
  touch-action: none;
  /* Drop: settle back over 200 ms. Mode changes: scale and fade, 220 ms. */
  transition:
    transform var(--dur-base) var(--ease-settle),
    box-shadow var(--dur-base) var(--ease-settle),
    opacity 220ms var(--ease-settle);
}

.keyrow {
  transition: opacity 160ms linear;
}

/* Following the fingers of a pinch: no easing, it tracks them exactly. */
.root.live,
.root.live .housing,
.root.live .keyrow {
  transition: none;
}

/* Reduced motion: mode changes fade only (no growing or shrinking). */
:global(.reduced-motion) .root {
  transition: none;
}

/* Pickup: scale 1.02 and a larger, softer shadow over 120 ms, still inside
   the window's shadow padding. */
.housing.lifted {
  transform: scale(1.02);
  box-shadow:
    inset 0 1px 0 var(--bevel-hi),
    inset 0 -1px 0 var(--bevel-lo),
    0 calc(var(--u) * 8) calc(var(--u) * 14) calc(var(--u) * -3) var(--shadow-drop),
    0 2px 4px var(--shadow-contact);
  transition-duration: var(--dur-small);
}

.well {
  position: absolute;
  left: calc(var(--u) * 6);
  top: calc(var(--u) * 6);
  width: calc(var(--u) * 208);
  height: calc(var(--u) * 80);
  display: flex;
  gap: calc(var(--u) * 4);
  padding: calc(var(--u) * 4);
  border-radius: calc(var(--u) * 14);
}

.card {
  --card-radius: calc(var(--u) * 10);
  flex: 1;
  height: 100%;
}

/* The state glyph's hub, raised slightly on the hinge line. */
.hub {
  --surface: var(--key);
  position: absolute;
  left: 50%;
  top: 50%;
  width: calc(var(--u) * 20);
  height: calc(var(--u) * 20);
  margin: calc(var(--u) * -10) 0 0 calc(var(--u) * -10);
  border-radius: 50%;
  box-shadow:
    inset 0 1px 0 var(--bevel-hi),
    inset 0 -1px 0 var(--bevel-lo),
    0 1px 2px var(--shadow-contact);
  color: var(--icon);
  display: flex;
  align-items: center;
  justify-content: center;
}

.hub svg {
  width: 70%;
  height: 70%;
  fill: none;
  stroke: currentColor;
  stroke-width: 1.5px;
  stroke-linecap: round;
  stroke-linejoin: round;
}

.hub svg * {
  vector-effect: non-scaling-stroke;
}

.keyrow {
  --row-r-top: calc(var(--u) * 6);
  --row-r-bottom: calc(var(--u) * 14);
  --icon-size: calc(var(--u) * 15);
  position: absolute;
  left: calc(var(--u) * 6);
  top: calc(var(--u) * 92);
  width: calc(var(--u) * 208);
  height: calc(var(--u) * 38);
}

/* The Preset key's label: the current preset's minutes, in place of an icon,
   the same colour as the icons (it lights up on hover with them). */
.preset-mins {
  display: inline-block;
  font-size: calc(var(--u) * 10.5);
  font-weight: 500;
  font-variant-numeric: tabular-nums;
  line-height: 1;
  letter-spacing: 0.02em;
}

/* The Menu key's dots: a little heavier than the 1.5 px lines so they read as
   dots, still light. */
.keyrow .dots {
  stroke-width: 2.2px;
}

/* Resize handles. The housing sits at (24, 24) in the window and is
   220 x h (136, or 92 compact); edge bands are 12 units thick, centred on its
   edge (6 on the plastic margin, which no part covers, and 6 outside), and
   corners are 18-unit squares. */
.handle {
  position: absolute;
  z-index: 1;
  touch-action: none;
}

.n,
.s {
  left: calc(var(--u) * 33);
  width: calc(var(--u) * 202);
  height: calc(var(--u) * 12);
  cursor: ns-resize;
}

.n {
  top: calc(var(--u) * 18);
}

.s {
  top: calc(var(--u) * (var(--h) + 18));
}

.e,
.w {
  top: calc(var(--u) * 33);
  width: calc(var(--u) * 12);
  height: calc(var(--u) * (var(--h) - 18));
  cursor: ew-resize;
}

.w {
  left: calc(var(--u) * 18);
}

.e {
  left: calc(var(--u) * 238);
}

.ne,
.nw,
.se,
.sw {
  width: calc(var(--u) * 18);
  height: calc(var(--u) * 18);
}

.nw,
.ne {
  top: calc(var(--u) * 15);
}

.sw,
.se {
  top: calc(var(--u) * (var(--h) + 15));
}

.nw,
.sw {
  left: calc(var(--u) * 15);
}

.ne,
.se {
  left: calc(var(--u) * 235);
}

.nw,
.se {
  cursor: nwse-resize;
}

.ne,
.sw {
  cursor: nesw-resize;
}

/* Preset label: a small plate below the clock, in the window's bottom
   padding. Text itself gets no effects. */
.preset-label {
  position: absolute;
  top: calc(50% + var(--u) * (var(--h) / 2 + 2));
  left: 50%;
  transform: translateX(-50%);
  padding: calc(var(--u) * 2) calc(var(--u) * 8);
  border-radius: 999px;
  box-shadow:
    inset 0 1px 0 var(--bevel-hi),
    0 1px 2px var(--shadow-contact);
  color: var(--text);
  font-size: calc(var(--u) * 10);
  line-height: 1.25;
  white-space: nowrap;
  pointer-events: none;
}

/* In: fade + rise 4 px over 200 ms. Out: fade over 240 ms. */
.label-enter-active {
  transition:
    opacity v-bind("`${presetLabel.in}ms`") var(--ease-settle),
    transform v-bind("`${presetLabel.in}ms`") var(--ease-settle);
}

.label-leave-active {
  transition: opacity v-bind("`${presetLabel.out}ms`") var(--ease-exit);
}

.label-enter-from {
  opacity: 0;
  transform: translateX(-50%) translateY(calc(var(--u) * 4));
}

.label-leave-to {
  opacity: 0;
}

/* Glyph fades in and scales 0.9 -> 1. */
.glyph-enter-active {
  transition:
    opacity var(--dur-small) var(--ease-settle),
    transform var(--dur-small) var(--ease-settle);
}

.glyph-leave-active {
  transition: opacity var(--dur-small) var(--ease-exit);
}

.glyph-enter-from {
  opacity: 0;
  transform: scale(0.9);
}

.glyph-leave-to {
  opacity: 0;
}
</style>
