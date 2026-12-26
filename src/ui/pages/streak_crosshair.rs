use crate::config::StreakRole;
use crate::ui::*;

impl DbdSuiteApp {
    pub(in crate::ui) fn ui_streak_crosshair(&mut self, ui: &mut egui::Ui) {
        let palette = ui_palette(ui);
        let lang = current_lang(ui.ctx());
        page_header(
            ui,
            lang.t("Винстрик и прицел", "Winstreak & Crosshair"),
            lang.t(
                "Карточки серий побед с портретами персонажей и настраиваемый прицел по центру экрана",
                "Win streak overlay cards with character portraits and a custom centered crosshair",
            ),
        );
        let mut changed = false;
        let mut reload_portrait = false;

        {
            let mut s = self.shared.write_or_recover();
            let initial_role = s.cfg.streak_role();
            glass_section(ui, "streak");
            section_label(ui, lang.t("ВИНСТРИК", "WINSTREAK"));
            surface_card(ui, |ui| {
                changed |= setting_toggle_row(
                    ui,
                    lang.t("Показать оверлей винстрика", "Show Winstreak Overlay"),
                    None,
                    s.cfg.hotkey("s_toggle").map(str::to_owned).as_deref(),
                    &mut s.cfg.streak.enabled,
                );
                row_divider(ui);
                changed |= setting_toggle_row(
                    ui,
                    lang.t("Прижать к правому краю", "Anchor to Right Edge"),
                    Some(lang.t("Автоматически удерживает карточку у правого края при любом разрешении", "Automatically keeps the card anchored to the right edge at any resolution")),
                    None,
                    &mut s.cfg.streak_anchor_right,
                );
                row_divider(ui);
                let solo = s.cfg.streak_theme == 3;
                let is_survivor = initial_role == StreakRole::Survivor;
                if solo {
                    setting_row(ui, lang.t("Верхняя надпись", "Top Caption"), None, None, |ui| {
                        changed |= ui.add(egui::TextEdit::singleline(&mut s.cfg.streak_solo_heading)
                            .id_salt(("streak_solo_heading", is_survivor))
                            .hint_text(lang.t("Без надписи", "No caption"))
                            .desired_width(220.0)).changed();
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
                    if ui.add(egui::TextEdit::singleline(&mut title).id_salt(("streak_title", is_survivor)).hint_text(hint).desired_width(220.0)).changed() {
                        s.cfg.streak_title = if solo_survivor && title.is_empty() { "SOLO Q STREAK".into() } else { title };
                        changed = true;
                    }
                });
                row_divider(ui);
                setting_row(ui, lang.t("Роль и портрет", "Role & Portrait"), None, None, |ui| {
                    let selected_char_disp = crate::i18n::format_character_name(&s.cfg.streak_character, lang);
                    let combo = egui::ComboBox::from_id_salt("streak_char")
                        .selected_text(selected_char_disp)
                        .width(240.0)
                        .height(340.0)
                        .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside)
                        .show_ui(ui, |ui| {
                            let popup_w = 248.0;
                            ui.set_min_width(popup_w);
                            ui.set_max_width(popup_w);
                            // Pinned search bar stays visible while scrolling through 70+ characters!
                            search_input(
                                ui,
                                &mut self.streak_char_search,
                                lang.t("Поиск (Nancy, Нэнси, Вескер...)", "Search (Blight, Nancy, Wesker...)"),
                                popup_w,
                            );
                            ui.add_space(6.0);
                            let q_inner = self.streak_char_search.trim().to_lowercase();
                            let mut shown = 0usize;
                            egui::ScrollArea::vertical()
                                .id_salt("streak_char_popup_scroll")
                                .max_height(266.0)
                                .auto_shrink([false, true])
                                .scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::VisibleWhenNeeded)
                                .show(ui, |ui| {
                                    ui.set_width(ui.available_width());
                                    ui.spacing_mut().item_spacing.y = 2.0;
                                    for &ch in POPULAR_CHARACTERS {
                                        let disp = crate::i18n::format_character_name(ch, lang);
                                        if !q_inner.is_empty()
                                            && !ch.to_lowercase().contains(&q_inner)
                                            && !disp.to_lowercase().contains(&q_inner)
                                        {
                                            continue;
                                        }
                                        shown += 1;
                                        let sel = s.cfg.streak_character == ch;
                                        if list_item_row(ui, sel, &disp, None).clicked() {
                                            s.cfg.select_streak_character(ch);
                                            self.streak_char_search.clear();
                                            changed = true;
                                            reload_portrait = true;
                                            ui.close_menu();
                                        }
                                    }
                                    if shown == 0 {
                                        ui.add_space(6.0);
                                        ui.label(RichText::new(lang.t("Никого не найдено", "No character found")).size(12.0).color(palette.muted));
                                    }
                                });
                        });
                    if palette.glass { crate::glass_scene::control(ui,combo.response.rect,8.0); }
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
                setting_row(
                    ui,
                    lang.t("Набор портретов", "Portrait Pack"),
                    Some(lang.t("Портрет виден в темах Classic и Solo Q", "Portraits appear in Classic and Solo Q")),
                    None,
                    |ui| {
                        if segmented(ui, &mut s.cfg.streak_portrait_set, &[
                            ("Classic", StreakPortraitSet::Classic),
                            ("Competitive", StreakPortraitSet::Competitive),
                        ]) {
                            changed = true;
                            reload_portrait = true;
                        }
                        if secondary_button(ui, lang.t("Перечитать пакет", "Reload Pack"), Vec2::new(0.0, 24.0)).clicked() {
                            reload_portrait = true;
                        }
                    },
                );
                let portrait_status = crate::i18n::localize_status(&s.portrait_status, lang);
                ui.label(RichText::new(portrait_status).size(12.0).color(palette.muted));
                row_divider(ui);
                setting_row(ui, lang.t("Тема карточки", "Card Style"), None, None, |ui| {
                    changed |= segmented(
                        ui,
                        &mut s.cfg.streak_theme,
                        &[("Flat Dark", 0), ("Neon Border", 1), ("Classic", 2), ("Solo Q", 3)],
                    );
                });
                row_divider(ui);
                let counter_hint = if s.cfg.streak_theme == 3 {
                    format!("{} · {}W / {}L", lang.t("Винрейт за сессию", "Session win rate"),
                        s.cfg.session_wins, s.cfg.session_losses)
                } else {
                    lang.t("Текущий · Рекорд (PB) · Мировой (WR)", "Current · Personal Best (PB) · World Record (WR)").to_owned()
                };
                setting_row(
                    ui,
                    lang.t("Счётчики серии", "Streak Counters"),
                    Some(&counter_hint),
                    None,
                    |ui| {
                        if s.cfg.streak_theme == 3 {
                            ui.label(RichText::new(format!("WR {}%", s.cfg.session_win_rate())).strong());
                        } else {
                            changed |= ui
                                .add_sized([68.0, 24.0], egui::DragValue::new(&mut s.cfg.streak_world_record).range(0..=99999).prefix("WR "))
                                .changed();
                        }
                        changed |= ui
                            .add_sized([68.0, 24.0], egui::DragValue::new(&mut s.cfg.streak_best).range(0..=99999).prefix("PB "))
                            .changed();
                        changed |= ui
                            .add_sized([74.0, 24.0], egui::DragValue::new(&mut s.cfg.streak_current).range(0..=99999).prefix(lang.t("Тек. ", "Cur ")))
                            .changed();
                    },
                );
                s.cfg.streak_best = s.cfg.streak_best.max(s.cfg.streak_current);
                row_divider(ui);
                ui.horizontal_wrapped(|ui| {
                    if primary_button(ui, &s.cfg.action_label("s_win", lang.t("+1 Победа", "+1 Win")), Vec2::new(0.0, 28.0)).clicked() {
                        s.cfg.streak_win();
                        changed = true;
                    }
                    if danger_button(ui, &s.cfg.action_label("s_loss", lang.t("Поражение", "Loss")), Vec2::new(0.0, 28.0)).clicked() {
                        s.cfg.streak_loss();
                        changed = true;
                    }
                    if secondary_button(ui, &s.cfg.action_label("s_undo", lang.t("Отменить (-1)", "Undo (-1)")), Vec2::new(0.0, 28.0)).clicked() {
                        changed |= s.cfg.undo_streak_win();
                    }
                    if secondary_button(ui, lang.t("Сбросить сессию", "Reset Session"), Vec2::new(0.0, 28.0)).clicked() {
                        s.cfg.reset_streak_session();
                        changed = true;
                    }
                });
                row_divider(ui);
                setting_row(ui, lang.t("Масштаб", "Scale"), None, None, |ui| {
                    changed |= clean_slider(ui, &mut s.cfg.streak.scale, 50..=180, "%", 160.0);
                });
            });

            if initial_role != s.cfg.streak_role() {
                s.loaded_portrait = None;
                s.portrait_status.clear();
            }
            ui.add_space(14.0);
            glass_section(ui, "crosshair");
            section_label(ui, lang.t("ПРИЦЕЛ", "CROSSHAIR"));
            surface_card(ui, |ui| {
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
                });
                row_divider(ui);
                setting_row(ui, lang.t("Размер", "Size"), None, None, |ui| {
                    changed |= clean_slider(ui, &mut s.cfg.cross_size, 3..=45, " px", 160.0);
                });
                row_divider(ui);
                setting_row(ui, lang.t("Толщина линий", "Thickness"), None, None, |ui| {
                    changed |= clean_slider(ui, &mut s.cfg.cross_thickness, 1..=6, " px", 160.0);
                });
                if !matches!(s.cfg.cross_style, 1 | 3) {
                    row_divider(ui);
                    setting_row(ui, lang.t("Зазор в центре", "Center Gap"), None, None, |ui| {
                        changed |= clean_slider(ui, &mut s.cfg.cross_gap, 0..=16, " px", 160.0);
                    });
                }
                row_divider(ui);
                setting_row(ui, lang.t("Непрозрачность", "Opacity"), None, None, |ui| {
                    changed |= clean_slider(ui, &mut s.cfg.crosshair.opacity, 25..=100, "%", 160.0);
                });
                if s.cfg.cross_style != 1 {
                    row_divider(ui);
                    changed |= setting_toggle_row(
                        ui,
                        lang.t("Точка в центре", "Center Dot"),
                        None,
                        None,
                        &mut s.cfg.cross_center_dot,
                    );
                }
                row_divider(ui);
                changed |= setting_toggle_row(
                    ui,
                    lang.t("Контрастная обводка", "Contrast Outline"),
                    Some(lang.t("Тонкий чёрный контур — прицел отлично виден на снегу и ярких картах", "Thin dark rim keeps the crosshair readable on bright maps")),
                    None,
                    &mut s.cfg.cross_outline,
                );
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
                });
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
                Color32::from_rgb(18, 21, 29),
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
                status_dot(ui, if dbd_running { STATUS_OK } else { STATUS_IDLE });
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
