use crate::overlay_tools::{
    all_killer_roster, all_survivor_roster, now_unix_sec, render_broadcast_overlay,
    render_countdown_overlay, render_ladder_overlay, render_scoreboard_overlay,
    render_scrims_overlay, render_tournament_overlay, render_win_loss_overlay,
    TournamentRoundEntry, OT_BROADCAST_THEMES, OT_COUNTDOWN_THEMES, OT_LADDER_THEMES,
    OT_SCOREBOARD_STYLES, OT_SCRIM_THEMES, OT_TOURNAMENT_THEMES, OT_WINLOSS_STYLES,
};
use crate::ui::*;

const TEAM_COLOR_PRESETS: &[[u8; 3]] = &[
    [244, 102, 178], // Pink
    [148, 114, 255], // Violet
    [56, 198, 255],  // Cyan
    [62, 222, 132],  // Emerald
    [250, 200, 62],  // Gold
    [242, 72, 92],   // Crimson
];

fn rgb_swatch_row(ui: &mut egui::Ui, target: &mut [u8; 3]) -> bool {
    let mut changed = false;
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 5.0;
        for &rgb in TEAM_COLOR_PRESETS {
            let sel = *target == rgb;
            let (r, resp) = ui.allocate_exact_size(Vec2::splat(20.0), egui::Sense::click());
            if ui.is_rect_visible(r) {
                ui.painter().rect_filled(
                    r.shrink(2.0),
                    CornerRadius::same(5),
                    Color32::from_rgb(rgb[0], rgb[1], rgb[2]),
                );
                if sel {
                    ui.painter().rect_stroke(
                        r,
                        CornerRadius::same(6),
                        Stroke::new(1.8_f32, Color32::WHITE),
                        egui::StrokeKind::Inside,
                    );
                }
            }
            if resp.on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
                *target = rgb;
                changed = true;
            }
        }
    });
    changed
}

fn draw_theme_chips(
    ui: &mut egui::Ui,
    title: &str,
    selected: &mut i32,
    themes: &[(&str, &str)],
    palette: UiPalette,
    lang: UiLang,
) -> bool {
    let mut changed = false;
    ui.label(RichText::new(title).size(10.5).color(palette.muted));
    ui.add_space(5.0);
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing = Vec2::new(6.0, 6.0);
        for (idx, &(ru, en)) in themes.iter().enumerate() {
            let sel = *selected == idx as i32;
            if filter_chip(ui, sel, lang.t(ru, en)).clicked() && !sel {
                *selected = idx as i32;
                changed = true;
            }
        }
    });
    changed
}

fn handle_ot_hero_actions(
    s: &mut SharedRuntime,
    hero: crate::ui_kit::OtHeroActions,
    changed: &mut bool,
    open_hud_editor: &mut bool,
) {
    if hero.scale_changed {
        *changed = true;
    }
    if hero.toggle_lock {
        if s.layout_studio_mode {
            s.layout_studio_mode = false;
            s.cfg.edit_mode = false;
        } else {
            s.cfg.edit_mode = !s.cfg.edit_mode;
        }
        s.overlays_dirty = true;
        *changed = true;
    }
    if hero.open_position {
        *open_hud_editor = true;
    }
}

impl DbdSuiteApp {
    // ── 1. Win/Loss Counter ──
    pub(in crate::ui) fn ui_ot_win_loss(&mut self, ui: &mut egui::Ui) {
        let palette = ui_palette(ui);
        let lang = current_lang(ui.ctx());
        let mut changed = false;
        let mut open_hud_editor = false;

        {
            let mut s = self.shared.write_or_recover();
            let locked = !s.any_edit_mode();
            let hero = overlay_tools_hero_card(
                ui,
                lang.t("СЧЁТЧИК WIN / LOSS", "WIN / LOSS COUNTER"),
                None,
                Some((&mut s.cfg.ot_suite.win_loss.pos.scale, 50..=200)),
                locked,
                None,
                lang,
            );
            handle_ot_hero_actions(&mut s, hero, &mut changed, &mut open_hud_editor);
            ui.add_space(12.0);

            let key = (
                s.cfg.ot_suite.win_loss.style,
                s.cfg.ot_suite.win_loss.title.clone(),
                s.cfg.ot_suite.win_loss.wins,
                s.cfg.ot_suite.win_loss.losses,
                s.cfg.ot_suite.win_loss.show_winrate,
                s.cfg.accent_index,
                s.cfg.use_square_font,
            );
            super::overlay_preview::draw_custom_pixmap_preview(
                ui,
                palette,
                lang,
                "ot_winloss_preview",
                104.0,
                None,
                key,
                || {
                    let mut pcfg = s.cfg.clone();
                    pcfg.ot_suite.win_loss.pos.scale = 100;
                    render_win_loss_overlay(&pcfg)
                },
            );
            ui.add_space(12.0);

            settings_group(ui, |ui| {
                changed |= setting_toggle_row(
                    ui,
                    lang.t("Показать оверлей Win/Loss", "Enable Win/Loss Overlay"),
                    None,
                    None,
                    &mut s.cfg.ot_suite.win_loss.pos.enabled,
                );
                row_divider(ui);
                changed |= draw_theme_chips(
                    ui,
                    lang.t("СТИЛЬ (4 ВАРИАНТА)", "STYLE (4 PRESETS)"),
                    &mut s.cfg.ot_suite.win_loss.style,
                    OT_WINLOSS_STYLES,
                    palette,
                    lang,
                );
                row_divider(ui);
                setting_row(ui, lang.t("Заголовок", "Title"), None, None, |ui| {
                    changed |= ui
                        .add(
                            egui::TextEdit::singleline(&mut s.cfg.ot_suite.win_loss.title)
                                .desired_width(196.0),
                        )
                        .changed();
                });
                row_divider(ui);
                changed |= setting_toggle_row(
                    ui,
                    lang.t("Показывать процент побед (WR %)", "Show Winrate (%)"),
                    None,
                    None,
                    &mut s.cfg.ot_suite.win_loss.show_winrate,
                );
                row_divider(ui);
                setting_row(ui, lang.t("Счёт сессии", "Session Score"), None, None, |ui| {
                    ui.spacing_mut().item_spacing.x = 6.0;
                    if ot_outlined_button(ui, lang.t("Сброс", "Reset"), Vec2::new(0.0, 28.0)).clicked() {
                        s.cfg.ot_suite.win_loss.wins = 0;
                        s.cfg.ot_suite.win_loss.losses = 0;
                        changed = true;
                    }
                    if danger_button(ui, lang.t("+1 Поражение", "+1 Loss"), Vec2::new(0.0, 28.0)).clicked() {
                        s.cfg.ot_suite.win_loss.losses = (s.cfg.ot_suite.win_loss.losses + 1).min(9999);
                        changed = true;
                    }
                    if primary_button(ui, lang.t("+1 Победа", "+1 Win"), Vec2::new(0.0, 28.0)).clicked() {
                        s.cfg.ot_suite.win_loss.wins = (s.cfg.ot_suite.win_loss.wins + 1).min(9999);
                        changed = true;
                    }
                });
                row_divider(ui);
                setting_row(ui, lang.t("Точные значения", "Direct Values"), None, None, |ui| {
                    changed |= ui
                        .add_sized([78.0, 24.0], egui::DragValue::new(&mut s.cfg.ot_suite.win_loss.losses).range(0..=9999).prefix("L "))
                        .changed();
                    changed |= ui
                        .add_sized([78.0, 24.0], egui::DragValue::new(&mut s.cfg.ot_suite.win_loss.wins).range(0..=9999).prefix("W "))
                        .changed();
                });
            });
            if changed {
                s.overlays_dirty = true;
            }
        }
        if open_hud_editor {
            self.toggle_hud_editor(ui.ctx());
        }
        if changed {
            self.mark_dirty();
        }
    }

