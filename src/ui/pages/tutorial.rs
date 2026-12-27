use crate::ui::*;
use crate::ui_kit::draw_nav_icon_scaled;
use egui::{Pos2, Rect, Sense, StrokeKind};

pub(in crate::ui) const TUTORIAL_STEP_COUNT: usize = 6;
const TUTORIAL_SCRIM_ID: &str = "tutorial_modal_scrim";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(in crate::ui) enum TutorialStage {
    #[default]
    Inactive,
    Offer,
    Step(usize),
}

#[derive(Debug, Clone, Copy, Default)]
pub(in crate::ui) struct TutorialAnchors {
    pub(in crate::ui) top_profiles: Option<Rect>,
    pub(in crate::ui) top_utilities: Option<Rect>,
    pub(in crate::ui) sidebar_nav: Option<Rect>,
    pub(in crate::ui) sidebar_status: Option<Rect>,
    pub(in crate::ui) central_canvas: Option<Rect>,
}

#[derive(Debug, Default)]
pub(in crate::ui) struct TutorialState {
    stage: TutorialStage,
    return_tab: Option<Tab>,
    pub(in crate::ui) was_shown: bool,
    transition_pending: bool,
    transition_started_at: Option<f64>,
    last_card_size: Option<(usize, UiLang, Vec2)>,
}

impl TutorialState {
    pub(in crate::ui) fn inactive() -> Self {
        Self::default()
    }

    /// Initializes onboarding state for startup.
    /// Returns `(state, needs_persist)` — on post-update launches (`after_update == true`),
    /// marks `cfg.tutorial_prompt_seen = true` if it wasn't set yet so subsequent normal
    /// launches after the update never spuriously prompt the first-run tutorial.
    pub(in crate::ui) fn for_startup(cfg: &mut Config, after_update: bool) -> (Self, bool) {
        if after_update {
            let migrated = !cfg.tutorial_prompt_seen;
            if migrated {
                cfg.tutorial_prompt_seen = true;
            }
            return (Self::inactive(), migrated);
        }
        if !cfg.tutorial_prompt_seen {
            (
                Self {
                    stage: TutorialStage::Offer,
                    return_tab: None,
                    was_shown: false,
                    transition_pending: true,
                    transition_started_at: None,
                    last_card_size: None,
                },
                false,
            )
        } else {
            (Self::inactive(), false)
        }
    }

    #[inline]
    pub(in crate::ui) fn is_open(&self) -> bool {
        self.stage != TutorialStage::Inactive
    }

    #[cfg(test)]
    pub(in crate::ui) fn stage(&self) -> TutorialStage {
        self.stage
    }

    fn enter_step(&mut self, step: usize) {
        let clamped = step.min(TUTORIAL_STEP_COUNT - 1);
        self.stage = TutorialStage::Step(clamped);
        self.transition_pending = true;
        self.transition_started_at = None;
    }

    fn close(&mut self) -> Option<Tab> {
        self.stage = TutorialStage::Inactive;
        self.transition_pending = false;
        self.transition_started_at = None;
        self.last_card_size = None;
        self.return_tab.take()
    }
}

#[derive(Clone, Copy)]
enum BeakSide {
    Top,
    Left,
}

fn step_target_tab(step: usize) -> Option<Tab> {
    match step {
        2 => Some(Tab::Map),
        3 => Some(Tab::Bloodweb),
        4 => Some(Tab::Settings),
        _ => None,
    }
}

fn step_icon(step: usize) -> NavIcon {
    match step {
        0 => NavIcon::Flame,
        1 => NavIcon::Map,
        2 => NavIcon::People,
        3 => NavIcon::Network,
        4 => NavIcon::Settings,
        _ => NavIcon::Activity,
    }
}

impl DbdSuiteApp {
    pub(in crate::ui) fn mark_tutorial_seen_now(&mut self) {
        let mut s = self.shared.write_or_recover();
        if !s.cfg.tutorial_prompt_seen {
            s.cfg.tutorial_prompt_seen = true;
            s.save_config();
            self.dirty_cfg = false;
            self.save_err_retries = 0;
            self.last_save = Instant::now();
        }
    }

    fn sync_tutorial_open_flag(&self) {
        let now_open = self.tutorial.is_open();
        if self.shared.read_or_recover().tutorial_open != now_open {
            self.shared.write_or_recover().tutorial_open = now_open;
        }
    }

    fn prepare_ui_for_tutorial(&mut self, ctx: &egui::Context) {
        self.confirm_profile_reset = None;
        self.bw_drag_idx = None;
        self.topbar_tools.close_all();
        if self.editing_hotkey.take().is_some() {
            self.hotkey_just_opened = false;
        }
        // Drop any background widget focus or open ComboBox popup before locking modal focus.
        ctx.memory_mut(|m| {
            m.stop_text_input();
            m.close_popup();
        });
        let mut s = self.shared.write_or_recover();
        s.hotkey_editing = false;
        s.tutorial_open = true;
        // Hide floating HWND_TOPMOST draggable overlays while the guided tour is open
        // so they never obstruct the spotlight card.
        let mut overlay_changed = false;
        if s.layout_studio_mode {
            s.layout_studio_mode = false;
            overlay_changed = true;
        }
        if s.cfg.edit_mode {
            s.cfg.edit_mode = false;
            overlay_changed = true;
        }
        if overlay_changed {
            s.overlays_dirty = true;
        }
    }

    pub(in crate::ui) fn start_tutorial_from_settings(&mut self, ctx: &egui::Context) {
        // Never cover an active update download/restart with the tutorial overlay.
        if matches!(
            self.updater.status,
            crate::updater::Status::Downloading(..) | crate::updater::Status::Restarting
        ) {
            return;
        }
        self.prepare_ui_for_tutorial(ctx);
        self.mark_tutorial_seen_now();
        let glass = self.shared.read_or_recover().cfg.ui_theme.is_glass();
        self.tutorial.return_tab = Some(self.tab);
        self.tutorial.was_shown = true;
        self.tutorial.enter_step(0);
        if let Some(tab) = step_target_tab(0) {
            self.select_tab(ctx, tab, glass);
        }
        ctx.request_repaint();
    }

    fn sync_tutorial_step_tab(&mut self, ctx: &egui::Context, step: usize, glass: bool) {
        if let Some(tab) = step_target_tab(step) {
            self.select_tab(ctx, tab, glass);
        }
    }

    fn finish_tutorial(&mut self, ctx: &egui::Context, glass: bool, open_layout_studio: bool) {
        self.mark_tutorial_seen_now();
        let restore_tab = self.tutorial.close();
        ctx.memory_mut(|m| m.stop_text_input());
        if let Some(tab) = restore_tab {
            self.select_tab(ctx, tab, glass);
        }
        {
            let mut s = self.shared.write_or_recover();
            s.tutorial_open = false;
            if open_layout_studio {
                s.layout_studio_mode = true;
                s.cfg.edit_mode = false;
                s.overlays_dirty = true;
            }
        }
        ctx.request_repaint();
    }

