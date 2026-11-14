<script setup lang="ts">
// The introduction: three short looping clips of the real clock on a little
// desk, one idea each, under a headline and one quiet line. Shown on the first
// launch (Rust) and from Settings > Introduction. Done, Skip, the close button
// or Esc close it (and it isn't shown at launch again).
//
// The clip runs full-bleed across the top of the window (the window frames
// it). Pages move on by themselves after one full play (except the last);
// the progress segments show how far along the current clip is. Reduced
// motion: each page shows a still, and nothing moves on by itself.
// SPEC-GAP: the spec has no introduction; added at the user's request.
import { invoke } from "@tauri-apps/api/core";
import { listen, type UnlistenFn } from "@tauri-apps/api/event";
import { getCurrentWindow, LogicalSize } from "@tauri-apps/api/window";
import { computed, onBeforeUnmount, onMounted, ref, watch } from "vue";
import BreakCard from "../components/BreakCard.vue";
import ClockHousing from "../components/ClockHousing.vue";
import Key from "../components/Key.vue";
import { CLIPS, createScene, STAGE_H, STAGE_W, TRAY } from "../intro/clips";
import { Cancelled, tween } from "../intro/timeline";
import { reducedMotion } from "../motion";
import trayDark from "../../src-tauri/icons/tray/dark-taskbar/idle.png";
import trayLight from "../../src-tauri/icons/tray/light-taskbar/idle.png";

/** The window's size at 100% Windows text size (CSS px). */
const WIDTH = 560;
const HEIGHT = 400;
/** The transparent margin around the panel (.window-frame), for its shadow. */
const FRAME = 16;
/** The clip is drawn at STAGE_W x STAGE_H and scaled to the window's width. */
const ZOOM = WIDTH / STAGE_W;

const PAGES: { title: string; sub: string }[] = [
  { title: "Click. Focus. Rest.", sub: "Every 20 minutes, look 20 feet away for 20 seconds." },
  { title: "Find your rhythm.", sub: "Click on or scroll the minutes key: 20, 30, 45 or 60." },
  { title: "Pinch to tuck it away.", sub: "Compact, or into the tray. Right-click the clock for everything else." },
];

const page = ref(0);
const last = computed(() => page.value === PAGES.length - 1);

// --- The clip ----------------------------------------------------------------------

const scene = createScene();
/** The stage's content fades between clips. */
const stageOpacity = ref(1);
/** How far through its current play the clip is (0..1), for its segment. */
const progress = ref(0);
/** Each clip's measured length, once it has played through. */
const measured: (number | undefined)[] = [];
let running: AbortController | undefined;

/** Plays page `i`'s clip on a loop until the page changes (or it closes). */
async function run(i: number) {
  running?.abort();
  const controller = new AbortController();
  running = controller;
  const { signal } = controller;
  const clip = CLIPS[i];
  progress.value = 0;
  try {
    if (stageOpacity.value > 0) {
      await tween(160, (k) => (stageOpacity.value = 1 - k), signal);
    }
    if (reducedMotion.value) {
      clip.still(scene);
      stageOpacity.value = 1;
      progress.value = 1;
      return;
    }
    clip.reset(scene);
    await tween(260, (k) => (stageOpacity.value = k), signal);
    for (let plays = 0; ; plays++) {
      clip.reset(scene);
      const start = performance.now();
      const expected = measured[i] ?? clip.approxMs;
      const ticker = () => {
        if (signal.aborted) return;
        progress.value = Math.min((performance.now() - start) / expected, 1);
        requestAnimationFrame(ticker);
      };
      requestAnimationFrame(ticker);
      await clip.play(scene, signal);
      measured[i] = performance.now() - start;
      // After one full play, on to the next page (the last one stays).
      if (plays === 0 && i < PAGES.length - 1) {
        page.value = i + 1;
        return;
      }
    }
  } catch (err) {
    if (!(err instanceof Cancelled)) throw err;
  }
}

watch(page, run);
watch(reducedMotion, () => run(page.value));