    // ── 2. Scoreboard ──
    pub(in crate::ui) fn ui_ot_scoreboard(&mut self, ui: &mut egui::Ui) {
        let palette = ui_palette(ui);
        let lang = current_lang(ui.ctx());
        let mut changed = false;
        let mut open_hud_editor = false;

        {
            let mut s = self.shared.write_or_recover();
            let locked = !s.any_edit_mode();
            let hero = overlay_tools_hero_card(
                ui,
                lang.t("ТАБЛО МАТЧА", "SCOREBOARD OVERLAY"),
                None,
                Some((&mut s.cfg.ot_suite.scoreboard.pos.scale, 50..=200)),
                locked,
                None,
                lang,
            );
            handle_ot_hero_actions(&mut s, hero, &mut changed, &mut open_hud_editor);
            ui.add_space(12.0);

            let sb = &s.cfg.ot_suite.scoreboard;
            let key = (
                sb.style,
                sb.header.clone(),
                sb.win_condition.clone(),
                sb.player1.clone(),
                sb.player2.clone(),
                sb.score1,
                sb.score2,
                s.cfg.use_square_font,
            );
            super::overlay_preview::draw_custom_pixmap_preview(
                ui,
                palette,
                lang,
                "ot_scoreboard_preview",
                104.0,
                None,
                key,
                || {
                    let mut pcfg = s.cfg.clone();
                    pcfg.ot_suite.scoreboard.pos.scale = 100;
                    render_scoreboard_overlay(&pcfg)
                },
            );
            ui.add_space(12.0);

            settings_group(ui, |ui| {
                changed |= setting_toggle_row(
                    ui,
                    lang.t("Показать табло матча", "Enable Scoreboard Overlay"),
                    None,
                    None,
                    &mut s.cfg.ot_suite.scoreboard.pos.enabled,
                );
                row_divider(ui);
                changed |= draw_theme_chips(
                    ui,
                    lang.t("СТИЛЬ ТАБЛО (3 ВАРИАНТА)", "SCOREBOARD STYLE (3 PRESETS)"),
                    &mut s.cfg.ot_suite.scoreboard.style,
                    OT_SCOREBOARD_STYLES,
                    palette,
                    lang,
                );
                row_divider(ui);
                setting_row(ui, lang.t("Лига и формат", "Header & Format"), None, None, |ui| {
                    changed |= ui
                        .add(egui::TextEdit::singleline(&mut s.cfg.ot_suite.scoreboard.win_condition).hint_text("BO5").desired_width(72.0))
                        .changed();
                    changed |= ui
                        .add(egui::TextEdit::singleline(&mut s.cfg.ot_suite.scoreboard.header).hint_text("DBDRANKED").desired_width(156.0))
                        .changed();
                });
                row_divider(ui);
                setting_row(ui, lang.t("Игрок 1", "Player 1"), None, None, |ui| {
                    if stepper_button(ui, "+1", true).clicked() {
                        s.cfg.ot_suite.scoreboard.score1 = (s.cfg.ot_suite.scoreboard.score1 + 1).min(99);
                        changed = true;
                    }
                    ui.label(text_semibold(s.cfg.ot_suite.scoreboard.score1.to_string(), 15.0, Color32::WHITE));
                    if stepper_button(ui, "-1", false).clicked() {
                        s.cfg.ot_suite.scoreboard.score1 = (s.cfg.ot_suite.scoreboard.score1 - 1).max(0);
                        changed = true;
                    }
                    changed |= ui
                        .add(egui::TextEdit::singleline(&mut s.cfg.ot_suite.scoreboard.player1).desired_width(150.0))
                        .changed();
                });
                row_divider(ui);
                setting_row(ui, lang.t("Игрок 2", "Player 2"), None, None, |ui| {
                    if stepper_button(ui, "+1", true).clicked() {
                        s.cfg.ot_suite.scoreboard.score2 = (s.cfg.ot_suite.scoreboard.score2 + 1).min(99);
                        changed = true;
                    }
                    ui.label(text_semibold(s.cfg.ot_suite.scoreboard.score2.to_string(), 15.0, Color32::WHITE));
                    if stepper_button(ui, "-1", false).clicked() {
                        s.cfg.ot_suite.scoreboard.score2 = (s.cfg.ot_suite.scoreboard.score2 - 1).max(0);
                        changed = true;
                    }
                    changed |= ui
                        .add(egui::TextEdit::singleline(&mut s.cfg.ot_suite.scoreboard.player2).desired_width(150.0))
                        .changed();
                });
                row_divider(ui);
                ui.horizontal(|ui| {
                    if ot_outlined_button(ui, lang.t("⇄ Поменять стороны", "⇄ Swap Sides"), Vec2::new(0.0, 28.0)).clicked() {
                        let sb = &mut s.cfg.ot_suite.scoreboard;
                        std::mem::swap(&mut sb.player1, &mut sb.player2);
                        std::mem::swap(&mut sb.score1, &mut sb.score2);
                        changed = true;
                    }
                    if ot_outlined_button(ui, lang.t("Сбросить счёт", "Reset Scores"), Vec2::new(0.0, 28.0)).clicked() {
                        s.cfg.ot_suite.scoreboard.score1 = 0;
                        s.cfg.ot_suite.scoreboard.score2 = 0;
                        changed = true;
                    }
                });
            });
            if changed {
                s.overlays_dirty = true;
            }
        }
        if open_hud_editor {
            self.toggle_hud_editor(ui.ctx());
        }
        if changed {
            self.mark_dirty();
        }
    }

