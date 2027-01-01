use std::time::{Duration, Instant};

use crate::capture::DbdProcessKind;
use crate::diagnostics::report::format_support_report;
use crate::diagnostics::{
    bring_outside_overlays_into_game, collect_live_diagnostics, DiagFixAction, DiagMatchPhase,
    DiagReport, DiagSeverity, RuntimeDiagSnapshot,
};
use crate::overlay::placement::{cached_monitor_rects, recorded_placements_snapshot};
use crate::ui::*;

#[derive(Clone, Default)]
struct DiagUiState {
    report: Option<DiagReport>,
    refreshed_at: Option<Instant>,
    status_note: Option<(bool, String, Instant)>,
    show_repairs: bool,
}

fn diag_state_id() -> egui::Id {
    egui::Id::new("dbd_overlay_diagnostics_ui_state")
}

fn load_diag_state(ctx: &egui::Context) -> DiagUiState {
    ctx.data(|d| d.get_temp::<DiagUiState>(diag_state_id()))
        .unwrap_or_default()
}

fn store_diag_state(ctx: &egui::Context, state: DiagUiState) {
    ctx.data_mut(|d| d.insert_temp(diag_state_id(), state));
}

fn severity_color(sev: DiagSeverity, palette: UiPalette) -> Color32 {
    match sev {
        DiagSeverity::Ok => palette.status_ok,
        DiagSeverity::Info => palette.accent,
        DiagSeverity::Warn => palette.status_warn,
        DiagSeverity::Error => palette.danger_text,
    }
}

impl DbdSuiteApp {
    pub(in crate::ui) fn ensure_diagnostics_report(
        &self,
        ctx: &egui::Context,
        max_age: Duration,
        force: bool,
    ) -> DiagReport {
        let mut st = load_diag_state(ctx);
        let stale = force
            || st.report.is_none()
            || st
                .refreshed_at
                .is_none_or(|t| t.elapsed() >= max_age);
        if stale {
            let (cfg, host_tel, runtime_diag, using_dxgi, overlay_err, save_err) = {
                let s = self.shared.read_or_recover();
                let now = Instant::now();
                let (match_phase, hud_absent_ms) = match s.match_state.phase {
                    crate::match_state::MatchPhase::Unknown => (DiagMatchPhase::Unknown, 0),
                    crate::match_state::MatchPhase::Lobby { .. } => (DiagMatchPhase::Lobby, 0),
                    crate::match_state::MatchPhase::InMatch { .. } => (DiagMatchPhase::InMatch, 0),
                    crate::match_state::MatchPhase::HudAbsent { .. } => (
                        DiagMatchPhase::HudAbsent,
                        s.match_state
                            .effective_hud_absent_duration(now)
                            .map_or(0, |d| d.as_millis().min(u64::MAX as u128) as u64),
                    ),
                };
                let (_, _, tp_hud_known_slots) = s.tp.hud_summary();
                let runtime_diag = RuntimeDiagSnapshot {
                    match_phase,
                    hud_absent_ms,
                    hud_absent_over_grace: s
                        .match_state
                        .hud_absent_for(MatchState::ESC_HUD_GRACE, now),
                    tab_hides_perks: s.tab_hides_perks,
                    tp_has_match_perks: s.tp.has_match_perks(),
                    tp_any_assigned: s.tp.any_assigned(),
                    tp_is_demo: s.tp.is_demo(),
                    tp_hud_known_slots,
                    last_tab_capture_failed: s.last_tab_capture_failed,
                    capture: s.diag_capture,
                };
                (
                    s.cfg.clone(),
                    s.diag_host_telemetry.clone(),
                    runtime_diag,
                    s.using_dxgi,
                    s.overlay_error.clone(),
                    s.config_save_error.clone(),
                )
            };
            let elevated = super::is_current_process_elevated();
            let report = collect_live_diagnostics(
                &cfg,
                host_tel,
                runtime_diag,
                using_dxgi,
                overlay_err.as_deref(),
                save_err.as_deref(),
                elevated,
            );
            st.report = Some(report.clone());
            st.refreshed_at = Some(Instant::now());
            store_diag_state(ctx, st);
            report
        } else {
            st.report.expect("diagnostics report cached")
        }
    }

    pub(in crate::ui) fn set_diagnostics_note(ctx: &egui::Context, is_err: bool, msg: String) {
        let mut st = load_diag_state(ctx);
        st.status_note = Some((is_err, msg, Instant::now()));
        store_diag_state(ctx, st);
    }

