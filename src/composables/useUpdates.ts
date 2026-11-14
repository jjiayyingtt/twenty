// The update status (Rust: updates.rs), for Settings > About and the menu.
// Rust checks quietly after launch and daily; this follows its status.
import { invoke } from "@tauri-apps/api/core";
import { listen, type UnlistenFn } from "@tauri-apps/api/event";
import { onBeforeUnmount, onMounted, ref } from "vue";

export type UpdateStatus =
  | { state: "idle" | "checking" | "upToDate" | "installing" | "failed" }
  | { state: "available"; version: string };

export function useUpdates() {
  const status = ref<UpdateStatus>({ state: "idle" });
  let unlisten: UnlistenFn | undefined;

  onMounted(async () => {
    unlisten = await listen<UpdateStatus>("update://status", (e) => (status.value = e.payload));
    status.value = await invoke<UpdateStatus>("update_status");
  });
  onBeforeUnmount(() => unlisten?.());

  return {
    status,
    /** Settings > About > Check for updates. */
    check: () => invoke<UpdateStatus>("check_update"),
    /** "Update to vX": download, install and restart. */
    install: () => invoke("install_update"),
  };
}
