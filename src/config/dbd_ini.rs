use std::fs;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use super::{Config, UiLang};

/// Known Dead by Daylight config subdirectories under `%LOCALAPPDATA%\DeadByDaylight\Saved\Config`.
/// Covers Steam (`WindowsClient`), Epic Games (`EGS`), Microsoft Store / Game Pass (`WinGDK`),
/// and legacy UE4 (`WindowsNoEditor`).
const DBD_CONFIG_VARIANTS: [&str; 4] = ["WindowsClient", "EGS", "WinGDK", "WindowsNoEditor"];

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DbdGameUserSettings {
    pub path: PathBuf,
    pub variant: String,
    /// `HUDScaleFactor` from INI (`70..=100`), or `None` when omitted (UE default = 100%).
    pub hud_scale_pct: Option<i32>,
    /// `MenuScaleFactor` from INI (`70..=105`), or `None` when omitted (UE default = 100%).
    pub ui_scale_pct: Option<i32>,
    /// `ResolutionSizeX × ResolutionSizeY` (or `LastUserConfirmedResolutionSizeX/Y` fallback).
    pub resolution: Option<(i32, i32)>,
    /// Unreal `FullscreenMode`: `0` = Fullscreen (Exclusive), `1` = Borderless, `2` = Windowed.
    pub fullscreen_mode: Option<u8>,
}

impl DbdGameUserSettings {
    #[inline]
    pub fn effective_hud_scale(&self) -> i32 {
        self.hud_scale_pct.unwrap_or(100).clamp(70, 100)
    }

    #[inline]
    pub fn effective_ui_scale(&self) -> i32 {
        self.ui_scale_pct.unwrap_or(100).clamp(70, 105)
    }

    /// Applies parsed HUD/UI scales and (if present) logical render resolution to `cfg`
    /// without overriding the user's `game_viewport_mode`. Returns `true` if any value changed.
    pub fn apply_to_config(&self, cfg: &mut Config) -> bool {
        let prev_hud = cfg.hud_scale_pct;
        let prev_ui = cfg.ui_scale_pct;
        let prev_rw = cfg.game_render_width;
        let prev_rh = cfg.game_render_height;

        cfg.hud_scale_pct = self.effective_hud_scale();
        cfg.ui_scale_pct = self.effective_ui_scale();
        if let Some((w, h)) = self.resolution {
            cfg.game_render_width = w.clamp(640, 7680);
            cfg.game_render_height = h.clamp(480, 4320);
        }
        cfg.fix();

        cfg.hud_scale_pct != prev_hud
            || cfg.ui_scale_pct != prev_ui
            || cfg.game_render_width != prev_rw
            || cfg.game_render_height != prev_rh
    }

    /// Neutral, factual readout for Settings feedback (respects Fullscreen Exclusive as standard).
    pub fn summary(&self, lang: UiLang) -> String {
        let mut parts = vec![
            format!("HUD {}%", self.effective_hud_scale()),
            format!("UI {}%", self.effective_ui_scale()),
        ];
        if let Some((w, h)) = self.resolution {
            parts.push(format!("{w}×{h}"));
        }
        if let Some(mode) = self.fullscreen_mode {
            let label = match mode {
                0 => lang.t("Fullscreen", "Fullscreen"),
                1 => lang.t("Borderless", "Borderless"),
                2 => lang.t("Оконный", "Windowed"),
                _ => "",
            };
            if !label.is_empty() {
                parts.push(label.to_owned());
            }
        }
        format!("{} ({})", parts.join(" · "), self.variant)
    }
}

fn parse_scale_pct(raw: &str, min: i32, max: i32) -> Option<i32> {
    let v: f32 = raw.trim().parse().ok()?;
    if !v.is_finite() || v <= 0.0 {
        return None;
    }
    let pct = if v <= 2.5 {
        (v * 100.0).round() as i32
    } else {
        v.round() as i32
    };
    Some(pct.clamp(min, max))
}

fn parse_dim(raw: &str, min: i32, max: i32) -> Option<i32> {
    let v: f32 = raw.trim().parse().ok()?;
    if !v.is_finite() {
        return None;
    }
    let n = v.round() as i32;
    (min..=max).contains(&n).then_some(n)
}

