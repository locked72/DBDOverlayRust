use super::*;
use bg_workers::{spawn_bw_preview_worker, spawn_hex_worker, BwPreviewJob, BwPreviewResult};
pub(in crate::ui) use bg_workers::HexJob;

mod bg_workers;
mod hud;
mod input;
mod ocr_hex;
mod push;
mod swf_sync;

#[cfg(test)]
pub(in crate::ui) use bg_workers::{HexOcrBackend, HexWorkerState};
#[cfg(test)]
pub(in crate::ui) use hud::{
    compute_hud_watch_plan, lazy_tp_ocr_attempts_for, lazy_tp_ocr_backoff_ms, resolve_pablo_slot,
    should_block_auto_chase_start, should_veto_menu_esc_bar, step_hud_match_observation,
    step_pablo_slot, step_visual_lobby_bars, step_visual_perks_hide, want_endgame_cleanup_for,
    HudMatchAction,
};
#[cfg(test)]
pub(in crate::ui) use input::{
    evaluate_tactical_open_target, should_allow_esc_scoreboard_capture,
    should_cancel_tab_on_revision_change, should_restore_perks_after_tab,
    should_suppress_tactical_hold_reopen, step_tactical_hold_reopen_latch, TacticalOpenTarget,
};
#[cfg(test)]
pub(in crate::ui) use swf_sync::SwfSyncTracker;

