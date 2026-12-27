use eframe::egui;
use egui::{Color32, CornerRadius, Id, Pos2, Rect, Response, Sense, Stroke, StrokeKind, Ui, Vec2};

use super::surfaces::{glass_surface, lerp_color, recommended_badge_colors, step_spring, step_spring_unit};
use super::theme::{font_medium, font_semibold, ui_palette, UiPalette};
use super::*;

#[derive(Clone, Copy)]
pub struct SidebarNavItem<'a, T> {
    pub section_header: Option<&'a str>,
    pub id: T,
    pub live_dot: bool,
    pub label: &'a str,
    pub recommended_label: Option<&'a str>,
    pub icon: NavIcon,
}

/// Unified sidebar navigation list with optional uppercase section headers and:
/// - In Liquid Glass: spring-sliding iOS 26 magnifying glass droplet strictly during clicks/motion/scrubbing,
///   settling into a calm smoked-crystal stadium pill at rest.
/// - In Google UI: spring-sliding Material 3 Expressive tonal stadium pill (`#1C3454`) with filled two-tone icons.
pub fn sidebar_nav_grouped<T: PartialEq + Copy>(
    ui: &mut Ui,
    current: T,
    items: &[SidebarNavItem<'_, T>],
) -> Option<T> {
    let palette = ui_palette(ui);
    let use_gl_lens = palette.glass && crate::ui_lens_gl::is_available();
    sidebar_nav_grouped_inner(ui, current, items, palette, use_gl_lens)
}

#[cfg(test)]
pub(super) fn sidebar_nav_grouped_with_gl_lens<T: PartialEq + Copy>(
    ui: &mut Ui,
    current: T,
    items: &[SidebarNavItem<'_, T>],
    use_gl_lens: bool,
) -> Option<T> {
    let palette = ui_palette(ui);
    sidebar_nav_grouped_inner(ui, current, items, palette, use_gl_lens)
}

/// Keeps the active pill glued to the same tab when rows above expand/collapse or the active row
/// gains/loses a recommended subtitle on a template switch (without disturbing tab-switch glides).
fn sync_same_item_layout_shift(
    ctx: &egui::Context,
    group_id: Id,
    active_idx: Option<usize>,
    target_y: f32,
    target_h: f32,
    scrub_active: bool,
) {
    let state_id = group_id.with("layout_anchor");
    let prev: Option<(Option<usize>, f32, f32)> = ctx.data(|d| d.get_temp(state_id));
    if !scrub_active {
        if let Some((prev_idx, prev_y, prev_h)) = prev {
            if prev_idx.is_some() && prev_idx == active_idx {
                let dy = target_y - prev_y;
                let dh = target_h - prev_h;
                if dy.abs() > 0.01 {
                    ctx.data_mut(|d| {
                        if let Some(mut s) = d.get_temp::<crate::ui_lens_gl::Spring1D>(group_id.with("sy")) {
                            if s.initialized {
                                s.pos += dy;
                                d.insert_temp(group_id.with("sy"), s);
                            }
                        }
                    });
                }
                if dh.abs() > 0.01 {
                    ctx.data_mut(|d| {
                        if let Some(mut s) = d.get_temp::<crate::ui_lens_gl::Spring1D>(group_id.with("sh")) {
                            if s.initialized {
                                s.pos = (s.pos + dh).max(20.0);
                                d.insert_temp(group_id.with("sh"), s);
                            }
                        }
                    });
                }
            }
        }
    }
    ctx.data_mut(|d| {
        if scrub_active {
            // Clear anchor while scrubbing so release smoothly springs back into `active_rect`.
            d.remove::<(Option<usize>, f32, f32)>(state_id);
        } else {
            d.insert_temp(state_id, (active_idx, target_y, target_h));
        }
    });
}

fn sidebar_nav_grouped_inner<T: PartialEq + Copy>(
    ui: &mut Ui,
    current: T,
    items: &[SidebarNavItem<'_, T>],
    palette: UiPalette,
    use_gl_lens: bool,
) -> Option<T> {
    let (_, rec_col) = recommended_badge_colors(palette.glass);

    let group_id = Id::new(if palette.glass {
        "sidebar_nav_glass_lens"
    } else if palette.quiet {
        "sidebar_nav_quiet_pill"
    } else {
        "sidebar_nav_m3_pill"
    });
    let rest_layer = ui.painter().add(egui::Shape::Noop);
    let origin_y = ui.cursor().top();
    let mut clicked = None;
    let mut active_rect = None;
    let mut active_idx = None;
    let mut item_rects: Vec<(T, Rect)> = Vec::with_capacity(items.len());
    let mut any_pressed = false;

    for (idx, item) in items.iter().enumerate() {
        let SidebarNavItem {
            section_header,
            id,
            live_dot,
            label,
            recommended_label,
            icon,
        } = *item;
        let rec_sub = recommended_label.filter(|s| !s.trim().is_empty());
        if let Some(header) = section_header {
            if idx > 0 {
                ui.add_space(10.0);
            }
            let (hrect, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 17.0), Sense::hover());
            if ui.is_rect_visible(hrect) {
                ui.painter().text(
                    Pos2::new(hrect.left() + 12.0, hrect.center().y),
                    egui::Align2::LEFT_CENTER,
                    header,
                    font_semibold(10.0),
                    palette.muted,
                );
            }
            ui.add_space(2.0);
        }
        let active = current == id;
        // Quiet Graphite keeps every sidebar nav tab compact single-line (no noisy 2-line badges).
        let show_two_line_rec = !palette.quiet && rec_sub.is_some();
        let show_quiet_rec = palette.quiet && rec_sub.is_some();
        let row_h = if show_two_line_rec { 41.0 } else { 31.0 };
        let size = Vec2::new(ui.available_width(), row_h);
        let (rect, resp) = ui.allocate_exact_size(size, Sense::click());
        resp.widget_info(|| {
            let acc_label = match rec_sub {
                Some(sub) => format!("{label}, {sub}"),
                None => label.to_owned(),
            };
            egui::WidgetInfo::selected(egui::WidgetType::Button, ui.is_enabled(), active, acc_label)
        });
        if ui.is_rect_visible(rect) {
            let painter = ui.painter();
            let hover = ui.ctx().animate_bool_with_time(resp.id.with("hover"), resp.hovered() && !active, 0.14);
            if hover > 0.01 {
                let hover_target = if palette.glass {
                    Color32::from_rgba_unmultiplied(186, 206, 232, 18)
                } else {
                    palette.hover
                };
                let fill = lerp_color(Color32::TRANSPARENT, hover_target, hover);
                painter.rect_filled(rect, CornerRadius::same(R_NAV), fill);
            }
            let icon_col = if active {
                palette.accent
            } else if resp.hovered() {
                palette.text
            } else {
                palette.muted
            };
            let icon_origin = Pos2::new(rect.left() + 18.0, rect.center().y);
            draw_nav_icon_scaled(painter, icon_origin, icon, icon_col, active, 0.96);

            let text_col = if active {
                palette.accent_on_container
            } else if resp.hovered() {
                palette.text
            } else {
                palette.secondary
            };
            let text_font = if active {
                font_medium(12.8)
            } else {
                egui::FontId::proportional(12.7)
            };
            let right_reserve = 10.0
                + if live_dot { 14.0 } else { 0.0 }
                + if show_quiet_rec { 14.0 } else { 0.0 };
            let text_rect = Rect::from_min_max(
                Pos2::new(rect.left() + 35.0, rect.top()),
                Pos2::new((rect.right() - right_reserve).max(rect.left() + 38.0), rect.bottom()),
            );
            let clipped = painter.with_clip_rect(text_rect);
            if let Some(sub) = rec_sub.filter(|_| show_two_line_rec) {
                let title_galley = painter.layout_no_wrap(label.to_owned(), text_font, text_col);
                let sub_galley = painter.layout_no_wrap(sub.to_owned(), font_medium(10.4), rec_col);
                let title_h = title_galley.size().y;
                let line_gap = 0.0_f32;
                let stack_h = title_h + line_gap + sub_galley.size().y;
                let top_y = rect.center().y - stack_h * 0.5;
                clipped.galley(Pos2::new(rect.left() + 35.0, top_y), title_galley, text_col);
                clipped.galley(
                    Pos2::new(rect.left() + 35.0, top_y + title_h + line_gap),
                    sub_galley,
                    rec_col,
                );
            } else {
                clipped.text(
                    Pos2::new(rect.left() + 35.0, rect.center().y),
                    egui::Align2::LEFT_CENTER,
                    label,
                    text_font,
                    text_col,
                );
            }
            if show_quiet_rec {
                // Quiet single-line recommendation diamond marker (zero font glyph fallback, muted neutral)
                let rx = rect.right() - if live_dot { 24.0 } else { 12.0 };
                let cy = rect.center().y;
                let r = 2.6_f32;
                let diamond = vec![
                    Pos2::new(rx, cy - r),
                    Pos2::new(rx + r, cy),
                    Pos2::new(rx, cy + r),
                    Pos2::new(rx - r, cy),
                ];
                painter.add(egui::Shape::convex_polygon(diamond, palette.muted, Stroke::NONE));
            }
            if live_dot {
                let dot_pos = Pos2::new(rect.right() - 12.0, rect.center().y);
                let ok = palette.status_ok;
                painter.circle_filled(dot_pos, 5.0, Color32::from_rgba_unmultiplied(ok.r(), ok.g(), ok.b(), 36));
                painter.circle_filled(dot_pos, 2.7, ok);
            }
        }
        let mut resp = resp.on_hover_cursor(egui::CursorIcon::PointingHand);
        if show_quiet_rec {
            if let Some(sub) = rec_sub {
                resp = resp.on_hover_text(sub);
            }
        }
        if active {
            active_rect = Some(rect);
            active_idx = Some(idx);
        }
        if resp.is_pointer_button_down_on() {
            any_pressed = true;
        }
        if resp.clicked() && !active {
            clicked = Some(id);
        }
        item_rects.push((id, rect));
    }

    if !use_gl_lens {
        // Material 3 Expressive (or software glass fallback): smooth spring-gliding tonal stadium pill
        if let Some(mut rect) = active_rect {
            let target_y = rect.top() - origin_y;
            let target_h = rect.height();
            sync_same_item_layout_shift(ui.ctx(), group_id, active_idx, target_y, target_h, false);
            let (anim_y, _) = step_spring(ui.ctx(), group_id.with("sy"), target_y, 340.0, 28.0);
            let (anim_h, _) = step_spring(ui.ctx(), group_id.with("sh"), target_h, 340.0, 28.0);
            rect.min.y = origin_y + anim_y;
            rect.max.y = rect.min.y + anim_h.max(20.0);
            let fill = if palette.glass {
                Color32::from_rgba_premultiplied(36, 64, 102, 204)
            } else {
                palette.active
            };
            let shape = egui::Shape::rect_filled(rect, CornerRadius::same(R_NAV), fill);
            if palette.glass {
                ui.painter().set(rest_layer, egui::Shape::Vec(vec![shape, glass_surface(ui, rect, f32::from(R_NAV))]));
            } else if palette.quiet {
                let bar = Rect::from_min_size(
                    Pos2::new(rect.left(), rect.top() + 6.0),
                    Vec2::new(2.2, (rect.height() - 12.0).max(6.0)),
                );
                ui.painter().set(
                    rest_layer,
                    egui::Shape::Vec(vec![
                        shape,
                        egui::Shape::rect_filled(bar, CornerRadius::same(1), palette.accent),
                    ]),
                );
            } else {
                ui.painter().set(rest_layer, shape);
            }
        }
        return clicked;
    }

    // Hold & drag vertically across sidebar items to scrub with the magnifying glass pill!
    let scrub_id = group_id.with("scrub");
    let was_scrubbing: bool = ui.ctx().data(|d| d.get_temp(scrub_id)).unwrap_or(false);
    let primary_down = ui.input(|i| i.pointer.primary_down());
    let pointer_pos = ui.input(|i| i.pointer.interact_pos().or(i.pointer.hover_pos()));
    let scrubbing = (was_scrubbing && primary_down) || (any_pressed && primary_down);
    ui.ctx().data_mut(|d| d.insert_temp(scrub_id, scrubbing));

    let mut target_rect = active_rect;
    if (scrubbing || was_scrubbing) && !item_rects.is_empty() {
        if let Some(pt) = pointer_pos {
            // Interval distance guarantees pressing inside any edge of a 41px row never hits an adjacent 31px neighbor.
            let &(hover_id, hover_rect) = item_rects
                .iter()
                .min_by(|(_, a), (_, b)| {
                    let da = (pt.y - pt.y.clamp(a.top(), a.bottom())).abs();
                    let db = (pt.y - pt.y.clamp(b.top(), b.bottom())).abs();
                    da.total_cmp(&db)
                        .then_with(|| (pt.y - a.center().y).abs().total_cmp(&(pt.y - b.center().y).abs()))
                })
                .unwrap();
            if scrubbing {
                let min_y = item_rects.iter().map(|(_, r)| r.top()).fold(f32::INFINITY, f32::min);
                let max_y = item_rects.iter().map(|(_, r)| r.bottom()).fold(f32::NEG_INFINITY, f32::max);
                let h = hover_rect.height();
                let cy = pt.y.clamp(min_y + h * 0.5, (max_y - h * 0.5).max(min_y + h * 0.5));
                target_rect = Some(Rect::from_center_size(
                    Pos2::new(hover_rect.center().x, cy),
                    hover_rect.size(),
                ));
                if hover_id != current {
                    clicked = Some(hover_id);
                }
            } else if was_scrubbing && !primary_down && hover_id != current {
                clicked = Some(hover_id);
            }
        }
    }

    if let Some(mut rect) = target_rect {
        let target_y = rect.top() - origin_y;
        let target_h = rect.height();
        sync_same_item_layout_shift(
            ui.ctx(),
            group_id,
            active_idx,
            target_y,
            target_h,
            scrubbing || was_scrubbing,
        );
        let (stiff, damp) = if scrubbing { (620.0, 36.0) } else { (280.0, 22.0) };
        let (anim_y, vel_y) = step_spring(ui.ctx(), group_id.with("sy"), target_y, stiff, damp);
        let (anim_h, vel_h) = step_spring(ui.ctx(), group_id.with("sh"), target_h, stiff, damp);
        rect.min.y = origin_y + anim_y;
        rect.max.y = rect.min.y + anim_h.max(20.0);

        let disp = (anim_y - target_y).abs().max((anim_h - target_h).abs());
        let speed = (vel_y.abs().max(vel_h.abs()) / 360.0).clamp(0.0, 1.0);
        let moving = speed > 0.03 || disp > 1.2;
        let lift_target = if scrubbing {
            1.0
        } else if any_pressed {
            0.88
        } else if moving {
            (speed.max((disp / 18.0).clamp(0.0, 1.0))).clamp(0.0, 1.0)
        } else {
            0.0
        };
        let (lift, _) = step_spring_unit(ui.ctx(), group_id.with("lift"), lift_target, 420.0, 30.0);
        let lift = lift.clamp(0.0, 1.0);

        let stretch_y = (speed * 5.5).min(6.0) + lift * 2.8;
        let expand_x = lift * 3.5 - speed * 1.2;
        rect = rect.expand2(egui::vec2(expand_x, stretch_y));

        // At rest (`lift == 0`): calm smoked-crystal stadium pill behind active tab (0% text warp!).
        // While moving/dragging (`lift > 0`): melts into the live GLSL magnifying droplet over the tabs!
        let rest_alpha = (1.0 - lift * 0.95).clamp(0.0, 1.0);
        if rest_alpha > 0.02 {
            let fill_col = Color32::from_rgba_unmultiplied(44, 78, 126, (206.0 * rest_alpha).round() as u8);
            let fill = egui::Shape::rect_filled(rect, CornerRadius::same(R_NAV), fill_col);
            if rest_alpha > 0.65 {
                ui.painter().set(rest_layer, egui::Shape::Vec(vec![fill, glass_surface(ui, rect, f32::from(R_NAV))]));
            } else {
                ui.painter().set(rest_layer, fill);
            }
        }
        if lift > 0.015 {
            crate::ui_lens_gl::paint_lens(
                ui,
                crate::ui_lens_gl::GlassLensParams::pill(rect, f32::from(R_NAV) + lift * 4.0, lift, pointer_pos),
            );
        }
    }

    clicked
}

/// Standalone sidebar navigation item (kept for custom/test callers).
#[allow(dead_code)]
pub fn sidebar_nav_item(ui: &mut Ui, active: bool, live_dot: bool, label: &str, icon: NavIcon) -> Response {
    let palette = ui_palette(ui);
    let size = Vec2::new(ui.available_width(), 30.0);
    let (rect, resp) = ui.allocate_exact_size(size, Sense::click());
    resp.widget_info(|| egui::WidgetInfo::selected(egui::WidgetType::Button, ui.is_enabled(), active, label));
    if ui.is_rect_visible(rect) {
        let painter = ui.painter();
        let hover = ui.ctx().animate_bool_with_time(resp.id.with("hover"), resp.hovered() && !active, 0.14);
        let fill = if active {
            if palette.glass {
                Color32::from_rgba_premultiplied(36, 64, 102, 204)
            } else {
                palette.active
            }
        } else if hover > 0.01 {
            lerp_color(Color32::TRANSPARENT, palette.hover, hover)
        } else {
            Color32::TRANSPARENT
        };
        if fill.a() > 0 {
            painter.rect_filled(rect, CornerRadius::same(R_NAV), fill);
        }
        if palette.glass && active {
            painter.add(glass_surface(ui, rect, f32::from(R_NAV)));
        }

        let icon_col = if active {
            palette.accent
        } else if resp.hovered() {
            palette.text
        } else {
            palette.muted
        };
        let icon_origin = Pos2::new(rect.left() + 18.0, rect.center().y);
        draw_nav_icon_scaled(painter, icon_origin, icon, icon_col, active, 0.96);

        let text_col = if active {
            palette.accent_on_container
        } else if resp.hovered() {
            palette.text
        } else {
            palette.secondary
        };
        let text_font = if active {
            font_medium(12.5)
        } else {
            egui::FontId::proportional(12.4)
        };
        let right_reserve = if live_dot { 22.0 } else { 10.0 };
        let text_rect = Rect::from_min_max(
            Pos2::new(rect.left() + 35.0, rect.top()),
            Pos2::new((rect.right() - right_reserve).max(rect.left() + 38.0), rect.bottom()),
        );
        painter.with_clip_rect(text_rect).text(
            Pos2::new(rect.left() + 35.0, rect.center().y),
            egui::Align2::LEFT_CENTER,
            label,
            text_font,
            text_col,
        );

        if live_dot {
            let dot_pos = Pos2::new(rect.right() - 12.0, rect.center().y);
            let ok = palette.status_ok;
            painter.circle_filled(dot_pos, 5.0, Color32::from_rgba_unmultiplied(ok.r(), ok.g(), ok.b(), 36));
            painter.circle_filled(dot_pos, 2.7, ok);
        }
    }
    resp.on_hover_cursor(egui::CursorIcon::PointingHand)
}

#[derive(Debug, Clone, Copy)]
pub enum NavIcon {
    Activity, Timer, Shield, Map, People, Party, Flame, Network, Settings,
}

/// Custom brand emblem for DBD Overlay Suite: a tonal squircle enclosing a stylized DBD perk
/// diamond with dual overlay-layer glint lines (pure crisp vector geometry, DPI-independent).
pub fn draw_brand_emblem(p: &egui::Painter, center: Pos2, size: f32, palette: UiPalette) {
    let half = size * 0.5;
    let rect = Rect::from_center_size(center, Vec2::splat(size));
    let bg = if palette.glass {
        Color32::from_rgba_unmultiplied(154, 198, 255, 36)
    } else if palette.quiet {
        palette.card
    } else {
        palette.active
    };
    let border = if palette.quiet {
        palette.border
    } else {
        Color32::from_rgba_unmultiplied(palette.accent.r(), palette.accent.g(), palette.accent.b(), 64)
    };
    p.rect(
        rect,
        CornerRadius::same((size * 0.30).round() as u8),
        bg,
        Stroke::new(1.0_f32, border),
        StrokeKind::Inside,
    );
    // Stylized DBD perk diamond rotated 45 deg
    let d = half * 0.62;
    let diamond = vec![
        Pos2::new(center.x, center.y - d),
        Pos2::new(center.x + d, center.y),
        Pos2::new(center.x, center.y + d),
        Pos2::new(center.x - d, center.y),
    ];
    let fill = Color32::from_rgba_unmultiplied(palette.accent.r(), palette.accent.g(), palette.accent.b(), 54);
    p.add(egui::Shape::convex_polygon(diamond, fill, Stroke::new(1.45_f32, palette.accent)));
    // Subtle inner crystalline dot + offset twin facet (represents live HUD overlay)
    let inner = d * 0.36;
    let core = vec![
        Pos2::new(center.x, center.y - inner),
        Pos2::new(center.x + inner, center.y),
        Pos2::new(center.x, center.y + inner),
        Pos2::new(center.x - inner, center.y),
    ];
    p.add(egui::Shape::convex_polygon(core, palette.accent_on_container, Stroke::NONE));
}

/// Bespoke two-tone custom vector icons crafted specifically for DBD Overlay Suite.
/// Active icons fill with a soft duotone interior and thicker stroke (Material 3 / SF Symbols feel).
pub fn draw_nav_icon_scaled(
    p: &egui::Painter,
    origin: Pos2,
    icon: NavIcon,
    color: Color32,
    active: bool,
    scale: f32,
) {
    let pt = |x: f32, y: f32| origin + egui::vec2(x, y) * scale;
    let sw = if active { 1.55 } else { 1.35 } * scale.clamp(0.85, 1.5);
    let stroke = Stroke::new(sw, color);
    let soft_fill = Color32::from_rgba_unmultiplied(color.r(), color.g(), color.b(), if active { 62 } else { 22 });
    let mid_fill = Color32::from_rgba_unmultiplied(color.r(), color.g(), color.b(), if active { 110 } else { 42 });
    let poly = |pts: &[(f32, f32)], fill: Color32, st: Stroke| {
        p.add(egui::Shape::convex_polygon(pts.iter().map(|&(x, y)| pt(x, y)).collect(), fill, st));
    };
    let line = |a: &[(f32, f32)], st: Stroke| {
        p.add(egui::Shape::line(a.iter().map(|&(x, y)| pt(x, y)).collect(), st));
    };

    match icon {
        // Auto Bloodweb: iconic central DBD diamond node wired to 3 glowing satellite nodes
        NavIcon::Network => {
            let spoke = Stroke::new(sw * 0.9, Color32::from_rgba_unmultiplied(color.r(), color.g(), color.b(), 185));
            line(&[(0.0, -2.5), (0.0, -4.4)], spoke);
            line(&[(-2.2, 1.3), (-4.0, 2.7)], spoke);
            line(&[(2.2, 1.3), (4.0, 2.7)], spoke);
            // Central perk-diamond hub
            poly(&[(0.0, -2.8), (2.8, 0.0), (0.0, 2.8), (-2.8, 0.0)], mid_fill, stroke);
            // 3 Bloodweb peripheral orbs
            for (cx, cy, r) in [(0.0, -5.8, 1.65), (-5.2, 3.8, 1.65), (5.2, 3.8, 1.65)] {
                p.circle(pt(cx, cy), r * scale, if active { color } else { soft_fill }, stroke);
            }
        }

        // 1v1 Timer: custom stopwatch with duotone dial face, crown pushers & live sweep hand
        NavIcon::Timer => {
            p.circle(pt(0.0, 1.1), 5.6 * scale, soft_fill, stroke);
            // Top crown stem & bar
            line(&[(-2.2, -6.5), (2.2, -6.5)], Stroke::new(sw * 1.05, color));
            line(&[(0.0, -6.3), (0.0, -4.6)], Stroke::new(sw * 0.95, color));
            // Diagonal side reset button
            line(&[(4.2, -4.2), (5.5, -2.9)], Stroke::new(sw * 0.95, color));
            // Clock hands + center jewel
            line(&[(0.0, -2.0), (0.0, 1.1), (2.6, 2.1)], Stroke::new(sw, color));
            p.circle_filled(pt(0.0, 1.1), 1.1 * scale, color);
        }

        // Map & Callouts: 3-panel trifold tactical map with highlighted center tile & callout pin
        NavIcon::Map => {
            // Left panel
            poly(&[(-6.6, -4.2), (-2.1, -5.9), (-2.1, 4.1), (-6.6, 5.8)], soft_fill, stroke);
            // Center panel (stronger duotone fill to emphasize folded depth)
            poly(&[(-2.1, -5.9), (2.2, -4.1), (2.2, 5.9), (-2.1, 4.1)], mid_fill, stroke);
            // Right panel
            poly(&[(2.2, -4.1), (6.6, -5.8), (6.6, 4.2), (2.2, 5.9)], soft_fill, stroke);
            // Callout locator dot inside center tile
            p.circle_filled(pt(0.05, -0.3), if active { 1.45 } else { 1.15 } * scale, color);
        }

        // Decisive Strike: iconic DBD perk diamond frame with diagonal glass shard slash
        NavIcon::Shield => {
            poly(&[(0.0, -6.8), (6.4, 0.0), (0.0, 6.8), (-6.4, 0.0)], soft_fill, stroke);
            // Diagonal glass shard crystal inside the perk diamond
            poly(
                &[(-2.6, 2.8), (-0.4, -2.9), (2.7, -2.8), (0.5, 2.9)],
                if active { color } else { mid_fill },
                if active { Stroke::NONE } else { Stroke::new(sw * 0.8, color) },
            );
        }

        // Teammate Perks: survivor silhouette paired with a floating mini perk diamond badge
        NavIcon::People => {
            // Primary survivor head & rounded shoulders
            p.circle(pt(-1.9, -2.7), 2.35 * scale, if active { mid_fill } else { soft_fill }, stroke);
            // Convex trapezoid torso with soft curved top
            poly(
                &[(-6.2, 5.6), (-5.2, 2.2), (-3.5, 1.3), (-0.3, 1.3), (1.4, 2.2), (2.4, 5.6)],
                soft_fill,
                stroke,
            );
            // Floating teammate perk diamond badge on right
            poly(
                &[(4.5, -4.8), (7.1, -2.2), (4.5, 0.4), (1.9, -2.2)],
                if active { color } else { mid_fill },
                Stroke::new(sw * 0.85, color),
            );
        }

        // Streak & Crosshair: crisp multi-layer streak diamond/flame + precision crosshair ring
        NavIcon::Flame => {
            // Outer organic teardrop flame built from convex lower body + upper peak
            p.circle(pt(0.0, 1.9), 4.4 * scale, soft_fill, Stroke::NONE);
            poly(&[(0.0, -6.7), (4.3, 1.6), (2.6, 5.3), (-2.6, 5.3), (-4.3, 1.6)], soft_fill, Stroke::NONE);
            // Crisp flame contour (non-overlapping smooth polyline)
            line(
                &[
                    (0.0, -6.7), (2.4, -3.2), (4.5, 0.7), (4.1, 3.8),
                    (1.8, 6.0), (-1.8, 6.0), (-4.1, 3.8), (-4.5, 0.7),
                    (-2.4, -3.2), (0.0, -6.7),
                ],
                stroke,
            );
            // Bright inner core ember
            poly(
                &[(0.0, -1.7), (2.1, 2.2), (0.0, 4.4), (-2.1, 2.2)],
                if active { color } else { mid_fill },
                Stroke::NONE,
            );
        }

        // Pablo (Chase & Hex): rounded radar pill backdrop + energetic chase EKG spike + peak dot
        NavIcon::Activity => {
            let badge = Rect::from_center_size(origin, Vec2::splat(13.0 * scale));
            p.rect_filled(badge, CornerRadius::same((4.2 * scale).round() as u8), soft_fill);
            line(
                &[(-6.6, 0.4), (-3.6, 0.4), (-1.7, -4.8), (1.2, 4.6), (3.1, 0.4), (6.6, 0.4)],
                Stroke::new(sw * 1.05, color),
            );
            if active {
                p.circle_filled(pt(-1.7, -4.8), 1.35 * scale, color);
            }
        }

        // SWF Party: synchronized squad hub linking 3 teammate orbs with live signal arcs
        NavIcon::Party => {
            let link = Stroke::new(sw * 0.9, Color32::from_rgba_unmultiplied(color.r(), color.g(), color.b(), 195));
            line(&[(-4.6, 2.8), (0.0, -3.6), (4.6, 2.8)], link);
            line(&[(-3.2, 3.2), (3.2, 3.2)], link);
            // Top leader orb + 2 teammate orbs
            p.circle(pt(0.0, -4.3), 2.1 * scale, if active { color } else { mid_fill }, stroke);
            p.circle(pt(-4.8, 3.2), 1.9 * scale, soft_fill, stroke);
            p.circle(pt(4.8, 3.2), 1.9 * scale, soft_fill, stroke);
            // Center sync spark
            p.circle_filled(pt(0.0, 0.7), if active { 1.35 } else { 1.0 } * scale, color);
        }

        // Settings & Binds: clean Material 3 two-track tune sliders with bold circular knobs
        NavIcon::Settings => {
            for (y, kx) in [(-3.0_f32, -2.2_f32), (3.0_f32, 2.2_f32)] {
                let r = 2.25 * scale;
                line(&[(-6.4, y), (kx - 2.35, y)], stroke);
                line(&[(kx + 2.35, y), (6.4, y)], stroke);
                p.circle(pt(kx, y), r, if active { color } else { soft_fill }, stroke);
            }
        }
    }
}
