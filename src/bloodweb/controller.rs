use super::*;

#[derive(Debug, Clone)]
pub struct BloodwebStatus {
    pub running: bool,
    pub paused: bool,
    pub status_text: String,
    pub nodes_bought: u32,
    pub webs_completed: u32,
    pub last_detected_nodes: usize,
    pub last_available_nodes: usize,
    pub last_preview: Option<BloodwebPreview>,
}

impl Default for BloodwebStatus {
    fn default() -> Self {
        Self {
            running: false,
            paused: false,
            status_text: "Готов — откройте паутину крови в DBD".into(),
            nodes_bought: 0,
            webs_completed: 0,
            last_detected_nodes: 0,
            last_available_nodes: 0,
            last_preview: None,
        }
    }
}

/// Explicit top-level phase of the Auto Bloodweb finite state machine.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum BloodwebPhase {
    /// Waiting for a Bloodweb center (initial open, level-up fade, or returning to screen).
    WaitingForWeb,
    /// Fresh normal level detected; waiting for Ring 2/3 geometry & luma settle before matching icons.
    SettlingNewLevel,
    /// Active level settled & cached; buying priority nodes or executing Center Auto-Buy.
    BuyingNodes,
    /// Level 50 Prestige medallion detected; confirming & executing Prestige hold.
    PrestigePending,
    /// Prestige hold committed; dismissing P1-P9 reward modals & waiting for Level 1 web fade-in.
    PostPrestigeWait,
}

/// Per-level transient state that is ALWAYS cleared atomically on level, Prestige, or character changes
/// so stale counters (`center_confirm_misses`, `preferred_retry_node`, `blacklisted`, `cached_level`)
/// can never bleed into the next Bloodweb level.
#[derive(Debug, Default)]
pub(super) struct LevelContext {
    pub(super) cached_level: Option<BwScanSummary>,
    pub(super) blacklisted: HashSet<(i32, i32)>,
    pub(super) confirm_stall: u32,
    pub(super) preferred_retry_node: Option<(i32, i32)>,
    pub(super) consecutive_failed_passes: u32,
    pub(super) center_confirm_misses: u32,
    pub(super) center_autobuy_unavailable: bool,
    pub(super) settled: bool,
    pub(super) had_purchases: bool,
    pub(super) pending_final_purchase: bool,
}

impl LevelContext {
    pub(super) fn reset_for_new_level(&mut self, center_permanently_unavailable: bool) {
        self.cached_level = None;
        self.blacklisted.clear();
        self.confirm_stall = 0;
        self.preferred_retry_node = None;
        self.consecutive_failed_passes = 0;
        self.center_confirm_misses = 0;
        self.center_autobuy_unavailable = center_permanently_unavailable;
        self.settled = false;
        self.had_purchases = false;
        self.pending_final_purchase = false;
    }

    /// Clears transient miss/retry state when leaving an active web (e.g. >=2 missing center frames)
    /// while preserving `had_purchases` / `pending_final_purchase` until the fresh web confirms level-up!
    pub(super) fn invalidate_active_web(&mut self, center_permanently_unavailable: bool) {
        self.cached_level = None;
        self.blacklisted.clear();
        self.confirm_stall = 0;
        self.preferred_retry_node = None;
        self.consecutive_failed_passes = 0;
        self.center_confirm_misses = 0;
        self.center_autobuy_unavailable = center_permanently_unavailable;
        self.settled = false;
    }

