use crate::overlay_tools::{
    all_killer_roster, all_survivor_roster, compute_eligible_pool, render_spin_wheel,
    KillerWheelMode, WheelKind, DEFAULT_1V1_WHEEL_KILLERS,
};
use crate::ui::*;

impl DbdSuiteApp {
    pub(in crate::ui) fn ui_ot_spin_wheels(&mut self, ui: &mut egui::Ui) {
        let palette = ui_palette(ui);
        let lang = current_lang(ui.ctx());
        let now = Instant::now();
        let mut changed = false;
        let mut open_hud_editor = false;
        let search_id = egui::Id::new("ot_wheel_search_query");
        let mut wheel_search: String = ui.ctx().data(|d| d.get_temp(search_id)).unwrap_or_default();

        {
            let mut s = self.shared.write_or_recover();
            if let Some((kind, winner)) = s.spin_wheel.tick_finish(now) {
                s.commit_wheel_winner(kind, winner);
                changed = true;
            }
            let locked = !s.any_edit_mode();
            let hero = overlay_tools_hero_card(
                ui,
                lang.t("КОЛЕСО ПЕРСОНАЖЕЙ", "SPIN WHEELS OVERLAY"),
                None,
                Some((&mut s.cfg.ot_suite.spin_wheel.pos.scale, 50..=180)),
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

            let active_kind = s.cfg.ot_suite.spin_wheel.active_kind;
            let pool = compute_eligible_pool(&s.cfg, active_kind);
            let spinning = s.spin_wheel.is_spinning(now);
            if spinning {
                ui.ctx().request_repaint_after(Duration::from_millis(33));
            }

            // Live Animated Wheel Preview
            let sig = s.spin_wheel.render_signature(&s.cfg, now);
            let hint_txt = if spinning {
                lang.t("анимация вращения…", "spinning…").to_owned()
            } else {
                format!("{}: {}", lang.t("В пуле", "Eligible"), pool.len())
            };
            let root = self.root.clone();
            super::overlay_preview::draw_custom_pixmap_preview(
                ui,
                palette,
                lang,
                "ot_spin_wheel_preview",
                274.0,
                Some(&hint_txt),
                sig,
                || {
                    let mut pcfg = s.cfg.clone();
                    pcfg.ot_suite.spin_wheel.pos.scale = 72;
                    render_spin_wheel(&root, &pcfg, &s.spin_wheel, now, true)
                },
            );
            ui.add_space(12.0);

            // Spin Controls & Wheel Mode
            settings_group(ui, |ui| {
                changed |= setting_toggle_row(
                    ui,
                    lang.t("Показать оверлей колеса", "Enable Spin Wheel Overlay"),
                    Some(lang.t(
                        "45 киллеров (полный ростер или 1v1-пресет из 12) и 55 выживших с портретами",
                        "45 Killers (Full Roster or editable 1v1 12-killer preset) & 55 Survivors with portraits",
                    )),
                    None,
                    &mut s.cfg.ot_suite.spin_wheel.pos.enabled,
                );
                row_divider(ui);
                setting_row(ui, lang.t("Непрозрачность", "Opacity"), None, None, |ui| {
                    changed |= clean_slider(
                        ui,
                        &mut s.cfg.ot_suite.spin_wheel.pos.opacity,
                        25..=100,
                        "%",
                        150.0,
                    );
                    changed |= reset_value_button(
                        ui,
                        &mut s.cfg.ot_suite.spin_wheel.pos.opacity,
                        96,
                        "96%",
                    );
                });
                row_divider(ui);
                setting_row(
                    ui,
                    lang.t("Тип колеса", "Wheel Roster"),
                    None,
                    None,
                    |ui| {
                        if segmented(
                            ui,
                            &mut s.cfg.ot_suite.spin_wheel.active_kind,
                            &[
                                (lang.t("Киллеры (45)", "Killers (45)"), WheelKind::Killer),
                                (lang.t("Выжившие (55)", "Survivors (55)"), WheelKind::Survivor),
                            ],
                        ) {
                            s.spin_wheel.clear_active_spin();
                            changed = true;
                        }
                    },
                );
                if s.cfg.ot_suite.spin_wheel.active_kind == WheelKind::Killer {
                    row_divider(ui);
                    setting_row(
                        ui,
                        lang.t("Режим пула киллеров", "Killer Pool Mode"),
                        None,
                        None,
                        |ui| {
                            if segmented(
                                ui,
                                &mut s.cfg.ot_suite.spin_wheel.killer_mode,
                                &[
                                    (lang.t("Весь ростер (45)", "Full Roster (45)"), KillerWheelMode::FullRoster),
                                    (lang.t("1v1 пресет (12)", "1v1 Preset (12)"), KillerWheelMode::OneVOnePreset),
                                ],
                            ) {
                                s.spin_wheel.clear_active_spin();
                                changed = true;
                            }
                        },
                    );
                }
                row_divider(ui);
                // Primary SPIN action row
                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing = Vec2::new(8.0, 6.0);
                    let spin_lbl = if spinning {
                        lang.t("Крутится…", "Spinning…")
                    } else {
                        lang.t("▶ КРУТИТЬ КОЛЕСО", "▶ SPIN WHEEL")
                    };
                    let can_spin = !pool.is_empty() && !spinning;
                    ui.add_enabled_ui(can_spin, |ui| {
                        if primary_button(ui, spin_lbl, Vec2::new(152.0, 30.0)).clicked() {
                            let kind = s.cfg.ot_suite.spin_wheel.active_kind;
                            let eligible = compute_eligible_pool(&s.cfg, kind);
                            if s.spin_wheel.trigger_spin(kind, &eligible, now).is_some() {
                                s.overlays_dirty = true;
                                ui.ctx().request_repaint();
                            }
                        }
                    });
                    let rolled_cnt = match s.cfg.ot_suite.spin_wheel.active_kind {
                        WheelKind::Killer => s.cfg.ot_suite.spin_wheel.killer_rolled.len(),
                        WheelKind::Survivor => s.cfg.ot_suite.spin_wheel.survivor_rolled.len(),
                    };
                    if ot_outlined_button(
                        ui,
                        &format!("{} ({rolled_cnt})", lang.t("Сбросить выпавших", "Reset Rolled")),
                        Vec2::new(0.0, 30.0),
                    )
                    .clicked()
                    {
                        match s.cfg.ot_suite.spin_wheel.active_kind {
                            WheelKind::Killer => s.cfg.ot_suite.spin_wheel.killer_rolled.clear(),
                            WheelKind::Survivor => s.cfg.ot_suite.spin_wheel.survivor_rolled.clear(),
                        }
                        s.spin_wheel.clear_active_spin();
                        changed = true;
                    }
                });
                row_divider(ui);
                let no_rep = match s.cfg.ot_suite.spin_wheel.active_kind {
                    WheelKind::Killer => &mut s.cfg.ot_suite.spin_wheel.killer_no_repeats,
                    WheelKind::Survivor => &mut s.cfg.ot_suite.spin_wheel.survivor_no_repeats,
                };
                changed |= setting_toggle_row(
                    ui,
                    lang.t("Без повторов (No Repeats)", "No Repeats"),
                    Some(lang.t(
                        "Исключает уже выпавших персонажей до сброса пула",
                        "Removes rolled characters from subsequent spins until reset",
                    )),
                    None,
                    no_rep,
                );
                if s.cfg.ot_suite.spin_wheel.active_kind == WheelKind::Killer {
                    row_divider(ui);
                    if setting_toggle_row(
                        ui,
                        lang.t("Общий пул с серией «Все киллеры»", "Share All-Killers Streak Pool"),
                        Some(lang.t(
                            "Автоматически исключает киллеров, уже закрытых в режиме All-Killers (X/45)",
                            "Automatically excludes killers already completed in your All-Killers (X/45) streak",
                        )),
                        None,
                        &mut s.cfg.ot_suite.spin_wheel.killer_share_all_killers_pool,
                    ) {
                        s.spin_wheel.clear_active_spin();
                        changed = true;
                    }
                }
            });

            // Roster Exclusions & Editable 1v1 Preset
            ui.add_space(12.0);
            let active_kind = s.cfg.ot_suite.spin_wheel.active_kind;
            let editing_1v1 = active_kind == WheelKind::Killer
                && s.cfg.ot_suite.spin_wheel.killer_mode == KillerWheelMode::OneVOnePreset;
            section_label(
                ui,
                if editing_1v1 {
                    lang.t("СОСТАВ 1V1 ПРЕСЕТА И ИСКЛЮЧЕНИЯ", "1V1 PRESET ROSTER & EXCLUSIONS")
                } else {
                    lang.t("ИСКЛЮЧЕНИЯ ИЗ КОЛЕСА", "WHEEL EXCLUSIONS")
                },
            );
            settings_group(ui, |ui| {
                ui.horizontal_wrapped(|ui| {
                    search_input(
                        ui,
                        &mut wheel_search,
                        lang.t("Поиск персонажа…", "Filter character…"),
                        210.0,
                    );
                    if editing_1v1 {
                        if ot_outlined_button(
                            ui,
                            lang.t("Сбросить 12 дефолтных", "Reset Default 12"),
                            Vec2::new(0.0, 26.0),
                        )
                        .clicked()
                        {
                            s.cfg.ot_suite.spin_wheel.killer_1v1_preset = DEFAULT_1V1_WHEEL_KILLERS
                                .iter()
                                .map(|k| (*k).to_owned())
                                .collect();
                            s.spin_wheel.clear_active_spin();
                            changed = true;
                        }
                    } else if ot_outlined_button(
                        ui,
                        lang.t("Очистить исключения", "Clear Exclusions"),
                        Vec2::new(0.0, 26.0),
                    )
                    .clicked()
                    {
                        match active_kind {
                            WheelKind::Killer => s.cfg.ot_suite.spin_wheel.killer_excluded.clear(),
                            WheelKind::Survivor => s.cfg.ot_suite.spin_wheel.survivor_excluded.clear(),
                        }
                        s.spin_wheel.clear_active_spin();
                        changed = true;
                    }
                });
                ui.add_space(6.0);
                let q = wheel_search.trim();
                let master: Vec<&'static str> = match active_kind {
                    WheelKind::Killer => all_killer_roster(),
                    WheelKind::Survivor => all_survivor_roster(),
                };
                egui::ScrollArea::vertical()
                    .id_salt(("ot_wheel_roster_scroll", active_kind as u8, editing_1v1))
                    .max_height(168.0)
                    .auto_shrink([false, true])
                    .show(ui, |ui| {
                        ui.horizontal_wrapped(|ui| {
                            ui.spacing_mut().item_spacing = Vec2::new(5.0, 5.0);
                            for &ch in &master {
                                let disp = crate::i18n::format_character_name(ch, lang);
                                let clean = disp.strip_prefix("Surv: ").unwrap_or(disp);
                                if !q.is_empty()
                                    && !search_text_matches_with_layout(ch, q)
                                    && !search_text_matches_with_layout(clean, q)
                                {
                                    continue;
                                }
                                if editing_1v1 {
                                    let in_preset = s
                                        .cfg
                                        .ot_suite
                                        .spin_wheel
                                        .killer_1v1_preset
                                        .iter()
                                        .any(|k| k == ch);
                                    if filter_chip(ui, in_preset, clean).clicked() {
                                        if in_preset {
                                            if s.cfg.ot_suite.spin_wheel.killer_1v1_preset.len() > 1 {
                                                s.cfg
                                                    .ot_suite
                                                    .spin_wheel
                                                    .killer_1v1_preset
                                                    .retain(|k| k != ch);
                                                s.spin_wheel.clear_active_spin();
                                                changed = true;
                                            }
                                        } else {
                                            s.cfg
                                                .ot_suite
                                                .spin_wheel
                                                .killer_1v1_preset
                                                .push(ch.to_owned());
                                            s.spin_wheel.clear_active_spin();
                                            changed = true;
                                        }
                                    }
                                } else {
                                    let excl_list = match active_kind {
                                        WheelKind::Killer => &mut s.cfg.ot_suite.spin_wheel.killer_excluded,
                                        WheelKind::Survivor => &mut s.cfg.ot_suite.spin_wheel.survivor_excluded,
                                    };
                                    let is_excl = excl_list.iter().any(|k| k == ch);
                                    // Selected chip = included in wheel; unselected = excluded
                                    if filter_chip(ui, !is_excl, clean).clicked() {
                                        if is_excl {
                                            excl_list.retain(|k| k != ch);
                                        } else {
                                            excl_list.push(ch.to_owned());
                                        }
                                        s.spin_wheel.clear_active_spin();
                                        changed = true;
                                    }
                                }
                            }
                        });
                    });
            });

