<script setup lang="ts">
// The control panel: one window with a custom title bar (drag, minimise,
// close) and two tabs, Stats and Settings. Rust shows it (with focus) from the
// menu's Stats / Settings items and says which tab. Esc and Alt+F4 close it
// (it is hidden, not destroyed).
//
// Everything in Settings takes effect at once: settings live in the shared
// store, which every window follows (see settings.ts).
import { invoke } from "@tauri-apps/api/core";
import { emit, listen, type UnlistenFn } from "@tauri-apps/api/event";
import { getCurrentWindow, LogicalSize } from "@tauri-apps/api/window";
import { disable, enable, isEnabled } from "@tauri-apps/plugin-autostart";
import { computed, nextTick, onBeforeUnmount, onMounted, ref } from "vue";
import { EVENT_PREVIEW } from "../audio";
import Key from "../components/Key.vue";
import { useTimer } from "../composables/useTimer";
import { easing, reducedMotion } from "../motion";
import { PRESETS } from "../presets";
import {
  CHIMES,
  CLICK_OUTSIDE,
  GOAL_HOURS,
  SNOOZE_MINUTES,
  setSetting,
  settings,
  type Chime,
  type ClickOutside,
  type GoalHours,
} from "../settings";

type Tab = "stats" | "settings";

/** The panel's size at 100% Windows text size (CSS px). */
const WIDTH = 420;
const HEIGHT = 632;

const win = getCurrentWindow();
const tab = ref<Tab>("stats");
const page = ref<HTMLElement>();

// --- Stats ---------------------------------------------------------------------

interface StatsView {
  protectedMinutes: number;
  goalMinutes: number;
  completed: number;
  skipped: number;
  snoozed: number;
  streak: number;
  week: { date: string; weekday: string; status: "hit" | "missed" | "inactive" }[];
}

const stats = ref<StatsView | null>(null);
const refreshStats = async () => (stats.value = await invoke<StatsView>("get_stats"));

/** "2h 40m", "45m", "4h", "0m" */
function duration(minutes: number) {
  const h = Math.floor(minutes / 60);
  const m = minutes % 60;
  if (h && m) return `${h}h ${m}m`;
  return h ? `${h}h` : `${m}m`;
}

const progress = computed(() =>
  stats.value ? Math.min(1, stats.value.protectedMinutes / stats.value.goalMinutes) : 0,
);

// The goal bar fills over 400 ms each time the Stats tab opens (or renders
// already filled with reduced motion). Otherwise it just shows the value.
const bar = ref<HTMLElement>();
function fillBar() {
  if (!bar.value || reducedMotion.value) return;
  bar.value.animate(
    [{ transform: "scaleX(0)" }, { transform: `scaleX(${progress.value})` }],
    { duration: 400, easing: easing.settle },
  );
}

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

// SPEC-GAP: "Deep focus" is shortened to "Deep" to fit four keys in a row.
const presetLabel = (label: string) => label.replace(" focus", "");

const preview = (chime: Chime) => emit(EVENT_PREVIEW, chime);

async function setGoal(hours: GoalHours) {
  await setSetting("goalHours", hours);
  refreshStats();
}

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

// --- Window -------------------------------------------------------------------

const close = () => invoke("hide_panel");
const minimise = () => win.minimize();

