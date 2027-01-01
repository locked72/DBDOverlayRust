use eframe::egui;
use egui::emath::GuiRounding;
use egui::{Align, Color32, CornerRadius, Id, Layout, Margin, Pos2, Rect, Response, RichText, Sense, Stroke, Ui, Vec2};

use super::theme::{font_medium, text_medium, ui_palette};
use super::*;

/// Clean Google Sans page header with crisp Bold title and high-legibility subtitle
pub fn page_header(ui: &mut Ui, title: &str, subtitle: &str) {
    let palette = ui_palette(ui);
    let title_sz = if palette.glass {
        26.0
    } else if palette.quiet {
        24.0
    } else {
        24.5
    };
    let sub_sz = 13.2;
    let sub_col = palette.secondary;
    ui.label(text_semibold(title, title_sz, palette.text));
    ui.add_space(if palette.quiet { 3.5 } else { 4.0 });
    ui.label(RichText::new(subtitle).size(sub_sz).color(sub_col));
    ui.add_space(if palette.quiet { 13.0 } else { 16.0 });
}

/// Clear section caption above a settings block or card
pub fn section_label(ui: &mut Ui, text: &str) {
    let palette = ui_palette(ui);
    let col = if palette.glass {
        Color32::from_rgb(196, 212, 236)
    } else if palette.quiet {
        palette.secondary
    } else {
        Color32::from_rgb(176, 196, 224)
    };
    ui.label(text_medium(text, if palette.quiet { 11.6 } else { 11.4 }, col));
    ui.add_space(if palette.quiet { 4.5 } else { 6.0 });
}

/// An inset, feathered highlight. egui tessellates the underlying fill and outline.
pub(crate) fn glass_surface(ui: &Ui, rect: Rect, radius: f32) -> egui::Shape {
    crate::glass_scene::control(ui,rect,radius);
    let rect = rect.round_to_pixels(ui.painter().pixels_per_point());
    if !rect.is_positive() {
        return egui::Shape::Noop;
    }

    let pixel = 1.0 / ui.painter().pixels_per_point();
    let radius = radius.min(rect.height() * 0.5).min(rect.width() * 0.5);
    // Keep the entire highlight inside the stock outline, and fade to zero on
    // both sides so the decoration cannot introduce a second silhouette.
    let insets = [2.8_f32.max(2.4 * pixel), 1.0 + 0.45 * pixel, 0.65 * pixel, 0.1 * pixel];
    if radius <= insets[0] {
        return egui::Shape::Noop;
    }
    let centers = [
        rect.right_bottom() - egui::vec2(radius, radius),
        rect.left_bottom() + egui::vec2(radius, -radius),
        rect.left_top() + egui::vec2(radius, radius),
        rect.right_top() + egui::vec2(-radius, radius),
    ];

    // Choose the arc resolution in physical pixels instead of hard-coding the
    // same polygon for a button at 100% and a large card at 200%.
    let segments = ((3.0 * radius / pixel).sqrt().ceil() as u32).clamp(7, 24);
    let pointer = ui.input(|input| input.pointer.hover_pos());
    let mut mesh = egui::Mesh::default();
    let mut add_point = |point: Pos2, normal: Vec2| {
        let key = (-0.52 * normal.x - 0.85 * normal.y).max(0.0);
        let bounce = (0.8 * normal.x + 0.6 * normal.y).max(0.0);
        let near = pointer.map_or(0.0, |p| (1.0 - p.distance(point) / 88.0).clamp(0.0, 1.0).powi(2));
        // Understated Apple macOS Tahoe smoked-crystal rim (quiet at rest, gentle specular on hover).
        let alphas = [0, (2.0 + 10.0 * key + 22.0 * near) as u8,
            (5.0 + 24.0 * key + 9.0 * bounce + 36.0 * near) as u8, 0];
        for (inset, alpha) in insets.into_iter().zip(alphas) {
            mesh.colored_vertex(point - normal * inset, Color32::from_white_alpha(alpha));
        }
    };
    for (corner, center) in centers.iter().enumerate() {
        for step in 0..=segments {
            let angle = (corner as f32 + step as f32 / segments as f32) * std::f32::consts::FRAC_PI_2;
            let (sin, cos) = angle.sin_cos();
            let normal = egui::vec2(cos, sin);
            let point = *center + normal * radius;
            add_point(point, normal);
            if step == segments {
                let end = centers[(corner + 1) % 4] + normal * radius;
                let steps = (point.distance(end) / 24.0).ceil() as usize;
                for i in 1..steps {
                    add_point(point.lerp(end, i as f32 / steps as f32), normal);
                }
            }
        }
    }
    let count = mesh.vertices.len() as u32 / 4;
    for i in 0..count {
        let start = i * 4;
        let next = ((i + 1) % count) * 4;
        for layer in 0..3 {
            let a = start + layer;
            let b = next + layer;
            mesh.add_triangle(a, a + 1, b + 1);
            mesh.add_triangle(a, b + 1, b);
        }
    }
    egui::Shape::mesh(mesh)
}