    pub(in crate::ui) fn apply_diagnostics_fix(
        &mut self,
        ctx: &egui::Context,
        action: DiagFixAction,
        lang: UiLang,
    ) {
        let mut cfg_changed = false;
        let mut note: Option<(bool, String)> = None;
        match action {
            DiagFixAction::RestartOverlays => {
                self.shared.write_or_recover().request_overlay_recovery();
                note = Some((
                    false,
                    lang.t(
                        "Оверлеи и захват экрана перезапущены.",
                        "Overlays and capture pipeline restarted.",
                    )
                    .to_owned(),
                ));
            }
            DiagFixAction::EnableCompatLegacyMode => {
                self.shared
                    .write_or_recover()
                    .set_diag_compat_legacy_mode(true);
                note = Some((
                    false,
                    lang.t(
                        "Включён режим совместимости (слои) на текущую сессию.",
                        "Compatibility Mode (layered windows) enabled for this session.",
                    )
                    .to_owned(),
                ));
            }
            DiagFixAction::RepairHkcuDbdFso => match crate::diagnostics::system::repair_hkcu_dbd_fso() {
                Ok(0) => {
                    let after = crate::diagnostics::system::probe_fso_settings();
                    note = Some((
                        after.hkcu_dbd_fso_disabled || after.hklm_dbd_fso_disabled,
                        if after.hklm_dbd_fso_disabled {
                            lang.t(
                                "Записей HKCU не найдено, но осталась системная блокировка HKLM — снимите галочку вручную в свойствах exe.",
                                "No HKCU entry found, but a system-wide HKLM restriction remains — uncheck it in exe Properties.",
                            )
                            .to_owned()
                        } else {
                            lang.t(
                                "Изменения не потребовались (активных блокировок FSO для DBD в HKCU не найдено).",
                                "No changes needed (no active HKCU FSO restriction found for DBD).",
                            )
                            .to_owned()
                        },
                    ));
                }
                Ok(n) => {
                    let after = crate::diagnostics::system::probe_fso_settings();
                    let extra_ru = if after.hklm_dbd_fso_disabled {
                        " Внимание: системный флаг HKLM всё ещё активен."
                    } else {
                        ""
                    };
                    let extra_en = if after.hklm_dbd_fso_disabled {
                        " Note: a system-wide HKLM flag still remains."
                    } else {
                        ""
                    };
                    note = Some((
                        after.hkcu_dbd_fso_disabled,
                        if lang.is_en() {
                            format!("DBD Fullscreen Optimizations re-enabled ({n} HKCU entry updated). Restart DBD to apply.{extra_en}")
                        } else {
                            format!("Оптимизация во весь экран (FSO) для DBD включена (обновлено записей HKCU: {n}). Перезапустите DBD.{extra_ru}")
                        },
                    ));
                }
                Err(err) => {
                    note = Some((true, err.format(lang)));
                }
            },
            DiagFixAction::RepairGlobalFso => match crate::diagnostics::system::repair_global_fso_store() {
                Ok(0) => {
                    note = Some((
                        false,
                        lang.t(
                            "Глобальный параметр Windows FSO уже включён.",
                            "Global Windows FSO setting is already enabled.",
                        )
                        .to_owned(),
                    ));
                }
                Ok(n) => {
                    let after = crate::diagnostics::system::probe_fso_settings();
                    note = Some((
                        after.global_fso_disabled,
                        if lang.is_en() {
                            format!("Windows global FSO restored ({n} key updated). Restart DBD to apply.")
                        } else {
                            format!("Глобальный FSO Windows восстановлен (обновлено параметров: {n}). Перезапустите DBD.")
                        },
                    ));
                }
                Err(err) => {
                    note = Some((true, err.format(lang)));
                }
            },
            DiagFixAction::BringOverlaysIntoGame => {
                let monitors = cached_monitor_rects();
                let recorded = recorded_placements_snapshot();
                // Freshly verify a visible, non-minimized, non-cloaked Shipping DBD window
                // (never relying on cached `last_dbd_window` or a launcher splash HWND!).
                let live_dbd = crate::capture::dbd_window_telemetry(&monitors);
                let res = {
                    let mut s = self.shared.write_or_recover();
                    let r = bring_outside_overlays_into_game(
                        &mut s.cfg,
                        &live_dbd,
                        &monitors,
                        &recorded,
                    );
                    if matches!(r, Ok(n) if n > 0) {
                        s.overlays_dirty = true;
                    }
                    r
                };
                match res {
                    Ok(moved) if moved > 0 => {
                        cfg_changed = true;
                        note = Some((
                            false,
                            if lang.is_en() {
                                format!("Moved {moved} overlay(s) cleanly into the active DBD window.")
                            } else {
                                format!("Перенесено оверлеев в окно DBD: {moved}.")
                            },
                        ));
                    }
                    Ok(_) => {
                        note = Some((
                            false,
                            lang.t(
                                "Все включённые оверлеи уже находятся в пределах окна игры.",
                                "All enabled overlays are already inside the game window.",
                            )
                            .to_owned(),
                        ));
                    }
                    Err(_) => {
                        note = Some((
                            true,
                            lang.t(
                                "Разверните окно Dead by Daylight, чтобы перенести оверлеи точно внутрь игры (настройки не изменены).",
                                "Restore the Dead by Daylight window first so overlays can be moved accurately (settings untouched).",
                            )
                            .to_owned(),
                        ));
                    }
                }
            }
            DiagFixAction::SyncDbdIniScales => match crate::config::read_local_dbd_ini() {
                Ok(dbd) => {
                    let mut s = self.shared.write_or_recover();
                    dbd.apply_to_config(&mut s.cfg);
                    s.overlays_dirty = true;
                    cfg_changed = true;
                    note = Some((
                        false,
                        if lang.is_en() {
                            format!("Synced from DBD: {}", dbd.summary(lang))
                        } else {
                            format!("Синхронизировано с DBD: {}", dbd.summary(lang))
                        },
                    ));
                }
                Err(err) => {
                    note = Some((true, err));
                }
            },
            DiagFixAction::ShowHiddenMap => {
                {
                    let mut s = self.shared.write_or_recover();
                    s.cfg.map.enabled = true;
                    s.cfg.map_hidden = false;
                    s.cfg.map_auto_hidden = false;
                    s.match_state.hidden_by_endgame_at = None;
                    s.overlays_dirty = true;
                }
                cfg_changed = true;
                note = Some((
                    false,
                    lang.t("Оверлей карты снова показан.", "Map overlay is now visible.").to_owned(),
                ));
            }
            DiagFixAction::DisableExcludeFromCapture => {
                {
                    let mut s = self.shared.write_or_recover();
                    s.cfg.exclude_from_capture = false;
                    s.overlay_error = None;
                    s.overlays_dirty = true;
                }
                cfg_changed = true;
                note = Some((
                    false,
                    lang.t("Скрытие от захвата отключено.", "Capture exclusion disabled.").to_owned(),
                ));
            }
            DiagFixAction::EnableFirstOverlay => {
                {
                    let mut s = self.shared.write_or_recover();
                    s.set_1v1_enabled(true);
                    s.overlays_dirty = true;
                }
                cfg_changed = true;
                note = Some((
                    false,
                    lang.t("Включён модуль 1v1 Таймера.", "1v1 Timer overlay enabled.").to_owned(),
                ));
            }
            DiagFixAction::RelaunchAsAdmin => match super::relaunch_as_admin() {
                Ok(()) => {
                    ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                }
                Err(super::RelaunchAdminError::Cancelled) => {
                    note = Some((
                        false,
                        lang.t(
                            "Перезапуск от администратора отменён.",
                            "Administrator relaunch was cancelled.",
                        )
                        .to_owned(),
                    ));
                }
                Err(super::RelaunchAdminError::Failed(err)) => {
                    note = Some((true, err));
                }
            },
            DiagFixAction::ReloadSettings => {
                let (reloaded, summary) = crate::config::Config::reload_from_disk();
                if summary.health == crate::config::ConfigLoadHealth::ReadIoErrorFallback {
                    note = Some((
                        true,
                        lang.t(
                            "Файл settings.json всё ещё недоступен для чтения. Закройте программы, блокирующие файл, и попробуйте снова.",
                            "settings.json is still unreadable. Close any app locking the file and try again.",
                        )
                        .to_owned(),
                    ));
                } else {
                    {
                        let mut s = self.shared.write_or_recover();
                        s.cfg = reloaded;
                        s.config_save_error = None;
                        s.overlays_dirty = true;
                    }
                    crate::overlay::placement::invalidate_recorded_placements();
                    self.dirty_cfg = false;
                    self.save_err_retries = 0;
                    note = Some((
                        false,
                        lang.t(
                            "Настройки успешно перечитаны с диска, автосохранение возобновлено.",
                            "Settings reloaded cleanly from disk; auto-save resumed.",
                        )
                        .to_owned(),
                    ));
                }
            }
        }
        if cfg_changed {
            self.mark_dirty();
        }
        if let Some((is_err, msg)) = note {
            Self::set_diagnostics_note(ctx, is_err, msg);
        }
        let _ = self.ensure_diagnostics_report(ctx, Duration::ZERO, true);
        ctx.request_repaint();
    }

