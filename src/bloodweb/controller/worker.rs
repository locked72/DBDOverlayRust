use crate::capture::{is_non_16x9_rect, GameViewport};
use crate::config::GameViewportMode;

use super::super::*;
use super::fsm::{BloodwebPhase, ClickErrorAction, ControllerSession, LevelTransition};
use super::BloodwebStatus;

#[derive(Clone, Copy, PartialEq, Eq)]
enum ParkOutcome {
    Ok,
    FocusLost,
    Stopped,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum PhaseFlow {
    ContinueLoop,
    BreakRun,
}

#[inline]
fn same_game_window(wr: WindowRect, dpi: u32) -> bool {
    is_dbd_foreground() && find_dbd_window().is_some_and(|current| current == wr && current.dpi() == dpi)
}

/// Decides whether the post-click purchase confirmation loop may exit early.
/// Never aborts during mid-level purchase flash/smoke animations while the Bloodweb center is still
/// visible (`center_visible == Some(true)`); only early-exits after 2 consecutive polls where BOTH
/// the node's gold ring AND the Bloodweb center itself have disappeared (level-up transition!).
#[inline]
pub(in crate::bloodweb) fn should_abort_purchase_wait(
    node_state: BwNodeState,
    center_visible: Option<bool>,
    probe_i: usize,
    web_vanished_streak: &mut u8,
) -> bool {
    if node_state != BwNodeState::Available && probe_i >= 1 && center_visible == Some(false) {
        *web_vanished_streak = web_vanished_streak.saturating_add(1);
        *web_vanished_streak >= 2
    } else {
        *web_vanished_streak = 0;
        false
    }
}

pub(super) struct BwWorkerCtx {
    pub(super) stop: Arc<AtomicBool>,
    pub(super) status: Arc<Mutex<BloodwebStatus>>,
    pub(super) catalog: Arc<IconCatalog>,
    pub(super) detector: Arc<BloodwebDetector>,
    pub(super) capturer: ScreenCapturer,
    pub(super) mouse: PhysicalMouse,
    pub(super) win_ocr: Option<WinOcr>,
    pub(super) session: ControllerSession,
    pub(super) view_hint: Option<Arc<dyn Fn(WindowRect) -> Option<WindowRect> + Send + Sync>>,
    pub(super) auto_hud_view: Option<(WindowRect, Option<WindowRect>)>,
    pub(super) last_vp: Option<GameViewport>,
}

impl BwWorkerCtx {
    pub(super) fn sleep_stop(&self, ms: u64) -> bool {
        let deadline = Instant::now() + Duration::from_millis(ms);
        loop {
            if self.stop.load(Ordering::Relaxed) {
                return true;
            }
            let Some(rem) = deadline.checked_duration_since(Instant::now()) else {
                break;
            };
            if rem.is_zero() {
                break;
            }
            std::thread::sleep(rem.min(Duration::from_millis(8)));
        }
        self.stop.load(Ordering::Relaxed)
    }

    pub(super) fn set_status(&self, text: impl Into<String>) {
        if let Ok(mut s) = self.status.lock() {
            s.status_text = text.into();
        }
    }

    pub(super) fn stop_with(&self, text: impl Into<String>) {
        if let Ok(mut s) = self.status.lock() {
            s.running = false;
            s.status_text = text.into();
        }
    }

    fn sync_counters(&self) {
        if let Ok(mut s) = self.status.lock() {
            s.nodes_bought = self.session.nodes_bought;
            s.webs_completed = self.session.webs_completed;
        }
    }

    fn resolve_viewport(&mut self, wr: WindowRect, cfg: &Config) -> GameViewport {
        if cfg.game_viewport_mode != GameViewportMode::Auto {
            self.auto_hud_view = None;
            return GameViewport::resolve(wr, cfg, None);
        }
        if let Some(hv) = self.view_hint.as_ref().and_then(|f| f(wr)) {
            return GameViewport::resolve(wr, cfg, Some(hv));
        }
        if !is_non_16x9_rect(wr) {
            self.auto_hud_view = None;
            return GameViewport::unstretched(wr);
        }
        if let Some((cached_wr, cached_hv)) = self.auto_hud_view {
            if cached_wr == wr {
                return GameViewport::resolve(wr, cfg, cached_hv);
            }
        }
        let probe = self.capturer.capture_rect_for_view_probe(wr.x, wr.y, wr.width, wr.height);
        if probe.is_valid() {
            let bright_bars = probe.bars_have_bright_content(&[]);
            let view = probe.into_game_view_masked(&[]);
            if view.width != wr.width as u32 || view.height != wr.height as u32 {
                let hv = WindowRect {
                    x: view.origin_x,
                    y: view.origin_y,
                    width: view.width as i32,
                    height: view.height as i32,
                    hwnd: wr.hwnd,
                    pid: wr.pid,
                };
                self.auto_hud_view = Some((wr, Some(hv)));
                return GameViewport::resolve(wr, cfg, Some(hv));
            } else if bright_bars {
                self.auto_hud_view = Some((wr, None));
                return GameViewport::unstretched(wr);
            }
        }
        GameViewport::unstretched(wr)
    }

    fn capture_vp_fresh(&mut self, vp: GameViewport) -> Frame {
        let raw = self
            .capturer
            .capture_rect_fresh(vp.phys.x, vp.phys.y, vp.phys.width, vp.phys.height);
        vp.normalize_full_frame(raw)
    }

    fn set_preview(&self, vp: GameViewport, scan: BwScanSummary) {
        if let Ok(mut s) = self.status.lock() {
            s.last_preview = Some(Arc::new((
                vp.phys.x,
                vp.phys.y,
                vp.phys.width,
                vp.phys.height,
                project_scan_to_viewport(&scan, vp),
            )));
        }
    }

    fn clear_preview(&self) {
        if let Ok(mut s) = self.status.lock() {
            s.last_preview = None;
        }
    }

    fn park_cursor(&mut self, wr: WindowRect, vp: GameViewport, dpi: u32) -> ParkOutcome {
        if self.stop.load(Ordering::Relaxed) {
            return ParkOutcome::Stopped;
        }
        if !same_game_window(wr, dpi) {
            let _ = self.mouse.release();
            return ParkOutcome::FocusLost;
        }
        let rest = bloodweb_cursor_rest(vp.phys);
        match self.mouse.move_to(rest.0, rest.1) {
            Ok(()) => ParkOutcome::Ok,
            Err(error) => {
                self.set_status(format!("Остановлено: {error}"));
                ParkOutcome::Stopped
            }
        }
    }

    fn handle_click_err(&mut self, err: &str, retry_sleep_ms: u64) -> PhaseFlow {
        match self.session.record_click_error(err) {
            ClickErrorAction::Stop(msg) => {
                self.stop_with(msg);
                PhaseFlow::BreakRun
            }
            ClickErrorAction::StatusAndRetry(msg) => {
                self.set_status(msg);
                if self.sleep_stop(retry_sleep_ms) {
                    PhaseFlow::BreakRun
                } else {
                    PhaseFlow::ContinueLoop
                }
            }
            ClickErrorAction::Retry => {
                if self.sleep_stop(retry_sleep_ms) {
                    PhaseFlow::BreakRun
                } else {
                    PhaseFlow::ContinueLoop
                }
            }
        }
    }

