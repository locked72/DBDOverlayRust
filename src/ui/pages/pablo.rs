use crate::ui::*;
use crate::ui_kit::{font_medium, font_semibold};
use egui::{Pos2, Sense};

impl DbdSuiteApp {
    pub(in crate::ui) fn ui_pablo(&mut self, ui: &mut egui::Ui) {
        let palette = ui_palette(ui);
        let lang = current_lang(ui.ctx());
        let mut changed = false;
        let mut trigger_builtin_ocr_dl = false;
        let mut hex_pos_req = false;
        let mut hex_pos_confirm = false;
        let mut hex_pos_cancel = false;
        let mut hex_pos_restore = false;
        let confirming_hex_pos = !self.topbar_tools.reset_pos_open
            && self.topbar_tools.pending_reset_confirm
                == Some(PendingPositionReset::Single(OverlayPosSlot::HexTracker));
        page_header(
            ui,
            "Pablo",
            lang.t(
                "Таймер твоей погони, разбивка до и после первого хита и трекер раскрытых порч",
                "Personal chase timer with time-to-first-hit breakdown and revealed Hex tracker",
            ),
        );
        {
            let mut s = self.shared.write_or_recover();

            let force_open_pablo_app = has_glass_section_request(ui.ctx(), &["pablo_chase"]);
            glass_section(ui, "pablo_chase");
            if palette.quiet {
                super::overlay_preview::draw_pablo_live_preview(ui, &s, palette, lang);
                ui.add_space(12.0);
            }
            section_label(ui, lang.t("ТАЙМЕР ПОГОНИ", "CHASE TIMER"));
            settings_group(ui, |ui| {
                let show_ms = s.cfg.timer_show_ms;
                let cur_t = OneVOneLogic::format_time(s.chase_timer.current_sec(), show_ms);
                if palette.glass {
                    ui.horizontal_top(|ui| {
                        let left = (ui.available_width() * 0.48).max(184.0);
                        ui.allocate_ui_with_layout(Vec2::new(left, 110.0), egui::Layout::top_down(egui::Align::LEFT), |ui| {
                            let state_lbl = if s.chase_timer.running {
                                lang.t("В погоне", "In Chase")
                            } else {
                                lang.t("Текущий чейз", "Current Chase")
                            };
                            ui.label(text_medium(state_lbl, 12.0, if s.chase_timer.running { palette.status_ok } else { palette.muted }));
                            ui.label(text_semibold(&cur_t, 38.0, palette.text));
                            ui.horizontal_wrapped(|ui| changed |= pablo_controls(ui, &mut s, lang));
                        });
                        glass_chase_preview(ui, &cur_t, s.chase_timer.running, s.cfg.chase_timer.enabled, palette, lang);
                    });
                    if !s.chase_timer.history.is_empty() {
                        let times = s.chase_timer.history.iter().map(|result| OneVOneLogic::format_time(result.total_sec, show_ms))
                            .collect::<Vec<_>>().join("   ·   ");
                        ui.label(RichText::new(format!("{}   {times}", lang.t("Последние погони", "Recent chases"))).size(12.0).color(palette.secondary));
                    }
                } else {
                    ui.horizontal(|ui| {
                        ui.vertical(|ui| {
                            ui.label(text_medium(lang.t("Текущий чейз", "Current Chase"), 11.5, palette.muted));
                            ui.label(
                                text_semibold(
                                    &cur_t,
                                    if palette.quiet { 24.0 } else { 28.0 },
                                    if s.chase_timer.running { palette.status_ok } else { palette.text },
                                ),
                            );
                        });
                        ui.add_space(28.0);
                        ui.vertical(|ui| {
                            ui.label(text_medium(lang.t("История (последние 3)", "History (last 3)"), 11.5, palette.muted));
                            let hist_str = if s.chase_timer.history.is_empty() {
                                "—".to_string()
                            } else {
                                s.chase_timer
                                    .history
                                    .iter()
                                    .enumerate()
                                    .map(|(i, result)| format!("#{} {}", i + 1, OneVOneLogic::format_time(result.total_sec, show_ms)))
                                    .collect::<Vec<_>>()
                                    .join("   ·   ")
                            };
                            ui.label(RichText::new(hist_str).monospace().size(13.0).color(palette.secondary));
                        });
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            changed |= pablo_controls(ui, &mut s, lang);
                        });
                    });
                }

                if let Some(label) = s.chase_timer.last_breakdown_label_lang(show_ms, lang) {
                    ui.label(RichText::new(label).size(13.0).color(palette.text));
                }
                row_divider(ui);

                let mut enabled = s.cfg.chase_timer.enabled;
                if setting_toggle_row(
                    ui,
                    lang.t("Включить таймер погони", "Enable Chase Timer"),
                    Some(lang.t("При включении отключает оверлей «1v1 таймер»", "Enabling this turns off the 1v1 Timer overlay")),
                    None,
                    &mut enabled,
                ) {
                    s.set_pablo_enabled(enabled);
                    changed = true;
                }
                row_divider(ui);
                if setting_toggle_row_recommended_reset(
                    ui,
                    lang.t("Авто-старт и авто-стоп при твоей погоне", "Auto-start & auto-stop on your chase"),
                    lang.t("Рекомендуется", "Recommended"),
                    Some(lang.t("Для лучшей точности укажи масштаб HUD из игры в «Настройках»", "Set your in-game HUD scale in Settings for best accuracy")),
                    None,
                    &mut s.cfg.pablo_auto_timer,
                    true,
                ) {
                    s.overlays_dirty |= s.stop_pablo_detection();
                    changed = true;
                }
                if s.cfg.chase_timer.enabled && s.cfg.pablo_auto_timer {
                    let st = crate::i18n::localize_status(&s.chase_detector.status, lang);
                    ui.label(RichText::new(st).size(11.5).color(palette.secondary));
                }
                if palette.quiet {
                    row_divider(ui);
                    if setting_toggle_row_recommended_reset(
                        ui,
                        lang.t("Приглушать и скрывать вне погони", "Dim & hide when idle"),
                        lang.t("Рекомендуется", "Recommended"),
                        Some(lang.t(
                            "Скрывает таймер в покое (0:00) и мягко приглушает после погони; в Редакторе HUD и «Позициях» всегда виден",
                            "Hides the timer when idle (0:00) and dims softly after a chase; always visible in HUD Editor / Move HUD",
                        )),
                        None,
                        &mut s.cfg.pablo_dim_idle,
                        true,
                    ) {
                        s.overlays_dirty = true;
                        changed = true;
                    }
                }
                row_divider(ui);
                let pablo_app_summary = format!(
                    "{}% · {}%",
                    s.cfg.chase_timer.scale, s.cfg.chase_timer.opacity
                );
                disclosure_row(
                    ui,
                    "pablo_chase_appearance",
                    lang.t("Размер и прозрачность", "Size & opacity"),
                    Some(&pablo_app_summary),
                    false,
                    force_open_pablo_app,
                    |ui| {
                        setting_row(ui, lang.t("Масштаб оверлея", "Overlay Scale"), None, None, |ui| {
                            changed |= clean_slider(ui, &mut s.cfg.chase_timer.scale, 50..=180, "%", 160.0);
                            changed |= reset_value_button(ui, &mut s.cfg.chase_timer.scale, 100, "100%");
                        });
                        row_divider(ui);
                        setting_row(ui, lang.t("Непрозрачность", "Opacity"), None, None, |ui| {
                            changed |= clean_slider(ui, &mut s.cfg.chase_timer.opacity, 35..=100, "%", 160.0);
                            changed |= reset_value_button(ui, &mut s.cfg.chase_timer.opacity, 96, "96%");
                        });
                    },
                );
            });

