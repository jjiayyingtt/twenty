<script setup lang="ts">
// The flip-clock widget window: the clock (ClockHousing) wired to the timer,
// with dragging, resizing from its edges, the mode changes (useWidgetMode) and
// the preset label below it.
//
// The housing is 220 units (`--u`) wide, which is 220 px at the default size;
// the window adds 24 units of shadow padding on every side (268 x 184, or
// 268 x 140 compact). Everything is in `--u`, derived from the window width,
// so it all scales together. Not px: WebView2 enlarges px by the Windows
// text-size setting, which would push the housing past the window's edges.
import { invoke } from "@tauri-apps/api/core";
import { listen, type UnlistenFn } from "@tauri-apps/api/event";
import { getCurrentWindow } from "@tauri-apps/api/window";
import { computed, onBeforeUnmount, onMounted, ref, watch } from "vue";
import { clack } from "../audio";
import ClockHousing from "../components/ClockHousing.vue";
import { useDragMomentum, type Handle } from "../composables/useDragMomentum";
import { usePresetWind } from "../composables/usePresetWind";
import { useTimer, type Preset } from "../composables/useTimer";
import { useWidgetMode } from "../composables/useWidgetMode";
import { flip, presetLabel, wiggle } from "../motion";
import { PRESETS, presetById } from "../presets";

const { snapshot, toggle, setPreset, reset } = useTimer();

// Click the clock face: start / pause. Drag it: move it.
const drag = useDragMomentum(toggle);
const { lifted } = drag;

// Resize from any edge or corner: invisible handles straddling the housing's
// edge, half on its outer plastic margin and half just outside it.
const HANDLES: Handle[] = ["n", "s", "e", "w", "ne", "nw", "se", "sw"];

const clock = ref<InstanceType<typeof ClockHousing>>();
/** The housing element (the clock's root), for the mode changes' animations. */
const housing = computed<HTMLElement | undefined>(() => clock.value?.$el);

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

/** Changes the preset, with the wind on the minutes card. */
function changePreset(index: number) {
  const next = PRESETS[index];
  changedTo.value = next.id;
  setPreset(next.id);
  // Hold the wind's last frame until the final flip has finished.
  const fullFlip = flip.fall + flip.land + flip.bounce + flip.rolloverDelay;
  wind.start(cards.value, next.minutes, fullFlip + 50);
}

let wiggleAnim: Animation | undefined;