function onKey(e: KeyboardEvent) {
  if (e.key === "Escape") close();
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

async function show(next: Tab) {
  tab.value = next;
  await refreshStats();
  readAutostart();
  playOpen();
  await nextTick();
  if (next === "stats") fillBar();
}

async function selectTab(next: Tab) {
  if (next === tab.value) return;
  tab.value = next;
  if (next === "stats") {
    await nextTick();
    fillBar();
  }
}

const unlisten: UnlistenFn[] = [];

onMounted(async () => {
  window.addEventListener("keydown", onKey);
  // Fixed size, scaled by the Windows text-size setting (which WebView2
  // applies to the page) so the content always fits.
  const textScale = devicePixelRatio / (await win.scaleFactor());
  await win.setSize(new LogicalSize(Math.round(WIDTH * textScale), Math.round(HEIGHT * textScale)));

  unlisten.push(
    await listen<Tab>("panel://open", (e) => show(e.payload)),
    await listen("stats://changed", refreshStats),
  );
  refreshStats();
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
      <span class="title" data-tauri-drag-region>20-20-20</span>
      <button class="caption" aria-label="Minimise" @click="minimise">
        <svg viewBox="0 0 10 10"><path d="M1 5h8" /></svg>
      </button>
      <button class="caption" aria-label="Close" @click="close">
        <svg viewBox="0 0 10 10"><path d="M1.5 1.5l7 7M8.5 1.5l-7 7" /></svg>
      </button>
    </header>

    <div ref="page" class="page">
      <!-- Tabs: a segmented row of keys; the active one is pressed in. -->
      <nav class="keyrow tabs" role="tablist">
        <Key label="Stats" show-label :active="tab === 'stats'" @press="selectTab('stats')" />
        <Key label="Settings" show-label :active="tab === 'settings'" @press="selectTab('settings')" />
      </nav>

      <div class="panes">
        <!-- Tab switch: 150 ms crossfade. -->
        <Transition name="tab">
          <section v-if="tab === 'stats'" key="stats" class="pane" role="tabpanel">
            <template v-if="stats">
              <p class="caption-text">Protected screen time today</p>
              <p class="hero">
                {{ duration(stats.protectedMinutes) }}
                <span class="goal">/ {{ duration(stats.goalMinutes) }}</span>
              </p>
              <div class="track recessed">
                <div ref="bar" class="fill" :style="{ transform: `scaleX(${progress})` }"></div>
              </div>

              <div class="counts">
                <div>
                  <span class="count">{{ stats.completed }}</span>
                  <span class="caption-text">Completed</span>
                </div>
                <div>
                  <span class="count">{{ stats.skipped }}</span>
                  <span class="caption-text">Skipped</span>
                </div>
                <div>
                  <span class="count">{{ stats.snoozed }}</span>
                  <span class="caption-text">Snoozed</span>
                </div>
              </div>

              <div class="streak">
                <span class="caption-text">Current streak</span>
                <span class="streak-value">
                  {{ stats.streak }} {{ stats.streak === 1 ? "day" : "days" }}
                </span>
              </div>

              <!-- Filled: goal hit. Outlined: active but missed. Nothing:
                   inactive (no launch). -->
              <div class="week" aria-label="The last seven days">
                <div
                  v-for="(d, i) in stats.week"
                  :key="d.date"
                  class="day"
                  :class="{ today: i === stats.week.length - 1 }"
                  :title="`${d.date}: ${d.status === 'hit' ? 'goal hit' : d.status === 'missed' ? 'goal missed' : 'not used'}`"
                >
                  <span class="dot" :class="d.status"></span>
                  <span class="caption-text">{{ i === stats.week.length - 1 ? "Today" : d.weekday }}</span>
                </div>
              </div>
            </template>
          </section>

          <section v-else key="settings" class="pane settings" role="tabpanel">
            <div class="row">
              <span class="label">Preset</span>
              <div class="control column">
                <div class="keyrow seg">
                  <Key
                    v-for="p in PRESETS"
                    :key="p.id"
                    :label="presetLabel(p.label)"
                    show-label
                    :active="snapshot?.preset === p.id"
                    :disabled="!canChangePreset && snapshot?.preset !== p.id"
                    @press="setPreset(p.id)"
                  />
                </div>
                <span v-if="!canChangePreset" class="caption-text">
                  Change it while idle or paused
                </span>
              </div>
            </div>

            <div class="row">
              <span class="label">Daily goal</span>
              <div class="keyrow seg control">
                <Key
                  v-for="h in GOAL_HOURS"
                  :key="h"
                  :label="`${h} h`"
                  show-label
                  :active="settings.goalHours === h"
                  @press="setGoal(h)"
                />
              </div>
            </div>

            <div class="row">
              <span class="label">Snooze length</span>
              <div class="keyrow seg control">
                <Key
                  v-for="m in SNOOZE_MINUTES"
                  :key="m"
                  :label="`${m} min`"
                  show-label
                  :active="settings.snoozeMinutes === m"
                  @press="setSetting('snoozeMinutes', m)"
                />
              </div>
            </div>

            <div v-for="which in (['breakStartChime', 'breakEndChime'] as const)" :key="which" class="row">
              <span class="label">{{ which === "breakStartChime" ? "Break-start chime" : "Break-end chime" }}</span>
              <div class="control inline">
                <div class="keyrow seg">
                  <Key
                    v-for="c in CHIMES"
                    :key="c"
                    :label="CHIME_LABELS[c]"
                    show-label
                    :active="settings[which] === c"
                    @press="setSetting(which, c)"
                  />
                </div>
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
              </div>
            </div>

            <div class="row">
              <span class="label">Mute</span>
              <button
                class="switch"
                role="switch"
                :aria-checked="settings.muted"
                aria-label="Mute"
                @click="setSetting('muted', !settings.muted)"
              ></button>
            </div>

            <div class="row">
              <span class="label">Flip clack</span>
              <button
                class="switch"
                role="switch"
                :aria-checked="settings.flipClack"
                aria-label="Flip clack"
                @click="setSetting('flipClack', !settings.flipClack)"
              ></button>
            </div>

            <div class="row">
              <span class="label" title="Dim every screen while a break is up">Dim screen</span>
              <button
                class="switch"
                role="switch"
                :aria-checked="settings.dimScreen"
                aria-label="Dim screen during breaks"
                @click="setSetting('dimScreen', !settings.dimScreen)"
              ></button>
            </div>

            <div class="row">
              <span class="label" title="What a click outside the break popup does. Block: the screen behind the popup can't be clicked until the break ends">Click outside</span>
              <div class="keyrow seg control">
                <Key
                  v-for="a in CLICK_OUTSIDE"
                  :key="a"
                  :label="CLICK_OUTSIDE_LABELS[a]"
                  show-label
                  :active="settings.clickOutside === a"
                  @press="setSetting('clickOutside', a)"
                />
              </div>
            </div>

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
              <span class="label">Widget position</span>
              <div class="keyrow seg action">
                <Key label="Reset position" show-label @press="resetPosition" />
              </div>
            </div>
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

/* --- Page, tabs, panes ----------------------------------------------------------- */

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

.tabs {
  height: 36px;
  margin: 2px 16px 0;
}

.tabs :deep(.key-label) {
  font-size: 12px;
}

.panes {
  position: relative;
  flex: 1;
  min-height: 0;
}

.pane {
  position: absolute;
  inset: 0;
  overflow-y: auto;
  padding: 18px 20px;
}

/* If a pane ever scrolls (a large text size), a thin scrollbar in the same
   plastic rather than the system's. */
.pane::-webkit-scrollbar {
  width: 8px;
}

.pane::-webkit-scrollbar-thumb {
  border-radius: 4px;
  background: var(--channel);
}

.tab-enter-active,
.tab-leave-active {
  transition: opacity 150ms linear;
}

.tab-enter-from,
.tab-leave-to {
  opacity: 0;
}

.caption-text {
  color: var(--text-muted);
  font-size: 11px;
}

/* --- Stats ------------------------------------------------------------------------- */

.hero {
  margin-top: 4px;
  font-size: 32px;
  font-weight: 600;
  font-variant-numeric: tabular-nums;
  line-height: 1.15;
}

.goal {
  color: var(--text-muted);
  font-size: 18px;
  font-weight: 400;
}

.track {
  height: 10px;
  margin: 12px 0 24px;
  border-radius: 5px;
  overflow: hidden;
}

/* Bright fill on the recessed track. */
.fill {
  height: 100%;
  border-radius: 5px;
  background: var(--text);
  transform-origin: 0 50%;
}

.counts {
  display: grid;
  grid-template-columns: repeat(3, 1fr);
  padding: 14px 0;
  border-top: 1px solid var(--channel);
  border-bottom: 1px solid var(--channel);
}

.counts > div,
.streak {
  display: flex;
  flex-direction: column;
  gap: 2px;
}

.count {
  font-size: 22px;
  font-variant-numeric: tabular-nums;
}

.streak {
  padding: 16px 0;
}

.streak-value {
  font-size: 18px;
}

.week {
  display: grid;
  grid-template-columns: repeat(7, 1fr);
  padding-top: 6px;
}

.day {
  display: flex;
  flex-direction: column;
  align-items: center;
  gap: 8px;
}

.dot {
  width: 12px;
  height: 12px;
  border-radius: 50%;
}

.dot.hit {
  background: var(--text);
}

.dot.missed {
  box-shadow: inset 0 0 0 1.5px var(--text-muted);
}

.day.today .caption-text {
  color: var(--text);
}

/* --- Settings ------------------------------------------------------------------------ */

.settings {
  padding-top: 8px;
}

/* A flat list: label left, control right, thin channel lines between. */
.row {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 12px;
  min-height: 40px;
  padding: 5px 0;
  border-bottom: 1px solid var(--channel);
}

.row:last-child {
  border-bottom: none;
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

.column {
  display: flex;
  flex-direction: column;
  gap: 5px;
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

.inline .seg:first-child {
  flex: 1;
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
