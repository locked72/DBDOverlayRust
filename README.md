<h1 align="center">
  <img src="docs/media/banner.jpg" alt="DBD Overlay Suite" width="100%">
</h1>

<p align="center">
  <b>A native Windows companion &amp; overlay suite for Dead by Daylight, written in Rust.</b><br>
  External pixel-based detection only — zero game injection, ~0% idle CPU, built-in RU &amp; EN interface.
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

### New Design (Beta) — v5.9.0

![DBD Overlay Suite v5.9.0 Quiet Graphite Beta theme, Feature Search Ctrl+K, and Quick Reset](docs/media/quiet-graphite-beta-en.jpg)

***Quiet Graphite** is an optional new monochrome design currently in **Beta** — switch anytime in **Settings & Keybinds → UI Theme** (**Google UI** remains the default).*

### Classic Desktop Application

| Auto Bloodweb & Priority Queue | Liquid Glass, Rollback & Settings |
| :---: | :---: |
| ![DBD Overlay Suite Auto Bloodweb and priority queue](docs/media/application.jpg) | ![DBD Overlay Suite Liquid Glass theme, version rollback, desktop shortcut, and settings](docs/media/liquid-glass-settings.jpg) |

| SWF Party Room Setup | First-Run Interactive Tutorial |
| :---: | :---: |
| ![DBD Overlay Suite SWF Party room setup](docs/media/swf-party.jpg) | ![DBD Overlay Suite interactive first-run tutorial](docs/media/tutorial-onboarding.jpg) |

### Smart Alignment Guides (HUD Editor & Move HUD)

![Magnetic alignment guides showing screen center, edge alignment, equal spacing, and pixel distances](docs/media/smart-guides-en.jpg)

*Figma/PowerPoint-style magnetic snapping to screen/game centers, neighboring overlay edges and centers, equal spacing gaps, taskbar bounds, and `16 px` safe margins. Hold **`Alt`** for free movement; zero overhead when not dragging.*

---

## Features

