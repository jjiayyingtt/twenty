<script setup lang="ts">
// The settings panel: one window with a custom title bar (drag, minimise,
// close). Rust shows it (with focus) from the menu's Settings item. Esc and
// Alt+F4 close it (it is hidden, not destroyed).
//
// Everything in Settings takes effect at once: settings live in the shared
// store, which every window follows (see settings.ts).
import { invoke } from "@tauri-apps/api/core";
import { emit, listen, type UnlistenFn } from "@tauri-apps/api/event";
import { currentMonitor, getCurrentWindow, LogicalSize } from "@tauri-apps/api/window";
import { disable, enable, isEnabled } from "@tauri-apps/plugin-autostart";
import { computed, onBeforeUnmount, onMounted, ref } from "vue";
import { EVENT_PREVIEW } from "../audio";
import Dropdown from "../components/Dropdown.vue";
import Key from "../components/Key.vue";
import Options from "../components/Options.vue";
import { useTimer } from "../composables/useTimer";
import { easing, reducedMotion } from "../motion";
import { PRESETS } from "../presets";
import {
  CHIMES,
  CLICK_OUTSIDE,
  SNOOZE_MINUTES,
  setSetting,
  settings,
  type Chime,
  type ClickOutside,
} from "../settings";

/** The panel's size at 100% Windows text size (CSS px). */
const WIDTH = 420;
const HEIGHT = 600;

const win = getCurrentWindow();
const page = ref<HTMLElement>();

// --- Settings ------------------------------------------------------------------

const { snapshot, setPreset } = useTimer();
// Presets can only change while Idle or Paused.
const canChangePreset = computed(
  () => snapshot.value?.state === "idle" || snapshot.value?.state === "paused",
);

const CLICK_OUTSIDE_LABELS: Record<ClickOutside, string> = {
  nothing: "Nothing",
  skip: "Skip",
  snooze: "Snooze",
  block: "Block",
};

const CHIME_LABELS: Record<Chime, string> = {
  bell: "Bell",
  glass: "Glass",
  wood: "Wood",
  soft: "Soft",
};

// The dropdowns' choices. Presets can only change while Idle or Paused.
const presetOptions = computed(() =>
  PRESETS.map((p) => ({
    value: p.id,
    label: `${p.label} · ${p.minutes} min`,
    disabled: !canChangePreset.value && snapshot.value?.preset !== p.id,
  })),
);
const chimeOptions = CHIMES.map((c) => ({ value: c, label: CHIME_LABELS[c] }));
const clickOutsideOptions = CLICK_OUTSIDE.map((a) => ({ value: a, label: CLICK_OUTSIDE_LABELS[a] }));

const preview = (chime: Chime) => emit(EVENT_PREVIEW, chime);

// The volume follows the slider live; it's saved when the slider is let go.
const volume = computed(() => Math.round(settings.volume * 100));
const onVolume = (e: Event, save: boolean) =>
  setSetting("volume", Number((e.target as HTMLInputElement).value) / 100, save);

// Launch on startup is the autostart plugin's own state.
const launchOnStartup = ref(false);
async function readAutostart() {
  try {
    launchOnStartup.value = await isEnabled();
  } catch (err) {
    console.warn("autostart:", err);
  }
}
async function setLaunchOnStartup(on: boolean) {
  try {
    await (on ? enable() : disable());
  } finally {
    await readAutostart();
  }
}

const resetPosition = () => invoke("reset_widget_position");

// --- Gestures and shortcuts (reference only) ----------------------------------------

/** One way to control the clock: the input (as key-like tags) and what it does. */
interface Gesture {
  input: string[];
  action: string;
}

const GESTURES: { title: string; note?: string; items: Gesture[] }[] = [
  {
    title: "On the clock",
    items: [
      { input: ["Click"], action: "Start / pause" },
      { input: ["Drag"], action: "Move (snaps to the nearest edge)" },
      { input: ["Drag an edge"], action: "Resize" },
      { input: ["Pinch in"], action: "Normal → compact → minimised" },
      { input: ["Pinch out"], action: "Compact → normal" },
      { input: ["Right-click"], action: "Menu" },
      { input: ["Click / scroll the minutes key"], action: "Change preset (while idle)" },
    ],
  },
  {
    title: "Compact clock",
    note: "No keys: the clock face and the menu do it all.",
    items: [
      { input: ["Click"], action: "Start / pause" },
      { input: ["Right-click"], action: "Reset, presets, size, more" },
      { input: ["Pinch in"], action: "Minimise into the tray" },
      { input: ["Pinch out"], action: "Back to normal" },
    ],
  },
  {
    title: "Tray icon",
    items: [
      { input: ["Click"], action: "Start / pause" },
      { input: ["Right-click"], action: "Menu (Show clock when minimised)" },
    ],
  },
  {
    title: "Break popup",
    items: [
      { input: ["Esc"], action: "Skip (once the popup is clicked)" },
      { input: ["Click outside"], action: "As set in Click outside popup" },
    ],
  },
];

