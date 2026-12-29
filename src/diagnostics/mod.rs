pub mod report;
pub mod system;

use crate::capture::{
    dbd_window_telemetry, game_bounds, is_game_window_fullscreen_like, CaptureDiagSnapshot,
    DbdProcessKind, DbdWindowTelemetry, MonitorSnap,
};
use crate::config::{
    last_config_load_summary, Config, ConfigLoadHealth, ConfigLoadSummary, ObsCaptureMode, UiLang,
    UiTheme,
};
use crate::overlay::placement::{
    cached_monitor_rects, clamp_into_visible_game, overlay_size_signature,
    recorded_placements_snapshot, resolve_custom_overlay_position, visible_game_rect,
    PlacementStatus, RecordedPlacement,
};
use crate::overlay::{OverlayBackendKind, OverlayHostTelemetry, OverlayId};

use self::system::{probe_fso_settings, probe_system_env, FsoProbe, SystemEnvSummary};

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum DiagSeverity {
    Ok,
    Info,
    Warn,
    Error,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DiagFixAction {
    RestartOverlays,
    EnableCompatLegacyMode,
    RepairHkcuDbdFso,
    RepairGlobalFso,
    BringOverlaysIntoGame,
    SyncDbdIniScales,
    ShowHiddenMap,
    DisableExcludeFromCapture,
    EnableFirstOverlay,
    RelaunchAsAdmin,
    ReloadSettings,
}

impl DiagFixAction {
    pub fn button_label(self, lang: UiLang) -> &'static str {
        match self {
            Self::RestartOverlays => lang.t("Перезапустить оверлеи", "Restart Overlays"),
            Self::EnableCompatLegacyMode => lang.t("Включить режим совместимости", "Enable Compatibility Mode"),
            Self::RepairHkcuDbdFso => lang.t("Включить FSO для DBD", "Enable FSO for DBD"),
            Self::RepairGlobalFso => lang.t("Включить глобальный FSO Windows", "Enable Windows Global FSO"),
            Self::BringOverlaysIntoGame => lang.t("Перенести в окно игры", "Move Into Game Window"),
            Self::SyncDbdIniScales => lang.t("Синхронизировать с DBD", "Sync from DBD"),
            Self::ShowHiddenMap => lang.t("Показать карту", "Show Map"),
            Self::DisableExcludeFromCapture => lang.t("Отключить скрытие от захвата", "Disable Capture Exclusion"),
            Self::EnableFirstOverlay => lang.t("Включить 1v1 Таймер", "Enable 1v1 Timer"),
            Self::RelaunchAsAdmin => lang.t("Запустить от администратора", "Relaunch as Admin"),
            Self::ReloadSettings => lang.t("Перечитать настройки", "Reload Settings"),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DiagCheck {
    pub code: &'static str,
    pub severity: DiagSeverity,
    pub title_ru: String,
    pub title_en: String,
    pub detail_ru: String,
    pub detail_en: String,
    pub fix: Option<DiagFixAction>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct IniDiagSnapshot {
    pub fullscreen_mode: Option<u8>,
    pub resolution: Option<(i32, i32)>,
    pub hud_scale_pct: i32,
    pub ui_scale_pct: i32,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum DiagMatchPhase {
    #[default]
    Unknown,
    Lobby,
    InMatch,
    HudAbsent,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct RuntimeDiagSnapshot {
    pub match_phase: DiagMatchPhase,
    pub hud_absent_ms: u64,
    pub hud_absent_over_grace: bool,
    pub tab_hides_perks: bool,
    pub tp_has_match_perks: bool,
    pub tp_any_assigned: bool,
    pub tp_is_demo: bool,
    pub tp_hud_known_slots: u8,
    pub last_tab_capture_failed: bool,
    pub capture: CaptureDiagSnapshot,
}

#[derive(Debug, Clone)]
pub struct DiagReport {
    pub app_version: &'static str,
    pub launch_mode: crate::LaunchMode,
    pub ui_theme: UiTheme,
    pub ui_lang: UiLang,
    pub system: SystemEnvSummary,
    pub monitors: Vec<MonitorSnap>,
    pub dbd: DbdWindowTelemetry,
    pub dbd_ini_summary: Option<IniDiagSnapshot>,
    pub fso: FsoProbe,
    pub host: OverlayHostTelemetry,
    pub runtime: RuntimeDiagSnapshot,
    pub placements: Vec<RecordedPlacement>,
    pub config_health: ConfigLoadSummary,
    pub only_when_dbd_active: bool,
    pub obs_capture_mode: ObsCaptureMode,
    pub exclude_from_capture: bool,
    pub optical_enabled: bool,
    pub edit_mode: bool,
    pub using_dxgi_capture: bool,
    pub app_hud_scale_pct: i32,
    pub app_ui_scale_pct: i32,
    pub overall: DiagSeverity,
    pub checks: Vec<DiagCheck>,
}

impl DiagReport {
    /// True when there is at least one warning or error the user should notice.
    pub fn has_actionable_issue(&self) -> bool {
        self.checks
            .iter()
            .any(|c| matches!(c.severity, DiagSeverity::Warn | DiagSeverity::Error))
    }

    pub fn issue_count(&self) -> usize {
        self.checks
            .iter()
            .filter(|c| matches!(c.severity, DiagSeverity::Warn | DiagSeverity::Error))
            .count()
    }
}

pub struct DiagInputs<'a> {
    pub app_version: &'static str,
    pub launch_mode: crate::LaunchMode,
    pub cfg: &'a Config,
    pub config_health: ConfigLoadSummary,
    pub system: SystemEnvSummary,
    pub monitors: Vec<MonitorSnap>,
    pub dbd: DbdWindowTelemetry,
    pub dbd_ini: Option<IniDiagSnapshot>,
    pub fso: FsoProbe,
    pub host: OverlayHostTelemetry,
    pub runtime: RuntimeDiagSnapshot,
    pub placements: Vec<RecordedPlacement>,
    pub using_dxgi_capture: bool,
    pub overlay_error: Option<&'a str>,
    pub config_save_error: Option<&'a str>,
}

fn any_gameplay_overlay_enabled(cfg: &Config) -> bool {
    let core = cfg.map.enabled
        || cfg.timer.enabled
        || cfg.chase_timer.enabled
        || cfg.ds.enabled
        || cfg.tp_enabled
        || cfg.streak.enabled
        || cfg.crosshair.enabled
        || cfg.pablo_hex_tracker
        || cfg.swf_party.enabled;
    if core {
        return true;
    }
    if cfg.ui_theme.is_overlay_tools() {
        let ot = &cfg.ot_suite;
        return ot.event_timers.pos.enabled
            || ot.spin_wheel.pos.enabled
            || ot.win_loss.pos.enabled
            || ot.scoreboard.pos.enabled
            || ot.scrims.pos.enabled
            || ot.tournament.pos.enabled
            || ot.broadcast.pos.enabled
            || ot.countdown.pos.enabled
            || ot.ladder.pos.enabled;
    }
    false
}

fn needs_screen_capture(cfg: &Config) -> bool {
    cfg.tp_enabled
        || (cfg.ds.enabled && cfg.ds_auto_detect)
        || (cfg.timer.enabled && cfg.timer_auto_mode)
        || (cfg.chase_timer.enabled && cfg.pablo_auto_timer)
        || cfg.pablo_hex_tracker
        || (cfg.map.enabled && cfg.map_auto_detect)
        || cfg.bw_preview_enabled
}

fn has_always_visible_overlay(cfg: &Config) -> bool {
    let core = (cfg.map.enabled && !cfg.map_hidden)
        || cfg.timer.enabled
        || (cfg.chase_timer.enabled && !(cfg.ui_theme.is_quiet() && cfg.pablo_dim_idle))
        || cfg.streak.enabled
        || (cfg.crosshair.enabled && !cfg.cross_hold_mode);
    if core {
        return true;
    }
    if cfg.ui_theme.is_overlay_tools() {
        let ot = &cfg.ot_suite;
        return ot.win_loss.pos.enabled
            || ot.scoreboard.pos.enabled
            || ot.scrims.pos.enabled
            || ot.tournament.pos.enabled
            || ot.broadcast.pos.enabled
            || ot.countdown.pos.enabled
            || ot.ladder.pos.enabled
            || ot.spin_wheel.pos.enabled;
    }
    false
}

fn scale_dim(base: i32, scale_pct: i32) -> i32 {
    let s = scale_pct.clamp(50, 200);
    ((base * s + 50) / 100).max(24)
}

/// Derives current approximate overlay dimensions directly from `Config` scales & style toggles so
/// Diagnostics and one-click placement repair never rely on fixed 100%-scale constants or stale
/// pre-resize cached dimensions when an overlay hasn't re-rendered yet.
pub(crate) fn estimated_overlay_size(cfg: &Config, id: OverlayId) -> (i32, i32) {
    match id {
        OverlayId::Map => {
            let side = scale_dim(320, cfg.map.scale);
            (side, side)
        }
        OverlayId::Timer => (scale_dim(320, cfg.timer.scale), scale_dim(76, cfg.timer.scale)),
        OverlayId::ChaseTimer => (
            scale_dim(220, cfg.chase_timer.scale),
            scale_dim(64, cfg.chase_timer.scale),
        ),
        OverlayId::Ds => (scale_dim(140, cfg.ds.scale), scale_dim(260, cfg.ds.scale)),
        OverlayId::TeammatePerks => match cfg.tp_size_mode {
            0 => (84, 272),
            2 => (96, 278),
            _ => (90, 276),
        },
        OverlayId::Streak => {
            let (bw, bh) = if cfg.streak_compact { (240, 48) } else { (320, 120) };
            (scale_dim(bw, cfg.streak.scale), scale_dim(bh, cfg.streak.scale))
        }
        OverlayId::HexTracker => (240, 160),
        OverlayId::SwfParty => (
            scale_dim(240, cfg.swf_party.scale),
            scale_dim(110, cfg.swf_party.scale),
        ),
        OverlayId::EventTimers => (
            scale_dim(260, cfg.ot_suite.event_timers.pos.scale),
            scale_dim(120, cfg.ot_suite.event_timers.pos.scale),
        ),
        OverlayId::SpinWheel => (
            scale_dim(400, cfg.ot_suite.spin_wheel.pos.scale),
            scale_dim(440, cfg.ot_suite.spin_wheel.pos.scale),
        ),
        OverlayId::WinLoss => (
            scale_dim(280, cfg.ot_suite.win_loss.pos.scale),
            scale_dim(96, cfg.ot_suite.win_loss.pos.scale),
        ),
        OverlayId::Scoreboard => (
            scale_dim(420, cfg.ot_suite.scoreboard.pos.scale),
            scale_dim(96, cfg.ot_suite.scoreboard.pos.scale),
        ),
        OverlayId::Scrims => (
            scale_dim(340, cfg.ot_suite.scrims.pos.scale),
            scale_dim(120, cfg.ot_suite.scrims.pos.scale),
        ),
        OverlayId::Tournament => (
            scale_dim(480, cfg.ot_suite.tournament.pos.scale),
            scale_dim(180, cfg.ot_suite.tournament.pos.scale),
        ),
        OverlayId::Broadcast => (
            scale_dim(560, cfg.ot_suite.broadcast.pos.scale),
            scale_dim(110, cfg.ot_suite.broadcast.pos.scale),
        ),
        OverlayId::EventCountdown => (
            scale_dim(320, cfg.ot_suite.countdown.pos.scale),
            scale_dim(110, cfg.ot_suite.countdown.pos.scale),
        ),
        OverlayId::Ladder => (
            scale_dim(320, cfg.ot_suite.ladder.pos.scale),
            scale_dim(120, cfg.ot_suite.ladder.pos.scale),
        ),
        OverlayId::Crosshair | OverlayId::BloodwebPreview | OverlayId::DiagTest => (64, 64),
    }
}

fn recorded_size_plausible(recorded: (i32, i32), est: (i32, i32)) -> bool {
    recorded.0 > 0
        && recorded.1 > 0
        && recorded.0 <= est.0
        && recorded.1 <= est.1
        && recorded.0 >= (est.0 / 3).max(16)
        && recorded.1 >= (est.1 / 3).max(16)
}

/// Re-evaluates ALL currently enabled custom-positioned overlays strictly against current
/// configuration, active `game_bounds`, and physical `monitors`.
/// Never carries over stale `recorded` entries for disabled overlays, switched themes, resized
/// scales, or old resolutions — only reuses actual rendered dimensions when `recorded` matches
/// `(id, saved_xy)` AND remains consistent with current config scale.
pub(crate) fn evaluate_configured_placements(
    cfg: &Config,
    dbd: &DbdWindowTelemetry,
    monitors: &[MonitorSnap],
    recorded: &[RecordedPlacement],
) -> Vec<RecordedPlacement> {
    let mut out = Vec::new();
    let bounds = game_bounds(dbd.window);
    let (gx, gy, gw, gh) = bounds;
    let fs_like = dbd
        .window
        .is_some_and(|w| is_game_window_fullscreen_like(w, monitors));

    let mut inspect = |id: OverlayId,
                       enabled: bool,
                       raw_x: i32,
                       raw_y: i32,
                       default_xy: (i32, i32)| {
        if !enabled || (raw_x == -1 && raw_y == -1) {
            return;
        }
        let sx = if raw_x != -1 { raw_x } else { default_xy.0 };
        let sy = if raw_y != -1 { raw_y } else { default_xy.1 };
        let est_sz = estimated_overlay_size(cfg, id);
        let expected_sig = overlay_size_signature(cfg, id);
        let size = recorded
            .iter()
            .find(|r| {
                r.id == id
                    && r.saved_xy == (sx, sy)
                    && if r.size_sig != 0 {
                        r.size_sig == expected_sig
                    } else {
                        recorded_size_plausible(r.size, est_sz)
                    }
            })
            .map_or(est_sz, |r| r.size);
        let res = resolve_custom_overlay_position(
            (sx, sy),
            size,
            bounds,
            fs_like,
            cfg.edit_mode,
            monitors,
        );
        out.push(RecordedPlacement {
            id,
            status: res.status,
            saved_xy: (sx, sy),
            resolved_xy: (res.x, res.y),
            size,
            size_sig: expected_sig,
        });
    };

    if cfg.map_corner_preset == 0 {
        inspect(OverlayId::Map, cfg.map.enabled && !cfg.map_hidden, cfg.map.x, cfg.map.y, (gx, gy));
    }
    inspect(OverlayId::Timer, cfg.timer.enabled, cfg.timer.x, cfg.timer.y, (gx + (gw - 320) / 2, gy + 14));
    inspect(OverlayId::ChaseTimer, cfg.chase_timer.enabled, cfg.chase_timer.x, cfg.chase_timer.y, (gx + (gw - 220) / 2, gy + 32));
    if cfg.ds_position_mode == 2 {
        inspect(OverlayId::Ds, cfg.ds.enabled, cfg.ds.x, cfg.ds.y, (gx + 16, gy + gh / 3));
    }
    inspect(OverlayId::TeammatePerks, cfg.tp_enabled, cfg.teammate_perks.x, cfg.teammate_perks.y, (gx + 180, gy + gh / 3));
    if !cfg.streak_anchor_right {
        inspect(OverlayId::Streak, cfg.streak.enabled, cfg.streak.x, cfg.streak.y, (gx + (gw - 336).max(0), gy + 16));
    }
    inspect(OverlayId::HexTracker, cfg.pablo_hex_tracker, cfg.hex_x, cfg.hex_y, (gx + (gw - 256).max(0), gy + gh / 3));
    inspect(OverlayId::SwfParty, cfg.swf_party.enabled, cfg.swf_party.x, cfg.swf_party.y, (gx + 16, gy + 16));
    if cfg.ui_theme.is_overlay_tools() {
        let ot = &cfg.ot_suite;
        inspect(OverlayId::EventTimers, ot.event_timers.pos.enabled, ot.event_timers.pos.x, ot.event_timers.pos.y, (gx + 28, gy + 220));
        inspect(OverlayId::SpinWheel, ot.spin_wheel.pos.enabled, ot.spin_wheel.pos.x, ot.spin_wheel.pos.y, (gx + (gw - 400) / 2, gy + (gh - 440) / 2));
        inspect(OverlayId::WinLoss, ot.win_loss.pos.enabled, ot.win_loss.pos.x, ot.win_loss.pos.y, (gx + (gw - 332).max(0), gy + 170));
        inspect(OverlayId::Scoreboard, ot.scoreboard.pos.enabled, ot.scoreboard.pos.x, ot.scoreboard.pos.y, (gx + (gw - 420) / 2, gy + 18));
        inspect(OverlayId::Scrims, ot.scrims.pos.enabled, ot.scrims.pos.x, ot.scrims.pos.y, (gx + (gw - 392).max(0), gy + 274));
        inspect(OverlayId::Tournament, ot.tournament.pos.enabled, ot.tournament.pos.x, ot.tournament.pos.y, (gx + (gw - 480) / 2, gy + 92));
        inspect(OverlayId::Broadcast, ot.broadcast.pos.enabled, ot.broadcast.pos.x, ot.broadcast.pos.y, (gx + (gw - 560) / 2, gy + 18));
        inspect(OverlayId::EventCountdown, ot.countdown.pos.enabled, ot.countdown.pos.x, ot.countdown.pos.y, (gx + 28, gy + (gh - 168).max(0)));
        inspect(OverlayId::Ladder, ot.ladder.pos.enabled, ot.ladder.pos.x, ot.ladder.pos.y, (gx + (gw - 336).max(0), gy + 120));
    }
    out
}

/// Pure diagnostics engine: produces accurate, zero-false-positive explanations and scoped 1-click fixes.
pub fn evaluate_diagnostics(inp: &DiagInputs<'_>) -> DiagReport {
    let mut checks: Vec<DiagCheck> = Vec::with_capacity(12);
    let placements = evaluate_configured_placements(inp.cfg, &inp.dbd, &inp.monitors, &inp.placements);
    let any_enabled = any_gameplay_overlay_enabled(inp.cfg);

    // 1. Windows Fullscreen Optimizations (FSO) — cleanly split per-app DBD vs global Windows setting
    let confirmed_fse = inp.dbd_ini.and_then(|i| i.fullscreen_mode) == Some(0)
        || (inp.dbd.window.is_some() && inp.dbd.fills_monitor && inp.dbd_ini.and_then(|i| i.fullscreen_mode) != Some(1));
    let fso_sev = if confirmed_fse {
        DiagSeverity::Error
    } else {
        DiagSeverity::Warn
    };
    if inp.fso.hkcu_dbd_fso_disabled || inp.fso.hklm_dbd_fso_disabled {
        let (detail_ru, detail_en, fix) = if inp.fso.hkcu_dbd_fso_disabled {
            let hklm_extra_ru = if inp.fso.hklm_dbd_fso_disabled {
                " Также найдена системная запись в HKLM — её потребуется снять вручную в свойствах exe."
            } else {
                ""
            };
            let hklm_extra_en = if inp.fso.hklm_dbd_fso_disabled {
                " A system-wide HKLM entry also exists and must be unchecked in exe Properties."
            } else {
                ""
            };
            (
                format!(
                    "В Windows отключена «Оптимизация во весь экран» (FSO) для Dead by Daylight. В режиме Fullscreen Exclusive игра обходит DWM и полностью перекрывает оверлеи. Кнопка ниже изменит ТОЛЬКО флаг совместимости для DBD в HKCU (другие игры не затронуты), затем перезапустите DBD.{hklm_extra_ru}"
                ),
                format!(
                    "Windows Fullscreen Optimizations (FSO) is disabled for Dead by Daylight. In Fullscreen Exclusive mode this bypasses DWM and hides desktop overlays. The button below updates ONLY DBD's HKCU compatibility flag (other games unaffected), then restart DBD.{hklm_extra_en}"
                ),
                Some(DiagFixAction::RepairHkcuDbdFso),
            )
        } else {
            (
                "В системной ветке HKLM отключена «Оптимизация во весь экран» для DBD. Откройте свойства DeadByDaylight-Win64-Shipping.exe → Совместимость → снимите галочку «Отключить оптимизацию во весь экран».".to_owned(),
                "System-wide HKLM compatibility flag disables Fullscreen Optimizations for DBD. Open DeadByDaylight-Win64-Shipping.exe Properties → Compatibility → uncheck 'Disable fullscreen optimizations'.".to_owned(),
                None,
            )
        };
        checks.push(DiagCheck {
            code: "FSO_DISABLED_DBD",
            severity: fso_sev,
            title_ru: "Отключена «Оптимизация во весь экран» (FSO) для DBD".into(),
            title_en: "Windows Fullscreen Optimizations (FSO) Disabled for DBD".into(),
            detail_ru,
            detail_en,
            fix,
        });
    }
    if inp.fso.global_fso_disabled {
        checks.push(DiagCheck {
            code: "FSO_DISABLED_GLOBAL",
            severity: fso_sev,
            title_ru: "Глобально отключена «Оптимизация во весь экран» Windows".into(),
            title_en: "Windows Global Fullscreen Optimizations Disabled".into(),
            detail_ru: "В реестре Windows (HKCU\\System\\GameConfigStore) глобально отключён FSO (обычно после твикеров). Это мешает оверлеям работать поверх Fullscreen Exclusive. Кнопка ниже вернёт стандартный параметр Windows (затрагивает все игры текущего пользователя).".into(),
            detail_en: "Windows GameConfigStore globally disables Fullscreen Optimizations for this user (commonly changed by FPS tweakers). This prevents overlays from appearing over Fullscreen Exclusive. The button below restores the standard Windows setting (affects all games for this user).".into(),
            fix: Some(DiagFixAction::RepairGlobalFso),
        });
    }
    if inp.fso.read_error && !inp.fso.any_fso_disabled() {
        checks.push(DiagCheck {
            code: "FSO_PROBE_FAILED",
            severity: DiagSeverity::Info,
            title_ru: "Не удалось полностью проверить настройки Windows FSO".into(),
            title_en: "Could not fully query Windows FSO registry settings".into(),
            detail_ru: "Доступ к части ключей реестра ограничен. Проверьте вручную, что в свойствах DeadByDaylight-Win64-Shipping.exe не отключена «Оптимизация во весь экран».".into(),
            detail_en: "Registry read access was partially restricted. Manually ensure 'Disable fullscreen optimizations' is unchecked on DeadByDaylight-Win64-Shipping.exe.".into(),
            fix: None,
        });
    }

    // 2. DirectComposition / Compositor health, fallback, or prolonged occlusion
    if inp.host.dcomp_occluded && inp.host.occluded_for_ms >= 2000 {
        checks.push(DiagCheck {
            code: "DCOMP_OCCLUDED_IN_GAME",
            severity: DiagSeverity::Error,
            title_ru: "Полноэкранная игра перекрыла композитор Windows (DXGI_STATUS_OCCLUDED)".into(),
            title_en: "Fullscreen game is occluding Windows compositor (DXGI_STATUS_OCCLUDED)".into(),
            detail_ru: "Игра заняла экран в эксклюзивном режиме без DWM-композиции. Проверьте, что в Windows включена «Оптимизация во весь экран» (FSO), либо попробуйте «Режим совместимости» или «Оконный без рамки» в DBD.".into(),
            detail_en: "The game took legacy exclusive fullscreen without DWM composition. Ensure Windows Fullscreen Optimizations (FSO) is enabled, or try Compatibility Mode / Borderless Windowed in DBD.".into(),
            fix: Some(if inp.fso.hkcu_dbd_fso_disabled {
                DiagFixAction::RepairHkcuDbdFso
            } else {
                DiagFixAction::EnableCompatLegacyMode
            }),
        });
    } else if inp.host.backend == OverlayBackendKind::LegacyLayeredFallback {
        checks.push(DiagCheck {
            code: "DCOMP_FALLBACK",
            severity: DiagSeverity::Warn,
            title_ru: "Активен резервный режим отрисовки (DirectComposition недоступен)".into(),
            title_en: "Running in fallback layered mode (DirectComposition unavailable)".into(),
            detail_ru: format!(
                "Оверлей автоматически переключился на резервный движок слоёв (код 0x{:08X}), чтобы не пропадать. Попробуйте перезапустить оверлеи после восстановления драйвера GPU.",
                inp.host.last_present_hr as u32
            ),
            detail_en: format!(
                "Overlay automatically switched to legacy layered fallback (hr=0x{:08X}) to stay visible. Try restarting overlays once the GPU driver settles.",
                inp.host.last_present_hr as u32
            ),
            fix: Some(DiagFixAction::RestartOverlays),
        });
    } else if !inp.host.dcomp_healthy && inp.host.backend == OverlayBackendKind::UnifiedDComp {
        checks.push(DiagCheck {
            code: "DCOMP_UNHEALTHY",
            severity: DiagSeverity::Error,
            title_ru: "Сбой графического контекста DirectComposition".into(),
            title_en: "DirectComposition GPU device state is invalid".into(),
            detail_ru: "Видеодрайвер или DWM сбросил поверхность оверлея. Нажмите «Перезапустить оверлеи» для пересборки.".into(),
            detail_en: "GPU driver or DWM reset the overlay surface. Click 'Restart Overlays' to rebuild it immediately.".into(),
            fix: Some(DiagFixAction::RestartOverlays),
        });
    } else if inp.host.visible_gameplay_count > 0 && inp.host.unhealthy_hwnd_count > 0 {
        let (title_ru, title_en, detail_ru, detail_en) = if inp.host.os_hwnd_cloaked {
            (
                "Окно оверлея скрыто DWM (другой виртуальный рабочий стол)",
                "Overlay window is DWM-cloaked (another virtual desktop)",
                "Оверлей попытался автоматически вернуться на текущий рабочий стол, но Windows всё ещё скрывает окно. Нажмите «Перезапустить оверлеи».",
                "Automatic uncloak recovery did not clear DWM cloaking (for example after a virtual desktop switch). Click 'Restart Overlays' to recreate it on this desktop.",
            )
        } else {
            (
                "Окно оверлея потеряло статус «Поверх всех окон» или видимость",
                "Overlay window lost Topmost status or OS visibility",
                "Windows скрыла или опустила окно оверлея под другие окна. Автовосстановление повторит попытку, либо нажмите «Перезапустить оверлеи».",
                "Windows hid or demoted an active overlay window below other windows. Auto-recovery will retry, or click 'Restart Overlays' now.",
            )
        };
        checks.push(DiagCheck {
            code: "HWND_STATE_DRIFT",
            severity: DiagSeverity::Warn,
            title_ru: title_ru.into(),
            title_en: title_en.into(),
            detail_ru: detail_ru.into(),
            detail_en: detail_en.into(),
            fix: Some(DiagFixAction::RestartOverlays),
        });
    }

    // 3. Placement checks: auto-recovered off-screen OR sitting on another monitor / outside game
    let recovered_count = placements
        .iter()
        .filter(|p| {
            matches!(
                p.status,
                PlacementStatus::RecoveredFromOffScreen | PlacementStatus::RecoveredOutsideGame
            )
        })
        .count();
    let other_mon_count = placements
        .iter()
        .filter(|p| p.status == PlacementStatus::OnOtherMonitorOrOutsideGame)
        .count();
    let has_live_dbd_win =
        inp.dbd.process_kind == DbdProcessKind::Shipping && inp.dbd.window.is_some();
    if recovered_count > 0 {
        let (gw, gh) = dbd_or_primary_res(&inp.dbd, &inp.monitors);
        checks.push(DiagCheck {
            code: "PLACEMENT_AUTO_RECOVERED",
            severity: DiagSeverity::Info,
            title_ru: format!("Позиция {recovered_count} оверлеев автоматически возвращена на экран ({gw}×{gh})"),
            title_en: format!("{recovered_count} overlay(s) auto-contained into {gw}×{gh}"),
            detail_ru: "Сохранённые координаты выходили за пределы текущего разрешения. Оверлеи временно показаны внутри окна игры без перезаписи ваших настроек.".into(),
            detail_en: "Saved coordinates were outside the current screen/game resolution. Overlays are temporarily contained inside the game without overwriting your settings.".into(),
            fix: has_live_dbd_win.then_some(DiagFixAction::BringOverlaysIntoGame),
        });
    }
    if other_mon_count > 0 {
        checks.push(DiagCheck {
            code: "PLACEMENT_OUTSIDE_GAME",
            severity: DiagSeverity::Warn,
            title_ru: format!("{other_mon_count} оверлеев расположены вне окна игры (на другом мониторе)"),
            title_en: format!("{other_mon_count} overlay(s) are positioned outside the game window"),
            detail_ru: if has_live_dbd_win {
                "Если оверлей раньше настраивался на более высоком разрешении (например, 1920×1080 → 1280×720), он мог оказаться на соседнем мониторе. Нажмите «Перенести в окно игры».".into()
            } else {
                "Разверните окно Dead by Daylight, чтобы перенести эти оверлеи точно внутрь окна игры.".into()
            },
            detail_en: if has_live_dbd_win {
                "If positioned at a higher resolution (e.g. 1920×1080 → 1280×720), an overlay can spill onto another monitor. Click 'Move Into Game Window' to pull only affected overlays back into DBD.".into()
            } else {
                "Restore the Dead by Daylight window first so overlays can be moved cleanly into the game window.".into()
            },
            fix: has_live_dbd_win.then_some(DiagFixAction::BringOverlaysIntoGame),
        });
    }

    // 4. DBD process / window detection status
    match inp.dbd.process_kind {
        DbdProcessKind::None => {
            checks.push(DiagCheck {
                code: "DBD_NOT_RUNNING",
                severity: DiagSeverity::Info,
                title_ru: "Dead by Daylight сейчас не запущена".into(),
                title_en: "Dead by Daylight is not currently running".into(),
                detail_ru: "Оверлей автоматически подключится, как только вы запустите игру (порядок запуска не важен).".into(),
                detail_en: "The overlay will attach automatically as soon as you launch DBD (launch order does not matter).".into(),
                fix: None,
            });
        }
        DbdProcessKind::LauncherOnly => {
            checks.push(DiagCheck {
                code: "DBD_LAUNCHER_ONLY",
                severity: DiagSeverity::Info,
                title_ru: "Обнаружен только лаунчер/EAC (DeadByDaylight.exe)".into(),
                title_en: "Only DBD launcher/EAC detected (DeadByDaylight.exe)".into(),
                detail_ru: "Ждём запуска основного окна игры DeadByDaylight-Win64-Shipping.exe — подключение произойдёт автоматически.".into(),
                detail_en: "Waiting for the main game window (DeadByDaylight-Win64-Shipping.exe) — attachment happens automatically.".into(),
                fix: None,
            });
        }
        DbdProcessKind::Shipping if inp.dbd.window.is_none() => {
            let (title_ru, title_en, detail_ru, detail_en) = if inp.dbd.is_minimized {
                (
                    "Окно Dead by Daylight сейчас свёрнуто",
                    "Dead by Daylight window is currently minimized",
                    "Разверните игру — оверлеи автоматически восстановятся поверх окна.",
                    "Restore the game window — overlays will automatically re-appear on top.",
                )
            } else {
                (
                    "Процесс DBD найден, но окно игры временно недоступно",
                    "DBD process is running, but game window is temporarily unavailable",
                    "Возможно, игра переключает видеорежим или сворачивается. Если окно не находится, попробуйте перезапустить оверлеи.",
                    "The game may be switching display mode. If it persists, try restarting overlays.",
                )
            };
            checks.push(DiagCheck {
                code: "DBD_WINDOW_MINIMIZED_OR_HIDDEN",
                severity: DiagSeverity::Info,
                title_ru: title_ru.into(),
                title_en: title_en.into(),
                detail_ru: detail_ru.into(),
                detail_en: detail_en.into(),
                fix: (!inp.dbd.is_minimized).then_some(DiagFixAction::RestartOverlays),
            });
        }
        DbdProcessKind::Shipping => {}
    }

    // 5. Intentional visibility toggles (clearly explained as Info, NEVER false errors!)
    if !any_enabled {
        checks.push(DiagCheck {
            code: "NO_OVERLAYS_ENABLED",
            severity: DiagSeverity::Warn,
            title_ru: "Ни один игровой оверлей сейчас не включён".into(),
            title_en: "No gameplay overlays are currently enabled".into(),
            detail_ru: "В настройках отключены все модули (Карта, Таймер, DS, Перки, Стрик, Прицел). Включите нужные модули или нажмите «Тестовый оверлей» для проверки.".into(),
            detail_en: "All overlay modules are currently turned off. Enable at least one module or use 'Test Overlay' to verify compositing.".into(),
            fix: Some(DiagFixAction::EnableFirstOverlay),
        });
    }
    if inp.cfg.only_when_dbd_active && !inp.dbd.is_foreground {
        checks.push(DiagCheck {
            code: "ONLY_WHEN_DBD_ACTIVE",
            severity: DiagSeverity::Info,
            title_ru: "Оверлеи скрыты, пока окно DBD не в фокусе".into(),
            title_en: "Overlays are hidden while DBD is unfocused".into(),
            detail_ru: "Включена опция «Показывать только в окне DBD». Переключитесь в игру — оверлеи появятся автоматически (кнопка «Тестовый оверлей» работает и на рабочем столе).".into(),
            detail_en: "'Only show when DBD is active' is enabled. Switch focus to DBD for overlays to appear ('Test Overlay' works even on desktop).".into(),
            fix: None,
        });
    }
    if inp.cfg.map.enabled && inp.cfg.map_hidden {
        let reason_ru = if inp.cfg.map_auto_hidden {
            "Карта была автоматически скрыта после окончания прошлого матча и снова появится при загрузке нового матча."
        } else {
            "Карта скрыта вручную (хоткеем или кнопкой). Нажмите «Показать карту», чтобы вернуть её сейчас."
        };
        let reason_en = if inp.cfg.map_auto_hidden {
            "The map was automatically hidden after the previous match ended and will reappear on the next match intro."
        } else {
            "The map is currently manually hidden. Click 'Show Map' to display it now."
        };
        checks.push(DiagCheck {
            code: "MAP_HIDDEN",
            severity: DiagSeverity::Info,
            title_ru: "Оверлей карты сейчас скрыт".into(),
            title_en: "Map overlay is currently hidden".into(),
            detail_ru: reason_ru.into(),
            detail_en: reason_en.into(),
            fix: Some(DiagFixAction::ShowHiddenMap),
        });
    }

    // 5b. Screen capture health, Tab/HUD gating, and zero rendered gameplay layers
    let rt = &inp.runtime;
    let (gw, gh) = dbd_or_primary_res(&inp.dbd, &inp.monitors);
    let dxgi_capture_failed = has_live_dbd_win
        && needs_screen_capture(inp.cfg)
        && !inp.using_dxgi_capture
        && (rt.capture.dxgi_init_failures >= 2
            || rt.capture.dxgi_access_lost_streak >= 2
            || (rt.capture.client_needs_gdi && confirmed_fse)
            || (confirmed_fse
                && inp.dbd.is_foreground
                && !rt.tab_hides_perks
                && rt.match_phase != DiagMatchPhase::Lobby
                && (rt.last_tab_capture_failed
                    || (rt.match_phase == DiagMatchPhase::HudAbsent && rt.hud_absent_ms >= 4000)
                    || (rt.tp_has_match_perks && !rt.tp_any_assigned))));
    let dxgi_currently_stalled = rt.capture.consecutive_timeouts > 0
        || rt.capture.last_live_frame_age_ms.is_none_or(|ms| ms >= 4000);
    let capture_stalled = has_live_dbd_win
        && needs_screen_capture(inp.cfg)
        && inp.using_dxgi_capture
        && ((rt.capture.watchdog_resets >= 2 && dxgi_currently_stalled)
            || (inp.dbd.is_foreground
                && rt.match_phase != DiagMatchPhase::Lobby
                && rt.capture.consecutive_timeouts >= 8
                && rt.capture.last_live_frame_age_ms.is_some_and(|ms| ms >= 4000)));
    let tab_capture_failed =
        has_live_dbd_win && inp.cfg.tp_enabled && rt.last_tab_capture_failed && !rt.tp_any_assigned;

    if dxgi_capture_failed {
        checks.push(DiagCheck {
            code: "CAPTURE_DXGI_FAILED",
            severity: DiagSeverity::Warn,
            title_ru: format!("DXGI-захват экрана недоступен ({gw}×{gh})"),
            title_en: format!("DXGI screen capture is unavailable ({gw}×{gh})"),
            detail_ru: "Захват переключился в резервный режим GDI, который в Fullscreen/DX12 часто возвращает чёрный кадр. Из-за этого не определяются игровой HUD, таблица Tab, DS и порчи. Нажмите «Перезапустить оверлеи» или переключите DBD в «Оконный без рамки».".into(),
            detail_en: "Screen capture fell back to GDI, which often captures black frames in DX12 Fullscreen. This prevents HUD detection, Tab perk reading, DS timers, and Hex OCR. Click 'Restart Overlays' or switch DBD to Borderless Windowed.".into(),
            fix: Some(DiagFixAction::RestartOverlays),
        });
    } else if capture_stalled {
        checks.push(DiagCheck {
            code: "CAPTURE_STALLED",
            severity: DiagSeverity::Warn,
            title_ru: "Захват кадров DXGI завис или перестал обновляться".into(),
            title_en: "DXGI frame capture stalled or stopped receiving frames".into(),
            detail_ru: "Windows DXGI Desktop Duplication не отдаёт свежие кадры игры (обычно после смены разрешения, Alt+Tab или конфликта с записью экрана). Нажмите «Перезапустить оверлеи» для сброса захвата.".into(),
            detail_en: "Windows DXGI Desktop Duplication stopped delivering fresh frames from DBD (typically after a display switch, Alt+Tab, or capture contention). Click 'Restart Overlays' to reset the capture session.".into(),
            fix: Some(DiagFixAction::RestartOverlays),
        });
    }
    if tab_capture_failed {
        checks.push(DiagCheck {
            code: "CAPTURE_TAB_FAILED",
            severity: DiagSeverity::Warn,
            title_ru: "Последний захват таблицы Tab вернул пустой или повреждённый кадр".into(),
            title_en: "Last Tab scoreboard capture returned an invalid or empty frame".into(),
            detail_ru: "Из-за сбоя захвата перки тиммейтов из таблицы Tab не считались. Нажмите «Перезапустить оверлеи» и снова откройте Tab в матче (либо переключите DBD в «Оконный без рамки»).".into(),
            detail_en: "Teammate perks could not be read because the Tab frame was invalid or blank. Click 'Restart Overlays' and tap Tab in-match again (or switch DBD to Borderless Windowed).".into(),
            fix: Some(DiagFixAction::RestartOverlays),
        });
    }

    let perks_waiting_hud_bind = has_live_dbd_win
        && inp.cfg.tp_enabled
        && !rt.tab_hides_perks
        && rt.match_phase != DiagMatchPhase::Lobby
        && rt.tp_has_match_perks
        && !rt.tp_any_assigned;
    if perks_waiting_hud_bind {
        checks.push(DiagCheck {
            code: "PERKS_WAITING_FOR_HUD_BIND",
            severity: DiagSeverity::Warn,
            title_ru: "Перки из Tab считаны, но не привязаны к портретам HUD".into(),
            title_en: "Tab perks were read, but are not yet bound to HUD portraits".into(),
            detail_ru: format!(
                "Таблица Tab прочитана, однако слоты выживших в {gw}×{gh} (масштаб HUD {}%, найдено портретов: {}) не привязались. Проверьте совпадение масштаба HUD с DBD, убедитесь что левый HUD не перекрыт и захват экрана работает.",
                inp.cfg.hud_scale_pct, rt.tp_hud_known_slots
            ),
            detail_en: format!(
                "The Tab scoreboard was read, but survivor slots at {gw}×{gh} (HUD scale {}%, detected portraits: {}) haven't bound yet. Verify HUD scale matches DBD and ensure the left HUD isn't occluded or black-captured.",
                inp.cfg.hud_scale_pct, rt.tp_hud_known_slots
            ),
            fix: None,
        });
    }

    let tp_hud_gone = rt.match_phase == DiagMatchPhase::Lobby
        || (rt.match_phase == DiagMatchPhase::HudAbsent
            && (rt.hud_absent_ms >= 1500 || rt.hud_absent_over_grace));
    let tp_should_vis = inp.cfg.tp_enabled
        && !rt.tab_hides_perks
        && (rt.tp_is_demo || (rt.tp_any_assigned && !tp_hud_gone));
    let ds_always_vis = inp.cfg.ds.enabled
        && inp.cfg.ds_always_show_slots
        && !rt.tab_hides_perks
        && !tp_hud_gone;
    let overlays_should_render_context = any_enabled
        && has_live_dbd_win
        && (inp.dbd.is_foreground || !inp.cfg.only_when_dbd_active || inp.cfg.edit_mode);
    let perks_waiting_tab = has_live_dbd_win
        && inp.cfg.tp_enabled
        && !rt.tab_hides_perks
        && !rt.tp_has_match_perks
        && !rt.tp_is_demo
        && !tab_capture_failed
        && rt.match_phase == DiagMatchPhase::InMatch;
    if overlays_should_render_context && inp.host.visible_gameplay_count == 0 {
        let mut explained_zero =
            dxgi_capture_failed || capture_stalled || tab_capture_failed || perks_waiting_hud_bind;

        if rt.tab_hides_perks && (inp.cfg.tp_enabled || inp.cfg.ds.enabled) {
            explained_zero = true;
            checks.push(DiagCheck {
                code: "OVERLAY_HIDDEN_BY_TAB",
                severity: DiagSeverity::Info,
                title_ru: "Оверлеи временно скрыты из-за открытой таблицы Tab".into(),
                title_en: "Overlays are temporarily hidden while Tab scoreboard is open".into(),
                detail_ru: "Перки тиммейтов и DS автоматически скрываются, пока открыт экран Tab, чтобы не перекрывать таблицу. Закройте Tab — оверлеи сразу вернутся.".into(),
                detail_en: "Teammate Perks and DS automatically hide while the Tab screen is open so they don't cover the scoreboard. Close Tab and they will reappear immediately.".into(),
                fix: None,
            });
        }

        if perks_waiting_tab {
            explained_zero = true;
            checks.push(DiagCheck {
                code: "PERKS_WAITING_FOR_TAB",
                severity: DiagSeverity::Info,
                title_ru: "Перки тиммейтов ждут открытия таблицы Tab в матче".into(),
                title_en: "Teammate Perks are waiting for a Tab scoreboard read".into(),
                detail_ru: "Игровой HUD обнаружен, но перки для текущего матча ещё не считаны. Откройте Tab в матче на мгновение — иконки появятся рядом с портретами тиммейтов.".into(),
                detail_en: "Match HUD is detected, but perks haven't been read for this match yet. Tap Tab briefly during the match so perk icons appear beside teammate portraits.".into(),
                fix: None,
            });
        }

        if (inp.cfg.tp_enabled || inp.cfg.ds.enabled || inp.cfg.pablo_hex_tracker)
            && !rt.tab_hides_perks
            && !tp_should_vis
            && rt.match_phase != DiagMatchPhase::InMatch
        {
            explained_zero = true;
            let (sev, title_ru, title_en, detail_ru, detail_en) = match rt.match_phase {
                DiagMatchPhase::Lobby => (
                    DiagSeverity::Info,
                    "Игровой HUD скрыт (лобби, меню или итоги матча DBD)".to_owned(),
                    "Gameplay HUD not visible (DBD lobby, menu, or tally screen)".to_owned(),
                    "Оверлеи, привязанные к HUD (Перки тиммейтов, DS, Порчи), скрыты вне матча и появятся автоматически после старта игры.".to_owned(),
                    "HUD-bound overlays (Teammate Perks, DS, Hexes) stay hidden outside matches and appear automatically once gameplay starts.".to_owned(),
                ),
                DiagMatchPhase::HudAbsent if rt.hud_absent_ms >= 4000 => (
                    DiagSeverity::Warn,
                    format!("Игровой HUD не определяется уже {:.1}с ({gw}×{gh})", rt.hud_absent_ms as f64 / 1000.0),
                    format!("Gameplay HUD has not been detected for {:.1}s ({gw}×{gh})", rt.hud_absent_ms as f64 / 1000.0),
                    format!(
                        "Оверлеи Перков и DS автоматически скрываются при исчезновении HUD. Если вы находитесь в матче (не в меню Esc и без открытого Tab), проверьте масштаб HUD ({}%) и работу захвата экрана.",
                        inp.cfg.hud_scale_pct
                    ),
                    format!(
                        "Teammate Perks and DS automatically hide when the gameplay HUD disappears. If you are inside a match (not in Esc menu and Tab is closed), verify HUD scale ({}%) and screen capture.",
                        inp.cfg.hud_scale_pct
                    ),
                ),
                DiagMatchPhase::HudAbsent => (
                    DiagSeverity::Info,
                    "Игровой HUD временно отсутствует (меню Esc, загрузка или анимация)".to_owned(),
                    "Gameplay HUD is temporarily absent (Esc menu, loading, or cutscene)".to_owned(),
                    "HUD-оверлеи (Перки, DS) автоматически скрываются, пока на экране нет панели выживших, и вернутся сразу при появлении HUD.".to_owned(),
                    "HUD-bound overlays (Perks, DS) hide automatically while survivor portraits are off-screen and return as soon as the HUD reappears.".to_owned(),
                ),
                DiagMatchPhase::Unknown => {
                    let warn = rt.tp_has_match_perks
                        || tab_capture_failed
                        || dxgi_capture_failed
                        || capture_stalled;
                    (
                        if warn { DiagSeverity::Warn } else { DiagSeverity::Info },
                        format!("Игровой HUD ещё не обнаружен ({gw}×{gh})"),
                        format!("Gameplay HUD has not been detected yet ({gw}×{gh})"),
                        format!(
                            "Включённые HUD-оверлеи (Перки тиммейтов / DS / Порчи) скрыты, пока не найден игровой HUD. В меню/лобби или при открытом Tab это нормально; если вы уже в матче — проверьте масштаб HUD ({}%) и захват экрана (DXGI/FSO).",
                            inp.cfg.hud_scale_pct
                        ),
                        format!(
                            "Enabled HUD overlays (Teammate Perks / DS / Hexes) stay hidden until the match HUD is detected. This is normal in menus, lobby, or with Tab open; if you are already in-match, verify HUD scale ({}%) and screen capture (DXGI/FSO).",
                            inp.cfg.hud_scale_pct
                        ),
                    )
                }
                DiagMatchPhase::InMatch => unreachable!(),
            };
            checks.push(DiagCheck {
                code: "HUD_NOT_DETECTED",
                severity: sev,
                title_ru,
                title_en,
                detail_ru,
                detail_en,
                fix: None,
            });
        }

        let expected_visible_now = inp.cfg.edit_mode
            || has_always_visible_overlay(inp.cfg)
            || ds_always_vis
            || tp_should_vis;
        if expected_visible_now {
            explained_zero = true;
            checks.push(DiagCheck {
                code: "ZERO_RENDERED_LAYERS",
                severity: DiagSeverity::Warn,
                title_ru: format!("Активные оверлеи включены, но отрисовано 0 игровых слоёв ({gw}×{gh})"),
                title_en: format!("Active overlays are enabled, but 0 gameplay layers are rendered ({gw}×{gh})"),
                detail_ru: "Композитор сейчас не рисует ни одного игрового слоя, хотя как минимум один модуль должен быть виден поверх DBD. Нажмите «Перезапустить оверлеи» или проверьте видимость кнопкой «Тестовый оверлей (6с)».".into(),
                detail_en: "The overlay host currently reports 0 visible gameplay layers even though at least one enabled overlay should be drawn over DBD. Click 'Restart Overlays' or verify compositing with 'Test Overlay (6s)'.".into(),
                fix: Some(DiagFixAction::RestartOverlays),
            });
        }

        if !explained_zero {
            checks.push(DiagCheck {
                code: "NO_ACTIVE_OVERLAY_LAYERS",
                severity: DiagSeverity::Info,
                title_ru: format!("Сейчас нет активных игровых слоёв ({gw}×{gh})"),
                title_en: format!("No gameplay overlay layers are active right now ({gw}×{gh})"),
                detail_ru: "Включённые модули (DS, Порчи, Перки или SWF) появляются только при событии в матче и скрываются при открытом Tab или отсутствии HUD. Чтобы проверить видимость поверх DBD прямо сейчас, нажмите «Тестовый оверлей (6с)».".into(),
                detail_en: "Enabled modules (DS, Hexes, Perks, or SWF) appear only when triggered in-match and hide when Tab is open or HUD is absent. Click 'Test Overlay (6s)' to test visibility over DBD right now.".into(),
                fix: None,
            });
        }
    } else if has_live_dbd_win {
        // Reached either when another overlay is visible (`visible_gameplay_count > 0`) OR when
        // DBD is unfocused with `only_when_dbd_active=true`. Surface missing Teammate Perks layer,
        // open Tab, missing Tab read, and prolonged HUD loss with focus-accurate wording.
        if overlays_should_render_context && tp_should_vis && !inp.host.tp_layer_visible {
            checks.push(DiagCheck {
                code: "ZERO_RENDERED_LAYERS",
                severity: DiagSeverity::Warn,
                title_ru: format!("Слой перков тиммейтов не отрисован ({gw}×{gh})"),
                title_en: format!("Teammate Perks overlay layer is not rendered ({gw}×{gh})"),
                detail_ru: "Перки тиммейтов готовы к показу, но хост оверлеев сейчас не выводит их слой поверх DBD. Нажмите «Перезапустить оверлеи» или проверьте видимость кнопкой «Тестовый оверлей (6с)».".into(),
                detail_en: "Teammate Perks should be visible, but the overlay host is not currently drawing their layer over DBD. Click 'Restart Overlays' or verify compositing with 'Test Overlay (6s)'.".into(),
                fix: Some(DiagFixAction::RestartOverlays),
            });
        }
        if overlays_should_render_context && rt.tab_hides_perks && (inp.cfg.tp_enabled || inp.cfg.ds.enabled) {
            checks.push(DiagCheck {
                code: "OVERLAY_HIDDEN_BY_TAB",
                severity: DiagSeverity::Info,
                title_ru: "Оверлеи временно скрыты из-за открытой таблицы Tab".into(),
                title_en: "Overlays are temporarily hidden while Tab scoreboard is open".into(),
                detail_ru: "Перки тиммейтов и DS автоматически скрываются, пока открыт экран Tab, чтобы не перекрывать таблицу. Закройте Tab — оверлеи сразу вернутся.".into(),
                detail_en: "Teammate Perks and DS automatically hide while the Tab screen is open so they don't cover the scoreboard. Close Tab and they will reappear immediately.".into(),
                fix: None,
            });
        }
        if perks_waiting_tab {
            let (detail_ru, detail_en) = if inp.dbd.is_foreground {
                (
                    "Игровой HUD обнаружен, но перки для текущего матча ещё не считаны. Откройте Tab в матче на мгновение — иконки появятся рядом с портретами тиммейтов.".into(),
                    "Match HUD is detected, but perks haven't been read for this match yet. Tap Tab briefly during the match so perk icons appear beside teammate portraits.".into(),
                )
            } else {
                (
                    "Игровой HUD обнаружен, но перки для текущего матча ещё не считаны. Вернитесь в DBD и откройте Tab на мгновение.".into(),
                    "Match HUD is detected, but perks haven't been read for this match yet. Switch back to DBD and tap Tab briefly.".into(),
                )
            };
            checks.push(DiagCheck {
                code: "PERKS_WAITING_FOR_TAB",
                severity: DiagSeverity::Info,
                title_ru: "Перки тиммейтов ждут открытия таблицы Tab в матче".into(),
                title_en: "Teammate Perks are waiting for a Tab scoreboard read".into(),
                detail_ru,
                detail_en,
                fix: None,
            });
        } else if (inp.cfg.tp_enabled || inp.cfg.ds.enabled || inp.cfg.pablo_hex_tracker)
            && !rt.tab_hides_perks
            && rt.match_phase == DiagMatchPhase::HudAbsent
            && rt.hud_absent_ms >= 4000
        {
            let secs = rt.hud_absent_ms as f64 / 1000.0;
            let (title_ru, title_en, detail_ru, detail_en) = if inp.dbd.is_foreground {
                (
                    format!("Игровой HUD не определяется уже {secs:.1}с ({gw}×{gh})"),
                    format!("Gameplay HUD has not been detected for {secs:.1}s ({gw}×{gh})"),
                    format!(
                        "Оверлеи Перков и DS автоматически скрываются при исчезновении HUD. Если вы находитесь в матче (не в меню Esc и без открытого Tab), проверьте масштаб HUD ({}%) и работу захвата экрана.",
                        inp.cfg.hud_scale_pct
                    ),
                    format!(
                        "Teammate Perks and DS automatically hide when the gameplay HUD disappears. If you are inside a match (not in Esc menu and Tab is closed), verify HUD scale ({}%) and screen capture.",
                        inp.cfg.hud_scale_pct
                    ),
                )
            } else {
                (
                    format!("Игровой HUD не определялся {secs:.1}с до сворачивания ({gw}×{gh})"),
                    format!("Gameplay HUD was undetected for {secs:.1}s before losing focus ({gw}×{gh})"),
                    format!(
                        "Оверлеи Перков и DS скрываются при отсутствии HUD. Если вы были в матче (не в Esc и без Tab), проверьте масштаб HUD ({}%) и захват экрана.",
                        inp.cfg.hud_scale_pct
                    ),
                    format!(
                        "Teammate Perks and DS hide when the gameplay HUD disappears. If you were in-match (not in Esc menu and Tab closed), verify HUD scale ({}%) and screen capture.",
                        inp.cfg.hud_scale_pct
                    ),
                )
            };
            checks.push(DiagCheck {
                code: "HUD_NOT_DETECTED",
                severity: DiagSeverity::Warn,
                title_ru,
                title_en,
                detail_ru,
                detail_en,
                fix: None,
            });
        }
    }

    // 6. DBD GameUserSettings.ini HUD/UI scale mismatch (breaks HUD OCR/DS/Perks alignment!)
    if let Some(ini) = inp.dbd_ini {
        if (ini.hud_scale_pct - inp.cfg.hud_scale_pct).abs() >= 3
            || (ini.ui_scale_pct - inp.cfg.ui_scale_pct).abs() >= 3
        {
            checks.push(DiagCheck {
                code: "DBD_INI_SCALE_MISMATCH",
                severity: DiagSeverity::Warn,
                title_ru: "Масштаб HUD/UI в приложении не совпадает с настройками DBD".into(),
                title_en: "App HUD/UI scale does not match DBD GameUserSettings.ini".into(),
                detail_ru: format!(
                    "В DBD: HUD {}% / UI {}%, в приложении: HUD {}% / UI {}%. Это может сбивать авто-определение DS и перков тиммейтов.",
                    ini.hud_scale_pct, ini.ui_scale_pct, inp.cfg.hud_scale_pct, inp.cfg.ui_scale_pct
                ),
                detail_en: format!(
                    "DBD has HUD {}% / UI {}%, while app is set to HUD {}% / UI {}%. This can misalign DS and Teammate Perks detection.",
                    ini.hud_scale_pct, ini.ui_scale_pct, inp.cfg.hud_scale_pct, inp.cfg.ui_scale_pct
                ),
                fix: Some(DiagFixAction::SyncDbdIniScales),
            });
        }
    }

    // 7. Overlay error / Config recovery status / Exclude from capture notice
    if let Some(err) = inp.overlay_error.filter(|e| !e.trim().is_empty()) {
        let is_capture_err = err.contains("видимость в записи") || err.to_lowercase().contains("capture");
        checks.push(DiagCheck {
            code: "OVERLAY_RUNTIME_ERROR",
            severity: DiagSeverity::Warn,
            title_ru: "Предупреждение оконного композитора".into(),
            title_en: "Overlay compositor warning".into(),
            detail_ru: err.to_owned(),
            detail_en: err.to_owned(),
            fix: Some(if is_capture_err && inp.cfg.exclude_from_capture {
                DiagFixAction::DisableExcludeFromCapture
            } else {
                DiagFixAction::RestartOverlays
            }),
        });
    }
    if inp.cfg.exclude_from_capture && !crate::overlay::supports_exclude_from_capture_os() {
        checks.push(DiagCheck {
            code: "CAPTURE_EXCLUSION_OS_UNSUPPORTED",
            severity: DiagSeverity::Warn,
            title_ru: "«Скрыть от записи» не поддерживается вашей сборкой Windows".into(),
            title_en: "'Exclude from Capture' is unsupported on this Windows build".into(),
            detail_ru: "Требуется Windows 10 2004 (Build 19041) или новее. Рекомендуется отключить эту опцию.".into(),
            detail_en: "Requires Windows 10 2004 (Build 19041) or newer. Disabling this toggle is recommended.".into(),
            fix: Some(DiagFixAction::DisableExcludeFromCapture),
        });
    }
    match inp.config_health.health {
        ConfigLoadHealth::RecoveredFromBackup => {
            checks.push(DiagCheck {
                code: "CONFIG_RECOVERED_BACKUP",
                severity: DiagSeverity::Info,
                title_ru: "Настройки автоматически восстановлены из резервной копии".into(),
                title_en: "Settings were automatically restored from backup".into(),
                detail_ru: "После сбоя или обновления основной файл settings.json был повреждён — приложение восстановило вашу резервную копию settings.json.bak.".into(),
                detail_en: "After an interrupted save or update, settings.json was damaged — the app automatically restored your backup (settings.json.bak).".into(),
                fix: None,
            });
        }
        ConfigLoadHealth::RecoveredPartial => {
            checks.push(DiagCheck {
                code: "CONFIG_RECOVERED_PARTIAL",
                severity: DiagSeverity::Info,
                title_ru: "Часть полей settings.json была восстановлена после обновления".into(),
                title_en: "Some settings.json fields were safely migrated after update".into(),
                detail_ru: "Все корректные настройки сохранены, повреждённые поля заменены значениями по умолчанию.".into(),
                detail_en: "All valid user settings were preserved; only invalid fields fell back to defaults.".into(),
                fix: None,
            });
        }
        ConfigLoadHealth::DefaultsFallback => {
            let (detail_ru, detail_en) = if inp.config_health.corrupt_preserved {
                (
                    "Повреждённый файл сохранён отдельно как settings.json.corrupt.",
                    "The damaged file was preserved separately as settings.json.corrupt.",
                )
            } else {
                (
                    "Резервная копия недоступна — использованы значения по умолчанию.",
                    "No valid backup was available — defaults are currently active.",
                )
            };
            checks.push(DiagCheck {
                code: "CONFIG_DEFAULTS_FALLBACK",
                severity: DiagSeverity::Warn,
                title_ru: "Файл настроек повреждён и сброшен к значениям по умолчанию".into(),
                title_en: "Settings file was unreadable and fell back to defaults".into(),
                detail_ru: detail_ru.into(),
                detail_en: detail_en.into(),
                fix: None,
            });
        }
        ConfigLoadHealth::ReadIoErrorFallback => {
            checks.push(DiagCheck {
                code: "CONFIG_READ_IO_ERROR",
                severity: DiagSeverity::Error,
                title_ru: "Временная ошибка чтения settings.json — автосохранение приостановлено".into(),
                title_en: "Temporary settings.json read error — auto-save paused".into(),
                detail_ru: "При запуске основной settings.json был временно заблокирован (например, антивирусом или обновлением). Автосохранение заблокировано, чтобы не перезаписать ваши актуальные настройки резервной копией или сбросом. Нажмите «Перечитать настройки».".into(),
                detail_en: "Primary settings.json was temporarily locked or unreadable at startup (e.g. antivirus or updater handoff). Auto-saving is paused so older backups or defaults cannot overwrite your primary settings. Click 'Reload Settings'.".into(),
                fix: Some(DiagFixAction::ReloadSettings),
            });
        }
        ConfigLoadHealth::Ok | ConfigLoadHealth::FreshDefaults => {}
    }
    if let Some(save_err) = inp.config_save_error.filter(|e| !e.trim().is_empty()) {
        if inp.config_health.health != ConfigLoadHealth::ReadIoErrorFallback {
            checks.push(DiagCheck {
                code: "CONFIG_SAVE_ERROR",
                severity: DiagSeverity::Warn,
                title_ru: "Не удалось сохранить файл настроек".into(),
                title_en: "Could not save settings file".into(),
                detail_ru: format!("Проверьте права доступа к папке %APPDATA%\\DBDOverlaySuite ({save_err})."),
                detail_en: format!("Check write permissions for %APPDATA%\\DBDOverlaySuite ({save_err})."),
                fix: Some(DiagFixAction::RelaunchAsAdmin),
            });
        }
    }

    if checks.is_empty() {
        let (title_ru, title_en, detail_ru, detail_en) = if confirmed_fse {
            (
                "Ошибок API и настроек не найдено (видимость поверх FSE проверяется тестом)",
                "No API/config errors (verify FSE visibility with Test Overlay)",
                "В DirectX Fullscreen Exclusive Windows API (Present = S_OK) не может гарантировать физическое отображение поверх игры, если драйвер GPU или политика обходят FSO. Нажмите «Тестовый оверлей (6с)» и переключитесь в DBD — если зелёный баннер не виден, проверьте FSO, включите «Режим совместимости» или переключите DBD в «Оконный без рамки».",
                "In DirectX Fullscreen Exclusive, Windows API (Present = S_OK) cannot guarantee physical visibility if a GPU driver or policy bypasses FSO. Click 'Test Overlay (6s)' and switch into DBD — if the green banner is invisible, verify FSO, try Compatibility Mode, or switch DBD to Borderless Windowed.",
            )
        } else {
            (
                "Композитор и настройки в норме",
                "Compositor & settings look healthy",
                "Ошибок в API/DWM, координатах и Windows FSO не обнаружено. Чтобы убедиться, что оверлей физически отображается поверх игры, нажмите «Тестовый оверлей (6с)» и переключитесь в DBD.",
                "No API/DWM, coordinate, or Windows FSO issues detected. To confirm physical visibility over gameplay, click 'Test Overlay (6s)' and switch into DBD.",
            )
        };
        checks.push(DiagCheck {
            code: "ALL_OK",
            severity: DiagSeverity::Ok,
            title_ru: title_ru.into(),
            title_en: title_en.into(),
            detail_ru: detail_ru.into(),
            detail_en: detail_en.into(),
            fix: None,
        });
    }

    // Stable-sort highest severity first (Error > Warn > Info > Ok) so both Settings Diagnostics
    // and the OverlayTools "Overlay Not Showing?" modal always lead with the most critical issue.
    checks.sort_by_key(|c| std::cmp::Reverse(c.severity));

    let overall = checks
        .iter()
        .map(|c| c.severity)
        .max()
        .unwrap_or(DiagSeverity::Ok);

    DiagReport {
        app_version: inp.app_version,
        launch_mode: inp.launch_mode,
        ui_theme: inp.cfg.ui_theme,
        ui_lang: inp.cfg.ui_lang,
        system: inp.system.clone(),
        monitors: inp.monitors.clone(),
        dbd: inp.dbd,
        dbd_ini_summary: inp.dbd_ini,
        fso: inp.fso,
        host: inp.host.clone(),
        runtime: inp.runtime,
        placements,
        config_health: inp.config_health,
        only_when_dbd_active: inp.cfg.only_when_dbd_active,
        obs_capture_mode: inp.cfg.obs_capture_mode,
        exclude_from_capture: inp.cfg.exclude_from_capture,
        optical_enabled: inp.cfg.optical_streak && inp.cfg.ui_theme.is_glass(),
        edit_mode: inp.cfg.edit_mode,
        using_dxgi_capture: inp.using_dxgi_capture,
        app_hud_scale_pct: inp.cfg.hud_scale_pct,
        app_ui_scale_pct: inp.cfg.ui_scale_pct,
        overall,
        checks,
    }
}

fn dbd_or_primary_res(dbd: &DbdWindowTelemetry, monitors: &[MonitorSnap]) -> (i32, i32) {
    if let Some(w) = dbd.window {
        return (w.width, w.height);
    }
    if let Some(m) = monitors.iter().find(|m| m.primary).or_else(|| monitors.first()) {
        return (m.width, m.height);
    }
    (1920, 1080)
}

/// Collects a fresh live Diagnostics report from OS state, DBD window/INI, registry FSO,
/// and `OverlayHostTelemetry` (intended for on-demand refresh every ~2s when Diagnostics UI is open).
pub fn collect_live_diagnostics(
    cfg: &Config,
    host: OverlayHostTelemetry,
    runtime: RuntimeDiagSnapshot,
    using_dxgi_capture: bool,
    overlay_error: Option<&str>,
    config_save_error: Option<&str>,
    app_elevated: bool,
) -> DiagReport {
    let monitors = cached_monitor_rects();
    let dbd = dbd_window_telemetry(&monitors);
    let dbd_ini = crate::config::read_local_dbd_ini().ok().map(|ini| IniDiagSnapshot {
        fullscreen_mode: ini.fullscreen_mode,
        resolution: ini.resolution,
        hud_scale_pct: ini.effective_hud_scale(),
        ui_scale_pct: ini.effective_ui_scale(),
    });
    let fso = probe_fso_settings();
    let system = probe_system_env(app_elevated);
    let placements = recorded_placements_snapshot();
    evaluate_diagnostics(&DiagInputs {
        app_version: crate::updater::VERSION,
        launch_mode: crate::launch_mode(),
        cfg,
        config_health: last_config_load_summary(),
        system,
        monitors,
        dbd,
        dbd_ini,
        fso,
        host,
        runtime,
        placements,
        using_dxgi_capture,
        overlay_error,
        config_save_error,
    })
}

/// Explicitly pulls ONLY currently enabled overlays whose evaluated placement falls outside the
/// freshly verified live **Shipping** DBD window back inside `live_dbd` (using real rendered
/// dimensions where available and preserving `-1` automatic coordinate sentinels on non-custom axes).
/// Refuses to mutate `cfg` when DBD is closed, minimized, cloaked, or only showing the launcher.
pub fn bring_outside_overlays_into_game(
    cfg: &mut Config,
    live_dbd: &DbdWindowTelemetry,
    monitors: &[MonitorSnap],
    recorded: &[RecordedPlacement],
) -> Result<usize, &'static str> {
    if live_dbd.process_kind != DbdProcessKind::Shipping || live_dbd.is_minimized || live_dbd.is_cloaked {
        return Err("DBD_SHIPPING_WINDOW_REQUIRED");
    }
    let Some(dbd_win) = live_dbd.window.filter(|w| w.width > 0 && w.height > 0) else {
        return Err("DBD_SHIPPING_WINDOW_REQUIRED");
    };
    let active_placements = evaluate_configured_placements(cfg, live_dbd, monitors, recorded);
    // Clamp into the VISIBLE intersection of `dbd_win` and real physical monitors so a partially
    // off-screen windowed DBD never receives invisible persisted coordinates!
    let (vx, vy, vw, vh) = visible_game_rect((dbd_win.x, dbd_win.y, dbd_win.width, dbd_win.height), monitors);
    let inset_rect = (
        vx + 8.min(vw / 4),
        vy + 8.min(vh / 4),
        (vw - 16).max(32),
        (vh - 16).max(32),
    );
    let safe_coord = |v: i32| if v == -1 { -2 } else { v };
    let mut moved = 0usize;

    for p in active_placements {
        if p.status == PlacementStatus::Normal {
            continue;
        }
        let target_xy: Option<(&mut i32, &mut i32)> = match p.id {
            OverlayId::Map => Some((&mut cfg.map.x, &mut cfg.map.y)),
            OverlayId::Timer => Some((&mut cfg.timer.x, &mut cfg.timer.y)),
            OverlayId::ChaseTimer => Some((&mut cfg.chase_timer.x, &mut cfg.chase_timer.y)),
            OverlayId::Ds => Some((&mut cfg.ds.x, &mut cfg.ds.y)),
            OverlayId::TeammatePerks => Some((&mut cfg.teammate_perks.x, &mut cfg.teammate_perks.y)),
            OverlayId::Streak => Some((&mut cfg.streak.x, &mut cfg.streak.y)),
            OverlayId::HexTracker => Some((&mut cfg.hex_x, &mut cfg.hex_y)),
            OverlayId::SwfParty => Some((&mut cfg.swf_party.x, &mut cfg.swf_party.y)),
            OverlayId::EventTimers => Some((&mut cfg.ot_suite.event_timers.pos.x, &mut cfg.ot_suite.event_timers.pos.y)),
            OverlayId::SpinWheel => Some((&mut cfg.ot_suite.spin_wheel.pos.x, &mut cfg.ot_suite.spin_wheel.pos.y)),
            OverlayId::WinLoss => Some((&mut cfg.ot_suite.win_loss.pos.x, &mut cfg.ot_suite.win_loss.pos.y)),
            OverlayId::Scoreboard => Some((&mut cfg.ot_suite.scoreboard.pos.x, &mut cfg.ot_suite.scoreboard.pos.y)),
            OverlayId::Scrims => Some((&mut cfg.ot_suite.scrims.pos.x, &mut cfg.ot_suite.scrims.pos.y)),
            OverlayId::Tournament => Some((&mut cfg.ot_suite.tournament.pos.x, &mut cfg.ot_suite.tournament.pos.y)),
            OverlayId::Broadcast => Some((&mut cfg.ot_suite.broadcast.pos.x, &mut cfg.ot_suite.broadcast.pos.y)),
            OverlayId::EventCountdown => Some((&mut cfg.ot_suite.countdown.pos.x, &mut cfg.ot_suite.countdown.pos.y)),
            OverlayId::Ladder => Some((&mut cfg.ot_suite.ladder.pos.x, &mut cfg.ot_suite.ladder.pos.y)),
            OverlayId::Crosshair | OverlayId::BloodwebPreview | OverlayId::DiagTest => None,
        };
        let Some((x_ref, y_ref)) = target_xy else {
            continue;
        };
        let w = p.size.0.max(16);
        let h = p.size.1.max(16);
        let (nx, ny) = clamp_into_visible_game(p.saved_xy, (w, h), inset_rect, monitors);
        let mut changed_slot = false;
        if *x_ref != -1 {
            let sx = safe_coord(nx);
            if *x_ref != sx {
                *x_ref = sx;
                changed_slot = true;
            }
        }
        if *y_ref != -1 {
            let sy = safe_coord(ny);
            if *y_ref != sy {
                *y_ref = sy;
                changed_slot = true;
            }
        }
        if changed_slot {
            moved += 1;
        }
    }
    if moved > 0 {
        cfg.sync_active_profile_snapshot();
    }
    Ok(moved)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::capture::WindowRect;

    fn base_inputs<'a>(cfg: &'a Config) -> DiagInputs<'a> {
        DiagInputs {
            app_version: "5.2.0",
            launch_mode: crate::LaunchMode::Normal,
            cfg,
            config_health: ConfigLoadSummary {
                health: ConfigLoadHealth::Ok,
                has_backup: true,
                corrupt_preserved: false,
            },
            system: SystemEnvSummary {
                windows_build: 26100,
                gpu_adapter: "Test GPU".into(),
                app_elevated: false,
            },
            monitors: vec![MonitorSnap {
                x: 0,
                y: 0,
                width: 1280,
                height: 720,
                dpi_x: 96,
                primary: true,
            }],
            dbd: DbdWindowTelemetry {
                process_kind: DbdProcessKind::Shipping,
                window: Some(WindowRect {
                    hwnd: 1,
                    pid: 100,
                    x: 0,
                    y: 0,
                    width: 1280,
                    height: 720,
                }),
                is_foreground: true,
                is_minimized: false,
                is_cloaked: false,
                is_borderless_or_popup: true,
                fills_monitor: true,
            },
            dbd_ini: Some(IniDiagSnapshot {
                fullscreen_mode: Some(0),
                resolution: Some((1280, 720)),
                hud_scale_pct: 100,
                ui_scale_pct: 100,
            }),
            fso: FsoProbe::default(),
            host: OverlayHostTelemetry {
                backend: OverlayBackendKind::UnifiedDComp,
                dcomp_healthy: true,
                visible_gameplay_count: 1,
                os_hwnd_visible: true,
                os_hwnd_topmost: true,
                unhealthy_hwnd_count: 0,
                ..OverlayHostTelemetry::default()
            },
            runtime: RuntimeDiagSnapshot::default(),
            placements: Vec::new(),
            using_dxgi_capture: true,
            overlay_error: None,
            config_save_error: None,
        }
    }

    #[test]
    fn healthy_720p_fse_with_fso_enabled_reports_all_ok_with_zero_false_positives() {
        let cfg = Config::default();
        let inp = base_inputs(&cfg);
        let rep = evaluate_diagnostics(&inp);
        assert_eq!(rep.overall, DiagSeverity::Ok);
        assert!(!rep.has_actionable_issue());
        assert_eq!(rep.checks.len(), 1);
        assert_eq!(rep.checks[0].code, "ALL_OK");
    }

    #[test]
    fn fso_disabled_separates_dbd_only_vs_global_repair_actions() {
        let cfg = Config::default();
        let mut inp = base_inputs(&cfg);
        inp.fso.hkcu_dbd_fso_disabled = true;
        inp.fso.global_fso_disabled = true;
        let rep = evaluate_diagnostics(&inp);
        assert_eq!(rep.overall, DiagSeverity::Error);
        let dbd_fso = rep.checks.iter().find(|c| c.code == "FSO_DISABLED_DBD").unwrap();
        assert_eq!(dbd_fso.fix, Some(DiagFixAction::RepairHkcuDbdFso));
        let glob_fso = rep.checks.iter().find(|c| c.code == "FSO_DISABLED_GLOBAL").unwrap();
        assert_eq!(glob_fso.fix, Some(DiagFixAction::RepairGlobalFso));
    }

    #[test]
    fn only_when_dbd_active_and_map_auto_hidden_are_info_not_false_errors() {
        let mut cfg = Config::default();
        cfg.only_when_dbd_active = true;
        cfg.map.enabled = true;
        cfg.map_hidden = true;
        cfg.map_auto_hidden = true;
        let mut inp = base_inputs(&cfg);
        inp.dbd.is_foreground = false;
        let rep = evaluate_diagnostics(&inp);
        assert!(!rep.has_actionable_issue());
        assert!(rep.checks.iter().any(|c| c.code == "ONLY_WHEN_DBD_ACTIVE"));
        let map_c = rep.checks.iter().find(|c| c.code == "MAP_HIDDEN").unwrap();
        assert_eq!(map_c.severity, DiagSeverity::Info);
        assert_eq!(map_c.fix, Some(DiagFixAction::ShowHiddenMap));
    }

    #[test]
    fn bring_into_game_requires_live_dbd_window_and_skips_disabled_and_healthy_slots() {
        let mut cfg = Config::default();
        cfg.hud_scale_pct = 100;
        cfg.map.enabled = true;
        cfg.map_corner_preset = 0;
        cfg.map.x = 1500;
        cfg.map.y = 820;
        // Disabled overlay with off-screen coords MUST NOT be mutated!
        cfg.streak.enabled = false;
        cfg.streak_anchor_right = false;
        cfg.streak.x = 1600;
        cfg.streak.y = 900;
        // Enabled healthy overlay inside 720p MUST NOT be mutated!
        cfg.timer.x = 40;
        cfg.timer.y = 40;
        // Stale recorded placement for disabled/switched-theme overlay MUST be ignored!
        let stale_records = vec![
            RecordedPlacement {
                id: OverlayId::SpinWheel,
                status: PlacementStatus::OnOtherMonitorOrOutsideGame,
                saved_xy: (2500, 100),
                resolved_xy: (2500, 100),
                size: (400, 440),
                size_sig: 0,
            },
            RecordedPlacement {
                id: OverlayId::Map,
                status: PlacementStatus::Normal, // stale 1080p Normal record!
                saved_xy: (1500, 820),
                resolved_xy: (1500, 820),
                size: (280, 280),
                size_sig: 0,
            },
        ];

        let monitors = vec![MonitorSnap {
            x: 0,
            y: 0,
            width: 1280,
            height: 720,
            dpi_x: 96,
            primary: true,
        }];
        let mut inp = base_inputs(&cfg);
        inp.placements = stale_records.clone();
        inp.dbd_ini = Some(IniDiagSnapshot {
            fullscreen_mode: Some(0),
            resolution: Some((1280, 720)),
            hud_scale_pct: 80,
            ui_scale_pct: 100,
        });
        let rep = evaluate_diagnostics(&inp);
        assert!(rep.checks.iter().any(|c| c.code == "DBD_INI_SCALE_MISMATCH"));
        assert!(rep.checks.iter().any(|c| c.code == "PLACEMENT_AUTO_RECOVERED"));
        // Stale SpinWheel record (wrong theme / disabled) MUST be filtered out!
        assert!(!rep.placements.iter().any(|p| p.id == OverlayId::SpinWheel));

        // H8: Minimized/closed DBD OR LauncherOnly MUST refuse to mutate config!
        let minimized_tel = DbdWindowTelemetry {
            process_kind: DbdProcessKind::Shipping,
            window: None,
            is_foreground: false,
            is_minimized: true,
            is_cloaked: false,
            is_borderless_or_popup: false,
            fills_monitor: false,
        };
        assert!(bring_outside_overlays_into_game(&mut cfg, &minimized_tel, &monitors, &stale_records).is_err());
        let launcher_tel = DbdWindowTelemetry {
            process_kind: DbdProcessKind::LauncherOnly,
            window: Some(WindowRect { hwnd: 9, pid: 50, x: 0, y: 0, width: 800, height: 450 }),
            is_foreground: true,
            is_minimized: false,
            is_cloaked: false,
            is_borderless_or_popup: false,
            fills_monitor: false,
        };
        assert!(bring_outside_overlays_into_game(&mut cfg, &launcher_tel, &monitors, &stale_records).is_err());
        assert_eq!((cfg.map.x, cfg.map.y), (1500, 820));

        // Live 720p Shipping DBD window moves ONLY enabled off-screen Map (using recorded 280x280 size),
        // leaving disabled Streak and healthy Timer completely untouched!
        let live_shipping = DbdWindowTelemetry {
            process_kind: DbdProcessKind::Shipping,
            window: Some(WindowRect { hwnd: 1, pid: 100, x: 0, y: 0, width: 1280, height: 720 }),
            is_foreground: true,
            is_minimized: false,
            is_cloaked: false,
            is_borderless_or_popup: true,
            fills_monitor: true,
        };
        let moved = bring_outside_overlays_into_game(&mut cfg, &live_shipping, &monitors, &stale_records).unwrap();
        assert_eq!(moved, 1);
        assert!(cfg.map.x >= 0 && cfg.map.x + 280 <= 1280);
        assert!(cfg.map.y >= 0 && cfg.map.y + 280 <= 720);
        assert_eq!((cfg.timer.x, cfg.timer.y), (40, 40));
        assert_eq!((cfg.streak.x, cfg.streak.y), (1600, 900));
    }

    #[test]
    fn occluded_compositor_and_fallback_and_zero_overlays_emit_expected_fixes() {
        let mut cfg = Config::default();
        cfg.timer.enabled = false;
        cfg.ds.enabled = false;
        cfg.swf_party.enabled = false;

        let mut inp = base_inputs(&cfg);
        inp.host.dcomp_occluded = true;
        inp.host.occluded_for_ms = 2500;
        let rep = evaluate_diagnostics(&inp);
        assert_eq!(rep.overall, DiagSeverity::Error);
        let occ = rep.checks.iter().find(|c| c.code == "DCOMP_OCCLUDED_IN_GAME").unwrap();
        assert_eq!(occ.fix, Some(DiagFixAction::EnableCompatLegacyMode));
        assert!(rep.checks.iter().any(|c| c.code == "NO_OVERLAYS_ENABLED"));

        // Fallback mode reports warn + RestartOverlays
        inp.host.dcomp_occluded = false;
        inp.host.occluded_for_ms = 0;
        inp.host.backend = OverlayBackendKind::LegacyLayeredFallback;
        inp.host.last_present_hr = -2005270523; // DXGI_ERROR_DEVICE_REMOVED
        let rep2 = evaluate_diagnostics(&inp);
        let fb = rep2.checks.iter().find(|c| c.code == "DCOMP_FALLBACK").unwrap();
        assert_eq!(fb.severity, DiagSeverity::Warn);
        assert_eq!(fb.fix, Some(DiagFixAction::RestartOverlays));
    }

    #[test]
    fn launch_mode_and_config_load_health_cover_update_restart_and_recovery_paths() {
        use std::time::Duration;
        assert_eq!(
            crate::LaunchMode::from_args_iter(["--updated"]),
            crate::LaunchMode::Updated
        );
        assert_eq!(
            crate::LaunchMode::Updated.single_instance_wait(),
            Duration::from_secs(15)
        );
        assert_eq!(
            crate::LaunchMode::from_args_iter(["--update-rolled-back"]).single_instance_wait(),
            Duration::from_secs(15)
        );
        assert_eq!(
            crate::LaunchMode::from_args_iter(["--relaunch-admin"]).single_instance_wait(),
            Duration::from_secs(8)
        );
        assert_eq!(
            crate::LaunchMode::from_args_iter(std::iter::empty::<&str>()).single_instance_wait(),
            Duration::ZERO
        );

        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.json");

        // Fresh install -> FreshDefaults
        let (_, s_fresh) = Config::load_from_with_dbd_local_tracked(&path, None);
        assert_eq!(s_fresh.health, ConfigLoadHealth::FreshDefaults);

        // Clean save & reload -> Ok
        let mut cfg = Config::default();
        cfg.hud_scale_pct = 85;
        cfg.save_to(&path).unwrap();
        let (loaded, s_ok) = Config::load_from_with_dbd_local_tracked(&path, None);
        assert_eq!(s_ok.health, ConfigLoadHealth::Ok);
        assert_eq!(loaded.hud_scale_pct, 85);

        // Save second time so .bak is created, then corrupt main JSON -> RecoveredFromBackup
        cfg.hud_scale_pct = 90;
        cfg.save_to(&path).unwrap();
        std::fs::write(&path, "{ corrupt json").unwrap();
        let (from_bak, s_bak) = Config::load_from_with_dbd_local_tracked(&path, None);
        assert_eq!(s_bak.health, ConfigLoadHealth::RecoveredFromBackup);
        assert!(s_bak.has_backup);
        assert_eq!(from_bak.hud_scale_pct, 85);

        // Single broken field type -> RecoveredPartial while preserving other fields
        std::fs::write(&path, r#"{"hud_scale_pct": "bad_type", "ui_scale_pct": 80}"#).unwrap();
        let (partial, s_part) = Config::load_from_with_dbd_local_tracked(&path, None);
        assert_eq!(s_part.health, ConfigLoadHealth::RecoveredPartial);
        assert_eq!(partial.ui_scale_pct, 80);
    }

    #[test]
    fn diagnostics_checks_are_sorted_highest_severity_first_over_info_notes() {
        let mut cfg = Config::default();
        cfg.timer.enabled = false;
        cfg.ds.enabled = false;
        cfg.swf_party.enabled = false;
        cfg.only_when_dbd_active = true;

        let mut inp = base_inputs(&cfg);
        // DBD closed -> emits DBD_NOT_RUNNING (Info) and ONLY_WHEN_DBD_ACTIVE (Info)
        // alongside NO_OVERLAYS_ENABLED (Warn) and FSO_DISABLED_DBD (Warn when FSE unconfirmed).
        inp.dbd.process_kind = DbdProcessKind::None;
        inp.dbd.window = None;
        inp.dbd.is_foreground = false;
        inp.dbd_ini = Some(IniDiagSnapshot {
            fullscreen_mode: Some(0),
            resolution: Some((1280, 720)),
            hud_scale_pct: 100,
            ui_scale_pct: 100,
        });
        inp.fso.hkcu_dbd_fso_disabled = true;

        let rep = evaluate_diagnostics(&inp);
        assert_eq!(rep.overall, DiagSeverity::Error);
        assert_eq!(rep.checks[0].severity, DiagSeverity::Error);
        assert_eq!(rep.checks[0].code, "FSO_DISABLED_DBD");
        // All Warn checks must precede all Info checks
        let first_info = rep.checks.iter().position(|c| c.severity == DiagSeverity::Info).unwrap();
        let last_warn = rep.checks.iter().rposition(|c| c.severity == DiagSeverity::Warn).unwrap();
        assert!(last_warn < first_info, "Warn checks must precede Info checks: {:?}", rep.checks);

        // Without FSO error, Warn (NO_OVERLAYS_ENABLED) must STILL appear before Info (DBD_NOT_RUNNING)!
        inp.fso.hkcu_dbd_fso_disabled = false;
        let rep2 = evaluate_diagnostics(&inp);
        assert_eq!(rep2.overall, DiagSeverity::Warn);
        assert_eq!(rep2.checks[0].severity, DiagSeverity::Warn);
        assert_eq!(rep2.checks[0].code, "NO_OVERLAYS_ENABLED");
        assert!(rep2.checks[0].fix.is_some());
    }

    #[test]
    fn astra_xhigh_regressions_offscreen_window_scaled_map_read_io_guard_and_fse_honesty() {
        let monitors = vec![MonitorSnap {
            x: 0,
            y: 0,
            width: 1280,
            height: 720,
            dpi_x: 96,
            primary: true,
        }];

        // 1. Scaled-down Map (`scale=62` AND `scale=80`) at x=1000 on 1280x720 with STALE recorded
        //    320x320 dimensions (both legacy `size_sig: 0` and 100%-scale signature) MUST be
        //    evaluated as Normal and NEVER rewritten by BringOverlaysIntoGame!
        let mut cfg_100 = Config::default();
        cfg_100.map.scale = 100;
        let sig_100 = overlay_size_signature(&cfg_100, OverlayId::Map);
        let live_720 = DbdWindowTelemetry {
            process_kind: DbdProcessKind::Shipping,
            window: Some(WindowRect { hwnd: 1, pid: 100, x: 0, y: 0, width: 1280, height: 720 }),
            is_foreground: true,
            is_minimized: false,
            is_cloaked: false,
            is_borderless_or_popup: true,
            fills_monitor: true,
        };
        for (scale_pct, stale_sig) in [(62, 0), (80, 0), (80, sig_100)] {
            let mut cfg = Config::default();
            cfg.map.enabled = true;
            cfg.map_corner_preset = 0;
            cfg.map.scale = scale_pct;
            cfg.map.x = 1000;
            cfg.map.y = 100;
            let stale_big_map = vec![RecordedPlacement {
                id: OverlayId::Map,
                status: PlacementStatus::Normal,
                saved_xy: (1000, 100),
                resolved_xy: (1000, 100),
                size: (320, 320),
                size_sig: stale_sig,
            }];
            let moved = bring_outside_overlays_into_game(&mut cfg, &live_720, &monitors, &stale_big_map).unwrap();
            assert_eq!(moved, 0, "healthy x=1000 for {scale_pct}% map (stale_sig={stale_sig}) must NOT be overwritten");
            assert_eq!((cfg.map.x, cfg.map.y), (1000, 100));
        }

        // 2. Partially off-screen windowed DBD `(400, 40, 1280, 720)` AND narrow 100px visible strip
        //    `(1180, 40, 1280, 720)` on a 1280x720 monitor: BringOverlaysIntoGame MUST persist
        //    coordinates whose FULL true width/height stays strictly inside the physical monitor!
        let mut cfg = Config::default();
        cfg.map.enabled = true;
        cfg.map_corner_preset = 0;
        cfg.map.scale = 100;
        cfg.map.x = 1500;
        cfg.map.y = 820;
        let partial_win_dbd = DbdWindowTelemetry {
            process_kind: DbdProcessKind::Shipping,
            window: Some(WindowRect { hwnd: 2, pid: 100, x: 400, y: 40, width: 1280, height: 720 }),
            is_foreground: true,
            is_minimized: false,
            is_cloaked: false,
            is_borderless_or_popup: false,
            fills_monitor: false,
        };
        let moved2 = bring_outside_overlays_into_game(&mut cfg, &partial_win_dbd, &monitors, &[]).unwrap();
        assert_eq!(moved2, 1);
        assert!(cfg.map.x >= 400 && cfg.map.x + 320 <= 1280, "map.x={} must be inside visible 1280px monitor", cfg.map.x);
        assert!(cfg.map.y >= 40 && cfg.map.y + 320 <= 720, "map.y={} must be inside visible 720px monitor", cfg.map.y);

        // Narrow 100px visible strip on right edge of 1280x720: 320px overlay MUST NOT land at x=1188!
        cfg.map.x = 1500;
        cfg.map.y = 820;
        let narrow_strip_dbd = DbdWindowTelemetry {
            process_kind: DbdProcessKind::Shipping,
            window: Some(WindowRect { hwnd: 3, pid: 100, x: 1180, y: 40, width: 1280, height: 720 }),
            is_foreground: true,
            is_minimized: false,
            is_cloaked: false,
            is_borderless_or_popup: false,
            fills_monitor: false,
        };
        let moved_narrow = bring_outside_overlays_into_game(&mut cfg, &narrow_strip_dbd, &monitors, &[]).unwrap();
        assert_eq!(moved_narrow, 1);
        assert!(
            cfg.map.x >= 0 && cfg.map.x + 320 <= 1280,
            "narrow 100px strip must clamp real 320px width onto 1280px monitor, got x={}",
            cfg.map.x
        );
        assert!(
            cfg.map.y >= 0 && cfg.map.y + 320 <= 720,
            "narrow strip must clamp real map height onto 720px monitor, got y={}",
            cfg.map.y
        );

        // 3. Primary settings.json I/O failure WITH a readable `.bak` MUST STILL inhibit saves so
        //    the older backup can NEVER overwrite the temporarily locked newer primary file!
        let io_dir = tempfile::tempdir().unwrap();
        let locked_primary = io_dir.path().join("settings.json");
        let readable_bak = io_dir.path().join("settings.json.bak");
        // Directory at primary path triggers a real non-NotFound I/O read error on Windows.
        std::fs::create_dir(&locked_primary).unwrap();
        std::fs::write(&readable_bak, r#"{"hud_scale_pct": 82}"#).unwrap();
        let (bak_loaded, bak_sum) = Config::load_from_with_dbd_local_tracked(&locked_primary, None);
        assert_eq!(bak_loaded.hud_scale_pct, 82, "should still apply readable backup in memory");
        assert!(
            bak_loaded.save_inhibited_read_error,
            "primary read I/O failure MUST keep save_inhibited_read_error=true even when backup is readable"
        );
        assert_eq!(bak_sum.health, ConfigLoadHealth::ReadIoErrorFallback);
        let save_target = io_dir.path().join("other_settings.json");
        std::fs::write(&save_target, r#"{"hud_scale_pct": 95}"#).unwrap();
        assert!(bak_loaded.save_to(&save_target).is_err(), "must refuse to overwrite primary while save-inhibited");
        assert!(std::fs::read_to_string(&save_target).unwrap().contains("95"));

        // 4. Transient ReadIoErrorFallback emits CONFIG_READ_IO_ERROR + ReloadSettings, and
        //    DefaultsFallback without corrupt_preserved does NOT claim settings.json.corrupt exists!
        let mut io_inp = base_inputs(&bak_loaded);
        io_inp.config_health = bak_sum;
        let io_rep = evaluate_diagnostics(&io_inp);
        let io_chk = io_rep.checks.iter().find(|c| c.code == "CONFIG_READ_IO_ERROR").unwrap();
        assert_eq!(io_chk.severity, DiagSeverity::Error);
        assert_eq!(io_chk.fix, Some(DiagFixAction::ReloadSettings));

        let mut no_corrupt_inp = base_inputs(&bak_loaded);
        no_corrupt_inp.config_health = ConfigLoadSummary {
            health: ConfigLoadHealth::DefaultsFallback,
            has_backup: false,
            corrupt_preserved: false,
        };
        let nc_rep = evaluate_diagnostics(&no_corrupt_inp);
        let nc_chk = nc_rep.checks.iter().find(|c| c.code == "CONFIG_DEFAULTS_FALLBACK").unwrap();
        assert!(!nc_chk.detail_en.contains(".corrupt") && !nc_chk.detail_ru.contains(".corrupt"));

        // 5. FSE physical visibility honesty in ALL_OK & support report!
        let ok_cfg = Config::default();
        let ok_rep = evaluate_diagnostics(&base_inputs(&ok_cfg));
        assert_eq!(ok_rep.checks[0].code, "ALL_OK");
        assert!(ok_rep.checks[0].detail_en.contains("Present = S_OK"));
        let txt = crate::diagnostics::report::format_support_report(&ok_rep, UiLang::En);
        assert!(txt.contains("PhysicalVisibility: unverified_by_api"));
    }

    #[test]
    fn zero_visible_layers_at_720p_with_active_dbd_and_perks_never_returns_all_ok() {
        let mut cfg = Config::default();
        cfg.timer.enabled = false;
        cfg.ds.enabled = false;
        cfg.swf_party.enabled = false;
        cfg.map.enabled = false;
        cfg.tp_enabled = true;

        // 1. Default unknown phase at 1280x720 with active DBD, tp_enabled, visible_gameplay_count=0 -> MUST NOT be ALL_OK!
        let mut inp = base_inputs(&cfg);
        inp.host.visible_gameplay_count = 0;
        let rep_unknown = evaluate_diagnostics(&inp);
        assert!(
            !rep_unknown.checks.iter().any(|c| c.code == "ALL_OK"),
            "720p active DBD + perks enabled + 0 rendered layers must NEVER return ALL_OK: {:?}",
            rep_unknown.checks
        );
        assert!(rep_unknown.checks.iter().any(|c| c.code == "HUD_NOT_DETECTED"));

        // 2. Open Tab scoreboard hides perks -> explains OVERLAY_HIDDEN_BY_TAB
        let mut inp_tab = base_inputs(&cfg);
        inp_tab.host.visible_gameplay_count = 0;
        inp_tab.runtime.tab_hides_perks = true;
        inp_tab.runtime.match_phase = DiagMatchPhase::InMatch;
        let rep_tab = evaluate_diagnostics(&inp_tab);
        assert!(rep_tab.checks.iter().any(|c| c.code == "OVERLAY_HIDDEN_BY_TAB"));
        assert!(!rep_tab.checks.iter().any(|c| c.code == "ALL_OK"));

        // 3. Prolonged missing HUD (>= 4s) -> Warn HUD_NOT_DETECTED
        let mut inp_hud = base_inputs(&cfg);
        inp_hud.host.visible_gameplay_count = 0;
        inp_hud.runtime.match_phase = DiagMatchPhase::HudAbsent;
        inp_hud.runtime.hud_absent_ms = 5500;
        let rep_hud = evaluate_diagnostics(&inp_hud);
        let hud_chk = rep_hud.checks.iter().find(|c| c.code == "HUD_NOT_DETECTED").unwrap();
        assert_eq!(hud_chk.severity, DiagSeverity::Warn);

        // 4. Lobby -> Info HUD_NOT_DETECTED (not false error)
        let mut inp_lobby = base_inputs(&cfg);
        inp_lobby.host.visible_gameplay_count = 0;
        inp_lobby.runtime.match_phase = DiagMatchPhase::Lobby;
        let rep_lobby = evaluate_diagnostics(&inp_lobby);
        let lobby_chk = rep_lobby.checks.iter().find(|c| c.code == "HUD_NOT_DETECTED").unwrap();
        assert_eq!(lobby_chk.severity, DiagSeverity::Info);

        // 5. InMatch with HUD detected, waiting for Tab -> PERKS_WAITING_FOR_TAB
        let mut inp_wait_tab = base_inputs(&cfg);
        inp_wait_tab.host.visible_gameplay_count = 0;
        inp_wait_tab.runtime.match_phase = DiagMatchPhase::InMatch;
        let rep_wait_tab = evaluate_diagnostics(&inp_wait_tab);
        assert!(rep_wait_tab.checks.iter().any(|c| c.code == "PERKS_WAITING_FOR_TAB"));

        // 6. Perks read from Tab but not yet bound to HUD portraits -> Warn PERKS_WAITING_FOR_HUD_BIND
        let mut inp_bind = base_inputs(&cfg);
        inp_bind.host.visible_gameplay_count = 0;
        inp_bind.runtime.match_phase = DiagMatchPhase::InMatch;
        inp_bind.runtime.tp_has_match_perks = true;
        inp_bind.runtime.tp_any_assigned = false;
        let rep_bind = evaluate_diagnostics(&inp_bind);
        let bind_chk = rep_bind.checks.iter().find(|c| c.code == "PERKS_WAITING_FOR_HUD_BIND").unwrap();
        assert_eq!(bind_chk.severity, DiagSeverity::Warn);

        // 7. Capture issues: DXGI failed, Tab capture failed, Stalled DXGI -> Warn + RestartOverlays
        let mut inp_dxgi = base_inputs(&cfg);
        inp_dxgi.host.visible_gameplay_count = 0;
        inp_dxgi.using_dxgi_capture = false;
        inp_dxgi.runtime.capture.dxgi_init_failures = 2;
        let rep_dxgi = evaluate_diagnostics(&inp_dxgi);
        let dxgi_chk = rep_dxgi.checks.iter().find(|c| c.code == "CAPTURE_DXGI_FAILED").unwrap();
        assert_eq!(dxgi_chk.severity, DiagSeverity::Warn);
        assert_eq!(dxgi_chk.fix, Some(DiagFixAction::RestartOverlays));

        let mut inp_tab_fail = base_inputs(&cfg);
        inp_tab_fail.host.visible_gameplay_count = 0;
        inp_tab_fail.runtime.match_phase = DiagMatchPhase::InMatch;
        inp_tab_fail.runtime.last_tab_capture_failed = true;
        let rep_tab_fail = evaluate_diagnostics(&inp_tab_fail);
        let tf_chk = rep_tab_fail.checks.iter().find(|c| c.code == "CAPTURE_TAB_FAILED").unwrap();
        assert_eq!(tf_chk.severity, DiagSeverity::Warn);
        assert_eq!(tf_chk.fix, Some(DiagFixAction::RestartOverlays));

        let mut inp_stall = base_inputs(&cfg);
        inp_stall.host.visible_gameplay_count = 0;
        inp_stall.using_dxgi_capture = true;
        inp_stall.runtime.match_phase = DiagMatchPhase::InMatch;
        inp_stall.runtime.capture.consecutive_timeouts = 10;
        inp_stall.runtime.capture.last_live_frame_age_ms = Some(5200);
        let rep_stall = evaluate_diagnostics(&inp_stall);
        let st_chk = rep_stall.checks.iter().find(|c| c.code == "CAPTURE_STALLED").unwrap();
        assert_eq!(st_chk.severity, DiagSeverity::Warn);
        assert_eq!(st_chk.fix, Some(DiagFixAction::RestartOverlays));

        // 8. Alt-Tab to Settings while DBD unfocused must NOT false-positive CAPTURE_STALLED from idle age alone!
        let mut inp_alt_tab = base_inputs(&cfg);
        inp_alt_tab.dbd.is_foreground = false;
        inp_alt_tab.using_dxgi_capture = true;
        inp_alt_tab.runtime.match_phase = DiagMatchPhase::InMatch;
        inp_alt_tab.runtime.capture.consecutive_timeouts = 12;
        inp_alt_tab.runtime.capture.last_live_frame_age_ms = Some(15_000);
        let rep_alt_tab = evaluate_diagnostics(&inp_alt_tab);
        assert!(
            !rep_alt_tab.checks.iter().any(|c| c.code == "CAPTURE_STALLED"),
            "idle Alt-Tab must not trigger false CAPTURE_STALLED"
        );

        // 9. Perks bound & active (or always-visible overlay enabled) yet 0 rendered layers -> Warn ZERO_RENDERED_LAYERS
        let mut inp_zero = base_inputs(&cfg);
        inp_zero.host.visible_gameplay_count = 0;
        inp_zero.runtime.match_phase = DiagMatchPhase::InMatch;
        inp_zero.runtime.tp_has_match_perks = true;
        inp_zero.runtime.tp_any_assigned = true;
        let rep_zero = evaluate_diagnostics(&inp_zero);
        let zero_chk = rep_zero.checks.iter().find(|c| c.code == "ZERO_RENDERED_LAYERS").unwrap();
        assert_eq!(zero_chk.severity, DiagSeverity::Warn);
        assert_eq!(zero_chk.fix, Some(DiagFixAction::RestartOverlays));

        // 10. Conditional-only overlay (DS only, InMatch, 0 layers) -> Info NO_ACTIVE_OVERLAY_LAYERS, never ALL_OK
        let mut cfg_ds = Config::default();
        cfg_ds.timer.enabled = false;
        cfg_ds.swf_party.enabled = false;
        cfg_ds.map.enabled = false;
        cfg_ds.tp_enabled = false;
        cfg_ds.ds.enabled = true;
        cfg_ds.ds_always_show_slots = false;
        let mut inp_ds = base_inputs(&cfg_ds);
        inp_ds.host.visible_gameplay_count = 0;
        inp_ds.runtime.match_phase = DiagMatchPhase::InMatch;
        let rep_ds = evaluate_diagnostics(&inp_ds);
        assert!(rep_ds.checks.iter().any(|c| c.code == "NO_ACTIVE_OVERLAY_LAYERS"));
        assert!(!rep_ds.checks.iter().any(|c| c.code == "ALL_OK"));

        // 11. Assigned perks in Unknown or brief HudAbsent (<1500ms) with 0 rendered layers:
        //     `build_teammate_perks_overlay` does NOT hide yet -> must emit ZERO_RENDERED_LAYERS,
        //     NOT misleading HUD_NOT_DETECTED!
        let mut inp_brief = base_inputs(&cfg);
        inp_brief.host.visible_gameplay_count = 0;
        inp_brief.runtime.match_phase = DiagMatchPhase::HudAbsent;
        inp_brief.runtime.hud_absent_ms = 600;
        inp_brief.runtime.tp_has_match_perks = true;
        inp_brief.runtime.tp_any_assigned = true;
        let rep_brief = evaluate_diagnostics(&inp_brief);
        assert!(rep_brief.checks.iter().any(|c| c.code == "ZERO_RENDERED_LAYERS"));
        assert!(!rep_brief.checks.iter().any(|c| c.code == "HUD_NOT_DETECTED"));

        // 12. Single-monitor Alt-Tab to Settings (`only_when_dbd_active=true`, `!is_foreground`):
        //     still surfaces prolonged in-focus HUD loss (>=4s) AND InMatch waiting-for-Tab
        //     alongside ONLY_WHEN_DBD_ACTIVE (never hiding real in-game root causes!).
        let mut cfg_sm = cfg.clone();
        cfg_sm.only_when_dbd_active = true;
        let mut inp_sm_hud = base_inputs(&cfg_sm);
        inp_sm_hud.dbd.is_foreground = false;
        inp_sm_hud.host.visible_gameplay_count = 0;
        inp_sm_hud.runtime.match_phase = DiagMatchPhase::HudAbsent;
        inp_sm_hud.runtime.hud_absent_ms = 5500;
        let rep_sm_hud = evaluate_diagnostics(&inp_sm_hud);
        assert!(rep_sm_hud.checks.iter().any(|c| c.code == "ONLY_WHEN_DBD_ACTIVE"));
        assert!(rep_sm_hud
            .checks
            .iter()
            .any(|c| c.code == "HUD_NOT_DETECTED" && c.severity == DiagSeverity::Warn));

        let mut inp_sm_tab = base_inputs(&cfg_sm);
        inp_sm_tab.dbd.is_foreground = false;
        inp_sm_tab.host.visible_gameplay_count = 0;
        inp_sm_tab.runtime.match_phase = DiagMatchPhase::InMatch;
        let rep_sm_tab = evaluate_diagnostics(&inp_sm_tab);
        assert!(rep_sm_tab.checks.iter().any(|c| c.code == "ONLY_WHEN_DBD_ACTIVE"));
        assert!(rep_sm_tab.checks.iter().any(|c| c.code == "PERKS_WAITING_FOR_TAB"));

        // 13. Transient 1-probe DXGI retry (`dxgi_init_failures=1`) and healthy windowed
        //     `client_needs_gdi` (`visible_gameplay_count > 0`, Borderless/Windowed) must NOT
        //     false-positive CAPTURE_DXGI_FAILED!
        let mut inp_transient = base_inputs(&cfg);
        inp_transient.dbd_ini = Some(IniDiagSnapshot {
            fullscreen_mode: Some(2),
            resolution: Some((1280, 720)),
            hud_scale_pct: 100,
            ui_scale_pct: 100,
        });
        inp_transient.dbd.fills_monitor = false;
        inp_transient.using_dxgi_capture = false;
        inp_transient.host.visible_gameplay_count = 1;
        inp_transient.runtime.capture.dxgi_init_failures = 1;
        inp_transient.runtime.capture.client_needs_gdi = true;
        let rep_transient = evaluate_diagnostics(&inp_transient);
        assert!(
            !rep_transient.checks.iter().any(|c| c.code == "CAPTURE_DXGI_FAILED"),
            "transient 1-probe retry / healthy windowed GDI must not false-positive CAPTURE_DXGI_FAILED: {:?}",
            rep_transient.checks
        );

        // 14. Healthy windowed GDI capture with Tab open (visible_gameplay_count == 0) must NOT
        //     false-positive CAPTURE_DXGI_FAILED — only OVERLAY_HIDDEN_BY_TAB should appear!
        let mut inp_gdi_tab = base_inputs(&cfg);
        inp_gdi_tab.dbd_ini = Some(IniDiagSnapshot {
            fullscreen_mode: Some(2),
            resolution: Some((1280, 720)),
            hud_scale_pct: 100,
            ui_scale_pct: 100,
        });
        inp_gdi_tab.dbd.fills_monitor = false;
        inp_gdi_tab.using_dxgi_capture = false;
        inp_gdi_tab.host.visible_gameplay_count = 0;
        inp_gdi_tab.runtime.match_phase = DiagMatchPhase::InMatch;
        inp_gdi_tab.runtime.tab_hides_perks = true;
        inp_gdi_tab.runtime.capture.client_needs_gdi = true;
        let rep_gdi_tab = evaluate_diagnostics(&inp_gdi_tab);
        assert!(
            !rep_gdi_tab.checks.iter().any(|c| c.code == "CAPTURE_DXGI_FAILED"),
            "healthy windowed GDI with open Tab must NOT emit CAPTURE_DXGI_FAILED: {:?}",
            rep_gdi_tab.checks
        );
        assert!(rep_gdi_tab.checks.iter().any(|c| c.code == "OVERLAY_HIDDEN_BY_TAB"));

        // 15. Recovered DXGI capture (historical watchdog_resets >= 2, now consecutive_timeouts == 0
        //     and fresh frame 16ms ago) must NOT emit CAPTURE_STALLED!
        let mut inp_rec = base_inputs(&cfg);
        inp_rec.host.visible_gameplay_count = 1;
        inp_rec.using_dxgi_capture = true;
        inp_rec.runtime.match_phase = DiagMatchPhase::InMatch;
        inp_rec.runtime.capture.watchdog_resets = 2;
        inp_rec.runtime.capture.consecutive_timeouts = 0;
        inp_rec.runtime.capture.last_live_frame_age_ms = Some(16);
        let rep_rec = evaluate_diagnostics(&inp_rec);
        assert!(
            !rep_rec.checks.iter().any(|c| c.code == "CAPTURE_STALLED"),
            "recovered DXGI capture with fresh frames must NOT emit CAPTURE_STALLED: {:?}",
            rep_rec.checks
        );

        // 16. Opening Tab during Teammate Perks demo must emit ONLY OVERLAY_HIDDEN_BY_TAB,
        //     never contradictory ZERO_RENDERED_LAYERS!
        let mut inp_demo_tab = base_inputs(&cfg);
        inp_demo_tab.host.visible_gameplay_count = 0;
        inp_demo_tab.runtime.match_phase = DiagMatchPhase::InMatch;
        inp_demo_tab.runtime.tp_is_demo = true;
        inp_demo_tab.runtime.tab_hides_perks = true;
        let rep_demo_tab = evaluate_diagnostics(&inp_demo_tab);
        assert!(rep_demo_tab.checks.iter().any(|c| c.code == "OVERLAY_HIDDEN_BY_TAB"));
        assert!(
            !rep_demo_tab.checks.iter().any(|c| c.code == "ZERO_RENDERED_LAYERS"),
            "opening Tab during perks demo must NOT emit ZERO_RENDERED_LAYERS: {:?}",
            rep_demo_tab.checks
        );
    }

    #[test]
    fn diagnostics_partial_layers_tab_hud_foreground_wording_and_tp_layer_mismatch() {
        let mut cfg = Config::default();
        cfg.timer.enabled = true;
        cfg.tp_enabled = true;

        // 1. Another overlay (Timer) is visible (`visible_gameplay_count=1`), yet Teammate Perks
        //    is assigned & should be visible while `tp_layer_visible=false` -> MUST NOT return ALL_OK!
        let mut inp_tp_missing = base_inputs(&cfg);
        inp_tp_missing.host.visible_gameplay_count = 1;
        inp_tp_missing.host.tp_layer_visible = false;
        inp_tp_missing.runtime.match_phase = DiagMatchPhase::InMatch;
        inp_tp_missing.runtime.tp_has_match_perks = true;
        inp_tp_missing.runtime.tp_any_assigned = true;
        let rep_tp = evaluate_diagnostics(&inp_tp_missing);
        assert!(
            !rep_tp.checks.iter().any(|c| c.code == "ALL_OK"),
            "missing Teammate Perks layer with Timer visible must NEVER return ALL_OK: {:?}",
            rep_tp.checks
        );
        let z_chk = rep_tp.checks.iter().find(|c| c.code == "ZERO_RENDERED_LAYERS").unwrap();
        assert_eq!(z_chk.severity, DiagSeverity::Warn);
        assert_eq!(z_chk.fix, Some(DiagFixAction::RestartOverlays));

        // 2. Timer is visible (`visible_gameplay_count=1`), DBD is foreground, and Tab hides Perks ->
        //    MUST report OVERLAY_HIDDEN_BY_TAB (never silently ALL_OK!).
        let mut inp_tab = base_inputs(&cfg);
        inp_tab.host.visible_gameplay_count = 1;
        inp_tab.runtime.match_phase = DiagMatchPhase::InMatch;
        inp_tab.runtime.tab_hides_perks = true;
        let rep_tab = evaluate_diagnostics(&inp_tab);
        assert!(
            rep_tab.checks.iter().any(|c| c.code == "OVERLAY_HIDDEN_BY_TAB"),
            "open Tab must still be reported when another overlay keeps visible_gameplay_count > 0: {:?}",
            rep_tab.checks
        );

        // 3. Timer is visible (`visible_gameplay_count=1`), DBD IS IN FOREGROUND (`is_foreground=true`),
        //    HUD absent >= 4s -> wording must NOT say "до сворачивания" / "before losing focus"!
        let mut inp_fg_hud = base_inputs(&cfg);
        inp_fg_hud.dbd.is_foreground = true;
        inp_fg_hud.host.visible_gameplay_count = 1;
        inp_fg_hud.runtime.match_phase = DiagMatchPhase::HudAbsent;
        inp_fg_hud.runtime.hud_absent_ms = 5500;
        let rep_fg_hud = evaluate_diagnostics(&inp_fg_hud);
        let hud_chk = rep_fg_hud.checks.iter().find(|c| c.code == "HUD_NOT_DETECTED").unwrap();
        assert!(
            !hud_chk.title_ru.contains("до сворачивания") && !hud_chk.title_en.contains("before losing focus"),
            "foreground DBD must NOT report 'before losing focus': ru='{}' en='{}'",
            hud_chk.title_ru,
            hud_chk.title_en
        );

        // 4. Timer is visible (`visible_gameplay_count=1`), DBD IS IN FOREGROUND, waiting for Tab ->
        //    wording must NOT tell user to "Switch back to DBD" / "Вернитесь в DBD"!
        let mut inp_fg_tab = base_inputs(&cfg);
        inp_fg_tab.dbd.is_foreground = true;
        inp_fg_tab.host.visible_gameplay_count = 1;
        inp_fg_tab.runtime.match_phase = DiagMatchPhase::InMatch;
        let rep_fg_tab = evaluate_diagnostics(&inp_fg_tab);
        let tab_chk = rep_fg_tab.checks.iter().find(|c| c.code == "PERKS_WAITING_FOR_TAB").unwrap();
        assert!(
            !tab_chk.detail_ru.contains("Вернитесь в DBD") && !tab_chk.detail_en.contains("Switch back to DBD"),
            "foreground DBD must NOT tell user to switch back to DBD: ru='{}' en='{}'",
            tab_chk.detail_ru,
            tab_chk.detail_en
        );

        // 5. Dual-monitor / OBS mode (`only_when_dbd_active=false`, unfocused DBD) after a brief
        //    500ms in-focus HUD dip whose wall-clock absence crossed 1.5s (`hud_absent_over_grace=true`):
        //    `overlays.rs` hides perks, so diagnostics MUST emit Info `HUD_NOT_DETECTED`, NOT false WARN `ZERO_RENDERED_LAYERS`!
        let mut cfg_obs = Config::default();
        cfg_obs.timer.enabled = false;
        cfg_obs.ds.enabled = false;
        cfg_obs.swf_party.enabled = false;
        cfg_obs.map.enabled = false;
        cfg_obs.tp_enabled = true;
        cfg_obs.only_when_dbd_active = false;
        let mut inp_obs = base_inputs(&cfg_obs);
        inp_obs.dbd.is_foreground = false;
        inp_obs.host.visible_gameplay_count = 0;
        inp_obs.host.tp_layer_visible = false;
        inp_obs.runtime.match_phase = DiagMatchPhase::HudAbsent;
        inp_obs.runtime.hud_absent_ms = 500;
        inp_obs.runtime.hud_absent_over_grace = true;
        inp_obs.runtime.tp_has_match_perks = true;
        inp_obs.runtime.tp_any_assigned = true;
        let rep_obs = evaluate_diagnostics(&inp_obs);
        assert!(
            !rep_obs.checks.iter().any(|c| c.code == "ZERO_RENDERED_LAYERS"),
            "wall-clock HUD grace hide while unfocused with only_when_dbd_active=false must NOT false-warn ZERO_RENDERED_LAYERS: {:?}",
            rep_obs.checks
        );
        assert!(rep_obs
            .checks
            .iter()
            .any(|c| c.code == "HUD_NOT_DETECTED" && c.severity == DiagSeverity::Info));
    }
}
