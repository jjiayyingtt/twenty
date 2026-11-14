<script setup lang="ts">
// The break popup. Rust shows the window (without focus) when a break starts;
// this view plays the enter/exit motion and tells Rust when the exit has
// finished so the window can be hidden.
import { invoke } from "@tauri-apps/api/core";
import { emitTo } from "@tauri-apps/api/event";
import { EVENT_CLACK } from "../audio";
import { computed, onBeforeUnmount, onMounted, ref, watch } from "vue";
import BreakCard from "../components/BreakCard.vue";
import { useTimer } from "../composables/useTimer";

const { snapshot, skipBreak, snoozeBreak } = useTimer();

const open = computed(
  () => snapshot.value?.state === "break" || snapshot.value?.state === "rested",
);

// What the popup shows. Only updated while it is open, so the content holds
// still during the exit animation instead of jumping to the next state.
const card = ref("00");
const rested = ref(false);
watch(snapshot, (snap) => {
  if (snap?.state === "break") {
    card.value = String(snap.remainingSecs).padStart(2, "0");
    rested.value = false;
  } else if (snap?.state === "rested") {
    card.value = "✓";
    rested.value = true;
  }
});

// SPEC-GAP: the popup must not take keyboard focus, so Esc can only reach it
// once the user has clicked it. A system-wide Esc hotkey would swallow Esc in
// whatever app the user is typing in, so it is not used.
function onKey(e: KeyboardEvent) {
  if (e.key === "Escape" && snapshot.value?.state === "break") skipBreak();
}
onMounted(() => window.addEventListener("keydown", onKey));
onBeforeUnmount(() => window.removeEventListener("keydown", onKey));
</script>

<template>
  <div class="root">
    <Transition
      name="popup"
      appear
      @after-leave="invoke('popup_exited')"
    >
      <!-- Each landed flip clacks (if Flip sound is on), played by the
           widget, which owns the audio. -->
      <BreakCard
        v-if="open"
        :card="card"
        :rested="rested"
        @skip="skipBreak"
        @snooze="snoozeBreak"
        @land="emitTo('widget', EVENT_CLACK)"
      />
    </Transition>
  </div>
</template>

<style scoped>
/* The card (BreakCard, 245 x 138 housing units) centred in the window. The
   293 x 186 window adds 24 px on each side for the shadow and the 8 px rise.
   Units come from the window width rather than px: WebView2 enlarges px by
   the Windows text-size setting, which would push a px-sized card past the
   window. */
.root {
  --u: calc(83.618vw / 245); /* 245 / 293 */
  display: flex;
  width: 100%;
  height: 100%;
  align-items: center;
  justify-content: center;
}

/* Enter: fade + scale 0.96 -> 1 + rise 8 px. */
.popup-enter-active {
  transition:
    opacity var(--dur-popup-enter) var(--ease-settle),
    transform var(--dur-popup-enter) var(--ease-settle);
}

.popup-enter-from {
  opacity: 0;
  transform: translateY(calc(var(--u) * 8)) scale(0.96); /* rise 8 px */
}

/* Exit (including skip and snooze): fade + scale to 0.98. */
.popup-leave-active {
  transition:
    opacity var(--dur-popup-exit) var(--ease-exit),
    transform var(--dur-popup-exit) var(--ease-exit);
}

.popup-leave-to {
  opacity: 0;
  transform: scale(0.98);
}

/* Reduced motion: fade only. */
/* (Windows animation effects off, or the in-app setting: see motion.ts.) */
:global(.reduced-motion) .popup-enter-from,
:global(.reduced-motion) .popup-leave-to {
  transform: none;
}
</style>