| Module | What it does |
| --- | --- |
| **UI Themes: Google UI, Liquid Glass & Quiet Graphite (Beta)** | Unified **Google Sans** typography (full Cyrillic & Latin) with Windows Light Theme contrast protection across dropdowns and search fields. Default theme is lightweight **Google UI**. **Liquid Glass** adds opt-in D3D11 + DirectComposition + Zero-Copy WGC optical glass (OFF by default). **Quiet Graphite (Beta)** offers a monochrome UI with frameless HUD overlays and idle-dim Pablo. Zero Electron/WebView2 runtime. |
| **Map Callouts** | Streamlined 2-column Picker & Live Preview workspace with creator dropdown, instant `0°/90°/180°/270°` rotation, and collapsible OCR/source fine-tuning. Auto-detects maps from match intro or Tab scoreboard via native WinRT `Windows.Media.Ocr` with automatic built-in offline RTen PaddleOCR RU+EN supplement (4K & 32:9 safe). Supports LucaFontanot & Hens333 catalogs, transparent cutout & local custom map folder, animated GIF/WebP/APNG multi-floor maps, offline cache, corner presets, and endgame auto-hide. |
| **Teammate Perks** | Reads perk diamonds from a quick `Tab` press, matches against the 180-perk bundled library, and pins icons beside each survivor portrait in a compact 2×2 diamond. Includes a **live 3-slot settings preview with an overlay visibility status indicator** (works without DBD running and explains why perks are shown or hidden), and survives occluded portraits, colorblind filters, stretched screens, and duplicate characters via HUD name matching. |
| **SWF Party** | Share a 6-character code for built-in end-to-end encrypted (E2EE) Cloud room sync of Map, **Interactive Map Pins** (instant-open semi-transparent tactical map on `Alt+M` that keeps DBD audio live and lets `Space` hit skill checks directly while blocking camera turns and accidental game clicks via scoped `WH_MOUSE_LL`, with 7 enlarged marker types, temporary or permanent-until-cleared pins, per-player colors & author labels, Toggle/Hold modes, optional auto-close & auto-clear-on-open, rotation/resolution-invariant sync, mini-map overlay pins, offline preview, and instant `Esc` close), revealed Hexes (including pre-map Hexes for late joiners), Teammate Perks, and live chase status with automatic late-load/reconnect catch-up (`SyncReq` + Lobby buffering), always-visible party mini-overlay, Guest Economy Mode (skips Map & idle Hex OCR while still tracking personal Hexes), and a lightweight collapsible **Diagnostics** panel (one-click disabled-overlay enable banner, manual resync, and privacy-sanitized report export). Also supports Direct TCP (LAN/VPN) and Custom WebSocket Relay (`wss://`). |
| **Pablo & Hex Tracker** | Auto-times survivor chases from HUD cues (including 1v1 slot-3 & bilateral Obsession bracket tracking, lifted-gamma ReShade / snow portrait resilience, or manual controls), filters accidental short drive-by chases (`< 5s` without contact) while keeping short chases with a hit, down, or grab, splits 1st-hit / down breakdown, keeps last 3 chases on-overlay plus a **persistent Match History** inside Pablo (date/time, detected map name, chase count, full per-chase list, total/average/longest chase, and before/after 1st-hit breakdown across restarts), and tracks 23 revealed Hex perks (including English NOED, Ruin, Face the Darkness & stacked endgame toasts via hybrid WinRT + Built-in RU/EN OCR) across 15 DBD languages with 4 font styles. |
| **1v1 Timer** | Tracks two players' rounds & scores with 28 accent swatches, auto-arming in matches, start on `Ctrl` / `LMB`, auto-stop on survivor down/carry/hook, and lobby protection (including 21:9/32:9 ultrawide). |
| **Decisive Strike (60s)** | Clean post-unhook countdown in radial **Perk Diamond** or **Capsules** style (appears only after unhook, with no pre-unhook label or glow). Automatically stops when DS triggers, survivor is dropped/saved, and locks out the second hook once spent. |
| **Winstreak & Crosshair** | **Classic** and **Solo Q** streak card styles with separate persistent Killer & Survivor profiles, Standard / All-Killers / Copycat modes with 45-Killer World Records, bundled Classic & Competitive (39 portraits) packs, PB/WR & W/L%, plus a pixel-exact centered crosshair (6 shapes, hold mode, preset codes, outline, center dot, custom RGBA color). |
| **Auto Bloodweb** | Visual scanner for 1,073 Killer & Survivor items/addons/offerings, drag-and-drop priority queue, weighted Dijkstra routing, center auto-buy, level-50 Auto-Prestige, level limit, scanner overlay, built-in UAC hint with 1-click **Relaunch as Admin** when DBD runs elevated, and `F9` / mouse-move emergency stop. |
| **Profiles, Search, Auto-Calibration & Smart Guides** | Instant presets (**Public Surv / Public Killer / 1v1**), read-only **Auto-Calibration from DBD `GameUserSettings.ini`** (Steam / EGS / Game Pass, automatic on first launch + 1-click **Sync from DBD**), topbar **Feature Search (`Ctrl+K`)** with **RU↔EN keyboard-layout awareness** & **live keybind search** (`F6`, `Ctrl+F5`, `Mouse4`), **keybind conflict warnings** with **Save Anyway**, **Quick Reset Positions (`↺`)** with warning and **1-click full-layout Undo**, **HUD Editor** & **Move HUD** (`Ctrl+Shift+E`) with magnetic alignment guides (`Alt` disables snap) and **`Ctrl+Z` widget-move undo**, **per-setting `↺` reset buttons** (with default-value tooltips), **double-click exact numeric input** on sliders (`Enter`/`Escape`), **last-tab persistence** across restarts, 6-step first-run tutorial, adaptive **Interface Scale** (`Auto / 90%–150%` for 2K/4K), toggleable **Show Recommendations** labels, 3-way OBS capture compatibility, and full **RU / EN** UI. |
| **Stability, Diagnostics, Viewport & Rollback** | **0 Hz** settings UI when idle or behind DBD (`~0%` CPU when DBD is closed), unified single-HWND DirectComposition compositor with multi-level auto-recovery, automatic off-screen widget recovery after resolution changes or monitor disconnects (preserving visible widgets and clamping only lost ones), built-in **Diagnostics & Auto-Repair** (Windows FSO check & 1-click DBD repair, Tab/HUD/DXGI capture & zero-layer root-cause detection, 6s **Test Overlay**, session **Compatibility Mode**, and privacy-safe support report export), DXGI Desktop Duplication + GDI fallback, **Game Resolution & Viewport** (`Auto / 16:9 Bars / Native Full / Stretched / Custom`) for 4:3/5:4/16:10/HDR/ReShade, auto-updating Desktop shortcut, and SHA-256 auto-updater with 2-step **Roll Back** (`>= v4.6.0`). |

> Pablo and the 1v1 timer share the top chase timer slot; enabling one automatically pauses/disables the other.

---

## Install on Windows

### Option 1: Portable Release (Recommended)

