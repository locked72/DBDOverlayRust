use crate::config::UiLang;

use super::{DiagReport, DiagSeverity};

fn severity_tag(sev: DiagSeverity) -> &'static str {
    match sev {
        DiagSeverity::Ok => "OK",
        DiagSeverity::Info => "INFO",
        DiagSeverity::Warn => "WARN",
        DiagSeverity::Error => "ERROR",
    }
}

/// Strictly allowlisted privacy-safe summary for each diagnostic check code.
/// Raw OS/IO error strings are NEVER interpolated into exported reports (preventing path/username leaks).
fn allowlisted_check_summary(code: &str, lang: UiLang) -> &'static str {
    match code {
        "FSO_DISABLED_DBD" => lang.t(
            "Отключена оптимизация во весь экран (FSO) для DBD",
            "Windows FSO disabled for Dead by Daylight",
        ),
        "FSO_DISABLED_GLOBAL" => lang.t(
            "Отключена глобальная оптимизация во весь экран Windows (GameConfigStore)",
            "Global Windows FSO disabled in GameConfigStore",
        ),
        "FSO_PROBE_FAILED" => lang.t(
            "Не удалось проверить настройки Windows FSO в реестре",
            "Could not query Windows FSO registry state",
        ),
        "DCOMP_OCCLUDED_IN_GAME" => lang.t(
            "Полноэкранная игра перекрыла композитор (DXGI_STATUS_OCCLUDED)",
            "Fullscreen game occluded compositor (DXGI_STATUS_OCCLUDED)",
        ),
        "DCOMP_FALLBACK" => lang.t(
            "Активен резервный режим слоёв (DirectComposition недоступен)",
            "Fallback layered renderer active (DirectComposition unavailable)",
        ),
        "DCOMP_UNHEALTHY" => lang.t(
            "Сбой графического контекста DirectComposition",
            "DirectComposition device state invalid",
        ),
        "HWND_STATE_DRIFT" => lang.t(
            "Окно оверлея потеряло статус Topmost или видимость",
            "Overlay HWND lost Topmost status or OS visibility",
        ),
        "PLACEMENT_AUTO_RECOVERED" => lang.t(
            "Позиции оверлеев автоматически возвращены в область игры/экрана",
            "Overlay positions temporarily auto-contained inside screen/game bounds",
        ),
        "PLACEMENT_OUTSIDE_GAME" => lang.t(
            "Часть оверлеев расположена вне окна игры (на другом мониторе)",
            "Some overlays are positioned outside the active game window",
        ),
        "DBD_NOT_RUNNING" => lang.t("DBD не запущена", "DBD not running"),
        "DBD_LAUNCHER_ONLY" => lang.t("Запущен только лаунчер DBD", "Only DBD launcher detected"),
        "DBD_WINDOW_MINIMIZED_OR_HIDDEN" => lang.t(
            "Окно DBD свёрнуто или временно скрыто",
            "DBD window minimized or temporarily hidden",
        ),
        "NO_OVERLAYS_ENABLED" => lang.t(
            "Ни один игровой оверлей не включён",
            "No gameplay overlays enabled",
        ),
        "ONLY_WHEN_DBD_ACTIVE" => lang.t(
            "Включена опция «Показывать только в окне DBD»",
            "Only-when-DBD-active option is enabled while game is unfocused",
        ),
        "MAP_HIDDEN" => lang.t("Оверлей карты скрыт", "Map overlay is hidden"),
        "CAPTURE_DXGI_FAILED" => lang.t(
            "DXGI-захват экрана недоступен (активен резервный GDI)",
            "DXGI screen capture unavailable (fell back to GDI)",
        ),
        "CAPTURE_STALLED" => lang.t(
            "Захват кадров DXGI завис или перестал обновляться",
            "DXGI frame capture stalled or stopped receiving frames",
        ),
        "CAPTURE_TAB_FAILED" => lang.t(
            "Последний захват таблицы Tab вернул пустой или повреждённый кадр",
            "Last Tab scoreboard capture returned an invalid or blank frame",
        ),
        "OVERLAY_HIDDEN_BY_TAB" => lang.t(
            "Оверлеи временно скрыты из-за открытой таблицы Tab",
            "Overlays temporarily hidden while Tab scoreboard is open",
        ),
        "PERKS_WAITING_FOR_HUD_BIND" => lang.t(
            "Перки из Tab считаны, но не привязаны к портретам HUD",
            "Tab perks read, waiting to bind to HUD portraits",
        ),
        "PERKS_WAITING_FOR_TAB" => lang.t(
            "Перки тиммейтов ждут открытия таблицы Tab в матче",
            "Teammate Perks waiting for a Tab scoreboard read in match",
        ),
        "HUD_NOT_DETECTED" => lang.t(
            "Игровой HUD не обнаружен или скрыт (лобби/меню/масштаб/захват)",
            "Gameplay HUD not detected or hidden (lobby/menu/scale/capture)",
        ),
        "ZERO_RENDERED_LAYERS" => lang.t(
            "Активные оверлеи включены, но отрисовано 0 игровых слоёв",
            "Active overlays enabled, but 0 gameplay layers are rendered",
        ),
        "NO_ACTIVE_OVERLAY_LAYERS" => lang.t(
            "Нет активных игровых слоёв (ожидание события в матче)",
            "No active gameplay layers right now (waiting for match event)",
        ),
        "DBD_INI_SCALE_MISMATCH" => lang.t(
            "Несовпадение масштаба HUD/UI с GameUserSettings.ini",
            "HUD/UI scale mismatch vs GameUserSettings.ini",
        ),
        "OVERLAY_RUNTIME_ERROR" => lang.t(
            "Предупреждение оконного композитора (детали скрыты для приватности)",
            "Overlay compositor warning (raw details omitted for privacy)",
        ),
        "CAPTURE_EXCLUSION_OS_UNSUPPORTED" => lang.t(
            "WDA_EXCLUDEFROMCAPTURE не поддерживается сборкой Windows",
            "WDA_EXCLUDEFROMCAPTURE unsupported on this Windows build",
        ),
        "CONFIG_RECOVERED_BACKUP" => lang.t(
            "Настройки восстановлены из settings.json.bak",
            "Settings restored from settings.json.bak",
        ),
        "CONFIG_RECOVERED_PARTIAL" => lang.t(
            "Часть полей settings.json восстановлена после обновления",
            "Partial settings.json field migration/recovery performed",
        ),
        "CONFIG_DEFAULTS_FALLBACK" => lang.t(
            "Файл настроек повреждён — использованы значения по умолчанию",
            "Settings unreadable — fell back to defaults",
        ),
        "CONFIG_READ_IO_ERROR" => lang.t(
            "Временная ошибка чтения settings.json — автосохранение приостановлено",
            "Temporary settings.json read error — auto-save paused",
        ),
        "CONFIG_SAVE_ERROR" => lang.t(
            "Ошибка сохранения файла настроек (путь скрыт для приватности)",
            "Settings save failed (raw path/message omitted for privacy)",
        ),
        "ALL_OK" => lang.t(
            "Ошибок API/настроек не найдено (физическая видимость проверяется тестовым баннером)",
            "No API/config issues found (physical FSE visibility requires Test Overlay check)",
        ),
        _ => "Diagnostic check",
    }
}

