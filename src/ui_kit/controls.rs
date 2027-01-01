use std::ops::RangeInclusive;

use eframe::egui;
use egui::emath::GuiRounding;
use egui::{Align, Color32, CornerRadius, Layout, Margin, Pos2, Rect, Response, RichText, Sense, Stroke, StrokeKind, Ui, Vec2};

use super::surfaces::{glass_drop_optical, glass_surface, lerp_color, step_spring, step_spring_unit};
use super::theme::{font_medium, text_medium, ui_palette};
use super::*;

/// Smooth Material 3 Expressive / Apple Liquid Glass / Quiet Graphite compact pill toggle switch
pub fn toggle_switch(ui: &mut Ui, on: &mut bool) -> Response {
    let palette = ui_palette(ui);
    let desired_size = if palette.quiet { Vec2::new(32.0, 18.0) } else { Vec2::new(38.0, 21.0) };
    let (rect, mut response) = ui.allocate_exact_size(desired_size, Sense::click());
    if response.clicked() {
        *on = !*on;
        response.mark_changed();
    }
    response.widget_info(|| egui::WidgetInfo::selected(egui::WidgetType::Checkbox, ui.is_enabled(), *on, ""));

    if ui.is_rect_visible(rect) {
        let how_on = ui.ctx().animate_bool_with_time(response.id, *on, if palette.glass { 0.19 } else { 0.14 });
        let painter = ui.painter();
        let rect = rect.round_to_pixels(painter.pixels_per_point());
        let radius = rect.height() * 0.5;
        let pressed = response.is_pointer_button_down_on();
        let (track, outline, knob) = if palette.glass {
            glass_switch_colors(response.enabled(), response.hovered(), pressed, how_on)
        } else if palette.quiet {
            quiet_switch_colors(response.enabled(), response.hovered(), pressed, how_on)
        } else {
            (
                lerp_color(
                    if response.hovered() { Color32::from_rgb(44, 51, 65) } else { Color32::from_rgb(36, 42, 54) },
                    if response.hovered() { Color32::from_rgb(186, 212, 255) } else { palette.accent },
                    how_on,
                ),
                lerp_color(Color32::from_rgb(84, 94, 114), palette.accent, how_on),
                lerp_color(Color32::from_rgb(142, 152, 172), palette.accent_text, how_on),
            )
        };
        let rounding = CornerRadius::same(radius.round() as u8);
        if palette.glass { crate::glass_scene::control(ui,rect,radius); }
        let edge = Stroke::new(if palette.glass || palette.quiet { 1.0_f32 } else { 1.25_f32 }, outline);
        painter.rect(rect, rounding, track, edge, StrokeKind::Inside);
        if response.has_focus() {
            painter.rect_stroke(rect.expand(2.0), CornerRadius::same(rounding.nw + 2),
                Stroke::new(1.0_f32, palette.accent), StrokeKind::Outside);
        }

        let center_x = egui::lerp((rect.left() + radius)..=(rect.right() - radius), how_on);
        let center = Pos2::new(center_x, rect.center().y);
        // Material 3 Expressive thumb expands smoothly from 5.6px (OFF) to 7.6px (ON);
        // Quiet Graphite uses a crisp, calm 6.5px circular thumb inside the 32×18 track.
        let knob_radius = if palette.glass {
            radius - if pressed { 3.8 } else { 3.0 }
        } else if palette.quiet {
            if pressed { 6.1 } else { 6.5 }
        } else {
            egui::lerp(5.6..=7.6, how_on) + if pressed { 0.8 } else { 0.0 }
        };
        if palette.glass && response.enabled() {
            painter.circle_filled(center + egui::vec2(0.0, 0.75), knob_radius, Color32::from_black_alpha(72));
        }
        if palette.glass && response.enabled() {
            let press = ui.ctx().animate_bool_with_time(response.id.with("drop"), pressed, 0.14);
            let travel = 4.0 * how_on * (1.0 - how_on);
            let lift = (press.max(travel * 1.15)).clamp(0.0, 1.0);
            let size = egui::vec2(
                2.0 * knob_radius + 6.0 * travel + 5.5 * press,
                2.0 * knob_radius - 1.2 * travel + 3.2 * press,
            );
            glass_drop_optical(ui, Rect::from_center_size(center, size), knob, lift);
        } else {
            painter.circle_filled(center, knob_radius, knob);
        }

    }

    response
}

/// Calm jade `#4EC48B` ON / neutral graphite `#25282D` OFF switch colors for Quiet Graphite.
pub(super) fn quiet_switch_colors(enabled: bool, hover: bool, pressed: bool, t: f32) -> (Color32, Color32, Color32) {
    let (off, on, edge_off, knob_off, knob_on) = match (enabled, pressed, hover) {
        (false, _, _) => ([32, 34, 38], [52, 96, 74], [54, 58, 66], [118, 122, 130], [22, 24, 26]),
        (true, true, _) => ([42, 46, 52], [68, 178, 124], [78, 84, 96], [190, 195, 204], [17, 18, 20]),
        (true, false, true) => ([46, 50, 56], [92, 208, 152], [82, 88, 100], [200, 205, 214], [17, 18, 20]),
        (true, false, false) => ([37, 40, 45], [78, 196, 139], [67, 72, 82], [174, 179, 188], [17, 18, 20]),
    };
    let rgb = |[r, g, b]: [u8; 3]| Color32::from_rgb(r, g, b);
    let track = lerp_color(rgb(off), rgb(on), t);
    let outline = lerp_color(rgb(edge_off), rgb(on), t);
    let knob = lerp_color(rgb(knob_off), rgb(knob_on), t);
    (track, outline, knob)
}


/// Resolve switch colors before painting. The knob keeps contrast with the
/// track throughout the animation and does not inherit the global accent fill.
pub(super) fn glass_switch_colors(enabled: bool, hover: bool, pressed: bool, t: f32) -> (Color32, Color32, Color32) {
    let (off, on, edge_off, edge_on, knob) = match (enabled, pressed, hover) {
        (false, _, _) => ([43, 46, 53], [58, 71, 83], [82, 88, 98], [91, 109, 123], [151, 158, 168]),
        (true, true, _) => ([37, 42, 51], [47, 81, 105], [119, 130, 143], [118, 163, 193], [218, 227, 236]),
        (true, false, true) => ([55, 61, 71], [60, 101, 133], [128, 138, 151], [146, 185, 210], [247, 250, 254]),
        (true, false, false) => ([44, 49, 59], [49, 89, 120], [97, 108, 121], [120, 166, 195], [232, 240, 248]),
    };
    let rgb = |[r, g, b]: [u8; 3]| Color32::from_rgb(r, g, b);
    (lerp_color(rgb(off), rgb(on), t), lerp_color(rgb(edge_off), rgb(edge_on), t), rgb(knob))
}

fn setting_row_inner(
    ui: &mut Ui,
    label: &str,
    recommended: Option<&str>,
    hint: Option<&str>,
    hotkey: Option<&str>,
    right_reserve: f32,
    add_right: impl FnOnce(&mut Ui),
) {
    let palette = ui_palette(ui);
    let avail_w = ui.available_width();
    // Remember measured right-control width per row so hints & long titles wrap cleanly before any custom control.
    let row_id = ui.id().with(("setting_row_rw", label, hint.unwrap_or("")));
    let cached_rw: f32 = ui.ctx().data(|d| d.get_temp(row_id)).unwrap_or(0.0);
    let effective_reserve = right_reserve.max(if cached_rw > 0.5 { cached_rw + 16.0 } else { 0.0 });
    let mut measured_rw = 0.0_f32;
    ui.horizontal(|ui| {
        ui.set_min_height(28.0);
        ui.vertical(|ui| {
            if effective_reserve > 0.0 {
                ui.set_max_width((avail_w - effective_reserve).max(120.0));
            }
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing.x = 6.0;
                ui.label(text_medium(label, 13.5, palette.text));
                if let Some(badge) = recommended.filter(|_| show_recommendations(ui.ctx())) {
                    recommended_badge(ui, badge);
                }
                if let Some(hk) = hotkey {
                    kbd(ui, hk);
                }
            });
            if let Some(h) = hint {
                ui.add(egui::Label::new(RichText::new(h).size(12.0).color(palette.muted)).wrap());
            }
        });
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            let start_right = ui.cursor().right();
            add_right(ui);
            measured_rw = (start_right - ui.min_rect().left()).max(0.0);
        });
    });
    if (measured_rw - cached_rw).abs() > 1.0 {
        ui.ctx().data_mut(|d| d.insert_temp(row_id, measured_rw));
        ui.ctx().request_repaint();
    }
}