    pub(in crate::ui) fn ui_tutorial_overlay(
        &mut self,
        ctx: &egui::Context,
        palette: UiPalette,
        lang: UiLang,
        anchors: &TutorialAnchors,
    ) -> bool {
        if !self.tutorial.is_open() {
            self.sync_tutorial_open_flag();
            return false;
        }

        let stage = self.tutorial.stage;
        let screen = ctx.screen_rect();
        if !screen.is_positive() {
            self.sync_tutorial_open_flag();
            return true;
        }
        self.tutorial.was_shown = true;
        self.sync_tutorial_open_flag();

        // Keyboard navigation:
        // - Unmodified Esc / ArrowRight / ArrowLeft always work inside the tutorial modal
        //   (even when a tutorial button has Tab focus — note `ctx.wants_keyboard_input()` is true
        //   for ANY focused button in egui 0.31, and the tutorial contains zero TextEdits!).
        // - Unmodified Enter only activates the default primary action when no tutorial button
        //   has focus, so Tab -> Enter on Skip / Back / RU / progress pill executes that control.
        let any_widget_focused = ctx.memory(|m| m.focused().is_some());
        let (key_esc, key_enter, key_next, key_prev) = ctx.input(|i| {
            let unmodified = |target: egui::Key| {
                !i.modifiers.any()
                    && i.events.iter().any(|ev| {
                        matches!(
                            ev,
                            egui::Event::Key {
                                key,
                                pressed: true,
                                modifiers,
                                ..
                            } if *key == target && !modifiers.any()
                        )
                    })
            };
            (
                unmodified(egui::Key::Escape),
                !any_widget_focused && unmodified(egui::Key::Enter),
                unmodified(egui::Key::ArrowRight),
                unmodified(egui::Key::ArrowLeft),
            )
        });

        match stage {
            TutorialStage::Inactive => {}
            TutorialStage::Offer => {
                if key_esc {
                    ctx.input_mut(|i| {
                        i.consume_key(egui::Modifiers::NONE, egui::Key::Escape);
                    });
                    self.finish_tutorial(ctx, palette.glass, false);
                } else if key_enter {
                    ctx.input_mut(|i| {
                        i.consume_key(egui::Modifiers::NONE, egui::Key::Enter);
                    });
                    self.prepare_ui_for_tutorial(ctx);
                    self.mark_tutorial_seen_now();
                    self.tutorial.return_tab = Some(self.tab);
                    self.tutorial.enter_step(0);
                    self.sync_tutorial_step_tab(ctx, 0, palette.glass);
                    ctx.request_repaint();
                }
            }
            TutorialStage::Step(step) => {
                if key_esc {
                    ctx.input_mut(|i| {
                        i.consume_key(egui::Modifiers::NONE, egui::Key::Escape);
                    });
                    self.finish_tutorial(ctx, palette.glass, false);
                } else if key_prev && step > 0 {
                    ctx.input_mut(|i| {
                        i.consume_key(egui::Modifiers::NONE, egui::Key::ArrowLeft);
                    });
                    ctx.memory_mut(|m| m.stop_text_input());
                    let prev = step - 1;
                    self.tutorial.enter_step(prev);
                    self.sync_tutorial_step_tab(ctx, prev, palette.glass);
                    ctx.request_repaint();
                } else if key_next || key_enter {
                    ctx.input_mut(|i| {
                        if key_next {
                            i.consume_key(egui::Modifiers::NONE, egui::Key::ArrowRight);
                        }
                        if key_enter {
                            i.consume_key(egui::Modifiers::NONE, egui::Key::Enter);
                        }
                    });
                    ctx.memory_mut(|m| m.stop_text_input());
                    if step + 1 < TUTORIAL_STEP_COUNT {
                        let next = step + 1;
                        self.tutorial.enter_step(next);
                        self.sync_tutorial_step_tab(ctx, next, palette.glass);
                        ctx.request_repaint();
                    } else {
                        self.finish_tutorial(ctx, palette.glass, false);
                    }
                }
            }
        }

        // Smooth 160ms vertical settle using egui's monotonic frame clock (0 Hz idle once settled,
        // and keeps card opacity at 100% so background text never bleeds through the card).
        // Evaluated AFTER keyboard step transitions so the new step starts at +5px on its first frame
        // instead of rendering at 0px and jumping down on the next frame.
        let entrance_slide_y = if self.tutorial.is_open() {
            let now_sec = ctx.input(|i| i.time);
            if self.tutorial.transition_pending {
                self.tutorial.transition_pending = false;
                self.tutorial.transition_started_at = Some(now_sec);
            }
            if let Some(started) = self.tutorial.transition_started_at {
                let elapsed = now_sec - started;
                if !(0.0..0.16).contains(&elapsed) {
                    self.tutorial.transition_started_at = None;
                    0.0
                } else {
                    let t = (elapsed as f32 / 0.16).clamp(0.0, 1.0);
                    let ease = 1.0 - (1.0 - t).powi(2);
                    ctx.request_repaint();
                    (1.0 - ease) * 5.0
                }
            } else {
                0.0
            }
        } else {
            0.0
        };

        // Render the active stage immediately (even right after a keyboard step transition)
        // so there is never a 1-frame scrim flash between steps.
        match self.tutorial.stage {
            TutorialStage::Inactive => {}
            TutorialStage::Offer => {
                self.render_tutorial_offer(ctx, palette, lang, screen, entrance_slide_y);
            }
            TutorialStage::Step(step) => {
                self.render_tutorial_step(ctx, palette, lang, screen, anchors, step, entrance_slide_y);
            }
        }

        self.sync_tutorial_open_flag();
        // Lock egui modal interaction/focus to the scrim layer and above ONLY while the tutorial
        // remains open, so Tab/clicks/drags/scrolls never leak into background panels AND the
        // frame immediately after closing has zero dead-click latency.
        if self.tutorial.is_open() {
            ctx.memory_mut(|m| {
                m.set_modal_layer(egui::LayerId::new(
                    egui::Order::Middle,
                    egui::Id::new(TUTORIAL_SCRIM_ID),
                ));
            });
        }
        true
    }

