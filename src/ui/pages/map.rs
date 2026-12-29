use crate::ui::*;

impl DbdSuiteApp {
    pub(in crate::ui) fn ui_map(&mut self, ctx: &egui::Context, ui: &mut egui::Ui) {
        let palette = ui_palette(ui);
        let lang = current_lang(ctx);
        let mut open_hud_editor = false;
        if !palette.overlay_tools {
            page_header(
                ui,
                lang.t("Карта и коллауты", "Map & Callouts"),
                lang.t(
                    "Схемы LucaFontanot + hens333.com с автодетектом через WinRT OCR",
                    "LucaFontanot + hens333.com callout maps with WinRT OCR auto-detection",
                ),
            );
        }
        let mut changed = false;
        let mut pick_file: Option<String> = None;
        let mut refresh_index = false;
        let mut start_bulk_creator: Option<String> = None;
        let mut trigger_builtin_ocr_dl = false;
        let mut trigger_browse_custom_dir = false;

        // Apply any asynchronously picked custom folder from native Windows folder dialog
        let picked_dir_id = egui::Id::new("map_custom_dir_picked");
        if let Some(picked) = ctx.data_mut(|d| d.get_temp::<String>(picked_dir_id).map(|v| {
            d.remove::<String>(picked_dir_id);
            v
        })) {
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

        {
            let mut s = self.shared.write_or_recover();

            if palette.overlay_tools {
                let locked = !s.any_edit_mode();
                let hero = overlay_tools_hero_card(
                    ui,
                    lang.t("КАРТА И КОЛЛАУТЫ", "MAP & CALLOUTS OVERLAY"),
                    Some("AUTO"),
                    Some((&mut s.cfg.map.scale, 50..=180)),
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

            // Status & quick actions bar
            surface_card(ui, |ui| {
                ui.horizontal_wrapped(|ui| {
                    let is_currently_hidden = !s.cfg.map.enabled || s.cfg.map_hidden;
                    let hide_clicked = if is_currently_hidden {
                        primary_button(ui, &s.cfg.action_label("map_toggle", lang.t("Показать карту", "Show Map")), Vec2::new(0.0, 28.0)).clicked()
                    } else {
                        secondary_button(ui, &s.cfg.action_label("map_toggle", lang.t("Скрыть карту", "Hide Map")), Vec2::new(0.0, 28.0)).clicked()
                    };
                    if hide_clicked {
                        if !s.cfg.map.enabled {
                            s.cfg.map.enabled = true;
                            s.cfg.map_hidden = false;
                        } else {
                            s.cfg.map_hidden = !s.cfg.map_hidden;
                        }
                        s.cfg.map_auto_hidden = false;
                        s.match_state.hidden_by_endgame_at = None;
                        changed = true;
                    }
                    if secondary_button(ui, &s.cfg.action_label("map_detect_now", lang.t("Считать сейчас", "Detect Now")), Vec2::new(0.0, 28.0)).clicked() {
                        s.request_manual_ocr(Instant::now());
                    }
                    if secondary_button(ui, lang.t("Обновить индекс с GitHub", "Refresh GitHub Index"), Vec2::new(0.0, 28.0)).clicked() {
                        refresh_index = true;
                        s.ocr_status = lang.t(
                            "Обновляю список карт с LucaFontanot и hens333.com...",
                            "Refreshing map list from LucaFontanot & hens333.com...",
                        ).into();
                    }
                });

                ui.add_space(6.0);
                let (ocr_label, langs_str, status_color) = if !s.ocr_initialized {
                    (
                        "OCR",
                        lang.t("инициализация...", "initializing...").to_string(),
                        palette.secondary,
                    )
                } else if s.ocr_using_builtin {
                    (
                        lang.t("Встроенный OCR", "Built-in OCR"),
                        s.ocr_languages.join(", "),
                        palette.secondary,
                    )
                } else if let crate::vision::BuiltinOcrStatus::Downloading { .. } =
                    s.ocr_builtin_status
                {
                    (
                        "OCR",
                        lang.t("загрузка моделей...", "downloading models...").to_string(),
                        palette.accent,
                    )
                } else if s.ocr_languages.is_empty() {
                    (
                        "Windows OCR",
                        lang.t("не установлен", "not installed").to_string(),
                        palette.status_warn,
                    )
                } else {
                    ("Windows OCR", s.ocr_languages.join(", "), palette.secondary)
                };
                let ocr_disp = crate::i18n::localize_status(&s.ocr_status, lang);
                ui.label(
                    RichText::new(format!("{}  ·  {}: [{}]", ocr_disp, ocr_label, langs_str))
                        .size(11.5)
                        .color(status_color),
                );
                let ocr_mode = s.cfg.map_ocr_lang_mode;
                if super::draw_ocr_missing_banner(ui, &mut s, lang, Some(ocr_mode)) {
                    trigger_builtin_ocr_dl = true;
                }
            });

            ui.add_space(14.0);
            glass_section(ui, "map_display");
            section_label(ui, lang.t("ОТОБРАЖЕНИЕ И АВТОДЕТЕКТ", "DISPLAY & AUTO-DETECT"));
            settings_group(ui, |ui| {
                let mut map_en = s.cfg.map.enabled;
                if setting_toggle_row(
                    ui,
                    lang.t("Включить оверлей карты", "Enable Map Overlay"),
                    None,
                    s.cfg.hotkey("map_toggle").map(str::to_owned).as_deref(),
                    &mut map_en,
                ) {
                    s.cfg.map.enabled = map_en;
                    if map_en {
                        s.cfg.map_hidden = false;
                        s.cfg.map_auto_hidden = false;
                        s.match_state.hidden_by_endgame_at = None;
                    }
                    changed = true;
                }
                row_divider(ui);
                changed |= setting_toggle_row_recommended_reset(
                    ui,
                    lang.t("Автодетект карты (WinRT OCR)", "Map Auto-Detect (WinRT OCR)"),
                    lang.t("Рекомендуется", "Recommended"),
                    Some(lang.t("Автоматически определяет карту при загрузке матча", "Automatically identifies the map during match loading")),
                    None,
                    &mut s.cfg.map_auto_detect,
                    true,
                );
                row_divider(ui);
                changed |= setting_toggle_row_reset(
                    ui,
                    lang.t("Определять карту по Tab", "Detect Map on Tab"),
                    Some(lang.t("Считывает название из меню матча", "Reads map title from the in-match Tab screen")),
                    None,
                    &mut s.cfg.map_detect_on_tab,
                    true,
                );
                row_divider(ui);
                changed |= setting_toggle_row_reset(
                    ui,
                    lang.t("Авто-показать при новой карте", "Auto-show on New Map"),
                    Some(lang.t("Автоматически показывает оверлей при определении новой карты", "Automatically reveals the overlay when the next match map is detected")),
                    None,
                    &mut s.cfg.map_auto_show_on_detect,
                    true,
                );
                row_divider(ui);
                changed |= setting_toggle_row_recommended_reset(
                    ui,
                    lang.t("Авто-скрыть в эндгейме", "Auto-hide on Endgame"),
                    lang.t("Рекомендуется", "Recommended"),
                    Some(lang.t("Скрывает схему при появлении кнопки ПРОДОЛЖИТЬ / CONTINUE", "Hides the map when the CONTINUE endgame button appears")),
                    None,
                    &mut s.cfg.map_auto_hide_endgame,
                    true,
                );
                row_divider(ui);
                changed |= setting_toggle_row_reset(
                    ui,
                    lang.t("Подпись названия на оверлее", "Show Map Title Bar"),
                    None,
                    None,
                    &mut s.cfg.map_show_title,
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
                setting_row(
                    ui,
                    lang.t("Языки OCR", "OCR Languages"),
                    None,
                    None,
                    |ui| {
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
                    },
                );
                row_divider(ui);
                setting_row(ui, lang.t("Поворот схемы", "Map Rotation"), None, s.cfg.hotkey("map_rotate").map(str::to_owned).as_deref(), |ui| {
                    changed |= segmented(
                        ui,
                        &mut s.cfg.map_rotation,
                        &[("0°", 0), ("90°", 90), ("180°", 180), ("270°", 270)],
                    );
                    changed |= reset_value_button(ui, &mut s.cfg.map_rotation, 0, "0°");
                });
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
                if !palette.overlay_tools {
                    row_divider(ui);
                    setting_row(ui, lang.t("Масштаб", "Scale"), None, None, |ui| {
                        changed |= clean_slider(ui, &mut s.cfg.map.scale, 50..=180, "%", 160.0);
                        changed |= reset_value_button(ui, &mut s.cfg.map.scale, 100, "100%");
                    });
                }
                row_divider(ui);
                setting_row(ui, lang.t("Непрозрачность", "Opacity"), None, None, |ui| {
                    changed |= clean_slider(ui, &mut s.cfg.map.opacity, 30..=100, "%", 160.0);
                    changed |= reset_value_button(ui, &mut s.cfg.map.opacity, 92, "92%");
                });
            });

            ui.add_space(14.0);
            glass_section(ui, "map_creators");
            section_label(ui, lang.t("АВТОРЫ СХЕМ И ОФФЛАЙН-КЭШ", "MAP CREATORS & OFFLINE CACHE"));
            settings_group(ui, |ui| {
                ui.label(RichText::new(lang.t("Автодетект от авторов", "Auto-detect creators")).size(12.0).color(palette.secondary));
                ui.add_space(4.0);
                ui.horizontal_wrapped(|ui| {
                    let all_mode = s.cfg.map_autodetect_creators.is_empty();
                    if filter_chip(ui, all_mode, lang.t("Все авторы", "All Creators")).clicked() {
                        s.cfg.map_autodetect_creators.clear();
                        changed = true;
                    }
                    let creators_ad = s.map_catalog.creators.clone();
                    for cr in creators_ad {
                        let checked = s.cfg.map_autodetect_creators.iter().any(|c| c == &cr);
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

                ui.label(RichText::new(lang.t("Активный автор схем", "Active map creator")).size(12.0).color(palette.secondary));
                ui.add_space(4.0);
                ui.horizontal_wrapped(|ui| {
                    let creators = s.map_catalog.creators.clone();
                    for cr in creators {
                        let cnt = s.map_catalog.count_for_creator(&cr);
                        let cached = *s.map_catalog.cached_counts.get(&cr).unwrap_or(&0);
                        let lbl = if cached >= cnt && cnt > 0 {
                            format!("{} ({} {})", cr, cnt, lang.t("кэш", "cached"))
                        } else if cached > 0 {
                            format!("{} ({}/{})", cr, cached, cnt)
                        } else {
                            format!("{} ({})", cr, cnt)
                        };
                        if filter_chip(ui, s.cfg.map_creator == cr, &lbl).clicked() {
                            select_map_creator(&self.shared, &mut s, cr);
                            changed = true;
                        }
                    }
                });

                ui.add_space(8.0);
                let cur_cr = s.cfg.map_creator.clone();
                let cr_total = s.map_catalog.count_for_creator(&cur_cr);
                let cr_cached = *s.map_catalog.cached_counts.get(&cur_cr).unwrap_or(&0);
                ui.horizontal(|ui| {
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
                        ui.add(egui::ProgressBar::new(frac).desired_width(240.0).text(bar_txt));
                        if danger_button(ui, lang.t("Отмена", "Cancel"), Vec2::new(0.0, 26.0)).clicked() {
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
                        let btn = egui::Button::new(text_medium(&cached_lbl, 12.0, palette.success_text))
                        .fill(palette.success_bg)
                        .stroke(Stroke::new(1.0_f32, palette.success_border))
                        .corner_radius(CornerRadius::same(R_CONTROL))
                        .min_size(Vec2::new(0.0, 28.0));
                        if ui.add(btn).clicked() {
                            start_bulk_creator = Some(cur_cr);
                        }
                    } else {
                        let dl_lbl = if lang.is_en() {
                            format!("Download all {} maps offline ({}/{})", cur_cr, cr_cached, cr_total)
                        } else {
                            format!("Скачать все карты {} оффлайн ({}/{})", cur_cr, cr_cached, cr_total)
                        };
                        if secondary_button(ui, &dl_lbl, Vec2::new(0.0, 28.0)).clicked() && cr_total > 0 {
                            start_bulk_creator = Some(cur_cr);
                        }
                    }
                });

                row_divider(ui);
                ui.label(text_medium(
                    lang.t("Своя локальная папка схем (Custom)", "Local Custom Callout Folder"),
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
                    if secondary_button(ui, lang.t("Обзор…", "Browse…"), Vec2::new(0.0, 28.0)).clicked() {
                        trigger_browse_custom_dir = true;
                    }
                    if primary_button(ui, lang.t("Загрузить", "Import"), Vec2::new(0.0, 28.0)).clicked() {
                        let p = s.cfg.map_custom_dir.trim().to_owned();
                        if !p.is_empty() {
                            match s.map_catalog.load_custom_folder(std::path::Path::new(&p)) {
                                Ok(cnt) => {
                                    if cnt > 0 {
                                        s.cfg.map_creator = "Custom".into();
                                    }
                                    s.ocr_status = if lang.is_en() {
                                        format!("Imported {cnt} custom callout maps")
                                    } else {
                                        format!("Импортировано {cnt} пользовательских схем карт")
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
                        && secondary_button(ui, lang.t("Очистить", "Clear"), Vec2::new(0.0, 28.0)).clicked()
                    {
                        s.cfg.map_custom_dir.clear();
                        s.map_catalog.clear_custom_folder();
                        if s.loaded_map.as_ref().is_some_and(|m| m.creator == "Custom") {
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
            });

            ui.add_space(14.0);

            let rot = s.cfg.map_rotation;
            let transp = s.cfg.map_transparent_style;
            let preview_rot_key = rot + if transp { 1000 } else { 0 };
            let preview_info = s.loaded_map.as_ref().map(|map| {
                let (frame, next) = map.picture.playback(Instant::now());
                let need_rebuild = match &self.map_preview_tex {
                    Some((old_fp, old_md5, old_r, old_frame, _)) => {
                        old_fp != &map.file_path || old_md5 != &map.md5 || *old_r != preview_rot_key || *old_frame != frame
                    }
                    None => true,
                };
                let rgba = need_rebuild.then(|| map.picture.frame(frame).clone());
                (map.file_path.clone(), map.md5.clone(), frame, next, rgba)
            });

            let q_raw = self.map_search.trim();
            let active_creator = s.cfg.map_creator.clone();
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
                .map(|e| (e.file_path.clone(), format!("{} ({})", e.realm, e.creator), e.display_title_for(lang)))
                .collect();

            let cur_fp = s.cfg.map_last_key.clone();
            let cat_status_raw = if let Some(sync) = &s.map_index_status {
                format!("{} · {sync}", s.map_catalog.status)
            } else {
                s.map_catalog.status.clone()
            };
            let cat_status = crate::i18n::localize_status(&cat_status_raw, lang);
            let unavailable = s.map_catalog.unschematized_maps_matching(q_raw);
            // Release `shared` mutex BEFORE rendering map lists, thumbnailing, rotating, and uploading GL textures!
            drop(s);

            ui.columns(2, |cols| {
                surface_card(&mut cols[0], |ui| {
                    ui.horizontal(|ui| {
                        ui.label(text_semibold(lang.t("Выбор карты вручную", "Manual Map Picker"), 13.8, palette.text));
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            let count_txt = if lang.is_en() {
                                format!("{} maps", filtered.len())
                            } else {
                                format!("{} карт", filtered.len())
                            };
                            ui.label(RichText::new(count_txt).size(11.5).color(palette.muted));
                        });
                    });
                    ui.add_space(6.0);
                    search_input(
                        ui,
                        &mut self.map_search,
                        lang.t("Поиск (EN / RU / автор)...", "Search (EN / RU / creator)..."),
                        ui.available_width(),
                    );
                    ui.add_space(4.0);
                    ui.label(RichText::new(&cat_status).size(11.0).color(palette.muted));
                    ui.add_space(8.0);
                    // Guaranteed 360px tall inset list container (never collapses to 2-3 clipped rows!).
                    list_box(ui, "map_list", 360.0, 380.0, |ui| {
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
                            let unavail_suffix = lang.t("схема пока недоступна", "map scheme unavailable yet");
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
                                ui.label(
                                    RichText::new(lang.t("Ничего не найдено по запросу.", "No matching maps found."))
                                        .size(12.0)
                                        .color(palette.muted),
                                );
                            });
                        }
                    });
                });

                surface_card(&mut cols[1], |ui| {
                    ui.label(text_semibold(lang.t("Предпросмотр активной карты", "Active Map Preview"), 13.8, palette.text));
                    ui.add_space(8.0);
                    if let Some((fp, md5, frame, next, rebuild_rgba)) = preview_info {
                        if let Some(next) = next {
                            if crate::ui::ui_visible_for_repaint() {
                                ctx.request_repaint_after(next);
                            }
                        }
                        if let Some(rgba) = rebuild_rgba {
                            // Downscale to <=340px FIRST, then rotate (20-40x faster on 2000px maps!).
                            let small = image::DynamicImage::ImageRgba8(rgba).thumbnail(340, 340).to_rgba8();
                            let mut thumb = match rot {
                                90 => image::imageops::rotate90(&small),
                                180 => image::imageops::rotate180(&small),
                                270 => image::imageops::rotate270(&small),
                                _ => small,
                            };
                            if transp {
                                crate::map_overlay::apply_transparent_cutout(&mut thumb);
                            }
                            let ci = ColorImage::from_rgba_unmultiplied(
                                [thumb.width() as usize, thumb.height() as usize],
                                thumb.as_raw(),
                            );
                            let tex = match self.map_preview_tex.take() {
                                Some((_, _, _, _, mut tex)) if tex.size() == ci.size => {
                                    tex.set(ci, egui::TextureOptions::LINEAR);
                                    tex
                                }
                                _ => ctx.load_texture("active_map_preview", ci, egui::TextureOptions::LINEAR),
                            };
                            self.map_preview_tex = Some((fp, md5, preview_rot_key, frame, tex));
                        }
                        if let Some((_, _, _, _, ref tex)) = self.map_preview_tex {
                            let sz = tex.size_vec2();
                            let max_w = ui.available_width().min(320.0);
                            let k = (max_w / sz.x).min(310.0 / sz.y).min(1.0);
                            ui.centered_and_justified(|ui| {
                                ui.add(egui::Image::new(tex).fit_to_exact_size(sz * k));
                            });
                        }
                    } else {
                        self.map_preview_tex = None;
                        ui.add_space(40.0);
                        ui.label(
                            RichText::new(lang.t(
                                "Выберите карту слева — она загрузится и появится в оверлее.",
                                "Pick a map on the left to load and display it in the overlay.",
                            ))
                            .size(12.0)
                            .color(palette.muted),
                        );
                    }
                });
            });
        }

        if trigger_browse_custom_dir {
            let ctx_b = ctx.clone();
            let title = lang
                .t("Выберите папку с пользовательскими схемами карт", "Select Custom Callouts Folder")
                .to_owned();
            std::thread::spawn(move || {
                if let Some(dir) = super::browse_local_folder(&title) {
                    ctx_b.data_mut(|d| {
                        d.insert_temp(egui::Id::new("map_custom_dir_picked"), dir.to_string_lossy().to_string());
                    });
                    ctx_b.request_repaint();
                }
            });
        }
        if open_hud_editor {
            self.toggle_hud_editor(ctx);
        }
        if refresh_index {
            refresh_map_index(&self.shared, true);
        }
        if let Some(creator) = start_bulk_creator {
            let entries = self.shared.read_or_recover().map_catalog.entries_for_creator(&creator);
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
                    s.ocr_status = format!("Скачиваю все {} карт автора {} в оффлайн-кэш...", total, creator);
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