/// Clean two-column setting row: label + optional hotkey badge + optional hint on left, custom control on right
pub fn setting_row(
    ui: &mut Ui,
    label: &str,
    hint: Option<&str>,
    hotkey: Option<&str>,
    add_right: impl FnOnce(&mut Ui),
) {
    setting_row_inner(ui, label, None, hint, hotkey, 0.0, add_right);
}

/// Setting row annotated with a compact recommended-value badge right beside the label.
pub fn setting_row_recommended(
    ui: &mut Ui,
    label: &str,
    recommended: &str,
    hint: Option<&str>,
    hotkey: Option<&str>,
    add_right: impl FnOnce(&mut Ui),
) {
    setting_row_inner(ui, label, Some(recommended), hint, hotkey, 0.0, add_right);
}

/// Setting row with right-aligned smooth toggle switch
pub fn setting_toggle_row(
    ui: &mut Ui,
    label: &str,
    hint: Option<&str>,
    hotkey: Option<&str>,
    val: &mut bool,
) -> bool {
    let mut changed = false;
    // Reserve space for the 38px right-aligned toggle switch so long hints wrap cleanly before it.
    setting_row_inner(ui, label, None, hint, hotkey, 54.0, |ui| {
        if toggle_switch(ui, val).changed() {
            changed = true;
        }
    });
    changed
}

/// Toggle setting row annotated with a compact recommended badge right beside the label.
pub fn setting_toggle_row_recommended(
    ui: &mut Ui,
    label: &str,
    recommended: &str,
    hint: Option<&str>,
    hotkey: Option<&str>,
    val: &mut bool,
) -> bool {
    let mut changed = false;
    setting_row_inner(ui, label, Some(recommended), hint, hotkey, 54.0, |ui| {
        if toggle_switch(ui, val).changed() {
            changed = true;
        }
    });
    changed
}

/// Toggle setting row with an inline `↺` reset-to-default icon button when `*val != default_val`.
pub fn setting_toggle_row_reset(
    ui: &mut Ui,
    label: &str,
    hint: Option<&str>,
    hotkey: Option<&str>,
    val: &mut bool,
    default_val: bool,
) -> bool {
    let mut changed = false;
    let reserve = if *val != default_val { 78.0 } else { 54.0 };
    setting_row_inner(ui, label, None, hint, hotkey, reserve, |ui| {
        if toggle_switch(ui, val).changed() {
            changed = true;
        }
        if *val != default_val {
            let lang = current_lang(ui.ctx());
            let def_lbl = if default_val {
                lang.t("Вкл", "On")
            } else {
                lang.t("Выкл", "Off")
            };
            if reset_default_button(ui, def_lbl) {
                *val = default_val;
                changed = true;
            }
        }
    });
    changed
}

/// Recommended toggle setting row with an inline `↺` reset-to-default icon button when `*val != default_val`.
pub fn setting_toggle_row_recommended_reset(
    ui: &mut Ui,
    label: &str,
    recommended: &str,
    hint: Option<&str>,
    hotkey: Option<&str>,
    val: &mut bool,
    default_val: bool,
) -> bool {
    let mut changed = false;
    let reserve = if *val != default_val { 78.0 } else { 54.0 };
    setting_row_inner(ui, label, Some(recommended), hint, hotkey, reserve, |ui| {
        if toggle_switch(ui, val).changed() {
            changed = true;
        }
        if *val != default_val {
            let lang = current_lang(ui.ctx());
            let def_lbl = if default_val {
                lang.t("Вкл", "On")
            } else {
                lang.t("Выкл", "Off")
            };
            if reset_default_button(ui, def_lbl) {
                *val = default_val;
                changed = true;
            }
        }
    });
    changed
}

/// Compact toggle row for sidebars (left label, right switch) with guaranteed height and vertical centering
#[allow(dead_code)]
pub fn compact_toggle_row(ui: &mut Ui, label: &str, val: &mut bool) -> bool {
    let palette = ui_palette(ui);
    let mut changed = false;
    let w = ui.available_width();
    ui.allocate_ui_with_layout(
        Vec2::new(w, 23.0),
        Layout::left_to_right(Align::Center),
        |ui| {
            ui.label(RichText::new(label).size(12.0).color(palette.secondary));
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if toggle_switch(ui, val).changed() {
                    changed = true;
                }
            });
        },
    );
    changed
}

/// Visual tone for action/toggle pill buttons in the top command bar or sidebar
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum SidebarBtnTone {
    Neutral,
    ActiveAccent,
    ActiveOk,
    ActiveWarn,
}

/// Compact auto-width pill button for the top command bar with crisp hover/active tones
/// and optional glowing status dot (works in both Google UI and Liquid Glass).
pub fn topbar_pill_button(
    ui: &mut Ui,
    label: &str,
    tone: SidebarBtnTone,
    height: f32,
    monospace: bool,
) -> Response {
    let palette = ui_palette(ui);
    let font = if monospace {
        egui::FontId::monospace(11.5)
    } else {
        font_medium(11.6)
    };
    let galley_w = ui.fonts(|f| f.layout_no_wrap(label.to_owned(), font.clone(), palette.text).size().x);
    let has_dot = tone != SidebarBtnTone::Neutral;
    let pad_x = if monospace { 9.0 } else { 10.0 };
    let total_w = (galley_w + pad_x * 2.0 + if has_dot { 10.0 } else { 0.0 }).ceil().max(34.0);
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(total_w, height), Sense::click());
    if ui.is_rect_visible(rect) {
        let hovered = resp.hovered();
        let active_press = resp.is_pointer_button_down_on();
        let (fill, stroke_col, text_col, dot_col) = match tone {
            SidebarBtnTone::Neutral => (
                if active_press {
                    palette.active
                } else if hovered {
                    palette.hover
                } else {
                    palette.control
                },
                if hovered || active_press { palette.strong_border } else { palette.border },
                if hovered || active_press { palette.text } else { palette.secondary },
                None,
            ),
            SidebarBtnTone::ActiveAccent => (
                if palette.quiet {
                    if hovered { palette.hover } else { palette.active }
                } else if hovered {
                    Color32::from_rgb(36, 64, 102)
                } else {
                    palette.active
                },
                palette.strong_border,
                palette.accent_on_container,
                Some(palette.accent),
            ),
            SidebarBtnTone::ActiveOk => if palette.quiet {
                (
                    if hovered { Color32::from_rgb(26, 48, 38) } else { Color32::from_rgb(21, 38, 30) },
                    Color32::from_rgb(54, 118, 86),
                    palette.status_ok,
                    Some(palette.status_ok),
                )
            } else {
                (
                    if hovered { Color32::from_rgb(20, 52, 42) } else { Color32::from_rgb(16, 40, 32) },
                    Color32::from_rgb(44, 122, 92),
                    STATUS_OK,
                    Some(STATUS_OK),
                )
            },
            SidebarBtnTone::ActiveWarn => if palette.quiet {
                (
                    if hovered { Color32::from_rgb(52, 42, 22) } else { Color32::from_rgb(40, 33, 18) },
                    Color32::from_rgb(118, 90, 36),
                    palette.status_warn,
                    Some(palette.status_warn),
                )
            } else {
                (
                    if hovered { Color32::from_rgb(52, 40, 20) } else { Color32::from_rgb(38, 30, 16) },
                    Color32::from_rgb(118, 86, 30),
                    STATUS_WARN,
                    Some(STATUS_WARN),
                )
            },
        };
        let radius = f32::from(R_CONTROL);
        let rounding = CornerRadius::same(R_CONTROL);
        let painter = ui.painter();
        painter.rect(
            rect,
            rounding,
            fill,
            if tone == SidebarBtnTone::Neutral && !hovered && !palette.glass {
                Stroke::new(1.0_f32, palette.border)
            } else {
                Stroke::new(1.0_f32, stroke_col)
            },
            StrokeKind::Inside,
        );
        if palette.glass {
            crate::glass_scene::control(ui, rect, radius);
            if hovered || tone != SidebarBtnTone::Neutral {
                painter.add(glass_surface(ui, rect, radius));
            }
        }
        if let Some(dot) = dot_col {
            let galley = painter.layout_no_wrap(label.to_owned(), font, text_col);
            let content_w = 10.0 + galley.size().x;
            let start_x = rect.center().x - content_w * 0.5;
            painter.circle_filled(Pos2::new(start_x + 3.0, rect.center().y), 2.8, dot);
            painter.galley(
                Pos2::new(start_x + 10.0, rect.center().y - galley.size().y * 0.5),
                galley,
                text_col,
            );
        } else {
            painter.text(rect.center(), egui::Align2::CENTER_CENTER, label, font, text_col);
        }
    }
    resp.on_hover_cursor(egui::CursorIcon::PointingHand)
}

