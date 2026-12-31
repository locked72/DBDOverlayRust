use super::super::*;
use super::hud::HudScanContext;
use super::{roi_diff_signature, EngineState, TickInput};

impl EngineState {
    pub(super) fn run_endgame_and_map_ocr(
        &mut self,
        tick: &TickInput,
        vp: GameViewport,
        ctx: &mut HudScanContext,
    ) {
        // Detect match end / lobby FIRST when full in-match HUD is absent, AND also
        // proactively verify bottom-right is NOT a Lobby screen whenever 1v1 auto-start is Idle/Armed!
        let mut endgame_queued = false;
        let (
            want_1v1_lobby_check,
            want_endgame_cleanup,
            lobby_clear_fresh,
            has_strong_match_hud,
            retained_strong_masked,
        ) = {
            let s = self.shared.read_or_recover();
            let pablo_needs_post_match_clear = s.cfg.chase_timer.enabled
                && s.chase_timer.has_recorded_data()
                && s.match_state.pablo_clear_due_at.is_none();
            let cleanup = needs_endgame_ocr(
                should_hide_map_at_end(&s.cfg, s.loaded_map.is_some() || s.map_requests.pending),
                s.tp.has_any_match_state(),
                s.chase_detector.in_chase,
            ) || s.ds.has_any_match_state()
                || s.timer.auto_round_in_progress()
                || (ctx.need_1v1 && s.timer.state == OneVOneState::Armed)
                || pablo_needs_post_match_clear
                || s.hex.is_active();
            let v1_check = ctx.need_1v1
                && s.cfg.timer.enabled
                && s.cfg.timer_auto_mode
                && (s.timer.state != OneVOneState::Running || s.timer.auto_round_in_progress());
            (
                v1_check,
                cleanup,
                s.is_lobby_ocr_clear_for_1v1(),
                s.match_state.has_strong_match_hud(),
                s.tab_hides_perks || s.hud_self_occluded,
            )
        };
        // Keep steady 1v1 lobby-clear refresh (2600ms) strictly below `LOBBY_OCR_CLEAR_TTL` (4000ms)
        // so 1v1 auto-start NEVER suffers periodic expiry blackouts!
        let endgame_interval = if self.prev_1v1_match_hud && lobby_clear_fresh && !ctx.lobby_play_bar {
            Duration::from_millis(2600)
        } else {
            Duration::from_millis(380)
        };
        let skip_confirmed_lobby_bar = ctx.in_confirmed_lobby && !want_endgame_cleanup && ctx.lobby_play_bar;
        let check_endgame = tick.dbd_fg
            && !tick.tab_covering_hud
            && !skip_confirmed_lobby_bar
            && self.last_endgame_scan.elapsed() >= endgame_interval
            && (want_1v1_lobby_check
                || ((!has_strong_match_hud || retained_strong_masked) && want_endgame_cleanup));
        let roi_from_tab = |roi: &Frame| -> bool {
            tick.last_tab_held
                .is_some_and(|held| roi.captured_at <= held + Duration::from_millis(260))
        };
        if check_endgame {
            let epoch = {
                let s = self.shared.read_or_recover();
                (s.match_state.epoch, s.vision_revision)
            };
            let end_roi = match ctx.cached_end_roi.take() {
                Some(roi) => roi,
                None if !self.capturer.using_dxgi => {
                    let ex = (vp.logical_w as f32 * 0.70) as i32;
                    let ey = (vp.logical_h as f32 * 0.82) as i32;
                    let ew = (vp.logical_w - ex).max(1);
                    let eh = (vp.logical_h - ey).max(1);
                    let (px, py, pw, ph) = vp.logical_to_phys_rect(ex, ey, ew, eh);
                    vp.normalize_roi_frame(self.capturer.read_last_shadow_roi(px, py, pw, ph), ex, ey, ew, eh)
                }
                None => Frame::empty(),
            };
            let dedup_window = if want_1v1_lobby_check {
                Duration::from_millis(2200)
            } else {
                Duration::from_millis(2500)
            };
            if end_roi.is_valid()
                && !roi_from_tab(&end_roi)
                && end_roi.captured_at.elapsed() <= Duration::from_millis(400)
            {
                self.last_endgame_scan = Instant::now();
                let end_sig = roi_diff_signature(&end_roi);
                let end_unchanged = self.last_endgame_sig.is_some_and(|(ep, rev, sig, at)| {
                    ep == epoch.0 && rev == epoch.1 && sig == end_sig && at.elapsed() < dedup_window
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
                        self.last_endgame_sig = Some((epoch.0, epoch.1, end_sig, Instant::now()));
                        queue_endgame_sample(&self.ocr_tx, end_roi, 0, epoch);
                        endgame_queued = true;
                    } else if !ctx.menu_esc_bar
                        && !ctx.lobby_play_bar
                        && !is_lobby_play_button_bar(&end_roi)
                        && !is_post_match_continue_bar(&end_roi)
                    {
                        // Do NOT stamp `last_endgame_sig` on a blank/black transition frame so a
                        // fading `"CONTINUE"` button is caught immediately on the next tick!
                        let mut s = self.shared.write_or_recover();
                        s.match_state.note_lobby_ocr_clear(epoch.0, end_roi.captured_at);
                    }
                }
            }
            // Main Menu `< QUIT [ESC]` bottom-left OCR runs independently of bottom-right `white_frac`
            // and `end_unchanged` (routine news/settings/version pixels in bottom-right must NEVER
            // shadow Main Menu lobby detection!).
            if !endgame_queued && ctx.menu_esc_bar {
                let lx = (vp.logical_w as f32 * 0.025) as i32;
                let ly = (vp.logical_h as f32 * 0.89) as i32;
                let lw = (vp.logical_w as f32 * 0.19).round().max(80.0) as i32;
                let lh = (vp.logical_h - ly).max(1);
                let cropped_from_left = ctx.cached_left_hud.as_ref().and_then(|hud| {
                    let dx = (vp.phys.x + lx) - hud.origin_x;
                    let dy = (vp.phys.y + ly) - hud.origin_y;
                    (dx >= 0
                        && dy >= 0
                        && dx + lw <= hud.width as i32
                        && dy + lh <= hud.height as i32)
                        .then(|| hud.crop(dx, dy, lw, lh))
                });
                let esc_roi = cropped_from_left.unwrap_or_else(|| {
                    if !self.capturer.using_dxgi {
                        let (px, py, pw, ph) = vp.logical_to_phys_rect(lx, ly, lw, lh);
                        vp.normalize_roi_frame(self.capturer.read_last_shadow_roi(px, py, pw, ph), lx, ly, lw, lh)
                    } else {
                        Frame::empty()
                    }
                });
                if esc_roi.is_valid()
                    && !roi_from_tab(&esc_roi)
                    && esc_roi.captured_at.elapsed() <= Duration::from_millis(400)
                {
                    let esc_sig = roi_diff_signature(&esc_roi);
                    let esc_unchanged = self.last_menu_esc_sig.is_some_and(|(ep, rev, sig, at)| {
                        ep == epoch.0 && rev == epoch.1 && sig == esc_sig && at.elapsed() < dedup_window
                    });
                    if !esc_unchanged {
                        self.last_endgame_scan = Instant::now();
                        self.last_menu_esc_sig = Some((epoch.0, epoch.1, esc_sig, Instant::now()));
                        queue_endgame_sample(&self.ocr_tx, esc_roi, 0, epoch);
                        endgame_queued = true;
                    }
                }
            }
        }

        let mut map_queued = false;
        // Real DBD Match Start Map Intros NEVER display the `< BACK [ESC]` pill or crimson Lobby
        // `PLAY/READY` bar; gating automatic intro OCR prevents DBD's centered Tab scoreboard footer
        // (which overlaps `map_intro_region`) from falsely firing `confirm_new_map_intro` and wiping Pablo!
        if self
            .deferred_title
            .as_ref()
            .is_some_and(|(frame, ..)| frame.captured_at.elapsed() > Duration::from_secs(2))
        {
            self.deferred_title = None;
        }
        let allow_auto_map_intro = !ctx.menu_esc_bar && !ctx.lobby_play_bar;
        if !endgame_queued && allow_auto_map_intro {
            if let Some((frame, mode, selection, epoch)) = self.deferred_title.take() {
                let mut s = self.shared.write_or_recover();
                if ctx.auto_ocr
                    && !ctx.force_ocr
                    && !roi_from_tab(&frame)
                    && ((s.wants_map_acquisition() && s.cfg.map_auto_detect) || s.needs_intro_cleanup_probe())
                    && s.map_requests.generation == selection
                    && s.vision_revision == epoch.1
                    && s.cfg.map_ocr_lang_mode == mode
                    && s.accepts_map_capture(epoch.0, &frame, false)
                    && frame.captured_at.elapsed() <= Duration::from_secs(2)
                {
                    let mut deferred_manual = false;
                    match queue_map_ocr(&self.ocr_tx, frame.clone(), mode, selection, epoch, &mut deferred_manual) {
                        Ok(true) => {
                            self.last_title_frame = Some(frame.captured_at);
                            self.last_ocr_scan = Instant::now();
                            map_queued = true;
                        }
                        Ok(false) => self.deferred_title = Some((frame, mode, selection, epoch)),
                        Err(()) => s.ocr_status = "Поток распознавания остановлен".into(),
                    }
                }
            }
        }
        if ctx.do_ocr
            && (ctx.force_ocr || (allow_auto_map_intro && !endgame_queued))
            && !map_queued
            && (ctx.force_ocr || self.deferred_title.is_none())
        {
            if ctx.force_ocr {
                self.deferred_title = None;
            }
            let roi = if ctx.force_ocr {
                // Manual Ctrl+F8 must bypass cached ROIs so the live screen is always scanned.
                let (x, y, w, h) = crate::map_overlay::map_intro_region(vp.logical_w, vp.logical_h);
                let (px, py, pw, ph) = vp.logical_to_phys_rect(x, y, w, h);
                vp.normalize_roi_frame(self.capturer.capture_rect_fresh(px, py, pw, ph), x, y, w, h)
            } else if let Some(cached) = ctx.cached_map_roi.take() {
                cached
            } else if !self.capturer.using_dxgi {
                let (x, y, w, h) = crate::map_overlay::map_intro_region(vp.logical_w, vp.logical_h);
                let (px, py, pw, ph) = vp.logical_to_phys_rect(x, y, w, h);
                vp.normalize_roi_frame(self.capturer.read_last_shadow_roi(px, py, pw, ph), x, y, w, h)
            } else {
                // Probe window crossed during the 16ms async flight; skip without blocking or
                // advancing `last_title_probe` so the next HUD tick enqueues `map_roi` cleanly!
                return;
            };
            self.last_title_probe = Instant::now();
            let (generation_before, epoch) = {
                let s = self.shared.read_or_recover();
                (s.map_requests.generation, (s.match_state.epoch, s.vision_revision))
            };
            let fresh = roi.is_valid()
                && (ctx.force_ocr || !roi_from_tab(&roi))
                && roi.captured_at.elapsed() <= Duration::from_millis(400)
                && (ctx.force_ocr || self.last_title_frame != Some(roi.captured_at));
            let intro_sig = if fresh { roi_diff_signature(&roi) } else { 0 };
            let intro_unchanged = !ctx.force_ocr
                && self.last_intro_sig.is_some_and(|(ep, rev, sig, at)| {
                    ep == epoch.0
                        && rev == epoch.1
                        && sig == intro_sig
                        && at.elapsed() < Duration::from_millis(1800)
                });
            let has_title = fresh && !intro_unchanged && crate::map_overlay::may_contain_intro_title(&roi);
            // Enforce a minimum cooldown between consecutive automatic Map Intro WinRT OCR jobs so
            // outdoor gameplay textures can NEVER pin `ocr_worker` at 100% CPU:
            // - 450ms during actual match-start camera pan (`!has_strong_match_hud || new_match_window`)
            // - 2400ms once live 4-survivor gameplay HUD is already steady (and stopped after 25s by `past_intro_window`)
            let min_auto_ocr_gap = if ctx.has_strong_match_hud && !ctx.new_match_window {
                Duration::from_millis(2400)
            } else {
                Duration::from_millis(450)
            };
            let auto_ocr_ready = self.last_ocr_scan.elapsed() >= min_auto_ocr_gap;
            // Allow regular OCR fallback during the initial 25s intro window (already bounded by
            // `past_intro_window` in `hud.rs` + `2400ms` cooldown) even after portraits appear so
            // dim Map Intro banners on bright maps aren't missed if `may_contain_intro_title` skips them.
            let allow_regular_fallback = !ctx.in_confirmed_lobby
                && !intro_unchanged
                && (!ctx.map_recognized || ctx.new_match_window)
                && ctx.regular_ocr;
            if fresh && (ctx.force_ocr || (auto_ocr_ready && (allow_regular_fallback || has_title))) {
                let mut s = self.shared.write_or_recover();
                let captured_at = roi.captured_at;
                if ctx.force_ocr == s.force_ocr_now
                    && s.cfg.map_ocr_lang_mode == ctx.ocr_lang_mode
                    && (ctx.force_ocr || (s.wants_map_acquisition() && s.cfg.map_auto_detect) || s.needs_intro_cleanup_probe())
                {
                    match queue_map_ocr(
                        &self.ocr_tx,
                        roi.clone(),
                        ctx.ocr_lang_mode,
                        generation_before,
                        epoch,
                        &mut s.force_ocr_now,
                    ) {
                        Ok(true) => {
                            self.last_title_frame = Some(captured_at);
                            // Only stamp `last_intro_sig` when a real title candidate was present so
                            // dark pre-fade loading frames never suppress an incoming Map Intro fade-in!
                            if has_title {
                                self.last_intro_sig = Some((epoch.0, epoch.1, intro_sig, Instant::now()));
                            }
                            self.last_ocr_scan = Instant::now();
                        }
                        Ok(false) => {
                            if has_title && !s.force_ocr_now {
                                self.deferred_title = Some((roi, ctx.ocr_lang_mode, generation_before, epoch));
                            }
                        }
                        Err(()) => s.ocr_status = "Поток распознавания остановлен".into(),
                    }
                }
            }
        }
    }

