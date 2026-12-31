use std::f32::consts::{FRAC_PI_2, TAU};

use tiny_skia::{Color, FillRule, LineCap, LineJoin, Paint, PathBuilder, Pixmap, Stroke, Transform};

use crate::config::UiLang;
use crate::overlay::{
    draw_text, fill_round_rect, fonts, measure_text, stroke_round_rect, TextAlign,
};
use crate::swf::{canonical_to_rotated, ActivePinView, SwfMapPinKind};

#[inline]
fn scale_alpha(a: u8, factor: f32) -> u8 {
    ((f32::from(a) * factor.clamp(0.0, 1.0)).round() as i32).clamp(0, 255) as u8
}

pub(crate) fn fill_circle(pm: &mut Pixmap, cx: f32, cy: f32, r: f32, rgba: [u8; 4]) {
    if rgba[3] == 0 || r <= 0.1 {
        return;
    }
    if let Some(path) = PathBuilder::from_circle(cx, cy, r) {
        let mut paint = Paint::default();
        paint.set_color(Color::from_rgba8(rgba[0], rgba[1], rgba[2], rgba[3]));
        paint.anti_alias = true;
        pm.fill_path(&path, &paint, FillRule::Winding, Transform::identity(), None);
    }
}

pub(crate) fn stroke_circle(pm: &mut Pixmap, cx: f32, cy: f32, r: f32, width: f32, rgba: [u8; 4]) {
    if rgba[3] == 0 || r <= 0.1 || width <= 0.1 {
        return;
    }
    if let Some(path) = PathBuilder::from_circle(cx, cy, r) {
        let mut paint = Paint::default();
        paint.set_color(Color::from_rgba8(rgba[0], rgba[1], rgba[2], rgba[3]));
        paint.anti_alias = true;
        let stroke = Stroke {
            width,
            ..Default::default()
        };
        pm.stroke_path(&path, &paint, &stroke, Transform::identity(), None);
    }
}

fn stroke_arc(
    pm: &mut Pixmap,
    cx: f32,
    cy: f32,
    r: f32,
    frac: f32,
    width: f32,
    rgba: [u8; 4],
) {
    let frac = frac.clamp(0.0, 1.0);
    if frac <= 0.01 || rgba[3] == 0 || r <= 0.5 {
        return;
    }
    if frac >= 0.995 {
        stroke_circle(pm, cx, cy, r, width, rgba);
        return;
    }
    let steps = ((frac * 40.0).ceil() as usize).clamp(4, 40);
    let mut pb = PathBuilder::new();
    for i in 0..=steps {
        let t = i as f32 / steps as f32;
        let ang = -FRAC_PI_2 + t * frac * TAU;
        let x = cx + r * ang.cos();
        let y = cy + r * ang.sin();
        if i == 0 {
            pb.move_to(x, y);
        } else {
            pb.line_to(x, y);
        }
    }
    if let Some(path) = pb.finish() {
        let mut paint = Paint::default();
        paint.set_color(Color::from_rgba8(rgba[0], rgba[1], rgba[2], rgba[3]));
        paint.anti_alias = true;
        let stroke = Stroke {
            width,
            line_cap: LineCap::Round,
            line_join: LineJoin::Round,
            ..Default::default()
        };
        pm.stroke_path(&path, &paint, &stroke, Transform::identity(), None);
    }
}

fn stroke_line(
    pm: &mut Pixmap,
    x0: f32,
    y0: f32,
    x1: f32,
    y1: f32,
    width: f32,
    rgba: [u8; 4],
) {
    if rgba[3] == 0 {
        return;
    }
    let mut pb = PathBuilder::new();
    pb.move_to(x0, y0);
    pb.line_to(x1, y1);
    if let Some(path) = pb.finish() {
        let mut paint = Paint::default();
        paint.set_color(Color::from_rgba8(rgba[0], rgba[1], rgba[2], rgba[3]));
        paint.anti_alias = true;
        let stroke = Stroke {
            width,
            line_cap: LineCap::Round,
            line_join: LineJoin::Round,
            ..Default::default()
        };
        pm.stroke_path(&path, &paint, &stroke, Transform::identity(), None);
    }
}

