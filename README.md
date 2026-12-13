<h1 align="center">
  <img src="docs/media/banner.jpg" alt="DBD Overlay Suite" width="100%">
</h1>

<p align="center">A native Windows companion for Dead by Daylight, written in Rust.</p>

<p align="center">
  <a href="https://github.com/locked72/DBDOverlayRust/releases/latest/download/DBDOverlaySuite-Portable.zip"><img src="docs/media/download.svg" alt="Download the latest Windows Portable ZIP" width="236" height="44"></a>
</p>

<p align="center">
  <img src="https://img.shields.io/badge/built_with-Rust-393d45?style=flat-square&amp;logo=rust" alt="Built with Rust">
  <img src="https://img.shields.io/badge/platform-Windows_x64-393d45?style=flat-square" alt="Windows x64">
  <a href="https://github.com/locked72/DBDOverlayRust/releases/latest"><img src="https://img.shields.io/github/v/release/locked72/DBDOverlayRust?style=flat-square&amp;color=9b303c" alt="Latest release"></a>
  <a href="https://github.com/locked72/DBDOverlayRust/releases"><img src="https://img.shields.io/github/downloads/locked72/DBDOverlayRust/total?style=flat-square&amp;color=393d45" alt="Total release downloads"></a>
</p>

<p align="center"><b>English</b> · <a href="README.ru.md">Русский</a> · <a href="https://github.com/locked72/DBDOverlayRust/releases/latest">Release notes</a> · <a href="https://github.com/locked72/DBDOverlayRust/issues">Issues</a></p>

## Overview

DBD Overlay Suite brings map callouts, teammate perks, chase timers and utilities into movable Windows overlays. It reads visible game UI with DXGI desktop capture or a GDI fallback, and uses Windows OCR for text-based features. The desktop interface offers Graphite and Liquid Glass themes.

### Screenshots

![DBD Overlay Suite 4.1.3 showing the AutoBloodWeb library in Liquid Glass](docs/media/application.jpg)

*AutoBloodWeb and the icon library in the Windows app, version 4.1.3.*

![Dead by Daylight gameplay with Wreckers’ Yard map callouts and the Pablo chase timer](docs/media/in-game.jpg)

*In-game capture of the Wreckers’ Yard callout map and Pablo chase history.*

## Features

| Module | What it does |
| --- | --- |
| Map callouts | Reads the match intro or Tab footer to show a map diagram. Supports manual selection, multiple map authors, cached diagrams, rotation and corner presets. |
| Teammate perks | Reads the visible perk diamonds on the Tab scoreboard and matches them to a bundled icon library. Places confirmed icons beside teammates’ portraits in a row or a compact diamond layout. |
| Pablo | Times your own survivor chases from the HUD or through manual controls. Shows up to three recent chases and, when detected, the time before and after the first hit. Can also display revealed Hex names. |
| 1v1 timer | Tracks both players’ rounds and scores. With automatic mode enabled, the armed timer can start on Ctrl or a mouse click in a match and stop when it detects the survivor going down. |
| Decisive Strike | Shows a configurable post-unhook countdown as a diamond or capsule. It tracks the potential window for the perk from HUD cues. |
| Winstreak and crosshair | Displays a portrait card with current streak, personal best and a manually entered world record. The crosshair has selectable shapes, size and color. |
| AutoBloodWeb | Uses screen recognition to follow character-specific purchase priorities. Includes center purchases, optional auto-prestige, a level limit, scanner preview and an emergency stop. |
| Overlay controls | Drag widgets in edit mode, adjust scale and opacity where available, remap hotkeys and optionally limit visibility to DBD. |

Pablo and the 1v1 timer share the timer overlay slot. Enabling either one disables the other.

## Install on Windows