1. Download [**DBDOverlaySuite-Portable.zip**](https://github.com/locked72/DBDOverlayRust/releases/latest/download/DBDOverlaySuite-Portable.zip) from the [latest release](https://github.com/locked72/DBDOverlayRust/releases/latest).
2. Right-click the ZIP → **Extract All…** into a writable folder (keep the `assets` folder right next to `DBDOverlaySuite.exe`).
3. Run **`DBDOverlaySuite.exe`**. *(On first launch, DBD HUD/UI scales auto-calibrate read-only from `GameUserSettings.ini`. If DBD runs elevated and Auto Bloodweb needs admin clicks, click the built-in **Relaunch as Admin** button right inside Auto Bloodweb.)*
4. Open **Settings & Binds** (`Настройки и бинды`):
   - Pick your interface language (**English** / **Русский**), theme (**Google UI**, **Liquid Glass**, or **Quiet Graphite (Beta)**), and optional **Interface Scale** (**Auto** by default for 2K/4K, or manual `90%–150%`).
   - Click **Auto-Calibrate from DBD → Sync from DBD** anytime after changing in-game **HUD/UI Scale** (`70%–105%`), or adjust the sliders manually.
   - Optionally click **Create Shortcut** to add an auto-updating Desktop shortcut, toggle **Show Recommendations**, or click **Overlay Tutorial → Start Tutorial** to replay the guided tour anytime.
5. Click **HUD Editor** (or press **`Ctrl+Shift+E`** for **Move HUD**) to drag overlays with magnetic alignment guides (hold **`Alt`** for free movement), then click **Done** to lock.

#### Built-in Auto-Updater & Version Rollback
Open **Settings & Binds → Updates → Check for Updates** (or accept the startup prompt) to update, or click **Roll Back** → **Roll Back & Restart** to switch back to the immediately preceding compatible GitHub release (`>= v4.6.0`). The app streams the ZIP to disk, verifies its SHA-256 digest via Windows `BCrypt`, replaces files safely with automatic recovery on error, and preserves all settings in `%APPDATA%\DBDOverlaySuite`.

### Option 2: Build from Source

Requirements: **Rust (stable, `x86_64-pc-windows-msvc` recommended)** on Windows 10/11 x64. *(Building with `x86_64-pc-windows-gnu` requires `ld.lld` and `llvm-dlltool` on `PATH`.)*

```powershell
git clone https://github.com/locked72/DBDOverlayRust.git
cd DBDOverlayRust
powershell -NoProfile -ExecutionPolicy Bypass -File .\build.ps1
```

This builds the optimized release binary `DBDOverlaySuite.exe` and packages `dist\DBDOverlaySuite-Portable.zip` (pass `-Offline` if building from an existing local Cargo cache).

### System Requirements

- **Windows 10 (1903+) or Windows 11, x64** with a Direct3D 11 graphics driver (**Windows 10 2004+** required for OBS capture exclusion `WDA_EXCLUDEFROMCAPTURE`).
- **Fullscreen (Exclusive)** (DX12 with Windows Fullscreen Optimizations) and **Borderless Windowed** modes in Dead by Daylight are supported.
- **OCR:** Native Windows OCR language pack is recommended for maximum speed and required for non-RU/EN game languages; for **RU/EN**, a built-in offline RTen PaddleOCR fallback (`~9.8 MB`, no admin required) is downloaded automatically if Windows OCR is missing.
- **Internet:** Used only for update/rollback checks, map index refreshes and uncached map schemes, optional built-in SWF Cloud E2EE rooms, and one-time built-in OCR model download (cached maps and local features work offline).

---

## Default Hotkeys

| Module | Default Shortcuts |
| --- | --- |
| **Feature Search** | <kbd>Ctrl</kbd>+<kbd>K</kbd> quick search across modules and settings |
| **Mode Profiles** | <kbd>Ctrl</kbd>+<kbd>Shift</kbd>+<kbd>P</kbd> cycle profile (active in DBD) |
| **Move HUD** | <kbd>Ctrl</kbd>+<kbd>Shift</kbd>+<kbd>E</kbd> unlock / lock overlay dragging |
| **Auto Bloodweb** | <kbd>F8</kbd> start/pause · <kbd>F9</kbd> emergency stop · <kbd>Ctrl</kbd>+<kbd>F10</kbd> scanner overlay |
| **Map Callouts** | <kbd>Ctrl</kbd>+<kbd>H</kbd> show/hide · <kbd>Ctrl</kbd>+<kbd>R</kbd> rotate · <kbd>Ctrl</kbd>+<kbd>F8</kbd> read now · <kbd>Ctrl</kbd>+<kbd>F1</kbd> next creator |
| **SWF Map Pins** | <kbd>Alt</kbd>+<kbd>M</kbd> open/close tactical map (Toggle or Hold; keeps DBD audio live & passes <kbd>Space</kbd> skill checks to game) · <kbd>1</kbd>–<kbd>7</kbd> / wheel pick type · <kbd>LMB</kbd> place · <kbd>RMB</kbd> delete own · <kbd>Esc</kbd> instant close |
| **Teammate Perks** | <kbd>Tab</kbd> read in-game scoreboard (fixed) · <kbd>Ctrl</kbd>+<kbd>F9</kbd> show/hide |
| **1v1 Timer** | <kbd>F6</kbd> show/hide · <kbd>F5</kbd> start/stop · <kbd>Ctrl</kbd>+<kbd>F5</kbd> pause · <kbd>F2</kbd> reset round · <kbd>F3</kbd> undo · <kbd>F4</kbd> swap · <kbd>F11</kbd> reset match |
| **Decisive Strike** | <kbd>Ctrl</kbd>+<kbd>F6</kbd> show/hide · <kbd>Alt</kbd>+<kbd>F6</kbd> demo/reset |
| **Winstreak** | <kbd>Ctrl</kbd>+<kbd>F7</kbd> show/hide · <kbd>Ctrl</kbd>+<kbd>Alt</kbd>+<kbd>↑</kbd> win · <kbd>Ctrl</kbd>+<kbd>Alt</kbd>+<kbd>↓</kbd> loss · <kbd>Ctrl</kbd>+<kbd>Alt</kbd>+<kbd>←</kbd> undo |
| **Crosshair** | <kbd>F10</kbd> show/hide |

All hotkeys except `Tab` (tied to Dead by Daylight's in-game scoreboard) can be rebound in **Settings & Binds**.

---

## Custom Competitive Portraits

Open **Streak & Crosshair → Card Style → Classic** (or **Solo Q**) and switch **Portrait Pack** to **Competitive** (39 portraits are already bundled in `assets/portrait-packs/competitive/`).
To replace the bundled pack with your own custom portraits, copy `assets/portrait-packs/competitive/manifest.json` (`schema_version: 1`) and your transparent PNG/WebP files into `portrait-packs/competitive` next to `DBDOverlaySuite.exe` (preserved across Portable updates), then click **Reload Pack**.

---

## FAQ

**Is this safe with Easy Anti-Cheat (EAC)?**  
DBD Overlay Suite never injects DLLs, hooks game APIs, or reads game memory. It only captures visible desktop pixels (standard Windows DXGI/WGC APIs), renders separate topmost Windows overlays, and (when you explicitly run Auto Bloodweb) sends standard Windows mouse input (`SendInput`).

**What if the map intro is missed?**  
Press **Tab** in-game (if Tab detection is enabled), press **Ctrl+F8** while the map name is visible, or pick the map manually in **Map & Callouts**.

**Why is a perk slot empty or text not detected?**  
Click **Auto-Calibrate from DBD → Sync from DBD** in **Settings & Binds** (or verify **DBD HUD Scale**, **DBD UI Scale**, and **Game Resolution & Viewport** (`Auto / 16:9 Bars / Stretched / Custom`) match your game setup), and confirm that either a Windows OCR language pack or the built-in RU/EN OCR model is available.

**Why is the overlay not visible in-game?**  
Open **Settings & Binds → Diagnostics & Auto-Repair**. Click **Test Overlay (6s)** and switch to DBD, check the Windows **Fullscreen Optimizations (FSO)** status with 1-click repair, try **Move Into Game Window** / **Compatibility Mode**, or click **Copy Report** to share a privacy-safe diagnostic summary.

---

## Credits & Licensing

- [Azazel-no & AutoBloodWeb contributors](https://github.com/Azazel-no/AutoBloodWeb) — upstream Bloodweb & overlay algorithms ([MIT License](https://github.com/Azazel-no/AutoBloodWeb/blob/main/LICENSE)).
- [LucaFontanot & map contributors](https://github.com/LucaFontanot/dbd-map-overlay) — map callout diagrams & catalog ([Apache-2.0 License](https://github.com/LucaFontanot/dbd-map-overlay/blob/main/LICENSE)).
- [Hens333](https://hens333.com/callouts) — competitive map callout diagrams.
- [PaddleOCR](https://github.com/PaddlePaddle/PaddleOCR) & [RTen](https://github.com/robertknight/rten) — offline neural OCR models (`monkt/paddleocr-onnx`, Apache-2.0) and pure-Rust inference runtime.
- [flexeykinDev & DBD Perk Randomizer contributors](https://github.com/flexeykinDev/dbd-perk-randomizer/tree/main/data) — bilingual RU/EN item & perk data.
- [Dead by Daylight Wiki contributors](https://deadbydaylight.wiki.gg/) — perk artwork references.

DBD Overlay Suite is an independent fan project. Dead by Daylight and all game assets belong to Behaviour Interactive Inc.

---
*Latest release: **v5.7.3** — built in Rust with Google Antigravity (Gemini).*
