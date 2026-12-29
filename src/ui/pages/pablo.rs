use crate::ui::*;

impl DbdSuiteApp {
    pub(in crate::ui) fn ui_pablo(&mut self, ui: &mut egui::Ui) {
        let palette = ui_palette(ui);
        let lang = current_lang(ui.ctx());
        let mut changed = false;
        let mut open_hud_editor = false;
        let mut trigger_builtin_ocr_dl = false;
        let mut hex_pos_req = false;
        let mut hex_pos_confirm = false;
        let mut hex_pos_cancel = false;
        let mut hex_pos_restore = false;
        let confirming_hex_pos = !self.topbar_tools.reset_pos_open
            && self.topbar_tools.pending_reset_confirm
                == Some(PendingPositionReset::Single(OverlayPosSlot::HexTracker));
        if !palette.overlay_tools {
            page_header(
                ui,
                "Pablo",
                lang.t(
                    "Таймер твоей погони, разбивка до и после первого хита и трекер раскрытых порч",
                    "Personal chase timer with time-to-first-hit breakdown and revealed Hex tracker",
                ),
            );
        }
        {
            let mut s = self.shared.write_or_recover();

            glass_section(ui, "pablo_chase");
            if palette.overlay_tools {
                let locked = !s.any_edit_mode();
                let hero = overlay_tools_hero_card(
                    ui,
                    lang.t("PABLO И ПОРЧИ", "PABLO & HEX OVERLAY"),
                    Some("AUTO"),
                    Some((&mut s.cfg.chase_timer.scale, 50..=180)),
                    locked,
                    None,
                    lang,
                );
                if hero.scale_changed {
                    changed = true;
                }
                if hero.toggle_lock {
                    if s.layout_studio_mode {
                        s.layout_studio_mode = false;
                        s.cfg.edit_mode = false;
                    } else {
                        s.cfg.edit_mode = !s.cfg.edit_mode;
                    }
                    s.overlays_dirty = true;
                    changed = true;
                }
                if hero.open_position {
                    open_hud_editor = true;
                }
                ui.add_space(12.0);
            }
            if palette.quiet || palette.overlay_tools {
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
                if !palette.overlay_tools {
                    row_divider(ui);
                    setting_row(ui, lang.t("Масштаб оверлея", "Overlay Scale"), None, None, |ui| {
                        changed |= clean_slider(ui, &mut s.cfg.chase_timer.scale, 50..=180, "%", 160.0);
                        changed |= reset_value_button(ui, &mut s.cfg.chase_timer.scale, 100, "100%");
                    });
                }
                row_divider(ui);
                setting_row(ui, lang.t("Непрозрачность", "Opacity"), None, None, |ui| {
                    changed |= clean_slider(ui, &mut s.cfg.chase_timer.opacity, 35..=100, "%", 160.0);
                    changed |= reset_value_button(ui, &mut s.cfg.chase_timer.opacity, 96, "96%");
                });
                row_divider(ui);
                glass_section(ui, "pablo_hex");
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
        if open_hud_editor {
            self.toggle_hud_editor(ui.ctx());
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
        s.chase_timer.clear_history();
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
