# DBDOverlaySuite Architecture Map

Quick reference for navigating, debugging, and extending the Rust Windows overlay suite (`DBDOverlaySuite`, crate `dbd-overlay-rs`).

---

## 1. Entrypoints & Runtime Layout

- **Binary entrypoint**: `src/main.rs`
  - Runs self-update helper (`src/updater.rs`) if launched with updater args.
  - Enforces single instance via Win32 named mutex `Local\DBDOverlaySuite_SingleInstance_v4`.
  - Sets `DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2`, installs panic logging to `%APPDATA%\DBDOverlaySuite\launch_debug.log` (256 KB ring truncation), resolves `assets/` root, and starts `eframe::run_native` with `ui::DbdSuiteApp`.
- **Live user settings**: `%APPDATA%\DBDOverlaySuite\settings.json` (plus `data/app.ron` for `eframe` window persistence). Never overwrite user settings in tests; use `build.ps1 -Test` or isolate `APPDATA` to a temp directory.
- **Build & packaging** — `build.ps1` runs `cargo build --release --locked --offline`, copies `DBDOverlaySuite.exe` and creates `dist/DBDOverlaySuite-Portable.zip` with both Graphite and Liquid Glass built in. The auto-updater uses this archive and enforces a 128 MiB limit. `build.ps1 -Test` runs the tests with an isolated `DBD_OVERLAY_TEST_APPDATA` directory.

---

## 2. Threading & Data Flow

```text
+-----------------------------------------------------------------------------+
| Main Thread (eframe / egui Control Window)                                  |
|  src/ui/app_shell.rs -> src/ui/pages/* + src/ui_kit/* + src/ui_lens_gl.rs   |
|  Reads/writes Arc<RwLock<SharedRuntime>> (src/ui/runtime.rs)                |
+-------------------------------+---------------------------------------------+
                                | shared state + channel triggers
                                v
+-----------------------------------------------------------------------------+
| Engine Thread (~16 ms tick: src/ui/engine/mod.rs -> EngineState)            |
|  1. input.rs      Global hotkeys, Edit-Mode drag/zoom, 1v1 auto-start input |
|  2. bg_workers.rs Polls results from Hex / Bloodweb Preview workers         |
|  3. hud.rs        DXGI/GDI capture, HUD/DS/Pablo/1v1 scans, Tab probing     |
|  4. ocr_hex.rs    Endgame/Lobby/Map OCR triggers, Hex scan dispatch         |
|  5. push.rs       Renders dirty overlays -> OverlayHost / OpticalHost       |
+---+------------------+------------------+------------------+----------------+
    |                  |                  |                  |
    v                  v                  v                  v
+----------+   +--------------+   +---------------+   +----------------------+
| OcrWorker|   | TabWorker    |   | Bloodweb      |   | Overlay Threads      |
| workers/ |   | workers/     |   | Controller    |   | - src/overlay/host.rs|
| ocr_     |   | tab_worker.rs|   | bloodweb/     |   |   Win32 layered RGBA |
| worker.rs|   | Tab perks +  |   | controller/   |   | - src/optical_host.rs|
| Map/End/ |   | Tab map OCR  |   | worker.rs     |   |   + optical_native/  |
| Lobby OCR|   | (WinOcr)     |   | AutoBloodWeb  |   |   D3D11 + DComp + WGC|
+----------+   +--------------+   +---------------+   +----------------------+
    + HexWorker & BwPreviewWorker (bounded background channels in bg_workers.rs)
```

- **Shared lock**: `Arc<RwLock<SharedRuntime>>` (`src/ui/runtime.rs`) accessed via poison-safe `.read_or_recover()` / `.write_or_recover()` from `src/sync_util.rs`.
- **Golden latency rule**: Never run OCR, HTTP downloads, disk I/O, or full-frame scans while holding the `SharedRuntime` write lock. Snapshot job parameters, drop the lock, do work on a worker thread, then re-lock and verify generation/epoch before committing.

---

## 3. Module Map