/// Clean tonal surface card (Material 3 rounded surfaceContainer / calm Apple Liquid Glass plate / Quiet Graphite structural panel)
pub fn surface_card(ui: &mut Ui, add_contents: impl FnOnce(&mut Ui)) {
    let palette = ui_palette(ui);
    let mut material = None;
    let radius = R_CARD;
    let card = egui::Frame::new()
        .fill(palette.card)
        .stroke(if palette.glass || palette.quiet {
            Stroke::new(1.0_f32, palette.border)
        } else {
            Stroke::new(1.0_f32, Color32::from_rgb(33, 39, 50))
        })
        .corner_radius(CornerRadius::same(radius))
        .shadow(if palette.glass {
            egui::epaint::Shadow { offset: [0, 3], blur: 10, spread: 0, color: Color32::from_black_alpha(38) }
        } else {
            egui::epaint::Shadow::NONE
        })
        .inner_margin(Margin::symmetric(16, 12))
        .show(ui, |ui| {
            if palette.glass { material = Some(ui.painter().add(egui::Shape::Noop)); }
            ui.set_min_width(ui.available_width());
            add_contents(ui);
        });
    if let Some(slot) = material {
        if ui.is_rect_visible(card.response.rect) {
            ui.painter().set(slot, glass_surface(ui, card.response.rect, f32::from(radius)));
        }
    }
}

/// Flat structured settings group for simple tabs in Quiet Graphite (subtle top/bottom hairline
/// dividers with zero nested card chrome), delegating identically to `surface_card` in Google UI & Liquid Glass.
pub fn settings_group(ui: &mut Ui, add_contents: impl FnOnce(&mut Ui)) {
    let palette = ui_palette(ui);
    if !palette.quiet {
        surface_card(ui, add_contents);
        return;
    }
    let paint_line = |ui: &mut Ui| {
        let (rect, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 1.0), Sense::hover());
        ui.painter().line_segment(
            [Pos2::new(rect.left(), rect.center().y), Pos2::new(rect.right(), rect.center().y)],
            Stroke::new(1.0_f32, palette.divider),
        );
    };
    paint_line(ui);
    egui::Frame::NONE
        .inner_margin(Margin::symmetric(2, 8))
        .show(ui, |ui| {
            ui.set_min_width(ui.available_width());
            add_contents(ui);
        });
    paint_line(ui);
}

/// 1px hairline divider inside a card between setting rows
pub fn row_divider(ui: &mut Ui) {
    let palette = ui_palette(ui);
    ui.add_space(4.5);
    let (rect, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 1.0), Sense::hover());
    ui.painter().line_segment(
        [Pos2::new(rect.left(), rect.center().y), Pos2::new(rect.right(), rect.center().y)],
        Stroke::new(1.0_f32, palette.divider),
    );
    ui.add_space(4.5);
}

