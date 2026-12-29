use std::ops::RangeInclusive;

use eframe::egui;
use egui::{
    Align, Color32, CornerRadius, FontId, Layout, Margin, Mesh, Pos2, Rect, Response, RichText,
    Sense, Shape, Stroke, StrokeKind, Ui, Vec2,
};

use crate::config::UiLang;
use crate::onevone::{PALETTE, PRIDE_STOPS};

use super::surfaces::lerp_color;
use super::theme::{font_semibold, text_medium, ui_palette};
use super::{clean_slider, R_CONTAINER, R_CONTROL};

pub const R_OT_CARD: u8 = 12;
pub const OT_HEADER_BG: Color32 = Color32::from_rgb(18, 18, 18);        // #121212
pub const OT_HEADER_BORDER: Color32 = Color32::from_rgb(37, 37, 37);    // #252525
pub const OT_SIDEBAR_CARD: Color32 = Color32::from_rgb(22, 22, 22);     // #161616
pub const OT_RECESSED_INPUT: Color32 = Color32::from_rgb(6, 6, 6);      // #060606
pub const OT_AUTO_BG: Color32 = Color32::from_rgb(30, 18, 52);          // #1E1234
pub const OT_AUTO_BORDER: Color32 = Color32::from_rgb(124, 77, 219);    // #7C4DDB
pub const OT_AUTO_TEXT: Color32 = Color32::from_rgb(171, 141, 255);     // #AB8DFF
pub const OT_GRADIENT_LEFT: Color32 = Color32::from_rgb(251, 122, 184); // #FB7AB8
pub const OT_GRADIENT_MID: Color32 = Color32::from_rgb(192, 118, 249);  // #C076F9
pub const OT_GRADIENT_RIGHT: Color32 = Color32::from_rgb(95, 173, 255); // #5FADFF

fn sample_tri_gradient(t: f32) -> Color32 {
    let t = t.clamp(0.0, 1.0);
    if t <= 0.5 {
        lerp_color(OT_GRADIENT_LEFT, OT_GRADIENT_MID, t * 2.0)
    } else {
        lerp_color(OT_GRADIENT_MID, OT_GRADIENT_RIGHT, (t - 0.5) * 2.0)
    }
}

/// Paints crisp horizontal 3-stop gradient text (`#FB7AB8 → #C076F9 → #5FADFF`) preserving exact glyph spacing.
pub fn paint_gradient_text(
    painter: &egui::Painter,
    pos: Pos2,
    text: &str,
    font: FontId,
) -> Vec2 {
    let full = painter.layout_no_wrap(text.to_owned(), font.clone(), Color32::WHITE);
    let total_size = full.size();
    let total_w = total_size.x.max(1.0);
    let mut prefix = String::with_capacity(text.len());
    let mut prev_x = 0.0_f32;
    let mut char_buf = [0u8; 4];
    for ch in text.chars() {
        prefix.push(ch);
        let next_x = painter
            .layout_no_wrap(prefix.clone(), font.clone(), Color32::WHITE)
            .size()
            .x;
        if !ch.is_whitespace() {
            let mid_t = ((prev_x + next_x) * 0.5 / total_w).clamp(0.0, 1.0);
            let col = sample_tri_gradient(mid_t);
            let s = ch.encode_utf8(&mut char_buf);
            let g = painter.layout_no_wrap(s.to_owned(), font.clone(), col);
            painter.galley(Pos2::new(pos.x + prev_x, pos.y), g, col);
        }
        prev_x = next_x;
    }
    total_size
}

/// Allocates and renders an OverlayTools `#FB7AB8 → #C076F9 → #5FADFF` gradient heading label.
pub fn gradient_label(ui: &mut Ui, text: &str, size: f32) -> Response {
    let font = font_semibold(size);
    let measured = ui
        .painter()
        .layout_no_wrap(text.to_owned(), font.clone(), Color32::WHITE)
        .size();
    let (rect, resp) = ui.allocate_exact_size(measured, Sense::hover());
    if ui.is_rect_visible(rect) {
        paint_gradient_text(ui.painter(), rect.min, text, font);
    }
    resp
}

/// Signature violet `AUTO` badge (`#7C4DDB` border / `#AB8DFF` ink) highlighting our CV-automated modules.
pub fn auto_badge(ui: &mut Ui, text: &str) -> Response {
    let font = font_semibold(9.5);
    let galley = ui.painter().layout_no_wrap(text.to_owned(), font, OT_AUTO_TEXT);
    let sz = Vec2::new((galley.size().x + 12.0).ceil(), (galley.size().y + 5.0).max(16.0));
    let (rect, resp) = ui.allocate_exact_size(sz, Sense::hover());
    if ui.is_rect_visible(rect) {
        let p = ui.painter();
        p.rect(
            rect,
            CornerRadius::same(5),
            OT_AUTO_BG,
            Stroke::new(1.0_f32, OT_AUTO_BORDER),
            StrokeKind::Inside,
        );
        p.galley(
            Pos2::new(
                rect.center().x - galley.size().x * 0.5,
                rect.center().y - galley.size().y * 0.5,
            ),
            galley,
            OT_AUTO_TEXT,
        );
    }
    resp
}

