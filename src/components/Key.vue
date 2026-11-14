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
    v-tip="showLabel ? undefined : label"
    :disabled="disabled"
    @pointerdown="onPointerDown"
    @pointerup="onPointerUp"
    @pointercancel="held = false"
    @click="onClick"
  >
    <slot />
    <!-- When the label changes (Reset all -> Confirm -> Done, Next -> Done),
         it morphs: the old word lifts out with a soft blur, the new word's
         letters rise in one after another. Not on first render. -->
    <span v-if="showLabel" class="key-label" aria-hidden="true">
      <Transition name="morph" mode="out-in" :duration="{ enter: 360, leave: 110 }">
        <span :key="label" class="word">
          <!-- A space alone in its box would collapse: a non-breaking one. -->
          <span v-for="(ch, i) in label" :key="i" class="ch" :style="{ '--i': i }">{{
            ch === " " ? " " : ch
          }}</span>
        </span>
      </Transition>
    </span>
  </button>
</template>

<style scoped>
.word {
  display: inline-flex;
}

/* Each letter on its own box, so it can move; trimmed to the letters as the
   label is (see .key-label). */
.ch {
  display: inline-block;
  text-box: trim-both cap alphabetic;
}

/* In: letter by letter, rising and sharpening, 18 ms apart. */
.morph-enter-active .ch {
  animation: rise-in 240ms var(--ease-settle) both;
  animation-delay: calc(var(--i) * 18ms);
}

@keyframes rise-in {
  from {
    opacity: 0;
    transform: translateY(45%);
    filter: blur(2px);
  }
}

/* Out: the whole word at once, lifting and blurring away. */
.morph-leave-active {
  transition:
    opacity 110ms linear,
    transform 110ms var(--ease-exit),
    filter 110ms linear;
}

.morph-leave-to {
  opacity: 0;
  transform: translateY(-35%);
  filter: blur(2px);
}

/* Reduced motion: a plain fade. */
:global(.reduced-motion) .morph-enter-active .ch {
  animation-name: fade-in;
}

:global(.reduced-motion) .morph-leave-to {
  transform: none;
  filter: none;
}

@keyframes fade-in {
  from {
    opacity: 0;
  }
}
</style>
