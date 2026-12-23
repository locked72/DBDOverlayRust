use crate::ui::*;

impl DbdSuiteApp {
    pub(in crate::ui) fn ui_settings(&mut self, ui: &mut egui::Ui) {
        let palette = ui_palette(ui);
        let lang = current_lang(ui.ctx());
        page_header(
            ui,
            lang.t("Настройки и бинды", "Settings & Keybinds"),
            lang.t(
                "Язык, оформление, разрешение игры, масштаб интерфейса DBD, позиции оверлеев и хоткеи",
                "Language, theme, game resolution/viewport, DBD UI/HUD scale, overlay positions, and hotkeys",
            ),
        );
        self.ui_updates(ui);
        let mut changed = false;
        let mut reload_portrait = false;
        {
            let mut s = self.shared.write_or_recover();
            glass_section(ui, "appearance");
            section_label(ui, lang.t("ОФОРМЛЕНИЕ", "APPEARANCE"));
            surface_card(ui, |ui| {
                setting_row(
                    ui,
                    lang.t("Язык интерфейса", "Interface Language"),
                    Some(lang.t("Независим от темы — применяется ко всему меню и оверлеям", "Independent of UI theme — applies to menus and overlays")),
                    None,
                    |ui| {
                        if segmented(ui, &mut s.cfg.ui_lang, &[
                            ("Русский", UiLang::Ru),
                            ("English", UiLang::En),
                        ]) {
                            let new_lang = s.cfg.ui_lang;
                            let refreshed_title = s.loaded_map.as_ref().and_then(|map| {
                                s.map_catalog.entries.iter()
                                    .find(|e| e.file_path == map.file_path)
                                    .map(|entry| entry.overlay_title_for(new_lang))
                            });
                            if let (Some(map), Some(title)) = (s.loaded_map.as_mut(), refreshed_title) {
                                map.title = title;
                            }
                            s.overlays_dirty = true;
                            changed = true;
                            ui.ctx().request_repaint();
                        }
                    },
                );
                row_divider(ui);
                setting_row(ui, lang.t("Тема интерфейса", "UI Theme"), None, None, |ui| {
                    if segmented(ui, &mut s.cfg.ui_theme, &[
                        ("Google UI", UiTheme::Graphite),
                        ("Liquid Glass", UiTheme::LiquidGlass),
                    ]) {
                        changed = true;
                        ui.ctx().request_repaint();
                    }
                });
                if s.cfg.ui_theme.is_glass() {
                    row_divider(ui);
                    let hint = if s.cfg.optical_streak && !s.optical_status.is_empty() {
                        crate::i18n::localize_status(&s.optical_status, lang)
                    } else {
                        lang.t(
                            "Выкл — лёгкая прозрачность без нагрузки на GPU/DWM. Вкл — живое GPU-преломление (D3D11 + DirectComposition, доп. нагрузка в матче).",
                            "Off — lightweight transparency with zero GPU/DWM overhead. On — live GPU refraction (D3D11 + DirectComposition, extra in-match GPU/DWM load).",
                        ).to_owned()
                    };
                    changed |= setting_toggle_row(
                        ui,
                        lang.t("Оптическое стекло (D3D11)", "Optical Glass (D3D11)"),
                        Some(&hint),
                        None,
                        &mut s.cfg.optical_streak,
                    );
                    if s.cfg.optical_streak {
                        row_divider(ui);
                        setting_row(
                            ui,
                            lang.t("Сила размытия оптики", "Optical Blur Strength"),
                            Some(lang.t("Интенсивность Kawase-блюра внутри оверлеев", "Kawase blur intensity inside glass overlays")),
                            None,
                            |ui| {
                                changed |= clean_slider(ui, &mut s.cfg.optical_blur_pct, 0..=100, "%", 160.0);
                            },
                        );
                        row_divider(ui);
                        setting_row(
                            ui,
                            lang.t("Преломление линзы (IOR ×100)", "Lens Refraction (IOR ×100)"),
                            Some(lang.t("Искажение граней стекла (154 = стандартная линза)", "Edge refraction index (154 = standard lens)")),
                            None,
                            |ui| {
                                changed |= clean_slider(ui, &mut s.cfg.optical_ior_x100, 100..=200, "", 160.0);
                            },
                        );
                        row_divider(ui);
                        setting_row(
                            ui,
                            lang.t("Ширина скоса граней", "Edge Bevel Width"),
                            None,
                            None,
                            |ui| {
                                changed |= clean_slider(ui, &mut s.cfg.optical_bevel_px, 4..=36, " px", 160.0);
                            },
                        );
                        row_divider(ui);
                        setting_row(
                            ui,
                            lang.t("Яркость блика", "Specular Highlight"),
                            None,
                            None,
                            |ui| {
                                changed |= clean_slider(ui, &mut s.cfg.optical_specular_pct, 0..=150, "%", 160.0);
                            },
                        );
                        row_divider(ui);
                        setting_row(
                            ui,
                            lang.t("Дисперсия (призма граней)", "Edge Dispersion"),
                            Some(lang.t("Лёгкое цветовое расщепление света по краям стекла", "Subtle chromatic light dispersion along glass edges")),
                            None,
                            |ui| {
                                changed |= clean_slider(ui, &mut s.cfg.optical_dispersion_x1000, 0..=30, "", 160.0);
                            },
                        );
                        row_divider(ui);
                        setting_row(
                            ui,
                            lang.t("Сброс параметров оптики", "Reset Optical Settings"),
                            None,
                            None,
                            |ui| {
                                if secondary_button(ui, lang.t("По умолчанию", "Defaults"), Vec2::new(124.0, 26.0)).clicked() {
                                    s.cfg.reset_optical_material();
                                    changed = true;
                                }
                            },
                        );
                    }
                }
            });
            ui.add_space(12.0);
            glass_section(ui, "general");
            section_label(ui, lang.t("ОБЩИЕ ПАРАМЕТРЫ", "GENERAL"));
            surface_card(ui, |ui| {
                let prof_hk = s.cfg.hotkey("profile_next").map(str::to_owned);
                setting_row(
                    ui,
                    lang.t("Профили режимов", "Mode Profiles"),
                    Some(lang.t(
                        "Переключают активные оверлеи и их позиции в 1 клик; правки внутри профиля сохраняются автоматически",
                        "Switch active overlays and layout in 1 click; edits inside each profile are saved automatically",
                    )),
                    prof_hk.as_deref(),
                    |ui| {
                        let active = s.cfg.active_profile;
                        if let Some(id) = active {
                            if secondary_button(ui, lang.t("Сбросить профиль", "Reset Profile"), Vec2::new(0.0, 26.0)).clicked() {
                                s.reset_mode_profile(id);
                                changed = true;
                            }
                        }
                    },
                );
                ui.add_space(4.0);
                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing.x = 6.0;
                    let active = s.cfg.active_profile;
                    for id in ModeProfileId::ALL {
                        let selected = active == Some(id);
                        let label_rt = if selected {
                            text_medium(id.full_label(lang), 12.0, palette.accent_on_container)
                        } else {
                            RichText::new(id.full_label(lang)).size(12.0).color(palette.secondary)
                        };
                        let resp = ui.add(
                            egui::Button::new(label_rt)
                                .fill(if selected { palette.active } else { palette.control })
                                .stroke(if selected {
                                    Stroke::NONE
                                } else {
                                    Stroke::new(1.0_f32, palette.border)
                                })
                                .corner_radius(CornerRadius::same(R_CONTROL))
                                .min_size(Vec2::new(0.0, 27.0)),
                        )
                        .on_hover_cursor(egui::CursorIcon::PointingHand)
                        .on_hover_text(id.description(lang));
                        if palette.glass {
                            crate::glass_scene::control(ui, resp.rect, f32::from(R_CONTROL));
                        }
                        if resp.clicked() {
                            reload_portrait |= s.apply_mode_profile(id);
                            changed = true;
                        }
                    }
                });
                if let Some(id) = s.cfg.active_profile {
                    ui.add_space(4.0);
                    let active_summary = ModeProfileSnapshot::from_config(&s.cfg).summary(lang);
                    let line = if lang.is_en() {
                        format!("Active ({}) · {}", id.full_label(lang), active_summary)
                    } else {
                        format!("Активен ({}) · {}", id.full_label(lang), active_summary)
                    };
                    ui.label(RichText::new(line).size(11.5).color(palette.muted));
                }
                row_divider(ui);
                setting_row(
                    ui,
                    lang.t("Масштаб HUD в DBD", "DBD HUD Scale"),
                    Some(lang.t("Укажите значение из настроек игры (70–100%, также работает авто-калибровка)", "Match your in-game HUD scale (70–100%, auto-calibration also supported)")),
                    None,
                    |ui| {
                        changed |= clean_slider(ui, &mut s.cfg.hud_scale_pct, 70..=100, "%", 160.0);
                    },
                );
                row_divider(ui);
                setting_row(
                    ui,
                    lang.t("Масштаб UI в DBD", "DBD UI Scale"),
                    Some(lang.t("Используется для Auto Bloodweb и таблицы Tab (70–105%)", "Used by Auto Bloodweb and Tab teammate perks (70–105%)")),
                    None,
                    |ui| {
                        changed |= clean_slider(ui, &mut s.cfg.ui_scale_pct, 70..=105, "%", 160.0);
                    },
                );
                row_divider(ui);
                changed |= setting_toggle_row(
                    ui,
                    lang.t("Шрифт Squarefont на цифрах", "Squarefont Digits"),
                    Some(lang.t("Применяется к цифрам 1v1-таймера и оверлея винстрика", "Applies to 1v1 Timer and Winstreak numeric counters")),
                    None,
                    &mut s.cfg.use_square_font,
                );
                row_divider(ui);
                changed |= setting_toggle_row(
                    ui,
                    lang.t("Локальный журнал диагностики (Tab и Pablo)", "Local Diagnostics Log (Tab & Pablo)"),
                    Some(lang.t("Записывает время чтения, число перков, причины отказа и оценки погони без скриншотов и ников (до 128 КБ)", "Logs timing, perk counts, rejection reasons, and chase scores without screenshots or nicknames (up to 128 KB)")),
                    None,
                    &mut s.cfg.diag_log_enabled,
                );
                row_divider(ui);
                setting_row(
                    ui,
                    lang.t("Позиции оверлеев", "Overlay Positions"),
                    Some(lang.t("Вернуть все оверлеи в стандартное расположение на экране", "Reset all overlays to their default screen locations")),
                    None,
                    |ui| {
                        if secondary_button(ui, lang.t("Сбросить позиции", "Reset Positions"), Vec2::new(0.0, 26.0)).clicked() {
                            s.cfg.reset_overlay_positions();
                            s.overlays_dirty = true;
                            changed = true;
                        }
                    },
                );
                row_divider(ui);
                ui.label(
                    RichText::new(lang.t(
                        "Полноэкранный режим и ReShade: используется DXGI Desktop Duplication (с поддержкой 10-bit/HDR и ReShade-фильтров) \
                         и нативные окна HWND_TOPMOST. С ReShade рекомендуется Borderless / Windowed Fullscreen. \
                         Для кликов AutoBloodWeb запускайте через run-admin.bat.",
                        "Fullscreen & ReShade: uses DXGI Desktop Duplication (with 10-bit/HDR and ReShade filter resilience) \
                         and native HWND_TOPMOST windows. Borderless / Windowed Fullscreen is recommended when using ReShade. \
                         Launch via run-admin.bat for AutoBloodWeb clicks.",
                    ))
                    .size(11.5)
                    .color(palette.muted),
                );
            });

