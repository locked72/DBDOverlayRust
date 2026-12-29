mod dbd_ini;
mod profiles;
mod streak;
pub use dbd_ini::{find_dbd_config_dir, read_local_dbd_ini};
#[cfg(test)]
pub use dbd_ini::{find_dbd_config_dir_in, parse_dbd_ini, read_dbd_ini_in};
pub use streak::{
    builtin_world_record, is_individual_killer, CharacterStreakRecord, StoredStreak, StreakRole,
    ALL_KILLERS_ROSTER_LEN,
};
#[cfg(test)]
pub use streak::{COPYCAT_WORLD_RECORD, KILLER_WORLD_RECORDS, SURVIVOR_ESCAPE_WORLD_RECORD};
#[cfg(test)]
mod tests;

pub use profiles::{
    AppUiScale, GameViewportMode, HexFontStyle, ModeProfileId, ModeProfileSnapshot,
    ObsCaptureMode, StreakCycleMode, StreakMode, StreakPortraitSet, UiLang, UiTheme,
};

use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::Duration;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct OverlayPos {
    pub x: i32,
    pub y: i32,
    pub scale: i32,   // 50..200%
    pub opacity: i32, // 25..100%
    pub enabled: bool,
}

impl Default for OverlayPos {
    fn default() -> Self {
        Self {
            x: -1,
            y: -1,
            scale: 100,
            opacity: 95,
            enabled: false,
        }
    }
}

/// Full snapshot of all overlay coordinates, anchors, and position presets for 1-click Undo after reset.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OverlayPositionsSnapshot {
    pub map: (i32, i32),
    pub map_corner_preset: i32,
    pub timer: (i32, i32),
    pub chase_timer: (i32, i32),
    pub hex: (i32, i32),
    pub ds: (i32, i32),
    pub ds_position_mode: i32,
    pub teammate_perks: (i32, i32),
    pub tp_position_mode: i32,
    pub streak: (i32, i32),
    pub streak_anchor_right: bool,
    pub streak_right_margin: i32,
    pub swf_party: (i32, i32),
    pub ot_event_timers: (i32, i32),
    pub ot_spin_wheel: (i32, i32),
    pub ot_win_loss: (i32, i32),
    pub ot_scoreboard: (i32, i32),
    pub ot_scrims: (i32, i32),
    pub ot_tournament: (i32, i32),
    pub ot_broadcast: (i32, i32),
    pub ot_countdown: (i32, i32),
    pub ot_ladder: (i32, i32),
}

impl OverlayPositionsSnapshot {
    pub fn differs_on_slot(&self, cfg: &Config, slot: OverlayPosSlot) -> bool {
        match slot {
            OverlayPosSlot::Map => {
                self.map != (cfg.map.x, cfg.map.y)
                    || self.map_corner_preset != cfg.map_corner_preset
            }
            OverlayPosSlot::Timer => self.timer != (cfg.timer.x, cfg.timer.y),
            OverlayPosSlot::ChaseTimer => self.chase_timer != (cfg.chase_timer.x, cfg.chase_timer.y),
            OverlayPosSlot::HexTracker => self.hex != (cfg.hex_x, cfg.hex_y),
            OverlayPosSlot::Ds => {
                self.ds != (cfg.ds.x, cfg.ds.y) || self.ds_position_mode != cfg.ds_position_mode
            }
            OverlayPosSlot::TeammatePerks => {
                self.teammate_perks != (cfg.teammate_perks.x, cfg.teammate_perks.y)
                    || self.tp_position_mode != cfg.tp_position_mode
            }
            OverlayPosSlot::Streak => {
                self.streak != (cfg.streak.x, cfg.streak.y)
                    || self.streak_anchor_right != cfg.streak_anchor_right
                    || self.streak_right_margin != cfg.streak_right_margin
            }
            OverlayPosSlot::SwfParty => self.swf_party != (cfg.swf_party.x, cfg.swf_party.y),
            OverlayPosSlot::EventTimers => {
                self.ot_event_timers
                    != (
                        cfg.ot_suite.event_timers.pos.x,
                        cfg.ot_suite.event_timers.pos.y,
                    )
            }
            OverlayPosSlot::SpinWheel => {
                self.ot_spin_wheel != (cfg.ot_suite.spin_wheel.pos.x, cfg.ot_suite.spin_wheel.pos.y)
            }
            OverlayPosSlot::WinLoss => {
                self.ot_win_loss != (cfg.ot_suite.win_loss.pos.x, cfg.ot_suite.win_loss.pos.y)
            }
            OverlayPosSlot::Scoreboard => {
                self.ot_scoreboard
                    != (cfg.ot_suite.scoreboard.pos.x, cfg.ot_suite.scoreboard.pos.y)
            }
            OverlayPosSlot::Scrims => {
                self.ot_scrims != (cfg.ot_suite.scrims.pos.x, cfg.ot_suite.scrims.pos.y)
            }
            OverlayPosSlot::Tournament => {
                self.ot_tournament
                    != (cfg.ot_suite.tournament.pos.x, cfg.ot_suite.tournament.pos.y)
            }
            OverlayPosSlot::Broadcast => {
                self.ot_broadcast != (cfg.ot_suite.broadcast.pos.x, cfg.ot_suite.broadcast.pos.y)
            }
            OverlayPosSlot::EventCountdown => {
                self.ot_countdown != (cfg.ot_suite.countdown.pos.x, cfg.ot_suite.countdown.pos.y)
            }
            OverlayPosSlot::Ladder => {
                self.ot_ladder != (cfg.ot_suite.ladder.pos.x, cfg.ot_suite.ladder.pos.y)
            }
        }
    }
}

/// Pre-drag state of a single movable overlay slot (used for per-widget Ctrl+Z undo so
/// undoing a drag NEVER overwrites unrelated widgets or reverses off-screen recovery on others).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SingleOverlayPosState {
    pub slot: OverlayPosSlot,
    pub xy: (i32, i32),
    pub map_corner_preset: i32,
    pub ds_position_mode: i32,
    pub tp_position_mode: i32,
    pub streak_anchor_right: bool,
    pub streak_right_margin: i32,
}

/// Movable overlay windows whose screen coordinates can be customized via drag or reset to defaults.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OverlayPosSlot {
    Map,
    Timer,
    ChaseTimer,
    HexTracker,
    Ds,
    TeammatePerks,
    Streak,
    SwfParty,
    EventTimers,
    SpinWheel,
    WinLoss,
    Scoreboard,
    Scrims,
    Tournament,
    Broadcast,
    EventCountdown,
    Ladder,
}

impl OverlayPosSlot {
    /// Core 8 overlays universal across all UI themes.
    pub const ALL: [Self; 8] = [
        Self::Map,
        Self::Timer,
        Self::ChaseTimer,
        Self::HexTracker,
        Self::Ds,
        Self::TeammatePerks,
        Self::Streak,
        Self::SwfParty,
    ];

    /// Complete 17-slot list shown under `UiTheme::OverlayTools`.
    pub const ALL_WITH_OT: [Self; 17] = [
        Self::Map,
        Self::Timer,
        Self::ChaseTimer,
        Self::HexTracker,
        Self::Ds,
        Self::TeammatePerks,
        Self::Streak,
        Self::SwfParty,
        Self::EventTimers,
        Self::SpinWheel,
        Self::WinLoss,
        Self::Scoreboard,
        Self::Scrims,
        Self::Tournament,
        Self::Broadcast,
        Self::EventCountdown,
        Self::Ladder,
    ];