/// Quiet borderless ghost flag button for secondary topbar states (`DBD / OBS / RU`) in Quiet Graphite.
pub fn topbar_ghost_button(
    ui: &mut Ui,
    label: &str,
    tone: SidebarBtnTone,
    height: f32,
    monospace: bool,
) -> Response {
    let palette = ui_palette(ui);
    let font = if monospace {
        egui::FontId::monospace(11.4)
    } else {
        font_medium(11.5)
    };
    let galley_w = ui.fonts(|f| f.layout_no_wrap(label.to_owned(), font.clone(), palette.text).size().x);
    let has_dot = tone != SidebarBtnTone::Neutral;
    let pad_x = if monospace { 7.0 } else { 8.0 };
    let total_w = (galley_w + pad_x * 2.0 + if has_dot { 9.0 } else { 0.0 }).ceil().max(30.0);
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(total_w, height), Sense::click());
    if ui.is_rect_visible(rect) {
        let hovered = resp.hovered();
        let active_press = resp.is_pointer_button_down_on();
        let (fill, text_col, dot_col) = match tone {
            SidebarBtnTone::Neutral => (
                if active_press {
                    palette.active
                } else if hovered {
                    palette.control
                } else {
                    Color32::TRANSPARENT
                },
                if hovered || active_press { palette.text } else { palette.muted },
                None,
            ),
            SidebarBtnTone::ActiveOk | SidebarBtnTone::ActiveAccent => (
                if hovered || active_press {
                    Color32::from_rgba_unmultiplied(78, 196, 139, 44)
                } else {
                    Color32::from_rgba_unmultiplied(78, 196, 139, 28)
                },
                palette.status_ok,
                Some(palette.status_ok),
            ),
            SidebarBtnTone::ActiveWarn => (
                if hovered || active_press {
                    Color32::from_rgba_unmultiplied(224, 172, 82, 42)
                } else {
                    Color32::from_rgba_unmultiplied(224, 172, 82, 26)
                },
                palette.status_warn,
                Some(palette.status_warn),
            ),
        };
        let painter = ui.painter();
        if fill != Color32::TRANSPARENT {
            painter.rect_filled(rect, CornerRadius::same(R_CONTROL), fill);
        }
        if let Some(dot) = dot_col {
            let galley = painter.layout_no_wrap(label.to_owned(), font, text_col);
            let content_w = 9.0 + galley.size().x;
            let start_x = rect.center().x - content_w * 0.5;
            painter.circle_filled(Pos2::new(start_x + 2.6, rect.center().y), 2.5, dot);
            painter.galley(
                Pos2::new(start_x + 9.0, rect.center().y - galley.size().y * 0.5),
                galley,
                text_col,
            );
        } else {
            painter.text(rect.center(), egui::Align2::CENTER_CENTER, label, font, text_col);
        }
    }
    resp.on_hover_cursor(egui::CursorIcon::PointingHand)
}

/// Crisp vector counter-clockwise reset arrow (DPI-independent, no font glyph fallbacks).
pub fn draw_reset_arrow_icon(painter: &egui::Painter, center: Pos2, color: Color32) {
    draw_reset_arrow_icon_sized(painter, center, color, 4.6);
}

fn draw_reset_arrow_icon_sized(painter: &egui::Painter, center: Pos2, color: Color32, r: f32) {
    let start = 2.15_f32; // ~7 o'clock
    let end = -2.40_f32;  // ~10:30 (261 deg counter-clockwise sweep)
    const STEPS: usize = 14;
    let pts: Vec<Pos2> = (0..=STEPS)
        .map(|i| {
            let t = i as f32 / STEPS as f32;
            let a = start + (end - start) * t;
            Pos2::new(center.x + r * a.cos(), center.y + r * a.sin())
        })
        .collect();
    let scale = (r / 4.6).clamp(0.7, 1.25);
    let stroke = Stroke::new((1.45_f32 * scale).max(1.15), color);
    painter.add(egui::Shape::line(pts, stroke));

    let tip = Pos2::new(center.x + r * end.cos(), center.y + r * end.sin());
    // Backward tangent at `end` (opposite of CCW motion direction `(sin, -cos)`)
    let back = Vec2::new(-end.sin(), end.cos());
    let wing = |angle_rad: f32| {
        let (s, c) = angle_rad.sin_cos();
        let dir = Vec2::new(back.x * c - back.y * s, back.x * s + back.y * c);
        tip + dir * (3.1 * scale)
    };
    painter.line_segment([tip, wing(0.55)], stroke);
    painter.line_segment([tip, wing(-0.85)], stroke);
}

/// Quiet compact `↺` icon reset button with a custom tooltip.
pub fn reset_icon_button(ui: &mut Ui, tooltip: &str) -> bool {
    let palette = ui_palette(ui);
    let (rect, resp) = ui.allocate_exact_size(Vec2::splat(20.0), Sense::click());
    if ui.is_rect_visible(rect) {
        let hovered = resp.hovered();
        let pressed = resp.is_pointer_button_down_on();
        let fill = if pressed {
            palette.active
        } else if hovered {
            palette.hover
        } else {
            Color32::TRANSPARENT
        };
        if fill != Color32::TRANSPARENT {
            ui.painter()
                .rect_filled(rect, CornerRadius::same(R_MICRO), fill);
        }
        let icon_col = if hovered || pressed {
            palette.text
        } else {
            palette.muted
        };
        draw_reset_arrow_icon_sized(ui.painter(), rect.center(), icon_col, 3.8);
    }
    resp.on_hover_cursor(egui::CursorIcon::PointingHand)
        .on_hover_text(tooltip)
        .clicked()
}

