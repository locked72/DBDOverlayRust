use crate::ui::*;

impl DbdSuiteApp {
    pub(in crate::ui) fn ui_timer(&mut self, ui: &mut egui::Ui) {
        let palette = ui_palette(ui);
        let lang = current_lang(ui.ctx());
        if palette.overlay_tools {
            self.ui_timer_overlay_tools(ui, palette, lang);
            return;
        }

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
                        if secondary_button(ui, lang.t("Взвести Arm", "Arm"), Vec2::new(0.0, 28.0)).clicked() {
                            s.timer.arm();
                            s.overlays_dirty = true;
                        }
                        if secondary_button(ui, &s.cfg.action_label("t_pause", lang.t("Пауза", "Pause")), Vec2::new(0.0, 28.0)).clicked() {
                            s.timer.pause();
                            s.overlays_dirty = true;
                        }
                        if secondary_button(ui, &s.cfg.action_label("t_swap", lang.t("Swap", "Swap")), Vec2::new(0.0, 28.0)).clicked() {
                            s.timer.swap();
                            s.overlays_dirty = true;
                        }
                        if secondary_button(ui, &s.cfg.action_label("t_reset_round", lang.t("Сброс раунда", "Reset Round")), Vec2::new(0.0, 28.0)).clicked() {
                            s.timer.reset_round(auto_m);
                            s.overlays_dirty = true;
                        }
                        if secondary_button(ui, &s.cfg.action_label("t_undo", "Undo"), Vec2::new(0.0, 28.0)).clicked() {
                            s.timer.undo(auto_sc, min_sc);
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
            section_label(ui, lang.t("АВТОМАТИКА И ИГРОКИ", "AUTOMATION & PLAYERS"));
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
            });

