use crate::ui::*;

impl DbdSuiteApp {
    pub(in crate::ui) fn ui_settings(&mut self, ui: &mut egui::Ui) {
        let palette = ui_palette(ui);
        let lang = current_lang(ui.ctx());
        let had_kb_focus = ui.ctx().wants_keyboard_input();
        page_header(
            ui,
            lang.t("Настройки и бинды", "Settings & Keybinds"),
            lang.t(
                "Язык, оформление, разрешение игры, масштаб интерфейса DBD и хоткеи",
                "Language, theme, game resolution/viewport, DBD UI/HUD scale, and hotkeys",
            ),
        );
        self.ui_updates(ui);
        let mut changed = false;
        let mut reload_portrait = false;
        let mut launch_tutorial = false;
        let updater_busy = matches!(
            self.updater.status,
            crate::updater::Status::Downloading(..) | crate::updater::Status::Restarting
        );
        enum ShortcutUiAction {
            CreateOrUpdate,
            Remove,
            Inspect,
        }
        let mut shortcut_action: Option<ShortcutUiAction> = None;
        {
            let mut s = self.shared.write_or_recover();
            glass_section(ui, "appearance");
            section_label(ui, lang.t("ОФОРМЛЕНИЕ", "APPEARANCE"));
            settings_group(ui, |ui| {
                setting_row(
                    ui,
                    lang.t("Язык интерфейса", "Interface Language"),
                    Some(lang.t("Независим от темы — применяется ко всему меню и оверлеям", "Independent of UI theme — applies to menus and overlays")),
                    None,
                    |ui| {
                        let lang_changed = segmented(ui, &mut s.cfg.ui_lang, &[
                            ("Русский", UiLang::Ru),
                            ("English", UiLang::En),
                        ]) | reset_value_button(ui, &mut s.cfg.ui_lang, UiLang::Ru, "Русский");
                        if lang_changed {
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
                setting_row(
                    ui,
                    lang.t("Тема интерфейса", "UI Theme"),
                    Some(lang.t(
                        "«Тихий Графит» — новый дизайн в статусе Beta",
                        "Quiet Graphite is a new design currently in Beta",
                    )),
                    None,
                    |ui| {
                        if compact_segmented(ui, &mut s.cfg.ui_theme, &[
                            ("Google UI", UiTheme::Graphite),
                            ("Liquid Glass", UiTheme::LiquidGlass),
                            (lang.t("Тихий Графит (Beta)", "Quiet Graphite (Beta)"), UiTheme::QuietGraphite),
                        ]) | reset_value_button(ui, &mut s.cfg.ui_theme, UiTheme::Graphite, "Google UI") {
                            s.overlays_dirty = true;
                            changed = true;
                            ui.ctx().request_repaint();
                        }
                    },
                );
                row_divider(ui);
                let current_scale = s.cfg.app_ui_scale;
                let effective_zoom = if self.ui_scale.last_metrics.is_some()
                    || current_scale.fixed_zoom().is_some()
                {
                    crate::glass_scene::resolve_ui_zoom(current_scale, self.ui_scale.last_metrics)
                } else {
                    self.ui_scale.effective_zoom_or(ui.ctx().zoom_factor())
                };
                let effective_pct = (effective_zoom * 100.0).round() as u16;
                let scale_hint = if current_scale == AppUiScale::Auto {
                    if lang.is_en() {
                        format!("Auto ({effective_pct}%) · app window only")
                    } else {
                        format!("Авто ({effective_pct}%) · только это окно")
                    }
                } else if current_scale.pct() != Some(effective_pct) {
                    if lang.is_en() {
                        format!("Clamped to {effective_pct}% to fit screen")
                    } else {
                        format!("Ограничено до {effective_pct}% под экран")
                    }
                } else {
                    lang.t(
                        "Только это окно · без настроек Windows",
                        "App window only · Windows unaffected",
                    )
                    .to_owned()
                };
                let scale_tooltip = if let Some(m) = self.ui_scale.last_metrics {
                    let win_dpi_pct = (m.effective_dpi() * 100.0).round() as u16;
                    let phys_w = (m.work.right - m.work.left).max(0);
                    let phys_h = (m.work.bottom - m.work.top).max(0);
                    if lang.is_en() {
                        format!(
                            "Scales only this settings window (never modifies Windows DPI or in-game overlays).\nActive monitor work area: {phys_w}×{phys_h} @ {win_dpi_pct}% Windows DPI · Effective scale: {effective_pct}%."
                        )
                    } else {
                        format!(
                            "Меняет масштаб только этого окна (не трогает настройки Windows и игровые оверлеи).\nРабочая область монитора: {phys_w}×{phys_h} при {win_dpi_pct}% Windows · Текущий масштаб: {effective_pct}%."
                        )
                    }
                } else {
                    lang.t(
                        "Авто подстраивает это окно под монитор и DPI Windows, не меняя настройки системы и игровые оверлеи.",
                        "Auto adapts this window to your monitor and Windows DPI without changing system settings or in-game overlays.",
                    )
                    .to_owned()
                };
                setting_row(
                    ui,
                    lang.t("Масштаб интерфейса", "Interface Scale"),
                    Some(&scale_hint),
                    None,
                    |ui| {
                        let scale_opts = [
                            (AppUiScale::Auto.label(lang), AppUiScale::Auto),
                            ("90%", AppUiScale::Pct90),
                            ("100%", AppUiScale::Pct100),
                            ("110%", AppUiScale::Pct110),
                            ("125%", AppUiScale::Pct125),
                            ("140%", AppUiScale::Pct140),
                            ("150%", AppUiScale::Pct150),
                        ];
                        let resp = ui.scope(|ui| {
                            if compact_segmented(ui, &mut s.cfg.app_ui_scale, &scale_opts) {
                                changed = true;
                                ui.ctx().request_repaint();
                            }
                        }).response;
                        // Register hover tooltip AFTER child buttons so egui's hit-test orders it
                        // above the clickable segments without intercepting clicks or scrubbing.
                        ui.interact(resp.rect, resp.id.with("scale_tip"), egui::Sense::hover())
                            .on_hover_text(scale_tooltip);
                        if reset_value_button(
                            ui,
                            &mut s.cfg.app_ui_scale,
                            AppUiScale::Auto,
                            AppUiScale::Auto.label(lang),
                        ) {
                            changed = true;
                            ui.ctx().request_repaint();
                        }
                    },
                );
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
                    changed |= setting_toggle_row_reset(
                        ui,
                        lang.t("Оптическое стекло (D3D11)", "Optical Glass (D3D11)"),
                        Some(&hint),
                        None,
                        &mut s.cfg.optical_streak,
                        false,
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
                                changed |= reset_value_button(ui, &mut s.cfg.optical_blur_pct, 78, "78%");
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
                                changed |= reset_value_button(ui, &mut s.cfg.optical_ior_x100, 154, "154");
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
                                changed |= reset_value_button(ui, &mut s.cfg.optical_bevel_px, 18, "18 px");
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
                                changed |= reset_value_button(ui, &mut s.cfg.optical_specular_pct, 76, "76%");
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
                                changed |= reset_value_button(ui, &mut s.cfg.optical_dispersion_x1000, 6, "6");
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
            settings_group(ui, |ui| {
                if s.desktop_shortcut_status.is_none() && !s.desktop_shortcut_syncing {
                    if crate::desktop_shortcut::is_test_isolated() {
                        s.desktop_shortcut_status =
                            Some(crate::desktop_shortcut::ShortcutStatus::Missing);
                    } else {
                        s.desktop_shortcut_syncing = true;
                        shortcut_action = Some(ShortcutUiAction::Inspect);
                    }
                }
                let sc_syncing = s.desktop_shortcut_syncing;
                let sc_status_opt = s.desktop_shortcut_status.clone();
                let sc_hint_owned: String = if sc_syncing {
                    if sc_status_opt.is_none() {
                        lang.t(
                            "Проверяем ярлык на рабочем столе…",
                            "Checking desktop shortcut…",
                        )
                        .to_owned()
                    } else {
                        lang.t(
                            "Обновляем ярлык на рабочем столе…",
                            "Updating desktop shortcut…",
                        )
                        .to_owned()
                    }
                } else {
                    match sc_status_opt
                        .as_ref()
                        .unwrap_or(&crate::desktop_shortcut::ShortcutStatus::Missing)
                    {
                        crate::desktop_shortcut::ShortcutStatus::Missing => lang
                            .t(
                                "Запуск с рабочего стола · автообновление",
                                "Launch from Desktop · auto-updates",
                            )
                            .to_owned(),
                        crate::desktop_shortcut::ShortcutStatus::UpToDate => lang
                            .t(
                                "Ярлык актуален · обновляется автоматически",
                                "Up to date · syncs on updates",
                            )
                            .to_owned(),
                        crate::desktop_shortcut::ShortcutStatus::Outdated => lang
                            .t(
                                "Устаревший ярлык — обновите для этой версии",
                                "Outdated — update for this version",
                            )
                            .to_owned(),
                        crate::desktop_shortcut::ShortcutStatus::Unrelated => lang
                            .t(
                                "DBD Overlay Suite.lnk занят другой программой",
                                "DBD Overlay Suite.lnk points to another app",
                            )
                            .to_owned(),
                        crate::desktop_shortcut::ShortcutStatus::Unavailable(err) => {
                            crate::i18n::localize_status(err, lang)
                        }
                    }
                };
                setting_row(
                    ui,
                    lang.t("Ярлык на рабочем столе", "Desktop Shortcut"),
                    Some(&sc_hint_owned),
                    None,
                    |ui| {
                        ui.spacing_mut().item_spacing.x = 6.0;
                        if sc_syncing {
                            ui.add_enabled_ui(false, |ui| {
                                let _ = secondary_button(
                                    ui,
                                    lang.t("Синхронизация…", "Syncing…"),
                                    Vec2::new(0.0, 26.0),
                                );
                            });
                        } else {
                            let sc_status = sc_status_opt
                                .unwrap_or(crate::desktop_shortcut::ShortcutStatus::Missing);
                            match sc_status {
                                crate::desktop_shortcut::ShortcutStatus::Missing => {
                                    if primary_button(
                                        ui,
                                        lang.t("Создать ярлык", "Create Shortcut"),
                                        Vec2::new(0.0, 26.0),
                                    )
                                    .clicked()
                                    {
                                        s.desktop_shortcut_syncing = true;
                                        shortcut_action = Some(ShortcutUiAction::CreateOrUpdate);
                                    }
                                }
                                crate::desktop_shortcut::ShortcutStatus::UpToDate => {
                                    if danger_button(
                                        ui,
                                        lang.t("Удалить", "Remove"),
                                        Vec2::new(0.0, 26.0),
                                    )
                                    .clicked()
                                    {
                                        s.desktop_shortcut_syncing = true;
                                        shortcut_action = Some(ShortcutUiAction::Remove);
                                    }
                                    if secondary_button(
                                        ui,
                                        lang.t("Обновить", "Refresh"),
                                        Vec2::new(0.0, 26.0),
                                    )
                                    .clicked()
                                    {
                                        s.desktop_shortcut_syncing = true;
                                        shortcut_action = Some(ShortcutUiAction::CreateOrUpdate);
                                    }
                                }
                                crate::desktop_shortcut::ShortcutStatus::Outdated => {
                                    if danger_button(
                                        ui,
                                        lang.t("Удалить", "Remove"),
                                        Vec2::new(0.0, 26.0),
                                    )
                                    .clicked()
                                    {
                                        s.desktop_shortcut_syncing = true;
                                        shortcut_action = Some(ShortcutUiAction::Remove);
                                    }
                                    if primary_button(
                                        ui,
                                        lang.t("Обновить", "Update"),
                                        Vec2::new(0.0, 26.0),
                                    )
                                    .clicked()
                                    {
                                        s.desktop_shortcut_syncing = true;
                                        shortcut_action = Some(ShortcutUiAction::CreateOrUpdate);
                                    }
                                }
                                crate::desktop_shortcut::ShortcutStatus::Unrelated => {
                                    if secondary_button(
                                        ui,
                                        lang.t("Заменить ярлык", "Replace Shortcut"),
                                        Vec2::new(0.0, 26.0),
                                    )
                                    .clicked()
                                    {
                                        s.desktop_shortcut_syncing = true;
                                        shortcut_action = Some(ShortcutUiAction::CreateOrUpdate);
                                    }
                                }
                                crate::desktop_shortcut::ShortcutStatus::Unavailable(_) => {
                                    if secondary_button(
                                        ui,
                                        lang.t("Повторить", "Retry"),
                                        Vec2::new(0.0, 26.0),
                                    )
                                    .clicked()
                                    {
                                        s.desktop_shortcut_syncing = true;
                                        shortcut_action = Some(ShortcutUiAction::Inspect);
                                    }
                                }
                            }
                        }
                    },
                );
                if let Some((is_err, ref note)) = s.desktop_shortcut_note {
                    ui.add_space(4.0);
                    let localized = crate::i18n::localize_status(note, lang);
                    ui.label(
                        RichText::new(localized)
                            .size(11.5)
                            .color(if is_err { palette.danger_text } else { palette.status_ok }),
                    );
                }
                row_divider(ui);
                setting_row(
                    ui,
                    lang.t("Обучение по оверлею", "Overlay Tutorial"),
                    Some(lang.t(
                        "Интерактивный тур по профилям, редактору HUD и модулям",
                        "Interactive tour of profiles, HUD editor, and modules",
                    )),
                    None,
                    |ui| {
                        ui.add_enabled_ui(!updater_busy, |ui| {
                            if secondary_button(
                                ui,
                                lang.t("Запустить обучение", "Start Tutorial"),
                                Vec2::new(0.0, 26.0),
                            )
                            .clicked()
                            {
                                launch_tutorial = true;
                            }
                        });
                    },
                );
                row_divider(ui);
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
                                self.topbar_tools.pending_reset_confirm = None;
                                changed = true;
                                ui.ctx().request_repaint();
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
                                    if palette.quiet {
                                        Stroke::new(1.0_f32, palette.strong_border)
                                    } else {
                                        Stroke::NONE
                                    }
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
                            self.topbar_tools.pending_reset_confirm = None;
                            reload_portrait |= s.apply_mode_profile(id);
                            changed = true;
                            ui.ctx().request_repaint();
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
                if setting_toggle_row_reset(
                    ui,
                    lang.t("Показывать рекомендации", "Show Recommendations"),
                    Some(lang.t(
                        "Подписи «Рекомендуется» у вкладок в меню и ключевых авто-настроек",
                        "Show 'Recommended' labels on sidebar tabs and key auto-settings",
                    )),
                    None,
                    &mut s.cfg.show_recommendations,
                    true,
                ) {
                    set_show_recommendations(ui.ctx(), s.cfg.show_recommendations);
                    changed = true;
                    ui.ctx().request_repaint();
                }
            });

            ui.add_space(12.0);
            let force_open_general_adv = has_glass_section_request(ui.ctx(), &["obs_capture", "dbd_scale"]);
            glass_section(ui, "dbd_scale");
            section_label(ui, lang.t("КАЛИБРОВКА ПОД DBD И СОВМЕСТИМОСТЬ", "DBD CALIBRATION & COMPATIBILITY"));
            settings_group(ui, |ui| {
                let dbd_sync_note_id = egui::Id::new("dbd_ini_sync_note");
                let mut dbd_sync_note: Option<(bool, String)> =
                    ui.ctx().data(|d| d.get_temp(dbd_sync_note_id));
                setting_row(
                    ui,
                    lang.t("Автокалибровка из DBD", "Auto-Calibrate from DBD"),
                    Some(lang.t(
                        "Считывает масштаб HUD, UI и разрешение из GameUserSettings.ini (Steam / EGS / Game Pass)",
                        "Reads HUD/UI scale and resolution from GameUserSettings.ini (Steam / EGS / Game Pass)",
                    )),
                    None,
                    |ui| {
                        if secondary_button(
                            ui,
                            lang.t("Синхронизировать", "Sync from DBD"),
                            Vec2::new(0.0, 26.0),
                        )
                        .clicked()
                        {
                            match crate::config::read_local_dbd_ini() {
                                Ok(dbd) => {
                                    if dbd.apply_to_config(&mut s.cfg) {
                                        s.overlays_dirty = true;
                                        changed = true;
                                    }
                                    let msg = if lang.is_en() {
                                        format!("Synced: {}", dbd.summary(lang))
                                    } else {
                                        format!("Синхронизировано: {}", dbd.summary(lang))
                                    };
                                    dbd_sync_note = Some((false, msg));
                                }
                                Err(err) => {
                                    dbd_sync_note = Some((true, err));
                                }
                            }
                            if let Some(ref note) = dbd_sync_note {
                                ui.ctx().data_mut(|d| {
                                    d.insert_temp(dbd_sync_note_id, note.clone());
                                });
                            }
                        }
                    },
                );
                if let Some((is_err, ref note)) = dbd_sync_note {
                    let disp = crate::i18n::localize_status(note, lang);
                    ui.label(
                        RichText::new(disp)
                            .size(11.2)
                            .color(if is_err { palette.danger_text } else { palette.status_ok }),
                    );
                }
                row_divider(ui);
                setting_row(
                    ui,
                    lang.t("Масштаб HUD в DBD", "DBD HUD Scale"),
                    Some(lang.t(
                        "Как в настройках DBD (70–100%, синхронизируется из конфига игры)",
                        "Match in-game DBD scale (70–100%, synced from game config)",
                    )),
                    None,
                    |ui| {
                        changed |= clean_slider(ui, &mut s.cfg.hud_scale_pct, 70..=100, "%", 160.0);
                        changed |= reset_value_button(ui, &mut s.cfg.hud_scale_pct, 100, "100%");
                    },
                );
                row_divider(ui);
                setting_row(
                    ui,
                    lang.t("Масштаб UI в DBD", "DBD UI Scale"),
                    Some(lang.t(
                        "Для Auto Bloodweb и таблицы Tab (70–105%)",
                        "For Auto Bloodweb and Tab teammate perks (70–105%)",
                    )),
                    None,
                    |ui| {
                        changed |= clean_slider(ui, &mut s.cfg.ui_scale_pct, 70..=105, "%", 160.0);
                        changed |= reset_value_button(ui, &mut s.cfg.ui_scale_pct, 100, "100%");
                    },
                );
                row_divider(ui);
                let gen_adv_summary = format!(
                    "OBS: {} · Squarefont: {}",
                    s.cfg.obs_capture_mode.short_label(lang),
                    if s.cfg.use_square_font {
                        lang.t("Вкл", "On")
                    } else {
                        lang.t("Выкл", "Off")
                    },
                );
                let obs_conflict_active =
                    s.cfg.obs_capture_mode != ObsCaptureMode::Standard && s.cfg.exclude_from_capture;
                let obs_conflict_tip = lang.t(
                    "Подсказка: включено «Скрыть от OBS» — отключите его в верхней панели, чтобы OBS видел окна оверлеев.",
                    "Tip: 'Hide from OBS' is currently ON — disable the OBS pill in the top bar so OBS can capture overlay windows.",
                );
                let gen_adv_open = disclosure_row(
                    ui,
                    "settings_general_advanced",
                    lang.t(
                        "Дополнительно: OBS, шрифт цифр, журнал и папка DBD",
                        "Advanced: OBS, digit font, log & DBD config folder",
                    ),
                    Some(&gen_adv_summary),
                    obs_conflict_active,
                    force_open_general_adv,
                    |ui| {
                        changed |= setting_toggle_row_reset(
                            ui,
                            lang.t("Шрифт Squarefont на цифрах", "Squarefont Digits"),
                            Some(lang.t(
                                "Применяется к цифрам 1v1-таймера и оверлея винстрика",
                                "Applies to 1v1 Timer and Winstreak numeric counters",
                            )),
                            None,
                            &mut s.cfg.use_square_font,
                            false,
                        );
                        row_divider(ui);
                        changed |= setting_toggle_row_reset(
                            ui,
                            lang.t(
                                "Локальный журнал диагностики (Tab и Pablo)",
                                "Local Diagnostics Log (Tab & Pablo)",
                            ),
                            Some(lang.t(
                                "Записывает время чтения, число перков, причины отказа и оценки погони без скриншотов и ников (до 128 КБ)",
                                "Logs timing, perk counts, rejection reasons, and chase scores without screenshots or nicknames (up to 128 KB)",
                            )),
                            None,
                            &mut s.cfg.diag_log_enabled,
                            false,
                        );
                        row_divider(ui);
                        glass_section(ui, "obs_capture");
                        setting_row(
                            ui,
                            lang.t("Совместимость захвата OBS", "OBS Capture Compatibility"),
                            Some(s.cfg.obs_capture_mode.description(lang)),
                            None,
                            |ui| {
                                if compact_segmented(
                                    ui,
                                    &mut s.cfg.obs_capture_mode,
                                    &[
                                        (ObsCaptureMode::Standard.short_label(lang), ObsCaptureMode::Standard),
                                        (ObsCaptureMode::WindowCapture.short_label(lang), ObsCaptureMode::WindowCapture),
                                        (ObsCaptureMode::MaxVisibility.short_label(lang), ObsCaptureMode::MaxVisibility),
                                    ],
                                ) | reset_value_button(
                                    ui,
                                    &mut s.cfg.obs_capture_mode,
                                    ObsCaptureMode::Standard,
                                    ObsCaptureMode::Standard.short_label(lang),
                                ) {
                                    s.overlays_dirty = true;
                                    changed = true;
                                }
                            },
                        );
                        if obs_conflict_active {
                            ui.label(
                                RichText::new(obs_conflict_tip)
                                    .size(11.2)
                                    .color(palette.status_warn),
                            );
                        }
                        row_divider(ui);
                        let dbd_cfg_note_id = egui::Id::new("dbd_config_folder_note");
                        let mut dbd_cfg_note: Option<(bool, String)> =
                            ui.ctx().data(|d| d.get_temp(dbd_cfg_note_id));
                        setting_row(
                            ui,
                            lang.t("Папка конфигурации DBD", "DBD Config Folder"),
                            Some(lang.t(
                                "Быстрый доступ к GameUserSettings.ini (WindowsClient · EGS · WinGDK)",
                                "Quick access to GameUserSettings.ini (WindowsClient · EGS · WinGDK)",
                            )),
                            None,
                            |ui| {
                                if secondary_button(
                                    ui,
                                    lang.t("Открыть папку конфига DBD", "Open DBD Config Folder"),
                                    Vec2::new(0.0, 26.0),
                                )
                                .clicked()
                                {
                                    match super::open_dbd_config_folder() {
                                        Ok(dir) => {
                                            dbd_cfg_note = Some((false, dir.display().to_string()));
                                        }
                                        Err(err) => {
                                            dbd_cfg_note = Some((true, err));
                                        }
                                    }
                                    if let Some(ref note) = dbd_cfg_note {
                                        ui.ctx().data_mut(|d| {
                                            d.insert_temp(dbd_cfg_note_id, note.clone());
                                        });
                                    }
                                }
                            },
                        );
                        if let Some((is_err, ref note)) = dbd_cfg_note {
                            let disp = crate::i18n::localize_status(note, lang);
                            ui.label(
                                RichText::new(disp)
                                    .size(11.0)
                                    .color(if is_err { palette.danger_text } else { palette.status_ok }),
                            );
                        }
                        row_divider(ui);
                        ui.label(
                            RichText::new(lang.t(
                                "Fullscreen и ReShade: используется DXGI Desktop Duplication (с поддержкой HDR и ReShade) и окна HWND_TOPMOST поверх Borderless и Fullscreen. Если DBD запущена от администратора, перезапуск с правами доступен во вкладке Auto Bloodweb.",
                                "Fullscreen & ReShade: uses DXGI Desktop Duplication (HDR & ReShade resilient) and HWND_TOPMOST overlays over Borderless and Fullscreen. If DBD runs elevated, one-click Admin relaunch is available in Auto Bloodweb.",
                            ))
                            .size(11.3)
                            .color(palette.muted),
                        );
                    },
                );
                if obs_conflict_active && !gen_adv_open {
                    ui.add_space(4.0);
                    ui.label(
                        RichText::new(obs_conflict_tip)
                            .size(11.2)
                            .color(palette.status_warn),
                    );
                }
            });
        }

        ui.add_space(12.0);
        self.ui_diagnostics_section(ui);

        {
            let mut s = self.shared.write_or_recover();
            ui.add_space(12.0);
            let force_open_res = has_glass_section_request(ui.ctx(), &["resolution"]);
            glass_section(ui, "resolution");
            section_label(ui, lang.t("РАЗРЕШЕНИЕ И ОБЛАСТЬ ИГРЫ", "GAME RESOLUTION & VIEWPORT"));
            settings_group(ui, |ui| {
                let mut vp_changed = false;
                let detected_win = s.last_dbd_window;
                let live_vp = s.resolve_viewport(detected_win);
                // Live readout bar showing detected DBD client window -> active viewport -> logical render size
                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing.x = 6.0;
                    if let (Some(client), Some(vp)) = (detected_win, live_vp) {
                        status_dot(ui, palette.status_ok);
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
                        status_dot(ui, palette.status_idle);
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

                let is_non_auto_vp = s.cfg.game_viewport_mode != GameViewportMode::Auto;
                let vp_summary = s.cfg.game_viewport_mode.short_label(lang);
                disclosure_row(
                    ui,
                    "settings_resolution_options",
                    lang.t(
                        "Настроить соотношение сторон, 4:3 и чёрные полосы",
                        "Configure aspect ratio, 4:3 & black bars",
                    ),
                    Some(vp_summary),
                    is_non_auto_vp,
                    force_open_res,
                    |ui| {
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
                            if reset_value_button(
                                ui,
                                &mut s.cfg.game_viewport_mode,
                                GameViewportMode::Auto,
                                GameViewportMode::Auto.short_label(lang),
                            ) {
                                vp_changed = true;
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
                    },
                );

                if vp_changed {
                    s.cfg.fix();
                    s.hud_view = None;
                    s.invalidate_vision();
                    changed = true;
                }
            });

            ui.add_space(14.0);
            let jumped_hotkeys = has_glass_section_request(ui.ctx(), &["hotkeys"]);
            let hk_hdr_col = if palette.glass {
                Color32::from_rgb(196, 212, 236)
            } else if palette.quiet {
                palette.secondary
            } else {
                Color32::from_rgb(176, 196, 224)
            };
            ui.horizontal(|ui| {
                glass_section(ui, "hotkeys");
                ui.label(text_medium(
                    lang.t("ГОРЯЧИЕ КЛАВИШИ", "HOTKEYS"),
                    if palette.quiet { 11.6 } else { 11.4 },
                    hk_hdr_col,
                ));
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if secondary_button(ui, lang.t("Сбросить по умолчанию", "Reset Defaults"), Vec2::new(0.0, 22.0)).clicked() {
                        s.cfg.hotkeys = crate::config::default_hotkeys();
                        self.editing_hotkey = None;
                        self.hotkey_just_opened = false;
                        ui.ctx().data_mut(|d| {
                            d.remove::<(String, String)>(egui::Id::new("hk_pending_conflict"));
                            d.insert_temp(egui::Id::new("hk_manual_type_mode"), false);
                        });
                        changed = true;
                    }
                });
            });
            ui.add_space(if palette.quiet { 5.0 } else { 6.0 });
            settings_group(ui, |ui| {
                ui.label(
                    RichText::new(lang.t(
                        "Кликните по клавише и нажмите нужную комбинацию клавиатуры или мыши (MButton / Mouse4 / Mouse5 · Esc отмена · «Ввод» для ручного ввода)",
                        "Click a keybind and press any keyboard or mouse button (MButton / Mouse4 / Mouse5 · Esc to cancel · 'Type' for manual entry)",
                    ))
                    .size(11.5)
                    .color(palette.muted),
                );
                ui.add_space(6.0);
                // Quick category filter + search so 22 hotkeys stay effortless to scan & locate!
                let hk_filter_id = egui::Id::new("settings_hk_group_filter");
                let hk_search_id = egui::Id::new("settings_hk_search");
                let mut hk_filter: u8 = if jumped_hotkeys {
                    0
                } else {
                    ui.ctx().data(|d| d.get_temp(hk_filter_id)).unwrap_or(0)
                };
                let mut hk_search: String = if jumped_hotkeys {
                    String::new()
                } else {
                    ui.ctx().data(|d| d.get_temp(hk_search_id)).unwrap_or_default()
                };
                let hk_search_resp = ui
                    .horizontal_wrapped(|ui| {
                        ui.spacing_mut().item_spacing = Vec2::new(6.0, 6.0);
                        let resp = search_input(
                            ui,
                            &mut hk_search,
                            lang.t("Фильтр биндов…", "Filter keybinds…"),
                            180.0,
                        );
                        for (code, ru, en) in [
                            (0u8, "Все", "All"),
                            (1u8, "Общие", "General"),
                            (2u8, "Bloodweb", "Bloodweb"),
                            (3u8, "Карта и SWF", "Map & SWF"),
                            (4u8, "Бой и 1v1", "Match & 1v1"),
                            (5u8, "Винстрик и прицел", "Streak & Crosshair"),
                        ] {
                            if filter_chip(ui, hk_filter == code, lang.t(ru, en)).clicked() {
                                hk_filter = code;
                            }
                        }
                        resp
                    })
                    .inner;
                let manual_mode_id = egui::Id::new("hk_manual_type_mode");
                let pending_conflict_id = egui::Id::new("hk_pending_conflict");
                let mut manual_mode = ui.ctx().data(|d| d.get_temp::<bool>(manual_mode_id).unwrap_or(false));
                let mut pending_conflict: Option<(String, String)> =
                    ui.ctx().data(|d| d.get_temp::<(String, String)>(pending_conflict_id));
                let hk_filter_focused = hk_search_resp.has_focus()
                    || hk_search_resp.gained_focus()
                    || ui.ctx().memory(|m| m.has_focus(hk_search_resp.id));
                let hk_filter_active =
                    hk_filter_focused || hk_search_resp.clicked() || hk_search_resp.changed();
                let other_text_focused =
                    !manual_mode && !self.hotkey_just_opened && ui.ctx().wants_keyboard_input();
                if (hk_filter_active || other_text_focused) && self.editing_hotkey.is_some() {
                    self.editing_hotkey = None;
                    self.hotkey_just_opened = false;
                    manual_mode = false;
                    pending_conflict = None;
                }
                ui.ctx().data_mut(|d| {
                    d.insert_temp(hk_filter_id, hk_filter);
                    d.insert_temp(hk_search_id, hk_search.clone());
                });
                ui.add_space(6.0);

                let hotkey_group = |id: &str| -> u8 {
                    if matches!(id, "edit" | "profile_next") {
                        1
                    } else if id.starts_with("bw_") {
                        2
                    } else if id.starts_with("map_") || id == "swf_map_ping" {
                        3
                    } else if id.starts_with("ds_") || id.starts_with("tp_") || id.starts_with("t_") {
                        4
                    } else {
                        5
                    }
                };
                let group_title = |grp: u8| -> &'static str {
                    match grp {
                        1 => lang.t("ОБЩИЕ", "GENERAL"),
                        2 => "AUTO BLOODWEB",
                        3 => lang.t("КАРТА И SWF", "MAP & SWF"),
                        4 => lang.t("DS, ПЕРКИ И 1V1", "DS, PERKS & 1V1"),
                        _ => lang.t("ВИНСТРИК И ПРИЦЕЛ", "WINSTREAK & CROSSHAIR"),
                    }
                };
                if pending_conflict
                    .as_ref()
                    .is_some_and(|(pid, _)| self.editing_hotkey.as_deref() != Some(pid.as_str()))
                {
                    pending_conflict = None;
                }
                let q_hk = hk_search.trim();
                let mut rendered_any = false;
                let mut last_group: Option<u8> = None;
                for (id, _title, def) in HOTKEY_LIST.iter() {
                    let grp = hotkey_group(id);
                    let editing_this = self.editing_hotkey.as_deref() == Some(*id);
                    let title_loc = crate::i18n::hotkey_title(id, lang);
                    let cur = s.cfg.hotkeys.get(*id).cloned().unwrap_or_default();
                    if !editing_this {
                        if hk_filter != 0 && grp != hk_filter {
                            continue;
                        }
                        if !q_hk.is_empty()
                            && !search_text_matches_with_layout(title_loc, q_hk)
                            && !search_text_matches_with_layout(&cur, q_hk)
                        {
                            continue;
                        }
                    }
                    if hk_filter == 0 && q_hk.is_empty() && last_group != Some(grp) {
                        if rendered_any {
                            ui.add_space(8.0);
                        }
                        ui.label(text_medium(group_title(grp), 10.8, palette.muted));
                        ui.add_space(2.0);
                        last_group = Some(grp);
                    } else if rendered_any {
                        row_divider(ui);
                    }
                    rendered_any = true;
                    let cur_valid = KeyCombo::parse(&cur).is_some();
                    let mut row_conflict_banner: Option<(String, Vec<crate::ui::hotkeys::HotkeyConflict>)> = None;
                    ui.horizontal(|ui| {
                        ui.set_min_height(26.0);
                        ui.label(RichText::new(title_loc).size(12.5).color(palette.text));
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if self.editing_hotkey.as_deref() == Some(*id) {
                                let esc_pressed = ui.input(|i| i.key_pressed(egui::Key::Escape));
                                if secondary_button(ui, "X", Vec2::new(24.0, 24.0)).clicked() || esc_pressed {
                                    if esc_pressed {
                                        ui.input_mut(|i| {
                                            i.consume_key(egui::Modifiers::NONE, egui::Key::Escape);
                                        });
                                    }
                                    self.editing_hotkey = None;
                                    self.hotkey_just_opened = false;
                                    manual_mode = false;
                                    pending_conflict = None;
                                } else if manual_mode {
                                    let pre_valid = KeyCombo::parse(self.hotkey_buf.trim()).is_some();
                                    let ok_clicked = ui
                                        .add_enabled(
                                            pre_valid,
                                            egui::Button::new(RichText::new("OK").size(11.5).strong())
                                                .corner_radius(CornerRadius::same(5))
                                                .min_size(Vec2::new(36.0, 24.0)),
                                        )
                                        .clicked();
                                    let te = ui.add(
                                        egui::TextEdit::singleline(&mut self.hotkey_buf).desired_width(120.0),
                                    );
                                    if self.hotkey_just_opened {
                                        te.request_focus();
                                        self.hotkey_just_opened = false;
                                    }
                                    // Re-read & validate AFTER TextEdit processes this frame's keystrokes
                                    // so typing e.g. "0" + Enter in the same frame commits "F10", not "F1".
                                    let trimmed_buf = self.hotkey_buf.trim().to_owned();
                                    let valid_buf = KeyCombo::parse(&trimmed_buf).is_some();
                                    let manual_conflicts = if valid_buf {
                                        find_hotkey_conflicts(&s.cfg, id, &trimmed_buf, lang)
                                    } else {
                                        Vec::new()
                                    };
                                    let enter_commit =
                                        te.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
                                    if !valid_buf {
                                        ui.label(RichText::new(lang.t("Неверная клавиша", "Invalid key")).size(11.0).color(palette.danger_text));
                                    } else if !manual_conflicts.is_empty() {
                                        row_conflict_banner = Some((trimmed_buf.clone(), manual_conflicts));
                                    }
                                    if (ok_clicked || enter_commit) && valid_buf {
                                        if enter_commit {
                                            ui.input_mut(|i| {
                                                i.consume_key(egui::Modifiers::NONE, egui::Key::Enter);
                                            });
                                        }
                                        s.cfg.hotkeys.insert((*id).to_string(), trimmed_buf);
                                        self.editing_hotkey = None;
                                        self.hotkey_just_opened = false;
                                        manual_mode = false;
                                        pending_conflict = None;
                                        changed = true;
                                    }
                                } else if let Some((_, ref pcombo)) = pending_conflict {
                                    let pcombo_owned = pcombo.clone();
                                    let conflicts = find_hotkey_conflicts(&s.cfg, id, &pcombo_owned, lang);
                                    let enter_confirm = !had_kb_focus
                                        && !ui.ctx().wants_keyboard_input()
                                        && ui.input(|i| i.key_pressed(egui::Key::Enter));
                                    if secondary_button(
                                        ui,
                                        lang.t("Другая", "Re-pick"),
                                        Vec2::new(0.0, 24.0),
                                    )
                                    .clicked()
                                    {
                                        pending_conflict = None;
                                        self.hotkey_just_opened = true;
                                        ui.ctx().request_repaint();
                                    } else if primary_button(
                                        ui,
                                        lang.t("Сохранить всё равно", "Save Anyway"),
                                        Vec2::new(0.0, 24.0),
                                    )
                                    .clicked()
                                        || enter_confirm
                                    {
                                        if enter_confirm {
                                            ui.input_mut(|i| {
                                                i.consume_key(egui::Modifiers::NONE, egui::Key::Enter);
                                            });
                                        }
                                        s.cfg.hotkeys.insert((*id).to_string(), pcombo_owned);
                                        self.editing_hotkey = None;
                                        self.hotkey_just_opened = false;
                                        pending_conflict = None;
                                        changed = true;
                                    } else {
                                        egui::Frame::new()
                                            .fill(Color32::from_rgba_unmultiplied(245, 158, 11, 22))
                                            .stroke(Stroke::new(1.0_f32, palette.status_warn))
                                            .corner_radius(CornerRadius::same(7))
                                            .inner_margin(egui::Margin::symmetric(8, 3))
                                            .show(ui, |ui| {
                                                ui.label(
                                                    RichText::new(&pcombo_owned)
                                                        .monospace()
                                                        .size(11.3)
                                                        .color(palette.status_warn),
                                                );
                                            });
                                        if !conflicts.is_empty() {
                                            row_conflict_banner = Some((pcombo_owned, conflicts));
                                        }
                                    }
                                } else {
                                    // Click-to-record live keyboard + mouse capture (supports MButton / Mouse4 / Mouse5!)
                                    let switched_to_manual =
                                        secondary_button(ui, lang.t("Ввод", "Type"), Vec2::new(48.0, 24.0)).clicked();
                                    if switched_to_manual {
                                        manual_mode = true;
                                        pending_conflict = None;
                                        self.hotkey_just_opened = true;
                                        ui.ctx().request_repaint();
                                    }
                                    egui::Frame::new()
                                        .fill(palette.active)
                                        .stroke(Stroke::new(1.2_f32, palette.accent))
                                        .corner_radius(CornerRadius::same(7))
                                        .inner_margin(egui::Margin::symmetric(10, 4))
                                        .show(ui, |ui| {
                                            ui.label(text_medium(
                                                lang.t("Нажмите клавишу / мышь…", "Press key or mouse…"),
                                                11.3,
                                                palette.accent_on_container,
                                            ));
                                        });
                                    if !switched_to_manual {
                                        if self.hotkey_just_opened {
                                            self.hotkey_just_opened = false;
                                        } else if !had_kb_focus
                                            && !ui.ctx().wants_keyboard_input()
                                            && !hk_filter_active
                                        {
                                            if let Some(captured) = capture_hotkey_input(ui.ctx()) {
                                                let conflicts = find_hotkey_conflicts(&s.cfg, id, &captured, lang);
                                                if conflicts.is_empty() {
                                                    s.cfg.hotkeys.insert((*id).to_string(), captured);
                                                    self.editing_hotkey = None;
                                                    self.hotkey_just_opened = false;
                                                    changed = true;
                                                } else {
                                                    pending_conflict = Some(((*id).to_owned(), captured));
                                                    ui.ctx().request_repaint();
                                                }
                                            }
                                        }
                                        // Always keep the 24ms repaint alive while recording (even on frame 1)
                                        // so stationary Mouse4 / Mouse5 / MButton presses are captured immediately!
                                        if self.editing_hotkey.is_some() {
                                            ui.ctx().request_repaint_after(Duration::from_millis(24));
                                        }
                                    }
                                }
                            } else {
                                let existing_conflicts = find_hotkey_conflicts(&s.cfg, id, &cur, lang);
                                let has_conflict = !existing_conflicts.is_empty();
                                let btn_text = if has_conflict {
                                    format!("⚠ {cur}")
                                } else {
                                    cur.clone()
                                };
                                let btn = egui::Button::new(
                                    RichText::new(btn_text)
                                        .monospace()
                                        .size(11.5)
                                        .color(if !cur_valid {
                                            palette.danger_text
                                        } else if has_conflict {
                                            palette.status_warn
                                        } else {
                                            palette.text
                                        }),
                                )
                                .fill(palette.track)
                                .stroke(Stroke::new(
                                    1.0_f32,
                                    if has_conflict { palette.status_warn } else { palette.border },
                                ))
                                .corner_radius(CornerRadius::same(8))
                                .min_size(Vec2::new(76.0, 25.0));
                                let mut resp = ui.add(btn).on_hover_cursor(egui::CursorIcon::PointingHand);
                                if has_conflict {
                                    let names = format_conflict_labels(&existing_conflicts);
                                    let tip = if lang.is_en() {
                                        format!("⚠ Keybind conflict with: {names}")
                                    } else {
                                        format!("⚠ Клавиша также назначена на: {names}")
                                    };
                                    resp = resp.on_hover_text(tip);
                                }
                                if resp.clicked() {
                                    ui.memory_mut(|m| {
                                        if let Some(focused) = m.focused() {
                                            m.surrender_focus(focused);
                                        }
                                    });
                                    self.editing_hotkey = Some((*id).to_string());
                                    self.hotkey_buf = cur.clone();
                                    self.hotkey_just_opened = true;
                                    manual_mode = false;
                                    pending_conflict = None;
                                }
                                if cur != *def && reset_default_button(ui, def) {
                                    let def_conflicts = find_hotkey_conflicts(&s.cfg, id, def, lang);
                                    if def_conflicts.is_empty() {
                                        s.cfg.hotkeys.insert((*id).to_string(), (*def).to_string());
                                        changed = true;
                                    } else {
                                        self.editing_hotkey = Some((*id).to_string());
                                        self.hotkey_buf = (*def).to_string();
                                        self.hotkey_just_opened = false;
                                        manual_mode = false;
                                        pending_conflict = Some(((*id).to_owned(), (*def).to_string()));
                                        ui.ctx().request_repaint();
                                    }
                                }
                            }
                        });
                    });
                    if let Some((combo_str, conflicts)) = row_conflict_banner {
                        let names = format_conflict_labels(&conflicts);
                        let msg = if lang.is_en() {
                            format!("⚠ \"{combo_str}\" is already used by: {names}")
                        } else {
                            format!("⚠ «{combo_str}» уже используется: {names}")
                        };
                        ui.add_space(2.0);
                        ui.label(RichText::new(msg).size(11.2).color(palette.status_warn));
                    }
                }
                if !rendered_any {
                    ui.add_space(8.0);
                    ui.label(
                        RichText::new(lang.t(
                            "По фильтру ничего не найдено.",
                            "No matching keybinds found.",
                        ))
                        .size(12.0)
                        .color(palette.muted),
                    );
                }
                ui.ctx().data_mut(|d| {
                    d.insert_temp(manual_mode_id, manual_mode);
                    if let Some(pair) = pending_conflict {
                        d.insert_temp::<(String, String)>(pending_conflict_id, pair);
                    } else {
                        d.remove::<(String, String)>(pending_conflict_id);
                    }
                });
                let window_focused = ui.ctx().input(|i| i.focused);
                let settings_text_focused = window_focused
                    && !self.tutorial.is_open()
                    && (hk_filter_focused || ui.ctx().wants_keyboard_input());
                s.hotkey_editing = self.editing_hotkey.is_some() || settings_text_focused;
            });
        }
        if let Some(act) = shortcut_action {
            let was_existing = matches!(
                self.shared.read_or_recover().desktop_shortcut_status,
                Some(
                    crate::desktop_shortcut::ShortcutStatus::UpToDate
                        | crate::desktop_shortcut::ShortcutStatus::Outdated
                        | crate::desktop_shortcut::ShortcutStatus::Unrelated
                )
            );
            let sh_sc = self.shared.clone();
            let ctx_sc = ui.ctx().clone();
            std::thread::spawn(move || {
                crate::set_background_thread_priority(true);
                match act {
                    ShortcutUiAction::Inspect => {
                        let status = crate::desktop_shortcut::inspect_desktop_shortcut();
                        let mut s = sh_sc.write_or_recover();
                        s.desktop_shortcut_status = Some(status);
                        s.desktop_shortcut_syncing = false;
                    }
                    ShortcutUiAction::CreateOrUpdate => {
                        match crate::desktop_shortcut::create_or_update_desktop_shortcut() {
                            Ok(status) => {
                                let mut s = sh_sc.write_or_recover();
                                s.desktop_shortcut_status = Some(status);
                                s.desktop_shortcut_syncing = false;
                                s.desktop_shortcut_note = Some((
                                    false,
                                    if was_existing {
                                        "Ярлык на рабочем столе обновлён.".into()
                                    } else {
                                        "Ярлык создан на рабочем столе.".into()
                                    },
                                ));
                            }
                            Err(err) => {
                                let mut s = sh_sc.write_or_recover();
                                s.desktop_shortcut_syncing = false;
                                s.desktop_shortcut_note = Some((true, err));
                            }
                        }
                    }
                    ShortcutUiAction::Remove => {
                        match crate::desktop_shortcut::remove_desktop_shortcut() {
                            Ok(status) => {
                                let mut s = sh_sc.write_or_recover();
                                s.desktop_shortcut_status = Some(status);
                                s.desktop_shortcut_syncing = false;
                                s.desktop_shortcut_note =
                                    Some((false, "Ярлык удалён с рабочего стола.".into()));
                            }
                            Err(err) => {
                                let mut s = sh_sc.write_or_recover();
                                s.desktop_shortcut_syncing = false;
                                s.desktop_shortcut_note = Some((true, err));
                            }
                        }
                    }
                }
                ctx_sc.request_repaint();
            });
        }
        if reload_portrait {
            reload_portrait_async(&self.shared, self.root.clone());
        }
        if changed {
            self.mark_dirty();
        }
        if launch_tutorial {
            self.start_tutorial_from_settings(ui.ctx());
        }
    }
}

fn egui_key_to_vk(key: egui::Key) -> Option<i32> {
    use egui::Key;
    Some(match key {
        Key::F1 => 0x70,
        Key::F2 => 0x71,
        Key::F3 => 0x72,
        Key::F4 => 0x73,
        Key::F5 => 0x74,
        Key::F6 => 0x75,
        Key::F7 => 0x76,
        Key::F8 => 0x77,
        Key::F9 => 0x78,
        Key::F10 => 0x79,
        Key::F11 => 0x7A,
        Key::F12 => 0x7B,
        Key::ArrowUp => 0x26,
        Key::ArrowDown => 0x28,
        Key::ArrowLeft => 0x25,
        Key::ArrowRight => 0x27,
        Key::Space => 0x20,
        Key::Tab => 0x09,
        Key::Insert => 0x2D,
        Key::Delete => 0x2E,
        Key::Home => 0x24,
        Key::End => 0x23,
        Key::PageUp => 0x21,
        Key::PageDown => 0x22,
        Key::Num0 => 0x30,
        Key::Num1 => 0x31,
        Key::Num2 => 0x32,
        Key::Num3 => 0x33,
        Key::Num4 => 0x34,
        Key::Num5 => 0x35,
        Key::Num6 => 0x36,
        Key::Num7 => 0x37,
        Key::Num8 => 0x38,
        Key::Num9 => 0x39,
        Key::A => b'A' as i32,
        Key::B => b'B' as i32,
        Key::C => b'C' as i32,
        Key::D => b'D' as i32,
        Key::E => b'E' as i32,
        Key::F => b'F' as i32,
        Key::G => b'G' as i32,
        Key::H => b'H' as i32,
        Key::I => b'I' as i32,
        Key::J => b'J' as i32,
        Key::K => b'K' as i32,
        Key::L => b'L' as i32,
        Key::M => b'M' as i32,
        Key::N => b'N' as i32,
        Key::O => b'O' as i32,
        Key::P => b'P' as i32,
        Key::Q => b'Q' as i32,
        Key::R => b'R' as i32,
        Key::S => b'S' as i32,
        Key::T => b'T' as i32,
        Key::U => b'U' as i32,
        Key::V => b'V' as i32,
        Key::W => b'W' as i32,
        Key::X => b'X' as i32,
        Key::Y => b'Y' as i32,
        Key::Z => b'Z' as i32,
        _ => return None,
    })
}

/// Captures a single pressed keyboard or extra mouse button (`MButton`, `Mouse4`, `Mouse5`)
/// together with held Ctrl/Alt/Shift modifiers for click-to-record hotkey rebinding.
pub(in crate::ui) fn capture_hotkey_input(ctx: &egui::Context) -> Option<String> {
    let from_events = ctx.input(|i| {
        let ctrl = i.modifiers.ctrl || i.modifiers.command;
        let alt = i.modifiers.alt;
        let shift = i.modifiers.shift;
        for ev in &i.events {
            match ev {
                egui::Event::Key {
                    key,
                    physical_key,
                    pressed: true,
                    repeat: false,
                    modifiers,
                } => {
                    if *key == egui::Key::Escape || *key == egui::Key::Enter {
                        continue;
                    }
                    let c = modifiers.ctrl || modifiers.command || ctrl;
                    let a = modifiers.alt || alt;
                    let s = modifiers.shift || shift;
                    if let Some(vk) = egui_key_to_vk(*key).or_else(|| physical_key.and_then(egui_key_to_vk)) {
                        if let Some(combo) = crate::input::format_key_combo(c, a, s, vk) {
                            return Some(combo);
                        }
                    }
                }
                egui::Event::PointerButton {
                    button,
                    pressed: true,
                    modifiers,
                    ..
                } => {
                    let vk = match button {
                        egui::PointerButton::Middle => Some(0x04),
                        egui::PointerButton::Extra1 => Some(0x05),
                        egui::PointerButton::Extra2 => Some(0x06),
                        _ => None,
                    };
                    if let Some(vk) = vk {
                        let c = modifiers.ctrl || modifiers.command || ctrl;
                        let a = modifiers.alt || alt;
                        let s = modifiers.shift || shift;
                        if let Some(combo) = crate::input::format_key_combo(c, a, s, vk) {
                            return Some(combo);
                        }
                    }
                }
                _ => {}
            }
        }
        None
    });
    if from_events.is_some() {
        return from_events;
    }
    #[cfg(not(test))]
    {
        if let Some(vk) = crate::input::pressed_recordable_mouse_vk() {
            let (ctrl, alt, shift) = ctx.input(|i| (i.modifiers.ctrl || i.modifiers.command, i.modifiers.alt, i.modifiers.shift));
            return crate::input::format_key_combo(ctrl, alt, shift, vk);
        }
    }
    None
}
