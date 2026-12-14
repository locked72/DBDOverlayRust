use std::path::Path;
use std::sync::OnceLock;
use std::time::Instant;
use tiny_skia::{
    Color, FillRule, FilterQuality, GradientStop, LineCap, LineJoin, LinearGradient, Paint,
    Path as SkiaPath, PathBuilder, Pixmap, PixmapPaint, Point, SpreadMode, Stroke, Transform,
};

use crate::capture::Frame;
use crate::config::Config;
use crate::overlay::{draw_text, fill_round_rect, fonts, glass_plate, stroke_round_rect, TextAlign};
use crate::vision::{match_template_ncc, resize_bgra, GrayImage, NccTemplate};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SurvivorHudStatus {
    Other,
    Hooked,
    Dead,
    Dying,
    Carried,
}

impl SurvivorHudStatus {
    pub fn is_down_for_1v1(self) -> bool {
        matches!(
            self,
            SurvivorHudStatus::Dying
                | SurvivorHudStatus::Carried
                | SurvivorHudStatus::Hooked
        )
    }

    #[allow(dead_code)]
    pub fn label(self) -> &'static str {
        self.label_lang(crate::config::UiLang::Ru)
    }

    pub fn label_lang(self, lang: crate::config::UiLang) -> &'static str {
        match (lang, self) {
            (crate::config::UiLang::En, SurvivorHudStatus::Other) => "Active",
            (crate::config::UiLang::En, SurvivorHudStatus::Hooked) => "Hooked",
            (crate::config::UiLang::En, SurvivorHudStatus::Dead) => "Dead",
            (crate::config::UiLang::En, SurvivorHudStatus::Dying) => "Dying",
            (crate::config::UiLang::En, SurvivorHudStatus::Carried) => "Carried",
            (crate::config::UiLang::Ru, SurvivorHudStatus::Other) => "Активен",
            (crate::config::UiLang::Ru, SurvivorHudStatus::Hooked) => "На крюке",
            (crate::config::UiLang::Ru, SurvivorHudStatus::Dead) => "Мёртв",
            (crate::config::UiLang::Ru, SurvivorHudStatus::Dying) => "При смерти",
            (crate::config::UiLang::Ru, SurvivorHudStatus::Carried) => "На плече",
        }
    }
}

#[derive(Debug, Clone, Copy)]
pub struct DsSlotDisplay {
    pub active: bool,
    pub expired: bool,
    pub ds_used: bool,
    pub remaining_sec: f64,
    pub progress_fraction: f64,
    pub last_status: SurvivorHudStatus,
    pub last_score: f32,
}

impl Default for DsSlotDisplay {
    fn default() -> Self {
        Self {
            active: false,
            expired: false,
            ds_used: false,
            remaining_sec: 0.0,
            progress_fraction: 0.0,
            last_status: SurvivorHudStatus::Other,
            last_score: 0.0,
        }
    }
}

pub const REF_HEIGHT: f32 = 1080.0;
pub const REF_PORTRAIT_X: f32 = 128.0;
pub const REF_PORTRAIT_Y: [f32; 4] = [454.0, 543.0, 630.0, 719.0];
pub const REF_LEFT_X: f32 = 43.0;
pub const REF_RIGHT_X: f32 = 290.0;
pub const PATCH_HALF: i32 = 44;
pub const PATCH_SIZE: u32 = 88;
pub const GLYPH_RADIUS: i32 = 38;
pub const GLYPH_WHITE_LEVELS: [u8; 4] = [195, 150, 110, 80];
pub const GLYPH_THRESHOLD: f32 = 0.58;
const HOOKED_HOLD_THRESHOLD: f32 = 0.48;
const HOOKED_TO_OTHER_MIN_MS: u64 = 320;
pub const STABLE_READS: u32 = 2;
pub const EXPIRED_FADE_SEC: f64 = 4.5;
const DS_CARRY_MAX_SEC: f64 = 10.0;
const DS_OBS_FOLLOWUP_SEC: f64 = 1.8;
const DS_USED_CONFIRM_SEC: f64 = 1.2;

const PATCH_SIDE: usize = PATCH_SIZE as usize;

pub struct DsTracker {
    stable: [Option<SurvivorHudStatus>; 4],
    candidate: [Option<SurvivorHudStatus>; 4],
    candidate_since: [Option<Instant>; 4],
    count: [u32; 4],
    started_at: [Option<Instant>; 4],
    ds_used: [bool; 4],
    carried_since: [Option<Instant>; 4],
    carried_was_obsession: [bool; 4],
    pending_ds_obs_check: [Option<Instant>; 4],
    pending_ds_used_confirm: [Option<Instant>; 4],
    was_dying_during_ds: [bool; 4],
    obsession_stable: Option<usize>,
    obsession_cand: Option<usize>,
    obsession_count: u32,
    last_raw: [SurvivorHudStatus; 4],
    last_score: [f32; 4],
    hud_hidden_since: Option<Instant>,
    suppress_unhook_until: Option<Instant>,
    duration_sec: i32,
    pub hud_visible: bool,
    pub any_down_for_1v1: bool,
    pub any_new_down_for_1v1: bool,
}

impl DsTracker {
    pub fn new() -> Self {
        Self {
            stable: [None; 4],
            candidate: [None; 4],
            candidate_since: [None; 4],
            count: [0; 4],
            started_at: [None; 4],
            ds_used: [false; 4],
            carried_since: [None; 4],
            carried_was_obsession: [false; 4],
            pending_ds_obs_check: [None; 4],
            pending_ds_used_confirm: [None; 4],
            was_dying_during_ds: [false; 4],
            obsession_stable: None,
            obsession_cand: None,
            obsession_count: 0,
            last_raw: [SurvivorHudStatus::Other; 4],
            last_score: [0.0; 4],
            hud_hidden_since: None,
            suppress_unhook_until: None,
            duration_sec: 60,
            hud_visible: false,
            any_down_for_1v1: false,
            any_new_down_for_1v1: false,
        }
    }

    pub fn set_duration_sec(&mut self, duration_sec: i32) {
        self.duration_sec = duration_sec.clamp(10, 120);
    }

    pub fn clear(&mut self) {
        self.stable = [None; 4];
        self.candidate = [None; 4];
        self.candidate_since = [None; 4];
        self.count = [0; 4];
        self.started_at = [None; 4];
        self.ds_used = [false; 4];
        self.carried_since = [None; 4];
        self.carried_was_obsession = [false; 4];
        self.pending_ds_obs_check = [None; 4];
        self.pending_ds_used_confirm = [None; 4];
        self.was_dying_during_ds = [false; 4];
        self.obsession_stable = None;
        self.obsession_cand = None;
        self.obsession_count = 0;
        self.last_raw = [SurvivorHudStatus::Other; 4];
        self.last_score = [0.0; 4];
        self.hud_hidden_since = None;
        self.suppress_unhook_until = None;
        self.hud_visible = false;
        self.any_down_for_1v1 = false;
        self.any_new_down_for_1v1 = false;
    }

    fn clear_slot_ds(&mut self, slot: usize) {
        self.started_at[slot] = None;
        self.carried_since[slot] = None;
        self.carried_was_obsession[slot] = false;
        self.pending_ds_obs_check[slot] = None;
        self.pending_ds_used_confirm[slot] = None;
        self.was_dying_during_ds[slot] = false;
    }

    /// Returns which HUD slots are currently believed to be Hooked (used for Stage-2 hold hysteresis).
    pub fn hooked_slots(&self) -> [bool; 4] {
        let mut out = [false; 4];
        for i in 0..4 {
            out[i] = self.stable[i] == Some(SurvivorHudStatus::Hooked)
                || self.last_raw[i] == SurvivorHudStatus::Hooked;
        }
        out
    }

    pub fn trigger_manual(&mut self, slot: usize) {
        if slot < 4 {
            self.clear_slot_ds(slot);
            self.ds_used[slot] = false;
            self.started_at[slot] = Some(Instant::now());
            self.stable[slot] = Some(SurvivorHudStatus::Other);
        }
    }

    pub fn toggle_demo(&mut self, duration_sec: i32) {
        if self.started_at.iter().any(|s| s.is_some()) {
            for slot in 0..4 {
                self.clear_slot_ds(slot);
                self.ds_used[slot] = false;
            }
        } else {
            let now = Instant::now();
            self.ds_used = [false; 4];
            self.started_at[0] = now.checked_sub(std::time::Duration::from_secs(3));
            self.started_at[1] = now.checked_sub(std::time::Duration::from_secs(20));
            self.started_at[2] = now.checked_sub(std::time::Duration::from_secs(44));
            self.started_at[3] = now.checked_sub(std::time::Duration::from_secs(duration_sec as u64 + 2));
        }
    }

    #[allow(dead_code)]
    pub fn update(&mut self, statuses: [SurvivorHudStatus; 4], scores: [f32; 4], hud_visible: bool, auto_ds: bool) {
        self.update_at_ex(Instant::now(), statuses, scores, [false; 4], hud_visible, auto_ds, None);
    }

    #[allow(dead_code)]
    pub fn update_with_obsession(
        &mut self,
        statuses: [SurvivorHudStatus; 4],
        scores: [f32; 4],
        hud_visible: bool,
        auto_ds: bool,
        obsession_slot: Option<usize>,
    ) {
        self.update_at_ex(Instant::now(), statuses, scores, [false; 4], hud_visible, auto_ds, obsession_slot);
    }

    pub fn update_full(
        &mut self,
        statuses: [SurvivorHudStatus; 4],
        scores: [f32; 4],
        occluded: [bool; 4],
        hud_visible: bool,
        auto_ds: bool,
        obsession_slot: Option<usize>,
    ) {
        self.update_at_ex(Instant::now(), statuses, scores, occluded, hud_visible, auto_ds, obsession_slot);
    }

    #[allow(dead_code)]
    pub(crate) fn update_at(
        &mut self,
        now: Instant,
        statuses: [SurvivorHudStatus; 4],
        scores: [f32; 4],
        hud_visible: bool,
        auto_ds: bool,
        obsession_slot: Option<usize>,
    ) {
        self.update_at_ex(now, statuses, scores, [false; 4], hud_visible, auto_ds, obsession_slot);
    }

    pub(crate) fn update_at_ex(
        &mut self,
        now: Instant,
        statuses: [SurvivorHudStatus; 4],
        scores: [f32; 4],
        occluded: [bool; 4],
        hud_visible: bool,
        auto_ds: bool,
        obsession_slot: Option<usize>,
    ) {
        self.hud_visible = hud_visible;
        self.any_new_down_for_1v1 = false;
        if !hud_visible {
            self.candidate = [None; 4];
            self.candidate_since = [None; 4];
            self.count = [0; 4];
            self.obsession_cand = None;
            self.obsession_count = 0;
            self.any_down_for_1v1 = false;
            // Safety-net fallback: MatchState handles explicit Lobby/Endgame cleanup immediately,
            // while raising the internal HUD-hidden wipe to 12s prevents 4.5s-8s Esc menu visits
            // from destroying active 60s DS timers or spent `ds_used` flags mid-match.
            let hidden_since = *self.hud_hidden_since.get_or_insert(now);
            if now.saturating_duration_since(hidden_since) >= std::time::Duration::from_secs(12) {
                self.stable = [None; 4];
                for slot in 0..4 {
                    self.clear_slot_ds(slot);
                    self.ds_used[slot] = false;
                }
                self.obsession_stable = None;
                self.last_raw = [SurvivorHudStatus::Other; 4];
                self.suppress_unhook_until = None;
            }
            return;
        }
        if let Some(hidden_since) = self.hud_hidden_since.take() {
            // If HUD was absent for >= 500ms (e.g. post-match transition / menu), briefly suppress
            // Hooked -> Other DS triggers so an end-of-match sacrifice never spawns a fake 60s DS timer!
            if now.saturating_duration_since(hidden_since) >= std::time::Duration::from_millis(500) {
                self.suppress_unhook_until = Some(now + std::time::Duration::from_millis(1200));
            }
        }

        // Track debounced Obsession slot (2 consistent reads prevents 1-frame noise while reacting in ~250ms)
        let prev_obs_stable = self.obsession_stable;
        if let Some(obs) = obsession_slot.filter(|&s| s < 4) {
            if self.obsession_cand != Some(obs) {
                self.obsession_cand = Some(obs);
                self.obsession_count = 0;
            }
            self.obsession_count += 1;
            if self.obsession_count >= STABLE_READS {
                self.obsession_stable = Some(obs);
            }
        } else {
            self.obsession_cand = None;
            self.obsession_count = 0;
        }
        let obs_just_switched_to = (self.obsession_stable != prev_obs_stable)
            .then_some(self.obsession_stable)
            .flatten();

        let mut newly_downed = false;
        for slot in 0..4 {
            if occluded[slot] {
                // Own overlay genuinely covers this portrait's glyph core -> hold stable state
                // untouched so we NEVER synthesize Other and NEVER start DS while still hooked!
                self.candidate[slot] = None;
                self.candidate_since[slot] = None;
                self.count[slot] = 0;
                continue;
            }
            let st = statuses[slot];
            self.last_raw[slot] = st;
            self.last_score[slot] = scores[slot];

            if self.candidate[slot] != Some(st) {
                self.candidate[slot] = Some(st);
                self.candidate_since[slot] = Some(now);
                self.count[slot] = 0;
            }
            self.count[slot] += 1;
            if self.count[slot] < STABLE_READS || self.stable[slot] == Some(st) {
                continue;
            }
            let first_at = self.candidate_since[slot].unwrap_or(now);
            // Require >= 320ms continuous Other reading before treating Hooked -> Other as a real
            // unhook (prevents 65-260ms Stage-2 Entity claw flickers at fast Pablo scan rate from
            // falsely starting DS while the survivor is still on the hook!).
            if st == SurvivorHudStatus::Other
                && self.stable[slot] == Some(SurvivorHudStatus::Hooked)
                && now.saturating_duration_since(first_at)
                    < std::time::Duration::from_millis(HOOKED_TO_OTHER_MIN_MS)
            {
                continue;
            }
            let prev = self.stable[slot];
            self.stable[slot] = Some(st);

            // Detect genuine NEW survivor down/carry/hook transition (Other -> Dying/Carried/Hooked)
            // Ignoring already-dead slots or transitions between Dying->Carried->Hooked->Dead!
            if matches!(st, SurvivorHudStatus::Dying | SurvivorHudStatus::Carried | SurvivorHudStatus::Hooked)
                && matches!(prev, Some(SurvivorHudStatus::Other))
            {
                newly_downed = true;
            }

            if !auto_ds {
                continue;
            }

            // 1. HOOKED -> OTHER starts DS countdown ONLY if this survivor hasn't already spent DS this match
            //    and we didn't just recover from a >=500ms HUD absence gap (prevents fake end-of-match DS)!
            if st == SurvivorHudStatus::Other && prev == Some(SurvivorHudStatus::Hooked) {
                self.clear_slot_ds(slot);
                let suppressed = self.suppress_unhook_until.is_some_and(|until| now < until);
                if !self.ds_used[slot] && !suppressed {
                    self.started_at[slot] = Some(first_at);
                }
                continue;
            }
            // 2. HOOKED or DEAD ends any active DS countdown AND cancels any pending crossfade `ds_used` confirmation
            if matches!(st, SurvivorHudStatus::Hooked | SurvivorHudStatus::Dead) {
                self.clear_slot_ds(slot);
                continue;
            }
            // Dropping back to Dying cancels any pending `ds_used` confirmation (drop != DS stun)
            if st == SurvivorHudStatus::Dying {
                self.pending_ds_used_confirm[slot] = None;
            }
            // 3. Active DS tracking:
            //    - New Dying/Carried starts are strictly accepted ONLY within `duration_sec` (never
            //      during the post-expiration fade-out seconds `60..64.5`!).
            //    - A pickup that ALREADY began before expiry (`carried_since.is_some()`) retains a
            //      `+3s` completion window so a late DS stun at 59.5s still resolves cleanly.
            let active_dur = std::time::Duration::from_secs(self.duration_sec.max(10) as u64);
            let carry_grace = active_dur + std::time::Duration::from_secs(3);
            let within_active_ds = self.started_at[slot].is_some_and(|st_at| {
                let dt = now.saturating_duration_since(st_at);
                dt <= active_dur || (self.carried_since[slot].is_some() && dt <= carry_grace)
            });
            if within_active_ds {
                match st {
                    SurvivorHudStatus::Dying => {
                        if prev == Some(SurvivorHudStatus::Carried) {
                            // Killer picked up & dropped survivor without DS triggering -> stop timer immediately,
                            // keep `ds_used` false because DS did not proc.
                            self.clear_slot_ds(slot);
                        } else {
                            // Normal down while DS is ticking -> keep counting until picked up
                            self.was_dying_during_ds[slot] = true;
                        }
                    }
                    SurvivorHudStatus::Carried => {
                        self.carried_since[slot] = Some(now);
                        self.carried_was_obsession[slot] =
                            obsession_slot == Some(slot) || self.obsession_stable == Some(slot);
                        self.pending_ds_obs_check[slot] = None;
                        self.pending_ds_used_confirm[slot] = None;
                    }
                    SurvivorHudStatus::Other if prev == Some(SurvivorHudStatus::Carried) => {
                        let carry_sec = self.carried_since[slot]
                            .take()
                            .map(|t| now.saturating_duration_since(t).as_secs_f64())
                            .unwrap_or(0.0);
                        let was_obs = std::mem::take(&mut self.carried_was_obsession[slot]);
                        let obs_now = obsession_slot.or(self.obsession_stable);
                        // Timer stops immediately whether it was DS stun or teammate save / wiggle!
                        self.clear_slot_ds(slot);
                        match obs_now {
                            Some(obs) if obs == slot => {
                                if !was_obs {
                                    // Became brand-new Obsession -> 100% guaranteed DS stun!
                                    self.ds_used[slot] = true;
                                } else if carry_sec <= DS_CARRY_MAX_SEC {
                                    // Already Obsession: confirm survivor stays Other for 1.2s so a brief
                                    // Carried -> Other -> Hooked hooking-animation crossfade never locks `ds_used`!
                                    self.pending_ds_used_confirm[slot] = Some(now);
                                }
                            }
                            Some(_) => {
                                // Obsession currently on another survivor: watch 1.8s in case claws animate slightly late.
                                // If claws switch to `slot` -> mark `ds_used = true`; otherwise it was a flashlight/pallet save.
                                if carry_sec <= DS_CARRY_MAX_SEC {
                                    self.pending_ds_obs_check[slot] = Some(now);
                                }
                            }
                            None => {
                                if carry_sec <= DS_CARRY_MAX_SEC {
                                    // Obsession unknown: confirm survivor stays Other for 1.2s (cancels if Hooked/Dead/Dying).
                                    self.pending_ds_used_confirm[slot] = Some(now);
                                }
                            }
                        }
                    }
                    _ => {}
                }
            }
        }

        // Delayed Obsession animation follow-up + crossfade-safe `ds_used` confirmation + missed brief Carried:
        if auto_ds {
            for slot in 0..4 {
                if let Some(confirm_at) = self.pending_ds_used_confirm[slot] {
                    if self.stable[slot] != Some(SurvivorHudStatus::Other) {
                        self.pending_ds_used_confirm[slot] = None;
                    } else if now.saturating_duration_since(confirm_at).as_secs_f64() >= DS_USED_CONFIRM_SEC {
                        self.ds_used[slot] = true;
                        self.pending_ds_used_confirm[slot] = None;
                    }
                }
                if let Some(pending_at) = self.pending_ds_obs_check[slot] {
                    if obsession_slot == Some(slot) || self.obsession_stable == Some(slot) {
                        self.ds_used[slot] = true;
                        self.pending_ds_obs_check[slot] = None;
                        continue;
                    }
                    if now.saturating_duration_since(pending_at).as_secs_f64() > DS_OBS_FOLLOWUP_SEC {
                        self.pending_ds_obs_check[slot] = None;
                    }
                }
                let active_dur = std::time::Duration::from_secs(self.duration_sec.max(10) as u64);
                let carry_grace = active_dur + std::time::Duration::from_secs(3);
                let within_obs_ds = self.started_at[slot].is_some_and(|st_at| {
                    let dt = now.saturating_duration_since(st_at);
                    dt <= active_dur || (self.was_dying_during_ds[slot] && self.carried_since[slot].is_some() && dt <= carry_grace)
                });
                if within_obs_ds
                    && obs_just_switched_to == Some(slot)
                    && self.stable[slot] == Some(SurvivorHudStatus::Other)
                    && self.was_dying_during_ds[slot]
                {
                    self.clear_slot_ds(slot);
                    self.ds_used[slot] = true;
                }
            }
        }

        self.any_new_down_for_1v1 = newly_downed;
        self.any_down_for_1v1 = self
            .stable
            .iter()
            .flatten()
            .any(|s| s.is_down_for_1v1());
    }