### Layer 1 — Core Runtime, Config & Utilities
| Path | Responsibility |
| --- | --- |
| `src/main.rs` | Process startup, single-instance mutex, DPI awareness, launch log, `eframe` launch. |
| `src/config/mod.rs` | `Config`, `OverlaySlot`, `Hotkeys`, `UiTheme`, `UiLang`, serde defaults & atomic JSON load/save (`settings.json`). |
| `src/config/profiles.rs` | `ModeProfile`, `ModeProfileSnapshot`, `ProfileHotkeys`, Killer/Survivor/1v1 profile switching & migration. |
| `src/config/tests.rs` | Config serialization, legacy migration, and mode-profile isolation tests. |
| `src/match_state.rs` | Unified `MatchState` lifecycle FSM (`match_epoch`, `in_match_since`, `confirmed_lobby`, `hud_visible`, `hidden_by_endgame_at`, `endgame_rearm_at`, `pablo_clear_at`). |
| `src/sync_util.rs` | `RwLockExt` (`read_or_recover`, `write_or_recover`) and `MutexExt` poison recovery helpers. |
| `src/cv_util.rs` | Shared DBD HUD coordinate math (`HUD_PORTRAIT_X`, `HUD_PORTRAIT_Y`, `hud_y_px`) for 70-100% HUD scale. |
| `src/diag_log.rs` | Structured optional diagnostics ring logger (`PabloDiagSample`, `TabOutcome`, `MatchDiagEvent`). |
| `src/i18n.rs` | RU/EN UI translation lookup tables (`tr`). |
| `src/updater.rs` | GitHub Releases version check, ZIP download, self-update staging helper & interrupted-update recovery. |
| `src/qa_tests.rs` | End-to-end integration/QA test suite across Bloodweb, DS, Map, Hex, Teammate Perks, and UI. |

### Layer 2 — Screen Capture, Input & Vision
| Path | Responsibility |
| --- | --- |
| `src/capture/mod.rs` | Public facade re-exporting capture types and window helpers. |
| `src/capture/frame.rs` | `Frame` (BGRA pixel buffer), cropping, pixel sampling, row access, ROI helpers. |
| `src/capture/window.rs` | `GameWindow`, DBD window discovery (`DeadByDaylight`), foreground check, DPI/client rect helpers. |
| `src/capture/dxgi.rs` | `ScreenCapturer` — DXGI Desktop Duplication with WGC/GDI fallback, ROI caching, Alt-Tab recovery. |
| `src/capture/tests.rs` | Capture coordinate, crop, and frame conversion unit tests. |
| `src/vision/mod.rs` | Public facade for computer vision & OCR utilities. |
| `src/vision/image_ops.rs` | `GrayImage`, `NccTemplate`, `match_template_ncc`, `resize_bgra`, HSV/Lab color space transforms. |
| `src/vision/ocr.rs` | `WinOcr` — Windows Media OCR (`Windows.Media.Ocr`) wrapper, language selection, preprocessing. |
| `src/vision/tests.rs` | Template matching and color transform unit tests. |
| `src/input.rs` | Global Win32 key/mouse polling, hotkey chord parser/formatter, `SendInput` cursor/click synthesis. |
| `src/win_gdi.rs` | Safe RAII wrappers for Win32 `HDC`, `HBITMAP`, and `HRGN` handles. |
| `src/desktop_wallpaper.rs` | Wallpaper snapshot loader for the main window's Liquid Glass preview backdrop. |
| `src/perk_artwork.rs` | Embedded teammate perk atlas (`assets/ui/teammate-perks.png` + `assets/data/teammate_perks.json`) & descriptor matching. |
| `src/portrait_assets.rs` | Survivor portrait catalog loader for DS / overlay rendering. |
| `src/portrait_framing.rs` | Portrait crop framing & circular alpha masking. |

