use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::time::{SystemTime, UNIX_EPOCH};

use crate::config::OverlayPos;

/// Default 12-killer competitive 1v1 Spin Wheel preset (user-editable!).
pub const DEFAULT_1V1_WHEEL_KILLERS: &[&str] = &[
    "The Nurse (Медсестра)",
    "The Blight (Мор)",
    "The Huntress (Охотница)",
    "The Spirit (Дух)",
    "The Hillbilly (Деревенщина)",
    "The Mastermind (Вескер)",
    "The Oni (Они)",
    "The Deathslinger (Стрелок)",
    "The Plague (Чума)",
    "The Artist (Художница)",
    "The Executioner (Палач)",
    "The Dark Lord (Дракула)",
];

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BuiltinEventTimerId {
    BorrowedTime,
    DecisiveStrike,
    OffTheRecord,
    MadeForThis,
    Wglf,
    CorruptIntervention,
    DragonsGrip,
    DeadMansSwitch,
    Bamboozle,
    Reassurance,
    Victor,
    HookStage,
    OniBloodFury,
    Wiggle,
}

impl BuiltinEventTimerId {
    pub const ALL: [Self; 14] = [
        Self::BorrowedTime,
        Self::DecisiveStrike,
        Self::OffTheRecord,
        Self::MadeForThis,
        Self::Wglf,
        Self::CorruptIntervention,
        Self::DragonsGrip,
        Self::DeadMansSwitch,
        Self::Bamboozle,
        Self::Reassurance,
        Self::Victor,
        Self::HookStage,
        Self::OniBloodFury,
        Self::Wiggle,
    ];

    pub const fn key(self) -> &'static str {
        match self {
            Self::BorrowedTime => "borrowed_time",
            Self::DecisiveStrike => "decisive_strike",
            Self::OffTheRecord => "off_the_record",
            Self::MadeForThis => "made_for_this",
            Self::Wglf => "wglf",
            Self::CorruptIntervention => "corrupt_intervention",
            Self::DragonsGrip => "dragons_grip",
            Self::DeadMansSwitch => "dead_mans_switch",
            Self::Bamboozle => "bamboozle",
            Self::Reassurance => "reassurance",
            Self::Victor => "victor",
            Self::HookStage => "hook_stage",
            Self::OniBloodFury => "oni_blood_fury",
            Self::Wiggle => "wiggle",
        }
    }

    pub fn from_key(key: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|id| id.key() == key)
    }

    pub const fn name_en(self) -> &'static str {
        match self {
            Self::BorrowedTime => "Borrowed Time",
            Self::DecisiveStrike => "Decisive Strike",
            Self::OffTheRecord => "Off the Record",
            Self::MadeForThis => "Made for This",
            Self::Wglf => "We're Gonna Live Forever",
            Self::CorruptIntervention => "Corrupt Intervention",
            Self::DragonsGrip => "Dragon's Grip",
            Self::DeadMansSwitch => "Dead Man's Switch",
            Self::Bamboozle => "Bamboozle",
            Self::Reassurance => "Reassurance",
            Self::Victor => "Victor",
            Self::HookStage => "Hook Stage",
            Self::OniBloodFury => "Oni Blood Fury",
            Self::Wiggle => "Wiggle Timer",
        }
    }

    pub const fn name_ru(self) -> &'static str {
        match self {
            Self::BorrowedTime => "Одолженное время (BT)",
            Self::DecisiveStrike => "Решающий удар (DS)",
            Self::OffTheRecord => "Без огласки (OTR)",
            Self::MadeForThis => "Создан для этого (MFT)",
            Self::Wglf => "Мы будем жить вечно (WGLF)",
            Self::CorruptIntervention => "Вмешательство скверны",
            Self::DragonsGrip => "Хватка дракона",
            Self::DeadMansSwitch => "Аварийная кнопка (DMS)",
            Self::Bamboozle => "Розыгрыш (Bamboozle)",
            Self::Reassurance => "Успокоение",
            Self::Victor => "Виктор (Близнецы)",
            Self::HookStage => "Стадия крюка",
            Self::OniBloodFury => "Кровавая ярость Они",
            Self::Wiggle => "Вырывание (Wiggle)",
        }
    }

    pub const fn default_duration_sec(self) -> i32 {
        match self {
            Self::BorrowedTime => 20,
            Self::DecisiveStrike => 60,
            Self::OffTheRecord => 80,
            Self::MadeForThis => 10,
            Self::Wglf => 10,
            Self::CorruptIntervention => 120,
            Self::DragonsGrip => 30,
            Self::DeadMansSwitch => 50,
            Self::Bamboozle => 16,
            Self::Reassurance => 30,
            Self::Victor => 30,
            Self::HookStage => 70,
            Self::OniBloodFury => 45,
            Self::Wiggle => 16,
        }
    }

    /// Digit glow accent RGB matching dbdoverlaytools.com visual archetypes.
    pub const fn accent_rgb(self) -> [u8; 3] {
        match self {
            Self::BorrowedTime => [250, 210, 24],
            Self::DecisiveStrike => [226, 72, 255],
            Self::OffTheRecord => [206, 114, 255],
            Self::MadeForThis => [246, 174, 62],
            Self::Wglf => [248, 198, 72],
            Self::CorruptIntervention => [196, 86, 255],
            Self::DragonsGrip => [255, 110, 74],
            Self::DeadMansSwitch => [242, 76, 118],
            Self::Bamboozle => [176, 128, 255],
            Self::Reassurance => [96, 206, 255],
            Self::Victor => [240, 86, 134],
            Self::HookStage => [255, 58, 58],
            Self::OniBloodFury => [255, 232, 236],
            Self::Wiggle => [245, 246, 250],
        }
    }

    #[cfg(test)]
    pub const fn is_bar(self) -> bool {
        matches!(self, Self::HookStage | Self::OniBloodFury)
    }

    #[cfg(test)]
    pub const fn is_medallion(self) -> bool {
        matches!(self, Self::Wiggle)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct EventTimerSlotConfig {
    pub enabled: bool,
    pub duration_sec: i32,
    pub hotkey: String,
    pub scale: i32,
    pub opacity: i32,
    pub show_seconds: bool,
    pub locked: bool,
    pub offset_x: i32,
    pub offset_y: i32,
}

impl Default for EventTimerSlotConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            duration_sec: 30,
            hotkey: String::new(),
            scale: 100,
            opacity: 96,
            show_seconds: true,
            locked: true,
            offset_x: 0,
            offset_y: 0,
        }
    }
}