    /// Scans the current frame using the <4ms cached state refresh path on a settled level,
    /// or full geometry-only / full geometry+icon detection when starting or recovering a level.
    fn scan_frame(&mut self, frame: &Frame, cfg: &Config) -> (BwScanSummary, bool) {
        let mut used_fast_cache = false;
        let mut scan_icons_matched = true;
        let scan = if self.session.can_use_fast_cache() {
            if let Some(ref cached) = self.session.level.cached_level {
                if let Some(fast) = self.detector.refresh_cached_web_states_with_rematch(
                    frame,
                    cached,
                    self.session.center_layout,
                    cfg.ui_scale_pct,
                    Some((&self.catalog, &cfg.bw_role, &cfg.bw_character)),
                ) {
                    used_fast_cache = true;
                    fast
                } else {
                    self.session.level.cached_level = None;
                    let (full, lay) = self.detector.scan_with_layout_hint(
                        frame,
                        &self.catalog,
                        &cfg.bw_role,
                        &cfg.bw_character,
                        self.session.center_hint,
                        self.session.center_layout,
                        cfg.ui_scale_pct,
                    );
                    if lay.is_some() {
                        self.session.center_layout = lay;
                    }
                    full
                }
            } else {
                let (full, lay) = self.detector.scan_with_layout_hint(
                    frame,
                    &self.catalog,
                    &cfg.bw_role,
                    &cfg.bw_character,
                    self.session.center_hint,
                    self.session.center_layout,
                    cfg.ui_scale_pct,
                );
                if lay.is_some() {
                    self.session.center_layout = lay;
                }
                full
            }
        } else {
            let want_icons_now = self.session.level.settled;
            scan_icons_matched = want_icons_now;
            let (full, lay) = self.detector.scan_with_layout_hint_ex(
                frame,
                &self.catalog,
                &cfg.bw_role,
                &cfg.bw_character,
                self.session.center_hint,
                self.session.center_layout,
                cfg.ui_scale_pct,
                want_icons_now,
            );
            if lay.is_some() {
                self.session.center_layout = lay;
            }
            full
        };
        if used_fast_cache {
            self.session.level.cached_level = Some(scan.clone());
        }
        (scan, scan_icons_matched)
    }

    /// Settles a newly appeared normal Bloodweb level using split geometry+luma stability probes
    /// (~50-105ms), then runs exact full icon matching ONCE on the final settled frame!
    fn handle_settle_new_level(
        &mut self,
        vp: GameViewport,
        cfg: &Config,
        frame: &mut Frame,
        scan: &mut BwScanSummary,
        scan_icons_matched: bool,
        avail_cnt: &mut usize,
        purch_cnt: &mut usize,
    ) -> Option<PhaseFlow> {
        self.session
            .level
            .invalidate_active_web(self.session.center_autobuy_permanently_unavailable);
        if *purch_cnt > 0 && scan.nodes.len() > 1 && *avail_cnt > 0 {
            if !scan_icons_matched {
                BloodwebDetector::match_icons_on_scan(
                    frame,
                    scan,
                    self.session.center_layout,
                    &self.catalog,
                    &cfg.bw_role,
                    &cfg.bw_character,
                );
            }
            self.session.level.settled = true;
            self.session.level.cached_level = Some(scan.clone());
            self.session.phase = BloodwebPhase::BuyingNodes;
            return None;
        }

        self.set_status("Новый уровень паутины — жду прогрузку всех колец...");
        let mut prev_settle = std::mem::take(scan);
        let mut prev_luma = mean_nodes_inner_luma(frame, &prev_settle.nodes);
        let mut prev_present_seq = frame.present_seq;
        let mut static_polls = 0u8;
        let mut settled = false;

        for wait_ms in [40u64, 45, 60, 80] {
            if self.sleep_stop(wait_ms) {
                return Some(PhaseFlow::BreakRun);
            }
            let sf = self.capture_vp_fresh(vp);
            if !sf.is_valid() {
                continue;
            }
            let is_fresh_present = sf.present_seq == 0 || sf.present_seq != prev_present_seq;
            if is_fresh_present {
                static_polls = 0;
            } else {
                static_polls = static_polls.saturating_add(1);
                if static_polls < 2 {
                    // Wait one more poll so a single DXGI WAIT_TIMEOUT on a fading
                    // frame can never masquerade as a settled static web!
                    continue;
                }
            }
            let (next_scan, lay) = self.detector.scan_with_layout_hint_ex(
                &sf,
                &self.catalog,
                &cfg.bw_role,
                &cfg.bw_character,
                self.session.center_hint,
                self.session.center_layout,
                cfg.ui_scale_pct,
                false,
            );
            if lay.is_some() {
                self.session.center_layout = lay;
            }
            let next_luma = mean_nodes_inner_luma(&sf, &next_scan.nodes);
            let stable = next_scan.nodes.len() > 1
                && next_scan.nodes.iter().any(|n| n.state == BwNodeState::Available)
                && geometry_settled_match(&prev_settle, &next_scan)
                && (next_luma - prev_luma).abs() <= 6.5;
            prev_settle = next_scan;
            prev_luma = next_luma;
            prev_present_seq = sf.present_seq;
            *frame = sf;
            if stable {
                settled = true;
                break;
            }
        }

        *scan = prev_settle;
        *avail_cnt = scan.nodes.iter().filter(|n| n.state == BwNodeState::Available).count();
        *purch_cnt = scan.nodes.iter().filter(|n| n.state == BwNodeState::Purchased).count();
        self.session.level.settled = settled && scan.nodes.len() > 1 && *avail_cnt > 0;
        if !self.session.level.settled {
            self.session.watchdog.settle_stalls += 1;
            if self.session.watchdog.settle_stalls >= 24 {
                self.set_status("Остановлено: состояние паутины не стабилизировалось");
                return Some(PhaseFlow::BreakRun);
            }
            return Some(if self.sleep_stop(80) {
                PhaseFlow::BreakRun
            } else {
                PhaseFlow::ContinueLoop
            });
        }

        // Run exact icon matching ONCE on the fully settled frame!
        BloodwebDetector::match_icons_on_scan(
            frame,
            scan,
            self.session.center_layout,
            &self.catalog,
            &cfg.bw_role,
            &cfg.bw_character,
        );
        self.session.level.cached_level = Some(scan.clone());
        self.session.phase = BloodwebPhase::BuyingNodes;
        None
    }

