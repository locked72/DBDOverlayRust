//! Unified `MatchPhase` Finite State Machine (v4.6.0).
//!
//! Replaces 6+ scattered boolean/timer flags (`saw_hud_in_match`, `confirmed_lobby`,
//! `hud_absent_since`, `hud_restored_at`, `last_hud_gap`, `map_transition`, etc.) with a single
//! mutually-exclusive phase model so impossible states (`confirmed_lobby && saw_hud_in_match`,
//! permanently stuck `map_transition`, Alt-Tab Phantom Hex in Lobby, or 4s Esc-menu DS wipes)
//! cannot occur.

use std::time::{Duration, Instant};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MatchHudKind {
    /// Partial/weak 4-survivor HUD evidence.
    Generic,
    /// Strong multi-slot 4-survivor HUD (portraits + text strokes or status glyphs).
    StrongFourSurv,
    /// 1v1 Killer hook counter template matched.
    Killer1v1,
    /// 1v1 Survivor HUD (slot 0 portrait + nickname + generator counter, confirmed >= 2 frames).
    SingleSurv1v1,
}

impl MatchHudKind {
    pub fn is_strong(self) -> bool {
        !matches!(self, Self::Generic)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct HudObservation {
    pub strong_4v1: bool,
    pub generic_4v1: bool,
    /// `true` when >= 2 survivor portrait slots show genuine facial contrast (rejects text-only
    /// Post-Match Tally / Loadout / Store screens from falsely exiting `Lobby` via `generic_4v1`!).
    pub generic_4v1_portraits: bool,
    pub killer_1v1: bool,
    pub single_surv_1v1: bool,
}

impl HudObservation {
    pub fn any(self) -> bool {
        self.strong_4v1 || self.generic_4v1 || self.killer_1v1 || self.single_surv_1v1
    }

    #[cfg(test)]
    pub fn strong_4v1() -> Self {
        Self {
            strong_4v1: true,
            generic_4v1: true,
            generic_4v1_portraits: true,
            killer_1v1: false,
            single_surv_1v1: false,
        }
    }

    fn classify(self, consecutive_returns: u8) -> MatchHudKind {
        if self.strong_4v1 {
            MatchHudKind::StrongFourSurv
        } else if self.killer_1v1 {
            MatchHudKind::Killer1v1
        } else if self.single_surv_1v1 && consecutive_returns >= 2 {
            MatchHudKind::SingleSurv1v1
        } else {
            MatchHudKind::Generic
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LobbyReason {
    EndgameOcr,
    Bloodweb,
    SustainedHudAbsence,
    GameClosed,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MatchPhase {
    /// Before first confirmed HUD or Lobby/Endgame observation.
    Unknown,
    /// Confirmed Lobby, Post-Match Tally, Bloodweb, or Game Closed.
    /// Mutually exclusive with `InMatch` and `HudAbsent`.
    Lobby { entered_at: Instant },
    /// Live gameplay HUD currently visible.
    InMatch {
        entered_at: Instant,
        hud_kind: MatchHudKind,
        /// Present only when returning from >= 3s HUD absence (or >= 6s Alt-Tab) without passing
        /// through a confirmed `Lobby`, enabling missed-endgame map-intro detection.
        recent_gap: Option<(Instant, Instant)>,
    },
    /// Gameplay HUD temporarily absent mid-match (Esc menu, Mori, loading transition).
    HudAbsent {
        absent_since: Instant,
        last_hud_entered_at: Instant,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct HudTransition {
    /// `true` when entering `InMatch` from `Unknown` / `Lobby` / `HudAbsent` (flush pending Pablo clear).
    pub flush_pablo: bool,
    /// `true` when `HudAbsent` has persisted for >= 9.0s (sustained absence fallback cleanup).
    pub sustained_absence_due: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LobbyTransition {
    /// Already cleanly in `Lobby` with zero residual match state (no-op; avoids epoch/repaint spam).
    AlreadyInLobby,
    /// Transitioned `Unknown -> Lobby` with zero match artifacts (quiet; no "End of match" toast).
    EnteredQuietly,
    /// Transitioned out of an active match or cleared residual match artifacts; `epoch` was bumped.
    CleanedUp { persist_map_hide: bool },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct IntroTransition {
    /// Preserve teammate perks read at or after the new match intro timestamp.
    pub preserve_tp: bool,
    /// Whether live Match B HUD was already on screen (preserves Match B HUD phase).
    pub preserved_live_hud: bool,
    /// Earliest timestamp that already belongs to the new match (used to preserve early-spawn
    /// Match B Perks and pre-map Hexes while still clearing stale Match A state).
    pub match_b_floor: Instant,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum PostGapHud {
    SingleSurv1v1,
    FourSurv,
}

pub struct MatchState {
    pub epoch: u64,
    pub phase: MatchPhase,
    /// Cross-epoch 4s window allowing a Match B intro frame captured right before Match A's
    /// delayed Endgame OCR completed. NEVER blocks `is_new_match_intro` for subsequent matches!
    prev_epoch_map_grace: Option<(u64, Instant)>,
    pub map_read_for_match: bool,
    pub map_observed_at: Option<Instant>,
    pub hidden_by_endgame_at: Option<Instant>,
    lobby_ocr_clear_at: Option<(u64, Instant)>,
    consecutive_hud_returns: u8,
    pub pablo_clear_due_at: Option<Instant>,
    pub tp_last_tab_at: Option<Instant>,
    /// Allows an in-flight early-spawn Tab OCR job captured `>= intro_at` to commit cleanly
    /// into `new_epoch` after `confirm_new_map_intro` bumps `epoch`.
    tab_intro_grace: Option<(u64, Instant)>,
    unfocused_since: Option<Instant>,
    /// Freezes the `HudAbsent` clock while a confirmed Pause Menu / Match Details screen hides
    /// gameplay HUD so long mid-match pauses never trigger 9s sustained-absence cleanup on resume.
    menu_paused_since: Option<Instant>,
    /// `(left_at, until)` for the 12s post-Alt-Tab intro window; cleared once a map is observed `>= left_at`.
    post_unfocus_probe: Option<(Instant, Instant)>,
    /// True once a multi-survivor 4v1 HUD has been confirmed during the current match epoch.
    /// Prevents transient single-slot fallbacks from hijacking Pablo from slot 0 onto Teammate #4 (slot 3).
    saw_four_surv_in_epoch: bool,
    /// True once a confirmed 1v1 Survivor match (`SingleSurv1v1`) has been observed in this epoch.
    /// Requires 3 consecutive 4v1 frames before overriding a confirmed 1v1 match so an isolated
    /// snowy Ormond foliage frame (`p_slots == 2`) can never permanently hijack 1v1 slot-3 tracking.
    saw_single_surv_in_epoch: bool,
    /// Consecutive 4v1 observations (`strong_4v1` while in confirmed 1v1, or non-strong
    /// `generic_4v1 && generic_4v1_portraits`) required before latching `saw_four_surv_in_epoch`.
    four_surv_confirm_streak: u8,
    /// Confirmed HUD mode observed AFTER a missed-endgame gap (`>= MIN_HUD_GAP`) or long Alt-Tab
    /// (`post_unfocus_probe`), preventing Match A's stale epoch flags from poisoning Match B before
    /// or during delayed `confirm_new_map_intro`.
    post_gap_hud: Option<PostGapHud>,
}

impl MatchState {
    pub const MIN_HUD_GAP: Duration = Duration::from_secs(3);
    pub const POST_GAP_INTRO_WINDOW: Duration = Duration::from_secs(12);
    pub const SUSTAINED_ABSENCE_CLEANUP: Duration = Duration::from_millis(9000);
    pub const ESC_HUD_GRACE: Duration = Duration::from_millis(1500);
    pub const HEX_HUD_RECENT_WINDOW: Duration = Duration::from_secs(4);
    pub const LOBBY_OCR_CLEAR_TTL: Duration = Duration::from_secs(4);
    pub const CROSS_EPOCH_INTRO_GRACE: Duration = Duration::from_secs(4);
    pub const ENDGAME_STALE_LOAD_MARGIN: Duration = Duration::from_millis(1500);
    pub const LONG_UNFOCUS_THRESHOLD: Duration = Duration::from_secs(6);
    pub const PABLO_POST_MATCH_CLEAR_DELAY: Duration = Duration::from_secs(6);

    pub fn new(hidden_by_endgame_at: Option<Instant>) -> Self {
        Self {
            epoch: 0,
            phase: MatchPhase::Unknown,
            prev_epoch_map_grace: None,
            map_read_for_match: false,
            map_observed_at: None,
            hidden_by_endgame_at,
            lobby_ocr_clear_at: None,
            consecutive_hud_returns: 0,
            pablo_clear_due_at: None,
            tp_last_tab_at: None,
            tab_intro_grace: None,
            unfocused_since: None,
            menu_paused_since: None,
            post_unfocus_probe: None,
            saw_four_surv_in_epoch: false,
            saw_single_surv_in_epoch: false,
            four_surv_confirm_streak: 0,
            post_gap_hud: None,
        }
    }

    /// True once 4v1 multi-survivor HUD has been seen during the current match epoch (unless a
    /// brand-new Match B after a >=3s gap / long Alt-Tab has already confirmed 1v1).
    pub fn is_four_surv_match(&self) -> bool {
        self.saw_four_surv_in_epoch && self.post_gap_hud != Some(PostGapHud::SingleSurv1v1)
    }

    pub fn is_confirmed_lobby(&self) -> bool {
        matches!(self.phase, MatchPhase::Lobby { .. })
    }

    pub fn in_match_hud_visible(&self) -> bool {
        matches!(self.phase, MatchPhase::InMatch { .. })
    }

    /// True once an uninterrupted match has been active long enough (>= 25s) that the DBD
    /// lower-left Map Intro banner can no longer appear (Tab & manual Ctrl+F8 remain active).
    pub fn in_match_past_intro_window(&self, now: Instant) -> bool {
        matches!(
            self.phase,
            MatchPhase::InMatch { entered_at, .. }
                if now.saturating_duration_since(entered_at) >= Duration::from_secs(25)
        )
    }

    /// True during the first 8s after entering `MatchPhase::InMatch` while the map hasn't been
    /// recognized yet (ensures normal `Lobby -> Match 2+` gets fast intro probing before smoke fade!).
    pub fn in_match_early_intro_burst(&self, now: Instant) -> bool {
        !self.map_read_for_match
            && matches!(
                self.phase,
                MatchPhase::InMatch { entered_at, .. }
                    if now.saturating_duration_since(entered_at) < Duration::from_secs(8)
            )
    }

    pub fn has_strong_match_hud(&self) -> bool {
        matches!(
            self.phase,
            MatchPhase::InMatch { hud_kind, .. } if hud_kind.is_strong()
        )
    }

    pub fn saw_hud_in_match(&self) -> bool {
        matches!(
            self.phase,
            MatchPhase::InMatch { .. } | MatchPhase::HudAbsent { .. }
        )
    }

    pub fn hud_absent_since(&self) -> Option<Instant> {
        match self.phase {
            MatchPhase::HudAbsent { absent_since, .. } => Some(absent_since),
            _ => None,
        }
    }

    pub fn hud_absent_for(&self, dur: Duration, now: Instant) -> bool {
        self.hud_absent_since().is_some_and(|since| {
            let eff_now = self.menu_paused_since.map_or(now, |p| p.min(now));
            eff_now.saturating_duration_since(since) >= dur
        })
    }

    /// Pauses or resumes the `HudAbsent` absence clock during confirmed Pause Menu / Match Details
    /// screens so returning to gameplay after a >=9s pause never wipes perks, pins, or match state.
    pub fn set_menu_absence_paused(&mut self, paused: bool, now: Instant) {
        if paused {
            self.menu_paused_since.get_or_insert(now);
        } else if let Some(paused_at) = self.menu_paused_since.take() {
            let paused_dur = now.saturating_duration_since(paused_at);
            if let MatchPhase::HudAbsent {
                ref mut absent_since,
                ..
            } = self.phase
            {
                *absent_since += paused_dur;
            }
        }
    }

    /// In-focus HUD absence duration: pauses while DBD is unfocused (`unfocused_since`) or in a
    /// confirmed menu (`menu_paused_since`) so Alt-Tabbing or pausing never inflates HUD absence.
    pub fn effective_hud_absent_duration(&self, now: Instant) -> Option<Duration> {
        let since = self.hud_absent_since()?;
        let mut effective_now = now;
        if let Some(left) = self.unfocused_since {
            effective_now = effective_now.min(left);
        }
        if let Some(paused) = self.menu_paused_since {
            effective_now = effective_now.min(paused);
        }
        Some(effective_now.saturating_duration_since(since))
    }

    pub fn effective_hud_absent_for(&self, dur: Duration, now: Instant) -> bool {
        self.effective_hud_absent_duration(now)
            .is_some_and(|elapsed| elapsed >= dur)
    }

    /// Returns `true` only when gameplay HUD is currently visible or disappeared < 4s ago
    /// (prevents Phantom Hex tooltips in Lobby/Loadout after Alt-Tab!).
    pub fn hex_match_hud_recent(&self, now: Instant) -> bool {
        match self.phase {
            MatchPhase::InMatch { .. } => true,
            MatchPhase::HudAbsent { absent_since, .. } => {
                now.saturating_duration_since(absent_since) < Self::HEX_HUD_RECENT_WINDOW
            }
            MatchPhase::Unknown | MatchPhase::Lobby { .. } => false,
        }
    }

    /// Observes a fresh HUD frame sample (or `None` when no gameplay HUD was seen).
    pub fn observe_hud(
        &mut self,
        sample: Option<HudObservation>,
        lobby_play_bar: bool,
        now: Instant,
    ) -> HudTransition {
        // Flush any active menu pause offset before evaluating absence durations.
        self.set_menu_absence_paused(false, now);
        let Some(obs) = (!lobby_play_bar).then_some(sample).flatten().filter(|o| o.any()) else {
            self.consecutive_hud_returns = 0;
            self.four_surv_confirm_streak = 0;
            match self.phase {
                MatchPhase::InMatch { entered_at, .. } => {
                    self.phase = MatchPhase::HudAbsent {
                        absent_since: now,
                        last_hud_entered_at: entered_at,
                    };
                    return HudTransition::default();
                }
                MatchPhase::HudAbsent { absent_since, .. } => {
                    let due = now.saturating_duration_since(absent_since)
                        >= Self::SUSTAINED_ABSENCE_CLEANUP;
                    return HudTransition {
                        flush_pablo: false,
                        sustained_absence_due: due,
                    };
                }
                MatchPhase::Unknown | MatchPhase::Lobby { .. } => {
                    return HudTransition::default();
                }
            }
        };

        self.consecutive_hud_returns = self.consecutive_hud_returns.saturating_add(1);
        let raw_hud_kind = obs.classify(self.consecutive_hud_returns);
        let can_restore_strict = raw_hud_kind.is_strong();
        // Safeguard against permanent Lobby/HudAbsent lockouts on Match 2+ when bright/crimson
        // maps (Borgo) or killer HUD infection rings (Wesker/Nemesis/Plague) weaken `strong_4v1`
        // while portrait-backed `generic_4v1` HUD stays continuously present without a Lobby PLAY bar.
        // Requiring `generic_4v1_portraits` prevents text-only Post-Match Tally / Store screens from ping-ponging!
        let sustained_generic_lobby =
            obs.generic_4v1 && obs.generic_4v1_portraits && self.consecutive_hud_returns >= 5;
        let sustained_generic_absent = obs.generic_4v1 && self.consecutive_hud_returns >= 3;
        // Count verified multi-survivor (4v1) observations independently of `single_surv_1v1` so
        // partially recovered 4v1 HUDs (e.g. slots 0 & 3 occupied while 1-2 are obscured) still
        // promote cleanly after 3 consecutive scans!
        let four_surv_candidate = obs.strong_4v1 || (obs.generic_4v1 && obs.generic_4v1_portraits);
        if four_surv_candidate {
            self.four_surv_confirm_streak = self.four_surv_confirm_streak.saturating_add(1);
        } else {
            self.four_surv_confirm_streak = 0;
        }
        let entering_post_gap = matches!(
            self.phase,
            MatchPhase::HudAbsent { absent_since, .. }
                if now.saturating_duration_since(absent_since) >= Self::MIN_HUD_GAP
        );
        let in_post_gap = entering_post_gap
            || self.post_unfocus_probe.is_some_and(|(_, until)| now <= until)
            || matches!(
                self.phase,
                MatchPhase::InMatch {
                    recent_gap: Some((_, restored)),
                    ..
                } if now.saturating_duration_since(restored) <= Self::POST_GAP_INTRO_WINDOW
            );
        let active_post_gap = if entering_post_gap { None } else { self.post_gap_hud };
        let effective_single_surv =
            self.saw_single_surv_in_epoch || active_post_gap == Some(PostGapHud::SingleSurv1v1);
        let effective_four_surv =
            self.saw_four_surv_in_epoch && active_post_gap != Some(PostGapHud::SingleSurv1v1);
        let is_four_surv_obs = if effective_single_surv {
            self.four_surv_confirm_streak >= 3
        } else {
            obs.strong_4v1 || self.four_surv_confirm_streak >= 3
        };
        let hud_kind = if effective_single_surv
            && !effective_four_surv
            && !is_four_surv_obs
            && four_surv_candidate
            && matches!(raw_hud_kind, MatchHudKind::StrongFourSurv | MatchHudKind::Generic)
        {
            // Keep confirmed 1v1 classification intact across an unconfirmed 1-2 frame 4v1 glitch
            // (whether StrongFourSurv or Generic multi_surv) so delayed map-intro OCR cannot lose
            // 1v1 protection or mistake a transient glitch for confirmed 4v1!
            MatchHudKind::SingleSurv1v1
        } else if (is_four_surv_obs || (effective_four_surv && obs.generic_4v1_portraits))
            && raw_hud_kind == MatchHudKind::SingleSurv1v1
        {
            if obs.strong_4v1 {
                MatchHudKind::StrongFourSurv
            } else {
                MatchHudKind::Generic
            }
        } else {
            raw_hud_kind
        };
        let is_single_surv_obs =
            hud_kind == MatchHudKind::SingleSurv1v1 && !effective_four_surv && !is_four_surv_obs;

        match self.phase {
            MatchPhase::Lobby { .. } => {
                if !can_restore_strict && !sustained_generic_lobby {
                    return HudTransition::default();
                }
                if is_four_surv_obs {
                    self.saw_four_surv_in_epoch = true;
                } else if is_single_surv_obs {
                    self.saw_single_surv_in_epoch = true;
                }
                self.post_unfocus_probe = None;
                self.post_gap_hud = None;
                self.phase = MatchPhase::InMatch {
                    entered_at: now,
                    hud_kind,
                    recent_gap: None,
                };
                HudTransition {
                    flush_pablo: true,
                    sustained_absence_due: false,
                }
            }
            MatchPhase::HudAbsent { absent_since, .. } => {
                if !can_restore_strict && !sustained_generic_absent {
                    // Valid gameplay HUD evidence is present on this frame (awaiting 2-3 frame
                    // confirmation for SingleSurv1v1/generic HUD): NEVER trigger sustained-absence
                    // cleanup on a frame containing live gameplay HUD!
                    return HudTransition::default();
                }
                let gap = (now.saturating_duration_since(absent_since) >= Self::MIN_HUD_GAP)
                    .then_some((absent_since, now));
                if gap.is_some() {
                    self.post_gap_hud = None;
                }
                if is_four_surv_obs {
                    self.saw_four_surv_in_epoch = true;
                    if in_post_gap {
                        self.post_gap_hud = Some(PostGapHud::FourSurv);
                    }
                } else if hud_kind == MatchHudKind::SingleSurv1v1 {
                    if !self.saw_four_surv_in_epoch {
                        self.saw_single_surv_in_epoch = true;
                    }
                    if in_post_gap && self.post_gap_hud != Some(PostGapHud::FourSurv) {
                        self.post_gap_hud = Some(PostGapHud::SingleSurv1v1);
                    }
                }
                self.phase = MatchPhase::InMatch {
                    entered_at: now,
                    hud_kind,
                    recent_gap: gap,
                };
                HudTransition {
                    flush_pablo: true,
                    sustained_absence_due: false,
                }
            }
            MatchPhase::Unknown => {
                if is_four_surv_obs {
                    self.saw_four_surv_in_epoch = true;
                } else if is_single_surv_obs {
                    self.saw_single_surv_in_epoch = true;
                }
                self.phase = MatchPhase::InMatch {
                    entered_at: now,
                    hud_kind,
                    recent_gap: None,
                };
                HudTransition {
                    flush_pablo: true,
                    sustained_absence_due: false,
                }
            }
            MatchPhase::InMatch {
                entered_at,
                recent_gap,
                ..
            } => {
                if is_four_surv_obs {
                    self.saw_four_surv_in_epoch = true;
                    if in_post_gap {
                        self.post_gap_hud = Some(PostGapHud::FourSurv);
                    }
                } else if hud_kind == MatchHudKind::SingleSurv1v1 {
                    if !effective_four_surv {
                        self.saw_single_surv_in_epoch = true;
                    }
                    if in_post_gap && self.post_gap_hud != Some(PostGapHud::FourSurv) {
                        self.post_gap_hud = Some(PostGapHud::SingleSurv1v1);
                    }
                }
                self.phase = MatchPhase::InMatch {
                    entered_at,
                    hud_kind,
                    recent_gap,
                };
                HudTransition::default()
            }
        }
    }

    /// Single canonical transition into `MatchPhase::Lobby` (Endgame OCR, Bloodweb, 9s HUD absence,
    /// or Game Closed). Eliminates all divergent cleanup paths!
    pub fn enter_lobby(
        &mut self,
        at: Instant,
        reason: LobbyReason,
        has_match_artifacts: bool,
    ) -> LobbyTransition {
        let was_active_match = self.saw_hud_in_match();
        let was_already_lobby = self.is_confirmed_lobby();

        self.lobby_ocr_clear_at = None;
        self.consecutive_hud_returns = 0;
        self.menu_paused_since = None;
        self.post_unfocus_probe = None;
        self.saw_four_surv_in_epoch = false;
        self.saw_single_surv_in_epoch = false;
        self.four_surv_confirm_streak = 0;
        self.post_gap_hud = None;

        if was_already_lobby && !has_match_artifacts {
            return LobbyTransition::AlreadyInLobby;
        }
        if !was_active_match && !has_match_artifacts {
            self.phase = MatchPhase::Lobby { entered_at: at };
            return LobbyTransition::EnteredQuietly;
        }

        self.epoch = self.epoch.wrapping_add(1);
        self.phase = MatchPhase::Lobby { entered_at: at };
        self.prev_epoch_map_grace = (reason != LobbyReason::GameClosed).then_some((self.epoch, at));
        self.map_read_for_match = false;
        self.map_observed_at = None;
        self.tp_last_tab_at = None;
        self.tab_intro_grace = None;
        LobbyTransition::CleanedUp {
            persist_map_hide: reason != LobbyReason::SustainedHudAbsence,
        }
    }

    /// Manual match epoch reset (used by explicit test match boundaries without entering Lobby).
    #[cfg(test)]
    pub fn advance_match(&mut self) {
        self.epoch = self.epoch.wrapping_add(1);
        self.phase = MatchPhase::Unknown;
        self.prev_epoch_map_grace = None;
        self.map_read_for_match = false;
        self.map_observed_at = None;
        self.lobby_ocr_clear_at = None;
        self.consecutive_hud_returns = 0;
        self.menu_paused_since = None;
        self.tp_last_tab_at = None;
        self.tab_intro_grace = None;
        self.post_unfocus_probe = None;
        self.saw_four_surv_in_epoch = false;
        self.saw_single_surv_in_epoch = false;
        self.four_surv_confirm_streak = 0;
        self.post_gap_hud = None;
    }

    /// Handles DBD focus / window-geometry transitions WITHOUT blindly wiping `HudAbsent`!
    /// - Brief mid-match Alt-Tab (< 6s): pauses the 9s HUD-absence clock so returning doesn't false-wipe.
    /// - Long Alt-Tab (>= 6s): opens a 12s post-unfocus map-intro probe window so skipping Lobby/Endgame
    ///   still recognizes Match B's title and cleanly resets Match A state!
    pub fn on_focus_change(&mut self, dbd_fg: bool, now: Instant) {
        self.set_menu_absence_paused(false, now);
        self.lobby_ocr_clear_at = None;
        self.consecutive_hud_returns = 0;
        self.four_surv_confirm_streak = 0;
        if !dbd_fg {
            self.unfocused_since.get_or_insert(now);
            return;
        }
        if let Some(left_at) = self.unfocused_since.take() {
            let away = now.saturating_duration_since(left_at);
            if away < Self::LONG_UNFOCUS_THRESHOLD {
                if let MatchPhase::HudAbsent {
                    ref mut absent_since,
                    ..
                } = self.phase
                {
                    *absent_since += away;
                }
            } else if matches!(self.phase, MatchPhase::InMatch { .. } | MatchPhase::HudAbsent { .. }) {
                self.post_unfocus_probe = Some((left_at, now + Self::POST_GAP_INTRO_WINDOW));
                self.post_gap_hud = None;
                if let MatchPhase::InMatch {
                    ref mut recent_gap, ..
                } = self.phase
                {
                    *recent_gap = Some((left_at, now));
                }
            }
        }
    }

    pub fn unfocused_for(&self, dur: Duration, now: Instant) -> bool {
        self.unfocused_since
            .is_some_and(|since| now.saturating_duration_since(since) >= dur)
    }

    pub fn invalidate_lobby_ocr_clear(&mut self) {
        self.lobby_ocr_clear_at = None;
    }

    /// Records a negative bottom-right Lobby/Endgame check (no `PLAY`/`READY`/`CONTINUE` found).
    /// Refuses to stamp while already in confirmed `Lobby` (e.g. Bloodweb/Store screens).
    pub fn note_lobby_ocr_clear(&mut self, job_epoch: u64, captured_at: Instant) {
        if job_epoch == self.epoch && !self.is_confirmed_lobby() {
            self.lobby_ocr_clear_at = Some((job_epoch, captured_at));
        }
    }

    pub fn is_lobby_ocr_clear_for_1v1(&self, now: Instant) -> bool {
        !self.is_confirmed_lobby()
            && self.lobby_ocr_clear_at.is_some_and(|(ep, at)| {
                ep == self.epoch && now.saturating_duration_since(at) <= Self::LOBBY_OCR_CLEAR_TTL
            })
    }

    /// Guards against stale Match A endgame OCR finishing after Match B HUD already loaded.
    pub fn accepts_endgame_ocr(&self, job_epoch: u64, captured_at: Instant) -> bool {
        if self.epoch != job_epoch {
            return false;
        }
        let restored_at = match self.phase {
            MatchPhase::InMatch { entered_at, .. } => Some(entered_at),
            MatchPhase::HudAbsent {
                last_hud_entered_at,
                ..
            } => Some(last_hud_entered_at),
            MatchPhase::Unknown | MatchPhase::Lobby { .. } => None,
        };
        !restored_at.is_some_and(|at| {
            captured_at < at
                && at.saturating_duration_since(captured_at) >= Self::ENDGAME_STALE_LOAD_MARGIN
        })
    }

    fn has_active_post_unfocus_probe(&self, at: Instant) -> bool {
        self.post_unfocus_probe.is_some_and(|(left_at, until)| {
            at <= until && self.map_observed_at.is_none_or(|obs| obs < left_at)
        })
    }

    pub fn has_recent_new_match_gap(&self, now: Instant) -> bool {
        if self.has_active_post_unfocus_probe(now) {
            return true;
        }
        match self.phase {
            MatchPhase::InMatch {
                recent_gap: Some((since, restored)),
                ..
            } => {
                restored.saturating_duration_since(since) >= Self::MIN_HUD_GAP
                    && now.saturating_duration_since(restored) <= Self::POST_GAP_INTRO_WINDOW
                    && self.map_observed_at.is_none_or(|obs| obs < since)
            }
            _ => false,
        }
    }

    /// Start instant of an active new-match gap (post-Alt-Tab or >= 3s HUD absence -> InMatch),
    /// independent of `map_observed_at` so SWF sync can compare against room-level map arrivals
    /// even when local Map overlay or SWF map sync is disabled.
    pub fn recent_gap_start(&self, now: Instant) -> Option<Instant> {
        if let Some((left_at, until)) = self.post_unfocus_probe {
            if now <= until {
                return Some(left_at);
            }
        }
        match self.phase {
            MatchPhase::InMatch {
                recent_gap: Some((since, restored)),
                ..
            } if restored.saturating_duration_since(since) >= Self::MIN_HUD_GAP
                && now.saturating_duration_since(restored) <= Self::POST_GAP_INTRO_WINDOW =>
            {
                Some(since)
            }
            _ => None,
        }
    }

    pub fn needs_intro_cleanup_probe(&self, map_enabled: bool, has_stale_state: bool, now: Instant) -> bool {
        if map_enabled || !has_stale_state {
            return false;
        }
        if self.has_active_post_unfocus_probe(now) {
            return true;
        }
        match self.phase {
            MatchPhase::HudAbsent { .. } => true,
            MatchPhase::InMatch {
                recent_gap: Some((since, restored)),
                ..
            } => {
                restored.saturating_duration_since(since) >= Self::MIN_HUD_GAP
                    && now.saturating_duration_since(restored) <= Duration::from_secs(4)
                    && self.map_observed_at.is_none_or(|obs| obs < since)
            }
            _ => false,
        }
    }

    /// Returns `true` if a map title captured at `at` marks a brand-new match after a missed endgame.
    /// Never blocked by `prev_epoch_map_grace` from an earlier match!
    pub fn is_new_match_intro(&self, at: Instant) -> bool {
        if self.has_active_post_unfocus_probe(at) {
            return true;
        }
        match self.phase {
            MatchPhase::HudAbsent { absent_since, .. } => {
                at.saturating_duration_since(absent_since) >= Self::MIN_HUD_GAP
            }
            MatchPhase::InMatch {
                recent_gap: Some((since, restored)),
                ..
            } => {
                restored.saturating_duration_since(since) >= Self::MIN_HUD_GAP
                    && at >= since + Self::MIN_HUD_GAP
                    && at <= restored + Self::POST_GAP_INTRO_WINDOW
                    && self.map_observed_at.is_none_or(|obs| obs < since)
            }
            _ => false,
        }
    }

    /// Confirms a missed-endgame Match B map intro, bumping `epoch` while preserving live Match B
    /// HUD state and granting an in-flight early-spawn Tab OCR grace window!
    pub fn confirm_new_map_intro(&mut self, intro_at: Instant) -> IntroTransition {
        // Any Tab press captured after the pre-match HUD gap (`since + MIN_HUD_GAP`) or after
        // leaving Match A via Alt+Tab (`post_unfocus_probe.left_at`) already belongs to Match B
        // even when the player opened Tab 1-3s before the Map Intro banner finished OCR.
        let mut match_b_tab_floor = match self.phase {
            MatchPhase::InMatch {
                recent_gap: Some((since, _)),
                ..
            } => (since + Self::MIN_HUD_GAP).min(intro_at),
            MatchPhase::HudAbsent { absent_since, .. } => {
                (absent_since + Self::MIN_HUD_GAP).min(intro_at)
            }
            _ => intro_at,
        };
        if let Some((left_at, until)) = self.post_unfocus_probe {
            if intro_at <= until {
                match_b_tab_floor = match_b_tab_floor.min(left_at.min(intro_at));
            }
        }
        let preserve_tp = self
            .tp_last_tab_at
            .is_some_and(|tab_at| tab_at >= match_b_tab_floor);
        let preserved_live_hud = matches!(self.phase, MatchPhase::InMatch { .. });
        let prev_saw_four = self.saw_four_surv_in_epoch;
        let prev_saw_single = self.saw_single_surv_in_epoch;
        let prev_post_gap = self.post_gap_hud;
        let had_gap_or_unfocus = self.post_unfocus_probe.is_some()
            || matches!(
                self.phase,
                MatchPhase::InMatch {
                    recent_gap: Some(_),
                    ..
                }
            );

        self.epoch = self.epoch.wrapping_add(1);
        self.prev_epoch_map_grace = None;
        self.map_read_for_match = false;
        self.map_observed_at = None;
        self.lobby_ocr_clear_at = None;
        self.menu_paused_since = None;
        self.post_unfocus_probe = None;
        self.saw_four_surv_in_epoch = false;
        self.saw_single_surv_in_epoch = false;
        self.four_surv_confirm_streak = 0;
        self.post_gap_hud = None;
        if !preserve_tp {
            self.tp_last_tab_at = None;
        }
        self.tab_intro_grace = Some((self.epoch, match_b_tab_floor));

        self.phase = match self.phase {
            MatchPhase::InMatch {
                entered_at,
                hud_kind,
                ..
            } => MatchPhase::InMatch {
                entered_at,
                hud_kind: if prev_post_gap == Some(PostGapHud::SingleSurv1v1) {
                    MatchHudKind::SingleSurv1v1
                } else {
                    hud_kind
                },
                recent_gap: None,
            },
            _ => MatchPhase::Unknown,
        };
        // Restore confirmed Match B classification from `prev_post_gap` when a gap/unfocus
        // preceded delayed map-intro OCR (preventing stale Match A flags or transient glitches
        // from poisoning Match B), falling back to live HUD phase when no gap was recorded.
        if preserved_live_hud {
            match prev_post_gap {
                Some(PostGapHud::FourSurv) => {
                    self.saw_four_surv_in_epoch = true;
                }
                Some(PostGapHud::SingleSurv1v1) => {
                    self.saw_single_surv_in_epoch = true;
                }
                None if !had_gap_or_unfocus => {
                    self.saw_four_surv_in_epoch = prev_saw_four
                        && matches!(
                            self.phase,
                            MatchPhase::InMatch {
                                hud_kind: MatchHudKind::StrongFourSurv,
                                ..
                            }
                        );
                    self.saw_single_surv_in_epoch = !self.saw_four_surv_in_epoch
                        && (prev_saw_single
                            || matches!(
                                self.phase,
                                MatchPhase::InMatch {
                                    hud_kind: MatchHudKind::SingleSurv1v1,
                                    ..
                                }
                            ));
                }
                None => {}
            }
        }

        IntroTransition {
            preserve_tp,
            preserved_live_hud,
            match_b_floor: match_b_tab_floor,
        }
    }

    /// Confirms active match state when Tab scoreboard OCR reads real teammate perks while
    /// `MatchPhase` was still lingering in `Lobby` or `HudAbsent` (e.g. bright map / Wesker HUD).
    /// Returns `true` when this call exited `Lobby` or `HudAbsent` into `InMatch`.
    pub fn note_tab_match_confirmed(&mut self, now: Instant) -> bool {
        self.set_menu_absence_paused(false, now);
        self.tp_last_tab_at = Some(now);
        match self.phase {
            MatchPhase::Lobby { .. } => {
                self.post_unfocus_probe = None;
                self.phase = MatchPhase::InMatch {
                    entered_at: now,
                    hud_kind: MatchHudKind::Generic,
                    recent_gap: None,
                };
                true
            }
            MatchPhase::HudAbsent { absent_since, .. } => {
                // Preserve `recent_gap` and `post_unfocus_probe` identically to `observe_hud` so a
                // quick Tab tap right on Match B spawn never suppresses missed-endgame intro cleanup!
                let recent_gap = (now.saturating_duration_since(absent_since) >= Self::MIN_HUD_GAP)
                    .then_some((absent_since, now));
                self.phase = MatchPhase::InMatch {
                    entered_at: now,
                    hud_kind: MatchHudKind::Generic,
                    recent_gap,
                };
                true
            }
            MatchPhase::Unknown => {
                self.post_unfocus_probe = None;
                self.phase = MatchPhase::InMatch {
                    entered_at: now,
                    hud_kind: MatchHudKind::Generic,
                    recent_gap: None,
                };
                false
            }
            MatchPhase::InMatch { .. } => false,
        }
    }

    /// Accepts a map OCR frame from the current epoch, OR a Match B intro captured right after
    /// Match A's endgame (cross-epoch 4s grace).
    pub fn accepts_map_capture(
        &self,
        job_epoch: u64,
        captured_at: Instant,
        manual: bool,
        now: Instant,
    ) -> bool {
        self.epoch == job_epoch
            || (!manual
                && self.epoch == job_epoch.wrapping_add(1)
                && self.prev_epoch_map_grace.is_some_and(|(next, begins_at)| {
                    next == self.epoch
                        && captured_at >= begins_at
                        && now.saturating_duration_since(captured_at) <= Self::CROSS_EPOCH_INTRO_GRACE
                }))
    }

    #[cfg(test)]
    pub fn set_prev_epoch_map_grace(&mut self, epoch: u64, at: Instant) {
        self.prev_epoch_map_grace = Some((epoch, at));
    }

    /// Allows an in-flight Tab OCR job captured right on Match B spawn (`>= intro_at`) to commit
    /// even if `confirm_new_map_intro` bumped `epoch` while WinRT OCR was running!
    pub fn accepts_tab_epoch(&self, job_epoch: u64, captured_at: Instant) -> bool {
        self.epoch == job_epoch
            || (self.epoch == job_epoch.wrapping_add(1)
                && self
                    .tab_intro_grace
                    .is_some_and(|(next, intro_at)| next == self.epoch && captured_at >= intro_at))
    }

    /// Returns `true` when `prev_epoch` transitioned into `self.epoch` via `confirm_new_map_intro`
    /// with active `tab_intro_grace`, so an in-flight early-spawn Tab/Esc capture is preserved.
    pub fn has_tab_intro_grace_from(&self, prev_epoch: u64) -> bool {
        self.epoch == prev_epoch.wrapping_add(1)
            && self
                .tab_intro_grace
                .is_some_and(|(next, _)| next == self.epoch)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn match_c_missed_endgame_still_triggers_intro_cleanup_after_match_b_endgame() {
        let t0 = Instant::now();
        let mut ms = MatchState::new(None);
        // Match A active -> clean Endgame OCR into Lobby (sets prev_epoch_map_grace)
        ms.observe_hud(Some(HudObservation::strong_4v1()), false, t0);
        let tr_a = ms.enter_lobby(t0 + Duration::from_secs(10), LobbyReason::EndgameOcr, true);
        assert!(matches!(tr_a, LobbyTransition::CleanedUp { persist_map_hide: true }));
        assert!(ms.is_confirmed_lobby());
        let ep_b = ms.epoch;

        // Match B starts -> HUD appears -> Match B map observed
        ms.observe_hud(Some(HudObservation::strong_4v1()), false, t0 + Duration::from_secs(25));
        assert!(ms.in_match_hud_visible());
        ms.map_read_for_match = true;
        ms.map_observed_at = Some(t0 + Duration::from_secs(24));

        // Match B endgame is MISSED -> HUD goes absent for 5s -> Match C intro arrives!
        ms.observe_hud(None, false, t0 + Duration::from_secs(120));
        let intro_c = t0 + Duration::from_secs(125);
        assert!(
            ms.is_new_match_intro(intro_c),
            "Bug 1 regression: prev_epoch_map_grace from Match A MUST NOT block Match C intro!"
        );
        assert!(ms.needs_intro_cleanup_probe(false, true, intro_c));
        ms.confirm_new_map_intro(intro_c);
        assert_eq!(ms.epoch, ep_b + 1);
    }

    #[test]
    fn alt_tab_preserves_hud_absence_and_enables_post_long_unfocus_intro_probe() {
        let t0 = Instant::now();
        let mut ms = MatchState::new(None);
        ms.observe_hud(Some(HudObservation::strong_4v1()), false, t0);
        ms.note_lobby_ocr_clear(ms.epoch, t0);
        assert!(ms.is_lobby_ocr_clear_for_1v1(t0));

        // 1. Brief 3s Alt-Tab while HUD absent (e.g. Esc menu): pauses 9s clock without clearing HudAbsent!
        ms.observe_hud(None, false, t0 + Duration::from_secs(10));
        ms.on_focus_change(false, t0 + Duration::from_secs(11));
        ms.on_focus_change(true, t0 + Duration::from_secs(14));
        assert!(!ms.is_lobby_ocr_clear_for_1v1(t0 + Duration::from_secs(14)));
        assert!(ms.hud_absent_since().is_some());
        assert!(!ms.hud_absent_for(Duration::from_secs(3), t0 + Duration::from_secs(14)));

        // 2. Return to HUD, then LONG 20s Alt-Tab (e.g. user Alt-Tabbed through Lobby into Match B):
        ms.observe_hud(Some(HudObservation::strong_4v1()), false, t0 + Duration::from_secs(15));
        ms.on_focus_change(false, t0 + Duration::from_secs(30));
        ms.on_focus_change(true, t0 + Duration::from_secs(50));
        assert!(
            ms.has_recent_new_match_gap(t0 + Duration::from_secs(51)),
            "Long Alt-Tab must reopen map-intro probe window for Match B!"
        );
        assert!(ms.is_new_match_intro(t0 + Duration::from_secs(51)));
    }

    #[test]
    fn lobby_never_allows_phantom_hex_or_stale_lobby_clear_or_epoch_spam() {
        let t0 = Instant::now();
        let mut ms = MatchState::new(None);
        // Fresh app boot in Lobby with zero match artifacts -> quiet transition, no epoch bump!
        assert_eq!(
            ms.enter_lobby(t0, LobbyReason::EndgameOcr, false),
            LobbyTransition::EnteredQuietly
        );
        assert_eq!(ms.epoch, 0);
        assert!(ms.is_confirmed_lobby());
        assert!(!ms.hex_match_hud_recent(t0));

        // Repeated idle Lobby ticks -> AlreadyInLobby (0 epoch spam!)
        assert_eq!(
            ms.enter_lobby(t0 + Duration::from_secs(1), LobbyReason::EndgameOcr, false),
            LobbyTransition::AlreadyInLobby
        );
        assert_eq!(ms.epoch, 0);

        // Negative OCR while in confirmed Lobby (e.g. Bloodweb/Store) MUST NOT stamp lobby_ocr_clear!
        ms.note_lobby_ocr_clear(ms.epoch, t0 + Duration::from_secs(2));
        assert!(!ms.is_lobby_ocr_clear_for_1v1(t0 + Duration::from_secs(2)));

        // Alt-Tab in Lobby NEVER makes hex_match_hud_recent true!
        ms.on_focus_change(false, t0 + Duration::from_secs(3));
        ms.on_focus_change(true, t0 + Duration::from_secs(4));
        assert!(!ms.hex_match_hud_recent(t0 + Duration::from_secs(4)));
    }

    #[test]
    fn confirm_new_map_intro_preserves_live_hud_and_in_flight_early_tab_job() {
        let t0 = Instant::now();
        let mut ms = MatchState::new(None);
        ms.observe_hud(Some(HudObservation::strong_4v1()), false, t0);
        ms.observe_hud(None, false, t0 + Duration::from_secs(30));
        // Match B HUD spawns after 6s gap
        let spawn_b = t0 + Duration::from_secs(36);
        ms.observe_hud(Some(HudObservation::strong_4v1()), false, spawn_b);
        let old_epoch = ms.epoch;
        let intro_at = t0 + Duration::from_secs(35);
        let tab_at = t0 + Duration::from_secs(37);
        ms.tp_last_tab_at = Some(tab_at);

        let tr = ms.confirm_new_map_intro(intro_at);
        assert!(tr.preserve_tp);
        assert!(tr.preserved_live_hud);
        assert!(ms.in_match_hud_visible(), "live Match B HUD must stay InMatch");
        assert!(
            ms.accepts_tab_epoch(old_epoch, tab_at),
            "in-flight Tab OCR captured after Match B intro must still commit into new epoch!"
        );
        assert!(
            !ms.accepts_tab_epoch(old_epoch, t0 + Duration::from_secs(20)),
            "stale Match A Tab OCR must still be rejected!"
        );
    }

    #[test]
    fn single_survivor_1v1_hud_becomes_strong_after_two_frames_and_lobby_play_bar_blocks_restore() {
        let t0 = Instant::now();
        let mut ms = MatchState::new(None);
        ms.enter_lobby(t0, LobbyReason::EndgameOcr, false);
        let one_surv = HudObservation {
            single_surv_1v1: true,
            ..Default::default()
        };
        // Blocked while crimson PLAY bar is visible
        ms.observe_hud(Some(one_surv), true, t0 + Duration::from_millis(200));
        ms.observe_hud(Some(one_surv), true, t0 + Duration::from_millis(400));
        assert!(ms.is_confirmed_lobby());

        // Real 1v1 Survivor match (no PLAY bar): 1st frame waits, 2nd frame restores as SingleSurv1v1 (strong!)
        ms.observe_hud(Some(one_surv), false, t0 + Duration::from_secs(5));
        assert!(ms.is_confirmed_lobby());
        ms.observe_hud(Some(one_surv), false, t0 + Duration::from_millis(5240));
        assert!(ms.in_match_hud_visible());
        assert!(ms.has_strong_match_hud());
    }

    #[test]
    fn sustained_generic_hud_and_tab_confirmation_exit_lobby_without_breaking_1v1_strictness() {
        let t0 = Instant::now();
        let mut ms = MatchState::new(None);
        ms.enter_lobby(t0, LobbyReason::EndgameOcr, false);
        let generic_text_only = HudObservation {
            generic_4v1: true,
            generic_4v1_portraits: false,
            ..Default::default()
        };
        // Text-only screens (Post-Match Tally / Loadout / Store without >=2 portraits) MUST stay in Lobby!
        for i in 1..=6 {
            ms.observe_hud(Some(generic_text_only), false, t0 + Duration::from_millis(i * 220));
        }
        assert!(ms.is_confirmed_lobby(), "text-only generic HUD without portraits must NOT exit Lobby");

        let generic = HudObservation {
            generic_4v1: true,
            generic_4v1_portraits: true,
            ..Default::default()
        };
        // Blocked while crimson PLAY bar is visible
        for i in 1..=6 {
            ms.observe_hud(Some(generic), true, t0 + Duration::from_secs(2) + Duration::from_millis(i * 220));
        }
        assert!(ms.is_confirmed_lobby(), "PLAY bar must block generic HUD recovery");

        // 4 generic frames without PLAY bar are not yet enough; 5th restores InMatch (Generic, not Strong)
        for i in 1..=4 {
            ms.observe_hud(Some(generic), false, t0 + Duration::from_secs(3) + Duration::from_millis(i * 220));
            assert!(ms.is_confirmed_lobby());
        }
        ms.observe_hud(Some(generic), false, t0 + Duration::from_secs(3) + Duration::from_millis(1100));
        assert!(ms.in_match_hud_visible(), "5 sustained non-lobby generic HUD frames must exit Lobby");
        assert!(!ms.has_strong_match_hud(), "generic recovery must NOT falsely enable strict 1v1 strong HUD");

        // Tab perk read immediately confirms InMatch from Lobby too and reports phase exit
        ms.enter_lobby(t0 + Duration::from_secs(20), LobbyReason::EndgameOcr, false);
        assert!(ms.is_confirmed_lobby());
        assert!(ms.note_tab_match_confirmed(t0 + Duration::from_secs(25)));
        assert!(ms.in_match_hud_visible());
        assert!(!ms.is_confirmed_lobby());
        assert!(!ms.note_tab_match_confirmed(t0 + Duration::from_secs(26)));
    }

    #[test]
    fn early_match_b_tab_before_map_intro_is_preserved_while_match_a_is_wiped() {
        let t0 = Instant::now();
        // 1. Match A perks pressed BEFORE HUD gap must be wiped by Match B intro.
        let mut ms_a = MatchState::new(None);
        ms_a.observe_hud(Some(HudObservation::strong_4v1()), false, t0);
        ms_a.tp_last_tab_at = Some(t0 + Duration::from_secs(5));
        ms_a.observe_hud(None, false, t0 + Duration::from_secs(100));
        ms_a.observe_hud(Some(HudObservation::strong_4v1()), false, t0 + Duration::from_secs(130));
        let tr_a = ms_a.confirm_new_map_intro(t0 + Duration::from_secs(133));
        assert!(!tr_a.preserve_tp, "Match A perks from before the HUD gap must be wiped");

        // 2. Match B Tab #1 pressed right on spawn (2s BEFORE Map Intro banner fades in)
        //    must be preserved AND in-flight Tab #1 jobs from spawn must commit across the epoch bump!
        let mut ms_b = MatchState::new(None);
        ms_b.observe_hud(Some(HudObservation::strong_4v1()), false, t0);
        ms_b.observe_hud(None, false, t0 + Duration::from_secs(100));
        ms_b.observe_hud(Some(HudObservation::strong_4v1()), false, t0 + Duration::from_secs(130));
        let pre_epoch = ms_b.epoch;
        let spawn_tab_at = t0 + Duration::from_secs(131);
        ms_b.tp_last_tab_at = Some(spawn_tab_at);
        let tr_b = ms_b.confirm_new_map_intro(t0 + Duration::from_secs(133));
        assert!(tr_b.preserve_tp, "Match B Tab #1 pressed right on spawn must NOT be wiped by delayed intro OCR");
        assert!(
            ms_b.accepts_tab_epoch(pre_epoch, spawn_tab_at),
            "in-flight Match B Tab #1 captured before delayed intro banner must commit across epoch bump"
        );
    }

    #[test]
    fn lobby_play_bar_in_match_transitions_to_hud_absent_and_triggers_cleanup() {
        let t0 = Instant::now();
        let mut ms = MatchState::new(None);
        ms.observe_hud(Some(HudObservation::strong_4v1()), false, t0);
        assert!(ms.in_match_hud_visible());

        // Even if a lobby frame produces a false generic HUD hit alongside the crimson PLAY bar,
        // `lobby_play_bar == true` must transition InMatch -> HudAbsent and eventually fire cleanup.
        let false_hud = HudObservation {
            generic_4v1: true,
            generic_4v1_portraits: true,
            ..Default::default()
        };
        let t1 = t0 + Duration::from_secs(1);
        let tr1 = ms.observe_hud(Some(false_hud), true, t1);
        assert!(!tr1.sustained_absence_due);
        assert!(!ms.in_match_hud_visible(), "lobby_play_bar must leave InMatch immediately");

        let t2 = t1 + MatchState::SUSTAINED_ABSENCE_CLEANUP;
        let tr2 = ms.observe_hud(Some(false_hud), true, t2);
        assert!(
            tr2.sustained_absence_due,
            "sustained lobby_play_bar must trigger post-match cleanup after 9s"
        );
    }

    #[test]
    fn post_unfocus_intro_probe_clears_after_tab_map_observed_so_pablo_is_not_wiped() {
        let t0 = Instant::now();
        let mut ms = MatchState::new(None);
        ms.observe_hud(Some(HudObservation::strong_4v1()), false, t0);

        // Long >= 6s Alt-Tab opens the 12s post-unfocus intro window.
        let left_at = t0 + Duration::from_secs(30);
        let back_at = left_at + Duration::from_secs(8);
        ms.on_focus_change(false, left_at);
        ms.on_focus_change(true, back_at);
        assert!(ms.has_recent_new_match_gap(back_at + Duration::from_secs(1)));
        assert!(ms.is_new_match_intro(back_at + Duration::from_secs(1)));

        // Once the current match's map has been observed after returning (e.g. via Tab),
        // subsequent OCR within the 12s window must NOT treat it as a brand-new match intro.
        ms.map_observed_at = Some(back_at + Duration::from_secs(1));
        assert!(!ms.has_recent_new_match_gap(back_at + Duration::from_secs(2)));
        assert!(!ms.is_new_match_intro(back_at + Duration::from_secs(2)));
        assert!(!ms.needs_intro_cleanup_probe(false, true, back_at + Duration::from_secs(2)));
    }

    #[test]
    fn note_tab_match_confirmed_from_hud_absent_preserves_new_match_gap() {
        let t0 = Instant::now();
        let mut ms = MatchState::new(None);
        ms.observe_hud(Some(HudObservation::strong_4v1()), false, t0);
        // Match A -> Match B gap of 25s (missed endgame, HUD absent)
        let absent_at = t0 + Duration::from_secs(40);
        ms.observe_hud(None, false, absent_at);
        // Player taps Tab right on Match B spawn BEFORE strong 4v1 HUD restores:
        let tab_at = absent_at + Duration::from_secs(25);
        assert!(ms.note_tab_match_confirmed(tab_at));
        assert!(
            ms.has_recent_new_match_gap(tab_at + Duration::from_secs(1)),
            "note_tab_match_confirmed from HudAbsent must preserve recent_gap!"
        );
        assert!(
            ms.is_new_match_intro(tab_at + Duration::from_secs(2)),
            "delayed Match B map intro after early spawn Tab must still trigger cleanup!"
        );
    }

    #[test]
    fn astra_audit_alt_tab_resets_4v1_streak_delayed_intro_preserves_1v1_and_partial_4v1_promotes() {
        let t0 = Instant::now();
        let solo_obs = HudObservation {
            strong_4v1: false,
            generic_4v1: false,
            generic_4v1_portraits: false,
            killer_1v1: false,
            single_surv_1v1: true,
        };
        let weak_multi = HudObservation {
            strong_4v1: false,
            generic_4v1: true,
            generic_4v1_portraits: true,
            killer_1v1: false,
            single_surv_1v1: false,
        };

        // Bug 8: 2 false 4v1 frames -> Alt-Tab unfocused 2s -> 1 false 4v1 frame after returning
        // MUST NOT complete streak 3!
        let mut ms_tab = MatchState::new(None);
        ms_tab.observe_hud(Some(solo_obs), false, t0);
        ms_tab.observe_hud(Some(solo_obs), false, t0 + Duration::from_millis(250));
        assert!(!ms_tab.is_four_surv_match());
        ms_tab.observe_hud(Some(weak_multi), false, t0 + Duration::from_millis(500));
        ms_tab.observe_hud(Some(weak_multi), false, t0 + Duration::from_millis(750));
        ms_tab.on_focus_change(false, t0 + Duration::from_secs(1));
        ms_tab.on_focus_change(true, t0 + Duration::from_secs(3));
        ms_tab.observe_hud(Some(HudObservation::strong_4v1()), false, t0 + Duration::from_millis(3250));
        assert!(
            !ms_tab.is_four_surv_match(),
            "Bug 8: 4v1 confirmation streak must reset on Alt-Tab focus change"
        );

        // Bug 9: Delayed map-intro OCR advancing epoch while Match B already has confirmed solo
        // 1v1 HUD MUST preserve 1v1 protection (`saw_single_surv_in_epoch = true`) so the very next
        // isolated glitch (or a pending glitch frame right before intro) cannot latch 4v1!
        let mut ms_intro = MatchState::new(None);
        ms_intro.observe_hud(Some(HudObservation::strong_4v1()), false, t0);
        ms_intro.observe_hud(None, false, t0 + Duration::from_secs(30));
        // Match B spawns as confirmed 1v1 after 6s gap
        let spawn_b = t0 + Duration::from_secs(36);
        ms_intro.observe_hud(Some(solo_obs), false, spawn_b);
        ms_intro.observe_hud(Some(solo_obs), false, spawn_b + Duration::from_millis(250));
        ms_intro.confirm_new_map_intro(spawn_b + Duration::from_secs(1));
        assert!(!ms_intro.is_four_surv_match());
        // Isolated glitch right after delayed intro MUST NOT latch 4v1 immediately!
        ms_intro.observe_hud(
            Some(HudObservation::strong_4v1()),
            false,
            spawn_b + Duration::from_millis(1250),
        );
        assert!(
            !ms_intro.is_four_surv_match(),
            "Bug 9: delayed map-intro OCR must preserve 1v1 protection against an isolated glitch"
        );

        // Bug 9b: Even if an isolated glitch frame arrived RIGHT BEFORE delayed map-intro OCR,
        // `confirm_new_map_intro` must NOT latch 4v1 from an unconfirmed glitch!
        let mut ms_intro2 = MatchState::new(None);
        ms_intro2.observe_hud(Some(solo_obs), false, t0);
        ms_intro2.observe_hud(Some(solo_obs), false, t0 + Duration::from_millis(250));
        ms_intro2.on_focus_change(false, t0 + Duration::from_secs(5));
        ms_intro2.on_focus_change(true, t0 + Duration::from_secs(12));
        ms_intro2.observe_hud(Some(HudObservation::strong_4v1()), false, t0 + Duration::from_millis(12_250));
        assert!(!ms_intro2.is_four_surv_match());
        ms_intro2.confirm_new_map_intro(t0 + Duration::from_secs(13));
        assert!(
            !ms_intro2.is_four_surv_match(),
            "Bug 9b: pending unconfirmed glitch before delayed intro must NOT latch 4v1 on transition"
        );

        // Bug 5: Partially recovered 4v1 (initially slot 3 solo -> later slots 0 & 3 both occupied,
        // so `generic_4v1_portraits = true` even when `single_surv_1v1 = true`!) MUST promote to
        // 4v1 after 3 consecutive scans!
        let mut ms_partial = MatchState::new(None);
        ms_partial.observe_hud(Some(solo_obs), false, t0);
        ms_partial.observe_hud(Some(solo_obs), false, t0 + Duration::from_millis(250));
        assert!(!ms_partial.is_four_surv_match());
        let partial_4v1 = HudObservation {
            strong_4v1: false,
            generic_4v1: true,
            generic_4v1_portraits: true,
            killer_1v1: false,
            single_surv_1v1: true,
        };
        for i in 1..=2u64 {
            ms_partial.observe_hud(Some(partial_4v1), false, t0 + Duration::from_millis(250 + i * 250));
            assert!(!ms_partial.is_four_surv_match());
        }
        ms_partial.observe_hud(Some(partial_4v1), false, t0 + Duration::from_millis(1000));
        assert!(
            ms_partial.is_four_surv_match(),
            "Bug 5: 3 consecutive partial 4v1 scans (slots 0 & 3 occupied) must promote out of 1v1 even if single_surv_1v1 is true"
        );
    }

    #[test]
    fn review_audit_cross_match_4v1_to_1v1_gap_and_weak_glitch_before_delayed_intro() {
        let t0 = Instant::now();
        let solo_obs = HudObservation {
            strong_4v1: false,
            generic_4v1: false,
            generic_4v1_portraits: false,
            killer_1v1: false,
            single_surv_1v1: true,
        };
        let weak_multi = HudObservation {
            strong_4v1: false,
            generic_4v1: true,
            generic_4v1_portraits: true,
            killer_1v1: false,
            single_surv_1v1: false,
        };

        // Case C1: Match A confirmed 4v1 -> missed endgame (20s HudAbsent) -> Match B spawns as
        // confirmed 1v1 (`solo_obs` x2) -> 1 isolated `strong_4v1` glitch -> delayed map intro!
        // Match B MUST NOT inherit Match A's `saw_four_surv_in_epoch` or latch 4v1 from 1 glitch!
        let mut ms1 = MatchState::new(None);
        ms1.observe_hud(Some(HudObservation::strong_4v1()), false, t0);
        assert!(ms1.is_four_surv_match());
        ms1.observe_hud(None, false, t0 + Duration::from_secs(30));
        let spawn_b = t0 + Duration::from_secs(50);
        ms1.observe_hud(Some(solo_obs), false, spawn_b);
        ms1.observe_hud(Some(solo_obs), false, spawn_b + Duration::from_millis(240));
        assert!(
            !ms1.is_four_surv_match(),
            "Match B confirmed 1v1 after >=3s gap must not remain stuck in Match A's 4v1 flag"
        );
        // Isolated glitch right before delayed intro:
        ms1.observe_hud(
            Some(HudObservation::strong_4v1()),
            false,
            spawn_b + Duration::from_millis(480),
        );
        ms1.confirm_new_map_intro(spawn_b + Duration::from_secs(1));
        assert!(
            !ms1.is_four_surv_match(),
            "Delayed map intro after Match A 4v1 -> Match B 1v1 + 1 glitch must NOT latch 4v1!"
        );
        // Isolated glitch right AFTER delayed intro also must NOT latch 4v1!
        ms1.observe_hud(
            Some(HudObservation::strong_4v1()),
            false,
            spawn_b + Duration::from_millis(1250),
        );
        assert!(
            !ms1.is_four_surv_match(),
            "Post-intro isolated glitch must remain blocked by preserved Match B 1v1 protection"
        );

        // Case C2: Match A (1v1) -> >=6s Alt-Tab -> Match B confirms 1v1 (`solo_obs` x2) ->
        // 1 frame of `weak_multi` (Generic, NOT StrongFourSurv!) -> delayed map intro ->
        // next isolated `strong_4v1` glitch MUST NOT latch 4v1!
        let mut ms2 = MatchState::new(None);
        ms2.observe_hud(Some(solo_obs), false, t0);
        ms2.observe_hud(Some(solo_obs), false, t0 + Duration::from_millis(240));
        ms2.on_focus_change(false, t0 + Duration::from_secs(5));
        ms2.on_focus_change(true, t0 + Duration::from_secs(13));
        ms2.observe_hud(Some(solo_obs), false, t0 + Duration::from_millis(13_240));
        ms2.observe_hud(Some(solo_obs), false, t0 + Duration::from_millis(13_480));
        ms2.observe_hud(Some(weak_multi), false, t0 + Duration::from_millis(13_720));
        ms2.confirm_new_map_intro(t0 + Duration::from_secs(14));
        ms2.observe_hud(
            Some(HudObservation::strong_4v1()),
            false,
            t0 + Duration::from_millis(14_250),
        );
        assert!(
            !ms2.is_four_surv_match(),
            "1 weak_multi frame before delayed map intro must NOT wipe Match B 1v1 protection"
        );

        // Case C3: Match A (4v1) -> 20s HudAbsent -> Match B confirms partial 4v1 (`weak_multi` x3)
        // -> delayed map intro MUST preserve `is_four_surv_match() == true`!
        let mut ms3 = MatchState::new(None);
        ms3.observe_hud(Some(HudObservation::strong_4v1()), false, t0);
        ms3.observe_hud(None, false, t0 + Duration::from_secs(30));
        let sb3 = t0 + Duration::from_secs(50);
        for i in 0..3u64 {
            ms3.observe_hud(Some(weak_multi), false, sb3 + Duration::from_millis(i * 240));
        }
        ms3.confirm_new_map_intro(sb3 + Duration::from_secs(1));
        assert!(
            ms3.is_four_surv_match(),
            "Confirmed 3-frame partial 4v1 in Match B must survive delayed map intro"
        );
    }
}
