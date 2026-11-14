<script setup lang="ts">
// The context menu. Rust positions and shows this window (with focus) and
// sends `menu://open`; the menu closes itself on blur, Esc or a selection.
import { invoke } from "@tauri-apps/api/core";
import { listen, type UnlistenFn } from "@tauri-apps/api/event";
import { getCurrentWindow } from "@tauri-apps/api/window";
import { computed, onBeforeUnmount, onMounted, ref } from "vue";
import { useTimer } from "../composables/useTimer";
import { easing, reducedMotion } from "../motion";
import { PRESETS } from "../presets";

type WidgetSize = "s" | "m" | "l";
type Opening = "up" | "down" | "left" | "right";

interface Item {
  id: string;
  label: string;
  hint?: string;
  checked?: boolean;
  disabled?: boolean;
  run: () => unknown;
}

/** Transparent space around the menu for its shadow (CSS px). */
const MARGIN = 12;
/** Open: fade + slide 4 px away from the origin. */
const OPEN_MS = 120;
const CLOSE_MS = 80;
const SLIDE = 4;

const { snapshot, toggle, setPreset } = useTimer();
/** The widget's housing width (logical px). */
const widgetWidth = ref(220);
const isOpen = ref(false);
const active = ref(-1); // highlighted item: index into `items`, -1 for none
const menuEl = ref<HTMLElement>();

const state = computed(() => snapshot.value?.state ?? "idle");
const canChangePreset = computed(
  () => state.value === "idle" || state.value === "paused",
);

// SPEC-GAP: the spec calls this item "Start/Pause". It reads Resume while
// paused, and is disabled during a break or snooze, where it doesn't apply.
const startItem = computed<Item>(() => ({
  id: "toggle",
  label:
    state.value === "paused"
      ? "Resume"
      : state.value === "focusing" || state.value === "snoozed"
        ? "Pause"
        : "Start",
  disabled: !["idle", "focusing", "paused"].includes(state.value),
  run: toggle,
}));

const presetItems = computed<Item[]>(() =>
  PRESETS.map((p) => ({
    id: p.id,
    label: p.label,
    hint: `${p.minutes} min`,
    checked: snapshot.value?.preset === p.id,
    disabled: !canChangePreset.value,
    run: () => setPreset(p.id),
  })),
);

const SIZE_WIDTHS: Record<WidgetSize, number> = { s: 160, m: 220, l: 300 };

const sizeItems = computed<Item[]>(() =>
  (["s", "m", "l"] as const).map((s) => ({
    id: `size-${s}`,
    label: s.toUpperCase(),
    // A size set with the grip or Ctrl+scroll may match none of them.
    checked: Math.round(widgetWidth.value) === SIZE_WIDTHS[s],
    run: () => invoke("set_widget_size", { size: s }),
  })),
);

const otherItems: Item[][] = [
  [
    // The control panel, on that tab.
    { id: "stats", label: "Stats", run: () => invoke("open_panel", { tab: "stats" }) },
    { id: "settings", label: "Settings", run: () => invoke("open_panel", { tab: "settings" }) },
  ],
  [{ id: "reset", label: "Reset position", run: () => invoke("reset_widget_position") }],
  [{ id: "quit", label: "Quit", run: () => invoke("quit") }],
];

/** Groups of items, separated by lines. The size items share one row. */
const groups = computed(() => [
  { items: [startItem.value] },
  { items: presetItems.value },
  { items: sizeItems.value, row: "Size" },
  ...otherItems.map((items) => ({ items })),
]);

/** Every item in order, for keyboard navigation. */
const items = computed(() => groups.value.flatMap((g) => g.items));
const indexOf = (item: Item) => items.value.indexOf(item);

// --- Open and close --------------------------------------------------------------

function slideFrom(opening: Opening) {
  if (reducedMotion.value) return "none";
  return {
    up: `translateY(${SLIDE}px)`,
    down: `translateY(-${SLIDE}px)`,
    left: `translateX(${SLIDE}px)`,
    right: `translateX(-${SLIDE}px)`,
  }[opening];
}

let animation: Animation | undefined;

function onOpen(opening: Opening, width: number) {
  animation?.cancel();
  widgetWidth.value = width;
  active.value = -1;
  isOpen.value = true;
  animation = menuEl.value!.animate(
    [
      { opacity: 0, transform: slideFrom(opening) },
      { opacity: 1, transform: "none" },
    ],
    { duration: OPEN_MS, easing: easing.settle },
  );
}

async function close() {
  if (!isOpen.value) return;
  isOpen.value = false;
  animation?.cancel();
  animation = menuEl.value!.animate([{ opacity: 1 }, { opacity: 0 }], {
    duration: CLOSE_MS,
    easing: easing.exit,
    fill: "forwards",
  });
  const closing = animation;
  try {
    await closing.finished;
  } catch {
    return; // reopened before the close finished
  }
  await invoke("hide_menu");
  closing.cancel(); // clear the faded-out state for the next open
}