/// Crisp OverlayTools `-1` (crimson tinted) or `+1` (emerald tinted) score stepper button.
pub fn stepper_button(ui: &mut Ui, label: &str, positive: bool) -> Response {
    let (bg, brd, fg) = if positive {
        (
            Color32::from_rgb(14, 23, 17),  // #0E1711
            Color32::from_rgb(25, 61, 38),  // #193D26
            Color32::from_rgb(110, 231, 154), // #6EE79A
        )
    } else {
        (
            Color32::from_rgb(25, 16, 16),  // #191010
            Color32::from_rgb(67, 34, 34),  // #432222
            Color32::from_rgb(251, 143, 143), // #FB8F8F
        )
    };
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(34.0, 28.0), Sense::click());
    if ui.is_rect_visible(rect) {
        let hovered = resp.hovered();
        let fill = if hovered {
            Color32::from_rgb(
                bg.r().saturating_add(10),
                bg.g().saturating_add(10),
                bg.b().saturating_add(10),
            )
        } else {
            bg
        };
        let p = ui.painter();
        p.rect(
            rect,
            CornerRadius::same(7),
            fill,
            Stroke::new(1.0_f32, if hovered { fg } else { brd }),
            StrokeKind::Inside,
        );
        p.text(
            rect.center(),
            egui::Align2::CENTER_CENTER,
            label,
            font_semibold(12.5),
            fg,
        );
    }
    resp.on_hover_cursor(egui::CursorIcon::PointingHand)
}

/// OverlayTools v2.0 crisp outlined dark button (`#151515` fill / `#363636` border / `#FFFFFF` text).
pub fn ot_outlined_button(ui: &mut Ui, label: &str, min_size: Vec2) -> Response {
    let font = font_semibold(11.6);
    let tw = ui.fonts(|f| f.layout_no_wrap(label.to_owned(), font.clone(), Color32::WHITE).size().x);
    let sz = Vec2::new((tw + 24.0).max(min_size.x), min_size.y.max(28.0));
    let (rect, resp) = ui.allocate_exact_size(sz, Sense::click());
    if ui.is_rect_visible(rect) {
        let hovered = resp.hovered();
        let pressed = resp.is_pointer_button_down_on();
        let fill = if pressed {
            Color32::from_rgb(34, 34, 40)
        } else if hovered {
            Color32::from_rgb(28, 28, 34)
        } else {
            Color32::from_rgb(21, 21, 21) // #151515
        };
        let stroke = if hovered || pressed {
            Color32::from_rgb(92, 92, 104)
        } else {
            Color32::from_rgb(54, 54, 54) // #363636
        };
        let p = ui.painter();
        p.rect(
            rect,
            CornerRadius::same(7),
            fill,
            Stroke::new(1.0_f32, stroke),
            StrokeKind::Inside,
        );
        p.text(rect.center(), egui::Align2::CENTER_CENTER, label, font, Color32::WHITE);
    }
    resp.on_hover_cursor(egui::CursorIcon::PointingHand)
}

fn paint_horizontal_gradient_quad(painter: &egui::Painter, rect: Rect, stops: &[(f32, Color32)]) {
    if stops.len() < 2 || !rect.is_positive() {
        return;
    }
    let mut mesh = Mesh::default();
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
    painter.add(Shape::mesh(mesh));
}

