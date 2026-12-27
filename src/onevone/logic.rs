use std::time::{Duration, Instant};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OneVOneState {
    Idle,
    Armed, // AutoBloodWeb v1.1.0: armed when match starts; next Ctrl (surv) or LMB (killer) starts clock
    Running,
    Paused,
}

const HUD_FRESHNESS: Duration = Duration::from_millis(400);
const INPUT_SETTLE: Duration = Duration::from_millis(65);


/// Accept input only between fresh gameplay frames in the same match.
#[derive(Default)]
pub struct AutoStartGate {
    last_ready_frame: Option<(u64, Instant)>,
    confirmed: bool,
    pending: Option<(u64, Instant)>,
}

impl AutoStartGate {
    pub fn can_queue(&self, epoch: u64, now: Instant) -> bool {
        self.confirmed && self.last_ready_frame.is_some_and(|(seen_epoch, at)| {
            seen_epoch == epoch && now.saturating_duration_since(at) <= HUD_FRESHNESS
        })
    }

    pub fn queue(&mut self, epoch: u64, now: Instant) {
        if self.can_queue(epoch, now) && self.pending.is_none() {
            self.pending = Some((epoch, now));
        }
    }

    pub fn cancel_pending(&mut self) {
        self.pending = None;
    }

    pub fn observe(&mut self, epoch: u64, captured_at: Instant, ready: bool) -> Option<Instant> {
        if !ready {
            *self = Self::default();
            return None;
        }
        if self.last_ready_frame == Some((epoch, captured_at)) {
            return None;
        }
        self.confirmed = self.last_ready_frame.is_some_and(|(previous_epoch, at)| {
            previous_epoch == epoch && captured_at > at && captured_at - at <= HUD_FRESHNESS
        });
        self.last_ready_frame = Some((epoch, captured_at));

        let (input_epoch, input_at) = self.pending?;
        if input_epoch != epoch || captured_at.saturating_duration_since(input_at) > HUD_FRESHNESS {
            self.cancel_pending();
        } else if self.confirmed && captured_at >= input_at + INPUT_SETTLE {
            self.cancel_pending();
            return Some(input_at);
        }
        None
    }
}


#[derive(Debug, Clone)]
pub struct ChaseRound {
    pub survivor: usize, // 0 or 1
    pub seconds: f64,
}

pub struct OneVOneLogic {
    pub state: OneVOneState,
    pub survivor: usize,
    pub rounds: Vec<ChaseRound>,
    pub score: [i32; 2],
    manual_score_offset: [i32; 2],
    started_at: Option<Instant>,
    accum: f64,
    round_started_automatically: bool,
    auto_rearm_at: Option<Instant>,
    pub last_stop_reason: String,
}


impl OneVOneLogic {
    pub fn new() -> Self {
        Self {
            state: OneVOneState::Idle,
            survivor: 0,
            rounds: Vec::new(),
            score: [0, 0],
            manual_score_offset: [0, 0],
            started_at: None,
            accum: 0.0,
            round_started_automatically: false,
            auto_rearm_at: None,
            last_stop_reason: String::new(),
        }
    }

    /// Deterministic non-ticking snapshot for Settings live HUD previews & visual tests.
    /// Uses `Running` with `started_at: None` so `elapsed_at()` returns `accum` without advancing
    /// while rendering the live active-chase status indicator.
    pub fn sample_preview(p1_sec: f64, score: [i32; 2]) -> Self {
        Self {
            state: OneVOneState::Running,
            survivor: 0,
            rounds: Vec::new(),
            score,
            manual_score_offset: score,
            started_at: None,
            accum: p1_sec.max(0.0),
            round_started_automatically: false,
            auto_rearm_at: None,
            last_stop_reason: String::new(),
        }
    }

    /// Rich preview snapshot showing a completed P1 chase and active P2 chase (with round history).
    pub fn sample_preview_duel(p1_sec: f64, p2_sec: f64, score: [i32; 2]) -> Self {
        Self {
            state: OneVOneState::Running,
            survivor: 1,
            rounds: vec![
                ChaseRound { survivor: 0, seconds: 51.40 },
                ChaseRound { survivor: 1, seconds: 42.18 },
                ChaseRound { survivor: 0, seconds: p1_sec.max(0.0) },
            ],
            score,
            manual_score_offset: score,
            started_at: None,
            accum: p2_sec.max(0.0),
            round_started_automatically: false,
            auto_rearm_at: None,
            last_stop_reason: String::new(),
        }
    }

    pub fn elapsed(&self) -> f64 {
        self.elapsed_at(Instant::now())
    }

    fn elapsed_at(&self, now: Instant) -> f64 {
        match self.state {
            OneVOneState::Running => {
                self.accum + self.started_at.map(|s| now.saturating_duration_since(s).as_secs_f64()).unwrap_or(0.0)
            }
            OneVOneState::Paused => self.accum,
            _ => 0.0,
        }
    }

