// `v-tip="text"`: the app's own tooltip, in place of the browser's `title`.
// After a short hover it asks Rust to show the tip by the element; the tip has
// its own window (Tip.vue), so it can reach outside the window it is for (the
// widget's is barely bigger than the clock). Hidden on leave or press. An
// empty value shows nothing.
//
// Never over what matters: inside a `data-tip-avoid` container (the widget's
// housing, so a key's tip never covers the clock), the tip goes outside the
// whole container, below it (or above if there's no room), lined up with the
// element.
//
// Size: the element's `--tip-size` (the widget sets it in its own units, so
// the tip scales with the widget); 13px otherwise.
import { invoke } from "@tauri-apps/api/core";
import type { Directive } from "vue";

/** Hover this long before it shows. */
const SHOW_DELAY = 500;
const DEFAULT_SIZE = 13;

let owner: HTMLElement | undefined;
let timer: ReturnType<typeof setTimeout> | undefined;

function show(target: HTMLElement) {
  const text = target.dataset.tip;
  if (!text) return;
  owner = target;
  const r = target.getBoundingClientRect();
  // Vertically, the container to keep clear of, if any.
  const avoid = target.closest<HTMLElement>("[data-tip-avoid]")?.getBoundingClientRect();
  const v = avoid ?? r;
  const dpr = devicePixelRatio;
  const size =
    parseFloat(getComputedStyle(target).getPropertyValue("--tip-size")) || DEFAULT_SIZE;
  invoke("show_tip", {
    text,
    size: size * dpr,
    anchor: { x: r.left * dpr, y: v.top * dpr, w: r.width * dpr, h: v.height * dpr },
    preferBelow: avoid !== undefined,
  });
}

function hide() {
  clearTimeout(timer);
  if (!owner) return;
  owner = undefined;
  invoke("hide_tip");
}

function onEnter(e: PointerEvent) {
  const target = e.currentTarget as HTMLElement;
  clearTimeout(timer);
  timer = setTimeout(() => show(target), SHOW_DELAY);
}

// The window losing focus or being hidden takes the tip with it.
addEventListener("blur", hide);

export const vTip: Directive<HTMLElement, string | undefined> = {
  mounted(el, { value }) {
    el.dataset.tip = value ?? "";
    el.addEventListener("pointerenter", onEnter);
    el.addEventListener("pointerleave", hide);
    el.addEventListener("pointerdown", hide);
  },
  updated(el, { value }) {
    if ((value ?? "") === el.dataset.tip) return;
    el.dataset.tip = value ?? "";
    if (owner !== el) return;
    if (value) show(el);
    else hide();
  },
  beforeUnmount(el) {
    el.removeEventListener("pointerenter", onEnter);
    el.removeEventListener("pointerleave", hide);
    el.removeEventListener("pointerdown", hide);
    if (owner === el) hide();
  },
};

// Registered app-wide in main.ts.
declare module "vue" {
  interface GlobalDirectives {
    vTip: typeof vTip;
  }
}