/// Click-anywhere progressive disclosure row for secondary/advanced settings inside a `settings_group` or `surface_card`.
/// Renders a crisp vector chevron, medium title, and optional muted right-aligned summary when collapsed.
/// Setting `force_open = true` (for example from Feature Search navigation) opens and persists the section.
pub fn disclosure_row(
    ui: &mut Ui,
    id_salt: impl std::hash::Hash,
    title: &str,
    summary: Option<&str>,
    default_open: bool,
    force_open: bool,
    add_contents: impl FnOnce(&mut Ui),
) -> bool {
    let palette = ui_palette(ui);
    let state_id = ui.id().with(("ui_kit_disclosure", id_salt));
    let stored = ui.ctx().data(|d| d.get_temp::<(bool, bool)>(state_id));
    let (mut open, last_default_open) = match stored {
        Some((was_open, prev_def)) => {
            let mut now_open = was_open;
            if force_open || (!prev_def && default_open) {
                now_open = true;
            }
            (now_open, prev_def)
        }
        None => (default_open || force_open, default_open),
    };
    if stored.is_none() || open != stored.unwrap().0 || default_open != last_default_open {
        ui.ctx()
            .data_mut(|d| d.insert_temp(state_id, (open, default_open)));
    }

    let w = ui.available_width().max(120.0);
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(w, 30.0), Sense::click());
    if resp.clicked() {
        open = !open;
        ui.ctx()
            .data_mut(|d| d.insert_temp(state_id, (open, default_open)));
        ui.ctx().request_repaint();
    }
    resp.widget_info(|| {
        egui::WidgetInfo::selected(egui::WidgetType::Button, ui.is_enabled(), open, title)
    });

    let mut truncated = false;
    if ui.is_rect_visible(rect) {
        let hovered = resp.hovered();
        let pressed = resp.is_pointer_button_down_on();
        let painter = ui.painter();
        let fill = if pressed {
            palette.active
        } else if hovered {
            palette.hover
        } else {
            Color32::TRANSPARENT
        };
        if fill != Color32::TRANSPARENT {
            painter.rect_filled(rect, CornerRadius::same(R_CONTROL), fill);
        }
        if resp.has_focus() {
            painter.rect_stroke(
                rect,
                CornerRadius::same(R_CONTROL),
                Stroke::new(1.0_f32, palette.accent),
                egui::StrokeKind::Inside,
            );
        }

        // Vector chevron (right when collapsed, down when expanded)
        let cx = rect.left() + 10.0;
        let cy = rect.center().y;
        let chev_col = if hovered || open {
            palette.text
        } else {
            palette.secondary
        };
        let st = Stroke::new(1.5_f32, chev_col);
        if open {
            painter.line_segment(
                [Pos2::new(cx - 3.6, cy - 1.8), Pos2::new(cx, cy + 2.0)],
                st,
            );
            painter.line_segment(
                [Pos2::new(cx, cy + 2.0), Pos2::new(cx + 3.6, cy - 1.8)],
                st,
            );
        } else {
            painter.line_segment(
                [Pos2::new(cx - 1.8, cy - 3.6), Pos2::new(cx + 2.0, cy)],
                st,
            );
            painter.line_segment(
                [Pos2::new(cx + 2.0, cy), Pos2::new(cx - 1.8, cy + 3.6)],
                st,
            );
        }

        let title_col = if hovered || open {
            palette.text
        } else {
            palette.secondary
        };
        let title_x = rect.left() + 22.0;
        let mut right_limit = rect.right() - 8.0;
        let full_title_w = painter
            .layout_no_wrap(title.to_owned(), font_medium(12.8), title_col)
            .size()
            .x;

        if !open {
            if let Some(sum) = summary.filter(|s| !s.trim().is_empty()) {
                let full_sum_w = painter
                    .layout_no_wrap(
                        sum.to_owned(),
                        egui::FontId::proportional(11.5),
                        palette.muted,
                    )
                    .size()
                    .x;
                let avail_for_sum = (right_limit - (title_x + full_title_w + 14.0)).max(0.0);
                if avail_for_sum >= 36.0 {
                    if full_sum_w > avail_for_sum + 1.0 {
                        truncated = true;
                    }
                    let mut sum_job = egui::text::LayoutJob::single_section(
                        sum.to_owned(),
                        egui::TextFormat::simple(egui::FontId::proportional(11.5), palette.muted),
                    );
                    sum_job.wrap = egui::text::TextWrapping::truncate_at_width(avail_for_sum);
                    let sum_galley = painter.layout_job(sum_job);
                    let sum_w = sum_galley.size().x.min(avail_for_sum);
                    let sum_x = (right_limit - sum_w).max(title_x + full_title_w + 14.0);
                    let sum_clip = Rect::from_min_max(
                        Pos2::new(sum_x, rect.top()),
                        Pos2::new(right_limit, rect.bottom()),
                    );
                    painter.with_clip_rect(sum_clip).galley(
                        Pos2::new(sum_x, cy - sum_galley.size().y * 0.5),
                        sum_galley,
                        palette.muted,
                    );
                    right_limit = (sum_x - 10.0).max(title_x + 24.0);
                } else {
                    truncated = true;
                }
            }
        }

        let max_title_w = (right_limit - title_x).max(24.0);
        if full_title_w > max_title_w + 1.0 {
            truncated = true;
        }
        let mut title_job = egui::text::LayoutJob::single_section(
            title.to_owned(),
            egui::TextFormat::simple(font_medium(12.8), title_col),
        );
        title_job.wrap = egui::text::TextWrapping::truncate_at_width(max_title_w);
        let title_galley = painter.layout_job(title_job);
        let title_clip = Rect::from_min_max(
            Pos2::new(title_x, rect.top()),
            Pos2::new(title_x + max_title_w, rect.bottom()),
        );
        painter.with_clip_rect(title_clip).galley(
            Pos2::new(title_x, cy - title_galley.size().y * 0.5),
            title_galley,
            title_col,
        );
    }
    let resp = resp.on_hover_cursor(egui::CursorIcon::PointingHand);
    if truncated {
        let tip = match summary.filter(|s| !open && !s.trim().is_empty()) {
            Some(sum) => format!("{title} ({sum})"),
            None => title.to_owned(),
        };
        resp.on_hover_text(tip);
    }

    if open {
        ui.add_space(6.0);
        let orig_spacing_x = ui.spacing().item_spacing.x;
        let guide_slot = ui.painter().add(egui::Shape::Noop);
        let body_resp = ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 0.0;
            ui.add_space(10.0);
            ui.vertical(|ui| {
                // Restore parent horizontal spacing so child rows/chips/buttons keep standard gaps.
                ui.spacing_mut().item_spacing.x = orig_spacing_x;
                ui.set_width(ui.available_width());
                add_contents(ui);
            });
        });
        let r = body_resp.response.rect;
        if ui.is_rect_visible(r) && r.height() > 6.0 {
            let line_x = r.left() + 3.0;
            ui.painter().set(
                guide_slot,
                egui::Shape::line_segment(
                    [Pos2::new(line_x, r.top() + 2.0), Pos2::new(line_x, r.bottom() - 2.0)],
                    Stroke::new(2.0_f32, palette.border),
                ),
            );
        }
    }
    open
}

