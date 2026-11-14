<script setup lang="ts" generic="T extends string | number">
// A compact dropdown for the Settings rows: a flat button showing the current
// value and a chevron; clicking it opens a short plastic list (like the
// context menu) below it, or above if there's no room. Closes on a choice, a
// click elsewhere, or Esc. Arrow keys move, Enter / Space choose.
import { computed, nextTick, onBeforeUnmount, ref } from "vue";
import { easing, reducedMotion } from "../motion";

export interface Option<V> {
  value: V;
  label: string;
  disabled?: boolean;
}

const props = defineProps<{
  value: T;
  options: Option<T>[];
  /** Accessible name. */
  label: string;
}>();
const emit = defineEmits<{ change: [value: T] }>();

const OPEN_MS = 120;
const CLOSE_MS = 80;
const GAP = 4;

const button = ref<HTMLElement>();
const list = ref<HTMLElement>();
const open = ref(false);
const active = ref(-1);
const place = ref({ left: 0, top: 0, width: 0, up: false });

const current = computed(() => props.options.find((o) => o.value === props.value));

async function show() {
  const r = button.value!.getBoundingClientRect();
  place.value = { left: r.left, top: r.bottom + GAP, width: r.width, up: false };
  active.value = props.options.findIndex((o) => o.value === props.value);
  open.value = true;
  await nextTick();
  const el = list.value!;
  // No room below: open upward instead.
  const h = el.offsetHeight;
  if (r.bottom + GAP + h > innerHeight - GAP && r.top - GAP - h >= GAP) {
    place.value = { ...place.value, top: r.top - GAP - h, up: true };
  }
  el.style.transformOrigin = place.value.up ? "bottom" : "top";
  el.animate(
    [
      {
        opacity: 0,
        transform: reducedMotion.value ? "none" : `translateY(${place.value.up ? 4 : -4}px) scale(0.96)`,
      },
      { opacity: 1, transform: "none" },
    ],
    { duration: OPEN_MS, easing: easing.settle },
  );
  addEventListener("pointerdown", onOutside, true);
  addEventListener("keydown", onKey, true);
  addEventListener("blur", close);
  // The list is fixed in place, so a scroll of the page would leave it behind.
  addEventListener("scroll", close, true);
}

async function close() {
  if (!open.value) return;
  removeEventListener("pointerdown", onOutside, true);
  removeEventListener("keydown", onKey, true);
  removeEventListener("blur", close);
  removeEventListener("scroll", close, true);
  const el = list.value;
  if (el) {
    const out = el.animate([{ opacity: 1 }, { opacity: 0 }], {
      duration: CLOSE_MS,
      easing: easing.exit,
      fill: "forwards",
    });
    await out.finished.catch(() => {});
  }
  open.value = false;
}

function choose(o: Option<T> | undefined) {
  if (!o || o.disabled) return;
  if (o.value !== props.value) emit("change", o.value);
  close();
  button.value?.focus();
}

function onOutside(e: PointerEvent) {
  const t = e.target as Node;
  if (list.value?.contains(t) || button.value?.contains(t)) return;
  close();
}

function move(step: 1 | -1) {
  const n = props.options.length;
  let i = active.value;
  for (let k = 0; k < n; k++) {
    i = (i + step + n) % n;
    if (!props.options[i].disabled) {
      active.value = i;
      return;
    }
  }
}

// While open, the list has the keyboard (Esc closes it, not the panel).
function onKey(e: KeyboardEvent) {
  switch (e.key) {
    case "ArrowDown":
      move(1);
      break;
    case "ArrowUp":
      move(-1);
      break;
    case "Enter":
    case " ":
      choose(props.options[active.value]);
      break;
    case "Escape":
    case "Tab":
      close();
      if (e.key === "Tab") return;
      break;
    default:
      return;
  }
  e.preventDefault();
  e.stopImmediatePropagation();
}

const toggle = () => (open.value ? close() : show());

onBeforeUnmount(() => {
  removeEventListener("pointerdown", onOutside, true);
  removeEventListener("keydown", onKey, true);
  removeEventListener("blur", close);
  removeEventListener("scroll", close, true);
});
</script>

<template>
  <button
    ref="button"
    type="button"
    class="dropdown"
    :class="{ open }"
    aria-haspopup="listbox"
    :aria-expanded="open"
    :aria-label="`${label}: ${current?.label ?? ''}`"
    @click="toggle"
  >
    <span class="current">{{ current?.label }}</span>
    <svg viewBox="0 0 10 10" aria-hidden="true"><path d="M2.5 4l2.5 2.5L7.5 4" /></svg>
  </button>

  <Teleport to="body">
    <div
      v-if="open"
      ref="list"
      class="dropdown-list plastic raised"
      role="listbox"
      :aria-label="label"
      :style="{ left: `${place.left}px`, top: `${place.top}px`, minWidth: `${place.width}px` }"
      @mouseleave="active = -1"
    >
      <div
        v-for="(o, i) in options"
        :key="String(o.value)"
        class="option"
        role="option"
        :aria-selected="o.value === value"
        :aria-disabled="o.disabled"
        :class="{ active: i === active, disabled: o.disabled }"
        @mouseenter="active = o.disabled ? -1 : i"
        @click="choose(o)"
      >
        <span class="check">{{ o.value === value ? "✓" : "" }}</span>
        {{ o.label }}
      </div>
    </div>
  </Teleport>
</template>

<style scoped>
/* The closed dropdown: flat, just the value and a chevron, with a faint
   hover like the menu's items. */
.dropdown {
  display: inline-flex;
  align-items: center;
  gap: 6px;
  height: 28px;
  padding: 0 8px 0 10px;
  border-radius: 7px;
  color: var(--text);
}

.dropdown:hover,
.dropdown.open {
  background: var(--item-hover);
}

.dropdown svg {
  width: 10px;
  height: 10px;
  fill: none;
  stroke: var(--text-muted);
  stroke-width: 1.3px;
  stroke-linecap: round;
  stroke-linejoin: round;
  transition: transform var(--dur-base) var(--ease-settle);
}

/* The chevron turns over while the list is open. */
.dropdown.open svg {
  transform: rotate(180deg);
}

:global(.reduced-motion) .dropdown svg {
  transition: none;
}

/* The list: the context menu's look. Item radius 6 = 10 - padding 4. */
.dropdown-list {
  --u: 1px;
  position: fixed;
  z-index: 50;
  padding: 4px;
  border-radius: 10px;
  color: var(--text);
  font-size: 13px;
}

.option {
  display: flex;
  align-items: center;
  gap: 4px;
  height: 28px;
  padding: 0 12px 0 4px;
  border-radius: 6px;
  white-space: nowrap;
}

.option.active {
  background: var(--item-hover);
}

.option.disabled {
  color: var(--text-muted);
}

.check {
  width: 16px;
  text-align: center;
}
</style>