/// Quiet compact `↺` reset button for an individual modified setting.
/// Hovering shows the setting's default value in the active UI language.
pub fn reset_default_button(ui: &mut Ui, default_display: &str) -> bool {
    let lang = current_lang(ui.ctx());
    let tip = if lang.is_en() {
        format!("Reset to default ({default_display})")
    } else {
        format!("Сбросить к стандартному ({default_display})")
    };
    reset_icon_button(ui, &tip)
}

/// Shows a compact `↺` button strictly when `*val != default_val`; clicking restores `default_val`.
pub fn reset_value_button<T: PartialEq>(
    ui: &mut Ui,
    val: &mut T,
    default_val: T,
    default_display: &str,
) -> bool {
    if *val != default_val && reset_default_button(ui, default_display) {
        *val = default_val;
        return true;
    }
    false
}

/// Compact topbar Reset Positions button (icon-only on tight widths, icon + label when wide)
/// with a subtle amber dot when any overlay has a custom moved position.
pub fn topbar_reset_button(
    ui: &mut Ui,
    label: Option<&str>,
    active_open: bool,
    has_custom: bool,
    height: f32,
) -> Response {
    let palette = ui_palette(ui);
    let font = font_medium(11.6);
    let text_w = label
        .map(|l| ui.fonts(|f| f.layout_no_wrap(l.to_owned(), font.clone(), palette.text).size().x))
        .unwrap_or(0.0);
    let total_w = if label.is_some() {
        (10.0 + 12.0 + 5.0 + text_w + 10.0).ceil().max(56.0)
    } else {
        height.max(26.0)
    };
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(total_w, height), Sense::click());
    if ui.is_rect_visible(rect) {
        let hovered = resp.hovered();
        let active_press = resp.is_pointer_button_down_on();
        let (fill, stroke_col, fg) = if active_open {
            (
                if palette.quiet {
                    if hovered { palette.hover } else { palette.active }
                } else if hovered {
                    Color32::from_rgb(36, 64, 102)
                } else {
                    palette.active
                },
                palette.strong_border,
                palette.accent_on_container,
            )
        } else {
            (
                if active_press {
                    palette.active
                } else if hovered {
                    palette.hover
                } else {
                    palette.control
                },
                if hovered || active_press {
                    palette.strong_border
                } else {
                    palette.border
                },
                if hovered || active_press {
                    palette.text
                } else {
                    palette.secondary
                },
            )
        };
        let radius = f32::from(R_CONTROL);
        let rounding = CornerRadius::same(R_CONTROL);
        let painter = ui.painter();
        painter.rect(
            rect,
            rounding,
            fill,
            Stroke::new(1.0_f32, stroke_col),
            StrokeKind::Inside,
        );
        if palette.glass {
            crate::glass_scene::control(ui, rect, radius);
            if hovered || active_open {
                painter.add(glass_surface(ui, rect, radius));
            }
        }
        if let Some(lbl) = label {
            let galley = painter.layout_no_wrap(lbl.to_owned(), font, fg);
            let content_w = 12.0 + 5.0 + galley.size().x;
            let start_x = rect.center().x - content_w * 0.5;
            draw_reset_arrow_icon(painter, Pos2::new(start_x + 6.0, rect.center().y), fg);
            painter.galley(
                Pos2::new(start_x + 17.0, rect.center().y - galley.size().y * 0.5),
                galley,
                fg,
            );
        } else {
            draw_reset_arrow_icon(painter, rect.center(), fg);
        }
        if has_custom && !active_open {
            let dot = Pos2::new(rect.right() - 5.2, rect.top() + 5.2);
            painter.circle_filled(dot, 2.9, fill);
            painter.circle_filled(dot, 2.1, palette.status_warn);
        }
    }
    resp.on_hover_cursor(egui::CursorIcon::PointingHand)
}

/// Full-width sidebar action button with guaranteed horizontally & vertically centered text,
/// subtle glass specular bevel in Liquid Glass, and crisp hover/active states.
#[allow(dead_code)]
pub fn sidebar_action_button(ui: &mut Ui, label: &str, tone: SidebarBtnTone, height: f32) -> Response {
    let palette = ui_palette(ui);
    let w = ui.available_width().max(40.0);
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(w, height), Sense::click());
    if ui.is_rect_visible(rect) {
        let hovered = resp.hovered();
        let active_press = resp.is_pointer_button_down_on();
        let (fill, stroke_col, text_col, dot_col) = match tone {
            SidebarBtnTone::Neutral => (
                if active_press {
                    palette.active
                } else if hovered {
                    palette.hover
                } else {
                    palette.control
                },
                if hovered || active_press { palette.strong_border } else { palette.border },
                if hovered || active_press { palette.text } else { palette.secondary },
                None,
            ),
            SidebarBtnTone::ActiveAccent => (
                palette.active,
                palette.strong_border,
                palette.accent_on_container,
                Some(palette.accent),
            ),
            SidebarBtnTone::ActiveOk => (
                if hovered { Color32::from_rgb(20, 50, 40) } else { palette.success_bg },
                palette.success_border,
                palette.status_ok,
                Some(palette.status_ok),
            ),
            SidebarBtnTone::ActiveWarn => (
                if hovered { Color32::from_rgb(48, 37, 19) } else { Color32::from_rgb(38, 30, 16) },
                Color32::from_rgb(112, 82, 28),
                palette.status_warn,
                Some(palette.status_warn),
            ),
        };
        let radius = f32::from(R_CONTROL);
        let rounding = CornerRadius::same(R_CONTROL);
        let painter = ui.painter();
        painter.rect(
            rect,
            rounding,
            fill,
            if tone == SidebarBtnTone::Neutral && !hovered && !palette.glass {
                Stroke::NONE
            } else {
                Stroke::new(1.0_f32, stroke_col)
            },
            StrokeKind::Inside,
        );
        if palette.glass {
            crate::glass_scene::control(ui, rect, radius);
            if hovered || tone != SidebarBtnTone::Neutral {
                painter.add(glass_surface(ui, rect, radius));
            }
        }
        let font = font_medium(11.8);
        let clip = rect.shrink2(Vec2::new(8.0, 2.0));
        let clipped = painter.with_clip_rect(clip);
        if let Some(dot) = dot_col {
            let galley = clipped.layout_no_wrap(label.to_owned(), font.clone(), text_col);
            let total_w = 11.0 + galley.size().x;
            let start_x = (rect.center().x - total_w * 0.5).max(clip.left());
            clipped.circle_filled(Pos2::new(start_x + 3.0, rect.center().y), 3.0, dot);
            clipped.galley(
                Pos2::new(start_x + 11.0, rect.center().y - galley.size().y * 0.5),
                galley,
                text_col,
            );
        } else {
            clipped.text(rect.center(), egui::Align2::CENTER_CENTER, label, font, text_col);
        }
    }
    resp.on_hover_cursor(egui::CursorIcon::PointingHand)
}

/// Unified Segmented Control with strict concentric corners (outer 8px, 2px pad, inner 6px)
pub fn segmented<T: PartialEq + Copy>(ui: &mut Ui, current: &mut T, options: &[(&str, T)]) -> bool {
    let index = options.iter().position(|(_, value)| current == value);
    if let Some(next) = segment_choice_sized(ui, index, options, 24.0, 0.0, 12.0, 2, (R_CONTAINER, R_CONTAINER), (R_CONTROL, R_CONTROL), Vec2::new(10.0, 4.0)) {
        *current = options[next].1;
        return true;
    }
    false
}

/// Compact Segmented Control sized to align cleanly with compact rows (outer 7px, 2px pad, inner 5px)
pub fn compact_segmented<T: PartialEq + Copy>(ui: &mut Ui, current: &mut T, options: &[(&str, T)]) -> bool {
    let index = options.iter().position(|(_, value)| current == value);
    if let Some(next) = segment_choice_sized(ui, index, options, 22.0, 26.0, 11.2, 2, (R_NAV, R_NAV), (5, 5), Vec2::new(6.0, 2.0)) {
        *current = options[next].1;
        return true;
    }
    false
}

