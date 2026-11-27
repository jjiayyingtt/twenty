# twenty

**twenty** is a small flip-clock that sits on your Windows desktop and
reminds you to rest your eyes. It follows the **20-20-20 rule**: every
20 minutes, look at something about 20 feet (6 m) away for 20 seconds.

## What it does

- **A flip clock on your desktop.** It stays on top of your windows. Drag it
  anywhere and it snaps to the nearest screen edge; drag an edge or corner to
  resize it. It remembers where you left it.
- **Four presets.** Though the app recommends you rest every 20 minutes, it
  also understands if you need to focus for longer. The break lasts as many
  seconds as the focus block lasts minutes:

  | Preset     | Focus  | Break |
  | ---------- | ------ | ----- |
  | Classic    | 20 min | 20 s  |
  | Steady     | 30 min | 30 s  |
  | Deep focus | 45 min | 45 s  |
  | Marathon   | 60 min | 60 s  |

- **A break popup.** It counts down the break, with Skip and Snooze. A chime
  marks the start and end of each break, and every screen dims behind the
  popup (you can turn this off). You can also choose what a click outside the
  popup does (nothing, skip, snooze, or block clicks until the break ends).
- **Compact and minimised.** Compact shows just the clock face. Minimise sends
  the clock into the system tray; the timer keeps running and breaks still pop
  up.
- **Touchpad gestures.** On a precision touchpad, pinch in over the clock to go
  normal → compact → minimised, and pinch out to come back. Let go early to
  cancel.
- **Tray icon.** Click to start or pause; right-click for the menu.
- **Settings.** Chimes, volume, mute, a flip sound, starting the next timer
  automatically after a break, reduced motion, launch on startup, and a page
  listing every gesture and shortcut. Light and dark follow your Windows
  theme.

## Install

### With the installer