/// Exact **2×14 (28-swatch)** glossy gradient accent grid (including Pride Rainbow at Row 2 Col 9).
pub fn accent_swatch_grid_2x14(ui: &mut Ui, selected_idx: &mut usize, lang: UiLang) -> bool {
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
                        // Glossy top sheen highlight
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

/// Result of user interactions inside `overlay_tools_hero_card`.
#[derive(Default)]
pub struct OtHeroActions {
    pub scale_changed: bool,
    pub toggle_lock: bool,
    pub open_position: bool,
    pub configure_clicked: bool,
}

/// OverlayTools v2.0 top Hero card:
/// - Row 1: Gradient uppercase H1 (`1v1 TIMER OVERLAY`, etc.) + optional `AUTO` violet badge + `CONFIGURE` button
/// - Hairline `#242424` divider
/// - Row 2: Inline `Scale` white-filled slider + boxed `%` + `Locked / Unlocked` & `Position` quick toggles
#[allow(clippy::too_many_arguments)]
pub fn overlay_tools_hero_card(
    ui: &mut Ui,
    title: &str,
    auto_label: Option<&str>,
    scale_val: Option<(&mut i32, RangeInclusive<i32>)>,
    locked: bool,
    configure_open: Option<bool>,
    lang: UiLang,
) -> OtHeroActions {
    let palette = ui_palette(ui);
    let mut actions = OtHeroActions::default();

    egui::Frame::new()
        .fill(palette.card)
        .stroke(Stroke::new(1.0_f32, palette.border))
        .corner_radius(CornerRadius::same(R_OT_CARD))
        .inner_margin(Margin::symmetric(18, 14))
        .show(ui, |ui| {
            ui.set_min_width(ui.available_width());
            // Row 1: Gradient title + AUTO badge + CONFIGURE button
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 8.0;
                gradient_label(ui, title, 18.5);
                if let Some(badge) = auto_label {
                    auto_badge(ui, badge);
                }
                if let Some(cfg_open) = configure_open {
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        let lbl = if cfg_open {
                            lang.t("СКРЫТЬ", "HIDE")
                        } else {
                            lang.t("НАСТРОИТЬ", "CONFIGURE")
                        };
                        if ot_outlined_button(ui, lbl, Vec2::new(98.0, 28.0)).clicked() {
                            actions.configure_clicked = true;
                        }
                    });
                }
            });

            if let Some((scale_ref, range)) = scale_val {
                ui.add_space(10.0);
                let (div_r, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 1.0), Sense::hover());
                ui.painter().line_segment(
                    [Pos2::new(div_r.left(), div_r.center().y), Pos2::new(div_r.right(), div_r.center().y)],
                    Stroke::new(1.0_f32, palette.divider),
                );
                ui.add_space(10.0);

                // Row 2: Scale slider + boxed % + Locked & Position quick toggles
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 10.0;
                    // Minimal vector gauge icon
                    let (g_rect, _) = ui.allocate_exact_size(Vec2::splat(16.0), Sense::hover());
                    if ui.is_rect_visible(g_rect) {
                        let c = g_rect.center();
                        let st = Stroke::new(1.3_f32, palette.muted);
                        ui.painter().circle_stroke(c, 5.8, st);
                        ui.painter().line_segment([c, Pos2::new(c.x + 3.2, c.y - 2.6)], st);
                    }
                    ui.label(text_medium(lang.t("Масштаб", "Scale"), 12.6, palette.secondary));
                    let slider_w = (ui.available_width() - 310.0).clamp(84.0, 176.0);
                    if clean_slider(ui, scale_ref, range, "%", slider_w) {
                        actions.scale_changed = true;
                    }
                    if super::reset_value_button(ui, scale_ref, 100, "100%") {
                        actions.scale_changed = true;
                    }

                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        ui.spacing_mut().item_spacing.x = 10.0;
                        let pos_btn = ui
                            .add(
                                egui::Button::new(text_medium(lang.t("Позиция", "Position"), 12.0, palette.secondary))
                                    .fill(Color32::TRANSPARENT)
                                    .stroke(Stroke::new(1.0_f32, Color32::TRANSPARENT))
                                    .corner_radius(CornerRadius::same(R_CONTROL))
                                    .min_size(Vec2::new(0.0, 26.0)),
                            )
                            .on_hover_cursor(egui::CursorIcon::PointingHand)
                            .on_hover_text(lang.t(
                                "Открыть редактор HUD / сбросить позицию",
                                "Open HUD Editor / reset overlay position",
                            ));
                        if pos_btn.clicked() {
                            actions.open_position = true;
                        }

                        let lock_lbl = if locked {
                            lang.t("Закреплён", "Locked")
                        } else {
                            lang.t("Свободен", "Unlocked")
                        };
                        let lock_col = if locked { palette.secondary } else { palette.status_warn };
                        let lock_btn = ui
                            .add(
                                egui::Button::new(text_medium(lock_lbl, 12.0, lock_col))
                                    .fill(if locked { Color32::TRANSPARENT } else { Color32::from_rgb(38, 30, 16) })
                                    .stroke(if locked {
                                        Stroke::NONE
                                    } else {
                                        Stroke::new(1.0_f32, Color32::from_rgb(112, 82, 28))
                                    })
                                    .corner_radius(CornerRadius::same(R_CONTROL))
                                    .min_size(Vec2::new(0.0, 26.0)),
                            )
                            .on_hover_cursor(egui::CursorIcon::PointingHand)
                            .on_hover_text(lang.t(
                                "Разблокировать перетаскивание оверлеев поверх игры",
                                "Toggle dragging overlays over DBD",
                            ));
                        if lock_btn.clicked() {
                            actions.toggle_lock = true;
                        }
                    });
                });
            }
        });
    actions
}

/// Nested dark `#0A0A0A` subcard used inside OverlayTools `#111111` cards (e.g. `Name background` bar, Player subcards).
pub fn ot_subcard(ui: &mut Ui, add_contents: impl FnOnce(&mut Ui)) {
    let palette = ui_palette(ui);
    egui::Frame::new()
        .fill(palette.track)
        .stroke(Stroke::new(1.0_f32, palette.border))
        .corner_radius(CornerRadius::same(R_CONTAINER + 2))
        .inner_margin(Margin::symmetric(14, 12))
        .show(ui, |ui| {
            ui.set_min_width(ui.available_width());
            add_contents(ui);
        });
}

/// Helper for uppercase tracking-style OverlayTools section card heading (`PLAYERS & SCORE`, `APPEARANCE`, etc.).
pub fn ot_card_heading(ui: &mut Ui, title: &str) {
    ui.label(RichText::new(title).font(font_semibold(13.0)).color(Color32::WHITE));
}