function activate(item: Item | undefined) {
  if (!item || item.disabled) return;
  item.run();
  close();
}

// --- Keyboard ------------------------------------------------------------------------

function move(step: 1 | -1) {
  const list = items.value;
  let i = active.value < 0 ? (step > 0 ? -1 : list.length) : active.value;
  for (let n = 0; n < list.length; n++) {
    i = (i + step + list.length) % list.length;
    if (!list[i].disabled) {
      active.value = i;
      return;
    }
  }
}

function onKey(e: KeyboardEvent) {
  if (!isOpen.value) return;
  switch (e.key) {
    case "ArrowDown":
    case "ArrowRight":
      move(1);
      break;
    case "ArrowUp":
    case "ArrowLeft":
      move(-1);
      break;
    case "Enter":
    case " ":
      activate(items.value[active.value]);
      break;
    case "Escape":
      close();
      break;
    default:
      return;
  }
  e.preventDefault();
}

// --- Size reporting ------------------------------------------------------------------

// Rust sizes the window from this, so the menu fits at any Windows text size.
function reportSize() {
  const rect = menuEl.value!.getBoundingClientRect();
  invoke("menu_layout", {
    width: rect.width + 2 * MARGIN,
    height: rect.height + 2 * MARGIN,
    margin: MARGIN,
    dpr: devicePixelRatio,
  });
}

const unlisten: UnlistenFn[] = [];
const resizes = new ResizeObserver(reportSize);

onMounted(async () => {
  resizes.observe(menuEl.value!);
  window.addEventListener("keydown", onKey);
  unlisten.push(
    await listen<{ opening: Opening; widgetWidth: number }>(
      "menu://open",
      (e) => onOpen(e.payload.opening, e.payload.widgetWidth),
    ),
    await getCurrentWindow().onFocusChanged(({ payload: focused }) => {
      if (!focused) close();
    }),
  );
});

onBeforeUnmount(() => {
  resizes.disconnect();
  window.removeEventListener("keydown", onKey);
  unlisten.forEach((stop) => stop());
});
</script>

<template>
  <div class="root" :style="{ padding: `${MARGIN}px` }">
    <div ref="menuEl" class="menu plastic raised" role="menu" @mouseleave="active = -1">
      <template v-for="(group, g) in groups" :key="g">
        <div v-if="g > 0" class="separator" role="separator"></div>

        <div v-if="group.row" class="row">
          <span class="check"></span>
          <span class="label">{{ group.row }}</span>
          <button
            v-for="item in group.items"
            :key="item.id"
            class="segment"
            role="menuitemradio"
            :aria-checked="item.checked"
            :class="{ checked: item.checked, active: indexOf(item) === active }"
            @mouseenter="active = indexOf(item)"
            @click="activate(item)"
          >
            {{ item.label }}
          </button>
        </div>

        <template v-else>
          <div
            v-for="item in group.items"
            :key="item.id"
            class="item"
            :role="item.checked === undefined ? 'menuitem' : 'menuitemradio'"
            :aria-checked="item.checked"
            :aria-disabled="item.disabled"
            :class="{ active: indexOf(item) === active, disabled: item.disabled }"
            @mouseenter="active = item.disabled ? -1 : indexOf(item)"
            @click="activate(item)"
          >
            <span class="check">{{ item.checked ? "✓" : "" }}</span>
            <span class="label">{{ item.label }}</span>
            <span v-if="item.hint" class="hint">{{ item.hint }}</span>
          </div>
        </template>
      </template>
    </div>
  </div>
</template>

<style scoped>
.root {
  display: inline-block;
}

/* Same plastic, grain and lighting as the housing; the items inside stay
   flat for readability. Item radius 6 = menu radius 10 - padding 4. */
.menu {
  width: 208px;
  padding: 4px;
  border-radius: 10px;
  color: var(--text);
  font-size: 13px;
  line-height: 1;
}

.item,
.row {
  display: flex;
  align-items: center;
  gap: 6px;
  height: 28px;
  padding: 0 10px 0 6px;
  border-radius: 6px;
}

/* Focus highlight: instant, no transition. */
.item.active {
  background: var(--item-hover);
}

.item.disabled {
  color: var(--text-muted);
}

.check {
  width: 16px;
  text-align: center;
}

.label {
  flex: 1;
}

.hint {
  color: var(--text-muted);
  font-variant-numeric: tabular-nums;
}

.segment {
  width: 30px;
  height: 22px;
  border-radius: 5px;
  color: var(--text);
  outline: 1px solid transparent;
  outline-offset: -1px;
}

.segment.checked {
  outline-color: var(--text-muted);
}

.segment.active {
  background: var(--item-hover);
}

.separator {
  height: 1px;
  margin: 4px 6px;
  background: var(--channel);
}
</style>