/// Compact keycap badge for hotkeys (e.g. `F8`, `Ctrl+H`)
pub fn kbd(ui: &mut Ui, text: &str) {
    let palette = ui_palette(ui);
    egui::Frame::new()
        .fill(palette.track)
        .stroke(Stroke::new(1.0_f32, palette.border))
        .corner_radius(CornerRadius::same(R_MICRO))
        .inner_margin(Margin::symmetric(6, 2))
        .show(ui, |ui| {
            ui.label(RichText::new(text).monospace().size(10.5).color(palette.secondary));
        });
}

pub(super) fn recommended_badge_colors(glass: bool) -> (Color32, Color32) {
    if glass {
        (
            Color32::from_rgba_premultiplied(112, 176, 141, 185),
            Color32::from_rgb(154, 242, 194),
        )
    } else {
        (
            Color32::from_rgba_premultiplied(86, 154, 119, 175),
            SUCCESS_TEXT,
        )
    }
}

/// Subtle frameless inline metadata label highlighting core hands-free automation settings.
/// Intentionally avoids box fills or borders so it never mimics clickable buttons or `kbd` keycaps.
pub fn recommended_badge(ui: &mut Ui, text: &str) -> Response {
    if text.trim().is_empty() {
        return ui.allocate_exact_size(Vec2::ZERO, Sense::hover()).1;
    }
    let palette = ui_palette(ui);
    let (dot_col, fg) = if palette.quiet {
        (palette.muted, palette.muted)
    } else {
        recommended_badge_colors(palette.glass)
    };
    let font = font_medium(11.4);
    let galley = ui.painter().layout_no_wrap(text.to_owned(), font, fg);
    let dot_r = 1.65_f32;
    let dot_gap = 5.0_f32;
    let total_w = (dot_r * 2.0 + dot_gap + galley.size().x).ceil();
    let total_h = galley.size().y.max(16.0);
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(total_w, total_h), Sense::hover());
    if ui.is_rect_visible(rect) {
        let painter = ui.painter();
        let text_y = rect.center().y - galley.size().y * 0.5 + 0.5;
        let dot_center = Pos2::new(rect.left() + dot_r, rect.center().y + 0.5);
        painter.circle_filled(dot_center, dot_r, dot_col);
        painter.galley(Pos2::new(rect.left() + dot_r * 2.0 + dot_gap, text_y), galley, fg);
    }
    resp
}