// Where things are on the stage.
const clockBox = computed(() => {
  const c = scene.clock;
  const h = c.h ?? (c.compact ? 92 : 136);
  return {
    left: `${c.x}px`,
    top: `${c.y}px`,
    "--u": `${c.u}px`,
    "--h": h,
    transform: `translate(${c.dx}px, ${c.dy}px) scale(${c.scale})`,
    transformOrigin: `${110 * c.u}px ${(h / 2) * c.u}px`,
    opacity: c.opacity,
  };
});
/** A soft light on the desk, under the clock. */
const lamp = computed(() => {
  const c = scene.clock;
  return {
    left: `${c.x + 110 * c.u}px`,
    top: `${c.y + 60 * c.u}px`,
    opacity: c.visible ? 1 : 0,
  };
});
const pointerStyle = computed(() => ({
  transform: `translate(${scene.pointer.x}px, ${scene.pointer.y}px) scale(${scene.pointer.pressed ? 0.86 : 1})`,
  opacity: scene.pointer.opacity,
}));
const rippleStyle = computed(() => {
  const { x, y, k } = scene.ripple;
  return {
    transform: `translate(${x}px, ${y}px) scale(${0.3 + 0.7 * k})`,
    opacity: 0.5 * (1 - k),
  };
});
const finger = (p: [number, number]) => ({
  transform: `translate(${p[0]}px, ${p[1]}px)`,
  opacity: scene.fingers.opacity,
});
const trayIcon = matchMedia("(prefers-color-scheme: light)").matches ? trayLight : trayDark;

/** Each page's progress segment: done, filling, or still to come. */
const fill = (i: number) => (i < page.value ? 1 : i > page.value ? 0 : progress.value);

// --- Navigation and closing ------------------------------------------------------

function next() {
  if (last.value) close();
  else page.value++;
}
function back() {
  if (page.value > 0) page.value--;
}
function close() {
  running?.abort();
  invoke("close_intro");
}

function onKey(e: KeyboardEvent) {
  if (e.key === "Escape") close();
  else if (e.key === "ArrowRight" || e.key === "Enter") next();
  else if (e.key === "ArrowLeft") back();
  else return;
  e.preventDefault();
}

// Fixed size, scaled by the Windows text-size setting (which WebView2
// applies to the page), as the settings panel does.
async function fitSize() {
  const win = getCurrentWindow();
  const textScale = devicePixelRatio / (await win.scaleFactor());
  await win.setSize(
    new LogicalSize(
      Math.round((WIDTH + 2 * FRAME) * textScale),
      Math.round((HEIGHT + 2 * FRAME) * textScale),
    ),
  );
}

let unlisten: UnlistenFn | undefined;
onMounted(async () => {
  window.addEventListener("keydown", onKey);
  await fitSize();
  // Each open starts at the first page.
  unlisten = await listen("intro://open", () => {
    fitSize();
    if (page.value === 0) run(0);
    else page.value = 0;
  });
  run(0);
});
onBeforeUnmount(() => {
  window.removeEventListener("keydown", onKey);
  running?.abort();
  unlisten?.();
});
</script>