/// Fast (<10µs) dense strided signature + horizontal bright-band histogram for deduplicating
/// static ROI frames before dispatching slow multi-language WinRT OCR (Endgame / Map Intro).
/// Dense `8×4` pixel strides guarantee any appearing >=16px text line (`"THE GAME"`, `"CONTINUE"`)
/// immediately changes the signature without falling between sparse grid points.
pub(super) fn roi_diff_signature(frame: &Frame) -> u64 {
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

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) struct GameGeomKey {
    pub(super) client: WindowRect,
    pub(super) dpi: u32,
    pub(super) borderless_or_popup: bool,
    pub(super) hud_scale_pct: i32,
    pub(super) ui_scale_pct: i32,
    pub(super) map_ocr_lang_mode: i32,
    pub(super) viewport_mode: GameViewportMode,
    pub(super) render_w: i32,
    pub(super) render_h: i32,
    pub(super) crop_x: i32,
    pub(super) crop_y: i32,
    pub(super) crop_w: i32,
    pub(super) crop_h: i32,
    pub(super) custom_stretch: bool,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum AsyncHudMode {
    PabloOnly,
    FullHud,
}

pub(super) struct PendingTabJobMeta {
    pub(super) token: u64,
    pub(super) revision: TabRevision,
    pub(super) map_generation: Option<u64>,
    pub(super) map_ocr_lang_mode: i32,
    pub(super) press_seq: u64,
    pub(super) since_press_ms: u64,
    pub(super) ui_scale_pct: i32,
    pub(super) vp: GameViewport,
    pub(super) fallback_bar_crop: bool,
    pub(super) excluded_bars: Vec<(i32, i32, i32, i32)>,
}

pub(super) struct TickInput {
    pub(super) dbd_win: Option<WindowRect>,
    pub(super) dbd_fg: bool,
    pub(super) dbd_fg_for_overlays: bool,
    pub(super) alt_recent: bool,
    pub(super) auto_start_on: bool,
    pub(super) perks_were_hidden: bool,
    pub(super) tab_covering_hud: bool,
    pub(super) last_tab_held: Option<Instant>,
    pub(super) bw_running: bool,
    pub(super) bw_preview_on: bool,
    pub(super) fast_chase_scan: bool,
    pub(super) chase_hot: bool,
    pub(super) in_lobby_idle: bool,
}

pub(super) struct EngineState {
    // External handles & background workers
    pub(super) host: OverlayHost,
    pub(super) tactical_map: TacticalMapHost,
    pub(super) tactical_suppress_reopen: bool,
    pub(super) tactical_suppress_mouse_until_up: bool,
    pub(super) tactical_deferred_over_dbd_since: Option<Instant>,
    pub(super) prev_tactical_esc: bool,
    pub(super) last_tactical_render_sig: u64,
    pub(super) last_tactical_prewarm_sig: u64,
    pub(super) last_published_tactical_hwnd: isize,
    pub(super) last_map_pins_sig: u64,
    pub(super) shared: Arc<RwLock<SharedRuntime>>,
    pub(super) bw_catalog: Arc<IconCatalog>,
    pub(super) bw_detector: Arc<BloodwebDetector>,
    pub(super) bw_ctrl: Arc<Mutex<BloodwebController>>,
    pub(super) egui_ctx: egui::Context,
    pub(super) capturer: ScreenCapturer,
    pub(super) hud_det: HudGlyphDetector,
    pub(super) ocr_tx: std::sync::mpsc::SyncSender<crate::ui::workers::OcrJob>,
    pub(super) tab_worker: TabWorker,
    pub(super) hex_tx: std::sync::mpsc::SyncSender<HexJob>,
    pub(super) hex_busy: Arc<AtomicBool>,
    pub(super) preview_tx: std::sync::mpsc::SyncSender<BwPreviewJob>,
    pub(super) preview_rx: std::sync::mpsc::Receiver<BwPreviewResult>,

    // Focus, hotkeys, 1v1 auto-start input & Tab capture
    pub(super) hotkeys: HotkeyPoller,
    pub(super) cached_hotkeys: HashMap<String, String>,
    pub(super) cached_hotkeys_sig: u64,
    pub(super) last_alt_down_at: Option<Instant>,
    pub(super) prev_alt_recent: bool,
    pub(super) last_cross_inputs: Option<(Option<WindowRect>, isize, u64)>,
    pub(super) seen_display_change_gen: u64,
    pub(super) seen_recorded_placements_seq: u64,
    pub(super) last_monitor_poll: Instant,
    pub(super) last_monitor_rects: Vec<(i32, i32, i32, i32)>,
    pub(super) prev_hud_undo_chord: bool,
    pub(super) no_dbd_since: Option<Instant>,
    pub(super) idle_capture_released: bool,
    pub(super) last_valid_dbd_win: Option<(WindowRect, Instant)>,
    pub(super) dbd_fg_lost_at: Option<Instant>,
    pub(super) dbd_fg_entered_at: Option<Instant>,
    pub(super) seen_diag_recover_seq: u64,
    pub(super) seen_diag_dxgi_reset_seq: u64,
    pub(super) prev_diag_compat_legacy: bool,
    pub(super) last_diag_telemetry_sync: Instant,
    pub(super) prev_diag_test_sec: Option<u64>,
    pub(super) dbd_fg_session_minimized: bool,
    pub(super) last_auto_min_check: Option<(WindowRect, Instant)>,
    pub(super) prev_dbd_fg: bool,
    pub(super) prev_dbd_fg_for_overlays: bool,
    pub(super) prev_ui_visible: bool,
    pub(super) prev_game_rect: Option<GameGeomKey>,
    pub(super) previous_game: Option<WindowRect>,
    pub(super) last_capturer_client: Option<WindowRect>,
    pub(super) prev_cross_bounds: (i32, i32, i32, i32),
    pub(super) unfocused_since: Option<Instant>,
    pub(super) post_unfocus_dxgi_verify_at: Option<Instant>,
    pub(super) post_unfocus_dxgi_retries: u8,
    pub(super) dxgi_polls_since_return: u32,
    pub(super) no_capture_needed_since: Option<Instant>,
    pub(super) last_optical_status: String,
    pub(super) prev_lmb: bool,
    pub(super) prev_ctrl: bool,
    pub(super) ctrl_down_since: Option<Instant>,
    pub(super) ctrl_press_epoch: Option<u64>,
    pub(super) ctrl_chord_tainted: bool,
    pub(super) ctrl_armed_fired: bool,
    pub(super) auto_start_gate: AutoStartGate,
    pub(super) last_tab_held: Option<Instant>,
    pub(super) tab_hides_perks: bool,
    pub(super) post_tab_hud_verified: bool,
    pub(super) tab_capture: TabCapture,
    pub(super) tab_async_token_seq: u64,
    pub(super) tab_async_meta: Vec<PendingTabJobMeta>,
    pub(super) seen_tab_revision: Option<TabRevision>,
    pub(super) next_view_probe: Instant,
    pub(super) view_probe_stable: u8,
    pub(super) view_probe_clear_streak: u8,

    // Bloodweb preview coordination
    pub(super) preview_pending: bool,
    pub(super) preview_generation: u64,
    pub(super) preview_client: Option<(WindowRect, u64)>,
    pub(super) last_bw_preview_scan: Instant,
    pub(super) bw_preview_had_center: bool,
    pub(super) prev_bw_preview_had_center: bool,
    pub(super) prev_bw_running: bool,

    // Periodic HUD / Pablo / DS / Teammate Perks state
    pub(super) last_input_poll: Option<Instant>,
    pub(super) last_hud_scan: Instant,
    pub(super) last_full_hud_scan: Instant,
    pub(super) hud_async_inflight: Option<(GameViewport, Instant, AsyncHudMode)>,
    pub(super) fast_retry_used: bool,
    pub(super) prev_menu_esc_bar: bool,
    pub(super) menu_esc_bar_streak: u8,
    pub(super) lobby_bar_streak: u8,
    pub(super) continue_bar_streak: u8,
    pub(super) seen_ocr_reload_gen: u64,
    pub(super) last_pablo_frame_at: Option<Instant>,
    pub(super) last_status_frame_at: Option<Instant>,
    pub(super) last_verified_hex_hud: Option<Instant>,
    pub(super) hud_miss_since: Option<Instant>,
    pub(super) weak_hud_since: Option<Instant>,
    pub(super) last_scale_probe: Instant,
    pub(super) last_pref_scale_recheck: Instant,
    pub(super) last_tp_hud_copy: Instant,
    pub(super) last_tp_portrait_scan: Instant,
    pub(super) last_lazy_tp_ocr: Instant,
    pub(super) lazy_tp_ocr_state: Option<(hud::LazyTpOcrKey, u8)>,
    pub(super) prev_hud_visible: bool,
    pub(super) prev_pablo_slot: usize,
    pub(super) prev_pablo_single_surv: bool,
    pub(super) pablo_slot_switch_streak: u8,
    pub(super) prev_1v1_match_hud: bool,

    // OCR, Hex & Map refresh timers
    pub(super) last_map_index_refresh: Instant,
    pub(super) last_ocr_scan: Instant,
    pub(super) last_title_probe: Instant,
    pub(super) last_title_frame: Option<Instant>,
    pub(super) deferred_title: Option<(Frame, i32, u64, (u64, u64))>,
    pub(super) last_endgame_scan: Instant,
    pub(super) last_endgame_sig: Option<(u64, u64, u64, Instant)>,
    pub(super) last_menu_esc_sig: Option<(u64, u64, u64, Instant)>,
    pub(super) last_intro_sig: Option<(u64, u64, u64, Instant)>,
    pub(super) next_hex_scan: Instant,

    // Overlay render caches & dirty/timer cadences
    pub(super) overlay_caches: OverlayRenderCaches,
    pub(super) prev_ds_hud_grace_expired: bool,
    pub(super) prev_ds_any_active: bool,
    pub(super) prev_tp_hud_grace_expired: bool,
    pub(super) last_1v1_sec: Option<u64>,
    pub(super) last_pablo_sec: Option<u64>,
    pub(super) last_timer_push: Instant,
    pub(super) last_chase_timer_push: Instant,
    pub(super) last_ds_push: Instant,
    pub(super) last_swf_party_sig: u64,
    pub(super) last_perf_flush: Instant,
    wait_timer: push::HighResWaitTimer,
    swf_sync: swf_sync::SwfSyncTracker,
}

impl EngineState {
    fn new(
        host: OverlayHost,
        shared: Arc<RwLock<SharedRuntime>>,
        root: PathBuf,
        bw_catalog: Arc<IconCatalog>,
        bw_detector: Arc<BloodwebDetector>,
        bw_ctrl: Arc<Mutex<BloodwebController>>,
        egui_ctx: egui::Context,
    ) -> Self {
        let capturer = ScreenCapturer::new();
        let hud_det = HudGlyphDetector::load(&root.join("assets"));
        // Pre-warm Bloodweb icon catalog features at startup ONLY when Bloodweb preview is
        // already enabled in user settings (otherwise deferred until Bloodweb opens/starts).
        {
            let (prewarm_bw, role, ch, diag_on) = {
                let s = shared.read_or_recover();
                (
                    s.cfg.bw_preview_enabled,
                    s.cfg.bw_role.clone(),
                    s.cfg.bw_character.clone(),
                    s.cfg.diag_log_enabled,
                )
            };
            crate::perf_diag::sync_enabled(diag_on);
            if prewarm_bw {
                bw_catalog.prewarm_features(role, ch);
            }
        }
        // Run WinRT OCR on a dedicated worker thread so OCR NEVER blocks the 16ms hotkey/timer/Tab loop!
        let ocr_tx = spawn_ocr_worker(shared.clone(), egui_ctx.clone());
        let tab_worker = TabWorker::spawn(shared.clone(), egui_ctx.clone());
        let (hex_tx, hex_busy) = spawn_hex_worker(shared.clone(), egui_ctx.clone());
        let (preview_tx, preview_rx) = spawn_bw_preview_worker(bw_detector.clone(), bw_catalog.clone());

        let seen_display_change_gen = host.display_change_generation();
        let mut last_monitor_rects: Vec<(i32, i32, i32, i32)> = crate::capture::all_monitor_rects()
            .into_iter()
            .map(|m| (m.x, m.y, m.width, m.height))
            .collect();
        last_monitor_rects.sort_unstable();
        let now = Instant::now();
        let past = now - Duration::from_secs(5);
        Self {
            host,
            tactical_map: TacticalMapHost::spawn(),
            tactical_suppress_reopen: false,
            tactical_suppress_mouse_until_up: false,
            tactical_deferred_over_dbd_since: None,
            prev_tactical_esc: false,
            last_tactical_render_sig: 0,
            last_tactical_prewarm_sig: 0,
            last_published_tactical_hwnd: 0,
            last_map_pins_sig: 0,
            shared,
            bw_catalog,
            bw_detector,
            bw_ctrl,
            egui_ctx,
            capturer,
            hud_det,
            ocr_tx,
            tab_worker,
            hex_tx,
            hex_busy,
            preview_tx,
            preview_rx,
            hotkeys: HotkeyPoller::new(),
            cached_hotkeys: HashMap::new(),
            cached_hotkeys_sig: 0,
            last_alt_down_at: None,
            prev_alt_recent: false,
            last_cross_inputs: None,
            seen_display_change_gen,
            seen_recorded_placements_seq: crate::overlay::placement::recorded_placements_seq(),
            last_monitor_poll: now,
            last_monitor_rects,
            prev_hud_undo_chord: false,
            no_dbd_since: Some(now),
            idle_capture_released: false,
            last_valid_dbd_win: None,
            dbd_fg_lost_at: None,
            dbd_fg_entered_at: None,
            seen_diag_recover_seq: 0,
            seen_diag_dxgi_reset_seq: 0,
            prev_diag_compat_legacy: false,
            last_diag_telemetry_sync: past,
            prev_diag_test_sec: None,
            dbd_fg_session_minimized: false,
            last_auto_min_check: None,
            prev_dbd_fg: false,
            prev_dbd_fg_for_overlays: false,
            prev_ui_visible: true,
            prev_game_rect: None,
            previous_game: None,
            last_capturer_client: None,
            prev_cross_bounds: (0, 0, 0, 0),
            unfocused_since: None,
            post_unfocus_dxgi_verify_at: None,
            post_unfocus_dxgi_retries: 0,
            dxgi_polls_since_return: 0,
            no_capture_needed_since: None,
            last_optical_status: String::new(),
            prev_lmb: false,
            prev_ctrl: false,
            ctrl_down_since: None,
            ctrl_press_epoch: None,
            ctrl_chord_tainted: false,
            ctrl_armed_fired: false,
            auto_start_gate: AutoStartGate::default(),
            last_tab_held: None,
            tab_hides_perks: false,
            post_tab_hud_verified: true,
            tab_capture: TabCapture::default(),
            tab_async_token_seq: 0,
            tab_async_meta: Vec::with_capacity(2),
            seen_tab_revision: None,
            next_view_probe: now,
            view_probe_stable: 0,
            view_probe_clear_streak: 0,
            preview_pending: false,
            preview_generation: 0,
            preview_client: None,
            last_bw_preview_scan: past,
            bw_preview_had_center: false,
            prev_bw_preview_had_center: false,
            prev_bw_running: false,
            last_input_poll: None,
            last_hud_scan: past,
            last_full_hud_scan: past,
            hud_async_inflight: None,
            fast_retry_used: false,
            prev_menu_esc_bar: false,
            menu_esc_bar_streak: 0,
            lobby_bar_streak: 0,
            continue_bar_streak: 0,
            seen_ocr_reload_gen: 0,
            last_pablo_frame_at: None,
            last_status_frame_at: None,
            last_verified_hex_hud: None,
            hud_miss_since: None,
            weak_hud_since: None,
            last_scale_probe: past,
            last_pref_scale_recheck: past,
            last_tp_hud_copy: past,
            last_tp_portrait_scan: past,
            last_lazy_tp_ocr: past,
            lazy_tp_ocr_state: None,
            prev_hud_visible: false,
            prev_pablo_slot: 0,
            prev_pablo_single_surv: false,
            pablo_slot_switch_streak: 0,
            prev_1v1_match_hud: false,
            last_map_index_refresh: now,
            last_ocr_scan: past,
            last_title_probe: past,
            last_title_frame: None,
            deferred_title: None,
            last_endgame_scan: past,
            last_endgame_sig: None,
            last_menu_esc_sig: None,
            last_intro_sig: None,
            next_hex_scan: now,
            overlay_caches: OverlayRenderCaches::default(),
            prev_ds_hud_grace_expired: false,
            prev_ds_any_active: false,
            prev_tp_hud_grace_expired: false,
            last_1v1_sec: None,
            last_pablo_sec: None,
            last_timer_push: past,
            last_chase_timer_push: past,
            last_ds_push: past,
            last_swf_party_sig: 0,
            last_perf_flush: now,
            wait_timer: push::HighResWaitTimer::new(),
            swf_sync: swf_sync::SwfSyncTracker::default(),
        }
    }

    fn step(&mut self) {
        let tick_started = Instant::now();
        self.tick_edit_mode_and_map_refresh();
        self.tick_swf_sync();
        use crate::perf_diag::{record, start, PerfMetric};
        record(PerfMetric::PreInput, Some(tick_started));
        let input_start = start();
        let tick = self.tick_focus_hotkeys_and_tab();
        record(PerfMetric::InputWork, input_start);
        let hud_start = start();
        let hud_overlays_dirty = self.tick_hud_ocr_and_hex(&tick);
        record(PerfMetric::HudWork, hud_start);
        self.tick_push_overlays_and_sleep(&tick, hud_overlays_dirty, tick_started);
    }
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
    crate::set_background_thread_priority(false);
    let mut state = EngineState::new(
        host,
        shared,
        root,
        bw_catalog,
        bw_detector,
        bw_ctrl,
        egui_ctx,
    );
    loop {
        state.step();
    }
}
