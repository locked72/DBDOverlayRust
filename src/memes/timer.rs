use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use crate::onevone::OneVOneLogic;

pub(crate) fn unix_sec_for_instant(at: Instant) -> u64 {
    let now_unix = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs());
    now_unix.saturating_sub(at.elapsed().as_secs())
}

#[derive(Debug, Clone, Copy)]
struct MatchChaseTiming {
    started_at: Instant,
    #[allow(dead_code)]
    ended_at: Instant,
    started_unix_sec: u64,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum ChaseEvent {
    None,
    Started,
    Ended(ChaseResult),
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ChaseResult {
    pub total_sec: f64,
    pub breakdown: Option<ChaseBreakdown>,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum ChaseBreakdown {
    FirstHit { before_sec: f64, after_sec: f64 },
    Down,
}

impl ChaseResult {
    pub(super) fn elapsed(total_sec: f64) -> Self {
        Self { total_sec, breakdown: None }
    }

    #[allow(dead_code)]
    pub fn breakdown_label(self, show_ms: bool) -> Option<String> {
        self.breakdown_label_lang(show_ms, crate::config::UiLang::Ru)
    }

    pub fn breakdown_label_lang(self, show_ms: bool, lang: crate::config::UiLang) -> Option<String> {
        let time = |seconds| OneVOneLogic::format_time(seconds, show_ms);
        Some(match self.breakdown? {
            ChaseBreakdown::FirstHit { before_sec, after_sec } => {
                if lang.is_en() {
                    format!("Before hit {} · After hit {}", time(before_sec), time(after_sec))
                } else {
                    format!("До удара {} · После удара {}", time(before_sec), time(after_sec))
                }
            }
            ChaseBreakdown::Down => {
                if lang.is_en() {
                    format!("To down {}", time(self.total_sec))
                } else {
                    format!("До падения {}", time(self.total_sec))
                }
            }
        })
    }
}

/// Tracks manual or detected chases for the pablo tab.
/// Automatically starts when YOUR chase begins, stops when YOUR chase ends, and keeps up to 3 recent chases.
pub struct ChaseTimerState {
    pub running: bool,
    pub(super) started_at: Option<Instant>,
    started_unix_sec: Option<u64>,
    automatic: bool,
    record_for_match: bool,
    promotable_for_match: bool,
    session_seq: u64,
    pub(super) last_result: ChaseResult,
    last_result_is_latest: bool,
    pub history: Vec<ChaseResult>, // newest first, max 3 entries (live overlay readout)
    match_chases: Vec<ChaseResult>, // chronological accepted chases for current match (uncapped)
    match_chase_timings: Vec<MatchChaseTiming>, // lockstep with `match_chases`
}

impl ChaseTimerState {
    /// Minimum duration for an automatic chase without a confirmed hit, down, or grab.
    /// Filters accidental 3–4s drive-by chases (e.g. passing a teammate's chase on the way to a gen).
    pub const MIN_AUTO_CHASE_SEC: f64 = 5.0;
    /// Minimum duration for manual Start/Stop clicks (filters accidental double-clicks).
    const MIN_MANUAL_CHASE_SEC: f64 = 1.5;
    /// Maximum age for promoting a still-running manual timer started in Lobby when live HUD appears
    /// (protects Match 2 against forgotten queue previews while catching early spawn clicks).
    const MAX_LOBBY_MANUAL_PROMOTE_AGE: Duration = Duration::from_secs(15);

    pub fn new() -> Self {
        Self {
            running: false,
            started_at: None,
            started_unix_sec: None,
            automatic: false,
            record_for_match: false,
            promotable_for_match: false,
            session_seq: 0,
            last_result: ChaseResult::elapsed(0.0),
            last_result_is_latest: false,
            history: Vec::new(),
            match_chases: Vec::new(),
            match_chase_timings: Vec::new(),
        }
    }

    pub fn is_automatic(&self) -> bool {
        self.running && self.automatic
    }

    pub fn records_for_match(&self) -> bool {
        self.running && self.record_for_match
    }

    pub fn started_at(&self) -> Option<Instant> {
        self.running.then_some(self.started_at).flatten()
    }

    pub fn started_unix_sec(&self) -> Option<u64> {
        self.running.then_some(self.started_unix_sec).flatten()
    }

    pub fn session_seq(&self) -> u64 {
        self.session_seq
    }

    pub fn showing_latest_history(&self) -> bool {
        !self.running
            && self.last_result_is_latest
            && self.history.first() == Some(&self.last_result)
    }

    pub fn current_sec(&self) -> f64 {
        if self.running {
            self.started_at
                .map(|t| t.elapsed().as_secs_f64())
                .unwrap_or(0.0)
        } else {
            self.last_result.total_sec
        }
    }

    #[cfg(test)]
    pub fn on_chase_started(&mut self) -> bool {
        self.on_chase_started_at(Instant::now())
    }

    #[cfg(test)]
    pub fn set_test_started_ago(&mut self, ago: Duration) {
        if self.running {
            let at = Instant::now() - ago;
            self.started_at = Some(at);
            self.started_unix_sec = Some(unix_sec_for_instant(at));
        }
    }

    pub fn on_chase_started_at(&mut self, at: Instant) -> bool {
        self.start(true, at, true, false)
    }

    fn start(
        &mut self,
        automatic: bool,
        at: Instant,
        record_for_match: bool,
        promotable_for_match: bool,
    ) -> bool {
        if self.running {
            return false;
        }
        self.running = true;
        self.automatic = automatic;
        self.record_for_match = record_for_match;
        self.promotable_for_match = !automatic && promotable_for_match;
        self.session_seq = self.session_seq.wrapping_add(1);
        self.started_at = Some(at);
        self.started_unix_sec = Some(unix_sec_for_instant(at));
        true
    }

    /// Promotes a still-running manual chase started while DBD was running (e.g. clicked Start
    /// right as Match 2 spawned before HUD left `Lobby`) into match history recording, ignoring
    /// stale Lobby previews left ticking for longer than `MAX_LOBBY_MANUAL_PROMOTE_AGE`.
    pub fn promote_manual_for_match(&mut self) -> bool {
        if self.running && !self.automatic && !self.record_for_match && self.promotable_for_match {
            if self
                .started_at
                .is_some_and(|st| st.elapsed() <= Self::MAX_LOBBY_MANUAL_PROMOTE_AGE)
            {
                self.record_for_match = true;
                return true;
            }
            self.promotable_for_match = false;
        }
        false
    }

    pub fn on_chase_ended(&mut self) -> bool {
        self.automatic && self.finish()
    }

    pub fn on_chase_ended_after(&mut self, result: ChaseResult) -> bool {
        self.on_chase_ended_with_contact(result, false)
    }

    pub fn on_chase_ended_with_contact(&mut self, result: ChaseResult, had_hit_or_down: bool) -> bool {
        if !self.automatic || !self.running {
            return false;
        }
        if result.total_sec.is_finite() && result.total_sec >= 0.0 {
            self.finish_with_result(result, had_hit_or_down)
        } else {
            self.finish_with_contact(had_hit_or_down)
        }
    }

    pub fn finish(&mut self) -> bool {
        self.finish_with_contact(false)
    }

    fn finish_with_contact(&mut self, had_hit_or_down: bool) -> bool {
        if !self.running {
            return false;
        }
        let dur = self
            .started_at
            .map(|t| t.elapsed().as_secs_f64())
            .unwrap_or(0.0);
        self.finish_with_result(ChaseResult::elapsed(dur), had_hit_or_down)
    }

    fn finish_with_result(&mut self, result: ChaseResult, had_hit_or_down: bool) -> bool {
        if !self.running {
            return false;
        }
        let ended_at = Instant::now();
        let was_automatic = self.automatic;
        let was_record_for_match = self.record_for_match;
        let started_at = self.started_at.unwrap_or_else(|| {
            let secs = if result.total_sec.is_finite() && result.total_sec > 0.0 {
                result.total_sec
            } else {
                0.0
            };
            ended_at
                .checked_sub(Duration::from_secs_f64(secs))
                .unwrap_or(ended_at)
        });
        let started_unix_sec = self
            .started_unix_sec
            .unwrap_or_else(|| unix_sec_for_instant(started_at));
        self.running = false;
        self.automatic = false;
        self.record_for_match = false;
        self.promotable_for_match = false;
        self.started_at = None;
        self.started_unix_sec = None;
        let min_sec = if was_automatic {
            Self::MIN_AUTO_CHASE_SEC
        } else {
            Self::MIN_MANUAL_CHASE_SEC
        };
        if result.total_sec >= min_sec || result.breakdown.is_some() || had_hit_or_down {
            self.last_result = result;
            self.last_result_is_latest = true;
            self.history.insert(0, result);
            self.history.truncate(3);
            if was_record_for_match && result.total_sec.is_finite() && result.total_sec > 0.0 {
                self.match_chases.push(result);
                self.match_chase_timings.push(MatchChaseTiming {
                    started_at,
                    ended_at: ended_at.max(started_at),
                    started_unix_sec,
                });
            }
        } else {
            // Rejected false/micro chase: never display bogus short readout or pollute history!
            self.last_result = ChaseResult::elapsed(0.0);
            self.last_result_is_latest = false;
        }
        true
    }

    #[cfg(test)]
    pub fn toggle_manual(&mut self) {
        self.toggle_manual_for_match_with_promote(true, false);
    }

    pub fn toggle_manual_for_match_with_promote(
        &mut self,
        record_for_match: bool,
        promotable_for_match: bool,
    ) {
        if self.running {
            self.finish();
        } else {
            self.start(false, Instant::now(), record_for_match, promotable_for_match);
        }
    }

    /// Clears only the live overlay readout and 3-entry recent list without discarding
    /// unfinalized match chases.
    pub fn clear_live_display(&mut self) {
        self.last_result = ChaseResult::elapsed(0.0);
        self.last_result_is_latest = false;
        self.history.clear();
    }

    /// Refreshes the 3-entry live overlay readout from the remaining `match_chases` (e.g. after
    /// partitioning Match A away during delayed Match B intro OCR) without stopping an active chase.
    pub fn rebuild_live_display_from_match_chases(&mut self) {
        self.history = self.match_chases.iter().rev().take(3).copied().collect();
        if let Some(&latest) = self.history.first() {
            self.last_result = latest;
            self.last_result_is_latest = true;
        } else {
            self.last_result = ChaseResult::elapsed(0.0);
            self.last_result_is_latest = false;
        }
    }

    #[cfg(test)]
    pub fn clear_history(&mut self) {
        self.clear_live_display();
        self.match_chases.clear();
        self.match_chase_timings.clear();
    }

    pub fn match_chases(&self) -> &[ChaseResult] {
        &self.match_chases
    }

    pub fn has_unfinalized_match_chases(&self) -> bool {
        !self.match_chases.is_empty()
    }

    #[cfg(test)]
    pub fn take_match_chases(&mut self) -> Vec<ChaseResult> {
        self.take_match_chases_with_start_unix().0
    }

    pub fn take_match_chases_with_start_unix(&mut self) -> (Vec<ChaseResult>, Option<u64>) {
        let chases = std::mem::take(&mut self.match_chases);
        let timings = std::mem::take(&mut self.match_chase_timings);
        let earliest_unix = timings.iter().map(|t| t.started_unix_sec).min();
        (chases, earliest_unix)
    }

    /// Partitions accepted chases at `floor`: returns chases started `< floor` (Match A) along
    /// with Match A's earliest chase unix timestamp and Match B's earliest chase unix timestamp,
    /// keeping chases started `>= floor` in `self.match_chases` for Match B.
    pub fn take_match_chases_before(
        &mut self,
        floor: Instant,
    ) -> (Vec<ChaseResult>, Option<u64>, Option<u64>) {
        let chases = std::mem::take(&mut self.match_chases);
        let timings = std::mem::take(&mut self.match_chase_timings);
        let mut before_chases = Vec::new();
        let mut before_unix: Option<u64> = None;
        let mut after_unix: Option<u64> = None;
        for (chase, timing) in chases.into_iter().zip(timings) {
            if timing.started_at < floor {
                before_chases.push(chase);
                before_unix = Some(before_unix.map_or(timing.started_unix_sec, |prev| {
                    prev.min(timing.started_unix_sec)
                }));
            } else {
                self.match_chases.push(chase);
                self.match_chase_timings.push(timing);
                after_unix = Some(after_unix.map_or(timing.started_unix_sec, |prev| {
                    prev.min(timing.started_unix_sec)
                }));
            }
        }
        (before_chases, before_unix, after_unix)
    }

    pub fn has_recorded_data(&self) -> bool {
        self.last_result.total_sec > 0.0
            || self.last_result.breakdown.is_some()
            || !self.history.is_empty()
    }

    #[cfg(test)]
    pub fn last_breakdown_label(&self, show_ms: bool) -> Option<String> {
        self.last_breakdown_label_lang(show_ms, crate::config::UiLang::Ru)
    }

    pub fn last_breakdown_label_lang(&self, show_ms: bool, lang: crate::config::UiLang) -> Option<String> {
        if self.running { None } else { self.last_result.breakdown_label_lang(show_ms, lang) }
    }
}