### Layer 3 — Gameplay Detectors & Feature Engines
| Path | Responsibility |
| --- | --- |
| **AutoBloodWeb** | |
| `src/bloodweb/mod.rs` | Module facade & shared public types (`BwNode`, `BwNodeState`, `BwScan`, `BwPriority`, `BwStats`). |
| `src/bloodweb/catalog.rs` | Wiki icon catalog loader, RU/EN item search, RGB/HSV/gradient icon classifier. |
| `src/bloodweb/heuristics.rs` | Node ring geometry, state classification (`Available`/`Locked`/`Purchased`/`Entity`/`Center`), DBD 10.3.0 outlined-web ring-2 bridge checks, prestige modal checks. |
| `src/bloodweb/planner.rs` | Graph BFS/Dijkstra shortest-path planner & priority target selection (`plan_next_step`). |
| `src/bloodweb/detector/mod.rs` | `BloodwebDetector` struct & facade coordinating center, rings, scan, and reward modal detection. |
| `src/bloodweb/detector/center.rs` | Center Bloodweb / Prestige node detection & scale calibration (70-100% UI scale). |
| `src/bloodweb/detector/rings.rs` | Ring 1/2/3 node discovery, edge connectivity, and cluster deduplication. |
| `src/bloodweb/detector/scan.rs` | Full-frame Bloodweb scanning pipeline, icon matching, and confidence scoring. |
| `src/bloodweb/detector/reward_modal.rs` | Prestige / Mystery Box / Level-Up modal detection and dismiss target geometry. |
| `src/bloodweb/controller/mod.rs` | `BloodwebController` lifecycle, start/stop/toggle API, live telemetry snapshot. |
| `src/bloodweb/controller/fsm.rs` | Pure Bloodweb FSM transition helpers (click confirmation, prestige hold, stall recovery). |
| `src/bloodweb/controller/worker.rs` | Background automation loop (capture -> detect -> plan -> click/hold -> confirm). |
| `src/bloodweb/preview.rs` | Debug/preview overlay renderer showing detected nodes, edges, and planned click path. |
| `src/bloodweb/controller_tests.rs` | Comprehensive Bloodweb detector, planner, prestige, and DBD 10.3.0 regression tests. |
| **Decisive Strike (DS) Tracker** | |
| `src/ds_tracker/mod.rs` | `DsTracker` 4-slot state machine (hook/unhook, 60s countdown, instant stop on DS stun/drop/save, single-use per survivor). |
| `src/ds_tracker/glyphs.rs` | `HudGlyphDetector` — 4-slot survivor HUD visibility, hooked/dying/carried/dead glyph NCC matching & portrait capture. |
| `src/ds_tracker/render.rs` | DS overlay pixmap renderer (classic & Liquid Glass styles, embedded `ds_perk_icon.png`). |
| `src/ds_tracker/glyph_tests.rs` | HUD glyph & scale detection tests. |
| `src/ds_tracker/render_tests.rs` | DS overlay rendering tests. |
| **Teammate Perks** | |
| `src/teammate_perks/mod.rs` | Shared Tab/HUD geometry constants, `PortraitFeature` (CIE Lab inner-circle correlation), `CapturedTile`, `TabRow`, re-exports. |
| `src/teammate_perks/scoreboard.rs` | `analyze_tab_for_overlay` / `analyze_tab_scoreboard` — Tab scoreboard layout fitting & diamond extraction. |
| `src/teammate_perks/nick_ocr.rs` | `TabReadAnalysis`, snow/HUD/Tab nickname preprocessing, `WinOcr` reading, fuzzy suffix matching & `resolve_cached_tab_names_against_hud`. |
| `src/teammate_perks/state.rs` | `TeammatePerksState` — optimal 4x4 Tab-to-HUD row assignment, duplicate portrait/obsession disambiguation, pending-row promotion. |
| `src/teammate_perks/tiles.rs` | Perk diamond geometry scoring, band color extraction, sharpened tile caching. |
| `src/teammate_perks/render.rs` | Teammate perks HUD overlay renderer & bounding-box calculator. |
| `src/teammate_perks/scoreboard_tests.rs` | 29 real-match Tab/HUD perk recognition & multi-scale regression tests. |
| **Map Callouts Overlay** | |
| `src/map_overlay/mod.rs` | Public facade re-exporting catalog, OCR matching, and rendering helpers. |
| `src/map_overlay/catalog.rs` | `MapCatalog`, `MapEntry`, `LoadedMapImage`, creator packs, online image download + local disk cache. |
| `src/map_overlay/ocr.rs` | `fold`, intro/Tab map-name OCR matcher, endgame/lobby phrase recognition (`detect_endgame_or_lobby_text`). |
| `src/map_overlay/render.rs` | Callout map pixmap renderer (opacity, zoom, title pill, edit-mode frame). |
| `src/map_overlay/tests.rs` | Map catalog, fuzzy OCR matching, and endgame/lobby text tests. |
| **Hex (Cursed) Tracker** | |
| `src/hex_tracker/mod.rs` | Public facade for Hex/Cursed status detection & rendering. |
| `src/hex_tracker/detector.rs` | Cursed status icon NCC detector (`cursed_status_reference.png`) & OCR region cropping. |
| `src/hex_tracker/aliases.rs` | Multilingual (RU/EN) Hex perk name catalog & OCR alias matching. |
| `src/hex_tracker/tracker.rs` | `HexTracker` — active hex list, confirmation debounce, match-reset handling. |
| `src/hex_tracker/render.rs` | Hex list overlay renderer (Graphite & Liquid Glass). |
| `src/hex_tracker/tests.rs` | Hex detector, alias matching, and lifecycle tests. |
| **Pablo Chase Timer** | |
| `src/memes/mod.rs` | Public facade for Pablo chase timer & detector. |
| `src/memes/timer.rs` | `ChaseEvent`, `ChaseResult`, `ChaseBreakdown`, `ChaseTimerState` (live timer + 3-chase history). |
| `src/memes/detector.rs` | `ChaseDetector` — animated Entity claw/horn NCC + motion detection, local health/first-hit/down tracking. |
| `src/memes/render.rs` | Pablo chase timer overlay pixmap renderer. |
| `src/memes/tests.rs` | 15 Pablo detector, snow/bright-wall rejection, multi-scale & breakdown regression tests. |
| **1v1 Timer** | |
| `src/onevone/mod.rs` | Public facade for 1v1 timer logic, HUD/Lobby guards, and palette/renderer. |
| `src/onevone/hud_checks.rs` | `killer_match_hud_visible` (`killer-hook-counter.png`), `is_lobby_play_button_bar`, `is_menu_esc_bar`. |
| `src/onevone/logic.rs` | `OneVOneState`, `AutoStartGate`, `ChaseRound`, `OneVOneLogic` (arm/auto-start/down-stop/score/undo/swap). |
| `src/onevone/render.rs` | `AccentDef`, `PALETTE`, `accent`, `render_timer_overlay`. |
| `src/onevone/tests.rs` | Auto-start gate, round lifecycle, and lobby/menu bar rejection tests. |
| **Small Overlays** | |
| `src/small_overlays.rs` | Escape/Win Streak counter & Crosshair pixmap renderers. |

