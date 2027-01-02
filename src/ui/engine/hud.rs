use super::super::*;
use super::{AsyncHudMode, EngineState, TickInput};
use crate::capture::{AsyncEnqueueResult, AsyncHudBatch, AsyncHudReadback};

pub(in crate::ui) type LazyTpOcrKey = (TabRevision, Option<Instant>, u64);

pub(in crate::ui) fn lazy_tp_ocr_backoff_ms(attempts: u8) -> Option<u64> {
    match attempts {
        0 => Some(1200),
        1 => Some(2000),
        2 => Some(4000),
        3 => Some(8000),
        4..=7 => Some(15_000),
        _ => None,
    }
}

pub(in crate::ui) fn lazy_tp_ocr_attempts_for(
    state: Option<(LazyTpOcrKey, u8)>,
    cur_key: LazyTpOcrKey,
) -> u8 {
    match state {
        Some((prev_key, n)) if prev_key == cur_key => n,
        _ => 0,
    }
}

/// Pure guard deciding whether automatic Pablo chase detection MUST reject a fresh chase start:
/// - Always blocks on Menu/Lobby/Tally bars (`menu_or_lobby`) or confirmed `Lobby`.
/// - Blocks whenever live survivor HUD is NOT visible (`!pablo_hud_vis`) AND either we have not
///   yet confirmed an in-match HUD (`MatchPhase::Unknown` / Lobby — prevents animated campfire /
///   winter event boxes in the Party Lobby from falsely starting a chase!) OR HUD has been absent
///   for >= 850ms (escape/sacrifice/endgame transition).
pub(in crate::ui) fn should_block_auto_chase_start(
    menu_or_lobby: bool,
    pablo_hud_vis: bool,
    ms: &MatchState,
    sample_at: Instant,
) -> bool {
    menu_or_lobby
        || ms.is_confirmed_lobby()
        || (!pablo_hud_vis
            && (!ms.saw_hud_in_match()
                || ms.hud_absent_for(Duration::from_millis(850), sample_at)))
}

/// Live-HUD veto for bottom-left `< BACK/QUIT [ESC]` detection (`is_menu_esc_bar`):
/// Genuine gameplay HUD (4v1 portraits/names, 1v1 lone survivor, or Killer hook counter)
/// NEVER coexists with DBD's Pause / Match Details / Lobby / Main Menu screens.
/// Vetoing protects Teammate Perks, DS, and Pablo chase tracking against red map VFX or
/// survivor Visceral addons even when `TeammatePerks` occludes name strips.
pub(in crate::ui) fn should_veto_menu_esc_bar(
    menu_esc_bar: bool,
    in_confirmed_lobby: bool,
    live_hud_present: bool,
) -> bool {
    menu_esc_bar && !in_confirmed_lobby && live_hud_present
}

/// Pure state transition for `tab_hides_perks` driven by visual HUD scans (`FullHud` / `PabloOnly`).
/// - Keyboard `Tab`/`Esc` hides perks at 0 ms in `input.rs` (`scoreboard_down`).
/// - Visual-only hiding (`false -> true`, e.g. gamepad Pause Menu or returning from Alt+Tab into
///   an already-open menu) is allowed ONLY on `FullHud` after 2 consecutive unvetoed menu-bar
///   samples with NO live HUD, so a 1-frame visual false positive or `PabloOnly` scan can NEVER
///   blink Teammate Perks!
/// - Unhiding (`true -> false`) happens immediately once live HUD returns without `menu_esc_bar`
///   and without `tab_covering_hud`.
pub(in crate::ui) fn step_visual_perks_hide(
    tab_hides_perks: &mut bool,
    menu_esc_bar_streak: &mut u8,
    is_full_hud: bool,
    menu_esc_bar: bool,
    live_hud: bool,
    tab_covering_hud: bool,
) -> bool {
    if live_hud && !menu_esc_bar {
        *menu_esc_bar_streak = 0;
        if *tab_hides_perks && !tab_covering_hud {
            *tab_hides_perks = false;
            return true;
        }
        return false;
    }
    if menu_esc_bar && !live_hud {
        if is_full_hud {
            *menu_esc_bar_streak = menu_esc_bar_streak.saturating_add(1);
            if !*tab_hides_perks && *menu_esc_bar_streak >= 2 {
                *tab_hides_perks = true;
                return true;
            }
        }
        return false;
    }
    *menu_esc_bar_streak = 0;
    false
}

