use super::{Config, StreakCycleMode, StreakMode};
use serde::{Deserialize, Serialize};
use std::mem::swap;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum StreakRole {
    Survivor,
    Killer,
}

impl StreakRole {
    // Character keys come from POPULAR_CHARACTERS, never from localized UI text.
    pub fn for_character(character: &str) -> Self {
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

/// Per-character saved streak, personal best, and optional custom world record.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct CharacterStreakRecord {
    pub current: i32,
    pub best: i32,
    pub world_record: i32,
}

/// Built-in community 4K winstreak World Records for all 45 Killers + general presets.
/// Values serve as quick-start references and can always be edited freely by the user.
pub const KILLER_WORLD_RECORDS: &[(&str, i32)] = &[
    ("The Slasher (Джейсон)", 0),
    ("The Terrifier (Арт Клоун)", 0),
    ("The Judgment (Суд)", 0),
    ("The First (Первый / Генри)", 50),
    ("The Krasue (Красуэ)", 50),
    ("The Animatronic (Спрингтрап)", 100),
    ("The Ghoul (Гуль / Канеки)", 150),
    ("The Houndmaster (Егерь)", 104),
    ("The Dark Lord (Дракула)", 175),
    ("The Lich (Векна)", 125),
    ("The Unknown (Неведомое)", 100),
    ("The Good Guy (Чаки)", 200),
    ("The Xenomorph (Чужой)", 100),
    ("The Singularity (Сингулярность)", 250),
    ("The Skull Merchant (Торговка)", 106),
    ("The Knight (Рыцарь)", 110),
    ("The Mastermind (Вескер)", 300),
    ("The Dredge (Грязь)", 100),
    ("The Onryo (Садако)", 150),
    ("The Artist (Художница)", 200),
    ("The Cenobite (Пинхед)", 128),
    ("The Nemesis (Немезис)", 104),
    ("The Trickster (Трюкач)", 100),
    ("The Twins (Близнецы)", 130),
    ("The Blight (Мор)", 1947),
    ("The Executioner (Палач)", 150),
    ("The Deathslinger (Стрелок)", 112),
    ("The Oni (Они)", 212),
    ("The Demogorgon (Демогоргон)", 115),
    ("The Ghost Face (Гоуст Фейс)", 100),
    ("The Plague (Чума)", 175),
    ("The Legion (Легион)", 102),
    ("The Spirit (Дух)", 400),
    ("The Clown (Клоун)", 140),
    ("The Pig (Свинья)", 100),
    ("The Nightmare (Кошмар / Фредди)", 100),
    ("The Cannibal (Бубба)", 160),
    ("The Huntress (Охотница)", 260),
    ("The Doctor (Доктор)", 100),
    ("The Hag (Ведьма)", 112),
    ("The Shape (Майкл Майерс)", 100),
    ("The Nurse (Медсестра)", 500),
    ("The Hillbilly (Деревенщина)", 240),
    ("The Wraith (Призрак)", 155),
    ("The Trapper (Охотник)", 100),
];

pub const ALL_KILLERS_ROSTER_LEN: usize = KILLER_WORLD_RECORDS.len();
pub const SURVIVOR_ESCAPE_WORLD_RECORD: i32 = 250;
pub const COPYCAT_WORLD_RECORD: i32 = 64;

pub fn is_individual_killer(character: &str) -> bool {
    KILLER_WORLD_RECORDS
        .iter()
        .any(|&(k, _)| k.eq_ignore_ascii_case(character.trim()))
}

pub fn builtin_world_record(character: &str, mode: StreakMode) -> i32 {
    match mode {
        StreakMode::AllKillers => ALL_KILLERS_ROSTER_LEN as i32,
        StreakMode::Copycat => COPYCAT_WORLD_RECORD,
        StreakMode::Standard => {
            if StreakRole::for_character(character) == StreakRole::Survivor {
                return SURVIVOR_ESCAPE_WORLD_RECORD;
            }
            let key = character.trim();
            if key.eq_ignore_ascii_case("All Killers (Общий)") {
                return ALL_KILLERS_ROSTER_LEN as i32;
            }
            KILLER_WORLD_RECORDS
                .iter()
                .find(|&&(k, _)| k.eq_ignore_ascii_case(key))
                .map_or(0, |&(_, wr)| wr)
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
    #[serde(skip)]
    counters_owner: Option<String>,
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
        swap(&mut self.counters_owner, &mut cfg.streak_counters_owner);
    }
}

impl Config {
    pub fn streak_role(&self) -> StreakRole {
        StreakRole::for_character(&self.streak_character)
    }

    fn active_owns_counters(&self) -> bool {
        if let Some(ref owner) = self.streak_counters_owner {
            return !owner.is_empty() && owner.eq_ignore_ascii_case(&self.streak_character);
        }
        if let Some(rec) = self.streak_by_character.get(&self.streak_character) {
            let expected_wr = if rec.world_record > 0 {
                rec.world_record
            } else {
                builtin_world_record(&self.streak_character, StreakMode::Standard)
            };
            let wr = self.streak_world_record.max(0);
            rec.current.max(0) == self.streak_current.max(0)
                && rec.best.max(rec.current).max(0)
                    == self.streak_best.max(self.streak_current).max(0)
                && (wr == 0 || rec.world_record.max(0) == wr || expected_wr == wr)
        } else {
            true
        }
    }

    /// Saves the active counters into the mode-specific record (`streak_by_character` or `copycat_streak`).
    pub fn sync_active_character_record(&mut self) {
        match self.streak_mode {
            StreakMode::Standard if is_individual_killer(&self.streak_character) => {
                self.streak_counters_owner = Some(self.streak_character.clone());
                self.streak_last_cycled_win = None;
                self.streak_by_character.insert(
                    self.streak_character.clone(),
                    CharacterStreakRecord {
                        current: self.streak_current.max(0),
                        best: self.streak_best.max(self.streak_current).max(0),
                        world_record: self.streak_world_record.max(0),
                    },
                );
            }
            StreakMode::Copycat => {
                self.streak_last_cycled_win = None;
                self.copycat_streak = CharacterStreakRecord {
                    current: self.streak_current.max(0),
                    best: self.streak_best.max(self.streak_current).max(0),
                    world_record: self.streak_world_record.max(0),
                };
            }
            _ => {}
        }
    }

    pub fn switch_streak_role(&mut self, target: StreakRole) {
        if self.streak_role() == target {
            return;
        }
        self.streak_last_cycled_win = None;
        if target == StreakRole::Survivor && self.streak_mode == StreakMode::AllKillers {
            self.set_streak_mode(StreakMode::Standard);
        }
        if self.streak_mode == StreakMode::Copycat {
            self.sync_active_character_record();
        }
        let mut stored = self
            .other_role_streak
            .take()
            .unwrap_or_else(|| StoredStreak::new(target));
        if stored.character.is_empty() || StreakRole::for_character(&stored.character) != target {
            stored.character = StoredStreak::new(target).character;
            stored.portrait_path.clear();
            stored.counters_owner = None;
        }
        stored.exchange(self);
        self.other_role_streak = Some(stored);
        self.normalize_streak();
    }

    pub fn select_streak_character(&mut self, character: &str) {
        self.streak_last_cycled_win = None;
        self.switch_streak_role(StreakRole::for_character(character));
        let changed_char = !self.streak_character.eq_ignore_ascii_case(character);
        if changed_char
            && self.streak_mode == StreakMode::Standard
            && self.streak_counters_owner.is_none()
        {
            self.streak_counters_owner = if self.active_owns_counters() {
                Some(self.streak_character.clone())
            } else {
                Some(String::new())
            };
        }
        self.streak_character = character.into();
        self.streak_portrait_path.clear();
        self.normalize_streak();
    }

    fn restore_character_record(&mut self, character: &str) {
        self.streak_counters_owner = Some(character.into());
        self.streak_last_cycled_win = None;
        if let Some(rec) = self.streak_by_character.get(character).cloned() {
            self.streak_current = rec.current.max(0);
            self.streak_best = rec.best.max(self.streak_current).max(0);
            self.streak_world_record = if rec.world_record > 0 {
                rec.world_record
            } else {
                builtin_world_record(character, StreakMode::Standard)
            };
        } else {
            self.streak_current = 0;
            self.streak_best = 0;
            self.streak_world_record = builtin_world_record(character, StreakMode::Standard);
        }
    }

    pub fn set_streak_mode(&mut self, mode: StreakMode) {
        if self.streak_mode == mode {
            return;
        }
        self.streak_last_cycled_win = None;
        match self.streak_mode {
            StreakMode::Copycat => self.sync_active_character_record(),
            StreakMode::Standard
                if self.active_owns_counters()
                    && is_individual_killer(&self.streak_character)
                    && (self.streak_by_character.contains_key(&self.streak_character)
                        || self.streak_current > 0
                        || self.streak_best > 0
                        || self.streak_world_record > 0) =>
            {
                self.sync_active_character_record();
            }
            _ => {}
        }
        self.streak_mode = mode;
        match mode {
            StreakMode::AllKillers => {
                if self.streak_role() != StreakRole::Killer || !is_individual_killer(&self.streak_character) {
                    self.switch_streak_role(StreakRole::Killer);
                    if !is_individual_killer(&self.streak_character) {
                        self.streak_character = KILLER_WORLD_RECORDS[0].0.into();
                        self.streak_portrait_path.clear();
                    }
                }
                if self.streak_title.is_empty()
                    || self.streak_title == "4K STREAK"
                    || self.streak_title == "COPYCAT STREAK"
                    || self.streak_title == "SOLO Q STREAK"
                {
                    self.streak_title = "ALL-KILLERS STREAK".into();
                }
                self.streak_current = self.all_killers_completed.len() as i32;
                self.all_killers_best = self.all_killers_best.max(self.streak_current);
                self.streak_best = self.all_killers_best;
                self.streak_world_record = ALL_KILLERS_ROSTER_LEN as i32;
                self.streak_counters_owner = None;
            }
            StreakMode::Copycat => {
                if self.streak_title.is_empty()
                    || self.streak_title == "4K STREAK"
                    || self.streak_title == "ALL-KILLERS STREAK"
                    || self.streak_title == "SOLO Q STREAK"
                {
                    self.streak_title = "COPYCAT STREAK".into();
                }
                self.streak_current = self.copycat_streak.current.max(0);
                self.streak_best = self.copycat_streak.best.max(self.streak_current).max(0);
                self.streak_world_record = if self.copycat_streak.world_record > 0 {
                    self.copycat_streak.world_record
                } else {
                    COPYCAT_WORLD_RECORD
                };
                self.streak_counters_owner = None;
            }
            StreakMode::Standard => {
                if self.streak_title == "ALL-KILLERS STREAK" || self.streak_title == "COPYCAT STREAK" {
                    self.streak_title = if self.streak_role() == StreakRole::Survivor {
                        "SOLO Q STREAK".into()
                    } else {
                        "4K STREAK".into()
                    };
                }
                if is_individual_killer(&self.streak_character) {
                    let key = self.streak_character.clone();
                    self.restore_character_record(&key);
                } else {
                    self.streak_counters_owner = None;
                }
            }
        }
        self.normalize_streak();
    }

    pub fn apply_builtin_world_record(&mut self) {
        let wr = builtin_world_record(&self.streak_character, self.streak_mode);
        if wr > 0 {
            self.streak_world_record = wr;
            self.sync_active_character_record();
        }
    }

    pub fn reset_all_killer_streaks(&mut self) {
        self.streak_by_character.clear();
        self.all_killers_completed.clear();
        self.all_killers_best = 0;
        self.all_killers_runs = 1;
        self.streak_counters_owner = None;
        self.streak_last_cycled_win = None;
        if self.streak_role() == StreakRole::Killer || self.streak_mode == StreakMode::AllKillers {
            self.streak_current = 0;
            self.streak_best = 0;
            self.session_wins = 0;
            self.session_losses = 0;
        }
    }

    pub fn all_killers_percent(&self) -> u8 {
        let done = self.all_killers_completed.len().min(ALL_KILLERS_ROSTER_LEN);
        ((done * 100 + ALL_KILLERS_ROSTER_LEN / 2) / ALL_KILLERS_ROSTER_LEN) as u8
    }

    pub(super) fn normalize_streak(&mut self) {
        if self.streak_mode == StreakMode::AllKillers && self.streak_role() == StreakRole::Survivor {
            self.streak_mode = StreakMode::Standard;
        }
        self.streak_current = self.streak_current.max(0);
        self.streak_best = self.streak_best.max(self.streak_current);
        self.streak_world_record = self.streak_world_record.max(0);
        self.session_wins = self.session_wins.max(0);
        self.session_losses = self.session_losses.max(0);
        self.all_killers_completed
            .retain(|k| is_individual_killer(k));
        let mut dedup = Vec::with_capacity(self.all_killers_completed.len());
        for k in self.all_killers_completed.drain(..) {
            if !dedup.iter().any(|e: &String| e.eq_ignore_ascii_case(&k)) {
                dedup.push(k);
            }
        }
        self.all_killers_completed = dedup;
        self.all_killers_best = self
            .all_killers_best
            .max(self.all_killers_completed.len() as i32)
            .clamp(0, ALL_KILLERS_ROSTER_LEN as i32);
        self.all_killers_runs = self.all_killers_runs.max(1);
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

    /// Records a win (+1) and, if `streak_cycle_mode` is active for Killer/AllKillers,
    /// advances to the next killer automatically. Returns `true` if `streak_character` changed.
    pub fn streak_win_and_cycle(&mut self) -> bool {
        match self.streak_mode {
            StreakMode::AllKillers => {
                if is_individual_killer(&self.streak_character)
                    && !self
                        .all_killers_completed
                        .iter()
                        .any(|k| k.eq_ignore_ascii_case(&self.streak_character))
                {
                    self.all_killers_completed.push(self.streak_character.clone());
                }
                self.streak_current = self.all_killers_completed.len() as i32;
                self.all_killers_best = self.all_killers_best.max(self.streak_current);
                self.streak_best = self.all_killers_best;
                self.session_wins = self.session_wins.saturating_add(1);
                if self.streak_cycle_mode != StreakCycleMode::Off {
                    return self.advance_killer_cycle(None);
                }
                false
            }
            StreakMode::Standard | StreakMode::Copycat => {
                let prev_char = self.streak_character.clone();
                let prev_rec = if self.streak_mode == StreakMode::Standard {
                    self.streak_by_character.get(&prev_char).cloned()
                } else {
                    None
                };
                let prev_active_score = if self.streak_mode == StreakMode::Standard {
                    let wr = builtin_world_record(&prev_char, StreakMode::Standard);
                    Some(
                        prev_rec
                            .as_ref()
                            .map(|r| (r.current, r.best, r.world_record.max(wr)))
                            .unwrap_or_else(|| {
                                if self.active_owns_counters() {
                                    (
                                        self.streak_current,
                                        self.streak_best,
                                        self.streak_world_record.max(wr),
                                    )
                                } else {
                                    (0, 0, wr)
                                }
                            }),
                    )
                } else {
                    None
                };
                self.streak_current = self.streak_current.saturating_add(1);
                self.session_wins = self.session_wins.saturating_add(1);
                self.streak_best = self.streak_best.max(self.streak_current);
                self.sync_active_character_record();
                if self.streak_cycle_mode != StreakCycleMode::Off
                    && self.streak_role() == StreakRole::Killer
                    && is_individual_killer(&self.streak_character)
                {
                    let cycled = self.advance_killer_cycle(prev_active_score);
                    if cycled && self.streak_mode == StreakMode::Standard {
                        self.streak_last_cycled_win = Some((prev_char, prev_rec));
                    }
                    return cycled;
                }
                false
            }
        }
    }

    #[cfg(test)]
    pub fn streak_win(&mut self) {
        let _ = self.streak_win_and_cycle();
    }

    fn advance_killer_cycle(&mut self, prev_active_score: Option<(i32, i32, i32)>) -> bool {
        let cur_idx = KILLER_WORLD_RECORDS
            .iter()
            .position(|&(k, _)| k.eq_ignore_ascii_case(&self.streak_character))
            .unwrap_or(0);
        let next_killer: Option<&str> = match self.streak_cycle_mode {
            StreakCycleMode::Off => None,
            StreakCycleMode::RosterOrder => {
                let mut picked = None;
                for step in 1..=ALL_KILLERS_ROSTER_LEN {
                    let cand = KILLER_WORLD_RECORDS[(cur_idx + step) % ALL_KILLERS_ROSTER_LEN].0;
                    if self.streak_mode == StreakMode::AllKillers
                        && self
                            .all_killers_completed
                            .iter()
                            .any(|done| done.eq_ignore_ascii_case(cand))
                    {
                        continue;
                    }
                    picked = Some(cand);
                    break;
                }
                picked
            }
            StreakCycleMode::HighestFirst => {
                if self.streak_mode == StreakMode::AllKillers {
                    // Pick the highest-ranked uncompleted killer by saved PB, then WR.
                    let mut best_cand: Option<((i32, i32), usize, &str)> = None;
                    for (i, &(cand, wr)) in KILLER_WORLD_RECORDS.iter().enumerate() {
                        if cand.eq_ignore_ascii_case(&self.streak_character)
                            || self
                                .all_killers_completed
                                .iter()
                                .any(|done| done.eq_ignore_ascii_case(cand))
                        {
                            continue;
                        }
                        let rec = self.streak_by_character.get(cand);
                        let score = (
                            rec.map_or(0, |r| r.best),
                            rec.map_or(wr, |r| r.world_record.max(wr)),
                        );
                        if best_cand.is_none_or(|(b_sc, _, _)| score > b_sc) {
                            best_cand = Some((score, i, cand));
                        }
                    }
                    best_cand.map(|(_, _, name)| name)
                } else {
                    // Rank active killer at its pre-win score so incrementing it never leapfrogs
                    // back to #0 and ping-pongs between two killers.
                    let mut ranked: Vec<((i32, i32, i32), usize, &str)> = KILLER_WORLD_RECORDS
                        .iter()
                        .enumerate()
                        .map(|(i, &(cand, wr))| {
                            let rec = self.streak_by_character.get(cand);
                            let default_score = || {
                                (
                                    rec.map_or(0, |r| r.current),
                                    rec.map_or(0, |r| r.best),
                                    rec.map_or(wr, |r| r.world_record.max(wr)),
                                )
                            };
                            let score = if cand.eq_ignore_ascii_case(&self.streak_character) {
                                prev_active_score.unwrap_or_else(default_score)
                            } else {
                                default_score()
                            };
                            (score, i, cand)
                        })
                        .collect();
                    ranked.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.cmp(&b.1)));
                    let pos = ranked
                        .iter()
                        .position(|&(_, _, name)| name.eq_ignore_ascii_case(&self.streak_character))
                        .unwrap_or(0);
                    ranked
                        .get((pos + 1) % ranked.len())
                        .map(|&(_, _, name)| name)
                }
            }
        };
        if let Some(next) = next_killer {
            if !next.eq_ignore_ascii_case(&self.streak_character) {
                self.select_streak_character(next);
                return true;
            }
        }
        false
    }

    pub fn streak_loss(&mut self) {
        self.streak_last_cycled_win = None;
        match self.streak_mode {
            StreakMode::AllKillers => {
                self.all_killers_completed.clear();
                self.all_killers_runs = self.all_killers_runs.saturating_add(1);
                self.streak_current = 0;
                self.session_losses = self.session_losses.saturating_add(1);
            }
            StreakMode::Standard | StreakMode::Copycat => {
                self.streak_current = 0;
                self.session_losses = self.session_losses.saturating_add(1);
                self.sync_active_character_record();
            }
        }
    }

    pub fn undo_streak_win(&mut self) -> bool {
        match self.streak_mode {
            StreakMode::AllKillers => {
                if self.all_killers_completed.pop().is_none() {
                    return false;
                }
                self.streak_current = self.all_killers_completed.len() as i32;
                self.session_wins = self.session_wins.saturating_sub(1).max(0);
                true
            }
            StreakMode::Standard | StreakMode::Copycat => {
                if self.streak_current <= 0 {
                    return false;
                }
                self.streak_current -= 1;
                self.session_wins = self.session_wins.saturating_sub(1).max(0);
                if self.streak_mode == StreakMode::Copycat {
                    self.sync_active_character_record();
                } else if let Some((cycled_from, prev_rec)) = self.streak_last_cycled_win.take() {
                    match prev_rec {
                        Some(rec) => {
                            self.streak_by_character.insert(cycled_from, rec);
                        }
                        None => {
                            self.streak_by_character.remove(&cycled_from);
                        }
                    }
                } else if self.active_owns_counters() {
                    self.sync_active_character_record();
                }
                true
            }
        }
    }
}