    /// Handles the Level 50 Prestige-ready wreath medallion: double-confirms, holds reactively
    /// (with 3.0x ROI for 1.65x hover-zoom + UE5 cursor-recenter recovery), and transitions to `PostPrestigeWait`.
    fn handle_prestige(
        &mut self,
        wr: WindowRect,
        vp: GameViewport,
        dpi: u32,
        cfg: &Config,
        scan: &BwScanSummary,
        c: (i32, i32, i32),
    ) -> PhaseFlow {
        self.session.level.cached_level = None;
        // Wait 320ms and re-confirm on a fresh frame BEFORE stopping (when Auto-Prestige is OFF) or
        // committing a 1.4s+ hold: transient level-up burst animations vanish in <320ms, whereas a
        // real Level 50 Prestige medallion remains static indefinitely until held!
        if self.sleep_stop(320) {
            return PhaseFlow::BreakRun;
        }
        if !same_game_window(wr, dpi) {
            return PhaseFlow::ContinueLoop;
        }
        let fresh = self.capture_vp_fresh(vp);
        let confirmed = fresh.is_valid()
            && fresh.captured_at.elapsed() <= Duration::from_millis(450)
            && self.detector.confirm_prestige_normalized(&fresh, c);
        if !confirmed || fresh.captured_at.elapsed() > Duration::from_millis(1200) {
            self.session.watchdog.prestige_confirm_stalls += 1;
            if self.session.watchdog.prestige_confirm_stalls >= 24 {
                self.stop_with("Остановлено: не удалось подтвердить медальон Престижа");
                return PhaseFlow::BreakRun;
            }
            return if self.sleep_stop(120) {
                PhaseFlow::BreakRun
            } else {
                PhaseFlow::ContinueLoop
            };
        }
        self.session.phase = BloodwebPhase::PrestigePending;
        self.session.watchdog.prestige_confirm_stalls = 0;
        if !cfg.bw_auto_prestige {
            self.stop_with("Достигнут Престиж (ур. 50) — включите Авто-Престиж для продолжения");
            return PhaseFlow::BreakRun;
        }
        if self.session.prestige_retries >= 3 {
            self.stop_with("Остановлено: недостаточно Bloodpoints для Престижа (нужно 20 000 BP)");
            return PhaseFlow::BreakRun;
        }
        self.session.nodes_bought += u32::from(self.session.level.pending_final_purchase);
        self.session.level.pending_final_purchase = false;
        self.sync_counters();
        self.set_preview(vp, scan.clone());
        self.set_status(format!(
            "Повышаю Престиж (ур. 50, попытка {})...",
            self.session.prestige_retries + 1
        ));

        let (sx, sy) = vp.logical_to_phys_pt(c.0, c.1);
        // DBD Level 50 Prestige hold is ~1.4-1.8s (and hovering zooms the medallion up ~1.65x!).
        // Hold at least 1400ms on attempt 0 (full 2400ms on retry with early release disabled!),
        // use a generous 3.0x ROI so the hovered 1.65x wreath isn't clipped, and require 3
        // distinct fresh DXGI frames missing the medallion before early-releasing!
        let prestige_hold_ms = if self.session.prestige_retries == 0 { 1850 } else { 2400 };
        let prestige_min_hold_ms = if self.session.prestige_retries == 0 {
            1400
        } else {
            prestige_hold_ms
        };
        let hold_started = Instant::now();
        let mut last_prestige_probe = hold_started;
        let mut prestige_gone_streak = 0u8;
        let mut last_prestige_seq = 0u64;
        let p_half = (c.2 as f32 * 3.0).round().max(110.0) as i32;
        let p_lx = (c.0 - p_half).clamp(0, vp.logical_w.saturating_sub(1));
        let p_ly = (c.1 - p_half).clamp(0, vp.logical_h.saturating_sub(1));
        let p_lw = ((c.0 + p_half).min(vp.logical_w) - p_lx).max(1);
        let p_lh = ((c.1 + p_half).min(vp.logical_h) - p_ly).max(1);
        let (p_rx, p_ry, p_rw, p_rh) = vp.logical_to_phys_rect(p_lx, p_ly, p_lw, p_lh);
        let p_lcx = c.0 - p_lx;
        let p_lcy = c.1 - p_ly;
        let capturer = &mut self.capturer;
        let detector = &self.detector;
        let click_res = self.mouse.hold_click_reactive(
            sx,
            sy,
            prestige_min_hold_ms,
            prestige_hold_ms,
            &self.stop,
            || same_game_window(wr, dpi),
            || {
                if last_prestige_probe.elapsed() < Duration::from_millis(80) {
                    return false;
                }
                last_prestige_probe = Instant::now();
                let raw_pf = capturer.capture_roi_nonblocking(p_rx, p_ry, p_rw, p_rh, None);
                if !raw_pf.is_valid() || (raw_pf.present_seq != 0 && raw_pf.present_seq == last_prestige_seq) {
                    return false;
                }
                last_prestige_seq = raw_pf.present_seq;
                let pf = vp.normalize_roi_frame(raw_pf, p_lx, p_ly, p_lw, p_lh);
                if frame_mean_luma(&pf) > 4.0 && !detector.prestige_present_in_roi(&pf, p_lcx, p_lcy, c.2) {
                    prestige_gone_streak = prestige_gone_streak.saturating_add(1);
                    prestige_gone_streak >= 3
                } else {
                    prestige_gone_streak = 0;
                    false
                }
            },
        );

        let mut prestige_committed_via_recenter = false;
        if let Err(e) = click_res {
            if e == "user moved mouse" {
                // When DBD pops the Prestige reward modal right as the hold completes,
                // UE5 Slate recenters the cursor to the viewport / game_view center.
                // Allow +-20px tolerance around both centers and up to 400ms fade-out grace!
                let vcx = wr.x + wr.width / 2;
                let vcy = wr.y + wr.height / 2;
                let gcx = vp.phys.x + vp.phys.width / 2;
                let gcy = vp.phys.y + vp.phys.height / 2;
                let recentered_to_viewport = PhysicalMouse::position().is_some_and(|(mx, my)| {
                    ((mx - vcx).abs() <= 20 && (my - vcy).abs() <= 20)
                        || ((mx - gcx).abs() <= 20 && (my - gcy).abs() <= 20)
                });
                if recentered_to_viewport && hold_started.elapsed() >= Duration::from_millis(650) {
                    for _ in 0..4 {
                        let pf = self.capture_vp_fresh(vp);
                        if pf.is_valid()
                            && frame_mean_luma(&pf) > 4.0
                            && !self.detector.confirm_prestige_normalized(&pf, c)
                        {
                            prestige_committed_via_recenter = true;
                            break;
                        }
                        if self.sleep_stop(100) {
                            return PhaseFlow::BreakRun;
                        }
                    }
                }
                if !prestige_committed_via_recenter {
                    return self.handle_click_err(&e, 200);
                }
            } else {
                return self.handle_click_err(&e, 200);
            }
        }
        self.session.reset_input_errors();

        if !prestige_committed_via_recenter {
            match self.park_cursor(wr, vp, dpi) {
                ParkOutcome::Ok => {}
                ParkOutcome::FocusLost => return PhaseFlow::ContinueLoop,
                ParkOutcome::Stopped => return PhaseFlow::BreakRun,
            }
        }

        self.session.on_prestige_committed(Instant::now());
        // Reactively wait up to 2.6s for the Prestige medallion to finish animating out
        // so slow BHVR backend confirmation doesn't burn a retry on the fading medallion!
        for _ in 0..10 {
            if self.sleep_stop(260) {
                return PhaseFlow::BreakRun;
            }
            let pf = self.capture_vp_fresh(vp);
            if pf.is_valid() && !self.detector.confirm_prestige_normalized(&pf, c) {
                break;
            }
        }
        PhaseFlow::ContinueLoop
    }