/** Blocked: the Preset key's icon wiggles +-4deg, 2 cycles; nothing changes. */
function blocked() {
  const icon = clock.value?.middleIcon();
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
// round at either end (endless). Ctrl+scroll is left to the widget, which
// swallows it (so the page never zooms).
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
  if (!presetMode.value) return blocked();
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
// SPEC-GAP: during a break or snooze start/pause doesn't apply, so the key is
// disabled (as the menu's Start/Pause item is).
const startKey = computed(() => ({
  ...(state.value === "focusing" || state.value === "snoozed"
    ? { icon: "pause" as const, label: "Pause" }
    : { icon: "play" as const, label: state.value === "paused" ? "Resume" : "Start" }),
  disabled: !["idle", "focusing", "paused"].includes(state.value),
}));

/** The middle key: the preset's minutes while Idle, Reset once started. */
const middleKey = computed(() => ({
  preset: presetMode.value,
  minutes: shownPreset.value.minutes,
  label: presetMode.value ? `${shownPreset.value.label} preset · press or scroll to change` : "Reset",
  disabled: !presetMode.value && resetDisabled.value,
}));

// Right-click or the Menu key: the context menu, at the cursor.
const openMenu = () => invoke("open_menu");

// --- Normal / compact / minimised (menu, pinch): see useWidgetMode --------------------

const { compact, live, rootStyle, housingStyle, keysOpacity, onHover } = useWidgetMode(housing);

/** The pointer over the widget: the preset label shows, and auto-compact
 *  unfolds the keys. */
function hover(inside: boolean) {
  hovered.value = inside;
  onHover(inside);
}

// --- Click-through shadow margin ------------------------------------------------

// The window's outer 18 units (of 268) are only shadow: the housing is 24 in
// and its resize handles reach 6 past it. The pointer there makes the window
// click-through, so clicks reach whatever is behind it; Rust watches the
// cursor until it is back on the clock or off the window (widget.rs, which
// uses the same band).
const SHADOW_ONLY_UNITS = 18;

/** Clicks in the margin are passing through (until Rust says otherwise). */
let passingThrough = false;

function onRootMove(e: PointerEvent) {
  const band = (innerWidth / 268) * SHADOW_ONLY_UNITS;
  const inMargin =
    e.clientX < band ||
    e.clientY < band ||
    e.clientX >= innerWidth - band ||
    e.clientY >= innerHeight - band;
  if (!inMargin) {
    passingThrough = false;
    return;
  }
  // Not mid-drag or mid-resize (a button down), and once per visit.
  if (e.buttons !== 0 || passingThrough) return;
  passingThrough = true;
  invoke("widget_pass_through");
}

/** A pointerleave while click-through is the webview losing the pointer, not
 *  the pointer leaving: Rust says when it really leaves. */
function onRootLeave() {
  if (!passingThrough) hover(false);
}

let unlistenLeft: UnlistenFn | undefined;
listen("widget://pointer-left", () => {
  passingThrough = false;
  hover(false);
}).then((stop) => (unlistenLeft = stop));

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
  unlistenLeft?.();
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
    :class="{ compact, live }"
    :style="rootStyle"
    @wheel="drag.onWheel"
    @pointerenter="hover(true)"
    @pointerleave="onRootLeave"
    @pointermove="onRootMove"
  >
    <!-- SPEC-GAP: audio lives in the widget webview; the popup's countdown
         card asks it to clack (audio://clack). -->
    <ClockHousing
      ref="clock"
      :class="{ lifted }"
      :style="housingStyle"
      data-tip-avoid
      :mm="cards.mm"
      :ss="cards.ss"
      :quick-ms="cards.quickMs"
      :dim="dim"
      :glyph="glyph"
      :compact="compact"
      :keys-opacity="keysOpacity"
      :start="startKey"
      :middle="middleKey"
      v-on="drag.housing"
      @contextmenu.prevent="openMenu"
      @land="clack"
      @start="toggle"
      @middle="onMiddleKey"
      @middle-wheel="onPresetWheel"
      @menu="openMenu"
    />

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
  /* The housing sits at the top of the window (24 units of shadow padding
     above it): when the height changes, the face stays put and the keys fold
     away below it, and the window's top edge never moves (see
     useWidgetMode). At rest it fills the window either way. */
  align-items: flex-start;
  justify-content: center;
  padding-top: calc(var(--u) * 24);
  transition: --h 220ms var(--ease-settle);
}

.root.compact {
  --h: 92;
}


/* Following the fingers of a pinch: no easing, it tracks them exactly. */
.root.live,
.root.live .housing {
  transition: none;
}

/* Reduced motion: mode changes fade only (no growing or shrinking). */
:global(.reduced-motion) .root {
  transition: none;
}

/* Pickup: it rises off the desk a touch, 2.5% bigger with a slightly deeper
   shadow, settling into the lift over 160 ms. Inside the window's 24-unit
   shadow padding. */
.housing.lifted {
  transform: scale(1.025);
  box-shadow:
    inset 0 1px 0 var(--bevel-hi),
    inset 0 -1px 0 var(--bevel-lo),
    0 calc(var(--u) * 8) calc(var(--u) * 14) calc(var(--u) * -4) var(--shadow-drop),
    0 calc(var(--u) * 2) calc(var(--u) * 4) var(--shadow-contact);
  transition-duration: 160ms;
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
  /* Just below the housing (which starts 24 units down). */
  top: calc(var(--u) * (24 + var(--h) + 2));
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

</style>
