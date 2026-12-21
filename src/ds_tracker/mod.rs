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

#[cfg(test)]
pub const REF_HEIGHT: f32 = crate::cv_util::REF_HUD_H;
pub const REF_PORTRAIT_X: f32 = crate::cv_util::HUD_PORTRAIT_X;
pub const REF_PORTRAIT_Y: [f32; 4] = crate::cv_util::HUD_PORTRAIT_Y;
pub const REF_LEFT_X: f32 = 43.0;
pub const REF_RIGHT_X: f32 = 290.0;
pub const PATCH_HALF: i32 = 44;
pub const PATCH_SIZE: u32 = 88;
pub const GLYPH_RADIUS: i32 = 38;
pub const GLYPH_WHITE_LEVELS: [u8; 4] = [195, 150, 110, 80];
pub const GLYPH_THRESHOLD: f32 = 0.58;
/// Higher threshold for the compact square-ish `Carried` silhouette (`33x33`), preventing pale/white-hooded
/// survivor portraits (e.g. Aurora Stardotter) from flapping `Other <-> Carried` at 0.58..0.62 while real
/// `Carried` glyphs score 0.79..0.95.
pub(super) const CARRIED_GLYPH_THRESHOLD: f32 = 0.66;
pub(super) const HOOKED_HOLD_THRESHOLD: f32 = 0.48;

#[inline]
pub(super) fn glyph_threshold_for(status: SurvivorHudStatus) -> f32 {
    match status {
        SurvivorHudStatus::Carried => CARRIED_GLYPH_THRESHOLD,
        _ => GLYPH_THRESHOLD,
    }
}
pub(super) const HOOKED_TO_OTHER_MIN_MS: u64 = 320;
pub const STABLE_READS: u32 = 2;
pub const EXPIRED_FADE_SEC: f64 = 4.5;
pub(super) const DS_CARRY_MAX_SEC: f64 = 10.0;
pub(super) const DS_OBS_FOLLOWUP_SEC: f64 = 1.8;
pub(super) const DS_USED_CONFIRM_SEC: f64 = 1.2;

pub(super) const PATCH_SIDE: usize = PATCH_SIZE as usize;