    fn render_tutorial_offer(
        &mut self,
        ctx: &egui::Context,
        palette: UiPalette,
        lang: UiLang,
        screen: Rect,
        entrance_slide_y: f32,
    ) {
        let mut scrim_clicked = false;
        egui::Area::new(egui::Id::new(TUTORIAL_SCRIM_ID))
            .order(egui::Order::Middle)
            .fixed_pos(screen.min)
            .fade_in(false)
            .interactable(true)
            .show(ctx, |ui| {
                let (rect, resp) =
                    ui.allocate_exact_size(screen.size(), Sense::CLICK | Sense::DRAG);
                if resp.clicked() {
                    scrim_clicked = true;
                }
                paint_spotlight_scrim(ui.painter(), rect, None, palette);
            });

        let mut action_start = false;
        let mut action_skip = scrim_clicked;
        let mut toggle_lang = false;

        let modal_w = (screen.width() - 48.0).clamp(360.0, 536.0);
        let radius = 12.0;
        let (card_fill, card_stroke) = tutorial_card_chrome(palette);

        let area_resp = egui::Area::new(egui::Id::new("tutorial_offer_dialog"))
            .order(egui::Order::Foreground)
            .anchor(egui::Align2::CENTER_CENTER, Vec2::new(0.0, entrance_slide_y))
            .fade_in(false)
            .interactable(true)
            .show(ctx, |ui| {
                let glass_slot = palette.glass.then(|| ui.painter().add(egui::Shape::Noop));
                let card = egui::Frame::new()
                    .fill(card_fill)
                    .stroke(card_stroke)
                    .corner_radius(CornerRadius::same(radius as u8))
                    .shadow(egui::Shadow {
                        offset: [0, 16],
                        blur: 38,
                        spread: 0,
                        color: Color32::from_black_alpha(164),
                    })
                    .inner_margin(egui::Margin::same(22))
                    .show(ui, |ui| {
                        let inner_w = modal_w - 44.0;
                        ui.set_width(inner_w);
                        ui.set_max_width(inner_w);
                        ui.spacing_mut().item_spacing.y = 13.0;

                        // Header: brand emblem + Quick Start badge + title + RU/EN toggle + close
                        ui.horizontal(|ui| {
                            ui.spacing_mut().item_spacing.x = 12.0;
                            let (emblem_rect, _) =
                                ui.allocate_exact_size(Vec2::splat(40.0), Sense::hover());
                            draw_brand_emblem(ui.painter(), emblem_rect.center(), 40.0, palette);

                            ui.vertical(|ui| {
                                ui.spacing_mut().item_spacing.y = 3.0;
                                egui::Frame::new()
                                    .fill(palette.active)
                                    .corner_radius(CornerRadius::same(R_MICRO))
                                    .inner_margin(egui::Margin::symmetric(6, 1))
                                    .show(ui, |ui| {
                                        ui.label(text_semibold(
                                            lang.t("ПЕРВЫЙ ЗАПУСК", "QUICK START"),
                                            9.8,
                                            palette.accent_on_container,
                                        ));
                                    });
                                ui.label(text_semibold(
                                    lang.t(
                                        "Добро пожаловать в DBD Overlay",
                                        "Welcome to DBD Overlay",
                                    ),
                                    17.0,
                                    palette.text,
                                ));
                            });

                            ui.with_layout(egui::Layout::right_to_left(egui::Align::Min), |ui| {
                                ui.spacing_mut().item_spacing.x = 6.0;
                                if draw_close_button(ui, palette).clicked() {
                                    action_skip = true;
                                }
                                let lang_code = if lang.is_en() { "EN" } else { "RU" };
                                if topbar_pill_button(
                                    ui,
                                    lang_code,
                                    SidebarBtnTone::Neutral,
                                    26.0,
                                    true,
                                )
                                .on_hover_text(lang.t(
                                    "Переключить язык интерфейса (RU / EN)",
                                    "Switch interface language (RU / EN)",
                                ))
                                .clicked()
                                {
                                    toggle_lang = true;
                                }
                            });
                        });

                        ui.add(
                            egui::Label::new(
                                RichText::new(lang.t(
                                    "Главная идея оверлея — автоматизация в матчах без лишних нажатий. За 6 шагов покажем профили, редактор HUD, авто-модули и рекомендованные настройки.",
                                    "Built around hands-free match automation. In 6 short steps we'll cover mode profiles, HUD editor, auto-modules, and recommended settings.",
                                ))
                                .size(12.8)
                                .color(palette.secondary),
                            )
                            .wrap(),
                        );

                        // Preview strip: clean single-column structured list in Quiet Graphite (no 3-card AI grid!),
                        // preserving the 3-pod strip in Google UI & Liquid Glass.
                        let highlights = [
                            (
                                NavIcon::Flame,
                                lang.t("Профили", "Profiles"),
                                lang.t(
                                    "Сурв, Киллер и 1v1 в 1 клик",
                                    "Surv, Killer & 1v1 in 1 click",
                                ),
                            ),
                            (
                                NavIcon::Map,
                                lang.t("Редактор HUD", "HUD Editor"),
                                lang.t(
                                    "Позиции с выравниванием, ПКМ вкл/выкл, OBS",
                                    "Drag with smart guides, RMB toggle, OBS hide",
                                ),
                            ),
                            (
                                NavIcon::Network,
                                lang.t("Модули", "Modules"),
                                lang.t(
                                    "Bloodweb, Карта OCR, DS, Перки, SWF и Pablo",
                                    "Bloodweb, OCR Map, DS, Perks, SWF & Pablo",
                                ),
                            ),
                        ];
                        if palette.quiet {
                            settings_group(ui, |ui| {
                                for (idx, (icon, title, desc)) in highlights.into_iter().enumerate() {
                                    if idx > 0 {
                                        row_divider(ui);
                                    }
                                    ui.horizontal_top(|ui| {
                                        ui.spacing_mut().item_spacing.x = 10.0;
                                        let (ir, _) = ui.allocate_exact_size(Vec2::splat(18.0), Sense::hover());
                                        draw_nav_icon_scaled(
                                            ui.painter(),
                                            ir.center(),
                                            icon,
                                            palette.accent,
                                            true,
                                            0.90,
                                        );
                                        ui.vertical(|ui| {
                                            ui.spacing_mut().item_spacing.y = 2.0;
                                            ui.label(text_semibold(title, 12.6, palette.text));
                                            ui.add(
                                                egui::Label::new(
                                                    RichText::new(desc)
                                                        .size(11.6)
                                                        .color(palette.muted),
                                                )
                                                .wrap(),
                                            );
                                        });
                                    });
                                }
                            });
                        } else {
                            let pod_fill = tutorial_pod_fill(palette);
                            let gap = 8.0;
                            let pod_w = ((inner_w - gap * 2.0) / 3.0).floor().max(100.0);
                            ui.horizontal_top(|ui| {
                                ui.spacing_mut().item_spacing.x = gap;
                                for (icon, title, desc) in highlights {
                                    egui::Frame::new()
                                        .fill(pod_fill)
                                        .stroke(Stroke::new(1.0_f32, palette.border))
                                        .corner_radius(CornerRadius::same(R_CONTAINER))
                                        .inner_margin(egui::Margin::symmetric(11, 10))
                                        .show(ui, |ui| {
                                            let content_w = (pod_w - 22.0).max(80.0);
                                            ui.allocate_ui_with_layout(
                                                Vec2::new(content_w, 56.0),
                                                egui::Layout::top_down(egui::Align::LEFT),
                                                |ui| {
                                                    ui.set_width(content_w);
                                                    ui.set_max_width(content_w);
                                                    ui.set_min_height(56.0);
                                                    ui.spacing_mut().item_spacing.y = 6.0;
                                                    ui.horizontal(|ui| {
                                                        ui.spacing_mut().item_spacing.x = 6.0;
                                                        let (ir, _) = ui.allocate_exact_size(
                                                            Vec2::splat(16.0),
                                                            Sense::hover(),
                                                        );
                                                        draw_nav_icon_scaled(
                                                            ui.painter(),
                                                            ir.center(),
                                                            icon,
                                                            palette.accent,
                                                            true,
                                                            0.88,
                                                        );
                                                        ui.label(text_semibold(
                                                            title,
                                                            12.5,
                                                            palette.text,
                                                        ));
                                                    });
                                                    ui.add(
                                                        egui::Label::new(
                                                            RichText::new(desc)
                                                                .size(11.4)
                                                                .color(palette.muted),
                                                        )
                                                        .wrap(),
                                                    );
                                                },
                                            );
                                        });
                                }
                            });
                        }

                        ui.add(
                            egui::Label::new(
                                RichText::new(lang.t(
                                    "Это окно показывается только при первом запуске. Повторить обучение всегда можно в «Настройки и бинды».",
                                    "This prompt appears only on first launch. You can replay the tutorial anytime in Settings & Binds.",
                                ))
                                .size(11.4)
                                .color(palette.muted),
                            )
                            .wrap(),
                        );

                        ui.horizontal(|ui| {
                            if secondary_button(
                                ui,
                                lang.t("Пропустить", "Skip"),
                                Vec2::new(104.0, 32.0),
                            )
                            .clicked()
                            {
                                action_skip = true;
                            }
                            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                if primary_button(
                                    ui,
                                    lang.t("Начать обучение", "Start Tutorial"),
                                    Vec2::new(152.0, 32.0),
                                )
                                .clicked()
                                {
                                    action_start = true;
                                }
                            });
                        });
                    });
                if let Some(slot) = glass_slot {
                    if ui.is_rect_visible(card.response.rect) {
                        ui.painter()
                            .set(slot, crate::ui_kit::glass_surface(ui, card.response.rect, radius));
                    }
                }
            });

        if palette.glass {
            let r = area_resp.response.rect;
            let p = ctx.pixels_per_point();
            crate::glass_scene::plate(
                r.left() * p,
                r.top() * p,
                r.width() * p,
                r.height() * p,
                radius * p,
            );
        }

        if toggle_lang {
            {
                let mut s = self.shared.write_or_recover();
                s.cfg.ui_lang = if s.cfg.ui_lang.is_en() {
                    UiLang::Ru
                } else {
                    UiLang::En
                };
                let new_lang = s.cfg.ui_lang;
                let refreshed_title = s.loaded_map.as_ref().and_then(|map| {
                    s.map_catalog
                        .entries
                        .iter()
                        .find(|e| e.file_path == map.file_path)
                        .map(|entry| entry.overlay_title_for(new_lang))
                });
                if let (Some(map), Some(title)) = (s.loaded_map.as_mut(), refreshed_title) {
                    map.title = title;
                }
                s.overlays_dirty = true;
            }
            self.mark_dirty();
            ctx.request_repaint();
        }
        if action_start {
            self.prepare_ui_for_tutorial(ctx);
            self.mark_tutorial_seen_now();
            self.tutorial.return_tab = Some(self.tab);
            self.tutorial.enter_step(0);
            self.sync_tutorial_step_tab(ctx, 0, palette.glass);
            ctx.request_repaint();
        } else if action_skip {
            self.finish_tutorial(ctx, palette.glass, false);
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn render_tutorial_step(
        &mut self,
        ctx: &egui::Context,
        palette: UiPalette,
        lang: UiLang,
        screen: Rect,
        anchors: &TutorialAnchors,
        step: usize,
        entrance_slide_y: f32,
    ) {
        let spotlight = match step {
            0 => anchors.top_profiles.map(|r| r.expand(4.0)),
            1 => anchors.top_utilities.map(|r| r.expand(4.0)),
            2 => anchors.sidebar_nav.map(|r| r.expand(4.0)),
            3 => anchors.central_canvas.map(|r| r.shrink(8.0)),
            4 => anchors.sidebar_status.map(|r| r.expand(4.0)),
            _ => None,
        }
        .map(|r| r.intersect(screen.shrink(5.5)))
        .filter(|r| r.width() > 8.0 && r.height() > 8.0);

        // Full-screen click/drag-absorbing scrim in Order::Middle with a crisp cutout hole around spotlight.
        egui::Area::new(egui::Id::new(TUTORIAL_SCRIM_ID))
            .order(egui::Order::Middle)
            .fixed_pos(screen.min)
            .fade_in(false)
            .interactable(true)
            .show(ctx, |ui| {
                let (rect, _) =
                    ui.allocate_exact_size(screen.size(), Sense::CLICK | Sense::DRAG);
                paint_spotlight_scrim(ui.painter(), rect, spotlight, palette);
            });

        // Snapshot dynamic user hotkeys under a brief read lock so rebound keys are always accurate.
        let (hk_profile, hk_edit, hk_bw_start, hk_bw_stop, hk_map_toggle) = {
            let s = self.shared.read_or_recover();
            (
                s.cfg.hotkey("profile_next").map(str::to_owned),
                s.cfg.hotkey("edit").map(str::to_owned),
                s.cfg.hotkey("bw_start_pause").map(str::to_owned),
                s.cfg.hotkey("bw_stop").map(str::to_owned),
                s.cfg.hotkey("map_toggle").map(str::to_owned),
            )
        };

        let margin = 16.0;
        let card_w = match step {
            5 => (screen.width() - 48.0).clamp(360.0, 500.0),
            2 | 4 => {
                let right_space = spotlight
                    .map(|h| screen.right() - h.right() - margin * 2.0)
                    .unwrap_or(screen.width() - 48.0);
                right_space.clamp(320.0, 476.0)
            }
            _ => (screen.width() - 48.0).clamp(340.0, 468.0),
        };
        let default_h = match step {
            0 | 2 | 3 | 4 => 352.0,
            _ => 296.0,
        };
        let est_h = self
            .tutorial
            .last_card_size
            .filter(|(s, l, _)| *s == step && *l == lang)
            .map_or(default_h, |(_, _, sz)| sz.y);

        let (anchored_pos, beak): (Option<Pos2>, Option<(BeakSide, Pos2)>) = match (step, spotlight)
        {
            (0, Some(hole)) => {
                let x = (hole.center().x - card_w * 0.5)
                    .clamp(screen.left() + margin, (screen.right() - card_w - margin).max(screen.left() + margin));
                let y = (hole.bottom() + 14.0)
                    .clamp(screen.top() + margin, (screen.bottom() - est_h - margin).max(screen.top() + margin));
                (Some(Pos2::new(x, y)), Some((BeakSide::Top, hole.center())))
            }
            (1, Some(hole)) => {
                let x = (hole.right() - card_w)
                    .clamp(screen.left() + margin, (screen.right() - card_w - margin).max(screen.left() + margin));
                let y = (hole.bottom() + 14.0)
                    .clamp(screen.top() + margin, (screen.bottom() - est_h - margin).max(screen.top() + margin));
                (Some(Pos2::new(x, y)), Some((BeakSide::Top, hole.center())))
            }
            (2, Some(hole)) => {
                let x = (hole.right() + 16.0)
                    .clamp(screen.left() + margin, (screen.right() - card_w - margin).max(screen.left() + margin));
                let y = (hole.top() + 14.0)
                    .clamp(screen.top() + 54.0, (screen.bottom() - est_h - margin).max(screen.top() + 54.0));
                (Some(Pos2::new(x, y)), Some((BeakSide::Left, Pos2::new(hole.right(), hole.top() + 68.0))))
            }
            (3, Some(hole)) => {
                let x = (hole.center().x - card_w * 0.5)
                    .clamp(hole.left() + 12.0, (hole.right() - card_w - 12.0).max(hole.left() + 12.0));
                let y = (hole.bottom() - est_h - 14.0)
                    .clamp(hole.top() + 12.0, (hole.bottom() - est_h - 14.0).max(hole.top() + 12.0));
                (Some(Pos2::new(x, y)), None)
            }
            (4, Some(hole)) => {
                let x = (hole.right() + 16.0)
                    .clamp(screen.left() + margin, (screen.right() - card_w - margin).max(screen.left() + margin));
                let y = (hole.bottom() - est_h)
                    .clamp(screen.top() + 54.0, (screen.bottom() - est_h - margin).max(screen.top() + 54.0));
                (Some(Pos2::new(x, y)), Some((BeakSide::Left, hole.center())))
            }
            _ => (None, None),
        };

        let radius = 12.0;
        let (card_fill, card_stroke) = tutorial_card_chrome(palette);
        let pod_fill = tutorial_pod_fill(palette);

        let mut nav_step: Option<usize> = None;
        let mut action_close = false;
        let mut action_open_studio = false;

        let mut area = egui::Area::new(egui::Id::new(("tutorial_step_card", step)))
            .order(egui::Order::Foreground)
            .constrain_to(screen.shrink(12.0))
            .fade_in(false)
            .interactable(true);
        area = if let Some(pos) = anchored_pos {
            area.fixed_pos(Pos2::new(pos.x, pos.y + entrance_slide_y))
        } else {
            area.anchor(egui::Align2::CENTER_CENTER, Vec2::new(0.0, entrance_slide_y))
        };

        let area_resp = area.show(ctx, |ui| {
            let glass_slot = palette.glass.then(|| ui.painter().add(egui::Shape::Noop));
            let card = egui::Frame::new()
                .fill(card_fill)
                .stroke(card_stroke)
                .corner_radius(CornerRadius::same(radius as u8))
                .shadow(egui::Shadow {
                    offset: [0, 14],
                    blur: 34,
                    spread: 0,
                    color: Color32::from_black_alpha(158),
                })
                .inner_margin(egui::Margin::same(18))
                .show(ui, |ui| {
                    let inner_w = card_w - 36.0;
                    ui.set_width(inner_w);
                    ui.set_max_width(inner_w);
                    ui.spacing_mut().item_spacing.y = 11.0;

                    // Top bar: Step badge + interactive progress pills + Close X
                    ui.horizontal(|ui| {
                        let badge_txt = if lang.is_en() {
                            format!("STEP {} OF {}", step + 1, TUTORIAL_STEP_COUNT)
                        } else {
                            format!("ШАГ {} ИЗ {}", step + 1, TUTORIAL_STEP_COUNT)
                        };
                        egui::Frame::new()
                            .fill(palette.active)
                            .corner_radius(CornerRadius::same(R_MICRO))
                            .inner_margin(egui::Margin::symmetric(7, 2))
                            .show(ui, |ui| {
                                ui.label(text_semibold(
                                    badge_txt,
                                    10.2,
                                    palette.accent_on_container,
                                ));
                            });

                        ui.add_space(6.0);
                        // Interactive clickable step indicator pills (wider hit target + step tooltip)
                        ui.horizontal(|ui| {
                            ui.spacing_mut().item_spacing.x = 2.0;
                            for i in 0..TUTORIAL_STEP_COUNT {
                                let visual_w: f32 = if i == step { 20.0 } else { 7.0 };
                                let hit_w = visual_w.max(13.0);
                                let (dot_rect, dot_resp) =
                                    ui.allocate_exact_size(Vec2::new(hit_w, 18.0), Sense::click());
                                let pill = Rect::from_center_size(
                                    dot_rect.center(),
                                    Vec2::new(visual_w, 5.5),
                                );
                                let col = if i == step {
                                    palette.accent
                                } else if i < step {
                                    Color32::from_rgba_unmultiplied(
                                        palette.accent.r(),
                                        palette.accent.g(),
                                        palette.accent.b(),
                                        120,
                                    )
                                } else if dot_resp.hovered() {
                                    palette.secondary
                                } else {
                                    palette.strong_border
                                };
                                ui.painter().rect_filled(pill, CornerRadius::same(3), col);
                                if dot_resp.has_focus() {
                                    ui.painter().rect_stroke(
                                        pill.expand(2.5),
                                        CornerRadius::same(4),
                                        Stroke::new(1.4_f32, palette.accent),
                                        StrokeKind::Outside,
                                    );
                                }
                                let step_tip = format!("{}. {}", i + 1, step_header_copy(i, lang).0);
                                if dot_resp
                                    .on_hover_cursor(egui::CursorIcon::PointingHand)
                                    .on_hover_text(step_tip)
                                    .clicked()
                                    && i != step
                                {
                                    nav_step = Some(i);
                                }
                            }
                        });

                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if draw_close_button(ui, palette).clicked() {
                                action_close = true;
                            }
                        });
                    });

                    // Step Icon + Title
                    let (title, lead) = step_header_copy(step, lang);
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 10.0;
                        let (icon_box, _) =
                            ui.allocate_exact_size(Vec2::splat(32.0), Sense::hover());
                        let (b_fill, b_stroke, b_fg) = if step == TUTORIAL_STEP_COUNT - 1 {
                            (palette.success_bg, palette.success_border, palette.status_ok)
                        } else {
                            (
                                palette.active,
                                Color32::from_rgba_unmultiplied(
                                    palette.accent.r(),
                                    palette.accent.g(),
                                    palette.accent.b(),
                                    72,
                                ),
                                palette.accent,
                            )
                        };
                        ui.painter().rect(
                            icon_box,
                            CornerRadius::same(R_CONTAINER),
                            b_fill,
                            Stroke::new(1.0_f32, b_stroke),
                            StrokeKind::Inside,
                        );
                        if step == TUTORIAL_STEP_COUNT - 1 {
                            // Crisp vector checkmark for final step
                            let c = icon_box.center();
                            let st = Stroke::new(2.1_f32, b_fg);
                            ui.painter().line_segment(
                                [Pos2::new(c.x - 5.2, c.y + 0.3), Pos2::new(c.x - 1.2, c.y + 4.3)],
                                st,
                            );
                            ui.painter().line_segment(
                                [Pos2::new(c.x - 1.2, c.y + 4.3), Pos2::new(c.x + 5.8, c.y - 4.0)],
                                st,
                            );
                        } else {
                            draw_nav_icon_scaled(
                                ui.painter(),
                                icon_box.center(),
                                step_icon(step),
                                b_fg,
                                true,
                                1.05,
                            );
                        }
                        ui.label(text_semibold(title, 16.0, palette.text));
                    });

                    ui.add(
                        egui::Label::new(
                            RichText::new(lead).size(12.6).color(palette.secondary),
                        )
                        .wrap(),
                    );

                    // Step-specific structured tips container
                    egui::Frame::new()
                        .fill(pod_fill)
                        .stroke(Stroke::new(1.0_f32, palette.border))
                        .corner_radius(CornerRadius::same(R_CONTAINER))
                        .inner_margin(egui::Margin::symmetric(12, 10))
                        .show(ui, |ui| {
                            let body_w = (inner_w - 24.0).max(200.0);
                            ui.set_width(body_w);
                            ui.set_max_width(body_w);
                            ui.spacing_mut().item_spacing.y = 7.0;
                            match step {
                                0 => {
                                    tutorial_bullet(
                                        ui,
                                        palette,
                                        lang.t("Паблик Сурв", "Public Surv"),
                                        lang.t(
                                            "Карта, Перки тиммейтов, DS (60с), Pablo и трекер Порч.",
                                            "Map, Teammate Perks, DS (60s), Pablo & Hex tracker.",
                                        ),
                                        None,
                                    );
                                    tutorial_bullet(
                                        ui,
                                        palette,
                                        lang.t("Паблик Киллер", "Public Killer"),
                                        lang.t(
                                            "Карта, DS, Винстрик и Прицел без лишних окон.",
                                            "Map, DS, Winstreak & Crosshair without extra clutter.",
                                        ),
                                        None,
                                    );
                                    tutorial_bullet(
                                        ui,
                                        palette,
                                        "1v1",
                                        lang.t(
                                            "1v1-таймер и карта коллаутов без лишних паблик-оверлеев.",
                                            "1v1 duel timer & Map callouts without public match clutter.",
                                        ),
                                        None,
                                    );
                                    tutorial_bullet(
                                        ui,
                                        palette,
                                        lang.t("Быстрый сброс и смена", "Quick Reset & Hotkey"),
                                        lang.t(
                                            "ПКМ дважды сбрасывает профиль. Хоткей переключает режимы прямо в DBD.",
                                            "Double right-click resets a profile. The hotkey cycles modes directly in DBD.",
                                        ),
                                        hk_profile.as_deref(),
                                    );
                                }
                                1 => {
                                    tutorial_bullet(
                                        ui,
                                        palette,
                                        lang.t("Редактор HUD", "HUD Editor"),
                                        lang.t(
                                            "Показывает все оверлеи сразу: ЛКМ двигает с умным выравниванием (Alt — без привязки), ПКМ включает или выключает.",
                                            "Shows all overlays at once: LMB drags with smart guides (hold Alt for free move), RMB toggles ON/OFF.",
                                        ),
                                        None,
                                    );
                                    tutorial_bullet(
                                        ui,
                                        palette,
                                        lang.t("Позиции", "Move HUD"),
                                        lang.t(
                                            "Разблокирует только активные оверлеи прямо поверх игры — тоже с умным выравниванием.",
                                            "Unlocks active overlays directly over DBD with the same smart alignment guides.",
                                        ),
                                        hk_edit.as_deref(),
                                    );
                                    tutorial_bullet(
                                        ui,
                                        palette,
                                        lang.t("Только DBD и OBS", "DBD Only & OBS"),
                                        lang.t(
                                            "«Только DBD» рекомендуется включить — оверлеи сами скрываются вне игры. Кнопка OBS скрывает их от записи и Discord.",
                                            "Keeping 'DBD Only' ON is recommended so overlays auto-hide outside the game. OBS hides them from capture & Discord.",
                                        ),
                                        None,
                                    );
                                }
                                2 => {
                                    tutorial_bullet(
                                        ui,
                                        palette,
                                        lang.t("Автоматизация", "Automation"),
                                        lang.t(
                                            "Auto Bloodweb, автодетект карты и Pablo (авто-чейз + Порчи) работают сами.",
                                            "Auto Bloodweb, OCR Map detection, and Pablo (auto-chase + Hexes) run hands-free.",
                                        ),
                                        None,
                                    );
                                    tutorial_bullet(
                                        ui,
                                        palette,
                                        lang.t("Карта и коллауты", "Map & Callouts"),
                                        lang.t(
                                            "Автодетект карты через OCR, поворот и смена авторов схем.",
                                            "Automatic OCR map detection, rotation, and map creator switching.",
                                        ),
                                        hk_map_toggle.as_deref(),
                                    );
                                    tutorial_bullet(
                                        ui,
                                        palette,
                                        lang.t("Игровые модули", "Game Modules"),
                                        lang.t(
                                            "Decisive Strike, Перки по Tab, SWF Пати, 1v1-таймер, Винстрик и Прицел.",
                                            "Decisive Strike, Tab Perks, SWF Party, 1v1 Timer, Winstreak & Crosshair.",
                                        ),
                                        None,
                                    );
                                    tutorial_bullet(
                                        ui,
                                        palette,
                                        lang.t("Зелёная точка", "Green Indicator"),
                                        lang.t(
                                            "Сразу показывает, какие оверлеи или комнаты SWF включены сейчас.",
                                            "Shows at a glance which overlays or SWF rooms are currently active.",
                                        ),
                                        None,
                                    );
                                }
                                3 => {
                                    tutorial_bullet(
                                        ui,
                                        palette,
                                        lang.t("Очередь приоритетов", "Priority Queue"),
                                        lang.t(
                                            "Добавляйте нужные предметы/аддоны и меняйте порядок простым перетаскиванием.",
                                            "Add target items/add-ons and drag rows to reorder priority.",
                                        ),
                                        None,
                                    );
                                    tutorial_bullet(
                                        ui,
                                        palette,
                                        lang.t("Старт / Пауза", "Start / Pause"),
                                        lang.t(
                                            "Откройте Кровавую Паутину в DBD и запустите автопрокачку кнопкой или хоткеем.",
                                            "Open the Bloodweb in DBD and start auto-leveling with the button or hotkey.",
                                        ),
                                        hk_bw_start.as_deref(),
                                    );
                                    tutorial_bullet(
                                        ui,
                                        palette,
                                        lang.t("Безопасный стоп", "Safe Stop"),
                                        lang.t(
                                            "Движение мыши останавливает клики само, а экстренный стоп срабатывает мгновенно.",
                                            "Moving your mouse stops clicks automatically, and emergency stop triggers instantly.",
                                        ),
                                        hk_bw_stop.as_deref(),
                                    );
                                    tutorial_bullet(
                                        ui,
                                        palette,
                                        lang.t("Права администратора", "Administrator Rights"),
                                        lang.t(
                                            "Обычный запуск работает сам. Если DBD запущена от администратора — нажми «Запустить от администратора» прямо во вкладке Auto Bloodweb.",
                                            "Standard launch works automatically. If DBD runs as Admin, click 'Relaunch as Admin' right inside Auto Bloodweb.",
                                        ),
                                        None,
                                    );
                                }
                                4 => {
                                    tutorial_bullet(
                                        ui,
                                        palette,
                                        lang.t("Режим окна DBD", "DBD Display Mode"),
                                        lang.t(
                                            "Поддерживается Fullscreen (Exclusive с оптимизацией Windows) и Borderless — стабильный захват DXGI и ReShade.",
                                            "Supports Fullscreen (Exclusive with Windows Fullscreen Optimizations) and Borderless with DXGI capture & ReShade.",
                                        ),
                                        None,
                                    );
                                    tutorial_bullet(
                                        ui,
                                        palette,
                                        lang.t("Автокалибровка HUD и UI", "HUD & UI Auto-Calibration"),
                                        lang.t(
                                            "При первом запуске масштаб подтягивается из GameUserSettings.ini автоматически. Обновить его в любой момент можно кнопкой «Синхронизировать» в «Настройках».",
                                            "Scales auto-sync from GameUserSettings.ini on first launch. Click 'Sync from DBD' in Settings anytime to refresh.",
                                        ),
                                        None,
                                    );
                                    tutorial_bullet(
                                        ui,
                                        palette,
                                        lang.t("4:3, полосы и тема", "4:3, Bars & Theme"),
                                        lang.t(
                                            "Для растянутых разрешений выберите режим в «Разрешение и область игры». Там же темы Google UI / Liquid Glass и ярлык.",
                                            "For stretched/letterboxed screens, pick a mode in Game Resolution & Viewport. Themes and Desktop Shortcut are here too.",
                                        ),
                                        None,
                                    );
                                }
                                _ => {
                                    tutorial_bullet_with_badge(
                                        ui,
                                        palette,
                                        lang.t("Рекомендованные настройки", "Recommended Settings"),
                                        lang.t("Рекомендуется", "Recommended"),
                                        lang.t(
                                            "Подпись рядом с ключевыми авто-функциями подсказывает, какие параметры стоит оставить включёнными. Её можно отключить в «Настройках».",
                                            "The label beside key auto-features shows which options to keep enabled. You can disable recommendations anytime in Settings.",
                                        ),
                                    );
                                    tutorial_bullet(
                                        ui,
                                        palette,
                                        lang.t("Попробуйте Редактор HUD", "Try HUD Editor"),
                                        lang.t(
                                            "Нажмите кнопку ниже, чтобы сразу расставить оверлеи с умным выравниванием под свой монитор.",
                                            "Click below to position and align all overlays on your monitor right away.",
                                        ),
                                        None,
                                    );
                                    tutorial_bullet(
                                        ui,
                                        palette,
                                        lang.t("Повторить в любой момент", "Replay Anytime"),
                                        lang.t(
                                            "Это обучение всегда доступно в «Настройки и бинды» → «Обучение по оверлею».",
                                            "You can relaunch this tour anytime in Settings & Binds → Overlay Tutorial.",
                                        ),
                                        None,
                                    );
                                }
                            }
                        });

                    // Footer navigation buttons
                    ui.horizontal(|ui| {
                        if step > 0 {
                            if secondary_button(
                                ui,
                                lang.t("Назад", "Back"),
                                Vec2::new(82.0, 31.0),
                            )
                            .clicked()
                            {
                                nav_step = Some(step - 1);
                            }
                        } else if secondary_button(
                            ui,
                            lang.t("Пропустить", "Skip"),
                            Vec2::new(98.0, 31.0),
                        )
                        .clicked()
                        {
                            action_close = true;
                        }

                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            ui.spacing_mut().item_spacing.x = 8.0;
                            if step + 1 < TUTORIAL_STEP_COUNT {
                                if primary_button(
                                    ui,
                                    lang.t("Далее", "Next"),
                                    Vec2::new(104.0, 31.0),
                                )
                                .clicked()
                                {
                                    nav_step = Some(step + 1);
                                }
                            } else {
                                if primary_button(
                                    ui,
                                    lang.t("Готово", "Finish"),
                                    Vec2::new(100.0, 31.0),
                                )
                                .clicked()
                                {
                                    action_close = true;
                                }
                                if secondary_button(
                                    ui,
                                    lang.t("Открыть Редактор HUD", "Open HUD Editor"),
                                    Vec2::new(158.0, 31.0),
                                )
                                .clicked()
                                {
                                    action_open_studio = true;
                                }
                            }
                        });
                    });
                });

            if let Some(slot) = glass_slot {
                if ui.is_rect_visible(card.response.rect) {
                    ui.painter().set(
                        slot,
                        crate::ui_kit::glass_surface(ui, card.response.rect, radius),
                    );
                }
            }

            // Draw subtle directional callout beak pointing toward the highlighted element.
            if let Some((side, target_pt)) = beak {
                paint_callout_beak(
                    ui.painter(),
                    card.response.rect,
                    side,
                    target_pt,
                    card_fill,
                    card_stroke,
                );
            }
        });

        let measured = area_resp.response.rect.size();
        let prev_measured = self
            .tutorial
            .last_card_size
            .filter(|(s, l, _)| *s == step && *l == lang)
            .map(|(_, _, sz)| sz);
        self.tutorial.last_card_size = Some((step, lang, measured));
        if prev_measured.is_none_or(|p| (p.y - measured.y).abs() > 2.0) {
            ctx.request_repaint();
        }

        if palette.glass {
            let r = area_resp.response.rect;
            let p = ctx.pixels_per_point();
            crate::glass_scene::plate(
                r.left() * p,
                r.top() * p,
                r.width() * p,
                r.height() * p,
                radius * p,
            );
        }

        if action_open_studio {
            self.finish_tutorial(ctx, palette.glass, true);
        } else if action_close {
            self.finish_tutorial(ctx, palette.glass, false);
        } else if let Some(next_step) = nav_step {
            ctx.memory_mut(|m| m.stop_text_input());
            self.tutorial.enter_step(next_step);
            self.sync_tutorial_step_tab(ctx, next_step, palette.glass);
            ctx.request_repaint();
        }
    }
}