            // Roll History + Quick Outcome Tagging
            ui.add_space(12.0);
            section_label(ui, lang.t("ИСТОРИЯ ВРАЩЕНИЙ", "ROLL HISTORY"));
            settings_group(ui, |ui| {
                let is_killer = active_kind == WheelKind::Killer;
                let history = if is_killer {
                    &mut s.cfg.ot_suite.spin_wheel.killer_history
                } else {
                    &mut s.cfg.ot_suite.spin_wheel.survivor_history
                };
                if history.is_empty() {
                    ui.label(
                        RichText::new(lang.t(
                            "История пуста — нажмите «Крутить колесо», чтобы записать первый результат.",
                            "No spins yet — press SPIN WHEEL to record your first roll.",
                        ))
                        .size(11.6)
                        .color(palette.muted),
                    );
                } else {
                    ui.horizontal(|ui| {
                        ui.label(
                            RichText::new(format!(
                                "{}: {}",
                                lang.t("Записей", "Entries"),
                                history.len()
                            ))
                            .size(11.2)
                            .color(palette.muted),
                        );
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if danger_button(
                                ui,
                                lang.t("Очистить историю", "Clear History"),
                                Vec2::new(0.0, 24.0),
                            )
                            .clicked()
                            {
                                history.clear();
                                changed = true;
                            }
                        });
                    });
                    let tags: &[&str] = if is_killer {
                        &["4K", "3K", "2K", "1K", "0K"]
                    } else {
                        &["Escape", "No escape"]
                    };
                    for entry in history.iter_mut().take(12) {
                        row_divider(ui);
                        let disp = crate::i18n::format_character_name(&entry.character, lang);
                        let clean = disp.strip_prefix("Surv: ").unwrap_or(disp);
                        ui.horizontal_wrapped(|ui| {
                            ui.spacing_mut().item_spacing = Vec2::new(6.0, 4.0);
                            ui.label(text_medium(clean, 12.2, Color32::WHITE));
                            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                for &tag in tags.iter().rev() {
                                    let sel = entry.outcome == tag;
                                    if filter_chip(ui, sel, tag).clicked() {
                                        entry.outcome = if sel { String::new() } else { tag.to_owned() };
                                        changed = true;
                                    }
                                }
                            });
                        });
                    }
                }
            });

            if changed {
                s.overlays_dirty = true;
            }
        }
        ui.ctx().data_mut(|d| d.insert_temp(search_id, wheel_search));

        if open_hud_editor {
            self.toggle_hud_editor(ui.ctx());
        }
        if changed {
            self.mark_dirty();
        }
    }
}