/// Renders crisp vector geometry for each of the 7 SWF interactive map marker types.
pub(crate) fn draw_pin_icon(
    pm: &mut Pixmap,
    cx: f32,
    cy: f32,
    r: f32,
    kind: SwfMapPinKind,
    alpha_factor: f32,
) {
    let [cr, cg, cb] = kind.accent_rgb();
    let a = scale_alpha(255, alpha_factor);
    if a == 0 || r < 2.0 {
        return;
    }
    let col = [cr, cg, cb, a];
    let dark = [14, 16, 20, scale_alpha(245, alpha_factor)];
    let mut paint = Paint::default();
    paint.set_color(Color::from_rgba8(col[0], col[1], col[2], col[3]));
    paint.anti_alias = true;

    match kind {
        SwfMapPinKind::Killer => {
            // Stylized DBD skull icon (cranium + jaw + eyes)
            fill_circle(pm, cx, cy - r * 0.14, r * 0.68, col);
            fill_round_rect(
                pm,
                cx - r * 0.42,
                cy + r * 0.18,
                r * 0.84,
                r * 0.56,
                r * 0.18,
                col,
            );
            fill_circle(pm, cx - r * 0.25, cy - r * 0.12, r * 0.19, dark);
            fill_circle(pm, cx + r * 0.25, cy - r * 0.12, r * 0.19, dark);
            // Jaw teeth notches (keep thin so compact mini-map badges stay sharp)
            let sw = (r * 0.11).max(0.75);
            stroke_line(pm, cx - r * 0.16, cy + r * 0.46, cx - r * 0.16, cy + r * 0.72, sw, dark);
            stroke_line(pm, cx + r * 0.16, cy + r * 0.46, cx + r * 0.16, cy + r * 0.72, sw, dark);
        }
        SwfMapPinKind::Generator => {
            // Sharp power lightning bolt
            let mut pb = PathBuilder::new();
            pb.move_to(cx + r * 0.12, cy - r * 0.92);
            pb.line_to(cx - r * 0.58, cy + r * 0.08);
            pb.line_to(cx - r * 0.04, cy + r * 0.08);
            pb.line_to(cx - r * 0.20, cy + r * 0.92);
            pb.line_to(cx + r * 0.58, cy - r * 0.12);
            pb.line_to(cx + r * 0.06, cy - r * 0.12);
            pb.close();
            if let Some(path) = pb.finish() {
                pm.fill_path(&path, &paint, FillRule::Winding, Transform::identity(), None);
            }
        }
        SwfMapPinKind::ThreeGen => {
            // Equilateral triangle connecting 3 generator nodes
            let p0 = (cx, cy - r * 0.70);
            let p1 = (cx - r * 0.68, cy + r * 0.52);
            let p2 = (cx + r * 0.68, cy + r * 0.52);
            let line_col = [cr, cg, cb, scale_alpha(205, alpha_factor)];
            let lw = (r * 0.18).max(0.95);
            stroke_line(pm, p0.0, p0.1, p1.0, p1.1, lw, line_col);
            stroke_line(pm, p1.0, p1.1, p2.0, p2.1, lw, line_col);
            stroke_line(pm, p2.0, p2.1, p0.0, p0.1, lw, line_col);
            let nr = (r * 0.28).max(1.3);
            fill_circle(pm, p0.0, p0.1, nr, col);
            fill_circle(pm, p1.0, p1.1, nr, col);
            fill_circle(pm, p2.0, p2.1, nr, col);
        }
        SwfMapPinKind::Pallet => {
            // Classic wooden pallet (2 vertical rails + 3 horizontal planks)
            let rail_w = (r * 0.20).max(0.95);
            let plank_h = (r * 0.22).max(1.0);
            let rail_col = [cr.saturating_sub(35), cg.saturating_sub(35), cb.saturating_sub(30), a];
            fill_round_rect(
                pm,
                cx - r * 0.52,
                cy - r * 0.74,
                rail_w,
                r * 1.48,
                rail_w * 0.4,
                rail_col,
            );
            fill_round_rect(
                pm,
                cx + r * 0.52 - rail_w,
                cy - r * 0.74,
                rail_w,
                r * 1.48,
                rail_w * 0.4,
                rail_col,
            );
            for dy in [-0.56_f32, 0.0, 0.56] {
                fill_round_rect(
                    pm,
                    cx - r * 0.78,
                    cy + dy * r - plank_h * 0.5,
                    r * 1.56,
                    plank_h,
                    plank_h * 0.35,
                    col,
                );
            }
        }
        SwfMapPinKind::Totem => {
            // Hex / Totem diamond with glowing core
            let mut pb = PathBuilder::new();
            pb.move_to(cx, cy - r * 0.88);
            pb.line_to(cx + r * 0.68, cy);
            pb.line_to(cx, cy + r * 0.88);
            pb.line_to(cx - r * 0.68, cy);
            pb.close();
            if let Some(path) = pb.finish() {
                pm.fill_path(&path, &paint, FillRule::Winding, Transform::identity(), None);
            }
            let mut inner = PathBuilder::new();
            inner.move_to(cx, cy - r * 0.42);
            inner.line_to(cx + r * 0.32, cy);
            inner.line_to(cx, cy + r * 0.42);
            inner.line_to(cx - r * 0.32, cy);
            inner.close();
            if let Some(path) = inner.finish() {
                let mut inner_paint = Paint::default();
                inner_paint.set_color(Color::from_rgba8(248, 240, 255, scale_alpha(230, alpha_factor)));
                inner_paint.anti_alias = true;
                pm.fill_path(&path, &inner_paint, FillRule::Winding, Transform::identity(), None);
            }
        }
        SwfMapPinKind::Danger => {
            // Warning triangle with exclamation mark
            let mut pb = PathBuilder::new();
            pb.move_to(cx, cy - r * 0.86);
            pb.line_to(cx + r * 0.86, cy + r * 0.68);
            pb.line_to(cx - r * 0.86, cy + r * 0.68);
            pb.close();
            if let Some(path) = pb.finish() {
                pm.fill_path(&path, &paint, FillRule::Winding, Transform::identity(), None);
            }
            let bar_w = (r * 0.22).max(1.1);
            stroke_line(pm, cx, cy - r * 0.32, cx, cy + r * 0.14, bar_w, dark);
            fill_circle(pm, cx, cy + r * 0.44, (r * 0.14).max(0.85), dark);
        }
        SwfMapPinKind::GoingHere => {
            // Crisp directional navigation arrow / waypoint
            let mut pb = PathBuilder::new();
            pb.move_to(cx + r * 0.82, cy - r * 0.72);
            pb.line_to(cx - r * 0.82, cy - r * 0.08);
            pb.line_to(cx - r * 0.06, cy + r * 0.10);
            pb.line_to(cx + r * 0.12, cy + r * 0.82);
            pb.close();
            if let Some(path) = pb.finish() {
                pm.fill_path(&path, &paint, FillRule::Winding, Transform::identity(), None);
            }
        }
    }
}