### Layer 4 — Overlay Rendering & Optical Liquid Glass
| Path | Responsibility |
| --- | --- |
| `src/overlay/mod.rs` | Public facade re-exporting drawing primitives and `OverlayHost`. |
| `src/overlay/draw.rs` | `tiny_skia` + `ab_glyph` fonts (`Poppins-Regular.ttf`, Google Sans), `draw_text`, `fill_round_rect`, `stroke_round_rect`, `glass_plate`. |
| `src/overlay/host.rs` | `OverlayHost` — dedicated Win32 thread managing click-through `WS_EX_LAYERED` overlay windows (`UpdateLayeredWindow`). |
| `src/optical_host.rs` | `OpticalHost` — high-level controller bridging overlay slots (`timer`, `chase_timer`, `ds`, `hex`, `streak`, `map`, etc.) to the native D3D11 Liquid Glass engine. |
| `src/optical_native/mod.rs` | Native Liquid Glass surface definitions, slot geometry, and lifecycle API. |
| `src/optical_native/renderer.rs` | `NativeOpticalRenderer` — D3D11 + DirectComposition + SwapChain live optical refraction/blur pipeline. |
| `src/optical_native/shaders.rs` | HLSL vertex/pixel shaders (refraction, dual-Kawase blur, specular bevel, premultiplied compositing). |
| `src/optical_native/wgc.rs` | Windows Graphics Capture (`WGC`) live desktop/game backdrop provider for real-time glass refraction. |
| `src/optical_native/tests.rs` | Native optical shader/geometry/layout unit tests. |
| `src/glass_scene.rs` | Shared glass lens geometry/mask descriptors between egui UI and optical renderer. |
| `src/ui_lens_gl.rs` | OpenGL/glow shader callback rendering the live refractive Liquid Glass lens inside the egui settings window. |