            ui.add_space(12.0);
            glass_section(ui, "resolution");
            section_label(ui, lang.t("РАЗРЕШЕНИЕ И ОБЛАСТЬ ИГРЫ", "GAME RESOLUTION & VIEWPORT"));
            surface_card(ui, |ui| {
                let mut vp_changed = false;
                let detected_win = s.last_dbd_window;
                let live_vp = s.resolve_viewport(detected_win);
                // Live readout bar showing detected DBD client window -> active viewport -> logical render size
                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing.x = 6.0;
                    if let (Some(client), Some(vp)) = (detected_win, live_vp) {
                        status_dot(ui, STATUS_OK);
                        ui.label(text_medium(
                            lang.t("Активная геометрия:", "Active Geometry:"),
                            12.2,
                            palette.text,
                        ));
                        ui.label(
                            RichText::new(vp.summary_text(client))
                                .monospace()
                                .size(11.6)
                                .color(palette.accent),
                        );
                    } else {
                        status_dot(ui, STATUS_IDLE);
                        let idle_msg = if lang.is_en() {
                            format!(
                                "DBD not detected · Mode: {}",
                                s.cfg.game_viewport_mode.short_label(lang)
                            )
                        } else {
                            format!(
                                "DBD не запущен · Режим: {}",
                                s.cfg.game_viewport_mode.short_label(lang)
                            )
                        };
                        ui.label(RichText::new(idle_msg).size(12.0).color(palette.muted));
                    }
                });
                row_divider(ui);

