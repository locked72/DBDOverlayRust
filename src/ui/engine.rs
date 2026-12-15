use super::*;

/// Fast (<10µs) dense strided signature + horizontal bright-band histogram for deduplicating
/// static ROI frames before dispatching slow multi-language WinRT OCR (Endgame / Map Intro).
/// Dense `8×4` pixel strides guarantee any appearing >=16px text line (`"THE GAME"`, `"CONTINUE"`)
/// immediately changes the signature without falling between sparse grid points.
fn roi_diff_signature(frame: &Frame) -> u64 {
    if !frame.is_valid() {
        return 0;
    }
    let w = frame.width;
    let h = frame.height;
    let mut h_val: u64 = 0xcbf29ce484222325 ^ ((w as u64) << 16) ^ (h as u64);
    let mut bright_bands = [0u32; 8];
    let step_y = (h / 48).clamp(2, 4);
    let step_x = (w / 96).clamp(4, 8);
    let mut y = 0u32;
    while y < h {
        let band = ((y * 8) / h.max(1)).min(7) as usize;
        let row = frame.row_bytes(y);
        let mut x = 0u32;
        while x < w {
            let off = (x as usize) * 4;
            let b = row[off];
            let g = row[off + 1];
            let r = row[off + 2];
            let min_c = b.min(g).min(r);
            let max_c = b.max(g).max(r);
            if min_c >= 110 && (max_c - min_c) <= 85 {
                bright_bands[band] += 1;
            }
            if (x % (step_x * 4) == 0) && (y % (step_y * 4) == 0) {
                let q = ((u64::from(r >> 4)) << 8) | ((u64::from(g >> 4)) << 4) | u64::from(b >> 4);
                h_val ^= q;
                h_val = h_val.wrapping_mul(0x100000001b3);
            }
            x += step_x;
        }
        y += step_y;
    }
    for count in bright_bands {
        // Bucket bright counts by /4 so minor 1-2px AA jitter doesn't defeat static dedup,
        // while any fading title/button adds dozens of bright pixels and flips the hash immediately.
        h_val ^= u64::from(count / 4);
        h_val = h_val.wrapping_mul(0x100000001b3);
    }
    h_val
}

