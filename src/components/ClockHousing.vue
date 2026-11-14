<script setup lang="ts">
// The clock itself: one soft-touch plastic housing with a recessed display
// well ([MM] [SS], state glyph on the hinge) and, unless compact, a row of
// three keys (Start/Pause · Preset/Reset · Menu). Shared by the widget and the
// introduction's demo clips, so the two always look the same.
//
// Geometry, in housing units (`--u`, set by the parent; the housing is 220
// units wide):
//   housing    220 x --h (136, or 92 compact), corner radius 20, gap 6
//   well       208 x 80 at (6, 6), radius 14 (= 20 - 6: concentric)
//   cards      inside the well, 4 in from its edge, 4 apart, radius 10
//   keys       208 x 38 at (6, 92), bottom radius 14 (concentric)
// The parent sets `--u` and `--h`, and may add classes, styles and listeners
// to the housing (they land on its root).
import { ref } from "vue";
import { flip } from "../motion";
import FlipCard from "./FlipCard.vue";
import Key from "./Key.vue";

defineProps<{
  mm: string;
  ss: string;
  /** Quick-flip length for a preset wind step; 0 for a full flip. */
  quickMs?: number;
  dim: boolean;
  glyph: "play" | "pause" | null;
  /** No key row (the compact clock). */
  compact?: boolean;
  keysOpacity?: number;
  /** The Start/Pause key: what it shows and whether it can be pressed. */
  start: { icon: "play" | "pause"; label: string; disabled?: boolean };
  /** The middle key: the preset's minutes while idle, otherwise Reset. */
  middle: { preset: boolean; minutes: number; label: string; disabled?: boolean };
  /** A key shown held down (the introduction's demo clicks). */
  pressed?: "start" | "middle" | null;
}>();

const emit = defineEmits<{
  start: [];
  middle: [];
  middleWheel: [e: WheelEvent];
  menu: [];
  land: [];
}>();

const middleKey = ref<InstanceType<typeof Key>>();

defineExpose({
  /** The middle key's label or icon, for the "blocked" wiggle. */
  middleIcon: () =>
    (middleKey.value?.$el as HTMLElement | undefined)?.querySelector<HTMLElement>(".preset-mins, svg") ??
    undefined,
});
</script>

<template>
  <div class="housing plastic raised">
    <!-- The display: two flip cards recessed into the housing. -->
    <div class="well recessed">
      <!-- Minute rollover: MM starts a beat after SS. -->
      <FlipCard
        class="card"
        :value="mm"
        :dim="dim"
        :delay="flip.rolloverDelay"
        :quick-ms="quickMs ?? 0"
        @land="emit('land')"
      />
      <FlipCard class="card" :value="ss" :dim="dim" @land="emit('land')" />

      <!-- SPEC-GAP: the spec doesn't place the state glyph. It sits on a
           small hub at the centre of the hinge line, between the cards; only
           on the compact clock, which has no Start/Pause key to show it. -->
      <Transition name="glyph">
        <div v-if="glyph && compact" :key="glyph" class="hub plastic">
          <svg v-if="glyph === 'play'" viewBox="0 0 24 24">
            <path d="M9 6.5v11l8.5-5.5z" />
          </svg>
          <svg v-else viewBox="0 0 24 24">
            <path d="M9.5 7v10M14.5 7v10" />
          </svg>
        </div>
      </Transition>
    </div>

    <div v-if="!compact" class="keyrow" :style="{ opacity: keysOpacity ?? 1 }">
      <Key
        :label="start.label"
        :disabled="start.disabled"
        :active="pressed === 'start'"
        @press="emit('start')"
      >
        <svg v-if="start.icon === 'play'" viewBox="0 0 24 24">
          <path d="M8.5 6v12l9.5-6z" />
        </svg>
        <svg v-else viewBox="0 0 24 24">
          <path d="M9 6v12M15 6v12" />
        </svg>
      </Key>
      <!-- Preset while Idle; Reset once the clock has started. -->
      <Key
        ref="middleKey"
        :label="middle.label"
        :disabled="middle.disabled"
        :active="pressed === 'middle'"
        @press="emit('middle')"
        @wheel="emit('middleWheel', $event)"
      >
        <!-- Preset: the current preset's focus minutes ("20m"), which a press
             steps on. Reset: a counter-clockwise arrow, back. -->
        <span v-if="middle.preset" class="preset-mins">{{ middle.minutes }}m</span>
        <svg v-else viewBox="0 0 24 24">
          <path d="M5.5 12a6.5 6.5 0 1 0 1.9-4.6M6.5 4v3.9h3.9" />
        </svg>
      </Key>
      <Key label="Menu" @press="emit('menu')">
        <!-- ⋯ drawn as round-capped strokes, so the dots have the same light
             weight as the other keys' line art (filled circles looked heavy;
             three lines looked like a square at this size). -->
        <svg class="dots" viewBox="0 0 24 24">
          <path d="M6 12h.01M12 12h.01M18 12h.01" />
        </svg>
      </Key>
    </div>
  </div>