pub(super) fn step_spring(ctx: &egui::Context, id: Id, target: f32, stiffness: f32, damping: f32) -> (f32, f32) {
    let dt = ctx.input(|i| i.unstable_dt).clamp(0.001, 0.05);
    let mut s: crate::ui_lens_gl::Spring1D = ctx.data(|d| d.get_temp(id)).unwrap_or_default();
    let (pos, vel, moving) = s.step(target, dt, stiffness, damping);
    ctx.data_mut(|d| d.insert_temp(id, s));
    if moving {
        ctx.request_repaint();
    }
    (pos, vel)
}

/// Tight-tolerance spring for unit `[0, 1]` parameters (e.g. optical glass `lift`) so decay never pops at 0.08.
pub(super) fn step_spring_unit(ctx: &egui::Context, id: Id, target: f32, stiffness: f32, damping: f32) -> (f32, f32) {
    let dt = ctx.input(|i| i.unstable_dt).clamp(0.001, 0.05);
    let mut s: crate::ui_lens_gl::Spring1D = ctx.data(|d| d.get_temp(id)).unwrap_or_default();
    let (pos, vel, moving) = s.step_with_tol(target, dt, stiffness, damping, 0.004, 0.03);
    ctx.data_mut(|d| d.insert_temp(id, s));
    if moving {
        ctx.request_repaint();
    }
    (pos, vel)
}

/// Translucent meniscus and a directional highlight, shared by switch and slider thumbs.
/// At rest renders a crisp high-contrast pearl drop; when pressed, dragged, or sliding (`lift > 0`),
/// morphs into a live OpenGL GLSL magnifying glass droplet refracting the track underneath (iOS 26 style!).
pub(super) fn glass_drop_optical(ui: &Ui, rect: Rect, tint: Color32, lift: f32) {
    let lift = lift.clamp(0.0, 1.0);
    let radius = rect.height().min(rect.width()) * 0.5;
    let rounding = CornerRadius::same(radius.round() as u8);
    let painter = ui.painter();
    let use_gl = crate::ui_lens_gl::is_available() && lift > 0.03;
    if use_gl {
        // Crossfade resting pearl into pure transparent crystal refractor as `lift` rises to 1.0!
        let pearl_alpha = ((1.0 - lift * 0.92) * 212.0).round().clamp(0.0, 212.0) as u8;
        if pearl_alpha > 4 {
            painter.rect_filled(
                rect,
                rounding,
                Color32::from_rgba_unmultiplied(tint.r(), tint.g(), tint.b(), pearl_alpha),
            );
        }
        let pointer = ui.input(|i| i.pointer.hover_pos());
        let tint_rgb = [
            f32::from(tint.r()) / 255.0,
            f32::from(tint.g()) / 255.0,
            f32::from(tint.b()) / 255.0,
        ];
        crate::ui_lens_gl::paint_lens(
            ui,
            crate::ui_lens_gl::GlassLensParams::droplet(rect, lift, tint_rgb, pointer),
        );
    } else {
        painter.rect_filled(rect.translate(egui::vec2(0., 1.)), rounding, Color32::from_black_alpha(48));
        painter.rect_filled(rect, rounding, Color32::from_rgba_unmultiplied(tint.r(), tint.g(), tint.b(), 210));
        painter.add(glass_surface(ui, rect, radius));
        let direction = ui.input(|i| i.pointer.hover_pos()).map_or(-0.4, |p|
            ((p.x - rect.center().x) / 48.).clamp(-1., 1.));
        let focus = rect.center() + egui::vec2(direction * radius * 0.42, -radius * 0.48);
        painter.rect_filled(
            Rect::from_center_size(focus, egui::vec2(radius * 0.74, radius * 0.23)),
            rounding,
            Color32::from_white_alpha(154),
        );
    }
}


