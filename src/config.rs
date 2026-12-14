use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::Duration;

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum UiLang {
    En,
    #[default]
    #[serde(other)]
    Ru,
}

impl UiLang {
    #[inline]
    pub fn is_en(self) -> bool {
        self == Self::En
    }

    #[inline]
    pub fn t<'a>(self, ru: &'a str, en: &'a str) -> &'a str {
        if self == Self::En { en } else { ru }
    }
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum UiTheme {
    LiquidGlass,
    #[default]
    #[serde(other)]
    Graphite,
}

impl UiTheme {
    pub fn is_glass(self) -> bool {
        self == Self::LiquidGlass
    }
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StreakPortraitSet {
    Competitive,
    #[default]
    #[serde(other)]
    Classic,
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum HexFontStyle {
    Tactical,
    Modern,
    Mono,
    #[default]
    #[serde(other)]
    Gothic,
}

impl HexFontStyle {
    #[cfg(test)]
    pub const ALL: [Self; 4] = [Self::Gothic, Self::Tactical, Self::Modern, Self::Mono];

    pub fn label(self, lang: UiLang) -> &'static str {
        match self {
            Self::Gothic => lang.t("Готика", "Gothic"),
            Self::Tactical => lang.t("Тактический", "Tactical"),
            Self::Modern => lang.t("Модерн", "Modern"),
            Self::Mono => lang.t("Моно", "Mono"),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ModeProfileId {
    PublicSurvivor,
    PublicKiller,
    OneVOne,
    Stream,
}

impl ModeProfileId {
    pub const ALL: [Self; 4] = [
        Self::PublicSurvivor,
        Self::PublicKiller,
        Self::OneVOne,
        Self::Stream,
    ];

    pub fn next(self) -> Self {
        match self {
            Self::PublicSurvivor => Self::PublicKiller,
            Self::PublicKiller => Self::OneVOne,
            Self::OneVOne => Self::Stream,
            Self::Stream => Self::PublicSurvivor,
        }
    }

    pub fn short_label(self, lang: UiLang) -> &'static str {
        match self {
            Self::PublicSurvivor => lang.t("Сурв", "Surv"),
            Self::PublicKiller => lang.t("Киллер", "Killer"),
            Self::OneVOne => "1v1",
            Self::Stream => lang.t("Стрим", "Stream"),
        }
    }

    pub fn full_label(self, lang: UiLang) -> &'static str {
        match self {
            Self::PublicSurvivor => lang.t("Паблик Сурв", "Public Surv"),
            Self::PublicKiller => lang.t("Паблик Киллер", "Public Killer"),
            Self::OneVOne => "1v1",
            Self::Stream => lang.t("Стрим", "Stream"),
        }
    }

    pub fn description(self, lang: UiLang) -> &'static str {
        match self {
            Self::PublicSurvivor => lang.t(
                "Карта, перки тиммейтов, DS (60с), таймер погони Pablo и трекер Порч",
                "Map callouts, Teammate Perks, DS (60s), Pablo chase timer & Hex tracker",
            ),
            Self::PublicKiller => lang.t(
                "Карта, DS (60с), винстрик и прицел; без перков тиммейтов и Pablo",
                "Map callouts, DS (60s), Winstreak & Crosshair; hides Teammate Perks & Pablo",
            ),
            Self::OneVOne => lang.t(
                "1v1-таймер и карта коллаутов; лишние паблик-оверлеи выключены",
                "1v1 Chase Timer & Map callouts; disables public match clutter",
            ),
            Self::Stream => lang.t(
                "Винстрик, Pablo, Порчи и DS (видно в OBS); карта скрыта от стримснайперов",
                "Winstreak, Pablo, Hex & DS (OBS-visible); Map hidden against stream sniping",
            ),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct ModeProfileSnapshot {
    pub map: OverlayPos,
    pub map_corner_preset: i32,
    pub map_auto_detect: bool,
    pub map_detect_on_tab: bool,
    pub map_auto_hide_endgame: bool,
    pub map_auto_show_on_detect: bool,
    pub map_hidden: bool,
    pub map_auto_hidden: bool,
    pub map_show_title: bool,
    pub timer: OverlayPos,
    pub timer_auto_mode: bool,
    pub timer_style: i32,
    pub chase_timer: OverlayPos,
    pub pablo_auto_timer: bool,
    pub pablo_hex_tracker: bool,
    pub hex_x: i32,
    pub hex_y: i32,
    pub ds: OverlayPos,
    pub ds_position_mode: i32,
    pub ds_auto_detect: bool,
    pub ds_always_show_slots: bool,
    pub ds_style: i32,
    pub tp_enabled: bool,
    pub teammate_perks: OverlayPos,
    pub tp_position_mode: i32,
    pub tp_layout_mode: i32,
    pub tp_size_mode: i32,
    pub streak: OverlayPos,
    pub streak_anchor_right: bool,
    pub streak_right_margin: i32,
    pub streak_theme: i32,
    pub crosshair: OverlayPos,
    pub exclude_from_capture: bool,
}

impl Default for ModeProfileSnapshot {
    fn default() -> Self {
        Self::neutral_base()
    }
}

impl ModeProfileSnapshot {
    fn neutral_base() -> Self {
        Self {
            map: OverlayPos { x: 0, y: 0, scale: 100, opacity: 92, enabled: false },
            map_corner_preset: 1,
            map_auto_detect: true,
            map_detect_on_tab: true,
            map_auto_hide_endgame: true,
            map_auto_show_on_detect: true,
            map_hidden: false,
            map_auto_hidden: false,
            map_show_title: true,
            timer: OverlayPos { x: -1, y: -1, scale: 100, opacity: 96, enabled: false },
            timer_auto_mode: true,
            timer_style: 0,
            chase_timer: OverlayPos { x: -1, y: -1, scale: 100, opacity: 96, enabled: false },
            pablo_auto_timer: true,
            pablo_hex_tracker: false,
            hex_x: -1,
            hex_y: -1,
            ds: OverlayPos { x: -1, y: -1, scale: 100, opacity: 96, enabled: false },
            ds_position_mode: 0,
            ds_auto_detect: true,
            ds_always_show_slots: false,
            ds_style: 0,
            tp_enabled: false,
            teammate_perks: OverlayPos { x: -1, y: -1, scale: 100, opacity: 96, enabled: false },
            tp_position_mode: 1,
            tp_layout_mode: 0,
            tp_size_mode: 1,
            streak: OverlayPos { x: -1, y: -1, scale: 100, opacity: 96, enabled: false },
            streak_anchor_right: true,
            streak_right_margin: 16,
            streak_theme: 2,
            crosshair: OverlayPos { x: -1, y: -1, scale: 100, opacity: 90, enabled: false },
            exclude_from_capture: false,
        }
    }

    pub fn preset(id: ModeProfileId) -> Self {
        let mut base = Self::neutral_base();
        match id {
            ModeProfileId::PublicSurvivor => {
                base.map.enabled = true;
                base.tp_enabled = true;
                base.teammate_perks.enabled = true;
                base.ds.enabled = true;
                base.chase_timer.enabled = true;
                base.pablo_hex_tracker = true;
            }
            ModeProfileId::PublicKiller => {
                base.map.enabled = true;
                base.ds.enabled = true;
                base.streak.enabled = true;
                base.crosshair.enabled = true;
            }
            ModeProfileId::OneVOne => {
                base.timer.enabled = true;
                base.map.enabled = true;
            }
            ModeProfileId::Stream => {
                base.streak.enabled = true;
                base.chase_timer.enabled = true;
                base.pablo_hex_tracker = true;
                base.ds.enabled = true;
                base.exclude_from_capture = false;
            }
        }
        base
    }

    pub fn from_config(cfg: &Config) -> Self {
        let mut tp = cfg.teammate_perks.clone();
        tp.enabled = cfg.tp_enabled;
        Self {
            map: cfg.map.clone(),
            map_corner_preset: cfg.map_corner_preset,
            map_auto_detect: cfg.map_auto_detect,
            map_detect_on_tab: cfg.map_detect_on_tab,
            map_auto_hide_endgame: cfg.map_auto_hide_endgame,
            map_auto_show_on_detect: cfg.map_auto_show_on_detect,
            map_hidden: cfg.map_hidden,
            map_auto_hidden: cfg.map_auto_hidden,
            map_show_title: cfg.map_show_title,
            timer: cfg.timer.clone(),
            timer_auto_mode: cfg.timer_auto_mode,
            timer_style: cfg.timer_style,
            chase_timer: cfg.chase_timer.clone(),
            pablo_auto_timer: cfg.pablo_auto_timer,
            pablo_hex_tracker: cfg.pablo_hex_tracker,
            hex_x: cfg.hex_x,
            hex_y: cfg.hex_y,
            ds: cfg.ds.clone(),
            ds_position_mode: cfg.ds_position_mode,
            ds_auto_detect: cfg.ds_auto_detect,
            ds_always_show_slots: cfg.ds_always_show_slots,
            ds_style: cfg.ds_style,
            tp_enabled: cfg.tp_enabled,
            teammate_perks: tp,
            tp_position_mode: cfg.tp_position_mode,
            tp_layout_mode: cfg.tp_layout_mode,
            tp_size_mode: cfg.tp_size_mode,
            streak: cfg.streak.clone(),
            streak_anchor_right: cfg.streak_anchor_right,
            streak_right_margin: cfg.streak_right_margin,
            streak_theme: cfg.streak_theme,
            crosshair: cfg.crosshair.clone(),
            exclude_from_capture: cfg.exclude_from_capture,
        }
    }

    pub fn apply_to(&self, cfg: &mut Config) {
        cfg.map = self.map.clone();
        cfg.map_corner_preset = self.map_corner_preset;
        cfg.map_auto_detect = self.map_auto_detect;
        cfg.map_detect_on_tab = self.map_detect_on_tab;
        cfg.map_auto_hide_endgame = self.map_auto_hide_endgame;
        cfg.map_auto_show_on_detect = self.map_auto_show_on_detect;
        cfg.map_hidden = self.map_hidden;
        cfg.map_auto_hidden = self.map_auto_hidden;
        cfg.map_show_title = self.map_show_title;
        cfg.timer = self.timer.clone();
        cfg.timer_auto_mode = self.timer_auto_mode;
        cfg.timer_style = self.timer_style;
        cfg.chase_timer = self.chase_timer.clone();
        cfg.pablo_auto_timer = self.pablo_auto_timer;
        cfg.pablo_hex_tracker = self.pablo_hex_tracker;
        cfg.hex_x = self.hex_x;
        cfg.hex_y = self.hex_y;
        cfg.ds = self.ds.clone();
        cfg.ds_position_mode = self.ds_position_mode;
        cfg.ds_auto_detect = self.ds_auto_detect;
        cfg.ds_always_show_slots = self.ds_always_show_slots;
        cfg.ds_style = self.ds_style;
        cfg.tp_enabled = self.tp_enabled;
        cfg.teammate_perks = self.teammate_perks.clone();
        cfg.teammate_perks.enabled = self.tp_enabled;
        cfg.tp_position_mode = self.tp_position_mode;
        cfg.tp_layout_mode = self.tp_layout_mode;
        cfg.tp_size_mode = self.tp_size_mode;
        cfg.streak = self.streak.clone();
        cfg.streak_anchor_right = self.streak_anchor_right;
        cfg.streak_right_margin = self.streak_right_margin;
        cfg.streak_theme = self.streak_theme;
        cfg.crosshair = self.crosshair.clone();
        cfg.exclude_from_capture = self.exclude_from_capture;
    }

    pub fn summary(&self, lang: UiLang) -> String {
        let mut active: Vec<&'static str> = Vec::new();
        if self.map.enabled { active.push(lang.t("Карта", "Map")); }
        if self.timer.enabled { active.push("1v1"); }
        if self.chase_timer.enabled { active.push("Pablo"); }
        if self.pablo_hex_tracker { active.push(lang.t("Порчи", "Hex")); }
        if self.ds.enabled { active.push("DS"); }
        if self.tp_enabled { active.push(lang.t("Перки", "Perks")); }
        if self.streak.enabled { active.push(lang.t("Стрик", "Streak")); }
        if self.crosshair.enabled { active.push(lang.t("Прицел", "Crosshair")); }
        if active.is_empty() {
            lang.t("Все оверлеи выключены", "All overlays off").to_string()
        } else {
            active.join(" · ")
        }
    }
}

#[cfg(test)]
mod theme_tests {
    use super::*;

    #[test]
    fn settings_keep_the_theme_and_load_legacy_configs() {
        let legacy: Config = serde_json::from_str(r#"{"hud_scale_pct":90}"#).unwrap();
        assert_eq!(legacy.ui_theme, UiTheme::Graphite);
        let newer: Config = serde_json::from_str(r#"{"ui_theme":"other","hud_scale_pct":90}"#).unwrap();
        assert_eq!(newer.ui_theme, UiTheme::Graphite);
        let cfg = Config { ui_theme: UiTheme::LiquidGlass, ..legacy };
        let restored: Config = serde_json::from_str(&serde_json::to_string(&cfg).unwrap()).unwrap();
        assert_eq!(restored.ui_theme, UiTheme::LiquidGlass);
        assert_eq!(restored.ui_lang, UiLang::Ru);
        assert_eq!(restored.hud_scale_pct, 90);
        // Language must persist independently of theme (Graphite + EN, LiquidGlass + EN)
        let en_graphite = Config { ui_theme: UiTheme::Graphite, ui_lang: UiLang::En, ..Config::default() };
        let en_restored: Config = serde_json::from_str(&serde_json::to_string(&en_graphite).unwrap()).unwrap();
        assert_eq!(en_restored.ui_theme, UiTheme::Graphite);
        assert_eq!(en_restored.ui_lang, UiLang::En);
        let en_glass = Config { ui_theme: UiTheme::LiquidGlass, ui_lang: UiLang::En, ..Config::default() };
        let glass_restored: Config = serde_json::from_str(&serde_json::to_string(&en_glass).unwrap()).unwrap();
        assert_eq!(glass_restored.ui_theme, UiTheme::LiquidGlass);
        assert_eq!(glass_restored.ui_lang, UiLang::En);
    }

    #[test]
    fn mode_profiles_switch_autosave_reset_and_preserve_global_settings() {
        // Legacy settings without profiles keep `active_profile = None` and preserve custom toggles.
        let mut cfg: Config = serde_json::from_str(r#"{"streak_current":12,"hud_scale_pct":85}"#).unwrap();
        cfg.fix();
        assert_eq!(cfg.active_profile, None);
        assert_eq!(cfg.streak_current, 12);
        cfg.ui_theme = UiTheme::LiquidGlass;
        cfg.ui_lang = UiLang::En;
        cfg.bw_priorities_by_char.insert("survivor:all".into(), vec!["brand_new_part".into()]);

        // 1. Public Survivor preset
        cfg.switch_mode_profile(ModeProfileId::PublicSurvivor);
        assert_eq!(cfg.active_profile, Some(ModeProfileId::PublicSurvivor));
        assert!(cfg.map.enabled && cfg.tp_enabled && cfg.teammate_perks.enabled && cfg.ds.enabled);
        assert!(cfg.chase_timer.enabled && cfg.pablo_hex_tracker && !cfg.timer.enabled && !cfg.streak.enabled);

        // 2. Customize inside 1v1, switch away, and verify auto-save restores custom edits on return!
        cfg.switch_mode_profile(ModeProfileId::OneVOne);
        assert!(cfg.timer.enabled && cfg.map.enabled && !cfg.chase_timer.enabled && !cfg.tp_enabled && !cfg.ds.enabled);
        cfg.map.x = 320;
        cfg.map_corner_preset = 0;
        cfg.crosshair.enabled = true;

        cfg.switch_mode_profile(ModeProfileId::PublicKiller);
        assert!(cfg.map.enabled && cfg.ds.enabled && cfg.streak.enabled && cfg.crosshair.enabled);
        assert!(!cfg.tp_enabled && !cfg.chase_timer.enabled && !cfg.timer.enabled && !cfg.pablo_hex_tracker);

        cfg.switch_mode_profile(ModeProfileId::Stream);
        assert!(cfg.streak.enabled && cfg.chase_timer.enabled && cfg.pablo_hex_tracker && cfg.ds.enabled);
        assert!(!cfg.map.enabled && !cfg.timer.enabled && !cfg.tp_enabled && !cfg.exclude_from_capture);

        // Return to 1v1 -> custom map position and crosshair toggle must survive!
        cfg.switch_mode_profile(ModeProfileId::OneVOne);
        assert_eq!(cfg.map.x, 320);
        assert_eq!(cfg.map_corner_preset, 0);
        assert!(cfg.crosshair.enabled && cfg.timer.enabled);

        // Global data never lost across switches
        assert_eq!(cfg.streak_current, 12);
        assert_eq!(cfg.ui_theme, UiTheme::LiquidGlass);
        assert_eq!(cfg.ui_lang, UiLang::En);
        assert_eq!(cfg.bw_priorities_by_char.get("survivor:all").unwrap(), &vec!["brand_new_part".to_string()]);

        // Round-trip serialization preserves customized profiles
        cfg.sync_active_profile_snapshot();
        let restored: Config = serde_json::from_str(&serde_json::to_string(&cfg).unwrap()).unwrap();
        assert_eq!(restored.active_profile, Some(ModeProfileId::OneVOne));
        assert_eq!(restored.mode_profiles.get(&ModeProfileId::OneVOne).unwrap().map.x, 320);

        // Reset restores clean preset defaults
        cfg.reset_mode_profile(ModeProfileId::OneVOne);
        assert_eq!(cfg.map.x, 0);
        assert_eq!(cfg.map_corner_preset, 1);
        assert!(!cfg.crosshair.enabled && cfg.timer.enabled && cfg.map.enabled);
    }

    #[test]
    fn per_profile_map_auto_show_and_hidden_stay_independent_between_killer_and_survivor() {
        let mut cfg = Config::default();
        cfg.switch_mode_profile(ModeProfileId::PublicSurvivor);
        assert!(cfg.map_auto_show_on_detect);
        assert!(!cfg.map_hidden);

        // Disable "Auto-show on new map" and hide map on Killer -> must NOT leak to Survivor!
        cfg.switch_mode_profile(ModeProfileId::PublicKiller);
        cfg.map_auto_show_on_detect = false;
        cfg.map_hidden = true;
        cfg.ds_style = 1;

        cfg.switch_mode_profile(ModeProfileId::PublicSurvivor);
        assert!(cfg.map_auto_show_on_detect, "Survivor must keep auto-show enabled when Killer turns it off");
        assert!(!cfg.map_hidden, "Survivor must keep map visible when Killer hides it");
        assert_eq!(cfg.ds_style, 0, "DS style must stay independent per profile");

        cfg.switch_mode_profile(ModeProfileId::PublicKiller);
        assert!(!cfg.map_auto_show_on_detect, "Killer must remember auto-show disabled after switching back");
        assert!(cfg.map_hidden, "Killer must remember hidden map after switching back");
        assert_eq!(cfg.ds_style, 1);
    }

    #[test]
    fn config_save_load_isolates_tests_rotates_backup_and_recovers_from_corrupt_or_bom() {
        // 1. Test runs must NEVER resolve to the real user's %APPDATA%\DBDOverlaySuite!
        let test_dir = Config::app_dir();
        if let Ok(real_appdata) = std::env::var("APPDATA") {
            let real_dir = PathBuf::from(real_appdata).join("DBDOverlaySuite");
            assert_ne!(test_dir, real_dir, "Unit tests must never touch real user APPDATA settings.json!");
        }

        // 2. Round-trip save -> second save rotates valid backup -> corrupt main file recovers from .bak!
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("settings.json");
        let mut cfg = Config::default();
        cfg.hud_scale_pct = 85;
        cfg.streak_current = 42;
        cfg.switch_mode_profile(ModeProfileId::PublicKiller);
        cfg.map_auto_show_on_detect = false;
        cfg.save_to(&path).unwrap();

        // Second save creates last-known-good settings.json.bak
        cfg.streak_current = 43;
        cfg.save_to(&path).unwrap();
        assert!(path.with_extension("json.bak").exists());

        // Truncate/corrupt settings.json -> load_from MUST recover from settings.json.bak (NOT reset to default!)
        fs::write(&path, "{truncated corrupt json").unwrap();
        let recovered = Config::load_from(&path);
        assert_eq!(recovered.hud_scale_pct, 85, "Corrupt settings.json must recover from valid .bak!");
        assert_eq!(recovered.streak_current, 42);
        assert!(!recovered.map_auto_show_on_detect);

        // 3. UTF-8 BOM + unknown profile key + legacy profile migration must parse cleanly!
        let legacy_bom = "\u{FEFF}{\"hud_scale_pct\":90,\"map_auto_show_on_detect\":false,\"active_profile\":\"public_killer\",\"mode_profiles\":{\"public_killer\":{\"map\":{\"enabled\":true}},\"future_v9_mode\":{\"map\":{\"enabled\":true}}}}";
        fs::write(&path, legacy_bom).unwrap();
        let migrated = Config::load_from(&path);
        assert_eq!(migrated.hud_scale_pct, 90);
        assert_eq!(migrated.active_profile, Some(ModeProfileId::PublicKiller));
        assert!(!migrated.map_auto_show_on_detect);
        assert!(!migrated.mode_profiles.get(&ModeProfileId::PublicKiller).unwrap().map_auto_show_on_detect);
    }
}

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

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct Config {
    // General
    pub only_when_dbd_active: bool,
    pub edit_mode: bool,
    pub exclude_from_capture: bool,
    pub hud_scale_pct: i32, // 70..100 (90 or 100 recommended)
    pub ui_scale_pct: i32,  // 90 or 100
    pub accent_index: usize,
    pub use_square_font: bool,
    pub ui_theme: UiTheme,
    pub ui_lang: UiLang,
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
    pub map_rotation: i32,      // 0, 90, 180, 270
    pub map_corner_preset: i32, // 0=Custom, 1=TL, 2=TR, 3=BL, 4=BR

    // 1v1 Timer
    pub player1: String,
    pub player2: String,
    pub timer_style: i32, // 0 = Modern Dark Flat, 1 = Classic Digital Banner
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
    pub streak_character: String,
    pub streak_portrait_path: String,
    pub streak_portrait_set: StreakPortraitSet,
    pub streak_current: i32,
    pub streak_best: i32,
    pub streak_world_record: i32,
    pub session_wins: i32,
    pub session_losses: i32,
    pub streak_theme: i32, // 0 = Flat Dark, 1 = Neon Border, 2 = Killer Streak Classic (Portrait + Badges)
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

    #[serde(alias = "memes_chase_auto_timer")]
    pub pablo_auto_timer: bool,
    pub pablo_hex_tracker: bool,
    pub hex_font_style: HexFontStyle,
    pub hex_x: i32,
    pub hex_y: i32,
    pub diag_log_enabled: bool,

    // Startup update prompt suppression (skips prompt only for this exact version; newer releases reappear)
    pub dismissed_update_version: String,

    // One-click mode profiles (auto-saves per-mode overlay states & positions)
    pub active_profile: Option<ModeProfileId>,
    pub mode_profiles: HashMap<ModeProfileId, ModeProfileSnapshot>,

    pub hotkeys: HashMap<String, String>,
}

impl Default for Config {
    fn default() -> Self {
        let mut c = Self {
            only_when_dbd_active: false,
            edit_mode: false,
            exclude_from_capture: false,
            hud_scale_pct: 100,
            ui_scale_pct: 100,
            accent_index: 0,
            use_square_font: false,
            ui_theme: UiTheme::Graphite,
            ui_lang: UiLang::Ru,
            optical_streak: true,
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
            map_rotation: 0,
            map_corner_preset: 1,

            player1: "PLAYER 1".to_string(),
            player2: "PLAYER 2".to_string(),
            timer_style: 0,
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
            streak_character: "The Blight (Мор)".to_string(),
            streak_portrait_path: String::new(),
            streak_portrait_set: StreakPortraitSet::Classic,
            streak_current: 0,
            streak_best: 0,
            streak_world_record: 0,
            session_wins: 0,
            session_losses: 0,
            streak_theme: 2,
            streak_anchor_right: true,
            streak_right_margin: 16,

            cross_style: 0,
            cross_color: [0, 255, 102, 255],
            cross_size: 12,
            cross_thickness: 2,
            cross_gap: 3,
            cross_center_dot: true,
            cross_outline: true,

            pablo_auto_timer: true,
            pablo_hex_tracker: false,
            hex_font_style: HexFontStyle::default(),
            hex_x: -1,
            hex_y: -1,
            diag_log_enabled: false,

            dismissed_update_version: String::new(),

            active_profile: None,
            mode_profiles: HashMap::new(),

            hotkeys: default_hotkeys(),
        };
        c.fix();
        c
    }
}

pub const HOTKEY_LIST: &[(&str, &str, &str)] = &[
    ("edit", "Режим перемещения оверлеев (Unlock / Lock)", "Ctrl+Shift+E"),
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
    ("c_toggle", "Прицел: Показать / скрыть", "F10"),
];

pub fn default_hotkeys() -> HashMap<String, String> {
    HOTKEY_LIST
        .iter()
        .map(|(k, _, v)| (k.to_string(), v.to_string()))
        .collect()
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
        let text = raw.trim_start_matches('\u{FEFF}');
        let mut val: serde_json::Value = serde_json::from_str(text).map_err(|e| e.to_string())?;
        if let Some(obj) = val.as_object_mut() {
            // Normalize legacy serde aliases before fallback recovery so field-by-field merge preserves them.
            if !obj.contains_key("pablo_auto_timer") {
                if let Some(v) = obj.get("memes_chase_auto_timer").cloned() {
                    obj.insert("pablo_auto_timer".to_string(), v);
                }
            }
            // Sanitize unknown `active_profile` enum string (e.g. rollback from newer version).
            if let Some(ap) = obj.get("active_profile").and_then(|v| v.as_str()) {
                if !matches!(ap, "public_survivor" | "public_killer" | "one_v_one" | "stream") {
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
            ];
            let promoted: Vec<(&str, serde_json::Value)> = PROMOTED_KEYS
                .iter()
                .filter_map(|&k| obj.get(k).cloned().map(|v| (k, v)))
                .collect();
            let top_map_hidden = obj.get("map_hidden").cloned();
            let top_map_auto_hidden = obj.get("map_auto_hidden").cloned();

            if let Some(profiles) = obj.get_mut("mode_profiles").and_then(|v| v.as_object_mut()) {
                // Drop unknown ModeProfileId keys (e.g. rollback from a newer version) instead of failing entire load!
                profiles.retain(|k, _| {
                    matches!(k.as_str(), "public_survivor" | "public_killer" | "one_v_one" | "stream")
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
                return Ok(parsed);
            }

            // Field-by-field recovery: keep every valid key from the user's JSON and only drop broken keys!
            let mut merged = serde_json::to_value(Config::default()).map_err(|e| e.to_string())?;
            if let Some(base) = merged.as_object_mut() {
                for (k, v) in obj.iter() {
                    if !base.contains_key(k) {
                        continue;
                    }
                    let prev = base.insert(k.clone(), v.clone());
                    if serde_json::from_value::<Config>(serde_json::Value::Object(base.clone())).is_err() {
                        if k == "mode_profiles" {
                            // Recover valid profile snapshots individually so 1 bad field never wipes all 4 profiles!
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
            return serde_json::from_value::<Config>(merged).map_err(|e| e.to_string());
        }
        serde_json::from_value::<Config>(val).map_err(|e| e.to_string())
    }

    fn read_with_retry(path: &Path) -> std::io::Result<String> {
        let mut last_err = None;
        for attempt in 0..5 {
            match fs::read_to_string(path) {
                Ok(s) => return Ok(s),
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Err(e),
                Err(e) => {
                    last_err = Some(e);
                    std::thread::sleep(Duration::from_millis(35 * (attempt + 1)));
                }
            }
        }
        Err(last_err.unwrap())
    }

    pub fn load() -> Self {
        Self::load_from(&Self::file_path())
    }

    pub fn load_from(path: &Path) -> Self {
        let bak_path = Self::sidecar_path(path, ".bak");
        let try_backup = |reason: &str| -> Config {
            crate::log_step(&format!("CONFIG LOAD RECOVERY ({reason}): trying backup {:?}", bak_path));
            if let Ok(bak_s) = Self::read_with_retry(&bak_path) {
                if let Ok(parsed) = Self::parse_resilient(&bak_s) {
                    crate::log_step("CONFIG LOAD RECOVERY: restored cleanly from settings.json.bak");
                    return parsed;
                }
            }
            crate::log_step("CONFIG LOAD RECOVERY: backup unavailable, falling back to defaults");
            Config::default()
        };

        let mut cfg = match Self::read_with_retry(path) {
            Ok(s) => match Self::parse_resilient(&s) {
                Ok(parsed) => parsed,
                Err(err) => {
                    // Preserve broken file separately — NEVER overwrite last-known-good settings.json.bak!
                    let corrupt = Self::sidecar_path(path, ".corrupt");
                    let _ = fs::copy(path, &corrupt);
                    try_backup(&format!("parse error: {err}"))
                }
            },
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                if bak_path.exists() {
                    try_backup("main settings.json missing")
                } else {
                    Config::default()
                }
            }
            Err(e) => try_backup(&format!("io error: {e}")),
        };
        cfg.edit_mode = false;
        cfg.fix();
        cfg
    }

    pub fn save(&self) -> Result<(), String> {
        self.save_to(&Self::file_path())
    }

    pub fn save_to(&self, path: &Path) -> Result<(), String> {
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
        self.accent_index = self.accent_index.min(crate::onevone::PALETTE.len() - 1);
        self.map_ocr_lang_mode = self.map_ocr_lang_mode.clamp(0, 3);
        self.map_rotation = ((self.map_rotation % 360) + 360) % 360;
        if ![0, 90, 180, 270].contains(&self.map_rotation) {
            self.map_rotation = 0;
        }
        self.map_corner_preset = self.map_corner_preset.clamp(0, 4);
        self.timer_style = self.timer_style.clamp(0, 1);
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
        self.streak_current = self.streak_current.max(0);
        self.streak_best = self.streak_best.max(self.streak_current);
        self.streak_world_record = self.streak_world_record.max(0);
        self.session_wins = self.session_wins.max(0);
        self.session_losses = self.session_losses.max(0);
        self.streak_theme = self.streak_theme.clamp(0, 2);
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

    pub fn reset_overlay_positions(&mut self) {
        self.timer.x = -1;
        self.timer.y = -1;
        self.chase_timer.x = -1;
        self.chase_timer.y = -1;
        self.map.x = 0;
        self.map.y = 0;
        self.map_corner_preset = 1;
        self.ds.x = -1;
        self.ds.y = -1;
        self.ds_position_mode = 0;
        self.teammate_perks.x = -1;
        self.teammate_perks.y = -1;
        self.streak.x = -1;
        self.streak.y = -1;
        self.streak_anchor_right = true;
        self.streak_right_margin = 16;
        self.hex_x = -1;
        self.hex_y = -1;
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

    pub fn current_priorities(&self) -> Vec<String> {
        self.bw_priorities_by_char
            .get(&self.char_key())
            .cloned()
            .unwrap_or_default()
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

#[cfg(test)]
mod resilience_tests {
    use super::*;

    #[test]
    fn backup_ignores_corrupt_scalar_and_recovery_preserves_valid_profiles() {
        let dir = tempfile::tempdir().unwrap();
        let cfg_path = dir.path().join("custom.cfg");
        let bak_path = Config::sidecar_path(&cfg_path, ".bak");

        // 1. Save a valid config with custom profile settings
        let mut good = Config::default();
        good.active_profile = Some(ModeProfileId::PublicSurvivor);
        good.map_auto_show_on_detect = false;
        good.save_to(&cfg_path).unwrap();
        // Second save rotates valid first config into custom.cfg.bak
        good.hud_scale_pct = 85;
        good.save_to(&cfg_path).unwrap();
        assert!(bak_path.exists(), "sidecar .bak must append to arbitrary extension");

        // 2. Corrupt main file with JSON scalar `null` and save again: MUST NOT overwrite valid .bak!
        std::fs::write(&cfg_path, "null").unwrap();
        let mut next = Config::default();
        next.hud_scale_pct = 90;
        next.save_to(&cfg_path).unwrap();
        let bak_text = std::fs::read_to_string(&bak_path).unwrap();
        assert!(bak_text.contains("\"hud_scale_pct\""), "scalar `null` must never overwrite valid .bak!");

        // 3. Unknown active_profile + 1 broken field inside one mode_profile recovers all other profiles cleanly!
        good.sync_active_profile_snapshot();
        let mut raw = serde_json::to_value(good.clone()).unwrap();
        raw["active_profile"] = serde_json::json!("future_profile_v9");
        raw["mode_profiles"]["public_killer"] = serde_json::json!({ "map_auto_show_on_detect": "NOT_A_BOOL" });
        let parsed = Config::parse_resilient(&raw.to_string()).unwrap();
        assert!(parsed.active_profile.is_none());
        assert_eq!(
            parsed.mode_profiles.get(&ModeProfileId::PublicSurvivor).map(|p| p.map_auto_show_on_detect),
            Some(false),
            "1 corrupt field inside public_killer must NOT wipe public_survivor profile!"
        );
    }
}