    /// Read-only snapshot for GUI display (NEVER mutates `started_at`, preventing GUI/engine race!)
    pub fn display_readonly(&self, duration_sec: i32) -> [DsSlotDisplay; 4] {
        let active_sec = (duration_sec as f64).max(10.0);
        let mut out = [DsSlotDisplay::default(); 4];
        for slot in 0..4 {
            out[slot].last_status = self.stable[slot].unwrap_or(self.last_raw[slot]);
            out[slot].last_score = self.last_score[slot];
            out[slot].ds_used = self.ds_used[slot];
            if let Some(st) = self.started_at[slot] {
                let elapsed = st.elapsed().as_secs_f64();
                if elapsed < active_sec {
                    out[slot].active = true;
                    out[slot].expired = false;
                    out[slot].remaining_sec = (active_sec - elapsed).max(0.0);
                    out[slot].progress_fraction = (elapsed / active_sec).clamp(0.0, 1.0);
                } else if elapsed < active_sec + EXPIRED_FADE_SEC {
                    out[slot].active = true;
                    out[slot].expired = true;
                    out[slot].remaining_sec = 0.0;
                    out[slot].progress_fraction = (1.0 - (elapsed - active_sec) / EXPIRED_FADE_SEC).clamp(0.0, 1.0);
                }
            }
        }
        out
    }

    pub fn display(&mut self, duration_sec: i32) -> [DsSlotDisplay; 4] {
        let active_sec = (duration_sec as f64).max(10.0);
        let mut out = [DsSlotDisplay::default(); 4];
        for slot in 0..4 {
            out[slot].last_status = self.stable[slot].unwrap_or(self.last_raw[slot]);
            out[slot].last_score = self.last_score[slot];
            out[slot].ds_used = self.ds_used[slot];
            if let Some(st) = self.started_at[slot] {
                let elapsed = st.elapsed().as_secs_f64();
                if elapsed < active_sec {
                    out[slot].active = true;
                    out[slot].expired = false;
                    out[slot].remaining_sec = (active_sec - elapsed).max(0.0);
                    out[slot].progress_fraction = (elapsed / active_sec).clamp(0.0, 1.0);
                } else if elapsed < active_sec + EXPIRED_FADE_SEC {
                    out[slot].active = true;
                    out[slot].expired = true;
                    out[slot].remaining_sec = 0.0;
                    out[slot].progress_fraction = (1.0 - (elapsed - active_sec) / EXPIRED_FADE_SEC).clamp(0.0, 1.0);
                } else {
                    self.clear_slot_ds(slot);
                }
            }
        }
        out
    }

    pub fn any_active(&self) -> bool {
        self.any_active_for(self.duration_sec)
    }

    pub fn any_active_for(&self, duration_sec: i32) -> bool {
        let cutoff = (duration_sec as f64).max(10.0) + EXPIRED_FADE_SEC;
        self.started_at
            .iter()
            .any(|s| s.is_some_and(|st| st.elapsed().as_secs_f64() < cutoff))
    }

    /// True if DS currently has ANY visible runtime state (active timer OR a Hooked survivor badge).
    pub fn has_visible_state(&self) -> bool {
        self.any_active()
            || self
                .stable
                .iter()
                .enumerate()
                .any(|(i, s)| *s == Some(SurvivorHudStatus::Hooked) && !self.ds_used[i])
    }

    /// True if DS carries ANY per-match state that should be wiped on Lobby/Endgame
    /// (including spent `ds_used` flags, latched slot statuses, or Obsession tracking).
    pub fn has_any_match_state(&self) -> bool {
        self.has_visible_state()
            || self.ds_used.iter().any(|&used| used)
            || self.stable.iter().any(|s| s.is_some())
            || self.obsession_stable.is_some()
    }

    #[cfg(test)]
    pub(crate) fn mark_ds_used_for_test(&mut self, slot: usize) {
        self.ds_used[slot] = true;
    }

    /// True when the gameplay HUD has been absent for at least `dur` (used to hide DS promptly at match end).
    pub fn hud_hidden_for(&self, dur: std::time::Duration) -> bool {
        !self.hud_visible
            && self
                .hud_hidden_since
                .is_some_and(|since| since.elapsed() >= dur)
    }

    /// Signature of all visible DS/HUD slot states so engine immediately redraws on HOOK / status changes!
    pub fn state_signature(&self) -> u64 {
        let mut sig = if self.hud_visible { 1u64 } else { 0u64 };
        for i in 0..4 {
            let st_code = match self.stable[i] {
                None => 0u64,
                Some(SurvivorHudStatus::Other) => 1,
                Some(SurvivorHudStatus::Hooked) => 2,
                Some(SurvivorHudStatus::Dying) => 3,
                Some(SurvivorHudStatus::Carried) => 4,
                Some(SurvivorHudStatus::Dead) => 5,
            };
            let act = if self.started_at[i].is_some() { 1u64 } else { 0u64 };
            let used = if self.ds_used[i] { 1u64 } else { 0u64 };
            sig = (sig << 5) | (st_code << 2) | (used << 1) | act;
        }
        sig
    }

    /// Returns which HUD portrait slots are currently occluded by white status glyphs (Hooked/Dying/Carried/Dead)
    pub fn occluded_slots(&self) -> [bool; 4] {
        let mut out = [false; 4];
        for i in 0..4 {
            out[i] = self.last_raw[i] != SurvivorHudStatus::Other
                || self.stable[i].is_some_and(|st| st != SurvivorHudStatus::Other);
        }
        out
    }
}

pub struct HudGlyphDetector {
    templates: [(SurvivorHudStatus, Option<GlyphTemplate>); 4],
    inside_circle: Vec<bool>,
}

struct GlyphTemplate {
    ncc: NccTemplate,
    binary: Option<BinaryGlyph>,
}

impl GlyphTemplate {
    fn load(path: &Path) -> Option<Self> {
        let bytes = std::fs::read(path).ok()?;
        let image = image::load_from_memory(&bytes).ok()?.to_luma8();
        Self::from_gray(&GrayImage {
            width: image.width(),
            height: image.height(),
            data: image.into_raw(),
        })
    }

    fn from_gray(image: &GrayImage) -> Option<Self> {
        let ncc = NccTemplate::from_gray(image)?;
        let binary = BinaryGlyph::from_gray(image);
        Some(Self { ncc, binary })
    }
}

struct BinaryGlyph {
    width: usize,
    rows: Vec<u64>,
    foreground: u32,
}

impl BinaryGlyph {
    fn from_gray(image: &GrayImage) -> Option<Self> {
        let width = image.width as usize;
        if width == 0 || width > PATCH_SIDE.min(u64::BITS as usize)
            || image.height == 0 || image.height as usize > PATCH_SIDE
        {
            return None;
        }
        let low = *image.data.iter().min()?;
        let high = *image.data.iter().max()?;
        if low == high || image.data.iter().any(|&v| v != low && v != high) {
            return None;
        }
        let rows: Vec<u64> = image.data.chunks_exact(width).map(|row| {
            row.iter().enumerate().fold(0, |bits, (x, &v)| bits | (u64::from(v == high) << x))
        }).collect();
        let foreground = rows.iter().map(|row| row.count_ones()).sum();
        Some(Self { width, rows, foreground })
    }

    fn best_score(&self, patch: &[u128; PATCH_SIDE]) -> f32 {
        let area = (self.width * self.rows.len()) as u32;
        let template_variance = self.foreground * (area - self.foreground);
        let window_mask = u64::MAX >> (u64::BITS as usize - self.width);
        let mut best = -1.0f32;
        for rows in patch.windows(self.rows.len()) {
            let mut row_or = 0u128;
            for &r in rows {
                row_or |= r;
            }
            if row_or == 0 {
                continue;
            }
            for x in 0..=PATCH_SIDE - self.width {
                if (((row_or >> x) as u64) & window_mask) == 0 {
                    continue;
                }
                let mut foreground = 0;
                let mut overlap = 0;
                for (&patch_row, &glyph_row) in rows.iter().zip(&self.rows) {
                    let window = ((patch_row >> x) as u64) & window_mask;
                    foreground += window.count_ones();
                    overlap += (window & glyph_row).count_ones();
                }
                if foreground == 0 || foreground == area {
                    continue;
                }
                // Normalized correlation for two binary images expressed as pixel counts.
                let covariance = (overlap * area) as i32 - (foreground * self.foreground) as i32;
                let variance = (foreground * (area - foreground)) as f32 * template_variance as f32;
                best = best.max(covariance as f32 / variance.sqrt());
            }
        }
        best
    }
}

impl HudGlyphDetector {
    pub fn load(assets_dir: &Path) -> Self {
        let dir = assets_dir.join("ui").join("killer_hud");
        let mut inside_circle = vec![false; (PATCH_SIZE * PATCH_SIZE) as usize];
        let r2 = GLYPH_RADIUS * GLYPH_RADIUS;
        for y in 0..PATCH_SIZE as i32 {
            for x in 0..PATCH_SIZE as i32 {
                let dx = x - PATCH_HALF;
                let dy = y - PATCH_HALF;
                inside_circle[(y as u32 * PATCH_SIZE + x as u32) as usize] = dx * dx + dy * dy <= r2;
            }
        }
        Self {
            templates: [
                (SurvivorHudStatus::Hooked, GlyphTemplate::load(&dir.join("hooked.png"))),
                (SurvivorHudStatus::Dead, GlyphTemplate::load(&dir.join("dead.png"))),
                (SurvivorHudStatus::Dying, GlyphTemplate::load(&dir.join("dying.png"))),
                (SurvivorHudStatus::Carried, GlyphTemplate::load(&dir.join("carried.png"))),
            ],
            inside_circle,
        }
    }

    pub fn templates_count(&self) -> usize {
        self.templates.iter().filter(|(_, template)| template.is_some()).count()
    }

    pub fn scan_frame(
        &self,
        frame: &Frame,
        hud_scale_pct: i32,
    ) -> ([SurvivorHudStatus; 4], [f32; 4], bool) {
        let (statuses, scores, hud_vis, _) = self.scan_frame_with_strength(frame, hud_scale_pct);
        (statuses, scores, hud_vis)
    }

    pub fn scan_frame_with_strength(
        &self,
        frame: &Frame,
        hud_scale_pct: i32,
    ) -> ([SurvivorHudStatus; 4], [f32; 4], bool, bool) {
        self.scan_frame_with_strength_masked(frame, hud_scale_pct, &[])
    }

    /// Scans HUD status glyphs & survivor nickname strips while ignoring pixels inside our own
    /// visible capture-included overlays (`excluded_rects` in frame-local pixel coordinates) so
    /// right-of-avatar Teammate Perks / DS overlays can NEVER spoof a live HUD in lobby or post-match!
    /// Detects which of the 4 survivor HUD slots currently wears the white Obsession claws/brackets.
    /// Compares symmetric left+right white claw arcs (`r = 37..47 px`) against top/bottom background
    /// across all 4 slots and returns `Some(slot)` only when one slot clearly dominates.
    #[allow(dead_code)]
    pub fn detect_obsession_slot(&self, frame: &Frame, hud_scale_pct: i32) -> Option<usize> {
        self.detect_obsession_slot_masked(frame, hud_scale_pct, &[])
    }

    pub fn detect_obsession_slot_masked(
        &self,
        frame: &Frame,
        hud_scale_pct: i32,
        excluded_rects: &[(i32, i32, i32, i32)],
    ) -> Option<usize> {
        if !frame.is_valid() {
            return None;
        }
        let res_k = frame.height as f32 / REF_HEIGHT;
        let hud_s = (hud_scale_pct as f32 / 100.0).clamp(0.65, 1.15);
        let h_scale = res_k * hud_s;
        let px = (REF_PORTRAIT_X * h_scale).round() as i32;
        let anchor_y = 1075.0f32;

        let mut scores = [0.0f32; 4];
        const OBS_HALF: f32 = 48.0;
        const OBS_SIZE: u32 = 96;
        let obs_half = (OBS_HALF * h_scale).round().max(12.0) as i32;
        for slot in 0..4 {
            let py_1080 = anchor_y - hud_s * (anchor_y - REF_PORTRAIT_Y[slot]);
            let py = (py_1080 * res_k).round() as i32;
            let patch_raw = frame.crop(px - obs_half, py - obs_half, obs_half * 2, obs_half * 2);
            if !patch_raw.is_valid() {
                continue;
            }
            let p_ox = patch_raw.origin_x - frame.origin_x;
            let p_oy = patch_raw.origin_y - frame.origin_y;
            let p_w = patch_raw.width;
            let p_h = patch_raw.height;
            let patch = if p_w != OBS_SIZE || p_h != OBS_SIZE {
                resize_bgra(&patch_raw, OBS_SIZE, OBS_SIZE)
            } else {
                patch_raw
            };
            scores[slot] = obsession_bracket_score_masked(&patch, p_ox, p_oy, p_w, p_h, excluded_rects);
        }

        select_obsession_slot(scores)
    }

    /// Detects a live 1-survivor match HUD (1v1 as Survivor, where only slot 0 exists so the
    /// 3-slot public-match quorum never triggers): requires slot-0 portrait contrast + slot-0
    /// nickname text strokes AND bottom-left generator/objective counter strokes, rejecting Lobby/Bloodweb!
    pub fn has_single_survivor_hud(
        &self,
        frame: &Frame,
        hud_scale_pct: i32,
        excluded_rects: &[(i32, i32, i32, i32)],
    ) -> bool {
        if !frame.is_valid() {
            return false;
        }
        let is_excluded = |fx: i32, fy: i32| -> bool {
            excluded_rects
                .iter()
                .any(|&(rx, ry, rw, rh)| fx >= rx && fx < rx + rw && fy >= ry && fy < ry + rh)
        };
        let res_k = frame.height as f32 / REF_HEIGHT;
        let hud_s = (hud_scale_pct as f32 / 100.0).clamp(0.65, 1.15);
        let h_scale = res_k * hud_s;
        let anchor_y = 1075.0f32;

        // 1. Slot 0 portrait contrast check
        let half = (PATCH_HALF as f32 * h_scale).round().max(10.0) as i32;
        let px = (REF_PORTRAIT_X * h_scale).round() as i32;
        let py_1080 = anchor_y - hud_s * (anchor_y - REF_PORTRAIT_Y[0]);
        let py = (py_1080 * res_k).round() as i32;
        let patch_raw = frame.crop(px - half, py - half, half * 2, half * 2);
        if !patch_raw.is_valid() {
            return false;
        }
        let patch = if patch_raw.width != PATCH_SIZE || patch_raw.height != PATCH_SIZE {
            resize_bgra(&patch_raw, PATCH_SIZE, PATCH_SIZE)
        } else {
            patch_raw
        };
        let (mut p_sum, mut p_sq, mut p_cnt, mut p_min, mut p_max) = (0.0f64, 0.0f64, 0u32, 255u8, 0u8);
        let (mut l_sum, mut l_sq, mut l_cnt) = (0.0f64, 0.0f64, 0u32);
        let (mut r_sum, mut r_sq, mut r_cnt) = (0.0f64, 0.0f64, 0u32);
        for sy in (8..PATCH_SIZE.saturating_sub(8)).step_by(4) {
            for sx in (8..PATCH_SIZE.saturating_sub(8)).step_by(4) {
                let (b, g, r) = patch.pixel_bgr(sx, sy);
                let luma = ((u16::from(b) * 29 + u16::from(g) * 150 + u16::from(r) * 77) >> 8) as u8;
                p_min = p_min.min(luma);
                p_max = p_max.max(luma);
                let lf = f64::from(luma);
                p_sum += lf;
                p_sq += lf * lf;
                p_cnt += 1;
                if sx < PATCH_SIZE / 2 {
                    l_sum += lf;
                    l_sq += lf * lf;
                    l_cnt += 1;
                } else {
                    r_sum += lf;
                    r_sq += lf * lf;
                    r_cnt += 1;
                }
            }
        }
        if p_cnt < 16 || l_cnt < 8 || r_cnt < 8 {
            return false;
        }
        let p_mean = p_sum / f64::from(p_cnt);
        let p_std = (p_sq / f64::from(p_cnt) - p_mean * p_mean).max(0.0).sqrt();
        let l_mean = l_sum / f64::from(l_cnt);
        let l_std = (l_sq / f64::from(l_cnt) - l_mean * l_mean).max(0.0).sqrt();
        let r_mean = r_sum / f64::from(r_cnt);
        let r_std = (r_sq / f64::from(r_cnt) - r_mean * r_mean).max(0.0).sqrt();
        // Real portraits are centered at `x = 128` (both left & right halves carry facial/ring contrast),
        // rejecting off-center DBD Lobby sidebar icons (`x = 55..112`) overlapping only the left edge!
        if !(p_std >= 18.0 && l_std >= 13.0 && r_std >= 13.0 && p_min <= 145 && p_max >= 90) {
            return false;
        }

        // 2. Slot 0 nickname strip check (bright/stroke text + vertical text edges)
        let v_step = (3.0 * h_scale).round().clamp(2.0, 5.0) as u32;
        let nx0 = (178.0 * h_scale).round() as i32;
        let nw = (108.0 * h_scale).round().max(24.0) as i32;
        let ny = ((py_1080 + 13.0 * hud_s) * res_k).round() as i32;
        let nh = (26.0 * h_scale).round().max(8.0) as i32;
        let strip = frame.crop(nx0, ny - nh / 2, nw, nh);
        if !strip.is_valid() {
            return false;
        }
        let s_x0 = strip.origin_x - frame.origin_x;
        let s_y0 = strip.origin_y - frame.origin_y;
        let (mut bright_px, mut gray_px, mut dark_px, mut edge_px, mut unmasked_px) = (0u32, 0u32, 0u32, 0u32, 0u32);
        for (y, row) in strip.rows().enumerate() {
            let y_u = y as u32;
            let fy = s_y0 + y as i32;
            let can_v = y_u >= v_step && y_u + v_step < strip.height;
            for (x, p) in row.chunks_exact(4).enumerate() {
                let fx = s_x0 + x as i32;
                if is_excluded(fx, fy) {
                    continue;
                }
                unmasked_px += 1;
                let min_c = p[0].min(p[1]).min(p[2]);
                let max_c = p[0].max(p[1]).max(p[2]);
                let luma = ((u16::from(p[0]) * 29 + u16::from(p[1]) * 150 + u16::from(p[2]) * 77) >> 8) as u8;
                let chroma = max_c - min_c;
                if min_c > 175 || (luma >= 188 && chroma <= 78) {
                    bright_px += 1;
                } else if (min_c >= 125 && chroma <= 48) || (luma >= 136 && chroma <= 72) {
                    gray_px += 1;
                } else if max_c < 125 || luma < 118 {
                    dark_px += 1;
                }
                if can_v {
                    let (ub, ug, ur) = strip.pixel_bgr(x as u32, y_u - v_step);
                    let (db, dg, dr) = strip.pixel_bgr(x as u32, y_u + v_step);
                    let up = ((u16::from(ub) * 29 + u16::from(ug) * 150 + u16::from(ur) * 77) >> 8) as u8;
                    let dn = ((u16::from(db) * 29 + u16::from(dg) * 150 + u16::from(dr) * 77) >> 8) as u8;
                    let bright_tone = (min_c >= 96 && chroma <= 65) || (luma >= 104 && chroma <= 82);
                    if (bright_tone && luma >= up.saturating_add(24) && luma >= dn.saturating_add(24))
                        || (luma <= 155 && up >= luma.saturating_add(22) && dn >= luma.saturating_add(22))
                    {
                        edge_px += 1;
                    }
                }
            }
        }
        if unmasked_px < 40 {
            return false;
        }
        let denom = unmasked_px as f32;
        let b_frac = bright_px as f32 / denom;
        let g_frac = (bright_px + gray_px) as f32 / denom;
        let d_frac = dark_px as f32 / denom;
        let e_frac = edge_px as f32 / denom;
        let has_slot0_name = (0.003..=0.38).contains(&e_frac)
            && (((0.004..=0.65).contains(&b_frac) && (d_frac >= 0.06 || e_frac >= 0.005))
                || ((0.008..=0.55).contains(&g_frac) && (0.14..=0.98).contains(&d_frac)));
        if !has_slot0_name {
            return false;
        }

        // 3. Bottom-left generator objective counter strip (anchored identically to Killer hook counter
        //    at `x = 65..195, y = 788..868` in 1080p) must exhibit crisp HUD icon/digit strokes!
        let gx0 = (65.0 * h_scale).round() as i32;
        let gw = (130.0 * h_scale).round().max(32.0) as i32;
        let gy_1080 = anchor_y - hud_s * (anchor_y - 828.0);
        let gy = (gy_1080 * res_k).round() as i32;
        let gh = (76.0 * h_scale).round().max(24.0) as i32;
        let gen_roi = frame.crop(gx0, gy - gh / 2, gw, gh);
        if !gen_roi.is_valid() {
            return false;
        }
        let mut g_edges = 0u32;
        let mut g_total = 0u32;
        let g_step = v_step.max(2);
        for y in g_step..gen_roi.height.saturating_sub(g_step) {
            for x in 0..gen_roi.width {
                g_total += 1;
                let (b, g, r) = gen_roi.pixel_bgr(x, y);
                let min_c = b.min(g).min(r);
                let max_c = b.max(g).max(r);
                let luma = ((u16::from(b) * 29 + u16::from(g) * 150 + u16::from(r) * 77) >> 8) as u8;
                let chroma = max_c - min_c;
                let (ub, ug, ur) = gen_roi.pixel_bgr(x, y - g_step);
                let (db, dg, dr) = gen_roi.pixel_bgr(x, y + g_step);
                let up = ((u16::from(ub) * 29 + u16::from(ug) * 150 + u16::from(ur) * 77) >> 8) as u8;
                let dn = ((u16::from(db) * 29 + u16::from(dg) * 150 + u16::from(dr) * 77) >> 8) as u8;
                if ((min_c >= 120 && chroma <= 65) && luma >= up.saturating_add(24) && luma >= dn.saturating_add(24))
                    || (luma <= 140 && up >= luma.saturating_add(22) && dn >= luma.saturating_add(22))
                {
                    g_edges += 1;
                }
            }
        }
        g_total >= 100 && (0.008..=0.42).contains(&(g_edges as f32 / g_total as f32))
    }