            ui.add_space(14.0);
            glass_section(ui, "pablo_history");
            section_label(ui, lang.t("ИСТОРИЯ МАТЧЕЙ", "MATCH HISTORY"));
            settings_group(ui, |ui| {
                draw_pablo_match_history(ui, &mut s, palette, lang);
            });

            ui.add_space(14.0);
            glass_section(ui, "pablo_hex");
            section_label(ui, lang.t("РАСКРЫТЫЕ ПОРЧИ (HEX)", "REVEALED HEXES"));
            settings_group(ui, |ui| {
                if setting_toggle_row_recommended(
                    ui,
                    lang.t("Показывать раскрытые порчи", "Show Revealed Hexes"),
                    lang.t("Рекомендуется", "Recommended"),
                    Some(lang.t("Запоминает названия из уведомлений на всех языках и скрывает список после снятия проклятия", "Tracks revealed Hex names across all DBD languages and hides when Cursed disappears")),
                    None,
                    &mut s.cfg.pablo_hex_tracker,
                ) {
                    s.hex.clear();
                    s.hex_revision = s.hex_revision.wrapping_add(1);
                    changed = true;
                }
                if s.cfg.pablo_hex_tracker
                    && super::draw_ocr_missing_banner(ui, &mut s, lang, None)
                {
                    trigger_builtin_ocr_dl = true;
                }
                row_divider(ui);
                setting_row(
                    ui,
                    lang.t("Шрифт названий порч", "Hex Name Font"),
                    Some(lang.t("Стиль текста самих порч в оверлее (поддерживает RU и EN)", "Font style for revealed Hex perk names (supports RU & EN)")),
                    None,
                    |ui| {
                        let opts = [
                            (crate::config::HexFontStyle::Gothic.label(lang), crate::config::HexFontStyle::Gothic),
                            (crate::config::HexFontStyle::Tactical.label(lang), crate::config::HexFontStyle::Tactical),
                            (crate::config::HexFontStyle::Modern.label(lang), crate::config::HexFontStyle::Modern),
                            (crate::config::HexFontStyle::Mono.label(lang), crate::config::HexFontStyle::Mono),
                        ];
                        if segmented(ui, &mut s.cfg.hex_font_style, &opts)
                            | reset_value_button(
                                ui,
                                &mut s.cfg.hex_font_style,
                                crate::config::HexFontStyle::Gothic,
                                crate::config::HexFontStyle::Gothic.label(lang),
                            )
                        {
                            s.overlays_dirty = true;
                            changed = true;
                        }
                    },
                );
                let hex_custom = s.cfg.hex_x != -1 || s.cfg.hex_y != -1;
                let show_hex_undo =
                    s.reset_undo_restores_slot(s.cfg.active_profile, OverlayPosSlot::HexTracker);
                if hex_custom || show_hex_undo {
                    row_divider(ui);
                    let hex_hint = if confirming_hex_pos {
                        lang.t(
                            "Сбросить позицию списка порч? Предыдущую раскладку можно вернуть в 1 клик.",
                            "Reset Hex panel position? You can restore the previous layout in 1 click.",
                        )
                    } else if !hex_custom && show_hex_undo {
                        lang.t(
                            "Позиция сброшена — можно вернуть всю предыдущую раскладку",
                            "Position reset — you can restore the full previous layout",
                        )
                    } else {
                        lang.t(
                            "Перемещено вручную — можно вернуть на стандартное место справа",
                            "Moved manually — reset to default right-side anchor",
                        )
                    };
                    setting_row(
                        ui,
                        lang.t("Позиция списка порч", "Hex Panel Position"),
                        Some(hex_hint),
                        None,
                        |ui| {
                            if confirming_hex_pos {
                                if secondary_button(ui, lang.t("Отмена", "Cancel"), Vec2::new(0.0, 26.0)).clicked() {
                                    hex_pos_cancel = true;
                                }
                                if danger_button(ui, lang.t("Подтвердить", "Confirm"), Vec2::new(0.0, 26.0)).clicked() {
                                    hex_pos_confirm = true;
                                }
                            } else if !hex_custom && show_hex_undo {
                                if secondary_button(
                                    ui,
                                    lang.t("↩ Вернуть раскладку", "↩ Restore Layout"),
                                    Vec2::new(0.0, 26.0),
                                )
                                .clicked()
                                {
                                    hex_pos_restore = true;
                                }
                            } else if secondary_button(ui, lang.t("Сбросить", "Reset"), Vec2::new(96.0, 26.0)).clicked() {
                                hex_pos_req = true;
                            }
                        },
                    );
                }
            });
        }
        if hex_pos_confirm {
            self.confirm_position_reset(ui.ctx(), lang);
        } else if hex_pos_cancel {
            self.cancel_position_reset();
            ui.ctx().request_repaint();
        } else if hex_pos_restore {
            self.restore_previous_overlay_positions(ui.ctx(), lang);
        } else if hex_pos_req {
            self.request_position_reset(
                PendingPositionReset::Single(OverlayPosSlot::HexTracker),
                lang,
            );
            ui.ctx().request_repaint();
        }
        if trigger_builtin_ocr_dl {
            SharedRuntime::start_builtin_ocr_download_bg(&self.shared, ui.ctx(), true);
        }
        if changed {
            self.mark_dirty();
        }
    }
}