    /// Handles frames with no Bloodweb center: dismisses Prestige reward modal OK buttons (with OCR
    /// throttling + multi-modal persistence) and enforces phase-scoped missing-center stall limits.
    fn handle_missing_center(
        &mut self,
        wr: WindowRect,
        vp: GameViewport,
        dpi: u32,
        cfg: &Config,
        frame: &Frame,
    ) -> PhaseFlow {
        self.clear_preview();
        let now = Instant::now();
        let exceeded = self.session.on_missing_center(now);

        if self.session.should_probe_reward_modal(cfg.bw_auto_prestige, now) {
            self.session.last_reward_ocr_at = now;
            let fresh = if frame.is_valid() && frame.captured_at.elapsed() <= Duration::from_millis(350) {
                frame.clone()
            } else {
                self.capture_vp_fresh(vp)
            };
            let ocr = self.win_ocr.get_or_insert_with(WinOcr::new);
            let allow_titleless_ok = self.session.allow_titleless_reward_ok(now);
            if let Some((ok_x, ok_y)) = (fresh.is_valid()
                && fresh.captured_at.elapsed() <= Duration::from_millis(450))
                .then(|| BloodwebDetector::find_reward_ok_button_ex(&fresh, ocr, allow_titleless_ok))
                .flatten()
                .filter(|_| fresh.captured_at.elapsed() <= Duration::from_millis(3500))
            {
                let (ok_sx, ok_sy) = vp.logical_to_phys_pt(ok_x, ok_y);
                self.set_status("Нажимаю OK на окне награды Престижа...");
                if let Err(e) = self.mouse.hold_click(
                    ok_sx,
                    ok_sy,
                    135,
                    &self.stop,
                    || same_game_window(wr, dpi),
                ) {
                    return self.handle_click_err(&e, 240);
                }
                self.session.reset_input_errors();
                match self.park_cursor(wr, vp, dpi) {
                    ParkOutcome::Ok => {}
                    ParkOutcome::FocusLost => return PhaseFlow::ContinueLoop,
                    ParkOutcome::Stopped => return PhaseFlow::BreakRun,
                }
                if self.session.on_reward_ok_clicked(Instant::now()) {
                    self.stop_with("Остановлено: Bloodweb не найден на экране");
                    return PhaseFlow::BreakRun;
                }
                return if self.sleep_stop(450) {
                    PhaseFlow::BreakRun
                } else {
                    PhaseFlow::ContinueLoop
                };
            }
        }

        let stalls = self.session.watchdog.missing_center_stalls;
        if self.session.is_post_prestige() {
            self.set_status(format!("Жду окно награды / новую паутину после Престижа... ({stalls})"));
        } else {
            self.set_status(format!("Жду Кровавую Паутину / анимацию уровня... ({stalls})"));
        }
        if exceeded {
            self.stop_with("Остановлено: Bloodweb не найден на экране");
            return PhaseFlow::BreakRun;
        }
        let sleep_ms = if self.session.is_post_prestige() { 100 } else { 55 };
        if self.sleep_stop(sleep_ms) {
            PhaseFlow::BreakRun
        } else {
            PhaseFlow::ContinueLoop
        }
    }

