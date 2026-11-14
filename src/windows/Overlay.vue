<script setup lang="ts">
// The layer behind the break popup, across every screen. Rust shows it when
// either of two settings needs it:
//   Dim screen during breaks   it darkens the screens
//   Click outside the popup    it catches a click outside the popup and skips,
//                              snoozes, or (block) just swallows it; with
//                              "nothing" it is click-through
// It never takes focus when shown. This view fades the dim with the break
// and handles the click.
import { computed, onBeforeUnmount, onMounted } from "vue";
import { useTimer } from "../composables/useTimer";
import { settings } from "../settings";

const { snapshot, skipBreak, snoozeBreak } = useTimer();
const inBreak = computed(
  () => snapshot.value?.state === "break" || snapshot.value?.state === "rested",
);
const dim = computed(() => inBreak.value && settings.dimScreen);

// A click anywhere outside the popup (the popup sits above this layer).
// During the "Eyes rested" hold the break is already over: nothing to do.
function onClick(e: PointerEvent) {
  if (e.button !== 0 || snapshot.value?.state !== "break") return;
  if (settings.clickOutside === "skip") skipBreak();
  else if (settings.clickOutside === "snooze") snoozeBreak();
}
onMounted(() => window.addEventListener("pointerdown", onClick));
onBeforeUnmount(() => window.removeEventListener("pointerdown", onClick));
</script>

<template>
  <Transition name="dim" appear>
    <div v-if="dim" class="dim"></div>
  </Transition>
</template>

<style scoped>
.dim {
  position: fixed;
  inset: 0;
  background: rgba(0, 0, 0, 0.4);
}

/* With the popup: in over 240 ms, out over 160 ms. */
.dim-enter-active {
  transition: opacity var(--dur-popup-enter) var(--ease-settle);
}

.dim-leave-active {
  transition: opacity var(--dur-popup-exit) var(--ease-exit);
}

.dim-enter-from,
.dim-leave-to {
  opacity: 0;
}
</style>
