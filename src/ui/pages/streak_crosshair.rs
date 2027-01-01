use crate::config::StreakRole;
use crate::ui::*;

fn format_role_character(raw: &str, role: StreakRole, lang: UiLang) -> &str {
    let base = crate::i18n::format_character_name(raw, lang);
    if role == StreakRole::Survivor {
        base.strip_prefix("Surv: ").unwrap_or(base)
    } else {
        base
    }
}

impl DbdSuiteApp {
    pub(in crate::ui) fn ui_streak_crosshair(&mut self, ui: &mut egui::Ui) {
        let palette = ui_palette(ui);
        let lang = current_lang(ui.ctx());
        let mut changed = false;
        let mut reload_portrait = false;

        page_header(
            ui,
            lang.t("Винстрик и прицел", "Winstreak & Crosshair"),
            lang.t(
                "Карточки серий побед с портретами персонажей и настраиваемый прицел по центру экрана",
                "Win streak overlay cards with character portraits and a custom centered crosshair",
            ),
        );

        {
            let mut s = self.shared.write_or_recover();
            let initial_role = s.cfg.streak_role();
            let force_open_streak_adv = has_glass_section_request(ui.ctx(), &["streak"]);
            glass_section(ui, "streak");

            if palette.quiet {
                super::overlay_preview::draw_streak_live_preview(ui, &s, palette, lang);
                ui.add_space(12.0);
            }
            section_label(ui, lang.t("ВИНСТРИК", "WINSTREAK"));
            settings_group(ui, |ui| {
                changed |= setting_toggle_row(
                    ui,
                    lang.t("Показать оверлей винстрика", "Show Winstreak Overlay"),
                    None,
                    s.cfg.hotkey("s_toggle").map(str::to_owned).as_deref(),
                    &mut s.cfg.streak.enabled,
                );
                row_divider(ui);
                // Primary match buttons right at the top (destructive resets safely moved below).
                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing = Vec2::new(8.0, 6.0);
                    if primary_button(
                        ui,
                        &s.cfg.action_label("s_win", lang.t("+1 Победа", "+1 Win")),
                        Vec2::new(0.0, 28.0),
                    )
                    .clicked()
                    {
                        if s.cfg.streak_win_and_cycle() {
                            reload_portrait = true;
                        }
                        changed = true;
                    }
                    if danger_button(
                        ui,
                        &s.cfg.action_label("s_loss", lang.t("Поражение", "Loss")),
                        Vec2::new(0.0, 28.0),
                    )
                    .clicked()
                    {
                        s.cfg.streak_loss();
                        changed = true;
                    }
                    if secondary_button(
                        ui,
                        &s.cfg.action_label("s_undo", lang.t("Отменить (-1)", "Undo (-1)")),
                        Vec2::new(0.0, 28.0),
                    )
                    .clicked()
                    {
                        changed |= s.cfg.undo_streak_win();
                    }
                });
                row_divider(ui);
                setting_row(ui, lang.t("Роль и портрет", "Role & Portrait"), None, None, |ui| {
                    let current_role = s.cfg.streak_role();
                    let selected_char_disp = format_role_character(&s.cfg.streak_character, current_role, lang);
                    let combo = egui::ComboBox::from_id_salt("streak_char")
                        .selected_text(selected_char_disp)
                        .width(240.0)
                        .height(340.0)
                        .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside)
                        .show_ui(ui, |ui| {
                            let popup_w = 248.0;
                            ui.set_min_width(popup_w);
                            ui.set_max_width(popup_w);
                            let search_hint = match current_role {
                                StreakRole::Killer => lang.t(
                                    "Поиск убийцы (Мор, Вескер...)",
                                    "Search killer (Blight, Wesker...)",
                                ),
                                StreakRole::Survivor => lang.t(
                                    "Поиск выжившего (Нэнси, Дуайт...)",
                                    "Search survivor (Nancy, Dwight...)",
                                ),
                            };
                            search_input(
                                ui,
                                &mut self.streak_char_search,
                                search_hint,
                                popup_w,
                            );
                            ui.add_space(6.0);
                            let q_inner = self.streak_char_search.trim().to_owned();
                            let mut shown = 0usize;
                            egui::ScrollArea::vertical()
                                .id_salt(("streak_char_popup_scroll", current_role as u8))
                                .max_height(266.0)
                                .auto_shrink([false, true])
                                .scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::VisibleWhenNeeded)
                                .show(ui, |ui| {
                                    ui.set_width(ui.available_width());
                                    ui.spacing_mut().item_spacing.y = 2.0;
                                    for ch in streak_characters_for_role(current_role) {
                                        let disp = format_role_character(ch, current_role, lang);
                                        if !q_inner.is_empty()
                                            && !search_text_matches_with_layout(ch, &q_inner)
                                            && !search_text_matches_with_layout(disp, &q_inner)
                                        {
                                            continue;
                                        }
                                        shown += 1;
                                        let sel = s.cfg.streak_character == ch;
                                        if list_item_row(ui, sel, disp, None).clicked() {
                                            s.cfg.select_streak_character(ch);
                                            self.streak_char_search.clear();
                                            changed = true;
                                            reload_portrait = true;
                                            ui.close_menu();
                                        }
                                    }
                                    if shown == 0 {
                                        ui.add_space(6.0);
                                        let empty_msg = match current_role {
                                            StreakRole::Killer => lang.t("Убийца не найден", "No killer found"),
                                            StreakRole::Survivor => lang.t("Выживший не найден", "No survivor found"),
                                        };
                                        ui.label(RichText::new(empty_msg).size(12.0).color(palette.muted));
                                    }
                                });
                        });
                    if palette.glass { crate::glass_scene::control(ui, combo.response.rect, 8.0); }
                    let mut role = s.cfg.streak_role();
                    if segmented(ui, &mut role, &[
                        (lang.t("Выживший", "Survivor"), StreakRole::Survivor),
                        (lang.t("Убийца", "Killer"), StreakRole::Killer),
                    ]) {
                        s.cfg.switch_streak_role(role);
                        self.streak_char_search.clear();
                        changed = true;
                        reload_portrait = true;
                    }
                });
                row_divider(ui);
                let solo = s.cfg.streak_theme == 3 && !palette.quiet;
                let is_survivor = initial_role == StreakRole::Survivor;
                let saved_killers = s.cfg.streak_by_character.len();
                let builtin_wr = crate::config::builtin_world_record(&s.cfg.streak_character, s.cfg.streak_mode);
                let is_all_killers = s.cfg.streak_mode == StreakMode::AllKillers;
                let counter_hint = if is_all_killers {
                    lang.t(
                        "Прогресс X/45 (через +1 Победа) · Рекорд (PB) · Попытки (Runs)",
                        "Progress X/45 (via +1 Win) · Personal Best (PB) · Runs",
                    )
                    .to_owned()
                } else if solo {
                    format!(
                        "{} · {}W / {}L",
                        lang.t("Винрейт за сессию", "Session win rate"),
                        s.cfg.session_wins,
                        s.cfg.session_losses
                    )
                } else if saved_killers > 0 {
                    format!(
                        "{} · {}: {}",
                        lang.t("Текущий · Рекорд (PB) · Мировой (WR)", "Current · Personal Best (PB) · World Record (WR)"),
                        lang.t("Сохранено киллеров", "Saved killers"),
                        saved_killers,
                    )
                } else {
                    lang.t("Текущий · Рекорд (PB) · Мировой (WR)", "Current · Personal Best (PB) · World Record (WR)").to_owned()
                };
                setting_row(
                    ui,
                    lang.t("Счётчики серии", "Streak Counters"),
                    Some(&counter_hint),
                    None,
                    |ui| {
                        if is_all_killers {
                            let done = s.cfg.all_killers_completed.len() as i32;
                            if ui
                                .add_sized(
                                    [78.0, 24.0],
                                    egui::DragValue::new(&mut s.cfg.all_killers_runs)
                                        .range(1..=9999)
                                        .prefix(lang.t("Поп. ", "Runs ")),
                                )
                                .changed()
                            {
                                changed = true;
                            }
                            if ui
                                .add_sized(
                                    [76.0, 24.0],
                                    egui::DragValue::new(&mut s.cfg.all_killers_best)
                                        .range(done..=crate::config::ALL_KILLERS_ROSTER_LEN as i32)
                                        .prefix("PB ")
                                        .suffix(format!("/{}", crate::config::ALL_KILLERS_ROSTER_LEN)),
                                )
                                .changed()
                            {
                                s.cfg.streak_best = s.cfg.all_killers_best;
                                changed = true;
                            }
                            ui.label(text_semibold(
                                format!("{done}/{}", crate::config::ALL_KILLERS_ROSTER_LEN),
                                12.5,
                                palette.status_ok,
                            ));
                        } else {
                            if solo {
                                ui.label(RichText::new(format!("WR {}%", s.cfg.session_win_rate())).strong());
                            } else {
                                if builtin_wr > 0 && s.cfg.streak_world_record != builtin_wr {
                                    if secondary_button(ui, &format!("↺ WR {builtin_wr}"), Vec2::new(0.0, 24.0))
                                        .on_hover_text(lang.t(
                                            "Сбросить WR на встроенный мировой рекорд для текущего персонажа",
                                            "Reset WR to the built-in community world record for the selected character",
                                        ))
                                        .clicked()
                                    {
                                        s.cfg.apply_builtin_world_record();
                                        changed = true;
                                    }
                                }
                                if ui
                                    .add_sized([68.0, 24.0], egui::DragValue::new(&mut s.cfg.streak_world_record).range(0..=99999).prefix("WR "))
                                    .changed()
                                {
                                    s.cfg.sync_active_character_record();
                                    changed = true;
                                }
                            }
                            if ui
                                .add_sized([68.0, 24.0], egui::DragValue::new(&mut s.cfg.streak_best).range(0..=99999).prefix("PB "))
                                .changed()
                            {
                                s.cfg.sync_active_character_record();
                                changed = true;
                            }
                            if ui
                                .add_sized([74.0, 24.0], egui::DragValue::new(&mut s.cfg.streak_current).range(0..=99999).prefix(lang.t("Тек. ", "Cur ")))
                                .changed()
                            {
                                s.cfg.streak_best = s.cfg.streak_best.max(s.cfg.streak_current);
                                s.cfg.sync_active_character_record();
                                changed = true;
                            }
                        }
                    },
                );
                if is_all_killers {
                    s.cfg.streak_current = s.cfg.all_killers_completed.len() as i32;
                    s.cfg.all_killers_best = s.cfg.all_killers_best.max(s.cfg.streak_current);
                    s.cfg.streak_best = s.cfg.all_killers_best;
                } else {
                    s.cfg.streak_best = s.cfg.streak_best.max(s.cfg.streak_current);
                }
                row_divider(ui);
                if palette.quiet {
                    setting_row(
                        ui,
                        lang.t("Формат оверлея", "Overlay Layout"),
                        Some(lang.t(
                            "Чистая типографика без рамок · компактный режим занимает 1 строку",
                            "Clean frameless typography · compact mode takes a single line",
                        )),
                        None,
                        |ui| {
                            changed |= segmented(
                                ui,
                                &mut s.cfg.streak_compact,
                                &[
                                    (lang.t("Портрет и метрики", "Portrait & Metrics"), false),
                                    (lang.t("Компактный (1 строка)", "Compact (1 Line)"), true),
                                ],
                            );
                            changed |= reset_value_button(
                                ui,
                                &mut s.cfg.streak_compact,
                                false,
                                lang.t("Портрет и метрики", "Portrait & Metrics"),
                            );
                        },
                    );
                } else {
                    setting_row(ui, lang.t("Тема карточки", "Card Style"), None, None, |ui| {
                        changed |= segmented(
                            ui,
                            &mut s.cfg.streak_theme,
                            &[("Classic", 2), ("Solo Q", 3)],
                        );
                        changed |= reset_value_button(ui, &mut s.cfg.streak_theme, 2, "Classic");
                    });
                }
                row_divider(ui);
                setting_row(
                    ui,
                    lang.t("Набор портретов", "Portrait Pack"),
                    Some(if palette.quiet {
                        lang.t("Портрет виден в режиме «Портрет и метрики»", "Portrait appears in Portrait & Metrics mode")
                    } else {
                        lang.t("Портрет виден в темах Classic и Solo Q", "Portraits appear in Classic and Solo Q")
                    }),
                    None,
                    |ui| {
                        if segmented(ui, &mut s.cfg.streak_portrait_set, &[
                            ("Classic", StreakPortraitSet::Classic),
                            ("Competitive", StreakPortraitSet::Competitive),
                        ]) | reset_value_button(
                            ui,
                            &mut s.cfg.streak_portrait_set,
                            StreakPortraitSet::Classic,
                            "Classic",
                        ) {
                            changed = true;
                            reload_portrait = true;
                        }
                        if secondary_button(ui, lang.t("Перечитать пакет", "Reload Pack"), Vec2::new(0.0, 24.0)).clicked() {
                            reload_portrait = true;
                        }
                    },
                );
                let portrait_status = crate::i18n::localize_status(&s.portrait_status, lang);
                if !portrait_status.trim().is_empty() {
                    ui.label(RichText::new(portrait_status).size(11.5).color(palette.muted));
                }