fn truncate_chars(s: &str, max_chars: usize) -> String {
    if s.chars().count() <= max_chars {
        s.to_string()
    } else {
        let mut out: String = s.chars().take(max_chars.saturating_sub(1)).collect();
        out.push('…');
        out
    }
}

/// Computes a clear, readable badge radius for mini-overlay or interactive tactical map
/// without obscuring nearby map callout labels.
#[inline]
pub(crate) fn pin_badge_radius(map_rect: (f32, f32, f32, f32), mini_mode: bool) -> f32 {
    let min_side = map_rect.2.min(map_rect.3);
    if mini_mode {
        (min_side * 0.034).clamp(8.5, 12.5)
    } else {
        (min_side * 0.0225).clamp(13.5, 18.5)
    }
}

/// Computes the exact clamped screen-space center for a pin so drawing and RMB hit-testing match
/// pixel-for-pixel even at extreme `(0.0, 0.0)` / `(1.0, 1.0)` map edges without bleeding into
/// the tactical map header or bottom control dock.
#[inline]
pub(crate) fn pin_screen_center(
    pin: &ActivePinView,
    map_rect: (f32, f32, f32, f32),
    rotation_deg: i32,
    pm_w: f32,
    pm_h: f32,
    badge_r: f32,
    mini_mode: bool,
) -> (f32, f32) {
    let (mx, my, mw, mh) = map_rect;
    let (ru, rv) = canonical_to_rotated(pin.x, pin.y, rotation_deg);
    let pad = badge_r + 2.5;
    let (min_x, max_x, min_y, max_y) = if mini_mode {
        (pad, (pm_w - pad).max(pad), pad, (pm_h - pad).max(pad))
    } else {
        let lx = (mx + pad).max(pad);
        let rx = (mx + mw - pad).min(pm_w - pad).max(lx);
        let ty = (my + pad).max(pad);
        let by = (my + mh - pad).min(pm_h - pad).max(ty);
        (lx, rx, ty, by)
    };
    let px = (mx + ru * mw).clamp(min_x, max_x);
    let py = (my + rv * mh).clamp(min_y, max_y);
    (px, py)
}

