use crate::ui::*;

pub(in crate::ui) fn item_rarity_color(rarity: &str) -> Color32 {
    match rarity {
        "pink" => Color32::from_rgb(218, 66, 114),
        "purple" => Color32::from_rgb(156, 102, 226),
        "blue" => Color32::from_rgb(74, 150, 236),
        "green" => Color32::from_rgb(66, 182, 118),
        "yellow" => Color32::from_rgb(226, 178, 66),
        "brown" => Color32::from_rgb(172, 130, 88),
        "event" => Color32::from_rgb(242, 190, 68),
        _ => Color32::from_rgb(126, 136, 154),
    }
}

pub(in crate::ui) fn item_category_label(category: &str, lang: UiLang) -> &'static str {
    match category {
        "items" => lang.t("Предмет", "Item"),
        "addons" => lang.t("Аддон", "Add-on"),
        "offerings" => lang.t("Подношение", "Offering"),
        "event" => lang.t("Ивент", "Event"),
        _ => "",
    }
}

/// Reorder an item in the Bloodweb priority queue when dragged from `from` to drop gap `insert_before`.
pub(in crate::ui) fn reorder_priority_item(list: &mut Vec<String>, from: usize, insert_before: usize) -> bool {
    if from >= list.len() {
        return false;
    }
    let dest = if insert_before > from {
        insert_before.saturating_sub(1)
    } else {
        insert_before
    }
    .min(list.len().saturating_sub(1));
    if dest == from {
        return false;
    }
    let item = list.remove(from);
    list.insert(dest, item);
    true
}

// Composite the display thumbnail only. The recognizer reads the original glyph.
pub(in crate::ui) fn catalog_thumbnail(image: &image::DynamicImage, rarity: &str) -> image::RgbaImage {
    use image::{Pixel, Rgba};
    let mut thumb = image.thumbnail(44, 44).to_rgba8();
    let mut visible = 0;
    let mut colored = 0;
    for p in thumb.pixels().filter(|p| p[3] >= 100) {
        visible += 1;
        if p[0].max(p[1]).max(p[2]) - p[0].min(p[1]).min(p[2]) >= 34 {
            colored += 1;
        }
    }
    if colored * 5 > visible {
        return thumb;
    }
    let rgb: [u8; 3] = match rarity {
        "brown" => [143, 96, 61],
        "yellow" => [183, 148, 48],
        "green" => [67, 137, 63],
        "blue" => [67, 116, 168],
        "purple" => [137, 77, 164],
        "pink" => [185, 61, 97],
        "event" => [185, 116, 43],
        _ => [76, 105, 130],
    };
    let span = (thumb.width() + thumb.height()).max(1) as f32;
    for (x, y, glyph) in thumb.enumerate_pixels_mut() {
        let shade = 1.1 - 0.45 * (x + y) as f32 / span;
        let mut backing = Rgba([(rgb[0] as f32 * shade) as u8, (rgb[1] as f32 * shade) as u8,
                                (rgb[2] as f32 * shade) as u8, 255]);
        backing.blend(glyph);
        *glyph = backing;
    }
    thumb
}

/// Renders a compact UAC hint or escalated UIPI warning inside the Auto Bloodweb card
/// when the app is not elevated. Returns `true` when the user clicks "Relaunch as Admin".
pub(in crate::ui) fn draw_bloodweb_elevation_strip(
    ui: &mut egui::Ui,
    palette: UiPalette,
    lang: UiLang,
    elevated: bool,
    elevation_blocked: bool,
    note: Option<&(bool, String)>,
) -> bool {
    if elevated {
        return false;
    }
    let mut clicked_relaunch = false;
    ui.add_space(6.0);
    if elevation_blocked {
        egui::Frame::new()
            .fill(palette.danger_bg)
            .stroke(Stroke::new(1.0_f32, palette.status_warn))
            .corner_radius(CornerRadius::same(R_CONTROL))
            .inner_margin(egui::Margin::symmetric(10, 7))
            .show(ui, |ui| {
                ui.horizontal_wrapped(|ui| {
                    ui.vertical(|ui| {
                        ui.label(text_semibold(
                            lang.t(
                                "Клики заблокированы Windows — DBD запущена от администратора",
                                "Clicks blocked by Windows — DBD is running as Administrator",
                            ),
                            12.0,
                            palette.text,
                        ));
                        ui.label(
                            RichText::new(lang.t(
                                "Перезапустите оверлей с правами администратора — run-admin.bat не нужен.",
                                "Relaunch the overlay with Administrator rights — no run-admin.bat needed.",
                            ))
                            .size(11.2)
                            .color(palette.secondary),
                        );
                    });
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if primary_button(
                            ui,
                            lang.t("Перезапустить от администратора", "Relaunch as Admin"),
                            Vec2::new(0.0, 28.0),
                        )
                        .clicked()
                        {
                            clicked_relaunch = true;
                        }
                    });
                });
            });
    } else {
        row_divider(ui);
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = Vec2::new(8.0, 4.0);
            ui.label(
                RichText::new(lang.t(
                    "Обычный режим работает без прав, если DBD не запущена от администратора. Клики не проходят?",
                    "Standard mode works unless DBD runs as Admin. Clicks not registering?",
                ))
                .size(11.3)
                .color(palette.muted),
            );
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if secondary_button(
                    ui,
                    lang.t("Запустить от администратора", "Relaunch as Admin"),
                    Vec2::new(0.0, 24.0),
                )
                .on_hover_text(lang.t(
                    "Перезапустить DBDOverlaySuite с правами администратора (UAC)",
                    "Relaunch DBDOverlaySuite with Administrator rights (UAC)",
                ))
                .clicked()
                {
                    clicked_relaunch = true;
                }
            });
        });
    }
    if let Some((is_err, msg)) = note {
        ui.add_space(4.0);
        ui.label(
            RichText::new(msg)
                .size(11.2)
                .color(if *is_err { palette.danger_text } else { palette.muted }),
        );
    }
    clicked_relaunch
}