/// Formats a strict-allowlist, privacy-safe diagnostic report suitable for copying and sending
/// to the developer. NEVER includes usernames, file paths, raw OS error messages, window titles,
/// SWF room codes, player nicknames, IP addresses, or process command lines.
pub fn format_support_report(report: &DiagReport, lang: UiLang) -> String {
    let mut out = String::with_capacity(1400);
    out.push_str("=== DBD Overlay Suite Diagnostic Report ===\n");
    out.push_str(&format!(
        "App: v{} | Theme: {:?} | Lang: {:?} | Launch: {:?} | Elevated: {}\n",
        report.app_version,
        report.ui_theme,
        report.ui_lang,
        report.launch_mode,
        if report.system.app_elevated { "yes" } else { "no" },
    ));
    out.push_str(&format!(
        "OS: Windows Build {} | GPU: {}\n",
        report.system.windows_build,
        sanitize_single_line(&report.system.gpu_adapter),
    ));
    out.push_str(&format!(
        "Monitors ({}): {}\n",
        report.monitors.len(),
        report
            .monitors
            .iter()
            .enumerate()
            .map(|(i, m)| format!(
                "#{}{} {}x{}@{},{} ({}%)",
                i + 1,
                if m.primary { "*" } else { "" },
                m.width,
                m.height,
                m.x,
                m.y,
                (m.dpi_x.max(96) * 100) / 96
            ))
            .collect::<Vec<_>>()
            .join(", ")
    ));

    let dbd_line = match report.dbd.window {
        Some(w) => format!(
            "{:?} | client={}x{}@{},{} | fg={} | borderless_popup={} | fills_monitor={}",
            report.dbd.process_kind,
            w.width,
            w.height,
            w.x,
            w.y,
            report.dbd.is_foreground,
            report.dbd.is_borderless_or_popup,
            report.dbd.fills_monitor
        ),
        None => format!(
            "{:?} | window=none | minimized={} | cloaked={}",
            report.dbd.process_kind, report.dbd.is_minimized, report.dbd.is_cloaked
        ),
    };
    out.push_str(&format!("DBD: {dbd_line}\n"));

    if let Some(ref ini) = report.dbd_ini_summary {
        out.push_str(&format!(
            "DBD INI: mode={} | res={} | hud={}% | ui={}% (app hud={}% ui={}%)\n",
            ini.fullscreen_mode
                .map(|m| match m {
                    0 => "Fullscreen(0)",
                    1 => "Borderless(1)",
                    2 => "Windowed(2)",
                    _ => "Other",
                })
                .unwrap_or("unknown"),
            ini.resolution
                .map(|(w, h)| format!("{w}x{h}"))
                .unwrap_or_else(|| "unknown".into()),
            ini.hud_scale_pct,
            ini.ui_scale_pct,
            report.app_hud_scale_pct,
            report.app_ui_scale_pct,
        ));
    } else {
        out.push_str(&format!(
            "DBD INI: not_found (app hud={}% ui={}%)\n",
            report.app_hud_scale_pct, report.app_ui_scale_pct
        ));
    }

    out.push_str(&format!(
        "FSO: hkcu_dbd_disabled={} | hklm_dbd_disabled={} | global_disabled={} | mode={:?} | read_err={}\n",
        report.fso.hkcu_dbd_fso_disabled,
        report.fso.hklm_dbd_fso_disabled,
        report.fso.global_fso_disabled,
        report.fso.fse_behavior_mode,
        report.fso.read_error,
    ));

    let t = &report.host;
    let canvas_str = t
        .canvas_rect
        .map(|(x, y, w, h)| format!("{w}x{h}@{x},{y}"))
        .unwrap_or_else(|| "none".into());
    out.push_str(&format!(
        "Compositor: backend={} | compat_legacy={} | dcomp_ok={} | occluded={} ({}ms) | hr=0x{:08X} | canvas={} | visible_layers={} | overflow={}\n",
        t.backend.code(),
        t.compat_legacy_active,
        t.dcomp_healthy,
        t.dcomp_occluded,
        t.occluded_for_ms,
        t.last_present_hr as u32,
        canvas_str,
        t.visible_gameplay_count,
        t.overflow_count,
    ));
    out.push_str(&format!(
        "HWND: os_visible={} | cloaked={} | topmost={} | unhealthy={} | z_reasserts={} | dcomp_rebuilds={} | display_changes={}\n",
        t.os_hwnd_visible,
        t.os_hwnd_cloaked,
        t.os_hwnd_topmost,
        t.unhealthy_hwnd_count,
        t.z_reassert_count,
        t.dcomp_rebuild_count,
        t.display_change_count,
    ));
    out.push_str(&format!(
        "Settings: only_when_dbd_active={} | obs_mode={:?} | exclude_capture={} | optical={} | edit_mode={} | dxgi_capture={} | config_health={:?} (backup={}, corrupt_saved={})\n",
        report.only_when_dbd_active,
        report.obs_capture_mode,
        report.exclude_from_capture,
        report.optical_enabled,
        report.edit_mode,
        report.using_dxgi_capture,
        report.config_health.health,
        report.config_health.has_backup,
        report.config_health.corrupt_preserved,
    ));
    let rt = &report.runtime;
    out.push_str(&format!(
        "Runtime: phase={:?} | hud_absent_ms={} | tab_hides_perks={} | tp_read={} | tp_bound={} | tp_demo={} | tp_hud_slots={} | tab_cap_fail={} | cap_gdi={} | dxgi_init_fail={} | dxgi_lost={} | wd_resets={} | cap_timeouts={}\n",
        rt.match_phase,
        rt.hud_absent_ms,
        rt.tab_hides_perks,
        rt.tp_has_match_perks,
        rt.tp_any_assigned,
        rt.tp_is_demo,
        rt.tp_hud_known_slots,
        rt.last_tab_capture_failed,
        rt.capture.client_needs_gdi,
        rt.capture.dxgi_init_failures,
        rt.capture.dxgi_access_lost_streak,
        rt.capture.watchdog_resets,
        rt.capture.consecutive_timeouts,
    ));
    out.push_str("PhysicalVisibility: unverified_by_api (confirm visually via Test Overlay 6s)\n");

    if !report.placements.is_empty() {
        out.push_str("Custom Placements:\n");
        for p in &report.placements {
            out.push_str(&format!(
                "  - {:?}: {:?} saved=({},{}) resolved=({},{}) size={}x{}\n",
                p.id, p.status, p.saved_xy.0, p.saved_xy.1, p.resolved_xy.0, p.resolved_xy.1, p.size.0, p.size.1
            ));
        }
    }

    out.push_str(&format!("Checks ({}):\n", severity_tag(report.overall)));
    for c in &report.checks {
        out.push_str(&format!(
            "  [{}] {}: {}\n",
            severity_tag(c.severity),
            c.code,
            allowlisted_check_summary(c.code, lang),
        ));
    }

    if !t.recent_repairs.is_empty() {
        out.push_str("Recent Auto-Repairs:\n");
        for ev in t.recent_repairs.iter().rev().take(12).rev() {
            out.push_str(&format!("  +{}s [{:?}]\n", ev.uptime_sec, ev.kind));
        }
    }

    out.push_str("=== End Report ===");
    out
}