/// Draw a small circular status dot via Painter (no Unicode bullet font inconsistencies)
pub fn status_dot(ui: &mut Ui, color: Color32) {
    let (rect, _) = ui.allocate_exact_size(Vec2::splat(9.0), Sense::hover());
    ui.painter().circle_filled(
        rect.center(),
        4.6,
        Color32::from_rgba_unmultiplied(color.r(), color.g(), color.b(), 42),
    );
    ui.painter().circle_filled(rect.center(), 3.0, color);
}

#[allow(dead_code)]
pub fn widget_id(salt: &str) -> Id {
    Id::new(salt)
}

pub(super) fn lerp_color(a: Color32, b: Color32, t: f32) -> Color32 {
    let t = t.clamp(0.0, 1.0);
    let lerp = |u: u8, v: u8| -> u8 { (u as f32 + (v as f32 - u as f32) * t).round() as u8 };
    // Color32 channels are already premultiplied. Multiplying by alpha again
    // causes translucent hover and selection colors to dim during transitions.
    Color32::from_rgba_premultiplied(
        lerp(a.r(), b.r()),
        lerp(a.g(), b.g()),
        lerp(a.b(), b.b()),
        lerp(a.a(), b.a()),
    )
}


/// Crisp single-line framed text input matching `primary_button` / `secondary_button` height
/// with zero-lag hover/focus border, vertically centered text, proportional hint, and Liquid Glass registration.
pub fn styled_text_input(
    ui: &mut Ui,
    text: &mut String,
    hint: &str,
    width: f32,
    height: f32,
    monospace_value: bool,
    char_limit: Option<usize>,
) -> Response {
    let palette = ui_palette(ui);
    let total_w = width.max(72.0);
    let h = height.max(24.0);
    let bg_slot = ui.painter().add(egui::Shape::Noop);
    let pad_x = 10.0;
    let inner_w = (total_w - pad_x * 2.0).max(40.0);

    let alloc = ui.scope_builder(egui::UiBuilder::new().sense(Sense::CLICK), |ui| {
        ui.allocate_ui_with_layout(
            Vec2::new(total_w, h),
            Layout::left_to_right(Align::Center),
            |ui| {
                ui.set_min_size(Vec2::new(total_w, h));
                ui.set_max_size(Vec2::new(total_w, h));
                ui.spacing_mut().item_spacing.x = 0.0;
                ui.add_space(pad_x);
                let font = if monospace_value && !text.is_empty() {
                    egui::FontId::monospace(13.5)
                } else {
                    egui::FontId::proportional(13.0)
                };
                let mut te = egui::TextEdit::singleline(text)
                    .frame(false)
                    .margin(Margin::ZERO)
                    .desired_width(inner_w)
                    .clip_text(true)
                    .font(font)
                    .hint_text(
                        RichText::new(hint)
                            .font(egui::FontId::proportional(12.2))
                            .color(palette.muted),
                    )
                    .vertical_align(Align::Center);
                if !palette.glass {
                    te = te.text_color(palette.text);
                }
                if let Some(limit) = char_limit {
                    te = te.char_limit(limit);
                }
                let r = ui.add_sized([inner_w, (h - 4.0).max(16.0)], te);
                ui.add_space(pad_x);
                r
            },
        )
        .inner
    });

    let bg_resp = alloc.response;
    let frame_rect = bg_resp.rect;
    let resp = alloc.inner;
    let enabled = ui.is_enabled();
    let frame_hovered = enabled && (bg_resp.hovered() || resp.hovered());
    if enabled && bg_resp.hovered() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::Text);
    }
    if enabled && bg_resp.clicked() && !resp.has_focus() {
        resp.request_focus();
    }

    if ui.is_rect_visible(frame_rect) {
        let stroke = if resp.has_focus() {
            Stroke::new(1.5_f32, palette.accent)
        } else if frame_hovered {
            Stroke::new(1.0_f32, palette.strong_border)
        } else {
            Stroke::new(1.0_f32, palette.border)
        };
        let shape = egui::Shape::Rect(egui::epaint::RectShape::new(
            frame_rect,
            CornerRadius::same(R_CONTROL),
            palette.track,
            stroke,
            egui::StrokeKind::Inside,
        ));
        ui.painter().set(bg_slot, shape);
        if resp.has_focus() {
            let halo_col = Color32::from_rgba_unmultiplied(
                palette.accent.r(),
                palette.accent.g(),
                palette.accent.b(),
                56,
            );
            ui.painter().rect_stroke(
                frame_rect.expand(1.5),
                CornerRadius::same(R_CONTROL + 1),
                Stroke::new(1.0_f32, halo_col),
                egui::StrokeKind::Outside,
            );
        }
        if palette.glass {
            crate::glass_scene::control(ui, frame_rect, f32::from(R_CONTROL));
        }
    }
    resp
}