pub(in crate::ui) fn pablo_controls(ui: &mut egui::Ui, s: &mut SharedRuntime, lang: UiLang) -> bool {
    if secondary_button(ui, lang.t("Очистить", "Clear"), Vec2::new(0.0, 28.0)).clicked() {
        s.chase_timer.clear_live_display();
        s.match_state.pablo_clear_due_at = None;
        s.overlays_dirty = true;
    }
    let button = if s.chase_timer.running {
        danger_button(ui, lang.t("Стоп", "Stop"), Vec2::new(76.0, 28.0))
    } else {
        primary_button(ui, lang.t("Старт", "Start"), Vec2::new(76.0, 28.0))
    };
    if !button.clicked() {
        return false;
    }
    let enable = !s.chase_timer.running && !s.cfg.chase_timer.enabled;
    if enable {
        s.set_pablo_enabled(true);
    }
    s.toggle_pablo_manual();
    enable
}

fn glass_chase_preview(ui: &mut egui::Ui, time: &str, running: bool, enabled: bool, palette: UiPalette, lang: UiLang) {
    let (rect, _) = ui.allocate_exact_size(Vec2::new(ui.available_width().max(1.0), 104.0), egui::Sense::hover());
    let painter = ui.painter();
    if enabled {
        let plate = egui::Rect::from_center_size(rect.center_top() + egui::vec2(0.0,36.0),
            Vec2::new((rect.width()-18.0).clamp(1.0,188.0),60.0));
        crate::glass_scene::control(ui,plate,f32::from(R_CONTAINER));
        painter.rect(plate,CornerRadius::same(R_CONTAINER),palette.card,Stroke::new(1.0_f32,palette.border),egui::StrokeKind::Inside);
        let head = if running { lang.t("В погоне", "In Chase") } else { lang.t("Погоня", "Chase") };
        painter.text(plate.left_top()+egui::vec2(10.0,8.0),egui::Align2::LEFT_TOP,
            head,egui::FontId::proportional(11.0),palette.secondary);
        painter.text(plate.left_top()+egui::vec2(10.0,23.0),egui::Align2::LEFT_TOP,
            time,egui::FontId::proportional(24.0),palette.text);
    }
    let caption = if enabled {
        lang.t("Предпросмотр в игре", "In-game preview")
    } else {
        lang.t("Виджет скрыт", "Widget hidden")
    };
    let galley = painter.layout_no_wrap(caption.into(), egui::FontId::proportional(11.0), palette.text);
    let label = egui::Rect::from_min_size(
        rect.left_bottom() + egui::vec2(8.0, -galley.size().y - 11.0),
        galley.size() + egui::vec2(12.0, 6.0),
    );
    painter.rect_filled(label, CornerRadius::same(6), Color32::from_rgba_unmultiplied(16, 21, 34, 225));
    painter.galley(label.min + egui::vec2(6.0, 3.0), galley, palette.text);
}

