<script setup lang="ts">
// The break popup. Rust shows the window (without focus) when a break starts;
// this view plays the enter/exit motion and tells Rust when the exit has
// finished so the window can be hidden.
import { invoke } from "@tauri-apps/api/core";
import { computed, onBeforeUnmount, onMounted, ref, watch } from "vue";
import FlipCard from "../components/FlipCard.vue";
import Key from "../components/Key.vue";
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
      <div v-if="open" class="popup plastic raised">
        <div class="well recessed">
          <FlipCard class="card" :value="card" />
        </div>
        <p>{{ rested ? "Eyes rested" : "Look at something ~6 m (20 ft) away" }}</p>
        <!-- SPEC-GAP: on "Eyes rested" the keys stay (they're part of the
             device) but are disabled. -->
        <div class="keyrow">
          <Key label="Skip" show-label :disabled="rested" @press="skipBreak">
            <svg viewBox="0 0 24 24">
              <path d="M6.5 6.5l8 5.5-8 5.5zM17.5 6.5v11" />
            </svg>
          </Key>
          <Key label="Snooze 5 min" show-label :disabled="rested" @press="snoozeBreak">
            <svg viewBox="0 0 24 24">
              <path d="M18 14.6A7 7 0 0 1 9.4 6a7 7 0 1 0 8.6 8.6z" />
            </svg>
          </Key>
        </div>
      </div>
    </Transition>
  </div>
</template>

<style scoped>
/* SPEC-GAP: "about 420 x 300" is taken as the housing size; the 468 x 348
   window adds 24 px on each side for the shadow and the 8 px rise.

   Geometry in housing units (`--u`; the housing is 420 x 300): corner radius
   26, padding 10, a 150 x 128 display well, and a 64-tall key row whose
   bottom corners are concentric with the housing (26 - 10 = 16). Units come
   from the window width rather than px: WebView2 enlarges px by the Windows
   text-size setting, which would push a px-sized housing past the window. */
.root {
  --u: calc(89.74vw / 420);
  display: flex;
  width: 100%;
  height: 100%;
  align-items: center;
  justify-content: center;
}

.popup {
  display: flex;
  flex-direction: column;
  align-items: center;
  width: calc(var(--u) * 420);
  height: calc(var(--u) * 300);
  padding: calc(var(--u) * 10);
  border-radius: calc(var(--u) * 26);
  color: var(--text);
}

.well {
  width: calc(var(--u) * 150);
  height: calc(var(--u) * 128);
  padding: calc(var(--u) * 5);
  border-radius: calc(var(--u) * 16);
}

.card {
  --card-radius: calc(var(--u) * 11);
  width: 100%;
  height: 100%;
}

p {
  flex: 1;
  display: flex;
  align-items: center;
  font-size: calc(var(--u) * 15);
}

.keyrow {
  --row-r-top: calc(var(--u) * 6);
  --row-r-bottom: calc(var(--u) * 16);
  --icon-size: calc(var(--u) * 16);
  width: 100%;
  height: calc(var(--u) * 64);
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