    // ── 3. Scrims (5 themes) ──
    pub(in crate::ui) fn ui_ot_scrims(&mut self, ui: &mut egui::Ui) {
        let palette = ui_palette(ui);
        let lang = current_lang(ui.ctx());
        let mut changed = false;
        let mut open_hud_editor = false;

        {
            let mut s = self.shared.write_or_recover();
            let locked = !s.any_edit_mode();
            let hero = overlay_tools_hero_card(
                ui,
                lang.t("СКРИМЫ (SCRIMS)", "SCRIMS OVERLAY"),
                None,
                Some((&mut s.cfg.ot_suite.scrims.pos.scale, 50..=200)),
                locked,
                None,
                lang,
            );
            handle_ot_hero_actions(&mut s, hero, &mut changed, &mut open_hud_editor);
            ui.add_space(12.0);

            let root = self.root.clone();
            let sc = &s.cfg.ot_suite.scrims;
            let key = (
                sc.theme,
                sc.side_survivor,
                sc.character.clone(),
                sc.opponent.clone(),
                sc.show_ruleset,
                sc.ruleset.clone(),
                s.cfg.accent_index,
                lang,
            );
            super::overlay_preview::draw_custom_pixmap_preview(
                ui,
                palette,
                lang,
                "ot_scrims_preview",
                132.0,
                None,
                key,
                || {
                    let mut pcfg = s.cfg.clone();
                    pcfg.ot_suite.scrims.pos.scale = 100;
                    render_scrims_overlay(&root, &pcfg)
                },
            );
            ui.add_space(12.0);

            settings_group(ui, |ui| {
                changed |= setting_toggle_row(
                    ui,
                    lang.t("Показать оверлей скримов", "Enable Scrims Overlay"),
                    None,
                    None,
                    &mut s.cfg.ot_suite.scrims.pos.enabled,
                );
                row_divider(ui);
                changed |= draw_theme_chips(
                    ui,
                    lang.t("ТЕМА СКРИМОВ (5 СТИЛЕЙ)", "SCRIMS THEME (5 STYLES)"),
                    &mut s.cfg.ot_suite.scrims.theme,
                    OT_SCRIM_THEMES,
                    palette,
                    lang,
                );
                row_divider(ui);
                setting_row(ui, lang.t("Сторона", "Side"), None, None, |ui| {
                    if segmented(
                        ui,
                        &mut s.cfg.ot_suite.scrims.side_survivor,
                        &[
                            (lang.t("Киллер", "Killer"), false),
                            (lang.t("Выживший", "Survivor"), true),
                        ],
                    ) {
                        let next_default = if s.cfg.ot_suite.scrims.side_survivor {
                            all_survivor_roster().first().copied().unwrap_or("Surv: Meg Thomas (Мэг)")
                        } else {
                            all_killer_roster().first().copied().unwrap_or("The Blight (Мор)")
                        };
                        s.cfg.ot_suite.scrims.character = next_default.to_owned();
                        changed = true;
                    }
                });
                row_divider(ui);
                setting_row(ui, lang.t("Персонаж", "Character"), None, None, |ui| {
                    let disp = crate::i18n::format_character_name(&s.cfg.ot_suite.scrims.character, lang);
                    let list = if s.cfg.ot_suite.scrims.side_survivor {
                        all_survivor_roster()
                    } else {
                        all_killer_roster()
                    };
                    egui::ComboBox::from_id_salt("ot_scrims_char_combo")
                        .selected_text(disp.strip_prefix("Surv: ").unwrap_or(disp))
                        .width(220.0)
                        .height(300.0)
                        .show_ui(ui, |ui| {
                            for &ch in &list {
                                let d = crate::i18n::format_character_name(ch, lang);
                                let clean = d.strip_prefix("Surv: ").unwrap_or(d);
                                if list_item_row(ui, s.cfg.ot_suite.scrims.character == ch, clean, None).clicked() {
                                    s.cfg.ot_suite.scrims.character = ch.to_owned();
                                    changed = true;
                                    ui.close_menu();
                                }
                            }
                        });
                });
                row_divider(ui);
                setting_row(ui, lang.t("Оппонент / Команда", "Opponent / Team"), None, None, |ui| {
                    changed |= ui
                        .add(egui::TextEdit::singleline(&mut s.cfg.ot_suite.scrims.opponent).desired_width(210.0))
                        .changed();
                });
                row_divider(ui);
                changed |= setting_toggle_row(
                    ui,
                    lang.t("Показать регламент (Ruleset)", "Show Ruleset Badge"),
                    None,
                    None,
                    &mut s.cfg.ot_suite.scrims.show_ruleset,
                );
                if s.cfg.ot_suite.scrims.show_ruleset {
                    row_divider(ui);
                    setting_row(ui, lang.t("Регламент", "Ruleset"), None, None, |ui| {
                        changed |= ui
                            .add(egui::TextEdit::singleline(&mut s.cfg.ot_suite.scrims.ruleset).desired_width(196.0))
                            .changed();
                    });
                }
            });
            if changed {
                s.overlays_dirty = true;
            }
        }
        if open_hud_editor {
            self.toggle_hud_editor(ui.ctx());
        }
        if changed {
            self.mark_dirty();
        }
    }