    pub fn scan_frame_with_strength_masked(
        &self,
        frame: &Frame,
        hud_scale_pct: i32,
        excluded_rects: &[(i32, i32, i32, i32)],
    ) -> ([SurvivorHudStatus; 4], [f32; 4], bool, bool) {
        let (statuses, scores, _occluded, hud_visible, strong_in_match_hud, _, _) =
            self.scan_frame_metrics(frame, hud_scale_pct, excluded_rects, [false; 4]);
        (statuses, scores, hud_visible, strong_in_match_hud)
    }

    pub fn scan_frame_with_strength_masked_ex(
        &self,
        frame: &Frame,
        hud_scale_pct: i32,
        excluded_rects: &[(i32, i32, i32, i32)],
        prev_hooked: [bool; 4],
    ) -> ([SurvivorHudStatus; 4], [f32; 4], [bool; 4], bool, bool) {
        let (statuses, scores, occluded, hud_visible, strong_in_match_hud, _, _) =
            self.scan_frame_metrics(frame, hud_scale_pct, excluded_rects, prev_hooked);
        (statuses, scores, occluded, hud_visible, strong_in_match_hud)
    }

    pub fn scan_frame_with_portraits_masked_ex(
        &self,
        frame: &Frame,
        hud_scale_pct: i32,
        excluded_rects: &[(i32, i32, i32, i32)],
        prev_hooked: [bool; 4],
    ) -> ([SurvivorHudStatus; 4], [f32; 4], [bool; 4], bool, bool, u8) {
        let (statuses, scores, occluded, hud_visible, strong_in_match_hud, _, portrait_slots) =
            self.scan_frame_metrics(frame, hud_scale_pct, excluded_rects, prev_hooked);
        (statuses, scores, occluded, hud_visible, strong_in_match_hud, portrait_slots)
    }

    /// Ultra-lightweight (<0.1ms) single-slot glyph classification for intermediate 65ms Pablo chase
    /// ticks so `ChaseDetector::update_with_health` always receives a fresh live slot-0 health status
    /// without replaying stale cached statuses or scanning all 4 slots + nickname strips.
    pub fn classify_slot0_masked(
        &self,
        frame: &Frame,
        hud_scale_pct: i32,
        excluded_rects: &[(i32, i32, i32, i32)],
        prev_hooked: bool,
    ) -> SurvivorHudStatus {
        if !frame.is_valid() {
            return SurvivorHudStatus::Other;
        }
        let res_k = frame.height as f32 / REF_HEIGHT;
        let hud_s = (hud_scale_pct as f32 / 100.0).clamp(0.65, 1.15);
        let h_scale = res_k * hud_s;
        let half = (PATCH_HALF as f32 * h_scale).round().max(10.0) as i32;
        let px = (REF_PORTRAIT_X * h_scale).round() as i32;
        let anchor_y = 1075.0f32;
        let py_1080 = anchor_y - hud_s * (anchor_y - REF_PORTRAIT_Y[0]);
        let py = (py_1080 * res_k).round() as i32;
        let patch_raw = frame.crop(px - half, py - half, half * 2, half * 2);
        if !patch_raw.is_valid() {
            return SurvivorHudStatus::Other;
        }
        let p_ox = patch_raw.origin_x - frame.origin_x;
        let p_oy = patch_raw.origin_y - frame.origin_y;
        let p_w = patch_raw.width;
        let p_h = patch_raw.height;
        let patch_has_occ = excluded_rects.iter().any(|&(rx, ry, rw, rh)| {
            p_ox < rx + rw && p_ox + p_w as i32 > rx && p_oy < ry + rh && p_oy + p_h as i32 > ry
        });
        let mut allowed_vec: Option<Vec<bool>> = None;
        if patch_has_occ {
            let mut allowed = vec![false; PATCH_SIDE * PATCH_SIDE];
            let sx_k = p_w as f32 / PATCH_SIZE as f32;
            let sy_k = p_h as f32 / PATCH_SIZE as f32;
            let mut core_total = 0u32;
            let mut core_excluded = 0u32;
            for sy in 0..PATCH_SIDE {
                let dy = sy as i32 - PATCH_HALF;
                let fy = p_oy + ((sy as f32 + 0.5) * sy_k) as i32;
                let row_base = sy * PATCH_SIDE;
                for sx in 0..PATCH_SIDE {
                    let idx = row_base + sx;
                    if !self.inside_circle[idx] {
                        continue;
                    }
                    let dx = sx as i32 - PATCH_HALF;
                    let fx = p_ox + ((sx as f32 + 0.5) * sx_k) as i32;
                    let is_occ = excluded_rects
                        .iter()
                        .any(|&(rx, ry, rw, rh)| fx >= rx && fx < rx + rw && fy >= ry && fy < ry + rh);
                    if dx * dx + dy * dy <= (PATCH_HALF - 4) * (PATCH_HALF - 4) {
                        core_total += 1;
                        if is_occ {
                            core_excluded += 1;
                        }
                    }
                    allowed[idx] = !is_occ;
                }
            }
            if core_total > 0 && core_excluded * 100 >= core_total * 55 {
                return SurvivorHudStatus::Other;
            }
            allowed_vec = Some(allowed);
        }
        let patch = if p_w != PATCH_SIZE || p_h != PATCH_SIZE {
            resize_bgra(&patch_raw, PATCH_SIZE, PATCH_SIZE)
        } else {
            patch_raw
        };
        let mask_opt = allowed_vec.as_deref();
        let (mut st, sc, mut hooked_sc) = self.classify_patch_masked(&patch, mask_opt);
        if st == SurvivorHudStatus::Other {
            let (rst, rsc, rhook) = self.classify_patch_reshade_fallback_masked(
                &patch,
                mask_opt,
                sc >= 0.30 || hooked_sc >= 0.28 || prev_hooked,
            );
            hooked_sc = hooked_sc.max(rhook);
            if rst != SurvivorHudStatus::Other && rsc > sc {
                st = rst;
            }
        }
        if st == SurvivorHudStatus::Other && prev_hooked && hooked_sc >= HOOKED_HOLD_THRESHOLD {
            st = SurvivorHudStatus::Hooked;
        }
        st
    }

    fn scan_frame_metrics(
        &self,
        frame: &Frame,
        hud_scale_pct: i32,
        excluded_rects: &[(i32, i32, i32, i32)],
        prev_hooked: [bool; 4],
    ) -> ([SurvivorHudStatus; 4], [f32; 4], [bool; 4], bool, bool, u8, u8) {
        let mut statuses = [SurvivorHudStatus::Other; 4];
        let mut scores = [0.0f32; 4];
        let mut slot_occluded = [false; 4];
        if !frame.is_valid() {
            return (statuses, scores, slot_occluded, false, false, 0, 0);
        }
        let is_excluded = |fx: i32, fy: i32| -> bool {
            excluded_rects
                .iter()
                .any(|&(rx, ry, rw, rh)| fx >= rx && fx < rx + rw && fy >= ry && fy < ry + rh)
        };
        let rect_overlaps_excluded = |x0: i32, y0: i32, w: i32, h: i32| -> bool {
            excluded_rects
                .iter()
                .any(|&(rx, ry, rw, rh)| x0 < rx + rw && x0 + w > rx && y0 < ry + rh && y0 + h > ry)
        };

        let res_k = frame.height as f32 / REF_HEIGHT;
        let hud_s = (hud_scale_pct as f32 / 100.0).clamp(0.65, 1.15);
        let h_scale = res_k * hud_s;
        let half = (PATCH_HALF as f32 * h_scale).round().max(10.0) as i32;
        let px = (REF_PORTRAIT_X * h_scale).round() as i32;
        let anchor_y = 1075.0f32;

        let mut bright_names = 0u8;
        let mut gray_names = 0u8;
        let mut stroke_names = 0u8;
        let mut edge_names = 0u8;
        let mut occluded_name_strips = 0u8;
        let mut portrait_slots = 0u8;
        let v_step = (3.0 * h_scale).round().clamp(2.0, 5.0) as u32;
        for slot in 0..4 {
            let py_1080 = anchor_y - hud_s * (anchor_y - REF_PORTRAIT_Y[slot]);
            let py = (py_1080 * res_k).round() as i32;
            let patch_x0 = px - half;
            let patch_y0 = py - half;
            let patch_raw = frame.crop(patch_x0, patch_y0, half * 2, half * 2);
            if patch_raw.is_valid() {
                let p_ox = patch_raw.origin_x - frame.origin_x;
                let p_oy = patch_raw.origin_y - frame.origin_y;
                let p_w = patch_raw.width;
                let p_h = patch_raw.height;
                let patch_has_occ = rect_overlaps_excluded(p_ox, p_oy, p_w as i32, p_h as i32);
                let mut allowed_vec: Option<Vec<bool>> = None;
                let mut core_total = 0u32;
                let mut core_excluded = 0u32;
                if patch_has_occ {
                    let mut allowed = vec![false; PATCH_SIDE * PATCH_SIDE];
                    let sx_k = p_w as f32 / PATCH_SIZE as f32;
                    let sy_k = p_h as f32 / PATCH_SIZE as f32;
                    for sy in 0..PATCH_SIDE {
                        let dy = sy as i32 - PATCH_HALF;
                        let fy = p_oy + ((sy as f32 + 0.5) * sy_k) as i32;
                        let row_base = sy * PATCH_SIDE;
                        for sx in 0..PATCH_SIDE {
                            let idx = row_base + sx;
                            if !self.inside_circle[idx] {
                                continue;
                            }
                            let dx = sx as i32 - PATCH_HALF;
                            let in_core = dx * dx + dy * dy <= 26 * 26;
                            let fx = p_ox + ((sx as f32 + 0.5) * sx_k) as i32;
                            let excl = is_excluded(fx, fy);
                            if in_core {
                                core_total += 1;
                                if excl {
                                    core_excluded += 1;
                                }
                            }
                            allowed[idx] = !excl;
                        }
                    }
                    allowed_vec = Some(allowed);
                }
                if patch_has_occ && core_total > 0 && core_excluded * 4 > core_total {
                    // > 25% of the inner glyph core is genuinely occluded by our own overlay!
                    slot_occluded[slot] = true;
                } else {
                    let patch = if p_w != PATCH_SIZE || p_h != PATCH_SIZE {
                        resize_bgra(&patch_raw, PATCH_SIZE, PATCH_SIZE)
                    } else {
                        patch_raw
                    };
                    let mask_opt = allowed_vec.as_deref();
                    // Quick centered portrait contrast check: real survivor portraits have facial/ring
                    // contrast on BOTH left & right halves centered at `x = 128`, rejecting off-center
                    // DBD Lobby sidebar icons (`x = 55..112`) that only clip the left 25% of the patch!
                    let mut p_sum = 0.0f64;
                    let mut p_sq = 0.0f64;
                    let mut p_cnt = 0u32;
                    let mut l_sum = 0.0f64;
                    let mut l_sq = 0.0f64;
                    let mut l_cnt = 0u32;
                    let mut r_sum = 0.0f64;
                    let mut r_sq = 0.0f64;
                    let mut r_cnt = 0u32;
                    let mut p_min = 255u8;
                    let mut p_max = 0u8;
                    for sy in (8..PATCH_SIZE.saturating_sub(8)).step_by(4) {
                        for sx in (8..PATCH_SIZE.saturating_sub(8)).step_by(4) {
                            let idx = (sy as usize) * PATCH_SIDE + sx as usize;
                            if let Some(m) = mask_opt {
                                if !m[idx] {
                                    continue;
                                }
                            }
                            let (b, g, r) = patch.pixel_bgr(sx, sy);
                            let luma = ((u16::from(b) * 29 + u16::from(g) * 150 + u16::from(r) * 77) >> 8) as u8;
                            p_min = p_min.min(luma);
                            p_max = p_max.max(luma);
                            let lf = f64::from(luma);
                            p_sum += lf;
                            p_sq += lf * lf;
                            p_cnt += 1;
                            if sx < PATCH_SIZE / 2 {
                                l_sum += lf;
                                l_sq += lf * lf;
                                l_cnt += 1;
                            } else {
                                r_sum += lf;
                                r_sq += lf * lf;
                                r_cnt += 1;
                            }
                        }
                    }
                    if p_cnt >= 16 {
                        let mean = p_sum / f64::from(p_cnt);
                        let std = (p_sq / f64::from(p_cnt) - mean * mean).max(0.0).sqrt();
                        let balanced = if mask_opt.is_none() && l_cnt >= 8 && r_cnt >= 8 {
                            let lm = l_sum / f64::from(l_cnt);
                            let ls = (l_sq / f64::from(l_cnt) - lm * lm).max(0.0).sqrt();
                            let rm = r_sum / f64::from(r_cnt);
                            let rs = (r_sq / f64::from(r_cnt) - rm * rm).max(0.0).sqrt();
                            ls >= 12.0 && rs >= 12.0
                        } else {
                            true
                        };
                        if std >= 18.0 && balanced && p_min <= 145 && p_max >= 90 {
                            portrait_slots += 1;
                        }
                    }

                    let (mut st, mut sc, mut hooked_sc) = self.classify_patch_masked(&patch, mask_opt);
                    if st == SurvivorHudStatus::Other {
                        let (rst, rsc, rhook) = self.classify_patch_reshade_fallback_masked(
                            &patch,
                            mask_opt,
                            sc >= 0.30 || hooked_sc >= 0.28 || prev_hooked[slot],
                        );
                        hooked_sc = hooked_sc.max(rhook);
                        if rst != SurvivorHudStatus::Other && rsc > sc {
                            st = rst;
                            sc = rsc;
                        }
                    }
                    // Hooked hold hysteresis: during Stage-2 Entity claws/flashes `hooked.png` briefly
                    // dips from ~0.68 to 0.49..0.57; hold Hooked while the hook glyph is still clearly present!
                    if st == SurvivorHudStatus::Other && prev_hooked[slot] && hooked_sc >= HOOKED_HOLD_THRESHOLD {
                        st = SurvivorHudStatus::Hooked;
                        sc = hooked_sc;
                    }
                    statuses[slot] = st;
                    scores[slot] = sc;
                }
            }

            // Quick HUD nickname presence check right where survivor names start (`x = 178..286`).
            // Keeping width at 108px avoids Bloodweb nodes (`x >= 295`) and post-match TOTAL columns (`x >= 310`).
            let nx0 = (178.0 * h_scale).round() as i32;
            let nw = (108.0 * h_scale).round().max(24.0) as i32;
            let ny = ((py_1080 + 13.0 * hud_s) * res_k).round() as i32;
            let nh = (26.0 * h_scale).round().max(8.0) as i32;
            let ny0 = ny - nh / 2;
            let strip = frame.crop(nx0, ny0, nw, nh);
            if strip.is_valid() {
                let strip_x0 = strip.origin_x - frame.origin_x;
                let strip_y0 = strip.origin_y - frame.origin_y;
                let has_strip_occ = rect_overlaps_excluded(strip_x0, strip_y0, strip.width as i32, strip.height as i32);
                let mut bright_px = 0u32;
                let mut gray_px = 0u32;
                let mut dark_px = 0u32;
                let mut stroke_px = 0u32;
                let mut text_edge_px = 0u32;
                let mut unmasked_px = 0u32;
                let total = (strip.width * strip.height).max(1);
                for (y, row) in strip.rows().enumerate() {
                    let y_u = y as u32;
                    let fy = strip_y0 + y as i32;
                    let can_v = y_u >= v_step && y_u + v_step < strip.height;
                    let can_adj = y_u >= 1 && y_u + 1 < strip.height;
                    for (x, px) in row.chunks_exact(4).enumerate() {
                        let fx = strip_x0 + x as i32;
                        if has_strip_occ && is_excluded(fx, fy) {
                            continue;
                        }
                        unmasked_px += 1;
                        let min_c = px[0].min(px[1]).min(px[2]);
                        let max_c = px[0].max(px[1]).max(px[2]);
                        let luma = ((u16::from(px[0]) * 29 + u16::from(px[1]) * 150 + u16::from(px[2]) * 77) >> 8) as u8;
                        let chroma = max_c - min_c;
                        // Widened chroma tolerance keeps ReShade warm/cool tinted HUD names visible!
                        if (min_c > 175) || (luma >= 188 && chroma <= 78) {
                            bright_px += 1;
                        } else if (min_c >= 125 && chroma <= 48) || (luma >= 136 && chroma <= 72) {
                            gray_px += 1;
                        } else if max_c < 125 || luma < 118 {
                            dark_px += 1;
                        }
                        let mut is_edge = false;
                        // Muted semi-transparent survivor HUD nicknames over dark walls/foliage (`luma ~ 96..170`)
                        // still stand out sharply against pixels `v_step` above and below the letter stroke.
                        if can_v
                            && (!has_strip_occ
                                || (!is_excluded(fx, fy - v_step as i32) && !is_excluded(fx, fy + v_step as i32)))
                        {
                            let (ub, ug, ur) = strip.pixel_bgr(x as u32, y_u - v_step);
                            let (db, dg, dr) = strip.pixel_bgr(x as u32, y_u + v_step);
                            let bg_above = ((u16::from(ub) * 29 + u16::from(ug) * 150 + u16::from(ur) * 77) >> 8) as u8;
                            let bg_below = ((u16::from(db) * 29 + u16::from(dg) * 150 + u16::from(dr) * 77) >> 8) as u8;
                            let bright_text_tone = (min_c >= 96 && chroma <= 65) || (luma >= 104 && chroma <= 82);
                            if bright_text_tone
                                && luma >= bg_above.saturating_add(30)
                                && luma >= bg_below.saturating_add(30)
                            {
                                stroke_px += 1;
                                is_edge = true;
                            } else if bright_text_tone
                                && luma >= bg_above.saturating_add(24)
                                && luma >= bg_below.saturating_add(24)
                            {
                                is_edge = true;
                            } else if luma <= 155
                                && bg_above >= luma.saturating_add(22)
                                && bg_below >= luma.saturating_add(22)
                            {
                                // Dark drop-shadow stroke on sunlit desert/snow + ReShade backgrounds!
                                is_edge = true;
                            }
                        }
                        if !is_edge
                            && can_adj
                            && luma >= 175
                            && chroma <= 80
                            && (!has_strip_occ || (!is_excluded(fx, fy - 1) && !is_excluded(fx, fy + 1)))
                        {
                            let (ub, ug, ur) = strip.pixel_bgr(x as u32, y_u - 1);
                            let (db, dg, dr) = strip.pixel_bgr(x as u32, y_u + 1);
                            let up_l = ((u16::from(ub) * 29 + u16::from(ug) * 150 + u16::from(ur) * 77) >> 8) as u8;
                            let dn_l = ((u16::from(db) * 29 + u16::from(dg) * 150 + u16::from(dr) * 77) >> 8) as u8;
                            if luma >= up_l.saturating_add(38) || luma >= dn_l.saturating_add(38) {
                                is_edge = true;
                            }
                        }
                        if is_edge {
                            text_edge_px += 1;
                        }
                    }
                }
                if unmasked_px * 4 < total {
                    occluded_name_strips += 1;
                    continue;
                }
                let denom = unmasked_px as f32;
                let frac = bright_px as f32 / denom;
                let gray_frac = (bright_px + gray_px) as f32 / denom;
                let stroke_frac = stroke_px as f32 / denom;
                let edge_frac = text_edge_px as f32 / denom;
                let dark_frac = dark_px as f32 / denom;
                let has_text_edges = (0.003..=0.38).contains(&edge_frac);
                if has_text_edges {
                    edge_names += 1;
                }
                // Reject flat sunlit desert sand/stone (`bright_px` with neither dark backdrop nor text edges).
                if ((0.004..=0.65).contains(&frac) && (dark_frac >= 0.06 || has_text_edges))
                    || (frac > 0.65 && (0.002..=0.45).contains(&dark_frac))
                {
                    bright_names += 1;
                }
                if (0.008..=0.55).contains(&gray_frac) && (0.14..=0.98).contains(&dark_frac) {
                    gray_names += 1;
                }
                if (0.0035..=0.35).contains(&stroke_frac) && dark_frac >= 0.16 {
                    stroke_names += 1;
                }
            }
        }

        let any_glyph = statuses.iter().any(|&s| s != SurvivorHudStatus::Other);
        let occluded_names_hud = occluded_name_strips >= 2 && portrait_slots >= 3;
        // Require multi-slot or portrait-backed evidence so DBD lobby/Bloodweb/Scoreboard screens
        // (which can touch 1 strip or 2 low-contrast boxes) NEVER spoof a live match HUD!
        let hud_visible = any_glyph
            || bright_names >= 2
            || stroke_names >= 2
            || (portrait_slots >= 3 && (bright_names >= 1 || gray_names >= 1 || edge_names >= 2))
            || (gray_names >= 3 && edge_names >= 2)
            || occluded_names_hud;
        let strong_in_match_hud = any_glyph
            || (portrait_slots >= 3 && edge_names >= 2 && (bright_names >= 2 || gray_names >= 2 || stroke_names >= 2))
            || (edge_names >= 3 && stroke_names >= 2)
            || (occluded_name_strips >= 3 && portrait_slots >= 4);
        (statuses, scores, slot_occluded, hud_visible, strong_in_match_hud, edge_names, portrait_slots)
    }

