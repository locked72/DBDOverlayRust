use super::super::*;
use super::{EngineState, TickInput};

fn tactical_render_signature(
    s: &SharedRuntime,
    dbd_win: Option<WindowRect>,
    now_tick: Instant,
) -> u64 {
    use std::hash::{Hash, Hasher};
    let local_diag = s.loaded_diagram_key();
    let use_preview = s.tactical_map_open_preview || s.loaded_map.is_none();
    let pins_sig = if use_preview {
        s.preview_map_pins.render_signature(now_tick, "")
    } else {
        s.map_pins.render_signature(now_tick, &local_diag)
    };
    let mut h = std::collections::hash_map::DefaultHasher::new();
    pins_sig.hash(&mut h);
    use_preview.hash(&mut h);
    s.cfg.map_rotation.hash(&mut h);
    s.cfg.swf_map_ping_height_pct.hash(&mut h);
    s.cfg.swf_map_ping_opacity.hash(&mut h);
    s.cfg.swf_map_ping_ttl_sec.hash(&mut h);
    s.cfg.swf_map_ping_permanent.hash(&mut h);
    s.cfg.swf_map_ping_close_on_place.hash(&mut h);
    s.cfg.swf_map_ping_clear_on_open.hash(&mut h);
    let active_game = s.hud_window(dbd_win);
    let menu_raw = crate::glass_scene::menu_hwnd().map_or(0, |hw| hw.0 as isize);
    let target_bounds = if active_game.is_some() {
        game_bounds(active_game)
    } else {
        crosshair_target_bounds(None, menu_raw)
    };
    target_bounds.hash(&mut h);
    (s.cfg.ui_theme as u8).hash(&mut h);
    (s.cfg.ui_lang as u8).hash(&mut h);
    s.tactical_pin_kind.index().hash(&mut h);
    s.cfg.swf_map_ping_hold_mode.hash(&mut h);
    s.cfg.map_transparent_style.hash(&mut h);
    s.cfg.exclude_from_capture.hash(&mut h);
    s.cfg.hotkey("swf_map_ping").hash(&mut h);
    s.map_requests.generation.hash(&mut h);
    if let Some(ref m) = s.loaded_map {
        true.hash(&mut h);
        m.file_path.hash(&mut h);
        m.md5.hash(&mut h);
        m.picture.playback(now_tick).0.hash(&mut h);
    } else {
        false.hash(&mut h);
    }
    let (_, legend) = s.swf_roster_ids_and_legend();
    legend.hash(&mut h);
    h.finish().max(1)
}

fn tactical_prewarm_signature(s: &SharedRuntime, dbd_win: WindowRect) -> Option<u64> {
    use std::hash::{Hash, Hasher};
    let m = s.loaded_map.as_ref()?;
    let mut h = std::collections::hash_map::DefaultHasher::new();
    m.file_path.hash(&mut h);
    m.md5.hash(&mut h);
    s.cfg.map_rotation.hash(&mut h);
    s.cfg.swf_map_ping_height_pct.hash(&mut h);
    s.cfg.swf_map_ping_opacity.hash(&mut h);
    s.cfg.map_transparent_style.hash(&mut h);
    (s.cfg.ui_theme as u8).hash(&mut h);
    (s.cfg.ui_lang as u8).hash(&mut h);
    game_bounds(Some(dbd_win)).hash(&mut h);
    Some(h.finish().max(1))
}