pub fn segmented_str(ui: &mut Ui, current: &mut String, options: &[(&str, &str)]) -> bool {
    let index = options.iter().position(|(_, value)| current == value);
    if let Some(next) = segment_choice_sized(ui, index, options, 24.0, 0.0, 12.0, 2, (R_CONTAINER, R_CONTAINER), (R_CONTROL, R_CONTROL), Vec2::new(10.0, 4.0)) {
        *current = options[next].1.to_owned();
        return true;
    }
    false
}

#[allow(clippy::too_many_arguments)]
fn segment_choice_sized<T>(
    ui: &mut Ui,
    current: Option<usize>,
    options: &[(&str, T)],
    btn_h: f32,
    min_btn_w: f32,
    font_size: f32,
    frame_pad: i8,
    outer_r: (u8, u8),
    inner_r: (u8, u8),
    btn_pad: Vec2,
) -> Option<usize> {
    let palette = ui_palette(ui);
    let mut choice = None;
    let rtl = ui.layout().main_dir() == egui::Direction::RightToLeft;
    egui::Frame::new()
        .fill(palette.track)
        .stroke(Stroke::new(1.0_f32, palette.border))
        .corner_radius(palette.radius(outer_r.0, outer_r.1))
        .inner_margin(Margin::same(frame_pad))
        .show(ui, |ui| {
            ui.spacing_mut().item_spacing.x = 2.0;
            ui.spacing_mut().button_padding = btn_pad;
            ui.horizontal(|ui| {
                let lens_id = ui.next_auto_id().with("selection");
                let use_gl_lens = palette.glass && crate::ui_lens_gl::is_available();
                let layer = ui.painter().add(egui::Shape::Noop);
                let mut selected_rect = None;
                let mut option_rects: Vec<(usize, Rect)> = Vec::with_capacity(options.len());
                let mut any_pressed = false;
                for i in 0..options.len() {
                    let idx = if rtl { options.len() - 1 - i } else { i };
                    let selected = current == Some(idx);
                    let text = if selected {
                        text_medium(options[idx].0, font_size, palette.accent_on_container)
                    } else {
                        RichText::new(options[idx].0).size(font_size).color(palette.secondary)
                    };
                    let response = ui.add(egui::Button::new(text)
                        .fill(Color32::TRANSPARENT)
                        .stroke(Stroke::NONE)
                        .corner_radius(palette.radius(inner_r.0, inner_r.1)).min_size(Vec2::new(min_btn_w, btn_h)));
                    if selected { selected_rect = Some(response.rect); }
                    if response.is_pointer_button_down_on() { any_pressed = true; }
                    if response.clicked() && !selected { choice = Some(idx); }
                    option_rects.push((idx, response.rect));
                }
                // Anchor local spring X to the leftmost option rect (not `ui.max_rect().left()`)
                // so RTL segmented controls never jump or stretch when the OS window resizes.
                let origin = option_rects
                    .iter()
                    .map(|(_, r)| r.left())
                    .fold(f32::INFINITY, f32::min);
                let origin = if origin.is_finite() { origin } else { ui.max_rect().left() };
                if !palette.glass {
                    // Smooth Material 3 spring-gliding tonal pill in Google UI!
                    if let Some(mut rect) = selected_rect {
                        let target_l = rect.left() - origin;
                        let target_r = rect.right() - origin;
                        let (anim_l, _) = step_spring(ui.ctx(), lens_id.with("m3l"), target_l, 340.0, 28.0);
                        let (anim_r, _) = step_spring(ui.ctx(), lens_id.with("m3r"), target_r, 340.0, 28.0);
                        rect.min.x = origin + anim_l;
                        rect.max.x = origin + anim_r;
                        ui.painter().set(
                            layer,
                            egui::Shape::rect_filled(rect, CornerRadius::same(inner_r.0), palette.active),
                        );
                    }
                }
                if palette.glass {
                    // Support iOS 26 drag-to-scrub across segmented options (hold & slide the magnifying droplet!).
                    let scrub_id = lens_id.with("scrub");
                    let was_scrubbing: bool = ui.ctx().data(|d| d.get_temp(scrub_id)).unwrap_or(false);
                    let primary_down = ui.input(|i| i.pointer.primary_down());
                    let pointer_pos = ui.input(|i| i.pointer.interact_pos().or(i.pointer.hover_pos()));
                    let scrubbing = (was_scrubbing && primary_down) || (any_pressed && primary_down);
                    ui.ctx().data_mut(|d| d.insert_temp(scrub_id, scrubbing));

                    let mut target_rect = selected_rect;
                    if (scrubbing || was_scrubbing) && !option_rects.is_empty() {
                        if let Some(pt) = pointer_pos {
                            // Find the segment closest horizontally to the cursor.
                            let &(hover_idx, hover_rect) = option_rects
                                .iter()
                                .min_by(|(_, a), (_, b)| {
                                    let da = (pt.x - a.center().x).abs();
                                    let db = (pt.x - b.center().x).abs();
                                    da.total_cmp(&db)
                                })
                                .unwrap();
                            if scrubbing {
                                let track_min = option_rects.iter().map(|(_, r)| r.left()).fold(f32::INFINITY, f32::min);
                                let track_max = option_rects.iter().map(|(_, r)| r.right()).fold(f32::NEG_INFINITY, f32::max);
                                let w = hover_rect.width();
                                let clamped_cx = pt.x.clamp(track_min + w * 0.5, (track_max - w * 0.5).max(track_min + w * 0.5));
                                target_rect = Some(Rect::from_center_size(
                                    Pos2::new(clamped_cx, hover_rect.center().y),
                                    hover_rect.size(),
                                ));
                                if current != Some(hover_idx) {
                                    choice = Some(hover_idx);
                                }
                            } else if was_scrubbing && !primary_down && current != Some(hover_idx) {
                                choice = Some(hover_idx);
                            }
                        }
                    }

                    if let Some(mut rect) = target_rect {
                        // Spring physics in local X coordinates so moving the OS window never stretches the lens!
                        let target_l = rect.left() - origin;
                        let target_r = rect.right() - origin;
                        let (stiff, damp) = if scrubbing { (620.0, 36.0) } else { (290.0, 22.5) };
                        let (anim_l, vel_l) = step_spring(ui.ctx(), lens_id.with("sl"), target_l, stiff, damp);
                        let (anim_r, vel_r) = step_spring(ui.ctx(), lens_id.with("sr"), target_r, stiff, damp);
                        rect.min.x = origin + anim_l;
                        rect.max.x = origin + anim_r;

                        let disp = (anim_l - target_l).abs().max((anim_r - target_r).abs());
                        let speed = (vel_l.abs().max(vel_r.abs()) / 260.0).clamp(0.0, 1.0);
                        let moving = speed > 0.03 || disp > 1.2;
                        let lift_target = if scrubbing {
                            1.0
                        } else if any_pressed {
                            0.90
                        } else if moving {
                            (speed.max((disp / 14.0).clamp(0.0, 1.0))).clamp(0.0, 1.0)
                        } else {
                            0.0
                        };
                        let (lift, _) = step_spring_unit(ui.ctx(), lens_id.with("lift"), lift_target, 420.0, 30.0);
                        let lift = lift.clamp(0.0, 1.0);

                        // Elastic liquid squash-and-stretch + bubble pop-up strictly while moving/dragging!
                        let stretch_x = (speed * 5.0).min(5.5) + lift * 2.4;
                        let expand_y = lift * 3.0 - speed * 0.9;
                        rect = rect.expand2(egui::vec2(stretch_x, expand_y));

                        // At rest (`lift == 0`): calm, razor-sharp frosted pill behind text (0% warp!).
                        // While moving/dragging (`lift > 0`): resting pill melts away and the real-time
                        // OpenGL Liquid Glass magnifying droplet glides over the letters!
                        let radius = f32::from(inner_r.1) + lift * 2.2;
                        let rest_alpha = if use_gl_lens { (1.0 - lift * 0.95).clamp(0.0, 1.0) } else { 1.0 };
                        if rest_alpha > 0.02 {
                            let c = palette.active;
                            let fill_col = Color32::from_rgba_premultiplied(
                                (f32::from(c.r()) * rest_alpha).round() as u8,
                                (f32::from(c.g()) * rest_alpha).round() as u8,
                                (f32::from(c.b()) * rest_alpha).round() as u8,
                                (f32::from(c.a()) * rest_alpha).round() as u8,
                            );
                            let fill = egui::Shape::rect_filled(rect, inner_r.1, fill_col);
                            if rest_alpha > 0.65 {
                                ui.painter().set(layer, egui::Shape::Vec(vec![fill, glass_surface(ui, rect, f32::from(inner_r.1))]));
                            } else {
                                ui.painter().set(layer, fill);
                            }
                        }
                        if use_gl_lens && lift > 0.015 {
                            crate::ui_lens_gl::paint_lens(
                                ui,
                                crate::ui_lens_gl::GlassLensParams::pill(rect, radius, lift, pointer_pos),
                            );
                        }
                    }
                }
            });
        });
    choice
}