1. Download the installer from the latest
   [release](https://github.com/jjiayyingtt/twenty/releases/latest):
   - `twenty_<version>_x64-setup.exe` (recommended), or
   - `twenty_<version>_x64_en-US.msi` (for managed / IT installs).
2. Run it and follow the steps. Windows SmartScreen may warn that the app is
   from an unknown publisher, because the installer isn't code-signed: choose
   **More info → Run anyway**.
3. The clock appears in the bottom-right corner of your screen, and a tray
   icon appears in the taskbar. The first time, a short introduction plays
   three clips of how it works (replay it from Settings → Introduction). It
   starts automatically when you sign in to Windows (you can turn this off in
   Settings).

**Requirements:** Windows 10 or 11 (64-bit). The app uses Microsoft Edge
WebView2, which comes with Windows 11; on Windows 10 the installer fetches it
if it's missing.

### Uninstall

Settings → Apps → Installed apps → **twenty** → Uninstall. Your settings are
kept in `%APPDATA%\com.twenty.eyecare\settings.json`; delete that folder too
for a clean removal.

## Quick start

1. **Click the ▶ key** (or the clock face) to start a focus block.
2. When it reaches zero, the **break popup** appears. Look at something far
   away until it finishes, or use Skip / Snooze.
3. The clock goes back to idle. Click it again for the next block.

Some useful controls:

| To                                 | Do this                                            |
| ---------------------------------- | -------------------------------------------------- |
| Start / pause                      | Click the clock face, or click the tray icon       |
| Change preset (while idle)         | Click or scroll the minutes key (e.g. **20m**)     |
| Reset a running block              | The middle key once started (↺); in compact mode, the menu |
| Open the menu                      | Right-click the clock, or the ⋯ key                |
| Compact / minimise                 | Menu → Compact / Minimise, or pinch in             |
| Bring back a minimised clock       | Right-click the tray icon → Show clock             |
| Settings                           | Menu → Settings                                    |

The full list is in **Settings → Gestures & shortcuts**.

## Build from source

### Prerequisites

- **Windows 10/11, 64-bit**
- **Microsoft C++ Build Tools**: Visual Studio Build Tools with the
  *Desktop development with C++* workload
- **Rust** (stable, 1.88 or newer) via [rustup](https://rustup.rs)
- **Node.js** 20.19+ or 22.12+
- **pnpm** (`npm install -g pnpm`)

See Tauri's [Windows prerequisites](https://v2.tauri.app/start/prerequisites/)
for details.

### Run in development

```sh
pnpm install
pnpm tauri dev
```

This starts the Vite dev server and the app; the frontend reloads on save and
the Rust side rebuilds on change. Debug builds also open a *Flip tuning*
window for adjusting the flip animation.

### Building the installer

Releases are built by GitHub (see [Releasing an update](#releasing-an-update)).
To build locally, the update signing key has to be available, since every
build also signs its update (PowerShell):

```powershell
$env:TAURI_SIGNING_PRIVATE_KEY = "$env:USERPROFILE\.tauri\twenty-updater.key"
$env:TAURI_SIGNING_PRIVATE_KEY_PASSWORD = Get-Content "$env:USERPROFILE\.tauri\twenty-updater.password.txt"
pnpm install
pnpm tauri build
```

The installers are written to:

```
src-tauri/target/release/bundle/nsis/twenty_<version>_x64-setup.exe
src-tauri/target/release/bundle/msi/twenty_<version>_x64_en-US.msi
```

The first build downloads the NSIS and WiX tools, so it takes a few minutes.

The app icon and the installer artwork (welcome-page sidebar, header,
banner) are drawn in `src-tauri/branding/art.html`. After changing it:

```sh
powershell -File src-tauri/branding/render.ps1    # PNG icon + installer BMPs
pnpm tauri icon src-tauri/branding/icon.png       # every icon size
```

### Releasing an update

twenty updates itself from this repo's GitHub releases: it checks a little
after launch and daily, and Settings → About → Updates checks on demand. When
there's a newer version, the menu and About offer **Update to vX**, which
downloads it, installs it and restarts. Updates are signed with the update
key, and the app only installs what that key signed.

To release:

1. Raise `version` (e.g. to `0.3.0`) in `src-tauri/tauri.conf.json`,
   `package.json` and `src-tauri/Cargo.toml`.
2. Add a `## 0.3.0 (date)` section at the top of [CHANGELOG.md](CHANGELOG.md)
   listing what changed, and commit.
3. Tag that commit to match and push it with the tag:

   ```sh
   git tag v0.3.0
   git push origin main v0.3.0
   ```

GitHub Actions (`.github/workflows/release.yml`) then builds the installers,
signs the update and publishes the release with `latest.json`, using that
CHANGELOG.md section as the release notes. Without the section, the build
stops before publishing anything.

The key lives outside the repo, in `%USERPROFILE%\.tauri\`
(`twenty-updater.key` and its password), and in the repo's secrets
`TAURI_SIGNING_PRIVATE_KEY` and `TAURI_SIGNING_PRIVATE_KEY_PASSWORD`. **Back
both files up:** without the key, installed copies can't be updated any more.

### Checks

```sh
pnpm exec vue-tsc --noEmit                    # frontend types
cd src-tauri
cargo test                                    # Rust unit tests
cargo clippy --all-targets -- -D warnings     # Rust lints
```

## Project layout

```
src/                   Vue 3 + TypeScript frontend (one entry, one view per window)
  windows/             Widget, Popup, Overlay (screen dim), Menu, Panel (settings), Tip, Intro
  components/          ClockHousing, BreakCard, FlipCard, Key, Dropdown, Options, GestureList
  composables/         useTimer, useDragMomentum, useWidgetMode, usePresetWind
  intro/               the introduction's clips and their motion
  styles/              tokens.css (colour + motion), material.css (the plastic look)
src-tauri/src/         Rust (Tauri 2)
  timer.rs             the timer state machine; ticks and events
  tray.rs              the tray icon
  pinch.rs             touchpad pinch over the clock (raw input)
  windows/             placing, showing and hiding each window
src-tauri/branding/    the icon and installer artwork, and how it's rendered
```

The timer runs in Rust; the windows are views that follow its events.
