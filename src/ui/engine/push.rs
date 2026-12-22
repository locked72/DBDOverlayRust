use super::super::*;
use super::{EngineState, TickInput};

impl EngineState {
    pub(super) fn tick_push_overlays_and_sleep(
        &mut self,
        tick: &TickInput,
        mut hud_overlays_dirty: bool,
        tick_started: Instant,
    ) {
        // 6. HUD changes refresh only the overlays positioned or populated by that HUD.
        let perks_visibility_changed = tick.perks_were_hidden != self.tab_hides_perks;
        let (full_dirty, tick_timer, cur_1v1_sec, tick_chase_timer, cur_pablo_sec, tick_ds, tick_map, tick_swf_party) = {
            let s = self.shared.read_or_recover();
            let now_tick = Instant::now();
            let timer_running = s.cfg.timer.enabled && s.timer.state == OneVOneState::Running;
            let cur_1v1 = timer_running.then(|| s.timer.elapsed().max(0.0).floor() as u64);
            let need_timer_tick = timer_running
                && if s.cfg.timer_show_ms {
                    self.last_timer_push.elapsed() >= Duration::from_millis(75)
                } else {
                    cur_1v1 != self.last_1v1_sec
                };
            let pablo_running = s.cfg.chase_timer.enabled && s.chase_timer.running;
            let cur_pablo = pablo_running.then(|| s.chase_timer.current_sec().max(0.0).floor() as u64);
            let need_pablo_tick = pablo_running
                && if s.cfg.timer_show_ms {
                    self.last_chase_timer_push.elapsed() >= Duration::from_millis(75)
                } else {
                    cur_pablo != self.last_pablo_sec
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
            if ds_grace_expired != self.prev_ds_hud_grace_expired || tp_grace_expired != self.prev_tp_hud_grace_expired {
                self.prev_ds_hud_grace_expired = ds_grace_expired;
                self.prev_tp_hud_grace_expired = tp_grace_expired;
                hud_overlays_dirty = true;
            }
            let ds_active_now = s.cfg.ds.enabled && s.ds.any_active();
            if ds_active_now != self.prev_ds_any_active {
                self.prev_ds_any_active = ds_active_now;
                // Guarantees the final post-fade hide push fires right after the last DS timer expires.
                hud_overlays_dirty = true;
            }
            (
                s.overlays_dirty,
                need_timer_tick,
                cur_1v1,
                need_pablo_tick,
                cur_pablo,
                ds_active_now && self.last_ds_push.elapsed() >= Duration::from_millis(125),
                (!s.cfg.only_when_dbd_active || tick.dbd_fg_for_overlays || s.any_edit_mode())
                    && (s.layout_studio_mode || (s.cfg.map.enabled && (!s.cfg.map_hidden || s.cfg.edit_mode)))
                    && s.loaded_map
                        .as_ref()
                        .zip(self.overlay_caches.map_render_cache.as_ref())
                        .is_some_and(|(map, (_, last_frame, _))| {
                            *last_frame != map.picture.playback(now_tick).0
                        }),
                (s.cfg.swf_party.enabled || s.layout_studio_mode)
                    && s.swf.any_visible_chase_for_overlay(
                        s.cfg.swf_party_only_in_chase,
                        s.cfg.chase_timer.enabled,
                    )
                    && self.last_swf_party_push.elapsed() >= Duration::from_secs(1),
            )
        };

        if full_dirty {
            self.last_timer_push = Instant::now();
            self.last_chase_timer_push = Instant::now();
            self.last_ds_push = Instant::now();
            self.last_swf_party_push = Instant::now();
            self.last_1v1_sec = cur_1v1_sec;
            self.last_pablo_sec = cur_pablo_sec;
            push_all_overlays(
                &self.shared,
                &mut self.overlay_caches,
                &self.host,
                tick.dbd_fg_for_overlays,
                tick.dbd_win,
                self.tab_hides_perks,
            );
            request_ui_repaint_if_visible(&self.egui_ctx);
        } else {
            if cur_1v1_sec.is_none() {
                self.last_1v1_sec = None;
            }
            if cur_pablo_sec.is_none() {
                self.last_pablo_sec = None;
            }
            if tick_map {
                let s = self.shared.read_or_recover();
                let game = s.hud_window(tick.dbd_win);
                let allow_vis = !s.cfg.only_when_dbd_active || tick.dbd_fg_for_overlays || s.any_edit_mode();
                push_map_overlay(&s, &mut self.overlay_caches, &self.host, allow_vis, game);
            }
            if tick_timer {
                self.last_timer_push = Instant::now();
                self.last_1v1_sec = cur_1v1_sec;
                push_timer_only(&self.shared, &self.host, tick.dbd_fg_for_overlays, tick.dbd_win);
            }
            if tick_chase_timer {
                self.last_chase_timer_push = Instant::now();
                self.last_pablo_sec = cur_pablo_sec;
                push_chase_timer_only(
                    &self.shared,
                    &mut self.overlay_caches,
                    &self.host,
                    tick.dbd_fg_for_overlays,
                    tick.dbd_win,
                );
            }
            if tick_swf_party {
                self.last_swf_party_push = Instant::now();
                push_swf_party_only(
                    &self.shared,
                    &mut self.overlay_caches,
                    &self.host,
                    tick.dbd_fg_for_overlays,
                    tick.dbd_win,
                );
            }
            if hud_overlays_dirty || tick_ds || perks_visibility_changed {
                self.last_ds_push = Instant::now();
                let (ds_rects_upd, ds_expired_mask, tp_rects_upd) = {
                    let s = self.shared.read_or_recover();
                    let allow_vis = !s.cfg.only_when_dbd_active || tick.dbd_fg_for_overlays || s.any_edit_mode();
                    let perks_vis = !self.tab_hides_perks || s.layout_studio_mode;
                    let (ds_upd, ds_exp) = if hud_overlays_dirty
                        || perks_visibility_changed
                        || (allow_vis && (s.cfg.ds.enabled || s.layout_studio_mode))
                    {
                        push_ds(
                            &s,
                            &mut self.overlay_caches,
                            &self.host,
                            allow_vis && perks_vis,
                            tick.dbd_win,
                            perks_vis,
                        )
                    } else {
                        (None, 0)
                    };
                    let tp_upd = if hud_overlays_dirty || perks_visibility_changed {
                        push_teammate_perks(&s, &mut self.overlay_caches, &self.host, allow_vis && perks_vis, tick.dbd_win)
                    } else {
                        None
                    };
                    (ds_upd, ds_exp, tp_upd)
                };
                if ds_rects_upd.is_some() || ds_expired_mask != 0 || tp_rects_upd.is_some() {
                    let mut s = self.shared.write_or_recover();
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
                    request_ui_repaint_if_visible(&self.egui_ctx);
                }
            }
        }

        let (enabled, excluded, material, idle_sleep) = {
            let s = self.shared.read_or_recover();
            let active_tick = (s.cfg.timer.enabled && s.timer.state == OneVOneState::Running)
                || (s.cfg.chase_timer.enabled && s.chase_timer.running)
                || (s.cfg.ds.enabled && s.ds.any_active_for(s.cfg.ds_duration_sec))
                || s.any_edit_mode()
                || s.overlays_dirty;
            (
                s.optical_active(),
                s.cfg.exclude_from_capture,
                s.cfg.optical_material(),
                tick.dbd_win.is_none() && !tick.bw_running && !active_tick && !full_dirty,
            )
        };
        crate::glass_scene::sync_menu_capture_affinity(excluded);
        self.host
            .optical
            .update(enabled, excluded, tick.dbd_win.filter(|_| tick.dbd_fg), material);
        let target_sleep = Duration::from_millis(if idle_sleep { 50 } else { 16 });
        if let Some(rem) = target_sleep.checked_sub(tick_started.elapsed()) {
            if !rem.is_zero() {
                std::thread::sleep(rem);
            }
        }
    }
}