/// Minimalist thin 4px track slider with solid 12px knob + monospace value readout
pub fn clean_slider(
    ui: &mut Ui,
    val: &mut i32,
    range: RangeInclusive<i32>,
    suffix: &str,
    track_width: f32,
) -> bool {
    let palette = ui_palette(ui);
    let mut changed = false;
    let min = *range.start();
    let max = *range.end();
    let span = (max - min).max(1) as f32;
    let rtl = ui.layout().main_dir() == egui::Direction::RightToLeft;

    let draw_track = |ui: &mut Ui, val: &mut i32, changed: &mut bool| {
        let (rect, mut resp) = ui.allocate_exact_size(Vec2::new(track_width, 22.0), Sense::click_and_drag());
        let pad = 7.0;
        let x0 = rect.left() + pad;
        let x1 = rect.right() - pad;
        let usable = (x1 - x0).max(1.0);

        if resp.dragged() || resp.clicked() {
            if let Some(pos) = resp.interact_pointer_pos() {
                let t = ((pos.x - x0) / usable).clamp(0.0, 1.0);
                let new_val = (min as f32 + t * span).round() as i32;
                let clamped = new_val.clamp(min, max);
                if clamped != *val {
                    *val = clamped;
                    *changed = true;
                    resp.mark_changed();
                }
            }
        }

        if ui.is_rect_visible(rect) {
            let cy = rect.center().y;
            let t = ((*val - min) as f32 / span).clamp(0.0, 1.0);
            let kx = x0 + t * usable;

            let track_h: f32 = if palette.glass || palette.quiet { 4.0 } else { 6.0 };
            let track_r = (track_h * 0.5_f32).round() as u8;
            if palette.glass || palette.quiet {
                let track_rect = Rect::from_min_max(Pos2::new(x0, cy - track_h * 0.5), Pos2::new(x1, cy + track_h * 0.5));
                ui.painter().rect_filled(
                    track_rect,
                    CornerRadius::same(track_r),
                    if palette.quiet { palette.control } else { palette.hover },
                );
                let fill_rect = Rect::from_min_max(Pos2::new(x0, cy - track_h * 0.5), Pos2::new(kx, cy + track_h * 0.5));
                ui.painter().rect_filled(fill_rect, CornerRadius::same(track_r), palette.accent);
            } else {
                // Material 3 Expressive segmented track with clean 5px cutout notch around the vertical handle
                let notch = 5.5_f32;
                let left_end = (kx - notch).max(x0);
                let right_start = (kx + notch).min(x1);
                if left_end > x0 + 1.0 {
                    let fill_rect = Rect::from_min_max(Pos2::new(x0, cy - track_h * 0.5), Pos2::new(left_end, cy + track_h * 0.5));
                    ui.painter().rect_filled(fill_rect, CornerRadius::same(track_r), palette.accent);
                }
                if x1 > right_start + 1.0 {
                    let rem_rect = Rect::from_min_max(Pos2::new(right_start, cy - track_h * 0.5), Pos2::new(x1, cy + track_h * 0.5));
                    ui.painter().rect_filled(rem_rect, CornerRadius::same(track_r), Color32::from_rgb(42, 49, 63));
                }
            }

            let active = resp.hovered() || resp.dragged();
            let kr = if palette.glass {
                7.0
            } else if palette.quiet {
                if active { 6.6 } else { 5.8 }
            } else if active {
                7.5
            } else {
                6.5
            };
            if palette.glass {
                // Activate magnifying crystal droplet strictly while pressing/dragging (calm crisp pearl at rest!).
                let drag_target = if resp.dragged() || resp.is_pointer_button_down_on() {
                    1.0
                } else {
                    0.0
                };
                let (lift, _) = step_spring_unit(ui.ctx(), resp.id.with("lift"), drag_target, 460.0, 30.0);
                let lift = lift.clamp(0.0, 1.0);
                glass_drop_optical(
                    ui,
                    Rect::from_center_size(
                        Pos2::new(kx, cy),
                        egui::vec2(kr * 2.7 + lift * 8.5, kr * 2.0 + lift * 5.0),
                    ),
                    palette.accent,
                    lift,
                );
            } else if palette.quiet {
                let c = Pos2::new(kx, cy);
                ui.painter().circle(
                    c,
                    kr,
                    palette.text,
                    Stroke::new(1.2_f32, palette.sidebar),
                );
            } else {
                // Material 3 Expressive vertical rounded handle with calm hover halo
                let handle_w = if resp.dragged() { 3.5 } else { 4.5 };
                let handle_h = if active { 18.0 } else { 15.0 };
                let handle = Rect::from_center_size(Pos2::new(kx, cy), Vec2::new(handle_w, handle_h));
                // Clean 3px gap notch around handle like Google Material 3 Expressive sliders
                ui.painter().rect_filled(handle.expand2(Vec2::new(2.5, 0.0)), CornerRadius::same(3), palette.card);
                if active {
                    ui.painter().rect_filled(
                        handle.expand2(Vec2::new(3.5, 2.0)),
                        CornerRadius::same(5),
                        Color32::from_rgba_unmultiplied(168, 199, 250, 34),
                    );
                }
                ui.painter().rect_filled(handle, CornerRadius::same(2), palette.accent_on_container);
            }
        }
    };

    let mut track_changed = false;
    let val_state_id = ui.auto_id_with("clean_slider_val");

    let draw_value_box = |ui: &mut Ui, val: &mut i32, changed: &mut bool| {
        clean_slider_value_box(ui, val_state_id, val, min, max, suffix, palette, changed);
    };

    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 8.0;
        if rtl {
            draw_value_box(ui, val, &mut changed);
            draw_track(ui, val, &mut track_changed);
        } else {
            draw_track(ui, val, &mut track_changed);
            draw_value_box(ui, val, &mut changed);
        }
    });
    if track_changed {
        changed = true;
        // Cancel any open numeric keyboard edit when the user clicks or drags the slider track.
        ui.ctx()
            .data_mut(|d| d.remove::<SliderEditState>(val_state_id));
    }
    changed
}

#[derive(Clone, Debug)]
struct SliderEditState {
    buf: String,
    original: i32,
    just_opened: bool,
}

