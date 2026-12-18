use crate::ui::*;

impl DbdSuiteApp {
    pub(in crate::ui) fn ui_settings(&mut self, ui: &mut egui::Ui) {
        let palette = ui_palette(ui);
        let lang = current_lang(ui.ctx());
        page_header(
            ui,
            lang.t("Настройки и бинды", "Settings & Keybinds"),
            lang.t(
                "Язык, оформление, масштаб интерфейса DBD, позиции оверлеев и горячие клавиши",
                "Language, theme, DBD UI/HUD scale, overlay positions, and global hotkeys",
            ),
        );
        self.ui_updates(ui);
        let mut changed = false;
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
                            s.apply_mode_profile(id);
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
        if changed {
            self.mark_dirty();
        }
    }
}