    /// Auto-calibrates the live DBD HUD scale (`70..=100%`) when the user's configured
    /// `preferred_scale` truly misses the match HUD (e.g. player changed DBD HUD scale in-game).
    /// Requires multi-slot glyph or text-edge + portrait confirmation so bright maps (Dead Sands,
    /// Ormond, ReShade) can NEVER falsely shift a working 100% HUD down to 75%!
    pub fn probe_alternate_hud_scale(
        &self,
        frame: &Frame,
        preferred_scale: i32,
    ) -> Option<(i32, [SurvivorHudStatus; 4], [f32; 4], bool)> {
        self.probe_alternate_hud_scale_masked(frame, preferred_scale, &[])
            .map(|(scale, st, sc, _occ, strong)| (scale, st, sc, strong))
    }

    pub fn probe_alternate_hud_scale_masked(
        &self,
        frame: &Frame,
        preferred_scale: i32,
        excluded_rects: &[(i32, i32, i32, i32)],
    ) -> Option<(i32, [SurvivorHudStatus; 4], [f32; 4], [bool; 4], bool)> {
        if !frame.is_valid() {
            return None;
        }
        // Never override a preferred scale that already matches >= 3 slots cleanly.
        // If preferred scale only has partial overlap (e.g. configured at 75% while live HUD is 100%,
        // where 75%'s nickname strip x=133 clips 100%'s bottom portraits), allow recovery ONLY when
        // an alternate scale beats preferred by a decisive margin across >= 3 confirmed slots!
        let (pref_st, pref_sc, _, _, pref_strong, pref_edges, pref_portraits) =
            self.scan_frame_metrics(frame, preferred_scale, excluded_rects, [false; 4]);
        let pref_glyphs = pref_st.iter().filter(|&&s| s != SurvivorHudStatus::Other).count();
        if pref_strong && (pref_glyphs >= 1 || (pref_edges == 4 && pref_portraits == 4)) {
            return None;
        }
        let pref_score_sum: f32 = pref_st
            .iter()
            .zip(pref_sc.iter())
            .filter_map(|(&s, &c)| (s != SurvivorHudStatus::Other).then_some(c))
            .sum();
        let pref_rank = pref_glyphs as f32 * 3.0
            + pref_score_sum
            + f32::from(pref_edges) * 0.6
            + f32::from(pref_portraits) * 0.35;
        const CANDIDATES: [i32; 7] = [100, 90, 80, 70, 95, 85, 75];
        let mut best: Option<(f32, i32, [SurvivorHudStatus; 4], [f32; 4], [bool; 4], bool)> = None;
        for scale in CANDIDATES {
            if (scale - preferred_scale).abs() <= 2 {
                continue;
            }
            let (st, sc, occ, vis, strong, edge_names, portrait_slots) =
                self.scan_frame_metrics(frame, scale, excluded_rects, [false; 4]);
            if !vis || !strong {
                continue;
            }
            let glyph_hits = st.iter().filter(|&&s| s != SurvivorHudStatus::Other).count();
            let confirmed = (glyph_hits >= 1 && (edge_names >= 1 || portrait_slots >= 2))
                || (edge_names == 4 && portrait_slots == 4)
                || (pref_edges < 2 && edge_names >= 3 && portrait_slots >= 3);
            if !confirmed {
                continue;
            }
            let score_sum: f32 = st
                .iter()
                .zip(sc.iter())
                .filter_map(|(&s, &c)| (s != SurvivorHudStatus::Other).then_some(c))
                .sum();
            let rank = glyph_hits as f32 * 3.0
                + score_sum
                + f32::from(edge_names) * 0.6
                + f32::from(portrait_slots) * 0.35;
            if rank < pref_rank + 0.9 {
                continue;
            }
            if best.as_ref().is_none_or(|b| rank > b.0) {
                best = Some((rank, scale, st, sc, occ, strong));
            }
        }
        best.map(|(_, scale, st, sc, occ, strong)| (scale, st, sc, occ, strong))
    }

    /// ReShade-resilient adaptive-luma fallback for tinted LUTs or lifted-gamma presets
    /// where `min(B,G,R)` fixed cuts `[195, 150, 110, 80]` miss white HUD status icons.
    fn classify_patch_reshade_fallback_masked(
        &self,
        patch: &Frame,
        allowed: Option<&[bool]>,
        primary_hint: bool,
    ) -> (SurvivorHudStatus, f32, f32) {
        let inside_mask = allowed.unwrap_or(&self.inside_circle);
        let mut luma_hist = [0u32; 256];
        let mut lumas = [0u8; PATCH_SIDE * PATCH_SIDE];
        let mut chromas = [0u8; PATCH_SIDE * PATCH_SIDE];
        let mut inside_cnt = 0u32;
        let mut chroma_sum = 0u32;
        let mut min_luma = 255u8;
        for (i, (pixel, &inside)) in patch
            .rows()
            .flat_map(|r| r.chunks_exact(4))
            .zip(inside_mask.iter())
            .enumerate()
        {
            if !inside {
                continue;
            }
            let min_c = pixel[0].min(pixel[1]).min(pixel[2]);
            let max_c = pixel[0].max(pixel[1]).max(pixel[2]);
            let luma = ((u16::from(pixel[0]) * 29 + u16::from(pixel[1]) * 150 + u16::from(pixel[2]) * 77) >> 8) as u8;
            let ch = max_c - min_c;
            lumas[i] = luma;
            chromas[i] = ch;
            luma_hist[luma as usize] += 1;
            min_luma = min_luma.min(luma);
            chroma_sum += u32::from(ch);
            inside_cnt += 1;
        }
        if inside_cnt < 100 {
            return (SurvivorHudStatus::Other, 0.0, 0.0);
        }
        // Compute p50/p75/p86/p93 (`hooked.png` covers ~4% of the circle, so p93 isolates thin hooks cleanly!).
        let mut p50 = 0u8;
        let mut p75 = 0u8;
        let mut p86 = 0u8;
        let mut p93 = 0u8;
        let mut acc = 0u32;
        let t50 = inside_cnt / 2;
        let t75 = (inside_cnt * 3) / 4;
        let t86 = (inside_cnt * 86) / 100;
        let t93 = (inside_cnt * 93) / 100;
        for (v, &c) in luma_hist.iter().enumerate() {
            let prev = acc;
            acc += c;
            if prev < t50 && acc >= t50 { p50 = v as u8; }
            if prev < t75 && acc >= t75 { p75 = v as u8; }
            if prev < t86 && acc >= t86 { p86 = v as u8; }
            if prev < t93 && acc >= t93 { p93 = v as u8; break; }
        }
        let mean_chroma = chroma_sum / inside_cnt;
        if (mean_chroma < 22 && p50 < 108 && p93 < p50.saturating_add(35))
            || (p93.saturating_sub(min_luma) <= 20 && p50 <= 115)
        {
            return (SurvivorHudStatus::Other, 0.0, 0.0);
        }
        // Fast-exit on normal untinted stock DBD portraits (`p50 < 108`, low tint, no primary glyph hint):
        // fixed `min(B,G,R)` cuts `[195, 150, 110, 80]` already cover all neutral white status icons!
        if !primary_hint && mean_chroma < 24 && p50 < 108 && min_luma < 42 {
            let mut hi_chroma = 0u32;
            let mut hi_cnt = 0u32;
            for (i, &inside) in inside_mask.iter().enumerate() {
                if inside && lumas[i] > p86 {
                    hi_chroma += u32::from(chromas[i]);
                    hi_cnt += 1;
                }
            }
            if hi_cnt == 0 || (hi_chroma / hi_cnt) < 30 {
                return (SurvivorHudStatus::Other, 0.0, 0.0);
            }
        }
        let cuts = [
            p93.max(p50.saturating_add(30)),
            p86.max(p50.saturating_add(24)),
            p75.max(p50.saturating_add(18)),
        ];
        let mut masks = [[0u128; PATCH_SIDE]; 3];
        for (y, inside_row) in inside_mask.chunks_exact(PATCH_SIDE).enumerate() {
            let base = y * PATCH_SIDE;
            for (x, &inside) in inside_row.iter().enumerate() {
                if !inside {
                    continue;
                }
                let l = lumas[base + x];
                if l > cuts[0] { masks[0][y] |= 1 << x; }
                if l > cuts[1] { masks[1][y] |= 1 << x; }
                if l > cuts[2] { masks[2][y] |= 1 << x; }
            }
        }
        let mut best_st = SurvivorHudStatus::Other;
        let mut best_sc = 0.0f32;
        let mut best_hooked_sc = 0.0f32;
        for (i, mask) in masks.iter().enumerate() {
            if (i > 0 && masks[i - 1] == *mask) || mask.iter().all(|&row| row == 0) {
                continue;
            }
            for (status, template) in &self.templates {
                let Some(template) = template else { continue };
                if let Some(binary) = &template.binary {
                    let score = binary.best_score(mask);
                    if *status == SurvivorHudStatus::Hooked {
                        best_hooked_sc = best_hooked_sc.max(score);
                    }
                    if score > best_sc {
                        best_sc = score;
                        if score >= (GLYPH_THRESHOLD + 0.04) {
                            best_st = *status;
                        }
                    }
                }
            }
        }
        (best_st, best_sc, best_hooked_sc)
    }

    #[cfg(test)]
    fn classify_patch(&self, patch: &Frame) -> (SurvivorHudStatus, f32) {
        let (st, sc, _) = self.classify_patch_masked(patch, None);
        (st, sc)
    }

    fn classify_patch_masked(&self, patch: &Frame, allowed: Option<&[bool]>) -> (SurvivorHudStatus, f32, f32) {
        let inside_mask = allowed.unwrap_or(&self.inside_circle);
        let mut best_st = SurvivorHudStatus::Other;
        let mut best_sc = 0.0f32;
        let mut best_hooked_sc = 0.0f32;

        let mut masks = [[0u128; PATCH_SIDE]; GLYPH_WHITE_LEVELS.len()];
        for (y, (row, inside)) in patch.rows().zip(inside_mask.chunks_exact(PATCH_SIDE)).enumerate() {
            for (x, (pixel, &inside)) in row.chunks_exact(4).zip(inside).enumerate() {
                if !inside {
                    continue;
                }
                let white = pixel[0].min(pixel[1]).min(pixel[2]);
                for (&level, mask) in GLYPH_WHITE_LEVELS.iter().zip(&mut masks) {
                    if white > level {
                        mask[y] |= 1 << x;
                    }
                }
            }
        }

        for (i, mask) in masks.iter().enumerate() {
            if (i > 0 && masks[i - 1] == *mask) || mask.iter().all(|&row| row == 0) {
                continue;
            }

            let mut gray = None;
            for (status, template) in &self.templates {
                let Some(template) = template else { continue };
                let score = if let Some(binary) = &template.binary {
                    binary.best_score(mask)
                } else {
                    let gray = gray.get_or_insert_with(|| {
                        let mut gray = GrayImage::new(PATCH_SIZE, PATCH_SIZE);
                        for (row, &bits) in gray.data.chunks_exact_mut(PATCH_SIDE).zip(mask) {
                            for (x, pixel) in row.iter_mut().enumerate() {
                                *pixel = if bits & (1 << x) == 0 { 0 } else { 255 };
                            }
                        }
                        gray
                    });
                    match_template_ncc(gray, &template.ncc, 1).0
                };
                if *status == SurvivorHudStatus::Hooked {
                    best_hooked_sc = best_hooked_sc.max(score);
                }
                if score > best_sc {
                    best_sc = score;
                    if score >= GLYPH_THRESHOLD {
                        best_st = *status;
                    }
                }
            }
        }

        (best_st, best_sc, best_hooked_sc)
    }
}

#[cfg(test)]
mod glyph_tests {
    use super::*;

    use std::hint::black_box;
    use std::time::Duration;

    fn reference_match(detector: &HudGlyphDetector, patch: &Frame) -> (SurvivorHudStatus, f32) {
        let mut best = (SurvivorHudStatus::Other, 0.0);
        for level in GLYPH_WHITE_LEVELS {
            let mut gray = GrayImage::new(PATCH_SIZE, PATCH_SIZE);
            for (i, pixel) in gray.data.iter_mut().enumerate() {
                let (b, g, r) = patch.pixel_bgr((i % PATCH_SIDE) as u32, (i / PATCH_SIDE) as u32);
                *pixel = if detector.inside_circle[i] && b.min(g).min(r) > level { 255 } else { 0 };
            }
            if gray.data.iter().all(|&v| v == 0) {
                continue;
            }
            for (status, template) in &detector.templates {
                let Some(template) = template else { continue };
                let score = match_template_ncc(&gray, &template.ncc, 1).0;
                if score > best.1 {
                    best.1 = score;
                    if score >= GLYPH_THRESHOLD {
                        best.0 = *status;
                    }
                }
            }
        }
        best
    }

    #[test]
    fn binary_hud_glyphs_match_the_reference_on_real_portraits_and_each_status() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR"));
        let assets = root.join("assets");
        let detector = HudGlyphDetector::load(&assets);
        assert!(detector.templates.iter().all(|(_, t)| t.as_ref().is_some_and(|t| t.binary.is_some())));

        let mut patches = Vec::new();
        for name in ["10_3_duplicate_portraits_hud.png", "live-hudslice-injured.png"] {
            let image = image::open(root.join("tests/fixtures/teammate-perks").join(name)).unwrap().to_rgba8();
            let (width, height) = image.dimensions();
            let mut bgra = image.into_raw();
            for px in bgra.chunks_exact_mut(4) {
                px.swap(0, 2);
            }
            let frame = Frame::from_bgra(width, height, bgra);
            for y in REF_PORTRAIT_Y {
                patches.push((frame.crop(REF_PORTRAIT_X as i32 - PATCH_HALF, y as i32 - PATCH_HALF,
                    PATCH_SIZE as i32, PATCH_SIZE as i32), None));
            }
        }
        for ((status, _), name) in detector.templates.iter().zip(["hooked", "dead", "dying", "carried"]) {
            let glyph = image::open(assets.join(format!("ui/killer_hud/{name}.png"))).unwrap().to_luma8();
            let mut patch = Frame::from_bgra(PATCH_SIZE, PATCH_SIZE, vec![95; PATCH_SIDE * PATCH_SIDE * 4]);
            let left = (PATCH_SIZE - glyph.width()) / 2 + 4;
            let top = (PATCH_SIZE - glyph.height()) / 2 - 5;
            for (x, y, pixel) in glyph.enumerate_pixels() {
                if pixel[0] != 0 {
                    let offset = ((top + y) * PATCH_SIZE + left + x) as usize * 4;
                    patch.bgra_mut()[offset..offset + 4].fill(255);
                }
            }
            patches.push((patch, Some(*status)));
        }