    /// Arm for Auto-Start (next Ctrl / LMB triggers start)
    pub fn arm(&mut self) {
        if matches!(self.state, OneVOneState::Running | OneVOneState::Paused) {
            return;
        }
        self.reset_round(true);
        self.last_stop_reason.clear();
    }

    pub fn auto_arm_if_ready(&mut self, now: Instant) -> bool {
        if self.state != OneVOneState::Idle || self.auto_rearm_at.is_some_and(|at| now < at) {
            return false;
        }
        self.arm();
        true
    }

    /// Trigger start from Armed (called on Ctrl / LMB when auto_mode enabled)
    pub fn trigger_auto_start_at(&mut self, input_at: Instant) -> bool {
        if self.state != OneVOneState::Armed {
            return false;
        }
        self.accum = 0.0;
        self.started_at = Some(input_at);
        self.round_started_automatically = true;
        self.state = OneVOneState::Running;
        true
    }

    pub fn auto_round_in_progress(&self) -> bool {
        self.round_started_automatically
            && matches!(self.state, OneVOneState::Running | OneVOneState::Paused)
    }

    pub fn cancel_auto_round_on_match_end(&mut self) -> bool {
        if self.state != OneVOneState::Armed && !self.auto_round_in_progress() {
            self.auto_rearm_at = None;
            return false;
        }
        self.reset_round(false);
        self.last_stop_reason = "match_end".into();
        true
    }

    pub fn main_toggle(&mut self, auto_score: bool, min_sec: i32) {
        match self.state {
            OneVOneState::Idle | OneVOneState::Armed => {
                self.accum = 0.0;
                self.round_started_automatically = false;
                self.started_at = Some(Instant::now());
                self.state = OneVOneState::Running;
            }
            OneVOneState::Running | OneVOneState::Paused => {
                self.stop(auto_score, min_sec, "manual");
            }
        }
    }

    pub fn pause(&mut self) {
        match self.state {
            OneVOneState::Running => {
                self.accum = self.elapsed();
                self.started_at = None;
                self.state = OneVOneState::Paused;
            }
            OneVOneState::Paused => {
                self.started_at = Some(Instant::now());
                self.state = OneVOneState::Running;
            }
            _ => {}
        }
    }

    pub fn stop(&mut self, auto_score: bool, min_sec: i32, reason: &str) {
        self.stop_at(auto_score, min_sec, reason, Instant::now());
    }

    pub fn stop_on_down(&mut self, auto_score: bool, min_sec: i32, captured_at: Instant) -> bool {
        if self.state != OneVOneState::Running || self.started_at.is_none_or(|at| captured_at < at) {
            return false;
        }
        self.stop_at(auto_score, min_sec, "auto_down", captured_at);
        self.auto_rearm_at = Some(captured_at + Duration::from_secs(2));
        true
    }

    pub(super) fn stop_at(&mut self, auto_score: bool, min_sec: i32, reason: &str, now: Instant) {
        if self.state != OneVOneState::Running && self.state != OneVOneState::Paused {
            return;
        }
        let t = self.elapsed_at(now).max(0.0);
        self.rounds.push(ChaseRound {
            survivor: self.survivor,
            seconds: t,
        });
        self.reset_round(false);
        self.last_stop_reason = reason.to_string();
        if auto_score {
            self.rescore(min_sec);
        }
        self.survivor = 1 - self.survivor;
    }

    pub fn reset_round(&mut self, auto_mode: bool) {
        self.started_at = None;
        self.accum = 0.0;
        self.round_started_automatically = false;
        self.auto_rearm_at = None;
        self.state = if auto_mode { OneVOneState::Armed } else { OneVOneState::Idle };
    }

    /// Starts the chase timer cleanly from Meme Chase detection (from `Idle` or `Armed`).
    /// Does nothing if already `Running` or `Paused` so it never conflicts with an active round!
    #[cfg(test)]
    pub fn start_from_chase(&mut self) -> bool {
        if matches!(self.state, OneVOneState::Idle | OneVOneState::Armed) {
            self.state = OneVOneState::Running;
            self.started_at = Some(Instant::now());
            self.accum = 0.0;
            self.round_started_automatically = false;
            self.last_stop_reason.clear();
            true
        } else {
            false
        }
    }

    pub fn undo(&mut self, auto_score: bool, min_sec: i32) {
        if self.state == OneVOneState::Running || self.state == OneVOneState::Paused {
            self.reset_round(false);
            return;
        }
        if let Some(last) = self.rounds.pop() {
            self.survivor = last.survivor;
            self.state = OneVOneState::Idle;
            if auto_score {
                self.rescore(min_sec);
            }
        }
    }

    pub fn swap(&mut self) {
        if matches!(self.state, OneVOneState::Idle | OneVOneState::Armed) {
            self.survivor = 1 - self.survivor;
        }
    }

    pub fn reset_match(&mut self) {
        self.rounds.clear();
        self.score = [0, 0];
        self.manual_score_offset = [0, 0];
        self.survivor = 0;
        self.reset_round(false);
        self.last_stop_reason.clear();
    }