### Layer 5 — Control Window UI & Engine Orchestration
| Path | Responsibility |
| --- | --- |
| `src/ui/mod.rs` | `Page`, `DbdSuiteApp` struct definition, module wiring, shared UI helpers & re-exports. |
| `src/ui/app_shell.rs` | `impl eframe::App for DbdSuiteApp` — topbar, grouped sidebar, mode-profile switcher, update modal, page router. |
| `src/ui/runtime.rs` | `SharedRuntime`, `MapRequestTracker`, `TabCaptureState`, `OcrJob`, `TabJob`, match/lobby cleanup methods (`apply_lobby_cleanup`, `clear_match_state`, `switch_mode_profile`). |
| `src/ui/hotkeys.rs` | `handle_hotkey` — dispatches global hotkeys to 1v1, Pablo, Map, DS, Perks, Bloodweb, Profile Cycle, and Edit Mode. |
| `src/ui/overlays.rs` | `OverlayRenderCaches`, `push_all_overlays`, `push_timer_only`, `push_chase_timer_only`, `push_ds`, `push_map_overlay`, `push_teammate_perks`, screen positioning & optical sync. |
| `src/ui/engine/mod.rs` | `EngineState` & `run_engine_loop` (~16 ms orchestrator calling the 5 engine phases in deterministic order). |
| `src/ui/engine/bg_workers.rs` | Bounded Hex & Bloodweb-preview worker channels + result polling. |
| `src/ui/engine/input.rs` | Global hotkey edge detection, Edit-Mode mouse drag/wheel zoom, 1v1 auto-start input capture (`Ctrl`/`LMB`). |
| `src/ui/engine/hud.rs` | Frame capture scheduling, HUD/DS/Pablo/1v1 tick processing, Tab-key probe scheduling & retry logic. |
| `src/ui/engine/ocr_hex.rs` | Automatic Map-Intro / Endgame / Lobby OCR triggers, manual Map OCR dispatch, Hex scan dispatch. |
| `src/ui/engine/push.rs` | Dirty-flag overlay rendering, 100 ms live timer refresh, `OverlayHost` / `OpticalHost` synchronization. |
| `src/ui/workers/mod.rs` | Worker facade (`spawn_ocr_worker`, `spawn_tab_worker`, `apply_tab_map`). |
| `src/ui/workers/ocr_worker.rs` | `OcrWorker` — background `WinOcr` for Map Intro, Manual Map, Endgame, and Lobby detection + epoch/generation validation. |
| `src/ui/workers/tab_worker.rs` | `TabWorker` — background Tab scoreboard perk + map OCR extraction, stale-match guards, and `apply_tab_map`. |
| `src/ui/pages/mod.rs` | Page module exports (8 pages). |
| `src/ui/pages/timers.rs` | 1v1 Timer settings & manual controls page. |
| `src/ui/pages/map.rs` | Map Callouts catalog search, creator selector & OCR settings page. |
| `src/ui/pages/ds_perks.rs` | DS Tracker, Teammate Perks & Hex Tracker settings page. |
| `src/ui/pages/streak_crosshair.rs` | Escape/Win Streak & Crosshair customization page. |
| `src/ui/pages/pablo.rs` | Pablo Chase Timer settings & chase breakdown history page. |
| `src/ui/pages/bloodweb.rs` | AutoBloodWeb priorities (drag-reorder), wiki item browser, preview & automation controls page. |
| `src/ui/pages/settings.rs` | Hotkeys, HUD/UI scale, theme (Graphite / Liquid Glass), language (RU/EN), diagnostics & profile settings page. |
| `src/ui/pages/updates.rs` | Version info, GitHub release checker, changelog & one-click updater page. |
| `src/ui/tests/mod.rs` | UI integration test router (3 thematic suites). |
| `src/ui/tests/tab_and_perks.rs` | Tab capture probing, stale-frame rejection, perk assignment & Tab map interaction tests. |
| `src/ui/tests/match_lifecycle.rs` | Match/Endgame/Lobby cleanup, 1v1 lobby gate, delayed OCR epochs, Pablo history & profile-switch tests. |
| `src/ui/tests/ui_and_overlays.rs` | 8-page RU/EN rendering, sidebar layout, drag reorder, optical glass & update modal tests. |
| `src/ui_kit/mod.rs` | Unified concentric radius scale (`R_MICRO`..`R_CARD`), Graphite color tokens & public re-exports. |
| `src/ui_kit/theme.rs` | `UiPalette`, Graphite/Liquid Glass theme tokens, Google Sans / `Poppins-Regular.ttf` font loading, `configure_theme`. |
| `src/ui_kit/surfaces.rs` | `page_header`, `section_label`, `glass_surface`, `surface_card`, `row_divider`, `kbd`, spring physics, `search_input`, `list_box`, `list_item_row`. |
| `src/ui_kit/controls.rs` | `toggle_switch`, `setting_row`, `setting_toggle_row`, `topbar_pill_button`, `segmented*`, `clean_slider`, `primary/secondary/danger_button`, `filter_chip`. |
| `src/ui_kit/nav_icons.rs` | `sidebar_nav_grouped`, `NavIcon`, `draw_brand_emblem`, vector sidebar icons & glass sliding indicator. |
| `src/ui_kit/tests.rs` | Color blending, glass bevel feathering, and toggle switch contrast tests. |