/// Parses keyboard input entered into a slider's value box, optionally stripping a matching suffix
/// (e.g. `"85%"`, `"420 ms"`, `"16 px"`), accepting integer or finite decimal input (`.` or `,`),
/// and clamping into `min..=max`.
pub(crate) fn parse_slider_input(raw: &str, suffix: &str, min: i32, max: i32) -> Option<i32> {
    let mut s = raw.trim();
    let suf = suffix.trim();
    if !suf.is_empty() && s.len() >= suf.len() {
        let split_at = s.len() - suf.len();
        if s.is_char_boundary(split_at) && s[split_at..].eq_ignore_ascii_case(suf) {
            s = s[..split_at].trim();
        }
    }
    if s.is_empty() {
        return None;
    }
    if let Ok(v) = s.parse::<i32>() {
        return Some(v.clamp(min, max));
    }
    if s.chars()
        .all(|c| c.is_ascii_digit() || matches!(c, '.' | ',' | '-' | '+'))
    {
        if let Ok(f) = s.replace(',', ".").parse::<f64>() {
            if f.is_finite() {
                let rounded = f.round().clamp(f64::from(min), f64::from(max)) as i32;
                return Some(rounded.clamp(min, max));
            }
        }
    }
    None
}

#[allow(clippy::too_many_arguments)]
fn clean_slider_value_box(
    ui: &mut Ui,
    state_id: egui::Id,
    val: &mut i32,
    min: i32,
    max: i32,
    suffix: &str,
    palette: UiPalette,
    changed: &mut bool,
) {
    let te_id = state_id.with("te");
    let drag_acc_id = state_id.with("drag_acc");
    let mut edit_state: Option<SliderEditState> = ui.ctx().data(|d| d.get_temp(state_id));
    // If value changed externally (e.g. via Reset button), close stale edit buffer cleanly.
    if edit_state.as_ref().is_some_and(|st| st.original != *val) {
        edit_state = None;
        ui.ctx().data_mut(|d| d.remove::<SliderEditState>(state_id));
    }

    if let Some(mut st) = edit_state {
        let esc_pressed = !st.just_opened && ui.input(|i| i.key_pressed(egui::Key::Escape));
        let enter_pressed = !st.just_opened && ui.input(|i| i.key_pressed(egui::Key::Enter));
        let valid_now = parse_slider_input(&st.buf, suffix, min, max).is_some();
        let stroke_col = if valid_now {
            palette.accent
        } else {
            palette.danger_border
        };

        let box_sz = Vec2::new(58.0, 24.0);
        let bg_slot = ui.painter().add(egui::Shape::Noop);
        let te_out = ui
            .allocate_ui_with_layout(
                box_sz,
                Layout::left_to_right(Align::Center),
                |ui| {
                    ui.set_min_size(box_sz);
                    ui.set_max_size(box_sz);
                    ui.add_space(4.0);
                    let mut te = egui::TextEdit::singleline(&mut st.buf)
                        .id(te_id)
                        .frame(false)
                        .margin(Margin::ZERO)
                        .desired_width(50.0)
                        .clip_text(true)
                        .horizontal_align(Align::Center)
                        .vertical_align(Align::Center)
                        .font(egui::FontId::monospace(12.0));
                    if !palette.glass {
                        te = te.text_color(palette.text);
                    }
                    te.show(ui)
                },
            );
        let frame_rect = te_out.response.rect;
        if ui.is_rect_visible(frame_rect) {
            ui.painter().set(
                bg_slot,
                egui::Shape::Rect(egui::epaint::RectShape::new(
                    frame_rect,
                    CornerRadius::same(R_CONTROL),
                    palette.track,
                    Stroke::new(1.3_f32, stroke_col),
                    StrokeKind::Inside,
                )),
            );
        }

        let mut te_inner = te_out.inner;
        if st.just_opened {
            te_inner.response.request_focus();
            let char_len = st.buf.chars().count();
            te_inner.state.cursor.set_char_range(Some(
                egui::text::CCursorRange::two(
                    egui::text::CCursor::new(0),
                    egui::text::CCursor::new(char_len),
                ),
            ));
            te_inner.state.store(ui.ctx(), te_inner.response.id);
            st.just_opened = false;
            ui.ctx().data_mut(|d| d.insert_temp(state_id, st));
        } else if esc_pressed {
            ui.input_mut(|i| {
                i.consume_key(egui::Modifiers::NONE, egui::Key::Escape);
            });
            ui.ctx().memory_mut(|m| m.surrender_focus(te_id));
            *val = st.original;
            ui.ctx().data_mut(|d| d.remove::<SliderEditState>(state_id));
        } else if enter_pressed {
            ui.input_mut(|i| {
                i.consume_key(egui::Modifiers::NONE, egui::Key::Enter);
            });
            ui.ctx().memory_mut(|m| m.surrender_focus(te_id));
            if let Some(parsed) = parse_slider_input(&st.buf, suffix, min, max) {
                if parsed != *val {
                    *val = parsed;
                    *changed = true;
                }
            }
            ui.ctx().data_mut(|d| d.remove::<SliderEditState>(state_id));
        } else if te_inner.response.lost_focus() {
            if let Some(parsed) = parse_slider_input(&st.buf, suffix, min, max) {
                if parsed != *val {
                    *val = parsed;
                    *changed = true;
                }
            }
            ui.ctx().data_mut(|d| d.remove::<SliderEditState>(state_id));
        } else if !te_inner.response.has_focus() {
            // Stale edit session after switching tabs / scrolling out of view without a focus-loss frame.
            ui.ctx().data_mut(|d| d.remove::<SliderEditState>(state_id));
            ui.ctx().request_repaint();
        } else {
            ui.ctx().data_mut(|d| d.insert_temp(state_id, st));
        }
        return;
    }

    let (rect, mut resp) = ui.allocate_exact_size(Vec2::new(58.0, 24.0), Sense::click_and_drag());
    if resp.double_clicked() {
        ui.ctx().data_mut(|d| {
            d.insert_temp(
                state_id,
                SliderEditState {
                    buf: val.to_string(),
                    original: *val,
                    just_opened: true,
                },
            );
            d.remove::<f32>(drag_acc_id);
        });
        ui.ctx().request_repaint();
    } else if resp.dragged() {
        let mut acc: f32 = ui.ctx().data(|d| d.get_temp(drag_acc_id)).unwrap_or(0.0);
        acc += resp.drag_delta().x * 0.5;
        let step = acc.trunc() as i32;
        if step != 0 {
            acc -= step as f32;
            let next = (*val + step).clamp(min, max);
            if next != *val {
                *val = next;
                *changed = true;
                resp.mark_changed();
            }
        }
        ui.ctx().data_mut(|d| d.insert_temp(drag_acc_id, acc));
    } else if resp.drag_stopped() {
        ui.ctx().data_mut(|d| d.remove::<f32>(drag_acc_id));
    }

    if ui.is_rect_visible(rect) {
        let hovered = resp.hovered() || resp.dragged();
        let stroke = if hovered {
            Stroke::new(1.0_f32, palette.strong_border)
        } else {
            Stroke::new(1.0_f32, palette.border)
        };
        let fill = palette.track;
        ui.painter().rect(
            rect,
            CornerRadius::same(R_CONTROL),
            fill,
            stroke,
            StrokeKind::Inside,
        );
        if palette.glass {
            crate::glass_scene::control(ui, rect, f32::from(R_CONTROL));
        }
        let disp = format!("{}{}", *val, suffix);
        ui.painter().text(
            rect.center(),
            egui::Align2::CENTER_CENTER,
            disp,
            egui::FontId::monospace(11.8),
            palette.text,
        );
    }
    let cursor = if resp.dragged() {
        egui::CursorIcon::ResizeHorizontal
    } else {
        egui::CursorIcon::Text
    };
    let lang = current_lang(ui.ctx());
    resp.on_hover_cursor(cursor).on_hover_text(lang.t(
        "Двойной клик для точного ввода",
        "Double-click for exact input",
    ));
}