            ui.add_space(14.0);
            section_label(ui, lang.t("ВНЕШНИЙ ВИД И ОЧКИ", "APPEARANCE & SCORING"));
            settings_group(ui, |ui| {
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
            });
        }
        if changed {
            self.mark_dirty();
        }
    }

    fn ui_timer_overlay_tools(&mut self, ui: &mut egui::Ui, palette: UiPalette, lang: UiLang) {
        let cfg_open_id = egui::Id::new("ot_1v1_configure_open");
        let mut cfg_open = ui.ctx().data(|d| d.get_temp::<bool>(cfg_open_id).unwrap_or(false));
        let mut changed = false;
        let mut open_hud_editor = false;

        {
            let mut s = self.shared.write_or_recover();

            // 1. Hero Card (Gradient 1v1 TIMER OVERLAY + AUTO + CONFIGURE + Scale + Locked + Position)
            let locked = !s.any_edit_mode();
            let hero = overlay_tools_hero_card(
                ui,
                lang.t("1v1 ТАЙМЕР ОВЕРЛЕЙ", "1v1 TIMER OVERLAY"),
                Some("AUTO"),
                Some((&mut s.cfg.timer.scale, 50..=180)),
                locked,
                Some(cfg_open),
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
            if hero.configure_clicked {
                cfg_open = !cfg_open;
                ui.ctx().data_mut(|d| d.insert_temp(cfg_open_id, cfg_open));
            }

            // Collapsible AUTOMATION & SCORING Card (opens directly beneath Hero `CONFIGURE` button!)
            if cfg_open {
                ui.add_space(12.0);
                surface_card(ui, |ui| {
                    ui.horizontal(|ui| {
                        ot_card_heading(ui, lang.t("АВТОМАТИКА И ПОДСЧЁТ ОЧКОВ", "AUTOMATION & AUTO-SCORING"));
                        auto_badge(ui, "CV AUTO");
                    });
                    ui.add_space(8.0);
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
                    let mut score_cfg_changed = false;
                    setting_row_recommended(
                        ui,
                        lang.t("Авто-подсчёт очков", "Auto Scoring"),
                        lang.t("Рекомендуется", "Recommended"),
                        Some(lang.t("Засчитывать очко победителю пары, если оба раунда длиннее порога", "Award a point to the pair winner when both rounds exceed the threshold")),
                        None,
                        |ui| {
                            if toggle_switch(ui, &mut s.cfg.auto_score_enabled).changed() {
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
                    ui.horizontal_wrapped(|ui| {
                        if ot_outlined_button(ui, lang.t("Взвести Arm", "Arm Auto-Start"), Vec2::new(0.0, 28.0)).clicked() {
                            s.timer.arm();
                            s.overlays_dirty = true;
                        }
                        if ot_outlined_button(ui, &s.cfg.action_label("t_pause", lang.t("Пауза", "Pause")), Vec2::new(0.0, 28.0)).clicked() {
                            s.timer.pause();
                            s.overlays_dirty = true;
                        }
                        if danger_button(ui, &s.cfg.action_label("t_reset_match", lang.t("Сбросить весь матч", "Reset Full Match")), Vec2::new(0.0, 28.0)).clicked() {
                            s.timer.reset_match();
                            s.overlays_dirty = true;
                        }
                    });
                });
            }

            ui.add_space(12.0);

            // 2. Live Amethyst / Midwich / Ormond `tiny-skia` Preview Stage
            super::overlay_preview::draw_timer_live_preview(ui, &s, palette, lang);

            ui.add_space(12.0);

            // 3. PLAYERS & SCORE Card (exact v2_control_panel.webp layout)
            surface_card(ui, |ui| {
                ui.horizontal(|ui| {
                    ot_card_heading(ui, lang.t("ИГРОКИ И СЧЁТ", "PLAYERS & SCORE"));
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if ot_outlined_button(
                            ui,
                            lang.t("СБРОСИТЬ СЧЁТ", "RESET SCORES"),
                            Vec2::new(112.0, 28.0),
                        )
                        .clicked()
                        {
                            s.timer.reset_scores();
                            s.overlays_dirty = true;
                        }
                    });
                });

                ui.add_space(10.0);
                let (times, _) = s.timer.shown();
                let active_side = s.timer.survivor;
                let sub60 = s.cfg.timer_sub60_compact;
                let show_ms = s.cfg.timer_show_ms;

                ui.columns(2, |cols| {
                    for idx in 0..2usize {
                        let col = &mut cols[idx];
                        let is_active = active_side == idx;
                        let score_val = s.timer.score[idx];
                        let time_disp = OneVOneLogic::format_time_compact(times[idx], show_ms, sub60);
                        ot_subcard(col, |ui| {
                            ui.spacing_mut().item_spacing.y = 8.0;
                            ui.horizontal(|ui| {
                                let header = if idx == 0 {
                                    lang.t("ИГРОК 1 · ВЫ", "PLAYER 1 · YOU")
                                } else {
                                    lang.t("ИГРОК 2 · СОПЕРНИК", "PLAYER 2 · OPPONENT")
                                };
                                ui.label(RichText::new(header).size(10.5).color(palette.muted));
                                if is_active {
                                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                        ui.label(text_semibold(
                                            lang.t("АКТИВНАЯ СТОРОНА", "ACTIVE SIDE"),
                                            10.2,
                                            palette.status_ok,
                                        ));
                                    });
                                }
                            });

                            let name_ref = if idx == 0 { &mut s.cfg.player1 } else { &mut s.cfg.player2 };
                            let hint = if idx == 0 { "Player 1" } else { "Player 2" };
                            let w = ui.available_width().max(80.0);
                            if styled_text_input(ui, name_ref, hint, w, 32.0, false, Some(28)).changed() {
                                changed = true;
                            }

                            ui.horizontal(|ui| {
                                ui.spacing_mut().item_spacing.x = 10.0;
                                if stepper_button(ui, "-1", false).clicked() {
                                    s.timer.adjust_score(idx, -1);
                                    s.overlays_dirty = true;
                                }
                                ui.label(text_semibold(&score_val.to_string(), 19.0, Color32::WHITE));
                                if stepper_button(ui, "+1", true).clicked() {
                                    s.timer.adjust_score(idx, 1);
                                    s.overlays_dirty = true;
                                }
                                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                    ui.label(
                                        RichText::new(time_disp)
                                            .monospace()
                                            .size(14.5)
                                            .color(if is_active { Color32::WHITE } else { palette.muted }),
                                    );
                                });
                            });
                        });
                    }
                });

                ui.add_space(10.0);

                // Action bar: START TIMER · SWAP SIDE · RESET TIMER · UNDO + right hotkey legend
                let auto_sc = s.cfg.auto_score_enabled;
                let min_sc = s.cfg.auto_score_threshold_sec;
                let auto_m = s.cfg.timer_auto_mode;
                let pablo_enabled = s.cfg.chase_timer.enabled;
                let hk_main = s.cfg.hotkey("t_main").unwrap_or("F5").to_owned();
                let hk_swap = s.cfg.hotkey("t_swap").unwrap_or("F4").to_owned();

                ui.add_enabled_ui(!pablo_enabled, |ui| {
                    ui.horizontal_wrapped(|ui| {
                        ui.spacing_mut().item_spacing.x = 8.0;
                        let is_run = matches!(s.timer.state, OneVOneState::Running | OneVOneState::Paused);
                        let main_lbl = if is_run {
                            lang.t("■ СТОП ТАЙМЕР", "■ STOP TIMER")
                        } else {
                            lang.t("▶ СТАРТ ТАЙМЕР", "▶ START TIMER")
                        };
                        if ot_outlined_button(ui, main_lbl, Vec2::new(118.0, 30.0)).clicked() {
                            s.timer.main_toggle(auto_sc, min_sc);
                            s.overlays_dirty = true;
                        }
                        if ot_outlined_button(ui, lang.t("⇄ СМЕНА СТОРОНЫ", "⇄ SWAP SIDE"), Vec2::new(108.0, 30.0)).clicked() {
                            s.timer.swap();
                            s.overlays_dirty = true;
                        }
                        if ui
                            .add(
                                egui::Button::new(text_medium(lang.t("↺ СБРОС ТАЙМЕРА", "↺ RESET TIMER"), 11.2, palette.secondary))
                                    .fill(Color32::TRANSPARENT)
                                    .stroke(Stroke::NONE)
                                    .min_size(Vec2::new(0.0, 30.0)),
                            )
                            .on_hover_cursor(egui::CursorIcon::PointingHand)
                            .clicked()
                        {
                            s.timer.reset_round(auto_m);
                            s.overlays_dirty = true;
                        }
                        if ui
                            .add(
                                egui::Button::new(text_medium("UNDO", 11.2, palette.muted))
                                    .fill(Color32::TRANSPARENT)
                                    .stroke(Stroke::NONE)
                                    .min_size(Vec2::new(0.0, 30.0)),
                            )
                            .on_hover_cursor(egui::CursorIcon::PointingHand)
                            .clicked()
                        {
                            s.timer.undo(auto_sc, min_sc);
                            s.overlays_dirty = true;
                        }

                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            ui.label(
                                RichText::new(format!(
                                    "{hk_main} {}  ·  {hk_swap} {}",
                                    lang.t("старт / стоп", "start / stop"),
                                    lang.t("смена", "swap")
                                ))
                                .monospace()
                                .size(10.5)
                                .color(palette.muted),
                            );
                        });
                    });
                });
            });

            ui.add_space(12.0);

            // 4. APPEARANCE Card (7 themes + Name background Default|Dark|White + 2×14 Glossy Gradient Grid)
            surface_card(ui, |ui| {
                ot_card_heading(ui, lang.t("ОФОРМЛЕНИЕ", "APPEARANCE"));
                ui.add_space(10.0);

                // 7 OverlayTools 1v1 Timer themes
                ui.label(RichText::new(lang.t("ТЕМА ТАЙМЕРА (7 СТИЛЕЙ)", "TIMER THEME (7 STYLES)")).size(10.4).color(palette.muted));
                ui.add_space(5.0);
                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing = Vec2::new(6.0, 6.0);
                    for (idx, &(ru, en)) in OT_TIMER_THEMES.iter().enumerate() {
                        let sel = s.cfg.ot_timer_theme == idx as i32;
                        if filter_chip(ui, sel, lang.t(ru, en)).clicked() && !sel {
                            s.cfg.ot_timer_theme = idx as i32;
                            changed = true;
                        }
                    }
                });

                ui.add_space(10.0);

                // Nested Name background option bar (`Default | Dark | White`)
                ot_subcard(ui, |ui| {
                    ui.horizontal(|ui| {
                        ui.vertical(|ui| {
                            ui.spacing_mut().item_spacing.y = 2.0;
                            ui.label(text_semibold(lang.t("Фон имени", "Name background"), 12.6, Color32::WHITE));
                            ui.label(
                                RichText::new(lang.t(
                                    "Привычный вид классического таймера. Ваш выбор цвета.",
                                    "A familiar look. Your choice of colour.",
                                ))
                                .size(11.2)
                                .color(palette.muted),
                            );
                        });
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            changed |= segmented(
                                ui,
                                &mut s.cfg.timer_name_bg,
                                &[
                                    (lang.t("Стандарт", "Default"), 0),
                                    (lang.t("Тёмный", "Dark"), 1),
                                    (lang.t("Белый", "White"), 2),
                                ],
                            );
                            changed |= reset_value_button(
                                ui,
                                &mut s.cfg.timer_name_bg,
                                0,
                                lang.t("Стандарт", "Default"),
                            );
                        });
                    });
                });

                ui.add_space(12.0);
                ui.label(
                    RichText::new(lang.t(
                        "АКЦЕНТ СЧЁТА И АКТИВНОЙ ПОЛОСЫ",
                        "SCORE & ACTIVE BAR ACCENT",
                    ))
                    .size(10.4)
                    .color(palette.muted),
                );
                ui.add_space(6.0);
                changed |= accent_swatch_grid_2x14(ui, &mut s.cfg.accent_index, lang);

                ui.add_space(10.0);
                row_divider(ui);
                changed |= setting_toggle_row_reset(
                    ui,
                    lang.t("Компактный формат <60с (45.12)", "Compact <60s Format (45.12)"),
                    Some(lang.t("До минуты показывает SS.CC вместо 0:SS.CC", "Displays SS.CC under 60 seconds instead of 0:SS.CC")),
                    None,
                    &mut s.cfg.timer_sub60_compact,
                    true,
                );
                row_divider(ui);
                changed |= setting_toggle_row_reset(
                    ui,
                    lang.t("Полоса истории раундов на оверлее", "On-Overlay Round History Strip"),
                    Some(lang.t("Показывает последние 3 пары раундов под таймером", "Displays the last 3 round pairs beneath the timer")),
                    None,
                    &mut s.cfg.timer_show_history,
                    false,
                );
                row_divider(ui);
                changed |= setting_toggle_row_reset(
                    ui,
                    lang.t("Показывать сотые доли (миллисекунды)", "Show Centiseconds"),
                    None,
                    None,
                    &mut s.cfg.timer_show_ms,
                    true,
                );
                row_divider(ui);
                setting_row(ui, lang.t("Непрозрачность", "Opacity"), None, None, |ui| {
                    changed |= clean_slider(ui, &mut s.cfg.timer.opacity, 35..=100, "%", 160.0);
                    changed |= reset_value_button(ui, &mut s.cfg.timer.opacity, 96, "96%");
                });
            });
        }

        if open_hud_editor {
            self.toggle_hud_editor(ui.ctx());
        }
        if changed {
            self.mark_dirty();
        }
    }
}