<template>
  <!-- The panel, drawn with the clock's 20 px corner inside a transparent
       margin (see .window-frame in material.css). -->
  <div class="window-frame">
  <div class="intro window-panel plastic">
    <!-- The clip, edge to edge: a little desk with the real clock on it. -->
    <section class="stage" :style="{ height: `${STAGE_H * ZOOM}px` }" aria-hidden="true">
      <!-- Drawn at its own size, scaled up to the window's width. -->
      <div
        class="scene live"
        :style="{
          width: `${STAGE_W}px`,
          height: `${STAGE_H}px`,
          transform: `scale(${ZOOM})`,
          opacity: stageOpacity,
        }"
      >
        <div class="lamp" :style="lamp"></div>

        <div v-if="scene.tray.visible" class="taskbar">
          <img
            class="tray"
            :src="trayIcon"
            alt=""
            :style="{ left: `${TRAY[0] - 8}px`, transform: `scale(${1 + 0.3 * scene.tray.pulse})` }"
          />
        </div>

        <div v-if="scene.clock.visible" class="clock" :style="clockBox">
          <ClockHousing
            :mm="scene.clock.mm"
            :ss="scene.clock.ss"
            :quick-ms="scene.clock.quickMs"
            :dim="scene.clock.dim"
            :glyph="scene.clock.glyph"
            :compact="scene.clock.compact"
            :keys-opacity="scene.clock.keysOpacity"
            :start="
              scene.clock.running ? { icon: 'pause', label: 'Pause' } : { icon: 'play', label: 'Start' }
            "
            :middle="{ preset: true, minutes: scene.clock.minutes, label: '' }"
            :pressed="scene.clock.pressed"
          />
        </div>

        <!-- Dim screen: the desk darkens behind the break card. -->
        <div class="dimmer" :style="{ opacity: scene.dim }"></div>

        <Transition name="popup">
          <div v-if="scene.popup.visible" class="break">
            <BreakCard :card="scene.popup.card" :rested="scene.popup.rested" />
          </div>
        </Transition>

        <span class="finger" :style="finger(scene.fingers.a)"></span>
        <span class="finger" :style="finger(scene.fingers.b)"></span>

        <span v-if="scene.ripple.k >= 0" class="ripple" :style="rippleStyle"></span>

        <!-- The pointer: the plain system arrow, a little enlarged. -->
        <div v-if="scene.pointer.visible" class="pointer" :style="pointerStyle">
          <!-- One notch of scroll: a little plastic chip by the pointer with
               a mouse whose wheel rolls up, under an up chevron. -->
          <div
            class="scroll-chip"
            :style="{
              opacity: scene.scrollCue,
              transform: `translateY(${4 - 4 * scene.scrollCue}px)`,
            }"
          >
            <svg viewBox="0 0 16 26">
              <path class="chev" d="M4.5 4.5L8 1.5l3.5 3" />
              <rect x="3" y="8" width="10" height="16" rx="5" />
              <path
                class="wheel"
                d="M8 12v3"
                :style="{ transform: `translateY(${-2 * scene.scrollCue}px)` }"
              />
            </svg>
          </div>
          <svg class="arrow" viewBox="0 0 13 20">
            <path d="M1 1v15.5l4-3.6 2.6 5.8 2.6-1.1-2.6-5.7h5.4z" />
          </svg>
        </div>
      </div>

      <!-- Over the clip: a strip to drag the window by, and the close button. -->
      <div class="drag" data-tauri-drag-region></div>
      <button class="close" aria-label="Close" @click="close">
        <svg viewBox="0 0 10 10"><path d="M2 2l6 6M8 2l-6 6" /></svg>
      </button>
    </section>

    <Transition name="words" mode="out-in">
      <div :key="page" class="words">
        <h1>{{ PAGES[page].title }}</h1>
        <p>{{ PAGES[page].sub }}</p>
      </div>
    </Transition>

    <footer class="footer">
      <div class="segments" role="tablist" aria-label="Pages">
        <button
          v-for="(p, i) in PAGES"
          :key="i"
          class="segment"
          role="tab"
          :aria-selected="i === page"
          :aria-label="p.title"
          @click="page = i"
        >
          <span class="fill" :style="{ transform: `scaleX(${fill(i)})` }"></span>
        </button>
      </div>
      <div class="actions">
        <button class="text-button" @click="page > 0 ? back() : close()">
          {{ page > 0 ? "Back" : "Skip" }}
        </button>
        <!-- The app's own key: raised plastic, pressed down when clicked. -->
        <div class="keyrow primary">
          <Key :label="last ? 'Done' : 'Next'" show-label @press="next" />
        </div>
      </div>
    </footer>
  </div>
  </div>
</template>

<style scoped>
.intro {
  --u: 1px; /* material.css sizes keys in units; here a unit is a CSS px */
  display: flex;
  flex-direction: column;
  color: var(--text);
  font-size: 13px;
  user-select: none;
}

/* --- The stage: a deep, quiet desk ------------------------------------------------ */