                ui.label(text_medium(
                    lang.t("Режим соотношения сторон и полос", "Aspect Ratio & Black-Bar Mode"),
                    13.2,
                    palette.text,
                ));
                ui.add_space(4.0);
                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing = Vec2::new(6.0, 6.0);
                    const MODES: [GameViewportMode; 5] = [
                        GameViewportMode::Auto,
                        GameViewportMode::Force16x9Bars,
                        GameViewportMode::NativeFull,
                        GameViewportMode::Stretched,
                        GameViewportMode::Custom,
                    ];
                    for mode in MODES {
                        let selected = s.cfg.game_viewport_mode == mode;
                        let resp = filter_chip(ui, selected, mode.short_label(lang))
                            .on_hover_text(mode.description(lang));
                        if resp.clicked() && !selected {
                            s.cfg.game_viewport_mode = mode;
                            vp_changed = true;
                        }
                    }
                });
                ui.add_space(4.0);
                ui.label(
                    RichText::new(s.cfg.game_viewport_mode.description(lang))
                        .size(11.5)
                        .color(palette.muted),
                );

                if s.cfg.game_viewport_mode == GameViewportMode::Custom {
                    row_divider(ui);
                    setting_row(
                        ui,
                        lang.t("Активная область внутри окна DBD", "Active Crop Area Inside DBD Window"),
                        None,
                        None,
                        |ui| {
                            if secondary_button(ui, lang.t("Сброс", "Reset"), Vec2::new(0.0, 24.0)).clicked() {
                                s.cfg.game_crop_x = 0;
                                s.cfg.game_crop_y = 0;
                                s.cfg.game_crop_w = 0;
                                s.cfg.game_crop_h = 0;
                                vp_changed = true;
                            }
                            if secondary_button(ui, lang.t("Авто 16:9", "Auto 16:9"), Vec2::new(0.0, 24.0))
                                .on_hover_text(lang.t(
                                    "Заполнить центрированную область 16:9 для текущего окна DBD",
                                    "Fill centered 16:9 area for the detected DBD window",
                                ))
                                .clicked()
                            {
                                let base = detected_win.unwrap_or(WindowRect {
                                    x: 0,
                                    y: 0,
                                    width: 1920,
                                    height: 1200,
                                    hwnd: 0,
                                    pid: 0,
                                });
                                let c169 = centered_16x9_rect(base);
                                s.cfg.game_crop_x = (c169.x - base.x).max(0);
                                s.cfg.game_crop_y = (c169.y - base.y).max(0);
                                s.cfg.game_crop_w = c169.width;
                                s.cfg.game_crop_h = c169.height;
                                vp_changed = true;
                            }
                        },
                    );
                    ui.label(
                        RichText::new(lang.t(
                            "Смещение X, Y и размер W × H (0 = до края окна). Для 1920×1200 с полосами 16:9: X=0, Y=60, W=1920, H=1080",
                            "Offset X, Y and size W × H (0 = full remaining edge). For 1920×1200 with 16:9 bars: X=0, Y=60, W=1920, H=1080",
                        ))
                        .size(11.5)
                        .color(palette.muted),
                    );
                    ui.add_space(4.0);
                    ui.horizontal_wrapped(|ui| {
                        ui.spacing_mut().item_spacing = Vec2::new(8.0, 6.0);
                        ui.label(RichText::new("X:").size(12.0).color(palette.secondary));
                        if ui.add_sized([62.0, 24.0], egui::DragValue::new(&mut s.cfg.game_crop_x).range(0..=7680).suffix(" px")).changed() {
                            vp_changed = true;
                        }
                        ui.label(RichText::new("Y:").size(12.0).color(palette.secondary));
                        if ui.add_sized([62.0, 24.0], egui::DragValue::new(&mut s.cfg.game_crop_y).range(0..=4320).suffix(" px")).changed() {
                            vp_changed = true;
                        }
                        ui.label(RichText::new("W:").size(12.0).color(palette.secondary));
                        if ui.add_sized([68.0, 24.0], egui::DragValue::new(&mut s.cfg.game_crop_w).range(0..=7680).suffix(" px")).changed() {
                            vp_changed = true;
                        }
                        ui.label(RichText::new("H:").size(12.0).color(palette.secondary));
                        if ui.add_sized([68.0, 24.0], egui::DragValue::new(&mut s.cfg.game_crop_h).range(0..=4320).suffix(" px")).changed() {
                            vp_changed = true;
                        }
                    });
                    row_divider(ui);
                    if setting_toggle_row(
                        ui,
                        lang.t("Растянутое разрешение внутри области", "Stretched Resolution Inside Crop"),
                        None,
                        None,
                        &mut s.cfg.game_custom_stretch,
                    ) {
                        vp_changed = true;
                    }
                    ui.label(
                        RichText::new(lang.t(
                            "Включите, если внутри заданной области игра дополнительно растянута (например 4:3 поверх 16:9)",
                            "Enable if the game is additionally stretched inside the cropped region (e.g. 4:3 stretched inside 16:9)",
                        ))
                        .size(11.5)
                        .color(palette.muted),
                    );
                }

                let show_render_res = s.cfg.game_viewport_mode == GameViewportMode::Stretched
                    || (s.cfg.game_viewport_mode == GameViewportMode::Custom && s.cfg.game_custom_stretch);
                if show_render_res {
                    row_divider(ui);
                    setting_row(
                        ui,
                        lang.t("Внутреннее разрешение игры (W × H)", "In-Game Render Resolution (W × H)"),
                        None,
                        None,
                        |ui| {
                            ui.spacing_mut().item_spacing.x = 6.0;
                            if ui.add_sized([70.0, 24.0], egui::DragValue::new(&mut s.cfg.game_render_height).range(480..=4320)).changed() {
                                vp_changed = true;
                            }
                            ui.label(RichText::new("×").size(13.0).color(palette.muted));
                            if ui.add_sized([70.0, 24.0], egui::DragValue::new(&mut s.cfg.game_render_width).range(640..=7680)).changed() {
                                vp_changed = true;
                            }
                        },
                    );
                    ui.label(
                        RichText::new(lang.t(
                            "Укажите разрешение, которое выставлено в DBD / драйвере (например 1440×1080, 1280×960, 1024×768, 1280×1024)",
                            "Enter the resolution set in DBD / GPU driver (e.g. 1440×1080, 1280×960, 1024×768, 1280×1024)",
                        ))
                        .size(11.5)
                        .color(palette.muted),
                    );
                    ui.add_space(6.0);
                    const RES_PRESETS: &[(&str, i32, i32)] = &[
                        ("1920×1080 (16:9)", 1920, 1080),
                        ("1920×1200 (16:10)", 1920, 1200),
                        ("1440×1080 (4:3)", 1440, 1080),
                        ("1280×960 (4:3)", 1280, 960),
                        ("1024×768 (4:3)", 1024, 768),
                        ("1600×1200 (4:3)", 1600, 1200),
                        ("1280×1024 (5:4)", 1280, 1024),
                        ("1600×1080", 1600, 1080),
                    ];
                    ui.horizontal_wrapped(|ui| {
                        ui.spacing_mut().item_spacing = Vec2::new(6.0, 6.0);
                        for &(label, pw, ph) in RES_PRESETS {
                            let selected = s.cfg.game_render_width == pw && s.cfg.game_render_height == ph;
                            if filter_chip(ui, selected, label).clicked() && !selected {
                                s.cfg.game_render_width = pw;
                                s.cfg.game_render_height = ph;
                                vp_changed = true;
                            }
                        }
                    });
                }

                if vp_changed {
                    s.cfg.fix();
                    s.hud_view = None;
                    s.invalidate_vision();
                    changed = true;
                }
            });

            ui.add_space(14.0);
            ui.horizontal(|ui| {
                glass_section(ui, "hotkeys");
                section_label(ui, lang.t("ГОРЯЧИЕ КЛАВИШИ", "HOTKEYS"));
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if secondary_button(ui, lang.t("Сбросить по умолчанию", "Reset Defaults"), Vec2::new(0.0, 22.0)).clicked() {
                        s.cfg.hotkeys = crate::config::default_hotkeys();
                        self.editing_hotkey = None;
                        changed = true;
                    }
                });
            });
            surface_card(ui, |ui| {
                ui.label(
                    RichText::new(lang.t(
                        "Кликните по клавише для изменения (например F8, Ctrl+H, Ctrl+Alt+Up · Enter сохранить · Esc отмена)",
                        "Click a keybind to edit (e.g. F8, Ctrl+H, Ctrl+Alt+Up · Enter to save · Esc to cancel)",
                    ))
                    .size(11.5)
                    .color(palette.muted),
                );
                ui.add_space(6.0);
                for (hi, (id, _title, _def)) in HOTKEY_LIST.iter().enumerate() {
                    if hi > 0 {
                        row_divider(ui);
                    }
                    let cur = s.cfg.hotkeys.get(*id).cloned().unwrap_or_default();
                    let cur_valid = KeyCombo::parse(&cur).is_some();
                    ui.horizontal(|ui| {
                        ui.set_min_height(26.0);
                        ui.label(RichText::new(crate::i18n::hotkey_title(id, lang)).size(12.5).color(palette.text));
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if self.editing_hotkey.as_deref() == Some(*id) {
                                let valid_buf = KeyCombo::parse(self.hotkey_buf.trim()).is_some();
                                let mut commit = ui
                                    .add_enabled(
                                        valid_buf,
                                        egui::Button::new(RichText::new("OK").size(11.5).strong())
                                            .corner_radius(CornerRadius::same(5))
                                            .min_size(Vec2::new(36.0, 24.0)),
                                    )
                                    .clicked();
                                if secondary_button(ui, "X", Vec2::new(24.0, 24.0)).clicked()
                                    || ui.input(|i| i.key_pressed(egui::Key::Escape))
                                {
                                    self.editing_hotkey = None;
                                    self.hotkey_just_opened = false;
                                } else {
                                    let te = ui.add(
                                        egui::TextEdit::singleline(&mut self.hotkey_buf).desired_width(120.0),
                                    );
                                    if self.hotkey_just_opened {
                                        te.request_focus();
                                        self.hotkey_just_opened = false;
                                    }
                                    if te.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) && valid_buf {
                                        commit = true;
                                    }
                                    if !valid_buf {
                                        ui.label(RichText::new(lang.t("Неверная клавиша", "Invalid key")).size(11.0).color(DANGER_TEXT));
                                    }
                                }
                                if commit {
                                    s.cfg.hotkeys.insert((*id).to_string(), self.hotkey_buf.trim().to_string());
                                    self.editing_hotkey = None;
                                    self.hotkey_just_opened = false;
                                    changed = true;
                                }
                            } else {
                                let btn = egui::Button::new(
                                    RichText::new(&cur)
                                        .monospace()
                                        .size(11.5)
                                        .color(if cur_valid { palette.text } else { DANGER_TEXT }),
                                )
                                .fill(palette.track)
                                .stroke(Stroke::new(1.0_f32, palette.border))
                                .corner_radius(CornerRadius::same(8))
                                .min_size(Vec2::new(76.0, 25.0));
                                if ui.add(btn).on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
                                    self.editing_hotkey = Some((*id).to_string());
                                    self.hotkey_buf = cur;
                                    self.hotkey_just_opened = true;
                                }
                            }
                        });
                    });
                }
                s.hotkey_editing = self.editing_hotkey.is_some();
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