#[derive(Default)]
struct IniBucket {
    hud: Option<i32>,
    ui: Option<i32>,
    res_x: Option<i32>,
    res_y: Option<i32>,
    confirmed_x: Option<i32>,
    confirmed_y: Option<i32>,
    fs_mode: Option<u8>,
    confirmed_fs: Option<u8>,
    saw_key: bool,
}

impl IniBucket {
    fn ingest(&mut self, key: &str, val: &str) {
        match key {
            "hudscalefactor" => {
                if let Some(v) = parse_scale_pct(val, 70, 100) {
                    self.hud = Some(v);
                    self.saw_key = true;
                }
            }
            "menuscalefactor" => {
                if let Some(v) = parse_scale_pct(val, 70, 105) {
                    self.ui = Some(v);
                    self.saw_key = true;
                }
            }
            "resolutionsizex" => {
                if let Some(v) = parse_dim(val, 640, 7680) {
                    self.res_x = Some(v);
                    self.saw_key = true;
                }
            }
            "resolutionsizey" => {
                if let Some(v) = parse_dim(val, 480, 4320) {
                    self.res_y = Some(v);
                    self.saw_key = true;
                }
            }
            "lastuserconfirmedresolutionsizex" => {
                if let Some(v) = parse_dim(val, 640, 7680) {
                    self.confirmed_x = Some(v);
                    self.saw_key = true;
                }
            }
            "lastuserconfirmedresolutionsizey" => {
                if let Some(v) = parse_dim(val, 480, 4320) {
                    self.confirmed_y = Some(v);
                    self.saw_key = true;
                }
            }
            "fullscreenmode" => {
                if let Ok(v) = val.trim().parse::<u8>() {
                    if v <= 2 {
                        self.fs_mode = Some(v);
                        self.saw_key = true;
                    }
                }
            }
            "lastconfirmedfullscreenmode" => {
                if let Ok(v) = val.trim().parse::<u8>() {
                    if v <= 2 {
                        self.confirmed_fs = Some(v);
                        self.saw_key = true;
                    }
                }
            }
            _ => {}
        }
    }
}

/// Parses a Dead by Daylight `GameUserSettings.ini` payload (pure, read-only).
/// Values in `[/Script/DeadByDaylight.DBDGameUserSettings]` take precedence over generic sections.
pub fn parse_dbd_ini(text: &str, path: PathBuf, variant: String) -> Option<DbdGameUserSettings> {
    let mut dbd_sec = IniBucket::default();
    let mut any_sec = IniBucket::default();
    let mut in_dbd_section = false;
    let mut saw_dbd_section = false;

    for raw_line in text.trim_start_matches('\u{FEFF}').lines() {
        let line = raw_line.trim();
        if line.is_empty() || line.starts_with(';') || line.starts_with('#') {
            continue;
        }
        if line.starts_with('[') && line.ends_with(']') {
            let sec = line[1..line.len() - 1].trim().to_ascii_lowercase();
            in_dbd_section = sec.contains("dbdgameusersettings");
            if in_dbd_section {
                saw_dbd_section = true;
            }
            continue;
        }
        let Some((k, v)) = line.split_once('=') else {
            continue;
        };
        let key = k.trim().to_ascii_lowercase();
        let val = v.trim();
        if in_dbd_section {
            dbd_sec.ingest(&key, val);
        }
        any_sec.ingest(&key, val);
    }

    if !saw_dbd_section && !any_sec.saw_key {
        return None;
    }

    let hud_scale_pct = dbd_sec.hud.or(any_sec.hud);
    let ui_scale_pct = dbd_sec.ui.or(any_sec.ui);
    let res_x = dbd_sec
        .res_x
        .or(any_sec.res_x)
        .or(dbd_sec.confirmed_x)
        .or(any_sec.confirmed_x);
    let res_y = dbd_sec
        .res_y
        .or(any_sec.res_y)
        .or(dbd_sec.confirmed_y)
        .or(any_sec.confirmed_y);
    let resolution = match (res_x, res_y) {
        (Some(w), Some(h)) => Some((w, h)),
        _ => None,
    };
    let fullscreen_mode = dbd_sec
        .fs_mode
        .or(any_sec.fs_mode)
        .or(dbd_sec.confirmed_fs)
        .or(any_sec.confirmed_fs);

    Some(DbdGameUserSettings {
        path,
        variant,
        hud_scale_pct,
        ui_scale_pct,
        resolution,
        fullscreen_mode,
    })
}