const PABLO_HISTORY_COMPACT_LIMIT: usize = 5;

/// Formats a stored (centisecond-rounded) Pablo history duration without IEEE-754 floor drift
/// (e.g. `34.05 * 100.0 = 3404.9999999999995` formats cleanly as `0:34.05`, never `0:34.04`).
fn format_history_time(secs: f64, show_ms: bool) -> String {
    let s = if secs.is_finite() && secs >= 0.0 {
        secs
    } else {
        0.0
    };
    let total_cs = (s * 100.0).round() as u64;
    let m = total_cs / 6000;
    let rem = total_cs % 6000;
    if show_ms {
        format!("{}:{:02}.{:02}", m, rem / 100, rem % 100)
    } else {
        format!("{}:{:02}", m, rem / 100)
    }
}

fn format_chase_count(count: usize, lang: UiLang) -> String {
    if lang.is_en() {
        if count == 1 {
            "1 chase".to_owned()
        } else {
            format!("{count} chases")
        }
    } else {
        let m100 = count % 100;
        let m10 = count % 10;
        let word = if (11..=14).contains(&m100) {
            "погонь"
        } else if m10 == 1 {
            "погоня"
        } else if (2..=4).contains(&m10) {
            "погони"
        } else {
            "погонь"
        };
        format!("{count} {word}")
    }
}

