use crate::ui::*;

impl DbdSuiteApp {
    pub(in crate::ui) fn ui_timer(&mut self, ui: &mut egui::Ui) {
        let palette = ui_palette(ui);
        let lang = current_lang(ui.ctx());

        page_header(
            ui,
            lang.t("1v1 Таймер погони", "1v1 Chase Timer"),
            lang.t(
                "После взведения Ctrl или ЛКМ запускает таймер. Падение выжившего завершает раунд.",
                "Once armed, Ctrl or LMB starts the clock. A survivor down automatically ends the round.",
            ),
        );
        let mut changed = false;
        {
            let mut s = self.shared.write_or_recover();

            if palette.quiet {
                super::overlay_preview::draw_timer_live_preview(ui, &s, palette, lang);
                ui.add_space(12.0);
            }

            // Live scoreboard & quick actions card
            surface_card(ui, |ui| {
                let (times, _) = s.timer.shown();
                ui.columns(3, |cols| {
                    let pods = [
                        (s.cfg.player1.as_str(), OneVOneLogic::format_time(times[0], s.cfg.timer_show_ms), palette.text),
                        (lang.t("Счёт", "Score"), format!("{} : {}", s.timer.score[0], s.timer.score[1]), palette.accent),
                        (s.cfg.player2.as_str(), OneVOneLogic::format_time(times[1], s.cfg.timer_show_ms), palette.text),
                    ];
                    for (col, (caption, value, val_col)) in cols.iter_mut().zip(pods) {
                        egui::Frame::new()
                            .fill(palette.track)
                            .corner_radius(CornerRadius::same(R_CONTAINER))
                            .inner_margin(egui::Margin::symmetric(12, 9))
                            .show(col, |ui| {
                                ui.set_width(ui.available_width());
                                ui.vertical(|ui| {
                                    ui.label(text_medium(caption, 11.5, palette.muted));
                                    ui.add_space(2.0);
                                    ui.label(RichText::new(value).monospace().size(21.0).color(val_col));
                                });
                            });
                    }
                });

                row_divider(ui);

                let auto_sc = s.cfg.auto_score_enabled;
                let min_sc = s.cfg.auto_score_threshold_sec;
                let auto_m = s.cfg.timer_auto_mode;
                let pablo_enabled = s.cfg.chase_timer.enabled;
                if pablo_enabled {
                    let avail_w = ui.available_width();
                    let btn_reserve = if lang.is_en() { 134.0 } else { 172.0 };
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing = Vec2::new(8.0, 6.0);
                        ui.vertical(|ui| {
                            ui.set_max_width((avail_w - btn_reserve).max(160.0));
                            ui.horizontal(|ui| {
                                ui.spacing_mut().item_spacing.x = 6.0;
                                status_dot(ui, palette.status_warn);
                                ui.add(
                                    egui::Label::new(
                                        RichText::new(lang.t(
                                            "Управление 1v1 заблокировано, пока включён таймер погони Pablo",
                                            "1v1 controls are paused while Pablo chase timer is active",
                                        ))
                                        .size(12.0)
                                        .color(palette.status_warn),
                                    )
                                    .wrap(),
                                );
                            });
                        });
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if primary_button(
                                ui,
                                lang.t("Переключить на 1v1", "Switch to 1v1"),
                                Vec2::new(0.0, 26.0),
                            )
                            .clicked()
                            {
                                s.set_1v1_enabled(true);
                                changed = true;
                            }
                        });
                    });
                    ui.add_space(6.0);
                }
                ui.add_enabled_ui(!pablo_enabled, |ui| {
                    ui.horizontal_wrapped(|ui| {
                        let is_run = matches!(s.timer.state, OneVOneState::Running | OneVOneState::Paused);
                        let clicked = if is_run {
                            danger_button(ui, &s.cfg.action_label("t_main", lang.t("Стоп", "Stop")), Vec2::new(104.0, 28.0)).clicked()
                        } else {
                            primary_button(ui, &s.cfg.action_label("t_main", lang.t("Старт", "Start")), Vec2::new(104.0, 28.0)).clicked()
                        };
                        if clicked {
                            s.timer.main_toggle(auto_sc, min_sc);
                            s.overlays_dirty = true;
                        }
                        if secondary_button(ui, lang.t("Взвести Arm", "Arm"), Vec2::new(0.0, 28.0))
                            .on_hover_text(lang.t(
                                "Взвести ожидание авто-старта по следующему Ctrl или ЛКМ (когда включён авто-режим)",
                                "Arm auto-start on the next Ctrl or LMB press (when auto mode is enabled)",
                            ))
                            .clicked()
                        {
                            s.timer.arm();
                            s.overlays_dirty = true;
                        }
                        if secondary_button(ui, &s.cfg.action_label("t_pause", lang.t("Пауза", "Pause")), Vec2::new(0.0, 28.0)).clicked() {
                            s.timer.pause();
                            s.overlays_dirty = true;
                        }
                        if secondary_button(ui, &s.cfg.action_label("t_swap", lang.t("Swap", "Swap")), Vec2::new(0.0, 28.0))
                            .on_hover_text(lang.t(
                                "Поменять игроков местами между раундами (в покое или при взведении, не во время погони)",
                                "Swap players between rounds (when idle or armed, not during an active chase)",
                            ))
                            .clicked()
                        {
                            s.timer.swap();
                            s.overlays_dirty = true;
                        }
                        ui.add_space(6.0);
                        if secondary_button(ui, &s.cfg.action_label("t_undo", "Undo"), Vec2::new(0.0, 28.0)).clicked() {
                            s.timer.undo(auto_sc, min_sc);
                            s.overlays_dirty = true;
                        }
                        if secondary_button(ui, &s.cfg.action_label("t_reset_round", lang.t("Сброс раунда", "Reset Round")), Vec2::new(0.0, 28.0)).clicked() {
                            s.timer.reset_round(auto_m);
                            s.overlays_dirty = true;
                        }
                        if danger_button(ui, &s.cfg.action_label("t_reset_match", lang.t("Сброс матча", "Reset Match")), Vec2::new(0.0, 28.0)).clicked() {
                            s.timer.reset_match();
                            s.overlays_dirty = true;
                        }
                    });
                });
            });

            ui.add_space(14.0);
            let force_open_timer_display =
                has_glass_section_request(ui.ctx(), &["timer_1v1_display"]);
            glass_section(ui, "timer_1v1_display");
            section_label(ui, lang.t("ОСНОВНЫЕ ПАРАМЕТРЫ", "CORE SETTINGS"));
            settings_group(ui, |ui| {
                let mut enabled = s.cfg.timer.enabled;
                if setting_toggle_row(
                    ui,
                    lang.t("Показать оверлей таймера", "Show Timer Overlay"),
                    Some(lang.t("При включении отключает таймер погони из Pablo", "Enabling this turns off the Pablo chase timer")),
                    s.cfg.hotkey("t_toggle").map(str::to_owned).as_deref(),
                    &mut enabled,
                ) {
                    s.set_1v1_enabled(enabled);
                    changed = true;
                }
                row_divider(ui);
                changed |= setting_toggle_row_recommended_reset(
                    ui,
                    lang.t("Авто-старт (Ctrl / ЛКМ) и авто-стоп по падению", "Auto-start (Ctrl / LMB) & auto-stop on down"),
                    lang.t("Рекомендуется", "Recommended"),
                    Some(lang.t("Принимает Ctrl и ЛКМ только при видимом HUD матча. Останавливается при падении сурва.", "Accepts Ctrl and LMB only while match HUD is visible. Stops when survivor is downed.")),
                    None,
                    &mut s.cfg.timer_auto_mode,
                    true,
                );
                row_divider(ui);
                setting_row(ui, lang.t("Имена игроков", "Player Names"), None, None, |ui| {
                    changed |= ui
                        .add(egui::TextEdit::singleline(&mut s.cfg.player2).desired_width(135.0))
                        .changed();
                    ui.label(RichText::new("vs").size(11.5).color(palette.muted));
                    changed |= ui
                        .add(egui::TextEdit::singleline(&mut s.cfg.player1).desired_width(135.0))
                        .changed();
                });
                row_divider(ui);
                let mut score_cfg_changed = false;
                setting_row_recommended(
                    ui,
                    lang.t("Авто-подсчёт очков", "Auto Scoring"),
                    lang.t("Рекомендуется", "Recommended"),
                    Some(lang.t("Засчитывать очко победителю пары, если оба раунда длиннее порога", "Award a point to the pair winner when both rounds exceed the threshold")),
                    None,
                    |ui| {
                        if crate::ui_kit::toggle_switch(ui, &mut s.cfg.auto_score_enabled).changed() {
                            changed = true;
                            score_cfg_changed = true;
                        }
                        if !s.cfg.auto_score_enabled && reset_default_button(ui, lang.t("Вкл", "On")) {
                            s.cfg.auto_score_enabled = true;
                            changed = true;
                            score_cfg_changed = true;
                        }
                        if s.cfg.auto_score_enabled {
                            ui.add_space(6.0);
                            if s.cfg.auto_score_threshold_sec != 25
                                && reset_default_button(ui, lang.t("25 с", "25 s"))
                            {
                                s.cfg.auto_score_threshold_sec = 25;
                                changed = true;
                                score_cfg_changed = true;
                            }
                            let dv = egui::DragValue::new(&mut s.cfg.auto_score_threshold_sec)
                                .range(0..=180)
                                .suffix(lang.t(" с", " s"));
                            if ui.add_sized([60.0, 24.0], dv).changed() {
                                changed = true;
                                score_cfg_changed = true;
                            }
                            ui.label(RichText::new(lang.t("Порог:", "Min:")).size(11.5).color(palette.muted));
                        }
                    },
                );
                if score_cfg_changed {
                    let a = s.cfg.auto_score_enabled;
                    let m = s.cfg.auto_score_threshold_sec;
                    if a {
                        s.timer.rescore(m);
                    } else {
                        s.timer.clear_auto_score();
                    }
                    s.overlays_dirty = true;
                }
                row_divider(ui);
                let style_name = if palette.quiet {
                    if s.cfg.timer_style == 1 {
                        lang.t("Компакт", "Compact")
                    } else {
                        lang.t("Стандарт", "Frameless")
                    }
                } else if s.cfg.timer_style == 1 {
                    "Digital Banner"
                } else {
                    "Flat Dark Modern"
                };
                let timer_app_summary = format!(
                    "{style_name} · {}% · {}%",
                    s.cfg.timer.scale, s.cfg.timer.opacity
                );
                let timer_disc_title = if palette.quiet {
                    lang.t("Внешний вид и миллисекунды", "Appearance & milliseconds")
                } else {
                    lang.t("Внешний вид, миллисекунды и цвета", "Appearance, milliseconds & colors")
                };
                disclosure_row(
                    ui,
                    "timer_appearance_options",
                    timer_disc_title,
                    Some(&timer_app_summary),
                    false,
                    force_open_timer_display,
                    |ui| {
                        setting_row(ui, lang.t("Стиль оверлея", "Overlay Style"), None, None, |ui| {
                            let style_opts = if palette.quiet {
                                [
                                    (lang.t("Стандарт (без рамок)", "Frameless"), 0),
                                    (lang.t("Компакт (Digital Banner)", "Compact (Digital Banner)"), 1),
                                ]
                            } else {
                                [("Flat Dark Modern", 0), ("Digital Banner", 1)]
                            };
                            changed |= segmented(ui, &mut s.cfg.timer_style, &style_opts);
                            changed |= reset_value_button(ui, &mut s.cfg.timer_style, 0, style_opts[0].0);
                        });
                        row_divider(ui);
                        changed |= setting_toggle_row_reset(
                            ui,
                            lang.t("Показывать миллисекунды", "Show Milliseconds"),
                            None,
                            None,
                            &mut s.cfg.timer_show_ms,
                            true,
                        );
                        row_divider(ui);
                        setting_row(ui, lang.t("Масштаб оверлея", "Overlay Scale"), None, None, |ui| {
                            changed |= clean_slider(ui, &mut s.cfg.timer.scale, 50..=180, "%", 160.0);
                            changed |= reset_value_button(ui, &mut s.cfg.timer.scale, 100, "100%");
                        });
                        row_divider(ui);
                        setting_row(ui, lang.t("Непрозрачность", "Opacity"), None, None, |ui| {
                            changed |= clean_slider(ui, &mut s.cfg.timer.opacity, 35..=100, "%", 160.0);
                            changed |= reset_value_button(ui, &mut s.cfg.timer.opacity, 96, "96%");
                        });
                        if !palette.quiet {
                            row_divider(ui);
                            ui.label(text_medium(lang.t("Акцентный цвет оверлея", "Accent Color"), 13.0, palette.text));
                            ui.add_space(6.0);
                            changed |= accent_swatch_grid_2x14(ui, &mut s.cfg.accent_index, lang);
                        }
                    },
                );
            });
        }
        if changed {
            self.mark_dirty();
        }
    }
}