pub struct DsTracker {
    pub(super) stable: [Option<SurvivorHudStatus>; 4],
    pub(super) candidate: [Option<SurvivorHudStatus>; 4],
    pub(super) candidate_since: [Option<Instant>; 4],
    pub(super) count: [u32; 4],
    pub(super) started_at: [Option<Instant>; 4],
    pub(super) ds_used: [bool; 4],
    pub(super) carried_since: [Option<Instant>; 4],
    pub(super) carried_was_obsession: [bool; 4],
    pub(super) pending_ds_obs_check: [Option<Instant>; 4],
    pub(super) pending_ds_used_confirm: [Option<Instant>; 4],
    pub(super) was_dying_during_ds: [bool; 4],
    pub(super) obsession_stable: Option<usize>,
    pub(super) obsession_cand: Option<usize>,
    pub(super) obsession_count: u32,
    pub(super) last_raw: [SurvivorHudStatus; 4],
    pub(super) last_score: [f32; 4],
    pub(super) hud_hidden_since: Option<Instant>,
    pub(super) suppress_unhook_until: Option<Instant>,
    pub(super) manual_or_demo: bool,
    pub(super) duration_sec: i32,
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
            manual_or_demo: false,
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
        self.manual_or_demo = false;
        self.hud_visible = false;
        self.any_down_for_1v1 = false;
        self.any_new_down_for_1v1 = false;
    }

    pub(super) fn clear_slot_ds(&mut self, slot: usize) {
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
            self.manual_or_demo = false;
        }
    }

    pub fn trigger_manual_preview(&mut self, slot: usize) {
        if slot < 4 {
            self.clear_slot_ds(slot);
            self.ds_used[slot] = false;
            self.started_at[slot] = Some(Instant::now());
            self.manual_or_demo = true;
        }
    }

    pub fn toggle_demo(&mut self, duration_sec: i32) {
        if self.started_at.iter().any(|s| s.is_some()) {
            for slot in 0..4 {
                self.clear_slot_ds(slot);
                self.ds_used[slot] = false;
            }
            self.manual_or_demo = false;
        } else {
            let now = Instant::now();
            self.ds_used = [false; 4];
            self.started_at[0] = now.checked_sub(std::time::Duration::from_secs(3));
            self.started_at[1] = now.checked_sub(std::time::Duration::from_secs(20));
            self.started_at[2] = now.checked_sub(std::time::Duration::from_secs(44));
            self.started_at[3] = now.checked_sub(std::time::Duration::from_secs(duration_sec as u64 + 2));
            self.manual_or_demo = true;
        }
    }

    pub fn is_manual_or_demo_active(&self) -> bool {
        self.manual_or_demo && self.any_active()
    }

    pub fn clear_if_match_ended(&mut self) {
        if self.is_manual_or_demo_active() {
            // Preserve active user-triggered Demo / manual 60s timers outside a match,
            // clearing only live match tracking metadata.
            self.candidate = [None; 4];
            self.candidate_since = [None; 4];
            self.count = [0; 4];
            self.ds_used = [false; 4];
            self.obsession_stable = None;
            self.obsession_cand = None;
            self.obsession_count = 0;
            self.last_raw = [SurvivorHudStatus::Other; 4];
            self.last_score = [0.0; 4];
            self.hud_visible = false;
            self.any_down_for_1v1 = false;
            self.any_new_down_for_1v1 = false;
            // Clear latched per-match slot statuses on ALL slots (even those with active demo
            // timers) so `has_any_match_state()` immediately returns `false` in Lobby!
            self.stable = [None; 4];
            return;
        }
        self.clear();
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
                if !self.is_manual_or_demo_active() {
                    self.stable = [None; 4];
                    for slot in 0..4 {
                        self.clear_slot_ds(slot);
                        self.ds_used[slot] = false;
                    }
                    self.manual_or_demo = false;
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
                    self.manual_or_demo = false;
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

    /// Pure read-only DS display snapshot plus a 4-bit mask of slots whose expired fade has finished
    /// and should be cleared via [`Self::clear_expired_slots`].
    pub fn display_snapshot(&self, duration_sec: i32) -> ([DsSlotDisplay; 4], u8) {
        let active_sec = (duration_sec as f64).max(10.0);
        let mut out = [DsSlotDisplay::default(); 4];
        let mut expired_mask = 0u8;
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
                    expired_mask |= 1u8 << slot;
                }
            }
        }
        (out, expired_mask)
    }

    pub fn clear_expired_slots(&mut self, mask: u8) {
        for slot in 0..4 {
            if (mask & (1u8 << slot)) != 0 {
                self.clear_slot_ds(slot);
            }
        }
        if !self.any_active() {
            self.manual_or_demo = false;
        }
    }

    #[cfg(test)]
    pub fn display(&mut self, duration_sec: i32) -> [DsSlotDisplay; 4] {
        let (out, expired_mask) = self.display_snapshot(duration_sec);
        if expired_mask != 0 {
            self.clear_expired_slots(expired_mask);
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
        if self.is_manual_or_demo_active() {
            return self.ds_used.iter().any(|&used| used)
                || self.obsession_stable.is_some()
                || self.stable.iter().any(|s| matches!(s, Some(st) if *st != SurvivorHudStatus::Other));
        }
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

    /// Returns the debounced HUD Obsession slot (`STABLE_READS = 2` consecutive consistent reads).
    pub fn stable_obsession(&self) -> Option<usize> {
        self.obsession_stable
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


mod glyphs;
mod render;
#[cfg(test)]
mod glyph_tests;
#[cfg(test)]
mod render_tests;

#[cfg(test)]
use self::glyphs::*;

pub use glyphs::HudGlyphDetector;
pub use render::render_ds_overlay_vp;
#[cfg(test)]
pub use render::render_ds_overlay;
pub(crate) use render::{obsession_bracket_score_masked, select_obsession_slot};