fn draw_pablo_match_history(
    ui: &mut egui::Ui,
    s: &mut SharedRuntime,
    palette: UiPalette,
    lang: UiLang,
) {
    let show_ms = s.cfg.timer_show_ms;
    let expanded_id_key = egui::Id::new("pablo_match_history_expanded_id");
    let show_all_key = egui::Id::new("pablo_match_history_show_all");
    let confirm_clear_key = egui::Id::new("pablo_match_history_confirm_clear");

    let mut expanded_id: Option<u64> = ui.ctx().data(|d| d.get_temp(expanded_id_key)).flatten();
    let mut show_all: bool = ui.ctx().data(|d| d.get_temp(show_all_key)).unwrap_or(false);
    let mut confirm_clear: bool = ui
        .ctx()
        .data(|d| d.get_temp(confirm_clear_key))
        .unwrap_or(false);

    if s.pablo_history.matches.is_empty() {
        confirm_clear = false;
        expanded_id = None;
        show_all = false;
    } else {
        if s.pablo_history.matches.len() <= PABLO_HISTORY_COMPACT_LIMIT {
            show_all = false;
        }
        if let Some(id) = expanded_id {
            if !s.pablo_history.matches.iter().any(|m| m.id == id) {
                expanded_id = None;
            }
        }
    }

    let live_chases = s.chase_timer.match_chases();
    let live_count = live_chases.len();
    let live_total: f64 = live_chases.iter().map(|c| c.total_sec).sum();
    let live_map = s
        .current_match_map
        .as_ref()
        .map(|m| m.display(lang).to_owned());

    if let Some(ref err) = s.pablo_history_save_error {
        let localized_err = crate::i18n::localize_status(err, lang);
        ui.add(
            egui::Label::new(
                RichText::new(format!(
                    "{}: {localized_err}",
                    lang.t("Ошибка сохранения", "Save error")
                ))
                .size(11.5)
                .color(palette.status_warn),
            )
            .wrap(),
        );
        ui.add_space(4.0);
    }

    if s.pablo_history.matches.is_empty() {
        if live_count > 0 {
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing.x = 6.0;
                status_dot(ui, palette.status_ok);
                let map_prefix = live_map
                    .as_deref()
                    .map(|m| format!("{m} · "))
                    .unwrap_or_default();
                let total_str = format_history_time(live_total, show_ms);
                let count_str = format_chase_count(live_count, lang);
                let text = if lang.is_en() {
                    format!("Current match: {map_prefix}{count_str} · {total_str} (saves when match ends)")
                } else {
                    format!("Текущий матч: {map_prefix}{count_str} · {total_str} (сохранится после завершения)")
                };
                ui.label(RichText::new(text).size(12.2).color(palette.secondary));
            });
        } else {
            ui.label(
                RichText::new(lang.t(
                    "После завершения матча здесь появится статистика погонь",
                    "Match chase statistics will appear here after your next match",
                ))
                .size(12.5)
                .color(palette.muted),
            );
        }
        ui.ctx().data_mut(|d| {
            d.insert_temp(expanded_id_key, expanded_id);
            d.insert_temp(show_all_key, show_all);
            d.insert_temp(confirm_clear_key, confirm_clear);
        });
        return;
    }

    let total_matches = s.pablo_history.matches.len();
    let mut delete_id: Option<u64> = None;
    let mut clear_all_now = false;

    // Compact summary header + 2-step Clear action
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 8.0;
        let summary = if lang.is_en() {
            if total_matches == 1 {
                "1 match".to_owned()
            } else {
                format!("{total_matches} matches")
            }
        } else {
            format!("Матчей: {total_matches}")
        };
        ui.label(text_medium(summary, 12.2, palette.secondary));
        if live_count > 0 && !confirm_clear {
            status_dot(ui, palette.status_ok);
            let live_str = format!(
                "{}: {} · {}",
                lang.t("текущий", "live"),
                format_chase_count(live_count, lang),
                format_history_time(live_total, show_ms)
            );
            ui.label(RichText::new(live_str).size(11.8).color(palette.muted));
        }
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if confirm_clear {
                if danger_button(ui, lang.t("Подтвердить", "Confirm"), Vec2::new(0.0, 24.0)).clicked() {
                    clear_all_now = true;
                    confirm_clear = false;
                }
                if secondary_button(ui, lang.t("Отмена", "Cancel"), Vec2::new(0.0, 24.0)).clicked() {
                    confirm_clear = false;
                }
            } else if secondary_button(ui, lang.t("Очистить", "Clear"), Vec2::new(0.0, 24.0)).clicked() {
                confirm_clear = true;
            }
        });
    });
    row_divider(ui);

    let visible_count = if show_all {
        total_matches
    } else {
        total_matches.min(PABLO_HISTORY_COMPACT_LIMIT)
    };

    let mut render_rows = |ui: &mut egui::Ui| {
        for (idx, record) in s.pablo_history.matches.iter().take(visible_count).enumerate() {
            if idx > 0 {
                row_divider(ui);
            }
            let is_open = expanded_id == Some(record.id);
            if draw_match_history_summary_row(ui, record, is_open, show_ms, palette, lang) {
                expanded_id = if is_open { None } else { Some(record.id) };
                confirm_clear = false;
                ui.ctx().request_repaint();
            }
            if expanded_id == Some(record.id) {
                ui.add_space(5.0);
                if draw_match_history_detail_drawer(ui, record, show_ms, palette, lang) {
                    delete_id = Some(record.id);
                    confirm_clear = false;
                }
                ui.add_space(3.0);
            }
        }
    };

    if show_all && total_matches > PABLO_HISTORY_COMPACT_LIMIT {
        egui::ScrollArea::vertical()
            .id_salt("pablo_match_history_scroll")
            .max_height(340.0)
            .auto_shrink([false, true])
            .show(ui, |ui| {
                egui::Frame::new()
                    .inner_margin(egui::Margin {
                        left: 0,
                        right: 10,
                        top: 0,
                        bottom: 0,
                    })
                    .show(ui, |ui| {
                        ui.set_min_width(ui.available_width());
                        render_rows(ui);
                    });
            });
    } else {
        render_rows(ui);
    }

    if total_matches > PABLO_HISTORY_COMPACT_LIMIT {
        ui.add_space(6.0);
        ui.horizontal(|ui| {
            let toggle_lbl = if show_all {
                lang.t("Свернуть (последние 5)", "Show recent 5").to_owned()
            } else if lang.is_en() {
                format!("Show all ({total_matches})")
            } else {
                format!("Показать все ({total_matches})")
            };
            if secondary_button(ui, &toggle_lbl, Vec2::new(0.0, 24.0)).clicked() {
                show_all = !show_all;
                ui.ctx().request_repaint();
            }
        });
    }

    if clear_all_now {
        s.clear_pablo_match_history();
        expanded_id = None;
        show_all = false;
    } else if let Some(id) = delete_id {
        s.delete_pablo_match(id);
        if expanded_id == Some(id) {
            expanded_id = None;
        }
        if s.pablo_history.matches.len() <= PABLO_HISTORY_COMPACT_LIMIT {
            show_all = false;
        }
    }

    ui.ctx().data_mut(|d| {
        d.insert_temp(expanded_id_key, expanded_id);
        d.insert_temp(show_all_key, show_all);
        d.insert_temp(confirm_clear_key, confirm_clear);
    });
}

