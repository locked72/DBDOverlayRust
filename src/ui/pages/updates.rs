use crate::ui::*;

impl DbdSuiteApp {
    pub(in crate::ui) fn ui_updates(&mut self, ui: &mut egui::Ui) {
        use crate::updater::{Status, VERSION};
        let lang = current_lang(ui.ctx());

        let mut check = false;
        let mut download = false;
        let mut check_rollback = false;
        let mut download_rollback = false;
        let mut cancel_rollback = false;
        let palette = ui_palette(ui);
        glass_section(ui, "updates");
        section_label(ui, lang.t("ОБНОВЛЕНИЯ", "UPDATES"));
        settings_group(ui, |ui| {
            let busy = matches!(
                self.updater.status,
                Status::Checking | Status::CheckingRollback | Status::Downloading(..) | Status::Restarting
            );
            let is_rollback_op = self.updater.is_rollback();

            setting_row(ui, lang.t("Версия приложения", "App Version"), Some(&format!("v{VERSION}")), None, |ui| {
                ui.spacing_mut().item_spacing.x = 6.0;
                if !busy {
                    check = secondary_button(
                        ui,
                        lang.t("Проверить обновления", "Check for Updates"),
                        Vec2::new(0.0, 26.0),
                    )
                    .clicked();
                    if !matches!(self.updater.status, Status::RollbackAvailable(_)) {
                        check_rollback = secondary_button(
                            ui,
                            lang.t("Откат версии", "Roll Back"),
                            Vec2::new(0.0, 26.0),
                        )
                        .on_hover_text(lang.t(
                            "Найти и установить предыдущий стабильный релиз с GitHub (настройки и профили сохранятся)",
                            "Find and install the previous stable GitHub release (settings and profiles are preserved)",
                        ))
                        .clicked();
                    }
                }
            });
            match &self.updater.status {
                Status::Idle => {}
                Status::Checking => { ui.label(lang.t("Проверяю релизы на GitHub…", "Checking GitHub releases…")); }
                Status::CheckingRollback => {
                    ui.label(lang.t("Ищу предыдущую версию на GitHub…", "Looking for previous GitHub release…"));
                }
                Status::Current => { ui.label(lang.t("Установлена актуальная версия.", "You are on the latest version.")); }
                Status::NoRelease => { ui.label(lang.t("На GitHub пока нет опубликованных релизов.", "No published releases found on GitHub yet.")); }
                Status::NoPreviousRelease => {
                    ui.label(lang.t(
                        "Предыдущая совместимая версия на GitHub не найдена.",
                        "No compatible previous release found on GitHub.",
                    ));
                }
                Status::Available(release) => {
                    row_divider(ui);
                    let info = format!("{:.1} {}", release.size as f64 / (1024.0 * 1024.0), lang.t("МБ", "MB"));
                    let avail_title = if lang.is_en() {
                        format!("Version v{} available", release.version)
                    } else {
                        format!("Доступна версия v{}", release.version)
                    };
                    setting_row(ui, &avail_title, Some(&info), None, |ui| {
                        download = primary_button(ui, lang.t("Скачать и перезапустить", "Download & Restart"), Vec2::new(0.0, 26.0)).clicked();
                    });
                    if !release.notes.trim().is_empty() {
                        let palette = ui_palette(ui);
                        let filtered = select_update_notes_for_lang(&release.notes, lang);
                        if !filtered.is_empty() {
                            egui::CollapsingHeader::new(lang.t("Что изменилось", "Release Notes"))
                                .id_salt("update_release_notes")
                                .show(ui, |ui| {
                                    render_update_notes(ui, &filtered, palette);
                                });
                        }
                    }
                }
                Status::RollbackAvailable(release) => {
                    row_divider(ui);
                    let info = format!("{:.1} {}", release.size as f64 / (1024.0 * 1024.0), lang.t("МБ", "MB"));
                    let rb_title = if lang.is_en() {
                        format!("Previous version v{}", release.version)
                    } else {
                        format!("Предыдущая версия v{}", release.version)
                    };
                    setting_row(ui, &rb_title, Some(&info), None, |ui| {
                        ui.spacing_mut().item_spacing.x = 6.0;
                        download_rollback = primary_button(
                            ui,
                            lang.t("Откатиться и перезапустить", "Roll Back & Restart"),
                            Vec2::new(0.0, 26.0),
                        )
                        .clicked();
                        cancel_rollback = secondary_button(
                            ui,
                            lang.t("Отмена", "Cancel"),
                            Vec2::new(0.0, 26.0),
                        )
                        .clicked();
                    });
                    if !release.notes.trim().is_empty() {
                        let palette = ui_palette(ui);
                        let filtered = select_update_notes_for_lang(&release.notes, lang);
                        if !filtered.is_empty() {
                            egui::CollapsingHeader::new(lang.t("Что изменилось", "Release Notes"))
                                .id_salt("rollback_release_notes")
                                .show(ui, |ui| {
                                    render_update_notes(ui, &filtered, palette);
                                });
                        }
                    }
                }
                Status::Downloading(progress, size) => {
                    let received = progress.load(Ordering::Relaxed);
                    let fraction = (received as f32 / (*size).max(1) as f32).min(1.0);
                    let target = self.updater.target_version();
                    let message = if received >= *size && *size > 0 {
                        match target {
                            Some(ver) if lang.is_en() => format!("Verifying and unpacking v{ver}"),
                            Some(ver) => format!("Проверяю и распаковываю v{ver}"),
                            None => lang
                                .t("Проверяю и распаковываю архив", "Verifying and unpacking archive")
                                .to_owned(),
                        }
                    } else if is_rollback_op {
                        match target {
                            Some(ver) if lang.is_en() => format!("Downloading v{ver}"),
                            Some(ver) => format!("Скачиваю версию v{ver}"),
                            None => lang
                                .t("Скачиваю предыдущую версию", "Downloading previous version")
                                .to_owned(),
                        }
                    } else {
                        match target {
                            Some(ver) if lang.is_en() => format!("Downloading update v{ver}"),
                            Some(ver) => format!("Скачиваю обновление v{ver}"),
                            None => lang.t("Скачиваю обновление", "Downloading update").to_owned(),
                        }
                    };
                    ui.add(egui::ProgressBar::new(fraction).text(message));
                }
                Status::Restarting => {
                    let target = self.updater.target_version();
                    let text = if is_rollback_op {
                        match target {
                            Some(ver) if lang.is_en() => format!("Restarting overlay to roll back to v{ver}…"),
                            Some(ver) => format!("Перезапускаю оверлей для отката на v{ver}…"),
                            None => lang
                                .t("Перезапускаю оверлей для отката…", "Restarting overlay to roll back…")
                                .to_owned(),
                        }
                    } else {
                        match target {
                            Some(ver) if lang.is_en() => format!("Restarting overlay to install v{ver}…"),
                            Some(ver) => format!("Перезапускаю оверлей для установки v{ver}…"),
                            None => lang.t("Перезапускаю оверлей…", "Restarting overlay…").to_owned(),
                        }
                    };
                    ui.label(text);
                }
                Status::Installed => { ui.label(lang.t("Обновление установлено.", "Update installed.")); }
                Status::RolledBack => {
                    ui.label(RichText::new(lang.t("Выполнен откат на предыдущую версию.", "Rolled back to the previous version.")).color(palette.status_ok));
                }
                Status::Error(message) => {
                    let msg = crate::i18n::localize_status(message, lang);
                    if let Some(ver) = self.updater.target_version() {
                        ui.horizontal_wrapped(|ui| {
                            ui.spacing_mut().item_spacing.x = 6.0;
                            ui.label(
                                RichText::new(format!("v{VERSION} → v{ver}"))
                                    .monospace()
                                    .size(11.5)
                                    .color(palette.muted),
                            );
                            ui.label(RichText::new(msg).color(palette.danger_text));
                        });
                    } else {
                        ui.label(RichText::new(msg).color(palette.danger_text));
                    }
                }
            }
        });
        ui.add_space(12.0);
        if check {
            self.update_prompt_deferred = true;
            self.update_modal_downloading = false;
            self.updater.check(ui.ctx().clone());
        } else if download {
            self.update_prompt_deferred = true;
            self.update_modal_downloading = false;
            self.updater.download(ui.ctx().clone());
        } else if check_rollback {
            self.update_prompt_deferred = true;
            self.update_modal_downloading = false;
            self.updater.check_rollback(ui.ctx().clone());
        } else if download_rollback {
            self.update_prompt_deferred = true;
            self.update_modal_downloading = false;
            self.updater.download_rollback(ui.ctx().clone());
        } else if cancel_rollback {
            self.updater.cancel_rollback();
        }
    }

