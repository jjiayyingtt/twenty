<script setup lang="ts">
// The break popup. Rust shows the window (without focus) when a break starts;
// this view plays the enter/exit motion and tells Rust when the exit has
// finished so the window can be hidden.
import { invoke } from "@tauri-apps/api/core";
import { emitTo } from "@tauri-apps/api/event";
import { EVENT_CLACK } from "../audio";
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
          <!-- Each landed flip clacks (if Flip sound is on), played by the
               widget, which owns the audio. -->
          <FlipCard class="card" :value="card" @land="emitTo('widget', EVENT_CLACK)" />
        </div>
        <!-- SPEC-GAP: on "Eyes rested" the keys stay (they're part of the
             device) but are disabled. -->
        <div class="keyrow stack">
          <Key label="Skip" show-label :disabled="rested" @press="skipBreak">
            <svg viewBox="0 0 24 24">
              <path d="M6.5 6.5l8 5.5-8 5.5zM17.5 6.5v11" />
            </svg>
          </Key>
          <Key label="Snooze" show-label :disabled="rested" @press="snoozeBreak">
            <svg viewBox="0 0 24 24">
              <path d="M18 14.6A7 7 0 0 1 9.4 6a7 7 0 1 0 8.6 8.6z" />
            </svg>
          </Key>
        </div>
        <p>{{ rested ? "Eyes rested" : "Let your eye rest" }}</p>
      </div>
    </Transition>
  </div>
</template>

<style scoped>
/* A compact housing with nothing empty in it: the clock in its well on the
   left, Skip and Snooze stacked on the right, and the message along the
   bottom. The 293 x 186 window adds 24 px on each side for the shadow and the
   8 px rise.

   The card is about 1.3x the widget's at its default size (same radii): housing corner
   radius 20 with 6 between parts, a 135 x 102 well (radius 14 = 20 - 6,
   concentric with the housing's corner) holding a 127 x 94 card (radius 10).
   Beside it, a 92 x 102 stack of two keys, its top-right corner concentric
   too; the message in an 18-tall row underneath. In housing units (`--u`; the
   housing is 245 x 138), from the window width rather than px: WebView2
   enlarges px by the Windows text-size setting, which would push a px-sized
   housing past the window. */
.root {
  --u: calc(83.618vw / 245); /* 245 / 293 */
  display: flex;
  width: 100%;
  height: 100%;
  align-items: center;
  justify-content: center;
}

.popup {
  display: grid;
  grid-template-columns: calc(var(--u) * 135) calc(var(--u) * 92);
  grid-template-rows: calc(var(--u) * 102) calc(var(--u) * 18);
  gap: calc(var(--u) * 6);
  width: calc(var(--u) * 245);
  height: calc(var(--u) * 138);
  padding: calc(var(--u) * 6);
  border-radius: calc(var(--u) * 20);
  color: var(--text);
}

.well {
  padding: calc(var(--u) * 4);
  border-radius: calc(var(--u) * 14);
}

.card {
  --card-radius: calc(var(--u) * 10);
  width: 100%;
  height: 100%;
}

/* Two keys stacked: the column's top-right corner shares the housing's. Icon
   and label sit side by side so the keys stay short. */
.keyrow.stack {
  --row-r-top: calc(var(--u) * 6);
  --row-r-bottom: calc(var(--u) * 6);
  --r-corner: calc(var(--u) * 14);
  --icon-size: calc(var(--u) * 12);
  grid-auto-flow: row;
  grid-auto-rows: 1fr;
  border-radius: var(--row-r-top) var(--r-corner) var(--row-r-bottom) var(--row-r-bottom);
}

.keyrow.stack > .key {
  flex-direction: row;
  gap: calc(var(--u) * 5);
}

.keyrow.stack > .key:first-child {
  border-top-right-radius: calc(var(--r-corner) - var(--c));
}

/* The message, along the bottom under everything, a little muted. */
p {
  grid-column: 1 / -1;
  display: flex;
  align-items: center;
  justify-content: center;
  color: var(--text-muted);
  font-size: calc(var(--u) * 12);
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