fn draw_match_history_summary_row(
    ui: &mut egui::Ui,
    record: &crate::memes::PabloMatchRecord,
    open: bool,
    show_ms: bool,
    palette: UiPalette,
    lang: UiLang,
) -> bool {
    let w = ui.available_width().max(160.0);
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(w, 42.0), Sense::click());
    let map_display = record.map_display(lang);
    let map_text = map_display.unwrap_or_else(|| lang.t("Карта не определена", "Map not detected"));
    let dt_text = record.formatted_datetime(lang);
    let total_str = format_history_time(record.total_chase_sec, show_ms);
    let count_str = format_chase_count(record.chase_count, lang);
    let top_right_str = format!("{total_str} · {count_str}");
    let bot_right_str = format!(
        "{} {} · {} {}",
        lang.t("ср.", "avg"),
        format_history_time(record.avg_chase_sec, show_ms),
        lang.t("макс.", "max"),
        format_history_time(record.longest_chase_sec, show_ms),
    );

    resp.widget_info(|| {
        egui::WidgetInfo::selected(egui::WidgetType::Button, ui.is_enabled(), open, map_text)
    });

    let mut map_truncated = false;
    if ui.is_rect_visible(rect) {
        let hovered = resp.hovered();
        let pressed = resp.is_pointer_button_down_on();
        let painter = ui.painter();
        let fill = if pressed {
            palette.active
        } else if hovered {
            palette.hover
        } else {
            Color32::TRANSPARENT
        };
        if fill != Color32::TRANSPARENT {
            painter.rect_filled(rect, CornerRadius::same(R_CONTROL), fill);
        }
        if resp.has_focus() {
            painter.rect_stroke(
                rect,
                CornerRadius::same(R_CONTROL),
                Stroke::new(1.0_f32, palette.accent),
                egui::StrokeKind::Inside,
            );
        }

        // Vector chevron
        let cx = rect.left() + 10.0;
        let cy = rect.center().y;
        let chev_col = if hovered || open {
            palette.text
        } else {
            palette.secondary
        };
        let st = Stroke::new(1.5_f32, chev_col);
        if open {
            painter.line_segment(
                [Pos2::new(cx - 3.6, cy - 1.8), Pos2::new(cx, cy + 2.0)],
                st,
            );
            painter.line_segment(
                [Pos2::new(cx, cy + 2.0), Pos2::new(cx + 3.6, cy - 1.8)],
                st,
            );
        } else {
            painter.line_segment(
                [Pos2::new(cx - 1.8, cy - 3.6), Pos2::new(cx + 2.0, cy)],
                st,
            );
            painter.line_segment(
                [Pos2::new(cx + 2.0, cy), Pos2::new(cx - 1.8, cy + 3.6)],
                st,
            );
        }

        // Right-aligned metrics (measured first so the map name cleanly ellipsizes before them)
        let right_edge = rect.right() - 8.0;
        let top_right_galley = painter.layout_no_wrap(
            top_right_str,
            font_semibold(12.8),
            palette.text,
        );
        let bot_right_galley = painter.layout_no_wrap(
            bot_right_str,
            egui::FontId::proportional(11.0),
            palette.muted,
        );
        let right_col_w = top_right_galley.size().x.max(bot_right_galley.size().x);
        let top_y = rect.top() + 5.0;
        let bot_y = rect.top() + 23.0;
        painter.galley(
            Pos2::new(right_edge - top_right_galley.size().x, top_y),
            top_right_galley,
            palette.text,
        );
        painter.galley(
            Pos2::new(right_edge - bot_right_galley.size().x, bot_y),
            bot_right_galley,
            palette.muted,
        );

        // Left column: Map title + local date & time
        let left_x = rect.left() + 24.0;
        let max_left_w = (right_edge - right_col_w - left_x - 14.0).max(16.0);
        let map_col = if map_display.is_some() {
            palette.text
        } else {
            palette.muted
        };
        let full_map_w = painter
            .layout_no_wrap(map_text.to_owned(), font_medium(13.0), map_col)
            .size()
            .x;
        map_truncated = full_map_w > max_left_w + 1.0;
        let mut map_job = egui::text::LayoutJob::single_section(
            map_text.to_owned(),
            egui::TextFormat::simple(font_medium(13.0), map_col),
        );
        map_job.wrap = egui::text::TextWrapping {
            max_width: max_left_w,
            max_rows: 1,
            break_anywhere: true,
            overflow_character: Some('…'),
        };
        let map_galley = painter.layout_job(map_job);
        painter.galley(Pos2::new(left_x, top_y), map_galley, map_col);

        let mut dt_job = egui::text::LayoutJob::single_section(
            dt_text.clone(),
            egui::TextFormat::simple(egui::FontId::proportional(11.0), palette.muted),
        );
        dt_job.wrap = egui::text::TextWrapping {
            max_width: max_left_w,
            max_rows: 1,
            break_anywhere: true,
            overflow_character: Some('…'),
        };
        let dt_galley = painter.layout_job(dt_job);
        painter.galley(Pos2::new(left_x, bot_y), dt_galley, palette.muted);
    }

    if map_truncated {
        resp.clone().on_hover_text(format!("{map_text}\n{dt_text}"));
    }
    resp.clicked()
}

