use serde::{Deserialize, Serialize};

use super::{Config, OverlayPos};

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
    QuietGraphite,
    OverlayTools,
    #[default]
    #[serde(other)]
    Graphite,
}

impl UiTheme {
    pub fn is_glass(self) -> bool {
        self == Self::LiquidGlass
    }

    pub fn is_quiet(self) -> bool {
        self == Self::QuietGraphite
    }

    pub fn is_overlay_tools(self) -> bool {
        self == Self::OverlayTools
    }
}

/// 3-way OBS capture compatibility mode for gameplay overlays.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ObsCaptureMode {
    /// Per-overlay legacy HWNDs with unique human-readable window titles for OBS Window Capture.
    WindowCapture,
    /// Per-overlay legacy HWNDs with WS_EX_TOOLWINDOW cleared for maximum OBS discoverability.
    MaxVisibility,
    /// Unified single-HWND DirectComposition plane (1 MPO plane, lowest input latency).
    #[default]
    #[serde(other)]
    Standard,
}

impl ObsCaptureMode {
    pub fn short_label(self, lang: UiLang) -> &'static str {
        match self {
            Self::Standard => lang.t("Стандарт", "Standard"),
            Self::WindowCapture => "OBS Window",
            Self::MaxVisibility => lang.t("Макс. OBS", "Max OBS"),
        }
    }

    pub fn description(self, lang: UiLang) -> &'static str {
        match self {
            Self::Standard => lang.t(
                "Один аппаратный слой DirectComposition (1 MPO-плоскость, минимальная задержка мыши). Захватывается через Game/Display Capture.",
                "Single hardware DirectComposition plane (1 MPO plane, lowest mouse latency). Captured via Game/Display Capture.",
            ),
            Self::WindowCapture => lang.t(
                "Отдельное окно на каждый оверлей с понятным заголовком («DBDOverlaySuite - 1v1 Timer» и др.) для захвата окна в OBS.",
                "Dedicated HWND per overlay with unique window titles (e.g. 'DBDOverlaySuite - 1v1 Timer') for OBS Window Capture.",
            ),
            Self::MaxVisibility => lang.t(
                "Снимает флаг WS_EX_TOOLWINDOW с окон оверлеев — максимальная видимость в списке окон OBS (окна могут отображаться в Alt+Tab).",
                "Clears WS_EX_TOOLWINDOW on overlay HWNDs for maximum OBS window picker discoverability (windows may appear in Alt+Tab).",
            ),
        }
    }
}

/// Winstreak challenge mode (Standard single-character, All-Killers X/45, or Copycat).
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StreakMode {
    AllKillers,
    Copycat,
    #[default]
    #[serde(other)]
    Standard,
}

impl StreakMode {
    pub fn label(self, lang: UiLang) -> &'static str {
        match self {
            Self::Standard => lang.t("Обычный", "Standard"),
            Self::AllKillers => lang.t("Все киллеры (45)", "All-Killers (45)"),
            Self::Copycat => "Copycat",
        }
    }
}

/// Optional automatic killer rotation right after `+1 Win`.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StreakCycleMode {
    RosterOrder,
    HighestFirst,
    #[default]
    #[serde(other)]
    Off,
}

impl StreakCycleMode {
    pub fn label(self, lang: UiLang) -> &'static str {
        match self {
            Self::Off => lang.t("Выкл", "Off"),
            Self::RosterOrder => lang.t("По списку", "Roster Order"),
            Self::HighestFirst => lang.t("С наибольших", "Highest First"),
        }
    }
}

/// Main desktop settings window UI scale (strictly inside this app; never alters Windows DPI or in-game overlays).
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum AppUiScale {
    #[serde(rename = "90")]
    Pct90,
    #[serde(rename = "100")]
    Pct100,
    #[serde(rename = "110")]
    Pct110,
    #[serde(rename = "125")]
    Pct125,
    #[serde(rename = "140")]
    Pct140,
    #[serde(rename = "150")]
    Pct150,
    #[default]
    #[serde(rename = "auto", other)]
    Auto,
}

impl AppUiScale {
    #[cfg_attr(not(test), allow(dead_code))]
    pub const ALL: [Self; 7] = [
        Self::Auto,
        Self::Pct90,
        Self::Pct100,
        Self::Pct110,
        Self::Pct125,
        Self::Pct140,
        Self::Pct150,
    ];

    #[inline]
    pub fn fixed_zoom(self) -> Option<f32> {
        match self {
            Self::Auto => None,
            Self::Pct90 => Some(0.90),
            Self::Pct100 => Some(1.00),
            Self::Pct110 => Some(1.10),
            Self::Pct125 => Some(1.25),
            Self::Pct140 => Some(1.40),
            Self::Pct150 => Some(1.50),
        }
    }

    #[inline]
    pub fn pct(self) -> Option<u16> {
        match self {
            Self::Auto => None,
            Self::Pct90 => Some(90),
            Self::Pct100 => Some(100),
            Self::Pct110 => Some(110),
            Self::Pct125 => Some(125),
            Self::Pct140 => Some(140),
            Self::Pct150 => Some(150),
        }
    }