                row_divider(ui);
                let streak_adv_summary = format!(
                    "{} · {}%",
                    s.cfg.streak_mode.label(lang),
                    s.cfg.streak.scale,
                );
                let default_open_streak_adv = s.cfg.streak_mode != StreakMode::Standard
                    || !s.streak_screenshot_status.is_empty();
                let shot_status_is_ok = s
                    .streak_screenshot_status
                    .starts_with("Скриншот сохранён:")
                    || s.streak_screenshot_status.starts_with("Screenshot saved:");
                let shot_status_col = if shot_status_is_ok {
                    palette.status_ok
                } else {
                    palette.danger_text
                };
                let streak_adv_open = disclosure_row(
                    ui,
                    "streak_advanced_options",
                    lang.t(
                        "Режим серии, оформление, скриншоты и сброс",
                        "Streak mode, styling, screenshots & reset",
                    ),
                    Some(&streak_adv_summary),
                    default_open_streak_adv,
                    force_open_streak_adv,
                    |ui| {
                        let mut streak_mode = s.cfg.streak_mode;
                        setting_row(
                            ui,
                            lang.t("Режим серии", "Streak Mode"),
                            Some(match streak_mode {
                                StreakMode::AllKillers => lang.t(
                                    "Считает победы на каждом из 45 киллеров (X/45, %, попытки)",
                                    "Tracks unique wins across all 45 Killers (X/45, %, runs)",
                                ),
                                StreakMode::Copycat => lang.t(
                                    "Режим Copycat со встроенным мировым рекордом",
                                    "Copycat challenge preset with built-in world record",
                                ),
                                StreakMode::Standard => lang.t(
                                    "Классическая серия для выбранного киллера или выжившего",
                                    "Standard streak for the active Killer or Survivor",
                                ),
                            }),
                            None,
                            |ui| {
                                if segmented(
                                    ui,
                                    &mut streak_mode,
                                    &[
                                        (StreakMode::Standard.label(lang), StreakMode::Standard),
                                        (StreakMode::AllKillers.label(lang), StreakMode::AllKillers),
                                        (StreakMode::Copycat.label(lang), StreakMode::Copycat),
                                    ],
                                ) | reset_value_button(
                                    ui,
                                    &mut streak_mode,
                                    StreakMode::Standard,
                                    StreakMode::Standard.label(lang),
                                ) {
                                    s.cfg.set_streak_mode(streak_mode);
                                    changed = true;
                                    reload_portrait = true;
                                }
                            },
                        );
                        if s.cfg.streak_mode == StreakMode::AllKillers {
                            ui.add_space(4.0);
                            ui.horizontal_wrapped(|ui| {
                                let done = s.cfg.all_killers_completed.len();
                                let pct = s.cfg.all_killers_percent();
                                let txt = if lang.is_en() {
                                    format!(
                                        "All-Killers Progress: {done}/{} ({pct}%) · Best: {}/{} · Runs: {}",
                                        crate::config::ALL_KILLERS_ROSTER_LEN,
                                        s.cfg.all_killers_best,
                                        crate::config::ALL_KILLERS_ROSTER_LEN,
                                        s.cfg.all_killers_runs,
                                    )
                                } else {
                                    format!(
                                        "Прогресс Все киллеры: {done}/{} ({pct}%) · Рекорд: {}/{} · Попыток: {}",
                                        crate::config::ALL_KILLERS_ROSTER_LEN,
                                        s.cfg.all_killers_best,
                                        crate::config::ALL_KILLERS_ROSTER_LEN,
                                        s.cfg.all_killers_runs,
                                    )
                                };
                                ui.label(text_medium(&txt, 11.8, palette.status_ok));
                            });
                        }
                        row_divider(ui);
                        setting_row(
                            ui,
                            lang.t("Смена киллера после +1", "Cycle After +1"),
                            Some(lang.t(
                                "Автоматически переключает следующего киллера после каждой победы",
                                "Automatically advances to the next killer right after +1 Win",
                            )),
                            None,
                            |ui| {
                                changed |= segmented(
                                    ui,
                                    &mut s.cfg.streak_cycle_mode,
                                    &[
                                        (StreakCycleMode::Off.label(lang), StreakCycleMode::Off),
                                        (StreakCycleMode::RosterOrder.label(lang), StreakCycleMode::RosterOrder),
                                        (StreakCycleMode::HighestFirst.label(lang), StreakCycleMode::HighestFirst),
                                    ],
                                );
                                changed |= reset_value_button(
                                    ui,
                                    &mut s.cfg.streak_cycle_mode,
                                    StreakCycleMode::Off,
                                    StreakCycleMode::Off.label(lang),
                                );
                            },
                        );
                        row_divider(ui);
                        if solo {
                            setting_row(ui, lang.t("Верхняя надпись", "Top Caption"), None, None, |ui| {
                                changed |= ui
                                    .add(
                                        egui::TextEdit::singleline(&mut s.cfg.streak_solo_heading)
                                            .id_salt(("streak_solo_heading", is_survivor))
                                            .hint_text(lang.t("Без надписи", "No caption"))
                                            .desired_width(220.0),
                                    )
                                    .changed();
                            });
                            row_divider(ui);
                        }
                        setting_row(ui, lang.t("Заголовок карточки", "Card Title"), None, None, |ui| {
                            let solo_survivor = solo && is_survivor;
                            let mut title = if solo_survivor && s.cfg.streak_title == "4K STREAK" {
                                String::new()
                            } else {
                                s.cfg.streak_title.clone()
                            };
                            let hint = if solo_survivor { "SOLO Q STREAK" } else { "" };
                            if ui
                                .add(
                                    egui::TextEdit::singleline(&mut title)
                                        .id_salt(("streak_title", is_survivor))
                                        .hint_text(hint)
                                        .desired_width(220.0),
                                )
                                .changed()
                            {
                                s.cfg.streak_title = if solo_survivor && title.is_empty() {
                                    "SOLO Q STREAK".into()
                                } else {
                                    title
                                };
                                changed = true;
                            }
                        });
                        row_divider(ui);
                        changed |= setting_toggle_row(
                            ui,
                            lang.t("Прижать к правому краю", "Anchor to Right Edge"),
                            Some(lang.t(
                                "Автоматически удерживает карточку у правого края при любом разрешении",
                                "Automatically keeps the card anchored to the right edge at any resolution",
                            )),
                            None,
                            &mut s.cfg.streak_anchor_right,
                        );
                        row_divider(ui);
                        setting_row(ui, lang.t("Масштаб", "Scale"), None, None, |ui| {
                            changed |= clean_slider(ui, &mut s.cfg.streak.scale, 50..=180, "%", 160.0);
                            changed |= reset_value_button(ui, &mut s.cfg.streak.scale, 100, "100%");
                        });
                        row_divider(ui);
                        let shot_hk = s.cfg.hotkey("s_screenshot").map(str::to_owned);
                        setting_row(
                            ui,
                            lang.t("Скриншот итогов матча", "End-Game Scoreboard Screenshot"),
                            Some(lang.t(
                                "Сохраняет PNG итоговой таблицы в папку screenshots для подтверждения серии",
                                "Saves a PNG scoreboard screenshot into screenshots/ to verify your streak",
                            )),
                            shot_hk.as_deref(),
                            |ui| {
                                ui.spacing_mut().item_spacing.x = 6.0;
                                if secondary_button(ui, lang.t("Открыть папку", "Open Folder"), Vec2::new(0.0, 26.0)).clicked() {
                                    let dir = crate::ui::runtime::streak_screenshots_dir();
                                    let _ = std::fs::create_dir_all(&dir);
                                    let _ = super::open_folder_in_explorer(&dir);
                                }
                                if primary_button(ui, lang.t("Снять скриншот", "Capture Now"), Vec2::new(0.0, 26.0)).clicked() {
                                    s.streak_screenshot_requested = true;
                                }
                            },
                        );
                        if !s.streak_screenshot_status.is_empty() {
                            ui.label(
                                RichText::new(crate::i18n::localize_status(&s.streak_screenshot_status, lang))
                                    .size(11.2)
                                    .color(shot_status_col),
                            );
                        }
                        if !s.streak_screenshots.is_empty() {
                            draw_scoreboard_screenshot_viewer(ui, &mut s, palette, lang);
                        }
                        row_divider(ui);
                        setting_row(
                            ui,
                            lang.t("Сброс данных серии", "Reset Streak Data"),
                            None,
                            None,
                            |ui| {
                                ui.spacing_mut().item_spacing.x = 6.0;
                                if (!s.cfg.streak_by_character.is_empty() || !s.cfg.all_killers_completed.is_empty())
                                    && danger_button(
                                        ui,
                                        lang.t("Сбросить всех киллеров", "Reset All Killers"),
                                        Vec2::new(0.0, 26.0),
                                    )
                                    .clicked()
                                {
                                    s.cfg.reset_all_killer_streaks();
                                    changed = true;
                                }
                                if secondary_button(
                                    ui,
                                    lang.t("Сбросить сессию", "Reset Session"),
                                    Vec2::new(0.0, 26.0),
                                )
                                .clicked()
                                {
                                    s.cfg.reset_streak_session();
                                    changed = true;
                                }
                            },
                        );
                    },
                );
                if !s.streak_screenshot_status.is_empty() && !streak_adv_open {
                    ui.add_space(4.0);
                    ui.label(
                        RichText::new(crate::i18n::localize_status(&s.streak_screenshot_status, lang))
                            .size(11.2)
                            .color(shot_status_col),
                    );
                }
            });

            if initial_role != s.cfg.streak_role() {
                s.loaded_portrait = None;
                s.portrait_status.clear();
            }
            ui.add_space(14.0);
            let force_open_cross_adv = has_glass_section_request(ui.ctx(), &["crosshair"]);
            glass_section(ui, "crosshair");
            section_label(ui, lang.t("ПРИЦЕЛ", "CROSSHAIR"));
            settings_group(ui, |ui| {
                changed |= setting_toggle_row(
                    ui,
                    lang.t("Показать прицел в центре экрана", "Show Center Crosshair"),
                    None,
                    s.cfg.hotkey("c_toggle").map(str::to_owned).as_deref(),
                    &mut s.cfg.crosshair.enabled,
                );
                row_divider(ui);
                draw_crosshair_live_preview(ui, &s.cfg, s.crosshair_bounds, s.dbd_running, palette, lang);
                row_divider(ui);
                setting_row(ui, lang.t("Форма", "Shape"), None, None, |ui| {
                    let shapes: [(&str, i32); 6] = [
                        (lang.t("Крест", "Cross"), 0),
                        (lang.t("Точка", "Dot"), 1),
                        (lang.t("Кольцо", "Ring"), 2),
                        (lang.t("Шеврон", "Chevron"), 3),
                        (lang.t("T-крест", "T-Cross"), 4),
                        (lang.t("Тактика", "Tactical"), 5),
                    ];
                    ui.vertical(|ui| {
                        ui.spacing_mut().item_spacing.y = 4.0;
                        changed |= segmented(ui, &mut s.cfg.cross_style, &shapes[0..3]);
                        changed |= segmented(ui, &mut s.cfg.cross_style, &shapes[3..6]);
                    });
                    changed |= reset_value_button(
                        ui,
                        &mut s.cfg.cross_style,
                        0,
                        lang.t("Крест", "Cross"),
                    );
                });
                row_divider(ui);
                setting_row(ui, lang.t("Цвет прицела", "Color"), None, None, |ui| {
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 6.0;
                        let presets: [([u8; 4], &str); 5] = [
                            ([0, 255, 102, 255], lang.t("Неон-зелёный", "Neon Green")),
                            ([0, 229, 255, 255], lang.t("Бирюзовый", "Cyan")),
                            ([255, 255, 255, 255], lang.t("Белый", "White")),
                            ([255, 230, 0, 255], lang.t("Жёлтый", "Yellow")),
                            ([255, 59, 154, 255], lang.t("Розовый", "Magenta")),
                        ];
                        for (preset, tip) in presets {
                            let selected = s.cfg.cross_color[..3] == preset[..3];
                            let (rect, resp) = ui.allocate_exact_size(Vec2::splat(20.0), egui::Sense::click());
                            let c = rect.center();
                            let fill = Color32::from_rgb(preset[0], preset[1], preset[2]);
                            ui.painter().circle_filled(c, 7.5, fill);
                            let ring_col = if selected {
                                Color32::WHITE
                            } else if resp.hovered() {
                                palette.strong_border
                            } else {
                                Color32::from_rgba_unmultiplied(0, 0, 0, 120)
                            };
                            ui.painter().circle_stroke(
                                c,
                                if selected { 9.0 } else { 7.8 },
                                Stroke::new(if selected { 1.8_f32 } else { 1.0_f32 }, ring_col),
                            );
                            if resp
                                .on_hover_cursor(egui::CursorIcon::PointingHand)
                                .on_hover_text(tip)
                                .clicked()
                            {
                                s.cfg.cross_color = [preset[0], preset[1], preset[2], s.cfg.cross_color[3].max(180)];
                                changed = true;
                            }
                        }
                        let mut col = Color32::from_rgba_unmultiplied(
                            s.cfg.cross_color[0],
                            s.cfg.cross_color[1],
                            s.cfg.cross_color[2],
                            s.cfg.cross_color[3],
                        );
                        if ui.color_edit_button_srgba(&mut col).changed() {
                            s.cfg.cross_color = col.to_srgba_unmultiplied();
                            changed = true;
                        }
                    });
                    changed |= reset_value_button(
                        ui,
                        &mut s.cfg.cross_color,
                        [0, 255, 102, 255],
                        lang.t("Неон-зелёный (#00FF66)", "Neon Green (#00FF66)"),
                    );
                });
                row_divider(ui);
                setting_row(ui, lang.t("Размер", "Size"), None, None, |ui| {
                    changed |= clean_slider(ui, &mut s.cfg.cross_size, 3..=45, " px", 160.0);
                    changed |= reset_value_button(ui, &mut s.cfg.cross_size, 12, "12 px");
                });
                row_divider(ui);
                let cross_adv_summary = format!(
                    "{} px · {}% · {}",
                    s.cfg.cross_thickness,
                    s.cfg.crosshair.opacity,
                    if s.cfg.cross_hold_mode {
                        lang.t("Удержание", "Hold")
                    } else {
                        lang.t("Переключение", "Toggle")
                    },
                );
                disclosure_row(
                    ui,
                    "crosshair_advanced_options",
                    lang.t(
                        "Тонкая настройка, удержание и код пресета",
                        "Fine-tuning, hold mode & preset code",
                    ),
                    Some(&cross_adv_summary),
                    false,
                    force_open_cross_adv,
                    |ui| {
                        setting_row(
                            ui,
                            lang.t("Режим клавиши прицела", "Crosshair Hotkey Mode"),
                            Some(if s.cfg.cross_hold_mode {
                                lang.t(
                                    "Показывает прицел только пока зажата клавиша (удобно с Mouse4/Mouse5)",
                                    "Shows crosshair only while hotkey is held (great with Mouse4/Mouse5)",
                                )
                            } else {
                                lang.t(
                                    "Нажатие клавиши включает / выключает прицел",
                                    "Pressing hotkey toggles crosshair ON / OFF",
                                )
                            }),
                            None,
                            |ui| {
                                if segmented(
                                    ui,
                                    &mut s.cfg.cross_hold_mode,
                                    &[
                                        (lang.t("Переключение", "Toggle"), false),
                                        (lang.t("Удержание", "Hold"), true),
                                    ],
                                ) | reset_value_button(
                                    ui,
                                    &mut s.cfg.cross_hold_mode,
                                    false,
                                    lang.t("Переключение", "Toggle"),
                                ) {
                                    s.crosshair_hold_active = false;
                                    if s.cfg.cross_hold_mode {
                                        s.cfg.crosshair.enabled = true;
                                    }
                                    changed = true;
                                }
                            },
                        );
                        row_divider(ui);
                        setting_row(ui, lang.t("Толщина линий", "Thickness"), None, None, |ui| {
                            changed |= clean_slider(ui, &mut s.cfg.cross_thickness, 1..=6, " px", 160.0);
                            changed |= reset_value_button(ui, &mut s.cfg.cross_thickness, 2, "2 px");
                        });
                        if !matches!(s.cfg.cross_style, 1 | 3) {
                            row_divider(ui);
                            setting_row(ui, lang.t("Зазор в центре", "Center Gap"), None, None, |ui| {
                                changed |= clean_slider(ui, &mut s.cfg.cross_gap, 0..=16, " px", 160.0);
                                changed |= reset_value_button(ui, &mut s.cfg.cross_gap, 3, "3 px");
                            });
                        }
                        row_divider(ui);
                        setting_row(ui, lang.t("Непрозрачность", "Opacity"), None, None, |ui| {
                            changed |= clean_slider(ui, &mut s.cfg.crosshair.opacity, 25..=100, "%", 160.0);
                            changed |= reset_value_button(ui, &mut s.cfg.crosshair.opacity, 90, "90%");
                        });
                        if s.cfg.cross_style != 1 {
                            row_divider(ui);
                            changed |= setting_toggle_row_reset(
                                ui,
                                lang.t("Точка в центре", "Center Dot"),
                                None,
                                None,
                                &mut s.cfg.cross_center_dot,
                                true,
                            );
                        }
                        row_divider(ui);
                        changed |= setting_toggle_row_reset(
                            ui,
                            lang.t("Контрастная обводка", "Contrast Outline"),
                            Some(lang.t(
                                "Тонкий чёрный контур — прицел отлично виден на снегу и ярких картах",
                                "Thin dark rim keeps the crosshair readable on bright maps",
                            )),
                            None,
                            &mut s.cfg.cross_outline,
                            true,
                        );
                        row_divider(ui);
                        // Shareable Crosshair Preset Code (Encode / Copy / Paste / Apply)
                        let cur_code = encode_crosshair_preset(&s.cfg);
                        let paste_id = egui::Id::new("crosshair_preset_paste_buf");
                        let status_id = egui::Id::new("crosshair_preset_status");
                        let mut paste_buf: String = ui.ctx().data(|d| d.get_temp(paste_id)).unwrap_or_default();
                        let mut code_status: Option<(bool, String)> = ui.ctx().data(|d| d.get_temp(status_id));
                        setting_row(
                            ui,
                            lang.t("Код пресета прицела", "Shareable Crosshair Code"),
                            Some(&cur_code),
                            None,
                            |ui| {
                                if secondary_button(ui, lang.t("Копировать код", "Copy Code"), Vec2::new(0.0, 26.0)).clicked() {
                                    ui.ctx().copy_text(cur_code.clone());
                                    code_status = Some((
                                        false,
                                        lang.t("Код прицела скопирован в буфер", "Crosshair code copied to clipboard").into(),
                                    ));
                                }
                            },
                        );
                        ui.add_space(4.0);
                        ui.horizontal(|ui| {
                            ui.spacing_mut().item_spacing.x = 6.0;
                            let w = (ui.available_width() - 108.0).clamp(140.0, 340.0);
                            let resp = styled_text_input(
                                ui,
                                &mut paste_buf,
                                "DBDCH1-S0-SZ12-T2-G3-D1-O1-OP90-H0-C00FF66FF",
                                w,
                                28.0,
                                true,
                                Some(96),
                            );
                            let enter = resp.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
                            if (primary_button(ui, lang.t("Применить", "Apply"), Vec2::new(96.0, 28.0)).clicked() || enter)
                                && !paste_buf.trim().is_empty()
                            {
                                match decode_crosshair_preset(&paste_buf, &mut s.cfg) {
                                    Ok(()) => {
                                        paste_buf.clear();
                                        s.crosshair_hold_active = false;
                                        if s.cfg.cross_hold_mode {
                                            s.cfg.crosshair.enabled = true;
                                        }
                                        code_status = Some((
                                            false,
                                            lang.t("Пресет прицела применён!", "Crosshair preset applied!").into(),
                                        ));
                                        changed = true;
                                    }
                                    Err(err) => {
                                        code_status = Some((true, err));
                                    }
                                }
                            }
                        });
                        if let Some((is_err, ref msg)) = code_status {
                            ui.label(
                                RichText::new(msg)
                                    .size(11.2)
                                    .color(if is_err { palette.danger_text } else { palette.status_ok }),
                            );
                        }
                        ui.ctx().data_mut(|d| {
                            d.insert_temp(paste_id, paste_buf);
                            if let Some(st) = code_status {
                                d.insert_temp(status_id, st);
                            }
                        });
                    },
                );
            });
        }

        if reload_portrait {
            reload_portrait_async(&self.shared, self.root.clone());
        }
        if changed {
            self.mark_dirty();
        }
    }
}