pub(in crate::ui) fn run_engine_loop(
    host: OverlayHost,
    shared: Arc<RwLock<SharedRuntime>>,
    root: PathBuf,
    bw_catalog: Arc<IconCatalog>,
    bw_detector: Arc<BloodwebDetector>,
    bw_ctrl: Arc<Mutex<BloodwebController>>,
    egui_ctx: egui::Context,
) {
    let mut capturer = ScreenCapturer::new();
    let hud_det = HudGlyphDetector::load(&root.join("assets"));
    // Pre-warm Bloodweb icon catalog features on startup so the first Bloodweb scan starts instantly!
    {
        let (role, ch) = {
            let s = shared.read_or_recover();
            (s.cfg.bw_role.clone(), s.cfg.bw_character.clone())
        };
        bw_catalog.prewarm_features(role, ch);
    }
    // Run WinRT OCR on a dedicated worker thread so OCR NEVER blocks the 16ms hotkey/timer/Tab loop!
    let ocr_tx = spawn_ocr_worker(shared.clone(), egui_ctx.clone());
    let tab_worker = TabWorker::spawn(shared.clone(), egui_ctx.clone());
    let (hex_tx, hex_rx) = std::sync::mpsc::sync_channel::<((u64, u64, u64), Frame, i32, bool, bool, bool, Option<(i32, i32, i32, i32)>)>(1);
    let hex_busy = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let hex_busy_bg = Arc::clone(&hex_busy);
    let hex_shared = Arc::clone(&shared);
    let hex_ctx = egui_ctx.clone();
    std::thread::spawn(move || {
        struct BusyGuard<'a>(&'a std::sync::atomic::AtomicBool);
        impl Drop for BusyGuard<'_> {
            fn drop(&mut self) {
                self.0.store(false, Ordering::Release);
            }
        }
        let detector = HexDetector::new();
        // Initialize WinRT OCR lazily on the first Hex toast notice so users without Hex Tracker
        // (or before any Hex appears) pay 0 MB RAM and 0 ms startup cost.
        let mut ocr: Option<WinOcr> = None;
        let mut last_frame = None;
        let mut last_notice_read: Option<((u64, u64, u64), Instant)> = None;
        let mut last_notice_sig: Option<u64> = None;
        let mut last_revision = None;
        let mut prev_visible = false;
        for (revision, mut frame, scale, match_hud_recent, verified_hud, needs_name, own_hex_rect) in hex_rx {
            hex_busy_bg.store(true, Ordering::Release);
            let _guard = BusyGuard(&hex_busy_bg);
            if last_frame == Some((revision, frame.captured_at)) || frame.captured_at.elapsed() > Duration::from_millis(500) {
                continue;
            }
            if last_revision != Some(revision) {
                last_revision = Some(revision);
                prev_visible = false;
                last_notice_sig = None;
            }
            last_frame = Some((revision, frame.captured_at));
            // Mask out our own visible `HexTracker` overlay (OBS-visible mode) so we never self-read
            // our own rendered Hex list or trigger false toast signatures on our own UI!
            if let Some(rect) = own_hex_rect {
                crate::hex_tracker::mask_screen_rect_in_frame(&mut frame, rect);
            }
            let visible = (verified_hud || match_hud_recent) && detector.visible(&frame, scale);
            let rising_edge = visible && !prev_visible;
            prev_visible = visible;
            let current = |s: &SharedRuntime| {
                (s.match_state.epoch, s.vision_revision, s.hex_revision) == revision
                    && s.cfg.pablo_hex_tracker && s.dbd_foreground
            };
            let signal = if visible {
                HexSignal::Present
            } else if verified_hud {
                HexSignal::AbsentWithHud
            } else {
                HexSignal::Unavailable
            };
            // 1. Commit fast icon presence IMMEDIATELY before running slow multi-language WinRT OCR
            //    so >850ms OCR latency on `rising_edge` can NEVER break `present_streak`!
            {
                let mut s = hex_shared.write_or_recover();
                if current(&s) && frame.captured_at.elapsed() <= Duration::from_millis(1200)
                    && s.hex.observe_positioned(frame.captured_at, signal, None)
                {
                    s.overlays_dirty = true;
                    drop(s);
                    request_ui_repaint_if_visible(&hex_ctx);
                }
            }
            let throttle_ms = if needs_name { 240 } else if visible { 420 } else { 700 };
            let notice_roi = if rising_edge || visible || match_hud_recent {
                Some(hex_notice_region(&frame))
            } else {
                None
            };
            let has_toast_text = notice_roi
                .as_ref()
                .is_some_and(crate::hex_tracker::hex_notice_has_toast_text);
            let notice_sig = if has_toast_text {
                notice_roi.as_ref().map(crate::hex_tracker::hex_notice_signature)
            } else {
                last_notice_sig = None;
                None
            };
            let toast_changed = notice_sig.is_none_or(|sig| last_notice_sig != Some(sig));
            let throttle_ok = last_notice_read.is_none_or(|(previous_revision, at)| {
                revision != previous_revision
                    || frame.captured_at.saturating_duration_since(at) >= Duration::from_millis(throttle_ms)
            });
            let slow_name_fallback_ok = visible
                && needs_name
                && last_notice_read.is_none_or(|(previous_revision, at)| {
                    revision != previous_revision
                        || frame.captured_at.saturating_duration_since(at) >= Duration::from_millis(1200)
                });
            // Gate steady-state OCR on `has_toast_text` AND frame-diff signature once name is known
            // (eliminating continuous all-language WinRT OCR spam on unchanged map geometry!).
            let should_ocr = rising_edge
                || (has_toast_text && (visible || match_hud_recent) && throttle_ok && (needs_name || toast_changed))
                || slow_name_fallback_ok;
            if should_ocr {
                if let Some(ref roi) = notice_roi {
                    last_notice_read = Some((revision, frame.captured_at));
                    last_notice_sig = notice_sig;
                    // `ru_en = false` enables ALL installed Windows OCR languages (RU & EN checked first
                    // with immediate early-exit once a Hex name resolves, falling back to DE/FR/ES/JA/KO/ZH/TH!).
                    let ocr_eng = ocr.get_or_insert_with(WinOcr::new);
                    let mut lines = ocr_eng.recognize_positioned_until(roi, false, |page| {
                        crate::hex_tracker::HexTracker::page_resolves_hex_name(signal, page)
                    });
                    let mut applied = {
                        let mut s = hex_shared.write_or_recover();
                        if current(&s) && frame.captured_at.elapsed() <= Duration::from_millis(2400) {
                            s.hex.apply_ocr_lines(signal, &lines)
                        } else {
                            false
                        }
                    };
                    // Stage 2 bright-background fallback (Rotten Fields hay, sunlit grass, Ormond snow):
                    // ONLY runs if Stage 1 did not add a Hex name AND either a status header was seen
                    // or the Cursed icon is active while unnamed!
                    if !applied && frame.captured_at.elapsed() <= Duration::from_millis(2000) {
                        let still_needs = needs_name || visible;
                        let crops = crate::hex_tracker::hex_toast_fallback_crops(roi, &lines, still_needs);
                        for crop in crops {
                            if frame.captured_at.elapsed() > Duration::from_millis(2300) {
                                break;
                            }
                            lines = ocr_eng.recognize_positioned_until(&crop, false, |page| {
                                crate::hex_tracker::HexTracker::page_resolves_hex_name(signal, page)
                            });
                            let mut s = hex_shared.write_or_recover();
                            if current(&s) && s.hex.apply_ocr_lines(signal, &lines) {
                                applied = true;
                                break;
                            }
                        }
                    }
                    if applied {
                        {
                            let mut s = hex_shared.write_or_recover();
                            s.overlays_dirty = true;
                        }
                        request_ui_repaint_if_visible(&hex_ctx);
                    }
                }
            }
        }
    });
    let mut next_hex_scan = Instant::now();
    // One scan in flight. The input/timer loop can still process F9 while vision is busy.
    let (preview_tx, jobs) = std::sync::mpsc::sync_channel::<(u64, Frame, Config)>(1);
    let (results, preview_rx) = std::sync::mpsc::channel();
    let (detector, catalog) = (bw_detector.clone(), bw_catalog.clone());
    std::thread::spawn(move || {
        let mut cached_gen = u64::MAX;
        let mut center_hint: Option<(i32, i32, i32)> = None;
        let mut center_layout: Option<crate::bloodweb::WebLayout> = None;
        while let Ok((generation, frame, cfg)) = jobs.recv() {
            if generation != cached_gen {
                cached_gen = generation;
                center_hint = None;
                center_layout = None;
            }
            let (mut scan, lay) = detector.scan_with_layout_hint(
                &frame, &catalog, &cfg.bw_role, &cfg.bw_character, center_hint, center_layout, cfg.ui_scale_pct,
            );
            center_hint = scan.center;
            if lay.is_some() {
                center_layout = lay;
            }
            let preview = scan.center.map(|_| {
                set_preview_route(&mut scan, &cfg);
                Arc::new((frame.origin_x, frame.origin_y, frame.width as i32, frame.height as i32, scan))
            });
            if results.send((generation, preview)).is_err() { break; }
        }
    });
    let mut preview_pending = false;
    let mut preview_generation = 0u64;
    let mut preview_client = None;
    let mut last_bw_preview_scan = Instant::now() - Duration::from_secs(5);
    let mut bw_preview_had_center = false;
    let mut prev_bw_preview_had_center = false;
    let mut prev_bw_running = false;
    let mut prev_ds_hud_grace_expired = false;
    let mut prev_ds_any_active = false;
    let mut prev_tp_hud_grace_expired = false;
    let mut hotkeys = HotkeyPoller::new();
    let mut cached_hotkeys: std::collections::HashMap<String, String> = std::collections::HashMap::new();
    let mut last_alt_down_at: Option<Instant> = None;
    let mut last_cross_inputs: Option<(Option<WindowRect>, isize)> = None;
    let mut no_dbd_since: Option<Instant> = Some(Instant::now());
    let mut idle_capture_released = false;

    let mut last_hud_scan = Instant::now() - Duration::from_secs(5);
    let mut last_map_index_refresh = Instant::now();
    let mut last_pablo_frame_at = None;
    let mut last_status_frame_at = None;
    let mut last_verified_hex_hud = None;
    let mut next_view_probe = Instant::now();
    let mut view_probe_stable = 0u8;
    let mut hud_miss_since: Option<Instant> = None;
    let mut weak_hud_since: Option<Instant> = None;
    let mut last_scale_probe = Instant::now() - Duration::from_secs(5);
    let mut last_pref_scale_recheck = Instant::now() - Duration::from_secs(5);
    let mut last_tp_hud_copy = Instant::now() - Duration::from_secs(5);
    let mut last_tp_portrait_scan = Instant::now() - Duration::from_secs(5);
    let mut last_lazy_tp_ocr = Instant::now() - Duration::from_secs(5);
    let mut dbd_fg_lost_at: Option<Instant> = None;
    let mut last_1v1_sec: Option<u64> = None;
    let mut last_pablo_sec: Option<u64> = None;
    let mut last_tab_held = None;
    let mut tab_hides_perks = false;
    let mut last_ocr_scan = Instant::now() - Duration::from_secs(5);
    let mut last_title_probe = last_ocr_scan;
    let mut last_title_frame = None;
    let mut deferred_title: Option<(Frame, i32, u64, (u64, u64))> = None;
    let mut last_endgame_scan = Instant::now() - Duration::from_secs(5);
    let mut last_timer_push = Instant::now() - Duration::from_secs(5);
    let mut last_chase_timer_push = Instant::now() - Duration::from_secs(5);
    let mut last_ds_push = Instant::now() - Duration::from_secs(5);
    let mut tab_capture = TabCapture::default();
    let mut seen_tab_revision = None;
    let mut auto_start_gate = AutoStartGate::default();
    let mut prev_hud_visible = false;
    let mut prev_1v1_match_hud = false;
    let mut unfocused_since: Option<Instant> = None;
    let mut post_unfocus_dxgi_verify_at: Option<Instant> = None;
    let mut prev_lmb = false;
    let mut prev_ctrl = false;
    let mut ctrl_down_since: Option<Instant> = None;
    let mut ctrl_press_epoch: Option<u64> = None;
    let mut ctrl_chord_tainted = false;
    let mut ctrl_armed_fired = false;
    let mut prev_dbd_fg = false;
    let mut prev_dbd_fg_for_overlays = false;
    let mut prev_ui_visible = true;
    let mut prev_game_rect = None;
    let mut previous_game: Option<WindowRect> = None;
    let mut prev_cross_bounds = (0, 0, 0, 0);
    let mut last_full_hud_scan = Instant::now() - Duration::from_secs(5);
    let mut fast_retry_used = false;
    let mut last_endgame_sig: Option<(u64, u64, u64, Instant)> = None;
    let mut last_intro_sig: Option<(u64, u64, u64, Instant)> = None;
    let mut overlay_caches = OverlayRenderCaches::default();

    loop {
        let mut hud_overlays_dirty = false;
        if last_map_index_refresh.elapsed() >= Duration::from_secs(60 * 60) {
            last_map_index_refresh = Instant::now();
            refresh_map_index(&shared, false);
        }
        // 1. Apply any user overlay drags from Edit Mode
        let moved = host.take_moved();
        if !moved.is_empty() {
            let mut s = shared.write_or_recover();
            let safe_coord = |v: i32| if v == -1 { -2 } else { v };
            for (id, x, y) in moved {
                let (sx, sy) = (safe_coord(x), safe_coord(y));
                match id {
                    OverlayId::Timer => { s.cfg.timer.x = sx; s.cfg.timer.y = sy; }
                    OverlayId::ChaseTimer => { s.cfg.chase_timer.x = sx; s.cfg.chase_timer.y = sy; }
                    OverlayId::Map => { s.cfg.map.x = sx; s.cfg.map.y = sy; s.cfg.map_corner_preset = 0; }
                    OverlayId::Ds => { s.cfg.ds.x = sx; s.cfg.ds.y = sy; s.cfg.ds_position_mode = 2; }
                    OverlayId::TeammatePerks => { s.cfg.teammate_perks.x = sx; s.cfg.teammate_perks.y = sy; }
                    OverlayId::Streak => { s.cfg.streak.x = sx; s.cfg.streak.y = sy; s.cfg.streak_anchor_right = false; }
                    OverlayId::HexTracker => { s.cfg.hex_x = sx; s.cfg.hex_y = sy; }
                    OverlayId::Crosshair | OverlayId::BloodwebPreview => {}
                }
            }
            s.overlays_dirty = true;
            s.save_config();
        }
        let toggled = host.take_toggled();
        if !toggled.is_empty() {
            {
                let mut s = shared.write_or_recover();
                if s.layout_studio_mode {
                    let mut changed_any = false;
                    for id in toggled {
                        match id {
                            OverlayId::Timer => {
                                let next = !s.cfg.timer.enabled;
                                s.set_1v1_enabled(next);
                                changed_any = true;
                            }
                            OverlayId::ChaseTimer => {
                                let next = !s.cfg.chase_timer.enabled;
                                s.set_pablo_enabled(next);
                                changed_any = true;
                            }
                            OverlayId::Streak => {
                                s.cfg.streak.enabled = !s.cfg.streak.enabled;
                                changed_any = true;
                            }
                            OverlayId::HexTracker => {
                                s.cfg.pablo_hex_tracker = !s.cfg.pablo_hex_tracker;
                                s.hex.clear();
                                s.hex_revision = s.hex_revision.wrapping_add(1);
                                changed_any = true;
                            }
                            OverlayId::Map => {
                                let active = s.cfg.map.enabled && !s.cfg.map_hidden;
                                s.cfg.map.enabled = !active;
                                s.cfg.map_hidden = false;
                                s.cfg.map_auto_hidden = false;
                                s.match_state.hidden_by_endgame_at = None;
                                changed_any = true;
                            }
                            OverlayId::Ds => {
                                s.cfg.ds.enabled = !s.cfg.ds.enabled;
                                changed_any = true;
                            }
                            OverlayId::TeammatePerks => {
                                s.cfg.tp_enabled = !s.cfg.tp_enabled;
                                s.cfg.teammate_perks.enabled = s.cfg.tp_enabled;
                                if !s.cfg.tp_enabled {
                                    s.tp.bump_generation();
                                }
                                changed_any = true;
                            }
                            OverlayId::Crosshair | OverlayId::BloodwebPreview => {}
                        }
                    }
                    if changed_any {
                        s.overlays_dirty = true;
                        s.save_config();
                        egui_ctx.request_repaint();
                    }
                }
            }
        }

        let dbd_win = find_dbd_window();
        let dbd_fg = is_dbd_foreground();
        let menu_occluded = crate::glass_scene::sync_menu_background_occlusion(dbd_fg, dbd_win);
        let ui_visible = !menu_occluded;
        set_ui_visible_for_repaint(ui_visible);
        if ui_visible && !prev_ui_visible {
            egui_ctx.request_repaint();
        }
        prev_ui_visible = ui_visible;
        // Debounce transient <=250ms focus loss ONLY when transitioning OUT of foreground
        // (never flash overlays `true` when DBD launches/runs unfocused in the background!).
        let dbd_fg_for_overlays = if dbd_win.is_none() {
            dbd_fg_lost_at = None;
            false
        } else if dbd_fg {
            dbd_fg_lost_at = None;
            true
        } else if prev_dbd_fg_for_overlays {
            let lost = *dbd_fg_lost_at.get_or_insert_with(Instant::now);
            lost.elapsed() < Duration::from_millis(250)
        } else {
            dbd_fg_lost_at = None;
            false
        };
        if dbd_win != previous_game {
            capturer.set_game_client(dbd_win);
        }

        // Read Tab/Alt physical state BEFORE `hotkeys.poll` so a Tab-bound hotkey cannot consume
        // `GetAsyncKeyState(VK_TAB)` bit 0 (`tab_tapped`) before Tab capture sees it.
        // Also keep a 120ms Alt-release grace so releasing Alt slightly before Tab during Alt+Tab
        // never triggers a bogus Tab scoreboard scan or hides teammate perks.
        let alt_down = is_alt_down();
        if alt_down {
            last_alt_down_at = Some(Instant::now());
        }
        let alt_recent = alt_down
            || last_alt_down_at.is_some_and(|t| t.elapsed() < Duration::from_millis(120));
        let (tab_held_raw, tab_tapped_raw) = poll_tab_state();
        let tab_held = tab_held_raw && !alt_recent;
        let tab_tapped = tab_tapped_raw && !alt_recent;
        let tab_down = tab_held || tab_tapped;

        // 2. Poll global hotkeys OUTSIDE `shared` lock so 20+ Win32 `GetAsyncKeyState` syscalls
        //    never stall the UI thread or background workers.
        let (hk_editing, only_when_dbd) = {
            let s = shared.read_or_recover();
            if cached_hotkeys != s.cfg.hotkeys {
                cached_hotkeys.clone_from(&s.cfg.hotkeys);
            }
            (s.hotkey_editing, s.cfg.only_when_dbd_active)
        };
        let fired = hotkeys.poll(&cached_hotkeys);
        let emergency_stop = fired.iter().any(|key| key == "bw_stop");
        let mut any_hotkey_fired = emergency_stop;
        for hk in fired.iter().filter(|key| key.as_str() != "bw_stop") {
            let always_allowed = matches!(hk.as_str(), "edit" | "bw_start_pause");
            // `profile_next` defaults to Ctrl+Shift+P (VS Code Command Palette / browser print/private window);
            // require DBD focus so pressing Ctrl+Shift+P in another app NEVER silently swaps DBD profiles!
            let require_dbd = hk == "profile_next";
            if !hk_editing
                && ((require_dbd && dbd_fg) || (!require_dbd && (always_allowed || !only_when_dbd || dbd_fg)))
                && !(emergency_stop && hk == "bw_start_pause")
            {
                handle_hotkey(hk, &shared, &bw_catalog, &bw_detector, &bw_ctrl);
                any_hotkey_fired = true;
            }
        }
        if emergency_stop {
            // Stop also works while editing a bind and wins over a duplicate Start.
            handle_hotkey("bw_stop", &shared, &bw_catalog, &bw_detector, &bw_ctrl);
        }
        if any_hotkey_fired {
            request_ui_repaint_if_visible(&egui_ctx);
        }

        {
            let mut s = shared.write_or_recover();
            let dbd_running_now = dbd_win.is_some();
            if s.dbd_running != dbd_running_now
                || s.dbd_foreground != dbd_fg
                || s.using_dxgi != capturer.using_dxgi
            {
                s.dbd_running = dbd_running_now;
                s.dbd_foreground = dbd_fg;
                s.using_dxgi = capturer.using_dxgi;
                request_ui_repaint_if_visible(&egui_ctx);
            }
            // O(1) memoized check: only queries Win32 monitor bounds when DBD window or menu HWND changes,
            // keeping the Crosshair preview dimensions live even before Crosshair is enabled.
            let menu_raw = crate::glass_scene::menu_hwnd().map_or(0, |h| h.0 as isize);
            let hud_w = s.hud_window(dbd_win);
            if last_cross_inputs != Some((hud_w, menu_raw)) {
                last_cross_inputs = Some((hud_w, menu_raw));
                let cross_bounds = crosshair_target_bounds(hud_w, menu_raw);
                if cross_bounds != prev_cross_bounds {
                    prev_cross_bounds = cross_bounds;
                    s.crosshair_bounds = cross_bounds;
                    if s.cfg.crosshair.enabled {
                        s.overlays_dirty = true;
                    }
                    request_ui_repaint_if_visible(&egui_ctx);
                }
            }
            {
                let status=host.optical.status.lock_or_recover();
                if *status != s.optical_status {
                    s.optical_status.clone_from(&status);
                    request_ui_repaint_if_visible(&egui_ctx);
                }
            }
            
            if let Some(error) = host.take_error().or_else(|| host.optical.error.lock_or_recover().take()) {
                if s.overlay_error.as_ref() != Some(&error) {
                    s.overlay_error = Some(error);
                    request_ui_repaint_if_visible(&egui_ctx);
                }
            }
            if let Some(old) = previous_game {
                let game_closed = match dbd_win {
                    Some(w) => w.pid != old.pid,
                    None => !crate::capture::window_still_owned(old.hwnd, old.pid),
                };
                if game_closed {
                    let closed_at = Instant::now();
                    s.enter_lobby_and_cleanup(closed_at, LobbyReason::GameClosed, "");
                    s.overlays_dirty = true;
                    // Immediately release DXGI duplication, D3D11 staging textures, and BGRA buffer pools!
                    capturer.reset_dxgi_and_output();
                    capturer.clear_pool();
                    idle_capture_released = true;
                    previous_game = None;
                    unfocused_since = None;
                    post_unfocus_dxgi_verify_at = None;
                    prev_hud_visible = false;
                    prev_1v1_match_hud = false;
                    last_endgame_sig = None;
                    last_intro_sig = None;
                }
            }
            if dbd_win.is_some() {
                previous_game = dbd_win;
                no_dbd_since = None;
                idle_capture_released = false;
            } else {
                let since = *no_dbd_since.get_or_insert_with(Instant::now);
                if !idle_capture_released && since.elapsed() >= Duration::from_secs(5) {
                    capturer.reset_dxgi_and_output();
                    capturer.clear_pool();
                    idle_capture_released = true;
                }
            }
            let game_rect = dbd_win.map(|w| {
                (w, w.dpi(), s.cfg.hud_scale_pct, s.cfg.ui_scale_pct, s.cfg.map_ocr_lang_mode)
            });
            if game_rect != prev_game_rect {
                s.hud_view = None;
                next_view_probe = Instant::now();
                view_probe_stable = 0;
                hud_miss_since = None;
                weak_hud_since = None;
                auto_start_gate = AutoStartGate::default();
                if let Some((client, dpi, ..)) = game_rect {
                    s.log_capture_geometry(client, dpi);
                }
            }
            if dbd_win.is_none() {
                // Keep `unfocused_since` intact while exclusive-fullscreen DBD is minimized so
                // 1.5s Pablo stop and >=3s returning DXGI reset still fire on Alt-Tab back!
                prev_hud_visible = false;
                prev_1v1_match_hud = false;
                last_endgame_sig = None;
                last_intro_sig = None;
            }
            if dbd_fg_for_overlays != prev_dbd_fg_for_overlays {
                prev_dbd_fg_for_overlays = dbd_fg_for_overlays;
                s.overlays_dirty = true;
            }
            // Debounce transient <250ms focus dips via `dbd_fg_for_overlays` so a 1-frame toast
            // never invalidates in-flight Tab perk or Map OCR scans; on returning from a >=3s Alt-Tab,
            // proactively reset DXGI duplication in case DX12 rebuilt its fullscreen swapchain!
            let returning_after_long_unfocus = dbd_fg_for_overlays
                && !prev_dbd_fg
                && unfocused_since.is_some_and(|t| t.elapsed() >= Duration::from_secs(3));
            if game_rect != prev_game_rect || dbd_fg_for_overlays != prev_dbd_fg {
                last_pablo_frame_at = None;
                last_status_frame_at = None;
                last_verified_hex_hud = None;
                last_endgame_sig = None;
                last_intro_sig = None;
                s.match_state.on_focus_change(dbd_fg_for_overlays, Instant::now());
                if !dbd_fg_for_overlays {
                    prev_1v1_match_hud = false;
                }
                s.hex.interrupt_observation();
                prev_game_rect = game_rect;
                s.invalidate_vision();
                prev_dbd_fg = dbd_fg_for_overlays;
            }
            if returning_after_long_unfocus {
                capturer.reset_dxgi_and_output();
                // Arm a 1.2s follow-up verification: if DX12 exclusive/borderless fullscreen was still
                // mid-modeswitch when DXGI reinitialized at t=0ms and produced zero live frames, reset once more!
                post_unfocus_dxgi_verify_at = Some(Instant::now());
            } else if !dbd_fg_for_overlays {
                post_unfocus_dxgi_verify_at = None;
            } else if let Some(returned_at) = post_unfocus_dxgi_verify_at {
                if capturer.has_live_present_since(returned_at) {
                    post_unfocus_dxgi_verify_at = None;
                } else if returned_at.elapsed() >= Duration::from_millis(1200) {
                    crate::log_step("DXGI post-Alt-Tab verify: zero live frames in 1.2s after return, resetting DXGI");
                    capturer.reset_dxgi_and_output();
                    post_unfocus_dxgi_verify_at = None;
                }
            }
            if dbd_win.is_none() && s.bw_preview.is_some() {
                s.bw_preview = None;
                s.overlays_dirty = true;
            }
            // Only clear `unfocused_since` once BOTH `dbd_fg` AND `dbd_win.is_some()` so a 1-tick
            // minimized-restore race can never wipe `unfocused_since` before `returning_after_long_unfocus` runs!
            if dbd_fg && dbd_win.is_some() {
                unfocused_since = None;
            } else if previous_game.is_some() {
                let since = *unfocused_since.get_or_insert_with(Instant::now);
                if since.elapsed() >= Duration::from_millis(1500) {
                    if s.stop_pablo_detection() {
                        s.overlays_dirty = true;
                    }
                }
            }
            let now = Instant::now();
            s.expire_manual_ocr(now);
            s.poll_pablo_post_match_clear(now);
        }

        // Track physical edges even while unfocused, so a held click/key cannot start 1v1 on return.
        let lmb_now = is_lmb_down();
        let ctrl_now = is_ctrl_down();
        let lmb_trigger = lmb_now && !prev_lmb;
        let (auto_start_on, current_epoch) = {
            let s = shared.read_or_recover();
            (s.cfg.timer.enabled && s.cfg.timer_auto_mode && !hk_editing && dbd_fg && !tab_down, s.match_state.epoch)
        };
        if !auto_start_on {
            auto_start_gate = AutoStartGate::default();
            ctrl_chord_tainted = true;
        }
        if any_hotkey_fired {
            auto_start_gate.cancel_pending();
        }
        let mut ctrl_trigger = false;
        if ctrl_now && !prev_ctrl {
            ctrl_down_since = Some(Instant::now());
            ctrl_press_epoch = Some(current_epoch);
            ctrl_chord_tainted = !auto_start_on || !auto_start_gate.can_queue(current_epoch, Instant::now())
                || any_hotkey_fired || is_any_modifier_other_than_ctrl_down();
            ctrl_armed_fired = false;
        } else if ctrl_now {
            if any_hotkey_fired || is_any_modifier_other_than_ctrl_down() || ctrl_press_epoch != Some(current_epoch) {
                ctrl_chord_tainted = true;
            } else if !ctrl_chord_tainted
                && !ctrl_armed_fired
                && ctrl_down_since.map(|t| t.elapsed() >= Duration::from_millis(85)).unwrap_or(false)
            {
                ctrl_trigger = true;
                ctrl_armed_fired = true;
            }
        } else if prev_ctrl {
            if !ctrl_chord_tainted && !ctrl_armed_fired && !any_hotkey_fired && ctrl_press_epoch == Some(current_epoch) {
                ctrl_trigger = true;
            }
            ctrl_down_since = None;
            ctrl_press_epoch = None;
            ctrl_chord_tainted = false;
            ctrl_armed_fired = false;
        }
        prev_lmb = lmb_now;
        prev_ctrl = ctrl_now;

        if auto_start_on && !any_hotkey_fired && (lmb_trigger || ctrl_trigger)
            && shared.read_or_recover().timer.state == OneVOneState::Armed
        {
            auto_start_gate.queue(current_epoch, Instant::now());
        }

        let perks_were_hidden = tab_hides_perks;
        if !dbd_fg {
            last_tab_held = None;
            tab_hides_perks = false;
        } else if tab_down {
            if !perks_were_hidden {
                last_verified_hex_hud = None;
                let mut s = shared.write_or_recover();
                s.hex.interrupt_observation();
                // Hide Teammate Perks & DS IMMEDIATELY on Tab press (BEFORE TabCapture runs!)
                // so right-of-avatar horizontal perks (`x = 330..644`) never overlap the Tab scoreboard!
                if !s.layout_studio_mode {
                    if let Some(rects) = push_teammate_perks(&s, &mut overlay_caches, &host, false, dbd_win) {
                        s.tp_overlay_rects = rects;
                    }
                    let (ds_rects, ds_expired) = push_ds(&s, &mut overlay_caches, &host, false, dbd_win, false);
                    if let Some(rects) = ds_rects {
                        s.ds_overlay_rects = rects;
                    }
                    if ds_expired != 0 {
                        s.ds.clear_expired_slots(ds_expired);
                    }
                }
            }
            last_tab_held = Some(Instant::now());
            tab_hides_perks = true;
        } else if tab_hides_perks
            && last_tab_held.is_some_and(|at| at.elapsed() >= Duration::from_millis(150))
        {
            // Safety fallback: prevent teammate perks from staying hidden if HUD scan misses after Tab closes.
            tab_hides_perks = false;
        }
        let tab_covering_hud = last_tab_held.is_some_and(|held| held.elapsed() < Duration::from_millis(60));
        let bw_running = bw_ctrl.lock_or_recover().is_running();
        if let Some(wr) = dbd_win.filter(|w| {
            dbd_fg && !tab_covering_hud && !bw_running && Instant::now() >= next_view_probe
                && (i64::from(w.width) * 9 - i64::from(w.height) * 16).abs() > 72
        }) {
            let sample = capturer.capture_rect(wr.x, wr.y, wr.width, wr.height);
            if sample.is_valid() && sample.captured_at.elapsed() <= Duration::from_millis(250) {
                let mut s = shared.write_or_recover();
                let viewport = wr.with_frame(&sample.into_game_view());
                if viewport != s.hud_window(Some(wr)).unwrap_or(wr) {
                    s.hud_view = (viewport != wr).then_some(viewport);
                    s.invalidate_vision();
                    s.log_capture_geometry(wr, wr.dpi());
                    last_status_frame_at = None;
                    auto_start_gate = AutoStartGate::default();
                    view_probe_stable = 0;
                } else {
                    view_probe_stable = view_probe_stable.saturating_add(1);
                }
            }
            let next_delay = if view_probe_stable >= 3 { 4000 } else { 750 };
            next_view_probe = Instant::now() + Duration::from_millis(next_delay);
        }
        if let Some(wr) = dbd_win.filter(|_| dbd_fg && !bw_running) {
            let (enabled, ui_scale_pct, revision, map_generation, map_ocr_lang_mode) = {
                let s = shared.read_or_recover();
                let map_generation = (s.cfg.map.enabled && s.cfg.map_detect_on_tab).then_some(s.map_requests.generation);
                let need_tab_perks = s.cfg.tp_enabled && !(s.tp.has_all_twelve_perks() && s.tp.scoreboard_read_complete());
                (
                    need_tab_perks || map_generation.is_some(),
                    s.cfg.ui_scale_pct,
                    s.tab_revision(),
                    map_generation,
                    s.cfg.map_ocr_lang_mode,
                )
            };
            if !enabled {
                seen_tab_revision = Some(revision);
                tab_capture.cancel(tab_held);
                tab_worker.clear_pending();
            } else {
                if seen_tab_revision != Some(revision) {
                    tab_capture.change_context(seen_tab_revision, revision, tab_held);
                    seen_tab_revision = Some(revision);
                    tab_worker.clear_pending();
                }
                tab_worker.sync_completed(&mut tab_capture);
                let now_tab = Instant::now();
                let probed_ms = if tab_tapped && !tab_held && !tab_capture.down {
                    // Ultra-quick Tab tap completed between 16ms ticks: register press + release cleanly!
                    let _ = tab_capture.poll_elapsed(now_tab, true);
                    tab_capture.poll_elapsed(now_tab, false)
                } else {
                    tab_capture.poll_elapsed(now_tab, tab_held)
                };
                if let Some(since_press_ms) = probed_ms {
                    // Bypass DXGI's 25ms frame cache AND reject pre-Tab `gpu_shadow` frames
                    // captured before `VK_TAB` was pressed so Tab #1 NEVER scans a stale gameplay frame!
                    let frame = capturer
                        .capture_rect_fresh_after(wr.x, wr.y, wr.width, wr.height, tab_capture.pending_since)
                        .into_game_view();
                    let valid = frame.is_valid();
                    tab_capture.note_probe_result(now_tab, valid, tab_held);
                    if valid || since_press_ms >= 200 {
                        tab_worker.submit(
                            TabJob {
                                revision,
                                map_generation,
                                map_ocr_lang_mode,
                                press_seq: tab_capture.press_seq,
                                since_press_ms,
                                ui_scale_pct,
                                frame,
                            },
                            tab_held,
                        );
                        tab_worker.sync_completed(&mut tab_capture);
                    }
                }
            }
        } else {
            tab_capture.cancel(tab_held);
            tab_worker.clear_pending();
        }

        let (bw_preview_on, fast_chase_scan, in_lobby_idle) = {
            let s = shared.read_or_recover();
            (
                s.cfg.bw_preview_enabled,
                dbd_fg && s.cfg.chase_timer.enabled && s.cfg.pablo_auto_timer,
                s.match_state.is_confirmed_lobby() && !s.chase_detector.in_chase,
            )
        };
        let client = dbd_win.filter(|_| dbd_fg && bw_preview_on && !bw_running)
            .map(|w| (w, shared.read_or_recover().vision_revision));
        if preview_client != client {
            preview_generation = preview_generation.wrapping_add(1);
            preview_client = client;
            bw_preview_had_center = false;
            last_bw_preview_scan = Instant::now() - Duration::from_secs(5);
            let mut s = shared.write_or_recover();
            if s.bw_preview.take().is_some() { s.overlays_dirty = true; }
        }
        if let Ok((generation, preview)) = preview_rx.try_recv() {
            preview_pending = false;
            if generation == preview_generation {
                bw_preview_had_center = preview.is_some();
                let mut s = shared.write_or_recover();
                s.overlays_dirty |= s.bw_preview.is_some() || preview.is_some();
                s.bw_preview = preview;
            }
        }
        // Release engine_loop's DXGI duplication session while Auto Bloodweb runs so the two
        // threads NEVER contend over Windows' per-output DXGI Desktop Duplication session cap!
        if bw_running && !prev_bw_running {
            capturer.reset_dxgi();
        }
        // Bloodweb only exists in Lobby (never in a match): immediately clean up lingering map callouts
        // and teammate perks if Auto Bloodweb starts or Bloodweb preview detects a live Bloodweb center!
        if (bw_running && !prev_bw_running) || (bw_preview_had_center && !prev_bw_preview_had_center) {
            let cleaned = {
                let mut s = shared.write_or_recover();
                s.cleanup_for_lobby_or_endgame(Instant::now(), "Обнаружено лобби (Кровавая паутина)")
            };
            if cleaned {
                request_ui_repaint_if_visible(&egui_ctx);
            }
        }
        prev_bw_running = bw_running;
        prev_bw_preview_had_center = bw_preview_had_center;

        // 5. Periodic HUD and OCR capture.
        if let Some(wr) = dbd_win {
            let viewport = shared.read_or_recover().hud_window(Some(wr)).unwrap_or(wr);
            // Sync live preview from BloodwebController while bot is actively running
            if bw_running && bw_preview_on {
                let prev = bw_ctrl.lock_or_recover().status.lock_or_recover().last_preview.clone()
                    .filter(|preview| (preview.0, preview.1, preview.2, preview.3)
                        == (wr.x, wr.y, wr.width, wr.height));
                let mut s = shared.write_or_recover();
                let changed = match (&prev, &s.bw_preview) {
                    (Some(next), Some(old)) => !Arc::ptr_eq(next, old),
                    (None, None) => false,
                    _ => true,
                };
                if changed {
                    s.bw_preview = prev;
                    s.overlays_dirty = true;
                }
            } else if !bw_preview_on && shared.read_or_recover().bw_preview.is_some() {
                let mut s = shared.write_or_recover();
                if s.bw_preview.take().is_some() {
                    s.overlays_dirty = true;
                }
            }

            let mut paired_hex_right: Option<Frame> = None;
            let hud_interval = if fast_chase_scan && !in_lobby_idle { 65 } else { 240 };
            // Never contend with Auto Bloodweb over DXGI desktop duplication while the bot is running in lobby.
            if !bw_running && last_hud_scan.elapsed() >= Duration::from_millis(hud_interval) {
                last_hud_scan = Instant::now();
                let now_ocr = Instant::now();
                let (
                    need_ds,
                    need_1v1,
                    need_tp,
                    chase_detect_on,
                    mut hud_scale,
                    auto_ocr,
                    force_ocr,
                    ocr_lang_mode,
                    need_bw_prev,
                    map_recognized,
                    new_match_window,
                    should_probe_title,
                    in_confirmed_lobby,
                    need_endgame_hud,
                    hex_enabled,
                ) = {
                    let s = shared.read_or_recover();
                    let chase_det = dbd_fg && s.cfg.chase_timer.enabled && s.cfg.pablo_auto_timer;
                    let n1v1 = dbd_fg && s.cfg.timer.enabled && s.cfg.timer_auto_mode;
                    let intro_cleanup = s.needs_intro_cleanup_probe();
                    let new_match_win =
                        s.match_state.hud_absent_since().is_some() || s.has_recent_new_match_gap(now_ocr);
                    // DBD Map Intro only appears in the first ~18s of a match; stop background lower-left
                    // probing once uninterrupted InMatch exceeds 25s (Tab and manual Ctrl+F8 stay active).
                    let past_intro_window = s.match_state.in_match_past_intro_window(now_ocr) && !new_match_win;
                    let map_probe = s.cfg.map.enabled
                        && s.cfg.map_auto_detect
                        && !past_intro_window
                        && (!s.match_state.map_read_for_match || new_match_win);
                    let end_hud = dbd_fg
                        && ((s.cfg.map.enabled && s.cfg.map_auto_hide_endgame)
                            || s.tp.has_any_match_state()
                            || s.ds.has_any_match_state()
                            || (s.cfg.ds.enabled && s.cfg.ds_always_show_slots)
                            || s.hex.is_active()
                            || s.timer.auto_round_in_progress()
                            || n1v1
                            || (s.cfg.chase_timer.enabled
                                && s.chase_timer.has_recorded_data()
                                && s.match_state.pablo_clear_due_at.is_none()));
                    (
                        dbd_fg && s.cfg.ds.enabled && s.cfg.ds_auto_detect,
                        n1v1,
                        dbd_fg && s.cfg.tp_enabled && !tab_covering_hud,
                        chase_det,
                        s.effective_hud_scale(),
                        // Map auto-detect runs when map overlay is enabled, or silently to clean up stale match state when disabled.
                        dbd_fg
                            && !tab_covering_hud
                            && ((s.cfg.map.enabled && s.cfg.map_auto_detect) || intro_cleanup),
                        s.force_ocr_now,
                        s.cfg.map_ocr_lang_mode,
                        dbd_fg
                            && s.cfg.bw_preview_enabled
                            && !bw_running
                            && !s.match_state.has_strong_match_hud(),
                        s.match_state.map_read_for_match,
                        new_match_win,
                        map_probe || intro_cleanup,
                        s.match_state.is_confirmed_lobby(),
                        end_hud,
                        dbd_fg && s.cfg.pablo_hex_tracker,
                    )
                };

                let regular_ocr = last_ocr_scan.elapsed() >= Duration::from_millis(1200);
                let probe_ms = if in_confirmed_lobby && !force_ocr { 1500 } else { 220 };
                let fast_probe = last_title_probe.elapsed() >= Duration::from_millis(probe_ms);
                let do_ocr = dbd_fg && !tab_covering_hud
                    && (force_ocr || (auto_ocr && should_probe_title && (regular_ocr || fast_probe)));
                let need_hud_strip = need_ds || need_1v1 || need_tp || chase_detect_on || need_endgame_hud || hex_enabled || auto_ocr;

                let bw_preview_interval = if bw_preview_had_center { 240 } else { 1100 };
                if need_bw_prev && !preview_pending && last_bw_preview_scan.elapsed() >= Duration::from_millis(bw_preview_interval) {
                    last_bw_preview_scan = Instant::now();
                    let frame = capturer.capture_rect(wr.x, wr.y, wr.width, wr.height);
                    if frame.is_valid() {
                        let cfg = shared.read_or_recover().cfg.clone();
                        preview_pending = preview_tx.try_send((preview_generation, frame, cfg)).is_ok();
                    }
                }

                let mut cached_end_roi: Option<Frame> = None;
                let mut lobby_play_bar = false;
                let mut menu_esc_bar = false;
                if need_hud_strip && !tab_covering_hud {
                    let capture_w = hud_capture_width(viewport.width, viewport.height);
                    let hex_due_now = hex_enabled
                        && !bw_running
                        && !hex_busy.load(Ordering::Acquire)
                        && Instant::now() >= next_hex_scan;
                    let full_hud_due = !fast_chase_scan
                        || last_full_hud_scan.elapsed() >= Duration::from_millis(220)
                        || !prev_hud_visible;
                    let endgame_due_soon = (need_1v1 || need_endgame_hud)
                        && last_endgame_scan.elapsed()
                            >= if prev_1v1_match_hud {
                                Duration::from_millis(2400)
                            } else {
                                Duration::from_millis(350)
                            };
                    let pablo_only_tick = fast_chase_scan
                        && chase_detect_on
                        && !full_hud_due
                        && !hex_due_now
                        && !in_confirmed_lobby
                        && !do_ocr
                        && !endgame_due_soon;
                    if pablo_only_tick {
                        // Intermediate 65ms Pablo chase tick: direct single-ROI DXGI copy (ZERO full-screen
                        // `CopyResource`) + live single-slot-0 glyph check (<0.1ms, zero stale status replay!),
                        // skipping full 4-slot DS/Obsession/nickname scans (~70% less load!).
                        let frame = capturer.capture_single_roi_poll(viewport.x, viewport.y, capture_w, viewport.height);
                        let frame_at = Instant::now();
                        if !frame.is_valid() {
                            if !fast_retry_used {
                                fast_retry_used = true;
                                last_hud_scan = Instant::now() - Duration::from_millis(40);
                            }
                        } else {
                            fast_retry_used = false;
                        }
                        let fresh_pablo_frame =
                            frame.is_valid() && frame.captured_at.elapsed() <= Duration::from_millis(300);
                        let (own_occluders, prev_hooked0) = if fresh_pablo_frame {
                            let s = shared.read_or_recover();
                            (s.own_hud_occluders_for(&frame), s.ds.hooked_slots()[0])
                        } else {
                            (Vec::new(), false)
                        };
                        let slot0_status = if fresh_pablo_frame {
                            hud_det.classify_slot0_masked(&frame, hud_scale, &own_occluders, prev_hooked0)
                        } else {
                            SurvivorHudStatus::Other
                        };
                        let mut s = shared.write_or_recover();
                        if s.cfg.chase_timer.enabled
                            && s.cfg.pablo_auto_timer
                            && (!fresh_pablo_frame || last_pablo_frame_at.is_none_or(|at| frame.captured_at > at))
                        {
                            if fresh_pablo_frame {
                                last_pablo_frame_at = Some(frame.captured_at);
                            }
                            let empty = Frame::empty();
                            let pablo_frame = if fresh_pablo_frame { &frame } else { &empty };
                            let sample_at = if fresh_pablo_frame { frame.captured_at } else { frame_at };
                            let (chase_ev, chase_diag) = s.chase_detector.update_with_health(
                                pablo_frame,
                                hud_scale,
                                prev_hud_visible,
                                slot0_status,
                                sample_at,
                            );
                            let log_on = s.cfg.diag_log_enabled;
                            let epoch = s.match_state.epoch;
                            s.diag_log.record_pablo_throttled(log_on, frame_at, epoch, chase_diag);
                            match chase_ev {
                                ChaseEvent::Started => {
                                    s.flush_pending_pablo_clear_for_new_match();
                                    let started_at = s.chase_detector.chase_started_at.unwrap_or(frame_at);
                                    s.overlays_dirty |= s.chase_timer.on_chase_started_at(started_at);
                                }
                                ChaseEvent::Ended(result) => {
                                    s.overlays_dirty |= s.chase_timer.on_chase_ended_after(result);
                                }
                                ChaseEvent::None => {}
                            }
                        }
                    } else {
                    last_full_hud_scan = Instant::now();
                    let frame = if hex_due_now {
                        let hw = hex_strip_width(viewport.width, viewport.height);
                        let (left, right) = capturer.capture_hud_strips_pair(
                            (viewport.x, viewport.y, capture_w, viewport.height),
                            (viewport.x + viewport.width - hw, viewport.y, hw, viewport.height),
                        );
                        if right.is_valid() {
                            paired_hex_right = Some(right.into_compact());
                        }
                        left
                    } else {
                        capturer.capture_hud_strip(viewport.x, viewport.y, capture_w, viewport.height)
                    };
                    let frame_at = Instant::now();
                    let fresh_hud = frame.is_valid() && frame.captured_at.elapsed() <= Duration::from_millis(300);
                    let new_hud_sample = fresh_hud && last_status_frame_at.is_none_or(|at| frame.captured_at > at);
                    if new_hud_sample {
                        last_status_frame_at = Some(frame.captured_at);
                    }
                    let (cfg_hud_scale, has_scale_override, own_occluders, prev_hooked, timer_needs_lobby_check) = {
                        let s = shared.read_or_recover();
                        (
                            s.cfg.hud_scale_pct,
                            s.detected_hud_scale_pct.is_some(),
                            s.own_hud_occluders_for(&frame),
                            s.ds.hooked_slots(),
                            s.timer.state != OneVOneState::Running || s.timer.auto_round_in_progress(),
                        )
                    };
                    // Instant (<0.05ms) check for DBD's bottom-left `< QUIT [ESC]` / `< BACK [ESC]` menu pill
                    // (Main Menu, Play Submenu, Lobby, Bloodweb, Store, Pause Menu — NEVER present in live gameplay!).
                    if new_hud_sample {
                        menu_esc_bar = is_menu_esc_bar(&frame);
                    }
                    // Instant (<0.15ms VRAM shadow) check for DBD's crimson bottom-right Lobby PLAY/READY button
                    // run ahead of scale-probe so lobby PLAY/READY screens skip 7-scale probing!
                    if new_hud_sample && ((need_1v1 && timer_needs_lobby_check) || in_confirmed_lobby || menu_esc_bar) {
                        let ex = viewport.x + (viewport.width as f32 * 0.70) as i32;
                        let ey = viewport.y + (viewport.height as f32 * 0.82) as i32;
                        let ew = (viewport.width - (ex - viewport.x)).max(1);
                        let eh = (viewport.height - (ey - viewport.y)).max(1);
                        let roi = capturer.read_last_shadow_roi(ex, ey, ew, eh);
                        if roi.is_valid() && roi.captured_at.elapsed() <= Duration::from_millis(400) {
                            lobby_play_bar = is_lobby_play_button_bar(&roi);
                            cached_end_roi = Some(roi);
                        }
                    }
                    let menu_or_lobby = menu_esc_bar || lobby_play_bar;
                    let (mut statuses, mut scores, mut slot_occluded, mut hud_vis, mut strong_hud, mut portrait_slots) = if new_hud_sample && !menu_or_lobby {
                        hud_det.scan_frame_with_portraits_masked_ex(&frame, hud_scale, &own_occluders, prev_hooked)
                    } else {
                        ([SurvivorHudStatus::Other; 4], [0.0; 4], [false; 4], false, false, 0)
                    };
                    let want_1v1_or_solo_hud = need_1v1 || hex_enabled || chase_detect_on;
                    let mut killer_hud_for_1v1 = new_hud_sample
                        && !menu_or_lobby
                        && want_1v1_or_solo_hud
                        && !hud_vis
                        && killer_match_hud_visible(&frame, hud_scale);
                    // 1v1 as Survivor has only 1 survivor portrait (bottom slot `REF_PORTRAIT_Y[3]` or slot 0)
                    // and no killer hook counter: confirm via portrait + nickname + bottom-left generator counter!
                    let mut one_surv_hud_for_1v1 = new_hud_sample
                        && !menu_or_lobby
                        && want_1v1_or_solo_hud
                        && !strong_hud
                        && !killer_hud_for_1v1
                        && hud_det.has_single_survivor_hud(&frame, hud_scale, &own_occluders);
                    let mut auto_detected_scale: Option<i32> = None;
                    if new_hud_sample && !menu_or_lobby {
                        if has_scale_override && last_pref_scale_recheck.elapsed() >= Duration::from_secs(5) {
                            last_pref_scale_recheck = Instant::now();
                            let (pref_st, pref_sc, pref_occ, pref_vis, pref_strong, pref_portraits) =
                                hud_det.scan_frame_with_portraits_masked_ex(&frame, cfg_hud_scale, &own_occluders, prev_hooked);
                            if pref_vis && pref_strong {
                                hud_scale = cfg_hud_scale;
                                statuses = pref_st;
                                scores = pref_sc;
                                slot_occluded = pref_occ;
                                hud_vis = true;
                                strong_hud = true;
                                portrait_slots = pref_portraits;
                                hud_miss_since = None;
                                weak_hud_since = None;
                                auto_detected_scale = Some(cfg_hud_scale);
                            }
                        }
                        if (hud_vis && strong_hud) || one_surv_hud_for_1v1 || killer_hud_for_1v1 {
                            hud_miss_since = None;
                            weak_hud_since = None;
                        } else {
                            let probe_now = Instant::now();
                            if hud_vis {
                                hud_miss_since = None;
                                weak_hud_since.get_or_insert(probe_now);
                            } else {
                                hud_miss_since.get_or_insert(probe_now);
                                weak_hud_since = None;
                            }
                            // Use wall-clock 2.5s (not frame count!) so fast 65ms Pablo polling
                            // on bright maps (Ormond snow) never flaps HUD scale every 650ms!
                            let miss_ready = hud_miss_since
                                .is_some_and(|t| probe_now.saturating_duration_since(t) >= Duration::from_millis(2500));
                            let weak_ready = weak_hud_since
                                .is_some_and(|t| probe_now.saturating_duration_since(t) >= Duration::from_millis(2500));
                            let scale_probe_cd = if in_confirmed_lobby {
                                Duration::from_secs(10)
                            } else {
                                Duration::from_secs(4)
                            };
                            if (miss_ready || weak_ready) && last_scale_probe.elapsed() >= scale_probe_cd {
                                last_scale_probe = probe_now;
                                if let Some((alt_scale, alt_st, alt_sc, alt_occ, alt_strong)) =
                                    hud_det.probe_alternate_hud_scale_masked(&frame, hud_scale, &own_occluders)
                                {
                                    hud_scale = alt_scale;
                                    statuses = alt_st;
                                    scores = alt_sc;
                                    slot_occluded = alt_occ;
                                    hud_vis = true;
                                    strong_hud = alt_strong;
                                    hud_miss_since = None;
                                    weak_hud_since = None;
                                    auto_detected_scale = Some(alt_scale);
                                    killer_hud_for_1v1 = false;
                                    one_surv_hud_for_1v1 = false;
                                }
                            }
                        }
                    }
                    let match_hud = hud_vis || killer_hud_for_1v1 || one_surv_hud_for_1v1;
                    let tp_needs_obs = need_tp && shared.read_or_recover().tp.has_unresolved_ambiguous_rows();
                    // Full HUD scan is already decoupled to 220-240ms (~4 Hz), so run live Obsession
                    // detection directly on each full HUD sample (never replay stale cached reads into `STABLE_READS = 2`!).
                    let obsession_slot = if new_hud_sample && match_hud && (need_ds || tp_needs_obs) {
                        hud_det.detect_obsession_slot_masked(&frame, hud_scale, &own_occluders)
                    } else {
                        None
                    };
                    let mut s = shared.write_or_recover();
                    if let Some(alt_scale) = auto_detected_scale {
                        let next_det = (alt_scale != s.cfg.hud_scale_pct).then_some(alt_scale);
                        if s.detected_hud_scale_pct != next_det {
                            s.detected_hud_scale_pct = next_det;
                            // Clear cached HUD portraits from the wrong scale so slot matching starts clean!
                            s.tp.clear_hud_portraits();
                            s.latest_tp_hud = None;
                            s.overlays_dirty = true;
                        }
                    }
                    if new_hud_sample {
                        last_verified_hex_hud = (!menu_or_lobby
                            && (strong_hud || one_surv_hud_for_1v1 || killer_hud_for_1v1))
                            .then_some(frame.captured_at);
                        // Always scan HUD glyph slots whenever any HUD-dependent overlay is active
                        // so `hud_vis` & `occluded_slots()` stay accurate for DS, 1v1, teammate perks and chase detection.
                        // A short key press can leave the game menu open. Wait for the HUD itself.
                        if match_hud && frame.captured_at.elapsed() <= Duration::from_millis(300) {
                            tab_hides_perks = false;
                        }
                        if !tab_hides_perks {
                            let obs = match_hud.then_some(HudObservation {
                                strong_4v1: strong_hud,
                                generic_4v1: hud_vis,
                                generic_4v1_portraits: portrait_slots >= 2,
                                killer_1v1: killer_hud_for_1v1,
                                single_surv_1v1: one_surv_hud_for_1v1,
                            });
                            let tr = s.match_state.observe_hud(obs, lobby_play_bar, frame.captured_at);
                            if tr.flush_pablo {
                                s.flush_pending_pablo_clear_for_new_match();
                            }
                            // Sustained HUD-absence fallback cleanup: if gameplay HUD has been gone >= 9.0s
                            // (longer than Esc menu visits / brief animations, while still cleaning up
                            // Main Menu / Loadout / missed Endgame OCR without persisting `map_hidden`!).
                            if tr.sustained_absence_due && !s.chase_detector.in_chase {
                                if s.enter_lobby_and_cleanup(
                                    frame.captured_at,
                                    LobbyReason::SustainedHudAbsence,
                                    "Матч завершён (HUD скрыт)",
                                ) {
                                    hud_overlays_dirty = true;
                                }
                            }
                        }
                        let strict_match_hud = s.match_state.has_strong_match_hud();
                        let prev_ds_sig = s.ds.state_signature();
                        let ds_dur = s.cfg.ds_duration_sec;
                        let ds_hud_vis = match_hud && !s.match_state.is_confirmed_lobby();
                        s.ds.set_duration_sec(ds_dur);
                        s.ds.update_full(statuses, scores, slot_occluded, ds_hud_vis, need_ds, obsession_slot);
                        if s.ds.state_signature() != prev_ds_sig || hud_vis != prev_hud_visible {
                            hud_overlays_dirty = true;
                        }

                        if need_1v1 && s.cfg.timer.enabled && s.cfg.timer_auto_mode {
                            if lobby_play_bar || menu_esc_bar {
                                s.match_state.invalidate_lobby_ocr_clear();
                                if s.timer.state == OneVOneState::Armed
                                    || (lobby_play_bar && s.timer.auto_round_in_progress())
                                {
                                    s.timer.cancel_auto_round_on_match_end();
                                    s.overlays_dirty = true;
                                }
                            }
                            // 4-layer Menu/Lobby protection: require confirmed strong in-match HUD,
                            // NO bottom-left `< QUIT/BACK [ESC]` menu pill, NO bottom-right crimson
                            // Lobby PLAY/READY button, AND fresh WinRT OCR confirmation before 1v1 can arm or fire!
                            let lobby_ocr_verified_clear = s.is_lobby_ocr_clear_for_1v1();
                            let ready = auto_start_on
                                && strict_match_hud
                                && !lobby_play_bar
                                && !menu_esc_bar
                                && lobby_ocr_verified_clear
                                && !s.match_state.is_confirmed_lobby()
                                && !s.ds.any_down_for_1v1
                                && !statuses.iter().any(|status| status.is_down_for_1v1())
                                && frame.captured_at.elapsed() <= Duration::from_millis(300);
                            let ep = s.match_state.epoch;
                            let start_at = auto_start_gate.observe(ep, frame.captured_at, ready);
                            if auto_start_gate.can_queue(ep, frame_at)
                                && s.timer.auto_arm_if_ready(frame.captured_at)
                            {
                                s.overlays_dirty = true;
                            }
                            if let Some(input_at) = start_at {
                                if s.timer.trigger_auto_start_at(input_at) {
                                    s.overlays_dirty = true;
                                }
                            }
                            // Stop ONLY on a fresh rising-edge down/carry/hook (never on already-dead teammates!)
                            if s.timer.state == OneVOneState::Running && s.ds.any_new_down_for_1v1 {
                                let auto_sc = s.cfg.auto_score_enabled;
                                let min_sc = s.cfg.auto_score_threshold_sec;
                                s.overlays_dirty |= s.timer.stop_on_down(auto_sc, min_sc, frame.captured_at);
                            }
                        }

                        if need_tp {
                            // Never extract HUD portraits or cache HUD frames while `MatchPhase` is confirmed Lobby:
                            // prevents Lobby/campfire pixels from polluting `hud_portraits`, triggering Lobby cleanup
                            // epoch storms, and breaking first-Tab portrait matching!
                            if hud_vis && !s.match_state.is_confirmed_lobby() {
                                if !s.tp.all_teammates_assigned()
                                    && frame.captured_at.elapsed() <= Duration::from_millis(300)
                                    && (s.latest_tp_hud.is_none() || last_tp_hud_copy.elapsed() >= Duration::from_millis(350))
                                {
                                    let rev = s.tab_revision();
                                    let h_scale = (frame.height as f32 / 1080.0)
                                        * (hud_scale as f32 / 100.0).clamp(0.65, 1.15);
                                    let name_band_x0 = (180.0 * h_scale).round() as i32;
                                    let name_band_x1 = (404.0 * h_scale).round() as i32;
                                    let new_occludes_names = own_occluders
                                        .iter()
                                        .any(|&(rx, _, rw, _)| rx < name_band_x1 && rx + rw > name_band_x0);
                                    let keep_existing_clean = new_occludes_names
                                        && s.latest_tp_hud.as_ref().is_some_and(|(old_rev, _, old_scale, old_occ)| {
                                            *old_rev == rev && *old_scale == hud_scale && old_occ.is_empty()
                                        });
                                    if !keep_existing_clean {
                                        last_tp_hud_copy = Instant::now();
                                        let compact = frame.clone().into_compact();
                                        s.latest_tp_hud = Some((rev, compact, hud_scale, own_occluders.clone()));
                                    }
                                }
                                let mut occluded = s.ds.occluded_slots();
                                if !own_occluders.is_empty() {
                                    let res_k = frame.height as f32 / 1080.0;
                                    let hud_s = (hud_scale as f32 / 100.0).clamp(0.65, 1.15);
                                    let h_scale = res_k * hud_s;
                                    let px = (128.0 * h_scale).round() as i32;
                                    let pr = (28.0 * h_scale).round() as i32;
                                    const REF_Y: [f32; 4] = [454.0, 543.0, 630.0, 719.0];
                                    for slot in 0..4 {
                                        let py = ((1075.0 - hud_s * (1075.0 - REF_Y[slot])) * res_k).round() as i32;
                                        if own_occluders.iter().any(|&(rx, ry, rw, rh)| {
                                            px - pr < rx + rw && px + pr > rx && py - pr < ry + rh && py + pr > ry
                                        }) {
                                            occluded[slot] = true;
                                        }
                                    }
                                }
                                // Throttle pre-Tab portrait caching to 400ms once portraits are already warm
                                // (zero slowdown once Tab is pressed or portraits are warming up!).
                                let portrait_scan_due = s.tp.has_match_perks()
                                    || !s.tp.has_warm_hud_portraits()
                                    || last_tp_portrait_scan.elapsed() >= Duration::from_millis(400);
                                let tp_portrait_changed = if portrait_scan_due {
                                    last_tp_portrait_scan = Instant::now();
                                    s.tp.update_hud_portraits(&frame, hud_scale, occluded)
                                } else {
                                    false
                                };
                                let tp_changed = tp_portrait_changed | s.tp.update_hud_obsession(obsession_slot);
                                if tp_changed {
                                    hud_overlays_dirty = true;
                                    let (assigned_perks, assigned_teammates, hud_known_slots) = s.tp.hud_summary();
                                    let log_on = s.cfg.diag_log_enabled;
                                    let epoch = s.match_state.epoch;
                                    let ui_pct = s.cfg.ui_scale_pct;
                                    s.diag_log.record_tab(
                                        log_on,
                                        TabDiagEntry {
                                            match_epoch: epoch,
                                            since_press_ms: 0,
                                            read_ms: 0,
                                            frame_w: frame.width,
                                            frame_h: frame.height,
                                            ui_scale_pct: ui_pct,
                                            fitted_scale: None,
                                            read_perks: 0,
                                            assigned_perks,
                                            assigned_teammates,
                                            hud_known_slots,
                                            outcome: TabOutcome::Assigned,
                                        },
                                    );
                                }
                                // Lazy HUD nickname OCR retry every ~1.2s if duplicate-portrait rows remain
                                // unbound (e.g. initial HUD snapshot was unreadable over blinding snow!).
                                if last_lazy_tp_ocr.elapsed() >= Duration::from_millis(1200) {
                                    if let Some((tab_names, row_mask, taken_hud_slots)) =
                                        s.tp.pending_lazy_name_ocr_spec()
                                    {
                                        last_lazy_tp_ocr = Instant::now();
                                        let compact = frame.clone().into_compact();
                                        tab_worker.submit_lazy_hud_names(LazyHudNameJob {
                                            revision: s.tab_revision(),
                                            hud: compact,
                                            hud_scale,
                                            tab_names,
                                            row_mask,
                                            taken_hud_slots,
                                            excluded_rects: own_occluders.clone(),
                                        });
                                    }
                                }
                            }
                        }

                        prev_hud_visible = hud_vis;
                        prev_1v1_match_hud = strict_match_hud && !lobby_play_bar;
                    }
                    if fast_chase_scan && !frame.is_valid() {
                        // Single-shot quick retry after a transient DXGI timeout (never spin at 40 Hz on static/wedged frames).
                        if !fast_retry_used {
                            fast_retry_used = true;
                            last_hud_scan = Instant::now() - Duration::from_millis(40);
                        }
                    } else {
                        fast_retry_used = false;
                    }
                    let fresh_pablo_frame = fresh_hud;
                    if chase_detect_on
                        && s.cfg.chase_timer.enabled
                        && s.cfg.pablo_auto_timer
                        && (!s.match_state.is_confirmed_lobby() || s.chase_detector.in_chase)
                        && (!fresh_pablo_frame || last_pablo_frame_at.is_none_or(|at| frame.captured_at > at))
                    {
                        if fresh_pablo_frame {
                            last_pablo_frame_at = Some(frame.captured_at);
                        }
                        let empty = Frame::empty();
                        let pablo_frame = if fresh_pablo_frame { &frame } else { &empty };
                        let sample_at = if fresh_pablo_frame { frame.captured_at } else { frame_at };
                        let (chase_ev, chase_diag) = s.chase_detector.update_with_health(
                            pablo_frame, hud_scale, hud_vis, statuses[0], sample_at,
                        );
                        let log_on = s.cfg.diag_log_enabled;
                        let epoch = s.match_state.epoch;
                        s.diag_log.record_pablo_throttled(log_on, frame_at, epoch, chase_diag);
                        match chase_ev {
                            ChaseEvent::Started => {
                                s.flush_pending_pablo_clear_for_new_match();
                                let started_at = s.chase_detector.chase_started_at.unwrap_or(frame_at);
                                s.overlays_dirty |= s.chase_timer.on_chase_started_at(started_at);
                            }
                            ChaseEvent::Ended(result) => {
                                s.overlays_dirty |= s.chase_timer.on_chase_ended_after(result);
                            }
                            ChaseEvent::None => {}
                        }
                    }
                    }
                }

                // Detect match end / lobby FIRST when full in-match HUD is absent, AND also
                // proactively verify bottom-right is NOT a Lobby screen whenever 1v1 auto-start is Idle/Armed!
                let mut endgame_queued = false;
                let (want_1v1_lobby_check, want_endgame_cleanup, lobby_clear_fresh, has_strong_match_hud) = {
                    let s = shared.read_or_recover();
                    let pablo_needs_post_match_clear = s.cfg.chase_timer.enabled
                        && s.chase_timer.has_recorded_data()
                        && s.match_state.pablo_clear_due_at.is_none();
                    let cleanup = needs_endgame_ocr(
                        should_hide_map_at_end(&s.cfg, s.loaded_map.is_some() || s.map_requests.pending),
                        s.tp.has_any_match_state(),
                        s.chase_detector.in_chase,
                    ) || s.ds.has_any_match_state()
                        || s.timer.auto_round_in_progress()
                        || (need_1v1 && s.timer.state == OneVOneState::Armed)
                        || pablo_needs_post_match_clear
                        || s.hex.is_active();
                    let v1_check = need_1v1
                        && s.cfg.timer.enabled
                        && s.cfg.timer_auto_mode
                        && (s.timer.state != OneVOneState::Running || s.timer.auto_round_in_progress());
                    (
                        v1_check,
                        cleanup,
                        s.is_lobby_ocr_clear_for_1v1(),
                        s.match_state.has_strong_match_hud(),
                    )
                };
                // Keep steady 1v1 lobby-clear refresh (2600ms) strictly below `LOBBY_OCR_CLEAR_TTL` (4000ms)
                // so 1v1 auto-start NEVER suffers periodic expiry blackouts!
                let endgame_interval = if prev_1v1_match_hud && lobby_clear_fresh && !lobby_play_bar {
                    Duration::from_millis(2600)
                } else {
                    Duration::from_millis(380)
                };
                let skip_confirmed_lobby_bar = in_confirmed_lobby && !want_endgame_cleanup && lobby_play_bar;
                let check_endgame = dbd_fg
                    && !tab_covering_hud
                    && !skip_confirmed_lobby_bar
                    && last_endgame_scan.elapsed() >= endgame_interval
                    && (want_1v1_lobby_check || (!has_strong_match_hud && want_endgame_cleanup));
                if check_endgame {
                    let epoch = {
                        let s = shared.read_or_recover();
                        (s.match_state.epoch, s.vision_revision)
                    };
                    let end_roi = match cached_end_roi.take() {
                        Some(roi) => roi,
                        None => {
                            let ex = viewport.x + (viewport.width as f32 * 0.70) as i32;
                            let ey = viewport.y + (viewport.height as f32 * 0.82) as i32;
                            let ew = (viewport.width - (ex - viewport.x)).max(1);
                            let eh = (viewport.height - (ey - viewport.y)).max(1);
                            capturer.read_last_shadow_roi(ex, ey, ew, eh)
                        }
                    };
                    if end_roi.is_valid() && end_roi.captured_at.elapsed() <= Duration::from_millis(400) {
                        last_endgame_scan = Instant::now();
                        let end_sig = roi_diff_signature(&end_roi);
                        // Never dedup away a 1v1 lobby-clear heartbeat that is close to expiring (`2200ms`).
                        let dedup_window = if want_1v1_lobby_check {
                            Duration::from_millis(2200)
                        } else {
                            Duration::from_millis(2500)
                        };
                        let end_unchanged = last_endgame_sig.is_some_and(|(ep, rev, sig, at)| {
                            ep == epoch.0
                                && rev == epoch.1
                                && sig == end_sig
                                && at.elapsed() < dedup_window
                        });
                        if !end_unchanged {
                            let total_px = (end_roi.width * end_roi.height).max(1);
                            let mut bright_white = 0u32;
                            for row in end_roi.rows() {
                                for px in row.chunks_exact(4).step_by(2) {
                                    let min_c = px[0].min(px[1]).min(px[2]);
                                    let max_c = px[0].max(px[1]).max(px[2]);
                                    // Widened chroma tolerance keeps warm/cool tinted
                                    // CONTINUE / PLAY / READY / ГОТОВО buttons detected!
                                    if min_c >= 115 && (max_c - min_c) <= 85 {
                                        bright_white += 1;
                                    }
                                }
                            }
                            let white_frac = (bright_white as f32 * 2.0) / total_px as f32;
                            // 0.001..=0.85 supports 70-80% UI scale, ultrawide, dimmed tally CONTINUE, and bright lobbies.
                            // Always pass `lang_mode = 0` (all installed languages) so EN-only map OCR never blocks RU UI or vice versa!
                            if (0.001..=0.85).contains(&white_frac) {
                                last_endgame_sig = Some((epoch.0, epoch.1, end_sig, Instant::now()));
                                queue_endgame_sample(&ocr_tx, end_roi, 0, epoch);
                                endgame_queued = true;
                            } else if menu_esc_bar {
                                // Main Menu has an empty bottom-right corner (`QUIT [ESC]` sits bottom-left):
                                // verify bottom-left via Endgame OCR so Main Menu immediately transitions to Lobby!
                                let lx = viewport.x + (viewport.width as f32 * 0.025) as i32;
                                let ly = viewport.y + (viewport.height as f32 * 0.89) as i32;
                                let lw = (viewport.width as f32 * 0.19).round().max(80.0) as i32;
                                let lh = (viewport.height - (ly - viewport.y)).max(1);
                                let esc_roi = capturer.read_last_shadow_roi(lx, ly, lw, lh);
                                if esc_roi.is_valid() && esc_roi.captured_at.elapsed() <= Duration::from_millis(400) {
                                    let esc_sig = roi_diff_signature(&esc_roi);
                                    last_endgame_sig = Some((epoch.0, epoch.1, esc_sig, Instant::now()));
                                    queue_endgame_sample(&ocr_tx, esc_roi, 0, epoch);
                                    endgame_queued = true;
                                }
                            } else if !lobby_play_bar && !is_lobby_play_button_bar(&end_roi) {
                                // Do NOT stamp `last_endgame_sig` on a blank/black transition frame so a
                                // fading `"CONTINUE"` button is caught immediately on the next tick!
                                let mut s = shared.write_or_recover();
                                s.match_state.note_lobby_ocr_clear(epoch.0, end_roi.captured_at);
                            }
                        }
                    }
                }

                let mut map_queued = false;
                if !endgame_queued {
                    if let Some((frame, mode, selection, epoch)) = deferred_title.take() {
                        let mut s = shared.write_or_recover();
                        if auto_ocr && !force_ocr && ((s.cfg.map.enabled && s.cfg.map_auto_detect) || s.needs_intro_cleanup_probe())
                            && s.map_requests.generation == selection && s.vision_revision == epoch.1
                            && s.cfg.map_ocr_lang_mode == mode
                            && s.accepts_map_capture(epoch.0, &frame, false)
                            && frame.captured_at.elapsed() <= Duration::from_secs(2)
                        {
                            let mut deferred_manual = false;
                            match queue_map_ocr(&ocr_tx, frame.clone(), mode, selection, epoch, &mut deferred_manual) {
                                Ok(true) => {
                                    last_title_frame = Some(frame.captured_at);
                                    last_ocr_scan = Instant::now();
                                    map_queued = true;
                                }
                                Ok(false) => deferred_title = Some((frame, mode, selection, epoch)),
                                Err(()) => s.ocr_status = "Поток распознавания остановлен".into(),
                            }
                        }
                    }
                }
                if do_ocr && (force_ocr || !endgame_queued) && !map_queued && deferred_title.is_none() {
                    last_title_probe = Instant::now();
                    let (generation_before, epoch) = {
                        let s = shared.read_or_recover();
                        (s.map_requests.generation, (s.match_state.epoch, s.vision_revision))
                    };
                    let (x, y, w, h) = crate::map_overlay::map_intro_region(viewport.width, viewport.height);
                    let roi = if force_ocr {
                        // Manual Ctrl+F8 must bypass the cached shadow frame so the live screen is always scanned.
                        capturer.capture_rect_fresh(viewport.x + x, viewport.y + y, w, h)
                    } else {
                        capturer.read_last_shadow_roi(viewport.x + x, viewport.y + y, w, h)
                    };
                    let fresh = roi.is_valid() && roi.captured_at.elapsed() <= Duration::from_millis(400)
                        && (force_ocr || last_title_frame != Some(roi.captured_at));
                    let intro_sig = if fresh { roi_diff_signature(&roi) } else { 0 };
                    let intro_unchanged = !force_ocr
                        && last_intro_sig.is_some_and(|(ep, rev, sig, at)| {
                            ep == epoch.0
                                && rev == epoch.1
                                && sig == intro_sig
                                && at.elapsed() < Duration::from_millis(1800)
                        });
                    let has_title = fresh && !intro_unchanged && crate::map_overlay::may_contain_intro_title(&roi);
                    let allow_regular_fallback = !in_confirmed_lobby && !intro_unchanged && (!map_recognized || new_match_window) && regular_ocr;
                    if fresh && (force_ocr || allow_regular_fallback || has_title) {
                        let mut s = shared.write_or_recover();
                        let captured_at = roi.captured_at;
                        if force_ocr == s.force_ocr_now && s.cfg.map_ocr_lang_mode == ocr_lang_mode
                            && (force_ocr || (s.cfg.map.enabled && s.cfg.map_auto_detect) || s.needs_intro_cleanup_probe())
                        {
                        match queue_map_ocr(&ocr_tx, roi.clone(), ocr_lang_mode, generation_before, epoch, &mut s.force_ocr_now) {
                            Ok(true) => {
                                last_title_frame = Some(captured_at);
                                // Only stamp `last_intro_sig` when a real title candidate was present so
                                // dark pre-fade loading frames never suppress an incoming Map Intro fade-in!
                                if has_title {
                                    last_intro_sig = Some((epoch.0, epoch.1, intro_sig, Instant::now()));
                                }
                                last_ocr_scan = Instant::now();
                            }
                            Ok(false) => {
                                if has_title && !s.force_ocr_now {
                                    deferred_title = Some((roi, ocr_lang_mode, generation_before, epoch));
                                }
                            }
                            Err(()) => s.ocr_status = "Поток распознавания остановлен".into(),
                        }
                        }
                    }
                }
            }

            // Keep scanning the right side if the left HUD detector briefly loses the team.
            // Skip right-strip capture completely while Hex worker is busy running WinRT OCR.
            let now = Instant::now();
            if dbd_fg && !tab_covering_hud && !bw_running && now >= next_hex_scan && !hex_busy.load(Ordering::Acquire) {
                let hex_job = {
                    let s = shared.read_or_recover();
                    s.cfg.pablo_hex_tracker.then(|| {
                        let recent = s.match_state.hex_match_hud_recent(now);
                        (
                            (s.match_state.epoch, s.vision_revision, s.hex_revision),
                            s.effective_hud_scale(),
                            recent,
                            s.hex.is_active(),
                            s.hex.needs_name(),
                            s.hex_overlay_rect,
                        )
                    })
                };
                if let Some((revision, scale, recent, active, needs_name, own_hex_rect)) = hex_job {
                    let right = paired_hex_right.take().unwrap_or_else(|| {
                        let width = hex_strip_width(viewport.width, viewport.height);
                        capturer.capture_hud_strip(
                            viewport.x + viewport.width - width, viewport.y, width, viewport.height)
                    });
                    let verified_hud = last_verified_hex_hud.is_some_and(|at| {
                        right.captured_at.max(at).duration_since(right.captured_at.min(at)) <= Duration::from_millis(300)
                    });
                    let queued = if usable_hex_strip(&right) && !hex_busy.swap(true, Ordering::AcqRel) {
                        if hex_tx.try_send((revision, right, scale, recent, verified_hud, needs_name, own_hex_rect)).is_ok() {
                            true
                        } else {
                            hex_busy.store(false, Ordering::Release);
                            false
                        }
                    } else {
                        false
                    };
                    let delay = if queued {
                        if needs_name { 200 } else if recent || active { 250 } else { 750 }
                    } else {
                        75
                    };
                    next_hex_scan = now + Duration::from_millis(delay);
                } else {
                    next_hex_scan = now + Duration::from_millis(250);
                }
            }
        }

        // 6. HUD changes refresh only the overlays positioned or populated by that HUD.
        let perks_visibility_changed = perks_were_hidden != tab_hides_perks;
        let (full_dirty, tick_timer, cur_1v1_sec, tick_chase_timer, cur_pablo_sec, tick_ds, tick_map) = {
            let s = shared.read_or_recover();
            let now_tick = Instant::now();
            let timer_running = s.cfg.timer.enabled && s.timer.state == OneVOneState::Running;
            let cur_1v1 = timer_running.then(|| s.timer.elapsed().max(0.0).floor() as u64);
            let need_timer_tick = timer_running
                && if s.cfg.timer_show_ms {
                    last_timer_push.elapsed() >= Duration::from_millis(50)
                } else {
                    cur_1v1 != last_1v1_sec
                };
            let pablo_running = s.cfg.chase_timer.enabled && s.chase_timer.running;
            let cur_pablo = pablo_running.then(|| s.chase_timer.current_sec().max(0.0).floor() as u64);
            let need_pablo_tick = pablo_running
                && if s.cfg.timer_show_ms {
                    last_chase_timer_push.elapsed() >= Duration::from_millis(50)
                } else {
                    cur_pablo != last_pablo_sec
                };
            // Track confirmed-Lobby AND 1.5s `!hud_visible` hide grace transitions so Hooked DS
            // badges and Teammate Perks refresh immediately on `Lobby -> InMatch` AND hide right at 1.5s!
            let in_lobby_now = s.match_state.is_confirmed_lobby();
            let ds_grace_expired = s.ds.has_visible_state()
                && (in_lobby_now
                    || s.match_state.hud_absent_for(MatchState::ESC_HUD_GRACE, now_tick)
                    || s.ds.hud_hidden_for(MatchState::ESC_HUD_GRACE));
            let tp_grace_expired = s.tp.has_match_perks()
                && (in_lobby_now || s.match_state.hud_absent_for(MatchState::ESC_HUD_GRACE, now_tick));
            if ds_grace_expired != prev_ds_hud_grace_expired || tp_grace_expired != prev_tp_hud_grace_expired {
                prev_ds_hud_grace_expired = ds_grace_expired;
                prev_tp_hud_grace_expired = tp_grace_expired;
                hud_overlays_dirty = true;
            }
            let ds_active_now = s.cfg.ds.enabled && s.ds.any_active();
            if ds_active_now != prev_ds_any_active {
                prev_ds_any_active = ds_active_now;
                // Guarantees the final post-fade hide push fires right after the last DS timer expires.
                hud_overlays_dirty = true;
            }
            (
                s.overlays_dirty,
                need_timer_tick,
                cur_1v1,
                need_pablo_tick,
                cur_pablo,
                ds_active_now && last_ds_push.elapsed() >= Duration::from_millis(125),
                (!s.cfg.only_when_dbd_active || dbd_fg_for_overlays || s.any_edit_mode())
                    && (s.layout_studio_mode || (s.cfg.map.enabled && (!s.cfg.map_hidden || s.cfg.edit_mode)))
                    && s.loaded_map.as_ref().zip(overlay_caches.map_render_cache.as_ref()).is_some_and(|(map, (key, ..))| {
                        key.loaded.as_ref().is_some_and(|(_, _, frame)| *frame != map.picture.playback(now_tick).0)
                    }),
            )
        };

        if full_dirty {
            last_timer_push = Instant::now();
            last_chase_timer_push = Instant::now();
            last_ds_push = Instant::now();
            last_1v1_sec = cur_1v1_sec;
            last_pablo_sec = cur_pablo_sec;
            push_all_overlays(&shared, &mut overlay_caches, &host, dbd_fg_for_overlays, dbd_win, tab_hides_perks);
            request_ui_repaint_if_visible(&egui_ctx);
        } else {
            if cur_1v1_sec.is_none() {
                last_1v1_sec = None;
            }
            if cur_pablo_sec.is_none() {
                last_pablo_sec = None;
            }
            if tick_map {
                let s = shared.read_or_recover();
                let game = s.hud_window(dbd_win);
                let allow_vis = !s.cfg.only_when_dbd_active || dbd_fg_for_overlays || s.any_edit_mode();
                push_map_overlay(&s, &mut overlay_caches, &host, allow_vis, game);
            }
            if tick_timer {
                last_timer_push = Instant::now();
                last_1v1_sec = cur_1v1_sec;
                push_timer_only(&shared, &host, dbd_fg_for_overlays, dbd_win);
            }
            if tick_chase_timer {
                last_chase_timer_push = Instant::now();
                last_pablo_sec = cur_pablo_sec;
                push_chase_timer_only(&shared, &host, dbd_fg_for_overlays, dbd_win);
            }
            if hud_overlays_dirty || tick_ds || perks_visibility_changed {
                last_ds_push = Instant::now();
                let (ds_rects_upd, ds_expired_mask, tp_rects_upd) = {
                    let s = shared.read_or_recover();
                    let allow_vis = !s.cfg.only_when_dbd_active || dbd_fg_for_overlays || s.any_edit_mode();
                    let perks_vis = !tab_hides_perks || s.layout_studio_mode;
                    let (ds_upd, ds_exp) = if hud_overlays_dirty || perks_visibility_changed || (allow_vis && (s.cfg.ds.enabled || s.layout_studio_mode)) {
                        push_ds(&s, &mut overlay_caches, &host, allow_vis && perks_vis, dbd_win, perks_vis)
                    } else {
                        (None, 0)
                    };
                    let tp_upd = if hud_overlays_dirty || perks_visibility_changed {
                        push_teammate_perks(&s, &mut overlay_caches, &host, allow_vis && perks_vis, dbd_win)
                    } else {
                        None
                    };
                    (ds_upd, ds_exp, tp_upd)
                };
                if ds_rects_upd.is_some() || ds_expired_mask != 0 || tp_rects_upd.is_some() {
                    let mut s = shared.write_or_recover();
                    if let Some(rects) = ds_rects_upd {
                        s.ds_overlay_rects = rects;
                    }
                    if ds_expired_mask != 0 {
                        s.ds.clear_expired_slots(ds_expired_mask);
                    }
                    if let Some(rects) = tp_rects_upd {
                        s.tp_overlay_rects = rects;
                    }
                }
                if hud_overlays_dirty || perks_visibility_changed {
                    request_ui_repaint_if_visible(&egui_ctx);
                }
            }
        }

        let (enabled, excluded, material, idle_sleep) = {
            let s = shared.read_or_recover();
            let active_tick = (s.cfg.timer.enabled && s.timer.state == OneVOneState::Running)
                || (s.cfg.chase_timer.enabled && s.chase_timer.running)
                || (s.cfg.ds.enabled && s.ds.any_active_for(s.cfg.ds_duration_sec))
                || s.any_edit_mode()
                || s.overlays_dirty;
            (
                s.cfg.ui_theme.is_glass() && s.cfg.optical_streak,
                s.cfg.exclude_from_capture,
                s.cfg.optical_material(),
                dbd_win.is_none() && !bw_running && !active_tick && !full_dirty,
            )
        };
        crate::glass_scene::sync_menu_capture_affinity(excluded);
        host.optical.update(enabled, excluded, dbd_win.filter(|_| dbd_fg), material);
        std::thread::sleep(Duration::from_millis(if idle_sleep { 50 } else { 16 }));
    }
}