/// Primary filled action button (crisp 6px desktop geometry, Linear / Vercel / macOS style)
pub fn primary_button(ui: &mut Ui, text: &str, min_size: Vec2) -> Response {
    let palette = ui_palette(ui);
    let r = R_CONTROL;
    let btn = egui::Button::new(text_medium(text, 12.5, palette.accent_text))
        .fill(palette.accent)
        .stroke(Stroke::NONE)
        .corner_radius(CornerRadius::same(r))
        .min_size(min_size);
    let response = ui.add(btn);
    if palette.glass && response.hovered() {
        ui.painter().add(glass_surface(ui, response.rect, f32::from(r)));
    }
    response.on_hover_cursor(egui::CursorIcon::PointingHand)
}

/// Calm tonal secondary action button (6px concentric desktop radius)
pub fn secondary_button(ui: &mut Ui, text: &str, min_size: Vec2) -> Response {
    let palette = ui_palette(ui);
    let r = R_CONTROL;
    let btn = egui::Button::new(text_medium(text, 12.0, palette.text))
        .fill(palette.control)
        .stroke(Stroke::new(1.0_f32, palette.border))
        .corner_radius(CornerRadius::same(r))
        .min_size(min_size);
    let response = ui.add(btn);
    if palette.glass {
        crate::glass_scene::control(ui, response.rect, f32::from(r));
        if response.hovered() {
            ui.painter().add(glass_surface(ui, response.rect, f32::from(r)));
        }
    }
    response.on_hover_cursor(egui::CursorIcon::PointingHand)
}

/// Understated dark crimson danger/stop action button (6px desktop radius)
pub fn danger_button(ui: &mut Ui, text: &str, min_size: Vec2) -> Response {
    let palette = ui_palette(ui);
    let r = R_CONTROL;
    let btn = egui::Button::new(text_medium(text, 12.5, palette.danger_text))
        .fill(palette.danger_bg)
        .stroke(Stroke::new(1.0_f32, palette.danger_border))
        .corner_radius(CornerRadius::same(r))
        .min_size(min_size);
    let response = ui.add(btn);
    if palette.glass { crate::glass_scene::control(ui, response.rect, f32::from(r)); }
    response.on_hover_cursor(egui::CursorIcon::PointingHand)
}

/// Compact filter chip (6px crisp desktop geometry for creator filters & map authors)
pub fn filter_chip(ui: &mut Ui, selected: bool, text: &str) -> Response {
    let palette = ui_palette(ui);
    let label = if selected {
        text_medium(text, 11.5, palette.accent_on_container)
    } else {
        RichText::new(text).size(11.5).color(palette.secondary)
    };
    let btn = egui::Button::new(label)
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
        .min_size(Vec2::new(0.0, 24.0));
    let response = ui.add(btn);
    if palette.glass { crate::glass_scene::control(ui, response.rect, f32::from(R_CONTROL)); }
    response.on_hover_cursor(egui::CursorIcon::PointingHand)
}

fn paint_horizontal_gradient_quad(painter: &egui::Painter, rect: Rect, stops: &[(f32, Color32)]) {
    if stops.len() < 2 || !rect.is_positive() {
        return;
    }
    let mut mesh = egui::Mesh::default();
    for pair in stops.windows(2) {
        let (t0, c0) = pair[0];
        let (t1, c1) = pair[1];
        let x0 = egui::lerp(rect.left()..=rect.right(), t0);
        let x1 = egui::lerp(rect.left()..=rect.right(), t1);
        let base = mesh.vertices.len() as u32;
        mesh.colored_vertex(Pos2::new(x0, rect.top()), c0);
        mesh.colored_vertex(Pos2::new(x1, rect.top()), c1);
        mesh.colored_vertex(Pos2::new(x1, rect.bottom()), c1);
        mesh.colored_vertex(Pos2::new(x0, rect.bottom()), c0);
        mesh.add_triangle(base, base + 1, base + 2);
        mesh.add_triangle(base, base + 2, base + 3);
    }
    painter.add(egui::Shape::mesh(mesh));
}

/// 2×14 (28-swatch) glossy gradient accent grid for overlay accent colors.
pub fn accent_swatch_grid_2x14(ui: &mut Ui, selected_idx: &mut usize, lang: crate::config::UiLang) -> bool {
    use crate::onevone::{PALETTE, PRIDE_STOPS};
    let mut changed = false;
    let avail_w = ui.available_width().max(240.0);
    let cols = 14usize;
    let gap = 5.0_f32;
    let cell_w = ((avail_w - gap * (cols as f32 - 1.0)) / cols as f32).clamp(18.0, 56.0);
    let cell_h = (cell_w * 0.58).clamp(18.0, 26.0);

    ui.vertical(|ui| {
        ui.spacing_mut().item_spacing.y = gap;
        for row in 0..2usize {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = gap;
                for col in 0..cols {
                    let idx = row * cols + col;
                    if idx >= PALETTE.len() {
                        break;
                    }
                    let def = PALETTE[idx];
                    let sel = *selected_idx == idx;
                    let (rect, resp) = ui.allocate_exact_size(Vec2::new(cell_w, cell_h), Sense::click());
                    if ui.is_rect_visible(rect) {
                        let p = ui.painter();
                        let inner = rect.shrink(1.0);
                        let clip_p = p.with_clip_rect(inner);
                        if def.rainbow {
                            let stops: Vec<(f32, Color32)> = PRIDE_STOPS
                                .iter()
                                .map(|&(pos, rgb)| (pos, Color32::from_rgb(rgb[0], rgb[1], rgb[2])))
                                .collect();
                            paint_horizontal_gradient_quad(&clip_p, inner, &stops);
                        } else {
                            let c0 = Color32::from_rgb(def.c1[0], def.c1[1], def.c1[2]);
                            let c1 = Color32::from_rgb(def.c2[0], def.c2[1], def.c2[2]);
                            paint_horizontal_gradient_quad(&clip_p, inner, &[(0.0, c0), (1.0, c1)]);
                        }
                        let gloss = Rect::from_min_max(
                            inner.min,
                            Pos2::new(inner.max.x, inner.min.y + inner.height() * 0.42),
                        );
                        clip_p.rect_filled(gloss, CornerRadius::same(3), Color32::from_white_alpha(26));

                        let stroke = if sel {
                            Stroke::new(2.0_f32, Color32::WHITE)
                        } else if resp.hovered() {
                            Stroke::new(1.2_f32, Color32::from_white_alpha(190))
                        } else {
                            Stroke::new(1.0_f32, Color32::from_rgba_unmultiplied(255, 255, 255, 30))
                        };
                        p.rect_stroke(rect, CornerRadius::same(5), stroke, StrokeKind::Inside);

                        if sel {
                            let c = rect.center();
                            let chk = Stroke::new(1.8_f32, Color32::WHITE);
                            p.line_segment([Pos2::new(c.x - 4.0, c.y + 0.3), Pos2::new(c.x - 1.0, c.y + 3.2)], chk);
                            p.line_segment([Pos2::new(c.x - 1.0, c.y + 3.2), Pos2::new(c.x + 4.5, c.y - 3.0)], chk);
                        }
                    }
                    let resp = resp
                        .on_hover_cursor(egui::CursorIcon::PointingHand)
                        .on_hover_text(crate::i18n::accent_name(idx, lang));
                    if resp.clicked() {
                        *selected_idx = idx;
                        changed = true;
                    }
                }
            });
        }
    });
    changed
}