fn step_header_copy(step: usize, lang: UiLang) -> (&'static str, &'static str) {
    match step {
        0 => (
            lang.t("Профили режимов в 1 клик", "One-Click Mode Profiles"),
            lang.t(
                "Быстро меняйте наборы оверлеев под текущую роль. Все правки позиций и настроек сохраняются отдельно для каждого профиля.",
                "Switch overlay presets for your current role in one click. Every layout and toggle change is auto-saved per profile.",
            ),
        ),
        1 => (
            lang.t("Управление HUD и скрытие от OBS", "HUD Layout & OBS Controls"),
            lang.t(
                "Все глобальные переключатели всегда под рукой в верхней панели:",
                "Global overlay controls stay within reach right in the top command bar:",
            ),
        ),
        2 => (
            lang.t("Навигация по модулям", "Module Navigation"),
            lang.t(
                "Слева собраны все инструменты оверлея, а рядом с активными вкладками загорается живой индикатор.",
                "All overlay tools are grouped on the left, with a live status dot on active tabs.",
            ),
        ),
        3 => (
            lang.t("Auto Bloodweb", "Auto Bloodweb"),
            lang.t(
                "Автоматическая прокачка Кровавой Паутины по вашему списку приоритетов с защитой от лишних кликов.",
                "Automatic Bloodweb leveling following your custom priority queue with built-in click safety.",
            ),
        ),
        4 => (
            lang.t("Статус DBD и калибровка экрана", "DBD Status & Screen Calibration"),
            lang.t(
                "Карточка внизу слева показывает подключение к DBD и режим захвата. Для точной работы всех детекторов:",
                "The bottom-left card shows live DBD status and capture mode. For accurate detection:",
            ),
        ),
        _ => (
            lang.t("Готово к игре!", "You're Ready to Play!"),
            lang.t(
                "Основные инструменты настроены и готовы к работе. Осталось лишь при желании расставить оверлеи на экране.",
                "Everything is ready to go. Position your overlays anytime or jump straight into your next match.",
            ),
        ),
    }
}