/// Crisp desktop search input (6px radius matching buttons & dropdowns) with inline magnifying glass and clear (`×`).
pub fn search_input(ui: &mut Ui, text: &mut String, hint: &str, width: f32) -> Response {
    let palette = ui_palette(ui);
    let mut resp = None;
    let mut clr_hovered = false;
    let total_w = width.max(88.0);
    let bg_slot = (!palette.glass).then(|| ui.painter().add(egui::Shape::Noop));
    let pill = egui::Frame::new()
        .fill(if palette.glass { palette.track } else { Color32::TRANSPARENT })
        // Keep 1pt stroke width on Frame even when manually painted so total_margin() preserves exact 2pt layout geometry.
        .stroke(Stroke::new(
            1.0_f32,
            if palette.glass { palette.border } else { Color32::TRANSPARENT },
        ))
        .corner_radius(CornerRadius::same(R_CONTROL))
        .inner_margin(Margin::symmetric(9, 2));
    let bg_sense = if palette.glass { Sense::hover() } else { Sense::CLICK };
    let scope_resp = ui.scope_builder(egui::UiBuilder::new().sense(bg_sense), |ui| {
        pill.show(ui, |ui| {
            let inner_w = (total_w - 20.0).max(56.0);
            ui.allocate_ui_with_layout(
                Vec2::new(inner_w, 24.0),
                Layout::left_to_right(Align::Center),
                |ui| {
                    ui.set_min_width(inner_w);
                    ui.set_max_height(24.0);
                    ui.spacing_mut().item_spacing.x = 6.0;
                    // Inline vector magnifying glass icon
                    let (icon_rect, _) = ui.allocate_exact_size(Vec2::splat(14.0), Sense::hover());
                    if ui.is_rect_visible(icon_rect) {
                        let c = icon_rect.center() + egui::vec2(-1.2, -1.2);
                        let st = Stroke::new(1.35_f32, palette.muted);
                        ui.painter().circle_stroke(c, 4.1, st);
                        ui.painter().line_segment(
                            [c + egui::vec2(2.9, 2.9), c + egui::vec2(5.6, 5.6)],
                            st,
                        );
                    }
                    let clear_w = if text.is_empty() { 0.0 } else { 22.0 };
                    let field_w = (ui.available_width() - clear_w).max(36.0);
                    let mut te = egui::TextEdit::singleline(text)
                        .frame(false)
                        .vertical_align(Align::Center);
                    if palette.glass {
                        te = te.hint_text(hint);
                    } else {
                        te = te
                            .text_color(palette.text)
                            .hint_text(RichText::new(hint).color(palette.muted));
                    }
                    let mut r = ui.add_sized([field_w, 22.0], te);
                    if !text.is_empty() {
                        let clr = ui
                            .add(
                                egui::Button::new(
                                    RichText::new("×").size(13.5).color(palette.secondary),
                                )
                                .fill(Color32::TRANSPARENT)
                                .stroke(Stroke::NONE)
                                .corner_radius(CornerRadius::same(R_MICRO))
                                .min_size(Vec2::new(18.0, 18.0)),
                            )
                            .on_hover_cursor(egui::CursorIcon::PointingHand);
                        clr_hovered = clr.hovered();
                        if clr.clicked() {
                            text.clear();
                            if !palette.glass {
                                r.request_focus();
                            }
                            r.mark_changed();
                        }
                    }
                    resp = Some(r);
                },
            );
        })
    });
    let bg_resp = scope_resp.response;
    let frame_rect = scope_resp.inner.response.rect;
    let r = resp.unwrap();
    if let Some(slot) = bg_slot {
        let enabled = ui.is_enabled();
        if enabled && bg_resp.hovered() {
            ui.ctx().set_cursor_icon(egui::CursorIcon::Text);
        }
        if enabled && bg_resp.clicked() && !r.has_focus() {
            r.request_focus();
        }
        if ui.is_rect_visible(frame_rect) {
            let hovered = enabled && (bg_resp.hovered() || r.hovered() || clr_hovered);
            let stroke = if r.has_focus() {
                Stroke::new(1.3_f32, palette.accent)
            } else if hovered {
                Stroke::new(1.0_f32, palette.strong_border)
            } else {
                Stroke::new(1.0_f32, palette.border)
            };
            ui.painter().set(
                slot,
                egui::Shape::Rect(egui::epaint::RectShape::new(
                    frame_rect,
                    CornerRadius::same(R_CONTROL),
                    palette.track,
                    stroke,
                    egui::StrokeKind::Inside,
                )),
            );
        }
    }
    if palette.glass {
        crate::glass_scene::control(ui, frame_rect, f32::from(R_CONTROL));
    }
    r
}