// --- Window -------------------------------------------------------------------

const close = () => invoke("hide_panel");
const minimise = () => win.minimize();

/** Which page shows: Settings, or the gestures reference (from its row). */
type View = "settings" | "gestures";
const view = ref<View>("settings");
const go = (next: View) => (view.value = next);

/** The scrolling area around the pages (its scrollbar doesn't slide). */
const panes = ref<HTMLElement>();

// A page about to slide out: keep it where it was scrolled to as it leaves
// the flow, and start the new page at the top.
function beforeLeave(el: Element) {
  const area = panes.value;
  if (!area) return;
  (el as HTMLElement).style.top = `${-area.scrollTop}px`;
  area.scrollTop = 0;
}

// Esc: back from the gestures page, otherwise close.
function onKey(e: KeyboardEvent) {
  if (e.key !== "Escape") return;
  if (view.value === "gestures") go("settings");
  else close();
}

/** Open: 150 ms fade and a slight rise (a fade only with reduced motion). */
function playOpen() {
  page.value?.animate(
    [
      { opacity: 0, transform: reducedMotion.value ? "none" : "translateY(6px)" },
      { opacity: 1, transform: "none" },
    ],
    { duration: 150, easing: easing.settle },
  );
}

/** The tallest the panel may be: this share of the screen's work area. */
const MAX_SCREEN_SHARE = 0.7;

// Fixed size, scaled by the Windows text-size setting (which WebView2 applies
// to the page) so the content fits; but never taller than 70% of the work
// area of the screen it's on (the panes scroll instead).
async function fitSize() {
  const scale = await win.scaleFactor();
  const textScale = devicePixelRatio / scale;
  let height = HEIGHT * textScale;
  const monitor = await currentMonitor();
  if (monitor) {
    height = Math.min(height, (monitor.workArea.size.height / monitor.scaleFactor) * MAX_SCREEN_SHARE);
  }
  await win.setSize(new LogicalSize(Math.round(WIDTH * textScale), Math.round(height)));
}

function show() {
  // Always opens on Settings.
  view.value = "settings";
  fitSize();
  readAutostart();
  playOpen();
}

const unlisten: UnlistenFn[] = [];

onMounted(async () => {
  window.addEventListener("keydown", onKey);
  await fitSize();
  unlisten.push(await listen("panel://open", show));
  readAutostart();
});

onBeforeUnmount(() => {
  window.removeEventListener("keydown", onKey);
  unlisten.forEach((stop) => stop());
});
</script>