        let mut reference_time = Duration::ZERO;
        let mut binary_time = Duration::ZERO;
        for (patch, expected) in &patches {
            assert_eq!((patch.width, patch.height), (PATCH_SIZE, PATCH_SIZE));
            let start = Instant::now();
            let reference = black_box(reference_match(&detector, black_box(patch)));
            reference_time += start.elapsed();
            let start = Instant::now();
            let fast = black_box(detector.classify_patch(black_box(patch)));
            binary_time += start.elapsed();
            assert_eq!(fast.0, reference.0);
            assert!((fast.1 - reference.1).abs() < 0.001, "{fast:?} vs {reference:?}");
            if let Some(status) = expected {
                assert_eq!(fast.0, *status);
            }
        }
        println!("{} HUD patches: reference {reference_time:?}, packed masks {binary_time:?}", patches.len());
    }

    #[test]
    fn grayscale_custom_glyphs_use_the_reference_matcher() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR"));
        let mut detector = HudGlyphDetector::load(&root.join("assets"));
        let template = GlyphTemplate::from_gray(&GrayImage {
            width: 3,
            height: 3,
            data: vec![0, 102, 230, 15, 210, 235, 30, 80, 215],
        }).unwrap();
        assert!(template.binary.is_none());
        detector.templates = [
            (SurvivorHudStatus::Dying, Some(template)),
            (SurvivorHudStatus::Other, None),
            (SurvivorHudStatus::Other, None),
            (SurvivorHudStatus::Other, None),
        ];
        let mut patch = Frame::from_bgra(PATCH_SIZE, PATCH_SIZE, vec![0; PATCH_SIDE * PATCH_SIDE * 4]);
        for (i, value) in [0, 100, 180, 0, 180, 180, 0, 0, 180].into_iter().enumerate() {
            let offset = ((43 + i / 3) * PATCH_SIDE + 43 + i % 3) * 4;
            patch.bgra_mut()[offset..offset + 4].fill(value);
        }
        let matched = detector.classify_patch(&patch);
        assert_eq!(matched.0, SurvivorHudStatus::Dying);
        assert_eq!(matched, reference_match(&detector, &patch));
    }

    #[test]
    fn bright_dead_sands_never_falsely_latches_alternate_hud_scale() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR"));
        let detector = HudGlyphDetector::load(&root.join("assets"));

        // 1. Flat sunlit Dead Sands backdrop (BGR = 175, 210, 232) must NOT report strong HUD or latch 75%!
        let mut sand = vec![0u8; 460 * 1080 * 4];
        for px in sand.chunks_exact_mut(4) {
            px[0] = 175;
            px[1] = 210;
            px[2] = 232;
            px[3] = 255;
        }
        let flat_sand = Frame::from_bgra(460, 1080, sand.clone());
        let (_, _, flat_vis, flat_strong) = detector.scan_frame_with_strength(&flat_sand, 75);
        assert!(!flat_vis && !flat_strong, "flat sunlit sand must not trigger HUD visibility or strong HUD");
        assert!(
            detector.probe_alternate_hud_scale(&flat_sand, 100).is_none(),
            "flat sunlit sand must never latch an alternate HUD scale"
        );

        // 2. Real 100% HUD nicknames (white text with dark drop shadow) + portrait contrast on bright sand:
        //    100% MUST be detected AND `probe_alternate_hud_scale(&frame, 100)` MUST return `None`!
        let mut hud_sand = Frame::from_bgra(460, 1080, sand);
        let raw = hud_sand.bgra_mut();
        for &py in &REF_PORTRAIT_Y {
            let py = py as i32;
            // Survivor portrait circle contrast
            for dy in -28..=28 {
                for dx in -28..=28 {
                    let r2 = dx * dx + dy * dy;
                    if r2 <= 28 * 28 {
                        let x = (REF_PORTRAIT_X as i32 + dx) as usize;
                        let y = (py + dy) as usize;
                        let off = (y * 460 + x) * 4;
                        let v = if r2 >= 24 * 24 { 38 } else if dx > 0 { 165 } else { 78 };
                        raw[off..off + 3].fill(v);
                    }
                }
            }
            // Crisp white nickname with 1px dark drop shadow at 100% scale
            let ny = py + 13;
            for x in (188..258).step_by(3) {
                for dy in -2i32..=2 {
                    let off = ((ny + dy) as usize * 460 + x as usize) * 4;
                    let v = if dy == 0 { 248 } else { 65 };
                    raw[off..off + 3].fill(v);
                }
            }
        }
        let (_, _, vis_100, strong_100) = detector.scan_frame_with_strength(&hud_sand, 100);
        assert!(vis_100 && strong_100, "100% HUD over sunlit Dead Sands must stay detected");
        assert!(
            detector.probe_alternate_hud_scale(&hud_sand, 100).is_none(),
            "working 100% HUD over bright sand must NEVER switch to 75%!"
        );
        // If user mistakenly configured 75% while game is at 100%, auto-calibration recovers 100%!
        let recovered = detector.probe_alternate_hud_scale(&hud_sand, 75);
        assert_eq!(recovered.map(|r| r.0), Some(100), "must recover true 100% scale when configured at 75%");

        // 2b. Real DBD lobby & Bloodweb screenshots must NEVER trigger hud_visible or strong_in_match_hud!
        for lobby_name in ["native_ready.png", "10_3_0_level14.png", "10_3_0_level45.png"] {
            let p = root.join("tests/fixtures/bloodweb").join(lobby_name);
            if p.exists() {
                let mut rgba = image::open(&p).unwrap().into_rgba8();
                let (rw, rh) = rgba.dimensions();
                for px in rgba.pixels_mut() { px.0.swap(0, 2); }
                let lf = Frame::from_bgra(rw, rh, rgba.into_raw());
                let (_, _, lvis, lstrong) = detector.scan_frame_with_strength(&lf, 100);
                assert!(
                    !lvis && !lstrong,
                    "Lobby/Bloodweb screen '{lobby_name}' must NOT spoof match HUD (vis={lvis}, strong={lstrong})"
                );
            }
        }

        // 3. Self-occlusion regression ("Справа от аватара" with OBS capture enabled):
        //    Our own purple/white Teammate Perks overlay drawn in lobby over x=240..320 must NOT
        //    trick `scan_frame_with_strength_masked` into reporting a live match HUD!
        let mut lobby_with_own_perks = Frame::from_bgra(460, 1080, vec![22u8; 460 * 1080 * 4]);
        let lraw = lobby_with_own_perks.bgra_mut();
        for y in 510..760usize {
            for x in 240..315usize {
                let off = (y * 460 + x) * 4;
                let bright = (x + y) % 5 == 0;
                if bright {
                    lraw[off..off + 3].fill(245);
                } else {
                    lraw[off] = 175;
                    lraw[off + 1] = 68;
                    lraw[off + 2] = 135;
                }
                lraw[off + 3] = 255;
            }
        }
        let own_rect = [(236, 506, 83, 258)];
        let (_, _, masked_vis, masked_strong) =
            detector.scan_frame_with_strength_masked(&lobby_with_own_perks, 100, &own_rect);
        assert!(
            !masked_vis && !masked_strong,
            "own right-of-avatar teammate perks overlay must never spoof live HUD in lobby"
        );
    }
}

fn ds_perk_icon() -> Option<&'static Pixmap> {
    static ICON: OnceLock<Option<Pixmap>> = OnceLock::new();
    ICON.get_or_init(|| {
        let bytes = include_bytes!("../assets/ui/hud/ds_perk_icon.png");
        let rgba = image::load_from_memory(bytes).ok()?.into_rgba8();
        let (w, h) = rgba.dimensions();
        let mut pm = Pixmap::new(w, h)?;
        for (src, dst) in rgba.as_raw().chunks_exact(4).zip(pm.data_mut().chunks_exact_mut(4)) {
            let a = u16::from(src[3]);
            // Premultiply RGBA for tiny-skia
            dst[0] = ((u16::from(src[0]) * a + 127) / 255) as u8;
            dst[1] = ((u16::from(src[1]) * a + 127) / 255) as u8;
            dst[2] = ((u16::from(src[2]) * a + 127) / 255) as u8;
            dst[3] = src[3];
        }
        Some(pm)
    })
    .as_ref()
}

fn rounded_diamond_path(cx: f32, cy: f32, rad: f32, corner_r: f32) -> Option<SkiaPath> {
    let cr = corner_r.clamp(0.0, rad * 0.25);
    if cr <= 0.4 {
        return diamond_path(cx, cy, rad);
    }
    // Distance along each diamond edge from the sharp vertex (each edge is at 45° so dx = dy = d)
    let d = cr * 0.70710677;
    let mut pb = PathBuilder::new();
    // Top corner
    pb.move_to(cx - d, cy - rad + d);
    pb.quad_to(cx, cy - rad, cx + d, cy - rad + d);
    // Right corner
    pb.line_to(cx + rad - d, cy - d);
    pb.quad_to(cx + rad, cy, cx + rad - d, cy + d);
    // Bottom corner
    pb.line_to(cx + d, cy + rad - d);
    pb.quad_to(cx, cy + rad, cx - d, cy + rad - d);
    // Left corner
    pb.line_to(cx - rad + d, cy + d);
    pb.quad_to(cx - rad, cy, cx - rad + d, cy - d);
    pb.close();
    pb.finish()
}

fn diamond_path(cx: f32, cy: f32, rad: f32) -> Option<SkiaPath> {
    let mut pb = PathBuilder::new();
    pb.move_to(cx, cy - rad);
    pb.line_to(cx + rad, cy);
    pb.line_to(cx, cy + rad);
    pb.line_to(cx - rad, cy);
    pb.close();
    pb.finish()
}

/// Builds a clockwise perimeter path starting at top vertex `(cx, cy - rad)` covering `fraction` (0..=1)
/// of all 4 edges of the diamond, so the remaining DS time traces cleanly around the perk border.
fn diamond_perimeter_path(cx: f32, cy: f32, rad: f32, fraction: f32) -> Option<SkiaPath> {
    let frac = fraction.clamp(0.0, 1.0);
    if frac <= 0.002 {
        return None;
    }
    let verts = [
        (cx, cy - rad),
        (cx + rad, cy),
        (cx, cy + rad),
        (cx - rad, cy),
        (cx, cy - rad),
    ];
    let total_edges = frac * 4.0;
    let mut pb = PathBuilder::new();
    pb.move_to(verts[0].0, verts[0].1);
    for edge in 0..4 {
        let edge_start = edge as f32;
        if total_edges <= edge_start {
            break;
        }
        let t = (total_edges - edge_start).clamp(0.0, 1.0);
        let (x0, y0) = verts[edge];
        let (x1, y1) = verts[edge + 1];
        pb.line_to(x0 + (x1 - x0) * t, y0 + (y1 - y0) * t);
        if t < 1.0 {
            break;
        }
    }
    if frac >= 0.998 {
        pb.close();
    }
    pb.finish()
}

/// Builds a clockwise interior wedge inside the 45° diamond whose end ray matches `diamond_perimeter_path`
/// at every fraction (0..=1) with zero angular drift.
fn diamond_remaining_wedge(cx: f32, cy: f32, inner_rad: f32, remaining_frac: f32) -> Option<SkiaPath> {
    let rem = remaining_frac.clamp(0.0, 1.0);
    if rem <= 0.004 {
        return None;
    }
    if rem >= 0.996 {
        return diamond_path(cx, cy, inner_rad);
    }
    let verts = [
        (cx, cy - inner_rad),
        (cx + inner_rad, cy),
        (cx, cy + inner_rad),
        (cx - inner_rad, cy),
        (cx, cy - inner_rad),
    ];
    let total_edges = rem * 4.0;
    let mut sp = PathBuilder::new();
    sp.move_to(cx, cy);
    sp.line_to(verts[0].0, verts[0].1);
    for edge in 0..4 {
        let edge_start = edge as f32;
        if total_edges <= edge_start {
            break;
        }
        let t = (total_edges - edge_start).clamp(0.0, 1.0);
        let (x0, y0) = verts[edge];
        let (x1, y1) = verts[edge + 1];
        sp.line_to(x0 + (x1 - x0) * t, y0 + (y1 - y0) * t);
        if t < 1.0 {
            break;
        }
    }
    sp.close();
    sp.finish()
}

fn fill_diamond_gradient(
    pm: &mut Pixmap,
    path: &SkiaPath,
    cx: f32,
    cy: f32,
    rad: f32,
    top_col: [u8; 4],
    bot_col: [u8; 4],
) {
    let mut paint = Paint::default();
    paint.anti_alias = true;
    let stops = vec![
        GradientStop::new(0.0, Color::from_rgba8(top_col[0], top_col[1], top_col[2], top_col[3])),
        GradientStop::new(1.0, Color::from_rgba8(bot_col[0], bot_col[1], bot_col[2], bot_col[3])),
    ];
    if let Some(grad) = LinearGradient::new(
        Point::from_xy(cx - rad * 0.55, cy - rad * 0.85),
        Point::from_xy(cx + rad * 0.55, cy + rad * 0.85),
        stops,
        SpreadMode::Pad,
        Transform::identity(),
    ) {
        paint.shader = grad;
    } else {
        paint.set_color(Color::from_rgba8(bot_col[0], bot_col[1], bot_col[2], bot_col[3]));
    }
    pm.fill_path(path, &paint, FillRule::Winding, Transform::identity(), None);
}

/// Draws the official Decisive Strike perk icon centered at `(cx, cy)` scaled to `icon_size`
/// with optional soft white/violet glow behind it (matching dbdoverlaytools.com).
fn draw_ds_icon_centered(pm: &mut Pixmap, cx: f32, cy: f32, icon_size: f32, opacity: f32, glow: bool) {
    let Some(icon) = ds_perk_icon() else { return };
    let scale = icon_size / (icon.width().max(icon.height()).max(1) as f32);
    let draw_w = icon.width() as f32 * scale;
    let draw_h = icon.height() as f32 * scale;
    let tx = cx - draw_w * 0.5;
    let ty = cy - draw_h * 0.5;
    if glow {
        let g = (1.3 * (icon_size / 44.0)).clamp(0.7, 2.4);
        let glow_paint = PixmapPaint {
            opacity: (opacity * 0.24).clamp(0.0, 1.0),
            quality: FilterQuality::Bilinear,
            ..Default::default()
        };
        for &(dx, dy) in &[(-g, 0.0), (g, 0.0), (0.0, -g), (0.0, g)] {
            pm.draw_pixmap(
                0,
                0,
                icon.as_ref(),
                &glow_paint,
                Transform::from_scale(scale, scale).post_translate(tx + dx, ty + dy),
                None,
            );
        }
    }
    let main_paint = PixmapPaint {
        opacity: opacity.clamp(0.0, 1.0),
        quality: FilterQuality::Bilinear,
        ..Default::default()
    };
    pm.draw_pixmap(
        0,
        0,
        icon.as_ref(),
        &main_paint,
        Transform::from_scale(scale, scale).post_translate(tx, ty),
        None,
    );
}

/// Draws vibrant neon magenta countdown numerals with layered outer glow + crisp dark readability backing,
/// matching the dbdoverlaytools.com DS timer aesthetic.
fn draw_neon_ds_text(
    pm: &mut Pixmap,
    font: &ab_glyph::FontArc,
    text: &str,
    x: f32,
    y: f32,
    max_w: f32,
    px: f32,
    core_rgba: [u8; 4],
    glow_rgb: [u8; 3],
    draw_k: f32,
) {
    let a_scale = core_rgba[3] as f32 / 255.0;
    let g_outer = (2.8 * draw_k).clamp(1.4, 5.0);
    let g_mid = (1.45 * draw_k).clamp(0.8, 2.8);
    let dark_o = (1.15 * draw_k).clamp(0.7, 2.2);

    // 1. Wide soft neon outer bloom
    let outer_col = [glow_rgb[0], glow_rgb[1], glow_rgb[2], (64.0 * a_scale) as u8];
    for &(dx, dy) in &[
        (-g_outer, 0.0), (g_outer, 0.0), (0.0, -g_outer), (0.0, g_outer),
        (-g_outer * 0.72, -g_outer * 0.72), (g_outer * 0.72, -g_outer * 0.72),
        (-g_outer * 0.72, g_outer * 0.72), (g_outer * 0.72, g_outer * 0.72),
    ] {
        draw_text(pm, font, text, x + dx, y + dy, max_w, px, outer_col, TextAlign::Center, false);
    }

    // 2. Inner rich neon halo
    let mid_col = [glow_rgb[0], glow_rgb[1], glow_rgb[2], (152.0 * a_scale) as u8];
    for &(dx, dy) in &[(-g_mid, 0.0), (g_mid, 0.0), (0.0, -g_mid), (0.0, g_mid)] {
        draw_text(pm, font, text, x + dx, y + dy, max_w, px, mid_col, TextAlign::Center, false);
    }

    // 3. Soft deep-plum contrast edge so bright snow maps never wash out the timer while preserving neon softness
    let dark_col = [24, 4, 34, (118.0 * a_scale) as u8];
    for &(dx, dy) in &[(-dark_o, dark_o), (dark_o, dark_o), (0.0, dark_o * 1.1)] {
        draw_text(pm, font, text, x + dx, y + dy, max_w, px, dark_col, TextAlign::Center, false);
    }

    // 4. Crisp luminous foreground glyph
    draw_text(pm, font, text, x, y, max_w, px, core_rgba, TextAlign::Center, false);
}

/// Renders the Decisive Strike 60s overlay (dbdoverlaytools.com Perk Diamond + Conic Sweep OR Modern Purple Capsules)
#[cfg(test)]
pub fn render_ds_overlay(cfg: &Config, slots: &[DsSlotDisplay; 4], game: Option<crate::capture::WindowRect>) -> Option<(Pixmap, i32, i32)> {
    render_ds_overlay_ex(cfg, slots, game, cfg.hud_scale_pct, cfg.edit_mode, cfg.ds_always_show_slots)
}

