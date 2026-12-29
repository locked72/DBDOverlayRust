use super::*;

pub(in crate::ui) const OT_HELP_MODAL_ID: &str = "ot_overlay_not_showing_modal";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(in crate::ui) enum OtOverlayFamily {
    Core,
    TimersWheels,
    Competitive,
    Automation,
}

impl OtOverlayFamily {
    pub(in crate::ui) const fn id_key(self) -> &'static str {
        match self {
            Self::Core => "ot_family_expanded_core",
            Self::TimersWheels => "ot_family_expanded_timers_wheels",
            Self::Competitive => "ot_family_expanded_competitive",
            Self::Automation => "ot_family_expanded_automation",
        }
    }

    pub(in crate::ui) fn title(self, lang: UiLang) -> &'static str {
        match self {
            Self::Core => lang.t("ОСНОВНЫЕ", "CORE OVERLAYS"),
            Self::TimersWheels => lang.t("ТАЙМЕРЫ И КОЛЁСА", "TIMERS & WHEELS"),
            Self::Competitive => lang.t("ТУРНИРЫ И СТРИМ", "COMPETITIVE"),
            Self::Automation => lang.t("АВТО-МОДУЛИ", "IN-GAME AUTO"),
        }
    }

    pub(in crate::ui) fn for_tab(tab: Tab) -> Option<Self> {
        match tab {
            Tab::Timer1v1 | Tab::StreakCrosshair | Tab::Map => Some(Self::Core),
            Tab::EventTimers | Tab::SpinWheels => Some(Self::TimersWheels),
            Tab::WinLoss
            | Tab::Scoreboard
            | Tab::Scrims
            | Tab::Tournament
            | Tab::Broadcast
            | Tab::EventCountdown
            | Tab::Ladder => Some(Self::Competitive),
            Tab::Ds | Tab::TeammatePerks | Tab::Pablo | Tab::Bloodweb | Tab::Swf => {
                Some(Self::Automation)
            }
            Tab::Settings => None,
        }
    }
}

pub(in crate::ui) fn is_ot_family_expanded(ctx: &egui::Context, family: OtOverlayFamily) -> bool {
    ctx.data(|d| {
        d.get_temp::<bool>(egui::Id::new(family.id_key()))
            .unwrap_or(family != OtOverlayFamily::Competitive)
    })
}

pub(in crate::ui) fn set_ot_family_expanded(
    ctx: &egui::Context,
    family: OtOverlayFamily,
    expanded: bool,
) {
    ctx.data_mut(|d| d.insert_temp(egui::Id::new(family.id_key()), expanded));
}

pub(in crate::ui) fn is_ot_help_modal_open(ctx: &egui::Context) -> bool {
    ctx.data(|d| d.get_temp::<bool>(egui::Id::new(OT_HELP_MODAL_ID)).unwrap_or(false))
}

pub(in crate::ui) fn set_ot_help_modal_open(ctx: &egui::Context, open: bool) {
    ctx.data_mut(|d| d.insert_temp(egui::Id::new(OT_HELP_MODAL_ID), open));
}