/// Computes the interactive hit-test radius for own pins on the tactical map.
#[inline]
pub(crate) fn tactical_pin_hit_radius(map_rect: (f32, f32, f32, f32)) -> f32 {
    (map_rect.2.min(map_rect.3) * 0.030).clamp(20.0, 28.0)
}

/// Finds the nearest eligible own (`is_local`) pin within `tactical_pin_hit_radius` of
/// `(cursor_x, cursor_y)` in pixmap coordinates, breaking distance ties by reverse drawing order
/// (topmost / newest pin wins).
pub(crate) fn hit_test_own_pin(
    cursor_x: f32,
    cursor_y: f32,
    map_rect: (f32, f32, f32, f32),
    pm_w: f32,
    pm_h: f32,
    rotation_deg: i32,
    pins: &[ActivePinView],
) -> Option<String> {
    let (_, _, mw, mh) = map_rect;
    if mw <= 1.0 || mh <= 1.0 {
        return None;
    }
    let badge_r = pin_badge_radius(map_rect, false);
    let hit_r = tactical_pin_hit_radius(map_rect);
    let hit_r2 = hit_r * hit_r;
    let mut best: Option<(f32, &str)> = None;
    for pin in pins.iter().rev() {
        if !pin.is_local {
            continue;
        }
        let (px, py) = pin_screen_center(pin, map_rect, rotation_deg, pm_w, pm_h, badge_r, false);
        let dx = cursor_x - px;
        let dy = cursor_y - py;
        let d2 = dx * dx + dy * dy;
        if d2 <= hit_r2 && best.is_none_or(|(best_d2, _)| d2 < best_d2) {
            best = Some((d2, pin.id.as_str()));
        }
    }
    best.map(|(_, id)| id.to_owned())
}

