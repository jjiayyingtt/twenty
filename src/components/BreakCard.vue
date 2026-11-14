<script setup lang="ts">
// The break popup's card: the countdown in its well on the left, Skip and
// Snooze stacked on the right, the message along the bottom. Shared by the
// popup window and the introduction's demo, so the two always look the same.
//
// Geometry, in housing units (`--u`, set by the parent; the card is 245 x 138):
// housing corner radius 20 with 6 between parts, a 135 x 102 well (radius
// 14 = 20 - 6, concentric with the housing's corner) holding a 127 x 94 flip
// card (radius 10, about 1.3x the widget's). Beside it, a 92 x 102 stack of
// two keys, its top-right corner concentric too; the message in an 18-tall
// row underneath.
import FlipCard from "./FlipCard.vue";
import Key from "./Key.vue";

defineProps<{
  /** What the flip card shows: the seconds left, or ✓. */
  card: string;
  /** The break is over ("Eyes rested"): the keys stay but are disabled. */
  rested: boolean;
}>();

const emit = defineEmits<{ skip: []; snooze: []; land: [] }>();
</script>

<template>
  <div class="popup plastic raised">
    <div class="well recessed">
      <FlipCard class="card" :value="card" @land="emit('land')" />
    </div>
    <!-- SPEC-GAP: on "Eyes rested" the keys stay (they're part of the
         device) but are disabled. -->
    <div class="keyrow stack">
      <Key label="Skip" show-label :disabled="rested" @press="emit('skip')">
        <svg viewBox="0 0 24 24">
          <path d="M6.5 6.5l8 5.5-8 5.5zM17.5 6.5v11" />
        </svg>
      </Key>
      <Key label="Snooze" show-label :disabled="rested" @press="emit('snooze')">
        <svg viewBox="0 0 24 24">
          <path d="M18 14.6A7 7 0 0 1 9.4 6a7 7 0 1 0 8.6 8.6z" />
        </svg>
      </Key>
    </div>
    <p>{{ rested ? "Eyes rested" : "Let your eye rest" }}</p>
  </div>
</template>

<style scoped>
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
</style>
