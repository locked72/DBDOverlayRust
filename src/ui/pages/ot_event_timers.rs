use crate::overlay_tools::{
    effective_builtin_duration, format_countdown_digits, render_event_timers_overlay,
    BuiltinEventTimerId,
};
use crate::ui::*;

const CUSTOM_ACCENT_PRESETS: &[(&str, [u8; 3])] = &[
    ("Orchid", [192, 118, 249]),
    ("Rose", [251, 122, 184]),
    ("Sky", [95, 173, 255]),
    ("Emerald", [62, 222, 132]),
    ("Gold", [250, 204, 52]),
    ("Crimson", [244, 72, 94]),
];

#[derive(Clone)]
struct CustomTimerDraft {
    name: String,
    sec: i32,
    end_text: String,
    rgb: [u8; 3],
}

impl Default for CustomTimerDraft {
    fn default() -> Self {
        Self {
            name: String::new(),
            sec: 60,
            end_text: "TIME UP".into(),
            rgb: [192, 118, 249],
        }
    }
}

impl DbdSuiteApp {
    pub(in crate::ui) fn ui_ot_event_timers(&mut self, ui: &mut egui::Ui) {
        let palette = ui_palette(ui);
        let lang = current_lang(ui.ctx());
        let now = Instant::now();
        let mut changed = false;
        let mut open_hud_editor = false;
        let draft_id = egui::Id::new("ot_custom_timer_draft");
        let mut draft: CustomTimerDraft = ui.ctx().data(|d| d.get_temp(draft_id)).unwrap_or_default();

        {
            let mut s = self.shared.write_or_recover();
            s.event_timers.prune_expired(now);
            let locked = !s.any_edit_mode();
            let hero = overlay_tools_hero_card(
                ui,
                lang.t("ТАЙМЕРЫ СОБЫТИЙ", "EVENT TIMERS"),
                None,
                Some((&mut s.cfg.ot_suite.event_timers.pos.scale, 50..=200)),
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

            // Live HUD Preview (ticks automatically while any timer is active)
            let any_live = s.event_timers.any_active(now);
            if any_live {
                ui.ctx().request_repaint_after(Duration::from_millis(110));
            }
            let sig = s.event_timers.render_signature(&s.cfg, now, true);
            let hint = if any_live {
                Some(lang.t("активные таймеры", "live countdown"))
            } else {
                Some(lang.t("образец всех 3 архетипов", "live archetypes preview"))
            };
            super::overlay_preview::draw_custom_pixmap_preview(
                ui,
                palette,
                lang,
                "ot_event_timers_preview",
                216.0,
                hint,
                sig,
                || {
                    let mut pcfg = s.cfg.clone();
                    pcfg.ot_suite.event_timers.pos.scale = 90;
                    render_event_timers_overlay(&pcfg, &s.event_timers, now, true)
                        .unwrap_or_else(|| tiny_skia::Pixmap::new(64, 64).unwrap())
                },
            );
            ui.add_space(12.0);

            // Global bar: Enable + Demo Trio + Stop All + Opacity
            settings_group(ui, |ui| {
                changed |= setting_toggle_row(
                    ui,
                    lang.t("Показать оверлей таймеров событий", "Enable Event Timers Overlay"),
                    Some(lang.t(
                        "14 встроенных DBD-таймеров (ромбы, полосы, медальон) + свои отсчёты от 1с до 1ч",
                        "14 built-in DBD timers (diamonds, bars, medallion) + custom 1s–1h countdowns",
                    )),
                    None,
                    &mut s.cfg.ot_suite.event_timers.pos.enabled,
                );
                row_divider(ui);
                setting_row(ui, lang.t("Непрозрачность", "Opacity"), None, None, |ui| {
                    changed |= clean_slider(
                        ui,
                        &mut s.cfg.ot_suite.event_timers.pos.opacity,
                        25..=100,
                        "%",
                        150.0,
                    );
                });
                row_divider(ui);
                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing = Vec2::new(8.0, 6.0);
                    if primary_button(
                        ui,
                        lang.t("▶ Запустить демо (3 стиля)", "▶ Start Demo Trio"),
                        Vec2::new(0.0, 28.0),
                    )
                    .clicked()
                    {
                        s.cfg.ot_suite.event_timers.pos.enabled = true;
                        for id in [
                            BuiltinEventTimerId::BorrowedTime,
                            BuiltinEventTimerId::DecisiveStrike,
                            BuiltinEventTimerId::HookStage,
                            BuiltinEventTimerId::OniBloodFury,
                            BuiltinEventTimerId::Wiggle,
                        ] {
                            s.cfg.ot_suite.event_timers.slot_mut(id).enabled = true;
                            let d = effective_builtin_duration(&s.cfg, id);
                            s.event_timers.start_builtin(id, d, now);
                        }
                        s.overlays_dirty = true;
                        changed = true;
                    }
                    if ot_outlined_button(
                        ui,
                        lang.t("■ Остановить все", "■ Stop All"),
                        Vec2::new(0.0, 28.0),
                    )
                    .clicked()
                    {
                        s.event_timers.stop_all();
                        s.overlays_dirty = true;
                    }
                    let oni_deduct = s.cfg.ot_suite.event_timers.oni_down_deduct_sec;
                    if ot_outlined_button(
                        ui,
                        &format!(
                            "{} (-{oni_deduct}s)",
                            lang.t("Они: Нокдаун", "Oni: Down Deduct")
                        ),
                        Vec2::new(0.0, 28.0),
                    )
                    .clicked()
                    {
                        if s.event_timers.deduct_oni_down(oni_deduct, now) {
                            s.overlays_dirty = true;
                        }
                    }
                });
            });

            ui.add_space(12.0);
            section_label(
                ui,
                lang.t("ПОЛОСЫ И МЕДАЛЬОН (HOOK · ONI · WIGGLE)", "BARS & MEDALLION (HOOK · ONI · WIGGLE)"),
            );
            settings_group(ui, |ui| {
                // Oni Add-on bonus selector (+6s / +8s / +10s) & Down Deduct
                setting_row(
                    ui,
                    lang.t("Аддоны Ярости Они (+6с / +8с / +10с)", "Oni Blood Fury Add-on Ticks"),
                    Some(lang.t(
                        "Добавляет длительность поверх базовых 45с и подсвечивает метки на полосе",
                        "Adds extension over 45s base and highlights add-on ticks on the bar",
                    )),
                    None,
                    |ui| {
                        changed |= compact_segmented(
                            ui,
                            &mut s.cfg.ot_suite.event_timers.oni_addon_bonus_sec,
                            &[("Base 45s", 0), ("+6s", 6), ("+8s", 8), ("+10s", 10)],
                        );
                    },
                );
                row_divider(ui);
                setting_row(
                    ui,
                    lang.t("Списание за нокдаун Они", "Oni Down Deduction"),
                    None,
                    None,
                    |ui| {
                        changed |= ui
                            .add_sized(
                                [82.0, 24.0],
                                egui::DragValue::new(&mut s.cfg.ot_suite.event_timers.oni_down_deduct_sec)
                                    .range(1..=20)
                                    .prefix("-")
                                    .suffix("s"),
                            )
                            .changed();
                    },
                );
                for id in [
                    BuiltinEventTimerId::HookStage,
                    BuiltinEventTimerId::OniBloodFury,
                    BuiltinEventTimerId::Wiggle,
                ] {
                    row_divider(ui);
                    changed |= draw_builtin_timer_row(
                        ui,
                        &mut s,
                        &mut self.editing_hotkey,
                        &mut self.hotkey_just_opened,
                        id,
                        now,
                        palette,
                        lang,
                    );
                }
            });

            ui.add_space(12.0);
            section_label(
                ui,
                lang.t("РОМБЫ ПЕРКОВ И СИЛ (11 ВСТРОЕННЫХ)", "PERK & POWER DIAMONDS (11 BUILT-IN)"),
            );
            settings_group(ui, |ui| {
                let diamonds = [
                    BuiltinEventTimerId::BorrowedTime,
                    BuiltinEventTimerId::DecisiveStrike,
                    BuiltinEventTimerId::OffTheRecord,
                    BuiltinEventTimerId::MadeForThis,
                    BuiltinEventTimerId::Wglf,
                    BuiltinEventTimerId::CorruptIntervention,
                    BuiltinEventTimerId::DragonsGrip,
                    BuiltinEventTimerId::DeadMansSwitch,
                    BuiltinEventTimerId::Bamboozle,
                    BuiltinEventTimerId::Reassurance,
                    BuiltinEventTimerId::Victor,
                ];
                for (i, id) in diamonds.into_iter().enumerate() {
                    if i > 0 {
                        row_divider(ui);
                    }
                    changed |= draw_builtin_timer_row(
                        ui,
                        &mut s,
                        &mut self.editing_hotkey,
                        &mut self.hotkey_just_opened,
                        id,
                        now,
                        palette,
                        lang,
                    );
                }
            });

            ui.add_space(12.0);
            section_label(
                ui,
                lang.t("СВОИ ОБРАТНЫЕ ОТСЧЁТЫ (1С – 1Ч)", "CUSTOM COUNTDOWNS (1S – 1H)"),
            );
            settings_group(ui, |ui| {
                ot_subcard(ui, |ui| {
                    ui.spacing_mut().item_spacing.y = 8.0;
                    ui.label(text_semibold(
                        lang.t("Создать новый таймер (1–3600 сек)", "Create New Countdown (1–3600s)"),
                        12.0,
                        Color32::WHITE,
                    ));
                    ui.horizontal_wrapped(|ui| {
                        ui.spacing_mut().item_spacing = Vec2::new(8.0, 6.0);
                        ui.add(
                            egui::TextEdit::singleline(&mut draft.name)
                                .hint_text(lang.t("Название (напр. Генраш)", "Name (e.g. Gate 99%)"))
                                .desired_width(172.0),
                        );
                        ui.add_sized(
                            [86.0, 26.0],
                            egui::DragValue::new(&mut draft.sec)
                                .range(1..=3600)
                                .suffix("s"),
                        );
                        for &(lbl, secs) in &[("30s", 30), ("60s", 60), ("5m", 300), ("15m", 900), ("1h", 3600)] {
                            if filter_chip(ui, draft.sec == secs, lbl).clicked() {
                                draft.sec = secs;
                            }
                        }
                    });
                    ui.horizontal_wrapped(|ui| {
                        ui.spacing_mut().item_spacing = Vec2::new(8.0, 6.0);
                        ui.add(
                            egui::TextEdit::singleline(&mut draft.end_text)
                                .char_limit(40)
                                .hint_text(lang.t("Текст в конце (до 40 симв.)", "End text (<=40 chars)"))
                                .desired_width(196.0),
                        );
                        for &(name, rgb) in CUSTOM_ACCENT_PRESETS {
                            let sel = draft.rgb == rgb;
                            let (r, resp) = ui.allocate_exact_size(Vec2::splat(20.0), egui::Sense::click());
                            if ui.is_rect_visible(r) {
                                let col = Color32::from_rgb(rgb[0], rgb[1], rgb[2]);
                                ui.painter().rect_filled(r.shrink(2.0), CornerRadius::same(5), col);
                                if sel {
                                    ui.painter().rect_stroke(
                                        r,
                                        CornerRadius::same(6),
                                        Stroke::new(1.8_f32, Color32::WHITE),
                                        egui::StrokeKind::Inside,
                                    );
                                }
                            }
                            if resp
                                .on_hover_cursor(egui::CursorIcon::PointingHand)
                                .on_hover_text(name)
                                .clicked()
                            {
                                draft.rgb = rgb;
                            }
                        }
                        if primary_button(
                            ui,
                            lang.t("+ Добавить таймер", "+ Add Timer"),
                            Vec2::new(0.0, 26.0),
                        )
                        .clicked()
                        {
                            let new_id = s.cfg.ot_suite.event_timers.add_custom(
                                draft.name.clone(),
                                draft.sec,
                                draft.rgb,
                                draft.end_text.clone(),
                            );
                            if let Some(c) = s
                                .cfg
                                .ot_suite
                                .event_timers
                                .custom
                                .iter()
                                .find(|c| c.id == new_id)
                                .cloned()
                            {
                                s.cfg.ot_suite.event_timers.pos.enabled = true;
                                s.event_timers.start_custom(
                                    c.id,
                                    c.duration_sec,
                                    !c.end_text.trim().is_empty(),
                                    now,
                                );
                            }
                            draft.name.clear();
                            s.overlays_dirty = true;
                            changed = true;
                        }
                    });
                });

                let mut delete_id: Option<u64> = None;
                let mut toggle_run_idx: Option<usize> = None;
                for idx in 0..s.cfg.ot_suite.event_timers.custom.len() {
                    row_divider(ui);
                    let cid = s.cfg.ot_suite.event_timers.custom[idx].id;
                    let live = s.event_timers.custom_state(cid, now);
                    let c = &mut s.cfg.ot_suite.event_timers.custom[idx];
                    let row_w = ui.available_width();
                    ui.allocate_ui_with_layout(
                        Vec2::new(row_w, 28.0),
                        egui::Layout::left_to_right(egui::Align::Center),
                        |ui| {
                            ui.spacing_mut().item_spacing.x = 6.0;
                            changed |= toggle_switch(ui, &mut c.enabled).changed();
                            let (dot_r, _) = ui.allocate_exact_size(Vec2::splat(10.0), egui::Sense::hover());
                            ui.painter().circle_filled(
                                dot_r.center(),
                                4.0,
                                Color32::from_rgb(c.accent_rgb[0], c.accent_rgb[1], c.accent_rgb[2]),
                            );
                            let name_w = (row_w - 436.0).clamp(88.0, 150.0);
                            changed |= ui
                                .add(egui::TextEdit::singleline(&mut c.name).desired_width(name_w))
                                .changed();
                            let end_w = (row_w - 436.0 - name_w + 90.0).clamp(64.0, 110.0);
                            changed |= ui
                                .add(
                                    egui::TextEdit::singleline(&mut c.end_text)
                                        .char_limit(40)
                                        .hint_text(lang.t("Финал", "End text"))
                                        .desired_width(end_w),
                                )
                                .changed();

                            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                ui.spacing_mut().item_spacing.x = 6.0;
                                if danger_button(ui, "×", Vec2::new(26.0, 24.0)).clicked() {
                                    delete_id = Some(cid);
                                }
                                let btn_lbl = if let Some((rem, _, _, done)) = live {
                                    if done {
                                        lang.t("■ Готово", "■ Done").to_owned()
                                    } else {
                                        format!("■ {}", format_countdown_digits(rem, true))
                                    }
                                } else {
                                    lang.t("▶ Старт", "▶ Start").to_owned()
                                };
                                if ot_outlined_button(ui, &btn_lbl, Vec2::new(78.0, 24.0)).clicked() {
                                    toggle_run_idx = Some(idx);
                                }
                                let hk_key = format!("ot_et_c:{cid}");
                                changed |= draw_ot_hotkey_recorder(
                                    ui,
                                    &hk_key,
                                    &mut c.hotkey,
                                    &mut self.editing_hotkey,
                                    &mut self.hotkey_just_opened,
                                    palette,
                                    lang,
                                );
                                changed |= ui
                                    .add_sized(
                                        [66.0, 24.0],
                                        egui::DragValue::new(&mut c.duration_sec)
                                            .range(1..=3600)
                                            .suffix("s"),
                                    )
                                    .changed();
                            });
                        },
                    );
                }
                if let Some(idx) = toggle_run_idx {
                    if let Some(c) = s.cfg.ot_suite.event_timers.custom.get(idx).cloned() {
                        if s.event_timers.toggle_custom(&c, now) {
                            if let Some(cm) = s.cfg.ot_suite.event_timers.custom.get_mut(idx) {
                                cm.enabled = true;
                            }
                            s.cfg.ot_suite.event_timers.pos.enabled = true;
                            changed = true;
                        }
                        s.overlays_dirty = true;
                    }
                }
                if let Some(cid) = delete_id {
                    if self.editing_hotkey.as_deref() == Some(format!("ot_et_c:{cid}").as_str()) {
                        self.editing_hotkey = None;
                        self.hotkey_just_opened = false;
                    }
                    s.cfg.ot_suite.event_timers.custom.retain(|c| c.id != cid);
                    s.event_timers.stop_custom(cid);
                    s.overlays_dirty = true;
                    changed = true;
                }
                if s.cfg.ot_suite.event_timers.custom.is_empty() {
                    ui.add_space(4.0);
                    ui.label(
                        RichText::new(lang.t(
                            "Свои таймеры ещё не добавлены — создайте выше от 1с до 3600с (1ч).",
                            "No custom timers yet — add any 1s–3600s (1h) countdown above.",
                        ))
                        .size(11.4)
                        .color(palette.muted),
                    );
                }
            });

            // Keep global hotkey suppression synced while recording any per-timer bind!
            s.hotkey_editing = self.editing_hotkey.is_some();
            if changed {
                s.overlays_dirty = true;
            }
        }
        ui.ctx().data_mut(|d| d.insert_temp(draft_id, draft));

        if open_hud_editor {
            self.toggle_hud_editor(ui.ctx());
        }
        if changed {
            self.mark_dirty();
        }
    }
}