/// Renders active SWF pins onto either the compact mini-overlay (`mini_mode == true`)
/// or the large interactive tactical map (`mini_mode == false`), transforming each pin's
/// canonical `[0..1, 0..1]` coordinates cleanly for `rotation_deg` and `map_rect`.
#[allow(clippy::too_many_arguments)]
pub(crate) fn draw_map_pins(
    pm: &mut Pixmap,
    map_rect: (f32, f32, f32, f32),
    rotation_deg: i32,
    pins: &[ActivePinView],
    mini_mode: bool,
    hovered_own_pin_id: Option<&str>,
    lang: UiLang,
    alpha_scale: f32,
) {
    if pins.is_empty() {
        return;
    }
    let (_, _, mw, mh) = map_rect;
    if mw < 8.0 || mh < 8.0 {
        return;
    }
    let pm_w = pm.width() as f32;
    let pm_h = pm.height() as f32;
    let fb = fonts();
    let badge_r = pin_badge_radius(map_rect, mini_mode);
    let halo_pad = if mini_mode { 1.8 } else { 2.2 };
    let ring_w = if mini_mode { 1.8 } else { 2.3 };
    let ring_off = if mini_mode { 0.45 } else { 0.55 };
    let font_px = if mini_mode {
        (badge_r * 0.84).clamp(8.2, 10.2)
    } else {
        (badge_r * 0.74).clamp(11.0, 13.5)
    };
    let global_alpha = alpha_scale.clamp(0.0, 1.0);

    for pin in pins {
        let alpha = (pin.fade_alpha.clamp(0.0, 1.0) * global_alpha).clamp(0.0, 1.0);
        if alpha <= 0.02 {
            continue;
        }
        let (px, py) = pin_screen_center(pin, map_rect, rotation_deg, pm_w, pm_h, badge_r, mini_mode);
        let [pr, pg, pb] = pin.color_rgb;
        let is_hovered_own =
            !mini_mode && pin.is_local && hovered_own_pin_id.is_some_and(|h| h == pin.id);

        // Hover delete halo for own pin on interactive tactical map
        if is_hovered_own {
            fill_circle(pm, px, py, badge_r + 5.5, [248, 86, 104, scale_alpha(62, alpha)]);
            stroke_circle(
                pm,
                px,
                py,
                badge_r + 4.0,
                1.5,
                [248, 113, 113, scale_alpha(235, alpha)],
            );
        }

        // Subtle outer dark halo for readability on white snow (Mount Ormond) & dark maps (Midwich)
        fill_circle(
            pm,
            px,
            py,
            badge_r + halo_pad,
            [8, 10, 14, scale_alpha(232, alpha)],
        );

        // Inner matte disc
        fill_circle(pm, px, py, badge_r, [14, 17, 23, scale_alpha(244, alpha)]);

        // Player-colored ring: full double-accented ring for permanent pins, live countdown arc for temporary pins
        if pin.is_permanent {
            stroke_circle(
                pm,
                px,
                py,
                badge_r + ring_off,
                ring_w,
                [pr, pg, pb, scale_alpha(252, alpha)],
            );
            stroke_circle(
                pm,
                px,
                py,
                (badge_r - 0.8).max(2.0),
                0.75,
                [244, 248, 255, scale_alpha(128, alpha)],
            );
        } else {
            stroke_circle(
                pm,
                px,
                py,
                badge_r + ring_off,
                ring_w,
                [pr, pg, pb, scale_alpha(72, alpha)],
            );
            stroke_arc(
                pm,
                px,
                py,
                badge_r + ring_off,
                pin.remaining_frac,
                ring_w,
                [pr, pg, pb, scale_alpha(252, alpha)],
            );
        }

        // Crisp marker-type icon inside disc (larger fill ratio for instant silhouette recognition)
        draw_pin_icon(pm, px, py, badge_r * 0.72, pin.kind, alpha);

        // Compact author + type badge pill directly below (flips above if close to bottom edge)
        let label = if is_hovered_own {
            lang.t("ПКМ — удалить", "RMB — remove").to_string()
        } else if mini_mode {
            truncate_chars(&pin.nick, 8)
        } else {
            format!(
                "{} · {}",
                truncate_chars(&pin.nick, 11),
                pin.kind.short_label(lang)
            )
        };
        let text_w = measure_text(&fb.ui_bold, &label, font_px);
        let dot_r = if mini_mode { 1.6 } else { 2.2 };
        let pad_x = if mini_mode { 3.4 } else { 4.8 };
        let pill_h = (font_px + if mini_mode { 3.2 } else { 4.4 }).round();
        let dot_gap = if mini_mode { 3.2 } else { 4.0 };
        let pill_w = (pad_x * 2.0 + dot_r * 2.0 + dot_gap + text_w).min((pm_w - 6.0).max(24.0));
        let pill_x = (px - pill_w * 0.5).clamp(3.0, (pm_w - pill_w - 3.0).max(3.0));
        let gap_y = if mini_mode { 2.6 } else { 3.2 };
        let (_, my, _, mh) = map_rect;
        let top_limit = if mini_mode { 2.0 } else { (my + 2.0).max(2.0) };
        let bottom_limit = if mini_mode {
            pm_h - 2.0
        } else {
            (my + mh - 2.0).min(pm_h - 2.0)
        };
        let below_y = py + badge_r + gap_y;
        let pill_y = if below_y + pill_h <= bottom_limit {
            below_y
        } else {
            (py - badge_r - pill_h - gap_y).max(top_limit)
        };

        let bg_col = if is_hovered_own {
            [42, 16, 20, scale_alpha(238, alpha)]
        } else {
            [12, 14, 19, scale_alpha(218, alpha)]
        };
        let border_col = if is_hovered_own {
            [248, 113, 113, scale_alpha(230, alpha)]
        } else {
            [pr, pg, pb, scale_alpha(178, alpha)]
        };
        fill_round_rect(pm, pill_x, pill_y, pill_w, pill_h, pill_h * 0.5, bg_col);
        stroke_round_rect(pm, pill_x, pill_y, pill_w, pill_h, pill_h * 0.5, 0.9, border_col);

        let dot_cx = pill_x + pad_x + dot_r;
        let dot_cy = pill_y + pill_h * 0.5;
        let dot_col = if is_hovered_own {
            [248, 113, 113, scale_alpha(255, alpha)]
        } else {
            [pr, pg, pb, scale_alpha(255, alpha)]
        };
        if pin.is_permanent && !is_hovered_own {
            // Crisp pin-lock cue: ringed player dot with bright white core
            stroke_circle(pm, dot_cx, dot_cy, dot_r + 0.35, 1.0, dot_col);
            fill_circle(
                pm,
                dot_cx,
                dot_cy,
                (dot_r * 0.55).max(0.8),
                [244, 248, 255, scale_alpha(250, alpha)],
            );
        } else {
            fill_circle(pm, dot_cx, dot_cy, dot_r, dot_col);
        }

        let txt_x = pill_x + pad_x + dot_r * 2.0 + dot_gap;
        let txt_w = (pill_w - (txt_x - pill_x) - pad_x + 2.0).max(8.0);
        let txt_col = if is_hovered_own {
            [255, 226, 228, scale_alpha(255, alpha)]
        } else {
            [240, 244, 250, scale_alpha(252, alpha)]
        };
        draw_text(
            pm,
            &fb.ui_bold,
            &label,
            txt_x,
            pill_y + (pill_h - font_px) * 0.5 - 0.7,
            txt_w,
            font_px,
            txt_col,
            TextAlign::Left,
            false,
        );
    }
}