---

## 4. State Ownership & Critical Invariants

1. **Single Source of Truth for Match Lifecycle (`src/match_state.rs` + `src/ui/runtime.rs`)**
   - `SharedRuntime.match_state` owns `match_epoch`, `hud_visible`, `confirmed_lobby`, `hidden_by_endgame_at`, `endgame_rearm_at`, and `pablo_clear_at`.
   - When `confirmed_lobby` is `true`, gameplay overlays remain cleared and 1v1 Auto-Start cannot arm or fire until a verified live gameplay HUD confirms exit from the lobby.
   - Any async worker result (`OcrWorker`, `TabWorker`, `HexWorker`, map image download) MUST check `match_epoch` / `tab_revision` / `map_requests.generation` before mutating `SharedRuntime` so delayed results from Match A can never pollute Match B.
2. **Mode Profiles (`src/config/profiles.rs`)**
   - Switching between Killer / Survivor / 1v1 snapshots & restores per-profile overlay toggles, `map_auto_show_on_detect`, and profile-specific hotkeys cleanly without leaking settings across roles.
   - Switching profiles at runtime pauses active timers, disarms 1v1, and clears Hex state.
3. **Config Backward Compatibility (`src/config/mod.rs`)**
   - Every new field added to `Config` MUST carry `#[serde(default = "...")]` so existing `%APPDATA%\DBDOverlaySuite\settings.json` files never reset or fail to deserialize.