fn sanitize_single_line(s: &str) -> String {
    s.replace(['\r', '\n'], " ")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::capture::{DbdProcessKind, DbdWindowTelemetry, MonitorSnap, WindowRect};
    use crate::config::{Config, ConfigLoadHealth, ConfigLoadSummary, ObsCaptureMode, UiTheme};
    use crate::diagnostics::{evaluate_diagnostics, DiagInputs, IniDiagSnapshot};
    use crate::diagnostics::system::{FsoProbe, SystemEnvSummary};
    use crate::overlay::{OverlayBackendKind, OverlayHostTelemetry};

    #[test]
    fn support_report_never_leaks_paths_usernames_nicks_swf_codes_or_raw_errors() {
        let mut cfg = Config::default();
        cfg.player1 = "SecretPlayerAlpha".into();
        cfg.player2 = "SecretOpponentBeta".into();
        cfg.swf_nick = "PrivateSwfNick99".into();
        cfg.swf_last_invite = "SWF-SECRET-INVITE-12345".into();
        cfg.swf_relay_url = "wss://192.168.1.42:8443/secret".into();
        cfg.map_custom_dir = r"C:\Users\SuperSecretUser\Desktop\MyMaps".into();
        cfg.streak_portrait_path = r"C:\Users\SuperSecretUser\Pictures\me.png".into();
        cfg.ui_theme = UiTheme::Graphite;
        cfg.obs_capture_mode = ObsCaptureMode::Standard;

        // Adversarial injection of paths, usernames, URLs, IPs, and invite codes into BOTH error fields!
        let adversarial_overlay_err =
            r"Failed at C:\Users\Alice\AppData\Local\secret.dll via https://10.0.0.5:9000/SWF-LEAK";
        let adversarial_save_err =
            r"Access denied writing C:\Users\BobPrivate\AppData\Roaming\DBDOverlaySuite\settings.json";

        let report = evaluate_diagnostics(&DiagInputs {
            app_version: "5.2.0",
            launch_mode: crate::LaunchMode::Updated,
            cfg: &cfg,
            config_health: ConfigLoadSummary {
                health: ConfigLoadHealth::Ok,
                has_backup: true,
                corrupt_preserved: false,
            },
            system: SystemEnvSummary {
                windows_build: 26100,
                gpu_adapter: "NVIDIA GeForce RTX 4070".into(),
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
            fso: FsoProbe {
                hkcu_dbd_fso_disabled: true,
                hklm_dbd_fso_disabled: false,
                global_fso_disabled: false,
                fse_behavior_mode: Some(0),
                read_error: false,
            },
            host: OverlayHostTelemetry {
                backend: OverlayBackendKind::UnifiedDComp,
                visible_gameplay_count: 2,
                os_hwnd_visible: true,
                os_hwnd_topmost: true,
                ..OverlayHostTelemetry::default()
            },
            runtime: crate::diagnostics::RuntimeDiagSnapshot::default(),
            placements: Vec::new(),
            using_dxgi_capture: true,
            overlay_error: Some(adversarial_overlay_err),
            config_save_error: Some(adversarial_save_err),
        });

        for lang in [UiLang::Ru, UiLang::En] {
            let txt = format_support_report(&report, lang);
            assert!(txt.contains("1280x720"));
            assert!(txt.contains("NVIDIA GeForce RTX 4070"));
            assert!(txt.contains("hkcu_dbd_disabled=true"));
            assert!(txt.contains("OVERLAY_RUNTIME_ERROR"));
            assert!(txt.contains("CONFIG_SAVE_ERROR"));
            assert!(txt.contains("Runtime: phase=Unknown"));
            for forbidden in [
                "SecretPlayerAlpha",
                "SecretOpponentBeta",
                "PrivateSwfNick99",
                "SWF-SECRET-INVITE-12345",
                "192.168.1.42",
                "SuperSecretUser",
                "Alice",
                "BobPrivate",
                "10.0.0.5",
                "SWF-LEAK",
                "C:\\Users",
                "MyMaps",
                "me.png",
            ] {
                assert!(
                    !txt.contains(forbidden),
                    "support report leaked forbidden secret `{forbidden}`:\n{txt}"
                );
            }
        }
    }
}