    #[inline]
    pub const fn slots_for_theme(theme: UiTheme) -> &'static [Self] {
        if matches!(theme, UiTheme::OverlayTools) {
            &Self::ALL_WITH_OT
        } else {
            &Self::ALL
        }
    }

    pub const fn from_overlay_id(id: crate::overlay::OverlayId) -> Option<Self> {
        use crate::overlay::OverlayId;
        match id {
            OverlayId::Map => Some(Self::Map),
            OverlayId::Timer => Some(Self::Timer),
            OverlayId::ChaseTimer => Some(Self::ChaseTimer),
            OverlayId::HexTracker => Some(Self::HexTracker),
            OverlayId::Ds => Some(Self::Ds),
            OverlayId::TeammatePerks => Some(Self::TeammatePerks),
            OverlayId::Streak => Some(Self::Streak),
            OverlayId::SwfParty => Some(Self::SwfParty),
            OverlayId::EventTimers => Some(Self::EventTimers),
            OverlayId::SpinWheel => Some(Self::SpinWheel),
            OverlayId::WinLoss => Some(Self::WinLoss),
            OverlayId::Scoreboard => Some(Self::Scoreboard),
            OverlayId::Scrims => Some(Self::Scrims),
            OverlayId::Tournament => Some(Self::Tournament),
            OverlayId::Broadcast => Some(Self::Broadcast),
            OverlayId::EventCountdown => Some(Self::EventCountdown),
            OverlayId::Ladder => Some(Self::Ladder),
            OverlayId::Crosshair | OverlayId::BloodwebPreview | OverlayId::DiagTest => None,
        }
    }

    pub fn label(self, lang: UiLang) -> &'static str {
        match self {
            Self::Map => lang.t("Карта и коллауты", "Map & Callouts"),
            Self::Timer => lang.t("1v1 Таймер", "1v1 Timer"),
            Self::ChaseTimer => lang.t("Pablo таймер", "Pablo Timer"),
            Self::HexTracker => lang.t("Список порч (Hex)", "Hex Tracker"),
            Self::Ds => "Decisive Strike",
            Self::TeammatePerks => lang.t("Перки тиммейтов", "Teammate Perks"),
            Self::Streak => lang.t("Винстрик", "Winstreak"),
            Self::SwfParty => lang.t("SWF Пати", "SWF Party"),
            Self::EventTimers => lang.t("Таймеры событий", "Event Timers"),
            Self::SpinWheel => lang.t("Колесо персонажей", "Spin Wheel"),
            Self::WinLoss => lang.t("Счётчик Win/Loss", "Win/Loss Counter"),
            Self::Scoreboard => lang.t("Табло матча", "Scoreboard"),
            Self::Scrims => lang.t("Скримы (Scrims)", "Scrims"),
            Self::Tournament => lang.t("Турнир", "Tournament"),
            Self::Broadcast => lang.t("Трансляция матча", "Broadcast Match"),
            Self::EventCountdown => lang.t("Обратный отсчёт", "Event Countdown"),
            Self::Ladder => lang.t("Ладдер (DBDLeague)", "DBDLeague Ladder"),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct Config {
    // General
    pub only_when_dbd_active: bool,
    pub edit_mode: bool,
    pub exclude_from_capture: bool,
    pub obs_capture_mode: ObsCaptureMode,
    pub hud_scale_pct: i32, // 70..100 (90 or 100 recommended)
    pub ui_scale_pct: i32,  // 90 or 100
    // Global game resolution / viewport geometry (not swapped by mode profiles)
    pub game_viewport_mode: GameViewportMode,
    pub game_render_width: i32,
    pub game_render_height: i32,
    pub game_crop_x: i32,
    pub game_crop_y: i32,
    pub game_crop_w: i32,
    pub game_crop_h: i32,
    pub game_custom_stretch: bool,
    pub accent_index: usize,
    pub use_square_font: bool,
    pub ui_theme: UiTheme,
    pub ui_lang: UiLang,
    pub app_ui_scale: AppUiScale,
    pub show_recommendations: bool,
    pub optical_streak: bool,
    pub optical_blur_pct: i32,         // 0..100 (default 78)
    pub optical_ior_x100: i32,         // 100..200 (default 152 => 1.52)
    pub optical_bevel_px: i32,         // 4..36 (default 16)
    pub optical_specular_pct: i32,     // 0..150 (default 72)
    pub optical_dispersion_x1000: i32, // 0..30 (default 4 => 0.004)
    pub optical_clarity_pct: i32,      // 0..100 (default 78)

    // Overlays
    pub map: OverlayPos,
    pub timer: OverlayPos,
    pub chase_timer: OverlayPos,
    pub ds: OverlayPos,
    pub teammate_perks: OverlayPos,
    pub streak: OverlayPos,
    pub crosshair: OverlayPos,
    pub swf_party: OverlayPos,

    // Map Callouts
    pub map_auto_detect: bool,
    pub map_detect_on_tab: bool,
    pub map_auto_hide_endgame: bool,
    pub map_hidden: bool,              // Temporarily hide map without disabling auto-detect!
    #[serde(default)]
    pub map_auto_hidden: bool,         // True when map_hidden came from endgame auto-hide (survives restarts)
    pub map_auto_show_on_detect: bool, // Unhide map automatically when a new match map is detected
    pub map_autodetect_creators: Vec<String>, // Empty = all creators; non-empty = only these authors
    pub map_ocr_lang_mode: i32,        // 0 = All (RU+EN+...), 1 = RU+EN, 2 = EN only, 3 = RU only
    pub map_creator: String,
    pub map_last_key: String,
    pub map_show_title: bool,
    pub map_transparent_style: bool,
    pub map_custom_dir: String,
    pub map_rotation: i32,      // 0, 90, 180, 270
    pub map_corner_preset: i32, // 0=Custom, 1=TL, 2=TR, 3=BL, 4=BR

    // 1v1 Timer
    pub player1: String,
    pub player2: String,
    pub timer_style: i32, // 0 = Modern Dark Flat, 1 = Classic Digital Banner
    pub ot_timer_theme: i32, // 0=Default, 1=Minimal Glass, 2=Circular, 3=Nostalgia, 4=Arcade, 5=Nano Strip, 6=Slate Stack
    pub timer_name_bg: i32,  // 0=Default, 1=Dark, 2=White
    pub timer_sub60_compact: bool, // Format <60s as SS.CC (e.g. 45.12)
    pub timer_show_history: bool,  // Optional on-overlay round history strip
    pub timer_show_ms: bool,
    pub timer_auto_mode: bool, // Auto-arm on match, auto-start on Ctrl/LMB, auto-stop on down
    pub auto_score_enabled: bool,
    pub auto_score_threshold_sec: i32,

    // Decisive Strike (60s)
    pub ds_auto_detect: bool,
    pub ds_always_show_slots: bool,
    pub ds_style: i32, // 0 = Perk Diamond + Radial Sweep, 1 = Horizontal Capsules
    pub ds_duration_sec: i32,
    pub ds_position_mode: i32, // 0 = Left of portraits, 1 = Right of nicknames, 2 = Free drag

    // Teammate Perks Overlay (from AutoBloodWeb v1.1.0)
    pub tp_enabled: bool,
    pub tp_size_mode: i32,     // 0 = Medium, 1 = Large, 2 = XL
    pub tp_layout_mode: i32,   // 0 = Horizontal 4-in-a-row (readable), 1 = 2x2 DBD diamond cluster
    pub tp_position_mode: i32, // 0 = Left of portrait, 1 = Right of nickname

    // Auto Bloodweb (from AutoBloodWeb v1.1.0)
    pub bw_role: String,        // "killer" | "survivor"
    pub bw_character: String,   // e.g. "trapper", "dwight", etc.
    pub bw_priority_mode: i32,  // 0 = Strict priority list, 1 = Priority + cheap fill, 2 = Cheap prestige
    pub bw_use_center_node: bool,
    pub bw_auto_prestige: bool,
    pub bw_stop_after_levels: i32, // 0 = unlimited
    pub bw_hold_ms: u64,           // 200..800ms
    pub bw_prefer_any_perk: bool,
    pub bw_prefer_events: bool,
    pub bw_preview_enabled: bool,
    pub bw_priorities_by_char: HashMap<String, Vec<String>>, // char_key -> ordered icon_ids
    pub bw_rarity_order: Vec<String>, // fallback order when no icon priority left

    // Winstreak
    pub streak_title: String,
    pub streak_solo_heading: String,
    pub streak_character: String,
    pub other_role_streak: Option<StoredStreak>,
    pub streak_portrait_path: String,
    pub streak_portrait_set: StreakPortraitSet,
    pub streak_current: i32,
    pub streak_best: i32,
    pub streak_world_record: i32,
    pub session_wins: i32,
    pub session_losses: i32,
    pub streak_theme: i32, // 0 = Flat Dark, 1 = Neon Border, 2 = Classic, 3 = Solo Q
    pub ot_streak_theme: i32, // 0=Steaxs Chevron, 1=Classic, 2=Badges, 3=Editorial Minimal, 4=Nano Glass, 5=Split Monolith, 6=Simple Text
    pub streak_mode: StreakMode,
    pub streak_cycle_mode: StreakCycleMode,
    pub streak_by_character: HashMap<String, CharacterStreakRecord>,
    pub copycat_streak: CharacterStreakRecord,
    pub all_killers_completed: Vec<String>,
    pub all_killers_best: i32,
    pub all_killers_runs: i32,
    pub streak_compact: bool, // Compact 1-line mode under Quiet Graphite
    pub streak_anchor_right: bool,
    pub streak_right_margin: i32,

    // Crosshair
    pub cross_style: i32, // 0=Cross, 1=Dot, 2=Circle, 3=Chevron, 4=T-Cross, 5=Tactical
    pub cross_color: [u8; 4], // RGBA
    pub cross_size: i32,
    pub cross_thickness: i32,
    pub cross_gap: i32,
    pub cross_center_dot: bool,
    pub cross_outline: bool,
    pub cross_hold_mode: bool, // false=Toggle, true=Hold hotkey to show crosshair

    #[serde(alias = "memes_chase_auto_timer")]
    pub pablo_auto_timer: bool,
    pub pablo_dim_idle: bool,
    pub pablo_hex_tracker: bool,
    pub hex_font_style: HexFontStyle,
    pub hex_x: i32,
    pub hex_y: i32,
    pub diag_log_enabled: bool,

    // SWF Party Sync (Direct TCP over Radmin/LAN + RFC 6455 Relay WebSocket)
    pub swf_nick: String,
    pub swf_relay_url: String,
    pub swf_direct_port: u16,
    pub swf_last_invite: String,
    pub swf_sync_map: bool,
    pub swf_sync_hex: bool,
    pub swf_sync_perks: bool,
    pub swf_sync_chase: bool,
    pub swf_economy_mode: bool,
    pub swf_party_only_in_chase: bool,

    // Startup update prompt suppression (skips prompt only for this exact version; newer releases reappear)
    pub dismissed_update_version: String,

    // First-run onboarding tutorial prompt state (persists permanently across restarts & updates)
    pub tutorial_prompt_seen: bool,

    // Remembers the last active UI tab across app restarts (empty = default Bloodweb tab)
    pub last_tab: String,

    // One-click mode profiles (auto-saves per-mode overlay states & positions)
    pub active_profile: Option<ModeProfileId>,
    pub mode_profiles: HashMap<ModeProfileId, ModeProfileSnapshot>,

    // OverlayTools v2.0 Wave 2 exclusive overlays (Event Timers, Spin Wheels, Competitive & Broadcast)
    pub ot_suite: crate::overlay_tools::OverlayToolsSuiteConfig,

    pub hotkeys: HashMap<String, String>,
    /// Runtime-only safeguard: set when `settings.json` (and `.bak`) failed to read due to a
    /// transient I/O lock (NOT JSON corruption), inhibiting automatic saves so defaults NEVER
    /// overwrite the user's real file once the lock clears.
    #[serde(skip)]
    pub save_inhibited_read_error: bool,
}

impl Default for Config {
    fn default() -> Self {
        let mut c = Self {
            only_when_dbd_active: false,
            edit_mode: false,
            exclude_from_capture: false,
            obs_capture_mode: ObsCaptureMode::Standard,
            hud_scale_pct: 100,
            ui_scale_pct: 100,
            game_viewport_mode: GameViewportMode::Auto,
            game_render_width: 1440,
            game_render_height: 1080,
            game_crop_x: 0,
            game_crop_y: 0,
            game_crop_w: 0,
            game_crop_h: 0,
            game_custom_stretch: false,
            accent_index: 0,
            use_square_font: false,
            ui_theme: UiTheme::Graphite,
            ui_lang: UiLang::Ru,
            app_ui_scale: AppUiScale::Auto,
            show_recommendations: true,
            optical_streak: false,
            optical_blur_pct: 78,
            optical_ior_x100: 154,
            optical_bevel_px: 18,
            optical_specular_pct: 76,
            optical_dispersion_x1000: 6,
            optical_clarity_pct: 74,

            map: OverlayPos { x: 0, y: 0, scale: 100, opacity: 92, enabled: false },
            timer: OverlayPos { x: -1, y: -1, scale: 100, opacity: 96, enabled: true },
            chase_timer: OverlayPos { x: -1, y: -1, scale: 100, opacity: 96, enabled: false },
            ds: OverlayPos { x: -1, y: -1, scale: 100, opacity: 96, enabled: true },
            teammate_perks: OverlayPos { x: -1, y: -1, scale: 100, opacity: 96, enabled: false },
            streak: OverlayPos { x: -1, y: -1, scale: 100, opacity: 96, enabled: false },
            crosshair: OverlayPos { x: -1, y: -1, scale: 100, opacity: 90, enabled: false },
            swf_party: OverlayPos { x: -1, y: -1, scale: 100, opacity: 95, enabled: true },

            map_auto_detect: true,
            map_detect_on_tab: true,
            map_auto_hide_endgame: true,
            map_hidden: false,
            map_auto_hidden: false,
            map_auto_show_on_detect: true,
            map_autodetect_creators: Vec::new(),
            map_ocr_lang_mode: 0,
            map_creator: "Hens333".to_string(),
            map_last_key: String::new(),
            map_show_title: true,
            map_transparent_style: false,
            map_custom_dir: String::new(),
            map_rotation: 0,
            map_corner_preset: 1,

            player1: "PLAYER 1".to_string(),
            player2: "PLAYER 2".to_string(),
            timer_style: 0,
            ot_timer_theme: 0,
            timer_name_bg: 0,
            timer_sub60_compact: true,
            timer_show_history: false,
            timer_show_ms: true,
            timer_auto_mode: true,
            auto_score_enabled: true,
            auto_score_threshold_sec: 25,

            ds_auto_detect: true,
            ds_always_show_slots: false,
            ds_style: 0,
            ds_duration_sec: 60,
            ds_position_mode: 0,

            tp_enabled: false,
            tp_size_mode: 1,
            tp_layout_mode: 0,
            tp_position_mode: 1,

            bw_role: "killer".to_string(),
            bw_character: "blight".to_string(),
            bw_priority_mode: 0,
            bw_use_center_node: true,
            bw_auto_prestige: true,
            bw_stop_after_levels: 0,
            bw_hold_ms: 420,
            bw_prefer_any_perk: false,
            bw_prefer_events: false,
            bw_preview_enabled: false,
            bw_priorities_by_char: HashMap::new(),
            bw_rarity_order: vec![
                "event".into(),
                "pink".into(),
                "purple".into(),
                "perk".into(),
                "green".into(),
                "yellow".into(),
                "brown".into(),
            ],

            streak_title: "4K STREAK".to_string(),
            streak_solo_heading: "KILLER STREAK".into(),
            streak_character: "The Blight (Мор)".to_string(),
            other_role_streak: None,
            streak_portrait_path: String::new(),
            streak_portrait_set: StreakPortraitSet::Classic,
            streak_current: 0,
            streak_best: 0,
            streak_world_record: 0,
            session_wins: 0,
            session_losses: 0,
            streak_theme: 2,
            ot_streak_theme: 0,
            streak_mode: StreakMode::Standard,
            streak_cycle_mode: StreakCycleMode::Off,
            streak_by_character: HashMap::new(),
            copycat_streak: CharacterStreakRecord {
                current: 0,
                best: 0,
                world_record: streak::COPYCAT_WORLD_RECORD,
            },
            all_killers_completed: Vec::new(),
            all_killers_best: 0,
            all_killers_runs: 1,
            streak_compact: false,
            streak_anchor_right: true,
            streak_right_margin: 16,

            cross_style: 0,
            cross_color: [0, 255, 102, 255],
            cross_size: 12,
            cross_thickness: 2,
            cross_gap: 3,
            cross_center_dot: true,
            cross_outline: true,
            cross_hold_mode: false,

            pablo_auto_timer: true,
            pablo_dim_idle: true,
            pablo_hex_tracker: false,
            hex_font_style: HexFontStyle::default(),
            hex_x: -1,
            hex_y: -1,
            diag_log_enabled: false,

            swf_nick: crate::swf::default_swf_nick(),
            swf_relay_url: String::new(),
            swf_direct_port: crate::swf::SWF_DEFAULT_PORT,
            swf_last_invite: String::new(),
            swf_sync_map: true,
            swf_sync_hex: true,
            swf_sync_perks: true,
            swf_sync_chase: true,
            swf_economy_mode: false,
            swf_party_only_in_chase: true,

            dismissed_update_version: String::new(),
            tutorial_prompt_seen: false,
            last_tab: String::new(),

            active_profile: None,
            mode_profiles: HashMap::new(),

            ot_suite: crate::overlay_tools::OverlayToolsSuiteConfig::default(),

            hotkeys: default_hotkeys(),
            save_inhibited_read_error: false,
        };
        c.fix();
        c
    }
}

pub const HOTKEY_LIST: &[(&str, &str, &str)] = &[
    ("edit", "Позиции оверлеев (вкл / выкл)", "Ctrl+Shift+E"),
    ("profile_next", "Профили: Следующий режим", "Ctrl+Shift+P"),
    ("bw_start_pause", "Auto Bloodweb: Старт / Пауза", "F8"),
    ("bw_stop", "Auto Bloodweb: Экстренный СТОП", "F9"),
    ("bw_preview", "Auto Bloodweb: Подсветка сканера (Debug Preview)", "Ctrl+F10"),
    ("map_toggle", "Карта: Показать / скрыть оверлей", "Ctrl+H"),
    ("map_rotate", "Карта: Повернуть на 90°", "Ctrl+R"),
    ("map_detect_now", "Карта: Считать название с экрана (OCR)", "Ctrl+F8"),
    ("map_next_creator", "Карта: Переключить автора схем", "Ctrl+F1"),
    ("ds_toggle", "Decisive Strike (60с): Показать / скрыть", "Ctrl+F6"),
    ("ds_test", "Decisive Strike (60с): Демо-тест / Сброс", "Alt+F6"),
    ("tp_toggle", "Teammate Perks: Показать / скрыть", "Ctrl+F9"),
    ("t_toggle", "1v1 Таймер: Показать / скрыть", "F6"),
    ("t_main", "1v1 Таймер: Старт / Стоп чейза", "F5"),
    ("t_pause", "1v1 Таймер: Пауза / Продолжить", "Ctrl+F5"),
    ("t_reset_round", "1v1 Таймер: Сбросить раунд (Arm)", "F2"),
    ("t_undo", "1v1 Таймер: Отменить раунд (Undo)", "F3"),
    ("t_swap", "1v1 Таймер: Поменять игроков (Swap)", "F4"),
    ("t_reset_match", "1v1 Таймер: Сбросить матч", "F11"),
    ("s_toggle", "Винстрик: Показать / скрыть", "Ctrl+F7"),
    ("s_win", "Винстрик: Победа (+1)", "Ctrl+Alt+Up"),
    ("s_loss", "Винстрик: Поражение (сброс)", "Ctrl+Alt+Down"),
    ("s_undo", "Винстрик: Отменить (-1)", "Ctrl+Alt+Left"),
    ("s_screenshot", "Винстрик: Скриншот итогов матча", "Ctrl+Alt+S"),
    ("c_toggle", "Прицел: Показать / скрыть", "F10"),
];

pub fn default_hotkeys() -> HashMap<String, String> {
    HOTKEY_LIST
        .iter()
        .map(|(k, _, v)| (k.to_string(), v.to_string()))
        .collect()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ConfigLoadHealth {
    FreshDefaults,
    Ok,
    RecoveredPartial,
    RecoveredFromBackup,
    DefaultsFallback,
    /// Reading `settings.json` failed due to a transient I/O / sharing error (and backup could not
    /// be loaded). Automatic saves are inhibited so defaults cannot overwrite the real file.
    ReadIoErrorFallback,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ConfigLoadSummary {
    pub health: ConfigLoadHealth,
    pub has_backup: bool,
    pub corrupt_preserved: bool,
}

static LAST_CONFIG_LOAD: std::sync::Mutex<ConfigLoadSummary> =
    std::sync::Mutex::new(ConfigLoadSummary {
        health: ConfigLoadHealth::Ok,
        has_backup: false,
        corrupt_preserved: false,
    });

pub fn last_config_load_summary() -> ConfigLoadSummary {
    LAST_CONFIG_LOAD
        .lock()
        .map(|g| *g)
        .unwrap_or(ConfigLoadSummary {
            health: ConfigLoadHealth::Ok,
            has_backup: false,
            corrupt_preserved: false,
        })
}

impl Config {
    fn sidecar_path(path: &Path, suffix: &str) -> PathBuf {
        let mut os = path.as_os_str().to_os_string();
        os.push(suffix);
        PathBuf::from(os)
    }

    pub fn app_dir() -> PathBuf {
        #[cfg(test)]
        {
            if let Some(explicit) = std::env::var_os("DBD_OVERLAY_TEST_APPDATA")
                .map(PathBuf::from)
                .filter(|p| !p.as_os_str().is_empty() && p.is_absolute())
            {
                return explicit.join("DBDOverlaySuite");
            }
            if let Some(appdata) = std::env::var_os("APPDATA")
                .map(PathBuf::from)
                .filter(|p| !p.as_os_str().is_empty() && p.is_absolute())
            {
                let tmp = std::env::temp_dir();
                if appdata.starts_with(&tmp) {
                    return appdata.join("DBDOverlaySuite");
                }
            }
            static TEST_DIR: std::sync::OnceLock<tempfile::TempDir> = std::sync::OnceLock::new();
            let dir = TEST_DIR.get_or_init(|| {
                tempfile::Builder::new()
                    .prefix("dbd-overlay-test-appdata-")
                    .tempdir()
                    .expect("create isolated test app_dir")
            });
            return dir.path().join("DBDOverlaySuite");
        }
        #[cfg(not(test))]
        {
            let base = std::env::var_os("APPDATA")
                .map(PathBuf::from)
                .filter(|p| !p.as_os_str().is_empty() && p.is_absolute())
                .or_else(|| {
                    std::env::var_os("USERPROFILE")
                        .map(|p| PathBuf::from(p).join("AppData").join("Roaming"))
                        .filter(|p| p.is_absolute())
                })
                .or_else(|| {
                    std::env::current_exe()
                        .ok()
                        .and_then(|p| p.parent().map(Path::to_path_buf))
                })
                .unwrap_or_else(|| PathBuf::from("."));
            base.join("DBDOverlaySuite")
        }
    }

    pub fn file_path() -> PathBuf {
        Self::app_dir().join("settings.json")
    }

    /// Parses JSON text resiliently: strips UTF-8 BOM, migrates newly-promoted per-profile keys
    /// from top-level fields, ignores unknown `mode_profiles` enum keys (forward/rollback safety),
    /// and falls back to field-by-field merge over `Config::default()` if a single field has a bad type.
    fn parse_resilient(raw: &str) -> Result<Config, String> {
        Self::parse_resilient_tracked(raw).map(|(cfg, _)| cfg)
    }

    fn parse_resilient_tracked(raw: &str) -> Result<(Config, bool), String> {
        let text = raw.trim_start_matches('\u{FEFF}');
        let mut val: serde_json::Value = serde_json::from_str(text).map_err(|e| e.to_string())?;
        if let Some(obj) = val.as_object_mut() {
            // Normalize legacy serde aliases before fallback recovery so field-by-field merge preserves them.
            if !obj.contains_key("pablo_auto_timer") {
                if let Some(v) = obj.get("memes_chase_auto_timer").cloned() {
                    obj.insert("pablo_auto_timer".to_string(), v);
                }
            }
            // Existing pre-tutorial settings files (or files with a corrupt non-boolean value)
            // migrate/recover to `true` so existing users are never re-prompted after an update.
            if !obj
                .get("tutorial_prompt_seen")
                .is_some_and(serde_json::Value::is_boolean)
            {
                obj.insert("tutorial_prompt_seen".to_string(), serde_json::json!(true));
            }
            // Match default `streak_solo_heading` to the saved character's role when migrating
            // older settings files that predated Solo Q.
            if !obj.contains_key("streak_solo_heading") {
                if let Some(ch) = obj.get("streak_character").and_then(|v| v.as_str()) {
                    if StreakRole::for_character(ch) == StreakRole::Survivor {
                        obj.insert(
                            "streak_solo_heading".to_string(),
                            serde_json::json!("SURVIVOR STREAK"),
                        );
                    }
                }
            }
            // Sanitize unknown or removed `active_profile` enum string (e.g. legacy "stream" or rollback).
            if let Some(ap) = obj.get("active_profile").and_then(|v| v.as_str()) {
                if !matches!(ap, "public_survivor" | "public_killer" | "one_v_one") {
                    obj.remove("active_profile");
                }
            }
            let active_key = obj
                .get("active_profile")
                .and_then(|v| v.as_str())
                .map(str::to_string);
            // Collect top-level values for fields newly promoted into ModeProfileSnapshot so
            // existing users keep their settings seamlessly across upgrades!
            const PROMOTED_KEYS: &[&str] = &[
                "map_auto_show_on_detect",
                "map_show_title",
                "ds_auto_detect",
                "ds_always_show_slots",
                "ds_style",
                "tp_layout_mode",
                "tp_size_mode",
                "timer_style",
                "streak_theme",
                "streak_compact",
                "pablo_dim_idle",
            ];
            let promoted: Vec<(&str, serde_json::Value)> = PROMOTED_KEYS
                .iter()
                .filter_map(|&k| obj.get(k).cloned().map(|v| (k, v)))
                .collect();
            let top_map_hidden = obj.get("map_hidden").cloned();
            let top_map_auto_hidden = obj.get("map_auto_hidden").cloned();

            if let Some(profiles) = obj.get_mut("mode_profiles").and_then(|v| v.as_object_mut()) {
                // Drop unknown/removed ModeProfileId keys (e.g. legacy "stream" or rollback) instead of failing load!
                profiles.retain(|k, _| {
                    matches!(k.as_str(), "public_survivor" | "public_killer" | "one_v_one")
                });
                for (pkey, pval) in profiles.iter_mut() {
                    if let Some(pobj) = pval.as_object_mut() {
                        for (k, v) in &promoted {
                            pobj.entry((*k).to_string()).or_insert_with(|| v.clone());
                        }
                        let is_active = active_key.as_deref() == Some(pkey.as_str());
                        if is_active {
                            if let Some(v) = &top_map_hidden {
                                pobj.entry("map_hidden".to_string()).or_insert_with(|| v.clone());
                            }
                            if let Some(v) = &top_map_auto_hidden {
                                pobj.entry("map_auto_hidden".to_string()).or_insert_with(|| v.clone());
                            }
                        }
                    }
                }
            }

            if let Ok(parsed) = serde_json::from_value::<Config>(serde_json::Value::Object(obj.clone())) {
                return Ok((parsed, false));
            }

            // Field-by-field recovery: keep every valid key from the user's JSON and only drop broken keys!
            let mut merged = serde_json::to_value(Config::default()).map_err(|e| e.to_string())?;
            if let Some(base) = merged.as_object_mut() {
                // `parse_resilient` only runs on an already-existing settings file, so fallback must
                // default `tutorial_prompt_seen` to `true` unless an explicit boolean `false` is merged below.
                base.insert("tutorial_prompt_seen".to_string(), serde_json::json!(true));
                for (k, v) in obj.iter() {
                    if !base.contains_key(k) {
                        continue;
                    }
                    let prev = base.insert(k.clone(), v.clone());
                    if serde_json::from_value::<Config>(serde_json::Value::Object(base.clone())).is_err() {
                        if k == "mode_profiles" {
                            // Recover valid profile snapshots individually so 1 bad field never wipes all profiles!
                            let mut recovered = serde_json::Map::new();
                            if let Some(pmap) = v.as_object() {
                                for (pk, pv) in pmap {
                                    if serde_json::from_value::<ModeProfileSnapshot>(pv.clone()).is_ok() {
                                        recovered.insert(pk.clone(), pv.clone());
                                    } else if let Some(pobj) = pv.as_object() {
                                        if let Ok(mut def_snap) = serde_json::to_value(ModeProfileSnapshot::from_config(&Config::default())) {
                                            if let Some(dbase) = def_snap.as_object_mut() {
                                                for (fk, fv) in pobj {
                                                    if !dbase.contains_key(fk) {
                                                        continue;
                                                    }
                                                    let fprev = dbase.insert(fk.clone(), fv.clone());
                                                    if serde_json::from_value::<ModeProfileSnapshot>(serde_json::Value::Object(dbase.clone())).is_err() {
                                                        if let Some(fold) = fprev {
                                                            dbase.insert(fk.clone(), fold);
                                                        }
                                                    }
                                                }
                                                recovered.insert(pk.clone(), def_snap);
                                            }
                                        }
                                    }
                                }
                            }
                            base.insert(k.clone(), serde_json::Value::Object(recovered));
                        } else if let Some(old) = prev {
                            base.insert(k.clone(), old);
                        }
                    }
                }
            }
            return serde_json::from_value::<Config>(merged)
                .map(|cfg| (cfg, true))
                .map_err(|e| e.to_string());
        }
        serde_json::from_value::<Config>(val)
            .map(|cfg| (cfg, false))
            .map_err(|e| e.to_string())
    }

    fn read_with_retry(path: &Path) -> std::io::Result<String> {
        let mut last_err = None;
        for attempt in 0..6 {
            match fs::read_to_string(path) {
                Ok(s) => return Ok(s),
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Err(e),
                Err(e) => {
                    last_err = Some(e);
                    std::thread::sleep(Duration::from_millis(40 * (attempt + 1)));
                }
            }
        }
        Err(last_err.unwrap())
    }

    pub fn load() -> Self {
        let path = Self::file_path();
        let local = dbd_ini::effective_dbd_local_appdata();
        let (cfg, summary) = Self::load_from_with_dbd_local_tracked(&path, local.as_deref());
        if let Ok(mut guard) = LAST_CONFIG_LOAD.lock() {
            *guard = summary;
        }
        cfg
    }

    /// Attempts to re-read `settings.json` from disk (used by Diagnostics "Reload Settings" when
    /// a transient I/O lock blocked initial load). Updates `LAST_CONFIG_LOAD` on completion.
    pub fn reload_from_disk() -> (Self, ConfigLoadSummary) {
        let path = Self::file_path();
        let local = dbd_ini::effective_dbd_local_appdata();
        let (cfg, summary) = Self::load_from_with_dbd_local_tracked(&path, local.as_deref());
        if let Ok(mut guard) = LAST_CONFIG_LOAD.lock() {
            *guard = summary;
        }
        (cfg, summary)
    }

    #[cfg(test)]
    pub fn load_from(path: &Path) -> Self {
        let local = dbd_ini::effective_dbd_local_appdata();
        Self::load_from_with_dbd_local(path, local.as_deref())
    }

    #[cfg(test)]
    pub(crate) fn load_from_with_dbd_local(path: &Path, dbd_local_appdata: Option<&Path>) -> Self {
        Self::load_from_with_dbd_local_tracked(path, dbd_local_appdata).0
    }

    pub(crate) fn load_from_with_dbd_local_tracked(
        path: &Path,
        dbd_local_appdata: Option<&Path>,
    ) -> (Self, ConfigLoadSummary) {
        let bak_path = Self::sidecar_path(path, ".bak");
        let has_backup = bak_path.is_file();
        let try_backup = |reason: &str, io_failure: bool| -> (Config, ConfigLoadHealth) {
            crate::log_step(&format!("CONFIG LOAD RECOVERY ({reason}): trying backup {:?}", bak_path));
            if let Ok(bak_s) = Self::read_with_retry(&bak_path) {
                if let Ok((mut parsed, _)) = Self::parse_resilient_tracked(&bak_s) {
                    if io_failure {
                        parsed.save_inhibited_read_error = true;
                        crate::log_step("CONFIG LOAD RECOVERY: loaded backup read-only while primary settings.json had I/O error");
                        return (parsed, ConfigLoadHealth::ReadIoErrorFallback);
                    }
                    crate::log_step("CONFIG LOAD RECOVERY: restored cleanly from settings.json.bak");
                    return (parsed, ConfigLoadHealth::RecoveredFromBackup);
                }
            }
            crate::log_step("CONFIG LOAD RECOVERY: backup unavailable, falling back to defaults");
            let mut fallback = Config::default();
            fallback.tutorial_prompt_seen = true;
            if io_failure {
                fallback.save_inhibited_read_error = true;
                (fallback, ConfigLoadHealth::ReadIoErrorFallback)
            } else {
                (fallback, ConfigLoadHealth::DefaultsFallback)
            }
        };

        let mut corrupt_preserved = false;
        let (mut cfg, health) = match Self::read_with_retry(path) {
            Ok(s) => match Self::parse_resilient_tracked(&s) {
                Ok((parsed, partial)) => (
                    parsed,
                    if partial {
                        ConfigLoadHealth::RecoveredPartial
                    } else {
                        ConfigLoadHealth::Ok
                    },
                ),
                Err(err) => {
                    // Preserve broken file separately — NEVER overwrite last-known-good settings.json.bak!
                    let corrupt = Self::sidecar_path(path, ".corrupt");
                    corrupt_preserved = fs::copy(path, &corrupt).is_ok();
                    try_backup(&format!("parse error: {err}"), false)
                }
            },
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                if bak_path.exists() {
                    try_backup("main settings.json missing", false)
                } else {
                    let mut fresh = Config::default();
                    if let Some(local) = dbd_local_appdata {
                        if let Ok(dbd) = dbd_ini::read_dbd_ini_in(local) {
                            if dbd.apply_to_config(&mut fresh) {
                                crate::log_step(&format!(
                                    "FIRST-RUN DBD INI AUTO-CALIBRATION: {}",
                                    dbd.summary(UiLang::En)
                                ));
                            }
                        }
                    }
                    (fresh, ConfigLoadHealth::FreshDefaults)
                }
            }
            Err(e) => try_backup(&format!("io error: {e}"), true),
        };
        cfg.edit_mode = false;
        cfg.fix();
        (
            cfg,
            ConfigLoadSummary {
                health,
                has_backup,
                corrupt_preserved,
            },
        )
    }

    pub fn save(&self) -> Result<(), String> {
        self.save_to(&Self::file_path())
    }

    pub fn save_to(&self, path: &Path) -> Result<(), String> {
        if self.save_inhibited_read_error {
            return Err(
                "Сохранение приостановлено: исходный settings.json временно недоступен для чтения (защита от перезаписи настроек)"
                    .to_owned(),
            );
        }
        let mut to_save = self.clone();
        to_save.sync_active_profile_snapshot();
        let bytes = serde_json::to_vec_pretty(&to_save).map_err(|e| e.to_string())?;
        let dir = path.parent().unwrap_or_else(|| Path::new("."));
        fs::create_dir_all(dir).map_err(|e| e.to_string())?;

        // Rotate valid previous settings.json to settings.json.bak before replacing
        // (strictly require a valid Config object so corrupt/scalar/array files NEVER overwrite a good backup!).
        if let Ok(prev) = fs::read_to_string(path) {
            if prev.as_bytes() == bytes.as_slice() {
                return Ok(());
            }
            let trimmed = prev.trim_start_matches('\u{FEFF}').trim_start();
            let valid_prev_obj = trimmed.starts_with('{') && Self::parse_resilient(&prev).is_ok();
            if valid_prev_obj {
                let bak = Self::sidecar_path(path, ".bak");
                let bak_same = fs::read(&bak).is_ok_and(|b| b.as_slice() == prev.as_bytes());
                if !bak_same {
                    for attempt in 0..3 {
                        if let Ok(mut btmp) = tempfile::NamedTempFile::new_in(dir) {
                            if btmp.as_file_mut().write_all(prev.as_bytes()).is_ok()
                                && btmp.as_file_mut().flush().is_ok()
                                && btmp.as_file().sync_all().is_ok()
                            {
                                if btmp.persist(&bak).is_ok() {
                                    break;
                                }
                            }
                        }
                        std::thread::sleep(Duration::from_millis(20 * (attempt + 1)));
                    }
                }
            }
        }

        // Write durably to temp file (flush + sync_all) and persist with retry on AV/Defender locks!
        let mut last_err = String::new();
        for attempt in 0..5 {
            let mut tmp = tempfile::NamedTempFile::new_in(dir).map_err(|e| e.to_string())?;
            tmp.as_file_mut().write_all(&bytes).map_err(|e| e.to_string())?;
            tmp.as_file_mut().flush().map_err(|e| e.to_string())?;
            tmp.as_file().sync_all().map_err(|e| e.to_string())?;
            match tmp.persist(path) {
                Ok(_) => return Ok(()),
                Err(e) => {
                    last_err = e.to_string();
                    std::thread::sleep(Duration::from_millis(30 * (attempt + 1)));
                }
            }
        }
        Err(last_err)
    }

    pub fn sync_active_profile_snapshot(&mut self) {
        if let Some(active) = self.active_profile {
            self.mode_profiles.insert(active, ModeProfileSnapshot::from_config(self));
        }
    }

    pub fn switch_mode_profile(&mut self, target: ModeProfileId) {
        // A manual portrait switch can override the active profile. Re-selecting
        // a public profile should restore its role even when the layout is active.
        match target {
            ModeProfileId::PublicSurvivor => self.switch_streak_role(StreakRole::Survivor),
            ModeProfileId::PublicKiller => self.switch_streak_role(StreakRole::Killer),
            ModeProfileId::OneVOne => {}
        }
        if let Some(current) = self.active_profile {
            self.mode_profiles.insert(current, ModeProfileSnapshot::from_config(self));
            if current == target {
                return;
            }
        }
        let snapshot = self
            .mode_profiles
            .entry(target)
            .or_insert_with(|| ModeProfileSnapshot::preset(target))
            .clone();
        snapshot.apply_to(self);
        self.active_profile = Some(target);
        self.fix();
    }

    pub fn reset_mode_profile(&mut self, target: ModeProfileId) {
        let preset = ModeProfileSnapshot::preset(target);
        self.mode_profiles.insert(target, preset.clone());
        if self.active_profile == Some(target) {
            preset.apply_to(self);
            self.fix();
        }
    }

    pub fn next_mode_profile_id(&self) -> ModeProfileId {
        match self.active_profile {
            Some(cur) => cur.next(),
            None => ModeProfileId::PublicSurvivor,
        }
    }

    pub fn fix(&mut self) {
        for (k, _, def) in HOTKEY_LIST {
            self.hotkeys
                .entry(k.to_string())
                .or_insert_with(|| def.to_string());
        }
        self.hud_scale_pct = self.hud_scale_pct.clamp(70, 100);
        self.ui_scale_pct = self.ui_scale_pct.clamp(70, 105);
        self.game_render_width = self.game_render_width.clamp(640, 7680);
        self.game_render_height = self.game_render_height.clamp(480, 4320);
        self.game_crop_x = self.game_crop_x.clamp(0, 7680);
        self.game_crop_y = self.game_crop_y.clamp(0, 4320);
        self.game_crop_w = self.game_crop_w.clamp(0, 7680);
        self.game_crop_h = self.game_crop_h.clamp(0, 4320);
        self.accent_index = self.accent_index.min(crate::onevone::PALETTE.len() - 1);
        self.map_ocr_lang_mode = self.map_ocr_lang_mode.clamp(0, 3);
        self.map_rotation = ((self.map_rotation % 360) + 360) % 360;
        if ![0, 90, 180, 270].contains(&self.map_rotation) {
            self.map_rotation = 0;
        }
        self.map_corner_preset = self.map_corner_preset.clamp(0, 4);
        self.timer_style = self.timer_style.clamp(0, 1);
        self.ot_timer_theme = self.ot_timer_theme.clamp(0, 6);
        self.timer_name_bg = self.timer_name_bg.clamp(0, 2);
        self.auto_score_threshold_sec = self.auto_score_threshold_sec.clamp(0, 180);
        self.ds_style = self.ds_style.clamp(0, 1);
        self.ds_duration_sec = self.ds_duration_sec.clamp(30, 90);
        self.ds_position_mode = self.ds_position_mode.clamp(0, 2);
        self.teammate_perks.enabled = self.tp_enabled;
        self.tp_size_mode = self.tp_size_mode.clamp(0, 2);
        self.tp_layout_mode = self.tp_layout_mode.clamp(0, 1);
        self.tp_position_mode = self.tp_position_mode.clamp(0, 1);
        if self.timer.x == -1 && self.timer.y == 14 { self.timer.y = -1; }
        if self.streak.x == -1 && self.streak.y == 16 { self.streak.y = -1; }
        if self.chase_timer.x == -1 && self.chase_timer.y == 134 {
            self.chase_timer.y = -1;
        }
        if self.timer.enabled && self.chase_timer.enabled {
            self.chase_timer.enabled = false;
        }
        self.map.scale = self.map.scale.clamp(40, 200);
        self.map.opacity = self.map.opacity.clamp(25, 100);
        self.timer.scale = self.timer.scale.clamp(50, 200);
        self.timer.opacity = self.timer.opacity.clamp(25, 100);
        self.chase_timer.scale = self.chase_timer.scale.clamp(50, 180);
        self.chase_timer.opacity = self.chase_timer.opacity.clamp(35, 100);
        self.ds.scale = self.ds.scale.clamp(60, 180);
        self.ds.opacity = self.ds.opacity.clamp(25, 100);
        self.swf_party.scale = self.swf_party.scale.clamp(70, 160);
        self.swf_party.opacity = self.swf_party.opacity.clamp(35, 100);
        if self.swf_direct_port < 1024 {
            self.swf_direct_port = crate::swf::SWF_DEFAULT_PORT;
        }
        if self.swf_nick.trim().is_empty() {
            self.swf_nick = crate::swf::default_swf_nick();
        } else {
            self.swf_nick = crate::swf::sanitize_nick(&self.swf_nick);
        }
        self.teammate_perks.scale = self.teammate_perks.scale.clamp(50, 200);
        self.teammate_perks.opacity = self.teammate_perks.opacity.clamp(25, 100);
        self.streak.scale = self.streak.scale.clamp(50, 200);
        self.streak.opacity = self.streak.opacity.clamp(25, 100);
        self.crosshair.scale = self.crosshair.scale.clamp(50, 200);
        self.crosshair.opacity = self.crosshair.opacity.clamp(25, 100);
        if self.bw_role != "killer" && self.bw_role != "survivor" {
            self.bw_role = "killer".into();
        }
        self.bw_priority_mode = self.bw_priority_mode.clamp(0, 2);
        self.bw_stop_after_levels = self.bw_stop_after_levels.max(0);
        self.bw_hold_ms = self.bw_hold_ms.clamp(180, 900);
        self.normalize_streak();
        self.streak_theme = self.streak_theme.clamp(0, 3);
        self.ot_streak_theme = self.ot_streak_theme.clamp(0, 6);
        self.streak_right_margin = self.streak_right_margin.clamp(0, 400);
        self.cross_style = self.cross_style.clamp(0, 5);
        self.cross_size = self.cross_size.clamp(3, 60);
        self.cross_thickness = self.cross_thickness.clamp(1, 8);
        self.cross_gap = self.cross_gap.clamp(0, 16);
        if self.bw_rarity_order.is_empty() {
            self.bw_rarity_order = vec![
                "event".into(),
                "pink".into(),
                "purple".into(),
                "perk".into(),
                "blue".into(),
                "green".into(),
                "yellow".into(),
                "brown".into(),
            ];
        } else if !self.bw_rarity_order.iter().any(|r| r == "blue") {
            let pos = self.bw_rarity_order.iter().position(|r| r == "green").unwrap_or(self.bw_rarity_order.len());
            self.bw_rarity_order.insert(pos, "blue".into());
        }
        // Migrate any legacy survivor:<killer_name> priorities into unified "survivor:all"
        let legacy_surv_keys: Vec<String> = self
            .bw_priorities_by_char
            .keys()
            .filter(|k| k.starts_with("survivor:") && k.as_str() != "survivor:all")
            .cloned()
            .collect();
        for lk in legacy_surv_keys {
            if let Some(items) = self.bw_priorities_by_char.remove(&lk) {
                let dst = self.bw_priorities_by_char.entry("survivor:all".into()).or_default();
                for id in items {
                    if !dst.contains(&id) {
                        dst.push(id);
                    }
                }
            }
        }
        self.optical_blur_pct = self.optical_blur_pct.clamp(0, 100);
        self.optical_ior_x100 = self.optical_ior_x100.clamp(100, 200);
        self.optical_bevel_px = self.optical_bevel_px.clamp(4, 36);
        self.optical_specular_pct = self.optical_specular_pct.clamp(0, 150);
        self.optical_dispersion_x1000 = self.optical_dispersion_x1000.clamp(0, 30);
        self.optical_clarity_pct = self.optical_clarity_pct.clamp(0, 100);
        self.ot_suite.fix();
    }

    /// Syncs DBDLeague Ladder player & opponent (+ rank) directly into 1v1 Timer names.
    pub fn sync_ladder_to_1v1(&mut self) {
        let p1 = self.ot_suite.ladder.player_name.trim();
        self.player1 = if p1.is_empty() {
            "PLAYER 1".to_owned()
        } else {
            p1.to_owned()
        };
        self.player2 = self.ot_suite.ladder.formatted_opponent_for_1v1();
    }

    pub fn optical_material(&self) -> crate::optical_native::OpticalMaterial {
        crate::optical_native::OpticalMaterial {
            radius: 15.0,
            bevel_width: self.optical_bevel_px.clamp(4, 36) as f32,
            ior: self.optical_ior_x100.clamp(100, 200) as f32 / 100.0,
            dispersion: self.optical_dispersion_x1000.clamp(0, 30) as f32 / 1000.0,
            blur_strength: self.optical_blur_pct.clamp(0, 100) as f32 / 100.0,
            specular_intensity: self.optical_specular_pct.clamp(0, 150) as f32 / 100.0,
            clarity: self.optical_clarity_pct.clamp(0, 100) as f32 / 100.0,
            adaptive_contrast: true,
        }
    }

    pub fn reset_optical_material(&mut self) {
        self.optical_blur_pct = 78;
        self.optical_ior_x100 = 154;
        self.optical_bevel_px = 18;
        self.optical_specular_pct = 76;
        self.optical_dispersion_x1000 = 6;
        self.optical_clarity_pct = 74;
    }

    pub fn is_overlay_position_custom(&self, slot: OverlayPosSlot) -> bool {
        match slot {
            // `map_corner_preset == 1` (Top-Left default) ignores `map.x`/`map.y` in render_map_overlay.
            OverlayPosSlot::Map => self.map_corner_preset != 1,
            OverlayPosSlot::Timer => self.timer.x != -1 || self.timer.y != -1,
            OverlayPosSlot::ChaseTimer => self.chase_timer.x != -1 || self.chase_timer.y != -1,
            OverlayPosSlot::HexTracker => self.hex_x != -1 || self.hex_y != -1,
            // `ds_position_mode == 0` (Left of Portraits default) ignores `ds.x`/`ds.y` in render_ds_overlay_vp.
            OverlayPosSlot::Ds => self.ds_position_mode != 0,
            OverlayPosSlot::TeammatePerks => {
                self.teammate_perks.x != -1 || self.teammate_perks.y != -1
            }
            // `streak_anchor_right == true` ignores `streak.x`, while `streak.y != -1` still overrides Y.
            OverlayPosSlot::Streak => {
                !self.streak_anchor_right
                    || self.streak_right_margin != 16
                    || self.streak.y != -1
            }
            OverlayPosSlot::SwfParty => self.swf_party.x != -1 || self.swf_party.y != -1,
            OverlayPosSlot::EventTimers => {
                self.ot_suite.event_timers.pos.x != -1 || self.ot_suite.event_timers.pos.y != -1
            }
            OverlayPosSlot::SpinWheel => {
                self.ot_suite.spin_wheel.pos.x != -1 || self.ot_suite.spin_wheel.pos.y != -1
            }
            OverlayPosSlot::WinLoss => {
                self.ot_suite.win_loss.pos.x != -1 || self.ot_suite.win_loss.pos.y != -1
            }
            OverlayPosSlot::Scoreboard => {
                self.ot_suite.scoreboard.pos.x != -1 || self.ot_suite.scoreboard.pos.y != -1
            }
            OverlayPosSlot::Scrims => {
                self.ot_suite.scrims.pos.x != -1 || self.ot_suite.scrims.pos.y != -1
            }
            OverlayPosSlot::Tournament => {
                self.ot_suite.tournament.pos.x != -1 || self.ot_suite.tournament.pos.y != -1
            }
            OverlayPosSlot::Broadcast => {
                self.ot_suite.broadcast.pos.x != -1 || self.ot_suite.broadcast.pos.y != -1
            }
            OverlayPosSlot::EventCountdown => {
                self.ot_suite.countdown.pos.x != -1 || self.ot_suite.countdown.pos.y != -1
            }
            OverlayPosSlot::Ladder => {
                self.ot_suite.ladder.pos.x != -1 || self.ot_suite.ladder.pos.y != -1
            }
        }
    }

    pub fn custom_overlay_position_count(&self) -> usize {
        OverlayPosSlot::slots_for_theme(self.ui_theme)
            .iter()
            .filter(|&&slot| self.is_overlay_position_custom(slot))
            .count()
    }

    /// Resets a single overlay's position fields to defaults and keeps the active profile snapshot synced.
    /// Returns `true` when any active position changed.
    pub fn reset_overlay_position(&mut self, slot: OverlayPosSlot) -> bool {
        let was_custom = self.is_overlay_position_custom(slot);
        match slot {
            OverlayPosSlot::Map => {
                self.map.x = 0;
                self.map.y = 0;
                self.map_corner_preset = 1;
            }
            OverlayPosSlot::Timer => {
                self.timer.x = -1;
                self.timer.y = -1;
            }
            OverlayPosSlot::ChaseTimer => {
                self.chase_timer.x = -1;
                self.chase_timer.y = -1;
            }
            OverlayPosSlot::HexTracker => {
                self.hex_x = -1;
                self.hex_y = -1;
            }
            OverlayPosSlot::Ds => {
                self.ds.x = -1;
                self.ds.y = -1;
                self.ds_position_mode = 0;
            }
            OverlayPosSlot::TeammatePerks => {
                self.teammate_perks.x = -1;
                self.teammate_perks.y = -1;
            }
            OverlayPosSlot::Streak => {
                self.streak.x = -1;
                self.streak.y = -1;
                self.streak_anchor_right = true;
                self.streak_right_margin = 16;
            }
            OverlayPosSlot::SwfParty => {
                self.swf_party.x = -1;
                self.swf_party.y = -1;
            }
            OverlayPosSlot::EventTimers => {
                self.ot_suite.event_timers.pos.x = -1;
                self.ot_suite.event_timers.pos.y = -1;
            }
            OverlayPosSlot::SpinWheel => {
                self.ot_suite.spin_wheel.pos.x = -1;
                self.ot_suite.spin_wheel.pos.y = -1;
            }
            OverlayPosSlot::WinLoss => {
                self.ot_suite.win_loss.pos.x = -1;
                self.ot_suite.win_loss.pos.y = -1;
            }
            OverlayPosSlot::Scoreboard => {
                self.ot_suite.scoreboard.pos.x = -1;
                self.ot_suite.scoreboard.pos.y = -1;
            }
            OverlayPosSlot::Scrims => {
                self.ot_suite.scrims.pos.x = -1;
                self.ot_suite.scrims.pos.y = -1;
            }
            OverlayPosSlot::Tournament => {
                self.ot_suite.tournament.pos.x = -1;
                self.ot_suite.tournament.pos.y = -1;
            }
            OverlayPosSlot::Broadcast => {
                self.ot_suite.broadcast.pos.x = -1;
                self.ot_suite.broadcast.pos.y = -1;
            }
            OverlayPosSlot::EventCountdown => {
                self.ot_suite.countdown.pos.x = -1;
                self.ot_suite.countdown.pos.y = -1;
            }
            OverlayPosSlot::Ladder => {
                self.ot_suite.ladder.pos.x = -1;
                self.ot_suite.ladder.pos.y = -1;
            }
        }
        if was_custom {
            self.sync_active_profile_snapshot();
        }
        was_custom
    }

    #[cfg(test)]
    pub fn reset_overlay_positions(&mut self) {
        for slot in OverlayPosSlot::ALL_WITH_OT {
            self.reset_overlay_position(slot);
        }
    }

    #[cfg(test)]
    pub fn any_overlay_position_custom(&self) -> bool {
        OverlayPosSlot::ALL_WITH_OT
            .iter()
            .any(|&slot| self.is_overlay_position_custom(slot))
    }

    pub fn snapshot_overlay_positions(&self) -> OverlayPositionsSnapshot {
        OverlayPositionsSnapshot {
            map: (self.map.x, self.map.y),
            map_corner_preset: self.map_corner_preset,
            timer: (self.timer.x, self.timer.y),
            chase_timer: (self.chase_timer.x, self.chase_timer.y),
            hex: (self.hex_x, self.hex_y),
            ds: (self.ds.x, self.ds.y),
            ds_position_mode: self.ds_position_mode,
            teammate_perks: (self.teammate_perks.x, self.teammate_perks.y),
            tp_position_mode: self.tp_position_mode,
            streak: (self.streak.x, self.streak.y),
            streak_anchor_right: self.streak_anchor_right,
            streak_right_margin: self.streak_right_margin,
            swf_party: (self.swf_party.x, self.swf_party.y),
            ot_event_timers: (
                self.ot_suite.event_timers.pos.x,
                self.ot_suite.event_timers.pos.y,
            ),
            ot_spin_wheel: (
                self.ot_suite.spin_wheel.pos.x,
                self.ot_suite.spin_wheel.pos.y,
            ),
            ot_win_loss: (
                self.ot_suite.win_loss.pos.x,
                self.ot_suite.win_loss.pos.y,
            ),
            ot_scoreboard: (
                self.ot_suite.scoreboard.pos.x,
                self.ot_suite.scoreboard.pos.y,
            ),
            ot_scrims: (self.ot_suite.scrims.pos.x, self.ot_suite.scrims.pos.y),
            ot_tournament: (
                self.ot_suite.tournament.pos.x,
                self.ot_suite.tournament.pos.y,
            ),
            ot_broadcast: (
                self.ot_suite.broadcast.pos.x,
                self.ot_suite.broadcast.pos.y,
            ),
            ot_countdown: (
                self.ot_suite.countdown.pos.x,
                self.ot_suite.countdown.pos.y,
            ),
            ot_ladder: (self.ot_suite.ladder.pos.x, self.ot_suite.ladder.pos.y),
        }
    }

    /// Restores every overlay position, anchor, and preset from `snap` and keeps the active profile synced.
    /// Returns `true` when any field changed.
    pub fn restore_overlay_positions(&mut self, snap: &OverlayPositionsSnapshot) -> bool {
        if self.snapshot_overlay_positions() == *snap {
            return false;
        }
        (self.map.x, self.map.y) = snap.map;
        self.map_corner_preset = snap.map_corner_preset;
        (self.timer.x, self.timer.y) = snap.timer;
        (self.chase_timer.x, self.chase_timer.y) = snap.chase_timer;
        (self.hex_x, self.hex_y) = snap.hex;
        (self.ds.x, self.ds.y) = snap.ds;
        self.ds_position_mode = snap.ds_position_mode;
        (self.teammate_perks.x, self.teammate_perks.y) = snap.teammate_perks;
        self.tp_position_mode = snap.tp_position_mode;
        (self.streak.x, self.streak.y) = snap.streak;
        self.streak_anchor_right = snap.streak_anchor_right;
        self.streak_right_margin = snap.streak_right_margin;
        (self.swf_party.x, self.swf_party.y) = snap.swf_party;
        (
            self.ot_suite.event_timers.pos.x,
            self.ot_suite.event_timers.pos.y,
        ) = snap.ot_event_timers;
        (
            self.ot_suite.spin_wheel.pos.x,
            self.ot_suite.spin_wheel.pos.y,
        ) = snap.ot_spin_wheel;
        (self.ot_suite.win_loss.pos.x, self.ot_suite.win_loss.pos.y) = snap.ot_win_loss;
        (
            self.ot_suite.scoreboard.pos.x,
            self.ot_suite.scoreboard.pos.y,
        ) = snap.ot_scoreboard;
        (self.ot_suite.scrims.pos.x, self.ot_suite.scrims.pos.y) = snap.ot_scrims;
        (
            self.ot_suite.tournament.pos.x,
            self.ot_suite.tournament.pos.y,
        ) = snap.ot_tournament;
        (
            self.ot_suite.broadcast.pos.x,
            self.ot_suite.broadcast.pos.y,
        ) = snap.ot_broadcast;
        (
            self.ot_suite.countdown.pos.x,
            self.ot_suite.countdown.pos.y,
        ) = snap.ot_countdown;
        (self.ot_suite.ladder.pos.x, self.ot_suite.ladder.pos.y) = snap.ot_ladder;
        self.sync_active_profile_snapshot();
        true
    }

    pub fn capture_overlay_pos_slot(&self, slot: OverlayPosSlot) -> SingleOverlayPosState {
        let xy = match slot {
            OverlayPosSlot::Map => (self.map.x, self.map.y),
            OverlayPosSlot::Timer => (self.timer.x, self.timer.y),
            OverlayPosSlot::ChaseTimer => (self.chase_timer.x, self.chase_timer.y),
            OverlayPosSlot::HexTracker => (self.hex_x, self.hex_y),
            OverlayPosSlot::Ds => (self.ds.x, self.ds.y),
            OverlayPosSlot::TeammatePerks => (self.teammate_perks.x, self.teammate_perks.y),
            OverlayPosSlot::Streak => (self.streak.x, self.streak.y),
            OverlayPosSlot::SwfParty => (self.swf_party.x, self.swf_party.y),
            OverlayPosSlot::EventTimers => (
                self.ot_suite.event_timers.pos.x,
                self.ot_suite.event_timers.pos.y,
            ),
            OverlayPosSlot::SpinWheel => (
                self.ot_suite.spin_wheel.pos.x,
                self.ot_suite.spin_wheel.pos.y,
            ),
            OverlayPosSlot::WinLoss => (self.ot_suite.win_loss.pos.x, self.ot_suite.win_loss.pos.y),
            OverlayPosSlot::Scoreboard => (
                self.ot_suite.scoreboard.pos.x,
                self.ot_suite.scoreboard.pos.y,
            ),
            OverlayPosSlot::Scrims => (self.ot_suite.scrims.pos.x, self.ot_suite.scrims.pos.y),
            OverlayPosSlot::Tournament => (
                self.ot_suite.tournament.pos.x,
                self.ot_suite.tournament.pos.y,
            ),
            OverlayPosSlot::Broadcast => (
                self.ot_suite.broadcast.pos.x,
                self.ot_suite.broadcast.pos.y,
            ),
            OverlayPosSlot::EventCountdown => (
                self.ot_suite.countdown.pos.x,
                self.ot_suite.countdown.pos.y,
            ),
            OverlayPosSlot::Ladder => (self.ot_suite.ladder.pos.x, self.ot_suite.ladder.pos.y),
        };
        SingleOverlayPosState {
            slot,
            xy,
            map_corner_preset: self.map_corner_preset,
            ds_position_mode: self.ds_position_mode,
            tp_position_mode: self.tp_position_mode,
            streak_anchor_right: self.streak_anchor_right,
            streak_right_margin: self.streak_right_margin,
        }
    }

    pub fn restore_overlay_pos_slot(&mut self, state: &SingleOverlayPosState) -> bool {
        let cur = self.capture_overlay_pos_slot(state.slot);
        let changed = match state.slot {
            OverlayPosSlot::Map => {
                cur.xy != state.xy || cur.map_corner_preset != state.map_corner_preset
            }
            OverlayPosSlot::Ds => cur.xy != state.xy || cur.ds_position_mode != state.ds_position_mode,
            OverlayPosSlot::TeammatePerks => {
                cur.xy != state.xy || cur.tp_position_mode != state.tp_position_mode
            }
            OverlayPosSlot::Streak => {
                cur.xy != state.xy
                    || cur.streak_anchor_right != state.streak_anchor_right
                    || cur.streak_right_margin != state.streak_right_margin
            }
            _ => cur.xy != state.xy,
        };
        if !changed {
            return false;
        }
        match state.slot {
            OverlayPosSlot::Map => {
                (self.map.x, self.map.y) = state.xy;
                self.map_corner_preset = state.map_corner_preset;
            }
            OverlayPosSlot::Timer => (self.timer.x, self.timer.y) = state.xy,
            OverlayPosSlot::ChaseTimer => (self.chase_timer.x, self.chase_timer.y) = state.xy,
            OverlayPosSlot::HexTracker => (self.hex_x, self.hex_y) = state.xy,
            OverlayPosSlot::Ds => {
                (self.ds.x, self.ds.y) = state.xy;
                self.ds_position_mode = state.ds_position_mode;
            }
            OverlayPosSlot::TeammatePerks => {
                (self.teammate_perks.x, self.teammate_perks.y) = state.xy;
                self.tp_position_mode = state.tp_position_mode;
            }
            OverlayPosSlot::Streak => {
                (self.streak.x, self.streak.y) = state.xy;
                self.streak_anchor_right = state.streak_anchor_right;
                self.streak_right_margin = state.streak_right_margin;
            }
            OverlayPosSlot::SwfParty => (self.swf_party.x, self.swf_party.y) = state.xy,
            OverlayPosSlot::EventTimers => {
                (self.ot_suite.event_timers.pos.x, self.ot_suite.event_timers.pos.y) = state.xy;
            }
            OverlayPosSlot::SpinWheel => {
                (self.ot_suite.spin_wheel.pos.x, self.ot_suite.spin_wheel.pos.y) = state.xy;
            }
            OverlayPosSlot::WinLoss => {
                (self.ot_suite.win_loss.pos.x, self.ot_suite.win_loss.pos.y) = state.xy;
            }
            OverlayPosSlot::Scoreboard => {
                (self.ot_suite.scoreboard.pos.x, self.ot_suite.scoreboard.pos.y) = state.xy;
            }
            OverlayPosSlot::Scrims => {
                (self.ot_suite.scrims.pos.x, self.ot_suite.scrims.pos.y) = state.xy;
            }
            OverlayPosSlot::Tournament => {
                (self.ot_suite.tournament.pos.x, self.ot_suite.tournament.pos.y) = state.xy;
            }
            OverlayPosSlot::Broadcast => {
                (self.ot_suite.broadcast.pos.x, self.ot_suite.broadcast.pos.y) = state.xy;
            }
            OverlayPosSlot::EventCountdown => {
                (self.ot_suite.countdown.pos.x, self.ot_suite.countdown.pos.y) = state.xy;
            }
            OverlayPosSlot::Ladder => {
                (self.ot_suite.ladder.pos.x, self.ot_suite.ladder.pos.y) = state.xy;
            }
        }
        true
    }

    pub fn hotkey(&self, action: &str) -> Option<&str> {
        self.hotkeys.get(action).map(String::as_str).filter(|key| !key.is_empty())
    }

    pub fn action_label(&self, action: &str, label: &str) -> String {
        match self.hotkey(action) {
            Some(key) => format!("{label} ({key})"),
            None => label.to_owned(),
        }
    }

    pub fn char_key(&self) -> String {
        if self.bw_role == "survivor" {
            "survivor:all".to_string()
        } else {
            format!("{}:{}", self.bw_role, self.bw_character)
        }
    }

    pub(crate) fn priority_ids(&self) -> &[String] {
        self.bw_priorities_by_char.get(&self.char_key()).map_or(&[], Vec::as_slice)
    }

    pub fn current_priorities(&self) -> Vec<String> {
        self.priority_ids().to_vec()
    }

    /// Removes stale/removed icon IDs (e.g. old hex-hash/event/perk IDs) from saved priority lists
    pub fn prune_unknown_priorities<F>(&mut self, exists: F) -> bool
    where
        F: Fn(&str) -> bool,
    {
        let mut removed_any = false;
        for list in self.bw_priorities_by_char.values_mut() {
            let before = list.len();
            list.retain(|id| exists(id));
            if list.len() != before {
                removed_any = true;
            }
        }
        removed_any
    }
}