impl DbdSuiteApp {
    pub(in crate::ui) fn ui_bloodweb(&mut self, ctx: &egui::Context, ui: &mut egui::Ui, viewport_h: f32) {
        let page_top = ui.cursor().top();
        let palette = ui_palette(ui);
        let lang = current_lang(ctx);
        let (start_label, stop_label) = {
            let s = self.shared.read_or_recover();
            (
                s.cfg.action_label("bw_start_pause", lang.t("Запустить", "Start")),
                s.cfg.action_label("bw_stop", lang.t("Остановить", "Stop")),
            )
        };
        let bw_status = self.bw_ctrl.lock_or_recover().status.lock_or_recover().clone();

        // Compact header + live Run/Stop bar
        surface_card(ui, |ui| {
            ui.horizontal(|ui| {
                let clicked = if bw_status.running {
                    danger_button(ui, &stop_label, Vec2::new(140.0, 32.0)).clicked()
                } else {
                    primary_button(ui, &start_label, Vec2::new(140.0, 32.0)).clicked()
                };
                if clicked {
                    let mut ctrl = self.bw_ctrl.lock_or_recover();
                    if ctrl.is_running() {
                        ctrl.stop("Остановлено пользователем");
                    } else {
                        let sh = self.shared.clone();
                        let provider: Arc<dyn Fn() -> Config + Send + Sync> =
                            Arc::new(move || sh.read_or_recover().cfg.clone());
                        let sh_view = self.shared.clone();
                        let view_hint: Arc<dyn Fn(WindowRect) -> Option<WindowRect> + Send + Sync> =
                            Arc::new(move |wr| {
                                sh_view.read_or_recover().hud_view.filter(|v| {
                                    v.hwnd == wr.hwnd
                                        && v.pid == wr.pid
                                        && v.x >= wr.x
                                        && v.y >= wr.y
                                        && v.x + v.width <= wr.x + wr.width
                                        && v.y + v.height <= wr.y + wr.height
                                })
                            });
                        ctrl.start_with_view_hint(
                            provider,
                            Some(view_hint),
                            self.bw_catalog.clone(),
                            self.bw_detector.clone(),
                        );
                    }
                }

                ui.add_space(12.0);
                ui.vertical(|ui| {
                    ui.horizontal(|ui| {
                        status_dot(ui, if bw_status.running { palette.status_ok } else { palette.status_idle });
                        let status_disp = crate::i18n::localize_status(&bw_status.status_text, lang);
                        ui.label(text_semibold(&status_disp, 13.4, palette.text));
                    });
                    let stats_line = if lang.is_en() {
                        format!(
                            "Nodes bought: {}  ·  Webs: {}  ·  Scanned: {} (available {})",
                            bw_status.nodes_bought,
                            bw_status.webs_completed,
                            bw_status.last_detected_nodes,
                            bw_status.last_available_nodes
                        )
                    } else {
                        format!(
                            "Узлов куплено: {}  ·  Паутин: {}  ·  На скане: {} (доступно {})",
                            bw_status.nodes_bought,
                            bw_status.webs_completed,
                            bw_status.last_detected_nodes,
                            bw_status.last_available_nodes
                        )
                    };
                    ui.label(RichText::new(stats_line).size(11.5).color(palette.muted));
                });
            });

            let elevated = super::is_current_process_elevated();
            let elevation_blocked = super::is_bloodweb_elevation_error(&bw_status.status_text);
            let uac_note_id = egui::Id::new("bw_admin_relaunch_note");
            let uac_note: Option<(bool, String)> = ui.ctx().data(|d| d.get_temp(uac_note_id));
            if draw_bloodweb_elevation_strip(
                ui,
                palette,
                lang,
                elevated,
                elevation_blocked,
                uac_note.as_ref(),
            ) {
                self.bw_ctrl
                    .lock_or_recover()
                    .stop("Перезапуск от администратора");
                self.shared.write_or_recover().save_config();
                match super::relaunch_as_admin() {
                    Ok(()) => {
                        ui.ctx().data_mut(|d| d.remove::<(bool, String)>(uac_note_id));
                        ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                    }
                    Err(super::RelaunchAdminError::Cancelled) => {
                        let msg = lang
                            .t(
                                "Перезапуск от администратора отменён пользователем.",
                                "Administrator relaunch was cancelled.",
                            )
                            .to_owned();
                        ui.ctx()
                            .data_mut(|d| d.insert_temp(uac_note_id, (false, msg)));
                    }
                    Err(super::RelaunchAdminError::Failed(err)) => {
                        let msg = if lang.is_en() {
                            format!("Could not launch as Administrator ({err}). You can also use run-admin.bat.")
                        } else {
                            format!("Не удалось запустить от администратора ({err}). Можно использовать run-admin.bat.")
                        };
                        ui.ctx()
                            .data_mut(|d| d.insert_temp(uac_note_id, (true, msg)));
                    }
                }
            }
        });

        ui.add_space(8.0);

        // Compact 3-row parameters card (~125px total height so Priority Queue & Icon Library get 70%+ of the screen!)
        let mut changed = false;
        let (role, character, current_prios) = {
            let mut s = self.shared.write_or_recover();
            surface_card(ui, |ui| {
                // Row 1: Role (+ Killer picker) on left, Strategy on right
                let split_strategy = ui.available_width() < 840.0;
                ui.horizontal_wrapped(|ui| {
                    ui.label(RichText::new(lang.t("Роль:", "Role:")).size(12.0).color(palette.secondary));
                    if segmented_str(
                        ui,
                        &mut s.cfg.bw_role,
                        &[
                            (lang.t("Киллер", "Killer"), "killer"),
                            (lang.t("Выживший", "Survivor"), "survivor"),
                        ],
                    ) {
                        self.bw_catalog.prewarm_features(s.cfg.bw_role.clone(), s.cfg.bw_character.clone());
                        changed = true;
                    }
                    if s.cfg.bw_role == "killer" {
                        let killer_disp = crate::i18n::format_killer_slug(&s.cfg.bw_character, lang);
                        let combo = egui::ComboBox::from_id_salt("bw_char")
                            .selected_text(killer_disp)
                            .width(205.0)
                            .height(330.0)
                            .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside)
                            .show_ui(ui, |ui| {
                                let popup_w = 228.0;
                                ui.set_min_width(popup_w);
                                ui.set_max_width(popup_w);
                                search_input(
                                    ui,
                                    &mut self.bw_killer_search,
                                    lang.t("Поиск киллера...", "Search killer..."),
                                    popup_w,
                                );
                                ui.add_space(6.0);
                                let q_k = self.bw_killer_search.trim().to_owned();
                                let mut shown = 0usize;
                                egui::ScrollArea::vertical()
                                    .id_salt("bw_killer_popup_scroll")
                                    .max_height(256.0)
                                    .auto_shrink([false, true])
                                    .scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::VisibleWhenNeeded)
                                    .show(ui, |ui| {
                                        ui.set_width(ui.available_width());
                                        ui.spacing_mut().item_spacing.y = 2.0;
                                        for k in &self.bw_catalog.killers {
                                            let disp = crate::i18n::format_killer_slug(k, lang);
                                            if !q_k.is_empty()
                                                && !search_text_matches_with_layout(k, &q_k)
                                                && !search_text_matches_with_layout(&disp, &q_k)
                                            {
                                                continue;
                                            }
                                            shown += 1;
                                            let sel = s.cfg.bw_character == *k;
                                            if list_item_row(ui, sel, &disp, None).clicked() {
                                                s.cfg.bw_character = k.clone();
                                                self.bw_catalog.prewarm_features(s.cfg.bw_role.clone(), s.cfg.bw_character.clone());
                                                self.bw_killer_search.clear();
                                                changed = true;
                                                ui.close_menu();
                                            }
                                        }
                                        if shown == 0 {
                                            ui.add_space(6.0);
                                            ui.label(RichText::new(lang.t("Киллер не найден", "No killer found")).size(12.0).color(palette.muted));
                                        }
                                    });
                            });
                        if palette.glass { crate::glass_scene::control(ui,combo.response.rect,8.0); }
                    }
                    if split_strategy { ui.end_row(); } else { ui.add_space(10.0); }
                    ui.label(RichText::new(lang.t("Стратегия:", "Strategy:")).size(12.0).color(palette.secondary))
                        .on_hover_text(lang.t(
                            "• Строго приоритеты — берёт только предметы из очереди (иначе добор)\n• Приоритеты + добор — сперва очередь, затем добивает паутину\n• Дешёвый престиж — максимально быстрая прокачка за минимум БП",
                            "• Strict Priority — targets only queued items before fill\n• Priority + Fill — buys queue first, then finishes the web\n• Cheap Prestige — fastest leveling for minimal Bloodpoints",
                        ));
                    changed |= segmented(
                        ui,
                        &mut s.cfg.bw_priority_mode,
                        &[
                            (lang.t("Строго приоритеты", "Strict Priority"), 0),
                            (lang.t("Приоритеты + добор", "Priority + Fill"), 1),
                            (lang.t("Дешёвый престиж", "Cheap Prestige"), 2),
                        ],
                    );
                });

                row_divider(ui);

                // Row 2: Compact inline toggles — keep the 2 recommended core automation toggles
                // together on line 1 (tightening spacing/font slightly on narrow RU viewports so
                // Card 2 never widens past Card 1 even with a scrollbar) and balance the 3 optional
                // toggles on line 2 below ~1120px card width.
                let show_rec = s.cfg.show_recommendations;
                let row2_w = ui.available_width();
                let compact_row2 = row2_w < 620.0;
                let rec_lbl_sz = if compact_row2 && show_rec && !lang.is_en() { 11.4 } else { 12.0 };
                let rec_inner_gap = if compact_row2 && show_rec && !lang.is_en() { 4.0 } else { 6.0 };
                let split_toggles = row2_w < 1120.0;
                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing.x = if compact_row2 { 6.0 } else { 12.0 };
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = rec_inner_gap;
                        changed |= crate::ui_kit::toggle_switch(ui, &mut s.cfg.bw_use_center_node).changed();
                        let tip = if show_rec {
                            lang.t(
                                "Рекомендуется: когда приоритетных предметов на паутине больше нет, нажимает встроенную кнопку автозакупки DBD в центре",
                                "Recommended: clicks DBD's center auto-purchase button once no priority items remain on the web",
                            )
                        } else {
                            lang.t(
                                "Когда приоритетных предметов на паутине больше нет, нажимает встроенную кнопку автозакупки DBD в центре",
                                "Clicks DBD's center auto-purchase button once no priority items remain on the web",
                            )
                        };
                        ui.label(RichText::new(lang.t("Авто-покупка через центр", "Center Auto-Buy")).size(rec_lbl_sz).color(palette.text))
                            .on_hover_text(tip);
                        if show_rec {
                            recommended_badge(ui, lang.t("Рекомендуется", "Recommended")).on_hover_text(tip);
                        }
                    });
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = rec_inner_gap;
                        changed |= crate::ui_kit::toggle_switch(ui, &mut s.cfg.bw_auto_prestige).changed();
                        let tip = if show_rec {
                            lang.t(
                                "Рекомендуется: автоматически зажимает кнопку престижа на 50-м уровне для непрерывной прокачки",
                                "Recommended: automatically holds the Prestige button at level 50 for uninterrupted AFK leveling",
                            )
                        } else {
                            lang.t(
                                "Автоматически зажимает кнопку престижа на 50-м уровне для непрерывной прокачки",
                                "Automatically holds the Prestige button at level 50 for uninterrupted AFK leveling",
                            )
                        };
                        ui.label(RichText::new(lang.t("Авто-Престиж (ур. 50)", "Auto-Prestige (Lv 50)")).size(rec_lbl_sz).color(palette.text))
                            .on_hover_text(tip);
                        if show_rec {
                            recommended_badge(ui, lang.t("Рекомендуется", "Recommended")).on_hover_text(tip);
                        }
                    });
                    if split_toggles { ui.end_row(); }
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 6.0;
                        changed |= crate::ui_kit::toggle_switch(ui, &mut s.cfg.bw_preview_enabled).changed();
                        ui.label(RichText::new(lang.t("Подсветка сканера", "Scanner Overlay")).size(12.0).color(palette.text))
                            .on_hover_text(lang.t(
                                "Показывает поверх паутины найденные узлы, маршрут и выбранную цель",
                                "Draws detected nodes, planned path, and active target on top of the Bloodweb",
                            ));
                        if let Some(key) = s.cfg.hotkey("bw_preview") { kbd(ui, key); }
                    });
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 6.0;
                        changed |= crate::ui_kit::toggle_switch(ui, &mut s.cfg.bw_prefer_any_perk).changed();
                        ui.label(RichText::new(lang.t("Любые перки", "Any Perks")).size(12.0).color(palette.text))
                            .on_hover_text(lang.t(
                                "Брать любые перки на паутине в приоритете перед добором (кроме режима «Дешёвый престиж»)",
                                "Prioritize any perk on the Bloodweb before filler/auto-buy (except in Cheap Prestige mode)",
                            ));
                    });
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 6.0;
                        changed |= crate::ui_kit::toggle_switch(ui, &mut s.cfg.bw_prefer_events).changed();
                        ui.label(RichText::new(lang.t("Ивент-предметы", "Event Items")).size(12.0).color(palette.text))
                            .on_hover_text(lang.t(
                                "Брать ивентовые узлы (торты, ивентовые предметы) в приоритете перед добором",
                                "Prioritize event nodes (cakes, event items) before filler/auto-buy",
                            ));
                    });
                });
                if s.cfg.bw_preview_enabled {
                    ui.add_space(4.0);
                    ui.horizontal_wrapped(|ui| {
                        ui.label(RichText::new(lang.t("Легенда:", "Legend:")).size(11.0).color(palette.muted));
                        ui.label(RichText::new(lang.t("Цель", "Target")).size(11.0).color(palette.status_ok));
                        ui.label(RichText::new("·").size(11.0).color(palette.muted));
                        ui.label(RichText::new(lang.t("Маршрут", "Route")).size(11.0).color(Color32::from_rgb(52, 211, 153)));
                        ui.label(RichText::new("·").size(11.0).color(palette.muted));
                        ui.label(RichText::new(lang.t("Доступно", "Available")).size(11.0).color(Color32::from_rgb(245, 200, 75)));
                        ui.label(RichText::new("·").size(11.0).color(palette.muted));
                        ui.label(RichText::new(lang.t("Куплено", "Purchased")).size(11.0).color(palette.danger_text));
                        ui.label(RichText::new("·").size(11.0).color(palette.muted));
                        ui.label(RichText::new(lang.t("Закрыто", "Locked")).size(11.0).color(palette.secondary));
                    });
                }

                row_divider(ui);

                // Row 3: Fine-tuning parameters (level limit + click hold) cleanly collapsible by default
                let limit_str = if s.cfg.bw_stop_after_levels == 0 {
                    lang.t("Лимит: ∞", "Limit: ∞").to_owned()
                } else if lang.is_en() {
                    format!("Limit: {} lv", s.cfg.bw_stop_after_levels)
                } else {
                    format!("Лимит: {} ур.", s.cfg.bw_stop_after_levels)
                };
                let bw_timing_summary = format!(
                    "{limit_str} · {}{}",
                    s.cfg.bw_hold_ms,
                    lang.t(" мс", " ms"),
                );
                disclosure_row(
                    ui,
                    "bw_timing_options",
                    lang.t("Лимит уровней и длительность клика", "Level limit & click hold timing"),
                    Some(&bw_timing_summary),
                    s.cfg.bw_stop_after_levels > 0 || s.cfg.bw_hold_ms != 420,
                    false,
                    |ui| {
                        let timing_w = ui.available_width();
                        let split_timing = timing_w < if lang.is_en() { 515.0 } else { 585.0 };
                        let hold_track_w = if split_timing {
                            150.0
                        } else if timing_w < 640.0 {
                            110.0
                        } else {
                            150.0
                        };
                        ui.horizontal_wrapped(|ui| {
                            ui.label(RichText::new(lang.t("Лимит уровней (0 = без лимита):", "Level limit (0 = unlimited):")).size(12.0).color(palette.secondary))
                                .on_hover_text(lang.t(
                                    "Остановит бота после указанного числа закрытых паутин (0 — пока не кончатся БП)",
                                    "Stops the bot after completing this many Bloodwebs (0 = run until out of BP)",
                                ));
                            let dv = egui::DragValue::new(&mut s.cfg.bw_stop_after_levels).range(0..=100);
                            if ui.add_sized([54.0, 24.0], dv).changed() {
                                changed = true;
                            }
                            changed |= reset_value_button(ui, &mut s.cfg.bw_stop_after_levels, 0, "0");
                            if split_timing {
                                ui.end_row();
                            } else {
                                ui.add_space(10.0);
                            }
                            ui.label(RichText::new(lang.t("Удержание клика:", "Click hold:")).size(12.0).color(palette.secondary))
                                .on_hover_text(lang.t(
                                    "Длительность зажатия ЛКМ при покупке узла (рекомендуется ~420 мс; увеличьте, если игра не успевает засчитать клик)",
                                    "How long LMB is held to buy a node (recommended: ~420 ms; raise if DBD misses purchases)",
                                ));
                            let mut h = s.cfg.bw_hold_ms as i32;
                            if clean_slider(ui, &mut h, 180..=750, lang.t(" мс", " ms"), hold_track_w)
                                | reset_value_button(ui, &mut h, 420, lang.t("420 мс", "420 ms"))
                            {
                                s.cfg.bw_hold_ms = h as u64;
                                changed = true;
                            }
                        });
                    },
                );
            });
            (s.cfg.bw_role.clone(), s.cfg.bw_character.clone(), s.cfg.current_priorities())
        };

        ui.add_space(10.0);

        // Full-height 2-pane workspace: 40% Drag-and-Drop Priority Queue | 60% Icon Library.
        // Fill exact remaining viewport height when tall (zero outer overflow / zero nested scroll),
        // and fall back to a comfortable 280px workspace with outer vertical scroll when tight (e.g. 860x640).
        let avail_w = ui.available_width();
        let used_above = (ui.cursor().top() - page_top).max(0.0);
        let remaining_h = (viewport_h - used_above - 2.0).max(0.0);
        let avail_h = remaining_h.max(280.0);
        let card_inner_h = (avail_h - 26.0).max(180.0);
        let gap = 10.0;
        let left_w = ((avail_w - gap) * 0.40).clamp(240.0, 520.0);
        let right_w = (avail_w - gap - left_w).max(300.0);

        if self.bw_drag_idx.is_some_and(|idx| idx >= current_prios.len()) {
            self.bw_drag_idx = None;
        }

        ui.horizontal_top(|ui| {
            ui.spacing_mut().item_spacing.x = gap;

            // LEFT PANE: Ordered Drag-and-Drop Priority Queue
            ui.allocate_ui_with_layout(
                Vec2::new(left_w, avail_h),
                egui::Layout::top_down(egui::Align::LEFT),
                |ui| {
                    let mut left_glass = None;
                    let left_card = egui::Frame::new()
                        .fill(palette.card)
                        .stroke(Stroke::new(1.0_f32, palette.border))
                        .corner_radius(CornerRadius::same(R_CARD))
                        .inner_margin(egui::Margin::symmetric(14, 12))
                        .show(ui, |ui| {
                            if palette.glass {
                                left_glass = Some(ui.painter().add(egui::Shape::Noop));
                            }
                            let card_inner_top = ui.cursor().top();
                            ui.set_width(ui.available_width());
                            ui.set_min_height(card_inner_h);

                            ui.horizontal(|ui| {
                                let prio_title = if lang.is_en() {
                                    format!("Priority Queue ({})", current_prios.len())
                                } else {
                                    format!("Очередь приоритетов ({})", current_prios.len())
                                };
                                ui.label(text_semibold(&prio_title, 13.8, palette.text));
                                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                    if !current_prios.is_empty()
                                        && secondary_button(ui, lang.t("Очистить", "Clear"), Vec2::new(0.0, 22.0)).clicked()
                                    {
                                        let mut s = self.shared.write_or_recover();
                                        let ck = s.cfg.char_key();
                                        s.cfg.bw_priorities_by_char.remove(&ck);
                                        self.bw_drag_idx = None;
                                        changed = true;
                                    }
                                });
                            });
                            ui.label(
                                RichText::new(lang.t(
                                    "Перетаскивайте строки мышкой для порядка · клик справа добавляет",
                                    "Drag rows to reorder · click icons on the right to add/remove",
                                ))
                                .size(11.0)
                                .color(palette.muted),
                            );
                            ui.add_space(6.0);

                            let used_in_left = (ui.cursor().top() - card_inner_top).max(0.0);
                            let list_h = (card_inner_h - used_in_left - 14.0).max(110.0);
                            let mut remove_idx: Option<usize> = None;
                            let mut commit_reorder: Option<(usize, usize)> = None;

                            list_box(ui, "prio_scroll", list_h, list_h, |ui| {
                                ui.spacing_mut().item_spacing.y = 5.0;
                                if current_prios.is_empty() {
                                    ui.add_space(28.0);
                                    ui.vertical_centered(|ui| {
                                        ui.label(RichText::new(lang.t("Очередь пуста", "Queue is empty")).size(12.5).color(palette.secondary));
                                        ui.add_space(3.0);
                                        ui.label(
                                            RichText::new(lang.t(
                                                "Нажмите на нужные иконки справа — они появятся здесь",
                                                "Click items in the library on the right to prioritize them",
                                            ))
                                            .size(11.0)
                                            .color(palette.muted),
                                        );
                                    });
                                }

                                let clip_rect = ui.clip_rect();
                                let mut row_rects: Vec<egui::Rect> = Vec::with_capacity(current_prios.len());
                                let mut ghost_info: Option<(Option<egui::TextureId>, String, String, Color32, f32)> = None;
                                let prio_catalog = Arc::clone(&self.bw_catalog);

                                for (idx, iid) in current_prios.iter().enumerate() {
                                    let item_info = prio_catalog.by_id(iid);
                                    let row_w = ui.available_width().max(110.0);
                                    let (row_rect, _) = ui.allocate_exact_size(Vec2::new(row_w, 46.0), egui::Sense::hover());
                                    row_rects.push(row_rect);
                                    let row_visible = ui.is_rect_visible(row_rect);
                                    let is_dragged = self.bw_drag_idx == Some(idx);
                                    let tex_id = if row_visible || is_dragged {
                                        item_info
                                            .and_then(|it| self.load_icon_texture(ctx, it))
                                            .map(|t| t.id())
                                    } else {
                                        None
                                    };
                                    let name: &str = item_info
                                        .map(|it| it.display_name_lang(lang))
                                        .unwrap_or(iid.as_str());
                                    let rarity_col = item_info
                                        .map(|it| item_rarity_color(&it.rarity))
                                        .unwrap_or_else(|| item_rarity_color("unknown"));
                                    let subtitle: String = if row_visible || is_dragged {
                                        if let Some(it) = item_info {
                                            let r_lbl = it.rarity_label_lang(lang);
                                            let c_lbl = item_category_label(&it.category, lang);
                                            if c_lbl.is_empty() {
                                                r_lbl.to_owned()
                                            } else {
                                                format!("{r_lbl} · {c_lbl}")
                                            }
                                        } else {
                                            String::new()
                                        }
                                    } else {
                                        String::new()
                                    };

                                    let rm_rect = egui::Rect::from_center_size(
                                        egui::Pos2::new(row_rect.right() - 16.0, row_rect.center().y),
                                        Vec2::splat(24.0),
                                    );
                                    let drag_rect = egui::Rect::from_min_max(
                                        row_rect.min,
                                        egui::Pos2::new((rm_rect.left() - 4.0).max(row_rect.left() + 24.0), row_rect.max.y),
                                    );

                                    let drag_resp = ui.interact(
                                        drag_rect,
                                        ui.id().with(("bw_prio_drag", idx)),
                                        egui::Sense::click_and_drag(),
                                    );
                                    let rm_resp = ui.interact(
                                        rm_rect,
                                        ui.id().with(("bw_prio_rm", idx)),
                                        egui::Sense::click(),
                                    );

                                    if drag_resp.drag_started() {
                                        self.bw_drag_idx = Some(idx);
                                    }
                                    if rm_resp.clicked() {
                                        remove_idx = Some(idx);
                                    }

                                    if is_dragged {
                                        ghost_info = Some((tex_id, name.to_owned(), subtitle.clone(), rarity_col, row_rect.width()));
                                    }
                                    let row_hovered = (drag_resp.hovered() || rm_resp.hovered()) && self.bw_drag_idx.is_none();

                                    if row_visible {
                                        let painter = ui.painter();
                                        let r = f32::from(R_NAV);
                                        let bg = if is_dragged {
                                            if palette.quiet {
                                                Color32::from_rgba_unmultiplied(144, 150, 160, 18)
                                            } else {
                                                Color32::from_rgba_unmultiplied(120, 132, 152, 18)
                                            }
                                        } else if row_hovered {
                                            if palette.glass {
                                                Color32::from_rgba_premultiplied(34, 42, 58, 136)
                                            } else {
                                                palette.hover
                                            }
                                        } else if palette.glass {
                                            Color32::from_rgba_premultiplied(15, 19, 28, 76)
                                        } else if palette.quiet {
                                            palette.canvas
                                        } else {
                                            Color32::from_rgb(24, 29, 38)
                                        };
                                        let border_col = if is_dragged {
                                            palette.accent.gamma_multiply(0.55)
                                        } else if row_hovered {
                                            if palette.glass {
                                                Color32::from_rgba_unmultiplied(212, 228, 252, 26)
                                            } else {
                                                palette.strong_border
                                            }
                                        } else if palette.glass {
                                            Color32::from_rgba_unmultiplied(212, 228, 252, 11)
                                        } else {
                                            palette.border
                                        };
                                        painter.rect(row_rect, r, bg, Stroke::new(1.0_f32, border_col), egui::StrokeKind::Inside);

                                        let cy = row_rect.center().y;
                                        let dim = if is_dragged { 0.28 } else { 1.0 };

                                        // Sleek 3px vertical rarity accent bar on the left edge
                                        let bar_rect = egui::Rect::from_center_size(
                                            egui::Pos2::new(row_rect.left() + 6.5, cy),
                                            Vec2::new(3.0, 24.0),
                                        );
                                        painter.rect_filled(bar_rect, 1.5, rarity_col.gamma_multiply(if row_hovered { 0.95 } else { 0.72 } * dim));

                                        // Clean proportional rank badge (#1 highlighted softly, #2+ calm tabular)
                                        let rank_rect = egui::Rect::from_center_size(
                                            egui::Pos2::new(row_rect.left() + 25.0, cy),
                                            Vec2::new(24.0, 19.0),
                                        );
                                        let is_top = idx == 0;
                                        if is_top {
                                            let ok = palette.status_ok;
                                            painter.rect_filled(
                                                rank_rect,
                                                6.0,
                                                Color32::from_rgba_unmultiplied(ok.r(), ok.g(), ok.b(), (34.0 * dim) as u8),
                                            );
                                        }
                                        painter.text(
                                            rank_rect.center(),
                                            egui::Align2::CENTER_CENTER,
                                            format!("#{}", idx + 1),
                                            egui::FontId::proportional(11.0),
                                            if is_top {
                                                palette.status_ok.gamma_multiply(dim)
                                            } else {
                                                palette.secondary.gamma_multiply(dim)
                                            },
                                        );

                                        // Unified 34x34 rounded glass icon squircle (unifies sharp square add-ons, transparent medkits, and hexagonal offerings!)
                                        let well_rect = egui::Rect::from_center_size(
                                            egui::Pos2::new(row_rect.left() + 58.0, cy),
                                            Vec2::splat(34.0),
                                        );
                                        let well_bg = if palette.quiet {
                                            Color32::from_rgba_premultiplied(14, 15, 17, (176.0 * dim) as u8)
                                        } else {
                                            Color32::from_rgba_premultiplied(8, 11, 16, (170.0 * dim) as u8)
                                        };
                                        let well_tint = Color32::from_rgba_unmultiplied(
                                            rarity_col.r(),
                                            rarity_col.g(),
                                            rarity_col.b(),
                                            (24.0 * dim) as u8,
                                        );
                                        painter.rect_filled(well_rect, 8.0, well_bg);
                                        painter.rect_filled(well_rect, 8.0, well_tint);
                                        if let Some(tid) = tex_id {
                                            let icon_rect = well_rect.shrink(3.0);
                                            let tint = if is_dragged {
                                                Color32::from_white_alpha(72)
                                            } else {
                                                Color32::WHITE
                                            };
                                            egui::Image::new(egui::load::SizedTexture::new(tid, icon_rect.size()))
                                                .corner_radius(6)
                                                .tint(tint)
                                                .paint_at(ui, icon_rect);
                                        }
                                        painter.rect_stroke(
                                            well_rect,
                                            8.0,
                                            Stroke::new(1.0_f32, rarity_col.gamma_multiply(0.32 * dim)),
                                            egui::StrokeKind::Inside,
                                        );

                                        // Subtle right-side drag grip (quiet when idle, illuminates cleanly on hover)
                                        let grip_cx = rm_rect.left() - 10.0;
                                        let grip_col = if row_hovered {
                                            palette.secondary.gamma_multiply(0.75)
                                        } else {
                                            palette.muted.gamma_multiply(0.32)
                                        }
                                        .gamma_multiply(dim);
                                        for gx in [grip_cx - 2.0, grip_cx + 2.0] {
                                            for gy in [cy - 4.0, cy, cy + 4.0] {
                                                painter.circle_filled(egui::Pos2::new(gx, gy), 1.05, grip_col);
                                            }
                                        }

                                        // 2-line typography stack: crisp item title + colored rarity dot & category subtitle
                                        let text_left = well_rect.right() + 8.0;
                                        let text_right = (grip_cx - 6.0).max(text_left + 16.0);
                                        let text_clip = egui::Rect::from_min_max(
                                            egui::Pos2::new(text_left, row_rect.top() + 3.0),
                                            egui::Pos2::new(text_right, row_rect.bottom() - 3.0),
                                        );
                                        let clipped = painter.with_clip_rect(text_clip);
                                        if subtitle.is_empty() {
                                            clipped.text(
                                                egui::Pos2::new(text_left, cy),
                                                egui::Align2::LEFT_CENTER,
                                                &name,
                                                font_medium(12.6),
                                                palette.text.gamma_multiply(dim),
                                            );
                                        } else {
                                            clipped.text(
                                                egui::Pos2::new(text_left, row_rect.top() + 8.0),
                                                egui::Align2::LEFT_TOP,
                                                &name,
                                                font_medium(12.6),
                                                palette.text.gamma_multiply(dim),
                                            );
                                            let sub_cy = row_rect.top() + 31.0;
                                            clipped.circle_filled(
                                                egui::Pos2::new(text_left + 3.0, sub_cy),
                                                2.5,
                                                rarity_col.gamma_multiply(0.85 * dim),
                                            );
                                            clipped.text(
                                                egui::Pos2::new(text_left + 10.0, sub_cy),
                                                egui::Align2::LEFT_CENTER,
                                                &subtitle,
                                                egui::FontId::proportional(11.0),
                                                palette.muted.gamma_multiply(dim),
                                            );
                                        }

                                        // Whisper-quiet borderless × remove icon (lights up cleanly in coral red on hover)
                                        if rm_resp.hovered() && self.bw_drag_idx.is_none() {
                                            painter.rect_filled(
                                                rm_rect,
                                                7.0,
                                                Color32::from_rgba_unmultiplied(248, 132, 138, 38),
                                            );
                                        }
                                        let x_col = if rm_resp.hovered() && self.bw_drag_idx.is_none() {
                                            palette.danger_text
                                        } else if row_hovered {
                                            palette.secondary.gamma_multiply(0.85)
                                        } else {
                                            palette.muted.gamma_multiply(0.38)
                                        }
                                        .gamma_multiply(dim);
                                        painter.text(
                                            rm_rect.center(),
                                            egui::Align2::CENTER_CENTER,
                                            "×",
                                            egui::FontId::proportional(14.5),
                                            x_col,
                                        );
                                    }

                                    if self.bw_drag_idx.is_some() {
                                        drag_resp.on_hover_cursor(egui::CursorIcon::Grabbing);
                                    } else {
                                        drag_resp
                                            .on_hover_cursor(egui::CursorIcon::Grab)
                                            .on_hover_ui(|ui| {
                                                ui.label(name);
                                                ui.label(
                                                    RichText::new(lang.t(
                                                        "Зажмите и перетащите для изменения приоритета",
                                                        "Hold and drag to reorder priority",
                                                    ))
                                                    .size(11.0)
                                                    .color(palette.muted),
                                                );
                                            });
                                        rm_resp
                                            .on_hover_cursor(egui::CursorIcon::PointingHand)
                                            .on_hover_text(lang.t("Убрать из очереди", "Remove from queue"));
                                    }
                                }

                                // Live drag-and-drop drop line, floating ghost card, auto-scroll, and drop commit
                                if let Some(from_idx) = self.bw_drag_idx {
                                    ctx.set_cursor_icon(egui::CursorIcon::Grabbing);
                                    let pointer_pos = ctx.input(|i| i.pointer.interact_pos().or(i.pointer.latest_pos()));
                                    let primary_down = ctx.input(|i| i.pointer.primary_down());

                                    if let Some(ptr) = pointer_pos {
                                        // Smooth auto-scroll when dragging near top/bottom edge of list
                                        if ptr.y < clip_rect.top() + 26.0 && ptr.y > clip_rect.top() - 40.0 {
                                            ui.scroll_with_delta(Vec2::new(0.0, 6.0));
                                            ctx.request_repaint();
                                        } else if ptr.y > clip_rect.bottom() - 26.0 && ptr.y < clip_rect.bottom() + 40.0 {
                                            ui.scroll_with_delta(Vec2::new(0.0, -6.0));
                                            ctx.request_repaint();
                                        }

                                        let mut insert_before = row_rects.len();
                                        for (i, r) in row_rects.iter().enumerate() {
                                            if ptr.y < r.center().y {
                                                insert_before = i;
                                                break;
                                            }
                                        }

                                        if !row_rects.is_empty()
                                            && insert_before != from_idx
                                            && insert_before != from_idx + 1
                                        {
                                            let line_y = if insert_before == 0 {
                                                row_rects[0].top() - 2.5
                                            } else if insert_before >= row_rects.len() {
                                                row_rects.last().unwrap().bottom() + 2.5
                                            } else {
                                                (row_rects[insert_before - 1].bottom() + row_rects[insert_before].top()) * 0.5
                                            };
                                            let x0 = row_rects[0].left() + 6.0;
                                            let x1 = row_rects[0].right() - 6.0;
                                            let p = ui.painter();
                                            p.line_segment(
                                                [egui::Pos2::new(x0, line_y), egui::Pos2::new(x1, line_y)],
                                                Stroke::new(2.5_f32, palette.status_ok),
                                            );
                                            p.circle_filled(egui::Pos2::new(x0, line_y), 3.8, palette.status_ok);
                                        }

                                        // Floating ghost card following cursor smoothly on Tooltip layer
                                        if let Some((tid, g_name, g_sub, g_rarity, g_w)) = ghost_info {
                                            let gx = row_rects.first().map_or(ptr.x - g_w * 0.5, |r| r.left());
                                            let ghost_rect = egui::Rect::from_min_size(
                                                egui::Pos2::new(gx, ptr.y - 23.0),
                                                Vec2::new(g_w, 46.0),
                                            );
                                            let tp = ctx.layer_painter(egui::LayerId::new(
                                                egui::Order::Tooltip,
                                                egui::Id::new("bw_drag_ghost"),
                                            ));
                                            let gr = if palette.glass { 11.0 } else { 8.0 };
                                            tp.rect_filled(
                                                ghost_rect.translate(Vec2::new(0.0, 5.0)),
                                                gr,
                                                Color32::from_black_alpha(105),
                                            );
                                            tp.rect(
                                                ghost_rect,
                                                gr,
                                                if palette.glass {
                                                    Color32::from_rgba_premultiplied(32, 40, 54, 236)
                                                } else {
                                                    palette.active
                                                },
                                                Stroke::new(1.2_f32, palette.status_ok),
                                                egui::StrokeKind::Inside,
                                            );
                                            let gcy = ghost_rect.center().y;
                                            tp.rect_filled(
                                                egui::Rect::from_center_size(egui::Pos2::new(ghost_rect.left() + 6.5, gcy), Vec2::new(3.0, 24.0)),
                                                1.5,
                                                g_rarity,
                                            );
                                            let g_well = egui::Rect::from_center_size(
                                                egui::Pos2::new(ghost_rect.left() + 34.0, gcy),
                                                Vec2::splat(32.0),
                                            );
                                            let gw_fill = if palette.quiet {
                                                Color32::from_rgba_premultiplied(14, 15, 17, 196)
                                            } else {
                                                Color32::from_rgba_premultiplied(8, 11, 16, 190)
                                            };
                                            tp.rect_filled(g_well, 7.0, gw_fill);
                                            if let Some(tid) = tid {
                                                tp.image(
                                                    tid,
                                                    g_well.shrink(3.0),
                                                    egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)),
                                                    Color32::WHITE,
                                                );
                                            }
                                            let tx = g_well.right() + 10.0;
                                            let clip = egui::Rect::from_min_max(
                                                egui::Pos2::new(tx, ghost_rect.top() + 3.0),
                                                egui::Pos2::new(ghost_rect.right() - 10.0, ghost_rect.bottom() - 3.0),
                                            );
                                            let tc = tp.with_clip_rect(clip);
                                            if g_sub.is_empty() {
                                                tc.text(egui::Pos2::new(tx, gcy), egui::Align2::LEFT_CENTER, &g_name, egui::FontId::proportional(12.6), palette.text);
                                            } else {
                                                tc.text(egui::Pos2::new(tx, ghost_rect.top() + 8.0), egui::Align2::LEFT_TOP, &g_name, egui::FontId::proportional(12.6), palette.text);
                                                tc.text(egui::Pos2::new(tx, ghost_rect.top() + 31.0), egui::Align2::LEFT_CENTER, &g_sub, egui::FontId::proportional(10.5), palette.muted);
                                            }
                                        }

                                        if !primary_down {
                                            commit_reorder = Some((from_idx, insert_before));
                                        }
                                    } else if !primary_down {
                                        self.bw_drag_idx = None;
                                    }
                                }
                            });

                            if let Some((from_idx, insert_before)) = commit_reorder {
                                self.bw_drag_idx = None;
                                let mut s = self.shared.write_or_recover();
                                let ck = s.cfg.char_key();
                                let list = s.cfg.bw_priorities_by_char.entry(ck).or_default();
                                if reorder_priority_item(list, from_idx, insert_before) {
                                    changed = true;
                                }
                            } else if let Some(idx) = remove_idx {
                                self.bw_drag_idx = None;
                                let mut s = self.shared.write_or_recover();
                                let ck = s.cfg.char_key();
                                let list = s.cfg.bw_priorities_by_char.entry(ck).or_default();
                                if idx < list.len() {
                                    list.remove(idx);
                                    changed = true;
                                }
                            }
                        });
                    if let Some(slot) = left_glass {
                        if ui.is_rect_visible(left_card.response.rect) {
                            ui.painter().set(slot, crate::ui_kit::glass_surface(ui, left_card.response.rect, f32::from(R_CARD)));
                        }
                    }
                },
            );

            // RIGHT PANE: Spacious Full-Height Icon Library Grid
            ui.allocate_ui_with_layout(
                Vec2::new(right_w, avail_h),
                egui::Layout::top_down(egui::Align::LEFT),
                |ui| {
                    let mut right_glass = None;
                    let right_card = egui::Frame::new()
                        .fill(palette.card)
                        .stroke(Stroke::new(1.0_f32, palette.border))
                        .corner_radius(CornerRadius::same(R_CARD))
                        .inner_margin(egui::Margin::symmetric(14, 12))
                        .show(ui, |ui| {
                            if palette.glass {
                                right_glass = Some(ui.painter().add(egui::Shape::Noop));
                            }
                            let card_inner_top = ui.cursor().top();
                            ui.set_width(ui.available_width());
                            ui.set_min_height(card_inner_h);

                            let token_groups: Vec<Vec<String>> = self
                                .bw_search
                                .split_whitespace()
                                .filter_map(|raw| {
                                    let mut vars = Vec::with_capacity(3);
                                    for cand in [
                                        normalize_catalog_search(raw),
                                        normalize_catalog_search(&swap_en_to_ru(raw)),
                                        normalize_catalog_search(&swap_ru_to_en(raw)),
                                    ] {
                                        let trimmed = cand.trim();
                                        if !trimmed.is_empty() && !vars.iter().any(|v| v == trimmed) {
                                            vars.push(trimmed.to_owned());
                                        }
                                    }
                                    (!vars.is_empty()).then_some(vars)
                                })
                                .collect();
                            let catalog = Arc::clone(&self.bw_catalog);
                            let all_matching: Vec<_> = catalog
                                .filter(&role, &character)
                                .into_iter()
                                .filter(|it| {
                                    (self.bw_cat_filter == "all" || it.category == self.bw_cat_filter)
                                        && token_groups.iter().all(|vars| {
                                            vars.iter().any(|v| it.matches_search(v))
                                        })
                                })
                                .collect();

                            ui.horizontal(|ui| {
                                ui.label(text_semibold(lang.t("Библиотека иконок", "Icon Library"), 13.8, palette.text));
                                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                    let found_txt = if lang.is_en() {
                                        format!("Found: {}", all_matching.len())
                                    } else {
                                        format!("Найдено: {}", all_matching.len())
                                    };
                                    ui.label(RichText::new(found_txt).size(11.5).color(palette.muted));
                                });
                            });
                            ui.add_space(6.0);

                            let split_filters = ui.available_width() < 520.0;
                            ui.horizontal_wrapped(|ui| {
                                search_input(
                                    ui,
                                    &mut self.bw_search,
                                    lang.t("Поиск (RU / EN / редкость)...", "Search (EN / RU / rarity)..."),
                                    220.0,
                                );
                                if split_filters { ui.end_row(); }
                                segmented_str(
                                    ui,
                                    &mut self.bw_cat_filter,
                                    &[
                                        (lang.t("Все", "All"), "all"),
                                        (lang.t("Аддоны", "Add-ons"), "addons"),
                                        (lang.t("Предметы", "Items"), "items"),
                                        (lang.t("Поднош.", "Offerings"), "offerings"),
                                    ],
                                );
                            });
                            ui.add_space(8.0);

                            let used_in_right = (ui.cursor().top() - card_inner_top).max(0.0);
                            let grid_h = (card_inner_h - used_in_right - 14.0).max(110.0);
                            let mut toggle_id: Option<String> = None;
                            let prio_ranks: HashMap<&str, usize> = current_prios
                                .iter()
                                .enumerate()
                                .map(|(i, id)| (id.as_str(), i))
                                .collect();
                            list_box(ui, "lib_scroll", grid_h, grid_h, |ui| {
                                ui.with_layout(egui::Layout::left_to_right(egui::Align::Min).with_main_wrap(true), |ui| {
                                    ui.spacing_mut().item_spacing = Vec2::splat(6.0);
                                    ui.spacing_mut().button_padding = Vec2::splat(4.0);
                                    const TILE_SZ: f32 = 52.0;
                                    let vis_clip = ui.clip_rect().expand(140.0);
                                    for it in &all_matching {
                                        let prio_pos = prio_ranks.get(it.id.as_str()).copied();
                                        let selected = prio_pos.is_some();
                                        let border = if selected {
                                            Stroke::new(1.6_f32, palette.status_ok)
                                        } else {
                                            Stroke::NONE
                                        };
                                        let fill = if selected {
                                            palette.success_bg
                                        } else if palette.glass {
                                            Color32::from_rgba_premultiplied(24, 28, 36, 108)
                                        } else {
                                            palette.control
                                        };
                                        let next_tile = egui::Rect::from_min_size(ui.cursor().min, Vec2::splat(TILE_SZ));
                                        let near_viewport = vis_clip.intersects(next_tile);
                                        let lookup = if near_viewport {
                                            self.load_icon_texture_state(ctx, it)
                                        } else {
                                            match self.icon_textures.get(&it.id) {
                                                Some((Some(tex), _)) => crate::ui::IconTexLookup::Ready(tex),
                                                Some((None, _)) => crate::ui::IconTexLookup::Missing,
                                                None => crate::ui::IconTexLookup::Pending,
                                            }
                                        };
                                        let resp = match lookup {
                                            crate::ui::IconTexLookup::Ready(tex) => ui.add(
                                                egui::Button::image(
                                                    egui::Image::new(tex)
                                                        .fit_to_exact_size(Vec2::splat(44.0))
                                                        .corner_radius(5),
                                                )
                                                .min_size(Vec2::splat(TILE_SZ))
                                                .fill(fill)
                                                .stroke(border)
                                                .corner_radius(CornerRadius::same(R_NAV)),
                                            ),
                                            crate::ui::IconTexLookup::Pending => {
                                                // Exact matching 52x52 footprint avoids row reflow, scrollbar jumps,
                                                // and wide text-button flashes while icons decode progressively!
                                                let (r, resp) = ui.allocate_exact_size(Vec2::splat(TILE_SZ), egui::Sense::click());
                                                if near_viewport {
                                                    ui.painter().rect(
                                                        r,
                                                        CornerRadius::same(R_NAV),
                                                        fill,
                                                        border,
                                                        egui::StrokeKind::Inside,
                                                    );
                                                }
                                                resp
                                            }
                                            crate::ui::IconTexLookup::Missing => {
                                                let (r, resp) = ui.allocate_exact_size(Vec2::splat(TILE_SZ), egui::Sense::click());
                                                if near_viewport {
                                                    ui.painter().rect(
                                                        r,
                                                        CornerRadius::same(R_NAV),
                                                        fill,
                                                        border,
                                                        egui::StrokeKind::Inside,
                                                    );
                                                    let short: String = it.display_name_lang(lang).chars().take(5).collect();
                                                    ui.painter().text(
                                                        r.center(),
                                                        egui::Align2::CENTER_CENTER,
                                                        short,
                                                        egui::FontId::proportional(10.5),
                                                        palette.muted,
                                                    );
                                                }
                                                resp
                                            }
                                        };
                                        if let Some(rank_idx) = prio_pos {
                                            // Crisp #1/#2 rank pill on selected icon tiles so queue order is immediately clear
                                            let badge_text = format!("#{}", rank_idx + 1);
                                            let badge_w = if rank_idx + 1 >= 10 { 24.0 } else { 19.0 };
                                            let badge_rect = egui::Rect::from_min_size(
                                                resp.rect.min + Vec2::new(3.0, 3.0),
                                                Vec2::new(badge_w, 14.0),
                                            );
                                            let p = ui.painter();
                                            p.rect_filled(badge_rect, 4.0, palette.success_bg);
                                            p.text(
                                                badge_rect.center(),
                                                egui::Align2::CENTER_CENTER,
                                                badge_text,
                                                egui::FontId::monospace(9.5),
                                                palette.status_ok,
                                            );
                                        }
                                        if resp.clicked() {
                                            toggle_id = Some(it.id.clone());
                                        }
                                        resp.on_hover_ui(|ui| {
                                            let action_hint = if let Some(rank_idx) = prio_pos {
                                                if lang.is_en() {
                                                    format!("Priority #{} · click to remove", rank_idx + 1)
                                                } else {
                                                    format!("Приоритет #{} · клик — убрать из очереди", rank_idx + 1)
                                                }
                                            } else {
                                                lang.t("Клик — добавить в очередь", "Click to add to queue").to_owned()
                                            };
                                            let primary_name = it.display_name_lang(lang);
                                            let secondary_name = if lang.is_en() { it.name_ru.as_str() } else { it.name.as_str() };
                                            ui.label(RichText::new(format!("{} · {}", primary_name, it.rarity_label_lang(lang))).strong());
                                            if !secondary_name.is_empty() && secondary_name != primary_name {
                                                ui.label(RichText::new(secondary_name).size(11.5).color(palette.muted));
                                            }
                                            ui.label(RichText::new(action_hint).size(11.5).color(palette.status_ok));
                                            if !it.description.is_empty() {
                                                ui.add_space(2.0);
                                                ui.label(RichText::new(&it.description).size(11.5));
                                            }
                                        });
                                    }
                                });
                            });

                            if let Some(id) = toggle_id {
                                let mut s = self.shared.write_or_recover();
                                let ck = s.cfg.char_key();
                                let list = s.cfg.bw_priorities_by_char.entry(ck).or_default();
                                if let Some(pos) = list.iter().position(|x| x == &id) {
                                    list.remove(pos);
                                } else {
                                    list.push(id);
                                }
                                changed = true;
                            }
                        });
                    if let Some(slot) = right_glass {
                        if ui.is_rect_visible(right_card.response.rect) {
                            ui.painter().set(slot, crate::ui_kit::glass_surface(ui, right_card.response.rect, f32::from(R_CARD)));
                        }
                    }
                },
            );
        });

        if changed {
            self.mark_dirty();
        }
    }
}