fn draw_match_history_detail_drawer(
    ui: &mut egui::Ui,
    record: &crate::memes::PabloMatchRecord,
    show_ms: bool,
    palette: UiPalette,
    lang: UiLang,
) -> bool {
    let mut delete_clicked = false;
    let best_col = if palette.quiet {
        palette.status_ok
    } else {
        palette.accent
    };
    let highlight_best = record.chase_count >= 2;

    egui::Frame::new()
        .fill(palette.track)
        .stroke(Stroke::new(1.0_f32, palette.divider))
        .corner_radius(CornerRadius::same(R_CONTAINER))
        .inner_margin(egui::Margin::symmetric(12, 9))
        .show(ui, |ui| {
            ui.set_min_width(ui.available_width());

            // 4 compact metric pods
            ui.columns(4, |cols| {
                let metrics = [
                    (
                        lang.t("Погонь", "Chases"),
                        record.chase_count.to_string(),
                        palette.text,
                    ),
                    (
                        lang.t("Всего", "Total"),
                        format_history_time(record.total_chase_sec, show_ms),
                        palette.text,
                    ),
                    (
                        lang.t("Средняя", "Average"),
                        format_history_time(record.avg_chase_sec, show_ms),
                        palette.secondary,
                    ),
                    (
                        lang.t("Лучшая", "Longest"),
                        format_history_time(record.longest_chase_sec, show_ms),
                        if highlight_best { best_col } else { palette.text },
                    ),
                ];
                for (col, (caption, value, val_col)) in cols.iter_mut().zip(metrics) {
                    col.vertical(|ui| {
                        ui.label(text_medium(caption, 11.0, palette.muted));
                        ui.add_space(1.0);
                        ui.label(RichText::new(value).monospace().size(14.5).color(val_col));
                    });
                }
            });

            row_divider(ui);

            // Chronological per-chase list with optional first-hit breakdown
            for (idx, chase) in record.chases.iter().enumerate() {
                let is_longest =
                    highlight_best && (chase.duration_sec - record.longest_chase_sec).abs() < 0.005;
                let dur_str = format_history_time(chase.duration_sec, show_ms);
                let detail_str = match (chase.before_first_hit_sec, chase.after_first_hit_sec) {
                    (Some(before), Some(after)) => {
                        let b = format_history_time(before, show_ms);
                        let a = format_history_time(after, show_ms);
                        if lang.is_en() {
                            Some(format!("Before 1st hit {b} · After {a}"))
                        } else {
                            Some(format!("До 1-го хита {b} · После {a}"))
                        }
                    }
                    _ if chase.ended_in_down => Some(lang.t("До падения", "To down").to_owned()),
                    _ => None,
                };
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 8.0;
                    ui.label(
                        RichText::new(format!("#{: <2}", idx + 1))
                            .monospace()
                            .size(11.8)
                            .color(palette.muted),
                    );
                    ui.label(
                        RichText::new(dur_str)
                            .monospace()
                            .size(12.8)
                            .color(if is_longest { best_col } else { palette.text }),
                    );
                    if let Some(detail) = detail_str {
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            ui.label(RichText::new(detail).size(11.8).color(palette.secondary));
                        });
                    }
                });
                if idx + 1 < record.chases.len() {
                    ui.add_space(2.0);
                }
            }

            ui.add_space(6.0);
            ui.horizontal(|ui| {
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if secondary_button(
                        ui,
                        lang.t("Удалить матч", "Delete match"),
                        Vec2::new(0.0, 22.0),
                    )
                    .clicked()
                    {
                        delete_clicked = true;
                    }
                });
            });
        });

    delete_clicked
}
