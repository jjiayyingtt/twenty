// Motion values for script-driven animation. tokens.css is the one place they
// are defined; this module reads them once so nothing is duplicated here.
import { computed, reactive, ref, watchEffect } from "vue";
import { settings } from "./settings";

const root = getComputedStyle(document.documentElement);
const token = (name: string) => root.getPropertyValue(name).trim();
const num = (name: string) => parseFloat(token(name));

export const easing = {
  gravity: token("--ease-gravity"),
  settle: token("--ease-settle"),
  exit: token("--ease-exit"),
};

export const flipDefaults = Object.freeze({
  /** ms: top flap 0deg -> -90deg */
  fall: num("--flip-fall"),
  /** ms: bottom flap 90deg -> 0deg */
  land: num("--flip-land"),
  /** ms: overshoot and settle */
  bounce: num("--flip-bounce"),
  /** degrees of overshoot */
  bounceAngle: num("--flip-bounce-angle"),
  /** 0..1: how far the lower card darkens */
  shade: num("--flip-shade"),
  /** ms: MM starts this long after SS */
  rolloverDelay: num("--flip-rollover-delay"),
});

export type FlipConfig = { -readonly [K in keyof typeof flipDefaults]: number };

/** Live flip settings. Reactive so the dev tuning panel can change them. */
export const flip = reactive<FlipConfig>({ ...flipDefaults });

/** Dev only: the tuning panel sends its values to the widget on this event. */
export const FLIP_TUNING_EVENT = "dev://flip";

/** spring-snap: the edge snap. */
export const spring = {
  stiffness: num("--spring-stiffness"),
  damping: num("--spring-damping"),
};

/** Blocked preset change: the Preset key's icon wiggles. */
export const wiggle = {
  /** degrees each way */
  angle: num("--wiggle-angle"),
  duration: num("--wiggle-duration"),
};

export const wind = {
  /** ms the fast flips take, decelerating, before the final full flip */
  duration: num("--wind-duration"),
  maxFlips: num("--wind-max-flips"),
};

export const presetLabel = {
  in: num("--label-in"),
  hold: num("--label-hold"),
  out: num("--label-out"),
};

// Reduced motion: on when Windows animation effects are off (WebView2 reports
// that as prefers-reduced-motion) or when the in-app setting is on.
const query = matchMedia("(prefers-reduced-motion: reduce)");
const windowsReduced = ref(query.matches);
query.addEventListener("change", (e) => (windowsReduced.value = e.matches));
export const reducedMotion = computed(() => windowsReduced.value || settings.reducedMotion);

// For CSS: `:root.reduced-motion` mirrors it in every window.
watchEffect(() => document.documentElement.classList.toggle("reduced-motion", reducedMotion.value));