fn tutorial_card_chrome(palette: UiPalette) -> (Color32, Stroke) {
    if palette.glass {
        (
            Color32::from_rgba_unmultiplied(15, 19, 27, 238),
            Stroke::new(1.0_f32, Color32::from_rgba_unmultiplied(204, 222, 248, 58)),
        )
    } else {
        (
            palette.card,
            Stroke::new(1.0_f32, palette.strong_border),
        )
    }
}

fn tutorial_pod_fill(palette: UiPalette) -> Color32 {
    if palette.glass {
        Color32::from_rgba_unmultiplied(10, 13, 19, 172)
    } else {
        palette.track
    }
}

fn draw_close_button(ui: &mut egui::Ui, palette: UiPalette) -> egui::Response {
    let (close_rect, close_resp) = ui.allocate_exact_size(Vec2::splat(26.0), Sense::click());
    if close_resp.hovered() {
        ui.painter()
            .rect_filled(close_rect, CornerRadius::same(R_CONTROL), palette.hover);
    }
    if close_resp.has_focus() {
        ui.painter().rect_stroke(
            close_rect,
            CornerRadius::same(R_CONTROL),
            Stroke::new(1.5_f32, palette.accent),
            StrokeKind::Inside,
        );
    }
    let cc = close_rect.center();
    let col = if close_resp.hovered() || close_resp.has_focus() {
        palette.text
    } else {
        palette.muted
    };
    ui.painter().line_segment(
        [Pos2::new(cc.x - 4.0, cc.y - 4.0), Pos2::new(cc.x + 4.0, cc.y + 4.0)],
        Stroke::new(1.5_f32, col),
    );
    ui.painter().line_segment(
        [Pos2::new(cc.x + 4.0, cc.y - 4.0), Pos2::new(cc.x - 4.0, cc.y + 4.0)],
        Stroke::new(1.5_f32, col),
    );
    close_resp.on_hover_cursor(egui::CursorIcon::PointingHand)
}

