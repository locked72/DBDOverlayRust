use super::super::*;

/// Explicit top-level phase of the Auto Bloodweb finite state machine.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(in crate::bloodweb) enum BloodwebPhase {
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
pub(in crate::bloodweb) struct LevelContext {
    pub(in crate::bloodweb) cached_level: Option<BwScanSummary>,
    pub(in crate::bloodweb) blacklisted: HashSet<(i32, i32)>,
    pub(in crate::bloodweb) confirm_stall: u32,
    pending_priorities: Vec<(i32, i32)>,
    pub(in crate::bloodweb) preferred_retry_node: Option<(i32, i32)>,
    pub(in crate::bloodweb) consecutive_failed_passes: u32,
    pub(in crate::bloodweb) center_confirm_misses: u32,
    pub(in crate::bloodweb) center_autobuy_unavailable: bool,
    pub(in crate::bloodweb) settled: bool,
    pub(in crate::bloodweb) had_purchases: bool,
    pub(in crate::bloodweb) pending_final_purchase: bool,
}

impl LevelContext {
    pub(in crate::bloodweb) fn reset_for_new_level(&mut self, center_permanently_unavailable: bool) {
        self.cached_level = None;
        self.blacklisted.clear();
        self.pending_priorities.clear();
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
    pub(in crate::bloodweb) fn invalidate_active_web(&mut self, center_permanently_unavailable: bool) {
        self.cached_level = None;
        self.blacklisted.clear();
        self.pending_priorities.clear();
        self.confirm_stall = 0;
        self.preferred_retry_node = None;
        self.consecutive_failed_passes = 0;
        self.center_confirm_misses = 0;
        self.center_autobuy_unavailable = center_permanently_unavailable;
        self.settled = false;
    }

    // Track seen priorities on the current level so a cached refresh cannot silently
    // drop a live target before Center Auto-Buy. Also clear `preferred_retry_node` if
    // a slightly delayed purchase already turned Purchased or was consumed by the Entity.
    pub(in crate::bloodweb) fn observe_priorities(&mut self, scan: &BwScanSummary, cfg: &Config) {
        let ids = cfg.priority_ids();
        let tol = scan.center.map_or(14, |(_, _, r)| (r / 3).max(14));
        if let Some((rx, ry)) = self.preferred_retry_node {
            let found = scan
                .nodes
                .iter()
                .find(|n| (n.x - rx).abs() <= tol && (n.y - ry).abs() <= tol);
            match found {
                Some(n) if n.state == BwNodeState::Purchased => {
                    self.preferred_retry_node = None;
                    self.had_purchases = true;
                }
                None => {
                    // Consumed by the Entity (or disappeared from the graph) — retry is obsolete.
                    self.preferred_retry_node = None;
                }
                _ => {}
            }
        }
        for n in &scan.nodes {
            let at_node = |&(x, y): &(i32, i32)| (x - n.x).abs() <= tol && (y - n.y).abs() <= tol;
            if n.state == BwNodeState::Purchased {
                self.pending_priorities.retain(|pt| !at_node(pt));
            } else if matches!(n.state, BwNodeState::Available | BwNodeState::Locked)
                && preferred_in(n, cfg, ids)
                && !self.pending_priorities.iter().any(at_node)
            {
                self.pending_priorities.push((n.x, n.y));
            }
        }
    }

    /// Reconciles tracked priorities against a freshly confirmed full icon scan (used inside
    /// `handle_center_autobuy`): clears nodes that were consumed by the Entity (absent from
    /// `full_scan`), already Purchased, re-matched as non-priority on full brightness, or removed
    /// from the user's priority configuration.
    pub(in crate::bloodweb) fn reconcile_priorities_on_full_scan(
        &mut self,
        full_scan: &BwScanSummary,
        cfg: &Config,
    ) {
        let ids = cfg.priority_ids();
        let tol = full_scan.center.map_or(14, |(_, _, r)| (r / 3).max(14));
        self.pending_priorities.retain(|&(px, py)| {
            full_scan.nodes.iter().any(|n| {
                (n.x - px).abs() <= tol
                    && (n.y - py).abs() <= tol
                    && matches!(n.state, BwNodeState::Available | BwNodeState::Locked)
                    && preferred_in(n, cfg, ids)
            })
        });
        if let Some((rx, ry)) = self.preferred_retry_node {
            let still_unbought = full_scan.nodes.iter().any(|n| {
                (n.x - rx).abs() <= tol
                    && (n.y - ry).abs() <= tol
                    && matches!(n.state, BwNodeState::Available | BwNodeState::Locked)
            });
            if !still_unbought {
                self.preferred_retry_node = None;
            }
        }
    }

    pub(in crate::bloodweb) fn priorities_resolved(&self) -> bool {
        self.preferred_retry_node.is_none() && self.pending_priorities.is_empty()
    }

    pub(in crate::bloodweb) fn record_confirmed_purchase(&mut self) {
        self.had_purchases = true;
        self.pending_final_purchase = false;
        self.blacklisted.clear();
        self.consecutive_failed_passes = 0;
        self.preferred_retry_node = None;
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(in crate::bloodweb) enum LevelTransition {
    Continue,
    StopGoalReached(u32),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(in crate::bloodweb) enum ClickErrorAction {
    Retry,
    StatusAndRetry(String),
    Stop(String),
}

/// Pure, unit-testable state machine owning all Auto Bloodweb session & level state.
#[derive(Debug)]
pub(in crate::bloodweb) struct ControllerSession {
    pub(in crate::bloodweb) phase: BloodwebPhase,
    pub(in crate::bloodweb) level: LevelContext,
    pub(in crate::bloodweb) watchdog: BwLoopWatchdog,
    pub(in crate::bloodweb) last_char_key: String,
    pub(in crate::bloodweb) center_hint: Option<(i32, i32, i32)>,
    pub(in crate::bloodweb) center_layout: Option<WebLayout>,
    pub(in crate::bloodweb) prestige_retries: u32,
    pub(in crate::bloodweb) prestige_clicked_at: Option<Instant>,
    pub(in crate::bloodweb) reward_ok_clicks: u32,
    pub(in crate::bloodweb) last_reward_ocr_at: Instant,
    pub(in crate::bloodweb) miss_center_frames: u32,
    pub(in crate::bloodweb) consecutive_input_errors: u32,
    pub(in crate::bloodweb) center_autobuy_permanently_unavailable: bool,
    pub(in crate::bloodweb) center_unavail_levels: u32,
    pub(in crate::bloodweb) nodes_bought: u32,
    pub(in crate::bloodweb) webs_completed: u32,
}

impl ControllerSession {
    pub(in crate::bloodweb) fn new(now: Instant) -> Self {
        Self {
            phase: BloodwebPhase::WaitingForWeb,
            level: LevelContext::default(),
            watchdog: BwLoopWatchdog::default(),
            last_char_key: String::new(),
            center_hint: None,
            center_layout: None,
            prestige_retries: 0,
            prestige_clicked_at: None,
            reward_ok_clicks: 0,
            last_reward_ocr_at: now - Duration::from_secs(5),
            miss_center_frames: 0,
            consecutive_input_errors: 0,
            center_autobuy_permanently_unavailable: false,
            center_unavail_levels: 0,
            nodes_bought: 0,
            webs_completed: 0,
        }
    }

    pub(in crate::bloodweb) fn on_character_changed(&mut self, char_key: &str) -> bool {
        if self.last_char_key == char_key {
            return false;
        }
        self.last_char_key = char_key.to_string();
        self.phase = BloodwebPhase::WaitingForWeb;
        self.center_hint = None;
        self.center_layout = None;
        self.prestige_retries = 0;
        self.prestige_clicked_at = None;
        self.reward_ok_clicks = 0;
        self.miss_center_frames = 0;
        self.center_autobuy_permanently_unavailable = false;
        self.center_unavail_levels = 0;
        self.level.reset_for_new_level(false);
        self.watchdog.reset_all();
        true
    }

    #[inline]
    pub(in crate::bloodweb) fn can_use_fast_cache(&self) -> bool {
        self.level.settled
            && self.level.preferred_retry_node.is_none()
            && self.level.consecutive_failed_passes == 0
    }

    #[inline]
    pub(in crate::bloodweb) fn can_use_center_autobuy(&self, cfg: &Config, avail_cnt: usize) -> bool {
        avail_cnt > 0
            && cfg.bw_use_center_node
            && !self.level.center_autobuy_unavailable
            && !self.center_autobuy_permanently_unavailable
            && cfg.bw_priority_mode != 2
    }

    #[inline]
    pub(in crate::bloodweb) fn is_post_prestige(&self) -> bool {
        self.phase == BloodwebPhase::PostPrestigeWait
    }

    #[inline]
    pub(in crate::bloodweb) fn no_avail_stall_limit(&self) -> u32 {
        if self.is_post_prestige() { 40 } else { 28 }
    }

    /// Processes a detected normal (non-Prestige) Bloodweb center with `avail_cnt > 0`.
    pub(in crate::bloodweb) fn on_normal_center_ready(
        &mut self,
        center: (i32, i32, i32),
        purch_cnt: usize,
        stop_after_levels: i32,
    ) -> LevelTransition {
        self.center_hint = Some(center);
        self.prestige_retries = 0;
        self.reward_ok_clicks = 0;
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

    pub(in crate::bloodweb) fn on_prestige_committed(&mut self, now: Instant) {
        self.prestige_retries += 1;
        self.phase = BloodwebPhase::PostPrestigeWait;
        self.prestige_clicked_at = Some(now);
        self.reward_ok_clicks = 0;
        self.center_autobuy_permanently_unavailable = false;
        self.center_unavail_levels = 0;
        self.level.reset_for_new_level(false);
        self.watchdog.on_prestige_clicked(now);
    }

    /// Records a Reward Modal OK click. Returns `true` if consecutive OK clicks exceeded the safety
    /// cap (prevents infinite clicking on a non-reward error modal or false bottom-right `"OK"` match).
    pub(in crate::bloodweb) fn on_reward_ok_clicked(&mut self, now: Instant) -> bool {
        const MAX_CONSECUTIVE_REWARD_OK_CLICKS: u32 = 8;
        self.reward_ok_clicks = self.reward_ok_clicks.saturating_add(1);
        // Keep `PostPrestigeWait` active until a normal Level 1 web center actually appears so
        // multi-modal P1-P9 rewards and fade-in clicks all clear cleanly, but DO NOT endlessly
        // renew `prestige_clicked_at` for titleless OK matching!
        self.phase = BloodwebPhase::PostPrestigeWait;
        self.prestige_retries = 0;
        if self.reward_ok_clicks <= 6 {
            self.watchdog.on_reward_ok_clicked(now);
        }
        self.reward_ok_clicks >= MAX_CONSECUTIVE_REWARD_OK_CLICKS
    }

    pub(in crate::bloodweb) fn should_probe_reward_modal(&self, auto_prestige: bool, now: Instant) -> bool {
        auto_prestige
            && self.reward_ok_clicks < 8
            && now.saturating_duration_since(self.last_reward_ocr_at) >= Duration::from_millis(220)
            && (self.phase == BloodwebPhase::PostPrestigeWait
                || (self.miss_center_frames >= 6 && self.miss_center_frames % 4 == 2))
    }

    pub(in crate::bloodweb) fn allow_titleless_reward_ok(&self, now: Instant) -> bool {
        self.phase == BloodwebPhase::PostPrestigeWait
            && self.reward_ok_clicks < 4
            && self
                .prestige_clicked_at
                .is_some_and(|t| now.saturating_duration_since(t) <= Duration::from_secs(22))
    }

    /// Handles a frame where no Bloodweb center was detected. Returns `true` if the stall watchdog expired.
    pub(in crate::bloodweb) fn on_missing_center(&mut self, now: Instant) -> bool {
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

    pub(in crate::bloodweb) fn record_center_autobuy_outcome(&mut self, changed: bool, center_gone: bool) {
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

    pub(in crate::bloodweb) fn record_click_error(&mut self, err: &str) -> ClickErrorAction {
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
    pub(in crate::bloodweb) fn reset_input_errors(&mut self) {
        self.consecutive_input_errors = 0;
    }
}