/// Zero-clone variant of `render_ds_overlay` taking explicit HUD scale / edit / always-show overrides.
pub fn render_ds_overlay_ex(
    cfg: &Config,
    slots: &[DsSlotDisplay; 4],
    game: Option<crate::capture::WindowRect>,
    hud_scale_pct: i32,
    edit_override: bool,
    always_show_slots: bool,
) -> Option<(Pixmap, i32, i32)> {
    let any_show = always_show_slots
        || edit_override
        || slots.iter().any(|s| s.active || (s.last_status == SurvivorHudStatus::Hooked && !s.ds_used));
    if !any_show {
        return None;
    }

    let (gx, gy, _, sh) = crate::capture::game_bounds(game);
    let (vx, vy, vw, vh) = crate::capture::virtual_screen_bounds();
    let res_k = sh as f32 / REF_HEIGHT;
    let hud_s = (hud_scale_pct as f32 / 100.0).clamp(0.65, 1.15);
    let hud_k = res_k * hud_s;
    let user_k = (cfg.ds.scale as f32 / 100.0).clamp(0.6, 1.8);
    let pitch = 88.5 * hud_k;
    let slot0_y = (1075.0 - hud_s * (1075.0 - REF_PORTRAIT_Y[0])) * res_k;

    let base_rad = (31.0 * hud_k * user_k).min(pitch * 0.44);
    let eff_rad = if cfg.ds_style == 0 && cfg.ds_position_mode == 0 {
        // Keep left-of-portraits diamond cleanly to the left of the survivor portrait circle (`x = 84..172`)
        // even when DS scale is boosted to 140-180% so it never overlaps portraits or self-occludes HUD scans.
        base_rad.min(34.0 * hud_k)
    } else {
        base_rad
    };
    let draw_k_global = (eff_rad / 30.0).clamp(0.45, 2.6);
    let diamond_margin_top = (eff_rad + 10.0 * draw_k_global).ceil();
    let diamond_margin_bot = (eff_rad + 20.0 * draw_k_global).ceil();
    let cap_h = (34.0 * hud_k * user_k).min(pitch * 0.78);
    let cap_margin = (cap_h * 0.5 + 10.0).ceil();

    let (w, h, ox, oy) = if cfg.ds_style == 0 {
        // dbdoverlaytools.com style: Standalone Perk Diamond + Conic Magenta Sweep + Bottom Neon Countdown
        let w = (eff_rad * 2.0 + 14.0 * draw_k_global).ceil().max(56.0) as u32;
        let h = (pitch * 3.0 + diamond_margin_top + diamond_margin_bot).ceil() as u32;
        let default_x = match cfg.ds_position_mode {
            1 => (REF_RIGHT_X * hud_k - w as f32 * 0.5).round() as i32,
            _ => {
                let left_x = (REF_LEFT_X * hud_k - w as f32 * 0.5).round().max(3.0) as i32;
                let max_right = (85.0 * hud_k).round() as i32;
                if left_x + w as i32 > max_right {
                    (max_right - w as i32).max(2)
                } else {
                    left_x
                }
            }
        };
        let default_y = (slot0_y - diamond_margin_top).round().max(4.0) as i32;
        let custom = cfg.ds_position_mode == 2 && !(cfg.ds.x == -1 && cfg.ds.y == -1);
        let x = if custom { cfg.ds.x } else { gx + default_x };
        let y = if custom { cfg.ds.y } else { gy + default_y };
        (w, h, x.clamp(vx, (vx + vw - w as i32).max(vx)), y.clamp(vy, (vy + vh - h as i32).max(vy)))
    } else {
        // Modern HUD Capsules with embedded Decisive Strike icon (keep clear of survivor nicknames `x=178..286`!)
        let w = (192.0 * hud_k * user_k).ceil().max(134.0) as u32;
        let h = (pitch * 3.0 + cap_margin * 2.0).ceil() as u32;
        let default_x = match cfg.ds_position_mode {
            1 => (REF_RIGHT_X * hud_k).round() as i32,
            _ => (REF_RIGHT_X * hud_k).round() as i32,
        };
        let default_y = (slot0_y - cap_margin).round().max(4.0) as i32;
        let custom = cfg.ds_position_mode == 2 && !(cfg.ds.x == -1 && cfg.ds.y == -1);
        let x = if custom { cfg.ds.x } else { gx + default_x };
        let y = if custom { cfg.ds.y } else { gy + default_y };
        (w, h, x.clamp(vx, (vx + vw - w as i32).max(vx)), y.clamp(vy, (vy + vh - h as i32).max(vy)))
    };

    let mut pm = Pixmap::new(w.max(16), h.max(16))?;
    let fb = fonts();
    let digit_font = if cfg.use_square_font { &fb.square } else { &fb.ds_heavy };
    let cap_digit_font = if cfg.use_square_font { &fb.square } else { &fb.ui_bold };
    let glass = cfg.ui_theme.is_glass();

    for i in 0..4 {
        let s = slots[i];
        let show_hooked = s.last_status == SurvivorHudStatus::Hooked && !s.ds_used;
        if !s.active && !always_show_slots && !edit_override && !show_hooked {
            continue;
        }
        let cy = if cfg.ds_style == 0 {
            diamond_margin_top + i as f32 * pitch
        } else {
            cap_margin + i as f32 * pitch
        };

        let urgent = s.active && !s.expired && s.remaining_sec <= 10.0;
        let rem_frac = (1.0 - s.progress_fraction as f32).clamp(0.0, 1.0);

        if cfg.ds_style == 0 {
            // ── dbdoverlaytools.com Decisive Strike Perk Diamond ──
            let cx = w as f32 * 0.5;
            let rad = eff_rad;
            let draw_k = draw_k_global;
            let corner_r = rad * 0.11;

            // 1. Soft dark ambient drop shadow behind the perk silhouette
            if let Some(sh_outer) = rounded_diamond_path(cx, cy + 1.2 * draw_k, rad + 2.8 * draw_k, corner_r) {
                let mut sp = Paint::default();
                let a = if s.expired { (56.0 * s.progress_fraction as f32) as u8 } else { 62 };
                sp.set_color(Color::from_rgba8(6, 2, 10, a));
                sp.anti_alias = true;
                pm.fill_path(&sh_outer, &sp, FillRule::Winding, Transform::identity(), None);
            }
            if let Some(sh_inner) = rounded_diamond_path(cx, cy + 0.8 * draw_k, rad + 1.1 * draw_k, corner_r) {
                let mut sp = Paint::default();
                let a = if s.expired { (110.0 * s.progress_fraction as f32) as u8 } else { 132 };
                sp.set_color(Color::from_rgba8(8, 3, 14, a));
                sp.anti_alias = true;
                pm.fill_path(&sh_inner, &sp, FillRule::Winding, Transform::identity(), None);
            }

            if let Some(diamond) = rounded_diamond_path(cx, cy, rad, corner_r) {
                // 2. Tier 3 Very Rare DBD Purple perk base surface
                let (top_c, bot_c) = if s.expired {
                    let a = (205.0 * s.progress_fraction as f32) as u8;
                    ([64, 24, 78, a], [32, 12, 42, a])
                } else if s.active {
                    if glass {
                        ([104, 34, 128, 226], [56, 16, 74, 236])
                    } else {
                        ([108, 34, 134, 248], [54, 14, 72, 252])
                    }
                } else if s.last_status == SurvivorHudStatus::Hooked {
                    ([74, 24, 90, 234], [36, 12, 48, 242])
                } else {
                    ([46, 20, 58, if glass { 166 } else { 198 }], [24, 10, 32, if glass { 184 } else { 214 }])
                };
                fill_diamond_gradient(&mut pm, &diamond, cx, cy, rad, top_c, bot_c);

                // Subtle DBD perk cloudy inner texture highlight
                if s.active && !s.expired {
                    if let Some(inner_mist) = rounded_diamond_path(cx, cy, rad * 0.78, corner_r * 0.8) {
                        fill_diamond_gradient(
                            &mut pm,
                            &inner_mist,
                            cx,
                            cy,
                            rad * 0.78,
                            [184, 86, 214, 48],
                            [82, 22, 104, 10],
                        );
                    }
                }

                // Thin dark charcoal DBD perk inner border (just like dbdoverlaytools.com)
                let mut rim = Paint::default();
                let rim_a = if s.expired {
                    (200.0 * s.progress_fraction as f32) as u8
                } else if s.active || s.last_status == SurvivorHudStatus::Hooked {
                    236
                } else {
                    168
                };
                rim.set_color(Color::from_rgba8(14, 6, 20, rim_a));
                rim.anti_alias = true;
                pm.stroke_path(
                    &diamond,
                    &rim,
                    &Stroke {
                        width: (2.2 * draw_k).max(1.3),
                        line_join: LineJoin::Round,
                        ..Default::default()
                    },
                    Transform::identity(),
                    None,
                );

                // 3. Dim the elapsed (expired) sector UNDER the white perk icon so the hand+shard
                //    remains bright crisp white on dark purple in the elapsed half!
                if s.active && !s.expired && rem_frac < 0.996 {
                    // Full dark veil first, then punch back? Simpler: draw elapsed wedge directly!
                    // Remaining is clockwise from 12 o'clock [0..rem_frac]; elapsed is [rem_frac..1.0].
                    if let Some(el_wedge) = diamond_elapsed_wedge(cx, cy, rad * 0.96, rem_frac) {
                        let mut ep = Paint::default();
                        ep.set_color(Color::from_rgba8(10, 4, 16, 178));
                        ep.anti_alias = true;
                        pm.fill_path(&el_wedge, &ep, FillRule::Winding, Transform::identity(), None);
                    }
                }

                // 4. Official white Decisive Strike perk icon centered inside the diamond
                let icon_opacity = if s.active && !s.expired {
                    0.98
                } else if s.expired {
                    (0.70 * s.progress_fraction as f32).clamp(0.0, 1.0)
                } else if s.last_status == SurvivorHudStatus::Hooked {
                    0.82
                } else {
                    0.46
                };
                draw_ds_icon_centered(
                    &mut pm,
                    cx,
                    cy - 0.5 * draw_k,
                    rad * 1.46,
                    icon_opacity,
                    s.active && !s.expired,
                );

                // 5. Vibrant semi-opaque magenta-purple conic sweep OVER the remaining sector
                //    (tinting both the perk body, icon, and diamond edge just like dbdoverlaytools.com!)
                if s.active && !s.expired {
                    if let Some(rem_wedge) = diamond_remaining_wedge(cx, cy, rad * 1.01, rem_frac) {
                        let (w_top, w_bot) = if urgent {
                            ([226, 48, 224, 152], [178, 28, 196, 134])
                        } else {
                            ([198, 42, 232, 144], [148, 24, 190, 128])
                        };
                        fill_diamond_gradient(&mut pm, &rem_wedge, cx, cy, rad, w_top, w_bot);
                    }
                    // Luminous magenta rim highlight along the remaining perimeter
                    if let Some(arc) = diamond_perimeter_path(cx, cy, rad, rem_frac) {
                        let mut ap = Paint::default();
                        ap.set_color(Color::from_rgba8(226, 84, 255, 225));
                        ap.anti_alias = true;
                        pm.stroke_path(
                            &arc,
                            &ap,
                            &Stroke {
                                width: (1.7 * draw_k).max(1.1),
                                line_cap: LineCap::Round,
                                line_join: LineJoin::Round,
                                ..Default::default()
                            },
                            Transform::identity(),
                            None,
                        );
                    }
                }
            }

            // 6. Glowing neon magenta integer countdown centered on the bottom tip of the diamond!
            let num_sz = (20.5 * draw_k).clamp(11.0, 48.0);
            let bottom_y = cy + rad - num_sz * 0.54;
            if s.active && !s.expired {
                let sec_txt = format!("{:.0}", s.remaining_sec.ceil());
                let (core, glow) = if urgent {
                    ([255, 118, 248, 255], [255, 56, 224])
                } else {
                    ([246, 84, 255, 255], [218, 38, 255])
                };
                draw_neon_ds_text(
                    &mut pm,
                    digit_font,
                    &sec_txt,
                    cx - rad * 1.15,
                    bottom_y,
                    rad * 2.30,
                    num_sz,
                    core,
                    glow,
                    draw_k,
                );
            } else if s.expired {
                let a = (235.0 * s.progress_fraction as f32) as u8;
                let sz = (12.5 * draw_k).clamp(8.5, 28.0);
                draw_neon_ds_text(
                    &mut pm,
                    &fb.ui_bold,
                    cfg.ui_lang.t("НЕТ", "OFF"),
                    cx - rad * 1.0,
                    cy + rad - sz * 0.56,
                    rad * 2.0,
                    sz,
                    [236, 178, 248, a],
                    [170, 56, 210],
                    draw_k,
                );
            } else if s.last_status == SurvivorHudStatus::Hooked {
                let sz = (11.5 * draw_k).clamp(8.0, 26.0);
                draw_neon_ds_text(
                    &mut pm,
                    &fb.ui_bold,
                    cfg.ui_lang.t("КРЮК", "HOOK"),
                    cx - rad * 1.05,
                    cy + rad - sz * 0.56,
                    rad * 2.1,
                    sz,
                    [246, 172, 255, 245],
                    [196, 44, 232],
                    draw_k,
                );
            } else {
                let sz = (12.0 * draw_k).clamp(8.5, 28.0);
                draw_text(
                    &mut pm,
                    &fb.ui_bold,
                    &format!("S{}", i + 1),
                    cx - rad * 0.9,
                    cy + rad - sz * 0.58,
                    rad * 1.8,
                    sz,
                    [214, 192, 228, 215],
                    TextAlign::Center,
                    true,
                );
            }
        } else {
            // ── Modern Purple/Magenta HUD Capsule with official DS perk icon ──
            let ch = cap_h;
            let cap_k = (ch / 34.0).clamp(0.45, 2.6);
            let cw = w as f32 - 8.0;
            let x0 = 4.0_f32;
            let y0 = cy - ch * 0.5;
            let radius = (if glass { 11.0 } else { 9.0 }) * cap_k;
            let (accent_rgb, accent_light) = if urgent {
                ([255u8, 86, 228], [255u8, 198, 250])
            } else {
                ([214u8, 66, 248], [244u8, 182, 255])
            };

            if glass {
                glass_plate(&mut pm, x0, y0, cw, ch, radius);
                if s.active && !s.expired {
                    fill_round_rect(
                        &mut pm,
                        x0 + 1.0,
                        y0 + 1.0,
                        cw - 2.0,
                        ch - 2.0,
                        (radius - 1.0).max(2.0),
                        [184, 42, 224, 34],
                    );
                } else if s.last_status == SurvivorHudStatus::Hooked {
                    fill_round_rect(
                        &mut pm,
                        x0 + 1.0,
                        y0 + 1.0,
                        cw - 2.0,
                        ch - 2.0,
                        (radius - 1.0).max(2.0),
                        [134, 34, 168, 34],
                    );
                }
            } else {
                fill_round_rect(&mut pm, x0, y0 + 1.2 * cap_k, cw, ch, radius, [4, 4, 10, 134]);
                let fill_col = if s.active && !s.expired {
                    [24, 16, 34, 244]
                } else if s.last_status == SurvivorHudStatus::Hooked {
                    [30, 16, 38, 240]
                } else if s.expired {
                    [26, 16, 32, (215.0 * s.progress_fraction as f32) as u8]
                } else {
                    [16, 18, 27, 226]
                };
                fill_round_rect(&mut pm, x0, y0, cw, ch, radius, fill_col);
                let border_col = if s.active && !s.expired {
                    [accent_rgb[0], accent_rgb[1], accent_rgb[2], 205]
                } else if s.last_status == SurvivorHudStatus::Hooked {
                    [172, 74, 210, 200]
                } else if s.expired {
                    [118, 72, 136, (180.0 * s.progress_fraction as f32) as u8]
                } else {
                    [58, 64, 86, 215]
                };
                stroke_round_rect(&mut pm, x0, y0, cw, ch, radius, (1.2 * cap_k).max(1.0), border_col);
            }

            let content_cy = y0 + ch * if s.active && !s.expired { 0.43 } else { 0.50 };
            // Mini DS perk diamond icon on the left
            let mini_cx = x0 + 17.5 * cap_k;
            let mini_rad = 10.5 * cap_k;
            if let Some(mini_d) = rounded_diamond_path(mini_cx, content_cy, mini_rad, 1.4 * cap_k) {
                let (mt, mb) = if s.active && !s.expired {
                    ([168, 42, 206, 240], [88, 20, 118, 245])
                } else if s.last_status == SurvivorHudStatus::Hooked {
                    ([104, 30, 128, 225], [52, 14, 68, 232])
                } else {
                    ([52, 28, 66, 180], [28, 14, 38, 195])
                };
                fill_diamond_gradient(&mut pm, &mini_d, mini_cx, content_cy, mini_rad, mt, mb);
                draw_ds_icon_centered(
                    &mut pm,
                    mini_cx,
                    content_cy,
                    mini_rad * 1.48,
                    if s.active && !s.expired { 0.98 } else { 0.68 },
                    false,
                );
            }

            let mid_x = mini_cx + mini_rad + 7.5 * cap_k;
            let right_pad = 10.0 * cap_k;
            let avail_w = (x0 + cw - right_pad - mid_x).max(24.0);
            if s.active && !s.expired {
                let lbl_sz = (12.0 * cap_k).clamp(8.0, 26.0);
                let num_sz = (14.5 * cap_k).clamp(9.0, 32.0);
                draw_text(
                    &mut pm,
                    &fb.ui_bold,
                    &format!("S{}  DS", i + 1),
                    mid_x,
                    content_cy - lbl_sz * 0.54,
                    avail_w * 0.58,
                    lbl_sz,
                    [accent_light[0], accent_light[1], accent_light[2], 242],
                    TextAlign::Left,
                    true,
                );
                let time_txt = format!("{:.0}{}", s.remaining_sec.ceil(), cfg.ui_lang.t("с", "s"));
                draw_text(
                    &mut pm,
                    cap_digit_font,
                    &time_txt,
                    mid_x,
                    content_cy - num_sz * 0.56,
                    avail_w,
                    num_sz,
                    [252, 234, 255, 255],
                    TextAlign::Right,
                    true,
                );

                let track_h = (3.4 * cap_k).clamp(2.0, 6.0);
                let track_x = x0 + 9.0 * cap_k;
                let track_w = (cw - 18.0 * cap_k).max(16.0);
                let track_y = y0 + ch - track_h - 4.2 * cap_k;
                fill_round_rect(
                    &mut pm,
                    track_x,
                    track_y,
                    track_w,
                    track_h,
                    track_h * 0.5,
                    [255, 255, 255, if glass { 38 } else { 26 }],
                );
                let fill_w = (track_w * rem_frac).max(if rem_frac > 0.01 { track_h } else { 0.0 });
                if fill_w > 0.5 {
                    fill_round_rect(
                        &mut pm,
                        track_x,
                        track_y,
                        fill_w,
                        track_h,
                        track_h * 0.5,
                        [accent_rgb[0], accent_rgb[1], accent_rgb[2], 245],
                    );
                }
            } else {
                let status_txt = if s.expired {
                    format!("S{}  {}", i + 1, cfg.ui_lang.t("DS истёк", "DS expired"))
                } else {
                    format!("S{}  {}", i + 1, s.last_status.label_lang(cfg.ui_lang))
                };
                let font_sz = (12.0 * cap_k).clamp(8.0, 28.0);
                let txt_col = if s.last_status == SurvivorHudStatus::Hooked {
                    [246, 206, 255, 250]
                } else if s.expired {
                    [206, 172, 220, (235.0 * s.progress_fraction as f32) as u8]
                } else {
                    [198, 204, 222, 220]
                };
                draw_text(
                    &mut pm,
                    &fb.ui_bold,
                    &status_txt,
                    mid_x,
                    content_cy - font_sz * 0.54,
                    avail_w,
                    font_sz,
                    txt_col,
                    TextAlign::Left,
                    true,
                );
            }
        }
    }

    if edit_override {
        stroke_round_rect(&mut pm, 1.0, 1.0, w as f32 - 2.0, h as f32 - 2.0, 8.0, 1.8, [245, 158, 11, 235]);
    }
    Some((pm, ox, oy))
}

/// Builds the complementary elapsed wedge inside the 45° diamond from `rem_frac` clockwise back to 12 o'clock.
fn diamond_elapsed_wedge(cx: f32, cy: f32, inner_rad: f32, remaining_frac: f32) -> Option<SkiaPath> {
    let rem = remaining_frac.clamp(0.0, 1.0);
    if rem >= 0.996 {
        return None;
    }
    if rem <= 0.004 {
        return diamond_path(cx, cy, inner_rad);
    }
    let verts = [
        (cx, cy - inner_rad),
        (cx + inner_rad, cy),
        (cx, cy + inner_rad),
        (cx - inner_rad, cy),
        (cx, cy - inner_rad),
    ];
    let start_pos = rem * 4.0;
    let start_edge = (start_pos.floor() as usize).min(3);
    let t0 = (start_pos - start_edge as f32).clamp(0.0, 1.0);
    let (sx0, sy0) = verts[start_edge];
    let (sx1, sy1) = verts[start_edge + 1];
    let start_pt = (sx0 + (sx1 - sx0) * t0, sy0 + (sy1 - sy0) * t0);

    let mut sp = PathBuilder::new();
    sp.move_to(cx, cy);
    sp.line_to(start_pt.0, start_pt.1);
    for edge in start_edge..4 {
        let (_, _) = verts[edge];
        let (nx, ny) = verts[edge + 1];
        sp.line_to(nx, ny);
    }
    sp.close();
    sp.finish()
}