    pub(super) fn record_confirmed_purchase(&mut self) {
        self.had_purchases = true;
        self.pending_final_purchase = false;
        self.blacklisted.clear();
        self.consecutive_failed_passes = 0;
        self.preferred_retry_node = None;
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum LevelTransition {
    Continue,
    StopGoalReached(u32),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum ClickErrorAction {
    Retry,
    StatusAndRetry(String),
    Stop(String),
}

/// Pure, unit-testable state machine owning all Auto Bloodweb session & level state.
#[derive(Debug)]
pub(super) struct ControllerSession {
    pub(super) phase: BloodwebPhase,
    pub(super) level: LevelContext,
    pub(super) watchdog: BwLoopWatchdog,
    pub(super) last_char_key: String,
    pub(super) center_hint: Option<(i32, i32, i32)>,
    pub(super) center_layout: Option<WebLayout>,
    pub(super) prestige_retries: u32,
    pub(super) prestige_clicked_at: Option<Instant>,
    pub(super) last_reward_ocr_at: Instant,
    pub(super) miss_center_frames: u32,
    pub(super) consecutive_input_errors: u32,
    pub(super) center_autobuy_permanently_unavailable: bool,
    pub(super) center_unavail_levels: u32,
    pub(super) nodes_bought: u32,
    pub(super) webs_completed: u32,
}

impl ControllerSession {
    pub(super) fn new(now: Instant) -> Self {
        Self {
            phase: BloodwebPhase::WaitingForWeb,
            level: LevelContext::default(),
            watchdog: BwLoopWatchdog::default(),
            last_char_key: String::new(),
            center_hint: None,
            center_layout: None,
            prestige_retries: 0,
            prestige_clicked_at: None,
            last_reward_ocr_at: now - Duration::from_secs(5),
            miss_center_frames: 0,
            consecutive_input_errors: 0,
            center_autobuy_permanently_unavailable: false,
            center_unavail_levels: 0,
            nodes_bought: 0,
            webs_completed: 0,
        }
    }

    pub(super) fn on_character_changed(&mut self, char_key: &str) -> bool {
        if self.last_char_key == char_key {
            return false;
        }
        self.last_char_key = char_key.to_string();
        self.phase = BloodwebPhase::WaitingForWeb;
        self.center_hint = None;
        self.center_layout = None;
        self.prestige_retries = 0;
        self.prestige_clicked_at = None;
        self.miss_center_frames = 0;
        self.center_autobuy_permanently_unavailable = false;
        self.center_unavail_levels = 0;
        self.level.reset_for_new_level(false);
        self.watchdog.reset_all();
        true
    }

    #[inline]
    pub(super) fn can_use_fast_cache(&self) -> bool {
        self.level.settled
            && self.level.preferred_retry_node.is_none()
            && self.level.consecutive_failed_passes == 0
    }

    #[inline]
    pub(super) fn can_use_center_autobuy(&self, cfg: &Config, avail_cnt: usize) -> bool {
        avail_cnt > 0
            && cfg.bw_use_center_node
            && !self.level.center_autobuy_unavailable
            && !self.center_autobuy_permanently_unavailable
            && cfg.bw_priority_mode != 2
    }

    #[inline]
    pub(super) fn is_post_prestige(&self) -> bool {
        self.phase == BloodwebPhase::PostPrestigeWait
    }

    #[inline]
    pub(super) fn no_avail_stall_limit(&self) -> u32 {
        if self.is_post_prestige() { 40 } else { 28 }
    }

    /// Processes a detected normal (non-Prestige) Bloodweb center with `avail_cnt > 0`.
    pub(super) fn on_normal_center_ready(
        &mut self,
        center: (i32, i32, i32),
        purch_cnt: usize,
        stop_after_levels: i32,
    ) -> LevelTransition {
        self.center_hint = Some(center);
        self.prestige_retries = 0;
        if self.phase == BloodwebPhase::PostPrestigeWait {
            self.center_autobuy_permanently_unavailable = false;
            self.center_unavail_levels = 0;
            self.level.reset_for_new_level(false);
            self.webs_completed += 1;
            self.phase = BloodwebPhase::SettlingNewLevel;
            if stop_after_levels > 0 && self.webs_completed >= stop_after_levels as u32 {
                return LevelTransition::StopGoalReached(self.webs_completed);
            }
        } else if (self.level.had_purchases || self.level.pending_final_purchase) && purch_cnt == 0 {
            // Fast level-up transition where the new web center appeared without >=2 missing frames!
            self.nodes_bought += u32::from(self.level.pending_final_purchase);
            self.webs_completed += 1;
            self.level
                .reset_for_new_level(self.center_autobuy_permanently_unavailable);
            self.phase = BloodwebPhase::SettlingNewLevel;
            if stop_after_levels > 0 && self.webs_completed >= stop_after_levels as u32 {
                return LevelTransition::StopGoalReached(self.webs_completed);
            }
        }
        self.level.pending_final_purchase = false;
        if purch_cnt > 0 {
            self.level.had_purchases = true;
        }
        self.phase = if self.level.settled {
            BloodwebPhase::BuyingNodes
        } else {
            BloodwebPhase::SettlingNewLevel
        };
        LevelTransition::Continue
    }

    pub(super) fn on_prestige_committed(&mut self, now: Instant) {
        self.prestige_retries += 1;
        self.phase = BloodwebPhase::PostPrestigeWait;
        self.prestige_clicked_at = Some(now);
        self.center_autobuy_permanently_unavailable = false;
        self.center_unavail_levels = 0;
        self.level.reset_for_new_level(false);
        self.watchdog.on_prestige_clicked(now);
    }

    pub(super) fn on_reward_ok_clicked(&mut self, now: Instant) {
        // Keep `PostPrestigeWait` active until a normal Level 1 web center actually appears so
        // multi-modal P1-P9 rewards and fade-in clicks all clear cleanly!
        self.phase = BloodwebPhase::PostPrestigeWait;
        self.prestige_clicked_at = Some(now);
        self.prestige_retries = 0;
        self.watchdog.on_reward_ok_clicked(now);
    }

    pub(super) fn should_probe_reward_modal(&self, auto_prestige: bool, now: Instant) -> bool {
        auto_prestige
            && now.saturating_duration_since(self.last_reward_ocr_at) >= Duration::from_millis(220)
            && (self.phase == BloodwebPhase::PostPrestigeWait
                || (self.miss_center_frames >= 6 && self.miss_center_frames % 4 == 2))
    }

    pub(super) fn allow_titleless_reward_ok(&self, now: Instant) -> bool {
        self.phase == BloodwebPhase::PostPrestigeWait
            && self
                .prestige_clicked_at
                .is_some_and(|t| now.saturating_duration_since(t) <= Duration::from_secs(22))
    }

    /// Handles a frame where no Bloodweb center was detected. Returns `true` if the stall watchdog expired.
    pub(super) fn on_missing_center(&mut self, now: Instant) -> bool {
        self.level.cached_level = None;
        self.miss_center_frames += 1;
        // A missing center can also mean the player left the screen. Reset active-web transient flags
        // after >=2 missing frames, but count the completed level only once a fresh web is recognized.
        if self.level.settled && self.miss_center_frames >= 2 {
            self.level
                .invalidate_active_web(self.center_autobuy_permanently_unavailable);
        }
        if self.phase != BloodwebPhase::PostPrestigeWait {
            self.phase = BloodwebPhase::WaitingForWeb;
        }
        self.watchdog.note_missing_center(now);
        self.watchdog.missing_center_exceeded(now)
    }

    pub(super) fn record_center_autobuy_outcome(&mut self, changed: bool, center_gone: bool) {
        self.level.cached_level = None;
        if !changed {
            // Center click had zero effect -> Center Auto-Buy not unlocked on this level/prestige yet!
            self.level.center_autobuy_unavailable = true;
            self.center_unavail_levels = self.center_unavail_levels.saturating_add(1);
            if self.center_unavail_levels >= 2 {
                // Prestige 0 character: stop wasting 2s per level until character switches or Prestige completes!
                self.center_autobuy_permanently_unavailable = true;
            }
        } else {
            self.center_unavail_levels = 0;
            self.level.record_confirmed_purchase();
            if center_gone {
                self.level.settled = false;
                self.phase = BloodwebPhase::WaitingForWeb;
            }
        }
    }

    pub(super) fn record_click_error(&mut self, err: &str) -> ClickErrorAction {
        if err == "user moved mouse" {
            return ClickErrorAction::Stop("Остановлено: обнаружено движение мыши пользователя".into());
        }
        if err == "cancelled" {
            return ClickErrorAction::Retry;
        }
        self.consecutive_input_errors += 1;
        let msg = format!("Ошибка клика: {err}");
        if self.consecutive_input_errors >= 4 {
            ClickErrorAction::Stop(msg)
        } else {
            ClickErrorAction::StatusAndRetry(msg)
        }
    }

    #[inline]
    pub(super) fn reset_input_errors(&mut self) {
        self.consecutive_input_errors = 0;
    }
}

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
pub(super) fn should_abort_purchase_wait(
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

struct BwWorkerCtx {
    stop: Arc<AtomicBool>,
    status: Arc<Mutex<BloodwebStatus>>,
    catalog: Arc<IconCatalog>,
    detector: Arc<BloodwebDetector>,
    capturer: ScreenCapturer,
    mouse: PhysicalMouse,
    win_ocr: Option<WinOcr>,
    session: ControllerSession,
}

impl BwWorkerCtx {
    fn sleep_stop(&self, ms: u64) -> bool {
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

    fn set_status(&self, text: impl Into<String>) {
        if let Ok(mut s) = self.status.lock() {
            s.status_text = text.into();
        }
    }

    fn stop_with(&self, text: impl Into<String>) {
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

    fn set_preview(&self, wr: WindowRect, scan: BwScanSummary) {
        if let Ok(mut s) = self.status.lock() {
            s.last_preview = Some(Arc::new((wr.x, wr.y, wr.width, wr.height, scan)));
        }
    }

    fn clear_preview(&self) {
        if let Ok(mut s) = self.status.lock() {
            s.last_preview = None;
        }
    }

    fn park_cursor(&mut self, wr: WindowRect, dpi: u32) -> ParkOutcome {
        if self.stop.load(Ordering::Relaxed) {
            return ParkOutcome::Stopped;
        }
        if !same_game_window(wr, dpi) {
            let _ = self.mouse.release();
            return ParkOutcome::FocusLost;
        }
        let rest = bloodweb_cursor_rest(wr);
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
        wr: WindowRect,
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

        for wait_ms in [50u64, 55, 70, 90] {
            if self.sleep_stop(wait_ms) {
                return Some(PhaseFlow::BreakRun);
            }
            let sf = self.capturer.capture_rect_fresh(wr.x, wr.y, wr.width, wr.height);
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
        dpi: u32,
        cfg: &Config,
        frame: &Frame,
        scan: &BwScanSummary,
        c: (i32, i32, i32),
    ) -> PhaseFlow {
        self.session.phase = BloodwebPhase::PrestigePending;
        self.session.level.cached_level = None;
        if !cfg.bw_auto_prestige {
            self.stop_with("Достигнут Престиж (ур. 50) — включите Авто-Престиж для продолжения");
            return PhaseFlow::BreakRun;
        }
        if self.session.prestige_retries >= 3 {
            self.stop_with("Остановлено: недостаточно Bloodpoints для Престижа (нужно 20 000 BP)");
            return PhaseFlow::BreakRun;
        }
        let fresh = self.capturer.capture_rect_fresh(wr.x, wr.y, wr.width, wr.height);
        let confirmed = fresh.is_valid()
            && fresh.captured_at.elapsed() <= Duration::from_millis(450)
            && self.detector.confirm_prestige_normalized(&fresh, c);
        if !confirmed || fresh.captured_at.elapsed() > Duration::from_millis(1200) {
            self.session.watchdog.prestige_confirm_stalls += 1;
            if self.session.watchdog.prestige_confirm_stalls >= 24 {
                self.stop_with("Остановлено: не удалось подтвердить медальон Престижа");
                return PhaseFlow::BreakRun;
            }
            return if self.sleep_stop(180) {
                PhaseFlow::BreakRun
            } else {
                PhaseFlow::ContinueLoop
            };
        }
        self.session.watchdog.prestige_confirm_stalls = 0;
        self.session.nodes_bought += u32::from(self.session.level.pending_final_purchase);
        self.session.level.pending_final_purchase = false;
        self.sync_counters();
        self.set_preview(wr, scan.clone());
        self.set_status(format!(
            "Повышаю Престиж (ур. 50, попытка {})...",
            self.session.prestige_retries + 1
        ));

        let sx = frame.origin_x + c.0;
        let sy = frame.origin_y + c.1;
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
        let p_rx = (sx - p_half).max(wr.x);
        let p_ry = (sy - p_half).max(wr.y);
        let p_rw = ((sx + p_half).min(wr.x + wr.width) - p_rx).max(1);
        let p_rh = ((sy + p_half).min(wr.y + wr.height) - p_ry).max(1);
        let p_lcx = sx - p_rx;
        let p_lcy = sy - p_ry;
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
                let pf = capturer.capture_roi_nonblocking(p_rx, p_ry, p_rw, p_rh, None);
                if !pf.is_valid() || (pf.present_seq != 0 && pf.present_seq == last_prestige_seq) {
                    return false;
                }
                last_prestige_seq = pf.present_seq;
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
                let gview = frame.clone().into_game_view();
                let gcx = gview.origin_x + (gview.width as i32) / 2;
                let gcy = gview.origin_y + (gview.height as i32) / 2;
                let recentered_to_viewport = PhysicalMouse::position().is_some_and(|(mx, my)| {
                    ((mx - vcx).abs() <= 20 && (my - vcy).abs() <= 20)
                        || ((mx - gcx).abs() <= 20 && (my - gcy).abs() <= 20)
                });
                if recentered_to_viewport && hold_started.elapsed() >= Duration::from_millis(650) {
                    for _ in 0..4 {
                        let pf = self.capturer.capture_rect_fresh(wr.x, wr.y, wr.width, wr.height);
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
            match self.park_cursor(wr, dpi) {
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
            let pf = self.capturer.capture_rect_fresh(wr.x, wr.y, wr.width, wr.height);
            if pf.is_valid() && !self.detector.confirm_prestige_normalized(&pf, c) {
                break;
            }
        }
        PhaseFlow::ContinueLoop
    }

    /// Handles frames with no Bloodweb center: dismisses Prestige reward modal OK buttons (with OCR
    /// throttling + multi-modal persistence) and enforces phase-scoped missing-center stall limits.
    fn handle_missing_center(&mut self, wr: WindowRect, dpi: u32, cfg: &Config, frame: &Frame) -> PhaseFlow {
        self.clear_preview();
        let now = Instant::now();
        let exceeded = self.session.on_missing_center(now);

        if self.session.should_probe_reward_modal(cfg.bw_auto_prestige, now) {
            self.session.last_reward_ocr_at = now;
            let ocr = self.win_ocr.get_or_insert_with(WinOcr::new);
            let fresh = if frame.is_valid() && frame.captured_at.elapsed() <= Duration::from_millis(350) {
                frame.clone()
            } else {
                self.capturer.capture_rect_fresh(wr.x, wr.y, wr.width, wr.height)
            };
            let allow_titleless_ok = self.session.allow_titleless_reward_ok(now);
            if let Some((ok_x, ok_y)) = (fresh.is_valid()
                && fresh.captured_at.elapsed() <= Duration::from_millis(450))
                .then(|| BloodwebDetector::find_reward_ok_button_ex(&fresh, ocr, allow_titleless_ok))
                .flatten()
                .filter(|_| fresh.captured_at.elapsed() <= Duration::from_millis(3500))
            {
                self.set_status("Нажимаю OK на окне награды Престижа...");
                if let Err(e) = self.mouse.hold_click(
                    fresh.origin_x + ok_x,
                    fresh.origin_y + ok_y,
                    135,
                    &self.stop,
                    || same_game_window(wr, dpi),
                ) {
                    return self.handle_click_err(&e, 240);
                }
                self.session.reset_input_errors();
                match self.park_cursor(wr, dpi) {
                    ParkOutcome::Ok => {}
                    ParkOutcome::FocusLost => return PhaseFlow::ContinueLoop,
                    ParkOutcome::Stopped => return PhaseFlow::BreakRun,
                }
                self.session.on_reward_ok_clicked(Instant::now());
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
    fn handle_buy_node(
        &mut self,
        wr: WindowRect,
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
        self.set_preview(wr, scan.clone());

        let (tx, ty, tr) = {
            let target = &scan.nodes[node_id];
            (target.x, target.y, target.radius)
        };
        let sx = frame.origin_x + tx;
        let sy = frame.origin_y + ty;
        let half = (tr * 2).max(24);
        let left = (tx - half).max(0);
        let top = (ty - half).max(0);
        let roi_w = ((tx + half).min(frame.width as i32) - left).max(1);
        let roi_h = ((ty + half).min(frame.height as i32) - top).max(1);
        let roi_x = frame.origin_x + left;
        let roi_y = frame.origin_y + top;
        let local_tx = tx - left;
        let local_ty = ty - top;

        // Pre-click freshness check: skip redundant GPU readback if `frame` itself is <= 150 ms old.
        let confirmed_available = if frame.captured_at.elapsed() <= Duration::from_millis(150) {
            true
        } else {
            let sample = self
                .capturer
                .capture_roi_fresh(roi_x, roi_y, roi_w, roi_h, Some(frame.captured_at));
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

        let retry_tol = (14.0 * (wr.height as f32 / 1080.0)).round().max(14.0) as i32;
        let is_retry = self
            .session
            .level
            .preferred_retry_node
            .is_some_and(|(rx, ry)| (rx - tx).abs() <= retry_tol && (ry - ty).abs() <= retry_tol);
        let hold_max = if is_retry { cfg.bw_hold_ms + 160 } else { cfg.bw_hold_ms };
        let hold_min = if is_retry {
            hold_max
        } else {
            (hold_max * 62 / 100).max(185).min(hold_max)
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
                let probe = capturer.capture_roi_nonblocking(roi_x, roi_y, roi_w, roi_h, None);
                if !probe.is_valid() || (probe.present_seq != 0 && probe.present_seq == last_probe_seq) {
                    return false;
                }
                last_probe_seq = probe.present_seq;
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
        match self.park_cursor(wr, dpi) {
            ParkOutcome::Ok => {}
            ParkOutcome::FocusLost => return PhaseFlow::ContinueLoop,
            ParkOutcome::Stopped => return PhaseFlow::BreakRun,
        }

        // Fast subregion ROI purchase confirmation (22-65ms on normal frames, early-exits ONLY when
        // the Bloodweb center itself also vanishes on a level-up — never during mid-level purchase flash VFX!).
        let center_roi_box = scan.center.map(|(cx, cy, cr)| {
            let csx = frame.origin_x + cx;
            let csy = frame.origin_y + cy;
            let chalf = (cr as f32 * 1.85).round().max(64.0) as i32;
            let c_rx = (csx - chalf).max(wr.x);
            let c_ry = (csy - chalf).max(wr.y);
            let c_rw = ((csx + chalf).min(wr.x + wr.width) - c_rx).max(1);
            let c_rh = ((csy + chalf).min(wr.y + wr.height) - c_ry).max(1);
            let gv = frame.clone().into_game_view();
            (c_rx, c_ry, c_rw, c_rh, cr, gv.width.max(1), gv.height.max(1))
        });
        let mut confirmed = false;
        let mut any_valid_roi = false;
        let mut web_vanished_streak = 0u8;
        let delays: &[u64] = if early_confirmed {
            &[22, 42, 70, 110, 180]
        } else {
            &[25, 45, 70, 105, 150, 210]
        };
        for (probe_i, &delay) in delays.iter().enumerate() {
            if self.sleep_stop(delay) {
                return PhaseFlow::BreakRun;
            }
            if !same_game_window(wr, dpi) {
                return PhaseFlow::ContinueLoop;
            }
            let mut after_roi = self
                .capturer
                .capture_roi_fresh(roi_x, roi_y, roi_w, roi_h, Some(click_done_at));
            if !after_roi.is_valid()
                && !any_valid_roi
                && ((early_confirmed && probe_i >= 1) || probe_i + 1 == delays.len())
            {
                after_roi = self.capturer.read_last_shadow_roi(roi_x, roi_y, roi_w, roi_h);
            }
            if after_roi.is_valid() {
                any_valid_roi = true;
                if BloodwebDetector::purchase_confirmed_roi(&after_roi, local_tx, local_ty, tr) {
                    confirmed = true;
                    break;
                }
                let (red, gold) = BloodwebDetector::ring_fractions(&after_roi, local_tx, local_ty, tr);
                let st = node_ring_state(red, gold);
                let center_visible = if st != BwNodeState::Available && probe_i >= 1 {
                    center_roi_box.and_then(|(c_rx, c_ry, c_rw, c_rh, cr, vw, vh)| {
                        let c_roi = self.capturer.read_last_shadow_roi(c_rx, c_ry, c_rw, c_rh);
                        c_roi.is_valid().then(|| {
                            self.detector.center_present_in_roi(
                                &c_roi,
                                cr,
                                vw,
                                vh,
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
            let after_frame = self.capturer.capture_rect_fresh(wr.x, wr.y, wr.width, wr.height);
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

    /// Executes verified Center Auto-Buy: double-checks priorities on a fresh scan, holds the center
    /// reactively, tracks L49-50 sweep progress up to 6s, and auto-detects P0 locked Center Auto-Buy.
    fn handle_center_autobuy(
        &mut self,
        wr: WindowRect,
        dpi: u32,
        cfg: &Config,
        frame: &Frame,
        scan: &mut BwScanSummary,
        avail_cnt: usize,
        purch_cnt: usize,
    ) -> PhaseFlow {
        let Some(center_info) = scan.center else {
            return PhaseFlow::ContinueLoop;
        };
        let (cx, cy, cr) = center_info;
        let rest = bloodweb_cursor_rest(wr);

        let has_priorities =
            !cfg.current_priorities().is_empty() || cfg.bw_prefer_events || cfg.bw_prefer_any_perk;
        if has_priorities {
            if self.sleep_stop(25) {
                return PhaseFlow::BreakRun;
            }
            if !near_cursor(PhysicalMouse::position(), rest, 6) || !same_game_window(wr, dpi) {
                return PhaseFlow::ContinueLoop;
            }
            let confirm_frame = self.capturer.capture_rect_fresh(wr.x, wr.y, wr.width, wr.height);
            let (confirm_scan, lay) = self.detector.scan_with_layout_hint(
                &confirm_frame,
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
            if !center_autobuy_safe_match(scan, &confirm_scan, cfg)
                || !confirm_scan.nodes.iter().any(|n| n.state == BwNodeState::Available)
                || choose_next_node_ex(&confirm_scan, cfg, &self.session.level.blacklisted, true).is_some()
            {
                self.session.level.cached_level = None;
                self.session.level.center_confirm_misses += 1;
                if self.session.level.center_confirm_misses >= 24 {
                    self.set_status("Остановлено: повторная проверка паутины не прошла");
                    return PhaseFlow::BreakRun;
                }
                return PhaseFlow::ContinueLoop;
            }
        }
        self.session.level.center_confirm_misses = 0;

        scan.chosen_id = Some(0);
        scan.route = vec![0];
        scan.reason = "Центр: Авто-добор паутины".into();
        self.set_preview(wr, scan.clone());
        self.set_status("Нажимаю центр (Авто-покупка остатка паутины)...");

        let sx = frame.origin_x + cx;
        let sy = frame.origin_y + cy;
        let hold_max = cfg.bw_hold_ms.clamp(240, 420);
        let center_hold_started = Instant::now();
        let mut last_center_probe = center_hold_started;
        let c_half = (cr as f32 * 1.85).round().max(64.0) as i32;
        let c_rx = (sx - c_half).max(wr.x);
        let c_ry = (sy - c_half).max(wr.y);
        let c_rw = ((sx + c_half).min(wr.x + wr.width) - c_rx).max(1);
        let c_rh = ((sy + c_half).min(wr.y + wr.height) - c_ry).max(1);
        let game_view = frame.clone().into_game_view();
        let (view_w, view_h) = (game_view.width.max(1), game_view.height.max(1));
        let layout_snap = self.session.center_layout;
        let ui_scale = cfg.ui_scale_pct;
        let capturer = &mut self.capturer;
        let detector = &self.detector;
        let click_res = self.mouse.hold_click_reactive(
            sx,
            sy,
            140,
            hold_max,
            &self.stop,
            || same_game_window(wr, dpi),
            || {
                if last_center_probe.elapsed() < Duration::from_millis(35) {
                    return false;
                }
                last_center_probe = Instant::now();
                let pf = capturer.capture_roi_nonblocking(c_rx, c_ry, c_rw, c_rh, Some(center_hold_started));
                pf.is_valid()
                    && !detector.center_present_in_roi(&pf, cr, view_w, view_h, layout_snap, ui_scale)
            },
        );
        if let Err(e) = click_res {
            return self.handle_click_err(&e, 160);
        }
        self.session.reset_input_errors();

        match self.park_cursor(wr, dpi) {
            ParkOutcome::Ok => {}
            ParkOutcome::FocusLost => return PhaseFlow::ContinueLoop,
            ParkOutcome::Stopped => return PhaseFlow::BreakRun,
        }

        // Reactive Center Auto-Buy confirmation: exits in ~100ms on fast level-ups while
        // still tolerating up to 1.1s+ server lag!
        let mut center_changed = false;
        let mut center_gone = false;
        for (poll_i, wait_ms) in [100u64, 90, 110, 140, 180, 220, 260].into_iter().enumerate() {
            if self.sleep_stop(wait_ms) {
                return PhaseFlow::BreakRun;
            }
            let check_frame = self.capturer.capture_rect_fresh(wr.x, wr.y, wr.width, wr.height);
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
                    break;
                }
            }
        }

        // Wait out large L49-50 Center Auto-Buy sweeps (2.5-4.5s) with lightweight cached checks.
        if center_changed && !center_gone {
            let sweep_start = Instant::now();
            let mut last_progress = sweep_start;
            let mut sweep_scan = scan.clone();
            let mut last_sig = (sweep_scan.nodes.len(), avail_cnt, purch_cnt);
            while sweep_start.elapsed() < Duration::from_secs(6) {
                if self.sleep_stop(100) {
                    return PhaseFlow::BreakRun;
                }
                if !same_game_window(wr, dpi) {
                    break;
                }
                let sf = self.capturer.capture_rect_fresh(wr.x, wr.y, wr.width, wr.height);
                if !sf.is_valid() {
                    continue;
                }
                if let Some(fast_post) = self.detector.refresh_cached_web_states(
                    &sf,
                    &sweep_scan,
                    self.session.center_layout,
                    cfg.ui_scale_pct,
                ) {
                    let pa = fast_post.nodes.iter().filter(|n| n.state == BwNodeState::Available).count();
                    let pp = fast_post.nodes.iter().filter(|n| n.state == BwNodeState::Purchased).count();
                    let sig = (fast_post.nodes.len(), pa, pp);
                    sweep_scan = fast_post;
                    if sig != last_sig {
                        last_sig = sig;
                        last_progress = Instant::now();
                    } else if last_progress.elapsed() >= Duration::from_millis(750) {
                        break;
                    }
                } else {
                    center_gone = true;
                    break;
                }
            }
        }

        self.session.record_center_autobuy_outcome(center_changed, center_gone);
        if !center_changed {
            self.set_status("Авто-покупка через центр недоступна на этом уровне — докачиваю по узлам...");
        } else if !center_gone && self.sleep_stop(45) {
            return PhaseFlow::BreakRun;
        }
        PhaseFlow::ContinueLoop
    }

    fn run_loop(&mut self, cfg_provider: &Arc<dyn Fn() -> Config + Send + Sync>) {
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
            let dpi = wr.dpi();
            let rest = bloodweb_cursor_rest(wr);

            // Clear any tooltip already open when started or resumed (6px DPI rounding tolerance!).
            if !near_cursor(PhysicalMouse::position(), rest, 6) {
                match self.park_cursor(wr, dpi) {
                    ParkOutcome::Ok => {
                        if self.sleep_stop(60) {
                            break;
                        }
                    }
                    ParkOutcome::FocusLost => continue,
                    ParkOutcome::Stopped => break,
                }
            }

            let mut frame = self.capturer.capture_rect_fresh(wr.x, wr.y, wr.width, wr.height);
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
                if self.handle_missing_center(wr, dpi, &cfg, &frame) == PhaseFlow::BreakRun {
                    break;
                }
                continue;
            };

            self.session.miss_center_frames = 0;
            let is_prestige = scan.nodes.first().map(|n| n.state) == Some(BwNodeState::Prestige);
            self.session.watchdog.on_center_seen(is_prestige, avail_cnt);

            if is_prestige {
                if self.handle_prestige(wr, dpi, &cfg, &frame, &scan, center) == PhaseFlow::BreakRun {
                    break;
                }
                continue;
            }

            if avail_cnt == 0 {
                self.session.level.cached_level = None;
                self.session.watchdog.no_avail_stalls += 1;
                let limit = self.session.no_avail_stall_limit();
                self.set_preview(wr, scan);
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
                    wr,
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
                if self.handle_buy_node(wr, dpi, &cfg, &frame, &mut scan, node_id, route, reason, purch_cnt)
                    == PhaseFlow::BreakRun
                {
                    break;
                }
            } else if self.session.can_use_center_autobuy(&cfg, avail_cnt) {
                if self.handle_center_autobuy(wr, dpi, &cfg, &frame, &mut scan, avail_cnt, purch_cnt)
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

pub struct BloodwebController {
    pub(super) closing: bool,
    pub(super) stop_flag: Arc<AtomicBool>,
    pub status: Arc<Mutex<BloodwebStatus>>,
    pub(super) worker: Option<std::thread::JoinHandle<()>>,
}

impl BloodwebController {
    pub fn new() -> Self {
        Self {
            closing: false,
            stop_flag: Arc::new(AtomicBool::new(false)),
            status: Arc::new(Mutex::new(BloodwebStatus::default())),
            worker: None,
        }
    }

    pub fn is_running(&self) -> bool {
        self.status.lock().map(|s| s.running).unwrap_or(false)
    }

    pub fn stop(&mut self, reason: &str) {
        self.stop_flag.store(true, Ordering::SeqCst);
        if let Ok(mut s) = self.status.lock() {
            s.running = false;
            s.paused = false;
            s.status_text = reason.to_string();
        }
    }

    pub fn shutdown(&mut self) {
        self.closing = true;
        self.stop("Завершение работы");
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
    }

    pub fn start(
        &mut self,
        cfg_provider: Arc<dyn Fn() -> Config + Send + Sync>,
        catalog: Arc<IconCatalog>,
        detector: Arc<BloodwebDetector>,
    ) {
        if self.closing || self.is_running() {
            return;
        }
        // Each run owns its cancellation flag and status while the previous run winds down.
        let previous = self.worker.take();
        self.stop_flag = Arc::new(AtomicBool::new(false));
        self.status = Arc::new(Mutex::new(BloodwebStatus::default()));
        let stop = self.stop_flag.clone();
        let status = self.status.clone();

        if let Ok(mut s) = status.lock() {
            s.running = true;
            s.paused = false;
            s.nodes_bought = 0;
            s.webs_completed = 0;
            s.status_text = "Запуск Авто Бладвеба...".into();
        }

        self.worker = Some(std::thread::spawn(move || {
            // Scoped 1ms Windows multimedia timer precision so sleep chunks aren't inflated by 15.6ms!
            #[link(name = "winmm")]
            extern "system" {
                fn timeBeginPeriod(u_period: u32) -> u32;
                fn timeEndPeriod(u_period: u32) -> u32;
            }
            struct HighResTimerGuard(bool);
            impl Drop for HighResTimerGuard {
                fn drop(&mut self) {
                    if self.0 {
                        unsafe {
                            let _ = timeEndPeriod(1);
                        }
                    }
                }
            }
            let _hi_res_timer = HighResTimerGuard(unsafe { timeBeginPeriod(1) == 0 });

            if let Some(previous) = previous {
                let _ = previous.join();
            }
            if stop.load(Ordering::Acquire) {
                return;
            }

            let already_focused = is_dbd_foreground();
            if !already_focused {
                let _ = focus_dbd_window();
            }
            let init_cfg = cfg_provider();
            let startup_ms = if already_focused { 80u64 } else { 220u64 };
            let startup_deadline = Instant::now() + Duration::from_millis(startup_ms);

            let mut ctx = BwWorkerCtx {
                stop: stop.clone(),
                status: status.clone(),
                catalog,
                detector,
                capturer: ScreenCapturer::new(),
                mouse: PhysicalMouse::new(),
                win_ocr: None,
                session: ControllerSession::new(Instant::now()),
            };
            ctx.set_status("Готовлю скан паутины (F9 = СТОП)...");

            // Warm icon catalog features during the tiny focus-settle window so scan #1 has zero cold-load stall!
            let _ = ctx
                .catalog
                .prepare_features(&init_cfg.bw_role, &init_cfg.bw_character);
            if let Some(rem) = startup_deadline.checked_duration_since(Instant::now()) {
                if !rem.is_zero() && ctx.sleep_stop(rem.as_millis() as u64) {
                    ctx.stop_with("Остановлено");
                    return;
                }
            }
            if ctx.stop.load(Ordering::Relaxed) {
                ctx.stop_with("Остановлено");
                return;
            }

            ctx.run_loop(&cfg_provider);

            let _ = ctx.mouse.release();
            if let Ok(mut s) = status.lock() {
                s.running = false;
            }
        }));
    }
}