    pub(in crate::ui) fn should_show_update_modal(&self, dismissed_version: &str) -> bool {
        if self.update_prompt_deferred || self.tutorial.is_open() {
            return false;
        }
        match &self.updater.status {
            crate::updater::Status::Available(release) => {
                if self.shared.read_or_recover().layout_studio_mode {
                    return false;
                }
                let dismissed = dismissed_version.trim().trim_start_matches(['v', 'V']);
                dismissed.is_empty() || release.version.to_string() != dismissed
            }
            crate::updater::Status::Downloading(..)
            | crate::updater::Status::Restarting
            | crate::updater::Status::Error(_) => self.update_modal_downloading,
            _ => false,
        }
    }

    pub(in crate::ui) fn ui_update_prompt_modal(&mut self, ctx: &egui::Context, palette: UiPalette, lang: UiLang) {
        use crate::updater::{Status, VERSION};
        use egui::{Pos2, Rect, Sense, StrokeKind};

        let dismissed = self
            .shared
            .read_or_recover()
            .cfg
            .dismissed_update_version
            .clone();
        if !self.should_show_update_modal(&dismissed) {
            return;
        }
        self.topbar_tools.close_popovers();

        let busy = matches!(
            self.updater.status,
            Status::Downloading(..) | Status::Restarting
        );
        if !busy && ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
            self.update_prompt_deferred = true;
            self.update_modal_downloading = false;
            return;
        }

