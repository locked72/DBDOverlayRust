use super::super::*;
use super::{EngineState, TickInput};

use windows::Win32::Foundation::{CloseHandle, HANDLE};
use windows::Win32::System::Threading::{
    CreateWaitableTimerExW, SetWaitableTimer, WaitForSingleObject,
    CREATE_WAITABLE_TIMER_HIGH_RESOLUTION, INFINITE, TIMER_ALL_ACCESS,
};

/// Per-thread high-resolution Windows waitable timer (`CREATE_WAITABLE_TIMER_HIGH_RESOLUTION`,
/// Windows 10 1803+) with automatic fallback to `std::thread::sleep`.
/// Eliminates the 15.625ms Windows timer-tick quantization WITHOUT calling global `timeBeginPeriod(1)`!
pub(super) struct HighResWaitTimer {
    handle: Option<HANDLE>,
}

impl HighResWaitTimer {
    pub(super) fn new() -> Self {
        let handle = unsafe {
            CreateWaitableTimerExW(
                None,
                None,
                CREATE_WAITABLE_TIMER_HIGH_RESOLUTION,
                TIMER_ALL_ACCESS.0,
            )
            .ok()
            .filter(|h| !h.is_invalid())
        };
        Self { handle }
    }

    pub(super) fn sleep(&self, dur: Duration) {
        if dur.is_zero() {
            return;
        }
        if let Some(h) = self.handle {
            // Relative due time in negative 100-nanosecond intervals.
            let ticks = -((dur.as_nanos() / 100).clamp(1, i64::MAX as u128) as i64);
            unsafe {
                if SetWaitableTimer(h, &ticks, 0, None, None, false).is_ok() {
                    let _ = WaitForSingleObject(h, INFINITE);
                    return;
                }
            }
        }
        std::thread::sleep(dur);
    }
}

impl Drop for HighResWaitTimer {
    fn drop(&mut self) {
        if let Some(h) = self.handle.take() {
            unsafe {
                let _ = CloseHandle(h);
            }
        }
    }
}

