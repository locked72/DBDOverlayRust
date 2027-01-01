use crate::ui::*;

impl DbdSuiteApp {
    pub(in crate::ui) fn ui_map(&mut self, ctx: &egui::Context, ui: &mut egui::Ui) {
        let palette = ui_palette(ui);
        let lang = current_lang(ctx);
        page_header(
            ui,
            lang.t("Карта и коллауты", "Map & Callouts"),
            lang.t(
                "Автоматически показывает схему карты в матче — или выберите любую вручную",
                "Automatically shows match map callouts — or pick any map manually",
            ),
        );
        let mut changed = false;
        let mut pick_file: Option<String> = None;
        let mut pick_creator: Option<String> = None;
        let mut new_rotation: Option<i32> = None;
        let mut refresh_index = false;
        let mut start_bulk_creator: Option<String> = None;
        let mut trigger_builtin_ocr_dl = false;
        let mut trigger_browse_custom_dir = false;

        // Apply any asynchronously picked custom folder from native Windows folder dialog
        let picked_dir_id = egui::Id::new("map_custom_dir_picked");
        if let Some(picked) = ctx.data_mut(|d| {
            d.get_temp::<String>(picked_dir_id).map(|v| {
                d.remove::<String>(picked_dir_id);
                v
            })
        }) {
            let mut s = self.shared.write_or_recover();
            s.cfg.map_custom_dir = picked.clone();
            match s.map_catalog.load_custom_folder(std::path::Path::new(&picked)) {
                Ok(cnt) => {
                    if cnt > 0 {
                        s.cfg.map_creator = "Custom".into();
                    }
                    s.ocr_status = if lang.is_en() {
                        format!("Imported {cnt} custom callout maps")
                    } else {
                        format!("Импортировано {cnt} пользовательских схем карт")
                    };
                }
                Err(err) => {
                    s.ocr_status = err;
                }
            }
            changed = true;
        }

        // 1. Unified Top Control & Status Strip (single Enable toggle + status + Detect Now)
        let (
            rot_init,
            transp,
            preview_rot_key,
            preview_info,
            active_map_title,
            active_map_creator,
            rot_hk,
            next_creator_hk,
            active_creator,
            creator_chips,
            filtered,
            cur_fp,
            unavailable,
        ) = {
            let mut s = self.shared.write_or_recover();

            surface_card(ui, |ui| {
                let map_hk = s.cfg.hotkey("map_toggle").map(str::to_owned);
                let detect_lbl = s
                    .cfg
                    .action_label("map_detect_now", lang.t("Считать сейчас", "Detect Now"));
                let is_temp_hidden = s.cfg.map.enabled && s.cfg.map_hidden;
                let has_loaded_map = s.loaded_map.is_some();

                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing = Vec2::new(8.0, 6.0);
                    let mut map_en = s.cfg.map.enabled;
                    if crate::ui_kit::toggle_switch(ui, &mut map_en).changed() {
                        s.cfg.map.enabled = map_en;
                        if map_en {
                            s.cfg.map_hidden = false;
                            s.cfg.map_auto_hidden = false;
                            s.match_state.hidden_by_endgame_at = None;
                        }
                        changed = true;
                    }
                    ui.label(text_semibold(
                        lang.t("Оверлей карты", "Map Overlay"),
                        13.6,
                        palette.text,
                    ));
                    if let Some(ref hk) = map_hk {
                        kbd(ui, hk);
                    }
                    if is_temp_hidden {
                        ui.label(
                            RichText::new(lang.t("· скрыта", "· hidden"))
                                .size(11.6)
                                .color(palette.muted),
                        );
                        if primary_button(
                            ui,
                            lang.t("Показать карту", "Show Map"),
                            Vec2::new(0.0, 28.0),
                        )
                        .clicked()
                        {
                            s.cfg.map_hidden = false;
                            s.cfg.map_auto_hidden = false;
                            s.match_state.hidden_by_endgame_at = None;
                            changed = true;
                        }
                    } else if s.cfg.map.enabled
                        && secondary_button(
                            ui,
                            lang.t("Скрыть", "Hide"),
                            Vec2::new(0.0, 28.0),
                        )
                        .on_hover_text(lang.t(
                            "Временно скрыть карту до следующего показа или матча (автодетект продолжит работать)",
                            "Temporarily hide the map until shown again or next match (auto-detect stays active)",
                        ))
                        .clicked()
                    {
                        s.cfg.map_hidden = true;
                        s.cfg.map_auto_hidden = false;
                        s.match_state.hidden_by_endgame_at = None;
                        changed = true;
                    }
                    ui.add_space(4.0);
                    let detect_clicked = if s.cfg.map.enabled && !is_temp_hidden && !has_loaded_map {
                        primary_button(ui, &detect_lbl, Vec2::new(0.0, 28.0)).clicked()
                    } else {
                        secondary_button(ui, &detect_lbl, Vec2::new(0.0, 28.0)).clicked()
                    };
                    if detect_clicked {
                        s.request_manual_ocr(Instant::now());
                    }
                });

                ui.add_space(5.0);
                let (ocr_badge, dot_col, status_color) = if !s.ocr_initialized {
                    (
                        format!("OCR: [{}]", lang.t("инициализация…", "initializing…")),
                        palette.status_idle,
                        palette.secondary,
                    )
                } else if s.ocr_using_builtin {
                    (
                        format!(
                            "{}: [{}]",
                            lang.t("Встроенный OCR", "Built-in OCR"),
                            s.ocr_languages.join(", ")
                        ),
                        palette.status_ok,
                        palette.secondary,
                    )
                } else if s.ocr_builtin_supplement {
                    let native_str = s.effective_native_ocr_languages().join(", ");
                    (
                        format!(
                            "WinRT [{native_str}] + {} [ru, en]",
                            lang.t("Встроенный", "Built-in")
                        ),
                        palette.status_ok,
                        palette.secondary,
                    )
                } else if let crate::vision::BuiltinOcrStatus::Downloading { .. } =
                    s.ocr_builtin_status
                {
                    let native = s.effective_native_ocr_languages();
                    let label = if native.is_empty() {
                        format!("OCR: [{}]", lang.t("загрузка моделей…", "downloading models…"))
                    } else {
                        format!(
                            "WinRT [{}] + {}…",
                            native.join(", "),
                            lang.t("загрузка Встроенного OCR", "downloading Built-in OCR")
                        )
                    };
                    (label, palette.accent, palette.accent)
                } else if s.ocr_languages.is_empty() {
                    (
                        format!("Windows OCR: [{}]", lang.t("не установлен", "not installed")),
                        palette.status_warn,
                        palette.status_warn,
                    )
                } else {
                    (
                        format!(
                            "Windows OCR: [{}]",
                            s.effective_native_ocr_languages().join(", ")
                        ),
                        palette.status_ok,
                        palette.secondary,
                    )
                };
                let ocr_disp = crate::i18n::localize_status(&s.ocr_status, lang);
                let ocr_line = if ocr_disp.contains(&ocr_badge) {
                    ocr_disp
                } else {
                    format!("{ocr_disp}  ·  {ocr_badge}")
                };
                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing.x = 6.0;
                    status_dot(ui, dot_col);
                    ui.label(
                        RichText::new(ocr_line)
                            .size(11.5)
                            .color(status_color),
                    );
                });
                let ocr_mode = s.cfg.map_ocr_lang_mode;
                if super::draw_ocr_missing_banner(ui, &mut s, lang, Some(ocr_mode)) {
                    trigger_builtin_ocr_dl = true;
                }
            });

            // Snapshot map picker & preview state, then drop lock before rendering list/textures.
            let rot = s.cfg.map_rotation;
            let transp = s.cfg.map_transparent_style;
            let preview_rot_key = rot + if transp { 1000 } else { 0 };
            let active_map_title = s.loaded_map.as_ref().map(|m| m.title.clone());
            let active_map_creator = s
                .loaded_map
                .as_ref()
                .map(|m| m.creator.clone())
                .filter(|c| !c.trim().is_empty());
            let preview_info = s.loaded_map.as_ref().map(|map| {
                let (frame, next) = map.picture.playback(Instant::now());
                let need_rebuild = match &self.map_preview_tex {
                    Some((old_fp, old_md5, old_r, old_frame, _)) => {
                        old_fp != &map.file_path
                            || old_md5 != &map.md5
                            || *old_r != preview_rot_key
                            || *old_frame != frame
                    }
                    None => true,
                };
                let rgba = need_rebuild.then(|| map.picture.frame(frame).clone());
                (map.file_path.clone(), map.md5.clone(), frame, next, rgba)
            });

            let q_raw = self.map_search.trim();
            let active_creator = s.cfg.map_creator.clone();
            let creator_chips: Vec<(String, String)> = s
                .map_catalog
                .creators
                .iter()
                .map(|cr| {
                    let cnt = s.map_catalog.count_for_creator(cr);
                    let cached = *s.map_catalog.cached_counts.get(cr).unwrap_or(&0);
                    let lbl = if cached >= cnt && cnt > 0 {
                        format!("{cr} ({cnt} ✓)")
                    } else if cached > 0 && cached < cnt {
                        format!("{cr} ({cached}/{cnt})")
                    } else {
                        format!("{cr} ({cnt})")
                    };
                    (cr.clone(), lbl)
                })
                .collect();
            let filtered: Vec<(String, String, String)> = s
                .map_catalog
                .entries
                .iter()
                .filter(|e| {
                    if !q_raw.is_empty() {
                        search_text_matches_with_layout(&e.name_en, q_raw)
                            || search_text_matches_with_layout(&e.name_ru, q_raw)
                            || search_text_matches_with_layout(&e.realm, q_raw)
                            || search_text_matches_with_layout(&e.realm_ru, q_raw)
                            || search_text_matches_with_layout(&e.creator, q_raw)
                    } else {
                        e.creator == active_creator
                    }
                })
                .map(|e| {
                    (
                        e.file_path.clone(),
                        format!("{} ({})", e.realm, e.creator),
                        e.display_title_for(lang),
                    )
                })
                .collect();

            let cur_fp = s.cfg.map_last_key.clone();
            let unavailable = s.map_catalog.unschematized_maps_matching(q_raw);
            let rot_hk = s.cfg.hotkey("map_rotate").map(str::to_owned);
            let next_creator_hk = s.cfg.hotkey("map_next_creator").map(str::to_owned);
            (
                rot,
                transp,
                preview_rot_key,
                preview_info,
                active_map_title,
                active_map_creator,
                rot_hk,
                next_creator_hk,
                active_creator,
                creator_chips,
                filtered,
                cur_fp,
                unavailable,
            )
        };

        // 2. Immediately Above-the-Fold Interactive Map Workspace (Map Picker | Live Preview + Rotation)
        ui.add_space(12.0);
        glass_section(ui, "map_workspace");
        let mut rot = rot_init;
        let selected_creator_lbl = creator_chips
            .iter()
            .find(|(cr, _)| cr == &active_creator)
            .map(|(_, lbl)| lbl.as_str())
            .unwrap_or(active_creator.as_str());
        let workspace_card_h = 322.0;
        ui.columns(2, |cols| {
            surface_card(&mut cols[0], |ui| {
                ui.set_min_height(workspace_card_h);
                ui.horizontal(|ui| {
                    ui.set_min_height(26.0);
                    ui.label(text_semibold(
                        lang.t("Выбор карты", "Pick a Map"),
                        13.8,
                        palette.text,
                    ));
                    if !self.map_search.trim().is_empty() {
                        ui.label(
                            RichText::new(format!("· {}", filtered.len()))
                                .size(11.5)
                                .color(palette.muted),
                        );
                    }
                    let combo_avail = (ui.available_width() - 6.0).max(72.0);
                    let combo_w = combo_avail.min(188.0);
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        let combo = ui
                            .allocate_ui_with_layout(
                                Vec2::new(combo_w, 26.0),
                                egui::Layout::left_to_right(egui::Align::Center),
                                |ui| {
                                    egui::ComboBox::from_id_salt("map_creator_picker")
                                        .selected_text(selected_creator_lbl)
                                        .width(combo_w)
                                        .height(280.0)
                                        .truncate()
                                        .show_ui(ui, |ui| {
                                            let popup_w = combo_w.max(198.0);
                                            ui.set_min_width(popup_w);
                                            ui.set_max_width(popup_w);
                                            ui.spacing_mut().item_spacing.y = 2.0;
                                            for (cr, lbl) in &creator_chips {
                                                let sel = active_creator == *cr;
                                                if list_item_row(ui, sel, lbl, None).clicked() {
                                                    if !sel {
                                                        pick_creator = Some(cr.clone());
                                                    }
                                                    ui.memory_mut(|m| m.close_popup());
                                                }
                                            }
                                        })
                                },
                            )
                            .inner;
                        if palette.glass {
                            crate::glass_scene::control(ui, combo.response.rect, 8.0);
                        }
                        let tip = if let Some(ref hk) = next_creator_hk {
                            if lang.is_en() {
                                format!("{selected_creator_lbl} · Callout creator (cycle in-game: {hk})")
                            } else {
                                format!("{selected_creator_lbl} · Автор схем карт (смена в игре: {hk})")
                            }
                        } else {
                            selected_creator_lbl.to_owned()
                        };
                        combo.response.on_hover_text(tip);
                    });
                });
                ui.add_space(6.0);
                search_input(
                    ui,
                    &mut self.map_search,
                    lang.t("Поиск (EN / RU / автор)…", "Search (EN / RU / creator)…"),
                    ui.available_width(),
                );
                ui.add_space(8.0);
                list_box(ui, "map_list", 224.0, 224.0, |ui| {
                    ui.spacing_mut().item_spacing.y = 3.0;
                    for (fp, realm, disp) in &filtered {
                        let sel = cur_fp == *fp;
                        let resp = list_item_row(ui, sel, disp, Some(realm));
                        if resp.clicked() {
                            pick_file = Some(fp.clone());
                        }
                        resp.on_hover_ui(|ui| {
                            ui.label(disp);
                            ui.label(RichText::new(realm).size(11.0).color(palette.muted));
                        });
                    }
                    for title in &unavailable {
                        let unavail_suffix =
                            lang.t("схема пока недоступна", "map scheme unavailable yet");
                        ui.add_space(2.0);
                        ui.label(
                            RichText::new(format!("  {title} · {unavail_suffix}"))
                                .size(11.5)
                                .color(palette.muted),
                        );
                    }
                    if filtered.is_empty() && unavailable.is_empty() {
                        ui.add_space(24.0);
                        ui.vertical_centered(|ui| {
                            let empty_msg = if self.map_search.trim().is_empty() {
                                lang.t(
                                    "У этого автора пока нет схем — выберите другого автора выше.",
                                    "No schemes for this creator yet — pick another creator above.",
                                )
                            } else {
                                lang.t(
                                    "Ничего не найдено по запросу.",
                                    "No matching maps found.",
                                )
                            };
                            ui.label(RichText::new(empty_msg).size(12.0).color(palette.muted));
                        });
                    }
                });
            });

            surface_card(&mut cols[1], |ui| {
                ui.set_min_height(workspace_card_h);
                let preview_heading = active_map_title
                    .as_deref()
                    .filter(|t| !t.trim().is_empty())
                    .unwrap_or_else(|| lang.t("Предпросмотр карты", "Map Preview"));
                ui.horizontal(|ui| {
                    ui.set_min_height(26.0);
                    if let Some(ref cr) = active_map_creator {
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            ui.label(RichText::new(cr).size(11.3).color(palette.muted));
                            ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                                ui.add(
                                    egui::Label::new(text_semibold(
                                        preview_heading,
                                        13.8,
                                        palette.text,
                                    ))
                                    .truncate(),
                                );
                            });
                        });
                    } else {
                        ui.add(
                            egui::Label::new(text_semibold(preview_heading, 13.8, palette.text))
                                .truncate(),
                        );
                    }
                });
                ui.add_space(6.0);

                // Fixed-height preview well so both columns stay visually balanced above the fold.
                // When the rotation footer wraps onto 2 rows at narrow widths, trim 28px of vertical
                // slack from the preview well so both cards still align to identical bottom edges.
                let hk_est = rot_hk
                    .as_ref()
                    .map_or(0.0, |h| h.chars().count() as f32 * 6.5 + 18.0);
                let need_single_w =
                    56.0 + hk_est + 150.0 + if rot != 0 { 28.0 } else { 0.0 } + 16.0;
                let single_row_rot = ui.available_width() >= need_single_w;
                let preview_well_h = if single_row_rot { 244.0 } else { 214.0 };
                let preview_img_max_h = preview_well_h - 12.0;
                ui.allocate_ui_with_layout(
                    Vec2::new(ui.available_width(), preview_well_h),
                    egui::Layout::centered_and_justified(egui::Direction::TopDown),
                    |ui| {
                        if let Some((fp, md5, frame, next, rebuild_rgba)) = preview_info {
                            if let Some(next) = next {
                                if crate::ui::ui_visible_for_repaint() {
                                    ctx.request_repaint_after(next);
                                }
                            }
                            if let Some(rgba) = rebuild_rgba {
                                // Preserve aspect ratio within 340x340 using the same cutout-first + premultiplied
                                // downscale pipeline as the live Mini-Map and Tactical Map overlays.
                                let (sw, sh) = (rgba.width().max(1), rgba.height().max(1));
                                let k = (340.0 / sw as f32).min(340.0 / sh as f32).min(1.0);
                                let tw = ((sw as f32 * k).round() as u32).max(1);
                                let th = ((sh as f32 * k).round() as u32).max(1);
                                let thumb = crate::map_overlay::prepare_map_image(
                                    &rgba, tw, th, rot, transp,
                                );
                                let ci = ColorImage::from_rgba_unmultiplied(
                                    [thumb.width() as usize, thumb.height() as usize],
                                    thumb.as_raw(),
                                );
                                let tex = match self.map_preview_tex.take() {
                                    Some((_, _, _, _, mut tex)) if tex.size() == ci.size => {
                                        tex.set(ci, egui::TextureOptions::LINEAR);
                                        tex
                                    }
                                    _ => ctx.load_texture(
                                        "active_map_preview",
                                        ci,
                                        egui::TextureOptions::LINEAR,
                                    ),
                                };
                                self.map_preview_tex =
                                    Some((fp, md5, preview_rot_key, frame, tex));
                            }
                            if let Some((_, _, _, _, ref tex)) = self.map_preview_tex {
                                let sz = tex.size_vec2();
                                let max_w = ui.available_width().min(290.0);
                                let k = (max_w / sz.x).min(preview_img_max_h / sz.y).min(1.0);
                                ui.add(egui::Image::new(tex).fit_to_exact_size(sz * k));
                            }
                        } else {
                            self.map_preview_tex = None;
                            ui.label(
                                RichText::new(lang.t(
                                    "Выберите карту слева — она загрузится и появится в оверлее.",
                                    "Pick a map on the left to load and display it in the overlay.",
                                ))
                                .size(12.2)
                                .color(palette.muted),
                            );
                        }
                    },
                );

                row_divider(ui);
                // Live rotation control right beneath the preview so rotation feedback is instant.
                // Wrap cleanly onto 2 lines when narrow + non-zero rotation or long custom hotkey
                // so the reset button and segments never crowd or overlap the hotkey badge.
                if single_row_rot {
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 6.0;
                        ui.label(text_medium(
                            lang.t("Поворот", "Rotate"),
                            12.4,
                            palette.secondary,
                        ));
                        if let Some(ref hk) = rot_hk {
                            kbd(ui, hk);
                        }
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            ui.spacing_mut().item_spacing.x = 4.0;
                            if compact_segmented(
                                ui,
                                &mut rot,
                                &[("0°", 0), ("90°", 90), ("180°", 180), ("270°", 270)],
                            ) | reset_value_button(ui, &mut rot, 0, "0°")
                            {
                                new_rotation = Some(rot);
                            }
                        });
                    });
                } else {
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 6.0;
                        ui.label(text_medium(
                            lang.t("Поворот", "Rotate"),
                            12.4,
                            palette.secondary,
                        ));
                        if let Some(ref hk) = rot_hk {
                            kbd(ui, hk);
                        }
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if reset_value_button(ui, &mut rot, 0, "0°") {
                                new_rotation = Some(rot);
                            }
                        });
                    });
                    ui.add_space(4.0);
                    ui.horizontal(|ui| {
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if compact_segmented(
                                ui,
                                &mut rot,
                                &[("0°", 0), ("90°", 90), ("180°", 180), ("270°", 270)],
                            ) {
                                new_rotation = Some(rot);
                            }
                        });
                    });
                }
            });
        });

        // 3. Streamlined Display & Auto-Detect Settings + Progressive Disclosure
        {
            let mut s = self.shared.write_or_recover();
            if let Some(cr) = pick_creator.take() {
                select_map_creator(&self.shared, &mut s, cr);
                changed = true;
            }
            if let Some(r) = new_rotation.take() {
                s.cfg.map_rotation = r;
                changed = true;
            }

            ui.add_space(14.0);
            let force_open_ocr = has_glass_section_request(ctx, &["map_display"]);
            glass_section(ui, "map_display");
            section_label(ui, lang.t("ОТОБРАЖЕНИЕ И АВТОДЕТЕКТ", "DISPLAY & AUTO-DETECT"));
            settings_group(ui, |ui| {
                changed |= setting_toggle_row_recommended_reset(
                    ui,
                    lang.t("Автодетект карты (WinRT OCR)", "Map Auto-Detect (WinRT OCR)"),
                    lang.t("Рекомендуется", "Recommended"),
                    Some(lang.t(
                        "Автоматически определяет карту при загрузке матча",
                        "Automatically identifies the map during match loading",
                    )),
                    None,
                    &mut s.cfg.map_auto_detect,
                    true,
                );
                row_divider(ui);
                changed |= setting_toggle_row_recommended_reset(
                    ui,
                    lang.t("Авто-скрыть в эндгейме", "Auto-hide on Endgame"),
                    lang.t("Рекомендуется", "Recommended"),
                    Some(lang.t(
                        "Скрывает схему при появлении кнопки ПРОДОЛЖИТЬ / CONTINUE",
                        "Hides the map when the CONTINUE endgame button appears",
                    )),
                    None,
                    &mut s.cfg.map_auto_hide_endgame,
                    true,
                );
                row_divider(ui);
                setting_row(
                    ui,
                    lang.t("Стиль отображения карты", "Map Render Style"),
                    Some(lang.t(
                        "Прозрачный режим вырезает внешний фон схемы и оставляет чистые коллауты",
                        "Transparent mode strips the outer backdrop canvas for clean floating callouts",
                    )),
                    None,
                    |ui| {
                        changed |= segmented(
                            ui,
                            &mut s.cfg.map_transparent_style,
                            &[
                                (lang.t("Оригинал", "Original"), false),
                                (lang.t("Прозрачный", "Transparent"), true),
                            ],
                        );
                        changed |= reset_value_button(
                            ui,
                            &mut s.cfg.map_transparent_style,
                            false,
                            lang.t("Оригинал", "Original"),
                        );
                    },
                );
                row_divider(ui);
                setting_row(ui, lang.t("Угол экрана", "Screen Corner"), None, None, |ui| {
                    changed |= segmented(
                        ui,
                        &mut s.cfg.map_corner_preset,
                        &[
                            (lang.t("Свободно", "Free"), 0),
                            (lang.t("Лев. верх", "Top-Left"), 1),
                            (lang.t("Прав. верх", "Top-Right"), 2),
                            (lang.t("Лев. низ", "Bottom-Left"), 3),
                            (lang.t("Прав. низ", "Bottom-Right"), 4),
                        ],
                    );
                    changed |= reset_value_button(
                        ui,
                        &mut s.cfg.map_corner_preset,
                        1,
                        lang.t("Лев. верх", "Top-Left"),
                    );
                });
                row_divider(ui);
                setting_row(ui, lang.t("Масштаб", "Scale"), None, None, |ui| {
                    changed |= clean_slider(ui, &mut s.cfg.map.scale, 50..=180, "%", 160.0);
                    changed |= reset_value_button(ui, &mut s.cfg.map.scale, 100, "100%");
                });
                row_divider(ui);
                setting_row(ui, lang.t("Непрозрачность", "Opacity"), None, None, |ui| {
                    changed |= clean_slider(ui, &mut s.cfg.map.opacity, 30..=100, "%", 160.0);
                    changed |= reset_value_button(ui, &mut s.cfg.map.opacity, 92, "92%");
                });
                row_divider(ui);

                let ocr_lang_lbl = match s.cfg.map_ocr_lang_mode {
                    1 => "RU + EN",
                    2 => "EN",
                    3 => "RU",
                    _ => lang.t("Все", "All"),
                };
                let adv_detect_summary = format!(
                    "Tab: {} · {}: {} · OCR: {}",
                    if s.cfg.map_detect_on_tab {
                        lang.t("Вкл", "On")
                    } else {
                        lang.t("Выкл", "Off")
                    },
                    lang.t("Авто-показ", "Auto-show"),
                    if s.cfg.map_auto_show_on_detect {
                        lang.t("Вкл", "On")
                    } else {
                        lang.t("Выкл", "Off")
                    },
                    ocr_lang_lbl,
                );
                disclosure_row(
                    ui,
                    "map_autodetect_adv",
                    lang.t("Тонкая настройка автодетекта и OCR", "Auto-detect & OCR fine-tuning"),
                    Some(&adv_detect_summary),
                    false,
                    force_open_ocr,
                    |ui| {
                        changed |= setting_toggle_row_reset(
                            ui,
                            lang.t("Определять карту по Tab", "Detect Map on Tab"),
                            Some(lang.t(
                                "Считывает название из меню матча",
                                "Reads map title from the in-match Tab screen",
                            )),
                            None,
                            &mut s.cfg.map_detect_on_tab,
                            true,
                        );
                        row_divider(ui);
                        changed |= setting_toggle_row_reset(
                            ui,
                            lang.t("Авто-показать при новой карте", "Auto-show on New Map"),
                            Some(lang.t(
                                "Автоматически показывает оверлей при определении новой карты",
                                "Automatically reveals the overlay when the next match map is detected",
                            )),
                            None,
                            &mut s.cfg.map_auto_show_on_detect,
                            true,
                        );
                        row_divider(ui);
                        setting_row(ui, lang.t("Языки OCR", "OCR Languages"), None, None, |ui| {
                            changed |= segmented(
                                ui,
                                &mut s.cfg.map_ocr_lang_mode,
                                &[(lang.t("Все", "All"), 0), ("RU + EN", 1), ("EN", 2), ("RU", 3)],
                            );
                            changed |= reset_value_button(
                                ui,
                                &mut s.cfg.map_ocr_lang_mode,
                                0,
                                lang.t("Все", "All"),
                            );
                        });
                    },
                );
            });

            // 4. Compact Map Creators, Offline Cache & Expandable Custom Folder / Auto-Detect Filter
            ui.add_space(14.0);
            let force_open_creators = has_glass_section_request(ctx, &["map_creators"]);
            glass_section(ui, "map_creators");
            section_label(
                ui,
                lang.t("АВТОРЫ СХЕМ И ОФФЛАЙН-КЭШ", "MAP CREATORS & OFFLINE CACHE"),
            );
            settings_group(ui, |ui| {
                let cur_cr = s.cfg.map_creator.clone();
                let cr_total = s.map_catalog.count_for_creator(&cur_cr);
                let cr_cached = *s.map_catalog.cached_counts.get(&cur_cr).unwrap_or(&0);
                let cat_status_raw = if let Some(sync) = &s.map_index_status {
                    format!("{} · {sync}", s.map_catalog.status)
                } else {
                    s.map_catalog.status.clone()
                };
                let cat_status = crate::i18n::localize_status(&cat_status_raw, lang);

                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing = Vec2::new(8.0, 6.0);
                    if s.bulk_dl.active {
                        let d = s.bulk_dl.done.load(Ordering::Relaxed);
                        let e = s.bulk_dl.errors.load(Ordering::Relaxed);
                        let tot = s.bulk_dl.total.max(1);
                        let frac = (d as f32 / tot as f32).clamp(0.0, 1.0);
                        let bar_txt = if lang.is_en() {
                            format!("{}: {} / {} (errors: {})", s.bulk_dl.creator, d, tot, e)
                        } else {
                            format!("{}: {} / {} (ошибок: {})", s.bulk_dl.creator, d, tot, e)
                        };
                        ui.add(
                            egui::ProgressBar::new(frac)
                                .desired_width(240.0)
                                .text(bar_txt),
                        );
                        if danger_button(ui, lang.t("Отмена", "Cancel"), Vec2::new(0.0, 26.0))
                            .clicked()
                        {
                            s.bulk_dl.cancel.store(true, Ordering::Relaxed);
                            s.bulk_dl.active = false;
                            s.ocr_status = "Скачивание отменено".into();
                        }
                    } else if cr_cached >= cr_total && cr_total > 0 {
                        let cached_lbl = if lang.is_en() {
                            format!("All {} maps by {} cached offline", cr_total, cur_cr)
                        } else {
                            format!("Все {} карт {} в оффлайн-кэше", cr_total, cur_cr)
                        };
                        let btn = egui::Button::new(text_medium(
                            &cached_lbl,
                            12.0,
                            palette.success_text,
                        ))
                        .fill(palette.success_bg)
                        .stroke(Stroke::new(1.0_f32, palette.success_border))
                        .corner_radius(CornerRadius::same(R_CONTROL))
                        .min_size(Vec2::new(0.0, 28.0));
                        if ui.add(btn).clicked() {
                            start_bulk_creator = Some(cur_cr);
                        }
                    } else {
                        let dl_lbl = if lang.is_en() {
                            format!("Download {} offline ({}/{})", cur_cr, cr_cached, cr_total)
                        } else {
                            format!("Скачать {} оффлайн ({}/{})", cur_cr, cr_cached, cr_total)
                        };
                        if secondary_button(ui, &dl_lbl, Vec2::new(0.0, 28.0)).clicked()
                            && cr_total > 0
                        {
                            start_bulk_creator = Some(cur_cr);
                        }
                    }
                    if secondary_button(
                        ui,
                        lang.t("Обновить список с GitHub", "Refresh GitHub List"),
                        Vec2::new(0.0, 28.0),
                    )
                    .clicked()
                    {
                        refresh_index = true;
                        s.ocr_status = lang
                            .t(
                                "Обновляю список карт с LucaFontanot и hens333.com...",
                                "Refreshing map list from LucaFontanot & hens333.com...",
                            )
                            .into();
                    }
                });
                ui.add_space(4.0);
                ui.label(RichText::new(&cat_status).size(11.2).color(palette.muted));

                row_divider(ui);
                let has_custom_filter = !s.cfg.map_autodetect_creators.is_empty();
                let has_custom_dir = !s.cfg.map_custom_dir.trim().is_empty();
                let custom_maps_loaded = s.map_catalog.count_for_creator("Custom") > 0;
                let sources_summary = if custom_maps_loaded {
                    lang.t("Своя папка подключена", "Custom folder active").to_owned()
                } else if has_custom_dir {
                    lang.t("Указан путь", "Path configured").to_owned()
                } else if has_custom_filter {
                    s.cfg.map_autodetect_creators.join(", ")
                } else {
                    lang.t("Все авторы", "All creators").to_owned()
                };
                disclosure_row(
                    ui,
                    "map_creators_custom",
                    lang.t(
                        "Фильтр автодетекта по авторам и своя папка схем",
                        "Auto-detect creator filter & custom map folder",
                    ),
                    Some(&sources_summary),
                    has_custom_dir || has_custom_filter || custom_maps_loaded,
                    force_open_creators,
                    |ui| {
                        ui.label(
                            RichText::new(lang.t(
                                "Автодетект от авторов (по умолчанию — все)",
                                "Auto-detect creators (default: all)",
                            ))
                            .size(12.0)
                            .color(palette.secondary),
                        );
                        ui.add_space(4.0);
                        ui.horizontal_wrapped(|ui| {
                            let all_mode = s.cfg.map_autodetect_creators.is_empty();
                            if filter_chip(ui, all_mode, lang.t("Все авторы", "All Creators"))
                                .clicked()
                            {
                                s.cfg.map_autodetect_creators.clear();
                                changed = true;
                            }
                            let creators_ad = s.map_catalog.creators.clone();
                            for cr in creators_ad {
                                let checked =
                                    s.cfg.map_autodetect_creators.iter().any(|c| c == &cr);
                                if filter_chip(ui, !all_mode && checked, &cr).clicked() {
                                    if all_mode {
                                        s.cfg.map_autodetect_creators = vec![cr];
                                    } else if checked {
                                        s.cfg.map_autodetect_creators.retain(|c| c != &cr);
                                    } else {
                                        s.cfg.map_autodetect_creators.push(cr);
                                    }
                                    changed = true;
                                }
                            }
                        });

                        row_divider(ui);
                        ui.label(text_medium(
                            lang.t(
                                "Своя локальная папка схем (Custom)",
                                "Local Custom Callout Folder",
                            ),
                            12.4,
                            palette.text,
                        ));
                        ui.label(
                            RichText::new(lang.t(
                                "Импортируйте папку с PNG/WEBP/JPG картами (плоскую или <Реалм>/<Карта>.png) — автодетект OCR также работает",
                                "Import a local folder of PNG/WEBP/JPG callout maps (flat or <Realm>/<Map>.png) — OCR auto-detect works too",
                            ))
                            .size(11.2)
                            .color(palette.muted),
                        );
                        ui.add_space(5.0);
                        ui.horizontal_wrapped(|ui| {
                            ui.spacing_mut().item_spacing = Vec2::new(6.0, 6.0);
                            let w = (ui.available_width() - 260.0).clamp(150.0, 340.0);
                            changed |= styled_text_input(
                                ui,
                                &mut s.cfg.map_custom_dir,
                                lang.t("Путь к папке со схемами…", "Path to custom callouts folder…"),
                                w,
                                28.0,
                                false,
                                None,
                            )
                            .changed();
                            if secondary_button(ui, lang.t("Обзор…", "Browse…"), Vec2::new(0.0, 28.0))
                                .clicked()
                            {
                                trigger_browse_custom_dir = true;
                            }
                            if primary_button(ui, lang.t("Загрузить", "Import"), Vec2::new(0.0, 28.0))
                                .clicked()
                            {
                                let p = s.cfg.map_custom_dir.trim().to_owned();
                                if !p.is_empty() {
                                    match s
                                        .map_catalog
                                        .load_custom_folder(std::path::Path::new(&p))
                                    {
                                        Ok(cnt) => {
                                            if cnt > 0 {
                                                s.cfg.map_creator = "Custom".into();
                                            }
                                            s.ocr_status = if lang.is_en() {
                                                format!("Imported {cnt} custom callout maps")
                                            } else {
                                                format!(
                                                    "Импортировано {cnt} пользовательских схем карт"
                                                )
                                            };
                                            changed = true;
                                        }
                                        Err(err) => {
                                            s.ocr_status = err;
                                        }
                                    }
                                }
                            }
                            if !s.cfg.map_custom_dir.trim().is_empty()
                                && secondary_button(
                                    ui,
                                    lang.t("Очистить", "Clear"),
                                    Vec2::new(0.0, 28.0),
                                )
                                .clicked()
                            {
                                s.cfg.map_custom_dir.clear();
                                s.map_catalog.clear_custom_folder();
                                if s.loaded_map
                                    .as_ref()
                                    .is_some_and(|m| m.creator == "Custom")
                                {
                                    s.loaded_map = None;
                                    s.map_requests.invalidate();
                                    s.overlays_dirty = true;
                                }
                                if s.cfg.map_creator == "Custom" {
                                    s.cfg.map_creator = "Hens333".into();
                                }
                                changed = true;
                            }
                        });
                    },
                );
            });
        }

        if trigger_browse_custom_dir {
            let ctx_b = ctx.clone();
            let title = lang
                .t(
                    "Выберите папку с пользовательскими схемами карт",
                    "Select Custom Callouts Folder",
                )
                .to_owned();
            std::thread::spawn(move || {
                if let Some(dir) = super::browse_local_folder(&title) {
                    ctx_b.data_mut(|d| {
                        d.insert_temp(
                            egui::Id::new("map_custom_dir_picked"),
                            dir.to_string_lossy().to_string(),
                        );
                    });
                    ctx_b.request_repaint();
                }
            });
        }
        if refresh_index {
            refresh_map_index(&self.shared, true);
        }
        if let Some(creator) = start_bulk_creator {
            let entries = self
                .shared
                .read_or_recover()
                .map_catalog
                .entries_for_creator(&creator);
            let total = entries.len();
            if total > 0 {
                let done = Arc::new(AtomicUsize::new(0));
                let errors = Arc::new(AtomicUsize::new(0));
                let cancel = Arc::new(AtomicBool::new(false));
                let my_run_id = {
                    let mut s = self.shared.write_or_recover();
                    s.bulk_dl.cancel.store(true, Ordering::Relaxed);
                    let next_id = s.bulk_dl.run_id.wrapping_add(1).max(1);
                    s.bulk_dl = BulkDownloadState {
                        run_id: next_id,
                        active: true,
                        creator: creator.clone(),
                        done: done.clone(),
                        errors: errors.clone(),
                        total,
                        cancel: cancel.clone(),
                    };
                    s.ocr_status = format!(
                        "Скачиваю все {} карт автора {} в оффлайн-кэш...",
                        total, creator
                    );
                    next_id
                };
                let sh = self.shared.clone();
                std::thread::spawn(move || {
                    crate::set_background_thread_priority(true);
                    let queue = Arc::new(Mutex::new(entries));
                    let mut handles = Vec::new();
                    for _ in 0..4 {
                        let q = queue.clone();
                        let d = done.clone();
                        let e = errors.clone();
                        let c = cancel.clone();
                        handles.push(std::thread::spawn(move || {
                            crate::set_background_thread_priority(true);
                            loop {
                                if c.load(Ordering::Relaxed) {
                                    break;
                                }
                                let next = { q.lock_or_recover().pop() };
                                let Some(entry) = next else { break };
                                if MapCatalog::download_or_cached_map(&entry).is_err() {
                                    e.fetch_add(1, Ordering::Relaxed);
                                }
                                d.fetch_add(1, Ordering::Relaxed);
                                crate::ui::notify_ui_repaint_if_visible();
                            }
                        }));
                    }
                    for h in handles {
                        let _ = h.join();
                    }
                    let d_final = done.load(Ordering::Relaxed);
                    let e_final = errors.load(Ordering::Relaxed);
                    let cancelled = cancel.load(Ordering::Relaxed);
                    let cached_files = MapCatalog::scan_cached_map_files();
                    let mut s = sh.write_or_recover();
                    s.map_catalog.apply_cached_map_files(&cached_files);
                    if s.bulk_dl.run_id == my_run_id {
                        s.bulk_dl.active = false;
                        s.ocr_status = if cancelled {
                            format!("Скачивание отменено ({}/{})", d_final, total)
                        } else if e_final == 0 {
                            format!("Готово! Все {} карт {} сохранены оффлайн", d_final, creator)
                        } else {
                            format!(
                                "Скачано {}/{} карт {} (ошибок: {})",
                                d_final.saturating_sub(e_final),
                                total,
                                creator,
                                e_final
                            )
                        };
                    }
                    drop(s);
                    crate::ui::notify_ui_repaint_if_visible();
                });
            }
        }
        if trigger_builtin_ocr_dl {
            SharedRuntime::start_builtin_ocr_download_bg(&self.shared, ctx, true);
        }
        if let Some(fp) = pick_file {
            self.select_map_async(fp);
            changed = true;
        }
        if changed {
            self.mark_dirty();
        }
    }
}