        let screen = ctx.screen_rect();
        let mut scrim_clicked = false;
        // Full-window dimmed scrim placed in Order::Middle (strictly BELOW the Order::Foreground dialog
        // so clicking outside the modal can NEVER raise the scrim above the dialog and lock the UI!).
        egui::Area::new(egui::Id::new("update_modal_scrim"))
            .order(egui::Order::Middle)
            .fixed_pos(screen.min)
            .interactable(true)
            .show(ctx, |ui| {
                let (rect, resp) = ui.allocate_exact_size(screen.size(), Sense::click());
                if resp.clicked() {
                    scrim_clicked = true;
                }
                let scrim_col = if palette.glass {
                    Color32::from_rgba_unmultiplied(6, 9, 15, 148)
                } else {
                    Color32::from_rgba_unmultiplied(6, 8, 12, 178)
                };
                ui.painter().rect_filled(rect, CornerRadius::ZERO, scrim_col);
            });

        let mut action_download = false;
        let mut action_later = scrim_clicked && !busy;
        let mut action_dismiss: Option<String> = None;

        let modal_w = (screen.width() - 48.0).clamp(320.0, 520.0);
        let notes_max_h = (screen.height() * 0.42).clamp(160.0, 260.0);
        let radius = 12.0;
        let card_fill = if palette.glass {
            Color32::from_rgba_unmultiplied(16, 20, 28, 232)
        } else {
            palette.card
        };
        let card_stroke = if palette.glass {
            Stroke::new(1.0_f32, Color32::from_rgba_unmultiplied(204, 222, 248, 52))
        } else {
            Stroke::new(1.0_f32, palette.strong_border)
        };