<template>
  <div class="panel plastic">
    <!-- Custom title bar: drag anywhere on it; minimise and close. -->
    <header class="titlebar" data-tauri-drag-region>
      <!-- On the gestures page: a back arrow to Settings. -->
      <Transition name="back">
        <button v-if="view === 'gestures'" class="back" aria-label="Back to Settings" @click="go('settings')">
          <svg viewBox="0 0 10 10"><path d="M6.5 1.5L3 5l3.5 3.5" /></svg>
        </button>
      </Transition>
      <span class="title" data-tauri-drag-region>
        {{ view === "gestures" ? "Gestures & shortcuts" : "Settings" }}
      </span>
      <button class="caption" aria-label="Minimise" @click="minimise">
        <svg viewBox="0 0 10 10"><path d="M1 5h8" /></svg>
      </button>
      <button class="caption" aria-label="Close" @click="close">
        <svg viewBox="0 0 10 10"><path d="M1.5 1.5l7 7M8.5 1.5l-7 7" /></svg>
      </button>
    </header>

    <div ref="page" class="page">
      <div ref="panes" class="panes">
        <!-- Pages slide: the gestures page comes in from the right and goes
             back out to it. -->
        <Transition
          :name="view === 'gestures' ? 'forward' : 'backward'"
          @before-leave="beforeLeave"
        >
          <section v-if="view === 'settings'" key="settings" class="pane settings">
            <h2 class="group">Timer</h2>
            <div class="row">
              <span class="label">Preset</span>
              <div class="control end">
                <span v-if="!canChangePreset" class="caption-text">While idle or paused</span>
                <Dropdown
                  label="Preset"
                  :value="snapshot?.preset ?? 'classic'"
                  :options="presetOptions"
                  @change="setPreset"
                />
              </div>
            </div>

            <!-- A short choice: flat text options, the chosen one on a pill. -->
            <div class="row">
              <span class="label">Snooze length</span>
              <Options
                label="Snooze length"
                unit="min"
                :value="settings.snoozeMinutes"
                :options="SNOOZE_MINUTES.map((m) => ({ value: m, label: `${m}` }))"
                @change="(m) => setSetting('snoozeMinutes', m)"
              />
            </div>

            <h2 class="group">Sound</h2>
            <div v-for="which in (['breakStartChime', 'breakEndChime'] as const)" :key="which" class="row">
              <span class="label">{{ which === "breakStartChime" ? "Break start" : "Break end" }}</span>
              <div class="control end">
                <Dropdown
                  :label="which === 'breakStartChime' ? 'Break start chime' : 'Break end chime'"
                  :value="settings[which]"
                  :options="chimeOptions"
                  @change="(c) => setSetting(which, c)"
                />
                <div class="keyrow seg preview">
                  <Key :label="`Preview ${CHIME_LABELS[settings[which]]}`" @press="preview(settings[which])">
                    <svg viewBox="0 0 24 24"><path d="M9 6.5v11l8.5-5.5z" /></svg>
                  </Key>
                </div>
              </div>
            </div>

            <div class="row">
              <span class="label">Volume</span>
              <div class="control inline">
                <input
                  class="slider"
                  type="range"
                  min="0"
                  max="100"
                  :value="volume"
                  :style="{ '--fill': `${volume}%` }"
                  aria-label="Volume"
                  @input="onVolume($event, false)"
                  @change="onVolume($event, true)"
                />
                <span class="value">{{ volume }}%</span>
                <!-- Mute: pressed in while muted. -->
                <div class="keyrow seg preview">
                  <Key
                    :label="settings.muted ? 'Unmute' : 'Mute'"
                    :active="settings.muted"
                    @press="setSetting('muted', !settings.muted)"
                  >
                    <Transition name="icon" mode="out-in">
                      <svg v-if="settings.muted" key="muted" viewBox="0 0 24 24">
                        <path d="M5 9.5h3l4-3.5v12l-4-3.5H5zM15.5 9.5l5 5M20.5 9.5l-5 5" />
                      </svg>
                      <svg v-else key="sound" viewBox="0 0 24 24">
                        <path d="M5 9.5h3l4-3.5v12l-4-3.5H5zM15.5 9a4 4 0 0 1 0 6M18 6.5a7.5 7.5 0 0 1 0 11" />
                      </svg>
                    </Transition>
                  </Key>
                </div>
              </div>
            </div>

            <div class="row">
              <span class="label">Flip sound</span>
              <button
                class="switch"
                role="switch"
                :aria-checked="settings.flipClack"
                aria-label="Flip sound"
                @click="setSetting('flipClack', !settings.flipClack)"
              ></button>
            </div>

            <h2 class="group">Breaks</h2>
            <div class="row">
              <span class="label" v-tip="'Dim every screen while a break is up'">Dim screen</span>
              <button
                class="switch"
                role="switch"
                :aria-checked="settings.dimScreen"
                aria-label="Dim screen during breaks"
                @click="setSetting('dimScreen', !settings.dimScreen)"
              ></button>
            </div>

            <div class="row">
              <span class="label" v-tip="'During a break. Block: nothing behind the popup can be clicked'">Click outside popup</span>
              <Dropdown
                label="Click outside popup"
                :value="settings.clickOutside"
                :options="clickOutsideOptions"
                @change="(a) => setSetting('clickOutside', a)"
              />
            </div>

            <h2 class="group">General</h2>
            <div class="row">
              <span class="label">Reduced motion</span>
              <button
                class="switch"
                role="switch"
                :aria-checked="settings.reducedMotion"
                aria-label="Reduced motion"
                @click="setSetting('reducedMotion', !settings.reducedMotion)"
              ></button>
            </div>

            <div class="row">
              <span class="label">Launch on startup</span>
              <button
                class="switch"
                role="switch"
                :aria-checked="launchOnStartup"
                aria-label="Launch on startup"
                @click="setLaunchOnStartup(!launchOnStartup)"
              ></button>
            </div>

            <div class="row">
              <span class="label">Clock position</span>
              <div class="keyrow seg action">
                <Key label="Reset position" show-label @press="resetPosition" />
              </div>
            </div>

            <!-- Opens the gestures reference page. -->
            <button class="row link" @click="go('gestures')">
              <span class="label">Gestures &amp; shortcuts</span>
              <svg class="chevron" viewBox="0 0 10 10" aria-hidden="true"><path d="M3.5 1.5L7 5 3.5 8.5" /></svg>
            </button>
          </section>

          <!-- Reference: how to control the clock, compact mode included. -->
          <section v-else key="gestures" class="pane gestures-page">
            <section v-for="g in GESTURES" :key="g.title" class="gestures">
              <h3 class="gesture-title">{{ g.title }}</h3>
              <p v-if="g.note" class="caption-text gesture-note">{{ g.note }}</p>
              <dl>
                <div v-for="item in g.items" :key="item.input.join('+') + item.action" class="gesture">
                  <dt>{{ item.action }}</dt>
                  <dd>
                    <template v-for="(k, i) in item.input" :key="k">
                      <span v-if="i > 0" class="plus">+</span>
                      <kbd>{{ k }}</kbd>
                    </template>
                  </dd>
                </div>
              </dl>
            </section>
          </section>
        </Transition>
      </div>
    </div>
  </div>
