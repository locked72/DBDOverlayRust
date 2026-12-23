use super::Config;
use serde::{Deserialize, Serialize};
use std::mem::swap;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum StreakRole {
    Survivor,
    Killer,
}

impl StreakRole {
    // Character keys come from POPULAR_CHARACTERS, never from localized UI text.
    pub(super) fn for_character(character: &str) -> Self {
        let key = character.trim();
        let starts = |prefix: &str| {
            key.get(..prefix.len())
                .is_some_and(|s| s.eq_ignore_ascii_case(prefix))
        };
        if starts("surv:") || starts("survivor (") || key.eq_ignore_ascii_case("survivor") {
            Self::Survivor
        } else {
            Self::Killer
        }
    }
}

// The current role keeps the original top-level fields, so older settings
// load without duplicating any wins. Only the inactive role needs a snapshot.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct StoredStreak {
    character: String,
    portrait_path: String,
    title: String,
    heading: String,
    current: i32,
    best: i32,
    world_record: i32,
    wins: i32,
    losses: i32,
}

impl StoredStreak {
    fn new(role: StreakRole) -> Self {
        let (character, heading, title) = match role {
            StreakRole::Survivor => (
                "Surv: Dwight Fairfield (Дуайт)",
                "SURVIVOR STREAK",
                "SOLO Q STREAK",
            ),
            StreakRole::Killer => ("The Blight (Мор)", "KILLER STREAK", "4K STREAK"),
        };
        Self {
            character: character.into(),
            heading: heading.into(),
            title: title.into(),
            ..Self::default()
        }
    }

    fn exchange(&mut self, cfg: &mut Config) {
        swap(&mut self.character, &mut cfg.streak_character);
        swap(&mut self.portrait_path, &mut cfg.streak_portrait_path);
        swap(&mut self.title, &mut cfg.streak_title);
        swap(&mut self.heading, &mut cfg.streak_solo_heading);
        swap(&mut self.current, &mut cfg.streak_current);
        swap(&mut self.best, &mut cfg.streak_best);
        swap(&mut self.world_record, &mut cfg.streak_world_record);
        swap(&mut self.wins, &mut cfg.session_wins);
        swap(&mut self.losses, &mut cfg.session_losses);
    }
}

impl Config {
    pub fn streak_role(&self) -> StreakRole {
        StreakRole::for_character(&self.streak_character)
    }

    pub fn switch_streak_role(&mut self, target: StreakRole) {
        if self.streak_role() == target {
            return;
        }
        let mut stored = self
            .other_role_streak
            .take()
            .unwrap_or_else(|| StoredStreak::new(target));
        if stored.character.is_empty() || StreakRole::for_character(&stored.character) != target {
            stored.character = StoredStreak::new(target).character;
            stored.portrait_path.clear();
        }
        stored.exchange(self);
        self.other_role_streak = Some(stored);
        self.normalize_streak();
    }

    pub fn select_streak_character(&mut self, character: &str) {
        self.switch_streak_role(StreakRole::for_character(character));
        self.streak_character = character.into();
        self.streak_portrait_path.clear();
    }

    pub(super) fn normalize_streak(&mut self) {
        self.streak_current = self.streak_current.max(0);
        self.streak_best = self.streak_best.max(self.streak_current);
        self.streak_world_record = self.streak_world_record.max(0);
        self.session_wins = self.session_wins.max(0);
        self.session_losses = self.session_losses.max(0);
    }

    pub fn reset_streak_session(&mut self) {
        self.session_wins = 0;
        self.session_losses = 0;
    }

    pub fn session_win_rate(&self) -> u8 {
        let wins = i64::from(self.session_wins.max(0));
        let total = wins + i64::from(self.session_losses.max(0));
        if total == 0 {
            0
        } else {
            ((wins * 100 + total / 2) / total) as u8
        }
    }

    pub fn streak_win(&mut self) {
        self.streak_current = self.streak_current.saturating_add(1);
        self.session_wins = self.session_wins.saturating_add(1);
        self.streak_best = self.streak_best.max(self.streak_current);
    }

    pub fn streak_loss(&mut self) {
        self.streak_current = 0;
        self.session_losses = self.session_losses.saturating_add(1);
    }

    pub fn undo_streak_win(&mut self) -> bool {
        if self.streak_current <= 0 {
            return false;
        }
        self.streak_current -= 1;
        self.session_wins = self.session_wins.saturating_sub(1).max(0);
        true
    }
}
