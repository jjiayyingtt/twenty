import type { Preset } from "./composables/useTimer";

/** The presets, in order. Break seconds = focus minutes. */
export const PRESETS: { id: Preset; label: string; minutes: number }[] = [
  { id: "classic", label: "Classic", minutes: 20 },
  { id: "steady", label: "Steady", minutes: 30 },
  { id: "deep", label: "Deep focus", minutes: 45 },
  { id: "marathon", label: "Marathon", minutes: 60 },
];

export const presetById = (id: Preset) => PRESETS.find((p) => p.id === id)!;