fn tutorial_bullet(
    ui: &mut egui::Ui,
    palette: UiPalette,
    lead: &str,
    body: &str,
    hotkey: Option<&str>,
) {
    tutorial_bullet_inner(ui, palette, lead, body, hotkey, None);
}

fn tutorial_bullet_with_badge(
    ui: &mut egui::Ui,
    palette: UiPalette,
    lead: &str,
    badge: &str,
    body: &str,
) {
    tutorial_bullet_inner(ui, palette, lead, body, None, Some(badge));
}

fn tutorial_bullet_inner(
    ui: &mut egui::Ui,
    palette: UiPalette,
    lead: &str,
    body: &str,
    hotkey: Option<&str>,
    badge: Option<&str>,
) {
    let max_w = ui.available_width().max(140.0);
    ui.horizontal_top(|ui| {
        ui.set_max_width(max_w);
        ui.spacing_mut().item_spacing.x = 8.0;
        let (dot_r, _) = ui.allocate_exact_size(Vec2::new(8.0, 16.0), Sense::hover());
        ui.painter()
            .circle_filled(Pos2::new(dot_r.center().x, dot_r.top() + 8.0), 2.5, palette.accent);
        ui.vertical(|ui| {
            ui.set_max_width((max_w - 16.0).max(120.0));
            ui.spacing_mut().item_spacing.y = 2.0;
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing.x = 6.0;
                ui.label(text_semibold(lead, 12.2, palette.text));
                if let Some(b) = badge {
                    recommended_badge(ui, b);
                }
                if let Some(hk) = hotkey {
                    kbd(ui, hk);
                }
            });
            ui.add(
                egui::Label::new(RichText::new(body).size(11.8).color(palette.secondary)).wrap(),
            );
        });
    });
}

