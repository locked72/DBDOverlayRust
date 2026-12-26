<h1 align="center">
  <img src="docs/media/banner.jpg" alt="DBD Overlay Suite" width="100%">
</h1>

<p align="center">
  <b>A native Windows companion &amp; GPU Liquid Glass overlay suite for Dead by Daylight, written in Rust.</b><br>
  External pixel-based detection only — zero game injection, 0% idle CPU, built-in RU &amp; EN interface.
</p>

<p align="center">
  <a href="https://github.com/locked72/DBDOverlayRust/releases/latest/download/DBDOverlaySuite-Portable.zip"><img src="docs/media/download.svg" alt="Download the latest Windows Portable ZIP" width="236" height="44"></a>
</p>

<p align="center">
  <img src="https://img.shields.io/badge/built_with-Rust-393d45?style=flat-square&amp;logo=rust" alt="Built with Rust">
  <img src="https://img.shields.io/badge/GPU-D3D11_%2B_DirectComposition-393d45?style=flat-square" alt="D3D11 + DirectComposition">
  <img src="https://img.shields.io/badge/platform-Windows_10%2F11_x64-393d45?style=flat-square" alt="Windows x64">
  <a href="https://github.com/locked72/DBDOverlayRust/releases/latest"><img src="https://img.shields.io/github/v/release/locked72/DBDOverlayRust?style=flat-square&amp;color=9b303c" alt="Latest release"></a>
  <a href="https://github.com/locked72/DBDOverlayRust/releases"><img src="https://img.shields.io/github/downloads/locked72/DBDOverlayRust/total?style=flat-square&amp;color=393d45" alt="Total release downloads"></a>
</p>

<p align="center"><b>English</b> · <a href="README.ru.md">Русский</a> · <a href="https://github.com/locked72/DBDOverlayRust/releases/latest">Release notes</a> · <a href="https://github.com/locked72/DBDOverlayRust/issues">Issues</a></p>

---

## Showcase

### Live Native GPU Liquid Glass in Dead by Daylight

![Live GPU Liquid Glass refraction and map callouts in Dead by Daylight](docs/media/liquid-glass-ingame.gif)

*Real-time D3D11 + DirectComposition + Zero-Copy WGC Liquid Glass refraction over Dead by Daylight (tracks VBlank up to 165 Hz at GPU priority `-1` with no added game input lag).*

### In-Game HUD (Map Callouts · Liquid Glass Pablo · Teammate Perks)

![Dead by Daylight match showing Disturbed Ward callouts, Liquid Glass Pablo timer, and Teammate Perks](docs/media/in-game.jpg)

*Full match HUD: Disturbed Ward callout diagram, Liquid Glass chase timer, and compact 2×2 teammate perks beside survivor portraits.*

### Desktop Application (v5.0.0)

| AutoBloodWeb & Priority Queue | Liquid Glass, Rollback & Settings |
| :---: | :---: |
| ![DBD Overlay Suite v5.0.0 AutoBloodWeb and priority queue](docs/media/application.jpg) | ![DBD Overlay Suite v5.0.0 Liquid Glass theme, version rollback, desktop shortcut, and settings](docs/media/liquid-glass-settings.jpg) |

| SWF Party (E2EE Live Sync) | First-Run Interactive Tutorial |
| :---: | :---: |
| ![DBD Overlay Suite v5.0.0 SWF Party E2EE room sync](docs/media/swf-party.jpg) | ![DBD Overlay Suite v5.0.0 interactive first-run tutorial](docs/media/tutorial-onboarding.jpg) |

---

## Features