/// Click-to-record + validated per-timer hotkey button (reuses Settings' keyboard + Mouse4/Mouse5 capture
/// and sets `hotkey_editing` so pressing keys never misfires global hotkeys while binding).
fn draw_ot_hotkey_recorder(
    ui: &mut egui::Ui,
    edit_id: &str,
    hotkey: &mut String,
    editing_hotkey: &mut Option<String>,
    hotkey_just_opened: &mut bool,
    palette: UiPalette,
    lang: UiLang,
) -> bool {
    let mut changed = false;
    let is_editing = editing_hotkey.as_deref() == Some(edit_id);
    if is_editing {
        if ui.input(|i| i.key_pressed(egui::Key::Escape)) {
            *editing_hotkey = None;
            *hotkey_just_opened = false;
            return false;
        }
        egui::Frame::new()
            .fill(palette.active)
            .stroke(Stroke::new(1.2_f32, palette.accent))
            .corner_radius(CornerRadius::same(7))
            .inner_margin(egui::Margin::symmetric(8, 3))
            .show(ui, |ui| {
                ui.label(text_medium(
                    lang.t("Клавиша…", "Press key…"),
                    11.0,
                    palette.accent_on_container,
                ));
            });
        if *hotkey_just_opened {
            *hotkey_just_opened = false;
        } else if let Some(captured) = super::settings::capture_hotkey_input(ui.ctx()) {
            *hotkey = captured;
            *editing_hotkey = None;
            *hotkey_just_opened = false;
            changed = true;
        }
        if editing_hotkey.is_some() {
            ui.ctx().request_repaint_after(Duration::from_millis(24));
        }
        if !hotkey.trim().is_empty()
            && ot_outlined_button(ui, "×", Vec2::new(22.0, 24.0))
                .on_hover_text(lang.t("Очистить хоткей", "Clear hotkey"))
                .clicked()
        {
            hotkey.clear();
            *editing_hotkey = None;
            *hotkey_just_opened = false;
            changed = true;
        }
        return changed;
    }

    let trimmed = hotkey.trim();
    let valid = trimmed.is_empty() || KeyCombo::parse(trimmed).is_some();
    let lbl = if trimmed.is_empty() {
        lang.t("Биндить…", "Bind…")
    } else {
        trimmed
    };
    let txt_col = if trimmed.is_empty() {
        palette.muted
    } else if valid {
        palette.text
    } else {
        palette.danger_text
    };
    let stroke_col = if valid {
        palette.border
    } else {
        palette.danger_border
    };
    let tip = if !valid {
        lang.t(
            "Неизвестная клавиша — кликните, чтобы записать заново",
            "Invalid hotkey — click to record a valid key or mouse button",
        )
    } else if trimmed.is_empty() {
        lang.t(
            "Кликните и нажмите клавишу или Mouse4/Mouse5 (Esc — отмена)",
            "Click then press any key or Mouse4/Mouse5 (Esc to cancel)",
        )
    } else {
        lang.t(
            "Кликните, чтобы перезаписать (ПКМ — очистить)",
            "Click to rebind (Right-click to clear)",
        )
    };
    let resp = ui
        .add_sized(
            [94.0, 24.0],
            egui::Button::new(RichText::new(lbl).monospace().size(11.0).color(txt_col))
                .fill(palette.track)
                .stroke(Stroke::new(1.0_f32, stroke_col))
                .corner_radius(CornerRadius::same(7)),
        )
        .on_hover_cursor(egui::CursorIcon::PointingHand)
        .on_hover_text(tip);
    if resp.clicked() {
        *editing_hotkey = Some(edit_id.to_owned());
        *hotkey_just_opened = true;
        ui.ctx().request_repaint();
    } else if resp.secondary_clicked() && !hotkey.is_empty() {
        hotkey.clear();
        changed = true;
    }
    changed
}