impl DbdSuiteApp {
    /// Authentic OverlayTools v2.0 top command bar (`#121212` + `1px` `#252525` bottom hairline):
    /// Left mode-profile pill · Centered `#FB7AB8 → #C076F9 → #5FADFF` gradient wordmark · Right compact tools.
    pub(in crate::ui) fn draw_overlay_tools_topbar(
        &mut self,
        ctx: &egui::Context,
        palette: UiPalette,
        lang: UiLang,
        tutorial_anchors: &mut TutorialAnchors,
        search_box_rect: &mut Option<egui::Rect>,
        reset_btn_rect: &mut Option<egui::Rect>,
        topbar_changed: &mut bool,
    ) -> egui::Response {
        let topbar_resp = egui::TopBottomPanel::top("top_command_bar")
            .resizable(false)
            .exact_height(52.0)
            .show_separator_line(false)
            .frame(
                egui::Frame::new()
                    .fill(OT_HEADER_BG)
                    .stroke(Stroke::NONE)
                    .inner_margin(egui::Margin::symmetric(14, 8)),
            )
            .show(ctx, |ui| {
                let full_rect = ui.max_rect();
                let full_w = ui.available_width();
                let compact = full_w < 1080.0;

                let mut left_end_x = full_rect.left();
                let mut right_start_x = full_rect.right();

                ui.allocate_ui_with_layout(
                    Vec2::new(full_w, 36.0),
                    egui::Layout::left_to_right(egui::Align::Center),
                    |ui| {
                        // Left: compact mode profile pill (exact spot of v2 top-left pill!)
                        let (active_prof, prof_hk, summaries) = {
                            let s = self.shared.read_or_recover();
                            let summaries = ModeProfileId::ALL.map(|id| {
                                let snap = if s.cfg.active_profile == Some(id) {
                                    ModeProfileSnapshot::from_config(&s.cfg)
                                } else {
                                    s.cfg
                                        .mode_profiles
                                        .get(&id)
                                        .cloned()
                                        .unwrap_or_else(|| ModeProfileSnapshot::preset(id))
                                };
                                snap.summary(lang)
                            });
                            (
                                s.cfg.active_profile,
                                s.cfg.hotkey("profile_next").map(str::to_owned),
                                summaries,
                            )
                        };
                        if self
                            .confirm_profile_reset
                            .is_some_and(|(_, at)| at.elapsed() >= Duration::from_secs(3))
                        {
                            self.confirm_profile_reset = None;
                        }
                        let mut switch_to: Option<ModeProfileId> = None;
                        let mut reset_id: Option<ModeProfileId> = None;
                        let prof_frame = egui::Frame::new()
                            .fill(OT_RECESSED_INPUT)
                            .stroke(Stroke::new(1.0_f32, palette.border))
                            .corner_radius(CornerRadius::same(R_CONTAINER))
                            .inner_margin(egui::Margin::same(2))
                            .show(ui, |ui| {
                                ui.spacing_mut().item_spacing.x = 2.0;
                                ui.spacing_mut().button_padding = Vec2::new(if compact { 6.5 } else { 9.0 }, 3.0);
                                ui.horizontal(|ui| {
                                    for (idx, id) in ModeProfileId::ALL.into_iter().enumerate() {
                                        let selected = active_prof == Some(id);
                                        let armed_reset = self
                                            .confirm_profile_reset
                                            .is_some_and(|(rid, _)| rid == id);
                                        let label_txt = if armed_reset {
                                            lang.t("Сброс?", "Reset?")
                                        } else if compact {
                                            id.short_label(lang)
                                        } else {
                                            id.full_label(lang)
                                        };
                                        let label_rt = if armed_reset {
                                            text_medium(label_txt, 11.0, palette.danger_text)
                                        } else if selected {
                                            text_medium(label_txt, 11.0, Color32::WHITE)
                                        } else {
                                            RichText::new(label_txt).size(11.0).color(palette.secondary)
                                        };
                                        let btn = egui::Button::new(label_rt)
                                            .fill(if armed_reset {
                                                palette.danger_bg
                                            } else if selected {
                                                palette.active
                                            } else {
                                                Color32::TRANSPARENT
                                            })
                                            .stroke(if armed_reset {
                                                Stroke::new(1.0_f32, palette.danger_border)
                                            } else {
                                                Stroke::NONE
                                            })
                                            .corner_radius(CornerRadius::same(R_CONTROL))
                                            .min_size(Vec2::new(0.0, 22.0));
                                        let hk_line = prof_hk
                                            .as_deref()
                                            .map(|k| format!("\n{}: {k}", lang.t("Хоткей", "Hotkey")))
                                            .unwrap_or_default();
                                        let tip = format!("{}\n{}{}", id.full_label(lang), summaries[idx], hk_line);
                                        let resp = ui
                                            .add(btn)
                                            .on_hover_cursor(egui::CursorIcon::PointingHand)
                                            .on_hover_text(tip);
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
                        left_end_x = prof_frame.response.rect.right();
                        tutorial_anchors.top_profiles = Some(prof_frame.response.rect);
                        if let Some(id) = switch_to {
                            self.topbar_tools.close_popovers();
                            surrender_topbar_search_focus(ctx);
                            self.apply_profile_action(ctx, id);
                        } else if let Some(id) = reset_id {
                            self.topbar_tools.close_popovers();
                            self.topbar_tools.clear_undo_for(Some(id));
                            surrender_topbar_search_focus(ctx);
                            self.shared.write_or_recover().reset_mode_profile(id);
                            *topbar_changed = true;
                            ctx.request_repaint();
                        }

                        // Right: compact Search, Reset Positions, HUD Editor, OBS, RU/EN
                        let (
                            cur_lang_en,
                            cur_excl,
                            cur_dbd_only,
                            cur_studio,
                            custom_pos_count,
                            active_profile,
                        ) = {
                            let s = self.shared.read_or_recover();
                            (
                                s.cfg.ui_lang.is_en(),
                                s.cfg.exclude_from_capture,
                                s.cfg.only_when_dbd_active,
                                s.layout_studio_mode,
                                s.cfg.custom_overlay_position_count(),
                                s.cfg.active_profile,
                            )
                        };
                        let mut toggle_lang = false;
                        let mut toggle_obs = false;
                        let mut toggle_dbd_only = false;
                        let mut toggle_reset_menu = false;
                        let mut toggle_studio = false;

                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            ui.spacing_mut().item_spacing.x = 5.0;

                            let lang_code = if cur_lang_en { "EN" } else { "RU" };
                            let lang_resp = topbar_pill_button(ui, lang_code, SidebarBtnTone::Neutral, 26.0, true)
                                .on_hover_text(lang.t("Переключить язык (RU / EN)", "Switch language (RU / EN)"));
                            if lang_resp.clicked() {
                                toggle_lang = true;
                            }

                            let obs_tone = if cur_excl {
                                SidebarBtnTone::ActiveOk
                            } else {
                                SidebarBtnTone::Neutral
                            };
                            let obs_resp = topbar_pill_button(ui, "OBS", obs_tone, 26.0, false)
                                .on_hover_text(if cur_excl {
                                    lang.t("Скрытие от OBS: ВКЛ", "Hide from OBS: ON")
                                } else {
                                    lang.t("Скрыть от OBS (сейчас видны)", "Hide from OBS (currently visible)")
                                });
                            if obs_resp.clicked() {
                                toggle_obs = true;
                            }

                            let dbd_tone = if cur_dbd_only {
                                SidebarBtnTone::ActiveOk
                            } else {
                                SidebarBtnTone::Neutral
                            };
                            let dbd_resp = topbar_pill_button(ui, "DBD", dbd_tone, 26.0, false)
                                .on_hover_text(lang.t("Только при фокусе DBD", "Show only when DBD is focused"));
                            if dbd_resp.clicked() {
                                toggle_dbd_only = true;
                            }

                            let has_undo_pos = self.topbar_tools.has_undo_for(active_profile);
                            let reset_tip = if custom_pos_count == 0 && has_undo_pos {
                                lang.t(
                                    "Позиции по умолчанию · можно вернуть предыдущую раскладку",
                                    "Positions at default · previous layout available to restore",
                                )
                            } else {
                                lang.t("Сброс позиций оверлеев", "Reset overlay positions")
                            };
                            let reset_resp = topbar_reset_button(
                                ui,
                                None,
                                self.topbar_tools.reset_pos_open,
                                custom_pos_count > 0 || has_undo_pos,
                                26.0,
                            )
                            .on_hover_text(reset_tip);
                            *reset_btn_rect = Some(reset_resp.rect);
                            if reset_resp.clicked() {
                                toggle_reset_menu = true;
                            }

                            let studio_lbl = if compact {
                                "HUD"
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
                                    "Редактор HUD — двигать все оверлеи",
                                    "HUD Editor — drag all overlays",
                                ));
                            if studio_resp.clicked() {
                                toggle_studio = true;
                            }

                            let search_w = if full_w >= 1120.0 {
                                156.0
                            } else if full_w >= 960.0 {
                                118.0
                            } else {
                                84.0
                            };
                            let box_rect = self.draw_topbar_feature_search_box(ui, palette, lang, search_w);
                            *search_box_rect = Some(box_rect);
                            right_start_x = box_rect.left();

                            tutorial_anchors.top_utilities = Some(
                                lang_resp
                                    .rect
                                    .union(obs_resp.rect)
                                    .union(dbd_resp.rect)
                                    .union(reset_resp.rect)
                                    .union(studio_resp.rect),
                            );
                        });

                        if toggle_reset_menu {
                            surrender_topbar_search_focus(ctx);
                            if self.topbar_tools.reset_pos_open {
                                self.topbar_tools.reset_pos_open = false;
                                self.topbar_tools.pending_reset_confirm = None;
                            } else {
                                self.topbar_tools.open_reset_positions();
                            }
                            ctx.request_repaint();
                        }
                        if toggle_lang || toggle_obs || toggle_dbd_only || toggle_studio {
                            self.topbar_tools.close_popovers();
                            surrender_topbar_search_focus(ctx);
                            if toggle_lang {
                                self.toggle_ui_lang(ctx);
                            }
                            if toggle_obs {
                                self.toggle_obs_hide(ctx);
                            }
                            if toggle_dbd_only {
                                self.toggle_dbd_only(ctx);
                            }
                            if toggle_studio {
                                self.toggle_hud_editor(ctx);
                            }
                        }
                    },
                );

                // Center: Authentic horizontal gradient brand wordmark (`DBD OVERLAY SUITE`)
                // positioned strictly inside the clear center gap between left profile pill & right tools.
                let gap_l = left_end_x + 12.0;
                let gap_r = right_start_x - 12.0;
                let gap_w = (gap_r - gap_l).max(0.0);
                let brand_title = if gap_w >= 196.0 {
                    "DBD OVERLAY SUITE"
                } else {
                    "DBD OVERLAY"
                };
                let title_font = font_semibold(if gap_w >= 196.0 { 17.0 } else { 15.0 });
                let title_sz = ui
                    .painter()
                    .layout_no_wrap(brand_title.to_owned(), title_font.clone(), Color32::WHITE)
                    .size();
                if gap_w >= title_sz.x + 4.0 {
                    let ideal_cx = full_rect.center().x;
                    let half = title_sz.x * 0.5;
                    let cx = ideal_cx.clamp(gap_l + half, gap_r - half);
                    let top_y = full_rect.top() + 2.0;
                    paint_gradient_text(
                        ui.painter(),
                        egui::Pos2::new(cx - half, top_y),
                        brand_title,
                        title_font,
                    );
                    let ver = crate::updater::VERSION.split('-').next().unwrap_or(crate::updater::VERSION);
                    let sub = format!("BETA DESIGN  ·  v{ver}");
                    ui.painter().text(
                        egui::Pos2::new(cx, top_y + title_sz.y + 1.5),
                        egui::Align2::CENTER_TOP,
                        sub,
                        egui::FontId::monospace(8.8),
                        Color32::from_rgb(171, 141, 255),
                    );
                }
            });

        let tr = topbar_resp.response.rect;
        ctx.layer_painter(topbar_resp.response.layer_id).line_segment(
            [
                egui::Pos2::new(tr.left(), tr.bottom() - 0.5),
                egui::Pos2::new(tr.right(), tr.bottom() - 0.5),
            ],
            Stroke::new(1.0_f32, OT_HEADER_BORDER),
        );
        topbar_resp.response
    }

    /// Authentic OverlayTools v2.0 left sidebar: `#161616` live toggleable module cards with inline
    /// `#34C759` switches, green `● Overlay is on · Locked` status, signature violet `AUTO` badges,
    /// bottom `"Overlay not showing?"` callout, and `Settings` / `Check for updates` buttons.
    pub(in crate::ui) fn draw_overlay_tools_sidebar(
        &mut self,
        ctx: &egui::Context,
        palette: UiPalette,
        lang: UiLang,
        tutorial_anchors: &mut TutorialAnchors,
    ) {
        let mut trigger_check_updates = false;
        let mut open_settings = false;
        let mut open_help = false;
        let mut sidebar_changed = false;

        egui::SidePanel::left("sidebar")
            .resizable(false)
            .exact_width(226.0)
            .show_separator_line(false)
            .frame(
                egui::Frame::new()
                    .fill(palette.sidebar)
                    .stroke(Stroke::NONE)
                    .inner_margin(egui::Margin::symmetric(10, 10)),
            )
            .show(ctx, |ui| {
                // Pinned bottom utility stack with clean hairline separator (zero overlap with scroll cards)
                egui::TopBottomPanel::bottom("ot_sidebar_footer")
                    .frame(
                        egui::Frame::new()
                            .fill(palette.sidebar)
                            .inner_margin(egui::Margin {
                                left: 0,
                                right: 0,
                                top: 6,
                                bottom: 0,
                            }),
                    )
                    .show_separator_line(false)
                    .show_inside(ui, |ui| {
                        let (sep_r, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 1.0), egui::Sense::hover());
                        ui.painter().line_segment(
                            [egui::pos2(sep_r.left(), sep_r.center().y), egui::pos2(sep_r.right(), sep_r.center().y)],
                            Stroke::new(1.0_f32, palette.divider),
                        );
                        ui.add_space(6.0);
                        ui.spacing_mut().item_spacing.y = 6.0;

                        // 1. "Overlay not showing?" callout card (pure Obsidian + Violet, zero old blue-slate!)
                        let help_card = egui::Frame::new()
                            .fill(Color32::from_rgb(18, 18, 22))
                            .stroke(Stroke::new(1.0_f32, Color32::from_rgb(42, 42, 52)))
                            .corner_radius(CornerRadius::same(9))
                            .inner_margin(egui::Margin::symmetric(9, 7))
                            .show(ui, |ui| {
                                ui.set_min_width(ui.available_width());
                                ui.horizontal(|ui| {
                                    ui.spacing_mut().item_spacing.x = 7.0;
                                    let (q_rect, _) = ui.allocate_exact_size(Vec2::splat(18.0), egui::Sense::hover());
                                    if ui.is_rect_visible(q_rect) {
                                        ui.painter().rect(
                                            q_rect,
                                            CornerRadius::same(5),
                                            Color32::from_rgb(30, 18, 52),
                                            Stroke::new(1.0_f32, Color32::from_rgb(124, 77, 219)),
                                            egui::StrokeKind::Inside,
                                        );
                                        ui.painter().text(
                                            q_rect.center(),
                                            egui::Align2::CENTER_CENTER,
                                            "?",
                                            font_semibold(11.0),
                                            Color32::from_rgb(171, 141, 255),
                                        );
                                    }
                                    let diag_snap = self.ensure_diagnostics_report(ctx, Duration::from_secs(10), false);
                                    let diag_issues = diag_snap.issue_count();
                                    let diag_is_err = diag_snap.overall == crate::diagnostics::DiagSeverity::Error;
                                    ui.vertical(|ui| {
                                        ui.spacing_mut().item_spacing.y = 0.5;
                                        ui.label(text_semibold(
                                            lang.t("Оверлей не виден?", "Overlay not showing?"),
                                            11.2,
                                            Color32::WHITE,
                                        ));
                                        let (sub_txt, sub_col) = if diag_issues > 0 {
                                            let txt = if lang.is_en() {
                                                format!("Issues detected ({diag_issues})")
                                            } else {
                                                format!("Есть замечания ({diag_issues})")
                                            };
                                            (txt, if diag_is_err { palette.danger_text } else { palette.status_warn })
                                        } else {
                                            (
                                                lang.t("Поможем настроить.", "Let's get you set up.").to_owned(),
                                                palette.muted,
                                            )
                                        };
                                        ui.label(
                                            RichText::new(sub_txt)
                                                .size(10.0)
                                                .color(sub_col),
                                        );
                                    });
                                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Min), |ui| {
                                        ui.label(RichText::new("↗").size(11.0).color(palette.muted));
                                    });
                                });
                            });
                        let help_click = ui
                            .interact(help_card.response.rect, egui::Id::new("ot_help_card_click"), egui::Sense::click())
                            .on_hover_cursor(egui::CursorIcon::PointingHand);
                        if help_click.clicked() {
                            open_help = true;
                        }

                        // 2. Settings + Updates row (compact stacked buttons)
                        let settings_sel = self.tab == Tab::Settings;
                        let set_btn = egui::Button::new(text_medium(
                            lang.t("Настройки", "Settings"),
                            11.6,
                            if settings_sel { Color32::WHITE } else { palette.secondary },
                        ))
                        .fill(if settings_sel { palette.active } else { palette.control })
                        .stroke(Stroke::new(
                            1.0_f32,
                            if settings_sel { palette.strong_border } else { palette.border },
                        ))
                        .corner_radius(CornerRadius::same(7))
                        .min_size(Vec2::new(ui.available_width(), 26.0));
                        if ui
                            .add(set_btn)
                            .on_hover_cursor(egui::CursorIcon::PointingHand)
                            .clicked()
                        {
                            open_settings = true;
                        }

                        let upd_btn = egui::Button::new(text_medium(
                            lang.t("Проверить обновления", "Check for updates"),
                            11.6,
                            palette.secondary,
                        ))
                        .fill(palette.control)
                        .stroke(Stroke::new(1.0_f32, palette.border))
                        .corner_radius(CornerRadius::same(7))
                        .min_size(Vec2::new(ui.available_width(), 26.0));
                        if ui
                            .add(upd_btn)
                            .on_hover_cursor(egui::CursorIcon::PointingHand)
                            .clicked()
                        {
                            trigger_check_updates = true;
                        }

                        // 4. Live status & version footer line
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
                        let status_resp = ui.horizontal(|ui| {
                            let dot_col = if dbd_fg {
                                palette.status_ok
                            } else if dbd_on {
                                palette.status_warn
                            } else {
                                palette.status_idle
                            };
                            status_dot(ui, dot_col);
                            let status_txt = if dbd_fg {
                                lang.t("DBD в фокусе", "DBD Focused")
                            } else if dbd_on {
                                if dxgi { "DBD · DXGI" } else { "DBD · GDI" }
                            } else {
                                "DBD SUITE"
                            };
                            ui.label(RichText::new(status_txt).size(9.6).color(palette.muted));
                            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                let ver = crate::updater::VERSION.split('-').next().unwrap_or(crate::updater::VERSION);
                                ui.label(RichText::new(format!("v{ver} β")).monospace().size(9.6).color(Color32::from_rgb(171, 141, 255)));
                            });
                        });
                        if let Some(error) = overlay_err {
                            ui.label(RichText::new(crate::i18n::localize_status(&error, lang)).size(10.0).color(palette.status_warn));
                        }
                        if let Some(error) = save_err {
                            ui.label(RichText::new(error).size(10.0).color(palette.status_warn));
                        }
                        tutorial_anchors.sidebar_status = Some(status_resp.response.rect);
                    });