| Module | What it does |
| --- | --- |
| **Native GPU Liquid Glass** | Built-in Rust Direct3D 11 + DirectComposition + Zero-Copy WGC optical refraction & Dual-Kawase blur across all widgets (1v1, Pablo, Winstreak, Hex, DS, Map, Teammate Perks, SWF) with customizable blur, IOR, bevel, and highlight sliders. Zero Electron/WebView2 runtime. |
| **Map Callouts** | Auto-detects maps from match intro or Tab scoreboard via native WinRT `Windows.Media.Ocr` with local neural OCR fallback (4K & 32:9 safe). Supports LucaFontanot & Hens333 catalogs, animated multi-floor GIF maps, offline cache, `0°/90°/180°/270°` rotation, and corner presets. |
| **Teammate Perks** | Reads perk diamonds from a quick Tab press, matches against the bundled icon library, and pins icons beside each survivor portrait (row or compact 2×2 diamond). Survives occluded portraits, colorblind/stretched screens, and duplicate characters via HUD name matching. |
| **SWF Party (E2EE)** | Share a 6-character room code for end-to-end encrypted real-time sync of Map, revealed Hexes, Teammate Perks, and live chase status with a compact party mini-overlay and zero-OCR Guest Economy Mode. |
| **Pablo & Hex Tracker** | Auto-times survivor chases from HUD cues (or manual controls), splits 1st-hit / down breakdown, keeps last 3 chases, and tracks revealed Hex perk notifications in multiple languages with 4 font styles. |
| **1v1 Timer** | Tracks two players' rounds & scores with auto-arming in matches, start on `Ctrl` / `LMB`, auto-stop on survivor down/carry/hook, and lobby protection (including 21:9/32:9 ultrawide). |
| **Decisive Strike (60s)** | Post-unhook countdown in radial perk diamond or pill style. Automatically stops when DS triggers, survivor is dropped/saved, and locks out the second hook once spent. |
| **Winstreak & Crosshair** | Portrait streak cards (Classic & Competitive portrait packs, PB/WR, session W/L%) plus a pixel-exact centered crosshair (6 shapes, outline, center dot, unmultiplied RGBA color). |
| **AutoBloodWeb** | Visual scanner for 1,073 Killer & Survivor items/addons/offerings, drag-and-drop priority queue, weighted Dijkstra routing, center auto-buy, level-50 Auto-Prestige, level limit, scanner preview, and `F9` / mouse-move emergency stop. |
| **Profiles, HUD Editor & Smart Guides** | Instant presets (**Pub Surv / Pub Killer / 1v1**), **HUD Editor** & **Move HUD** (`Ctrl+Shift+E`) with Figma/PowerPoint-style magnetic alignment guides (`Alt` disables snap), interactive 6-step first-run tutorial, toggleable automation recommendations, OBS hide (`WDA_EXCLUDEFROMCAPTURE`), and full **RU / EN** UI. |
| **Performance, Rollback & Shortcut** | **0% CPU** when idle or behind DBD, unified single-HWND DirectComposition compositor, hardware DXGI Desktop Duplication with GDI fallback, auto-updating Desktop shortcut, and SHA-256 auto-updater with one-click **Roll Back** to previous releases. |

> Pablo and the 1v1 timer share the top chase timer slot; enabling one automatically pauses/disables the other.

---

## Install on Windows

### Option 1: Portable Release (Recommended)

