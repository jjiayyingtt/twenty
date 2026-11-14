<script setup lang="ts">
// A physical key in a `.keyrow` (styles in material.css). The icon goes in
// the default slot as an <svg>; an optional small label sits under it.
import { ref } from "vue";

const props = defineProps<{
  /** Accessible name; also the visible label when `showLabel` is set. */
  label: string;
  showLabel?: boolean;
  disabled?: boolean;
  /** Pressed in and held: the chosen key in a segmented row (tabs, options). */
  active?: boolean;
}>();

const emit = defineEmits<{ press: [] }>();

// The press is taken from pointer events rather than `click`: the first click
// on the widget while another window has focus arrives as pointer events but
// never produces a `click`, so a key would ignore it.
const held = ref(false);

function onPointerDown(e: PointerEvent) {
  // Keys are buttons: a press never reaches the widget's drag.
  e.stopPropagation();
  if (e.button !== 0 || props.disabled) return;
  (e.currentTarget as Element).setPointerCapture(e.pointerId);
  held.value = true;
}

function onPointerUp(e: PointerEvent) {
  e.stopPropagation();
  if (!held.value) return;
  held.value = false;
  // Only if the press ends on the key, as with any button.
  const r = (e.currentTarget as Element).getBoundingClientRect();
  if (e.clientX >= r.left && e.clientX <= r.right && e.clientY >= r.top && e.clientY <= r.bottom) {
    emit("press");
  }
}

// Keyboard activation (Enter / Space) still comes through as a click with no
// pointer behind it (detail 0); pointer clicks were handled above.
function onClick(e: MouseEvent) {
  if (e.detail === 0 && !props.disabled) emit("press");
}
</script>

<template>
  <button
    class="key"
    :class="{ 'is-active': active }"
    type="button"
    :aria-pressed="active"
    :aria-label="label"
    :title="showLabel ? undefined : label"
    :disabled="disabled"
    @pointerdown="onPointerDown"
    @pointerup="onPointerUp"
    @pointercancel="held = false"
    @click="onClick"
  >
    <slot />
    <span v-if="showLabel" class="key-label">{{ label }}</span>
  </button>
</template>