impl EventTimerSlotConfig {
    pub fn for_builtin(id: BuiltinEventTimerId) -> Self {
        Self {
            enabled: matches!(
                id,
                BuiltinEventTimerId::BorrowedTime
                    | BuiltinEventTimerId::DecisiveStrike
                    | BuiltinEventTimerId::HookStage
                    | BuiltinEventTimerId::OniBloodFury
                    | BuiltinEventTimerId::Wiggle
            ),
            duration_sec: id.default_duration_sec(),
            hotkey: String::new(),
            scale: 100,
            opacity: 96,
            show_seconds: true,
            locked: true,
            offset_x: 0,
            offset_y: 0,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct CustomCountdownConfig {
    pub id: u64,
    pub name: String,
    pub duration_sec: i32, // 1..=3600
    pub accent_rgb: [u8; 3],
    pub end_text: String, // <= 40 chars
    pub hotkey: String,
    pub enabled: bool,
    pub locked: bool,
    pub scale: i32,
    pub opacity: i32,
    pub show_seconds: bool,
}

impl Default for CustomCountdownConfig {
    fn default() -> Self {
        Self {
            id: 1,
            name: "Custom Timer".into(),
            duration_sec: 45,
            accent_rgb: [192, 118, 249],
            end_text: "TIME UP".into(),
            hotkey: String::new(),
            enabled: true,
            locked: true,
            scale: 100,
            opacity: 96,
            show_seconds: true,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct EventTimersConfig {
    pub pos: OverlayPos,
    /// Per built-in event timer configuration keyed by `BuiltinEventTimerId::key()`.
    pub builtins: HashMap<String, EventTimerSlotConfig>,
    /// User-created custom countdowns (1s..=3600s).
    pub custom: Vec<CustomCountdownConfig>,
    pub next_custom_id: u64,
    /// Seconds deducted per Oni Blood Fury down-tap (DBD default 5s, configurable 1..=20s).
    pub oni_down_deduct_sec: i32,
    /// Selected Oni add-on bonus (0, 6, 8, or 10 seconds added on top of 45s base).
    pub oni_addon_bonus_sec: i32,
}

impl Default for EventTimersConfig {
    fn default() -> Self {
        let mut builtins = HashMap::new();
        for id in BuiltinEventTimerId::ALL {
            builtins.insert(id.key().to_owned(), EventTimerSlotConfig::for_builtin(id));
        }
        Self {
            pos: OverlayPos {
                x: -1,
                y: -1,
                scale: 100,
                opacity: 96,
                enabled: false,
            },
            builtins,
            custom: Vec::new(),
            next_custom_id: 1,
            oni_down_deduct_sec: 5,
            oni_addon_bonus_sec: 0,
        }
    }
}

impl EventTimersConfig {
    pub fn slot(&self, id: BuiltinEventTimerId) -> EventTimerSlotConfig {
        self.builtins
            .get(id.key())
            .cloned()
            .unwrap_or_else(|| EventTimerSlotConfig::for_builtin(id))
    }

    pub fn slot_mut(&mut self, id: BuiltinEventTimerId) -> &mut EventTimerSlotConfig {
        self.builtins
            .entry(id.key().to_owned())
            .or_insert_with(|| EventTimerSlotConfig::for_builtin(id))
    }

    pub fn add_custom(
        &mut self,
        name: String,
        duration_sec: i32,
        accent_rgb: [u8; 3],
        end_text: String,
    ) -> u64 {
        let id = self.next_custom_id.max(1);
        self.next_custom_id = id + 1;
        let trimmed_name = if name.trim().is_empty() {
            format!("Timer #{id}")
        } else {
            name.trim().chars().take(32).collect()
        };
        let clean_end: String = end_text.trim().chars().take(40).collect();
        self.custom.push(CustomCountdownConfig {
            id,
            name: trimmed_name,
            duration_sec: duration_sec.clamp(1, 3600),
            accent_rgb,
            end_text: clean_end,
            ..CustomCountdownConfig::default()
        });
        id
    }

    pub fn fix(&mut self) {
        self.pos.scale = self.pos.scale.clamp(50, 200);
        self.pos.opacity = self.pos.opacity.clamp(25, 100);
        self.oni_down_deduct_sec = self.oni_down_deduct_sec.clamp(1, 20);
        if ![0, 6, 8, 10, 14, 16, 18].contains(&self.oni_addon_bonus_sec) {
            self.oni_addon_bonus_sec = self.oni_addon_bonus_sec.clamp(0, 20);
        }
        for id in BuiltinEventTimerId::ALL {
            let slot = self
                .builtins
                .entry(id.key().to_owned())
                .or_insert_with(|| EventTimerSlotConfig::for_builtin(id));
            slot.duration_sec = slot.duration_sec.clamp(1, 3600);
            slot.scale = slot.scale.clamp(50, 200);
            slot.opacity = slot.opacity.clamp(25, 100);
        }
        let mut max_id = 0u64;
        for c in &mut self.custom {
            c.duration_sec = c.duration_sec.clamp(1, 3600);
            c.scale = c.scale.clamp(50, 200);
            c.opacity = c.opacity.clamp(25, 100);
            c.name = c.name.trim().chars().take(32).collect();
            if c.name.is_empty() {
                c.name = format!("Timer #{}", c.id.max(1));
            }
            c.end_text = c.end_text.chars().take(40).collect();
            max_id = max_id.max(c.id);
        }
        if self.next_custom_id <= max_id {
            self.next_custom_id = max_id + 1;
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WheelKind {
    #[default]
    Killer,
    Survivor,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum KillerWheelMode {
    #[default]
    FullRoster,
    OneVOnePreset,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct WheelHistoryEntry {
    pub character: String,
    pub outcome: String, // Killer: "4K" / "3K" / "2K" / "1K" / "0K" / ""; Survivor: "Escape" / "No escape" / ""
    pub note: String,
}

impl Default for WheelHistoryEntry {
    fn default() -> Self {
        Self {
            character: String::new(),
            outcome: String::new(),
            note: String::new(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct SpinWheelConfig {
    pub pos: OverlayPos,
    pub active_kind: WheelKind,
    pub killer_mode: KillerWheelMode,
    /// Editable 12-killer (or custom) 1v1 Wheel preset.
    pub killer_1v1_preset: Vec<String>,
    pub killer_excluded: Vec<String>,
    pub killer_rolled: Vec<String>,
    pub killer_no_repeats: bool,
    pub killer_share_all_killers_pool: bool,
    pub killer_history: Vec<WheelHistoryEntry>,

    pub survivor_excluded: Vec<String>,
    pub survivor_rolled: Vec<String>,
    pub survivor_no_repeats: bool,
    pub survivor_history: Vec<WheelHistoryEntry>,
}

impl Default for SpinWheelConfig {
    fn default() -> Self {
        Self {
            pos: OverlayPos {
                x: -1,
                y: -1,
                scale: 100,
                opacity: 96,
                enabled: false,
            },
            active_kind: WheelKind::Killer,
            killer_mode: KillerWheelMode::OneVOnePreset,
            killer_1v1_preset: DEFAULT_1V1_WHEEL_KILLERS
                .iter()
                .map(|s| (*s).to_owned())
                .collect(),
            killer_excluded: Vec::new(),
            killer_rolled: Vec::new(),
            killer_no_repeats: true,
            killer_share_all_killers_pool: false,
            killer_history: Vec::new(),
            survivor_excluded: Vec::new(),
            survivor_rolled: Vec::new(),
            survivor_no_repeats: true,
            survivor_history: Vec::new(),
        }
    }
}

impl SpinWheelConfig {
    pub fn fix(&mut self) {
        self.pos.scale = self.pos.scale.clamp(50, 180);
        self.pos.opacity = self.pos.opacity.clamp(25, 100);
        if self.killer_1v1_preset.is_empty() {
            self.killer_1v1_preset = DEFAULT_1V1_WHEEL_KILLERS
                .iter()
                .map(|s| (*s).to_owned())
                .collect();
        }
        self.killer_history.truncate(40);
        self.survivor_history.truncate(40);
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct WinLossConfig {
    pub pos: OverlayPos,
    pub style: i32, // 0=Neon Pill, 1=Glass Split, 2=Esports Bar, 3=Minimal Counter
    pub title: String,
    pub wins: i32,
    pub losses: i32,
    pub show_winrate: bool,
}

impl Default for WinLossConfig {
    fn default() -> Self {
        Self {
            pos: OverlayPos {
                x: -1,
                y: -1,
                scale: 100,
                opacity: 96,
                enabled: false,
            },
            style: 0,
            title: "SESSION".into(),
            wins: 14,
            losses: 3,
            show_winrate: true,
        }
    }
}

impl WinLossConfig {
    pub fn winrate_pct(&self) -> i32 {
        let total = self.wins.max(0) + self.losses.max(0);
        if total == 0 {
            0
        } else {
            ((self.wins.max(0) as f32 / total as f32) * 100.0).round() as i32
        }
    }

    pub fn fix(&mut self) {
        self.pos.scale = self.pos.scale.clamp(50, 200);
        self.pos.opacity = self.pos.opacity.clamp(25, 100);
        self.style = self.style.clamp(0, 3);
        self.wins = self.wins.clamp(0, 9999);
        self.losses = self.losses.clamp(0, 9999);
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct ScoreboardConfig {
    pub pos: OverlayPos,
    pub style: i32, // 0=Default Blue, 1=White Name Plates, 2=Long Names
    pub header: String,
    pub win_condition: String,
    pub player1: String,
    pub player2: String,
    pub score1: i32,
    pub score2: i32,
}

impl Default for ScoreboardConfig {
    fn default() -> Self {
        Self {
            pos: OverlayPos {
                x: -1,
                y: -1,
                scale: 100,
                opacity: 96,
                enabled: false,
            },
            style: 0,
            header: "DBDRANKED".into(),
            win_condition: "BO5".into(),
            player1: "STEAXS".into(),
            player2: "DOC".into(),
            score1: 2,
            score2: 1,
        }
    }
}

impl ScoreboardConfig {
    pub fn fix(&mut self) {
        self.pos.scale = self.pos.scale.clamp(50, 200);
        self.pos.opacity = self.pos.opacity.clamp(25, 100);
        self.style = self.style.clamp(0, 2);
        self.score1 = self.score1.clamp(0, 99);
        self.score2 = self.score2.clamp(0, 99);
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct ScrimsConfig {
    pub pos: OverlayPos,
    pub theme: i32, // 0=Smoked Glass, 1=Frosted Glassmorphism, 2=Signal Rail, 3=Esports Broadcast, 4=Ghost Rail
    pub side_survivor: bool,
    pub character: String,
    pub opponent: String,
    pub show_ruleset: bool,
    pub ruleset: String,
}

impl Default for ScrimsConfig {
    fn default() -> Self {
        Self {
            pos: OverlayPos {
                x: -1,
                y: -1,
                scale: 100,
                opacity: 96,
                enabled: false,
            },
            theme: 0,
            side_survivor: false,
            character: "The Shape (Майкл Майерс)".into(),
            opponent: "NIGHTFALL".into(),
            show_ruleset: false,
            ruleset: "DBDLeague".into(),
        }
    }
}

impl ScrimsConfig {
    pub fn fix(&mut self) {
        self.pos.scale = self.pos.scale.clamp(50, 200);
        self.pos.opacity = self.pos.opacity.clamp(25, 100);
        self.theme = self.theme.clamp(0, 4);
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(default)]
pub struct TournamentRoundEntry {
    pub killer: String,
    pub player: String,
    pub map: String,
    pub result: String,
}

impl Default for TournamentRoundEntry {
    fn default() -> Self {
        Self {
            killer: "The Plague (Чума)".into(),
            player: "Pedro".into(),
            map: "Suffocation Pit".into(),
            result: String::new(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct TournamentConfig {
    pub pos: OverlayPos,
    pub theme: i32,   // 0=Classic, 1=Classic Enhanced, 2=Bracket, 3=Showcase, 4=Neon HUD, 5=Blood & Ice, 6=Gold & Silver
    pub best_of: i32, // 1, 3, 5, 7, 9
    pub current_set: i32,
    pub title: String,
    pub team_a: String,
    pub team_b: String,
    pub team_a_color: [u8; 3],
    pub team_b_color: [u8; 3],
    pub score_a: i32,
    pub score_b: i32,
    pub killer_side_team_b: bool,
    pub killer_character: String,
    pub rounds: Vec<TournamentRoundEntry>,
}

impl Default for TournamentConfig {
    fn default() -> Self {
        Self {
            pos: OverlayPos {
                x: -1,
                y: -1,
                scale: 100,
                opacity: 96,
                enabled: false,
            },
            theme: 0,
            best_of: 3,
            current_set: 1,
            title: "SHOWCASE CUP".into(),
            team_a: "TEAM A".into(),
            team_b: "TEAM B".into(),
            team_a_color: [244, 102, 178],
            team_b_color: [140, 106, 255],
            score_a: 0,
            score_b: 0,
            killer_side_team_b: false,
            killer_character: "The Plague (Чума)".into(),
            rounds: vec![TournamentRoundEntry::default()],
        }
    }
}

impl TournamentConfig {
    pub fn fix(&mut self) {
        self.pos.scale = self.pos.scale.clamp(50, 200);
        self.pos.opacity = self.pos.opacity.clamp(25, 100);
        self.theme = self.theme.clamp(0, 6);
        if ![1, 3, 5, 7, 9].contains(&self.best_of) {
            self.best_of = 3;
        }
        self.current_set = self.current_set.clamp(1, self.best_of);
        self.score_a = self.score_a.clamp(0, 9);
        self.score_b = self.score_b.clamp(0, 9);
        if self.rounds.is_empty() {
            self.rounds.push(TournamentRoundEntry::default());
        }
        self.rounds.truncate(9);
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct BroadcastMatchConfig {
    pub pos: OverlayPos,
    pub theme: i32, // 0=Worlds Glass, 1=Worlds Glass Compact, 2=Apex Chevron, 3=Rail, 4=Carbon, 5=Minimal League, 6=Minimal Player
    pub best_of: i32, // 1, 3, 5, 7, 9
    pub current_set: i32,
    pub stage_label: String,
    pub prev_result: String,
    pub team_a: String,
    pub team_b: String,
    pub team_a_color: [u8; 3],
    pub team_b_color: [u8; 3],
    pub team_a_emblem: i32, // 0=Ring, 1=Shield, 2=Diamond, 3=Crown
    pub team_b_emblem: i32,
    pub score_a: i32,
    pub score_b: i32,
    pub first_hooks_a: i32,
    pub total_hooks_a: i32,
    pub gens_a: i32,
    pub first_hooks_b: i32,
    pub total_hooks_b: i32,
    pub gens_b: i32,
}

impl Default for BroadcastMatchConfig {
    fn default() -> Self {
        Self {
            pos: OverlayPos {
                x: -1,
                y: -1,
                scale: 100,
                opacity: 96,
                enabled: false,
            },
            theme: 0,
            best_of: 5,
            current_set: 4,
            stage_label: "GRAND FINAL".into(),
            prev_result: "4K at 2 gens".into(),
            team_a: "ELYSIUM".into(),
            team_b: "NIGHTFALL".into(),
            team_a_color: [148, 114, 255],
            team_b_color: [248, 102, 178],
            team_a_emblem: 0,
            team_b_emblem: 0,
            score_a: 2,
            score_b: 1,
            first_hooks_a: 1,
            total_hooks_a: 3,
            gens_a: 2,
            first_hooks_b: 2,
            total_hooks_b: 4,
            gens_b: 1,
        }
    }
}

impl BroadcastMatchConfig {
    pub fn fix(&mut self) {
        self.pos.scale = self.pos.scale.clamp(50, 200);
        self.pos.opacity = self.pos.opacity.clamp(25, 100);
        self.theme = self.theme.clamp(0, 6);
        if ![1, 3, 5, 7, 9].contains(&self.best_of) {
            self.best_of = 5;
        }
        self.current_set = self.current_set.clamp(1, self.best_of);
        self.team_a_emblem = self.team_a_emblem.clamp(0, 3);
        self.team_b_emblem = self.team_b_emblem.clamp(0, 3);
        self.score_a = self.score_a.clamp(0, 9);
        self.score_b = self.score_b.clamp(0, 9);
        self.first_hooks_a = self.first_hooks_a.clamp(0, 4);
        self.total_hooks_a = self.total_hooks_a.clamp(0, 12);
        self.gens_a = self.gens_a.clamp(0, 5);
        self.first_hooks_b = self.first_hooks_b.clamp(0, 4);
        self.total_hooks_b = self.total_hooks_b.clamp(0, 12);
        self.gens_b = self.gens_b.clamp(0, 5);
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct EventCountdownConfig {
    pub pos: OverlayPos,
    pub theme: i32, // 0=Horizon, 1=Countdown Strip, 2=Countdown Clear
    pub tag: String,
    pub title: String,
    pub subtitle: String,
    pub live_message: String,
    pub accent_rgb: [u8; 3],
    pub target_epoch_sec: i64,
    pub total_span_sec: i64,
}

pub fn now_unix_sec() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

impl Default for EventCountdownConfig {
    fn default() -> Self {
        let span = 3600 * 3 + 5 * 60;
        let target = now_unix_sec().saturating_add(span);
        Self {
            pos: OverlayPos {
                x: -1,
                y: -1,
                scale: 100,
                opacity: 96,
                enabled: false,
            },
            theme: 0,
            tag: "PTB".into(),
            title: "New PTB Release".into(),
            subtitle: "Upcoming Event · Live Countdown".into(),
            live_message: "LIVE NOW".into(),
            accent_rgb: [56, 198, 255],
            target_epoch_sec: target,
            total_span_sec: span,
        }
    }
}

impl EventCountdownConfig {
    pub fn remaining_sec(&self, now_sec: i64) -> i64 {
        (self.target_epoch_sec - now_sec).max(0)
    }

    pub fn progress_frac(&self, now_sec: i64) -> f32 {
        let span = self.total_span_sec.max(1) as f64;
        let rem = self.remaining_sec(now_sec) as f64;
        (1.0 - rem / span).clamp(0.0, 1.0) as f32
    }

    pub fn set_duration_from_now(&mut self, seconds: i64) {
        let span = seconds.clamp(0, 365 * 86_400);
        self.total_span_sec = span.max(1);
        self.target_epoch_sec = now_unix_sec().saturating_add(span);
    }

    pub fn fix(&mut self) {
        self.pos.scale = self.pos.scale.clamp(50, 200);
        self.pos.opacity = self.pos.opacity.clamp(25, 100);
        self.theme = self.theme.clamp(0, 2);
        self.total_span_sec = self.total_span_sec.max(1);
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct LadderConfig {
    pub pos: OverlayPos,
    pub theme: i32, // 0=Clean Minimalist, 1=Charcoal Steel, 2=Soft Glass, 3=Broadcast Strip, 4=Ladder Inline, 5=Ladder Slate
    pub player_name: String,
    pub rank: i32,
    pub elo: i32,
    pub use_pts_label: bool,
    pub winrate_pct: i32,
    pub matches: i32,
    pub streak: i32,
    /// Recent match results: `true` = Win, `false` = Loss (up to 10 shown).
    pub recent_results: Vec<bool>,
    pub show_opponent: bool,
    pub opponent_name: String,
    pub opponent_rank: i32,
    /// When ON, editing Ladder player/opponent automatically keeps 1v1 Timer names synced.
    pub auto_sync_1v1: bool,
}

impl Default for LadderConfig {
    fn default() -> Self {
        Self {
            pos: OverlayPos {
                x: -1,
                y: -1,
                scale: 100,
                opacity: 96,
                enabled: false,
            },
            theme: 3, // Broadcast Strip (matches ladder_strip.webp out of the box!)
            player_name: "PedroHz".into(),
            rank: 36,
            elo: 1511,
            use_pts_label: false,
            winrate_pct: 58,
            matches: 86,
            streak: 2,
            recent_results: vec![true, false, true, true, false, true, false, false, true, false],
            show_opponent: true,
            opponent_name: "Ehh".into(),
            opponent_rank: 29,
            auto_sync_1v1: false,
        }
    }
}

impl LadderConfig {
    pub fn record_match(&mut self, win: bool) {
        self.matches = self.matches.saturating_add(1).min(99_999);
        if win {
            self.streak = if self.streak >= 0 { self.streak + 1 } else { 1 };
        } else {
            self.streak = 0;
        }
        self.recent_results.push(win);
        if self.recent_results.len() > 10 {
            let excess = self.recent_results.len() - 10;
            self.recent_results.drain(0..excess);
        }
    }

    pub fn formatted_opponent_for_1v1(&self) -> String {
        let name = self.opponent_name.trim();
        if name.is_empty() {
            "OPPONENT".to_owned()
        } else if self.opponent_rank > 0 {
            format!("{name} (#{})", self.opponent_rank)
        } else {
            name.to_owned()
        }
    }

    pub fn fix(&mut self) {
        self.pos.scale = self.pos.scale.clamp(50, 200);
        self.pos.opacity = self.pos.opacity.clamp(25, 100);
        self.theme = self.theme.clamp(0, 5);
        self.rank = self.rank.clamp(0, 9999);
        self.elo = self.elo.clamp(0, 99_999);
        self.winrate_pct = self.winrate_pct.clamp(0, 100);
        self.matches = self.matches.clamp(0, 99_999);
        self.streak = self.streak.clamp(0, 999);
        self.opponent_rank = self.opponent_rank.clamp(0, 9999);
        if self.recent_results.len() > 10 {
            let excess = self.recent_results.len() - 10;
            self.recent_results.drain(0..excess);
        }
    }
}

/// Complete Wave 2 OverlayTools v2.0 feature bundle — stored as one `#[serde(default)]`
/// struct inside `Config` so legacy `settings.json` files stay 100% compatible.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct OverlayToolsSuiteConfig {
    pub event_timers: EventTimersConfig,
    pub spin_wheel: SpinWheelConfig,
    pub win_loss: WinLossConfig,
    pub scoreboard: ScoreboardConfig,
    pub scrims: ScrimsConfig,
    pub tournament: TournamentConfig,
    pub broadcast: BroadcastMatchConfig,
    pub countdown: EventCountdownConfig,
    pub ladder: LadderConfig,
}

impl OverlayToolsSuiteConfig {
    pub fn fix(&mut self) {
        self.event_timers.fix();
        self.spin_wheel.fix();
        self.win_loss.fix();
        self.scoreboard.fix();
        self.scrims.fix();
        self.tournament.fix();
        self.broadcast.fix();
        self.countdown.fix();
        self.ladder.fix();
    }
}
