use super::*;

pub(in crate::ui) fn record_viewport_geometry(ctx: &egui::Context) {
    // Read `i.pixels_per_point` directly from `InputState` — calling `ctx.pixels_per_point()`
    // inside `ctx.input(...)` re-enters `egui::Context`'s non-reentrant write lock and deadlocks
    // the UI thread on frame 0 before `eframe` ever shows the window!
    if let Some((inner, outer, maximized, dpi_scale)) = ctx.input(|i| {
        let vp = i.viewport();
        Some((
            vp.inner_rect?,
            vp.outer_rect?,
            vp.maximized == Some(true),
            i.pixels_per_point,
        ))
    }) {
        crate::glass_scene::record_normal_window_geometry(inner, outer, maximized, dpi_scale);
    }
}

impl eframe::App for DbdSuiteApp {
    fn clear_color(&self, _: &egui::Visuals) -> [f32; 4] {
        // Keep Graphite's WGL framebuffer opaque matching `BG_CANVAS` (#0D1015) so resize edges
        // never flash pure black, while preserving 0-alpha transparency for Liquid Glass Acrylic.
        // Fall back to `is_menu_glass_active()` on transient lock contention so Liquid Glass never
        // flashes opaque dark for 1 frame while the engine thread holds a write lock.
        let is_glass = self
            .shared
            .try_read()
            .map(|s| s.cfg.ui_theme.is_glass())
            .unwrap_or_else(|_| crate::glass_scene::is_menu_glass_active());
        if is_glass {
            [0.0; 4]
        } else {
            [13.0 / 255.0, 16.0 / 255.0, 21.0 / 255.0, 1.0]
        }
    }

    fn on_exit(&mut self, gl: Option<&eframe::glow::Context>) {
        crate::glass_scene::save_normal_window_geometry_if_dirty();
        crate::ui_lens_gl::shutdown(gl);
        self.bw_ctrl.lock_or_recover().shutdown();
        self.shared
            .write_or_recover()
            .swf
            .shutdown_graceful(Duration::from_millis(180));
        let (saver, cfg, needs_flush) = {
            let mut s = self.shared.write_or_recover();
            s.tutorial_open = false;
            let marked_tutorial = if self.tutorial.was_shown && !s.cfg.tutorial_prompt_seen {
                s.cfg.tutorial_prompt_seen = true;
                true
            } else {
                false
            };
            let pending = s.config_saver.has_pending_or_inflight();
            let (saver, cfg) = s.clone_saver_and_cfg();
            let needs_flush = marked_tutorial
                || self.dirty_cfg
                || pending
                || s.config_save_error.is_some()
                || s.config_saver.last_error().is_some();
            (saver, cfg, needs_flush)
        };
        if needs_flush {
            let _ = saver.flush_sync(cfg, true);
        } else {
            saver.wait_idle(true);
        }
    }

