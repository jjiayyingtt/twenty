<script setup lang="ts">
// Dev-only panel for tuning the flip. Only loaded by `tauri dev`; it is not
// part of the product and is left out of release builds.
import { emit } from "@tauri-apps/api/event";
import { computed, onBeforeUnmount, ref, watch } from "vue";
import FlipCard from "../components/FlipCard.vue";
import { FLIP_TUNING_EVENT, flip, flipDefaults } from "../motion";

const sliders = [
  { key: "fall", label: "Fall", min: 40, max: 800, step: 10, unit: "ms" },
  { key: "land", label: "Land", min: 20, max: 500, step: 10, unit: "ms" },
  { key: "bounce", label: "Bounce time", min: 0, max: 400, step: 10, unit: "ms" },
  { key: "bounceAngle", label: "Bounce angle", min: 0, max: 20, step: 0.5, unit: "°" },
] as const;

const total = computed(() => flip.fall + flip.land + flip.bounce);

// What to paste back into tokens.css once it feels right.
const css = computed(() =>
  [
    `--dur-flip: ${total.value}ms;`,
    `--flip-fall: ${flip.fall}ms;`,
    `--flip-land: ${flip.land}ms;`,
    `--flip-bounce: ${flip.bounce}ms;`,
    `--flip-bounce-angle: ${flip.bounceAngle}deg;`,
  ].join("\n"),
);

// Send every change to the widget window so the real clock uses it too.
watch(flip, () => emit(FLIP_TUNING_EVENT, { ...flip }));

function reset() {
  Object.assign(flip, flipDefaults);
}

// Preview card.
const count = ref(0);
const loop = ref(true);
const preview = computed(() => String(count.value % 60).padStart(2, "0"));
const interval = setInterval(() => loop.value && count.value++, 1000);
onBeforeUnmount(() => clearInterval(interval));
</script>

<template>
  <div
    class="flex h-full flex-col gap-4 overflow-auto whitespace-nowrap bg-[var(--housing)] p-5 text-[13px] text-[var(--digit)]"
  >
    <div class="flex items-center gap-4">
      <FlipCard class="h-[90px] w-[97px] shrink-0" :value="preview" />
      <div class="flex flex-col items-start gap-2">
        <button class="btn" @click="count++">Flip</button>
        <label class="flex items-center gap-2">
          <input v-model="loop" type="checkbox" /> Flip every second
        </label>
      </div>
    </div>

    <label v-for="s in sliders" :key="s.key" class="flex flex-col gap-1">
      <span class="flex justify-between">
        <span>{{ s.label }}</span>
        <span class="tabular-nums">{{ flip[s.key] }} {{ s.unit }}</span>
      </span>
      <input
        v-model.number="flip[s.key]"
        type="range"
        :min="s.min"
        :max="s.max"
        :step="s.step"
      />
    </label>

    <div class="flex items-center justify-between">
      <span>Total flip: <span class="tabular-nums">{{ total }} ms</span></span>
      <button class="btn" @click="reset">Reset to tokens</button>
    </div>

    <pre class="select-text rounded-md bg-[var(--flap)] p-3 text-[12px] leading-5">{{ css }}</pre>
    <p class="whitespace-normal text-[var(--digit-dim)]">
      Changes apply live to the widget and are not saved. Copy the lines above
      into src/styles/tokens.css to keep them.
    </p>
  </div>
</template>

<style scoped>
.btn {
  border-radius: 6px;
  background: var(--flap);
  padding: 4px 12px;
}

.btn:hover {
  outline: 1px solid var(--digit-dim);
}

input[type="range"] {
  accent-color: var(--digit);
}
</style>
