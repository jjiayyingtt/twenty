<script setup lang="ts">
// The tooltip window. Any window asks Rust for a tip (tooltip.ts); Rust sends
// the text here, this view lays it out and reports its size, Rust places the
// window by the element (above it, or below if there's no room) and shows it,
// then this view animates the pill in. Click-through; never takes focus.
import { invoke } from "@tauri-apps/api/core";
import { listen, type UnlistenFn } from "@tauri-apps/api/event";
import { nextTick, onBeforeUnmount, onMounted, ref } from "vue";
import { easing, reducedMotion } from "../motion";

/** Transparent space around the pill for its shadow (CSS px). */
const MARGIN = 8;
/** In: fade + grow from 92% + 4 px out from the element. Out: fade + 96%. */
const IN_MS = 160;
const OUT_MS = 100;
const RISE = 4;

const text = ref("");
const fontSize = ref(13);
const root = ref<HTMLElement>();
const pill = ref<HTMLElement>();

let animation: Animation | undefined;
/** A tip is wanted (cleared by a hide). */
let wanted = false;

async function show(t: string, sizePhysical: number) {
  wanted = true;
  animation?.cancel();
  text.value = t;
  fontSize.value = sizePhysical / devicePixelRatio;
  await nextTick();
  const r = root.value!.getBoundingClientRect();
  const below = await invoke<boolean | null>("place_tip", {
    w: Math.ceil(r.width * devicePixelRatio),
    h: Math.ceil(r.height * devicePixelRatio),
    margin: Math.round(MARGIN * devicePixelRatio),
  });
  if (below === null || !wanted) return;
  const from = reducedMotion.value
    ? "none"
    : `translateY(${below ? -RISE : RISE}px) scale(0.92)`;
  pill.value!.style.transformOrigin = below ? "top" : "bottom";
  animation?.cancel();
  animation = pill.value!.animate(
    [
      { opacity: 0, transform: from },
      { opacity: 1, transform: "none" },
    ],
    { duration: IN_MS, easing: easing.settle, fill: "forwards" },
  );
}

async function hide() {
  wanted = false;
  const el = pill.value!;
  // Out from wherever it is now (it may still be coming in).
  const opacity = getComputedStyle(el).opacity;
  const transform = getComputedStyle(el).transform;
  animation?.cancel();
  animation = el.animate(
    [
      { opacity, transform },
      { opacity: 0, transform: reducedMotion.value ? "none" : "scale(0.96)" },
    ],
    { duration: OUT_MS, easing: easing.exit, fill: "forwards" },
  );
  const out = animation;
  try {
    await out.finished;
  } catch {
    return; // shown again before it had gone
  }
  if (!wanted) invoke("tip_hidden");
}

const unlisten: UnlistenFn[] = [];
onMounted(async () => {
  unlisten.push(
    await listen<{ text: string; size: number }>("tip://show", (e) =>
      show(e.payload.text, e.payload.size),
    ),
    await listen("tip://hide", hide),
  );
});
onBeforeUnmount(() => unlisten.forEach((stop) => stop()));
</script>

<template>
  <div ref="root" class="root" :style="{ padding: `${MARGIN}px` }">
    <!-- Invisible until animated in, so the window never shows a stale tip. -->
    <div ref="pill" class="pill plastic" :style="{ fontSize: `${fontSize}px` }">{{ text }}</div>
  </div>
</template>

<style scoped>
.root {
  display: inline-block;
}

/* A small plastic pill, like the preset label. */
.pill {
  padding: 0.3em 0.8em;
  border-radius: 999px;
  box-shadow:
    inset 0 1px 0 var(--bevel-hi),
    0 1px 2px var(--shadow-contact),
    0 2px 6px var(--shadow-drop);
  color: var(--text);
  line-height: 1.3;
  white-space: nowrap;
  opacity: 0;
}
</style>
