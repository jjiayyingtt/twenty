<script setup lang="ts">
// Gestures & shortcuts: a read-only reference of every way to control the
// clock, compact mode included. Shown on its own page of the settings panel.
// Keep it in step with the real controls (Widget.vue, the menu, the tray,
// the popup).

/** One way to control the clock: what it does, and the input as keycaps. */
interface Gesture {
  action: string;
  input: string[];
}

const GROUPS: { title: string; note?: string; items: Gesture[] }[] = [
  {
    title: "On the clock",
    items: [
      { action: "Start / pause", input: ["Click"] },
      { action: "Move (snaps to the nearest edge)", input: ["Drag"] },
      { action: "Resize", input: ["Drag an edge"] },
      { action: "Show the keys (folded while away)", input: ["Hover"] },
      { action: "Normal → compact → minimised", input: ["Pinch in"] },
      { action: "Compact → normal", input: ["Pinch out"] },
      { action: "Menu", input: ["Right-click"] },
      { action: "Change preset (while idle)", input: ["Click / scroll the minutes key"] },
    ],
  },
  {
    title: "Compact clock",
    note: "No keys: the clock face and the menu do it all.",
    items: [
      { action: "Start / pause", input: ["Click"] },
      { action: "Reset, presets, more", input: ["Right-click"] },
      { action: "Minimise into the tray", input: ["Pinch in"] },
      { action: "Back to normal", input: ["Pinch out"] },
    ],
  },
  {
    title: "Tray icon",
    items: [
      { action: "Start / pause", input: ["Click"] },
      { action: "Menu (Show clock when minimised)", input: ["Right-click"] },
    ],
  },
  {
    title: "Break popup",
    items: [
      { action: "Skip (once the popup is clicked)", input: ["Esc"] },
      { action: "As set in Click outside popup", input: ["Click outside"] },
    ],
  },
];
</script>

<template>
  <section v-for="g in GROUPS" :key="g.title" class="group">
    <h3 class="title">{{ g.title }}</h3>
    <p v-if="g.note" class="note">{{ g.note }}</p>
    <dl>
      <div v-for="item in g.items" :key="item.action" class="gesture">
        <dt>{{ item.action }}</dt>
        <dd>
          <template v-for="(k, i) in item.input" :key="k">
            <span v-if="i > 0" class="plus">+</span>
            <kbd>{{ k }}</kbd>
          </template>
        </dd>
      </div>
    </dl>
  </section>
</template>

<style scoped>
/* A quiet reference list: groups apart by a faint line. */
.group + .group {
  margin-top: 14px;
  padding-top: 12px;
  border-top: 1px solid var(--divider);
}

.title {
  margin-bottom: 4px;
  color: var(--text);
  font-size: 12px;
  font-weight: 500;
}

.note {
  margin: -2px 0 4px;
  color: var(--text-muted);
  font-size: 11px;
}

/* What it does on the left, the input (key-like tags) on the right. */
.gesture {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 12px;
  min-height: 26px;
}

dt {
  color: var(--text-muted);
  font-size: 12px;
}

dd {
  display: flex;
  align-items: center;
  justify-content: flex-end;
  flex-wrap: wrap;
  flex: none;
  gap: 3px;
}

/* A small flat keycap: just a hairline and a faint fill, not a raised key. */
kbd {
  display: inline-block;
  padding: 1px 6px;
  border-radius: 6px;
  background: var(--item-hover);
  box-shadow: inset 0 0 0 1px var(--divider);
  color: var(--text);
  font-family: inherit;
  font-size: 11px;
  line-height: 1.5;
  white-space: nowrap;
}

.plus {
  color: var(--text-muted);
  font-size: 11px;
}
</style>