fn paint_spotlight_scrim(
    painter: &egui::Painter,
    screen: Rect,
    spotlight: Option<Rect>,
    palette: UiPalette,
) {
    let scrim_col = if palette.glass {
        Color32::from_rgba_unmultiplied(6, 9, 15, 148)
    } else {
        Color32::from_rgba_unmultiplied(6, 8, 12, 178)
    };
    let Some(hole) = spotlight else {
        painter.rect_filled(screen, CornerRadius::ZERO, scrim_col);
        return;
    };
    // 4-band cutout around the spotlighted UI anchor so it stays bright and sharp.
    let top = Rect::from_min_max(screen.min, Pos2::new(screen.right(), hole.top()));
    let bottom = Rect::from_min_max(Pos2::new(screen.left(), hole.bottom()), screen.max);
    let left = Rect::from_min_max(
        Pos2::new(screen.left(), hole.top()),
        Pos2::new(hole.left(), hole.bottom()),
    );
    let right = Rect::from_min_max(
        Pos2::new(hole.right(), hole.top()),
        Pos2::new(screen.right(), hole.bottom()),
    );
    for band in [top, bottom, left, right] {
        if band.width() > 0.5 && band.height() > 0.5 {
            painter.rect_filled(band, CornerRadius::ZERO, scrim_col);
        }
    }
    // Calm outer glow + crisp accent border around the spotlight cutout.
    let halo = Color32::from_rgba_unmultiplied(
        palette.accent.r(),
        palette.accent.g(),
        palette.accent.b(),
        42,
    );
    let ring = Color32::from_rgba_unmultiplied(
        palette.accent.r(),
        palette.accent.g(),
        palette.accent.b(),
        228,
    );
    painter.rect_stroke(
        hole.expand(1.5),
        CornerRadius::same(R_CARD + 2),
        Stroke::new(3.0_f32, halo),
        StrokeKind::Outside,
    );
    painter.rect_stroke(
        hole,
        CornerRadius::same(R_CARD),
        Stroke::new(1.6_f32, ring),
        StrokeKind::Outside,
    );
}