    /// Manually adjusts a player's score (`+1` / `-1`) while keeping the adjustment preserved
    /// across future `rescore()` calls and clamping displayed score at `>= 0`.
    pub fn adjust_score(&mut self, player: usize, delta: i32) {
        if player > 1 || delta == 0 {
            return;
        }
        let prev = self.score[player];
        let next = prev.saturating_add(delta).max(0);
        let applied = next - prev;
        if applied != 0 {
            self.manual_score_offset[player] =
                self.manual_score_offset[player].saturating_add(applied);
            self.score[player] = next;
        }
    }

    /// Resets both players' scores and manual offsets to `0 - 0` without disturbing an active clock.
    pub fn reset_scores(&mut self) {
        self.rounds.clear();
        self.manual_score_offset = [0, 0];
        self.score = [0, 0];
    }

    /// Drops auto-scored points while preserving manual `+1/-1` offsets and recorded round history.
    pub fn clear_auto_score(&mut self) {
        for i in 0..2 {
            self.score[i] = self.manual_score_offset[i].max(0);
        }
    }

    /// Compact content hash of round history for render/preview cache keys (catches same-length mutations).
    pub fn rounds_signature(&self) -> u64 {
        let mut h: u64 = 0xcbf2_9ce4_8422_2325;
        let mix = |h: &mut u64, v: u64| {
            *h ^= v;
            *h = h.wrapping_mul(0x0000_0100_0000_01b3);
        };
        mix(&mut h, self.rounds.len() as u64);
        let start = self.rounds.len().saturating_sub(6);
        for r in &self.rounds[start..] {
            mix(&mut h, r.survivor as u64);
            mix(&mut h, (r.seconds.max(0.0) * 100.0).floor() as u64);
        }
        h
    }

    pub fn rescore(&mut self, min_sec: i32) {
        let mut auto = [0i32; 2];
        let mut pending: Option<&ChaseRound> = None;
        for r in &self.rounds {
            match pending {
                None => pending = Some(r),
                Some(p) if p.survivor == r.survivor => pending = Some(r),
                Some(p) => {
                    if p.seconds.min(r.seconds) >= min_sec as f64 {
                        // Use floor() consistently with format_time() so displayed centiseconds match scoring!
                        let a = (p.seconds * 100.0).floor() as i64;
                        let b = (r.seconds * 100.0).floor() as i64;
                        if a != b {
                            let winner = if a > b { p.survivor } else { r.survivor };
                            auto[winner] += 1;
                        }
                    }
                    pending = None;
                }
            }
        }
        for i in 0..2 {
            self.score[i] = auto[i].saturating_add(self.manual_score_offset[i]).max(0);
        }
    }

    /// Computes the exact currently-unpaired pending round using the same pairing rule as `rescore()`,
    /// so warning colors stay 100% in sync even after `swap()` or consecutive same-player rounds!
    pub fn pending_round(&self) -> Option<&ChaseRound> {
        let mut pending: Option<&ChaseRound> = None;
        for r in &self.rounds {
            match pending {
                None => pending = Some(r),
                Some(p) if p.survivor == r.survivor => pending = Some(r),
                Some(_) => pending = None,
            }
        }
        pending
    }

    /// Returns `(times [p0, p1], warn_state: 0=normal, 1=warn20s orange, 2=warn10s red, 3=winning green)`
    pub fn shown(&self) -> ([f64; 2], u8) {
        let mut times = [0.0f64; 2];
        for r in &self.rounds {
            times[r.survivor] = r.seconds;
        }
        if self.state == OneVOneState::Running || self.state == OneVOneState::Paused {
            times[self.survivor] = self.elapsed();
        }
        let mut warn = 0u8;
        if self.state == OneVOneState::Running {
            let other = 1 - self.survivor;
            if let Some(p) = self.pending_round() {
                if p.survivor == other && p.seconds > 0.5 {
                    let delta = p.seconds - times[self.survivor];
                    if delta <= 0.0 {
                        warn = 3; // winning
                    } else if delta <= 10.0 {
                        warn = 2; // <10s
                    } else if delta <= 20.0 {
                        warn = 1; // <20s
                    }
                }
            }
        }
        (times, warn)
    }

    pub fn format_time(secs: f64, show_ms: bool) -> String {
        Self::format_time_compact(secs, show_ms, false)
    }

    /// Formats chase seconds with optional `<60s` `SS.CC` compact style (e.g. `45.12` instead of `0:45.12`).
    pub fn format_time_compact(secs: f64, show_ms: bool, sub60_compact: bool) -> String {
        let s = if secs.is_finite() && secs >= 0.0 { secs } else { 0.0 };
        let total_cs = (s * 100.0).floor() as u64;
        let m = total_cs / 6000;
        let rem = total_cs % 6000;
        if sub60_compact && m == 0 {
            if show_ms {
                format!("{:02}.{:02}", rem / 100, rem % 100)
            } else {
                format!("{:02}", rem / 100)
            }
        } else if show_ms {
            format!("{}:{:02}.{:02}", m, rem / 100, rem % 100)
        } else {
            format!("{}:{:02}", m, rem / 100)
        }
    }
}