1. Download the [latest Windows Portable ZIP](https://github.com/locked72/DBDOverlayRust/releases/latest/download/DBDOverlaySuite-Portable.zip).
2. Extract the entire archive to a writable folder and keep the `assets` directory beside `DBDOverlaySuite.exe`.
3. Run `DBDOverlaySuite.exe` and start Dead by Daylight. Use `run-admin.bat` when you need AutoBloodWeb clicks and DBD runs elevated.
4. Open **Настройки и бинды** (Settings and hotkeys). Match **Масштаб HUD в DBD** and **Масштаб UI в DBD** to the corresponding in-game values. Enable the modules you want from the sidebar.
5. Press **Ctrl+Shift+E** to drag widgets into position. Press it again to lock them.

For the built-in updater, open **Настройки и бинды → Обновления → Проверить обновления**. The app verifies the ZIP with SHA‑256 before applying it. Settings are stored in `%APPDATA%\DBDOverlaySuite` and stay there when the portable files are replaced.

### Requirements

- Windows 10 or 11, x64, with a working graphics driver. Borderless mode is the recommended starting point.
- Dead by Daylight running for live capture and automatic in-game features.
- A Windows OCR language pack for the language you use with text detection. The app shows available OCR languages in the map settings.
- Internet access for update checks or to fetch uncached map diagrams. Already cached diagrams can be used offline.

## Default hotkeys

| Module | Shortcuts |
| --- | --- |
| Overlay layout | <kbd>Ctrl</kbd>+<kbd>Shift</kbd>+<kbd>E</kbd> toggle drag mode |
| AutoBloodWeb | <kbd>F8</kbd> start/pause · <kbd>F9</kbd> emergency stop · <kbd>Ctrl</kbd>+<kbd>F10</kbd> scanner preview |
| Map | <kbd>Ctrl</kbd>+<kbd>H</kbd> show/hide · <kbd>Ctrl</kbd>+<kbd>R</kbd> rotate · <kbd>Ctrl</kbd>+<kbd>F8</kbd> read now · <kbd>Ctrl</kbd>+<kbd>F1</kbd> next author |
| Teammate perks | <kbd>Tab</kbd> open the in-game scoreboard to read perks · <kbd>Ctrl</kbd>+<kbd>F9</kbd> show/hide the widget |
| 1v1 timer | <kbd>F6</kbd> show/hide · <kbd>F5</kbd> start/stop · <kbd>Ctrl</kbd>+<kbd>F5</kbd> pause/resume · <kbd>F2</kbd> reset round · <kbd>F3</kbd> undo round · <kbd>F4</kbd> swap players · <kbd>F11</kbd> reset match |
| Decisive Strike | <kbd>Ctrl</kbd>+<kbd>F6</kbd> show/hide · <kbd>Alt</kbd>+<kbd>F6</kbd> demo/reset |
| Winstreak | <kbd>Ctrl</kbd>+<kbd>F7</kbd> show/hide · <kbd>Ctrl</kbd>+<kbd>Alt</kbd>+<kbd>↑</kbd> win · <kbd>Ctrl</kbd>+<kbd>Alt</kbd>+<kbd>↓</kbd> loss · <kbd>Ctrl</kbd>+<kbd>Alt</kbd>+<kbd>←</kbd> undo |
| Crosshair | <kbd>F10</kbd> show/hide |

Change global shortcuts in **Настройки и бинды**. Pablo’s manual controls are on the **Pablo** tab.

## FAQ

**What if the map intro is missed?**  
Open match details with Tab if Tab detection is enabled, or select the map in **Карта и коллауты**. **Ctrl+F8** reads the intro while the title is still visible.

**Why is a perk slot empty?**  
The icon may be obscured, unsupported or below the recognition threshold. Reopen Tab once the icons are visible and let the overlay read them again.

**Which file should I use from Releases?**  
For installation, use `DBDOverlaySuite-Portable.zip` in the release assets. GitHub’s automatically generated archives contain the files in the release tag.

## Known issues

- Automatic detection depends on the visible HUD, the OCR language pack, game UI scale and game updates. Map coverage also depends on which diagrams the selected authors provide.
- Some fullscreen configurations can hide layered Windows widgets. Try borderless mode if a widget is missing.
- Decisive Strike shows a potential countdown after an unhook. The Hex list tracks names revealed by visible notifications, with recognition depending on the notification text and language.
- The application UI is primarily Russian. This repository’s documentation is available in English and Russian.

## Feedback

[Report a bug or suggest a feature](https://github.com/locked72/DBDOverlayRust/issues). Include the overlay and game versions, Windows version, display mode, resolution, in-game HUD/UI scales and steps to reproduce. A cropped screenshot or short clip with account names hidden helps when reporting detection bugs.

## Credits and licensing

- [Azazel-no and AutoBloodWeb contributors](https://github.com/Azazel-no/AutoBloodWeb) for upstream Bloodweb and overlay work. [MIT license](https://github.com/Azazel-no/AutoBloodWeb/blob/main/LICENSE)
- [LucaFontanot and the map contributors](https://github.com/LucaFontanot/dbd-map-overlay), including Hens333, for callout diagrams and catalog data. [Apache-2.0 license](https://github.com/LucaFontanot/dbd-map-overlay/blob/master/LICENSE)
- [flexeykinDev and DBD Perk Randomizer contributors](https://github.com/flexeykinDev/dbd-perk-randomizer/tree/main/data) for bilingual game data.
- [Dead by Daylight Wiki contributors](https://deadbydaylight.wiki.gg/) for perk artwork references.

The repository currently has no project-wide license. Upstream licensing applies to its respective material. DBD Overlay Suite is an independent fan project. Dead by Daylight and its game artwork belong to their respective rights holders.

---
*Latest release: **v4.5.3** — developed with Google Antigravity (Gemini).*