                // Scrollable stack of Collapsible Overlay Families containing live `#161616` module cards
                let bw_running = self.bw_ctrl.lock().is_ok_and(|c| c.is_running());
                let (
                    edit_mode,
                    timer_on,
                    streak_on,
                    map_on,
                    ds_on,
                    tp_on,
                    pablo_on,
                    swf_on,
                    swf_connected,
                    et_on,
                    wheel_on,
                    wl_on,
                    sb_on,
                    scrim_on,
                    tourn_on,
                    bc_on,
                    cd_on,
                    ladder_on,
                ) = {
                    let s = self.shared.read_or_recover();
                    (
                        s.any_edit_mode(),
                        s.cfg.timer.enabled,
                        s.cfg.streak.enabled,
                        s.cfg.map.enabled && !s.cfg.map_hidden,
                        s.cfg.ds.enabled,
                        s.cfg.tp_enabled,
                        s.cfg.chase_timer.enabled || s.cfg.pablo_hex_tracker,
                        s.cfg.swf_party.enabled,
                        s.swf.is_connected(),
                        s.cfg.ot_suite.event_timers.pos.enabled,
                        s.cfg.ot_suite.spin_wheel.pos.enabled,
                        s.cfg.ot_suite.win_loss.pos.enabled,
                        s.cfg.ot_suite.scoreboard.pos.enabled,
                        s.cfg.ot_suite.scrims.pos.enabled,
                        s.cfg.ot_suite.tournament.pos.enabled,
                        s.cfg.ot_suite.broadcast.pos.enabled,
                        s.cfg.ot_suite.countdown.pos.enabled,
                        s.cfg.ot_suite.ladder.pos.enabled,
                    )
                };