fn draw_scoreboard_screenshot_viewer(
    ui: &mut egui::Ui,
    s: &mut SharedRuntime,
    palette: UiPalette,
    lang: UiLang,
) {
    let total = s.streak_screenshots.len();
    if total == 0 {
        return;
    }
    let idx_id = egui::Id::new("streak_screenshot_view_idx");
    let mut idx = ui.ctx().data(|d| d.get_temp::<usize>(idx_id).unwrap_or(0));
    if let Some(ref latest) = s.last_streak_screenshot {
        if let Some(pos) = s.streak_screenshots.iter().position(|p| p == latest) {
            if idx >= total {
                idx = pos;
            }
        }
    }
    idx = idx.min(total - 1);
    let active_path = s.streak_screenshots[idx].clone();
    let fname = active_path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("screenshot.png")
        .to_owned();

    ui.add_space(6.0);
    egui::Frame::new()
        .fill(palette.track)
        .stroke(Stroke::new(1.0_f32, palette.border))
        .corner_radius(CornerRadius::same(R_CONTAINER))
        .inner_margin(egui::Margin::symmetric(10, 8))
        .show(ui, |ui| {
            ui.set_min_width(ui.available_width());
            ui.horizontal(|ui| {
                ui.label(text_medium(
                    format!("{} ({}/{})", fname, idx + 1, total),
                    11.5,
                    palette.secondary,
                ));
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    ui.spacing_mut().item_spacing.x = 4.0;
                    if total > 1 && secondary_button(ui, ">", Vec2::new(24.0, 22.0)).clicked() {
                        idx = (idx + 1) % total;
                    }
                    if total > 1 && secondary_button(ui, "<", Vec2::new(24.0, 22.0)).clicked() {
                        idx = if idx == 0 { total - 1 } else { idx - 1 };
                    }
                    if secondary_button(ui, lang.t("Обновить", "Refresh"), Vec2::new(0.0, 22.0)).clicked() {
                        s.refresh_streak_screenshots();
                    }
                });
            });

            let tex_id = egui::Id::new("streak_scoreboard_thumb_tex");
            let cached: Option<(PathBuf, TextureHandle)> = ui.ctx().data(|d| d.get_temp(tex_id));
            let tex_opt = match cached {
                Some((p, h)) if p == active_path => Some(h),
                _ => image::open(&active_path).ok().map(|im| {
                    let thumb = im.thumbnail(460, 220).to_rgba8();
                    let ci = ColorImage::from_rgba_unmultiplied(
                        [thumb.width() as usize, thumb.height() as usize],
                        thumb.as_raw(),
                    );
                    let h = ui.ctx().load_texture("streak_scoreboard_thumb", ci, egui::TextureOptions::LINEAR);
                    ui.ctx().data_mut(|d| d.insert_temp(tex_id, (active_path.clone(), h.clone())));
                    h
                }),
            };
            if let Some(tex) = tex_opt {
                ui.add_space(6.0);
                let sz = tex.size_vec2();
                let max_w = ui.available_width().min(440.0);
                let k = (max_w / sz.x.max(1.0)).min(180.0 / sz.y.max(1.0)).min(1.0);
                ui.add(egui::Image::new(&tex).fit_to_exact_size(sz * k));
            }
        });
    ui.ctx().data_mut(|d| d.insert_temp(idx_id, idx));
}