    pub(in crate::ui) fn ui_diagnostics_section(&mut self, ui: &mut egui::Ui) {
        let palette = ui_palette(ui);
        let lang = current_lang(ui.ctx());
        let ctx = ui.ctx().clone();
        let report = self.ensure_diagnostics_report(&ctx, Duration::from_secs(2), false);
        let mut st = load_diag_state(&ctx);

        let force_open_diag = has_glass_section_request(&ctx, &["diagnostics"]);
        glass_section(ui, "diagnostics");
        section_label(
            ui,
            lang.t("ДИАГНОСТИКА И ВОССТАНОВЛЕНИЕ", "DIAGNOSTICS & AUTO-REPAIR"),
        );

        let mut action_to_run: Option<DiagFixAction> = None;
        let mut do_recheck = false;
        let mut do_test_overlay = false;
        let mut do_copy_report = false;
        let mut compat_toggle_val = self.shared.read_or_recover().diag_compat_legacy_mode;
        let prev_compat = compat_toggle_val;

        settings_group(ui, |ui| {
            // 1. Live overall health summary + 4 key metrics
            ui.horizontal_wrapped(|ui| {
                status_dot(ui, severity_color(report.overall, palette));
                let summary_text = match report.overall {
                    DiagSeverity::Ok => lang.t(
                        "Ошибок API/настроек не найдено · проверьте видимость тестом",
                        "No API/config issues · confirm visibility with Test",
                    )
                    .to_owned(),
                    DiagSeverity::Info => lang.t("Работает штатно · есть пояснения", "Healthy · informational notes").to_owned(),
                    DiagSeverity::Warn => {
                        let n = report.issue_count();
                        if lang.is_en() {
                            format!("Attention recommended ({n})")
                        } else {
                            format!("Есть замечания ({n})")
                        }
                    }
                    DiagSeverity::Error => {
                        let n = report.issue_count();
                        if lang.is_en() {
                            format!("Action required ({n})")
                        } else {
                            format!("Обнаружены проблемы ({n})")
                        }
                    }
                };
                ui.label(text_semibold(summary_text, 13.0, palette.text));
            });

            ui.add_space(6.0);
            let dbd_metric = match report.dbd.window {
                Some(w) => format!(
                    "{}×{}{}",
                    w.width,
                    w.height,
                    if report.dbd.is_foreground {
                        lang.t(" (в фокусе)", " (focused)")
                    } else {
                        ""
                    }
                ),
                None => match report.dbd.process_kind {
                    DbdProcessKind::None => lang.t("не запущена", "not running").to_owned(),
                    DbdProcessKind::LauncherOnly => lang.t("лаунчер", "launcher").to_owned(),
                    DbdProcessKind::Shipping if report.dbd.is_minimized => {
                        lang.t("свёрнута", "minimized").to_owned()
                    }
                    DbdProcessKind::Shipping => lang.t("окно скрыто", "window hidden").to_owned(),
                },
            };
            let (fso_metric, fso_col) = if report.fso.any_fso_disabled() {
                (lang.t("Отключена (конфликт)", "Disabled (conflict)"), palette.danger_text)
            } else if report.fso.read_error {
                (lang.t("Неизвестно", "Unknown"), palette.status_warn)
            } else {
                (lang.t("Включена (ОК)", "Enabled (OK)"), palette.status_ok)
            };
            let mon_metric = if report.monitors.len() == 1 {
                let m = report.monitors[0];
                format!("{}×{} ({}%)", m.width, m.height, (m.dpi_x.max(96) * 100) / 96)
            } else {
                format!(
                    "{} {}",
                    report.monitors.len(),
                    lang.t("монитора(ов)", "monitors")
                )
            };

            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing.x = 12.0;
                for (lbl, val, accent_col) in [
                    (
                        lang.t("Рендер:", "Renderer:"),
                        report.host.backend.label(lang).to_owned(),
                        palette.text,
                    ),
                    (lang.t("DBD:", "DBD:"), dbd_metric, palette.text),
                    ("FSO:", fso_metric.to_owned(), fso_col),
                    (lang.t("Экран:", "Display:"), mon_metric, palette.text),
                ] {
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 4.0;
                        ui.label(RichText::new(lbl).size(11.3).color(palette.muted));
                        ui.label(text_medium(val, 11.3, accent_col));
                    });
                }
            });

            ui.add_space(8.0);
            // 2. Primary action bar: Test Overlay / Restart / Re-check / Copy Report
            ui.horizontal_wrapped(|ui| {
                let test_lbl = lang.t("Тестовый оверлей (6с)", "Test Overlay (6s)");
                let test_clicked = if report.has_actionable_issue() {
                    primary_button(ui, test_lbl, Vec2::new(0.0, 28.0)).clicked()
                } else {
                    secondary_button(ui, test_lbl, Vec2::new(0.0, 28.0)).clicked()
                };
                if test_clicked {
                    do_test_overlay = true;
                }
                if secondary_button(
                    ui,
                    lang.t("Перезапустить оверлеи", "Restart Overlays"),
                    Vec2::new(0.0, 28.0),
                )
                .clicked()
                {
                    action_to_run = Some(DiagFixAction::RestartOverlays);
                }
                if secondary_button(
                    ui,
                    lang.t("Проверить заново", "Re-check"),
                    Vec2::new(0.0, 28.0),
                )
                .clicked()
                {
                    do_recheck = true;
                }
                if secondary_button(
                    ui,
                    lang.t("Скопировать отчёт", "Copy Report"),
                    Vec2::new(0.0, 28.0),
                )
                .on_hover_text(lang.t(
                    "Копирует диагностический отчёт без имён пользователей, путей, ников и кодов комнат",
                    "Copies a privacy-safe support report (no usernames, file paths, nicknames, or room codes)",
                ))
                .clicked()
                {
                    do_copy_report = true;
                }
            });

            if let Some((is_err, ref msg, at)) = st.status_note {
                if at.elapsed() < Duration::from_secs(12) {
                    ui.add_space(6.0);
                    ui.label(
                        RichText::new(msg)
                            .size(11.3)
                            .color(if is_err { palette.danger_text } else { palette.status_ok }),
                    );
                }
            }

            let draw_check_item = |ui: &mut egui::Ui,
                                   check: &crate::diagnostics::DiagCheck,
                                   action_to_run: &mut Option<DiagFixAction>| {
                let title = if lang.is_en() { &check.title_en } else { &check.title_ru };
                let detail = if lang.is_en() { &check.detail_en } else { &check.detail_ru };
                let col = severity_color(check.severity, palette);
                ui.horizontal_wrapped(|ui| {
                    status_dot(ui, col);
                    ui.label(text_medium(title, 12.2, palette.text));
                });
                ui.indent(egui::Id::new(("diag_check_indent", check.code)), |ui| {
                    ui.label(RichText::new(detail).size(11.3).color(palette.secondary));
                    if let Some(fix) = check.fix {
                        ui.add_space(4.0);
                        let is_primary = matches!(check.severity, DiagSeverity::Error);
                        let btn = if is_primary {
                            primary_button(ui, fix.button_label(lang), Vec2::new(0.0, 26.0))
                        } else {
                            secondary_button(ui, fix.button_label(lang), Vec2::new(0.0, 26.0))
                        };
                        if btn.clicked() {
                            *action_to_run = Some(fix);
                        }
                    }
                });
            };

            // 3. Surface any actionable warnings/errors immediately; keep routine checks + compat switch cleanly collapsible.
            let actionable: Vec<&crate::diagnostics::DiagCheck> = report
                .checks
                .iter()
                .filter(|c| matches!(c.severity, DiagSeverity::Warn | DiagSeverity::Error))
                .collect();
            let routine: Vec<&crate::diagnostics::DiagCheck> = report
                .checks
                .iter()
                .filter(|c| !matches!(c.severity, DiagSeverity::Warn | DiagSeverity::Error))
                .collect();

            if !actionable.is_empty() {
                row_divider(ui);
                for (idx, check) in actionable.iter().enumerate() {
                    if idx > 0 {
                        ui.add_space(6.0);
                    }
                    draw_check_item(ui, check, &mut action_to_run);
                }
            }

            row_divider(ui);
            let diag_details_summary = if compat_toggle_val {
                lang.t("Режим совместимости: Вкл", "Compatibility Mode: On").to_owned()
            } else if lang.is_en() {
                format!("{} checks · Compatibility Mode", routine.len())
            } else {
                format!("Проверок: {} · режим совместимости", routine.len())
            };
            disclosure_row(
                ui,
                "diag_routine_and_compat",
                lang.t(
                    "Подробные проверки и режим совместимости",
                    "Detailed checks & compatibility mode",
                ),
                Some(&diag_details_summary),
                compat_toggle_val,
                force_open_diag,
                |ui| {
                    setting_toggle_row(
                        ui,
                        lang.t(
                            "Режим совместимости (классические слои)",
                            "Compatibility Mode (Classic Layered Windows)",
                        ),
                        Some(lang.t(
                            "Временный переключатель только на текущую сессию (настройки не меняются). Помогает, если драйвер GPU/FSO конфликтует с DirectComposition.",
                            "Session-local switch only (never modifies your saved settings). Useful if a GPU driver or fullscreen mode conflicts with DirectComposition.",
                        )),
                        None,
                        &mut compat_toggle_val,
                    );
                    if !routine.is_empty() {
                        row_divider(ui);
                        for (idx, check) in routine.iter().enumerate() {
                            if idx > 0 {
                                ui.add_space(6.0);
                            }
                            draw_check_item(ui, check, &mut action_to_run);
                        }
                    }
                },
            );

            // 5. Recent automatic self-healing log (expandable, zero clutter by default)
            if !report.host.recent_repairs.is_empty() {
                row_divider(ui);
                let count = report.host.recent_repairs.len();
                let header = if lang.is_en() {
                    format!(
                        "{} Auto-repairs this session ({count})",
                        if st.show_repairs { "▾" } else { "▸" }
                    )
                } else {
                    format!(
                        "{} Автовосстановления за сессию ({count})",
                        if st.show_repairs { "▾" } else { "▸" }
                    )
                };
                if ui
                    .add(
                        egui::Button::new(RichText::new(header).size(11.5).color(palette.secondary))
                            .frame(false),
                    )
                    .clicked()
                {
                    st.show_repairs = !st.show_repairs;
                    store_diag_state(&ctx, st.clone());
                }
                if st.show_repairs {
                    ui.add_space(4.0);
                    for ev in report.host.recent_repairs.iter().rev().take(8) {
                        let msg = if lang.is_en() { &ev.detail_en } else { &ev.detail_ru };
                        ui.label(
                            RichText::new(format!("+{}s · {msg}", ev.uptime_sec))
                                .size(11.0)
                                .color(palette.muted),
                        );
                    }
                }
            }
        });

        if compat_toggle_val != prev_compat {
            self.shared
                .write_or_recover()
                .set_diag_compat_legacy_mode(compat_toggle_val);
            let _ = self.ensure_diagnostics_report(&ctx, Duration::ZERO, true);
            ctx.request_repaint();
        }
        if do_test_overlay {
            self.shared
                .write_or_recover()
                .trigger_diag_test_overlay(Duration::from_secs(6));
            Self::set_diagnostics_note(
                &ctx,
                false,
                lang.t(
                    "Тестовый баннер показан на 6 секунд — переключитесь в DBD для проверки видимости.",
                    "Test banner shown for 6 seconds — switch into DBD to confirm visibility.",
                )
                .to_owned(),
            );
            ctx.request_repaint();
        }
        if do_recheck {
            let _ = self.ensure_diagnostics_report(&ctx, Duration::ZERO, true);
            Self::set_diagnostics_note(
                &ctx,
                false,
                lang.t("Диагностика обновлена.", "Diagnostics refreshed.").to_owned(),
            );
            ctx.request_repaint();
        }
        if do_copy_report {
            let txt = format_support_report(&report, lang);
            ctx.copy_text(txt);
            Self::set_diagnostics_note(
                &ctx,
                false,
                lang.t(
                    "Диагностический отчёт скопирован в буфер обмена (без личных данных и путей).",
                    "Privacy-safe diagnostic report copied to clipboard (no personal data or paths).",
                )
                .to_owned(),
            );
            ctx.request_repaint();
        }
        if let Some(fix) = action_to_run {
            self.apply_diagnostics_fix(&ctx, fix, lang);
        }
    }

    pub(in crate::ui) fn open_diagnostics_page(&mut self, ctx: &egui::Context, glass: bool) {
        self.select_tab(ctx, Tab::Settings, glass);
        ctx.data_mut(|d| {
            d.insert_temp(egui::Id::new("glass-section-request"), "diagnostics");
        });
        ctx.request_repaint();
    }
}