/// Clean borderless recessed scrollable list container with concentric 8px radius inside 10px cards.
pub fn list_box(
    ui: &mut Ui,
    id_salt: impl std::hash::Hash,
    min_h: f32,
    max_h: f32,
    add_contents: impl FnOnce(&mut Ui),
) {
    let palette = ui_palette(ui);
    let bg = if palette.glass {
        Color32::from_rgba_premultiplied(5, 8, 13, 62)
    } else {
        palette.track
    };
    egui::Frame::new()
        .fill(bg)
        .stroke(Stroke::NONE)
        .corner_radius(CornerRadius::same(R_CONTAINER))
        .inner_margin(Margin::symmetric(6, 6))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            egui::ScrollArea::vertical()
                .id_salt(id_salt)
                .min_scrolled_height(min_h)
                .max_height(max_h.max(min_h))
                .auto_shrink([false; 2])
                .drag_to_scroll(false)
                .scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::VisibleWhenNeeded)
                .show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    add_contents(ui);
                });
        });
}

/// Left-aligned selectable list row with primary title, subtle secondary subtitle,
/// smooth Material 3 hover/selection pill, and soft Google accent indicator.
pub fn list_item_row(
    ui: &mut Ui,
    selected: bool,
    title: &str,
    subtitle: Option<&str>,
) -> Response {
    let palette = ui_palette(ui);
    let w = ui.available_width().max(40.0);
    let h = if subtitle.is_some() { 42.0 } else { 30.0 };
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(w, h), Sense::click());
    if ui.is_rect_visible(rect) {
        let hovered = resp.hovered();
        let fill = if selected {
            palette.active
        } else if hovered {
            palette.hover
        } else {
            Color32::TRANSPARENT
        };
        let r = f32::from(R_CONTROL);
        let painter = ui.painter();
        if fill != Color32::TRANSPARENT {
            painter.rect_filled(rect, r, fill);
        }
        if selected {
            let accent_bar = Rect::from_min_size(
                Pos2::new(rect.left() + 4.0, rect.top() + 7.0),
                Vec2::new(2.8, rect.height() - 14.0),
            );
            painter.rect_filled(accent_bar, 1.4, palette.accent);
        }

        let left_pad = if selected { 14.0 } else { 11.0 };
        let text_clip = Rect::from_min_max(
            Pos2::new(rect.left() + left_pad, rect.top() + 2.0),
            Pos2::new((rect.right() - 8.0).max(rect.left() + left_pad + 4.0), rect.bottom() - 2.0),
        );
        let clipped = painter.with_clip_rect(text_clip);
        let title_col = if selected {
            palette.accent_on_container
        } else if hovered {
            palette.text
        } else {
            palette.secondary
        };
        if let Some(sub) = subtitle {
            let title_pos = Pos2::new(text_clip.left(), rect.top() + 5.0);
            clipped.text(
                title_pos,
                egui::Align2::LEFT_TOP,
                title,
                if selected { font_medium(12.5) } else { egui::FontId::proportional(12.5) },
                title_col,
            );
            let sub_pos = Pos2::new(text_clip.left(), rect.top() + 22.0);
            clipped.text(
                sub_pos,
                egui::Align2::LEFT_TOP,
                sub,
                egui::FontId::proportional(10.8),
                palette.muted,
            );
        } else {
            let title_pos = Pos2::new(text_clip.left(), rect.center().y);
            clipped.text(
                title_pos,
                egui::Align2::LEFT_CENTER,
                title,
                if selected { font_medium(12.3) } else { egui::FontId::proportional(12.2) },
                title_col,
            );
        }
    }
    resp.on_hover_cursor(egui::CursorIcon::PointingHand)
}