impl EngineState {
    pub(super) fn tick_edit_mode_and_map_refresh(&mut self) {
        if self.last_map_index_refresh.elapsed() >= Duration::from_secs(60 * 60) {
            self.last_map_index_refresh = Instant::now();
            refresh_map_index(&self.shared, false);
        }
        // 1. Apply any user overlay drags from Edit Mode / HUD Editor (records Ctrl+Z undo snapshot)
        let moved = self.host.take_moved();
        if !moved.is_empty() {
            let applied = self.shared.write_or_recover().apply_overlay_moves(&moved);
            if applied {
                request_ui_repaint_if_visible(&self.egui_ctx);
            }
        }
        let toggled = self.host.take_toggled();
        if !toggled.is_empty() {
            let mut s = self.shared.write_or_recover();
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
                        OverlayId::SwfParty => {
                            s.cfg.swf_party.enabled = !s.cfg.swf_party.enabled;
                            changed_any = true;
                        }
                        OverlayId::Crosshair | OverlayId::BloodwebPreview | OverlayId::DiagTest => {}
                    }
                }
                if changed_any {
                    s.overlays_dirty = true;
                    s.save_config();
                    self.egui_ctx.request_repaint();
                }
            }
        }
    }

    pub(super) fn tick_focus_hotkeys_and_tab(&mut self) -> TickInput {
        let now_tick = Instant::now();
        // 0. Drain any instant user actions from the interactive Tactical Map window first.
        let tac_consumed_mouse = self.tactical_map.take_consumed_mouse_click();
        let mut tac_closed_this_tick = false;
        if self.tactical_map.is_reopen_suppressed() {
            self.tactical_suppress_reopen = true;
        }
        let tac_actions = self.tactical_map.take_actions();
        if !tac_actions.is_empty() {
            let mut s = self.shared.write_or_recover();
            let mut cfg_changed = false;
            for act in tac_actions {
                match act {
                    TacticalMapAction::PlacePin {
                        kind,
                        x,
                        y,
                        from_preview,
                    } => {
                        s.place_local_map_pin_for(kind, x, y, now_tick, from_preview);
                    }
                    TacticalMapAction::RemovePin {
                        pin_id,
                        from_preview,
                    } => {
                        s.remove_local_map_pin_for(&pin_id, from_preview);
                    }
                    TacticalMapAction::ClearOwnPins { from_preview } => {
                        s.clear_local_map_pins_for_tactical_ctx(from_preview);
                    }
                    TacticalMapAction::SelectKind(kind) => {
                        s.tactical_pin_kind = kind;
                    }
                    TacticalMapAction::SetPermanent(perm) => {
                        if s.cfg.swf_map_ping_permanent != perm {
                            s.cfg.swf_map_ping_permanent = perm;
                            cfg_changed = true;
                        }
                    }
                    TacticalMapAction::SetCloseOnPlace(val) => {
                        if s.cfg.swf_map_ping_close_on_place != val {
                            s.cfg.swf_map_ping_close_on_place = val;
                            cfg_changed = true;
                        }
                    }
                    TacticalMapAction::SetClearOnOpen(val) => {
                        if s.cfg.swf_map_ping_clear_on_open != val {
                            s.cfg.swf_map_ping_clear_on_open = val;
                            cfg_changed = true;
                        }
                    }
                    TacticalMapAction::Closed => {
                        s.tactical_map_open = false;
                        s.tactical_map_open_preview = false;
                        tac_closed_this_tick = true;
                    }
                }
            }
            if cfg_changed {
                s.save_config();
            }
            // Force a fresh reconciled Update carrying the new drained action_seq so any stale
            // update dropped while local window actions were unread is immediately re-synced.
            self.last_tactical_render_sig = 0;
            drop(s);
            request_ui_repaint_if_visible(&self.egui_ctx);
        }

        let tac_hwnd_raw = self.tactical_map.hwnd_raw();
        if tac_hwnd_raw != 0 && tac_hwnd_raw != self.last_published_tactical_hwnd {
            self.last_published_tactical_hwnd = tac_hwnd_raw;
            self.host.set_tactical_hwnd(tac_hwnd_raw);
        }

        let raw_dbd_win = find_dbd_window();
        let dbd_fg = is_dbd_foreground();
        let prev_valid_dbd_win = self.last_valid_dbd_win;
        let is_prev_valid = |prev: WindowRect| {
            crate::capture::window_still_owned(prev.hwnd, prev.pid)
                && unsafe {
                    !windows::Win32::UI::WindowsAndMessaging::IsIconic(
                        windows::Win32::Foundation::HWND(prev.hwnd as *mut _),
                    )
                    .as_bool()
                }
        };
        let (dbd_win, next_valid) = resolve_dbd_window_with_grace(
            raw_dbd_win,
            dbd_fg,
            prev_valid_dbd_win,
            now_tick,
            is_prev_valid,
        );
        self.last_valid_dbd_win = next_valid;
        let menu_occluded = crate::glass_scene::sync_menu_background_occlusion(dbd_fg, dbd_win);
        let ui_visible = !menu_occluded;
        set_ui_visible_for_repaint(ui_visible);
        if ui_visible && !self.prev_ui_visible {
            self.egui_ctx.request_repaint();
        }
        self.prev_ui_visible = ui_visible;
        // Debounce transient <=250ms focus loss ONLY when transitioning OUT of foreground
        // (never flash overlays `true` when DBD launches/runs unfocused in the background!).
        let dbd_fg_for_overlays = if dbd_win.is_none() {
            self.dbd_fg_lost_at = None;
            false
        } else if dbd_fg {
            self.dbd_fg_lost_at = None;
            true
        } else if self.prev_dbd_fg_for_overlays {
            let lost = *self.dbd_fg_lost_at.get_or_insert_with(Instant::now);
            lost.elapsed() < Duration::from_millis(250)
        } else {
            self.dbd_fg_lost_at = None;
            false
        };
        self.host.set_game_context(
            dbd_win.map(|w| (w.x, w.y, w.width, w.height)),
            dbd_fg_for_overlays,
        );
        // Dispatch session-local Diagnostics actions (manual overlay restart, DXGI reset, compat mode)
        // and periodically sync host telemetry for the Diagnostics UI.
        let (want_rec_seq, want_dxgi_seq, want_compat) = {
            let s = self.shared.read_or_recover();
            (
                s.diag_force_recover_seq,
                s.diag_force_dxgi_reset_seq,
                s.diag_compat_legacy_mode,
            )
        };
        if want_compat != self.prev_diag_compat_legacy {
            self.prev_diag_compat_legacy = want_compat;
            self.host.set_force_legacy_compat(want_compat);
        }
        let mut sync_tel_now = self.last_diag_telemetry_sync.elapsed() >= Duration::from_millis(500);
        if want_rec_seq != self.seen_diag_recover_seq {
            self.seen_diag_recover_seq = want_rec_seq;
            self.overlay_caches.clear_all();
            self.host.force_recover();
            sync_tel_now = true;
        }
        if want_dxgi_seq != self.seen_diag_dxgi_reset_seq {
            self.seen_diag_dxgi_reset_seq = want_dxgi_seq;
            self.capturer.reset_dxgi_and_output();
            self.capturer.clear_watchdog_counter();
            self.capturer.defer_dxgi_init(Duration::from_millis(120));
            sync_tel_now = true;
        }
        if sync_tel_now {
            self.last_diag_telemetry_sync = now_tick;
            let tel = self.host.telemetry();
            let cap_diag = self.capturer.diag_snapshot();
            let diag_ui_changed = {
                let mut s = self.shared.write_or_recover();
                let prev_t = &s.diag_host_telemetry;
                let prev_c = &s.diag_capture;
                let changed = prev_t.dcomp_healthy != tel.dcomp_healthy
                    || prev_t.dcomp_occluded != tel.dcomp_occluded
                    || (prev_t.occluded_for_ms >= 2000) != (tel.occluded_for_ms >= 2000)
                    || prev_t.unhealthy_hwnd_count != tel.unhealthy_hwnd_count
                    || prev_t.os_hwnd_cloaked != tel.os_hwnd_cloaked
                    || (prev_t.visible_gameplay_count == 0) != (tel.visible_gameplay_count == 0)
                    || prev_t.tp_layer_visible != tel.tp_layer_visible
                    || prev_c.using_dxgi != cap_diag.using_dxgi
                    || prev_c.client_needs_gdi != cap_diag.client_needs_gdi
                    || (prev_c.dxgi_init_failures >= 2) != (cap_diag.dxgi_init_failures >= 2)
                    || (prev_c.dxgi_access_lost_streak >= 2) != (cap_diag.dxgi_access_lost_streak >= 2)
                    || (prev_c.watchdog_resets >= 2) != (cap_diag.watchdog_resets >= 2)
                    || (prev_c.consecutive_timeouts > 0) != (cap_diag.consecutive_timeouts > 0)
                    || (prev_c.consecutive_timeouts >= 8) != (cap_diag.consecutive_timeouts >= 8)
                    || prev_c.last_live_frame_age_ms.is_none_or(|ms| ms >= 4000)
                        != cap_diag.last_live_frame_age_ms.is_none_or(|ms| ms >= 4000);
                s.diag_host_telemetry = tel;
                s.diag_capture = cap_diag;
                changed
            };
            if diag_ui_changed {
                request_ui_repaint_if_visible(&self.egui_ctx);
            }
        }
        if dbd_win != self.last_capturer_client {
            self.last_capturer_client = dbd_win;
            self.capturer.set_game_client(dbd_win);
        }

        // Read Tab/Alt physical state BEFORE `hotkeys.poll` so a Tab-bound hotkey cannot consume
        // `GetAsyncKeyState(VK_TAB)` bit 0 (`tab_tapped`) before Tab capture sees it.
        // Also keep a 120ms Alt-release grace so releasing Alt slightly before Tab during Alt+Tab
        // never triggers a bogus Tab scoreboard scan or hides teammate perks.
        // Foreground poll spacing includes sleep. Do not mix in Alt+Tab gaps.
        let poll_at = if dbd_fg { crate::perf_diag::start() } else { None };
        if poll_at.is_some() {
            crate::perf_diag::record(crate::perf_diag::PerfMetric::InputGap, self.last_input_poll);
        }
        self.last_input_poll = poll_at;
        let alt_down = is_alt_down();
        if alt_down {
            self.last_alt_down_at = Some(Instant::now());
        }
        let alt_recent = alt_down
            || self.last_alt_down_at.is_some_and(|t| t.elapsed() < Duration::from_millis(120));
        if self.prev_alt_recent && !alt_recent && dbd_fg {
            // Releasing Alt after Alt+Tab or holding it over Match Details triggers an immediate
            // HUD + paired Hex scan instead of waiting out a full 240ms throttle window.
            let past = Instant::now() - Duration::from_secs(1);
            self.last_hud_scan = past;
            self.last_full_hud_scan = past;
        }
        self.prev_alt_recent = alt_recent;
        let tac_open_now = self.tactical_map.is_open_or_opening();
        let (tab_held_raw, tab_tapped_raw) = poll_tab_state();
        let (esc_held_raw, esc_tapped_raw) = poll_escape_state();
        let tab_held = tab_held_raw && !alt_recent && !tac_open_now;
        let tab_tapped = tab_tapped_raw && !alt_recent && !tac_open_now;
        let tab_down = tab_held || tab_tapped;

        // 2. Poll global hotkeys OUTSIDE `shared` lock with deduplicated `GetAsyncKeyState` calls
        //    so hotkey polling never stalls the UI thread or background workers.
        let (hk_editing, ui_modal_or_search, only_when_dbd, any_edit_mode) = {
            let s = self.shared.read_or_recover();
            // Zero-allocation order-independent signature check so idle 60 Hz ticks do 0 heap clones.
            let hk_sig = {
                use std::hash::{Hash, Hasher};
                let mut acc = 0x517C_C1B7_2722_0A95_u64;
                acc ^= (s.cfg.hotkeys.len() as u64).wrapping_mul(0xBF58_476D_1CE4_E5B9);
                for (k, v) in &s.cfg.hotkeys {
                    let mut eh = std::collections::hash_map::DefaultHasher::new();
                    (k.as_str(), v.as_str()).hash(&mut eh);
                    acc ^= eh.finish().rotate_left(13);
                }
                acc
            };
            if self.cached_hotkeys.is_empty() || self.cached_hotkeys_sig != hk_sig {
                self.cached_hotkeys_sig = hk_sig;
                if self.cached_hotkeys != s.cfg.hotkeys {
                    self.cached_hotkeys = s.cfg.hotkeys.clone();
                    self.hotkeys.sync_bindings(&self.cached_hotkeys);
                }
            }
            (
                s.hotkey_editing,
                s.tutorial_open || s.ui_search_open,
                s.cfg.only_when_dbd_active,
                s.any_edit_mode(),
            )
        };
        let tac_consumed_hotkey = self.tactical_map.take_consumed_tactical_hotkey();
        let fired_raw = self.hotkeys.poll_synced();
        let emergency_stop = fired_raw.iter().any(|key| key == "bw_stop");
        let fired = filter_polled_hotkeys_for_tactical_consume(
            &fired_raw,
            tac_consumed_hotkey,
            &self.cached_hotkeys,
        );
        let mut any_hotkey_fired = emergency_stop;
        for hk in fired.iter().filter(|key| key.as_str() != "bw_stop") {
            let reopen_suppressed =
                self.tactical_suppress_reopen || self.tactical_map.is_reopen_suppressed();
            if hk == "swf_map_ping" && (tac_closed_this_tick || reopen_suppressed) {
                continue;
            }
            let allow_tac_close = hk == "swf_map_ping" && self.tactical_map.is_open_or_opening();
            if allow_tac_close
                || should_dispatch_hotkey(
                    hk,
                    hk_editing,
                    ui_modal_or_search,
                    only_when_dbd,
                    dbd_fg,
                    emergency_stop,
                )
            {
                handle_hotkey(hk, &self.shared, &self.bw_catalog, &self.bw_detector, &self.bw_ctrl);
                any_hotkey_fired = true;
            }
        }
        if emergency_stop {
            // Stop also works while editing a bind and wins over a duplicate Start.
            handle_hotkey("bw_stop", &self.shared, &self.bw_catalog, &self.bw_detector, &self.bw_ctrl);
        }
        if any_hotkey_fired {
            request_ui_repaint_if_visible(&self.egui_ctx);
        }

        // Ctrl+Z widget move Undo while HUD Editor / Move HUD is active over focused DBD
        // (when the settings window is focused instead, egui handles Ctrl+Z directly).
        let ctrl_z_phys = is_ctrl_z_only_down();
        if ctrl_z_phys
            && !self.prev_hud_undo_chord
            && any_edit_mode
            && dbd_fg
            && !hk_editing
            && !(ui_modal_or_search && !dbd_fg)
            && !is_lmb_down()
        {
            let undone = self
                .shared
                .write_or_recover()
                .undo_last_position_action()
                .is_some();
            if undone {
                any_hotkey_fired = true;
                request_ui_repaint_if_visible(&self.egui_ctx);
            }
        }
        self.prev_hud_undo_chord = ctrl_z_phys;

        // Crosshair Hold Mode: update live held visibility without re-triggering toggle state.
        let (
            cross_hold_mode,
            prev_hold_active,
            tac_hold_mode,
            tac_open_preview,
            tac_req_open,
            tac_req_close,
            want_screenshot,
            screenshot_char,
            screenshot_cur,
        ) = {
            let s = self.shared.read_or_recover();
            (
                s.cfg.cross_hold_mode,
                s.crosshair_hold_active,
                s.cfg.swf_map_ping_hold_mode,
                s.tactical_map_open_preview,
                s.tactical_map_request_open,
                s.tactical_map_request_close,
                s.streak_screenshot_requested,
                s.cfg.streak_character.clone(),
                s.cfg.streak_current,
            )
        };
        let next_hold_active = cross_hold_mode
            && !hk_editing
            && !(ui_modal_or_search && !dbd_fg)
            && (!only_when_dbd || dbd_fg)
            && self.hotkeys.is_binding_held("c_toggle");
        if next_hold_active != prev_hold_active {
            let mut s = self.shared.write_or_recover();
            s.crosshair_hold_active = next_hold_active;
            s.overlays_dirty = true;
        }

        // SWF Interactive Tactical Map lifecycle (Toggle + Hold + instant Esc fallback + live pin sync).
        // Finding #3: dismissal stays atomically latched until the physical base key is released!
        let tac_bind_held = self.hotkeys.is_binding_held("swf_map_ping");
        let tac_base_vk_down = self.hotkeys.is_binding_base_vk_down("swf_map_ping");
        let tac_is_open = self.tactical_map.is_open_or_opening();
        if step_tactical_hold_reopen_latch(
            &mut self.tactical_suppress_reopen,
            self.tactical_map.is_reopen_suppressed(),
            tac_is_open,
            tac_bind_held,
            tac_base_vk_down,
            tac_closed_this_tick,
        ) {
            self.tactical_map.clear_reopen_suppression();
        }
        let esc_now = esc_held_raw;
        let esc_edge = esc_now && !self.prev_tactical_esc;
        self.prev_tactical_esc = esc_now;

        let mut tac_should_close = tac_req_close;
        let mut tac_close_suppress = tac_bind_held || tac_base_vk_down;
        let mut tac_should_open = tac_req_open;
        if self.tactical_deferred_over_dbd_since.is_some()
            && (!dbd_fg || esc_edge || tac_req_close)
        {
            self.tactical_deferred_over_dbd_since = None;
            if tac_req_open == Some(false) {
                self.shared.write_or_recover().tactical_map_request_open = None;
                tac_should_open = None;
            }
        }
        if tac_is_open {
            self.tactical_deferred_over_dbd_since = None;
            if esc_edge {
                tac_should_close = true;
                tac_close_suppress = true;
                self.tactical_suppress_reopen = true;
                self.tactical_map.latch_reopen_suppression();
            } else if tac_hold_mode && !tac_open_preview && !tac_bind_held {
                tac_should_close = true;
                // Finding #3: latch reopen suppression whenever a Hold dismissal happens while the
                // physical base key is still pressed (e.g. pressing/releasing Ctrl during Alt+M),
                // preventing automatic reopen + Clear-on-open pin erasure without lifting the key.
                tac_close_suppress = should_suppress_tactical_hold_reopen(tac_base_vk_down);
                if tac_close_suppress {
                    self.tactical_suppress_reopen = true;
                    self.tactical_map.latch_reopen_suppression();
                }
            }
        } else if tac_hold_mode
            && tac_bind_held
            && !tac_closed_this_tick
            && !self.tactical_suppress_reopen
            && !self.tactical_map.is_reopen_suppressed()
            && !hk_editing
            && !(ui_modal_or_search && !dbd_fg)
            && (!only_when_dbd || dbd_fg)
        {
            tac_should_open = Some(false);
        }

        let mut tac_opened_this_tick = false;
        if tac_req_close || tac_req_open.is_some() || tac_should_close || tac_should_open.is_some() {
            if tac_should_close {
                self.tactical_deferred_over_dbd_since = None;
                self.tactical_map.close(tac_close_suppress);
                if tac_close_suppress {
                    self.tactical_suppress_reopen = true;
                }
                tac_closed_this_tick = true;
                let mut s = self.shared.write_or_recover();
                s.tactical_map_open = false;
                s.tactical_map_open_preview = false;
                s.tactical_map_request_close = false;
                s.tactical_map_request_open = None;
                drop(s);
                request_ui_repaint_if_visible(&self.egui_ctx);
            } else if let Some(from_preview) = tac_should_open {
                let mut s = self.shared.write_or_recover();
                s.tactical_map_request_close = false;
                let blocked = self.tactical_suppress_reopen || self.tactical_map.is_reopen_suppressed();
                if from_preview || !blocked {
                    match evaluate_tactical_open_target(from_preview, dbd_fg, dbd_win.is_some()) {
                        TacticalOpenTarget::Open { over_dbd } => {
                            self.tactical_deferred_over_dbd_since = None;
                            s.tactical_map_request_open = None;
                            let st =
                                s.prepare_tactical_map_open(now_tick, dbd_win, over_dbd, from_preview);
                            self.last_tactical_render_sig =
                                tactical_render_signature(&s, dbd_win, now_tick);
                            drop(s);
                            self.tactical_map.open(st);
                            tac_opened_this_tick = true;
                            request_ui_repaint_if_visible(&self.egui_ctx);
                        }
                        TacticalOpenTarget::DeferOverDbd => {
                            // Finding #2: DBD is foreground but its client window identity/rect is
                            // not yet available — NEVER open an unhooked in-game map over DBD!
                            let since = *self
                                .tactical_deferred_over_dbd_since
                                .get_or_insert(now_tick);
                            if now_tick.saturating_duration_since(since)
                                >= Duration::from_millis(1500)
                            {
                                self.tactical_deferred_over_dbd_since = None;
                                s.tactical_map_request_open = None;
                            } else if tac_req_open == Some(false) {
                                s.tactical_map_request_open = Some(false);
                            }
                        }
                    }
                } else {
                    self.tactical_deferred_over_dbd_since = None;
                    s.tactical_map_request_open = None;
                }
            }
        }

        // Prune expired pins lazily, live-update open tactical map, or prewarm off-screen buffers
        // once whenever a match map loads/rotates/resizes so the first open takes ~1-3ms!
        let (need_prune, live_tac_update, tac_prewarm_state) = {
            let s = self.shared.read_or_recover();
            let need_prune = s.map_pins.has_expired_entries(now_tick)
                || s.preview_map_pins.has_expired_entries(now_tick);
            let tac_update = if !tac_opened_this_tick && self.tactical_map.is_open() {
                let sig = tactical_render_signature(&s, dbd_win, now_tick);
                if sig != self.last_tactical_render_sig {
                    self.last_tactical_render_sig = sig;
                    Some(s.build_tactical_map_state(
                        now_tick,
                        dbd_win,
                        self.tactical_map.was_opened_over_dbd(),
                        s.tactical_map_open_preview,
                    ))
                } else {
                    None
                }
            } else {
                None
            };
            let tac_prewarm = if !tac_opened_this_tick && !self.tactical_map.is_open_or_opening() {
                if let Some(w) = dbd_win {
                    if let Some(psig) = tactical_prewarm_signature(&s, w) {
                        if psig != self.last_tactical_prewarm_sig {
                            self.last_tactical_prewarm_sig = psig;
                            Some(s.build_tactical_map_state(now_tick, Some(w), true, false))
                        } else {
                            None
                        }
                    } else {
                        None
                    }
                } else {
                    None
                }
            } else {
                None
            };
            (need_prune, tac_update, tac_prewarm)
        };
        if need_prune {
            let mut s = self.shared.write_or_recover();
            let live_pruned = s.map_pins.prune_expired(now_tick);
            let prev_pruned = s.preview_map_pins.prune_expired(now_tick);
            if live_pruned {
                s.overlays_dirty = true;
            }
            drop(s);
            if live_pruned || prev_pruned {
                request_ui_repaint_if_visible(&self.egui_ctx);
            }
        }
        if let Some(st) = live_tac_update {
            self.tactical_map.update(st);
        } else if let Some(st) = tac_prewarm_state {
            self.tactical_map.prewarm(st);
        }

        // End-Game Scoreboard Screenshot capture (triggered via hotkey or UI button; runs off UI thread).
        if want_screenshot {
            let (x, y, w, h) = game_bounds(dbd_win);
            let mut frame = self.capturer.capture_rect_fresh(x, y, w, h);
            if !frame.is_valid() {
                frame = crate::capture::capture_gdi_rect(x, y, w, h);
            }
            let saved = crate::ui::runtime::save_scoreboard_screenshot_frame(
                &frame,
                &screenshot_char,
                screenshot_cur,
            );
            {
                let mut s = self.shared.write_or_recover();
                s.streak_screenshot_requested = false;
                match saved {
                    Ok(path) => {
                        let fname = path
                            .file_name()
                            .and_then(|n| n.to_str())
                            .unwrap_or("scoreboard.png")
                            .to_owned();
                        s.last_streak_screenshot = Some(path);
                        s.refresh_streak_screenshots();
                        s.streak_screenshot_status = format!("Скриншот сохранён: {fname}");
                    }
                    Err(err) => {
                        s.streak_screenshot_status = err;
                    }
                }
            }
            request_ui_repaint_if_visible(&self.egui_ctx);
        }

        let bw_running = self.bw_ctrl.lock_or_recover().is_running();
        // Auto-minimize the main settings window ONCE when the user actively switches INTO
        // fullscreen DBD covering the same monitor, completely removing the hidden WGL/Acrylic
        // surface from DWM composition during gameplay. Never minimizes while DBD runs in the
        // background, during/right after Alt+Tab, in windowed mode, on a second monitor, in Edit
        // Mode, or while Auto Bloodweb is active. Only latches `dbd_fg_session_minimized` when
        // minimization actually succeeds so boot-splash or Alt+Enter -> fullscreen transitions work!
        if !dbd_fg || dbd_win.is_none() {
            self.dbd_fg_entered_at = None;
            self.dbd_fg_session_minimized = false;
            self.last_auto_min_check = None;
        } else if let Some(wr) = dbd_win {
            let entered = *self.dbd_fg_entered_at.get_or_insert_with(Instant::now);
            let retry_due = self.last_auto_min_check.is_none_or(|(prev_wr, at)| {
                prev_wr != wr || at.elapsed() >= Duration::from_millis(250)
            });
            if !self.dbd_fg_session_minimized
                && retry_due
                && !alt_recent
                && !any_edit_mode
                && !hk_editing
                && !bw_running
                && entered.elapsed() >= Duration::from_millis(120)
                && crate::glass_scene::menu_hwnd().is_some()
            {
                self.last_auto_min_check = Some((wr, Instant::now()));
                if crate::glass_scene::minimize_menu_if_covered_by_fullscreen(Some(wr)) {
                    self.dbd_fg_session_minimized = true;
                }
            }
        }

        // Read-first / write-only-on-change engine sync: eliminates unconditional 62.5 Hz write
        // locks and keeps Win32 monitor queries, optical mutex locks, DXGI resets, and `log_step`
        // disk I/O completely outside `SharedRuntime::write_or_recover()`!
        let opt_status_changed = {
            let status = self.host.optical.status.lock_or_recover();
            if *status != self.last_optical_status {
                self.last_optical_status.clone_from(&status);
                true
            } else {
                false
            }
        };
        let new_overlay_error = self
            .host
            .take_error()
            .or_else(|| self.host.optical.error.lock_or_recover().take());
        let game_closed = self.previous_game.is_some_and(|old| match dbd_win {
            Some(w) => w.pid != old.pid,
            None => !crate::capture::window_still_owned(old.hwnd, old.pid),
        });
        let now_sync = Instant::now();
        let dbd_running_now = dbd_win.is_some();
        let menu_raw = crate::glass_scene::menu_hwnd().map_or(0, |h| h.0 as isize);

        let (
            ocr_reload_gen,
            core_status_changed,
            hud_w_for_cross,
            game_rect,
            bw_prev_needs_clear,
            pablo_unfocus_stop_eligible,
            expire_ocr_due,
            pablo_clear_due,
            in_lobby_idle_now,
            overlay_err_differs,
        ) = {
            let s = self.shared.read_or_recover();
            let hud_w = s.hud_window(dbd_win);
            let geom = dbd_win.map(|w| super::GameGeomKey {
                client: w,
                dpi: w.dpi(),
                borderless_or_popup: is_window_borderless_or_popup_style(w.hwnd),
                hud_scale_pct: s.cfg.hud_scale_pct,
                ui_scale_pct: s.cfg.ui_scale_pct,
                map_ocr_lang_mode: s.cfg.map_ocr_lang_mode,
                viewport_mode: s.cfg.game_viewport_mode,
                render_w: s.cfg.game_render_width,
                render_h: s.cfg.game_render_height,
                crop_x: s.cfg.game_crop_x,
                crop_y: s.cfg.game_crop_y,
                crop_w: s.cfg.game_crop_w,
                crop_h: s.cfg.game_crop_h,
                custom_stretch: s.cfg.game_custom_stretch,
            });
            (
                s.ocr_reload_gen,
                s.dbd_running != dbd_running_now
                    || s.dbd_foreground != dbd_fg
                    || (dbd_running_now && !dbd_fg && s.dbd_unfocused_since.is_none())
                    || ((!dbd_running_now || dbd_fg) && s.dbd_unfocused_since.is_some())
                    || s.using_dxgi != self.capturer.using_dxgi
                    || s.last_dbd_window != dbd_win,
                hud_w,
                geom,
                dbd_win.is_none() && s.bw_preview.is_some(),
                s.chase_detector.needs_reset() || s.chase_timer.running,
                s.force_ocr_now
                    && s.manual_ocr_at
                        .is_some_and(|at| now_sync.saturating_duration_since(at) >= Duration::from_secs(15)),
                s.match_state.pablo_clear_due_at.is_some_and(|due| now_sync >= due),
                s.match_state.is_confirmed_lobby() && !s.chase_detector.in_chase,
                new_overlay_error
                    .as_ref()
                    .is_some_and(|e| s.overlay_error.as_ref() != Some(e)),
            )
        };

        if ocr_reload_gen != self.seen_ocr_reload_gen {
            if self.ocr_tx.try_send(crate::ui::workers::OcrJob::Reload).is_ok() {
                self.seen_ocr_reload_gen = ocr_reload_gen;
            }
        }

        // O(1) memoized check OUTSIDE `shared` lock: reacts immediately to OS display changes
        // AND periodically checks physical monitors (catches monitor disconnects / resolution
        // changes in ALL overlay modes, including HUD Editor, OBS WindowCapture, and Legacy).
        let cur_display_gen = self.host.display_change_generation();
        let display_topology_changed = cur_display_gen != self.seen_display_change_gen;
        let mut monitor_topology_reconcile: Option<Vec<crate::capture::MonitorSnap>> = None;
        if display_topology_changed || self.last_monitor_poll.elapsed() >= Duration::from_secs(2) {
            self.last_monitor_poll = now_sync;
            let live_monitors = crate::capture::all_monitor_rects();
            let mut live_rects: Vec<(i32, i32, i32, i32)> = live_monitors
                .iter()
                .map(|m| (m.x, m.y, m.width, m.height))
                .collect();
            live_rects.sort_unstable();
            let rects_changed = !live_rects.is_empty() && live_rects != self.last_monitor_rects;
            if display_topology_changed || rects_changed {
                self.seen_display_change_gen = cur_display_gen;
                if !live_rects.is_empty() {
                    self.last_monitor_rects = live_rects;
                    crate::overlay::placement::refresh_monitor_cache(live_monitors.clone());
                    monitor_topology_reconcile = Some(live_monitors);
                }
                self.last_cross_inputs = None;
                self.overlay_caches.clear_all();
            }
        }
        let menu_epoch = hud_w_for_cross
            .is_none()
            .then(crate::glass_scene::menu_rect_epoch)
            .unwrap_or(0);
        let mut cross_bounds_update: Option<(i32, i32, i32, i32)> = None;
        if self.last_cross_inputs != Some((hud_w_for_cross, menu_raw, menu_epoch)) {
            self.last_cross_inputs = Some((hud_w_for_cross, menu_raw, menu_epoch));
            let cross_bounds = crosshair_target_bounds(hud_w_for_cross, menu_raw);
            if cross_bounds != self.prev_cross_bounds {
                self.prev_cross_bounds = cross_bounds;
                cross_bounds_update = Some(cross_bounds);
            }
        }

        // Release DXGI / buffer pools OUTSIDE `shared` lock when game closes or stays closed >= 5s.
        if game_closed {
            self.capturer.reset_dxgi_and_output();
            self.capturer.clear_pool();
            self.idle_capture_released = true;
            self.previous_game = None;
            self.unfocused_since = None;
            self.post_unfocus_dxgi_verify_at = None;
            self.post_unfocus_dxgi_retries = 0;
            self.dxgi_polls_since_return = 0;
            self.prev_menu_esc_bar = false;
            self.menu_esc_bar_streak = 0;
            self.post_tab_hud_verified = true;
            self.prev_hud_visible = false;
            self.prev_1v1_match_hud = false;
            self.lobby_bar_streak = 0;
            self.continue_bar_streak = 0;
            self.last_endgame_sig = None;
            self.last_menu_esc_sig = None;
            self.last_intro_sig = None;
        }
        if dbd_win.is_some() {
            self.previous_game = dbd_win;
            self.no_dbd_since = None;
            self.idle_capture_released = false;
        } else {
            let since = *self.no_dbd_since.get_or_insert_with(Instant::now);
            if !self.idle_capture_released && since.elapsed() >= Duration::from_secs(5) {
                self.capturer.reset_dxgi_and_output();
                self.capturer.clear_pool();
                self.idle_capture_released = true;
            }
            // Keep `unfocused_since` intact while exclusive-fullscreen DBD is minimized so
            // 1.5s Pablo stop and >=3s returning DXGI reset still fire on Alt-Tab back!
            self.prev_hud_visible = false;
            self.prev_1v1_match_hud = false;
            self.lobby_bar_streak = 0;
            self.continue_bar_streak = 0;
            self.last_endgame_sig = None;
            self.last_menu_esc_sig = None;
            self.last_intro_sig = None;
        }

        let geom_changed = game_rect != self.prev_game_rect;
        let fg_overlays_changed = dbd_fg_for_overlays != self.prev_dbd_fg_for_overlays;
        let returning_after_long_unfocus = dbd_fg_for_overlays
            && !self.prev_dbd_fg
            && self.unfocused_since.is_some_and(|t| t.elapsed() >= Duration::from_secs(3));
        let vision_ctx_changed = geom_changed || dbd_fg_for_overlays != self.prev_dbd_fg;

        if geom_changed {
            self.overlay_caches.clear_all();
            self.next_view_probe = Instant::now();
            self.view_probe_stable = 0;
            self.view_probe_clear_streak = 0;
            self.hud_miss_since = None;
            self.weak_hud_since = None;
            self.auto_start_gate = AutoStartGate::default();
        }
        if fg_overlays_changed {
            self.prev_dbd_fg_for_overlays = dbd_fg_for_overlays;
        }
        if vision_ctx_changed {
            let entering_dbd_fg = dbd_fg_for_overlays && !self.prev_dbd_fg;
            self.last_pablo_frame_at = None;
            self.last_status_frame_at = None;
            self.last_verified_hex_hud = None;
            self.prev_menu_esc_bar = false;
            self.menu_esc_bar_streak = 0;
            // Never mark HUD verified without positive gameplay evidence while Match Details
            // is hiding perks (e.g. window resize/move during Match Details!).
            self.post_tab_hud_verified = !self.tab_hides_perks;
            self.lobby_bar_streak = 0;
            self.continue_bar_streak = 0;
            self.last_endgame_sig = None;
            self.last_menu_esc_sig = None;
            self.last_intro_sig = None;
            if entering_dbd_fg {
                // Probe HUD & Map Intro immediately on the first live frame after returning from
                // Alt+Tab instead of waiting for a stale 1.5s-2.4s lobby/in-match throttle!
                let past = Instant::now() - Duration::from_secs(5);
                self.last_hud_scan = past;
                self.last_full_hud_scan = past;
                self.last_title_probe = past;
                self.last_ocr_scan = past;
                // Keep DXGI treated as transient until the first post-focus live desktop present
                // lands (cleared immediately on the very first present in `note_live_present`).
                self.capturer.mark_post_focus_recovery();
            } else if geom_changed && dbd_fg_for_overlays && self.tab_hides_perks {
                let past = Instant::now() - Duration::from_secs(5);
                self.last_hud_scan = past;
                self.last_full_hud_scan = past;
            }
            if !dbd_fg_for_overlays {
                self.prev_1v1_match_hud = false;
            }
            self.prev_game_rect = game_rect;
            self.prev_dbd_fg = dbd_fg_for_overlays;
        }

        // Post-Alt+Tab DXGI lifecycle OUTSIDE `shared` lock:
        // 1. On return from >=3s Alt+Tab, reset DXGI and defer re-init by 120ms so we don't race
        //    DX12 fullscreen swapchain re-creation at t=0ms!
        // 2. If DXGI polls >= 3 times outside idle lobby (or while a Tab/Esc capture is waiting!)
        //    without a live present within 900ms, bump `watchdog_resets` (which immediately
        //    alternates `DuplicateOutput1` <-> legacy `IDXGIOutput1::DuplicateOutput`!), preserve
        //    any in-flight `TabCapture`, and allow up to 2 verify retries.
        if returning_after_long_unfocus {
            self.capturer.reset_dxgi_and_output();
            self.capturer.defer_dxgi_init(Duration::from_millis(120));
            self.capturer.mark_post_focus_recovery();
            self.post_unfocus_dxgi_verify_at = Some(Instant::now());
            self.post_unfocus_dxgi_retries = 0;
            self.dxgi_polls_since_return = 0;
        } else if !dbd_fg_for_overlays {
            self.capturer.clear_post_focus_recovery();
            self.post_unfocus_dxgi_verify_at = None;
            self.post_unfocus_dxgi_retries = 0;
            self.dxgi_polls_since_return = 0;
        } else if let Some(returned_at) = self.post_unfocus_dxgi_verify_at {
            if self.capturer.has_live_present_since(returned_at) {
                self.post_unfocus_dxgi_verify_at = None;
                self.post_unfocus_dxgi_retries = 0;
                self.dxgi_polls_since_return = 0;
            } else if returned_at.elapsed() >= Duration::from_millis(900) {
                if self.dxgi_polls_since_return >= 3
                    && (!in_lobby_idle_now || self.tab_capture.pending_since.is_some())
                {
                    crate::log_step(
                        "DXGI post-Alt-Tab verify: zero live frames in 0.9s after return, resetting DXGI",
                    );
                    let reset_now = Instant::now();
                    self.capturer.note_watchdog_reset();
                    self.capturer.reset_dxgi_and_output();
                    self.capturer.defer_dxgi_init(Duration::from_millis(120));
                    self.capturer.mark_post_focus_recovery();
                    self.tab_async_meta.clear();
                    self.tab_capture.note_dxgi_recovery_reset(reset_now);
                    if self.post_unfocus_dxgi_retries < 2 {
                        self.post_unfocus_dxgi_retries =
                            self.post_unfocus_dxgi_retries.saturating_add(1);
                        self.post_unfocus_dxgi_verify_at = Some(reset_now);
                        self.dxgi_polls_since_return = 0;
                    } else {
                        self.post_unfocus_dxgi_verify_at = None;
                        self.post_unfocus_dxgi_retries = 0;
                        self.dxgi_polls_since_return = 0;
                    }
                } else {
                    self.post_unfocus_dxgi_verify_at = None;
                    self.post_unfocus_dxgi_retries = 0;
                    self.dxgi_polls_since_return = 0;
                }
            }
        }

        // Only clear `unfocused_since` once BOTH `dbd_fg` AND `dbd_win.is_some()` so a 1-tick
        // minimized-restore race can never wipe `unfocused_since` before `returning_after_long_unfocus` runs!
        let mut stop_pablo_now = false;
        if dbd_fg && dbd_win.is_some() {
            self.unfocused_since = None;
        } else if self.previous_game.is_some() {
            let since = *self.unfocused_since.get_or_insert_with(Instant::now);
            if since.elapsed() >= Duration::from_millis(1500) && pablo_unfocus_stop_eligible {
                stop_pablo_now = true;
            }
        }

        let need_shared_write = core_status_changed
            || display_topology_changed
            || monitor_topology_reconcile.is_some()
            || cross_bounds_update.is_some()
            || opt_status_changed
            || overlay_err_differs
            || game_closed
            || geom_changed
            || fg_overlays_changed
            || vision_ctx_changed
            || bw_prev_needs_clear
            || stop_pablo_now
            || expire_ocr_due
            || pablo_clear_due;
        if need_shared_write {
            let mut repaint_after = false;
            {
                let mut s = self.shared.write_or_recover();
                if display_topology_changed {
                    s.overlays_dirty = true;
                }
                if let Some(monitors) = monitor_topology_reconcile {
                    let moved = crate::overlay::placement::recover_offscreen_overlay_positions_live(
                        &mut s.cfg,
                        &monitors,
                        game_bounds(dbd_win),
                    );
                    s.overlays_dirty = true;
                    if moved > 0 {
                        crate::overlay::placement::invalidate_recorded_placements();
                        s.save_config();
                        repaint_after = true;
                    }
                }
                if core_status_changed {
                    s.dbd_running = dbd_running_now;
                    s.dbd_foreground = dbd_fg;
                    if dbd_running_now && !dbd_fg {
                        s.dbd_unfocused_since.get_or_insert(now_sync);
                    } else {
                        s.dbd_unfocused_since = None;
                    }
                    s.using_dxgi = self.capturer.using_dxgi;
                    s.last_dbd_window = dbd_win;
                    repaint_after = true;
                }
                if let Some(cross_bounds) = cross_bounds_update {
                    s.crosshair_bounds = cross_bounds;
                    if s.cfg.crosshair.enabled {
                        s.overlays_dirty = true;
                    }
                    repaint_after = true;
                }
                if opt_status_changed && s.optical_status != self.last_optical_status {
                    s.optical_status.clone_from(&self.last_optical_status);
                    repaint_after = true;
                }
                if let Some(error) = new_overlay_error {
                    if s.overlay_error.as_ref() != Some(&error) {
                        s.overlay_error = Some(error);
                        repaint_after = true;
                    }
                }
                if game_closed {
                    s.enter_lobby_and_cleanup(Instant::now(), LobbyReason::GameClosed, "");
                    s.overlays_dirty = true;
                }
                if geom_changed {
                    s.hud_view = None;
                    s.overlays_dirty = true;
                    if let Some(geom) = game_rect {
                        s.log_capture_geometry(geom.client, geom.dpi);
                    }
                }
                if fg_overlays_changed {
                    s.overlays_dirty = true;
                }
                if vision_ctx_changed {
                    s.match_state.on_focus_change(dbd_fg_for_overlays, Instant::now());
                    self.pablo_slot_switch_streak = 0;
                    s.hud_self_occluded = false;
                    s.hex.interrupt_observation();
                    s.invalidate_vision();
                }
                if bw_prev_needs_clear && s.bw_preview.is_some() {
                    s.bw_preview = None;
                    s.overlays_dirty = true;
                }
                if stop_pablo_now && s.stop_pablo_detection() {
                    s.overlays_dirty = true;
                }
                let now = Instant::now();
                if expire_ocr_due {
                    s.expire_manual_ocr(now);
                }
                if pablo_clear_due {
                    s.poll_pablo_post_match_clear(now);
                }
            }
            if repaint_after {
                request_ui_repaint_if_visible(&self.egui_ctx);
            }
        }

        // Track physical edges even while unfocused, so a held click/key cannot start 1v1 on return.
        // Finding #14: suppress 1v1 auto-start mouse/Ctrl triggers while the tactical map is open
        // AND until physical release of any mouse button consumed by the tactical map!
        let lmb_now = is_lmb_down();
        let rmb_now = is_rmb_down();
        let ctrl_now = is_ctrl_down();
        let tac_blocks_gameplay = step_tactical_mouse_suppression(
            &mut self.tactical_suppress_mouse_until_up,
            self.tactical_map.is_open(),
            tac_closed_this_tick,
            tac_consumed_mouse || self.tactical_map.take_consumed_mouse_click(),
            lmb_now,
            rmb_now,
        );
        let lmb_trigger = lmb_now && !self.prev_lmb && !tac_blocks_gameplay;
        let (auto_start_on, current_epoch) = {
            let s = self.shared.read_or_recover();
            (s.cfg.timer.enabled && s.cfg.timer_auto_mode && !hk_editing && dbd_fg && !tab_down, s.match_state.epoch)
        };
        if !auto_start_on {
            self.auto_start_gate = AutoStartGate::default();
            self.ctrl_chord_tainted = true;
        }
        if any_hotkey_fired || tac_blocks_gameplay {
            self.auto_start_gate.cancel_pending();
        }
        let mut ctrl_trigger = false;
        if ctrl_now && !self.prev_ctrl {
            self.ctrl_down_since = Some(Instant::now());
            self.ctrl_press_epoch = Some(current_epoch);
            self.ctrl_chord_tainted = !auto_start_on || !self.auto_start_gate.can_queue(current_epoch, Instant::now())
                || any_hotkey_fired || tac_blocks_gameplay || is_any_modifier_other_than_ctrl_down();
            self.ctrl_armed_fired = false;
        } else if ctrl_now {
            if any_hotkey_fired || tac_blocks_gameplay || is_any_modifier_other_than_ctrl_down() || self.ctrl_press_epoch != Some(current_epoch) {
                self.ctrl_chord_tainted = true;
            } else if !self.ctrl_chord_tainted
                && !self.ctrl_armed_fired
                && self.ctrl_down_since.map(|t| t.elapsed() >= Duration::from_millis(85)).unwrap_or(false)
            {
                ctrl_trigger = true;
                self.ctrl_armed_fired = true;
            }
        } else if self.prev_ctrl {
            if !self.ctrl_chord_tainted && !self.ctrl_armed_fired && !any_hotkey_fired && !tac_blocks_gameplay && self.ctrl_press_epoch == Some(current_epoch) {
                ctrl_trigger = true;
            }
            self.ctrl_down_since = None;
            self.ctrl_press_epoch = None;
            self.ctrl_chord_tainted = false;
            self.ctrl_armed_fired = false;
        }
        self.prev_lmb = lmb_now;
        self.prev_ctrl = ctrl_now;

        if auto_start_on && !any_hotkey_fired && !tac_blocks_gameplay && (lmb_trigger || ctrl_trigger)
            && self.shared.read_or_recover().timer.state == OneVOneState::Armed
        {
            self.auto_start_gate.queue(current_epoch, Instant::now());
        }

        // Modern DBD opens the identical Match Details / Players scoreboard on BOTH `Tab` and `Esc`!
        // Finding #8: allow bounded Esc scoreboard verification even during stale `Lobby` phase
        // (e.g. Match 2+ opening camera pan); `tab_worker.rs` requires positive scoreboard evidence
        // before committing match data or exiting Lobby.
        let esc_scoreboard_allowed = should_allow_esc_scoreboard_capture(
            tac_open_now,
            tac_closed_this_tick,
            self.tactical_map.is_open_or_opening(),
            alt_recent,
        );
        let scoreboard_held = tab_held || (esc_held_raw && esc_scoreboard_allowed);
        let scoreboard_tapped = tab_tapped || (esc_tapped_raw && esc_scoreboard_allowed);
        let scoreboard_down = scoreboard_held || scoreboard_tapped;

        let (shared_tab_hides_perks, hud_capture_enabled) = {
            let s = self.shared.read_or_recover();
            let hud_scan_on = dbd_win.is_some()
                && !bw_running
                && (s.cfg.tp_enabled
                    || (s.cfg.ds.enabled && s.cfg.ds_auto_detect)
                    || (s.cfg.timer.enabled && s.cfg.timer_auto_mode)
                    || s.cfg.chase_timer.enabled
                    || s.cfg.pablo_hex_tracker
                    || (s.wants_map_acquisition() && s.cfg.map_auto_detect));
            (s.tab_hides_perks, hud_scan_on)
        };
        if self.tab_hides_perks && !shared_tab_hides_perks {
            self.tab_hides_perks = false;
            self.menu_esc_bar_streak = 0;
        }
        let perks_were_hidden = self.tab_hides_perks;
        if !dbd_fg {
            self.last_tab_held = None;
            self.tab_hides_perks = false;
            self.menu_esc_bar_streak = 0;
            self.post_tab_hud_verified = true;
        } else if scoreboard_down {
            if !perks_were_hidden {
                self.last_verified_hex_hud = None;
                let mut hide_batch = Vec::with_capacity(2);
                {
                    let mut s = self.shared.write_or_recover();
                    s.tab_hides_perks = true;
                    s.hex.interrupt_observation();
                    // Hide Teammate Perks & DS IMMEDIATELY on Tab/Esc press in a SINGLE batched DComp
                    // Present1 (BEFORE TabCapture runs!) so right-of-avatar horizontal perks never
                    // overlap the Match Details scoreboard!
                    if !s.layout_studio_mode {
                        let (tp_upd, tp_rects) =
                            build_teammate_perks_overlay(&s, &mut self.overlay_caches, false, dbd_win);
                        hide_batch.push(tp_upd);
                        if let Some(rects) = tp_rects {
                            s.tp_overlay_rects = rects;
                        }
                        let (ds_upd, (ds_rects, ds_expired)) =
                            build_ds_overlay(&s, &mut self.overlay_caches, false, dbd_win, false);
                        hide_batch.push(ds_upd);
                        if let Some(rects) = ds_rects {
                            s.ds_overlay_rects = rects;
                        }
                        if ds_expired != 0 {
                            s.ds.clear_expired_slots(ds_expired);
                        }
                    }
                }
                if !hide_batch.is_empty() {
                    self.host.push_batch(hide_batch);
                }
                request_ui_repaint_if_visible(&self.egui_ctx);
            }
            self.last_tab_held = Some(Instant::now());
            self.tab_hides_perks = true;
            self.post_tab_hud_verified = false;
        } else if should_restore_perks_after_tab(
            self.tab_hides_perks,
            self.prev_menu_esc_bar,
            self.tab_capture.pending_since.is_some() || self.capturer.has_tab_async_pending(),
            alt_recent,
            hud_capture_enabled,
            self.post_tab_hud_verified,
            self.last_tab_held.map(|at| at.elapsed()),
        ) {
            // Finding #9: when HUD capture is active, require positive live gameplay HUD evidence
            // (`post_tab_hud_verified`) before restoring perks after Match Details; use the 650ms
            // recovery path ONLY when HUD capture is genuinely disabled/unavailable.
            self.tab_hides_perks = false;
        }
        if !self.tab_hides_perks && perks_were_hidden {
            self.shared.write_or_recover().tab_hides_perks = false;
            request_ui_repaint_if_visible(&self.egui_ctx);
        }
        let tab_covering_hud_pre = self
            .last_tab_held
            .is_some_and(|held| held.elapsed() < Duration::from_millis(200))
            || self.tab_capture.pending_since.is_some()
            || self.capturer.has_tab_async_pending();
        let allow_view_probe = {
            let s = self.shared.read_or_recover();
            let auto_bar_mode = s.cfg.game_viewport_mode == GameViewportMode::Auto;
            let any_continuous_detector = (s.cfg.ds.enabled && s.cfg.ds_auto_detect)
                || (s.cfg.timer.enabled && s.cfg.timer_auto_mode)
                || s.cfg.tp_enabled
                || s.cfg.chase_timer.enabled
                || s.cfg.pablo_hex_tracker
                || (s.wants_map_acquisition() && s.cfg.map_auto_detect)
                || s.cfg.bw_preview_enabled;
            let any_overlay = s.cfg.timer.enabled
                || s.cfg.chase_timer.enabled
                || s.cfg.map.enabled
                || s.cfg.ds.enabled
                || s.cfg.tp_enabled
                || s.cfg.streak.enabled
                || s.cfg.pablo_hex_tracker
                || s.cfg.crosshair.enabled
                || s.cfg.swf_party.enabled;
            // When all continuous vision detectors are OFF, probe up to 3 times on game start/resize
            // to lock 16:9 black bars for static overlays (Crosshair/Timer/Map) and then STOP so DXGI
            // is never repeatedly created and destroyed every 4s on non-16:9 monitors!
            auto_bar_mode && (any_continuous_detector || (any_overlay && self.view_probe_stable < 3))
        };
        if let Some(wr) = dbd_win.filter(|w| {
            allow_view_probe
                && dbd_fg
                && !alt_recent
                && !tab_covering_hud_pre
                && !bw_running
                && Instant::now() >= self.next_view_probe
                && is_non_16x9_rect(*w)
        }) {
            // DXGI-only capture: never falls back to all-black DX12 GDI on `NoChangeTimeout`!
            let sample = self.capturer.capture_rect_for_view_probe(wr.x, wr.y, wr.width, wr.height);
            if sample.is_valid() && sample.captured_at.elapsed() <= Duration::from_millis(250) {
                let mut s = self.shared.write_or_recover();
                let excluded = s.all_capture_included_overlay_rects();
                let cropped = wr.with_frame(&sample.clone().into_game_view_masked(&excluded));
                if cropped != wr {
                    // Centered 16:9 black bars confirmed!
                    self.view_probe_clear_streak = 0;
                    if s.hud_view != Some(cropped) {
                        s.hud_view = Some(cropped);
                        s.invalidate_vision();
                        s.log_capture_geometry(wr, wr.dpi());
                        self.last_status_frame_at = None;
                        self.auto_start_gate = AutoStartGate::default();
                        self.view_probe_stable = 0;
                        request_ui_repaint_if_visible(&self.egui_ctx);
                    } else {
                        self.view_probe_stable = self.view_probe_stable.saturating_add(1);
                    }
                } else if s.hud_view.is_some() {
                    // Sticky hysteresis: NEVER wipe a confirmed 16:9 bar lock on a dark loading,
                    // Nightfall, or fade frame! Only clear `hud_view` after 3 consecutive probes
                    // showing genuine bright non-overlay gameplay content inside BOTH bar bands.
                    if sample.bars_have_bright_content(&excluded) {
                        self.view_probe_clear_streak = self.view_probe_clear_streak.saturating_add(1);
                        if self.view_probe_clear_streak >= 3 {
                            s.hud_view = None;
                            s.invalidate_vision();
                            s.log_capture_geometry(wr, wr.dpi());
                            self.last_status_frame_at = None;
                            self.auto_start_gate = AutoStartGate::default();
                            self.view_probe_stable = 0;
                            self.view_probe_clear_streak = 0;
                            request_ui_repaint_if_visible(&self.egui_ctx);
                        }
                    } else {
                        self.view_probe_clear_streak = 0;
                        self.view_probe_stable = self.view_probe_stable.saturating_add(1);
                    }
                } else {
                    self.view_probe_stable = self.view_probe_stable.saturating_add(1);
                }
            }
            let has_lock = self.shared.read_or_recover().hud_view.is_some();
            let next_delay = if !has_lock && self.view_probe_stable < 4 {
                450
            } else if self.view_probe_clear_streak > 0 {
                500
            } else if self.view_probe_stable >= 6 {
                4000
            } else {
                1200
            };
            self.next_view_probe = Instant::now() + Duration::from_millis(next_delay);
        }
        let was_tab_capture_active =
            self.tab_capture.pending_since.is_some() || self.capturer.has_tab_async_pending();
        if let Some(wr) = dbd_win.filter(|_| dbd_fg && !bw_running) {
            let (
                enabled,
                ui_scale_pct,
                revision,
                map_generation,
                map_ocr_lang_mode,
                match_tab_complete,
                preserve_intro_tab_grace,
            ) = {
                let s = self.shared.read_or_recover();
                let map_generation = ((s.wants_map_acquisition() || s.cfg.chase_timer.enabled)
                    && s.cfg.map_detect_on_tab)
                    .then_some(s.map_requests.generation);
                let need_own_for_swf = s.swf.is_connected() && s.cfg.swf_sync_perks;
                let perks_complete = s.tp.has_all_twelve_perks()
                    && s.tp.scoreboard_read_complete()
                    && (!need_own_for_swf || s.tp.has_complete_own_perks());
                let need_tab_perks = s.cfg.tp_enabled && !perks_complete;
                let needs_new_match_map_check = s.has_recent_new_match_gap(now_tick)
                    || s.match_state.hud_absent_since().is_some();
                let map_already_read = map_generation.is_none()
                    || (!needs_new_match_map_check
                        && if s.wants_map_acquisition() {
                            s.match_state.map_read_for_match
                        } else {
                            s.has_confirmed_current_match_map()
                        });
                let rev = s.tab_revision();
                let has_intro_grace = self
                    .seen_tab_revision
                    .is_some_and(|prev| s.match_state.has_tab_intro_grace_from(prev.match_epoch));
                (
                    need_tab_perks || map_generation.is_some(),
                    s.cfg.ui_scale_pct,
                    rev,
                    map_generation,
                    s.cfg.map_ocr_lang_mode,
                    !need_tab_perks && map_already_read,
                    has_intro_grace,
                )
            };
            if !enabled {
                self.seen_tab_revision = Some(revision);
                self.tab_capture.cancel(scoreboard_held);
                self.tab_worker.clear_pending();
                self.capturer.clear_tab_async_pending();
                self.tab_async_meta.clear();
            } else {
                if self.seen_tab_revision != Some(revision) {
                    if should_cancel_tab_on_revision_change(
                        self.seen_tab_revision,
                        revision,
                        preserve_intro_tab_grace,
                    ) {
                        self.tab_capture.change_context(
                            self.seen_tab_revision,
                            revision,
                            scoreboard_held,
                        );
                        self.tab_worker.clear_pending();
                        self.capturer.clear_tab_async_pending();
                        self.tab_async_meta.clear();
                    }
                    self.seen_tab_revision = Some(revision);
                }
                // Phase 2 of non-blocking Tab/Esc capture: harvest any completed `DO_NOT_WAIT` staging
                // ring frames BEFORE scheduling a new probe (0 ms GPU wait on engine/hotkey thread!).
                while let crate::capture::AsyncTabReadback::Ready { frame: raw_tab, token } =
                    self.capturer.try_read_tab_async()
                {
                    let Some(pos) = self.tab_async_meta.iter().position(|m| m.token == token) else {
                        continue;
                    };
                    let meta = self.tab_async_meta.remove(pos);
                    let meta_rev_ok = meta.revision == revision
                        || (meta.revision.perk_generation == revision.perk_generation
                            && meta.revision.vision_revision == revision.vision_revision
                            && self
                                .shared
                                .read_or_recover()
                                .match_state
                                .has_tab_intro_grace_from(meta.revision.match_epoch));
                    if !meta_rev_ok {
                        continue;
                    }
                    let (frame, stretch_vp) = if meta.fallback_bar_crop {
                        (raw_tab.into_game_view_masked(&meta.excluded_bars), None)
                    } else if meta.vp.is_stretched() {
                        (raw_tab, Some(meta.vp))
                    } else {
                        (meta.vp.normalize_full_frame(raw_tab), None)
                    };
                    let valid = frame.is_valid();
                    self.tab_capture.note_probe_result(Instant::now(), valid, scoreboard_held);
                    if valid || meta.since_press_ms >= 200 {
                        self.tab_worker.submit_stretched(
                            TabJob {
                                revision: meta.revision,
                                map_generation: meta.map_generation,
                                map_ocr_lang_mode: meta.map_ocr_lang_mode,
                                press_seq: meta.press_seq,
                                since_press_ms: meta.since_press_ms,
                                ui_scale_pct: meta.ui_scale_pct,
                                frame,
                            },
                            stretch_vp,
                            scoreboard_held,
                        );
                        self.tab_worker.sync_completed(&mut self.tab_capture);
                    }
                }
                if !self.capturer.has_tab_async_pending() && !self.tab_async_meta.is_empty() {
                    self.tab_async_meta.clear();
                }

                self.tab_worker.sync_completed(&mut self.tab_capture);
                // Once all 12 perks and the current match's map are already read, stop post-release
                // probing immediately on release (even for quick <35ms Toggle-Tab closes so closing
                // Tab or checking ping mid-match never triggers 4 extra DXGI captures + Map OCR passes!).
                if match_tab_complete && !scoreboard_held {
                    self.tab_capture.accepted();
                }
                let now_tab = Instant::now();
                let dxgi_retry = self.capturer.is_in_transient_dxgi_retry();
                let probed_ms = if !match_tab_complete
                    && scoreboard_tapped
                    && !scoreboard_held
                    && !self.tab_capture.down
                {
                    // Ultra-quick Tab/Esc tap completed between 16ms ticks: register press + release cleanly!
                    let _ = self.tab_capture.poll_elapsed_with_retry(now_tab, true, dxgi_retry);
                    self.tab_capture.poll_elapsed_with_retry(now_tab, false, dxgi_retry)
                } else {
                    self.tab_capture
                        .poll_elapsed_with_retry(now_tab, scoreboard_held, dxgi_retry)
                };
                if let Some(since_press_ms) = probed_ms {
                    // Phase 1 of non-blocking Tab/Esc capture: enqueue a `0 ms` DXGI acquire + direct
                    // `&tex` staging copy into the 2-slot ring (rejecting pre-Tab frames via exact
                    // `LastPresentTime` QPC). Zero 16ms waits and zero blocking `ctx.Map(0)`!
                    let (vp, fallback_bar_crop, excluded_bars) = {
                        let s = self.shared.read_or_recover();
                        let vp = s
                            .resolve_viewport(Some(wr))
                            .unwrap_or_else(|| GameViewport::unstretched(wr));
                        let need_fallback = s.cfg.game_viewport_mode == GameViewportMode::Auto
                            && s.hud_view.is_none()
                            && is_non_16x9_rect(wr);
                        let excl = if need_fallback {
                            s.all_capture_included_overlay_rects()
                        } else {
                            Vec::new()
                        };
                        (vp, need_fallback, excl)
                    };
                    if self.post_unfocus_dxgi_verify_at.is_some() {
                        self.dxgi_polls_since_return = self.dxgi_polls_since_return.saturating_add(1);
                    }
                    self.tab_async_token_seq = self.tab_async_token_seq.wrapping_add(1).max(1);
                    let token = self.tab_async_token_seq;
                    match self.capturer.enqueue_tab_async(
                        vp.phys.x,
                        vp.phys.y,
                        vp.phys.width,
                        vp.phys.height,
                        self.tab_capture.press_qpc,
                        token,
                    ) {
                        crate::capture::AsyncEnqueueResult::Enqueued => {
                            if self.tab_async_meta.len() >= 2 {
                                self.tab_async_meta.remove(0);
                            }
                            self.tab_async_meta.push(super::PendingTabJobMeta {
                                token,
                                revision,
                                map_generation,
                                map_ocr_lang_mode,
                                press_seq: self.tab_capture.press_seq,
                                since_press_ms,
                                ui_scale_pct,
                                vp,
                                fallback_bar_crop,
                                excluded_bars,
                            });
                        }
                        crate::capture::AsyncEnqueueResult::NoNewFrame => {
                            if self.capturer.take_tab_recovery_reset() {
                                self.tab_async_meta.clear();
                                self.tab_capture.note_dxgi_recovery_reset(now_tab);
                            } else {
                                self.tab_capture.note_async_no_frame(now_tab);
                            }
                        }
                        crate::capture::AsyncEnqueueResult::FallbackGdi => {
                            let raw_tab = self.capturer.capture_rect_fresh_after(
                                vp.phys.x,
                                vp.phys.y,
                                vp.phys.width,
                                vp.phys.height,
                                self.tab_capture.pending_since,
                            );
                            let (frame, stretch_vp) = if fallback_bar_crop {
                                (raw_tab.into_game_view_masked(&excluded_bars), None)
                            } else if vp.is_stretched() {
                                (raw_tab, Some(vp))
                            } else {
                                (vp.normalize_full_frame(raw_tab), None)
                            };
                            let valid = frame.is_valid();
                            self.tab_capture.note_probe_result(now_tab, valid, scoreboard_held);
                            if valid || since_press_ms >= 200 {
                                self.tab_worker.submit_stretched(
                                    TabJob {
                                        revision,
                                        map_generation,
                                        map_ocr_lang_mode,
                                        press_seq: self.tab_capture.press_seq,
                                        since_press_ms,
                                        ui_scale_pct,
                                        frame,
                                    },
                                    stretch_vp,
                                    scoreboard_held,
                                );
                                self.tab_worker.sync_completed(&mut self.tab_capture);
                            }
                        }
                    }
                }
            }
        } else {
            self.tab_capture.cancel(scoreboard_held);
            self.tab_worker.clear_pending();
            self.capturer.clear_tab_async_pending();
            self.tab_async_meta.clear();
        }
        let now_tab_capture_active =
            self.tab_capture.pending_since.is_some() || self.capturer.has_tab_async_pending();
        if was_tab_capture_active && !now_tab_capture_active {
            // Trigger an immediate HUD scan right after TabCapture completes so `hud.rs` verifies
            // whether Match Details (`< BACK [ESC]`) is still open on screen or already closed!
            let past = Instant::now() - Duration::from_secs(1);
            self.last_hud_scan = past;
            self.last_full_hud_scan = past;
        }
        // Keep `hud.rs` from stealing DXGI presents while `TabCapture` is actively capturing,
        // plus a brief post-release grace so closing-Tab frames don't leak into HUD/OCR!
        let tab_covering_hud = now_tab_capture_active
            || self
                .last_tab_held
                .is_some_and(|held| held.elapsed() < Duration::from_millis(120));

        let (bw_preview_on, fast_chase_scan, chase_hot, in_lobby_idle) = {
            let s = self.shared.read_or_recover();
            (
                s.cfg.bw_preview_enabled,
                dbd_fg && s.cfg.chase_timer.enabled && s.cfg.pablo_auto_timer,
                s.chase_detector.wants_fast_poll(),
                s.match_state.is_confirmed_lobby() && !s.chase_detector.in_chase,
            )
        };
        let client = dbd_win
            .filter(|_| dbd_fg && bw_preview_on && !bw_running)
            .map(|w| (w, self.shared.read_or_recover().vision_revision));
        if self.preview_client != client {
            self.preview_generation = self.preview_generation.wrapping_add(1);
            self.preview_client = client;
            self.bw_preview_had_center = false;
            self.last_bw_preview_scan = Instant::now() - Duration::from_secs(5);
            let mut s = self.shared.write_or_recover();
            if s.bw_preview.take().is_some() {
                s.overlays_dirty = true;
            }
        }
        if let Ok((generation, preview)) = self.preview_rx.try_recv() {
            self.preview_pending = false;
            if generation == self.preview_generation {
                self.bw_preview_had_center = preview.is_some();
                let mut s = self.shared.write_or_recover();
                s.overlays_dirty |= s.bw_preview.is_some() || preview.is_some();
                s.bw_preview = preview;
            }
        }
        // Release engine_loop's DXGI duplication session while Auto Bloodweb runs so the two
        // threads NEVER contend over Windows' per-output DXGI Desktop Duplication session cap!
        if bw_running && !self.prev_bw_running {
            self.capturer.reset_dxgi();
        }
        // Bloodweb only exists in Lobby (never in a match): immediately clean up lingering map callouts
        // and teammate perks if Auto Bloodweb starts or Bloodweb preview detects a live Bloodweb center!
        if (bw_running && !self.prev_bw_running)
            || (self.bw_preview_had_center && !self.prev_bw_preview_had_center)
        {
            let cleaned = {
                let mut s = self.shared.write_or_recover();
                s.cleanup_for_lobby_or_endgame(Instant::now(), "Обнаружено лобби (Кровавая паутина)")
            };
            if cleaned {
                request_ui_repaint_if_visible(&self.egui_ctx);
            }
        }
        self.prev_bw_running = bw_running;
        self.prev_bw_preview_had_center = self.bw_preview_had_center;

        TickInput {
            dbd_win,
            dbd_fg,
            dbd_fg_for_overlays,
            alt_recent,
            auto_start_on,
            perks_were_hidden,
            tab_covering_hud,
            last_tab_held: self.last_tab_held,
            bw_running,
            bw_preview_on,
            fast_chase_scan,
            chase_hot,
            in_lobby_idle,
        }
    }
}