/// Pure visual Lobby / Post-Match bar streak tracker (independent of `tab_hides_perks` and
/// overlay self-occlusion so genuine Lobby / Post-Match cleanup is NEVER blocked).
/// Returns `(lobby_bar_cleanup, continue_bar_cleanup)`.
pub(in crate::ui) fn step_visual_lobby_bars(
    lobby_bar_streak: &mut u8,
    continue_bar_streak: &mut u8,
    lobby_play_bar: bool,
    post_match_continue_bar: bool,
    menu_esc_bar: bool,
    strong_hud: bool,
) -> (bool, bool) {
    if lobby_play_bar {
        *lobby_bar_streak = lobby_bar_streak.saturating_add(1);
    } else {
        *lobby_bar_streak = 0;
    }
    if post_match_continue_bar && !menu_esc_bar && !strong_hud {
        *continue_bar_streak = continue_bar_streak.saturating_add(1);
    } else {
        *continue_bar_streak = 0;
    }
    let lobby_bar_cleanup = (*lobby_bar_streak >= 2 && menu_esc_bar) || *lobby_bar_streak >= 3;
    let continue_bar_cleanup = *continue_bar_streak >= 4;
    (lobby_bar_cleanup, continue_bar_cleanup)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(in crate::ui) enum HudMatchAction {
    /// Positive visual Lobby or Post-Match bar confirmed cleanup.
    CleanupVisual { is_lobby: bool },
    /// Confirmed menu (Pause / Match Details) hides HUD: freeze `HudAbsent` clock and skip
    /// ambiguous HUD-absence updates while leaving independent lobby/endgame detection active.
    PauseForMenu,
    /// Insufficient HUD evidence caused by our own capture-included overlays: treat as unknown,
    /// preserve previous HUD state, and keep independent lobby/endgame detection active.
    PreserveSelfOccluded,
    /// Normal gameplay / absence observation fed into `MatchState::observe_hud`.
    ObserveHud,
}

/// Pure decision function coordinating visual Lobby/Post-Match cleanup (Finding #6),
/// Pause Menu absence-clock freezing (Finding #7), and self-occlusion preservation (Finding #10).
#[allow(clippy::too_many_arguments)]
pub(in crate::ui) fn step_hud_match_observation(
    lobby_bar_cleanup: bool,
    continue_bar_cleanup: bool,
    tab_hides_perks: bool,
    match_hud: bool,
    menu_or_lobby: bool,
    hud_occluded_inconclusive: bool,
    in_match_hud_visible: bool,
) -> HudMatchAction {
    if lobby_bar_cleanup || continue_bar_cleanup {
        return HudMatchAction::CleanupVisual {
            is_lobby: lobby_bar_cleanup,
        };
    }
    if tab_hides_perks {
        return HudMatchAction::PauseForMenu;
    }
    if !match_hud && !menu_or_lobby && hud_occluded_inconclusive && in_match_hud_visible {
        return HudMatchAction::PreserveSelfOccluded;
    }
    HudMatchAction::ObserveHud
}

/// Debounced stateful resolver for the local survivor HUD slot tracked by Pablo (`0` or `3`):
/// - In confirmed Lobby or confirmed 4v1 match (`is_four_surv_match`): resets to `(0, false)`.
/// - Once established on bottom 1v1 slot `3` (`prev_slot == 3 && prev_single`), requires 3
///   consecutive frames claiming slot `0` (or confirmed `is_four_surv_match`) before switching away,
///   so isolated false slot-0 portraits on snowy Ormond (24.633s, 26.633s, 65.067s) or empty
///   slot-1 + real slot-3 frames (25.500s–25.967s) never displace established slot 3!
/// - Preserves genuine 1v1 Survivor Dying/Carried/Hooked/Dead glyphs at slot 3.
#[allow(clippy::too_many_arguments)]
pub(in crate::ui) fn step_pablo_slot(
    prev_slot: usize,
    prev_single: bool,
    switch_streak: &mut u8,
    prev_hud_visible: bool,
    is_confirmed_lobby: bool,
    is_four_surv_match: bool,
    hud_vis: bool,
    portrait_slots: u8,
    occupied_mask: u8,
    statuses: [SurvivorHudStatus; 4],
    one_surv_slot_mask: u8,
) -> (usize, bool) {
    if is_confirmed_lobby || is_four_surv_match {
        *switch_streak = 0;
        return (0, false);
    }
    let slot0_solo = (one_surv_slot_mask & (1 << 0)) != 0;
    let slot3_solo = (one_surv_slot_mask & (1 << 3)) != 0;
    let slot0_occupied = (occupied_mask & (1 << 0)) != 0 || statuses[0] != SurvivorHudStatus::Other;
    let slot3_occupied =
        (occupied_mask & (1 << 3)) != 0 || statuses[3] != SurvivorHudStatus::Other || slot3_solo;
    let multi_with_slot0 = slot0_occupied && (occupied_mask.count_ones() >= 2 || slot3_occupied);

    if prev_slot == 3 && prev_single {
        let claims_slot0 =
            slot0_solo || multi_with_slot0 || statuses[0] != SurvivorHudStatus::Other;
        if claims_slot0 {
            *switch_streak = switch_streak.saturating_add(1);
            if *switch_streak >= 3 {
                *switch_streak = 0;
                return (0, !multi_with_slot0 && slot0_solo && !slot3_occupied);
            }
            return (3, true);
        }
        *switch_streak = 0;
        return (3, true);
    }

    *switch_streak = 0;
    if multi_with_slot0 {
        return (0, false);
    }
    // In a 1v1 Survivor match anchored at bottom slot 3, Dying/Carried/Hooked/Dead
    // sets `any_glyph = true` -> `hud_vis = true` while `one_surv_slot_mask` is skipped:
    // preserve slot 3 so Pablo sees the Down!
    let slot3_only_glyph = hud_vis
        && portrait_slots <= 1
        && statuses[3] != SurvivorHudStatus::Other
        && statuses[0..3].iter().all(|&st| st == SurvivorHudStatus::Other)
        && (prev_slot == 3 || !prev_hud_visible);
    let slot3_solo_only = slot3_solo
        && !slot0_solo
        && !slot0_occupied
        && statuses[0] == SurvivorHudStatus::Other;
    if slot3_only_glyph || slot3_solo_only {
        (3, true)
    } else if hud_vis {
        let keep_single = prev_single
            && portrait_slots <= 1
            && statuses[0] != SurvivorHudStatus::Other
            && statuses[1..4].iter().all(|&st| st == SurvivorHudStatus::Other);
        (0, keep_single)
    } else if slot0_solo {
        (0, true)
    } else if slot3_solo {
        (3, true)
    } else {
        (prev_slot, prev_single)
    }
}

/// Single-frame test wrapper over `step_pablo_slot` preserving legacy 9-argument unit test callers.
#[cfg(test)]
#[allow(clippy::too_many_arguments)]
pub(in crate::ui) fn resolve_pablo_slot(
    prev_slot: usize,
    prev_single: bool,
    prev_hud_visible: bool,
    is_confirmed_lobby: bool,
    is_four_surv_match: bool,
    hud_vis: bool,
    portrait_slots: u8,
    statuses: [SurvivorHudStatus; 4],
    one_surv_slot_for_1v1: Option<usize>,
) -> (usize, bool) {
    let mut streak = 0u8;
    let occupied_mask = if portrait_slots >= 2 { 0b1001 } else { 0 };
    let one_surv_slot_mask = one_surv_slot_for_1v1.map_or(0, |s| 1u8 << s);
    step_pablo_slot(
        prev_slot,
        prev_single,
        &mut streak,
        prev_hud_visible,
        is_confirmed_lobby,
        is_four_surv_match,
        hud_vis,
        portrait_slots,
        occupied_mask,
        statuses,
        one_surv_slot_mask,
    )
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(in crate::ui) struct HudWatchPlan {
    pub(in crate::ui) chase_detect_on: bool,
    pub(in crate::ui) pablo_hud_watch: bool,
    pub(in crate::ui) auto_ocr: bool,
    pub(in crate::ui) map_recognized: bool,
    pub(in crate::ui) new_match_win: bool,
    pub(in crate::ui) should_probe_title: bool,
    #[cfg(test)]
    pub(in crate::ui) want_endgame_cleanup: bool,
    pub(in crate::ui) end_watch: bool,
    pub(in crate::ui) end_ocr_now: bool,
    pub(in crate::ui) want_1v1_lobby_check: bool,
}

pub(in crate::ui) fn want_endgame_cleanup_for(s: &SharedRuntime, need_1v1: bool) -> bool {
    needs_endgame_ocr(
        should_hide_map_at_end(&s.cfg, s.loaded_map.is_some() || s.map_requests.pending),
        s.tp.has_any_match_state(),
        s.chase_detector.in_chase || s.chase_timer.records_for_match(),
    ) || s.ds.has_any_match_state()
        || s.timer.auto_round_in_progress()
        || (need_1v1 && s.timer.state == OneVOneState::Armed)
        || s.pablo_needs_endgame_cleanup()
        || s.hex.is_active()
}

pub(in crate::ui) fn compute_hud_watch_plan(
    s: &SharedRuntime,
    dbd_fg: bool,
    tab_covering_hud: bool,
    tab_hides_perks: bool,
    now_ocr: Instant,
) -> HudWatchPlan {
    let chase_detect_on = dbd_fg && s.cfg.chase_timer.enabled && s.cfg.pablo_auto_timer;
    let pablo_hud_watch = dbd_fg && s.cfg.chase_timer.enabled;
    let n1v1 = dbd_fg && s.cfg.timer.enabled && s.cfg.timer_auto_mode;
    let intro_cleanup = s.needs_intro_cleanup_probe();
    // SWF Economy Mode: skip local Map Intro OCR when a remote teammate is actively
    // scanning maps (the Map is identical for all 4 players). Local Hex strip scanning
    // stays active in lightweight personal-Hex mode (0% idle white-toast OCR) so personal
    // Hexes shown only on one teammate's screen (Plaything, Third Seal, Face the Darkness,
    // Two Can Play, etc.) are still detected and synced to the whole party!
    let swf_skip_map =
        s.cfg.swf_economy_mode && s.cfg.swf_sync_map && s.swf.has_remote_map_scanner();
    let wants_map = s.wants_map_acquisition();
    let pablo_has_map = s.has_confirmed_current_match_map();
    let missed_endgame_gap = s.match_state.hud_absent_since().is_some()
        || s.has_recent_new_match_gap(now_ocr);
    let early_intro_burst = if wants_map {
        s.match_state.in_match_early_intro_burst(now_ocr)
    } else {
        !pablo_has_map && s.match_state.in_match_early_intro_burst(now_ocr)
    };
    let new_match_win = missed_endgame_gap || early_intro_burst;
    // Even in SWF Economy Mode with all local detectors delegated, keep lightweight Lobby
    // HUD watching active while in confirmed Lobby so we detect `Lobby -> InMatch` cleanly
    // and replay buffered teammate Hexes / Perks / Map immediately on spawn!
    let swf_lobby_watch = dbd_fg
        && s.swf.is_connected()
        && s.match_state.is_confirmed_lobby()
        && ((s.cfg.pablo_hex_tracker && s.cfg.swf_sync_hex)
            || (wants_map && s.cfg.swf_sync_map)
            || (s.cfg.tp_enabled && s.cfg.swf_sync_perks));
    // DBD Map Intro only appears in the first ~18s of a match; stop background lower-left
    // probing once uninterrupted InMatch exceeds 25s (Tab and manual Ctrl+F8 stay active).
    let past_intro_window = s.match_state.in_match_past_intro_window(now_ocr) && !new_match_win;
    let map_recognized = if wants_map {
        s.match_state.map_read_for_match
    } else {
        pablo_has_map
    };
    let map_probe = s.cfg.map_auto_detect
        && !swf_skip_map
        && !past_intro_window
        && ((wants_map && (!s.match_state.map_read_for_match || new_match_win))
            || (!wants_map && s.cfg.chase_timer.enabled && (!pablo_has_map || new_match_win)));
    let strong_match_hud = s.match_state.has_strong_match_hud();
    let retained_strong_masked = tab_hides_perks || s.hud_self_occluded;
    let want_endgame_cleanup = want_endgame_cleanup_for(s, n1v1);
    let want_1v1_lobby_check =
        n1v1 && (s.timer.state != OneVOneState::Running || s.timer.auto_round_in_progress());
    // Keep lightweight 240ms FullHud transition watching active when manual Pablo is enabled
    // so Lobby -> Match 2 transitions and match end are observed without 60ms PabloOnly ticks.
    let end_watch = dbd_fg
        && (want_endgame_cleanup
            || (s.cfg.ds.enabled && s.cfg.ds_always_show_slots)
            || n1v1
            || swf_lobby_watch
            || s.cfg.chase_timer.enabled);
    // Match `ocr_hex.rs::check_endgame` 1-to-1 so `endgame_due_soon` never stays latched
    // while live 4v1 HUD is strong, while STILL running Endgame/Lobby checks whenever
    // `StrongFourSurv` is only retained behind `tab_hides_perks` or `hud_self_occluded`!
    let end_ocr_now = dbd_fg
        && (want_1v1_lobby_check
            || ((!strong_match_hud || retained_strong_masked) && want_endgame_cleanup));
    let auto_ocr = dbd_fg
        && !tab_covering_hud
        && (((wants_map || s.cfg.chase_timer.enabled) && s.cfg.map_auto_detect && !swf_skip_map)
            || intro_cleanup);
    HudWatchPlan {
        chase_detect_on,
        pablo_hud_watch,
        auto_ocr,
        map_recognized,
        new_match_win,
        should_probe_title: map_probe || intro_cleanup,
        #[cfg(test)]
        want_endgame_cleanup,
        end_watch,
        end_ocr_now,
        want_1v1_lobby_check,
    }
}

pub(super) struct HudScanContext {
    pub(super) need_1v1: bool,
    pub(super) in_confirmed_lobby: bool,
    pub(super) has_strong_match_hud: bool,
    pub(super) auto_ocr: bool,
    pub(super) force_ocr: bool,
    pub(super) ocr_lang_mode: i32,
    pub(super) map_recognized: bool,
    pub(super) new_match_window: bool,
    pub(super) do_ocr: bool,
    pub(super) regular_ocr: bool,
    pub(super) lobby_play_bar: bool,
    pub(super) menu_esc_bar: bool,
    pub(super) cached_end_roi: Option<Frame>,
    pub(super) cached_map_roi: Option<Frame>,
    pub(super) cached_left_hud: Option<Frame>,
}

impl EngineState {
    pub(super) fn tick_hud_ocr_and_hex(&mut self, tick: &TickInput) -> bool {
        let Some(wr) = tick.dbd_win else {
            return false;
        };
        let mut hud_overlays_dirty = false;
        let vp = self
            .shared
            .read_or_recover()
            .resolve_viewport(Some(wr))
            .unwrap_or_else(|| GameViewport::unstretched(wr));
        // Sync live preview from BloodwebController while bot is actively running.
        // In `Auto` mode when `hud_view` was not locked before Auto Bloodweb started (since
        // `view_probe` pauses while `bw_running`), the bot probes 16:9 black bars on its own
        // and emits previews for the active sub-rect inside `wr`; accept those cleanly too!
        if tick.bw_running && tick.bw_preview_on {
            let allow_auto_subrect = vp.phys == wr;
            let prev = self
                .bw_ctrl
                .lock_or_recover()
                .status
                .lock_or_recover()
                .last_preview
                .clone()
                .filter(|preview| {
                    (preview.0, preview.1, preview.2, preview.3)
                        == (vp.phys.x, vp.phys.y, vp.phys.width, vp.phys.height)
                        || (allow_auto_subrect
                            && preview.2 > 0
                            && preview.3 > 0
                            && preview.0 >= wr.x
                            && preview.1 >= wr.y
                            && preview.0.saturating_add(preview.2) <= wr.x.saturating_add(wr.width)
                            && preview.1.saturating_add(preview.3) <= wr.y.saturating_add(wr.height))
                });
            let mut s = self.shared.write_or_recover();
            let changed = match (&prev, &s.bw_preview) {
                (Some(next), Some(old)) => !Arc::ptr_eq(next, old),
                (None, None) => false,
                _ => true,
            };
            if changed {
                s.bw_preview = prev;
                s.overlays_dirty = true;
            }
        } else if !tick.bw_preview_on && self.shared.read_or_recover().bw_preview.is_some() {
            let mut s = self.shared.write_or_recover();
            if s.bw_preview.take().is_some() {
                s.overlays_dirty = true;
            }
        }

        let mut paired_hex_right: Option<Frame> = None;
        if tick.bw_running || tick.tab_covering_hud || !tick.dbd_fg {
            if self.hud_async_inflight.take().is_some() {
                self.capturer.clear_hud_async_pending();
            }
        }
        let mut pre_captured: Option<(AsyncHudBatch, Instant, AsyncHudMode)> = None;
        if let Some((enq_vp, enq_at, mode)) = self.hud_async_inflight {
            if enq_vp != vp {
                self.hud_async_inflight = None;
                self.capturer.clear_hud_async_pending();
            } else {
                match self.capturer.try_read_hud_batch_async() {
                    AsyncHudReadback::Ready(batch) => {
                        self.hud_async_inflight = None;
                        pre_captured = Some((*batch, enq_at, mode));
                    }
                    AsyncHudReadback::Pending if enq_at.elapsed() < Duration::from_millis(90) => {
                        // Wait one 16ms tick for the low-priority async GPU copy to retire
                        // with zero GPU stall; defer `run_hex_scan` until the paired frame lands.
                        return hud_overlays_dirty;
                    }
                    AsyncHudReadback::Pending | AsyncHudReadback::None => {
                        self.hud_async_inflight = None;
                        self.capturer.clear_hud_async_pending();
                    }
                }
            }
        }

        // Adaptive Pablo polling: 60ms (~16.7 Hz) whenever a chase is active or any early claw
        // fade-in hint appeared, relaxing to 80ms (12.5 Hz) during calm walking/repairing.
        let hud_interval = if tick.fast_chase_scan && !tick.in_lobby_idle {
            if tick.chase_hot { 60 } else { 80 }
        } else {
            240
        };
        // Never contend with Auto Bloodweb over DXGI desktop duplication while the bot is running in lobby.
        if !tick.bw_running
            && (pre_captured.is_some()
                || self.last_hud_scan.elapsed() >= Duration::from_millis(hud_interval))
        {
            if let Some(mut ocr_ctx) = self.run_hud_scan(
                tick,
                vp,
                hud_interval,
                pre_captured,
                &mut paired_hex_right,
                &mut hud_overlays_dirty,
            ) {
                self.run_endgame_and_map_ocr(tick, vp, &mut ocr_ctx);
            }
        }

        if self.hud_async_inflight.is_none() {
            self.run_hex_scan(tick, vp, &mut paired_hex_right);
        }
        hud_overlays_dirty
    }

    #[allow(clippy::too_many_arguments)]
    fn run_hud_scan(
        &mut self,
        tick: &TickInput,
        vp: GameViewport,
        hud_interval: u64,
        pre_captured: Option<(AsyncHudBatch, Instant, AsyncHudMode)>,
        paired_hex_right: &mut Option<Frame>,
        hud_overlays_dirty: &mut bool,
    ) -> Option<HudScanContext> {
        let now_ocr = Instant::now();
        let (
            need_ds,
            need_1v1,
            need_tp,
            chase_detect_on,
            pablo_hud_watch,
            mut hud_scale,
            auto_ocr,
            force_ocr,
            ocr_lang_mode,
            need_bw_prev,
            map_recognized,
            new_match_window,
            should_probe_title,
            in_confirmed_lobby,
            has_strong_match_hud,
            hud_self_occluded,
            need_endgame_watch,
            need_endgame_ocr_now,
            want_1v1_lobby_check,
            lobby_clear_fresh,
            hex_enabled,
        ) = {
            let s = self.shared.read_or_recover();
            let n1v1 = tick.dbd_fg && s.cfg.timer.enabled && s.cfg.timer_auto_mode;
            let strong_match_hud = s.match_state.has_strong_match_hud();
            let self_occluded = s.hud_self_occluded;
            let plan = compute_hud_watch_plan(
                &s,
                tick.dbd_fg,
                tick.tab_covering_hud,
                self.tab_hides_perks,
                now_ocr,
            );
            (
                tick.dbd_fg && s.cfg.ds.enabled && s.cfg.ds_auto_detect,
                n1v1,
                tick.dbd_fg && s.cfg.tp_enabled && !tick.tab_covering_hud,
                plan.chase_detect_on,
                plan.pablo_hud_watch,
                s.effective_hud_scale(),
                plan.auto_ocr,
                s.force_ocr_now,
                s.cfg.map_ocr_lang_mode,
                tick.dbd_fg
                    && s.cfg.bw_preview_enabled
                    && !tick.bw_running
                    && !strong_match_hud,
                plan.map_recognized,
                plan.new_match_win,
                plan.should_probe_title,
                s.match_state.is_confirmed_lobby(),
                strong_match_hud,
                self_occluded,
                plan.end_watch,
                plan.end_ocr_now,
                plan.want_1v1_lobby_check,
                s.is_lobby_ocr_clear_for_1v1(),
                tick.dbd_fg && s.cfg.pablo_hex_tracker,
            )
        };

        let regular_ocr = self.last_ocr_scan.elapsed() >= Duration::from_millis(1200);
        // Only apply idle 1500ms lobby throttle while a real lobby/menu bar is still visible;
        // once Match 2+ loading/camera pan starts (bars gone), probe at 320ms immediately!
        let actively_in_lobby_ui = in_confirmed_lobby
            && (self.prev_menu_esc_bar || self.lobby_bar_streak > 0 || self.continue_bar_streak > 0);
        let probe_ms = if force_ocr {
            0
        } else if actively_in_lobby_ui || (has_strong_match_hud && !new_match_window) {
            1500
        } else {
            320
        };
        let min_auto_ocr_gap = if has_strong_match_hud && !new_match_window {
            Duration::from_millis(2400)
        } else {
            Duration::from_millis(450)
        };
        let auto_ocr_ready = self.last_ocr_scan.elapsed() >= min_auto_ocr_gap;
        let fast_probe = self.last_title_probe.elapsed() >= Duration::from_millis(probe_ms);
        // Gate `do_ocr` on BOTH `fast_probe` and `auto_ocr_ready` so `regular_ocr` (1200ms)
        // never latches `do_ocr = true` across every 65ms tick between 1.2s and 2.4s.
        let do_ocr = tick.dbd_fg
            && !tick.tab_covering_hud
            && (force_ocr || (auto_ocr && should_probe_title && fast_probe && auto_ocr_ready));
        let need_hud_strip = need_ds
            || need_1v1
            || need_tp
            || chase_detect_on
            || need_endgame_watch
            || hex_enabled
            || (auto_ocr && should_probe_title)
            || force_ocr;
        if !need_hud_strip && !need_bw_prev && !tick.bw_running && self.capturer.using_dxgi {
            // Debounce DXGI teardown by 2.5s so a transient 1-tick `!dbd_fg` focus dip or Tab
            // pause never tears down & rebuilds the entire D3D11 + DXGI duplication stack!
            let idle_since = *self.no_capture_needed_since.get_or_insert_with(Instant::now);
            if idle_since.elapsed() >= Duration::from_millis(2500) {
                self.capturer.reset_dxgi();
                self.no_capture_needed_since = None;
            }
        } else {
            self.no_capture_needed_since = None;
        }

        let bw_preview_interval = if self.bw_preview_had_center { 240 } else { 1100 };
        if need_bw_prev
            && !self.preview_pending
            && self.last_bw_preview_scan.elapsed() >= Duration::from_millis(bw_preview_interval)
        {
            self.last_bw_preview_scan = Instant::now();
            // Send raw frame to `bw_preview_worker` so full-screen Stretched bilinear un-stretch
            // runs on the EcoQoS worker thread instead of stalling the 16ms engine loop!
            let raw = self.capturer.capture_rect(vp.phys.x, vp.phys.y, vp.phys.width, vp.phys.height);
            if raw.is_valid() {
                let cfg = self.shared.read_or_recover().cfg.clone();
                self.preview_pending = self
                    .preview_tx
                    .try_send((self.preview_generation, raw, vp, cfg))
                    .is_ok();
            }
        }

        let mut cached_end_roi: Option<Frame> = None;
        let mut cached_map_roi: Option<Frame> = None;
        let mut cached_left_hud: Option<Frame> = None;
        let mut lobby_play_bar = false;
        let mut post_match_continue_bar = false;
        let mut menu_esc_bar = self.prev_menu_esc_bar;
        if !need_hud_strip || tick.tab_covering_hud || tick.alt_recent {
            self.last_hud_scan = Instant::now();
        } else {
            let capture_w = hud_capture_width(vp.logical_w, vp.logical_h);
            let pablo_w = pablo_capture_width(vp.logical_w, vp.logical_h);
            let hex_w = hex_strip_width(vp.logical_w, vp.logical_h);
            let end_lx = (vp.logical_w as f32 * 0.70) as i32;
            let end_ly = (vp.logical_h as f32 * 0.82) as i32;
            let end_lw = (vp.logical_w - end_lx).max(1);
            let end_lh = (vp.logical_h - end_ly).max(1);
            let (map_lx, map_ly, map_lw, map_lh) = crate::map_overlay::map_intro_region(vp.logical_w, vp.logical_h);
            let left_rect = vp.logical_to_phys_rect(0, 0, capture_w, vp.logical_h);
            // Small lookahead prevents a 240ms Full HUD cadence (Pablo OFF) from skipping Hex
            // whenever WinRT OCR shifts `next_hex_scan` slightly past the HUD tick boundary.
            let hex_lookahead = if tick.fast_chase_scan {
                Duration::from_millis(25)
            } else {
                Duration::from_millis(80)
            };
            let hex_due_now = hex_enabled
                && !tick.bw_running
                && !self.hex_busy.load(Ordering::Acquire)
                && Instant::now() + hex_lookahead >= self.next_hex_scan;
            let full_hud_due = !tick.fast_chase_scan
                || self.last_full_hud_scan.elapsed() >= Duration::from_millis(220)
                || !self.prev_hud_visible;
            let endgame_due_soon = need_endgame_ocr_now
                && (!lobby_clear_fresh
                    || self.last_endgame_scan.elapsed()
                        >= if self.prev_1v1_match_hud {
                            Duration::from_millis(2400)
                        } else {
                            Duration::from_millis(350)
                        });
            let pablo_only_wanted = tick.fast_chase_scan
                && chase_detect_on
                && !full_hud_due
                && !hex_due_now
                && !in_confirmed_lobby
                && !do_ocr
                && !endgame_due_soon
                && self.lobby_bar_streak == 0
                && self.continue_bar_streak == 0;

            // Phase 1: if no async batch has landed yet, enqueue a single unified non-blocking
            // DXGI copy for BOTH Pablo-only (1 ROI) and Full HUD (up to 4 ROIs: left, right,
            // bottom-right endgame/lobby, bottom-left map intro). Never blocks on `ctx.Map(0)`!
            let (batch, scan_started_at, run_mode) = if let Some((batch, enq_at, mode)) = pre_captured {
                (batch, enq_at, mode)
            } else {
                let mode = if pablo_only_wanted {
                    AsyncHudMode::PabloOnly
                } else {
                    AsyncHudMode::FullHud
                };
                let batch_left_rect = if mode == AsyncHudMode::PabloOnly {
                    vp.logical_to_phys_rect(0, 0, pablo_w, vp.logical_h)
                } else {
                    left_rect
                };
                let right_rect = (mode == AsyncHudMode::FullHud && hex_due_now)
                    .then(|| vp.logical_to_phys_rect(vp.logical_w - hex_w, 0, hex_w, vp.logical_h));
                let want_end_roi = mode == AsyncHudMode::FullHud
                    && (want_1v1_lobby_check
                        || in_confirmed_lobby
                        || self.prev_menu_esc_bar
                        || self.tab_hides_perks
                        || hud_self_occluded
                        || endgame_due_soon
                        || (!has_strong_match_hud && (need_endgame_watch || chase_detect_on))
                        || self.lobby_bar_streak > 0
                        || self.continue_bar_streak > 0);
                let end_rect = want_end_roi
                    .then(|| vp.logical_to_phys_rect(end_lx, end_ly, end_lw, end_lh));
                let map_rect = (mode == AsyncHudMode::FullHud && do_ocr && !force_ocr)
                    .then(|| vp.logical_to_phys_rect(map_lx, map_ly, map_lw, map_lh));
                if self.post_unfocus_dxgi_verify_at.is_some() {
                    self.dxgi_polls_since_return = self.dxgi_polls_since_return.saturating_add(1);
                }
                match self
                    .capturer
                    .enqueue_hud_batch_async(batch_left_rect, right_rect, end_rect, map_rect)
                {
                    AsyncEnqueueResult::Enqueued => {
                        self.hud_async_inflight = Some((vp, Instant::now(), mode));
                        self.fast_retry_used = false;
                        return None;
                    }
                    AsyncEnqueueResult::NoNewFrame => {
                        // Healthy DXGI had no new present yet: retry once on the next engine tick
                        // instead of blocking on sync `ctx.Map(0)` or spamming `ChaseDetector`!
                        let now = Instant::now();
                        if !self.fast_retry_used {
                            self.fast_retry_used = true;
                            self.last_hud_scan =
                                now - Duration::from_millis(hud_interval.saturating_sub(8));
                        } else {
                            self.last_hud_scan = now;
                            // On a genuinely frozen/static screen (>300ms with no presents), notify
                            // `ChaseDetector` so `HORN_LOSS_TIMEOUT` can still expire cleanly.
                            if chase_detect_on
                                && self
                                    .last_pablo_frame_at
                                    .is_none_or(|at| at.elapsed() > Duration::from_millis(300))
                            {
                                let mut s = self.shared.write_or_recover();
                                if s.cfg.chase_timer.enabled
                                    && s.cfg.pablo_auto_timer
                                    && s.chase_detector.in_chase
                                {
                                    let (chase_ev, chase_diag) = if self.prev_menu_esc_bar {
                                        s.chase_detector.observe_hud_hidden(now)
                                    } else {
                                        let empty = Frame::empty();
                                        s.chase_detector.update_with_health_slot(
                                            &empty,
                                            self.prev_pablo_slot,
                                            hud_scale,
                                            self.prev_hud_visible && !self.prev_menu_esc_bar,
                                            SurvivorHudStatus::Other,
                                            now,
                                        )
                                    };
                                    let log_on = s.cfg.diag_log_enabled;
                                    let epoch = s.match_state.epoch;
                                    s.diag_log.record_pablo_throttled(log_on, now, epoch, chase_diag);
                                    if let ChaseEvent::Ended(result) = chase_ev {
                                        s.overlays_dirty |= s.finish_auto_chase(result);
                                    }
                                }
                            }
                        }
                        if force_ocr {
                            // Never delay manual Ctrl+F8 map OCR on a static screen.
                            return Some(HudScanContext {
                                need_1v1,
                                in_confirmed_lobby,
                                has_strong_match_hud,
                                auto_ocr,
                                force_ocr,
                                ocr_lang_mode,
                                map_recognized,
                                new_match_window,
                                do_ocr,
                                regular_ocr,
                                lobby_play_bar: false,
                                menu_esc_bar: self.prev_menu_esc_bar,
                                cached_end_roi: None,
                                cached_map_roi: None,
                                cached_left_hud: None,
                            });
                        }
                        return None;
                    }
                    AsyncEnqueueResult::FallbackGdi => {
                        let started = Instant::now();
                        let (left, right) = if let Some(rr) = right_rect {
                            let (l, r) = self.capturer.capture_hud_strips_pair(batch_left_rect, rr);
                            (l, r.is_valid().then_some(r))
                        } else {
                            (
                                self.capturer.capture_hud_strip(
                                    batch_left_rect.0,
                                    batch_left_rect.1,
                                    batch_left_rect.2,
                                    batch_left_rect.3,
                                ),
                                None,
                            )
                        };
                        (
                            AsyncHudBatch {
                                left,
                                right,
                                end_roi: None,
                                map_roi: None,
                            },
                            started,
                            mode,
                        )
                    }
                }
            };

            self.last_hud_scan = scan_started_at;
            let proc_t0 = crate::perf_diag::start();
            if run_mode == AsyncHudMode::PabloOnly {
                // Intermediate 60ms Pablo chase tick on the SAME unified zero-stall async queue
                // (~16ms latency, 0% ring desync, live single-slot glyph & strip HUD check <0.1ms!).
                let frame = vp.normalize_roi_frame(batch.left, 0, 0, pablo_w, vp.logical_h);
                let frame_at = Instant::now();
                let fresh_pablo_frame =
                    frame.is_valid() && frame.captured_at.elapsed() <= Duration::from_millis(300);
                // Instant (<0.05ms) check for `< BACK/QUIT [ESC]` so a Tab/Esc pause menu frame
                // never enters Pablo Chase detection with stale `self.prev_hud_visible == true`!
                if fresh_pablo_frame {
                    menu_esc_bar = is_menu_esc_bar(&frame);
                }
                let pablo_slot = self.prev_pablo_slot.min(3);
                // Always verify live strip HUD when not in a confirmed Lobby so a mid-match
                // bottom-left red addon/VFX false positive NEVER skips the live-HUD veto,
                // never blinks Teammate Perks off, and never disrupts active Pablo chases!
                let check_live_strip = fresh_pablo_frame && (!menu_esc_bar || !in_confirmed_lobby);
                let (own_occluders, prev_hooked_slot) = if check_live_strip {
                    let s = self.shared.read_or_recover();
                    (
                        s.own_hud_occluders_for(&frame, Some(vp)),
                        s.ds.hooked_slots()[pablo_slot],
                    )
                } else {
                    (Vec::new(), false)
                };
                let slot_status = if check_live_strip {
                    self.hud_det.classify_slot_masked(
                        &frame,
                        pablo_slot,
                        hud_scale,
                        &own_occluders,
                        prev_hooked_slot,
                    )
                } else {
                    SurvivorHudStatus::Other
                };
                // Verify live HUD presence directly on the 316px strip so Post-Match Tally /
                // Sacrifice fade-out NEVER coasts on stale 220ms-old `prev_hud_visible == true`!
                let live_strip_hud = if check_live_strip {
                    slot_status != SurvivorHudStatus::Other
                        || if self.prev_pablo_single_surv || pablo_slot == 3 {
                            let solo_mask = self.hud_det.single_survivor_hud_slot_mask(
                                &frame,
                                hud_scale,
                                &own_occluders,
                            );
                            (solo_mask & (1 << pablo_slot)) != 0
                        } else {
                            self.hud_det
                                .quick_hud_visible_on_strip(&frame, hud_scale, &own_occluders)
                        }
                } else {
                    false
                };
                if should_veto_menu_esc_bar(menu_esc_bar, in_confirmed_lobby, live_strip_hud) {
                    menu_esc_bar = false;
                }
                if fresh_pablo_frame {
                    self.prev_menu_esc_bar = menu_esc_bar;
                }
                let pablo_hud_visible = self.prev_hud_visible && live_strip_hud && !menu_esc_bar;
                let mut s = self.shared.write_or_recover();
                if fresh_pablo_frame {
                    // Finding #9: only mark post-Tab HUD verified on positive live gameplay HUD.
                    if live_strip_hud && !menu_esc_bar {
                        self.post_tab_hud_verified = true;
                    }
                    if step_visual_perks_hide(
                        &mut self.tab_hides_perks,
                        &mut self.menu_esc_bar_streak,
                        false,
                        menu_esc_bar,
                        live_strip_hud,
                        tick.tab_covering_hud,
                    ) {
                        s.tab_hides_perks = self.tab_hides_perks;
                        *hud_overlays_dirty = true;
                    }
                }
                if s.cfg.chase_timer.enabled
                    && s.cfg.pablo_auto_timer
                    && (!s.match_state.is_confirmed_lobby() || s.chase_detector.in_chase)
                    && (!fresh_pablo_frame || self.last_pablo_frame_at.is_none_or(|at| frame.captured_at > at))
                {
                    let sample_at = if fresh_pablo_frame { frame.captured_at } else { frame_at };
                    let block_start = should_block_auto_chase_start(
                        menu_esc_bar,
                        pablo_hud_visible,
                        &s.match_state,
                        sample_at,
                    );
                    if !s.chase_detector.in_chase && block_start {
                        s.chase_detector.clear_pending_start();
                    } else if menu_esc_bar {
                        let (chase_ev, chase_diag) = s.chase_detector.observe_hud_hidden(sample_at);
                        let log_on = s.cfg.diag_log_enabled;
                        let epoch = s.match_state.epoch;
                        s.diag_log.record_pablo_throttled(log_on, frame_at, epoch, chase_diag);
                        if let ChaseEvent::Ended(result) = chase_ev {
                            s.overlays_dirty |= s.finish_auto_chase(result);
                        }
                    } else {
                        if fresh_pablo_frame {
                            self.last_pablo_frame_at = Some(frame.captured_at);
                        }
                        let empty = Frame::empty();
                        let pablo_frame = if fresh_pablo_frame { &frame } else { &empty };
                        let (chase_ev, chase_diag) = s.chase_detector.update_with_health_slot(
                            pablo_frame,
                            pablo_slot,
                            hud_scale,
                            pablo_hud_visible,
                            slot_status,
                            sample_at,
                        );
                        let log_on = s.cfg.diag_log_enabled;
                        let epoch = s.match_state.epoch;
                        s.diag_log.record_pablo_throttled(log_on, frame_at, epoch, chase_diag);
                        match chase_ev {
                            ChaseEvent::Started => {
                                s.flush_pending_pablo_clear_for_new_match();
                                let started_at = s.chase_detector.chase_started_at.unwrap_or(frame_at);
                                s.ensure_current_match_started_at(
                                    SharedRuntime::unix_sec_for_instant(started_at),
                                );
                                s.overlays_dirty |= s.chase_timer.on_chase_started_at(started_at);
                            }
                            ChaseEvent::Ended(result) => {
                                s.overlays_dirty |= s.finish_auto_chase(result);
                            }
                            ChaseEvent::None => {}
                        }
                    }
                }
                crate::perf_diag::record(crate::perf_diag::PerfMetric::Process, proc_t0);
                return None;
            } else {
                self.last_full_hud_scan = scan_started_at;
                if let Some(right) = batch.right {
                    if right.is_valid() {
                        *paired_hex_right = Some(right.into_compact());
                    }
                }
                cached_end_roi = batch
                    .end_roi
                    .map(|r| vp.normalize_roi_frame(r, end_lx, end_ly, end_lw, end_lh))
                    .filter(Frame::is_valid);
                cached_map_roi = batch
                    .map_roi
                    .map(|r| vp.normalize_roi_frame(r, map_lx, map_ly, map_lw, map_lh))
                    .filter(Frame::is_valid);
                let frame = vp.normalize_roi_frame(batch.left, 0, 0, capture_w, vp.logical_h);
                let frame_at = Instant::now();
                let fresh_hud = frame.is_valid() && frame.captured_at.elapsed() <= Duration::from_millis(300);
                let new_hud_sample = fresh_hud && self.last_status_frame_at.is_none_or(|at| frame.captured_at > at);
                if new_hud_sample {
                    self.last_status_frame_at = Some(frame.captured_at);
                }
                let (cfg_hud_scale, has_scale_override, own_occluders, prev_hooked, timer_needs_lobby_check) = {
                    let s = self.shared.read_or_recover();
                    (
                        s.cfg.hud_scale_pct,
                        s.detected_hud_scale_pct.is_some(),
                        s.own_hud_occluders_for(&frame, Some(vp)),
                        s.ds.hooked_slots(),
                        s.timer.state != OneVOneState::Running || s.timer.auto_round_in_progress(),
                    )
                };
                // Instant (<0.05ms) check for DBD's bottom-left `< QUIT [ESC]` / `< BACK [ESC]` menu pill
                // (Main Menu, Play Submenu, Lobby, Bloodweb, Store, Pause Menu — NEVER present in live gameplay!).
                if fresh_hud {
                    menu_esc_bar = is_menu_esc_bar(&frame);
                    self.prev_menu_esc_bar = menu_esc_bar;
                    if menu_esc_bar {
                        cached_left_hud = Some(frame.clone());
                    }
                }
                // Check DBD's crimson bottom-right Lobby PLAY/READY bar and Post-Match CONTINUE | bar
                // using the async batch ROI (ZERO blocking `ctx.Map(0)` in DXGI mode; GDI fallback only when DXGI is inactive).
                let check_end_bars = new_hud_sample
                    && ((need_1v1 && timer_needs_lobby_check)
                        || in_confirmed_lobby
                        || menu_esc_bar
                        || self.tab_hides_perks
                        || hud_self_occluded
                        || (!has_strong_match_hud && (need_endgame_watch || chase_detect_on))
                        || self.lobby_bar_streak > 0
                        || self.continue_bar_streak > 0);
                if check_end_bars {
                    if cached_end_roi.is_none() && !self.capturer.using_dxgi {
                        let (px, py, pw, ph) = vp.logical_to_phys_rect(end_lx, end_ly, end_lw, end_lh);
                        let roi = vp.normalize_roi_frame(
                            self.capturer.read_last_shadow_roi(px, py, pw, ph),
                            end_lx,
                            end_ly,
                            end_lw,
                            end_lh,
                        );
                        if roi.is_valid() {
                            cached_end_roi = Some(roi);
                        }
                    }
                    if let Some(ref roi) = cached_end_roi {
                        if roi.is_valid() && roi.captured_at.elapsed() <= Duration::from_millis(400) {
                            lobby_play_bar = is_lobby_play_button_bar(roi);
                            if !menu_esc_bar && !lobby_play_bar {
                                post_match_continue_bar = is_post_match_continue_bar(roi);
                            }
                        }
                    }
                }
                let mut menu_or_lobby = menu_esc_bar || lobby_play_bar || post_match_continue_bar;
                let mut scan = if new_hud_sample && (!menu_or_lobby || !in_confirmed_lobby) {
                    self.hud_det.scan_frame_detailed(
                        &frame,
                        hud_scale,
                        &own_occluders,
                        prev_hooked,
                    )
                } else {
                    crate::ds_tracker::HudScanResult::default()
                };
                // Live-HUD veto: genuine gameplay HUD NEVER coexists with the Lobby PLAY/READY
                // bar, Post-Match CONTINUE | bar, or Pause/Main Menu `< BACK [ESC]` bar.
                // - Verified `strong_hud` vetoes all three bars (e.g. Cenobite Chain Hunt).
                // - Portrait-backed 4v1 HUD (`hud_visible && multi_surv_4v1`, including when
                //   `TeammatePerks` occludes name strips) and verified 1v1 HUD veto standalone
                //   `menu_esc_bar` so red addons/Borgo VFX can NEVER blink Teammate Perks!
                let menu_esc_only = menu_esc_bar && !lobby_play_bar && !post_match_continue_bar;
                if menu_or_lobby && !in_confirmed_lobby && scan.strong_hud {
                    menu_esc_bar = false;
                    lobby_play_bar = false;
                    post_match_continue_bar = false;
                    menu_or_lobby = false;
                    self.prev_menu_esc_bar = false;
                    cached_left_hud = None;
                } else if should_veto_menu_esc_bar(
                    menu_esc_only,
                    in_confirmed_lobby,
                    scan.hud_visible && (scan.multi_surv_4v1 || scan.portrait_slots >= 2),
                ) {
                    menu_esc_bar = false;
                    menu_or_lobby = false;
                    self.prev_menu_esc_bar = false;
                    cached_left_hud = None;
                }
                let want_1v1_or_solo_hud = need_1v1 || hex_enabled || pablo_hud_watch;
                let allow_1v1_check = new_hud_sample
                    && want_1v1_or_solo_hud
                    && (!menu_or_lobby
                        || (menu_esc_bar
                            && !lobby_play_bar
                            && !post_match_continue_bar
                            && !in_confirmed_lobby));
                let mut killer_hud_for_1v1 = allow_1v1_check
                    && !scan.hud_visible
                    && killer_match_hud_visible(&frame, hud_scale);
                let any_glyph_now = scan
                    .statuses
                    .iter()
                    .any(|&st| st != SurvivorHudStatus::Other);
                // 1v1 as Survivor has only 1 survivor portrait (bottom slot `REF_PORTRAIT_Y[3]` or slot 0)
                // and no killer hook counter: confirm via portrait + nickname + bottom-left generator counter!
                // Do NOT let empty-slot-0 snow frames suppress solo detection — only confirmed strong 4v1
                // or active status glyphs skip the solo check.
                let mut one_surv_slot_mask = if allow_1v1_check
                    && !scan.strong_4v1
                    && !any_glyph_now
                    && !killer_hud_for_1v1
                {
                    self.hud_det
                        .single_survivor_hud_slot_mask(&frame, hud_scale, &own_occluders)
                } else {
                    0
                };
                if should_veto_menu_esc_bar(
                    menu_esc_bar && !lobby_play_bar && !post_match_continue_bar,
                    in_confirmed_lobby,
                    killer_hud_for_1v1 || one_surv_slot_mask != 0,
                ) {
                    menu_esc_bar = false;
                    menu_or_lobby = false;
                    self.prev_menu_esc_bar = false;
                    cached_left_hud = None;
                } else if menu_or_lobby {
                    scan = crate::ds_tracker::HudScanResult::default();
                    killer_hud_for_1v1 = false;
                    one_surv_slot_mask = 0;
                }
                let mut auto_detected_scale: Option<i32> = None;
                if new_hud_sample && !menu_or_lobby {
                    if has_scale_override && self.last_pref_scale_recheck.elapsed() >= Duration::from_secs(5) {
                        self.last_pref_scale_recheck = Instant::now();
                        let pref_scan = self.hud_det.scan_frame_detailed(
                            &frame,
                            cfg_hud_scale,
                            &own_occluders,
                            prev_hooked,
                        );
                        if pref_scan.hud_visible && pref_scan.strong_hud {
                            hud_scale = cfg_hud_scale;
                            scan = pref_scan;
                            self.hud_miss_since = None;
                            self.weak_hud_since = None;
                            auto_detected_scale = Some(cfg_hud_scale);
                        }
                    }
                    if (scan.hud_visible && scan.strong_hud)
                        || one_surv_slot_mask != 0
                        || killer_hud_for_1v1
                        || scan.hud_occluded_inconclusive
                    {
                        self.hud_miss_since = None;
                        self.weak_hud_since = None;
                    } else {
                        let probe_now = Instant::now();
                        if scan.hud_visible {
                            self.hud_miss_since = None;
                            self.weak_hud_since.get_or_insert(probe_now);
                        } else {
                            self.hud_miss_since.get_or_insert(probe_now);
                            self.weak_hud_since = None;
                        }
                        // Use wall-clock 2.5s (not frame count!) so fast 65ms Pablo polling
                        // on bright maps (Ormond snow) never flaps HUD scale every 650ms!
                        let miss_ready = self
                            .hud_miss_since
                            .is_some_and(|t| probe_now.saturating_duration_since(t) >= Duration::from_millis(2500));
                        let weak_ready = self
                            .weak_hud_since
                            .is_some_and(|t| probe_now.saturating_duration_since(t) >= Duration::from_millis(2500));
                        let scale_probe_cd = if in_confirmed_lobby {
                            Duration::from_secs(10)
                        } else {
                            Duration::from_secs(4)
                        };
                        if (miss_ready || weak_ready) && self.last_scale_probe.elapsed() >= scale_probe_cd {
                            self.last_scale_probe = probe_now;
                            if let Some((alt_scale, alt_scan)) = self
                                .hud_det
                                .probe_alternate_hud_scale_detailed(&frame, hud_scale, &own_occluders)
                            {
                                hud_scale = alt_scale;
                                scan = alt_scan;
                                self.hud_miss_since = None;
                                self.weak_hud_since = None;
                                auto_detected_scale = Some(alt_scale);
                                killer_hud_for_1v1 = false;
                                one_surv_slot_mask = 0;
                            }
                        }
                    }
                }
                let statuses = scan.statuses;
                let scores = scan.scores;
                let slot_occluded = scan.slot_occluded;
                let hud_vis = scan.hud_visible;
                let strong_hud = scan.strong_hud;
                let strong_4v1 = scan.strong_4v1;
                let multi_surv_4v1 = scan.multi_surv_4v1;
                let portrait_slots = scan.portrait_slots;
                let occupied_mask = scan.occupied_mask;
                let hud_occluded_inconclusive = scan.hud_occluded_inconclusive;
                let solo_glyph_1v1 = scan.is_solo_glyph_1v1();
                let one_surv_hud_for_1v1 = one_surv_slot_mask != 0;
                let match_hud_surv = hud_vis || one_surv_hud_for_1v1;
                let match_hud = match_hud_surv || killer_hud_for_1v1;
                let tp_needs_obs = need_tp && self.shared.read_or_recover().tp.has_unresolved_ambiguous_rows();
                // Full HUD scan is already decoupled to 220-240ms (~4 Hz), so run live Obsession
                // detection directly on each full HUD sample (never replay stale cached reads into `STABLE_READS = 2`!).
                let obsession_slot = if new_hud_sample && match_hud && (need_ds || tp_needs_obs) {
                    self.hud_det.detect_obsession_slot_masked(&frame, hud_scale, &own_occluders)
                } else {
                    None
                };
                let mut s = self.shared.write_or_recover();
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
                    // Always scan HUD glyph slots whenever any HUD-dependent overlay is active
                    // so `hud_vis` & `occluded_slots()` stay accurate for DS, 1v1, teammate perks and chase detection.
                    // Finding #9: only mark post-Tab HUD verified on positive live gameplay HUD.
                    if match_hud && !menu_esc_bar {
                        self.post_tab_hud_verified = true;
                    }
                    if step_visual_perks_hide(
                        &mut self.tab_hides_perks,
                        &mut self.menu_esc_bar_streak,
                        true,
                        menu_esc_bar && !lobby_play_bar && !post_match_continue_bar,
                        match_hud,
                        tick.tab_covering_hud,
                    ) {
                        s.tab_hides_perks = self.tab_hides_perks;
                        *hud_overlays_dirty = true;
                    }
                    // Finding #6: process positive visual Lobby / Post-Match bars INDEPENDENTLY of
                    // `tab_hides_perks` and overlay self-occlusion so genuine lobby cleanup is never
                    // blocked while a menu flag or retained StrongFourSurv phase persists.
                    let (lobby_bar_cleanup, continue_bar_cleanup) = step_visual_lobby_bars(
                        &mut self.lobby_bar_streak,
                        &mut self.continue_bar_streak,
                        lobby_play_bar,
                        post_match_continue_bar,
                        menu_esc_bar,
                        strong_hud,
                    );
                    let match_action = step_hud_match_observation(
                        lobby_bar_cleanup,
                        continue_bar_cleanup,
                        self.tab_hides_perks,
                        match_hud,
                        menu_or_lobby,
                        hud_occluded_inconclusive,
                        s.match_state.in_match_hud_visible(),
                    );
                    let self_occluded_unknown = match_action == HudMatchAction::PreserveSelfOccluded;
                    s.hud_self_occluded = self_occluded_unknown;
                    match match_action {
                        HudMatchAction::CleanupVisual { is_lobby } => {
                            let reason_msg = if is_lobby {
                                "Обнаружено лобби"
                            } else {
                                "Обнаружен конец матча"
                            };
                            if s.enter_lobby_and_cleanup(
                                frame.captured_at,
                                LobbyReason::EndgameOcr,
                                reason_msg,
                            ) {
                                *hud_overlays_dirty = true;
                            }
                            if self.tab_hides_perks {
                                self.tab_hides_perks = false;
                                s.tab_hides_perks = false;
                                self.menu_esc_bar_streak = 0;
                                *hud_overlays_dirty = true;
                            }
                        }
                        HudMatchAction::PauseForMenu => {
                            // Finding #7: freeze the `HudAbsent` clock during confirmed Pause /
                            // Match Details menus so resuming after >= 9s never wipes match state.
                            s.match_state.set_menu_absence_paused(true, frame.captured_at);
                        }
                        HudMatchAction::PreserveSelfOccluded => {
                            // Finding #10: treat insufficient HUD evidence caused by our own
                            // capture-included overlays as an unknown observation, preserving the
                            // previous HUD state while independent Lobby/Endgame detection runs.
                        }
                        HudMatchAction::ObserveHud => {
                            let obs = match_hud.then_some(HudObservation {
                                strong_4v1,
                                generic_4v1: hud_vis,
                                generic_4v1_portraits: multi_surv_4v1,
                                killer_1v1: killer_hud_for_1v1,
                                single_surv_1v1: one_surv_hud_for_1v1 || solo_glyph_1v1,
                            });
                            let tr = s.match_state.observe_hud(
                                obs,
                                lobby_play_bar || post_match_continue_bar,
                                frame.captured_at,
                            );
                            if tr.flush_pablo {
                                s.flush_pending_pablo_clear_for_new_match();
                            }
                            if s.match_state.in_match_hud_visible() {
                                s.on_live_match_hud_confirmed(frame.captured_at);
                            }
                            if tr.sustained_absence_due && !s.chase_detector.in_chase {
                                // Sustained HUD-absence fallback cleanup: if gameplay HUD has been gone >= 9.0s
                                // (longer than Esc menu visits / brief animations, while still cleaning up
                                // Main Menu / Loadout / missed Endgame OCR without persisting `map_hidden`!).
                                if s.enter_lobby_and_cleanup(
                                    frame.captured_at,
                                    LobbyReason::SustainedHudAbsence,
                                    "Матч завершён (HUD скрыт)",
                                ) {
                                    *hud_overlays_dirty = true;
                                }
                            }
                        }
                    }
                    // Accept portrait-backed generic 4v1 HUD once MatchState confirmed InMatch
                    // so Hex cleanse detection works on Wesker / Nemesis / Plague / Borgo!
                    let generic_4v1_verified =
                        hud_vis && portrait_slots >= 2 && s.match_state.in_match_hud_visible();
                    self.last_verified_hex_hud = (!menu_or_lobby
                        && !s.match_state.is_confirmed_lobby()
                        && (strong_hud
                            || one_surv_hud_for_1v1
                            || killer_hud_for_1v1
                            || generic_4v1_verified))
                        .then_some(frame.captured_at);
                    let strict_match_hud = s.match_state.has_strong_match_hud();
                    let prev_ds_sig = s.ds.state_signature();
                    let ds_dur = s.cfg.ds_duration_sec;
                    let ds_hud_vis =
                        (match_hud || self_occluded_unknown) && !s.match_state.is_confirmed_lobby();
                    let eff_hud_surv = if self_occluded_unknown {
                        self.prev_hud_visible
                    } else {
                        match_hud_surv
                    };
                    s.ds.set_duration_sec(ds_dur);
                    s.ds.update_full(statuses, scores, slot_occluded, ds_hud_vis, need_ds, obsession_slot);
                    if s.ds.state_signature() != prev_ds_sig || eff_hud_surv != self.prev_hud_visible {
                        *hud_overlays_dirty = true;
                    }

                    if need_1v1 && s.cfg.timer.enabled && s.cfg.timer_auto_mode {
                        if lobby_play_bar || menu_esc_bar || post_match_continue_bar {
                            s.match_state.invalidate_lobby_ocr_clear();
                            if s.timer.state == OneVOneState::Armed
                                || ((lobby_play_bar || post_match_continue_bar) && s.timer.auto_round_in_progress())
                            {
                                s.timer.cancel_auto_round_on_match_end();
                                s.overlays_dirty = true;
                            }
                        }
                        // 4-layer Menu/Lobby protection: require confirmed strong in-match HUD,
                        // NO bottom-left `< QUIT/BACK [ESC]` menu pill, NO bottom-right crimson
                        // Lobby PLAY/READY or CONTINUE bar, AND fresh WinRT OCR confirmation before 1v1 can arm or fire!
                        let lobby_ocr_verified_clear = s.is_lobby_ocr_clear_for_1v1();
                        let ready = tick.auto_start_on
                            && strict_match_hud
                            && !lobby_play_bar
                            && !post_match_continue_bar
                            && !menu_esc_bar
                            && lobby_ocr_verified_clear
                            && !s.match_state.is_confirmed_lobby()
                            && !s.ds.any_down_for_1v1
                            && !statuses.iter().any(|status| status.is_down_for_1v1())
                            && frame.captured_at.elapsed() <= Duration::from_millis(300);
                        let ep = s.match_state.epoch;
                        let start_at = self.auto_start_gate.observe(ep, frame.captured_at, ready);
                        if self.auto_start_gate.can_queue(ep, frame_at)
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

                    if need_tp && hud_vis && !s.match_state.is_confirmed_lobby() {
                        // Decide lightweight TP work under the existing write lock, then drop the
                        // lock before running frame compaction or LAB/cbrt portrait extraction!
                        let tp_copy_interval = if s.tp.has_match_perks()
                            && !s.tp.has_unresolved_ambiguous_rows()
                        {
                            Duration::from_millis(1500)
                        } else {
                            Duration::from_millis(350)
                        };
                        let tp_copy_rev = if !s.tp.all_teammates_assigned()
                            && frame.captured_at.elapsed() <= Duration::from_millis(300)
                            && (s.latest_tp_hud.is_none()
                                || self.last_tp_hud_copy.elapsed() >= tp_copy_interval)
                        {
                            let rev = s.tab_revision();
                            let h_scale = vp.ui_ref_scale()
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
                            (!keep_existing_clean).then_some(rev)
                        } else {
                            None
                        };
                        let mut occluded = s.ds.occluded_slots();
                        if !own_occluders.is_empty() {
                            let res_k = vp.ui_ref_scale();
                            let hud_s = (hud_scale as f32 / 100.0).clamp(0.65, 1.15);
                            let h_scale = res_k * hud_s;
                            let px = (128.0 * h_scale).round() as i32;
                            let pr = (28.0 * h_scale).round() as i32;
                            const REF_Y: [f32; 4] = [454.0, 543.0, 630.0, 719.0];
                            for slot in 0..4 {
                                let py = crate::cv_util::hud_y_px_for_size(
                                    REF_Y[slot],
                                    vp.logical_w as f32,
                                    vp.logical_h as f32,
                                    hud_scale,
                                )
                                .round() as i32;
                                if own_occluders.iter().any(|&(rx, ry, rw, rh)| {
                                    px - pr < rx + rw && px + pr > rx && py - pr < ry + rh && py + pr > ry
                                }) {
                                    occluded[slot] = true;
                                }
                            }
                        }
                        let portrait_scan_due = (s.tp.has_match_perks()
                            && !s.tp.all_teammates_assigned())
                            || !s.tp.has_warm_hud_portraits()
                            || self.last_tp_portrait_scan.elapsed()
                                >= Duration::from_millis(if s.tp.all_teammates_assigned() {
                                    500
                                } else {
                                    400
                                });
                        let need_portrait_extract = portrait_scan_due && !s.tp.all_teammates_assigned();
                        let rev_before = s.tab_revision();
                        // Peek read-only whether lazy HUD-name OCR is actually due right now so we
                        // compact `frame` outside the write lock without cloning 8 MB frames during backoff.
                        // Including `swf_revision()` resets exhausted retries whenever an SWF update
                        // delivers fresher cached nicknames or changes pending row metadata.
                        let lazy_ocr_due = s.tp.pending_lazy_name_ocr_spec().is_some() && {
                            let cur_key: LazyTpOcrKey = (
                                rev_before,
                                s.match_state.tp_last_tab_at,
                                s.tp.swf_revision(),
                            );
                            let attempts =
                                lazy_tp_ocr_attempts_for(self.lazy_tp_ocr_state, cur_key);
                            lazy_tp_ocr_backoff_ms(attempts)
                                .is_some_and(|ms| self.last_lazy_tp_ocr.elapsed() >= Duration::from_millis(ms))
                        };

                        let need_heavy_outside_lock =
                            tp_copy_rev.is_some() || need_portrait_extract || lazy_ocr_due;
                        let (compact_hud, extracted_portraits) = if need_heavy_outside_lock {
                            drop(s);
                            let compact = (tp_copy_rev.is_some() || lazy_ocr_due)
                                .then(|| frame.clone().into_compact());
                            let extracted = need_portrait_extract.then(|| {
                                crate::teammate_perks::TeammatePerksState::extract_hud_portraits(
                                    &frame, hud_scale, occluded,
                                )
                            });
                            s = self.shared.write_or_recover();
                            (compact, extracted)
                        } else {
                            (None, None)
                        };

                        // Re-verify match revision / lobby / feature toggle after dropping the lock so
                        // Endgame/Lobby auto-clear or manual Clear Perks is NEVER poisoned by stale portraits!
                        if s.cfg.tp_enabled
                            && !s.match_state.is_confirmed_lobby()
                            && s.tab_revision() == rev_before
                        {
                            if let (Some(rev), Some(compact)) = (tp_copy_rev, compact_hud.as_ref()) {
                                self.last_tp_hud_copy = Instant::now();
                                s.latest_tp_hud = Some((rev, compact.clone(), hud_scale, own_occluders.clone()));
                            }
                            let tp_portrait_changed = if let Some(extracted) = extracted_portraits {
                                self.last_tp_portrait_scan = Instant::now();
                                s.tp.apply_extracted_hud_portraits(extracted, occluded)
                            } else if portrait_scan_due {
                                self.last_tp_portrait_scan = Instant::now();
                                s.tp.apply_extracted_hud_portraits(Default::default(), occluded)
                            } else {
                                false
                            };
                            let stable_obs = s.ds.stable_obsession();
                            let tp_changed = tp_portrait_changed | s.tp.update_hud_obsession(stable_obs);
                            if tp_changed {
                                *hud_overlays_dirty = true;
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
                            if let Some((tab_names, row_mask, taken_hud_slots, allow_slot0)) =
                                s.tp.pending_lazy_name_ocr_spec()
                            {
                                let swf_rev = s.tp.swf_revision();
                                let cur_key: LazyTpOcrKey =
                                    (s.tab_revision(), s.match_state.tp_last_tab_at, swf_rev);
                                let attempts =
                                    lazy_tp_ocr_attempts_for(self.lazy_tp_ocr_state, cur_key);
                                if self.lazy_tp_ocr_state.is_none_or(|(k, _)| k != cur_key) {
                                    self.lazy_tp_ocr_state = Some((cur_key, 0));
                                }
                                if let Some(backoff_ms) = lazy_tp_ocr_backoff_ms(attempts) {
                                    if self.last_lazy_tp_ocr.elapsed() >= Duration::from_millis(backoff_ms) {
                                        if let Some(compact) = compact_hud {
                                            if self.tab_worker.submit_lazy_hud_names(LazyHudNameJob {
                                                revision: cur_key.0,
                                                swf_rev,
                                                hud: compact,
                                                hud_scale,
                                                tab_names,
                                                row_mask,
                                                taken_hud_slots,
                                                excluded_rects: own_occluders.clone(),
                                                allow_slot0,
                                            }) {
                                                self.last_lazy_tp_ocr = Instant::now();
                                                self.lazy_tp_ocr_state =
                                                    Some((cur_key, attempts + 1));
                                            }
                                        }
                                    }
                                }
                            } else {
                                self.lazy_tp_ocr_state = None;
                            }
                        }
                    }

                    let prev_hud_visible = self.prev_hud_visible;
                    if !self_occluded_unknown {
                        self.prev_hud_visible = match_hud_surv;
                    }
                    let (next_pablo_slot, next_pablo_single) = step_pablo_slot(
                        self.prev_pablo_slot,
                        self.prev_pablo_single_surv,
                        &mut self.pablo_slot_switch_streak,
                        prev_hud_visible,
                        s.match_state.is_confirmed_lobby(),
                        s.match_state.is_four_surv_match(),
                        hud_vis,
                        portrait_slots,
                        occupied_mask,
                        statuses,
                        one_surv_slot_mask,
                    );
                    self.prev_pablo_slot = next_pablo_slot;
                    self.prev_pablo_single_surv = next_pablo_single;
                    self.prev_1v1_match_hud = strict_match_hud && !lobby_play_bar;
                }
                if tick.fast_chase_scan && !frame.is_valid() {
                    // Single-shot quick retry after a transient DXGI timeout (never spin at 40 Hz on static/wedged frames).
                    if !self.fast_retry_used {
                        self.fast_retry_used = true;
                        self.last_hud_scan = Instant::now() - Duration::from_millis(40);
                    }
                } else {
                    self.fast_retry_used = false;
                }
                let fresh_pablo_frame = new_hud_sample;
                if chase_detect_on
                    && s.cfg.chase_timer.enabled
                    && s.cfg.pablo_auto_timer
                    && (!s.match_state.is_confirmed_lobby() || s.chase_detector.in_chase)
                    && (!fresh_pablo_frame || self.last_pablo_frame_at.is_none_or(|at| frame.captured_at > at))
                {
                    let sample_at = if fresh_pablo_frame { frame.captured_at } else { frame_at };
                    let pablo_slot = self.prev_pablo_slot.min(3);
                    let pablo_hud_vis = match_hud_surv && !menu_or_lobby;
                    // Never feed post-match Tally/Lobby/Menu screens, unconfirmed MatchPhase::Unknown
                    // Party Lobby frames, OR sustained HUD-absence frames into a fresh chase start!
                    let block_start = should_block_auto_chase_start(
                        menu_or_lobby,
                        pablo_hud_vis,
                        &s.match_state,
                        sample_at,
                    );
                    if !s.chase_detector.in_chase && block_start {
                        s.chase_detector.clear_pending_start();
                    } else if menu_or_lobby {
                        let (chase_ev, chase_diag) = s.chase_detector.observe_hud_hidden(sample_at);
                        let log_on = s.cfg.diag_log_enabled;
                        let epoch = s.match_state.epoch;
                        s.diag_log.record_pablo_throttled(log_on, frame_at, epoch, chase_diag);
                        if let ChaseEvent::Ended(result) = chase_ev {
                            s.overlays_dirty |= s.finish_auto_chase(result);
                        }
                    } else {
                        if fresh_pablo_frame {
                            self.last_pablo_frame_at = Some(frame.captured_at);
                        }
                        let empty = Frame::empty();
                        let pablo_frame = if fresh_pablo_frame { &frame } else { &empty };
                        let (chase_ev, chase_diag) = s.chase_detector.update_with_health_slot(
                            pablo_frame,
                            pablo_slot,
                            hud_scale,
                            pablo_hud_vis,
                            statuses[pablo_slot],
                            sample_at,
                        );
                        let log_on = s.cfg.diag_log_enabled;
                        let epoch = s.match_state.epoch;
                        s.diag_log.record_pablo_throttled(log_on, frame_at, epoch, chase_diag);
                        match chase_ev {
                            ChaseEvent::Started => {
                                s.flush_pending_pablo_clear_for_new_match();
                                let started_at = s.chase_detector.chase_started_at.unwrap_or(frame_at);
                                s.ensure_current_match_started_at(
                                    SharedRuntime::unix_sec_for_instant(started_at),
                                );
                                s.overlays_dirty |= s.chase_timer.on_chase_started_at(started_at);
                            }
                            ChaseEvent::Ended(result) => {
                                s.overlays_dirty |= s.finish_auto_chase(result);
                            }
                            ChaseEvent::None => {}
                        }
                    }
                }
                drop(s);
                crate::perf_diag::record(crate::perf_diag::PerfMetric::Process, proc_t0);
            }
        }

        Some(HudScanContext {
            need_1v1,
            in_confirmed_lobby,
            has_strong_match_hud,
            auto_ocr,
            force_ocr,
            ocr_lang_mode,
            map_recognized,
            new_match_window,
            do_ocr,
            regular_ocr,
            lobby_play_bar,
            menu_esc_bar,
            cached_end_roi,
            cached_map_roi,
            cached_left_hud,
        })
    }
}