.stage {
  position: relative;
  flex: none;
  overflow: hidden;
  /* Deep charcoal, a touch lighter toward the top, with the plastic's grain:
     a shade above the clock's near-black, so the clock sits on it as an
     object. */
  background-color: #151518;
  background-image:
    var(--grain),
    radial-gradient(130% 100% at 50% -10%, #26262b, transparent 65%);
  background-size:
    var(--grain-size) var(--grain-size),
    100% 100%;
  box-shadow: inset 0 -1px 0 var(--divider);
}

@media (prefers-color-scheme: light) {
  .stage {
    background-color: #e4ded2;
    background-image:
      var(--grain),
      radial-gradient(130% 100% at 50% -10%, #f6f2ea, transparent 65%);
  }
}

/* A recording, not a control: it never takes the pointer. `live`: the clock
   follows the script frame by frame (no easing of its own). */
.scene {
  position: absolute;
  left: 0;
  top: 0;
  transform-origin: 0 0;
  pointer-events: none;
}

.scene > * {
  position: absolute;
}

.clock {
  will-change: transform, opacity;
}

/* A soft pool of light under the clock. */
.lamp {
  width: 360px;
  height: 260px;
  margin: -130px 0 0 -180px;
  border-radius: 50%;
  background: radial-gradient(closest-side, rgba(255, 255, 255, 0.07), transparent);
  transition: opacity 300ms linear;
}

@media (prefers-color-scheme: light) {
  .lamp {
    background: radial-gradient(closest-side, rgba(255, 255, 255, 0.55), transparent);
  }
}

/* Dim screen: everything but the break card darkens. */
.dimmer {
  inset: 0;
  background: rgba(0, 0, 0, 0.5);
}

/* The break card, centred in front of the (dimmed) clock; it rises in like
   the real popup. 245 x 138 units at 0.75 px. */
.break {
  --u: 0.75px;
  left: 144px;
  top: 48px;
  filter: drop-shadow(0 10px 24px rgba(0, 0, 0, 0.45));
}

.popup-enter-active {
  transition:
    opacity var(--dur-popup-enter) var(--ease-settle),
    transform var(--dur-popup-enter) var(--ease-settle);
}

.popup-enter-from {
  opacity: 0;
  transform: translateY(8px) scale(0.96);
}

.popup-leave-active {
  transition:
    opacity var(--dur-popup-exit) var(--ease-exit),
    transform var(--dur-popup-exit) var(--ease-exit);
}

.popup-leave-to {
  opacity: 0;
  transform: scale(0.98);
}

/* A strip of taskbar along the bottom, with the tray icon. */
.taskbar {
  left: 0;
  right: 0;
  bottom: 0;
  height: 24px;
  background: rgba(0, 0, 0, 0.35);
  box-shadow: inset 0 1px 0 rgba(255, 255, 255, 0.05);
  backdrop-filter: blur(6px);
}

@media (prefers-color-scheme: light) {
  .taskbar {
    background: rgba(255, 255, 255, 0.45);
    box-shadow: inset 0 1px 0 rgba(0, 0, 0, 0.06);
  }
}

.tray {
  position: absolute;
  top: 4px;
  width: 16px;
  height: 16px;
}

/* A fingertip on the touchpad: a soft lens, centred on its point. */
.finger {
  left: -12px;
  top: -12px;
  width: 24px;
  height: 24px;
  border-radius: 50%;
  background: radial-gradient(circle at 40% 35%, rgba(255, 255, 255, 0.32), rgba(255, 255, 255, 0.1));
  box-shadow:
    inset 0 0 0 1px rgba(255, 255, 255, 0.45),
    0 2px 8px rgba(0, 0, 0, 0.25);
}

/* Where the pointer clicked: a faint ring, spreading and fading. */
.ripple {
  left: -14px;
  top: -14px;
  width: 28px;
  height: 28px;
  border-radius: 50%;
  box-shadow: inset 0 0 0 1.5px rgba(255, 255, 255, 0.9);
}

/* The pointer's tip is its (x, y). */
.pointer {
  left: 0;
  top: 0;
  transform-origin: 0 0;
}

.arrow {
  display: block;
  width: 16px;
  height: 25px;
  margin: -1px 0 0 -1px;
  fill: #fff;
  stroke: #111;
  stroke-width: 1;
  stroke-linejoin: round;
  filter: drop-shadow(0 2px 2px rgba(0, 0, 0, 0.4));
}

/* One scroll notch: a small plastic chip up and to the right of the pointer,
   like the app's tooltips, holding a mouse with its wheel rolling up. */
.scroll-chip {
  position: absolute;
  left: 18px;
  top: -30px;
  display: flex;
  align-items: center;
  justify-content: center;
  width: 26px;
  height: 36px;
  /* A floating surface: the menu's and dropdown lists' 10 px. */
  border-radius: 10px;
  background-color: var(--key);
  background-image: linear-gradient(to bottom, var(--dome-top), var(--dome-bottom));
  box-shadow:
    inset 0 1px 0 var(--bevel-hi),
    0 2px 8px rgba(0, 0, 0, 0.45);
  color: var(--text);
}

.scroll-chip svg {
  width: 16px;
  height: 26px;
  fill: none;
  stroke: currentColor;
  stroke-width: 1.4;
  stroke-linecap: round;
  stroke-linejoin: round;
  overflow: visible;
}

.scroll-chip .chev {
  stroke-width: 1.6;
}

/* Over the clip: drag the window by its top; a quiet round close button. */
.drag {
  position: absolute;
  left: 0;
  right: 0;
  top: 0;
  height: 44px;
}

.close {
  position: absolute;
  top: 12px;
  right: 12px;
  width: 28px;
  height: 28px;
  display: flex;
  align-items: center;
  justify-content: center;
  border-radius: 50%;
  background: rgba(255, 255, 255, 0.08);
  color: rgba(255, 255, 255, 0.7);
  backdrop-filter: blur(8px);
}

.close:hover {
  background: rgba(255, 255, 255, 0.16);
  color: #fff;
}

@media (prefers-color-scheme: light) {
  .close {
    background: rgba(0, 0, 0, 0.06);
    color: rgba(0, 0, 0, 0.55);
  }

  .close:hover {
    background: rgba(0, 0, 0, 0.12);
    color: #000;
  }
}

.close svg {
  width: 10px;
  height: 10px;
  fill: none;
  stroke: currentColor;
  stroke-width: 1.3px;
  stroke-linecap: round;
}

/* --- Words ---------------------------------------------------------------------- */

.words {
  flex: 1;
  padding: 22px 32px 0;
}

h1 {
  font-family: "Segoe UI Variable Display", "Segoe UI", system-ui, sans-serif;
  font-size: 26px;
  font-weight: 600;
  letter-spacing: -0.015em;
  line-height: 1.15;
  color: var(--text);
}

.words p {
  margin-top: 8px;
  max-width: 440px;
  color: var(--text-muted);
  font-size: 14px;
  line-height: 1.5;
}

/* The headline leads, the line follows a beat later. */
.words-enter-active h1,
.words-enter-active p {
  transition:
    opacity 260ms linear,
    transform 340ms var(--ease-settle);
}

.words-enter-active p {
  transition-delay: 60ms;
}

.words-enter-from h1,
.words-enter-from p {
  opacity: 0;
  transform: translateY(6px);
}

.words-leave-active {
  transition: opacity 140ms linear;
}

.words-leave-to {
  opacity: 0;
}

:global(.reduced-motion) .words-enter-from h1,
:global(.reduced-motion) .words-enter-from p {
  transform: none;
}

/* --- Footer --------------------------------------------------------------------- */

.footer {
  display: flex;
  align-items: center;
  justify-content: space-between;
  height: 68px;
  flex: none;
  padding: 0 32px 4px;
}

/* Story-style progress: one slim segment per page; the current one fills as
   its clip plays. */
.segments {
  display: flex;
  gap: 6px;
}

.segment {
  position: relative;
  width: 28px;
  height: 3px;
  overflow: hidden;
  border-radius: 2px;
  background: var(--divider);
  box-shadow: inset 0 0 0 1px color-mix(in srgb, var(--text) 10%, transparent);
}

/* A bigger target than the bar itself. */
.segment::before {
  content: "";
  position: absolute;
  inset: -10px -2px;
}

.fill {
  position: absolute;
  inset: 0;
  background: var(--text);
  transform-origin: 0 50%;
}

.actions {
  display: flex;
  align-items: center;
  gap: 6px;
}

/* Back / Skip: flat, but the same height and corner radius as the Next key
   beside it (its channel's 8 px). */
.text-button {
  height: 36px;
  padding: 0 14px;
  border-radius: 8px;
  color: var(--text-muted);
}

.text-button:hover {
  background: var(--item-hover);
  color: var(--text);
}

/* Next / Done: one of the app's keys in its own channel, as the settings
   panel's Reset position. */
.primary {
  --row-r-top: 8px;
  --row-r-bottom: 8px;
  width: 96px;
  height: 36px;
}

.primary :deep(.key-label) {
  color: var(--text);
  font-size: 13px;
  font-weight: 500;
}
</style>