fn paint_callout_beak(
    painter: &egui::Painter,
    card: Rect,
    side: BeakSide,
    target: Pos2,
    fill: Color32,
    stroke: Stroke,
) {
    let half = 7.0;
    let depth = 7.5;
    // Extend base 1.5px past the 1px card outline so the beak merges cleanly with the card body.
    let bridge = 1.5;
    match side {
        BeakSide::Top => {
            if card.top() < target.y + 4.0 {
                return;
            }
            let cx = target
                .x
                .clamp(card.left() + 26.0, (card.right() - 26.0).max(card.left() + 26.0));
            let tip = Pos2::new(cx, card.top() - depth);
            let bl = Pos2::new(cx - half, card.top());
            let br = Pos2::new(cx + half, card.top());
            let bl_in = Pos2::new(cx - half + 0.8, card.top() + bridge);
            let br_in = Pos2::new(cx + half - 0.8, card.top() + bridge);
            painter.add(egui::Shape::convex_polygon(
                vec![tip, br, br_in, bl_in, bl],
                fill,
                Stroke::NONE,
            ));
            painter.line_segment([bl, tip], stroke);
            painter.line_segment([tip, br], stroke);
        }
        BeakSide::Left => {
            if card.left() < target.x + 4.0 {
                return;
            }
            let cy = target
                .y
                .clamp(card.top() + 26.0, (card.bottom() - 26.0).max(card.top() + 26.0));
            let tip = Pos2::new(card.left() - depth, cy);
            let bt = Pos2::new(card.left(), cy - half);
            let bb = Pos2::new(card.left(), cy + half);
            let bt_in = Pos2::new(card.left() + bridge, cy - half + 0.8);
            let bb_in = Pos2::new(card.left() + bridge, cy + half - 0.8);
            painter.add(egui::Shape::convex_polygon(
                vec![tip, bt, bt_in, bb_in, bb],
                fill,
                Stroke::NONE,
            ));
            painter.line_segment([bt, tip], stroke);
            painter.line_segment([tip, bb], stroke);
        }
    }
}