    /// Executes reactive purchase of a selected Available node, confirms via fast ROI polling,
    /// detects last-node level-up/Entity completion, and handles +160ms preferred-node retry.
    #[allow(clippy::too_many_arguments)]
    fn handle_buy_node(
        &mut self,
        wr: WindowRect,
        vp: GameViewport,
        dpi: u32,
        cfg: &Config,
        frame: &Frame,
        scan: &mut BwScanSummary,
        node_id: usize,
        route: Vec<usize>,
        reason: String,
        purch_cnt: usize,
    ) -> PhaseFlow {
        self.session.level.center_confirm_misses = 0;
        let preferred = route
            .last()
            .and_then(|&id| scan.nodes.get(id))
            .is_some_and(|node| is_preferred_target(node, cfg));
        scan.chosen_id = Some(node_id);
        scan.route = route;
        scan.reason = reason.clone();
        self.set_preview(vp, scan.clone());

        let (tx, ty, tr) = {
            let target = &scan.nodes[node_id];
            (target.x, target.y, target.radius)
        };
        let (sx, sy) = vp.logical_to_phys_pt(tx, ty);
        let half = (tr * 2).max(24);
        let left = (tx - half).clamp(0, vp.logical_w.saturating_sub(1));
        let top = (ty - half).clamp(0, vp.logical_h.saturating_sub(1));
        let roi_w = ((tx + half).min(vp.logical_w) - left).max(1);
        let roi_h = ((ty + half).min(vp.logical_h) - top).max(1);
        let (roi_x, roi_y, p_roi_w, p_roi_h) = vp.logical_to_phys_rect(left, top, roi_w, roi_h);
        let local_tx = tx - left;
        let local_ty = ty - top;

        // Pre-click freshness check: skip redundant GPU readback if `frame` itself is <= 150 ms old.
        let confirmed_available = if frame.captured_at.elapsed() <= Duration::from_millis(150) {
            true
        } else {
            let raw_sample = self
                .capturer
                .capture_roi_fresh(roi_x, roi_y, p_roi_w, p_roi_h, Some(frame.captured_at));
            let sample = vp.normalize_roi_frame(raw_sample, left, top, roi_w, roi_h);
            sample.is_valid()
                && sample.captured_at.elapsed() <= Duration::from_millis(250)
                && {
                    let (red, gold) = BloodwebDetector::ring_fractions(&sample, local_tx, local_ty, tr);
                    node_ring_state(red, gold) == BwNodeState::Available
                }
        };
        if !confirmed_available {
            self.session.level.cached_level = None;
            self.session.level.confirm_stall += 1;
            if self.session.level.confirm_stall >= 16 {
                self.set_status("Остановлено: не удалось подтвердить доступный узел");
                return PhaseFlow::BreakRun;
            }
            self.set_status("Жду свежий кадр с доступным узлом");
            return if self.sleep_stop(140) {
                PhaseFlow::BreakRun
            } else {
                PhaseFlow::ContinueLoop
            };
        }
        self.session.level.confirm_stall = 0;
        self.set_status(format!("Покупаю: {reason} ({tx},{ty})"));

        let retry_tol = (14.0 * vp.ui_ref_scale()).round().max(14.0) as i32;
        let is_retry = self
            .session
            .level
            .preferred_retry_node
            .is_some_and(|(rx, ry)| (rx - tx).abs() <= retry_tol && (ry - ty).abs() <= retry_tol);
        let hold_max = if is_retry { cfg.bw_hold_ms + 160 } else { cfg.bw_hold_ms };
        let hold_min = if is_retry {
            hold_max
        } else {
            (hold_max * 55 / 100).max(165).min(hold_max)
        };
        let mut hold_red_streak = 0u8;
        let mut last_probe_seq = 0u64;
        let capturer = &mut self.capturer;
        let click_res = self.mouse.hold_click_reactive(
            sx,
            sy,
            hold_min,
            hold_max,
            &self.stop,
            || same_game_window(wr, dpi),
            || {
                let raw_probe = capturer.capture_roi_nonblocking(roi_x, roi_y, p_roi_w, p_roi_h, None);
                if !raw_probe.is_valid()
                    || (raw_probe.present_seq != 0 && raw_probe.present_seq == last_probe_seq)
                {
                    return false;
                }
                last_probe_seq = raw_probe.present_seq;
                let probe = vp.normalize_roi_frame(raw_probe, left, top, roi_w, roi_h);
                if BloodwebDetector::purchase_ring_complete_roi(&probe, local_tx, local_ty, tr) {
                    hold_red_streak = hold_red_streak.saturating_add(1);
                    hold_red_streak >= 2
                } else {
                    hold_red_streak = 0;
                    false
                }
            },
        );
        let early_confirmed = match click_res {
            Ok(flag) => flag,
            Err(e) => return self.handle_click_err(&e, 150),
        };
        self.session.reset_input_errors();

        let click_done_at = Instant::now();
        match self.park_cursor(wr, vp, dpi) {
            ParkOutcome::Ok => {}
            ParkOutcome::FocusLost => return PhaseFlow::ContinueLoop,
            ParkOutcome::Stopped => return PhaseFlow::BreakRun,
        }

        // Fast subregion ROI purchase confirmation (22-65ms on normal frames, early-exits ONLY when
        // the Bloodweb center itself also vanishes on a level-up — never during mid-level purchase flash VFX!).
        let center_roi_box = scan.center.map(|(cx, cy, cr)| {
            let chalf = (cr as f32 * 1.85).round().max(64.0) as i32;
            let c_lx = (cx - chalf).clamp(0, vp.logical_w.saturating_sub(1));
            let c_ly = (cy - chalf).clamp(0, vp.logical_h.saturating_sub(1));
            let c_lw = ((cx + chalf).min(vp.logical_w) - c_lx).max(1);
            let c_lh = ((cy + chalf).min(vp.logical_h) - c_ly).max(1);
            let (c_rx, c_ry, c_rw, c_rh) = vp.logical_to_phys_rect(c_lx, c_ly, c_lw, c_lh);
            (c_lx, c_ly, c_lw, c_lh, c_rx, c_ry, c_rw, c_rh, cr)
        });
        let mut confirmed = false;
        let mut any_valid_roi = false;
        let mut web_vanished_streak = 0u8;
        let delays: &[u64] = if early_confirmed {
            &[10, 28, 55, 95, 160]
        } else {
            &[18, 35, 60, 95, 140, 200]
        };
        for (probe_i, &delay) in delays.iter().enumerate() {
            if self.sleep_stop(delay) {
                return PhaseFlow::BreakRun;
            }
            if !same_game_window(wr, dpi) {
                return PhaseFlow::ContinueLoop;
            }
            let mut raw_after = self
                .capturer
                .capture_roi_fresh(roi_x, roi_y, p_roi_w, p_roi_h, Some(click_done_at));
            if !raw_after.is_valid()
                && !any_valid_roi
                && ((early_confirmed && probe_i >= 1) || probe_i + 1 == delays.len())
            {
                raw_after = self.capturer.read_last_shadow_roi(roi_x, roi_y, p_roi_w, p_roi_h);
            }
            let after_roi = vp.normalize_roi_frame(raw_after, left, top, roi_w, roi_h);
            if after_roi.is_valid() {
                any_valid_roi = true;
                if BloodwebDetector::purchase_confirmed_roi(&after_roi, local_tx, local_ty, tr) {
                    confirmed = true;
                    break;
                }
                let (red, gold) = BloodwebDetector::ring_fractions(&after_roi, local_tx, local_ty, tr);
                let st = node_ring_state(red, gold);
                let center_visible = if st != BwNodeState::Available && probe_i >= 1 {
                    center_roi_box.and_then(|(c_lx, c_ly, c_lw, c_lh, c_rx, c_ry, c_rw, c_rh, cr)| {
                        let raw_c = self.capturer.read_last_shadow_roi(c_rx, c_ry, c_rw, c_rh);
                        let c_roi = vp.normalize_roi_frame(raw_c, c_lx, c_ly, c_lw, c_lh);
                        c_roi.is_valid().then(|| {
                            self.detector.center_present_in_roi(
                                &c_roi,
                                cr,
                                vp.logical_w.max(1) as u32,
                                vp.logical_h.max(1) as u32,
                                self.session.center_layout,
                                cfg.ui_scale_pct,
                            )
                        })
                    })
                } else {
                    None
                };
                if should_abort_purchase_wait(st, center_visible, probe_i, &mut web_vanished_streak) {
                    break;
                }
            }
        }
        if !any_valid_roi {
            if preferred {
                self.set_status(format!("Остановлено: не удалось проверить покупку. {reason}"));
                return PhaseFlow::BreakRun;
            }
            return PhaseFlow::ContinueLoop;
        }

        self.session.level.pending_final_purchase = false;
        if !confirmed {
            let after_frame = self.capture_vp_fresh(vp);
            if after_frame.is_valid() {
                let (next, lay) = self.detector.scan_with_layout_hint_ex(
                    &after_frame,
                    &self.catalog,
                    &cfg.bw_role,
                    &cfg.bw_character,
                    self.session.center_hint,
                    self.session.center_layout,
                    cfg.ui_scale_pct,
                    false,
                );
                if lay.is_some() {
                    self.session.center_layout = lay;
                }
                let fresh_web = purch_cnt > 0
                    && next.nodes.iter().any(|n| n.state == BwNodeState::Available)
                    && !next.nodes.iter().any(|n| n.state == BwNodeState::Purchased)
                    && !same_bloodweb_nodes(scan, &next);
                self.session.level.pending_final_purchase = next.center.is_none()
                    || fresh_web
                    || next.nodes.first().is_some_and(|n| n.state == BwNodeState::Prestige);
                if self.session.level.pending_final_purchase {
                    self.session.level.cached_level = None;
                }
            }
        }

        if confirmed {
            self.session.nodes_bought += 1;
            self.sync_counters();
            self.session.level.record_confirmed_purchase();
        } else if !self.session.level.pending_final_purchase {
            self.session.level.cached_level = None;
            if preferred {
                if !is_retry {
                    self.session.level.preferred_retry_node = Some((tx, ty));
                    self.set_status(format!("Повторная попытка покупки: {reason}"));
                    return PhaseFlow::ContinueLoop;
                }
                self.set_status(format!("Остановлено: покупка по маршруту не подтверждена. {reason}"));
                return PhaseFlow::BreakRun;
            }
            self.session.level.blacklisted.insert((tx, ty));
        }
        PhaseFlow::ContinueLoop
    }