/// Decides whether a `TabRevision` transition should abort in-flight Tab/Esc scoreboard probing.
/// Preserves active early-spawn Match Details captures across a `confirm_new_map_intro` epoch bump
/// (where `tab_intro_grace` authorizes committing the in-flight capture into the new epoch!).
pub(in crate::ui) fn should_cancel_tab_on_revision_change(
    previous: Option<TabRevision>,
    next: TabRevision,
    has_intro_grace: bool,
) -> bool {
    let Some(prev) = previous else {
        return true;
    };
    if prev == next {
        return false;
    }
    let only_intro_epoch_bumped = has_intro_grace
        && prev.perk_generation == next.perk_generation
        && prev.vision_revision == next.vision_revision
        && next.match_epoch == prev.match_epoch.wrapping_add(1);
    !only_intro_epoch_bumped
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(in crate::ui) enum TacticalOpenTarget {
    Open { over_dbd: bool },
    DeferOverDbd,
}

/// Decides how to open the Tactical Map so an in-game open over foreground DBD NEVER runs
/// without `opened_over_dbd = true` (and `WH_MOUSE_LL` protection) while DBD's client window
/// rectangle/identity is transiently unavailable.
pub(in crate::ui) fn evaluate_tactical_open_target(
    from_preview: bool,
    dbd_fg: bool,
    dbd_win_present: bool,
) -> TacticalOpenTarget {
    if from_preview || !dbd_fg {
        TacticalOpenTarget::Open { over_dbd: false }
    } else if dbd_win_present {
        TacticalOpenTarget::Open { over_dbd: true }
    } else {
        TacticalOpenTarget::DeferOverDbd
    }
}

/// Hold-mode dismissal must latch reopen suppression whenever the physical base key remains down
/// (e.g. pressing Ctrl while holding Alt+M) so releasing the interfering modifier cannot reopen
/// the Tactical Map and wipe pins via Clear-on-open without first lifting the base key.
#[inline]
pub(in crate::ui) fn should_suppress_tactical_hold_reopen(base_vk_down: bool) -> bool {
    base_vk_down
}

/// Allows bounded Esc scoreboard verification even during a stale `Lobby` phase (e.g. Match 2+
/// opening camera pan); `tab_worker.rs` strictly requires positive scoreboard evidence before
/// committing perks/map or exiting `Lobby`.
#[inline]
pub(in crate::ui) fn should_allow_esc_scoreboard_capture(
    tac_open_now: bool,
    tac_closed_this_tick: bool,
    tac_open_or_opening: bool,
    alt_recent: bool,
) -> bool {
    !tac_open_now && !tac_closed_this_tick && !tac_open_or_opening && !alt_recent
}

/// Restores perk/DS visibility after Tab/Esc Match Details:
/// - When HUD capture is active (`hud_capture_enabled == true`), strictly requires positive
///   gameplay HUD verification (`post_tab_hud_verified`) so holding Alt >650ms over Match Details
///   or capturing non-gameplay frames can NEVER expose perks over the scoreboard.
/// - When HUD capture is genuinely disabled/unavailable (`hud_capture_enabled == false`),
///   provides a separate 650ms recovery path once Alt is not held.
pub(in crate::ui) fn should_restore_perks_after_tab(
    tab_hides_perks: bool,
    prev_menu_esc_bar: bool,
    tab_capture_active: bool,
    alt_recent: bool,
    hud_capture_enabled: bool,
    post_tab_hud_verified: bool,
    since_last_tab_held: Option<Duration>,
) -> bool {
    if !tab_hides_perks || prev_menu_esc_bar || tab_capture_active {
        return false;
    }
    if hud_capture_enabled {
        return post_tab_hud_verified
            && since_last_tab_held.is_none_or(|el| el >= Duration::from_millis(150));
    }
    !alt_recent && since_last_tab_held.is_some_and(|el| el >= Duration::from_millis(650))
}

/// Reconciles tactical-window consumed hotkeys with polled hotkey fires on the same tick
/// so one physical press dispatches at most one hotkey action (e.g. a fast `Alt+F5` close tap
/// where `Alt` lifts before `poll_synced` reads `F5` bit-0 cannot trigger `t_main` too).
pub(super) fn filter_polled_hotkeys_for_tactical_consume(
    fired: &[String],
    tac_consumed_hotkey: bool,
    bindings: &HashMap<String, String>,
) -> Vec<String> {
    if !tac_consumed_hotkey || fired.iter().any(|k| k == "swf_map_ping") {
        return fired.to_vec();
    }
    let Some(tac_vk) = bindings
        .get("swf_map_ping")
        .and_then(|s| KeyCombo::parse(s))
        .map(|c| c.vk)
    else {
        return fired.to_vec();
    };
    fired
        .iter()
        .filter(|hk| {
            if hk.as_str() == "bw_stop" {
                return true;
            }
            !bindings
                .get(hk.as_str())
                .and_then(|s| KeyCombo::parse(s))
                .is_some_and(|c| c.vk == tac_vk)
        })
        .cloned()
        .collect()
}

/// Bridges transient `find_dbd_window() == None` blips (e.g. during 1920x1080 -> 1280x720
/// Fullscreen Exclusive mode switches or Alt-Tab restore) for at most 1200ms from the last
/// valid observation ONLY while the previous HWND is still owned by DBD and not minimized.
/// Never reuses a destroyed, reassigned, or minimized HWND even if `dbd_fg` is true.
pub(super) fn resolve_dbd_window_with_grace(
    raw_win: Option<WindowRect>,
    _dbd_fg: bool,
    last_valid: Option<(WindowRect, Instant)>,
    now: Instant,
    still_owned_not_iconic: impl FnOnce(WindowRect) -> bool,
) -> (Option<WindowRect>, Option<(WindowRect, Instant)>) {
    const MODE_SWITCH_GRACE: Duration = Duration::from_millis(1200);
    if let Some(w) = raw_win {
        return (Some(w), Some((w, now)));
    }
    if let Some((prev, observed_at)) = last_valid {
        if now.saturating_duration_since(observed_at) < MODE_SWITCH_GRACE
            && still_owned_not_iconic(prev)
        {
            return (Some(prev), Some((prev, observed_at)));
        }
    }
    (None, None)
}

/// Tracks tactical-map Hold-mode dismissal latch: stays suppressed after any dismissal
/// (Esc, Space, pin click, or foreground app switch) until the physical hotkey base key is
/// observed released (independent of modifier toggles). Returns `true` when the host atomic
/// latch should also be cleared.
pub(in crate::ui) fn step_tactical_hold_reopen_latch(
    local_suppressed: &mut bool,
    host_suppressed: bool,
    tac_is_open: bool,
    tac_bind_held: bool,
    tac_base_vk_down: bool,
    tac_closed_this_tick: bool,
) -> bool {
    if !tac_is_open && !tac_bind_held && !tac_base_vk_down && !tac_closed_this_tick {
        *local_suppressed = false;
        true
    } else {
        if host_suppressed {
            *local_suppressed = true;
        }
        false
    }
}

/// Tracks tactical-map mouse suppression so clicks while the tactical map is open AND any
/// still-held mouse buttons consumed by closing/placing a marker can NEVER trigger 1v1 auto-start.
pub(in crate::ui) fn step_tactical_mouse_suppression(
    suppress_until_up: &mut bool,
    tac_is_open: bool,
    tac_closed_this_tick: bool,
    tac_consumed_mouse: bool,
    lmb_now: bool,
    rmb_now: bool,
) -> bool {
    if tac_is_open || tac_closed_this_tick || tac_consumed_mouse {
        *suppress_until_up = true;
    } else if !lmb_now && !rmb_now {
        *suppress_until_up = false;
    }
    *suppress_until_up
}

#[cfg(test)]
mod grace_tests {
    use super::*;

    #[test]
    fn tactical_hold_reopen_latch_stays_suppressed_until_physical_base_key_release() {
        let mut local_sup = false;
        let mut host_sup = true; // Dismissed via app switch / Esc / placement while holding Alt+M

        // 1. Still holding Alt+M on next tick over newly focused app -> latch MUST stay active!
        assert!(!step_tactical_hold_reopen_latch(&mut local_sup, host_sup, false, true, true, false));
        assert!(local_sup);

        // 2. User releases Alt while physical M is STILL held -> MUST STILL stay suppressed!
        assert!(!step_tactical_hold_reopen_latch(&mut local_sup, host_sup, false, false, true, false));
        assert!(local_sup);

        // 3. User re-presses Alt while M was never released -> STILL suppressed!
        assert!(!step_tactical_hold_reopen_latch(&mut local_sup, host_sup, false, true, true, false));
        assert!(local_sup);

        // 4. Same tick as close even if keys went up -> stays latched for this tick
        assert!(!step_tactical_hold_reopen_latch(&mut local_sup, host_sup, false, false, false, true));
        assert!(local_sup);

        // 5. Physical base key M finally released on subsequent tick -> clears both latches!
        assert!(step_tactical_hold_reopen_latch(&mut local_sup, host_sup, false, false, false, false));
        host_sup = false;
        assert!(!local_sup);
        assert!(!host_sup);
    }

    #[test]
    fn tactical_map_mouse_suppression_blocks_1v1_trigger_until_physical_release() {
        let mut sup = false;
        // 1. Tactical map open -> LMB click on pill or map is suppressed
        assert!(step_tactical_mouse_suppression(&mut sup, true, false, false, true, false));
        // 2. Click places pin and closes map immediately while physical LMB is still down -> suppressed
        assert!(step_tactical_mouse_suppression(&mut sup, false, true, true, true, false));
        // 3. Subsequent ticks while LMB is STILL held down after map closed -> STILL suppressed!
        assert!(step_tactical_mouse_suppression(&mut sup, false, false, false, true, false));
        // 4. Physical LMB released -> suppression clears cleanly!
        assert!(!step_tactical_mouse_suppression(&mut sup, false, false, false, false, false));
        // 5. Next genuine gameplay LMB press -> NOT suppressed!
        assert!(!step_tactical_mouse_suppression(&mut sup, false, false, false, true, false));
    }

    #[test]
    fn dbd_window_transition_grace_bridges_mode_switch_and_rejects_destroyed_hwnds() {
        let t0 = Instant::now();
        let w720 = WindowRect { hwnd: 7, pid: 42, x: 0, y: 0, width: 1280, height: 720 };

        let (eff, saved) = resolve_dbd_window_with_grace(Some(w720), true, None, t0, |_| false);
        assert_eq!(eff, Some(w720));
        assert_eq!(saved, Some((w720, t0)));

        // Transient None at +400ms while same HWND is still owned & non-iconic -> bridged, keeping t0!
        let (eff2, saved2) = resolve_dbd_window_with_grace(
            None,
            true,
            saved,
            t0 + Duration::from_millis(400),
            |_| true,
        );
        assert_eq!(eff2, Some(w720));
        assert_eq!(saved2, Some((w720, t0)));

        // After 1200ms from original observation -> expires cleanly!
        let (eff3, saved3) = resolve_dbd_window_with_grace(
            None,
            true,
            saved2,
            t0 + Duration::from_millis(1250),
            |_| true,
        );
        assert_eq!(eff3, None);
        assert_eq!(saved3, None);

        // Destroyed / replaced / minimized HWND MUST be rejected immediately even if dbd_fg == true!
        let (eff4, saved4) = resolve_dbd_window_with_grace(
            None,
            true,
            saved,
            t0 + Duration::from_millis(100),
            |_| false,
        );
        assert_eq!(eff4, None);
        assert_eq!(saved4, None);
    }

    #[test]
    fn tactical_consume_hotkey_reconciliation_prevents_double_dispatch_on_shared_vk() {
        let bindings = HashMap::from([
            ("t_main".into(), "F5".into()),
            ("swf_map_ping".into(), "Alt+F5".into()),
            ("s_win".into(), "F6".into()),
            ("bw_stop".into(), "F5".into()),
        ]);
        // Fast Alt+F5 close tap where Alt released before poll_synced read F5 bit-0 -> drops stale t_main,
        // preserves unrelated s_win and emergency bw_stop!
        let raw = vec!["t_main".to_string(), "s_win".to_string(), "bw_stop".to_string()];
        let filtered = filter_polled_hotkeys_for_tactical_consume(&raw, true, &bindings);
        assert_eq!(filtered, vec!["s_win".to_string(), "bw_stop".to_string()]);

        // When tactical window did NOT consume a hotkey, t_main stays intact.
        assert_eq!(filter_polled_hotkeys_for_tactical_consume(&raw, false, &bindings), raw);

        // When poll_synced already fired swf_map_ping itself, keep as-is.
        let with_tac = vec!["swf_map_ping".to_string()];
        assert_eq!(
            filter_polled_hotkeys_for_tactical_consume(&with_tac, true, &bindings),
            with_tac
        );
    }
}
