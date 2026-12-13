# Changelog

What changed in each release of twenty. The release build copies a version's
section into its GitHub release.

## 0.2.2 (2026-12-13)

- Fixed: the clear space around the clock, where its shadow is drawn, caught
  clicks and did nothing with them. Clicks there now reach whatever is behind
  the clock.

## 0.2.1 (2026-12-09)

- Changed: light mode uses neutral greys instead of a warm cream tone, for the
  clock, menus, settings and the introduction.

## 0.2.0 (2026-11-27)

- Fixed: the clock could end up behind another always-on-top window (the
  taskbar, or an app pinned on top) and stay there. It now comes back on top
  whenever you switch to another app.
- Added: Settings > Breaks > Auto-start next timer. When a break ends or is
  skipped, the next focus block starts by itself. Off by default.
- Changed: the screen dims during breaks by default. This applies to new
  installs; turn it on in Settings > Breaks if you already have twenty.

## 0.1.0 (2026-11-14)

- First release: the flip clock, four presets, the break popup, compact and
  minimised modes, touchpad pinch, the tray icon, settings, the introduction
  and automatic updates.