        let area_resp = egui::Area::new(egui::Id::new("update_modal_dialog"))
            .order(egui::Order::Foreground)
            .anchor(egui::Align2::CENTER_CENTER, egui::Vec2::ZERO)
            .interactable(true)
            .show(ctx, |ui| {
                // Reserve glass_surface slot BEFORE painting card contents so text & buttons stay sharp!
                let glass_slot = palette.glass.then(|| ui.painter().add(egui::Shape::Noop));
                let card = egui::Frame::new()
                    .fill(card_fill)
                    .stroke(card_stroke)
                    .corner_radius(CornerRadius::same(radius as u8))
                    .shadow(egui::Shadow {
                        offset: [0, 14],
                        blur: 36,
                        spread: 0,
                        color: Color32::from_black_alpha(160),
                    })
                    .inner_margin(egui::Margin::same(20))
                    .show(ui, |ui| {
                        let inner_w = modal_w - 40.0;
                        ui.set_width(inner_w);
                        ui.set_max_width(inner_w);
                        ui.spacing_mut().item_spacing.y = 12.0;

                        let current_ver = VERSION.split('-').next().unwrap_or(VERSION);

                        // Header row: custom vector icon badge + title + version pill + close button
                        ui.horizontal(|ui| {
                            ui.spacing_mut().item_spacing.x = 12.0;
                            let is_err = matches!(self.updater.status, Status::Error(_));
                            let (badge_rect, _) = ui.allocate_exact_size(Vec2::splat(38.0), Sense::hover());
                            let (b_fill, b_stroke, b_fg) = if is_err {
                                (palette.danger_bg, palette.danger_border, palette.danger_text)
                            } else {
                                (
                                    palette.active,
                                    Color32::from_rgba_unmultiplied(palette.accent.r(), palette.accent.g(), palette.accent.b(), 72),
                                    palette.accent,
                                )
                            };
                            let bp = ui.painter();
                            bp.rect(
                                badge_rect,
                                CornerRadius::same(R_CONTAINER),
                                b_fill,
                                Stroke::new(1.0_f32, b_stroke),
                                StrokeKind::Inside,
                            );
                            let c = badge_rect.center();
                            if is_err {
                                bp.line_segment([Pos2::new(c.x, c.y - 6.0), Pos2::new(c.x, c.y + 1.5)], Stroke::new(2.0_f32, b_fg));
                                bp.circle_filled(Pos2::new(c.x, c.y + 5.5), 1.3, b_fg);
                            } else {
                                // Crisp download arrow + tray base
                                bp.line_segment([Pos2::new(c.x, c.y - 7.0), Pos2::new(c.x, c.y + 3.0)], Stroke::new(1.9_f32, b_fg));
                                bp.line_segment([Pos2::new(c.x - 4.5, c.y - 1.2), Pos2::new(c.x, c.y + 3.3)], Stroke::new(1.9_f32, b_fg));
                                bp.line_segment([Pos2::new(c.x + 4.5, c.y - 1.2), Pos2::new(c.x, c.y + 3.3)], Stroke::new(1.9_f32, b_fg));
                                bp.line_segment([Pos2::new(c.x - 6.0, c.y + 6.8), Pos2::new(c.x + 6.0, c.y + 6.8)], Stroke::new(1.9_f32, b_fg));
                            }

                            ui.vertical(|ui| {
                                ui.spacing_mut().item_spacing.y = 3.0;
                                let heading = match &self.updater.status {
                                    Status::Available(_) => lang.t("Доступно обновление", "Update Available"),
                                    Status::Downloading(..) => lang.t("Загрузка обновления", "Downloading Update"),
                                    Status::Restarting => lang.t("Установка обновления", "Installing Update"),
                                    Status::Error(_) => lang.t("Ошибка обновления", "Update Failed"),
                                    _ => lang.t("Обновление", "Update"),
                                };
                                ui.label(text_semibold(heading, 16.5, palette.text));
                                if let Some(target_ver) = self.updater.target_version() {
                                    let is_err = matches!(self.updater.status, Status::Error(_));
                                    let (pill_bg, pill_border, pill_fg) = if is_err {
                                        (palette.danger_bg, palette.danger_border, palette.danger_text)
                                    } else {
                                        (palette.success_bg, palette.success_border, palette.success_text)
                                    };
                                    ui.horizontal(|ui| {
                                        ui.spacing_mut().item_spacing.x = 6.0;
                                        ui.label(
                                            RichText::new(format!("v{current_ver}"))
                                                .monospace()
                                                .size(11.5)
                                                .color(palette.muted),
                                        );
                                        ui.label(RichText::new("->").size(11.0).color(palette.muted));
                                        egui::Frame::new()
                                            .fill(pill_bg)
                                            .stroke(Stroke::new(1.0_f32, pill_border))
                                            .corner_radius(CornerRadius::same(5))
                                            .inner_margin(egui::Margin::symmetric(6, 1))
                                            .show(ui, |ui| {
                                                ui.label(
                                                    RichText::new(format!("v{target_ver}"))
                                                        .monospace()
                                                        .size(11.5)
                                                        .strong()
                                                        .color(pill_fg),
                                                );
                                            });
                                        if let Status::Available(release) = &self.updater.status {
                                            let size_mb = release.size as f64 / (1024.0 * 1024.0);
                                            ui.label(
                                                RichText::new(format!("· {size_mb:.1} {}", lang.t("МБ", "MB")))
                                                    .size(11.5)
                                                    .color(palette.muted),
                                            );
                                        }
                                    });
                                } else {
                                    ui.label(
                                        RichText::new("DBDOverlaySuite")
                                            .size(11.5)
                                            .color(palette.muted),
                                    );
                                }
                            });

                            if !busy {
                                ui.with_layout(egui::Layout::right_to_left(egui::Align::Min), |ui| {
                                    let (close_rect, close_resp) = ui.allocate_exact_size(Vec2::splat(26.0), Sense::click());
                                    if close_resp.hovered() {
                                        ui.painter().rect_filled(close_rect, CornerRadius::same(R_CONTROL), palette.hover);
                                    }
                                    let cc = close_rect.center();
                                    let col = if close_resp.hovered() { palette.text } else { palette.muted };
                                    ui.painter().line_segment(
                                        [Pos2::new(cc.x - 4.0, cc.y - 4.0), Pos2::new(cc.x + 4.0, cc.y + 4.0)],
                                        Stroke::new(1.5_f32, col),
                                    );
                                    ui.painter().line_segment(
                                        [Pos2::new(cc.x + 4.0, cc.y - 4.0), Pos2::new(cc.x - 4.0, cc.y + 4.0)],
                                        Stroke::new(1.5_f32, col),
                                    );
                                    if close_resp.on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
                                        action_later = true;
                                    }
                                });
                            }
                        });

                        // Body section by updater state
                        match &self.updater.status {
                            Status::Available(release) => {
                                let notes_filtered = select_update_notes_for_lang(&release.notes, lang);
                                let notes_trimmed = notes_filtered.trim();
                                let notes_fill = if palette.glass {
                                    Color32::from_rgba_unmultiplied(10, 13, 19, 168)
                                } else {
                                    palette.track
                                };
                                egui::Frame::new()
                                    .fill(notes_fill)
                                    .stroke(Stroke::new(1.0_f32, palette.border))
                                    .corner_radius(CornerRadius::same(R_CONTAINER))
                                    .inner_margin(egui::Margin::symmetric(14, 12))
                                    .show(ui, |ui| {
                                        let notes_w = (inner_w - 28.0).max(200.0);
                                        ui.set_width(notes_w);
                                        ui.set_max_width(notes_w);
                                        if notes_trimmed.is_empty() {
                                            ui.add(
                                                egui::Label::new(
                                                    RichText::new(lang.t(
                                                        "Новая версия DBDOverlaySuite готова к установке. Все ваши настройки, профили и очереди сохранятся.",
                                                        "A new version of DBDOverlaySuite is ready to install. All your settings, profiles, and queues will be preserved.",
                                                    ))
                                                    .size(12.6)
                                                    .color(palette.secondary),
                                                )
                                                .wrap(),
                                            );
                                        } else {
                                            egui::ScrollArea::vertical()
                                                .id_salt("update_modal_notes_scroll")
                                                .max_height(notes_max_h)
                                                .auto_shrink([false, true])
                                                .show(ui, |ui| {
                                                    ui.set_max_width(ui.available_width());
                                                    render_update_notes(ui, notes_trimmed, palette);
                                                });
                                        }
                                    });

                                ui.add_space(2.0);
                                let ver_str = release.version.to_string();
                                let dismiss_tip = if lang.is_en() {
                                    format!("Skip startup prompts for v{ver_str}. You will still be notified when a newer version releases.")
                                } else {
                                    format!("Больше не напоминать о версии v{ver_str}. Для следующих версий окно снова появится.")
                                };

                                ui.horizontal(|ui| {
                                    // Left: subtle "Don't show again" ghost button
                                    let ghost_label = lang.t("Больше не показывать", "Don't show again");
                                    let ghost_btn = egui::Button::new(
                                        RichText::new(ghost_label).size(11.5).color(palette.muted),
                                    )
                                    .fill(Color32::TRANSPARENT)
                                    .stroke(Stroke::NONE)
                                    .corner_radius(CornerRadius::same(R_CONTROL))
                                    .min_size(Vec2::new(0.0, 30.0));
                                    if ui
                                        .add(ghost_btn)
                                        .on_hover_cursor(egui::CursorIcon::PointingHand)
                                        .on_hover_text(dismiss_tip)
                                        .clicked()
                                    {
                                        action_dismiss = Some(ver_str);
                                    }

                                    // Right: Later (secondary) + Download (primary)
                                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                        ui.spacing_mut().item_spacing.x = 8.0;
                                        if primary_button(ui, lang.t("Скачать", "Download"), Vec2::new(112.0, 32.0))
                                            .on_hover_cursor(egui::CursorIcon::PointingHand)
                                            .clicked()
                                        {
                                            action_download = true;
                                        }
                                        if secondary_button(ui, lang.t("Позже", "Later"), Vec2::new(82.0, 32.0))
                                            .on_hover_cursor(egui::CursorIcon::PointingHand)
                                            .clicked()
                                        {
                                            action_later = true;
                                        }
                                    });
                                });
                            }
                            Status::Downloading(progress, size) => {
                                let received = progress.load(Ordering::Relaxed);
                                let denom = (*size).max(1) as f32;
                                let fraction = (received as f32 / denom).clamp(0.0, 1.0);
                                let pct = (fraction * 100.0).round() as u32;
                                let status_msg = if received >= *size && *size > 0 {
                                    lang.t("Проверяю SHA-256 и распаковываю архив…", "Verifying SHA-256 and unpacking…")
                                } else {
                                    lang.t("Скачиваю обновление…", "Downloading update…")
                                };
                                let rec_mb = received as f64 / (1024.0 * 1024.0);
                                let tot_mb = *size as f64 / (1024.0 * 1024.0);
                                ui.horizontal(|ui| {
                                    ui.label(RichText::new(status_msg).size(12.2).color(palette.text));
                                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                        ui.label(
                                            RichText::new(format!("{rec_mb:.1} / {tot_mb:.1} {} · {pct}%", lang.t("МБ", "MB")))
                                                .monospace()
                                                .size(11.2)
                                                .color(palette.secondary),
                                        );
                                    });
                                });
                                let bar_w = ui.available_width();
                                let (bar_rect, _) = ui.allocate_exact_size(Vec2::new(bar_w, 8.0), Sense::hover());
                                ui.painter().rect_filled(bar_rect, CornerRadius::same(4), palette.track);
                                let fill_w = (bar_rect.width() * fraction).max(if fraction > 0.0 { 8.0 } else { 0.0 });
                                if fill_w > 0.0 {
                                    let fill_rect = Rect::from_min_size(bar_rect.min, Vec2::new(fill_w, bar_rect.height()));
                                    ui.painter().rect_filled(fill_rect, CornerRadius::same(4), palette.accent);
                                }
                                ui.label(
                                    RichText::new(lang.t(
                                        "После проверки архива оверлей автоматически перезапустится.",
                                        "The overlay will restart automatically once verification completes.",
                                    ))
                                    .size(11.5)
                                    .color(palette.muted),
                                );
                            }
                            Status::Restarting => {
                                let bar_w = ui.available_width();
                                let (bar_rect, _) = ui.allocate_exact_size(Vec2::new(bar_w, 8.0), Sense::hover());
                                ui.painter().rect_filled(bar_rect, CornerRadius::same(4), palette.status_ok);
                                ui.label(
                                    RichText::new(lang.t(
                                        "Перезапускаю DBDOverlaySuite для применения обновления…",
                                        "Restarting DBDOverlaySuite to apply the update…",
                                    ))
                                    .size(12.2)
                                    .color(palette.secondary),
                                );
                            }
                            Status::Error(message) => {
                                let msg = crate::i18n::localize_status(message, lang);
                                egui::Frame::new()
                                    .fill(palette.danger_bg)
                                    .stroke(Stroke::new(1.0_f32, palette.danger_border))
                                    .corner_radius(CornerRadius::same(10))
                                    .inner_margin(egui::Margin::symmetric(12, 10))
                                    .show(ui, |ui| {
                                        ui.set_min_width(ui.available_width());
                                        ui.label(RichText::new(msg).size(12.2).color(palette.danger_text));
                                    });
                                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                    if secondary_button(ui, lang.t("Закрыть", "Close"), Vec2::new(92.0, 30.0))
                                        .on_hover_cursor(egui::CursorIcon::PointingHand)
                                        .clicked()
                                    {
                                        action_later = true;
                                    }
                                });
                            }
                            _ => {}
                        }
                    });
                if let Some(slot) = glass_slot {
                    if ui.is_rect_visible(card.response.rect) {
                        ui.painter().set(slot, crate::ui_kit::glass_surface(ui, card.response.rect, radius));
                    }
                }
            });

        if palette.glass {
            let r = area_resp.response.rect;
            let p = ctx.pixels_per_point();
            crate::glass_scene::plate(r.left() * p, r.top() * p, r.width() * p, r.height() * p, radius * p);
        }

        if action_download {
            self.update_modal_downloading = true;
            self.updater.download(ctx.clone());
        } else if let Some(ver) = action_dismiss {
            self.shared.write_or_recover().cfg.dismissed_update_version = ver;
            self.mark_dirty();
            self.update_prompt_deferred = true;
            self.update_modal_downloading = false;
        } else if action_later {
            self.update_prompt_deferred = true;
            self.update_modal_downloading = false;
        }
    }
}