</template>

<style scoped>
.panel {
  --u: 1px; /* material.css sizes keys in units; here a unit is a CSS px */
  display: flex;
  flex-direction: column;
  height: 100vh;
  color: var(--text);
  font-size: 13px;
  user-select: none;
}

/* --- Title bar ------------------------------------------------------------------ */

.titlebar {
  display: flex;
  align-items: center;
  height: 36px;
  flex: none;
  padding-left: 16px;
}

.title {
  flex: 1;
  color: var(--text-muted);
  font-size: 12px;
}

/* Flat caption buttons, like the system's (no colour on close: monochrome). */
.caption {
  width: 46px;
  height: 36px;
  display: flex;
  align-items: center;
  justify-content: center;
  color: var(--text-muted);
}

.caption:hover {
  background: var(--item-hover);
  color: var(--text);
}

.caption svg {
  width: 10px;
  height: 10px;
  fill: none;
  stroke: currentColor;
  stroke-width: 1px;
}

/* --- Page ------------------------------------------------------------------------- */

.page {
  display: flex;
  flex-direction: column;
  flex: 1;
  min-height: 0;
}

.keyrow {
  --row-r-top: 9px;
  --row-r-bottom: 9px;
  --icon-size: 12px;
}

/* The scrolling area. The scrollbar belongs to it, not to the pages, so it
   stays put while a page slides in or out; the slide is clipped at its sides. */
.panes {
  position: relative;
  flex: 1;
  min-height: 0;
  overflow-x: hidden;
  overflow-y: auto;
}

.pane {
  padding: 18px 20px;
}

/* A page sliding out is lifted out of the flow (so the new page takes it at
   once), held where it was scrolled to (see beforeLeave). */
.pane.forward-leave-active,
.pane.backward-leave-active {
  position: absolute;
  left: 0;
  right: 0;
}

/* When the page scrolls (a short screen or a large text size): a thin, light
   scrollbar rather than the system's, a little brighter on hover. */
.panes::-webkit-scrollbar {
  width: 4px;
}

.panes::-webkit-scrollbar-track {
  background: transparent;
}

.panes::-webkit-scrollbar-thumb {
  border-radius: 2px;
  background: var(--scrollbar);
}

.panes::-webkit-scrollbar-thumb:hover {
  background: var(--scrollbar-hover);
}

.caption-text {
  color: var(--text-muted);
  font-size: 11px;
}

/* --- Settings ------------------------------------------------------------------------ */

.settings {
  padding-top: 4px;
}

/* A small muted heading over each group of rows. */
.group {
  margin: 12px 0 2px;
  color: var(--text-muted);
  font-size: 11px;
  font-weight: 500;
  letter-spacing: 0.04em;
  text-transform: uppercase;
}

.group:first-child {
  margin-top: 4px;
}

/* A thin line, a little lighter than the plastic, between groups: above each
   heading but the first. */
.group:not(:first-child) {
  margin-top: 6px;
  padding-top: 8px;
  border-top: 1px solid var(--divider);
}

/* A flat list: label left, control right; no lines between rows (the group
   headings do the separating). */
.row {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 12px;
  min-height: 38px;
  padding: 4px 0;
}

