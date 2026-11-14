<script setup lang="ts">
// One flip card. Sized by its parent; everything inside is in container units.
//
// Layers, back to front:
//   top half      current value   revealed as the top flap falls away
//   bottom half   previous value  covered when the bottom flap lands
//   top flap      previous value  rotates 0deg -> -90deg, hidden at rest
//   bottom flap   current value   rotates 90deg -> 0deg, stays down at rest
//   shade         darkens the lower half while the flap falls
//
// Both values are rendered before anything moves, and the flip only animates
// transform and opacity, so no layout happens during a flip.
import { computed, nextTick, onBeforeUnmount, ref, watch } from "vue";
import { easing, flip, reducedMotion } from "../motion";

const props = withDefaults(
  defineProps<{
    value: string;
    /** ms to wait before this card starts flipping */
    delay?: number;
    dim?: boolean;
    /**
     * Set for the fast flips of a preset wind: the next change of `value` is
     * a quick flip of this many ms, with no bounce, no delay and no clack.
     */
    quickMs?: number;
  }>(),
  { delay: 0, dim: false, quickMs: 0 },
);

const emit = defineEmits<{
  /** The falling flap has landed (the moment for a flip clack). */
  land: [];
}>();

const current = ref(props.value);
const previous = ref(props.value);
const currentChars = computed(() => [...current.value]);
const previousChars = computed(() => [...previous.value]);

const topFlap = ref<HTMLElement>();
const bottomFlap = ref<HTMLElement>();
const shade = ref<HTMLElement>();

let running: Animation[] = [];
let landing: ReturnType<typeof setTimeout> | undefined;
let flipId = 0;

// A flip cut short by the next one never lands, so it never clacks.
function cancel() {
  running.forEach((animation) => animation.cancel());
  running = [];
  clearTimeout(landing);
}

watch(
  () => props.value,
  async (next) => {
    if (next === current.value) return;
    const quick = props.quickMs;
    const id = ++flipId;
    cancel();
    previous.value = current.value;
    current.value = next;
    await nextTick();
    if (id !== flipId) return;

    if (reducedMotion.value) {
      // Reduced motion: no animation at all; the new digits simply appear.
      // (The bottom flap already shows the new value at rest.)
      if (!quick) emit("land");
      return;
    }

    // A quick flip splits its time between the fall and the landing.
    const fall = quick ? quick * 0.65 : flip.fall;
    const land = quick ? quick * 0.35 : flip.land;
    const bounce = quick ? 0 : flip.bounce;
    const delay = quick ? 0 : props.delay;
    const settle = land + bounce;
    const { bounceAngle } = flip;
    const landingFrames: Keyframe[] = bounce
      ? [
          { transform: "rotateX(90deg)", easing: "linear" },
          { transform: "rotateX(0deg)", offset: land / settle, easing: "ease-out" },
          {
            transform: `rotateX(${-bounceAngle}deg)`,
            offset: (land + bounce / 2) / settle,
            easing: "ease-in",
          },
          { transform: "rotateX(0deg)" },
        ]
      : [{ transform: "rotateX(90deg)" }, { transform: "rotateX(0deg)" }];

    running = [
      // 1. Top flap falls. `backwards` keeps it showing the old value
      //    through the start delay.
      topFlap.value!.animate(
        [
          { transform: "rotateX(0deg)", opacity: 1 },
          { transform: "rotateX(-90deg)", opacity: 1 },
        ],
        { duration: fall, delay, easing: easing.gravity, fill: "backwards" },
      ),
      // 2 + 3. Bottom flap carries on down, overshoots, settles. Until its
      //    turn it is held edge-on (90deg), which is invisible.
      bottomFlap.value!.animate(landingFrames, {
        duration: settle,
        delay: delay + fall,
        fill: "backwards",
      }),
      // 4. Lower card darkens as the flap falls, then clears.
      shade.value!.animate(
        [
          { opacity: 0, easing: easing.gravity },
          { opacity: flip.shade, offset: fall / (fall + land), easing: "linear" },
          { opacity: 0 },
        ],
        { duration: fall + land, delay },
      ),
    ];
    // Only full flips clack: in a preset wind, just the last flip does.
    if (!quick) landing = setTimeout(() => emit("land"), delay + fall);
  },
);