</template>

<style scoped>
.housing {
  position: relative;
  width: calc(var(--u) * 220);
  height: calc(var(--u) * var(--h, 136));
  border-radius: calc(var(--u) * 20);
  /* The keys are cut off by the housing as it shrinks to the display. */
  overflow: hidden;
  touch-action: none;
  /* Drop: settle back over 200 ms. Mode changes: scale and fade, 220 ms. */
  transition:
    transform var(--dur-base) var(--ease-settle),
    box-shadow var(--dur-base) var(--ease-settle),
    opacity 220ms var(--ease-settle);
}

.well {
  position: absolute;
  left: calc(var(--u) * 6);
  top: calc(var(--u) * 6);
  width: calc(var(--u) * 208);
  height: calc(var(--u) * 80);
  display: flex;
  gap: calc(var(--u) * 4);
  padding: calc(var(--u) * 4);
  border-radius: calc(var(--u) * 14);
}

.card {
  --card-radius: calc(var(--u) * 10);
  flex: 1;
  height: 100%;
}

/* The state glyph's hub, raised slightly on the hinge line. */
.hub {
  --surface: var(--key);
  position: absolute;
  left: 50%;
  top: 50%;
  width: calc(var(--u) * 20);
  height: calc(var(--u) * 20);
  margin: calc(var(--u) * -10) 0 0 calc(var(--u) * -10);
  border-radius: 50%;
  box-shadow:
    inset 0 1px 0 var(--bevel-hi),
    inset 0 -1px 0 var(--bevel-lo),
    0 1px 2px var(--shadow-contact);
  color: var(--icon);
  display: flex;
  align-items: center;
  justify-content: center;
}

.hub svg {
  width: 70%;
  height: 70%;
  fill: none;
  stroke: currentColor;
  stroke-width: 1.5px;
  stroke-linecap: round;
  stroke-linejoin: round;
}

.hub svg * {
  vector-effect: non-scaling-stroke;
}

.keyrow {
  --row-r-top: calc(var(--u) * 6);
  --row-r-bottom: calc(var(--u) * 14);
  --icon-size: calc(var(--u) * 15);
  position: absolute;
  left: calc(var(--u) * 6);
  top: calc(var(--u) * 92);
  width: calc(var(--u) * 208);
  height: calc(var(--u) * 38);
  transition: opacity 160ms linear;
}

/* Following the fingers of a pinch (the parent marks it `.live`): no easing. */
:global(.live) .keyrow {
  transition: none;
}

/* The Preset key's label: the current preset's minutes, in place of an icon,
   the same colour as the icons (it lights up on hover with them). */
.preset-mins {
  display: inline-block;
  font-size: calc(var(--u) * 10.5);
  font-weight: 500;
  font-variant-numeric: tabular-nums;
  line-height: 1;
  letter-spacing: 0.02em;
  /* Centred by the figures themselves (see .key-label). */
  text-box: trim-both cap alphabetic;
}

/* The Menu key's dots: a little heavier than the 1.5 px lines so they read as
   dots, still light. */
.keyrow .dots {
  stroke-width: 2.2px;
}

/* Glyph fades in and scales 0.9 -> 1. */
.glyph-enter-active {
  transition:
    opacity var(--dur-small) var(--ease-settle),
    transform var(--dur-small) var(--ease-settle);
}

.glyph-leave-active {
  transition: opacity var(--dur-small) var(--ease-exit);
}

.glyph-enter-from {
  opacity: 0;
  transform: scale(0.9);
}

.glyph-leave-to {
  opacity: 0;
}
</style>