                let mut next_tab_pick: Option<Tab> = None;
                let mut toggle_action: Option<(Tab, bool)> = None;

                type OtModuleDef<'a> = (Tab, &'a str, &'a str, bool, bool, Option<bool>);
                let core_modules: &[OtModuleDef<'_>] = &[
                    (Tab::Timer1v1, "1v1 ТАЙМЕР", "1v1 TIMER", true, timer_on, Some(timer_on)),
                    (Tab::StreakCrosshair, "ВИНСТРИК", "WINSTREAK", false, streak_on, Some(streak_on)),
                    (Tab::Map, "КАРТА", "MAP CALLOUTS", true, map_on, Some(map_on)),
                ];
                let timers_wheels_modules: &[OtModuleDef<'_>] = &[
                    (Tab::EventTimers, "ТАЙМЕРЫ СОБЫТИЙ", "EVENT TIMERS", false, et_on, Some(et_on)),
                    (Tab::SpinWheels, "КОЛЁСА", "SPIN WHEELS", false, wheel_on, Some(wheel_on)),
                ];
                let competitive_modules: &[OtModuleDef<'_>] = &[
                    (Tab::WinLoss, "WIN / LOSS", "WIN / LOSS", false, wl_on, Some(wl_on)),
                    (Tab::Scoreboard, "ТАБЛО МАТЧА", "SCOREBOARD", false, sb_on, Some(sb_on)),
                    (Tab::Scrims, "СКРИМЫ", "SCRIMS", false, scrim_on, Some(scrim_on)),
                    (Tab::Tournament, "ТУРНИР", "TOURNAMENT", false, tourn_on, Some(tourn_on)),
                    (Tab::Broadcast, "ТРАНСЛЯЦИЯ", "BROADCAST", false, bc_on, Some(bc_on)),
                    (Tab::EventCountdown, "ОТСЧЁТ", "COUNTDOWN", false, cd_on, Some(cd_on)),
                    (Tab::Ladder, "ЛАДДЕР", "LADDER", false, ladder_on, Some(ladder_on)),
                ];
                let automation_modules: &[OtModuleDef<'_>] = &[
                    (Tab::Ds, "DECISIVE STRIKE", "DECISIVE STRIKE", true, ds_on, Some(ds_on)),
                    (Tab::TeammatePerks, "ПЕРКИ (TAB)", "TEAMMATE PERKS", true, tp_on, Some(tp_on)),
                    (Tab::Pablo, "PABLO И HEX", "PABLO & HEX", true, pablo_on, Some(pablo_on)),
                    (Tab::Bloodweb, "AUTO BLOODWEB", "AUTO BLOODWEB", true, bw_running, None),
                    (Tab::Swf, "SWF ПАТИ", "SWF PARTY", true, swf_on || swf_connected, Some(swf_on)),
                ];
                let families: &[(OtOverlayFamily, &[OtModuleDef<'_>])] = &[
                    (OtOverlayFamily::Core, core_modules),
                    (OtOverlayFamily::Automation, automation_modules),
                    (OtOverlayFamily::TimersWheels, timers_wheels_modules),
                    (OtOverlayFamily::Competitive, competitive_modules),
                ];

                let nav_scroll = egui::ScrollArea::vertical()
                    .id_salt("ot_sidebar_cards_scroll")
                    .auto_shrink([false; 2])
                    .scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::VisibleWhenNeeded)
                    .show(ui, |ui| {
                        ui.spacing_mut().item_spacing.y = 5.0;
                        let mut union_rect: Option<egui::Rect> = None;

                        for &(family, modules) in families {
                            let expanded = is_ot_family_expanded(ctx, family);
                            let active_count = modules.iter().filter(|m| m.4).count();
                            let has_selected = modules.iter().any(|m| m.0 == self.tab);

                            // Collapsible Overlay Family Header Row
                            let (hdr_rect, hdr_resp) = ui.allocate_exact_size(
                                Vec2::new(ui.available_width(), 20.0),
                                egui::Sense::click(),
                            );
                            if ui.is_rect_visible(hdr_rect) {
                                let p = ui.painter();
                                if hdr_resp.hovered() {
                                    p.rect_filled(
                                        hdr_rect,
                                        CornerRadius::same(6),
                                        Color32::from_rgb(20, 20, 26),
                                    );
                                }
                                let arrow = if expanded { "▾" } else { "▸" };
                                let title_col = if has_selected || hdr_resp.hovered() {
                                    Color32::from_rgb(212, 212, 224)
                                } else {
                                    palette.muted
                                };
                                p.text(
                                    egui::pos2(hdr_rect.left() + 4.0, hdr_rect.center().y),
                                    egui::Align2::LEFT_CENTER,
                                    format!("{arrow} {}", family.title(lang)),
                                    font_semibold(9.8),
                                    title_col,
                                );
                                let pill_txt = if active_count > 0 {
                                    if lang.is_en() {
                                        format!("{active_count} ON")
                                    } else {
                                        format!("{active_count} ВКЛ")
                                    }
                                } else {
                                    modules.len().to_string()
                                };
                                let (pill_bg, pill_fg) = if active_count > 0 {
                                    (palette.success_bg, palette.status_ok)
                                } else {
                                    (Color32::from_rgb(22, 22, 26), palette.muted)
                                };
                                let galley = p.layout_no_wrap(pill_txt, font_semibold(9.0), pill_fg);
                                let pw = galley.size().x + 10.0;
                                let ph = 14.5;
                                let pr = egui::Rect::from_min_size(
                                    egui::pos2(hdr_rect.right() - pw - 2.0, hdr_rect.center().y - ph * 0.5),
                                    Vec2::new(pw, ph),
                                );
                                p.rect_filled(pr, CornerRadius::same(5), pill_bg);
                                p.galley(
                                    egui::pos2(
                                        pr.center().x - galley.size().x * 0.5,
                                        pr.center().y - galley.size().y * 0.5,
                                    ),
                                    galley,
                                    pill_fg,
                                );
                            }
                            if hdr_resp
                                .on_hover_cursor(egui::CursorIcon::PointingHand)
                                .clicked()
                            {
                                set_ot_family_expanded(ctx, family, !expanded);
                            }
                            union_rect = Some(match union_rect {
                                Some(u) => u.union(hdr_rect),
                                None => hdr_rect,
                            });

                            if !expanded {
                                continue;
                            }

                            for &(tab, ru_title, en_title, is_auto, is_on, switch_state) in modules {
                                let selected = self.tab == tab;
                                let fill_col = if selected {
                                    Color32::from_rgb(26, 22, 36)
                                } else {
                                    OT_SIDEBAR_CARD
                                };
                                let border_col = if selected {
                                    Color32::from_rgb(124, 77, 219)
                                } else {
                                    palette.border
                                };
                                let mut switch_rect: Option<egui::Rect> = None;
                                let card = egui::Frame::new()
                                    .fill(fill_col)
                                    .stroke(Stroke::new(if selected { 1.2_f32 } else { 1.0_f32 }, border_col))
                                    .corner_radius(CornerRadius::same(10))
                                    .inner_margin(egui::Margin::symmetric(10, 7))
                                    .show(ui, |ui| {
                                        ui.set_min_width(ui.available_width());
                                        ui.spacing_mut().item_spacing.y = 3.0;

                                        // Row 1: Crisp title + inline #34C759 toggle switch right-aligned (compact ~46px card!)
                                        ui.horizontal(|ui| {
                                            ui.spacing_mut().item_spacing.x = 5.0;
                                            let title_max_w = if switch_state.is_some() {
                                                (ui.available_width() - 42.0).max(80.0)
                                            } else {
                                                ui.available_width()
                                            };
                                            ui.allocate_ui_with_layout(
                                                Vec2::new(title_max_w, 18.0),
                                                egui::Layout::left_to_right(egui::Align::Center),
                                                |ui| {
                                                    ui.add(
                                                        egui::Label::new(text_semibold(
                                                            lang.t(ru_title, en_title),
                                                            11.4,
                                                            Color32::WHITE,
                                                        ))
                                                        .truncate(),
                                                    );
                                                },
                                            );
                                            if let Some(mut val) = switch_state {
                                                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                                    let sw_resp = toggle_switch(ui, &mut val);
                                                    switch_rect = Some(sw_resp.rect);
                                                    if sw_resp.changed() {
                                                        toggle_action = Some((tab, val));
                                                    }
                                                });
                                            }
                                        });

                                        // Row 2: Compact live status + optional AUTO badge
                                        ui.horizontal(|ui| {
                                            ui.spacing_mut().item_spacing.x = 5.0;
                                            let dot_col = if is_on { palette.status_ok } else { palette.status_idle };
                                            let (dr, _) = ui.allocate_exact_size(Vec2::splat(6.5), egui::Sense::hover());
                                            ui.painter().circle_filled(dr.center(), 2.8, dot_col);
                                            let status_text = if tab == Tab::Bloodweb {
                                                if bw_running {
                                                    lang.t("Сканер активен", "Scanner active")
                                                } else {
                                                    lang.t("Готов", "Ready")
                                                }
                                            } else if is_on {
                                                if edit_mode {
                                                    lang.t("Вкл · Свободен", "On · Unlocked")
                                                } else {
                                                    lang.t("Вкл · Закреплён", "On · Locked")
                                                }
                                            } else {
                                                lang.t("Выкл", "Off")
                                            };
                                            ui.label(
                                                RichText::new(status_text)
                                                    .size(10.0)
                                                    .color(if is_on { palette.status_ok } else { palette.muted }),
                                            );
                                            if is_auto {
                                                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                                    auto_badge(ui, "AUTO");
                                                });
                                            }
                                        });
                                    });

                                let card_rect = card.response.rect;
                                union_rect = Some(match union_rect {
                                    Some(u) => u.union(card_rect),
                                    None => card_rect,
                                });
                                // Keep card-click hit rects strictly disjoint from `switch_rect` (which sits top-right)
                                let clicked_card = if let Some(sr) = switch_rect {
                                    let left_band = egui::Rect::from_min_max(
                                        card_rect.min,
                                        egui::pos2((sr.left() - 4.0).max(card_rect.left()), card_rect.bottom()),
                                    );
                                    let bottom_band = egui::Rect::from_min_max(
                                        egui::pos2((sr.left() - 4.0).max(card_rect.left()), (sr.bottom() + 2.0).min(card_rect.bottom())),
                                        card_rect.max,
                                    );
                                    let r_left = ui
                                        .interact(
                                            left_band,
                                            egui::Id::new(("ot_sidebar_card_left", tab as u8)),
                                            egui::Sense::click(),
                                        )
                                        .on_hover_cursor(egui::CursorIcon::PointingHand);
                                    let r_bot = ui
                                        .interact(
                                            bottom_band,
                                            egui::Id::new(("ot_sidebar_card_bot", tab as u8)),
                                            egui::Sense::click(),
                                        )
                                        .on_hover_cursor(egui::CursorIcon::PointingHand);
                                    r_left.clicked() || r_bot.clicked()
                                } else {
                                    ui.interact(
                                        card_rect,
                                        egui::Id::new(("ot_sidebar_card", tab as u8)),
                                        egui::Sense::click(),
                                    )
                                    .on_hover_cursor(egui::CursorIcon::PointingHand)
                                    .clicked()
                                };
                                if clicked_card {
                                    next_tab_pick = Some(tab);
                                }
                            }
                        }
                        ui.add_space(4.0);
                        union_rect.unwrap_or(egui::Rect::NOTHING)
                    });

                let clipped_nav = nav_scroll.inner.intersect(nav_scroll.inner_rect);
                if clipped_nav.is_positive() {
                    tutorial_anchors.sidebar_nav = Some(clipped_nav);
                }

                if let Some((tab, val)) = toggle_action {
                    let mut s = self.shared.write_or_recover();
                    match tab {
                        Tab::Timer1v1 => s.set_1v1_enabled(val),
                        Tab::StreakCrosshair => s.cfg.streak.enabled = val,
                        Tab::Map => {
                            s.cfg.map.enabled = val;
                            if val {
                                s.cfg.map_hidden = false;
                                s.cfg.map_auto_hidden = false;
                                s.match_state.hidden_by_endgame_at = None;
                            }
                        }
                        Tab::Ds => s.cfg.ds.enabled = val,
                        Tab::TeammatePerks => {
                            s.cfg.tp_enabled = val;
                            s.cfg.teammate_perks.enabled = val;
                            if !val {
                                s.tp.bump_generation();
                            }
                        }
                        Tab::Pablo => {
                            s.set_pablo_enabled(val);
                            if !val && s.cfg.pablo_hex_tracker {
                                s.cfg.pablo_hex_tracker = false;
                                s.hex.clear();
                                s.hex_revision = s.hex_revision.wrapping_add(1);
                            }
                        }
                        Tab::Swf => s.cfg.swf_party.enabled = val,
                        Tab::EventTimers => s.cfg.ot_suite.event_timers.pos.enabled = val,
                        Tab::SpinWheels => s.cfg.ot_suite.spin_wheel.pos.enabled = val,
                        Tab::WinLoss => s.cfg.ot_suite.win_loss.pos.enabled = val,
                        Tab::Scoreboard => s.cfg.ot_suite.scoreboard.pos.enabled = val,
                        Tab::Scrims => s.cfg.ot_suite.scrims.pos.enabled = val,
                        Tab::Tournament => s.cfg.ot_suite.tournament.pos.enabled = val,
                        Tab::Broadcast => s.cfg.ot_suite.broadcast.pos.enabled = val,
                        Tab::EventCountdown => s.cfg.ot_suite.countdown.pos.enabled = val,
                        Tab::Ladder => s.cfg.ot_suite.ladder.pos.enabled = val,
                        _ => {}
                    }
                    s.overlays_dirty = true;
                    sidebar_changed = true;
                }
                if let Some(tab) = next_tab_pick {
                    self.topbar_tools.close_popovers();
                    surrender_topbar_search_focus(ctx);
                    self.select_tab(ctx, tab, false);
                }
            });

        if open_help {
            set_ot_help_modal_open(ctx, true);
        }
        if open_settings {
            self.topbar_tools.close_popovers();
            surrender_topbar_search_focus(ctx);
            self.select_tab(ctx, Tab::Settings, false);
        }
        if trigger_check_updates {
            self.topbar_tools.close_popovers();
            surrender_topbar_search_focus(ctx);
            self.select_tab(ctx, Tab::Settings, false);
            self.update_prompt_deferred = true;
            self.update_modal_downloading = false;
            self.updater.check(ctx.clone());
            ctx.data_mut(|d| d.insert_temp(egui::Id::new("glass-section-request"), "updates"));
        }
        if sidebar_changed {
            self.mark_dirty();
        }
    }

    /// Clean "Overlay not showing?" troubleshooting & OBS compatibility modal (triggered from the OverlayTools sidebar).
    pub(in crate::ui) fn ui_ot_help_modal(&mut self, ctx: &egui::Context, palette: UiPalette, lang: UiLang) {
        if !is_ot_help_modal_open(ctx) {
            return;
        }
        if ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
            if self.topbar_tools.pending_reset_confirm.is_some() {
                self.topbar_tools.pending_reset_confirm = None;
            } else {
                set_ot_help_modal_open(ctx, false);
            }
            return;
        }
        let screen = ctx.screen_rect();
        let mut close_now = false;
        egui::Area::new(egui::Id::new("ot_help_scrim"))
            .order(egui::Order::Middle)
            .fixed_pos(screen.min)
            .interactable(true)
            .show(ctx, |ui| {
                let (rect, resp) = ui.allocate_exact_size(screen.size(), egui::Sense::click());
                if resp.clicked() {
                    close_now = true;
                }
                ui.painter().rect_filled(rect, CornerRadius::ZERO, Color32::from_black_alpha(178));
            });

        let modal_w = (screen.width() - 48.0).clamp(340.0, 520.0);
        let mut changed = false;
        let mut start_tutorial = false;
        let folder_note_id = egui::Id::new("ot_help_dbd_folder_note");
        let mut folder_note: Option<(bool, String)> = ctx.data(|d| d.get_temp(folder_note_id));
        let diag_report = self.ensure_diagnostics_report(ctx, Duration::from_secs(2), false);
        let mut open_full_diag = false;
        let mut diag_fix_to_run: Option<crate::diagnostics::DiagFixAction> = None;
        let mut req_reset_all = false;
        let mut confirm_reset_all = false;
        let mut cancel_reset_all = false;
        let mut restore_undo = false;
        let (help_profile, any_custom_help) = {
            let s = self.shared.read_or_recover();
            (s.cfg.active_profile, s.cfg.custom_overlay_position_count() > 0)
        };
        let confirming_help = !self.topbar_tools.reset_pos_open
            && self.topbar_tools.pending_reset_confirm == Some(PendingPositionReset::All);
        let has_undo_help = self.topbar_tools.has_undo_for(help_profile);
        let reset_note_help = self.topbar_tools.active_reset_feedback().map(str::to_owned);

        egui::Area::new(egui::Id::new("ot_help_dialog"))
            .order(egui::Order::Foreground)
            .anchor(egui::Align2::CENTER_CENTER, egui::Vec2::ZERO)
            .interactable(true)
            .show(ctx, |ui| {
                egui::Frame::new()
                    .fill(palette.card)
                    .stroke(Stroke::new(1.0_f32, palette.strong_border))
                    .corner_radius(CornerRadius::same(R_OT_CARD))
                    .inner_margin(egui::Margin::same(20))
                    .show(ui, |ui| {
                        let inner_w = modal_w - 40.0;
                        ui.set_width(inner_w);
                        ui.spacing_mut().item_spacing.y = 10.0;

                        ui.horizontal(|ui| {
                            gradient_label(ui, lang.t("ОВЕРЛЕЙ НЕ ВИДЕН?", "OVERLAY NOT SHOWING?"), 16.5);
                            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                if ot_outlined_button(ui, "×", Vec2::new(28.0, 26.0)).clicked() {
                                    close_now = true;
                                }
                            });
                        });

                        // Live automatic diagnostics summary + 1-click verification & report copy
                        ot_subcard(ui, |ui| {
                            let dot_col = match diag_report.overall {
                                crate::diagnostics::DiagSeverity::Ok => palette.status_ok,
                                crate::diagnostics::DiagSeverity::Info => palette.accent,
                                crate::diagnostics::DiagSeverity::Warn => palette.status_warn,
                                crate::diagnostics::DiagSeverity::Error => palette.danger_text,
                            };
                            ui.horizontal_wrapped(|ui| {
                                status_dot(ui, dot_col);
                                let top_check = diag_report.checks.first();
                                let extra_issues = diag_report.issue_count().saturating_sub(1);
                                let heading = top_check.map_or_else(
                                    || lang.t("Диагностика завершена", "Diagnostics ready").to_owned(),
                                    |c| {
                                        let base = if lang.is_en() { c.title_en.as_str() } else { c.title_ru.as_str() };
                                        if extra_issues > 0 {
                                            format!("{base} (+{extra_issues})")
                                        } else {
                                            base.to_owned()
                                        }
                                    },
                                );
                                ui.label(text_semibold(heading, 12.4, Color32::WHITE));
                            });
                            if let Some(c) = diag_report.checks.first() {
                                let detail = if lang.is_en() { &c.detail_en } else { &c.detail_ru };
                                ui.label(RichText::new(detail).size(11.2).color(palette.secondary));
                                if let Some(fix) = c.fix {
                                    ui.add_space(4.0);
                                    if primary_button(ui, fix.button_label(lang), Vec2::new(0.0, 26.0)).clicked() {
                                        diag_fix_to_run = Some(fix);
                                    }
                                }
                            }
                            ui.add_space(6.0);
                            ui.horizontal_wrapped(|ui| {
                                if ot_outlined_button(
                                    ui,
                                    lang.t("Тестовый оверлей (6с)", "Test Overlay (6s)"),
                                    Vec2::new(0.0, 26.0),
                                )
                                .clicked()
                                {
                                    self.shared
                                        .write_or_recover()
                                        .trigger_diag_test_overlay(Duration::from_secs(6));
                                    folder_note = Some((
                                        false,
                                        lang.t(
                                            "Тестовый баннер показан на 6с — переключитесь в DBD.",
                                            "Test banner shown for 6s — switch into DBD.",
                                        )
                                        .to_owned(),
                                    ));
                                }
                                if ot_outlined_button(
                                    ui,
                                    lang.t("Перезапустить", "Restart"),
                                    Vec2::new(0.0, 26.0),
                                )
                                .clicked()
                                {
                                    diag_fix_to_run = Some(crate::diagnostics::DiagFixAction::RestartOverlays);
                                }
                                if ot_outlined_button(
                                    ui,
                                    lang.t("Скопировать отчёт", "Copy Report"),
                                    Vec2::new(0.0, 26.0),
                                )
                                .clicked()
                                {
                                    let txt = crate::diagnostics::report::format_support_report(&diag_report, lang);
                                    ctx.copy_text(txt);
                                    folder_note = Some((
                                        false,
                                        lang.t(
                                            "Отчёт скопирован (без личных данных и путей).",
                                            "Privacy-safe report copied to clipboard.",
                                        )
                                        .to_owned(),
                                    ));
                                }
                                if ot_outlined_button(
                                    ui,
                                    lang.t("Вся диагностика →", "Full Diagnostics →"),
                                    Vec2::new(0.0, 26.0),
                                )
                                .clicked()
                                {
                                    close_now = true;
                                    open_full_diag = true;
                                }
                            });
                        });

                        ot_subcard(ui, |ui| {
                            ui.label(text_semibold(
                                lang.t("1. Режим экрана Dead by Daylight", "1. Dead by Daylight Display Mode"),
                                12.5,
                                Color32::WHITE,
                            ));
                            ui.add_space(3.0);
                            ui.label(
                                RichText::new(lang.t(
                                    "Оверлей работает поверх Fullscreen Exclusive (с включённой в Windows оптимизацией во весь экран) и Borderless. Если поверх Fullscreen он не виден — проверьте, что в свойствах DeadByDaylight-Win64-Shipping.exe НЕ стоит галочка «Отключить оптимизацию во весь экран», либо временно переключите игру на Borderless.",
                                    "Overlays work over Fullscreen Exclusive (with Windows Fullscreen Optimizations enabled) and Borderless. If hidden over Fullscreen, make sure 'Disable fullscreen optimizations' is unchecked on DeadByDaylight-Win64-Shipping.exe, or switch temporarily to Windowed Fullscreen.",
                                ))
                                .size(11.5)
                                .color(palette.secondary),
                            );
                            ui.add_space(6.0);
                            if ot_outlined_button(
                                ui,
                                lang.t("Открыть папку конфига DBD", "Open DBD Config Folder"),
                                Vec2::new(0.0, 28.0),
                            )
                            .clicked()
                            {
                                folder_note = Some(match super::pages::open_dbd_config_folder() {
                                    Ok(p) => (false, p.display().to_string()),
                                    Err(e) => (true, e),
                                });
                            }
                        });

                        ot_subcard(ui, |ui| {
                            ui.label(text_semibold(
                                lang.t("2. Совместимость с OBS Studio", "2. OBS Studio Capture Compatibility"),
                                12.5,
                                Color32::WHITE,
                            ));
                            ui.add_space(4.0);
                            let mut s = self.shared.write_or_recover();
                            if segmented(
                                ui,
                                &mut s.cfg.obs_capture_mode,
                                &[
                                    (ObsCaptureMode::Standard.short_label(lang), ObsCaptureMode::Standard),
                                    (ObsCaptureMode::WindowCapture.short_label(lang), ObsCaptureMode::WindowCapture),
                                    (ObsCaptureMode::MaxVisibility.short_label(lang), ObsCaptureMode::MaxVisibility),
                                ],
                            ) {
                                s.overlays_dirty = true;
                                changed = true;
                            }
                            ui.add_space(4.0);
                            ui.label(
                                RichText::new(s.cfg.obs_capture_mode.description(lang))
                                    .size(11.2)
                                    .color(palette.muted),
                            );
                            if s.cfg.obs_capture_mode != ObsCaptureMode::Standard && s.cfg.exclude_from_capture {
                                ui.add_space(6.0);
                                ui.horizontal_wrapped(|ui| {
                                    ui.label(
                                        RichText::new(lang.t(
                                            "Включено «Скрыть от OBS» — отключите, чтобы OBS видел окна оверлеев.",
                                            "'Hide from OBS' is ON — disable it so OBS can capture overlay windows.",
                                        ))
                                        .size(11.2)
                                        .color(palette.status_warn),
                                    );
                                    if ot_outlined_button(
                                        ui,
                                        lang.t("Отключить скрытие", "Turn Off Hide"),
                                        Vec2::new(0.0, 24.0),
                                    )
                                    .clicked()
                                    {
                                        s.cfg.exclude_from_capture = false;
                                        s.overlay_error = None;
                                        s.overlays_dirty = true;
                                        changed = true;
                                    }
                                });
                            }
                        });

                        if let Some((is_err, ref note)) = folder_note {
                            let disp = crate::i18n::localize_status(note, lang);
                            ui.label(
                                RichText::new(disp)
                                    .size(11.0)
                                    .color(if is_err { palette.danger_text } else { palette.status_ok }),
                            );
                        }

                        if let Some(ref note) = reset_note_help {
                            ui.label(text_medium(&format!("✓ {note}"), 11.2, palette.status_ok));
                        }

                        if confirming_help {
                            egui::Frame::new()
                                .fill(Color32::from_rgba_unmultiplied(245, 158, 11, 20))
                                .stroke(Stroke::new(
                                    1.0_f32,
                                    Color32::from_rgba_unmultiplied(245, 158, 11, 120),
                                ))
                                .corner_radius(CornerRadius::same(R_CONTROL))
                                .inner_margin(egui::Margin::symmetric(10, 8))
                                .show(ui, |ui| {
                                    ui.set_min_width(ui.available_width());
                                    ui.label(
                                        RichText::new(lang.t(
                                            "Сбросить позиции всех оверлеев к стандартным? Предыдущую раскладку можно будет вернуть в 1 клик.",
                                            "Reset all overlay positions to default? You can restore the previous layout in 1 click.",
                                        ))
                                        .size(11.6)
                                        .color(palette.text),
                                    );
                                    ui.add_space(6.0);
                                    ui.horizontal(|ui| {
                                        if danger_button(
                                            ui,
                                            lang.t("Подтвердить", "Confirm"),
                                            Vec2::new(0.0, 26.0),
                                        )
                                        .clicked()
                                        {
                                            confirm_reset_all = true;
                                        }
                                        if secondary_button(
                                            ui,
                                            lang.t("Отмена", "Cancel"),
                                            Vec2::new(0.0, 26.0),
                                        )
                                        .clicked()
                                        {
                                            cancel_reset_all = true;
                                        }
                                    });
                                });
                            ui.add_space(6.0);
                        } else if has_undo_help && any_custom_help {
                            // Keep the footer row strictly <= 3 buttons when both Undo and Reset are available.
                            if ot_outlined_button(
                                ui,
                                lang.t("↩ Вернуть предыдущую раскладку", "↩ Restore Previous Layout"),
                                Vec2::new(inner_w, 28.0),
                            )
                            .clicked()
                            {
                                restore_undo = true;
                            }
                        }

                        ui.horizontal(|ui| {
                            if !confirming_help {
                                if has_undo_help && !any_custom_help {
                                    if ot_outlined_button(
                                        ui,
                                        lang.t("↩ Вернуть раскладку", "↩ Restore Layout"),
                                        Vec2::new(0.0, 28.0),
                                    )
                                    .clicked()
                                    {
                                        restore_undo = true;
                                    }
                                } else {
                                    ui.add_enabled_ui(any_custom_help, |ui| {
                                        if ot_outlined_button(
                                            ui,
                                            lang.t("Сбросить позиции", "Reset Positions"),
                                            Vec2::new(0.0, 28.0),
                                        )
                                        .on_disabled_hover_text(lang.t(
                                            "Все позиции уже по умолчанию",
                                            "All positions already at default",
                                        ))
                                        .clicked()
                                        {
                                            req_reset_all = true;
                                        }
                                    });
                                }
                            }
                            if ot_outlined_button(
                                ui,
                                lang.t("Запустить обучение", "Start Tutorial"),
                                Vec2::new(0.0, 28.0),
                            )
                            .clicked()
                            {
                                close_now = true;
                                start_tutorial = true;
                            }
                            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                if primary_button(ui, lang.t("Готово", "Done"), Vec2::new(78.0, 28.0)).clicked() {
                                    close_now = true;
                                }
                            });
                        });
                    });
            });

        if confirm_reset_all {
            self.confirm_position_reset(ctx, lang);
        } else if cancel_reset_all {
            self.cancel_position_reset();
            ctx.request_repaint();
        } else if restore_undo {
            self.restore_previous_overlay_positions(ctx, lang);
        } else if req_reset_all {
            self.request_position_reset(PendingPositionReset::All, lang);
            ctx.request_repaint();
        }

        if close_now {
            self.topbar_tools.pending_reset_confirm = None;
            ctx.data_mut(|d| d.remove::<(bool, String)>(folder_note_id));
            set_ot_help_modal_open(ctx, false);
        } else if let Some(note) = folder_note {
            ctx.data_mut(|d| d.insert_temp(folder_note_id, note));
        }
        if changed {
            self.mark_dirty();
        }
        if let Some(fix) = diag_fix_to_run {
            self.apply_diagnostics_fix(ctx, fix, lang);
        }
        if open_full_diag {
            self.open_diagnostics_page(ctx, palette.glass);
        }
        if start_tutorial {
            self.start_tutorial_from_settings(ctx);
        }
    }
}