/// Resolves the best Dead by Daylight config folder inside a given `LOCALAPPDATA` root.
/// Prefers the variant containing the most recently modified `GameUserSettings.ini`.
pub fn find_dbd_config_dir_in(local_appdata: &Path) -> Option<PathBuf> {
    let base = local_appdata.join("DeadByDaylight").join("Saved").join("Config");
    if let Some((ini_path, _)) = find_dbd_ini_in(local_appdata) {
        if let Some(parent) = ini_path.parent() {
            return Some(parent.to_path_buf());
        }
    }
    for variant in DBD_CONFIG_VARIANTS {
        let cand = base.join(variant);
        if cand.is_dir() {
            return Some(cand);
        }
    }
    if base.is_dir() {
        return Some(base);
    }
    Some(base.join("WindowsClient"))
}

/// Finds the most recently modified `GameUserSettings.ini` across Steam/EGS/WinGDK/UE4 folders.
pub fn find_dbd_ini_in(local_appdata: &Path) -> Option<(PathBuf, String)> {
    let base = local_appdata.join("DeadByDaylight").join("Saved").join("Config");
    let mut best: Option<(SystemTime, usize, PathBuf, String)> = None;
    for (idx, variant) in DBD_CONFIG_VARIANTS.iter().enumerate() {
        let ini = base.join(variant).join("GameUserSettings.ini");
        if let Ok(meta) = fs::metadata(&ini) {
            if !meta.is_file() {
                continue;
            }
            let mtime = meta.modified().unwrap_or(SystemTime::UNIX_EPOCH);
            let replace = match &best {
                None => true,
                Some((best_t, best_idx, _, _)) => mtime > *best_t || (mtime == *best_t && idx < *best_idx),
            };
            if replace {
                best = Some((mtime, idx, ini, (*variant).to_owned()));
            }
        }
    }
    best.map(|(_, _, path, variant)| (path, variant))
}

pub fn read_dbd_ini_in(local_appdata: &Path) -> Result<DbdGameUserSettings, String> {
    let (ini_path, variant) = find_dbd_ini_in(local_appdata).ok_or_else(|| {
        "Файл GameUserSettings.ini не найден (запустите DBD хотя бы один раз)".to_owned()
    })?;
    let raw = fs::read_to_string(&ini_path)
        .map_err(|e| format!("Не удалось прочитать GameUserSettings.ini: {e}"))?;
    parse_dbd_ini(&raw, ini_path, variant)
        .ok_or_else(|| "В GameUserSettings.ini не найдены параметры Dead by Daylight".to_owned())
}

/// Resolves `LOCALAPPDATA` for DBD INI reads while keeping unit tests strictly isolated
/// when `DBD_OVERLAY_TEST_APPDATA` is active (unless `DBD_OVERLAY_TEST_DBD_LOCALAPPDATA` is set).
pub(super) fn effective_dbd_local_appdata() -> Option<PathBuf> {
    if let Some(ov) = std::env::var_os("DBD_OVERLAY_TEST_DBD_LOCALAPPDATA")
        .map(PathBuf::from)
        .filter(|p| !p.as_os_str().is_empty())
    {
        return Some(ov);
    }
    if std::env::var_os("DBD_OVERLAY_TEST_APPDATA").is_some_and(|p| !p.is_empty()) {
        return None;
    }
    std::env::var_os("LOCALAPPDATA")
        .map(PathBuf::from)
        .filter(|p| !p.as_os_str().is_empty())
}

pub fn find_dbd_config_dir() -> Option<PathBuf> {
    let local = std::env::var_os("LOCALAPPDATA")
        .map(PathBuf::from)
        .filter(|p| !p.as_os_str().is_empty())?;
    find_dbd_config_dir_in(&local)
}

pub fn read_local_dbd_ini() -> Result<DbdGameUserSettings, String> {
    let local = effective_dbd_local_appdata()
        .ok_or_else(|| "Переменная LOCALAPPDATA не определена".to_owned())?;
    read_dbd_ini_in(&local)
}