#[derive(Clone, PartialEq, Eq)]
struct CrosshairPreviewKey {
    style: i32,
    size: i32,
    thick: i32,
    gap: i32,
    dot: bool,
    outline: bool,
    color: [u8; 4],
    opacity: i32,
}

fn draw_crosshair_live_preview(
    ui: &mut egui::Ui,
    cfg: &Config,
    bounds: (i32, i32, i32, i32),
    dbd_running: bool,
    palette: UiPalette,
    lang: UiLang,
) {
    let key = CrosshairPreviewKey {
        style: cfg.cross_style,
        size: cfg.cross_size,
        thick: cfg.cross_thickness,
        gap: cfg.cross_gap,
        dot: cfg.cross_center_dot,
        outline: cfg.cross_outline,
        color: cfg.cross_color,
        opacity: cfg.crosshair.opacity,
    };
    let cache_id = egui::Id::new("crosshair_live_preview_tex");
    let cached: Option<(CrosshairPreviewKey, TextureHandle)> =
        ui.ctx().data(|d| d.get_temp(cache_id));
    let tex = if let Some((old_key, mut handle)) = cached {
        if old_key == key {
            handle
        } else {
            let (pm, _, _) = render_crosshair_in_bounds(cfg, (0, 0, 1920, 1080));
            let alpha_scale = cfg.crosshair.opacity.clamp(25, 100) as f32 / 100.0;
            let mut rgba = pm.data().to_vec();
            if alpha_scale < 0.999 {
                for px in rgba.chunks_exact_mut(4) {
                    px[0] = (px[0] as f32 * alpha_scale).round() as u8;
                    px[1] = (px[1] as f32 * alpha_scale).round() as u8;
                    px[2] = (px[2] as f32 * alpha_scale).round() as u8;
                    px[3] = (px[3] as f32 * alpha_scale).round() as u8;
                }
            }
            let img = egui::ColorImage::from_rgba_premultiplied(
                [pm.width() as usize, pm.height() as usize],
                &rgba,
            );
            handle.set(img, egui::TextureOptions::NEAREST);
            ui.ctx().data_mut(|d| d.insert_temp(cache_id, (key, handle.clone())));
            handle
        }
    } else {
        let (pm, _, _) = render_crosshair_in_bounds(cfg, (0, 0, 1920, 1080));
        let alpha_scale = cfg.crosshair.opacity.clamp(25, 100) as f32 / 100.0;
        let mut rgba = pm.data().to_vec();
        if alpha_scale < 0.999 {
            for px in rgba.chunks_exact_mut(4) {
                px[0] = (px[0] as f32 * alpha_scale).round() as u8;
                px[1] = (px[1] as f32 * alpha_scale).round() as u8;
                px[2] = (px[2] as f32 * alpha_scale).round() as u8;
                px[3] = (px[3] as f32 * alpha_scale).round() as u8;
            }
        }
        let img = egui::ColorImage::from_rgba_premultiplied(
            [pm.width() as usize, pm.height() as usize],
            &rgba,
        );
        let handle = ui.ctx().load_texture("crosshair_preview", img, egui::TextureOptions::NEAREST);
        ui.ctx().data_mut(|d| d.insert_temp(cache_id, (key, handle.clone())));
        handle
    };

    let (gx, gy, sw, sh) = bounds;
    let cx = gx as f64 + sw as f64 * 0.5;
    let cy = gy as f64 + sh as f64 * 0.5;
    let fmt_coord = |v: f64| -> String {
        if (v - v.round()).abs() < 0.05 {
            format!("{:.0}", v.round())
        } else {
            format!("{v:.1}")
        }
    };

    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 12.0;
        let box_sz = Vec2::new(104.0, 68.0);
        let (rect, _) = ui.allocate_exact_size(box_sz, egui::Sense::hover());
        if ui.is_rect_visible(rect) {
            let p = ui.painter();
            let rounding = CornerRadius::same(R_CONTAINER);
            // Left half: dark map backdrop; Right half: bright snow map backdrop (Ormond/Eyrie test)
            let mid_x = rect.center().x;
            let left_rect = egui::Rect::from_min_max(rect.min, egui::Pos2::new(mid_x, rect.max.y));
            let right_rect = egui::Rect::from_min_max(egui::Pos2::new(mid_x, rect.min.y), rect.max);
            p.rect_filled(
                left_rect,
                CornerRadius { nw: R_CONTAINER, sw: R_CONTAINER, ne: 0, se: 0 },
                if palette.quiet { Color32::from_rgb(18, 20, 21) } else { Color32::from_rgb(18, 21, 29) },
            );
            p.rect_filled(
                right_rect,
                CornerRadius { nw: 0, sw: 0, ne: R_CONTAINER, se: R_CONTAINER },
                Color32::from_rgb(206, 214, 224),
            );
            // Faint center reference axes to verify visual alignment
            let center = rect.center();
            p.line_segment(
                [egui::Pos2::new(rect.left() + 6.0, center.y), egui::Pos2::new(rect.right() - 6.0, center.y)],
                Stroke::new(1.0_f32, Color32::from_rgba_unmultiplied(128, 138, 156, 48)),
            );
            p.line_segment(
                [egui::Pos2::new(center.x, rect.top() + 6.0), egui::Pos2::new(center.x, rect.bottom() - 6.0)],
                Stroke::new(1.0_f32, Color32::from_rgba_unmultiplied(128, 138, 156, 48)),
            );

            // Actual rendered crosshair pixels centered 1:1 (scaled down only if larger than preview box)
            let [tw, th] = tex.size();
            let max_dim = 58.0_f32;
            let scale = (max_dim / (tw.max(th).max(1) as f32)).min(1.0);
            let draw_sz = Vec2::new(tw as f32 * scale, th as f32 * scale);
            let img_rect = egui::Rect::from_center_size(center, draw_sz);
            p.image(
                tex.id(),
                img_rect,
                egui::Rect::from_min_max(egui::Pos2::ZERO, egui::Pos2::new(1.0, 1.0)),
                Color32::WHITE,
            );
            p.rect_stroke(
                rect,
                rounding,
                Stroke::new(1.0_f32, palette.border),
                egui::StrokeKind::Inside,
            );
        }

        ui.vertical(|ui| {
            ui.spacing_mut().item_spacing.y = 3.0;
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 6.0;
                status_dot(ui, if dbd_running { palette.status_ok } else { palette.status_idle });
                let source = if dbd_running {
                    lang.t("Центр окна DBD", "Centered on DBD")
                } else {
                    lang.t("Центр текущего монитора", "Centered on current monitor")
                };
                ui.label(text_medium(source, 12.2, palette.text));
            });
            let area_txt = if gx != 0 || gy != 0 {
                format!("{sw}×{sh}  ({gx}, {gy})")
            } else {
                format!("{sw}×{sh}")
            };
            ui.label(
                RichText::new(format!(
                    "{}: {}",
                    lang.t("Область", "Viewport"),
                    area_txt
                ))
                .monospace()
                .size(11.2)
                .color(palette.secondary),
            );
            ui.label(
                RichText::new(format!(
                    "{}: {} × {} px",
                    lang.t("Точный центр", "Exact center"),
                    fmt_coord(cx),
                    fmt_coord(cy),
                ))
                .monospace()
                .size(11.2)
                .color(palette.muted),
            );
        });
    });
}