    #[inline]
    pub fn label(self, lang: UiLang) -> &'static str {
        match self {
            Self::Auto => lang.t("Авто", "Auto"),
            Self::Pct90 => "90%",
            Self::Pct100 => "100%",
            Self::Pct110 => "110%",
            Self::Pct125 => "125%",
            Self::Pct140 => "140%",
            Self::Pct150 => "150%",
        }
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

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum GameViewportMode {
    /// Forces a centered 16:9 active viewport inside the DBD window (0 ms, immune to overlays in bars).
    Force16x9Bars,
    /// Uses the full DBD window without bar cropping (native 16:10 / 4:3 / 5:4 / 21:9).
    NativeFull,
    /// Stretched custom resolution (e.g. 1440×1080, 1280×960, 1024×768, 1280×1024, 1600×1080):
    /// un-stretches captured frames to square-pixel logical resolution for all detectors & Bloodweb.
    Stretched,
    /// Manual active viewport crop (`X, Y, W, H` inside the DBD client window), with optional stretch.
    Custom,
    /// Automatically crops centered 16:9 black bars (e.g. 1920×1200, 21:9, letterboxed 4:3)
    /// while masking our own overlays and resisting dark loading screens.
    #[default]
    #[serde(other)]
    Auto,
}

impl GameViewportMode {
    pub fn short_label(self, lang: UiLang) -> &'static str {
        match self {
            Self::Auto => lang.t("Авто", "Auto"),
            Self::Force16x9Bars => lang.t("16:9 полосы", "16:9 Bars"),
            Self::NativeFull => lang.t("Весь экран", "Native Full"),
            Self::Stretched => lang.t("Растянутое", "Stretched"),
            Self::Custom => lang.t("Своё", "Custom"),
        }
    }

    pub fn description(self, lang: UiLang) -> &'static str {
        match self {
            Self::Auto => lang.t(
                "Автоматически обрезает чёрные полосы 16:9 (1920×1200, 2560×1600, 21:9, 4:3) и игнорирует оверлеи в полосах",
                "Automatically detects centered 16:9 black bars (1920×1200, 2560×1600, 21:9, 4:3) while ignoring overlays in bars",
            ),
            Self::Force16x9Bars => lang.t(
                "Всегда использует центрированную область 16:9 внутри окна DBD (например 1920×1080 внутри 1920×1200 с полосами по 60px)",
                "Always uses the centered 16:9 area inside the DBD window (e.g. 1920×1080 inside 1920×1200 with 60px bars)",
            ),
            Self::NativeFull => lang.t(
                "Использует всё окно DBD без обрезки полос (для нативных 16:10, 4:3, 5:4 или 21:9 без чёрных полос)",
                "Uses the entire DBD client window without cropping bars (for native 16:10, 4:3, 5:4, or 21:9 without black bars)",
            ),
            Self::Stretched => lang.t(
                "Для растянутых разрешений (4:3, 5:4, 1600×1080 и любых других): возвращает кадрам правильные пропорции для всех детекторов и Bloodweb",
                "For stretched resolutions (4:3, 5:4, 1600×1080, or custom): restores square-pixel aspect ratio for all detectors and Bloodweb",
            ),
            Self::Custom => lang.t(
                "Ручная область игры (X, Y, W, H внутри окна DBD) и опциональное внутреннее разрешение при растяжке",
                "Manual active game area (X, Y, W, H inside the DBD window) with optional stretched internal resolution",
            ),
        }
    }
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
}

impl ModeProfileId {
    pub const ALL: [Self; 3] = [
        Self::PublicSurvivor,
        Self::PublicKiller,
        Self::OneVOne,
    ];

    pub fn next(self) -> Self {
        match self {
            Self::PublicSurvivor => Self::PublicKiller,
            Self::PublicKiller => Self::OneVOne,
            Self::OneVOne => Self::PublicSurvivor,
        }
    }

    pub fn short_label(self, lang: UiLang) -> &'static str {
        match self {
            Self::PublicSurvivor => lang.t("Сурв", "Surv"),
            Self::PublicKiller => lang.t("Киллер", "Killer"),
            Self::OneVOne => "1v1",
        }
    }

    pub fn full_label(self, lang: UiLang) -> &'static str {
        match self {
            Self::PublicSurvivor => lang.t("Паблик Сурв", "Public Surv"),
            Self::PublicKiller => lang.t("Паблик Киллер", "Public Killer"),
            Self::OneVOne => "1v1",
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
    pub pablo_dim_idle: bool,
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
    pub streak_compact: bool,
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
            pablo_dim_idle: true,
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
            streak_compact: false,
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
            pablo_dim_idle: cfg.pablo_dim_idle,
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
            streak_compact: cfg.streak_compact,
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
        cfg.pablo_dim_idle = self.pablo_dim_idle;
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
        cfg.streak_compact = self.streak_compact;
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