/// Draws a compact amber indicator pill when teammate pins belong to a different map diagram /
/// floor layout (e.g. single-floor vs combined-floor diagram) and were not plotted onto this image.
pub(crate) fn draw_diagram_mismatch_badge(
    pm: &mut Pixmap,
    map_rect: (f32, f32, f32, f32),
    incompatible_count: usize,
    mini_mode: bool,
    lang: UiLang,
    alpha_scale: f32,
) {
    if incompatible_count == 0 {
        return;
    }
    let (mx, my, mw, mh) = map_rect;
    if mw < 80.0 || mh < 48.0 {
        return;
    }
    let fb = fonts();
    let label = if mini_mode {
        if lang.is_en() {
            format!("! {incompatible_count} pin(s): other layout")
        } else {
            format!("! {incompatible_count} метк.: др. схема")
        }
    } else if lang.is_en() {
        format!("! {incompatible_count} pin(s) hidden: different map layout/floor")
    } else {
        format!("! Скрыто {incompatible_count} метк.: другая схема/этаж карты")
    };
    let font_px = if mini_mode { 9.8 } else { 11.0 };
    let tw = measure_text(&fb.ui_bold, &label, font_px);
    let pad_x = if mini_mode { 7.0 } else { 9.0 };
    let pill_h = if mini_mode { 18.0 } else { 22.0 };
    let pill_w = (tw + pad_x * 2.0).min((mw - 12.0).max(40.0));
    let (px, py) = if mini_mode {
        (mx + (mw - pill_w) * 0.5, my + mh - pill_h - 6.0)
    } else {
        (mx + mw - pill_w - 8.0, my + 8.0)
    };
    let a = alpha_scale.clamp(0.0, 1.0);
    fill_round_rect(
        pm,
        px,
        py,
        pill_w,
        pill_h,
        pill_h * 0.5,
        [44, 30, 12, scale_alpha(228, a)],
    );
    stroke_round_rect(
        pm,
        px,
        py,
        pill_w,
        pill_h,
        pill_h * 0.5,
        1.0,
        [245, 180, 65, scale_alpha(220, a)],
    );
    draw_text(
        pm,
        &fb.ui_bold,
        &label,
        px + pad_x,
        py + (pill_h - font_px) * 0.5 - 0.6,
        (pill_w - pad_x * 2.0).max(16.0),
        font_px,
        [254, 232, 184, scale_alpha(252, a)],
        TextAlign::Center,
        false,
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    fn make_pin(id: &str, x: f32, y: f32, is_local: bool) -> ActivePinView {
        ActivePinView {
            id: id.into(),
            peer_id: if is_local { "me".into() } else { "ally".into() },
            nick: "Player".into(),
            kind: SwfMapPinKind::Generator,
            x,
            y,
            is_local,
            is_permanent: true,
            color_rgb: [56, 189, 248],
            remaining_frac: 1.0,
            fade_alpha: 1.0,
        }
    }

    #[test]
    fn hit_test_own_pin_prefers_nearest_pin_and_breaks_ties_by_topmost_draw_order() {
        // Reproduces Astra #8: 650x650 tactical map, two local pins 19 px apart (< 20 px hit_r).
        // Right-clicking the exact center of the older pin MUST select the older pin, not newer!
        let map_rect = (100.0, 100.0, 650.0, 650.0);
        let pm_w = 900.0;
        let pm_h = 900.0;
        let older_x = 0.5;
        let newer_x = 0.5 + 19.0 / 650.0;
        let pins = vec![
            make_pin("older", older_x, 0.5, true),
            make_pin("newer", newer_x, 0.5, true),
        ];

        let older_px = map_rect.0 + older_x * map_rect.2;
        let older_py = map_rect.1 + 0.5 * map_rect.3;
        assert_eq!(
            hit_test_own_pin(older_px, older_py, map_rect, pm_w, pm_h, 0, &pins).as_deref(),
            Some("older"),
            "clicking center of older pin must delete older pin even when newer pin is 19px away"
        );

        let newer_px = map_rect.0 + newer_x * map_rect.2;
        assert_eq!(
            hit_test_own_pin(newer_px, older_py, map_rect, pm_w, pm_h, 0, &pins).as_deref(),
            Some("newer")
        );

        // Exact distance tie (identical coordinates): reverse draw order (topmost/newest) wins!
        let tied_pins = vec![
            make_pin("bottom", 0.4, 0.4, true),
            make_pin("top", 0.4, 0.4, true),
        ];
        let tie_x = map_rect.0 + 0.4 * map_rect.2;
        let tie_y = map_rect.1 + 0.4 * map_rect.3;
        assert_eq!(
            hit_test_own_pin(tie_x, tie_y, map_rect, pm_w, pm_h, 0, &tied_pins).as_deref(),
            Some("top"),
            "distance tie must break in favor of topmost (newer) pin"
        );

        // Closer remote pin must be ignored in favor of eligible local pin within hit radius.
        let mixed = vec![
            make_pin("local-near", 0.5 + 10.0 / 650.0, 0.5, true),
            make_pin("remote-exact", 0.5, 0.5, false),
        ];
        assert_eq!(
            hit_test_own_pin(older_px, older_py, map_rect, pm_w, pm_h, 0, &mixed).as_deref(),
            Some("local-near")
        );
    }
}