impl EngineState {
    pub(super) fn tick_push_overlays_and_sleep(
        &mut self,
        tick: &TickInput,
        mut hud_overlays_dirty: bool,
        tick_started: Instant,
    ) {
        let push_start = crate::perf_diag::start();
        // Finalize completed Spin Wheel animations cleanly on the engine tick (works even when settings window is closed!)
        // Read-first guard ensures 0 write locks on idle ticks and in non-OverlayTools themes.
        {
            let now_spin = Instant::now();
            let needs_commit = self
                .shared
                .read_or_recover()
                .spin_wheel
                .has_uncommitted_finish(now_spin);
            if needs_commit {
                let mut s = self.shared.write_or_recover();
                if let Some((kind, winner)) = s.spin_wheel.tick_finish(now_spin) {
                    s.commit_wheel_winner(kind, winner);
                    drop(s);
                    request_ui_repaint_if_visible(&self.egui_ctx);
                }
            }
        }
        // 6. HUD changes refresh only the overlays positioned or populated by that HUD.
        let perks_visibility_changed = tick.perks_were_hidden != self.tab_hides_perks;
        let (
            full_dirty,
            tp_dirty,
            tick_timer,
            cur_1v1_sec,
            tick_chase_timer,
            cur_pablo_sec,
            tick_ds,
            tick_map,
            tick_swf_party,
            tick_ot_suite,
            tick_diag_test,
        ) = {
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
            // Track confirmed-Lobby AND 1.5s `!hud_visible` hide grace transitions so active DS
            // timers and Teammate Perks refresh immediately on `Lobby -> InMatch` AND hide right at 1.5s!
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
            let ot_active = s.cfg.ui_theme.is_overlay_tools();
            let ot_et_active = ot_active && s.cfg.ot_suite.event_timers.pos.enabled && s.event_timers.any_active(now_tick);
            let ot_et_expired_edge = ot_et_active != self.prev_ot_et_active;
            self.prev_ot_et_active = ot_et_active;
            let ot_wheel_spinning = ot_active && s.cfg.ot_suite.spin_wheel.pos.enabled && s.spin_wheel.is_spinning(now_tick);
            let ot_countdown_live = ot_active
                && s.cfg.ot_suite.countdown.pos.enabled
                && s.cfg.ot_suite.countdown.remaining_sec(crate::overlay_tools::now_unix_sec()) > 0;
            let ot_countdown_edge = ot_countdown_live != self.prev_ot_countdown_live;
            self.prev_ot_countdown_live = ot_countdown_live;
            let cur_diag_test_sec = s
                .diag_test_overlay_until
                .filter(|&u| u > now_tick)
                .map(|u| u.saturating_duration_since(now_tick).as_secs().saturating_add(1));
            let diag_test_changed = cur_diag_test_sec != self.prev_diag_test_sec;
            self.prev_diag_test_sec = cur_diag_test_sec;
            let need_ot_tick = ot_et_expired_edge
                || ot_countdown_edge
                || (ot_wheel_spinning && self.last_ot_suite_push.elapsed() >= Duration::from_millis(33))
                || (ot_et_active && self.last_ot_suite_push.elapsed() >= Duration::from_millis(100))
                || (ot_countdown_live && self.last_ot_suite_push.elapsed() >= Duration::from_secs(1));
            let swf_in_chase_now =
                (s.cfg.swf_party.enabled || s.layout_studio_mode) && s.swf.any_in_chase();
            let swf_chase_edge = swf_in_chase_now != self.prev_swf_in_chase;
            self.prev_swf_in_chase = swf_in_chase_now;
            (
                s.overlays_dirty,
                s.tp_dirty,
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
                swf_chase_edge
                    || (swf_in_chase_now && self.last_swf_party_push.elapsed() >= Duration::from_secs(1)),
                need_ot_tick,
                diag_test_changed,
            )
        };

        if full_dirty {
            self.last_timer_push = Instant::now();
            self.last_chase_timer_push = Instant::now();
            self.last_ds_push = Instant::now();
            self.last_swf_party_push = Instant::now();
            self.last_ot_suite_push = Instant::now();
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
            // Poll host telemetry ~50ms after overlay changes so preview indicators reflect live layers promptly.
            if let Some(soon) = Instant::now().checked_sub(Duration::from_millis(450)) {
                if self.last_diag_telemetry_sync > soon {
                    self.last_diag_telemetry_sync = soon;
                }
            }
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
                push_timer_only(
                    &self.shared,
                    &mut self.overlay_caches,
                    &self.host,
                    tick.dbd_fg_for_overlays,
                    tick.dbd_win,
                );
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
            if tick_ot_suite {
                self.last_ot_suite_push = Instant::now();
                push_ot_suite_only(
                    &self.shared,
                    &mut self.overlay_caches,
                    &self.host,
                    tick.dbd_fg_for_overlays,
                    tick.dbd_win,
                );
            }
            if tick_diag_test {
                let upd = {
                    let s = self.shared.read_or_recover();
                    crate::ui::overlays::build_diag_test_overlay(
                        &s,
                        s.hud_window(tick.dbd_win),
                        Instant::now(),
                    )
                };
                self.host.push(upd);
            }
            if hud_overlays_dirty || tp_dirty || tick_ds || perks_visibility_changed {
                self.last_ds_push = Instant::now();
                // Clear `tp_dirty` BEFORE taking the read snapshot so concurrent `TabWorker` updates
                // arriving while we render/push are NEVER overwritten!
                if tp_dirty {
                    self.shared.write_or_recover().tp_dirty = false;
                }
                let mut batch = Vec::with_capacity(2);
                let (ds_rects_upd, ds_expired_mask, tp_rects_upd) = {
                    let s = self.shared.read_or_recover();
                    let allow_vis = !s.cfg.only_when_dbd_active || tick.dbd_fg_for_overlays || s.any_edit_mode();
                    let perks_vis = !self.tab_hides_perks || s.layout_studio_mode;
                    let (ds_upd, ds_exp) = if hud_overlays_dirty
                        || tp_dirty
                        || perks_visibility_changed
                        || (allow_vis && (s.cfg.ds.enabled || s.layout_studio_mode))
                    {
                        let (upd, res) = build_ds_overlay(
                            &s,
                            &mut self.overlay_caches,
                            allow_vis && perks_vis,
                            tick.dbd_win,
                            perks_vis,
                        );
                        batch.push(upd);
                        res
                    } else {
                        (None, 0)
                    };
                    let tp_upd = if hud_overlays_dirty || tp_dirty || perks_visibility_changed {
                        let (upd, rects) = build_teammate_perks_overlay(
                            &s,
                            &mut self.overlay_caches,
                            allow_vis && perks_vis,
                            tick.dbd_win,
                        );
                        batch.push(upd);
                        rects
                    } else {
                        None
                    };
                    (ds_upd, ds_exp, tp_upd)
                };
                if !batch.is_empty() {
                    self.host.push_batch(batch);
                    if hud_overlays_dirty || tp_dirty || perks_visibility_changed {
                        if let Some(soon) = Instant::now().checked_sub(Duration::from_millis(450)) {
                            if self.last_diag_telemetry_sync > soon {
                                self.last_diag_telemetry_sync = soon;
                            }
                        }
                    }
                }
                if perks_visibility_changed {
                    request_ui_repaint_if_visible(&self.egui_ctx);
                }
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
                // Never wake egui on Monitor 2 just because Tab toggled perk visibility during live gameplay!
                if hud_overlays_dirty || tp_dirty || (perks_visibility_changed && !tick.dbd_fg) {
                    request_ui_repaint_if_visible(&self.egui_ctx);
                }
            }
        }

        // Reconcile severely clipped saved custom placements once actual rendered dimensions
        // become available after startup or profile switching (zero overhead in steady state).
        let rec_seq = crate::overlay::placement::recorded_placements_seq();
        if rec_seq != self.seen_recorded_placements_seq {
            self.seen_recorded_placements_seq = rec_seq;
            if !self.shared.read_or_recover().any_edit_mode() {
                let monitors = crate::overlay::placement::cached_monitor_rects();
                let recorded = crate::overlay::placement::recorded_placements_snapshot();
                if !monitors.is_empty() && !recorded.is_empty() {
                    let mut s = self.shared.write_or_recover();
                    let moved = crate::overlay::placement::reconcile_recorded_clipped_placements(
                        &mut s.cfg,
                        &monitors,
                        game_bounds(tick.dbd_win),
                        &recorded,
                    );
                    if moved > 0 {
                        crate::overlay::placement::invalidate_recorded_placements();
                        s.overlays_dirty = true;
                        s.save_config();
                        request_ui_repaint_if_visible(&self.egui_ctx);
                    }
                }
            }
        }

        let (enabled, excluded, material, active_tick, diag_enabled) = {
            let s = self.shared.read_or_recover();
            let active_tick = (s.cfg.timer.enabled && s.timer.state == OneVOneState::Running)
                || (s.cfg.chase_timer.enabled && s.chase_timer.running)
                || (s.cfg.ds.enabled && s.ds.any_active_for(s.cfg.ds_duration_sec))
                || (s.cfg.ui_theme.is_overlay_tools()
                    && (s.spin_wheel.is_spinning(Instant::now())
                        || s.event_timers.any_active(Instant::now())))
                || s.any_edit_mode()
                || s.diag_test_overlay_until.is_some_and(|u| u > Instant::now())
                || s.overlays_dirty
                || s.tp_dirty;
            (
                s.optical_active(),
                s.cfg.exclude_from_capture,
                s.cfg.optical_material(),
                active_tick,
                s.cfg.diag_log_enabled,
            )
        };
        crate::perf_diag::sync_enabled(diag_enabled);
        crate::glass_scene::sync_menu_capture_affinity(excluded);
        self.host
            .optical
            .update(enabled, excluded, tick.dbd_win.filter(|_| tick.dbd_fg), material);

        if crate::perf_diag::is_enabled()
            && self.last_perf_flush.elapsed() >= crate::perf_diag::flush_interval()
        {
            self.last_perf_flush = Instant::now();
            let summaries = crate::perf_diag::drain_summaries();
            if !summaries.is_empty() {
                let mut s = self.shared.write_or_recover();
                let log_on = s.cfg.diag_log_enabled || crate::perf_diag::is_enabled();
                s.diag_log.record_perf_summaries(log_on, &summaries);
            }
        }

        crate::perf_diag::record(crate::perf_diag::PerfMetric::OverlayPush, push_start);
        // Record pure engine-tick active work BEFORE sleeping (excluding idle wait time).
        crate::perf_diag::record(crate::perf_diag::PerfMetric::MainLoop, Some(tick_started));

        let async_in_flight =
            self.hud_async_inflight.is_some() || self.capturer.has_tab_async_pending();
        let target_ms = if async_in_flight {
            // Harvest non-blocking DXGI staging readbacks in <= 8ms with 0ms GPU stall!
            8
        } else if tick.dbd_fg || tick.bw_running || active_tick || full_dirty {
            16
        } else if tick.dbd_win.is_some() {
            // DBD is open in background (Alt+Tab): relax polling to 20 Hz to save CPU.
            50
        } else {
            // DBD is closed & idle: relax polling to 10 Hz.
            100
        };
        let target_sleep = Duration::from_millis(target_ms);
        if let Some(rem) = target_sleep.checked_sub(tick_started.elapsed()) {
            if !rem.is_zero() {
                self.wait_timer.sleep(rem);
            }
        }
    }
}