/// Selects only the user's active language section from bilingual GitHub release notes
/// (and hides horizontal rules, manual installation footers, and raw SHA-256 lines already
/// verified automatically by the built-in updater).
pub(in crate::ui) fn select_update_notes_for_lang(notes: &str, lang: UiLang) -> String {
    #[derive(Clone, Copy, PartialEq, Eq)]
    enum Section {
        Common,
        Ru,
        En,
        Footer,
    }

    let mut ru_lines: Vec<&str> = Vec::new();
    let mut en_lines: Vec<&str> = Vec::new();
    let mut common_lines: Vec<&str> = Vec::new();
    let mut current = Section::Common;
    let mut has_ru = false;
    let mut has_en = false;

    for raw in notes.lines() {
        let trimmed = raw.trim();
        if trimmed == "---" || trimmed == "***" || trimmed == "___" {
            continue;
        }
        let lower = trimmed.to_lowercase();
        if trimmed.starts_with('#') {
            let heading_l = lower.trim_start_matches('#').trim();
            // Match dedicated installation footer headings (e.g. `### 📦 Installation / Установка`),
            // without accidentally swallowing feature subsections like `### Установка обновлений`.
            let clean_heading = heading_l.trim_matches(|c: char| !c.is_alphanumeric());
            if matches!(
                clean_heading,
                "installation"
                    | "install"
                    | "установка"
                    | "installation / установка"
                    | "установка / installation"
            ) {
                current = Section::Footer;
                continue;
            }
            if heading_l.contains("что нового") || trimmed.contains("🇷🇺") {
                current = Section::Ru;
                has_ru = true;
                continue;
            }
            if heading_l.contains("what's new")
                || heading_l.contains("what\u{2019}s new")
                || heading_l.contains("whats new")
                || trimmed.contains("🇬🇧")
            {
                current = Section::En;
                has_en = true;
                continue;
            }
        }
        if lower.starts_with("sha-256") || lower.starts_with("**sha-256") {
            continue;
        }
        match current {
            Section::Ru => ru_lines.push(raw),
            Section::En => en_lines.push(raw),
            Section::Common => common_lines.push(raw),
            Section::Footer => {}
        }
    }

    let chosen = if lang.is_en() {
        if has_en && !en_lines.is_empty() {
            &en_lines
        } else if has_ru && !ru_lines.is_empty() {
            &ru_lines
        } else {
            &common_lines
        }
    } else if has_ru && !ru_lines.is_empty() {
        &ru_lines
    } else if has_en && !en_lines.is_empty() {
        &en_lines
    } else {
        &common_lines
    };
    chosen.join("\n").trim().chars().take(2400).collect()
}