.label {
  flex: none;
  width: 118px;
  line-height: 1.25;
}

.control {
  flex: 1;
  min-width: 0;
}

/* A dropdown (and anything beside it) at the right end of the row. */
.end {
  display: flex;
  align-items: center;
  justify-content: flex-end;
  gap: 8px;
}


.inline {
  display: flex;
  align-items: center;
  gap: 8px;
}

.seg {
  height: 30px;
  --row-r-top: 8px;
  --row-r-bottom: 8px;
}

/* --- Pages: Settings <-> Gestures & shortcuts ------------------------------------ */

/* The title bar's back arrow (on the gestures page), flat like the captions. */
.back {
  width: 32px;
  height: 36px;
  margin-left: -12px;
  display: flex;
  align-items: center;
  justify-content: center;
  color: var(--text-muted);
}

.back:hover {
  background: var(--item-hover);
  color: var(--text);
}

.back svg,
.chevron {
  width: 10px;
  height: 10px;
  fill: none;
  stroke: currentColor;
  stroke-width: 1.3px;
  stroke-linecap: round;
  stroke-linejoin: round;
}

.back-enter-active,
.back-leave-active {
  transition: opacity 150ms linear;
}

.back-enter-from,
.back-leave-to {
  opacity: 0;
}

/* The row that opens the gestures page: the whole row is the button. */
.row.link {
  width: calc(100% + 12px);
  margin: 2px -6px 0;
  padding: 4px 6px;
  border-radius: 6px;
  color: var(--text);
  text-align: left;
}

.row.link:hover {
  background: var(--item-hover);
}

.row.link .label {
  width: auto;
}

.chevron {
  color: var(--text-muted);
}

/* Going to the gestures page it slides in from the right (Settings moves off
   to the left); going back, the reverse. Fade only with reduced motion. */
.forward-enter-active,
.forward-leave-active,
.backward-enter-active,
.backward-leave-active {
  transition:
    transform 220ms var(--ease-settle),
    opacity 180ms linear;
}

.forward-enter-from,
.backward-leave-to {
  opacity: 0;
  transform: translateX(24px);
}

.forward-leave-to,
.backward-enter-from {
  opacity: 0;
  transform: translateX(-24px);
}

:global(.reduced-motion) .forward-enter-from,
:global(.reduced-motion) .forward-leave-to,
:global(.reduced-motion) .backward-enter-from,
:global(.reduced-motion) .backward-leave-to {
  transform: none;
}

/* --- Gestures & shortcuts: a quiet reference list ------------------------------- */

.gestures + .gestures {
  margin-top: 14px;
  padding-top: 12px;
  border-top: 1px solid var(--divider);
}

.gesture-title {
  margin-bottom: 4px;
  color: var(--text);
  font-size: 12px;
  font-weight: 500;
}

.gesture-note {
  margin: -2px 0 4px;
}

/* What it does on the left, the input (key-like tags) on the right. */
.gesture {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 12px;
  min-height: 26px;
}

.gesture dt {
  color: var(--text-muted);
  font-size: 12px;
}

.gesture dd {
  display: flex;
  align-items: center;
  justify-content: flex-end;
  flex-wrap: wrap;
  flex: none;
  gap: 3px;
}

/* A small flat keycap: just a hairline and a faint fill, not a raised key. */
kbd {
  display: inline-block;
  padding: 1px 6px;
  border-radius: 4px;
  background: var(--item-hover);
  box-shadow: inset 0 0 0 1px var(--divider);
  color: var(--text);
  font-family: inherit;
  font-size: 11px;
  line-height: 1.5;
  white-space: nowrap;
}

.plus {
  color: var(--text-muted);
  font-size: 11px;
}

/* The mute icon crossfades between speaker and muted speaker. */
.icon-enter-active,
.icon-leave-active {
  transition:
    opacity 80ms linear,
    transform 80ms var(--ease-settle);
}

.icon-enter-from,
.icon-leave-to {
  opacity: 0;
  transform: scale(0.85);
}

:global(.reduced-motion) .icon-enter-from,
:global(.reduced-motion) .icon-leave-to {
  transform: none;
}

/* The mute key stays pressed in while muted, but pressing it again unmutes. */
.preview .key {
  cursor: pointer;
}

.preview {
  width: 34px;
  flex: none;
}

.action {
  width: 130px;
  flex: none;
}

.slider {
  flex: 1;
}

.value {
  width: 36px;
  text-align: right;
  color: var(--text-muted);
  font-variant-numeric: tabular-nums;
}
</style>
