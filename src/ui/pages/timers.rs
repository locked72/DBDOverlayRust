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
            surface_card(ui, |ui| {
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
                changed |= setting_toggle_row_recommended(
                    ui,
                    lang.t("Авто-старт (Ctrl / ЛКМ) и авто-стоп по падению", "Auto-start (Ctrl / LMB) & auto-stop on down"),
                    lang.t("Рекомендуется", "Recommended"),
                    Some(lang.t("Принимает Ctrl и ЛКМ только при видимом HUD матча. Останавливается при падении сурва.", "Accepts Ctrl and LMB only while match HUD is visible. Stops when survivor is downed.")),
                    None,
                    &mut s.cfg.timer_auto_mode,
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
            surface_card(ui, |ui| {
                setting_row(ui, lang.t("Стиль оверлея", "Overlay Style"), None, None, |ui| {
                    changed |= segmented(
                        ui,
                        &mut s.cfg.timer_style,
                        &[("Flat Dark Modern", 0), ("Digital Banner", 1)],
                    );
                });
                row_divider(ui);
                changed |= setting_toggle_row(
                    ui,
                    lang.t("Показывать миллисекунды", "Show Milliseconds"),
                    None,
                    None,
                    &mut s.cfg.timer_show_ms,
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
                        if s.cfg.auto_score_enabled {
                            ui.add_space(6.0);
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
                        s.timer.score = [0, 0];
                    }
                    s.overlays_dirty = true;
                }
                row_divider(ui);
                setting_row(ui, lang.t("Масштаб оверлея", "Overlay Scale"), None, None, |ui| {
                    changed |= clean_slider(ui, &mut s.cfg.timer.scale, 50..=180, "%", 160.0);
                });
                row_divider(ui);
                setting_row(ui, lang.t("Непрозрачность", "Opacity"), None, None, |ui| {
                    changed |= clean_slider(ui, &mut s.cfg.timer.opacity, 35..=100, "%", 160.0);
                });
                row_divider(ui);
                setting_row(ui, lang.t("Акцентный цвет оверлея", "Accent Color"), None, None, |ui| {
                    for (i, a) in PALETTE.iter().enumerate().rev() {
                        let col = Color32::from_rgb(a.c1[0], a.c1[1], a.c1[2]);
                        let sel = s.cfg.accent_index == i;
                        let btn = egui::Button::new("")
                            .fill(col)
                            .stroke(if sel {
                                Stroke::new(2.0_f32, Color32::WHITE)
                            } else {
                                Stroke::new(1.0_f32, palette.border)
                            })
                            .corner_radius(CornerRadius::same(11))
                            .min_size(Vec2::splat(20.0));
                        if ui.add(btn).on_hover_text(crate::i18n::accent_name(i, lang)).clicked() {
                            s.cfg.accent_index = i;
                            changed = true;
                        }
                    }
                });
            });
        }
        if changed {
            self.mark_dirty();
        }
    }
}
