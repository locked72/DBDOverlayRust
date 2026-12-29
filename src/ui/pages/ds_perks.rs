use crate::ui::*;

impl DbdSuiteApp {
    pub(in crate::ui) fn ui_ds(&mut self, ui: &mut egui::Ui) {
        let palette = ui_palette(ui);
        let lang = current_lang(ui.ctx());
        let mut open_hud_editor = false;
        if !palette.overlay_tools {
            page_header(
                ui,
                "Decisive Strike",
                lang.t(
                    "Отсчитывает выбранное время после снятия выжившего с крюка",
                    "Counts down the configured duration after a survivor is unhooked",
                ),
            );
        }
        let mut changed = false;
        {
            let mut s = self.shared.write_or_recover();
            let dur = s.cfg.ds_duration_sec;
            let disp = s.ds.display_readonly(dur);

            if palette.overlay_tools {
                let locked = !s.any_edit_mode();
                let hero = overlay_tools_hero_card(
                    ui,
                    "DECISIVE STRIKE",
                    Some("AUTO"),
                    Some((&mut s.cfg.ds.scale, 60..=160)),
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
                super::overlay_preview::draw_ds_live_preview(ui, &s, palette, lang);
                ui.add_space(12.0);
            }
            section_label(ui, lang.t("ПАРАМЕТРЫ", "SETTINGS"));
            settings_group(ui, |ui| {
                changed |= setting_toggle_row(
                    ui,
                    lang.t("Показать DS оверлей", "Show DS Overlay"),
                    None,
                    s.cfg.hotkey("ds_toggle").map(str::to_owned).as_deref(),
                    &mut s.cfg.ds.enabled,
                );
                row_divider(ui);
                changed |= setting_toggle_row_recommended_reset(
                    ui,
                    lang.t("Автодетект Осколка (HUD)", "Auto-detect DS (HUD)"),
                    lang.t("Рекомендуется", "Recommended"),
                    Some(lang.t("Запуск при снятии с крюка, остановка при проке/сбросе/спасении и блок 2-го повеса после прока", "Starts on unhook, stops on DS proc/drop/save, and skips 2nd hook once DS is spent")),
                    None,
                    &mut s.cfg.ds_auto_detect,
                    true,
                );
                row_divider(ui);
                changed |= setting_toggle_row_reset(
                    ui,
                    lang.t("Показывать слоты всегда", "Always Show All Slots"),
                    Some(lang.t("Слоты появляются сами только во время отсчёта", "Slots appear automatically only while counting down")),
                    None,
                    &mut s.cfg.ds_always_show_slots,
                    false,
                );
                row_divider(ui);
                setting_row(ui, lang.t("Стиль оверлея", "Overlay Style"), None, None, |ui| {
                    changed |= segmented(
                        ui,
                        &mut s.cfg.ds_style,
                        &[(lang.t("Ромб перка", "Perk Diamond"), 0), (lang.t("Капсулы", "Capsules"), 1)],
                    );
                    changed |= reset_value_button(
                        ui,
                        &mut s.cfg.ds_style,
                        0,
                        lang.t("Ромб перка", "Perk Diamond"),
                    );
                });
                row_divider(ui);
                setting_row(
                    ui,
                    lang.t("Позиция", "Position"),
                    Some(lang.t("Не перекрывает перки справа", "Avoids perks on the right")),
                    None,
                    |ui| {
                        changed |= segmented(
                            ui,
                            &mut s.cfg.ds_position_mode,
                            &[
                                (lang.t("Слева от портретов", "Left of Portraits"), 0),
                                (lang.t("Справа от ников", "Right of Names"), 1),
                                (lang.t("Свободно", "Free"), 2),
                            ],
                        );
                        changed |= reset_value_button(
                            ui,
                            &mut s.cfg.ds_position_mode,
                            0,
                            lang.t("Слева от портретов", "Left of Portraits"),
                        );
                    },
                );
                row_divider(ui);
                setting_row(
                    ui,
                    lang.t("Длительность", "Duration"),
                    None,
                    None,
                    |ui| {
                        let dur_changed = clean_slider(ui, &mut s.cfg.ds_duration_sec, 30..=90, lang.t(" с", " s"), 160.0)
                            | reset_value_button(ui, &mut s.cfg.ds_duration_sec, 60, lang.t("60 с", "60 s"));
                        if dur_changed {
                            let next_dur = s.cfg.ds_duration_sec;
                            s.ds.set_duration_sec(next_dur);
                            changed = true;
                        }
                    },
                );
                if !palette.overlay_tools {
                    row_divider(ui);
                    setting_row(ui, lang.t("Масштаб", "Scale"), None, None, |ui| {
                        changed |= clean_slider(ui, &mut s.cfg.ds.scale, 60..=160, "%", 160.0);
                        changed |= reset_value_button(ui, &mut s.cfg.ds.scale, 100, "100%");
                    });
                }
                row_divider(ui);
                ui.horizontal(|ui| {
                    if secondary_button(ui, &s.cfg.action_label("ds_test", lang.t("Демо-тест 4 слотов", "Demo 4 Slots")), Vec2::new(0.0, 28.0)).clicked() {
                        s.cfg.ds.enabled = true;
                        s.ds.toggle_demo(dur);
                        s.overlays_dirty = true;
                        changed = true;
                    }
                    if secondary_button(ui, lang.t("Сбросить таймеры", "Reset Timers"), Vec2::new(0.0, 28.0)).clicked() {
                        s.ds.clear();
                        s.overlays_dirty = true;
                    }
                });
            });

            ui.add_space(14.0);
            section_label(ui, lang.t("СОСТОЯНИЕ 4 СЛОТОВ ВЫЖИВШИХ", "SURVIVOR SLOT STATUS"));
            surface_card(ui, |ui| {
                ui.columns(4, |cols| {
                    for i in 0..4 {
                        let d = disp[i];
                        egui::Frame::new()
                            .fill(palette.track)
                            .corner_radius(CornerRadius::same(R_CONTAINER))
                            .inner_margin(egui::Margin::symmetric(10, 10))
                            .show(&mut cols[i], |ui| {
                                ui.set_width(ui.available_width());
                                ui.vertical(|ui| {
                                    ui.label(text_semibold(&format!("{} {}", lang.t("Слот", "Slot"), i + 1), 12.6, palette.text));
                                    ui.add_space(2.0);
                                    ui.label(RichText::new(d.last_status.label_lang(lang)).size(11.3).color(palette.muted));
                                    ui.add_space(6.0);
                                    let (t, col) = if d.active && !d.expired {
                                        (format!("{:.1}{}", d.remaining_sec, lang.t(" с", " s")), palette.danger_text)
                                    } else if d.ds_used {
                                        (lang.t("Использован", "Used").into(), palette.status_warn)
                                    } else if d.expired {
                                        (lang.t("Истёк", "Expired").into(), palette.muted)
                                    } else {
                                        ("—".into(), palette.muted)
                                    };
                                    ui.label(RichText::new(t).monospace().size(15.0).color(col));
                                    ui.add_space(8.0);
                                    let run_btn = if lang.is_en() {
                                        format!("Start {}s", dur)
                                    } else {
                                        format!("Запуск {}с", dur)
                                    };
                                    if secondary_button(ui, &run_btn, Vec2::new(0.0, 24.0)).clicked() {
                                        s.cfg.ds.enabled = true;
                                        if s.match_state.in_match_hud_visible() {
                                            s.ds.trigger_manual(i);
                                        } else {
                                            s.ds.trigger_manual_preview(i);
                                        }
                                        s.overlays_dirty = true;
                                        changed = true;
                                    }
                                });
                            });
                    }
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

    pub(in crate::ui) fn ui_teammate_perks(&mut self, ui: &mut egui::Ui) {
        let palette = ui_palette(ui);
        let lang = current_lang(ui.ctx());
        let mut open_hud_editor = false;
        if !palette.overlay_tools {
            page_header(
                ui,
                lang.t("Перки тиммейтов", "Teammate Perks"),
                lang.t(
                    "Считывает иконки из таблицы Tab и показывает их возле портретов тиммейтов",
                    "Reads perk icons from the Tab scoreboard and pins them beside teammate portraits",
                ),
            );
        }
        let mut changed = false;
        {
            let mut s = self.shared.write_or_recover();
            if palette.overlay_tools {
                let locked = !s.any_edit_mode();
                let hero = overlay_tools_hero_card(
                    ui,
                    lang.t("ПЕРКИ ТИММЕЙТОВ", "TEAMMATE PERKS"),
                    Some("AUTO"),
                    None,
                    locked,
                    None,
                    lang,
                );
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
            super::overlay_preview::draw_teammate_perks_live_preview(ui, &s, palette, lang);
            ui.add_space(12.0);
            section_label(ui, lang.t("ПАРАМЕТРЫ", "SETTINGS"));
            settings_group(ui, |ui| {
                if setting_toggle_row(
                    ui,
                    lang.t("Включить оверлей перков тиммейтов", "Enable Teammate Perks Overlay"),
                    Some(lang.t("Только строки выживших (строка мана и пустые области игнорируются). Очищается после матча.", "Survivor rows only (killer row and blank areas ignored). Clears automatically after the match.")),
                    s.cfg.hotkey("tp_toggle").map(str::to_owned).as_deref(),
                    &mut s.cfg.tp_enabled,
                ) {
                    s.cfg.teammate_perks.enabled = s.cfg.tp_enabled;
                    if !s.cfg.tp_enabled {
                        s.tp.bump_generation();
                    }
                    changed = true;
                }
                row_divider(ui);
                setting_row(
                    ui,
                    lang.t("Раскладка", "Layout"),
                    Some(lang.t("В ряд — крупнее и без наложения между слотами", "Horizontal row is larger and avoids overlap between slots")),
                    None,
                    |ui| {
                        let layout_changed = segmented(
                            ui,
                            &mut s.cfg.tp_layout_mode,
                            &[(lang.t("В ряд (4 перка)", "Row (4 Perks)"), 0), (lang.t("Ромбом 2×2", "2×2 Diamond"), 1)],
                        );
                        let layout_reset = reset_value_button(
                            ui,
                            &mut s.cfg.tp_layout_mode,
                            0,
                            lang.t("В ряд (4 перка)", "Row (4 Perks)"),
                        );
                        if layout_changed {
                            s.cfg.teammate_perks.x = -1;
                            s.cfg.teammate_perks.y = -1;
                            changed = true;
                        } else if layout_reset {
                            // Resetting Layout preserves custom HUD coordinates, clamping only if the
                            // resized widget now exceeds physical screen bounds.
                            if s.cfg.teammate_perks.x != -1 || s.cfg.teammate_perks.y != -1 {
                                let monitors = crate::overlay::placement::cached_monitor_rects();
                                if !monitors.is_empty() {
                                    let bounds = game_bounds(s.last_dbd_window);
                                    let _ = crate::overlay::placement::recover_offscreen_overlay_positions_for_slots(
                                        &mut s.cfg,
                                        &monitors,
                                        bounds,
                                        &[],
                                        Some(&[OverlayPosSlot::TeammatePerks]),
                                    );
                                }
                            }
                            changed = true;
                        }
                    },
                );
                row_divider(ui);
                setting_row(ui, lang.t("Размер иконок", "Icon Size"), Some(lang.t("В ряд помещаются самые крупные иконки", "Horizontal row fits the largest icons")), None, |ui| {
                    changed |= segmented(
                        ui,
                        &mut s.cfg.tp_size_mode,
                        &[(lang.t("Средний", "Medium"), 0), (lang.t("Крупный", "Large"), 1), (lang.t("Очень крупный", "Extra Large"), 2)],
                    );
                    changed |= reset_value_button(
                        ui,
                        &mut s.cfg.tp_size_mode,
                        1,
                        lang.t("Крупный", "Large"),
                    );
                });
                row_divider(ui);
                setting_row(
                    ui,
                    lang.t("Расположение", "Placement"),
                    Some(lang.t("Справа — для 4 в ряд; слева — для 2×2", "Right fits 4-in-a-row; left fits 2×2")),
                    None,
                    |ui| {
                        if segmented(
                            ui,
                            &mut s.cfg.tp_position_mode,
                            &[(lang.t("Слева от портретов", "Left of Portraits"), 0), (lang.t("Справа от ников", "Right of Names"), 1)],
                        ) | reset_value_button(
                            ui,
                            &mut s.cfg.tp_position_mode,
                            1,
                            lang.t("Справа от ников", "Right of Names"),
                        ) {
                            s.cfg.teammate_perks.x = -1;
                            s.cfg.teammate_perks.y = -1;
                            changed = true;
                        }
                    },
                );
                row_divider(ui);
                ui.horizontal(|ui| {
                    if secondary_button(ui, lang.t("Демо-тест 3 тиммейтов", "Demo 3 Teammates"), Vec2::new(0.0, 28.0)).clicked() {
                        s.cfg.tp_enabled = true;
                        s.cfg.teammate_perks.enabled = true;
                        s.tp.toggle_demo();
                        s.overlays_dirty = true;
                        changed = true;
                    }
                    if secondary_button(ui, lang.t("Очистить текущий матч", "Clear Current Match"), Vec2::new(0.0, 28.0)).clicked() {
                        s.tp.clear();
                        s.overlays_dirty = true;
                    }
                });
                ui.add_space(6.0);
                let tp_status = crate::i18n::localize_status(&s.tp.status, lang);
                ui.label(RichText::new(tp_status).size(11.5).color(palette.secondary));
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