pub(crate) fn select_obsession_slot(scores: [f32; 4]) -> Option<usize> {
    let mut best_slot = 0usize;
    let mut best_score = scores[0];
    let mut second_score = 0.0f32;
    for slot in 1..4 {
        if scores[slot] > best_score {
            second_score = best_score;
            best_score = scores[slot];
            best_slot = slot;
        } else if scores[slot] > second_score {
            second_score = scores[slot];
        }
    }
    ((best_score >= 0.14 && best_score >= second_score + 0.08)
        || (best_score >= 0.085 && best_score >= second_score * 3.0 + 0.05))
        .then_some(best_slot)
}

pub(crate) fn obsession_bracket_score_masked(
    patch: &Frame,
    p_ox: i32,
    p_oy: i32,
    p_w: u32,
    p_h: u32,
    excluded_rects: &[(i32, i32, i32, i32)],
) -> f32 {
    const OBS_SIZE: u32 = 96;
    const OBS_HALF: i32 = 48;
    if patch.width != OBS_SIZE || patch.height != OBS_SIZE {
        return 0.0;
    }
    let has_occ = excluded_rects
        .iter()
        .any(|&(rx, ry, rw, rh)| p_ox < rx + rw && p_ox + p_w as i32 > rx && p_oy < ry + rh && p_oy + p_h as i32 > ry);
    let sx_k = p_w as f32 / OBS_SIZE as f32;
    let sy_k = p_h as f32 / OBS_SIZE as f32;
    let is_excluded = |x: u32, y: u32| -> bool {
        if !has_occ {
            return false;
        }
        let fx = p_ox + ((x as f32 + 0.5) * sx_k) as i32;
        let fy = p_oy + ((y as f32 + 0.5) * sy_k) as i32;
        excluded_rects
            .iter()
            .any(|&(rx, ry, rw, rh)| fx >= rx && fx < rx + rw && fy >= ry && fy < ry + rh)
    };
    let mut luma_buf = [0u8; (OBS_SIZE * OBS_SIZE) as usize];
    let mut chroma_buf = [0u8; (OBS_SIZE * OBS_SIZE) as usize];
    for y in 0..OBS_SIZE {
        let base = (y * OBS_SIZE) as usize;
        for x in 0..OBS_SIZE {
            let (b, g, r) = patch.pixel_bgr(x, y);
            let min_c = b.min(g).min(r);
            let max_c = b.max(g).max(r);
            luma_buf[base + x as usize] = ((u16::from(b) * 29 + u16::from(g) * 150 + u16::from(r) * 77) >> 8) as u8;
            chroma_buf[base + x as usize] = max_c - min_c;
        }
    }
    let classify_bone = |x: u32, y: u32| -> (bool, bool, bool) {
        let idx = (y * OBS_SIZE + x) as usize;
        let luma = luma_buf[idx];
        let chroma = chroma_buf[idx];
        // 1. Standard bone-white (`luma >= 180`)
        let std_w = luma >= 180 && chroma <= 65;
        // 2. Strict pure-white core (`luma >= 216, chroma <= 36`) for bright snow
        let hi_w = luma >= 216 && chroma <= 36;
        // 3. Thin bright-ridge claw (`luma >= 142, chroma <= 55`) with horizontal dark drop-shadow
        //    within ±5 px (resilient to dimmed HUD, ReShade, and 720p/compressed scaling!)
        let ridge_w = if luma >= 142 && chroma <= 55 && x >= 5 && x + 5 < OBS_SIZE {
            let row_base = (y * OBS_SIZE) as usize;
            let mut lmin = 255u8;
            let mut rmin = 255u8;
            for d in 2..=5usize {
                lmin = lmin.min(luma_buf[row_base + x as usize - d]);
                rmin = rmin.min(luma_buf[row_base + x as usize + d]);
            }
            luma >= lmin.saturating_add(28) && luma >= rmin.saturating_add(24)
        } else {
            false
        };
        (std_w, hi_w, ridge_w)
    };

    let (mut left_w, mut left_hi, mut left_rg, mut left_n, mut left_tot) = (0u32, 0u32, 0u32, 0u32, 0u32);
    let (mut right_w, mut right_hi, mut right_rg, mut right_n, mut right_tot) = (0u32, 0u32, 0u32, 0u32, 0u32);
    let (mut bg_w, mut bg_hi, mut bg_rg, mut bg_n) = (0u32, 0u32, 0u32, 0u32);

    for y in 0..OBS_SIZE {
        let dy = y as i32 - OBS_HALF;
        for x in 0..OBS_SIZE {
            let dx = x as i32 - OBS_HALF;
            let r2 = dx * dx + dy * dy;
            // Real DBD Obsession bone claws span radius 35..47 px on both left and right sides
            if (35 * 35..=47 * 47).contains(&r2) && dy.abs() <= 29 {
                if dx <= -27 {
                    left_tot += 1;
                    if !is_excluded(x, y) {
                        left_n += 1;
                        let (std_w, hi_w, rg_w) = classify_bone(x, y);
                        if std_w { left_w += 1; }
                        if hi_w { left_hi += 1; }
                        if rg_w { left_rg += 1; }
                    }
                } else if dx >= 27 {
                    right_tot += 1;
                    if !is_excluded(x, y) {
                        right_n += 1;
                        let (std_w, hi_w, rg_w) = classify_bone(x, y);
                        if std_w { right_w += 1; }
                        if hi_w { right_hi += 1; }
                        if rg_w { right_rg += 1; }
                    }
                }
            } else if (37 * 37..=47 * 47).contains(&r2) && dx.abs() <= 16 && (dy > 0 || dx.abs() >= 7) {
                // Top/bottom rim reference outside the claws (eliminates bright snow/white walls)
                if !is_excluded(x, y) {
                    bg_n += 1;
                    let (std_w, hi_w, rg_w) = classify_bone(x, y);
                    if std_w { bg_w += 1; }
                    if hi_w { bg_hi += 1; }
                    if rg_w { bg_rg += 1; }
                }
            }
        }
    }
    let score_pair = |lw: u32, rw: u32, bw: u32| -> f32 {
        let bg = if bg_n > 0 { bw as f32 / bg_n as f32 } else { 0.0 };
        let left_ok = left_tot > 0 && left_n * 5 >= left_tot * 3;
        let right_ok = right_tot > 0 && right_n * 5 >= right_tot * 3;
        if left_ok && right_ok {
            let lf = lw as f32 / left_n as f32;
            let rf = rw as f32 / right_n as f32;
            (lf.min(rf) - bg * 0.75).max(0.0)
        } else if right_ok {
            let rf = rw as f32 / right_n as f32;
            ((rf - bg * 0.85).max(0.0)) * 0.85
        } else if left_ok {
            let lf = lw as f32 / left_n as f32;
            ((lf - bg * 0.85).max(0.0)) * 0.85
        } else {
            0.0
        }
    };
    score_pair(left_w, right_w, bg_w)
        .max(score_pair(left_hi, right_hi, bg_hi) * 1.15)
        .max(score_pair(left_rg, right_rg, bg_rg) * 1.25)
}

#[cfg(test)]
mod render_tests {
    use super::*;
    use crate::config::{UiLang, UiTheme};

    #[test]
    fn redesigned_ds_renders_all_states_in_both_styles_and_themes() {
        let slots = [
            DsSlotDisplay { active: true, remaining_sec: 47.4, progress_fraction: 0.21, expired: false, ds_used: false, last_status: SurvivorHudStatus::Other, last_score: 0.0 },
            DsSlotDisplay { active: true, remaining_sec: 11.2, progress_fraction: 0.81, expired: false, ds_used: false, last_status: SurvivorHudStatus::Other, last_score: 0.0 },
            DsSlotDisplay { active: false, remaining_sec: 0.0, progress_fraction: 0.0, expired: false, ds_used: false, last_status: SurvivorHudStatus::Hooked, last_score: 0.9 },
            DsSlotDisplay { active: false, remaining_sec: 0.0, progress_fraction: 0.0, expired: false, ds_used: false, last_status: SurvivorHudStatus::Other, last_score: 0.0 },
        ];
        for style in [0, 1] {
            for theme in [UiTheme::Graphite, UiTheme::LiquidGlass] {
                for lang in [UiLang::Ru, UiLang::En] {
                    let mut cfg = Config::default();
                    cfg.ds_style = style;
                    cfg.ds_always_show_slots = true;
                    cfg.ui_theme = theme;
                    cfg.ui_lang = lang;
                    let (pm, _, _) = render_ds_overlay(&cfg, &slots, None).expect("DS overlay renders");
                    assert!(pm.width() >= 56 && pm.height() >= 200);
                    assert!(pm.data().chunks_exact(4).any(|px| px[3] > 180));
                }
            }
        }
    }

    #[test]
    #[ignore]
    fn export_ds_design_previews() {
        let out_dir = std::path::PathBuf::from("target/qa/ds-redesign");
        std::fs::create_dir_all(&out_dir).unwrap();
        let slots = [
            DsSlotDisplay { active: true, remaining_sec: 47.4, progress_fraction: 0.21, expired: false, ds_used: false, last_status: SurvivorHudStatus::Other, last_score: 0.0 },
            DsSlotDisplay { active: true, remaining_sec: 11.2, progress_fraction: 0.81, expired: false, ds_used: false, last_status: SurvivorHudStatus::Other, last_score: 0.0 },
            DsSlotDisplay { active: false, remaining_sec: 0.0, progress_fraction: 0.0, expired: false, ds_used: false, last_status: SurvivorHudStatus::Hooked, last_score: 0.9 },
            DsSlotDisplay { active: false, remaining_sec: 0.0, progress_fraction: 0.0, expired: false, ds_used: false, last_status: SurvivorHudStatus::Other, last_score: 0.0 },
        ];
        for (sname, style) in [("diamond", 0), ("capsule", 1)] {
            for (tname, theme) in [("graphite", UiTheme::Graphite), ("glass", UiTheme::LiquidGlass)] {
                let mut cfg = Config::default();
                cfg.ds_style = style;
                cfg.ds_always_show_slots = true;
                cfg.ui_theme = theme;
                cfg.ui_lang = UiLang::Ru;
                let (pm, _, _) = render_ds_overlay(&cfg, &slots, None).unwrap();
                pm.save_png(out_dir.join(format!("ds-{sname}-{tname}.png"))).unwrap();
            }
        }
    }

    #[test]
    fn obsession_detector_finds_obsession_claws_on_real_hud_screenshot() {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
        let img = image::open(root.join("tests/fixtures/teammate-perks/pair02.png"))
            .unwrap()
            .into_rgba8();
        let (w, h) = img.dimensions();
        let mut bgra = img.into_raw();
        for px in bgra.chunks_exact_mut(4) {
            px.swap(0, 2);
        }
        let frame = Frame::from_bgra(w, h, bgra);
        let det = HudGlyphDetector::load(&root.join("assets"));
        assert_eq!(
            det.detect_obsession_slot(&frame, 100),
            Some(1),
            "slot 1 (Steve) wears the white Obsession claws in pair02.png"
        );
    }

    #[test]
    fn ds_countdown_stops_on_proc_drop_or_save_and_locks_second_hook_after_proc() {
        use std::time::Duration;
        use SurvivorHudStatus::*;

        let step = |tr: &mut DsTracker, t: Instant, st: [SurvivorHudStatus; 4], obs: Option<usize>| {
            // Three reads spanning 360ms satisfy STABLE_READS == 2 AND HOOKED_TO_OTHER_MIN_MS (320ms)
            tr.update_at(t, st, [0.9; 4], true, true, obs);
            tr.update_at(t + Duration::from_millis(180), st, [0.9; 4], true, true, obs);
            tr.update_at(t + Duration::from_millis(360), st, [0.9; 4], true, true, obs);
        };

        let t0 = Instant::now();

        // 1. DS procced on 1st hook -> stops immediately, marks ds_used, AND does NOT start on 2nd hook!
        let mut tr = DsTracker::new();
        step(&mut tr, t0, [Other, Other, Hooked, Other], Some(0));
        step(&mut tr, t0 + Duration::from_secs(2), [Other, Other, Other, Other], Some(0));
        assert!(tr.display_readonly(60)[2].active, "1st unhook starts DS");
        step(&mut tr, t0 + Duration::from_secs(10), [Other, Other, Dying, Other], Some(0));
        assert!(tr.display_readonly(60)[2].active, "downing keeps DS running");
        step(&mut tr, t0 + Duration::from_secs(14), [Other, Other, Carried, Other], Some(0));
        assert!(tr.display_readonly(60)[2].active, "carrying keeps DS running");
        step(&mut tr, t0 + Duration::from_secs(17), [Other, Other, Other, Other], Some(2));
        let d = tr.display_readonly(60)[2];
        assert!(!d.active && d.ds_used, "DS stun stops countdown immediately and marks ds_used");
        // Second hook + unhook on the SAME survivor in the SAME match -> DS must NOT activate!
        step(&mut tr, t0 + Duration::from_secs(30), [Other, Other, Hooked, Other], Some(2));
        step(&mut tr, t0 + Duration::from_secs(40), [Other, Other, Other, Other], Some(2));
        assert!(!tr.display_readonly(60)[2].active, "2nd unhook must NOT restart DS after survivor already procced DS");
        assert!(tr.display_readonly(60)[2].ds_used, "ds_used remains set for the match");
        // Next match resets ds_used cleanly!
        tr.clear();
        step(&mut tr, t0 + Duration::from_secs(50), [Other, Other, Hooked, Other], Some(0));
        step(&mut tr, t0 + Duration::from_secs(52), [Other, Other, Other, Other], Some(0));
        assert!(tr.display_readonly(60)[2].active && !tr.display_readonly(60)[2].ds_used);

        // 2. Locker grab DS (no Dying phase): Other -> Carried -> Other + becomes Obsession -> stops + locks 2nd hook
        let mut tr = DsTracker::new();
        step(&mut tr, t0, [Hooked, Other, Other, Other], Some(3));
        step(&mut tr, t0 + Duration::from_secs(2), [Other, Other, Other, Other], Some(3));
        step(&mut tr, t0 + Duration::from_secs(8), [Carried, Other, Other, Other], Some(3));
        step(&mut tr, t0 + Duration::from_secs(11), [Other, Other, Other, Other], Some(0));
        assert!(!tr.display_readonly(60)[0].active && tr.display_readonly(60)[0].ds_used);
        step(&mut tr, t0 + Duration::from_secs(20), [Hooked, Other, Other, Other], Some(0));
        step(&mut tr, t0 + Duration::from_secs(25), [Other, Other, Other, Other], Some(0));
        assert!(!tr.display_readonly(60)[0].active, "2nd hook stays locked after locker-grab DS");

        // 3. Delayed Obsession claw animation (+0.5s after Carried -> Other): timer stops immediately AND locks ds_used once claws appear
        let mut tr = DsTracker::new();
        step(&mut tr, t0, [Other, Other, Hooked, Other], Some(0));
        step(&mut tr, t0 + Duration::from_secs(2), [Other, Other, Other, Other], Some(0));
        step(&mut tr, t0 + Duration::from_secs(10), [Other, Other, Carried, Other], Some(0));
        step(&mut tr, t0 + Duration::from_secs(13), [Other, Other, Other, Other], Some(0));
        assert!(!tr.display_readonly(60)[2].active, "timer stops immediately on Carried->Other");
        step(&mut tr, t0 + Duration::from_millis(13_500), [Other, Other, Other, Other], Some(2));
        assert!(tr.display_readonly(60)[2].ds_used, "delayed Obsession switch marks DS as used");

        // 4. Flashlight / pallet save (Obsession stays on slot 0): timer stops immediately, ds_used stays false so 2nd hook still works!
        let mut tr = DsTracker::new();
        step(&mut tr, t0, [Other, Other, Hooked, Other], Some(0));
        step(&mut tr, t0 + Duration::from_secs(2), [Other, Other, Other, Other], Some(0));
        step(&mut tr, t0 + Duration::from_secs(10), [Other, Other, Carried, Other], Some(0));
        step(&mut tr, t0 + Duration::from_secs(12), [Other, Other, Other, Other], Some(0));
        step(&mut tr, t0 + Duration::from_secs(15), [Other, Other, Other, Other], Some(0));
        assert!(!tr.display_readonly(60)[2].active, "teammate flashlight/pallet save stops active DS timer immediately");
        assert!(!tr.display_readonly(60)[2].ds_used, "teammate save does NOT consume survivor's DS for 2nd hook");
        step(&mut tr, t0 + Duration::from_secs(20), [Other, Other, Hooked, Other], Some(0));
        step(&mut tr, t0 + Duration::from_secs(25), [Other, Other, Other, Other], Some(0));
        assert!(tr.display_readonly(60)[2].active, "2nd hook still tracks DS since DS did not proc on 1st hook");

        // 5. Killer drops survivor back to ground (Carried -> Dying): timer stops immediately, ds_used stays false!
        let mut tr = DsTracker::new();
        step(&mut tr, t0, [Other, Hooked, Other, Other], Some(1));
        step(&mut tr, t0 + Duration::from_secs(2), [Other, Other, Other, Other], Some(1));
        step(&mut tr, t0 + Duration::from_secs(10), [Other, Carried, Other, Other], Some(1));
        step(&mut tr, t0 + Duration::from_secs(13), [Other, Dying, Other, Other], Some(1));
        assert!(!tr.display_readonly(60)[1].active, "killer dropping survivor stops active DS timer immediately");
        assert!(!tr.display_readonly(60)[1].ds_used, "drop without DS proc does NOT lock 2nd hook");

        // 6. Full 15s wiggle escape on existing Obsession: timer stops immediately, ds_used stays false (wiggle != DS)
        let mut tr = DsTracker::new();
        step(&mut tr, t0, [Other, Hooked, Other, Other], Some(1));
        step(&mut tr, t0 + Duration::from_secs(2), [Other, Other, Other, Other], Some(1));
        step(&mut tr, t0 + Duration::from_secs(10), [Other, Carried, Other, Other], Some(1));
        step(&mut tr, t0 + Duration::from_secs(25), [Other, Other, Other, Other], Some(1));
        assert!(!tr.display_readonly(60)[1].active, "escape from shoulder stops DS timer");
        assert!(!tr.display_readonly(60)[1].ds_used, "15s wiggle does not mark DS as used");

        // 7. Fallback when Obsession claws are occluded (obs = None): 3.5s Carried->Other stops DS immediately
        //    and locks 2nd hook once survivor stays Other >= 1.2s (not a hooking crossfade!)
        let mut tr = DsTracker::new();
        step(&mut tr, t0, [Other, Other, Other, Hooked], None);
        step(&mut tr, t0 + Duration::from_secs(2), [Other, Other, Other, Other], None);
        step(&mut tr, t0 + Duration::from_secs(10), [Other, Other, Other, Carried], None);
        step(&mut tr, t0 + Duration::from_millis(13_500), [Other, Other, Other, Other], None);
        assert!(!tr.display_readonly(60)[3].active, "Carried->Other stops DS immediately even when obs is None");
        step(&mut tr, t0 + Duration::from_millis(14_900), [Other, Other, Other, Other], None);
        assert!(tr.display_readonly(60)[3].ds_used, "sustained Other after Carried locks ds_used");
    }