fn render_update_notes(ui: &mut egui::Ui, notes: &str, palette: UiPalette) {
    ui.spacing_mut().item_spacing.y = 6.0;
    let max_w = ui.available_width().max(120.0);
    let mut first_block = true;
    for raw_line in notes.lines() {
        let line = raw_line.trim();
        if line.is_empty() {
            continue;
        }
        if let Some(heading) = line
            .strip_prefix("#### ")
            .or_else(|| line.strip_prefix("### "))
            .or_else(|| line.strip_prefix("## "))
            .or_else(|| line.strip_prefix("# "))
        {
            let clean = strip_inline_md(heading);
            if !clean.is_empty() {
                if !first_block {
                    ui.add_space(6.0);
                }
                ui.add(egui::Label::new(text_semibold(&clean, 13.0, palette.text)).wrap());
                first_block = false;
            }
        } else if let Some(item) = line
            .strip_prefix("- ")
            .or_else(|| line.strip_prefix("* "))
            .or_else(|| line.strip_prefix("• "))
        {
            let item = item.trim();
            if !item.is_empty() {
                ui.horizontal_top(|ui| {
                    ui.set_max_width(max_w);
                    ui.spacing_mut().item_spacing.x = 8.0;
                    ui.label(RichText::new("•").size(13.0).color(palette.accent));
                    let job = build_note_job(item, 12.6, palette);
                    ui.add(egui::Label::new(job).wrap());
                });
                first_block = false;
            }
        } else {
            let job = build_note_job(line, 12.6, palette);
            if !job.text.trim().is_empty() {
                ui.add(egui::Label::new(job).wrap());
                first_block = false;
            }
        }
    }
}