    fn retry_center_scan(&mut self, valid_avail_web: bool) -> PhaseFlow {
        self.session.level.cached_level = None;
        self.session.level.center_confirm_misses += 1;
        if valid_avail_web && self.session.level.center_confirm_misses >= 6 {
            // If visual animation/flicker prevents safe Center Auto-Buy confirmation on this level,
            // fall back to individual node buying for this level only (never hard-stop the bot and
            // never falsely trigger P0 permanent-disable!).
            self.session.level.center_confirm_misses = 0;
            self.session.level.center_autobuy_unavailable = true;
            self.set_status("Перехожу на поузловую покупку на этом уровне...");
            return PhaseFlow::ContinueLoop;
        }
        if self.session.level.center_confirm_misses >= 24 {
            self.set_status("Остановлено: не удалось проверить все приоритеты паутины");
            return PhaseFlow::BreakRun;
        }
        self.set_status("Повторно проверяю предметы перед автопокупкой");
        if self.sleep_stop(35) {
            PhaseFlow::BreakRun
        } else {
            PhaseFlow::ContinueLoop
        }
    }

    /// Executes verified Center Auto-Buy: double-checks priorities on a fresh scan, holds the center
    /// reactively, tracks L49-50 sweep progress up to 7s, and auto-detects P0 locked Center Auto-Buy.
    #[allow(clippy::too_many_arguments)]
    fn handle_center_autobuy(
        &mut self,
        wr: WindowRect,
        vp: GameViewport,
        dpi: u32,
        cfg: &Config,
        scan: &mut BwScanSummary,
        initial_seq: u64,
        avail_cnt: usize,
        purch_cnt: usize,
    ) -> PhaseFlow {
        let Some(center_info) = scan.center else {
            return PhaseFlow::ContinueLoop;
        };
        let (cx, cy, cr) = center_info;
        let rest = bloodweb_cursor_rest(vp.phys);

        let has_priorities =
            !cfg.priority_ids().is_empty() || cfg.bw_prefer_events || cfg.bw_prefer_any_perk;
        if has_priorities {
            if self.sleep_stop(35) {
                return PhaseFlow::BreakRun;
            }
            if !near_cursor(PhysicalMouse::position(), rest, 6) || !same_game_window(wr, dpi) {
                return PhaseFlow::ContinueLoop;
            }
            let mut frame = self.capture_vp_fresh(vp);
            // On 60Hz or momentarily static screens, DXGI shadow may reuse `initial_seq` once:
            // retry once after 35ms and accept a valid static frame on the 2nd check (matching
            // `handle_settle_new_level`) so a static Bloodweb never stalls or self-stops!
            if frame.is_valid() && frame.present_seq != 0 && frame.present_seq == initial_seq {
                if self.sleep_stop(35) {
                    return PhaseFlow::BreakRun;
                }
                if !near_cursor(PhysicalMouse::position(), rest, 6) || !same_game_window(wr, dpi) {
                    return PhaseFlow::ContinueLoop;
                }
                let second = self.capture_vp_fresh(vp);
                if second.is_valid() {
                    frame = second;
                }
            }
            if !frame.is_valid() {
                return self.retry_center_scan(false);
            }
            let (fresh, lay) = self.detector.scan_with_layout_hint(
                &frame,
                &self.catalog,
                &cfg.bw_role,
                &cfg.bw_character,
                self.session.center_hint,
                self.session.center_layout,
                cfg.ui_scale_pct,
            );
            if lay.is_some() {
                self.session.center_layout = lay;
            }
            self.session.level.observe_priorities(&fresh, cfg);
            let fresh_has_avail = fresh.nodes.iter().any(|n| n.state == BwNodeState::Available);
            if choose_next_node_ex(&fresh, cfg, &self.session.level.blacklisted, true).is_some() {
                // Fresh full scan spotted a live priority/perk/event — cache it so the next loop
                // iteration buys it immediately without re-scanning!
                self.session.level.center_confirm_misses = 0;
                self.session.level.cached_level = Some(fresh);
                return PhaseFlow::ContinueLoop;
            }
            if !fresh_has_avail || !center_autobuy_safe_match(scan, &fresh, cfg) {
                return self.retry_center_scan(fresh_has_avail);
            }
            // Both `scan` and the fresh full icon scan `fresh` agree there are zero remaining
            // preferred items: prune any tracked priorities that the Entity consumed, were already
            // purchased, or re-matched cleanly as fillers.
            self.session.level.reconcile_priorities_on_full_scan(&fresh, cfg);
            if !self.session.level.priorities_resolved() {
                return self.retry_center_scan(fresh_has_avail);
            }
        }
        if self.stop.load(Ordering::Acquire) {
            return PhaseFlow::BreakRun;
        }
        if !near_cursor(PhysicalMouse::position(), rest, 6) || !same_game_window(wr, dpi) {
            return PhaseFlow::ContinueLoop;
        }
        self.session.level.center_confirm_misses = 0;

        scan.chosen_id = Some(0);
        scan.route = vec![0];
        scan.reason = "Центр: Авто-добор паутины".into();
        self.set_preview(vp, scan.clone());
        self.set_status("Нажимаю центр (Авто-покупка остатка паутины)...");

        let (sx, sy) = vp.logical_to_phys_pt(cx, cy);
        let hold_max = cfg.bw_hold_ms.clamp(240, 420);
        let center_hold_started = Instant::now();
        let mut last_center_probe = center_hold_started;
        let c_half = (cr as f32 * 1.85).round().max(64.0) as i32;
        let c_lx = (cx - c_half).clamp(0, vp.logical_w.saturating_sub(1));
        let c_ly = (cy - c_half).clamp(0, vp.logical_h.saturating_sub(1));
        let c_lw = ((cx + c_half).min(vp.logical_w) - c_lx).max(1);
        let c_lh = ((cy + c_half).min(vp.logical_h) - c_ly).max(1);
        let (c_rx, c_ry, c_rw, c_rh) = vp.logical_to_phys_rect(c_lx, c_ly, c_lw, c_lh);
        let (view_w, view_h) = (vp.logical_w.max(1) as u32, vp.logical_h.max(1) as u32);
        let layout_snap = self.session.center_layout;
        let ui_scale = cfg.ui_scale_pct;
        let capturer = &mut self.capturer;
        let detector = &self.detector;
        let click_res = self.mouse.hold_click_reactive(
            sx,
            sy,
            120,
            hold_max,
            &self.stop,
            || same_game_window(wr, dpi),
            || {
                if last_center_probe.elapsed() < Duration::from_millis(25) {
                    return false;
                }
                last_center_probe = Instant::now();
                let raw_pf = capturer.capture_roi_nonblocking(c_rx, c_ry, c_rw, c_rh, Some(center_hold_started));
                let pf = vp.normalize_roi_frame(raw_pf, c_lx, c_ly, c_lw, c_lh);
                pf.is_valid()
                    && !detector.center_present_in_roi(&pf, cr, view_w, view_h, layout_snap, ui_scale)
            },
        );
        if let Err(e) = click_res {
            return self.handle_click_err(&e, 160);
        }
        self.session.reset_input_errors();

        match self.park_cursor(wr, vp, dpi) {
            ParkOutcome::Ok => {}
            ParkOutcome::FocusLost => return PhaseFlow::ContinueLoop,
            ParkOutcome::Stopped => return PhaseFlow::BreakRun,
        }

        // Reactive Center Auto-Buy confirmation: exits in ~65ms on fast level-ups while
        // still tolerating up to ~1.0s server lag!
        let mut center_changed = false;
        let mut center_gone = false;
        let mut initial_post: Option<BwScanSummary> = None;
        for (poll_i, wait_ms) in [65u64, 75, 95, 125, 165, 210, 260].into_iter().enumerate() {
            if self.sleep_stop(wait_ms) {
                return PhaseFlow::BreakRun;
            }
            let check_frame = self.capture_vp_fresh(vp);
            if !check_frame.is_valid() {
                continue;
            }
            if let Some(fast_post) = self.detector.refresh_cached_web_states(
                &check_frame,
                scan,
                self.session.center_layout,
                cfg.ui_scale_pct,
            ) {
                let post_avail = fast_post.nodes.iter().filter(|n| n.state == BwNodeState::Available).count();
                let post_purch = fast_post.nodes.iter().filter(|n| n.state == BwNodeState::Purchased).count();
                if fast_post.nodes.len() != scan.nodes.len() || post_avail != avail_cnt || post_purch != purch_cnt {
                    center_changed = true;
                    initial_post = Some(fast_post);
                    break;
                }
            } else if !self.detector.center_present_at_hint(
                &check_frame,
                center_info,
                self.session.center_layout,
                cfg.ui_scale_pct,
            ) {
                center_changed = true;
                center_gone = true;
                break;
            } else if poll_i >= 2 {
                let (post, lay) = self.detector.scan_with_layout_hint_ex(
                    &check_frame,
                    &self.catalog,
                    &cfg.bw_role,
                    &cfg.bw_character,
                    self.session.center_hint,
                    self.session.center_layout,
                    cfg.ui_scale_pct,
                    false,
                );
                if lay.is_some() {
                    self.session.center_layout = lay;
                }
                if post.center.is_none() {
                    center_changed = true;
                    center_gone = true;
                    break;
                }
                let post_avail = post.nodes.iter().filter(|n| n.state == BwNodeState::Available).count();
                let post_purch = post.nodes.iter().filter(|n| n.state == BwNodeState::Purchased).count();
                if post.nodes.len() != scan.nodes.len() || post_avail != avail_cnt || post_purch != purch_cnt {
                    center_changed = true;
                    initial_post = Some(post);
                    break;
                }
            }
        }

        // Wait out Center Auto-Buy sweeps (including L49-50 sweeps & multi-node Entity chains) without
        // prematurely aborting when a freshly purchased node shrinks or invalidates the fast cache!
        if center_changed && !center_gone {
            let sweep_sig = |s: &BwScanSummary| -> (usize, usize, usize, u64) {
                let mut pa = 0usize;
                let mut pp = 0usize;
                let mut phash = 0u64;
                for n in s.nodes.iter().skip(1) {
                    match n.state {
                        BwNodeState::Available => pa += 1,
                        BwNodeState::Purchased => {
                            pp += 1;
                            let kx = (n.x / 12) as u64;
                            let ky = (n.y / 12) as u64;
                            phash ^= kx.wrapping_mul(0x9E37_79B9_7F4A_7C15)
                                ^ ky.wrapping_mul(0xBF58_476D_1CE4_E5B9);
                        }
                        _ => {}
                    }
                }
                (s.nodes.len(), pa, pp, phash)
            };
            let sweep_start = Instant::now();
            let mut last_progress = sweep_start;
            let mut sweep_scan = initial_post.unwrap_or_else(|| scan.clone());
            let mut last_sig = sweep_sig(&sweep_scan);
            while sweep_start.elapsed() < Duration::from_secs(7) {
                if self.sleep_stop(70) {
                    return PhaseFlow::BreakRun;
                }
                if !same_game_window(wr, dpi) {
                    break;
                }
                let sf = self.capture_vp_fresh(vp);
                if !sf.is_valid() {
                    continue;
                }
                if let Some(fast_post) = self.detector.refresh_cached_web_states(
                    &sf,
                    &sweep_scan,
                    self.session.center_layout,
                    cfg.ui_scale_pct,
                ) {
                    let sig = sweep_sig(&fast_post);
                    sweep_scan = fast_post;
                    if sig != last_sig {
                        last_sig = sig;
                        last_progress = Instant::now();
                    } else if last_progress.elapsed() >= Duration::from_millis(750) {
                        break;
                    }
                } else if !self.detector.center_present_at_hint(
                    &sf,
                    center_info,
                    self.session.center_layout,
                    cfg.ui_scale_pct,
                ) {
                    center_gone = true;
                    break;
                } else {
                    // Center is still on screen: rescan geometry-only to distinguish true sweep
                    // completion (`avail == 0`) from a shrunk-node / Entity cache miss mid-sweep!
                    let (re_scan, lay) = self.detector.scan_with_layout_hint_ex(
                        &sf,
                        &self.catalog,
                        &cfg.bw_role,
                        &cfg.bw_character,
                        self.session.center_hint,
                        self.session.center_layout,
                        cfg.ui_scale_pct,
                        false,
                    );
                    if lay.is_some() {
                        self.session.center_layout = lay;
                    }
                    let is_prestige = re_scan.nodes.first().map(|n| n.state) == Some(BwNodeState::Prestige);
                    let re_avail = re_scan.nodes.iter().filter(|n| n.state == BwNodeState::Available).count();
                    if re_scan.center.is_none() || is_prestige || re_avail == 0 {
                        center_gone = true;
                        break;
                    }
                    let sig = sweep_sig(&re_scan);
                    sweep_scan = re_scan;
                    if sig != last_sig {
                        last_sig = sig;
                        last_progress = Instant::now();
                    } else if last_progress.elapsed() >= Duration::from_millis(750) {
                        break;
                    }
                }
            }
        }

        self.session.record_center_autobuy_outcome(center_changed, center_gone);
        if !center_changed {
            self.set_status("Авто-покупка через центр недоступна на этом уровне — докачиваю по узлам...");
        } else if !center_gone && self.sleep_stop(25) {
            return PhaseFlow::BreakRun;
        }
        PhaseFlow::ContinueLoop
    }

