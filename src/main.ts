import { createApp, type Component } from "vue";
import { listen } from "@tauri-apps/api/event";
import "./styles/main.css";
import "@fontsource/poppins/500.css";
import { initAudio } from "./audio";
import { initSettings } from "./settings";
import { vTip } from "./tooltip";
import Intro from "./windows/Intro.vue";
import Menu from "./windows/Menu.vue";
import Overlay from "./windows/Overlay.vue";
import Panel from "./windows/Panel.vue";
import Popup from "./windows/Popup.vue";
import Tip from "./windows/Tip.vue";
import Widget from "./windows/Widget.vue";
import { FLIP_TUNING_EVENT, flip, type FlipConfig } from "./motion";

// SPEC-GAP: the spec doesn't say how the windows share one frontend. Each
// window loads index.html with a `?window=` query; no query means the widget.
const which = new URLSearchParams(location.search).get("window");

if (import.meta.env.DEV && which === "dev") {
  // Dev-only flip tuning panel; this branch is dropped from release builds.
  import("./dev/FlipTuner.vue").then(({ default: FlipTuner }) =>
    createApp(FlipTuner).mount("#app"),
  );
} else {
  // No browser context menu (Back, Refresh, Inspect) in the app's windows.
  document.addEventListener("contextmenu", (e) => e.preventDefault());

  if (import.meta.env.DEV) {
    listen<FlipConfig>(FLIP_TUNING_EVENT, (e) => Object.assign(flip, e.payload));
  }

  const windows: Record<string, Component> = {
    popup: Popup,
    menu: Menu,
    panel: Panel,
    overlay: Overlay,
    tip: Tip,
    intro: Intro,
  };
  const view = windows[which ?? ""] ?? Widget;

  // Every window reads the live settings first (a few ms), so nothing renders
  // or plays with the wrong ones.
  initSettings()
    .catch((err) => console.warn("settings:", err))
    .finally(() => {
      // Audio is owned by the widget, which is always loaded.
      if (view === Widget) initAudio();
      createApp(view).directive("tip", vTip).mount("#app");
    });
}