    #[test]
    fn ds_left_diamond_and_capsules_never_self_occlude_hook_or_unhook() {
        use std::time::Duration;
        use SurvivorHudStatus::*;

        let root = Path::new(env!("CARGO_MANIFEST_DIR"));
        let det = HudGlyphDetector::load(&root.join("assets"));
        let hooked_glyph = image::open(root.join("assets/ui/killer_hud/hooked.png")).unwrap().to_luma8();

        let make_hud_frame = |slot2_hooked: bool| -> Frame {
            let mut frame = Frame::from_bgra(460, 1080, vec![28u8; 460 * 1080 * 4]);
            let raw = frame.bgra_mut();
            for (slot, &py) in REF_PORTRAIT_Y.iter().enumerate() {
                let py = py as i32;
                for dy in -30..=30 {
                    for dx in -30..=30 {
                        if dx * dx + dy * dy <= 30 * 30 {
                            let x = (REF_PORTRAIT_X as i32 + dx) as usize;
                            let y = (py + dy) as usize;
                            let off = (y * 460 + x) * 4;
                            let v = if dx * dx + dy * dy >= 25 * 25 { 34 } else if dx > 0 { 132 } else { 74 };
                            raw[off..off + 3].fill(v);
                            raw[off + 3] = 255;
                        }
                    }
                }
                if slot2_hooked && slot == 2 {
                    let left = REF_PORTRAIT_X as i32 - hooked_glyph.width() as i32 / 2;
                    let top = py - hooked_glyph.height() as i32 / 2;
                    for (gx, gy, p) in hooked_glyph.enumerate_pixels() {
                        if p[0] > 128 {
                            let off = ((top + gy as i32) as usize * 460 + (left + gx as i32) as usize) * 4;
                            raw[off..off + 3].fill(248);
                        }
                    }
                }
                let ny = py + 13;
                for x in (188..264).step_by(3) {
                    for dy in -2i32..=2 {
                        let off = ((ny + dy) as usize * 460 + x as usize) * 4;
                        let v = if dy == 0 { 242 } else { 32 };
                        raw[off..off + 3].fill(v);
                    }
                }
            }
            frame
        };

        let hooked_frame = make_hud_frame(true);
        let unhooked_frame = make_hud_frame(false);
        let game = Some(crate::capture::WindowRect { hwnd: 0, pid: 0, x: 0, y: 0, width: 1920, height: 1080 });

        for &(style, scale) in &[(0, 70), (0, 100), (0, 140), (1, 100)] {
            let mut cfg = Config::default();
            cfg.ds_style = style;
            cfg.ds_position_mode = 0;
            cfg.ds.scale = scale;
            cfg.exclude_from_capture = false;

            let mut tr = DsTracker::new();
            let t0 = Instant::now();
            // Step 1: Hooked detected cleanly (no DS overlay yet) -> DS overlay renders "КРЮК"
            for step_i in 0..3 {
                let (st, sc, occ, vis, _) =
                    det.scan_frame_with_strength_masked_ex(&hooked_frame, 100, &[], tr.hooked_slots());
                assert!(vis && st[2] == Hooked && !occ[2], "style={style} scale={scale}: initial hook must detect");
                tr.update_at_ex(t0 + Duration::from_millis(step_i * 180), st, sc, occ, vis, true, None);
            }
            let disp_hooked = tr.display_readonly(60);
            assert!(!disp_hooked[2].active, "style={style} scale={scale}: DS must NOT start while still hooked");
            assert_eq!(disp_hooked[2].last_status, Hooked);

            // Step 2: Now render our own DS overlay and feed its padded rect back as excluded_rects!
            let (pm, ox, oy) = render_ds_overlay(&cfg, &disp_hooked, game).expect("DS renders hooked diamond/capsule");
            let own_rects = [(ox - 2, oy - 2, pm.width() as i32 + 4, pm.height() as i32 + 4)];

            // Stay hooked for 10 frames WITH our own overlay rect active -> MUST remain Hooked and NEVER start DS!
            for step_i in 0..10 {
                let (st, sc, occ, vis, _) =
                    det.scan_frame_with_strength_masked_ex(&hooked_frame, 100, &own_rects, tr.hooked_slots());
                assert!(vis, "style={style} scale={scale}: HUD must stay visible while hooked");
                assert_eq!(st[2], Hooked, "style={style} scale={scale}: own DS overlay must NEVER mask Hooked on hook!");
                tr.update_at_ex(t0 + Duration::from_millis(1000 + step_i * 140), st, sc, occ, vis, true, None);
                assert!(!tr.display_readonly(60)[2].active, "style={style} scale={scale}: DS must NEVER start on hook!");
            }

            // Step 3: Survivor unhooks WITH our own overlay rect still active -> DS MUST start!
            for step_i in 0..4 {
                let (st, sc, occ, vis, _) =
                    det.scan_frame_with_strength_masked_ex(&unhooked_frame, 100, &own_rects, tr.hooked_slots());
                assert!(vis, "style={style} scale={scale}: HUD must remain visible on unhook!");
                assert_eq!(st[2], Other, "style={style} scale={scale}: unhook must read as Other");
                tr.update_at_ex(t0 + Duration::from_millis(3000 + step_i * 140), st, sc, occ, vis, true, None);
            }
            assert!(
                tr.display_readonly(60)[2].active,
                "style={style} scale={scale}: unhook MUST start DS 60s countdown!"
            );
        }
    }

    #[test]
    fn ds_fast_65ms_scan_rejects_hook_flicker_and_carried_hook_crossfade_and_occluded_slot() {
        use std::time::Duration;
        use SurvivorHudStatus::*;

        let t0 = Instant::now();
        let mut tr = DsTracker::new();

        // Enter Hooked on slot 1
        tr.update_at_ex(t0, [Other, Hooked, Other, Other], [0.9; 4], [false; 4], true, true, Some(0));
        tr.update_at_ex(t0 + Duration::from_millis(65), [Other, Hooked, Other, Other], [0.9; 4], [false; 4], true, true, Some(0));

        // 1. 4 consecutive 65ms frames (195ms) of Stage-2 Entity claw flicker (Other) -> back to Hooked:
        //    MUST NOT start DS on the hook!
        for i in 0..4 {
            tr.update_at_ex(
                t0 + Duration::from_millis(500 + i * 65),
                [Other, Other, Other, Other],
                [0.2; 4],
                [false; 4],
                true,
                true,
                Some(0),
            );
        }
        tr.update_at_ex(t0 + Duration::from_millis(800), [Other, Hooked, Other, Other], [0.9; 4], [false; 4], true, true, Some(0));
        assert!(!tr.display_readonly(60)[1].active, "200ms Stage-2 claw flicker must NOT start DS on hook");

        // 2. Occluded slot while hooked (even for 2 full seconds!) -> holds Hooked, NEVER starts DS!
        for i in 0..10 {
            tr.update_at_ex(
                t0 + Duration::from_millis(1200 + i * 200),
                [Other, Other, Other, Other],
                [0.0; 4],
                [false, true, false, false],
                true,
                true,
                Some(0),
            );
        }
        assert!(!tr.display_readonly(60)[1].active, "occluded portrait must hold Hooked and never trigger DS");
        assert_eq!(tr.display_readonly(60)[1].last_status, Hooked);

        // 3. Genuine unhook (>= 320ms continuous Other) starts DS cleanly
        for i in 0..6 {
            tr.update_at_ex(
                t0 + Duration::from_millis(4000 + i * 80),
                [Other, Other, Other, Other],
                [0.1; 4],
                [false; 4],
                true,
                true,
                Some(0),
            );
        }
        assert!(tr.display_readonly(60)[1].active, "real unhook must start DS");

        // 4. Killer picks up survivor (Carried), walks to hook, and hooking animation crossfades
        //    Carried -> Other (260ms) -> Hooked while obs is None: MUST NOT falsely lock ds_used = true!
        for i in 0..3 {
            tr.update_at_ex(
                t0 + Duration::from_millis(10_000 + i * 80),
                [Other, Carried, Other, Other],
                [0.9; 4],
                [false; 4],
                true,
                true,
                None,
            );
        }
        // 260ms icon crossfade as Other right before Hooked icon fades in
        for i in 0..4 {
            tr.update_at_ex(
                t0 + Duration::from_millis(13_000 + i * 65),
                [Other, Other, Other, Other],
                [0.1; 4],
                [false; 4],
                true,
                true,
                None,
            );
        }
        // Hooked icon appears 350ms later -> cancels pending ds_used confirmation!
        for i in 0..3 {
            tr.update_at_ex(
                t0 + Duration::from_millis(13_350 + i * 65),
                [Other, Hooked, Other, Other],
                [0.9; 4],
                [false; 4],
                true,
                true,
                None,
            );
        }
        assert!(!tr.display_readonly(60)[1].ds_used, "Carried->Other->Hooked crossfade must NOT lock ds_used!");

        // Second unhook must still work!
        for i in 0..6 {
            tr.update_at_ex(
                t0 + Duration::from_millis(18_000 + i * 80),
                [Other, Other, Other, Other],
                [0.1; 4],
                [false; 4],
                true,
                true,
                None,
            );
        }
        assert!(tr.display_readonly(60)[1].active, "2nd unhook must still trigger DS when 1st hook had no DS proc");
    }

    #[test]
    fn ds_suppresses_post_gap_fake_unhook_ignores_expired_fade_and_tracks_hidden_duration() {
        use std::time::Duration;
        use SurvivorHudStatus::*;

        let t0 = Instant::now();
        let mut tr = DsTracker::new();
        tr.set_duration_sec(60);

        // 1. Survivor is Hooked, then match ends / HUD disappears for 700ms, then returns as Other:
        //    post-gap 1.2s unhook suppression must prevent fake DS activation!
        tr.update_at_ex(t0, [Hooked, Other, Other, Other], [0.9; 4], [false; 4], true, true, None);
        tr.update_at_ex(t0 + Duration::from_millis(120), [Hooked, Other, Other, Other], [0.9; 4], [false; 4], true, true, None);
        assert!(tr.has_visible_state());
        // HUD disappears for 700ms
        tr.update_at_ex(t0 + Duration::from_millis(400), [Other; 4], [0.0; 4], [false; 4], false, true, None);
        tr.update_at_ex(t0 + Duration::from_millis(1100), [Other; 4], [0.0; 4], [false; 4], false, true, None);
        // HUD returns with Other for 600ms (still inside 1.2s suppression window)
        for i in 0..5 {
            tr.update_at_ex(
                t0 + Duration::from_millis(1200 + i * 120),
                [Other; 4],
                [0.1; 4],
                [false; 4],
                true,
                true,
                None,
            );
        }
        assert!(!tr.display_readonly(60)[0].active, "post-HUD-gap Hooked->Other must NOT start fake DS");

        // 2. Carried -> Other during expired fade window (seconds 60.5..62.0 — inside the old +3s grace!)
        //    must NOT lock ds_used when pickup started AFTER DS expired!
        tr.clear();
        tr.update_at_ex(t0, [Other, Hooked, Other, Other], [0.9; 4], [false; 4], true, true, Some(0));
        tr.update_at_ex(t0 + Duration::from_millis(120), [Other, Hooked, Other, Other], [0.9; 4], [false; 4], true, true, Some(0));
        for i in 0..5 {
            tr.update_at_ex(t0 + Duration::from_millis(1000 + i * 100), [Other; 4], [0.1; 4], [false; 4], true, true, Some(0));
        }
        assert!(tr.display_readonly(60)[1].active);
        // Pickup starts at 60.6s after unhook (DS expired at 60s!): must NOT lock ds_used!
        tr.update_at_ex(t0 + Duration::from_millis(61_900), [Other, Carried, Other, Other], [0.9; 4], [false; 4], true, true, Some(0));
        tr.update_at_ex(t0 + Duration::from_millis(62_050), [Other, Carried, Other, Other], [0.9; 4], [false; 4], true, true, Some(0));
        tr.update_at_ex(t0 + Duration::from_millis(62_400), [Other; 4], [0.1; 4], [false; 4], true, true, Some(1));
        tr.update_at_ex(t0 + Duration::from_millis(62_600), [Other; 4], [0.1; 4], [false; 4], true, true, Some(1));
        assert!(!tr.display_readonly(60)[1].ds_used, "Carried->Other starting at 60.6s after DS expiry must NOT mark ds_used!");

        // 3. Pickup starting BEFORE expiry (59.0s) and finishing at 61.5s DOES count as DS stun!
        tr.clear();
        tr.update_at_ex(t0, [Other, Hooked, Other, Other], [0.9; 4], [false; 4], true, true, Some(0));
        tr.update_at_ex(t0 + Duration::from_millis(120), [Other, Hooked, Other, Other], [0.9; 4], [false; 4], true, true, Some(0));
        for i in 0..5 {
            tr.update_at_ex(t0 + Duration::from_millis(1000 + i * 100), [Other; 4], [0.1; 4], [false; 4], true, true, Some(0));
        }
        tr.update_at_ex(t0 + Duration::from_millis(60_100), [Other, Carried, Other, Other], [0.9; 4], [false; 4], true, true, Some(0));
        tr.update_at_ex(t0 + Duration::from_millis(60_250), [Other, Carried, Other, Other], [0.9; 4], [false; 4], true, true, Some(0));
        tr.update_at_ex(t0 + Duration::from_millis(62_200), [Other; 4], [0.1; 4], [false; 4], true, true, Some(1));
        tr.update_at_ex(t0 + Duration::from_millis(62_400), [Other; 4], [0.1; 4], [false; 4], true, true, Some(1));
        assert!(tr.display_readonly(60)[1].ds_used, "Carried started at 59s and escaping as Obsession at 61s MUST mark ds_used!");
    }

    #[test]
    fn single_survivor_1v1_hud_detects_slot0_and_gen_counter_but_rejects_lobby() {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
        let det = HudGlyphDetector::load(&root.join("assets"));
        // 1. Dark flat Lobby frame -> rejected
        let lobby = Frame::from_bgra(1920, 1080, vec![22u8; 1920 * 1080 * 4]);
        assert!(!det.has_single_survivor_hud(&lobby, 100, &[]));

        // 2. Synthetic 1v1 Survivor HUD (slot 0 portrait + slot 0 nickname + bottom-left gen digit, slots 1..3 empty!)
        let mut bgra = vec![24u8; 1920 * 1080 * 4];
        let set_px = |buf: &mut [u8], x: usize, y: usize, b: u8, g: u8, r: u8| {
            let i = (y * 1920 + x) * 4;
            buf[i] = b;
            buf[i + 1] = g;
            buf[i + 2] = r;
            buf[i + 3] = 255;
        };
        // Slot 0 portrait centered at (REF_PORTRAIT_X=128, REF_PORTRAIT_Y[0]=454)
        for dy in -26i32..=26 {
            for dx in -26i32..=26 {
                let d2 = dx * dx + dy * dy;
                if d2 <= 24 * 24 {
                    let v = if ((dx + dy) & 4) == 0 { 165 } else { 55 };
                    set_px(&mut bgra, (128 + dx) as usize, (454 + dy) as usize, v, v, v);
                }
            }
        }
        // Slot 0 nickname strokes centered at y = 454 + 13 = 467 (`x = 186..255`)
        for x in (186..255).step_by(5) {
            for y in 465..470 {
                set_px(&mut bgra, x, y, 225, 225, 225);
                set_px(&mut bgra, x + 1, y, 225, 225, 225);
            }
        }
        // Bottom-left generator digit strokes at x=85..145, y=812..844
        for y in (814..842).step_by(6) {
            for x in 90..135 {
                set_px(&mut bgra, x, y, 235, 235, 235);
                set_px(&mut bgra, x, y + 1, 235, 235, 235);
            }
        }
        let surv_1v1 = Frame::from_bgra(1920, 1080, bgra);
        let (_, _, generic_hud, strong_hud) = det.scan_frame_with_strength_masked(&surv_1v1, 100, &[]);
        assert!(!strong_hud, "1-slot HUD must not satisfy 3-slot strong_in_match_hud");
        let _ = generic_hud;
        assert!(
            det.has_single_survivor_hud(&surv_1v1, 100, &[]),
            "1v1 Survivor HUD (slot 0 + gen counter) MUST pass has_single_survivor_hud!"
        );
    }

    #[test]
    fn winter_killer_lobby_sidebar_icons_and_snow_never_trigger_strong_hud() {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
        let det = HudGlyphDetector::load(&root.join("assets"));

        // Reproduce the Winter Bone Chill Killer Lobby layout (1920x1080):
        // - 4 vertical colored sidebar icons at x=55..112 clipping ONLY the left quarter of
        //   the survivor portrait patches (x=84..172), while the right half (x=128..172) is dark lobby bg.
        // - Patchy snow + mud + campfire glow in the name strips (x=178..286) WITHOUT sharp letter strokes.
        let mut bgra = vec![24u8; 1920 * 1080 * 4];
        let set_px = |buf: &mut [u8], x: usize, y: usize, b: u8, g: u8, r: u8| {
            let i = (y * 1920 + x) * 4;
            buf[i] = b;
            buf[i + 1] = g;
            buf[i + 2] = r;
            buf[i + 3] = 255;
        };
        // Off-center left sidebar icons at x=55..112, y centered near each portrait row
        for &cy in &[454usize, 543, 630, 719] {
            for y in (cy - 28)..(cy + 28) {
                for x in 55..112 {
                    let bright = ((x + y) & 8) == 0;
                    let (b, g, r) = if bright { (215, 195, 175) } else { (45, 55, 70) };
                    set_px(&mut bgra, x, y, b, g, r);
                }
            }
            // Smooth broad snow patch + dark mud in x=178..286 (triggers gray/bright_frac, NOT crisp text edges!)
            for y in (cy + 2)..(cy + 26) {
                for x in 178..286 {
                    if x < 235 {
                        set_px(&mut bgra, x, y, 200, 195, 190); // flat snow drift
                    } else {
                        set_px(&mut bgra, x, y, 40, 42, 46); // dark mud
                    }
                }
            }
        }
        let winter_lobby = Frame::from_bgra(1920, 1080, bgra);
        let (_, _, _hud_vis, strong_hud) = det.scan_frame_with_strength_masked(&winter_lobby, 100, &[]);
        assert!(
            !strong_hud,
            "Off-center Winter Lobby sidebar icons + flat snow MUST NOT trigger strong_in_match_hud!"
        );
        assert!(
            !det.has_single_survivor_hud(&winter_lobby, 100, &[]),
            "Off-center Winter Lobby sidebar icons MUST NOT trigger has_single_survivor_hud!"
        );
    }

    #[test]
    fn ds_five_second_esc_menu_preserves_active_timer_and_spent_flag() {
        use std::time::Duration;
        let mut tracker = DsTracker::new();
        let t0 = Instant::now();
        let hooked = [SurvivorHudStatus::Hooked, SurvivorHudStatus::Other, SurvivorHudStatus::Other, SurvivorHudStatus::Other];
        let other = [SurvivorHudStatus::Other; 4];
        let scores = [0.95, 0.0, 0.0, 0.0];

        // Hook slot 0 -> Unhook slot 0 -> starts 60s DS timer; mark slot 1 DS spent
        tracker.update_at_ex(t0, hooked, scores, [false; 4], true, true, None);
        tracker.update_at_ex(t0 + Duration::from_millis(150), hooked, scores, [false; 4], true, true, None);
        for i in 0..5 {
            tracker.update_at_ex(
                t0 + Duration::from_millis(1000 + i * 100),
                other,
                [0.0; 4],
                [false; 4],
                true,
                true,
                None,
            );
        }
        tracker.ds_used[1] = true;
        assert!(tracker.any_active());
        assert!(tracker.has_any_match_state());

        // 5.5s Esc menu visit (HUD absent): MUST preserve active 60s DS timer AND spent ds_used flag!
        tracker.update_at_ex(t0 + Duration::from_secs(2), other, [0.0; 4], [false; 4], false, true, None);
        tracker.update_at_ex(t0 + Duration::from_millis(7500), other, [0.0; 4], [false; 4], false, true, None);
        assert!(tracker.any_active(), "5.5s Esc menu must NOT wipe active DS timer!");
        assert!(tracker.ds_used[1], "5.5s Esc menu must NOT wipe spent ds_used flag!");

        // Orphaned >= 12s HUD absence fallback still wipes cleanly
        tracker.update_at_ex(t0 + Duration::from_secs(15), other, [0.0; 4], [false; 4], false, true, None);
        assert!(!tracker.any_active(), "12s orphaned HUD absence must still clean up");
        assert!(!tracker.has_any_match_state());
    }
}