    fn update(&mut self, ctx: &egui::Context, frame: &mut eframe::Frame) {
        if let Some(startup) = self.update_startup.take() {
            startup.ready();
        }
        let bg_err_update = {
            let s = self.shared.read_or_recover();
            let bg_err = s.config_saver.last_error();
            (bg_err != s.config_save_error).then_some(bg_err)
        };
        if let Some(bg_err) = bg_err_update {
            self.shared.write_or_recover().config_save_error = bg_err;
        }
        if self.updater.poll(|op| {
            let is_rollback = op == crate::updater::OperationKind::Rollback;
            let (saver, mut cfg, next_dismissed, needs_flush) = {
                let s = self.shared.read_or_recover();
                let next_dismissed = is_rollback
                    .then(|| {
                        crate::updater::rollback_dismissed_version(
                            &s.cfg.dismissed_update_version,
                            crate::updater::VERSION,
                        )
                    })
                    .flatten();
                let pending = s.config_saver.has_pending_or_inflight();
                let (saver, cfg) = s.clone_saver_and_cfg();
                let needs_flush = next_dismissed.is_some()
                    || self.dirty_cfg
                    || pending
                    || s.config_save_error.is_some()
                    || s.config_saver.last_error().is_some();
                (saver, cfg, next_dismissed, needs_flush)
            };
            if let Some(ref ver) = next_dismissed {
                // Suppress the startup update modal for the version we rolled back from without clobbering newer dismissals.
                cfg.dismissed_update_version = ver.clone();
            }
            if needs_flush {
                if let Err(error) = saver.flush_sync(cfg, false) {
                    self.shared.write_or_recover().config_save_error = Some(error.clone());
                    return Err(if is_rollback {
                        format!("Откат отложен до сохранения настроек ({error}).")
                    } else {
                        format!("Обновление отложено до сохранения настроек ({error}).")
                    });
                }
                let mut s = self.shared.write_or_recover();
                if let Some(ver) = next_dismissed {
                    s.cfg.dismissed_update_version = ver;
                }
                s.config_save_error = None;
                self.dirty_cfg = false;
                self.save_err_retries = 0;
            } else {
                saver.wait_idle(false);
            }
            Ok(())
        }) {
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            return;
        }
        // Advance LRU frame clock, trim stale off-screen icon textures between frames (never mid-frame!),
        // and reset per-frame decode budget so large Bloodweb grids load progressively without hitches.
        ICON_FRAME_SEQ.fetch_add(1, Ordering::Relaxed);
        self.trim_icon_texture_cache();
        self.icon_decodes_this_frame = 0;
        // Event-driven repaint scheduling: 0 Hz when completely idle or hidden behind DBD/minimized;
        // smooth live ticks only while active timers, downloads, Auto Bloodweb, or debounced saves run!
        let bw_on = self.bw_ctrl.lock().map(|c| c.is_running()).unwrap_or(false);
        let dl_update = matches!(self.updater.status, crate::updater::Status::Downloading(..));
        let (fast_ui, dbd_fg_now, theme, lang, show_rec, has_save_err) = {
            let s = self.shared.read_or_recover();
            let live_1v1 = s.cfg.timer.enabled && s.timer.state == OneVOneState::Running && self.tab == Tab::Timer1v1;
            let live_pablo = s.cfg.chase_timer.enabled && s.chase_timer.running && self.tab == Tab::Pablo;
            let live_ds = s.cfg.ds.enabled && s.ds.any_active_for(s.cfg.ds_duration_sec) && self.tab == Tab::Ds;
            let live_swf = self.tab == Tab::Swf
                && (s.swf.any_in_chase() || s.swf.is_connecting_or_reconnecting());
            (
                live_1v1
                    || live_pablo
                    || live_ds
                    || live_swf
                    || s.bulk_dl.active
                    || dl_update
                    || bw_on,
                s.dbd_foreground,
                s.cfg.ui_theme,
                s.cfg.ui_lang,
                s.cfg.show_recommendations,
                s.config_save_error.is_some(),
            )
        };
        if configured_theme(ctx) != Some(theme) {
            configure_theme(ctx, theme);
            crate::glass_scene::caption(theme);
            if !theme.is_glass() {
                crate::ui_lens_gl::release_backdrop(frame.gl().map(|g| g.as_ref()));
            }
        }
        sync_frame_font_weights(ctx);
        if current_lang(ctx) != lang {
            set_lang(ctx, lang);
        }
        if show_recommendations(ctx) != show_rec {
            set_show_recommendations(ctx, show_rec);
        }
        let palette = theme_palette(theme);
        let ui_visible = UI_VISIBLE_FOR_REPAINT.load(Ordering::Relaxed);
        let minimized = ctx.input(|i| i.viewport().minimized == Some(true));

        if !has_save_err {
            self.save_err_retries = 0;
        }
        let can_retry_err = has_save_err && self.save_err_retries < 3;
        let retry_after = if can_retry_err {
            Duration::from_secs(3)
        } else {
            Duration::from_millis(450)
        };
        if (self.dirty_cfg || can_retry_err) && self.last_save.elapsed() > retry_after {
            let was_err_retry = !self.dirty_cfg && can_retry_err;
            {
                let mut s = self.shared.write_or_recover();
                s.save_config();
                self.dirty_cfg = false;
                if was_err_retry {
                    self.save_err_retries = self.save_err_retries.saturating_add(1);
                }
            }
            self.last_save = Instant::now();
        }
        let next_repaint_ms = if self.dirty_cfg {
            Some(460u64)
        } else if can_retry_err {
            Some(3000)
        } else if minimized || !ui_visible {
            None
        } else if fast_ui {
            Some(if dbd_fg_now { 600 } else { 120 })
        } else if self.confirm_profile_reset.is_some() {
            Some(500)
        } else {
            None
        };
        if let Some(delay_ms) = next_repaint_ms {
            ctx.request_repaint_after(Duration::from_millis(delay_ms));
        }
        let unfocused = ctx.input(|i| i.focused == false);
        if (minimized || unfocused) && self.editing_hotkey.is_some() {
            self.editing_hotkey = None;
            self.hotkey_just_opened = false;
            self.shared.write_or_recover().hotkey_editing = false;
        }
        if minimized {
            crate::glass_scene::save_normal_window_geometry_if_dirty();
            if self.dirty_cfg {
                self.shared.write_or_recover().save_config();
                self.dirty_cfg = false;
                self.last_save = Instant::now();
            }
            return;
        }
        record_viewport_geometry(ctx);

        // Unified Top Command Bar (Brand + 1-click Mode Profiles + Quick Utility Pills)
        let mut topbar_changed = false;
        let mut tutorial_anchors = TutorialAnchors::default();
        let topbar_resp = egui::TopBottomPanel::top("top_command_bar")
            .resizable(false)
            .exact_height(46.0)
            .show_separator_line(false)
            .frame(
                egui::Frame::new()
                    .fill(palette.sidebar)
                    .stroke(Stroke::NONE)
                    .inner_margin(egui::Margin::symmetric(14, 7)),
            )
            .show(ctx, |ui| {
                let full_w = ui.available_width();
                let compact = full_w < 980.0;
                ui.allocate_ui_with_layout(
                    Vec2::new(full_w, 32.0),
                    egui::Layout::left_to_right(egui::Align::Center),
                    |ui| {
                        // Left: Brand emblem + title + version badge
                        ui.spacing_mut().item_spacing.x = 7.0;
                        let (emblem_rect, _) = ui.allocate_exact_size(Vec2::splat(22.0), egui::Sense::hover());
                        if ui.is_rect_visible(emblem_rect) {
                            draw_brand_emblem(ui.painter(), emblem_rect.center(), 22.0, palette);
                        }
                        ui.label(text_semibold("DBD Overlay", 14.5, palette.text));
                        let version = crate::updater::VERSION.split('-').next().unwrap_or(crate::updater::VERSION);
                        egui::Frame::new()
                            .fill(palette.track)
                            .corner_radius(CornerRadius::same(R_MICRO))
                            .inner_margin(egui::Margin::symmetric(5, 1))
                            .show(ui, |ui| {
                                ui.label(RichText::new(format!("v{version}")).monospace().size(10.0).color(palette.muted))
                                    .on_hover_text(crate::updater::VERSION);
                            });

                        let center_gap = ((full_w - 860.0) * 0.25).clamp(12.0, 56.0);
                        ui.add_space(center_gap);

                        // Center: 1-click Mode Profile Switcher pill (Public Surv / Public Killer / 1v1)
                        let (active_prof, prof_hk, summaries) = {
                            let s = self.shared.read_or_recover();
                            let summaries = ModeProfileId::ALL.map(|id| {
                                let snap = if s.cfg.active_profile == Some(id) {
                                    ModeProfileSnapshot::from_config(&s.cfg)
                                } else {
                                    s.cfg.mode_profiles.get(&id).cloned()
                                        .unwrap_or_else(|| ModeProfileSnapshot::preset(id))
                                };
                                snap.summary(lang)
                            });
                            (s.cfg.active_profile, s.cfg.hotkey("profile_next").map(str::to_owned), summaries)
                        };
                        if self.confirm_profile_reset.is_some_and(|(_, at)| at.elapsed() >= Duration::from_secs(3)) {
                            self.confirm_profile_reset = None;
                        }
                        let mut switch_to: Option<ModeProfileId> = None;
                        let mut reset_id: Option<ModeProfileId> = None;
                        let profiles_frame = egui::Frame::new()
                            .fill(palette.track)
                            .stroke(Stroke::new(1.0_f32, palette.border))
                            .corner_radius(CornerRadius::same(R_CONTAINER))
                            .inner_margin(egui::Margin::same(2))
                            .show(ui, |ui| {
                                ui.spacing_mut().item_spacing.x = 2.0;
                                ui.spacing_mut().button_padding = Vec2::new(if compact { 8.0 } else { 10.0 }, 3.0);
                                ui.horizontal(|ui| {
                                    for (idx, id) in ModeProfileId::ALL.into_iter().enumerate() {
                                        let selected = active_prof == Some(id);
                                        let armed_reset = self.confirm_profile_reset.is_some_and(|(rid, _)| rid == id);
                                        let label_txt = if armed_reset {
                                            lang.t("Сбросить?", "Reset?")
                                        } else if compact {
                                            id.short_label(lang)
                                        } else {
                                            id.full_label(lang)
                                        };
                                        let label_rt = if armed_reset {
                                            text_medium(label_txt, 11.4, DANGER_TEXT)
                                        } else if selected {
                                            text_medium(label_txt, 11.4, palette.accent_on_container)
                                        } else {
                                            RichText::new(label_txt).size(11.4).color(palette.secondary)
                                        };
                                        let btn = egui::Button::new(label_rt)
                                            .fill(if armed_reset {
                                                crate::ui_kit::DANGER_BG
                                            } else if selected {
                                                palette.active
                                            } else {
                                                Color32::TRANSPARENT
                                            })
                                            .stroke(if armed_reset {
                                                Stroke::new(1.0_f32, crate::ui_kit::DANGER_BORDER)
                                            } else {
                                                Stroke::NONE
                                            })
                                            .corner_radius(CornerRadius::same(R_CONTROL))
                                            .min_size(Vec2::new(0.0, 22.0));
                                        let hk_line = prof_hk
                                            .as_deref()
                                            .map(|k| format!("\n{}: {k}", lang.t("Хоткей переключения", "Cycle hotkey")))
                                            .unwrap_or_default();
                                        let tip = format!(
                                            "{}\n{}{}\n{}",
                                            id.full_label(lang),
                                            summaries[idx],
                                            hk_line,
                                            if armed_reset {
                                                lang.t("ПКМ ещё раз — подтвердить сброс профиля", "Right-click again to confirm profile reset")
                                            } else {
                                                lang.t("ПКМ дважды — сбросить по умолчанию", "Right-click twice to reset to default")
                                            },
                                        );
                                        let resp = ui.add(btn)
                                            .on_hover_cursor(egui::CursorIcon::PointingHand)
                                            .on_hover_text(tip);
                                        if palette.glass {
                                            crate::glass_scene::control(ui, resp.rect, f32::from(R_CONTROL));
                                            if selected {
                                                ui.painter().add(crate::ui_kit::glass_surface(ui, resp.rect, f32::from(R_CONTROL)));
                                            }
                                        }
                                        if resp.clicked() {
                                            self.confirm_profile_reset = None;
                                            switch_to = Some(id);
                                        } else if resp.secondary_clicked() {
                                            if armed_reset {
                                                self.confirm_profile_reset = None;
                                                reset_id = Some(id);
                                            } else {
                                                self.confirm_profile_reset = Some((id, Instant::now()));
                                            }
                                        }
                                    }
                                });
                            });
                        tutorial_anchors.top_profiles = Some(profiles_frame.response.rect);
                        if let Some(id) = switch_to {
                            let reload = self.shared.write_or_recover().apply_mode_profile(id);
                            if reload {
                                reload_portrait_async(&self.shared, self.root.clone());
                            }
                            topbar_changed = true;
                            ctx.request_repaint();
                        } else if let Some(id) = reset_id {
                            self.shared.write_or_recover().reset_mode_profile(id);
                            topbar_changed = true;
                            ctx.request_repaint();
                        }

                        // Right: Quick utility pills (RU/EN, OBS, DBD Only, Move Overlays, Layout HUD)
                        // Snapshot under a short shared read lock; only take a write lock if a pill is clicked.
                        let (cur_lang_en, cur_excl, cur_dbd_only, cur_edit, cur_studio, edit_hk) = {
                            let s = self.shared.read_or_recover();
                            (
                                s.cfg.ui_lang.is_en(),
                                s.cfg.exclude_from_capture,
                                s.cfg.only_when_dbd_active,
                                s.cfg.edit_mode,
                                s.layout_studio_mode,
                                s.cfg.hotkey("edit").map(str::to_owned),
                            )
                        };
                        let mut toggle_lang = false;
                        let mut toggle_obs = false;
                        let mut toggle_dbd_only = false;
                        let mut toggle_edit = false;
                        let mut toggle_studio = false;
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            ui.spacing_mut().item_spacing.x = 6.0;

                            // 1. Language toggle pill (RU / EN)
                            let lang_code = if cur_lang_en { "EN" } else { "RU" };
                            let lang_resp = topbar_pill_button(ui, lang_code, SidebarBtnTone::Neutral, 26.0, true)
                                .on_hover_text(lang.t(
                                    "Переключить язык интерфейса (RU / EN)",
                                    "Switch interface language (RU / EN)",
                                ));
                            if lang_resp.clicked() {
                                toggle_lang = true;
                            }

                            // 2. Hide from OBS toggle pill
                            let obs_tone = if cur_excl {
                                SidebarBtnTone::ActiveOk
                            } else {
                                SidebarBtnTone::Neutral
                            };
                            let obs_resp = topbar_pill_button(ui, "OBS", obs_tone, 26.0, false)
                                .on_hover_text(if cur_excl {
                                    lang.t("Скрытие от OBS / Discord: ВКЛ (нажмите, чтобы показать)", "Hide from OBS / Discord: ON (click to disable)")
                                } else {
                                    lang.t("Скрыть оверлеи от OBS / Discord (сейчас видны)", "Hide overlays from OBS / Discord (currently visible)")
                                });
                            if obs_resp.clicked() {
                                toggle_obs = true;
                            }

                            // 3. Only when DBD is active toggle pill
                            let dbd_only_lbl = if compact {
                                "DBD"
                            } else {
                                lang.t("Только DBD", "DBD Only")
                            };
                            let dbd_only_tone = if cur_dbd_only {
                                SidebarBtnTone::ActiveAccent
                            } else {
                                SidebarBtnTone::Neutral
                            };
                            let dbd_resp = topbar_pill_button(ui, dbd_only_lbl, dbd_only_tone, 26.0, false)
                                .on_hover_text(if cur_dbd_only {
                                    if show_rec {
                                        lang.t("Показывать оверлеи только в DBD: ВКЛ (рекомендуется для игры)", "Show overlays only while DBD is focused: ON (recommended for gameplay)")
                                    } else {
                                        lang.t("Показывать оверлеи только в DBD: ВКЛ", "Show overlays only while DBD is focused: ON")
                                    }
                                } else if show_rec {
                                    lang.t("Показывать оверлеи только в DBD: ВЫКЛ · рекомендуем включить, чтобы оверлеи скрывались вне игры автоматически", "Show overlays only while DBD is focused: OFF · recommended ON to auto-hide overlays outside DBD")
                                } else {
                                    lang.t("Показывать оверлеи только в DBD: ВЫКЛ (нажмите, чтобы скрывать оверлеи вне игры)", "Show overlays only while DBD is focused: OFF (click to hide overlays outside DBD)")
                                });
                            if dbd_resp.clicked() {
                                toggle_dbd_only = true;
                            }

                            // 4. Move active overlays toggle pill
                            let edit_lbl = if compact {
                                lang.t("Позиции", "Move")
                            } else {
                                lang.t("Позиции", "Move HUD")
                            };
                            let edit_tone = if cur_edit {
                                SidebarBtnTone::ActiveWarn
                            } else {
                                SidebarBtnTone::Neutral
                            };
                            let edit_tip = format!(
                                "{}{}",
                                lang.t(
                                    "Разблокировать активные оверлеи поверх игры — перетаскивание с автовыравниванием (Alt — без привязки)",
                                    "Unlock active overlays over DBD — drag with smart alignment guides (hold Alt to disable snap)",
                                ),
                                edit_hk
                                    .as_deref()
                                    .map(|k| format!(" ({k})"))
                                    .unwrap_or_default(),
                            );
                            let edit_resp = topbar_pill_button(ui, edit_lbl, edit_tone, 26.0, false)
                                .on_hover_text(edit_tip);
                            if edit_resp.clicked() {
                                toggle_edit = true;
                            }

                            // 5. Visual HUD Editor (Редактор HUD) toggle pill
                            let studio_lbl = if compact {
                                lang.t("Редактор", "Editor")
                            } else {
                                lang.t("Редактор HUD", "HUD Editor")
                            };
                            let studio_tone = if cur_studio {
                                SidebarBtnTone::ActiveOk
                            } else {
                                SidebarBtnTone::Neutral
                            };
                            let studio_resp = topbar_pill_button(ui, studio_lbl, studio_tone, 26.0, false)
                                .on_hover_text(lang.t(
                                    "Показать все оверлеи сразу — ЛКМ двигает с автовыравниванием (Alt — без привязки), ПКМ включает/выключает",
                                    "Preview all overlays at once — LMB drags with smart guides (hold Alt for free move), RMB toggles ON/OFF",
                                ));
                            if studio_resp.clicked() {
                                toggle_studio = true;
                            }

                            tutorial_anchors.top_utilities = Some(
                                lang_resp
                                    .rect
                                    .union(obs_resp.rect)
                                    .union(dbd_resp.rect)
                                    .union(edit_resp.rect)
                                    .union(studio_resp.rect),
                            );
                        });
                        if toggle_lang || toggle_obs || toggle_dbd_only || toggle_edit || toggle_studio {
                            let mut s = self.shared.write_or_recover();
                            if toggle_lang {
                                s.cfg.ui_lang = if s.cfg.ui_lang.is_en() { UiLang::Ru } else { UiLang::En };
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
                                topbar_changed = true;
                                ctx.request_repaint();
                            }
                            if toggle_obs {
                                s.cfg.exclude_from_capture = !s.cfg.exclude_from_capture;
                                s.overlay_error = None;
                                topbar_changed = true;
                            }
                            if toggle_dbd_only {
                                s.cfg.only_when_dbd_active = !s.cfg.only_when_dbd_active;
                                topbar_changed = true;
                            }
                            if toggle_edit {
                                s.cfg.edit_mode = !s.cfg.edit_mode;
                                if s.cfg.edit_mode {
                                    s.layout_studio_mode = false;
                                }
                                topbar_changed = true;
                            }
                            if toggle_studio {
                                s.layout_studio_mode = !s.layout_studio_mode;
                                if s.layout_studio_mode {
                                    s.cfg.edit_mode = false;
                                }
                                s.overlays_dirty = true;
                            }
                        }
                    },
                );
            });
        {
            let tr = topbar_resp.response.rect;
            ctx.layer_painter(topbar_resp.response.layer_id).line_segment(
                [egui::Pos2::new(tr.left(), tr.bottom() - 0.5), egui::Pos2::new(tr.right(), tr.bottom() - 0.5)],
                Stroke::new(1.0_f32, palette.divider),
            );
        }

        // Contextual HUD Editor / Positions bar (shown while either drag mode is active)
        let (layout_studio_active, edit_mode_active) = {
            let s = self.shared.read_or_recover();
            (s.layout_studio_mode, s.cfg.edit_mode)
        };
        if layout_studio_active {
            egui::TopBottomPanel::top("layout_studio_banner")
                .resizable(false)
                .exact_height(34.0)
                .show_separator_line(false)
                .frame(
                    egui::Frame::new()
                        .fill(SUCCESS_BG)
                        .stroke(Stroke::new(1.0_f32, SUCCESS_BORDER))
                        .inner_margin(egui::Margin::symmetric(14, 5)),
                )
                .show(ctx, |ui| {
                    ui.horizontal_centered(|ui| {
                        status_dot(ui, STATUS_OK);
                        ui.label(text_medium(
                            lang.t(
                                "Редактор HUD · ЛКМ — двигать с выравниванием · Alt — без привязки · ПКМ — вкл/выкл",
                                "HUD Editor · LMB drags with smart guides · Hold Alt to disable snap · RMB toggles ON/OFF",
                            ),
                            12.0,
                            SUCCESS_TEXT,
                        ));
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            ui.spacing_mut().item_spacing.x = 6.0;
                            if topbar_pill_button(ui, lang.t("Готово", "Done"), SidebarBtnTone::ActiveOk, 22.0, false).clicked() {
                                let mut s = self.shared.write_or_recover();
                                s.layout_studio_mode = false;
                                s.overlays_dirty = true;
                            }
                            if topbar_pill_button(ui, lang.t("По умолчанию", "Reset Positions"), SidebarBtnTone::Neutral, 22.0, false).clicked() {
                                let mut s = self.shared.write_or_recover();
                                s.cfg.reset_overlay_positions();
                                s.overlays_dirty = true;
                                topbar_changed = true;
                            }
                        });
                    });
                });
        } else if edit_mode_active {
            egui::TopBottomPanel::top("edit_mode_banner")
                .resizable(false)
                .exact_height(34.0)
                .show_separator_line(false)
                .frame(
                    egui::Frame::new()
                        .fill(Color32::from_rgb(38, 30, 16))
                        .stroke(Stroke::new(1.0_f32, Color32::from_rgb(112, 82, 28)))
                        .inner_margin(egui::Margin::symmetric(14, 5)),
                )
                .show(ctx, |ui| {
                    ui.horizontal_centered(|ui| {
                        status_dot(ui, STATUS_WARN);
                        ui.label(text_medium(
                            lang.t(
                                "Позиции · перетаскивайте активные оверлеи с автовыравниванием · Alt — свободный сдвиг",
                                "Move HUD · drag active overlays with smart guides · Hold Alt to disable snap",
                            ),
                            12.0,
                            STATUS_WARN,
                        ));
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            ui.spacing_mut().item_spacing.x = 6.0;
                            if topbar_pill_button(ui, lang.t("Готово", "Done"), SidebarBtnTone::ActiveWarn, 22.0, false).clicked() {
                                let mut s = self.shared.write_or_recover();
                                s.cfg.edit_mode = false;
                                s.overlays_dirty = true;
                                topbar_changed = true;
                            }
                        });
                    });
                });
        }
        if topbar_changed {
            self.mark_dirty();
        }

        // Clean Breathable Left Navigation Rail (grouped module tabs + compact bottom DBD status card)
        egui::SidePanel::left("sidebar")
            .resizable(false)
            .exact_width(214.0)
            .show_separator_line(false)
            .frame(
                egui::Frame::new()
                    .fill(palette.sidebar)
                    .stroke(Stroke::NONE)
                    .inner_margin(egui::Margin::symmetric(12, 12)),
            )
            .show(ctx, |ui| {
                // Pinned bottom compact live DBD telemetry card (replaces old crammed sidebar footer!)
                egui::TopBottomPanel::bottom("sidebar_status_footer")
                    .frame(egui::Frame::NONE)
                    .show_separator_line(false)
                    .show_inside(ui, |ui| {
                        let (dbd_on, dbd_fg, dxgi, overlay_err, save_err) = {
                            let s = self.shared.read_or_recover();
                            (
                                s.dbd_running,
                                s.dbd_foreground,
                                s.using_dxgi,
                                s.overlay_error.clone(),
                                s.config_save_error.clone(),
                            )
                        };
                        ui.add_space(6.0);
                        let mut glass_slot = None;
                        let card = egui::Frame::new()
                            .fill(palette.card)
                            .stroke(Stroke::new(1.0_f32, palette.border))
                            .corner_radius(CornerRadius::same(R_CONTAINER))
                            .inner_margin(egui::Margin::symmetric(10, 8))
                            .show(ui, |ui| {
                                if palette.glass {
                                    glass_slot = Some(ui.painter().add(egui::Shape::Noop));
                                }
                                ui.set_min_width(ui.available_width());
                                ui.horizontal(|ui| {
                                    let dot_col = if dbd_fg {
                                        STATUS_OK
                                    } else if dbd_on {
                                        STATUS_WARN
                                    } else {
                                        STATUS_IDLE
                                    };
                                    status_dot(ui, dot_col);
                                    let lbl = if dbd_fg {
                                        lang.t("DBD в фокусе", "DBD Focused")
                                    } else if dbd_on {
                                        lang.t("DBD запущен", "DBD Running")
                                    } else {
                                        lang.t("Ожидание DBD", "Waiting DBD")
                                    };
                                    let backend = if dxgi { "DXGI" } else { "GDI" };
                                    ui.label(text_medium(lbl, 12.0, palette.text));
                                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                        ui.label(RichText::new(backend).monospace().size(10.0).color(if dxgi { STATUS_OK } else { palette.muted }));
                                    });
                                });
                                if let Some(error) = overlay_err {
                                    ui.add_space(4.0);
                                    let msg = crate::i18n::localize_status(&error, lang);
                                    ui.label(RichText::new(msg).size(10.5).color(STATUS_WARN));
                                }
                                if let Some(error) = save_err {
                                    ui.add_space(4.0);
                                    let prefix = lang.t("Настройки не сохранены", "Settings not saved");
                                    ui.label(RichText::new(format!("{prefix}: {error}")).size(10.5).color(STATUS_WARN));
                                }
                            });
                        if let Some(slot) = glass_slot {
                            if ui.is_rect_visible(card.response.rect) {
                                ui.painter().set(slot, crate::ui_kit::glass_surface(ui, card.response.rect, f32::from(R_CONTAINER)));
                            }
                        }
                        tutorial_anchors.sidebar_status = Some(card.response.rect);
                    });

                // Live status dots per module so users immediately see which overlays/tools are ON
                let bw_running = self.bw_ctrl.lock().is_ok_and(|c| c.is_running());
                let (active_profile, timer_on, map_on, ds_on, tp_on, swf_on, streak_on, pablo_on) = {
                    let s = self.shared.read_or_recover();
                    (
                        s.cfg.active_profile,
                        s.cfg.timer.enabled,
                        s.cfg.map.enabled,
                        s.cfg.ds.enabled,
                        s.cfg.tp_enabled,
                        s.swf.is_connected(),
                        s.cfg.streak.enabled || s.cfg.crosshair.enabled,
                        s.cfg.chase_timer.enabled || s.cfg.pablo_hex_tracker,
                    )
                };

                // Clean grouped icon + label navigation (works identically in Google UI & Liquid Glass!)
                let rec_label = lang.t("Рекомендуется", "Recommended");
                let nav_scroll = egui::ScrollArea::vertical()
                    .id_salt("sidebar_nav_scroll")
                    .auto_shrink([false; 2])
                    .scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::VisibleWhenNeeded)
                    .show(ui, |ui| {
                        ui.spacing_mut().item_spacing.y = 2.0;
                        let nav_items: Vec<SidebarNavItem<'_, Tab>> = NAV_TABS
                            .iter()
                            .map(|&(section, tab, label_ru, label_en, icon)| {
                                let live = match tab {
                                    Tab::Bloodweb => bw_running,
                                    Tab::Timer1v1 => timer_on,
                                    Tab::Map => map_on,
                                    Tab::Ds => ds_on,
                                    Tab::TeammatePerks => tp_on,
                                    Tab::Swf => swf_on,
                                    Tab::StreakCrosshair => streak_on,
                                    Tab::Pablo => pablo_on,
                                    Tab::Settings => false,
                                };
                                SidebarNavItem {
                                    section_header: section.map(|(ru, en)| lang.t(ru, en)),
                                    id: tab,
                                    live_dot: live,
                                    label: lang.t(label_ru, label_en),
                                    recommended_label: show_rec
                                        .then_some(active_profile)
                                        .flatten()
                                        .filter(|&profile| tab.is_recommended_for_profile(profile))
                                        .map(|_| rec_label),
                                    icon,
                                }
                            })
                            .collect();
                        let nav_resp = ui.vertical(|ui| {
                            ui.spacing_mut().item_spacing.y = 2.0;
                            if let Some(next_tab) = sidebar_nav_grouped(ui, self.tab, &nav_items) {
                                self.select_tab(ctx, next_tab, palette.glass);
                            }
                        });
                        nav_resp.response.rect
                    });
                let clipped_nav = nav_scroll.inner.intersect(nav_scroll.inner_rect);
                if clipped_nav.is_positive() {
                    tutorial_anchors.sidebar_nav = Some(clipped_nav);
                }
            });

        // Main Content Canvas
        let central_resp = egui::CentralPanel::default()
            .frame(
                egui::Frame::new()
                    .fill(palette.canvas)
                    .inner_margin(egui::Margin::symmetric(20, 16)),
            )
            .show(ctx, |ui| {
                if palette.glass {
                    if let Some(started) = ctx.data(|data| data.get_temp::<Instant>(egui::Id::new("glass-page-transition"))) {
                        let fade = (started.elapsed().as_secs_f32() / 0.18).min(1.0);
                        if fade < 1.0 {
                            ui.multiply_opacity(0.82 + fade * 0.18);
                            ctx.request_repaint();
                        }
                    }
                }
                if self.tab == Tab::Bloodweb {
                    // Bloodweb uses its own full-height 2-pane ScrollAreas (no nested scroll lockup!)
                    self.ui_bloodweb(ctx, ui);
                } else {
                    egui::ScrollArea::vertical()
                        .id_salt(self.tab as u8)
                        .auto_shrink([false; 2])
                        .scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::VisibleWhenNeeded)
                        .show(ui, |ui| match self.tab {
                            Tab::Bloodweb => {}
                            Tab::Timer1v1 => self.ui_timer(ui),
                            Tab::Map => self.ui_map(ctx, ui),
                            Tab::Ds => self.ui_ds(ui),
                            Tab::TeammatePerks => self.ui_teammate_perks(ui),
                            Tab::Swf => self.ui_swf(ctx, ui),
                            Tab::StreakCrosshair => self.ui_streak_crosshair(ui),
                            Tab::Pablo => self.ui_pablo(ui),
                            Tab::Settings => self.ui_settings(ui),
                        });
                }
            });
        tutorial_anchors.central_canvas = Some(central_resp.response.rect);
        if !self.ui_tutorial_overlay(ctx, palette, lang, &tutorial_anchors) {
            self.ui_update_prompt_modal(ctx, palette, lang);
        }
        // Re-check post-interaction state (clicks on switches, sliders, or profile reset buttons
        // set `dirty_cfg` / `confirm_profile_reset` during this frame AFTER the top-of-frame check).
        if self.dirty_cfg {
            ctx.request_repaint_after(Duration::from_millis(460));
        } else if self.confirm_profile_reset.is_some() {
            ctx.request_repaint_after(Duration::from_millis(500));
        }
    }
}

impl DbdSuiteApp {
    pub(in crate::ui) fn select_tab(&mut self, ctx: &egui::Context, tab: Tab, glass: bool) {
        if self.tab == tab {
            return;
        }
        if self.editing_hotkey.take().is_some() {
            self.hotkey_just_opened = false;
            self.shared.write_or_recover().hotkey_editing = false;
        }
        self.tab = tab;
        if tab == Tab::Bloodweb {
            let (role, ch) = {
                let s = self.shared.read_or_recover();
                (s.cfg.bw_role.clone(), s.cfg.bw_character.clone())
            };
            self.bw_catalog.prewarm_features(role, ch);
        }
        if glass {
            ctx.data_mut(|data| {
                data.insert_temp(egui::Id::new("glass-page-transition"), Instant::now());
                data.remove::<&'static str>(egui::Id::new("glass-section-selected"));
                data.remove::<&'static str>(egui::Id::new("glass-section-request"));
            });
        }
    }
}