4. **Embedded Assets vs. `build.ps1` Exclusions**
   - Assets embedded via `include_bytes!` / `include_str!` are listed in `build.ps1`'s `$excludedAssets` so they are not duplicated in `DBDOverlaySuite-Portable.zip`.
   - Current embedded files and their source paths:
     - `src/ds_tracker/render.rs`: `../../assets/ui/hud/ds_perk_icon.png`
     - `src/hex_tracker/detector.rs`: `../../assets/ui/hud/cursed_status_reference.png`
     - `src/onevone/hud_checks.rs`: `../../assets/ui/hud/killer-hook-counter.png` & `../../assets/ui/hud/killer-hook-counter-v103.png`
     - `src/overlay/draw.rs`: `../../assets/fonts/Poppins-Regular.ttf`
     - `src/ui_kit/theme.rs`: `../../assets/fonts/Poppins-Regular.ttf`
     - `src/perk_artwork.rs`: `../assets/ui/teammate-perks.png` & `../assets/data/teammate_perks.json`
   - Moving a file deeper/shallower requires updating relative `include_bytes!` paths and verifying with `cargo build --release --locked --offline`.

---

## 5. Fast Bug-Hunting Lookup

| Symptom | First files to inspect |
| --- | --- |
| Overlay doesn't update / disappears after Alt-Tab | `src/capture/dxgi.rs`, `src/ui/engine/hud.rs`, `src/ui/engine/push.rs` |
| Teammate perks missing, wrong slot, or needs 2nd Tab | `src/ui/engine/hud.rs`, `src/ui/workers/tab_worker.rs`, `src/teammate_perks/scoreboard.rs`, `src/teammate_perks/state.rs`, `src/teammate_perks/nick_ocr.rs` |
| Map callout fails OCR or stays stuck after match | `src/ui/engine/ocr_hex.rs`, `src/ui/workers/ocr_worker.rs`, `src/map_overlay/ocr.rs`, `src/match_state.rs` |
| 1v1 false-starts in Lobby or doesn't arm in match | `src/onevone/hud_checks.rs`, `src/onevone/logic.rs`, `src/ui/engine/input.rs`, `src/ui/engine/hud.rs` |
| Pablo chase false start / misses claws / wrong breakdown | `src/memes/detector.rs`, `src/memes/timer.rs`, `src/ui/engine/hud.rs` |
| DS timer doesn't start, starts on hook, or doesn't stop on stun | `src/ds_tracker/mod.rs`, `src/ds_tracker/glyphs.rs`, `src/ui/engine/hud.rs` |
| Hex false positive or wrong perk name | `src/hex_tracker/detector.rs`, `src/hex_tracker/aliases.rs`, `src/hex_tracker/tracker.rs`, `src/ui/engine/bg_workers.rs` |
| AutoBloodWeb skips priority item, stalls, or fails Prestige | `src/bloodweb/detector/scan.rs`, `src/bloodweb/heuristics.rs`, `src/bloodweb/planner.rs`, `src/bloodweb/controller/worker.rs`, `src/bloodweb/controller/fsm.rs` |
| Liquid Glass lag, misalignment, or rendering glitch | `src/optical_native/renderer.rs`, `src/optical_native/wgc.rs`, `src/optical_host.rs`, `src/ui_lens_gl.rs` |
| Settings reset or profile toggle leaks across Killer/Survivor | `src/config/mod.rs`, `src/config/profiles.rs`, `src/ui/runtime.rs` |

---

## 6. Rules for Adding New Code & Verification

1. **Keep modules focused**: Put new logic in the narrowest owning submodule rather than inflating `mod.rs` or `engine/mod.rs`. Prefer `pub(super)` for intra-module helpers; export only the minimal public API from `mod.rs` (remembering that unused `pub use` re-exports in a binary crate fail `-D warnings`).
2. **Exact CI Clippy gate** (must exit 0 with 0 warnings):
   ```powershell
   cargo clippy --release --locked --offline -- --no-deps -D warnings -A clippy::all -D clippy::correctness -D clippy::suspicious -D clippy::perf
   ```
3. **Full test suite** (safe against `%APPDATA%`):
   ```powershell
   powershell -ExecutionPolicy Bypass -File .\build.ps1 -Test
   # or release-speed full suite with isolated APPDATA:
   cargo test --release --locked --offline
   ```
4. **Release build and Portable archive**
   ```powershell
   powershell -ExecutionPolicy Bypass -File .\build.ps1
   ```