fn build_note_job(line: &str, size: f32, palette: UiPalette) -> egui::text::LayoutJob {
    use egui::text::{LayoutJob, TextFormat};
    let mut job = LayoutJob::default();
    let normal_fmt = TextFormat {
        font_id: egui::FontId::proportional(size),
        color: palette.secondary,
        line_height: Some(size * 1.42),
        ..Default::default()
    };
    let bold_fmt = TextFormat {
        font_id: crate::ui_kit::font_semibold(size),
        color: palette.text,
        line_height: Some(size * 1.42),
        ..Default::default()
    };
    let code_fmt = TextFormat {
        font_id: egui::FontId::monospace((size - 0.8).max(10.5)),
        color: palette.text,
        background: Color32::from_rgba_unmultiplied(255, 255, 255, 16),
        line_height: Some(size * 1.42),
        ..Default::default()
    };

    let mut rest = line;
    while !rest.is_empty() {
        let next_bold = rest.find("**");
        let next_code = rest.find('`');
        let next = match (next_bold, next_code) {
            (Some(b), Some(c)) => Some(if b <= c { (b, true) } else { (c, false) }),
            (Some(b), None) => Some((b, true)),
            (None, Some(c)) => Some((c, false)),
            (None, None) => None,
        };
        let Some((idx, is_bold)) = next else {
            job.append(rest, 0.0, normal_fmt.clone());
            break;
        };
        if idx > 0 {
            job.append(&rest[..idx], 0.0, normal_fmt.clone());
        }
        if is_bold {
            let after_open = &rest[idx + 2..];
            if let Some(end) = after_open.find("**") {
                let inner = &after_open[..end];
                if !inner.is_empty() {
                    job.append(inner, 0.0, bold_fmt.clone());
                }
                rest = &after_open[end + 2..];
            } else {
                job.append(after_open, 0.0, normal_fmt.clone());
                break;
            }
        } else {
            let after_open = &rest[idx + 1..];
            if let Some(end) = after_open.find('`') {
                let inner = &after_open[..end];
                if !inner.is_empty() {
                    job.append(&format!(" {inner} "), 0.0, code_fmt.clone());
                }
                rest = &after_open[end + 1..];
            } else {
                job.append(after_open, 0.0, normal_fmt.clone());
                break;
            }
        }
    }
    job
}

fn strip_inline_md(s: &str) -> String {
    s.replace("**", "").replace('`', "").trim().to_owned()
}