    pub(super) fn run_hex_scan(
        &mut self,
        tick: &TickInput,
        vp: GameViewport,
        paired_hex_right: &mut Option<Frame>,
    ) {
        // Keep scanning the right side if the left HUD detector briefly loses the team.
        // Skip right-strip capture completely while Hex worker is busy running WinRT OCR.
        let now = Instant::now();
        if tick.dbd_fg
            && !tick.tab_covering_hud
            && !tick.bw_running
            && (paired_hex_right.is_some() || now >= self.next_hex_scan)
            && !self.hex_busy.load(Ordering::Acquire)
        {
            let hex_job = {
                let s = self.shared.read_or_recover();
                // Economy Mode keeps lightweight local right-strip polling alive (relaxed cadence
                // while idle, 0% white-toast OCR in `HexWorkerState`) so personal Hexes visible
                // only on this player's screen (Plaything, Third Seal, etc.) are always caught and
                // synced to teammates even when a remote full scanner is active!
                let economy_personal_only = s.cfg.swf_economy_mode
                    && s.cfg.swf_sync_hex
                    && s.swf.has_remote_hex_scanner();
                s.cfg.pablo_hex_tracker.then(|| {
                    let recent = s.match_state.hex_match_hud_recent(now);
                    let width = hex_strip_width(vp.logical_w, vp.logical_h);
                    let sx0 = vp.phys.x + (vp.logical_w - width);
                    let sx1 = vp.phys.x + vp.logical_w;
                    let sy0 = vp.phys.y;
                    let sy1 = vp.phys.y + vp.logical_h;
                    let mut masked_rects = Vec::new();
                    for r in s.all_capture_included_overlay_rects() {
                        let lr = vp.phys_rect_to_logical_screen(r.0, r.1, r.2, r.3);
                        let padded = (lr.0 - 2, lr.1 - 2, lr.2 + 4, lr.3 + 4);
                        if padded.0 < sx1
                            && padded.0 + padded.2 > sx0
                            && padded.1 < sy1
                            && padded.1 + padded.3 > sy0
                        {
                            masked_rects.push(padded);
                        }
                    }
                    (
                        (s.match_state.epoch, s.vision_revision, s.hex_revision),
                        s.effective_hud_scale(),
                        recent,
                        s.hex.is_active(),
                        s.hex.is_locally_active(),
                        s.hex.local_needs_name(),
                        s.hex.has_pending_local_icon(),
                        economy_personal_only,
                        masked_rects,
                    )
                })
            };
            if let Some((
                revision,
                scale,
                recent,
                active,
                locally_active,
                local_needs_name,
                local_pending_icon,
                economy_personal_only,
                masked_rects,
            )) = hex_job {
                // Prefer zero-stall paired async HUD+Hex capture whenever the HUD scan loop is
                // active (<= 300ms since last HUD scan), falling back to standalone capture only
                // if HUD polling is paused!
                if paired_hex_right.is_none()
                    && self.capturer.using_dxgi
                    && self.last_hud_scan.elapsed() < Duration::from_millis(300)
                {
                    return;
                }
                let right = paired_hex_right.take().unwrap_or_else(|| {
                    let width = hex_strip_width(vp.logical_w, vp.logical_h);
                    let lx = vp.logical_w - width;
                    let (px, py, pw, ph) = vp.logical_to_phys_rect(lx, 0, width, vp.logical_h);
                    self.capturer.capture_hud_strip(px, py, pw, ph)
                });
                let verified_hud = self.last_verified_hex_hud.is_some_and(|at| {
                    right.captured_at.max(at).duration_since(right.captured_at.min(at)) <= Duration::from_millis(300)
                });
                let usable = usable_hex_strip(&right);
                let queued = if usable && !self.hex_busy.swap(true, Ordering::AcqRel) {
                    if self
                        .hex_tx
                        .try_send(super::HexJob {
                            revision,
                            frame: right,
                            vp,
                            scale,
                            match_hud_recent: recent,
                            verified_hud,
                            masked_rects,
                        })
                        .is_ok()
                    {
                        true
                    } else {
                        self.hex_busy.store(false, Ordering::Release);
                        false
                    }
                } else {
                    false
                };
                let delay = if queued {
                    if local_needs_name || local_pending_icon {
                        200
                    } else if economy_personal_only && !locally_active {
                        600
                    } else if recent || active {
                        220
                    } else {
                        750
                    }
                } else if !usable {
                    250
                } else {
                    75
                };
                self.next_hex_scan = now + Duration::from_millis(delay);
            } else {
                self.next_hex_scan = now + Duration::from_millis(250);
            }
        }
    }
}
