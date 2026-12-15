use std::time::Instant;

use crate::onevone::OneVOneLogic;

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
    automatic: bool,
    pub(super) last_result: ChaseResult,
    pub history: Vec<ChaseResult>, // newest first, max 3 entries
}

impl ChaseTimerState {
    pub fn new() -> Self {
        Self {
            running: false,
            started_at: None,
            automatic: false,
            last_result: ChaseResult::elapsed(0.0),
            history: Vec::new(),
        }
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

    pub fn on_chase_started_at(&mut self, at: Instant) -> bool {
        self.start(true, at)
    }

    fn start(&mut self, automatic: bool, at: Instant) -> bool {
        if self.running {
            return false;
        }
        self.running = true;
        self.automatic = automatic;
        self.started_at = Some(at);
        true
    }

    pub fn on_chase_ended(&mut self) -> bool {
        self.automatic && self.finish()
    }

    pub fn on_chase_ended_after(&mut self, result: ChaseResult) -> bool {
        if !self.automatic || !self.running {
            return false;
        }
        if result.total_sec.is_finite() && result.total_sec >= 0.0 {
            self.finish_with_result(result)
        } else {
            self.finish()
        }
    }

    pub fn finish(&mut self) -> bool {
        if !self.running {
            return false;
        }
        let dur = self
            .started_at
            .map(|t| t.elapsed().as_secs_f64())
            .unwrap_or(0.0);
        self.finish_with_result(ChaseResult::elapsed(dur))
    }

    fn finish_with_result(&mut self, result: ChaseResult) -> bool {
        if !self.running {
            return false;
        }
        self.running = false;
        self.automatic = false;
        self.started_at = None;
        if result.total_sec >= 1.5 || result.breakdown.is_some() {
            self.last_result = result;
            self.history.insert(0, result);
            self.history.truncate(3);
        } else {
            // Rejected <1.5s false start: never display bogus `0:00.44` readout!
            self.last_result = ChaseResult::elapsed(0.0);
        }
        true
    }

    pub fn toggle_manual(&mut self) {
        if self.running {
            self.finish();
        } else {
            self.start(false, Instant::now());
        }
    }

    pub fn clear_history(&mut self) {
        self.last_result = ChaseResult::elapsed(0.0);
        self.history.clear();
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