1. Download [**DBDOverlaySuite-Portable.zip**](https://github.com/locked72/DBDOverlayRust/releases/latest/download/DBDOverlaySuite-Portable.zip) from the [latest release](https://github.com/locked72/DBDOverlayRust/releases/latest).
2. Right-click the ZIP → **Extract All…** into a writable folder (keep the `assets` folder right next to `DBDOverlaySuite.exe`).
3. Run **`DBDOverlaySuite.exe`** (or **`run-admin.bat`** if Dead by Daylight runs elevated and you need AutoBloodWeb mouse clicks).
4. Open **Settings & Binds** (`Настройки и бинды`):
   - Pick your interface language (**English** / **Русский**) and theme (**Google UI** or **Liquid Glass**).
   - Match **DBD HUD Scale** and **DBD UI Scale** to your in-game values (70%–100%).
   - Optionally click **Create Shortcut** to add an auto-updating Desktop shortcut, or replay **Overlay Tutorial** anytime.
5. Click **HUD Editor** (or press **`Ctrl+Shift+E`** for **Move HUD**) to drag overlays with magnetic alignment guides (hold **`Alt`** for free movement), then click **Done** to lock.

#### Built-in Auto-Updater & Version Rollback
Open **Settings & Binds → Updates → Check for Updates** (or accept the startup prompt) to update, or click **Roll Back** to switch back to the previous stable GitHub release. The app streams the ZIP to disk, verifies its SHA-256 digest via Windows `BCrypt`, replaces files safely with automatic recovery on error, and preserves all settings in `%APPDATA%\DBDOverlaySuite`.

### Option 2: Build from Source

Requirements: **Rust (stable, `x86_64-pc-windows-gnu` or `x86_64-pc-windows-msvc`)** on Windows 10/11 x64.

```powershell
git clone https://github.com/locked72/DBDOverlayRust.git
cd DBDOverlayRust
powershell -NoProfile -ExecutionPolicy Bypass -File .\build.ps1
```

This builds the optimized release binary `DBDOverlaySuite.exe` and packages `dist\DBDOverlaySuite-Portable.zip`.

### System Requirements

- **Windows 10 (1903+) or Windows 11, x64** with a Direct3D 11 graphics driver.
- **Borderless Windowed** mode in Dead by Daylight is recommended (DX12 Fullscreen with Fullscreen Optimizations is also supported).
- **Windows OCR language pack** installed for your DBD game language (e.g. English / Russian) for map & hex text detection.
- Internet connection only for update checks and downloading uncached map schemes (cached maps work offline).

---

## Default Hotkeys

| Module | Default Shortcuts |
| --- | --- |
| **Mode Profiles** | <kbd>Ctrl</kbd>+<kbd>Shift</kbd>+<kbd>P</kbd> cycle profile (active in DBD) |
| **Overlay Layout** | <kbd>Ctrl</kbd>+<kbd>Shift</kbd>+<kbd>E</kbd> toggle drag / edit mode |
| **AutoBloodWeb** | <kbd>F8</kbd> start/pause · <kbd>F9</kbd> emergency stop · <kbd>Ctrl</kbd>+<kbd>F10</kbd> scanner preview |
| **Map Callouts** | <kbd>Ctrl</kbd>+<kbd>H</kbd> show/hide · <kbd>Ctrl</kbd>+<kbd>R</kbd> rotate · <kbd>Ctrl</kbd>+<kbd>F8</kbd> read now · <kbd>Ctrl</kbd>+<kbd>F1</kbd> next author |
| **Teammate Perks** | <kbd>Tab</kbd> read in-game scoreboard · <kbd>Ctrl</kbd>+<kbd>F9</kbd> show/hide |
| **1v1 Timer** | <kbd>F6</kbd> show/hide · <kbd>F5</kbd> start/stop · <kbd>Ctrl</kbd>+<kbd>F5</kbd> pause · <kbd>F2</kbd> reset round · <kbd>F3</kbd> undo · <kbd>F4</kbd> swap · <kbd>F11</kbd> reset match |
| **Decisive Strike** | <kbd>Ctrl</kbd>+<kbd>F6</kbd> show/hide · <kbd>Alt</kbd>+<kbd>F6</kbd> demo/reset |
| **Winstreak** | <kbd>Ctrl</kbd>+<kbd>F7</kbd> show/hide · <kbd>Ctrl</kbd>+<kbd>Alt</kbd>+<kbd>↑</kbd> win · <kbd>Ctrl</kbd>+<kbd>Alt</kbd>+<kbd>↓</kbd> loss · <kbd>Ctrl</kbd>+<kbd>Alt</kbd>+<kbd>←</kbd> undo |
| **Crosshair** | <kbd>F10</kbd> show/hide |

All hotkeys can be rebound in **Settings & Binds**.

---

## Custom Competitive Portraits

Open **Winstreak & Crosshair → Card Theme → Classic (Portrait)** and switch **Portrait Pack** to **Competitive**.
To add your own custom portraits, place transparent PNG/WebP files and a `manifest.json` in `portrait-packs/competitive` next to `DBDOverlaySuite.exe` (preserved across Portable updates), then click **Reload pack**.

---

## FAQ

**Is this safe with Easy Anti-Cheat (EAC)?**  
DBD Overlay Suite never injects DLLs, hooks game APIs, or reads game memory. It only captures visible desktop pixels (standard Windows DXGI/WGC APIs) and renders separate topmost Windows overlays.

**What if the map intro is missed?**  
Press **Tab** in-game (if Tab detection is enabled), press **Ctrl+F8** while the map name is visible, or pick the map manually in **Map & Callouts**.

**Why is a perk slot empty or text not detected?**  
Verify that **DBD HUD Scale** and **DBD UI Scale** match your in-game settings and that a Windows OCR language pack for your game language is installed.

---

## Credits & Licensing

- [Azazel-no & AutoBloodWeb contributors](https://github.com/Azazel-no/AutoBloodWeb) — upstream Bloodweb & overlay algorithms ([MIT License](https://github.com/Azazel-no/AutoBloodWeb/blob/main/LICENSE)).
- [LucaFontanot & map contributors](https://github.com/LucaFontanot/dbd-map-overlay) + **Hens333** — map callout diagrams & catalog ([Apache-2.0 License](https://github.com/LucaFontanot/dbd-map-overlay/blob/main/LICENSE)).
- [flexeykinDev & DBD Perk Randomizer contributors](https://github.com/flexeykinDev/dbd-perk-randomizer/tree/main/data) — bilingual RU/EN item & perk data.
- [Dead by Daylight Wiki contributors](https://deadbydaylight.wiki.gg/) — perk artwork references.

DBD Overlay Suite is an independent fan project. Dead by Daylight and all game assets belong to Behaviour Interactive Inc.

---
*Latest release: **v5.0.0** — built in Rust with Google Antigravity (Gemini).*