    pub(super) fn run_loop(&mut self, cfg_provider: &Arc<dyn Fn() -> Config + Send + Sync>) {
        while !self.stop.load(Ordering::Relaxed) {
            let cfg = cfg_provider();
            self.session.on_character_changed(&cfg.char_key());

            if !is_dbd_foreground() {
                let _ = self.mouse.release();
                self.set_status("Пауза: окно Dead by Daylight не в фокусе");
                if self.sleep_stop(250) {
                    break;
                }
                continue;
            }

            let Some(wr) = find_dbd_window() else {
                self.set_status("Окно Dead by Daylight не найдено");
                if self.sleep_stop(400) {
                    break;
                }
                continue;
            };
            self.capturer.set_game_client(Some(wr));
            let vp = self.resolve_viewport(wr, &cfg);
            if self.last_vp.is_some_and(|prev| prev != vp) {
                self.session.center_hint = None;
                self.session.center_layout = None;
                self.session.level.invalidate_active_web(self.session.center_autobuy_permanently_unavailable);
            }
            self.last_vp = Some(vp);
            let dpi = wr.dpi();
            let rest = bloodweb_cursor_rest(vp.phys);

            // Clear any tooltip already open when started or resumed (6px DPI rounding tolerance!).
            if !near_cursor(PhysicalMouse::position(), rest, 6) {
                match self.park_cursor(wr, vp, dpi) {
                    ParkOutcome::Ok => {
                        if self.sleep_stop(45) {
                            break;
                        }
                    }
                    ParkOutcome::FocusLost => continue,
                    ParkOutcome::Stopped => break,
                }
            }

            let mut frame = self.capture_vp_fresh(vp);
            if !frame.is_valid() || frame.captured_at.elapsed() > Duration::from_millis(450) {
                self.session.watchdog.capture_stalls += 1;
                if self.session.watchdog.capture_stalls >= 24 {
                    self.set_status("Остановлено: захват окна игры не возвращает кадры");
                    break;
                }
                if self.sleep_stop(100) {
                    break;
                }
                continue;
            }
            self.session.watchdog.on_valid_frame();

            let (mut scan, scan_icons_matched) = self.scan_frame(&frame, &cfg);
            let mut avail_cnt = scan.nodes.iter().filter(|n| n.state == BwNodeState::Available).count();
            let mut purch_cnt = scan.nodes.iter().filter(|n| n.state == BwNodeState::Purchased).count();
            if let Ok(mut s) = self.status.lock() {
                s.last_detected_nodes = scan.nodes.len();
                s.last_available_nodes = avail_cnt;
            }

            let Some(center) = scan.center else {
                if self.handle_missing_center(wr, vp, dpi, &cfg, &frame) == PhaseFlow::BreakRun {
                    break;
                }
                continue;
            };

            self.session.miss_center_frames = 0;
            let is_prestige = scan.nodes.first().map(|n| n.state) == Some(BwNodeState::Prestige);
            self.session.watchdog.on_center_seen(is_prestige, avail_cnt);

            if is_prestige {
                if self.handle_prestige(wr, vp, dpi, &cfg, &scan, center) == PhaseFlow::BreakRun {
                    break;
                }
                continue;
            }

            if avail_cnt == 0 {
                self.session.level.cached_level = None;
                self.session.watchdog.no_avail_stalls += 1;
                let limit = self.session.no_avail_stall_limit();
                self.set_preview(vp, scan);
                self.set_status(if self.session.watchdog.no_avail_stalls >= limit {
                    "Остановлено: нет подтверждённых доступных узлов"
                } else {
                    "Жду подтверждённые доступные узлы"
                });
                if self.session.watchdog.no_avail_stalls >= limit || self.sleep_stop(220) {
                    break;
                }
                continue;
            }

            match self
                .session
                .on_normal_center_ready(center, purch_cnt, cfg.bw_stop_after_levels)
            {
                LevelTransition::StopGoalReached(webs) => {
                    self.sync_counters();
                    self.stop_with(format!("Готово! Пройдено уровней: {webs}"));
                    break;
                }
                LevelTransition::Continue => {
                    self.sync_counters();
                }
            }

            if !self.session.level.settled {
                if let Some(flow) = self.handle_settle_new_level(
                    vp,
                    &cfg,
                    &mut frame,
                    &mut scan,
                    scan_icons_matched,
                    &mut avail_cnt,
                    &mut purch_cnt,
                ) {
                    if flow == PhaseFlow::BreakRun {
                        break;
                    }
                    continue;
                }
            } else {
                if !scan_icons_matched {
                    BloodwebDetector::match_icons_on_scan(
                        &frame,
                        &mut scan,
                        self.session.center_layout,
                        &self.catalog,
                        &cfg.bw_role,
                        &cfg.bw_character,
                    );
                }
                self.session.level.settled = scan.nodes.len() > 1;
                if self.session.level.cached_level.is_none() && self.session.level.settled {
                    self.session.level.cached_level = Some(scan.clone());
                }
            }
            self.session.watchdog.on_level_ready();

            self.session.level.observe_priorities(&scan, &cfg);
            // Pick next target using weighted Dijkstra Priority Planner
            let allow_center = !self.session.level.center_autobuy_unavailable
                && !self.session.center_autobuy_permanently_unavailable;
            let mut decision = choose_next_node_ex(&scan, &cfg, &self.session.level.blacklisted, allow_center);

            // If all available nodes were blacklisted (NOT because priorities are gone!), clear blacklist and retry
            // instead of falling through to Center Auto-Buy or looping infinitely at 0 Bloodpoints!
            let all_avail_blacklisted = avail_cnt > 0
                && !self.session.level.blacklisted.is_empty()
                && scan
                    .nodes
                    .iter()
                    .filter(|n| n.state == BwNodeState::Available)
                    .all(|n| {
                        let tol = (n.radius as f32 * 0.38).round().max(10.0) as i32;
                        self.session
                            .level
                            .blacklisted
                            .iter()
                            .any(|&(bx, by)| (bx - n.x).abs() <= tol && (by - n.y).abs() <= tol)
                    });
            if decision.is_none() && all_avail_blacklisted {
                self.session.level.consecutive_failed_passes += 1;
                self.session.level.cached_level = None;
                if self.session.level.consecutive_failed_passes >= 2 {
                    self.stop_with(
                        "Остановлено: не удалось купить узел (закончились Bloodpoints или нет прав администратора)",
                    );
                    break;
                }
                self.session.level.blacklisted.clear();
                decision = choose_next_node_ex(&scan, &cfg, &self.session.level.blacklisted, false);
            }

            if let Some((node_id, route, reason)) = decision {
                if self.handle_buy_node(wr, vp, dpi, &cfg, &frame, &mut scan, node_id, route, reason, purch_cnt)
                    == PhaseFlow::BreakRun
                {
                    break;
                }
            } else if self.session.can_use_center_autobuy(&cfg, avail_cnt) {
                if self.handle_center_autobuy(wr, vp, dpi, &cfg, &mut scan, frame.present_seq, avail_cnt, purch_cnt)
                    == PhaseFlow::BreakRun
                {
                    break;
                }
            } else if self.sleep_stop(220) {
                break;
            }
        }
    }
}