onBeforeUnmount(cancel);
</script>

<template>
  <div class="flip-card" :class="{ 'is-dim': dim }">
    <div class="stage">
      <div class="half top">
        <div class="face">
          <span v-for="(c, i) in currentChars" :key="i" class="char">{{ c }}</span>
        </div>
      </div>
      <div class="half bottom">
        <div class="face">
          <span v-for="(c, i) in previousChars" :key="i" class="char">{{ c }}</span>
        </div>
      </div>
      <div ref="topFlap" class="half top flap flap-top">
        <div class="face">
          <span v-for="(c, i) in previousChars" :key="i" class="char">{{ c }}</span>
        </div>
      </div>
      <div ref="bottomFlap" class="half bottom flap">
        <div class="face">
          <span v-for="(c, i) in currentChars" :key="i" class="char">{{ c }}</span>
        </div>
      </div>
      <div ref="shade" class="half bottom shade"></div>
      <div class="hinge"></div>
    </div>
  </div>
</template>

<style scoped>
.flip-card {
  position: relative;
  container-type: size;
}

.stage {
  /* Set by the parent so the card is concentric with its well. */
  --radius: var(--card-radius, 8cqh);
  position: absolute;
  inset: 0;
  perspective: calc(var(--flip-perspective) * 100cqh);
  font-family: "Poppins", "Segoe UI Variable", sans-serif;
  font-weight: 500;
  font-size: 60cqh;
  line-height: 1;
  font-variant-numeric: tabular-nums;
  color: var(--digit);
  /* The card sits slightly proud of the well floor: a soft drop shadow and a
     tight contact shadow, under the same top-left light. */
  border-radius: var(--radius);
  box-shadow:
    0 1px 1px var(--shadow-contact),
    0 3px 6px -2px var(--shadow-drop);
  /* State dim change: digit colour crossfade. */
  transition: color var(--dur-base) linear;
}

.is-dim .stage {
  color: var(--digit-dim);
}

.half {
  position: absolute;
  left: 0;
  right: 0;
  height: 50%;
  overflow: hidden;
}

/* The flaps: grain (the digits stay crisp on top of it), a faint crease
   shadow either side of the hinge, and one top-to-bottom gradient across the
   whole card (100% x 200%, positioned per half so it runs continuously). */
.half:not(.shade) {
  background-color: var(--flap);
  background-image:
    var(--grain),
    var(--crease-gradient),
    linear-gradient(to bottom, var(--flap-top), var(--flap-bottom));
  background-size:
    var(--grain-size) var(--grain-size),
    100% 100%,
    100% 200%;
}

.top {
  top: 0;
  border-radius: var(--radius) var(--radius) 0 0;
  transform-origin: 50% 100%;
  --crease-gradient: linear-gradient(to bottom, transparent 80%, var(--crease));
  background-position: 0 0, 0 0, 0 0;
}

.bottom {
  top: 50%;
  border-radius: 0 0 var(--radius) var(--radius);
  transform-origin: 50% 0;
  --crease-gradient: linear-gradient(to top, transparent 80%, var(--crease));
  background-position: 0 0, 0 0, 0 100%;
}

/* Bevel: a faint highlight along the card's top edge, a darker one along
   its bottom edge. */
.top:not(.shade) {
  box-shadow: inset 0 1px 0 var(--bevel-hi);
}

.bottom:not(.shade) {
  box-shadow: inset 0 -1px 0 var(--bevel-lo);
}

/* A full-card-height face, clipped by its half. */
.face {
  position: absolute;
  left: 0;
  right: 0;
  height: 200%;
  display: flex;
  align-items: center;
  justify-content: center;
}

.top .face {
  top: 0;
}

.bottom .face {
  top: -100%;
}

/* Fixed-width cells so a card never shifts as its digits change. */
.char {
  width: 0.66em;
  text-align: center;
}

.flap {
  will-change: transform, opacity;
}

.flap-top {
  opacity: 0;
}

.shade {
  background: #000;
  opacity: 0;
  will-change: opacity;
  pointer-events: none;
}

.hinge {
  position: absolute;
  left: 0;
  right: 0;
  top: 50%;
  height: max(1px, 1.8cqh);
  transform: translateY(-50%);
  background: var(--hinge);
}
</style>
