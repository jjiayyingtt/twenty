<script setup lang="ts" generic="T extends string | number">
// Flat text options for short choices: plain muted text, the chosen one on a
// soft raised pill that slides to a new choice (it jumps with reduced
// motion). An optional unit follows the options ("min").
import { nextTick, onBeforeUnmount, onMounted, ref, watch } from "vue";

const props = defineProps<{
  value: T;
  options: { value: T; label: string }[];
  /** Accessible name. */
  label: string;
  unit?: string;
}>();
const emit = defineEmits<{ change: [value: T] }>();

const buttons = ref<HTMLElement[]>([]);
const pill = ref({ left: 0, width: 0, ready: false });

function measure() {
  const i = props.options.findIndex((o) => o.value === props.value);
  const el = buttons.value[i];
  if (!el) return;
  pill.value = { left: el.offsetLeft, width: el.offsetWidth, ready: pill.value.ready };
}

// Measured on mount without sliding (it would slide in from the left), then
// slides from there on.
onMounted(async () => {
  measure();
  await nextTick();
  requestAnimationFrame(() => (pill.value.ready = true));
  addEventListener("resize", measure);
});
onBeforeUnmount(() => removeEventListener("resize", measure));
watch(() => props.value, () => nextTick(measure));
</script>

<template>
  <div class="options" role="radiogroup" :aria-label="label">
    <span
      class="pill"
      :class="{ ready: pill.ready }"
      :style="{ transform: `translateX(${pill.left}px)`, width: `${pill.width}px` }"
      aria-hidden="true"
    ></span>
    <button
      v-for="o in options"
      :key="String(o.value)"
      ref="buttons"
      class="opt"
      role="radio"
      :aria-checked="o.value === value"
      @click="o.value !== value && emit('change', o.value)"
    >
      {{ o.label }}
    </button>
    <span v-if="unit" class="unit">{{ unit }}</span>
  </div>
</template>

<style scoped>
.options {
  position: relative;
  display: flex;
  align-items: center;
  gap: 2px;
}

/* The chosen option's pill, behind the text. */
.pill {
  position: absolute;
  top: 50%;
  left: 0;
  height: 26px;
  margin-top: -13px;
  border-radius: 13px;
  background-color: var(--key);
  box-shadow:
    inset 0 1px 0 var(--bevel-hi),
    0 1px 2px var(--shadow-contact);
  pointer-events: none;
}

.pill.ready {
  transition:
    transform var(--dur-base) var(--ease-settle),
    width var(--dur-base) var(--ease-settle);
}

:global(.reduced-motion) .pill.ready {
  transition: none;
}

.opt {
  position: relative; /* above the pill */
  min-width: 34px;
  height: 26px;
  padding: 0 8px;
  border-radius: 13px;
  color: var(--text-muted);
  font-variant-numeric: tabular-nums;
}

.opt:hover,
.opt[aria-checked="true"] {
  color: var(--text);
}

/* Hover on an unchosen option: a faint flat highlight where the pill would go. */
.opt:hover:not([aria-checked="true"]) {
  background-color: var(--item-hover);
}

.unit {
  margin-left: 4px;
  color: var(--text-muted);
}
</style>