#[allow(clippy::too_many_arguments)]
fn draw_builtin_timer_row(
    ui: &mut egui::Ui,
    s: &mut SharedRuntime,
    editing_hotkey: &mut Option<String>,
    hotkey_just_opened: &mut bool,
    id: BuiltinEventTimerId,
    now: Instant,
    palette: UiPalette,
    lang: UiLang,
) -> bool {
    let mut changed = false;
    let live = s.event_timers.remaining_builtin(id, now);
    let accent = id.accent_rgb();
    let eff_dur = effective_builtin_duration(&s.cfg, id);
    let slot = s.cfg.ot_suite.event_timers.slot_mut(id);
    let mut toggle_run = false;

    let row_w = ui.available_width().max(280.0);
    // Right-pinned fixed-width columns (Duration 66 + Bind 94 + Start/Stop 82 + gaps) eliminate zigzag alignment.
    let right_cols_w = 266.0_f32;
    let label_w = (row_w - right_cols_w - 64.0).max(96.0);

    ui.allocate_ui_with_layout(
        Vec2::new(row_w, 28.0),
        egui::Layout::left_to_right(egui::Align::Center),
        |ui| {
            ui.spacing_mut().item_spacing.x = 8.0;
            changed |= toggle_switch(ui, &mut slot.enabled).changed();
            let (dr, _) = ui.allocate_exact_size(Vec2::splat(10.0), egui::Sense::hover());
            ui.painter().circle_filled(
                dr.center(),
                4.0,
                Color32::from_rgb(accent[0], accent[1], accent[2]),
            );
            let full_name = lang.t(id.name_ru(), id.name_en());
            ui.allocate_ui_with_layout(
                Vec2::new(label_w, 24.0),
                egui::Layout::left_to_right(egui::Align::Center),
                |ui| {
                    ui.add(
                        egui::Label::new(text_medium(
                            full_name,
                            12.2,
                            if slot.enabled { Color32::WHITE } else { palette.muted },
                        ))
                        .truncate(),
                    )
                    .on_hover_text(full_name);
                },
            );

            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                ui.spacing_mut().item_spacing.x = 8.0;
                let btn_lbl = if let Some((rem, _, _)) = live {
                    format!("■ {}", format_countdown_digits(rem, true))
                } else {
                    format!("▶ {eff_dur}s")
                };
                if ot_outlined_button(ui, &btn_lbl, Vec2::new(82.0, 24.0)).clicked() {
                    toggle_run = true;
                }
                let hk_key = format!("ot_et_b:{}", id.key());
                changed |= draw_ot_hotkey_recorder(
                    ui,
                    &hk_key,
                    &mut slot.hotkey,
                    editing_hotkey,
                    hotkey_just_opened,
                    palette,
                    lang,
                );
                changed |= ui
                    .add_sized(
                        [66.0, 24.0],
                        egui::DragValue::new(&mut slot.duration_sec)
                            .range(1..=3600)
                            .suffix("s"),
                    )
                    .changed();
            });
        },
    );

    if toggle_run {
        let d = effective_builtin_duration(&s.cfg, id);
        if s.event_timers.toggle_builtin(id, d, now) {
            s.cfg.ot_suite.event_timers.slot_mut(id).enabled = true;
            s.cfg.ot_suite.event_timers.pos.enabled = true;
            changed = true;
        }
        s.overlays_dirty = true;
    }
    changed
}