    // ── 4. Tournament (7 themes, Bo1-Bo9 + bracket) ──
    pub(in crate::ui) fn ui_ot_tournament(&mut self, ui: &mut egui::Ui) {
        let palette = ui_palette(ui);
        let lang = current_lang(ui.ctx());
        let mut changed = false;
        let mut open_hud_editor = false;

        {
            let mut s = self.shared.write_or_recover();
            let locked = !s.any_edit_mode();
            let hero = overlay_tools_hero_card(
                ui,
                lang.t("ТУРНИРНЫЙ ОВЕРЛЕЙ", "TOURNAMENT OVERLAY"),
                None,
                Some((&mut s.cfg.ot_suite.tournament.pos.scale, 50..=200)),
                locked,
                None,
                lang,
            );
            handle_ot_hero_actions(&mut s, hero, &mut changed, &mut open_hud_editor);
            ui.add_space(12.0);

            let root = self.root.clone();
            let tm_sig = {
                use std::hash::{Hash, Hasher};
                let tm = &s.cfg.ot_suite.tournament;
                let mut h = std::collections::hash_map::DefaultHasher::new();
                (tm.theme, tm.best_of, tm.current_set, &tm.title, &tm.team_a, &tm.team_b, tm.team_a_color, tm.team_b_color).hash(&mut h);
                (tm.score_a, tm.score_b, tm.killer_side_team_b, &tm.killer_character, &tm.rounds, lang, s.cfg.use_square_font).hash(&mut h);
                h.finish()
            };
            let stage_h = if s.cfg.ot_suite.tournament.theme == 2 { 196.0 } else { 126.0 };
            super::overlay_preview::draw_custom_pixmap_preview(
                ui,
                palette,
                lang,
                "ot_tournament_preview",
                stage_h,
                None,
                tm_sig,
                || {
                    let mut pcfg = s.cfg.clone();
                    pcfg.ot_suite.tournament.pos.scale = 100;
                    render_tournament_overlay(&root, &pcfg)
                },
            );
            ui.add_space(12.0);

            settings_group(ui, |ui| {
                changed |= setting_toggle_row(
                    ui,
                    lang.t("Показать турнирный оверлей", "Enable Tournament Overlay"),
                    None,
                    None,
                    &mut s.cfg.ot_suite.tournament.pos.enabled,
                );
                row_divider(ui);
                changed |= draw_theme_chips(
                    ui,
                    lang.t("ТЕМА ТУРНИРА (7 СТИЛЕЙ + BRACKET)", "TOURNAMENT THEME (7 STYLES + BRACKET)"),
                    &mut s.cfg.ot_suite.tournament.theme,
                    OT_TOURNAMENT_THEMES,
                    palette,
                    lang,
                );
                row_divider(ui);
                setting_row(ui, lang.t("Серия (Best Of)", "Series (Bo1–Bo9)"), None, None, |ui| {
                    if compact_segmented(
                        ui,
                        &mut s.cfg.ot_suite.tournament.best_of,
                        &[("Bo1", 1), ("Bo3", 3), ("Bo5", 5), ("Bo7", 7), ("Bo9", 9)],
                    ) {
                        let bo = s.cfg.ot_suite.tournament.best_of;
                        s.cfg.ot_suite.tournament.current_set = s.cfg.ot_suite.tournament.current_set.clamp(1, bo);
                        changed = true;
                    }
                });
                row_divider(ui);
                setting_row(ui, lang.t("Название и текущий сет", "Title & Current Set"), None, None, |ui| {
                    let bo = s.cfg.ot_suite.tournament.best_of;
                    changed |= ui
                        .add_sized([74.0, 24.0], egui::DragValue::new(&mut s.cfg.ot_suite.tournament.current_set).range(1..=bo).prefix("Set "))
                        .changed();
                    changed |= ui
                        .add(egui::TextEdit::singleline(&mut s.cfg.ot_suite.tournament.title).desired_width(176.0))
                        .changed();
                });
                row_divider(ui);
                setting_row(ui, lang.t("Команда A", "Team A"), None, None, |ui| {
                    if stepper_button(ui, "+1", true).clicked() {
                        s.cfg.ot_suite.tournament.score_a = (s.cfg.ot_suite.tournament.score_a + 1).min(9);
                        changed = true;
                    }
                    ui.label(text_semibold(s.cfg.ot_suite.tournament.score_a.to_string(), 14.5, Color32::WHITE));
                    if stepper_button(ui, "-1", false).clicked() {
                        s.cfg.ot_suite.tournament.score_a = (s.cfg.ot_suite.tournament.score_a - 1).max(0);
                        changed = true;
                    }
                    changed |= ui
                        .add(egui::TextEdit::singleline(&mut s.cfg.ot_suite.tournament.team_a).desired_width(140.0))
                        .changed();
                });
                ui.horizontal(|ui| {
                    ui.label(RichText::new(lang.t("Цвет команды A", "Team A Color")).size(11.2).color(palette.muted));
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        changed |= rgb_swatch_row(ui, &mut s.cfg.ot_suite.tournament.team_a_color);
                    });
                });
                row_divider(ui);
                setting_row(ui, lang.t("Команда B", "Team B"), None, None, |ui| {
                    if stepper_button(ui, "+1", true).clicked() {
                        s.cfg.ot_suite.tournament.score_b = (s.cfg.ot_suite.tournament.score_b + 1).min(9);
                        changed = true;
                    }
                    ui.label(text_semibold(s.cfg.ot_suite.tournament.score_b.to_string(), 14.5, Color32::WHITE));
                    if stepper_button(ui, "-1", false).clicked() {
                        s.cfg.ot_suite.tournament.score_b = (s.cfg.ot_suite.tournament.score_b - 1).max(0);
                        changed = true;
                    }
                    changed |= ui
                        .add(egui::TextEdit::singleline(&mut s.cfg.ot_suite.tournament.team_b).desired_width(140.0))
                        .changed();
                });
                ui.horizontal(|ui| {
                    ui.label(RichText::new(lang.t("Цвет команды B", "Team B Color")).size(11.2).color(palette.muted));
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        changed |= rgb_swatch_row(ui, &mut s.cfg.ot_suite.tournament.team_b_color);
                    });
                });
                row_divider(ui);
                setting_row(ui, lang.t("Сторона киллера", "Killer Side & Portrait"), None, None, |ui| {
                    changed |= segmented(
                        ui,
                        &mut s.cfg.ot_suite.tournament.killer_side_team_b,
                        &[("Team A", false), ("Team B", true)],
                    );
                    let disp = crate::i18n::format_character_name(&s.cfg.ot_suite.tournament.killer_character, lang);
                    egui::ComboBox::from_id_salt("ot_tourn_killer_combo")
                        .selected_text(disp)
                        .width(176.0)
                        .height(280.0)
                        .show_ui(ui, |ui| {
                            for &k in &all_killer_roster() {
                                let d = crate::i18n::format_character_name(k, lang);
                                if list_item_row(ui, s.cfg.ot_suite.tournament.killer_character == k, d, None).clicked() {
                                    s.cfg.ot_suite.tournament.killer_character = k.to_owned();
                                    changed = true;
                                    ui.close_menu();
                                }
                            }
                        });
                });
            });

            // Bracket / Match Sets Editor
            ui.add_space(12.0);
            section_label(ui, lang.t("СЕТЫ / РАУНДЫ ТУРНИРА", "TOURNAMENT SETS / BRACKET ROUNDS"));
            settings_group(ui, |ui| {
                let mut remove_idx: Option<usize> = None;
                let can_del = s.cfg.ot_suite.tournament.rounds.len() > 1;
                let killers = all_killer_roster();
                for (idx, r) in s.cfg.ot_suite.tournament.rounds.iter_mut().enumerate() {
                    if idx > 0 {
                        row_divider(ui);
                    }
                    ui.horizontal_wrapped(|ui| {
                        ui.spacing_mut().item_spacing = Vec2::new(6.0, 4.0);
                        ui.label(text_semibold(format!("S{}", idx + 1), 11.5, palette.secondary));
                        let k_disp = crate::i18n::format_character_name(&r.killer, lang);
                        egui::ComboBox::from_id_salt(("ot_tourn_round_killer", idx))
                            .selected_text(k_disp)
                            .width(136.0)
                            .height(260.0)
                            .show_ui(ui, |ui| {
                                for &k in &killers {
                                    let d = crate::i18n::format_character_name(k, lang);
                                    if list_item_row(ui, r.killer == k, d, None).clicked() {
                                        r.killer = k.to_owned();
                                        changed = true;
                                        ui.close_menu();
                                    }
                                }
                            });
                        changed |= ui
                            .add(egui::TextEdit::singleline(&mut r.player).hint_text(lang.t("Игрок", "Player")).desired_width(92.0))
                            .changed();
                        changed |= ui
                            .add(egui::TextEdit::singleline(&mut r.map).hint_text(lang.t("Карта", "Map")).desired_width(126.0))
                            .changed();
                        changed |= ui
                            .add(egui::TextEdit::singleline(&mut r.result).hint_text("4K / 2G").desired_width(76.0))
                            .changed();
                        if can_del && danger_button(ui, "×", Vec2::new(26.0, 24.0)).clicked() {
                            remove_idx = Some(idx);
                        }
                    });
                }
                if let Some(i) = remove_idx {
                    s.cfg.ot_suite.tournament.rounds.remove(i);
                    changed = true;
                }
                if s.cfg.ot_suite.tournament.rounds.len() < 9 {
                    row_divider(ui);
                    if ot_outlined_button(ui, lang.t("+ Добавить сет", "+ Add Set"), Vec2::new(0.0, 26.0)).clicked() {
                        s.cfg.ot_suite.tournament.rounds.push(TournamentRoundEntry::default());
                        changed = true;
                    }
                }
            });
            if changed {
                s.overlays_dirty = true;
            }
        }
        if open_hud_editor {
            self.toggle_hud_editor(ui.ctx());
        }
        if changed {
            self.mark_dirty();
        }
    }

    // ── 5. Broadcast Match (7 themes) ──
    pub(in crate::ui) fn ui_ot_broadcast(&mut self, ui: &mut egui::Ui) {
        let palette = ui_palette(ui);
        let lang = current_lang(ui.ctx());
        let mut changed = false;
        let mut open_hud_editor = false;

        {
            let mut s = self.shared.write_or_recover();
            let locked = !s.any_edit_mode();
            let hero = overlay_tools_hero_card(
                ui,
                lang.t("ТРАНСЛЯЦИЯ МАТЧА", "BROADCAST MATCH"),
                None,
                Some((&mut s.cfg.ot_suite.broadcast.pos.scale, 50..=200)),
                locked,
                None,
                lang,
            );
            handle_ot_hero_actions(&mut s, hero, &mut changed, &mut open_hud_editor);
            ui.add_space(12.0);

            let bm_sig = {
                use std::hash::{Hash, Hasher};
                let bm = &s.cfg.ot_suite.broadcast;
                let mut h = std::collections::hash_map::DefaultHasher::new();
                (bm.theme, bm.best_of, bm.current_set, &bm.stage_label, &bm.prev_result, &bm.team_a, &bm.team_b).hash(&mut h);
                (bm.team_a_color, bm.team_b_color, bm.team_a_emblem, bm.team_b_emblem, bm.score_a, bm.score_b).hash(&mut h);
                (bm.first_hooks_a, bm.total_hooks_a, bm.gens_a, bm.first_hooks_b, bm.total_hooks_b, bm.gens_b, s.cfg.use_square_font).hash(&mut h);
                h.finish()
            };
            super::overlay_preview::draw_custom_pixmap_preview(
                ui,
                palette,
                lang,
                "ot_broadcast_preview",
                128.0,
                None,
                bm_sig,
                || {
                    let mut pcfg = s.cfg.clone();
                    pcfg.ot_suite.broadcast.pos.scale = 100;
                    render_broadcast_overlay(&pcfg)
                },
            );
            ui.add_space(12.0);

            settings_group(ui, |ui| {
                changed |= setting_toggle_row(
                    ui,
                    lang.t("Показать оверлей трансляции", "Enable Broadcast Overlay"),
                    None,
                    None,
                    &mut s.cfg.ot_suite.broadcast.pos.enabled,
                );
                row_divider(ui);
                changed |= draw_theme_chips(
                    ui,
                    lang.t("ТЕМА ТРАНСЛЯЦИИ (7 СТИЛЕЙ)", "BROADCAST THEME (7 STYLES)"),
                    &mut s.cfg.ot_suite.broadcast.theme,
                    OT_BROADCAST_THEMES,
                    palette,
                    lang,
                );
                row_divider(ui);
                setting_row(ui, lang.t("Формат и стадия", "Series & Stage"), None, None, |ui| {
                    changed |= ui
                        .add(egui::TextEdit::singleline(&mut s.cfg.ot_suite.broadcast.stage_label).desired_width(120.0))
                        .changed();
                    if compact_segmented(
                        ui,
                        &mut s.cfg.ot_suite.broadcast.best_of,
                        &[("Bo1", 1), ("Bo3", 3), ("Bo5", 5), ("Bo7", 7), ("Bo9", 9)],
                    ) {
                        let bo = s.cfg.ot_suite.broadcast.best_of;
                        s.cfg.ot_suite.broadcast.current_set = s.cfg.ot_suite.broadcast.current_set.clamp(1, bo);
                        changed = true;
                    }
                });
                row_divider(ui);
                setting_row(ui, lang.t("Сет и прошлый итог", "Set & Prev Result"), None, None, |ui| {
                    changed |= ui
                        .add(egui::TextEdit::singleline(&mut s.cfg.ot_suite.broadcast.prev_result).desired_width(156.0))
                        .changed();
                    let bo = s.cfg.ot_suite.broadcast.best_of;
                    changed |= ui
                        .add_sized([72.0, 24.0], egui::DragValue::new(&mut s.cfg.ot_suite.broadcast.current_set).range(1..=bo).prefix("Set "))
                        .changed();
                });
                row_divider(ui);
                let emblems = [("Ring", 0), ("Shield", 1), ("Diamond", 2), ("Crown", 3)];
                setting_row(ui, lang.t("Команда A (счёт, эмблема, статы)", "Team A (Score, Emblem, Stats)"), None, None, |ui| {
                    if stepper_button(ui, "+1", true).clicked() {
                        s.cfg.ot_suite.broadcast.score_a = (s.cfg.ot_suite.broadcast.score_a + 1).min(9);
                        changed = true;
                    }
                    ui.label(text_semibold(s.cfg.ot_suite.broadcast.score_a.to_string(), 14.5, Color32::WHITE));
                    if stepper_button(ui, "-1", false).clicked() {
                        s.cfg.ot_suite.broadcast.score_a = (s.cfg.ot_suite.broadcast.score_a - 1).max(0);
                        changed = true;
                    }
                    changed |= ui
                        .add(egui::TextEdit::singleline(&mut s.cfg.ot_suite.broadcast.team_a).desired_width(114.0))
                        .changed();
                });
                ui.horizontal_wrapped(|ui| {
                    changed |= compact_segmented(ui, &mut s.cfg.ot_suite.broadcast.team_a_emblem, &emblems);
                    changed |= rgb_swatch_row(ui, &mut s.cfg.ot_suite.broadcast.team_a_color);
                    changed |= ui.add_sized([62.0, 22.0], egui::DragValue::new(&mut s.cfg.ot_suite.broadcast.first_hooks_a).range(0..=4).prefix("1H ")).changed();
                    changed |= ui.add_sized([62.0, 22.0], egui::DragValue::new(&mut s.cfg.ot_suite.broadcast.total_hooks_a).range(0..=12).prefix("H ")).changed();
                    changed |= ui.add_sized([62.0, 22.0], egui::DragValue::new(&mut s.cfg.ot_suite.broadcast.gens_a).range(0..=5).prefix("G ")).changed();
                });
                row_divider(ui);
                setting_row(ui, lang.t("Команда B (счёт, эмблема, статы)", "Team B (Score, Emblem, Stats)"), None, None, |ui| {
                    if stepper_button(ui, "+1", true).clicked() {
                        s.cfg.ot_suite.broadcast.score_b = (s.cfg.ot_suite.broadcast.score_b + 1).min(9);
                        changed = true;
                    }
                    ui.label(text_semibold(s.cfg.ot_suite.broadcast.score_b.to_string(), 14.5, Color32::WHITE));
                    if stepper_button(ui, "-1", false).clicked() {
                        s.cfg.ot_suite.broadcast.score_b = (s.cfg.ot_suite.broadcast.score_b - 1).max(0);
                        changed = true;
                    }
                    changed |= ui
                        .add(egui::TextEdit::singleline(&mut s.cfg.ot_suite.broadcast.team_b).desired_width(114.0))
                        .changed();
                });
                ui.horizontal_wrapped(|ui| {
                    changed |= compact_segmented(ui, &mut s.cfg.ot_suite.broadcast.team_b_emblem, &emblems);
                    changed |= rgb_swatch_row(ui, &mut s.cfg.ot_suite.broadcast.team_b_color);
                    changed |= ui.add_sized([62.0, 22.0], egui::DragValue::new(&mut s.cfg.ot_suite.broadcast.first_hooks_b).range(0..=4).prefix("1H ")).changed();
                    changed |= ui.add_sized([62.0, 22.0], egui::DragValue::new(&mut s.cfg.ot_suite.broadcast.total_hooks_b).range(0..=12).prefix("H ")).changed();
                    changed |= ui.add_sized([62.0, 22.0], egui::DragValue::new(&mut s.cfg.ot_suite.broadcast.gens_b).range(0..=5).prefix("G ")).changed();
                });
            });
            if changed {
                s.overlays_dirty = true;
            }
        }
        if open_hud_editor {
            self.toggle_hud_editor(ui.ctx());
        }
        if changed {
            self.mark_dirty();
        }
    }

    // ── 6. Event Countdown (3 themes) ──
    pub(in crate::ui) fn ui_ot_countdown(&mut self, ui: &mut egui::Ui) {
        let palette = ui_palette(ui);
        let lang = current_lang(ui.ctx());
        let now_u = now_unix_sec();
        let mut changed = false;
        let mut open_hud_editor = false;

        {
            let mut s = self.shared.write_or_recover();
            let locked = !s.any_edit_mode();
            let hero = overlay_tools_hero_card(
                ui,
                lang.t("ОБРАТНЫЙ ОТСЧЁТ", "EVENT COUNTDOWN"),
                None,
                Some((&mut s.cfg.ot_suite.countdown.pos.scale, 50..=200)),
                locked,
                None,
                lang,
            );
            handle_ot_hero_actions(&mut s, hero, &mut changed, &mut open_hud_editor);
            ui.add_space(12.0);

            let cd = &s.cfg.ot_suite.countdown;
            let rem_now = cd.remaining_sec(now_u);
            if rem_now > 0 {
                ui.ctx().request_repaint_after(Duration::from_secs(1));
            }
            let key = (
                cd.theme,
                cd.tag.clone(),
                cd.title.clone(),
                cd.subtitle.clone(),
                cd.live_message.clone(),
                cd.accent_rgb,
                rem_now,
                cd.total_span_sec,
                s.cfg.use_square_font,
            );
            super::overlay_preview::draw_custom_pixmap_preview(
                ui,
                palette,
                lang,
                "ot_countdown_preview",
                142.0,
                None,
                key,
                || {
                    let mut pcfg = s.cfg.clone();
                    pcfg.ot_suite.countdown.pos.scale = 100;
                    render_countdown_overlay(&pcfg, now_u)
                },
            );
            ui.add_space(12.0);

            settings_group(ui, |ui| {
                changed |= setting_toggle_row(
                    ui,
                    lang.t("Показать оверлей отсчёта", "Enable Event Countdown Overlay"),
                    None,
                    None,
                    &mut s.cfg.ot_suite.countdown.pos.enabled,
                );
                row_divider(ui);
                changed |= draw_theme_chips(
                    ui,
                    lang.t("ТЕМА ОТСЧЁТА (3 СТИЛЯ)", "COUNTDOWN THEME (3 STYLES)"),
                    &mut s.cfg.ot_suite.countdown.theme,
                    OT_COUNTDOWN_THEMES,
                    palette,
                    lang,
                );
                row_divider(ui);
                ui.label(text_medium(
                    lang.t("Быстрая установка времени", "Quick Duration Presets"),
                    12.2,
                    palette.secondary,
                ));
                ui.add_space(4.0);
                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing = Vec2::new(6.0, 6.0);
                    for &(lbl, secs) in &[
                        ("LIVE", 0_i64),
                        ("+5m", 300),
                        ("+15m", 900),
                        ("+1h", 3600),
                        ("+3h", 10_800),
                        ("+24h", 86_400),
                    ] {
                        if ot_outlined_button(ui, lbl, Vec2::new(0.0, 26.0)).clicked() {
                            s.cfg.ot_suite.countdown.set_duration_from_now(secs);
                            changed = true;
                        }
                    }
                });
                row_divider(ui);
                setting_row(ui, lang.t("Тег и акцент", "Tag & Accent"), None, None, |ui| {
                    changed |= rgb_swatch_row(ui, &mut s.cfg.ot_suite.countdown.accent_rgb);
                    changed |= ui
                        .add(egui::TextEdit::singleline(&mut s.cfg.ot_suite.countdown.tag).desired_width(92.0))
                        .changed();
                });
                row_divider(ui);
                setting_row(ui, lang.t("Заголовок", "Title"), None, None, |ui| {
                    changed |= ui
                        .add(egui::TextEdit::singleline(&mut s.cfg.ot_suite.countdown.title).desired_width(240.0))
                        .changed();
                });
                row_divider(ui);
                setting_row(ui, lang.t("Подзаголовок", "Subtitle"), None, None, |ui| {
                    changed |= ui
                        .add(egui::TextEdit::singleline(&mut s.cfg.ot_suite.countdown.subtitle).desired_width(240.0))
                        .changed();
                });
                row_divider(ui);
                setting_row(ui, lang.t("Текст по завершении", "Live Message"), None, None, |ui| {
                    changed |= ui
                        .add(egui::TextEdit::singleline(&mut s.cfg.ot_suite.countdown.live_message).desired_width(180.0))
                        .changed();
                });
            });
            if changed {
                s.overlays_dirty = true;
            }
        }
        if open_hud_editor {
            self.toggle_hud_editor(ui.ctx());
        }
        if changed {
            self.mark_dirty();
        }
    }

    // ── 7. DBDLeague Ladder (6 themes + 1-click opponent/rank sync to 1v1 Timer) ──
    pub(in crate::ui) fn ui_ot_ladder(&mut self, ui: &mut egui::Ui) {
        let palette = ui_palette(ui);
        let lang = current_lang(ui.ctx());
        let mut changed = false;
        let mut open_hud_editor = false;

        {
            let mut s = self.shared.write_or_recover();
            let locked = !s.any_edit_mode();
            let hero = overlay_tools_hero_card(
                ui,
                lang.t("ЛАДДЕР (DBDLEAGUE)", "DBDLEAGUE LADDER"),
                None,
                Some((&mut s.cfg.ot_suite.ladder.pos.scale, 50..=200)),
                locked,
                None,
                lang,
            );
            handle_ot_hero_actions(&mut s, hero, &mut changed, &mut open_hud_editor);
            ui.add_space(12.0);

            let key = {
                use std::hash::{Hash, Hasher};
                let ld = &s.cfg.ot_suite.ladder;
                let mut h = std::collections::hash_map::DefaultHasher::new();
                (ld.theme, &ld.player_name, ld.rank, ld.elo, ld.use_pts_label, ld.winrate_pct, ld.matches, ld.streak).hash(&mut h);
                (&ld.recent_results, ld.show_opponent, &ld.opponent_name, ld.opponent_rank, s.cfg.use_square_font).hash(&mut h);
                h.finish()
            };
            let stage_h = if matches!(s.cfg.ot_suite.ladder.theme, 3 | 4) { 96.0 } else { 142.0 };
            super::overlay_preview::draw_custom_pixmap_preview(
                ui,
                palette,
                lang,
                "ot_ladder_preview",
                stage_h,
                None,
                key,
                || {
                    let mut pcfg = s.cfg.clone();
                    pcfg.ot_suite.ladder.pos.scale = 100;
                    render_ladder_overlay(&pcfg)
                },
            );
            ui.add_space(12.0);

            settings_group(ui, |ui| {
                changed |= setting_toggle_row(
                    ui,
                    lang.t("Показать оверлей ладдера", "Enable Ladder Overlay"),
                    None,
                    None,
                    &mut s.cfg.ot_suite.ladder.pos.enabled,
                );
                row_divider(ui);
                changed |= draw_theme_chips(
                    ui,
                    lang.t("ТЕМА ЛАДДЕРА (6 СТИЛЕЙ)", "LADDER THEME (6 STYLES)"),
                    &mut s.cfg.ot_suite.ladder.theme,
                    OT_LADDER_THEMES,
                    palette,
                    lang,
                );
                row_divider(ui);
                let mut identity_changed = false;
                setting_row(ui, lang.t("Игрок, ранг и рейтинг", "Player, Rank & Rating"), None, None, |ui| {
                    changed |= segmented(
                        ui,
                        &mut s.cfg.ot_suite.ladder.use_pts_label,
                        &[("ELO", false), ("PTS", true)],
                    );
                    changed |= ui
                        .add_sized([78.0, 24.0], egui::DragValue::new(&mut s.cfg.ot_suite.ladder.elo).range(0..=99_999))
                        .changed();
                    changed |= ui
                        .add_sized([68.0, 24.0], egui::DragValue::new(&mut s.cfg.ot_suite.ladder.rank).range(0..=9999).prefix("#"))
                        .changed();
                    if ui
                        .add(egui::TextEdit::singleline(&mut s.cfg.ot_suite.ladder.player_name).desired_width(124.0))
                        .changed()
                    {
                        identity_changed = true;
                        changed = true;
                    }
                });
                row_divider(ui);
                setting_row(ui, lang.t("Статистика и форма (10 матчей)", "Stats & Recent Form (10)"), None, None, |ui| {
                    changed |= ui.add_sized([68.0, 24.0], egui::DragValue::new(&mut s.cfg.ot_suite.ladder.streak).range(0..=999).suffix("W")).changed();
                    changed |= ui.add_sized([72.0, 24.0], egui::DragValue::new(&mut s.cfg.ot_suite.ladder.matches).range(0..=99_999).suffix("M")).changed();
                    changed |= ui.add_sized([70.0, 24.0], egui::DragValue::new(&mut s.cfg.ot_suite.ladder.winrate_pct).range(0..=100).suffix("%")).changed();
                });
                row_divider(ui);
                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing = Vec2::new(8.0, 6.0);
                    if primary_button(ui, lang.t("+ Победа (в форму)", "+ Record Win"), Vec2::new(0.0, 28.0)).clicked() {
                        s.cfg.ot_suite.ladder.record_match(true);
                        changed = true;
                    }
                    if danger_button(ui, lang.t("+ Поражение", "+ Record Loss"), Vec2::new(0.0, 28.0)).clicked() {
                        s.cfg.ot_suite.ladder.record_match(false);
                        changed = true;
                    }
                    if ot_outlined_button(ui, lang.t("Очистить форму", "Clear Form"), Vec2::new(0.0, 28.0)).clicked() {
                        s.cfg.ot_suite.ladder.recent_results.clear();
                        changed = true;
                    }
                });
                row_divider(ui);
                changed |= setting_toggle_row(
                    ui,
                    lang.t("Показывать соперника", "Show Opponent"),
                    None,
                    None,
                    &mut s.cfg.ot_suite.ladder.show_opponent,
                );
                row_divider(ui);
                setting_row(ui, lang.t("Соперник и ранг", "Opponent & Rank"), None, None, |ui| {
                    if ui
                        .add_sized([72.0, 24.0], egui::DragValue::new(&mut s.cfg.ot_suite.ladder.opponent_rank).range(0..=9999).prefix("#"))
                        .changed()
                    {
                        identity_changed = true;
                        changed = true;
                    }
                    if ui
                        .add(egui::TextEdit::singleline(&mut s.cfg.ot_suite.ladder.opponent_name).desired_width(156.0))
                        .changed()
                    {
                        identity_changed = true;
                        changed = true;
                    }
                });
                row_divider(ui);
                setting_row(
                    ui,
                    lang.t("Синхронизация с 1v1 Таймером", "Sync Opponent & Rank to 1v1 Timer"),
                    Some(lang.t(
                        "В 1 клик переносит ваш ник и «Соперник (#ранг)» в имена игроков 1v1 Таймера",
                        "One-click copies your name and 'Opponent (#rank)' directly into 1v1 Timer player names",
                    )),
                    None,
                    |ui| {
                        if primary_button(
                            ui,
                            lang.t("⇄ Синхронизировать в 1v1", "⇄ Sync to 1v1 Timer"),
                            Vec2::new(0.0, 28.0),
                        )
                        .clicked()
                        {
                            s.cfg.sync_ladder_to_1v1();
                            changed = true;
                        }
                    },
                );
                row_divider(ui);
                let prev_auto = s.cfg.ot_suite.ladder.auto_sync_1v1;
                changed |= setting_toggle_row(
                    ui,
                    lang.t("Авто-синхронизация в 1v1", "Auto-Sync to 1v1 Timer"),
                    None,
                    None,
                    &mut s.cfg.ot_suite.ladder.auto_sync_1v1,
                );
                if (identity_changed || (!prev_auto && s.cfg.ot_suite.ladder.auto_sync_1v1))
                    && s.cfg.ot_suite.ladder.auto_sync_1v1
                {
                    s.cfg.sync_ladder_to_1v1();
                    changed = true;
                }
            });
            if changed {
                s.overlays_dirty = true;
            }
        }
        if open_hud_editor {
            self.toggle_hud_editor(ui.ctx());
        }
        if changed {
            self.mark_dirty();
        }
    }
}
