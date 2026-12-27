use std::collections::HashMap;
use std::time::{Duration, Instant};

use tiny_skia::{
    Color, FillRule, FilterQuality, GradientStop, LineCap, LineJoin, LinearGradient, Mask, Paint,
    Path as SkiaPath, PathBuilder, Pixmap, PixmapPaint, Point, SpreadMode, Stroke, Transform,
};

use crate::config::Config;
use crate::overlay::{
    draw_text, fill_round_rect, fonts, rounded_rect_path, stroke_round_rect, TextAlign,
};

use super::config::{BuiltinEventTimerId, CustomCountdownConfig};
use super::{
    bundled_perk_icon, circle_path, draw_neon_text, fill_linear_round_rect, stroke_arc,
};

/// Live state for a single running or recently finished Event Timer.
#[derive(Debug, Clone)]
struct ActiveTimer {
    total_sec: f32,
    started_at: Instant,
    /// Cumulative instant deductions (e.g. Oni Blood Fury down taps `-5s`).
    deducted_sec: f32,
    /// When `Some`, shows custom completion text until this deadline.
    finished_banner_until: Option<Instant>,
}

impl ActiveTimer {
    fn remaining_sec(&self, now: Instant) -> f32 {
        let elapsed = now.saturating_duration_since(self.started_at).as_secs_f32() + self.deducted_sec;
        (self.total_sec - elapsed).max(0.0)
    }

    fn elapsed_frac(&self, now: Instant) -> f32 {
        if self.total_sec <= 0.001 {
            return 1.0;
        }
        (1.0 - self.remaining_sec(now) / self.total_sec).clamp(0.0, 1.0)
    }

    fn is_alive(&self, now: Instant) -> bool {
        if self.remaining_sec(now) > 0.02 {
            return true;
        }
        self.finished_banner_until.is_some_and(|until| now < until)
    }
}

/// Runtime state tracking active built-in & custom countdown timers.
#[derive(Debug, Default, Clone)]
pub struct EventTimersRuntime {
    builtins: HashMap<BuiltinEventTimerId, ActiveTimer>,
    customs: HashMap<u64, ActiveTimer>,
}

impl EventTimersRuntime {
    pub fn new() -> Self {
        Self::default()
    }

    /// Starts (or restarts) a built-in Event Timer with `duration_sec` (1..=3600).
    pub fn start_builtin(&mut self, id: BuiltinEventTimerId, duration_sec: i32, now: Instant) {
        let total = duration_sec.clamp(1, 3600) as f32;
        self.builtins.insert(
            id,
            ActiveTimer {
                total_sec: total,
                started_at: now,
                deducted_sec: 0.0,
                finished_banner_until: None,
            },
        );
    }

    pub fn stop_builtin(&mut self, id: BuiltinEventTimerId) {
        self.builtins.remove(&id);
    }

    pub fn toggle_builtin(&mut self, id: BuiltinEventTimerId, duration_sec: i32, now: Instant) -> bool {
        if self.remaining_builtin(id, now).is_some() {
            self.stop_builtin(id);
            false
        } else {
            self.start_builtin(id, duration_sec, now);
            true
        }
    }

    /// Deducts `deduct_sec` from an active Oni Blood Fury timer (DBD down penalty, default 5s).
    /// Returns `true` when Oni Blood Fury was active and deducted.
    pub fn deduct_oni_down(&mut self, deduct_sec: i32, now: Instant) -> bool {
        let Some(t) = self.builtins.get_mut(&BuiltinEventTimerId::OniBloodFury) else {
            return false;
        };
        if t.remaining_sec(now) <= 0.02 {
            self.builtins.remove(&BuiltinEventTimerId::OniBloodFury);
            return false;
        }
        t.deducted_sec += deduct_sec.clamp(1, 20) as f32;
        if t.remaining_sec(now) <= 0.02 {
            self.builtins.remove(&BuiltinEventTimerId::OniBloodFury);
        }
        true
    }

    pub fn start_custom(&mut self, id: u64, duration_sec: i32, has_end_text: bool, now: Instant) {
        let total = duration_sec.clamp(1, 3600) as f32;
        let finish_at = now + Duration::from_secs_f32(total);
        self.customs.insert(
            id,
            ActiveTimer {
                total_sec: total,
                started_at: now,
                deducted_sec: 0.0,
                finished_banner_until: has_end_text.then_some(finish_at + Duration::from_secs(4)),
            },
        );
    }

    pub fn stop_custom(&mut self, id: u64) {
        self.customs.remove(&id);
    }

    pub fn toggle_custom(&mut self, c: &CustomCountdownConfig, now: Instant) -> bool {
        if self.custom_state(c.id, now).is_some() {
            self.stop_custom(c.id);
            false
        } else {
            self.start_custom(c.id, c.duration_sec, !c.end_text.trim().is_empty(), now);
            true
        }
    }

    pub fn stop_all(&mut self) {
        self.builtins.clear();
        self.customs.clear();
    }

    pub fn prune_expired(&mut self, now: Instant) {
        self.builtins.retain(|_, t| t.is_alive(now));
        self.customs.retain(|_, t| t.is_alive(now));
    }

    pub fn any_active(&self, now: Instant) -> bool {
        self.builtins.values().any(|t| t.is_alive(now))
            || self.customs.values().any(|t| t.is_alive(now))
    }

    /// Returns `(remaining_sec, total_sec, elapsed_frac)` if the built-in timer is running.
    pub fn remaining_builtin(&self, id: BuiltinEventTimerId, now: Instant) -> Option<(f32, f32, f32)> {
        let t = self.builtins.get(&id)?;
        let rem = t.remaining_sec(now);
        if rem <= 0.02 {
            return None;
        }
        Some((rem, t.total_sec, t.elapsed_frac(now)))
    }

    /// Returns `(remaining_sec, total_sec, elapsed_frac, showing_end_text)` if custom timer is active or showing end text.
    pub fn custom_state(&self, id: u64, now: Instant) -> Option<(f32, f32, f32, bool)> {
        let t = self.customs.get(&id)?;
        let rem = t.remaining_sec(now);
        if rem > 0.02 {
            Some((rem, t.total_sec, t.elapsed_frac(now), false))
        } else if t.finished_banner_until.is_some_and(|u| now < u) {
            Some((0.0, t.total_sec, 1.0, true))
        } else {
            None
        }
    }

    /// Quantized render signature (~10 Hz resolution) so static/idle overlays skip redundant rasterization.
    pub fn render_signature(&self, cfg: &Config, now: Instant, preview: bool) -> u64 {
        use std::hash::{Hash, Hasher};
        let mut h = std::collections::hash_map::DefaultHasher::new();
        preview.hash(&mut h);
        cfg.ot_suite.event_timers.oni_addon_bonus_sec.hash(&mut h);
        cfg.ot_suite.event_timers.oni_down_deduct_sec.hash(&mut h);
        cfg.ot_suite.event_timers.pos.scale.hash(&mut h);
        cfg.use_square_font.hash(&mut h);
        cfg.ui_lang.hash(&mut h);
        for id in BuiltinEventTimerId::ALL {
            let slot = cfg.ot_suite.event_timers.slot(id);
            slot.enabled.hash(&mut h);
            slot.duration_sec.hash(&mut h);
            slot.show_seconds.hash(&mut h);
            if let Some((rem, tot, _)) = self.remaining_builtin(id, now) {
                id.key().hash(&mut h);
                ((rem * 10.0).round() as u32).hash(&mut h);
                (tot.round() as u32).hash(&mut h);
            }
        }
        for c in &cfg.ot_suite.event_timers.custom {
            c.id.hash(&mut h);
            c.enabled.hash(&mut h);
            c.name.hash(&mut h);
            c.duration_sec.hash(&mut h);
            c.accent_rgb.hash(&mut h);
            c.end_text.hash(&mut h);
            c.show_seconds.hash(&mut h);
            if let Some((rem, _, _, done)) = self.custom_state(c.id, now) {
                ((rem * 10.0).round() as u32).hash(&mut h);
                done.hash(&mut h);
            }
        }
        h.finish()
    }
}

/// Computes effective built-in timer duration (adding Oni Blood Fury add-on bonus when applicable).
pub fn effective_builtin_duration(cfg: &Config, id: BuiltinEventTimerId) -> i32 {
    let base = cfg.ot_suite.event_timers.slot(id).duration_sec.clamp(1, 3600);
    if id == BuiltinEventTimerId::OniBloodFury {
        (base + cfg.ot_suite.event_timers.oni_addon_bonus_sec.clamp(0, 20)).clamp(1, 3600)
    } else {
        base
    }
}

/// Formats countdown seconds cleanly (`1:00:00`, `1:10`, `45`, `6.4`, or `0.0`).
pub fn format_countdown_digits(sec: f32, show_seconds: bool) -> String {
    let s = sec.max(0.0);
    if !show_seconds {
        return String::new();
    }
    if s < 9.95 && s > 0.001 {
        format!("{s:.1}")
    } else {
        let whole = if s <= 0.001 { 0 } else { s.ceil() as i32 };
        if whole >= 3600 {
            let h = whole / 3600;
            let m = (whole % 3600) / 60;
            let rem = whole % 60;
            format!("{h}:{m:02}:{rem:02}")
        } else if whole >= 60 {
            let m = whole / 60;
            let rem = whole % 60;
            format!("{m}:{rem:02}")
        } else {
            format!("{whole}")
        }
    }
}

fn perk_atlas_key(id: BuiltinEventTimerId) -> Option<&'static str> {
    match id {
        BuiltinEventTimerId::BorrowedTime => Some("perk_survivor_borrowed_time"),
        BuiltinEventTimerId::DecisiveStrike => Some("perk_survivor_decisive_strike"),
        BuiltinEventTimerId::OffTheRecord => Some("perk_survivor_off_the_record"),
        BuiltinEventTimerId::MadeForThis => Some("perk_survivor_made_for_this"),
        BuiltinEventTimerId::Wglf => Some("perk_survivor_we_re_gonna_live_forever"),
        BuiltinEventTimerId::Reassurance => Some("perk_survivor_reassurance"),
        _ => None,
    }
}

fn diamond_path(cx: f32, cy: f32, half: f32) -> Option<SkiaPath> {
    let mut pb = PathBuilder::new();
    pb.move_to(cx, cy - half);
    pb.line_to(cx + half, cy);
    pb.line_to(cx, cy + half);
    pb.line_to(cx - half, cy);
    pb.close();
    pb.finish()
}

/// Builds a clockwise pie sector starting at 12 o'clock (`-FRAC_PI_2`) covering `elapsed_frac` of 2π.
fn clockwise_sector_path(cx: f32, cy: f32, radius: f32, elapsed_frac: f32) -> Option<SkiaPath> {
    let frac = elapsed_frac.clamp(0.0, 1.0);
    if frac <= 0.002 {
        return None;
    }
    let steps = ((frac * 72.0).ceil() as usize).clamp(4, 96);
    let start = -std::f32::consts::FRAC_PI_2;
    let sweep = std::f32::consts::TAU * frac;
    let mut pb = PathBuilder::new();
    pb.move_to(cx, cy);
    for i in 0..=steps {
        let a = start + sweep * (i as f32 / steps as f32);
        pb.line_to(cx + radius * a.cos(), cy + radius * a.sin());
    }
    pb.close();
    pb.finish()
}

/// Draws crisp DBD-style white silhouette vector icons for Killer perks/powers not in the survivor atlas.
fn draw_custom_perk_vector(pm: &mut Pixmap, id: BuiltinEventTimerId, cx: f32, cy: f32, r: f32) {
    let alpha_fill = if matches!(id, BuiltinEventTimerId::OniBloodFury | BuiltinEventTimerId::Wiggle) {
        224
    } else {
        178
    };
    let alpha_stroke = if matches!(id, BuiltinEventTimerId::OniBloodFury | BuiltinEventTimerId::Wiggle) {
        232
    } else {
        186
    };
    let mut fill_w = Paint::default();
    fill_w.anti_alias = true;
    fill_w.set_color(Color::from_rgba8(244, 240, 248, alpha_fill));

    let mut stroke_w = Paint::default();
    stroke_w.anti_alias = true;
    stroke_w.set_color(Color::from_rgba8(248, 244, 252, alpha_stroke));

    let st = Stroke {
        width: (r * 0.14).max(1.6),
        line_cap: LineCap::Round,
        line_join: LineJoin::Round,
        ..Default::default()
    };

    match id {
        BuiltinEventTimerId::CorruptIntervention => {
            // Corrupted generator core wrapped by 4 Entity tendrils
            if let Some(body) = rounded_rect_path(cx - r * 0.42, cy - r * 0.34, r * 0.84, r * 0.68, r * 0.12) {
                pm.fill_path(&body, &fill_w, FillRule::Winding, Transform::identity(), None);
            }
            let mut pb = PathBuilder::new();
            for &(sx, sy, ex, ey) in &[
                (-0.72_f32, -0.58_f32, 0.56_f32, 0.44_f32),
                (0.72, -0.58, -0.56, 0.44),
                (-0.74, 0.18, 0.68, -0.26),
            ] {
                pb.move_to(cx + r * sx, cy + r * sy);
                pb.quad_to(cx, cy - r * 0.15, cx + r * ex, cy + r * ey);
            }
            if let Some(path) = pb.finish() {
                pm.stroke_path(&path, &stroke_w, &st, Transform::identity(), None);
            }
        }
        BuiltinEventTimerId::DragonsGrip => {
            // Three curved dragon talons / claw marks
            for i in -1..=1 {
                let off = i as f32 * r * 0.34;
                let mut pb = PathBuilder::new();
                pb.move_to(cx + off - r * 0.16, cy - r * 0.62);
                pb.cubic_to(
                    cx + off + r * 0.12,
                    cy - r * 0.14,
                    cx + off + r * 0.18,
                    cy + r * 0.24,
                    cx + off - r * 0.06,
                    cy + r * 0.66,
                );
                if let Some(path) = pb.finish() {
                    pm.stroke_path(&path, &stroke_w, &st, Transform::identity(), None);
                }
            }
        }
        BuiltinEventTimerId::DeadMansSwitch => {
            // Entity claw locking a generator switch lever
            let mut pb = PathBuilder::new();
            pb.move_to(cx - r * 0.58, cy + r * 0.48);
            pb.line_to(cx + r * 0.58, cy + r * 0.48);
            pb.move_to(cx, cy + r * 0.46);
            pb.line_to(cx + r * 0.28, cy - r * 0.52);
            pb.move_to(cx - r * 0.52, cy - r * 0.32);
            pb.line_to(cx - r * 0.16, cy + r * 0.04);
            pb.move_to(cx + r * 0.56, cy - r * 0.18);
            pb.line_to(cx + r * 0.18, cy + r * 0.12);
            if let Some(path) = pb.finish() {
                pm.stroke_path(&path, &stroke_w, &st, Transform::identity(), None);
            }
            if let Some(knob) = circle_path(cx + r * 0.30, cy - r * 0.54, r * 0.18) {
                pm.fill_path(&knob, &fill_w, FillRule::Winding, Transform::identity(), None);
            }
        }
        BuiltinEventTimerId::Bamboozle => {
            // Vault window frame crossed with Entity spikes
            if let Some(win) = rounded_rect_path(cx - r * 0.54, cy - r * 0.48, r * 1.08, r * 0.96, r * 0.10) {
                pm.stroke_path(&win, &stroke_w, &st, Transform::identity(), None);
            }
            let mut pb = PathBuilder::new();
            pb.move_to(cx - r * 0.48, cy + r * 0.44);
            pb.line_to(cx + r * 0.48, cy - r * 0.44);
            pb.move_to(cx - r * 0.48, cy - r * 0.44);
            pb.line_to(cx + r * 0.48, cy + r * 0.44);
            if let Some(path) = pb.finish() {
                pm.stroke_path(&path, &stroke_w, &st, Transform::identity(), None);
            }
        }
        BuiltinEventTimerId::Victor => {
            // Twin pounce silhouette: crouching skull/crest + twin claw arcs
            if let Some(head) = circle_path(cx, cy - r * 0.24, r * 0.30) {
                pm.fill_path(&head, &fill_w, FillRule::Winding, Transform::identity(), None);
            }
            let mut pb = PathBuilder::new();
            pb.move_to(cx - r * 0.58, cy + r * 0.52);
            pb.quad_to(cx, cy - r * 0.04, cx + r * 0.58, cy + r * 0.52);
            pb.move_to(cx - r * 0.44, cy + r * 0.12);
            pb.line_to(cx - r * 0.70, cy - r * 0.22);
            pb.move_to(cx + r * 0.44, cy + r * 0.12);
            pb.line_to(cx + r * 0.70, cy - r * 0.22);
            if let Some(path) = pb.finish() {
                pm.stroke_path(&path, &stroke_w, &st, Transform::identity(), None);
            }
        }
        BuiltinEventTimerId::OniBloodFury => {
            // Oni horned demon mask silhouette
            if let Some(mask) = rounded_rect_path(cx - r * 0.42, cy - r * 0.28, r * 0.84, r * 0.76, r * 0.22) {
                pm.fill_path(&mask, &fill_w, FillRule::Winding, Transform::identity(), None);
            }
            let mut pb = PathBuilder::new();
            // Twin horns
            pb.move_to(cx - r * 0.34, cy - r * 0.24);
            pb.line_to(cx - r * 0.62, cy - r * 0.74);
            pb.line_to(cx - r * 0.12, cy - r * 0.30);
            pb.close();
            pb.move_to(cx + r * 0.34, cy - r * 0.24);
            pb.line_to(cx + r * 0.62, cy - r * 0.74);
            pb.line_to(cx + r * 0.12, cy - r * 0.30);
            pb.close();
            if let Some(horns) = pb.finish() {
                pm.fill_path(&horns, &fill_w, FillRule::Winding, Transform::identity(), None);
            }
            // Dark menacing eyes
            let mut dark = Paint::default();
            dark.anti_alias = true;
            dark.set_color(Color::from_rgba8(24, 8, 12, 240));
            for sx in [-1.0_f32, 1.0] {
                if let Some(eye) = circle_path(cx + sx * r * 0.18, cy + r * 0.04, r * 0.09) {
                    pm.fill_path(&eye, &dark, FillRule::Winding, Transform::identity(), None);
                }
            }
        }
        BuiltinEventTimerId::Wiggle => {
            // Opposing struggle wave / double-arrow grip silhouette
            let mut pb = PathBuilder::new();
            pb.move_to(cx - r * 0.62, cy);
            pb.line_to(cx - r * 0.24, cy - r * 0.36);
            pb.move_to(cx - r * 0.62, cy);
            pb.line_to(cx - r * 0.24, cy + r * 0.36);
            pb.move_to(cx + r * 0.62, cy);
            pb.line_to(cx + r * 0.24, cy - r * 0.36);
            pb.move_to(cx + r * 0.62, cy);
            pb.line_to(cx + r * 0.24, cy + r * 0.36);
            pb.move_to(cx - r * 0.56, cy);
            pb.line_to(cx + r * 0.56, cy);
            if let Some(path) = pb.finish() {
                pm.stroke_path(&path, &stroke_w, &st, Transform::identity(), None);
            }
        }
        _ => {}
    }
}

/// Archetype 1: **Perk/Power Diamond** with clockwise crimson elapsed sweep + glowing digits.
#[allow(clippy::too_many_arguments)]
fn draw_perk_diamond(
    pm: &mut Pixmap,
    id: BuiltinEventTimerId,
    cx: f32,
    cy: f32,
    half: f32,
    rem_sec: f32,
    elapsed_frac: f32,
    show_seconds: bool,
    square_font: bool,
    scale: f32,
) {
    let accent = id.accent_rgb();
    let fb = fonts();
    let num_font = fb.digits(square_font);

    // 1. Soft dark outer drop shadow
    if let Some(sh) = diamond_path(cx, cy + 2.5 * scale, half + 3.0 * scale) {
        let mut sp = Paint::default();
        sp.anti_alias = true;
        sp.set_color(Color::from_rgba8(4, 3, 8, 160));
        pm.fill_path(&sh, &sp, FillRule::Winding, Transform::identity(), None);
    }

    // 2. Diamond obsidian base fill (subtle diagonal dark amethyst gradient)
    let Some(outer_d) = diamond_path(cx, cy, half) else {
        return;
    };
    let mut bg = Paint::default();
    bg.anti_alias = true;
    if let Some(grad) = LinearGradient::new(
        Point::from_xy(cx - half, cy - half),
        Point::from_xy(cx + half, cy + half),
        vec![
            GradientStop::new(0.0, Color::from_rgba8(30, 22, 42, 242)),
            GradientStop::new(0.55, Color::from_rgba8(18, 14, 26, 246)),
            GradientStop::new(1.0, Color::from_rgba8(10, 8, 16, 250)),
        ],
        SpreadMode::Pad,
        Transform::identity(),
    ) {
        bg.shader = grad;
    } else {
        bg.set_color(Color::from_rgba8(18, 14, 26, 245));
    }
    pm.fill_path(&outer_d, &bg, FillRule::Winding, Transform::identity(), None);

    // 3. Official bundled perk icon (or bespoke vector icon) centered inside the diamond at full clarity
    let icon_pm = perk_atlas_key(id)
        .and_then(bundled_perk_icon)
        .or_else(|| {
            (id == BuiltinEventTimerId::DecisiveStrike)
                .then(|| bundled_perk_icon("ds_perk_icon"))
                .flatten()
        });
    if let Some(icon) = icon_pm {
        let target = half * 1.24;
        let s = target / icon.width().max(icon.height()).max(1) as f32;
        let ox = cx - (icon.width() as f32 * s) * 0.5;
        let oy = cy - (icon.height() as f32 * s) * 0.5;
        let paint = PixmapPaint {
            opacity: 0.94,
            quality: FilterQuality::Bilinear,
            ..Default::default()
        };
        pm.draw_pixmap(
            0,
            0,
            icon.as_ref(),
            &paint,
            Transform::from_scale(s, s).post_translate(ox, oy),
            None,
        );
    } else {
        draw_custom_perk_vector(pm, id, cx, cy, half * 0.54);
    }

    // 4. Clockwise crimson elapsed sweep clipped strictly inside the inner diamond!
    let inner_half = (half - 2.4 * scale).max(4.0);
    if elapsed_frac > 0.005 {
        if let Some(inner_d) = diamond_path(cx, cy, inner_half) {
            if let Some(mut mask) = Mask::new(pm.width(), pm.height()) {
                mask.fill_path(&inner_d, FillRule::Winding, true, Transform::identity());
                if let Some(sector) = clockwise_sector_path(cx, cy, inner_half * 1.65, elapsed_frac) {
                    let mut sweep_paint = Paint::default();
                    sweep_paint.anti_alias = true;
                    sweep_paint.set_color(Color::from_rgba8(182, 16, 36, 152));
                    pm.fill_path(
                        &sector,
                        &sweep_paint,
                        FillRule::Winding,
                        Transform::identity(),
                        Some(&mask),
                    );
                }
                // Bright crimson leading edge ray
                let lead_a = -std::f32::consts::FRAC_PI_2 + std::f32::consts::TAU * elapsed_frac.clamp(0.0, 1.0);
                let mut ray_pb = PathBuilder::new();
                ray_pb.move_to(cx, cy);
                ray_pb.line_to(
                    cx + inner_half * 1.55 * lead_a.cos(),
                    cy + inner_half * 1.55 * lead_a.sin(),
                );
                if let Some(ray) = ray_pb.finish() {
                    let mut rp = Paint::default();
                    rp.anti_alias = true;
                    rp.set_color(Color::from_rgba8(255, 68, 92, 232));
                    pm.stroke_path(
                        &ray,
                        &rp,
                        &Stroke {
                            width: (2.0 * scale).max(1.2),
                            line_cap: LineCap::Round,
                            ..Default::default()
                        },
                        Transform::identity(),
                        Some(&mask),
                    );
                }
            }
        }
    }

    // 5. Crisp metallic diamond frame + accent inner hairline
    let mut rim = Paint::default();
    rim.anti_alias = true;
    rim.set_color(Color::from_rgba8(
        (u16::from(accent[0]) * 6 / 10 + 96).min(255) as u8,
        (u16::from(accent[1]) * 6 / 10 + 96).min(255) as u8,
        (u16::from(accent[2]) * 6 / 10 + 96).min(255) as u8,
        235,
    ));
    pm.stroke_path(
        &outer_d,
        &rim,
        &Stroke {
            width: (2.2 * scale).max(1.4),
            line_join: LineJoin::Miter,
            ..Default::default()
        },
        Transform::identity(),
        None,
    );
    if let Some(inner_rim) = diamond_path(cx, cy, (half - 3.6 * scale).max(3.0)) {
        let mut ir = Paint::default();
        ir.anti_alias = true;
        ir.set_color(Color::from_rgba8(255, 255, 255, 42));
        pm.stroke_path(
            &inner_rim,
            &ir,
            &Stroke {
                width: (1.0 * scale).max(0.8),
                ..Default::default()
            },
            Transform::identity(),
            None,
        );
    }

    // 6. Glowing neon digits cleanly positioned BELOW the bottom vertex (never occluding the perk icon!)
    if show_seconds {
        let digits = format_countdown_digits(rem_sec, true);
        let d_px = if digits.len() >= 4 {
            19.5 * scale
        } else {
            24.5 * scale
        };
        let core = [
            (u16::from(accent[0]) / 5 + 204).min(255) as u8,
            (u16::from(accent[1]) / 5 + 204).min(255) as u8,
            (u16::from(accent[2]) / 5 + 204).min(255) as u8,
            255,
        ];
        draw_neon_text(
            pm,
            num_font,
            &digits,
            cx - half * 1.15,
            cy + half - 1.5 * scale,
            half * 2.30,
            d_px,
            core,
            accent,
            TextAlign::Center,
            scale,
        );
    }
}

/// Archetype 2A: **Hook Stage** Horizontal Bar (70s default, crimson glow card, `hooked_icon`, bold `LAST CALL` urgent indicator).
#[allow(clippy::too_many_arguments)]
fn draw_hook_stage_bar(
    pm: &mut Pixmap,
    x: f32,
    y: f32,
    w: f32,
    h: f32,
    rem_sec: f32,
    total_sec: f32,
    show_seconds: bool,
    square_font: bool,
    scale: f32,
) {
    let fb = fonts();
    let rem_frac = (rem_sec / total_sec.max(1.0)).clamp(0.0, 1.0);
    let urgent = rem_sec <= 15.0;
    let r = 10.0 * scale;

    fill_linear_round_rect(pm, x, y, w, h, r, [42, 22, 26, 244], [24, 22, 25, 248], false);
    stroke_round_rect(
        pm,
        x,
        y,
        w,
        h,
        r,
        1.3 * scale,
        if urgent { [196, 48, 62, 245] } else { [126, 40, 50, 228] },
    );

    // Left hooked icon inset tile (matching hookstage.webp)
    let badge_s = h - 12.0 * scale;
    let bx = x + 7.0 * scale;
    let by = y + 6.0 * scale;
    fill_round_rect(pm, bx, by, badge_s, badge_s, 7.5 * scale, [16, 10, 12, 246]);
    stroke_round_rect(pm, bx, by, badge_s, badge_s, 7.5 * scale, 1.1, [164, 42, 56, 215]);
    if let Some(hook_ic) = bundled_perk_icon("hooked_icon") {
        let s = (badge_s * 0.78) / hook_ic.width().max(hook_ic.height()).max(1) as f32;
        let ox = bx + (badge_s - hook_ic.width() as f32 * s) * 0.5;
        let oy = by + (badge_s - hook_ic.height() as f32 * s) * 0.5;
        pm.draw_pixmap(
            0,
            0,
            hook_ic.as_ref(),
            &PixmapPaint {
                opacity: 0.98,
                quality: FilterQuality::Bilinear,
                ..Default::default()
            },
            Transform::from_scale(s, s).post_translate(ox, oy),
            None,
        );
    }

    let content_x = bx + badge_s + 11.0 * scale;
    let content_w = (w - (content_x - x) - 12.0 * scale).max(80.0 * scale);
    let bar_h = 12.0 * scale;
    let bar_y = y + 26.0 * scale;

    // Top row: Bold HOOK STAGE on left + large glowing red digits top-right
    draw_text(
        pm,
        &fb.ui_bold,
        "HOOK STAGE",
        content_x,
        y + 8.0 * scale,
        content_w * 0.65,
        12.0 * scale,
        [244, 240, 242, 250],
        TextAlign::Left,
        false,
    );
    if show_seconds {
        let raw = format_countdown_digits(rem_sec, true);
        let txt = if raw.contains(':') { raw } else { format!("{raw}s") };
        let d_px = if txt.len() >= 6 {
            15.5 * scale
        } else {
            19.5 * scale
        };
        draw_neon_text(
            pm,
            fb.digits(square_font),
            &txt,
            content_x + content_w * 0.50,
            y + 4.5 * scale,
            content_w * 0.50,
            d_px,
            if urgent { [255, 86, 86, 255] } else { [255, 224, 228, 255] },
            [255, 42, 56],
            TextAlign::Right,
            scale,
        );
    }

    // Thick solid crimson progress track + fill
    fill_round_rect(pm, content_x, bar_y, content_w, bar_h, 4.5 * scale, [14, 12, 15, 242]);
    let fill_w = (content_w * rem_frac).max(0.0);
    if fill_w > 2.0 {
        fill_linear_round_rect(
            pm,
            content_x,
            bar_y,
            fill_w,
            bar_h,
            4.5 * scale,
            [248, 84, 88, 255],
            [255, 42, 54, 255],
            false,
        );
    }
    let mid_x = content_x + content_w * 0.5;
    fill_round_rect(
        pm,
        mid_x - 0.8 * scale,
        bar_y,
        1.6 * scale,
        bar_h,
        0.5 * scale,
        [255, 236, 238, 175],
    );

    // Bottom status line: LAST CALL when <=15s (or STAGE 1 / STAGE 2 indicator)
    let sub_txt = if urgent {
        "LAST CALL"
    } else if rem_frac <= 0.5 {
        "STAGE 2"
    } else {
        "STAGE 1"
    };
    draw_text(
        pm,
        &fb.ui_bold,
        sub_txt,
        content_x,
        bar_y + bar_h + 4.5 * scale,
        content_w,
        10.2 * scale,
        if urgent { [248, 92, 92, 255] } else { [192, 166, 172, 225] },
        TextAlign::Left,
        false,
    );
}

/// Archetype 2B: **Oni Blood Fury** Horizontal Bar (real Oni portrait + DBD rarity-colored `+6s / +8s / +10s` ticks).
#[allow(clippy::too_many_arguments)]
fn draw_oni_blood_fury_bar(
    pm: &mut Pixmap,
    x: f32,
    y: f32,
    w: f32,
    h: f32,
    rem_sec: f32,
    total_sec: f32,
    addon_bonus_sec: i32,
    down_deduct_sec: i32,
    show_seconds: bool,
    square_font: bool,
    scale: f32,
) {
    let fb = fonts();
    let base_sec = (total_sec - addon_bonus_sec.max(0) as f32).max(1.0);
    let map_oni_sec = |sec: f32| -> f32 {
        let s = sec.max(0.0);
        if s <= base_sec {
            (s / base_sec) * 0.66
        } else if s <= base_sec + 6.0 {
            0.66 + ((s - base_sec) / 6.0) * 0.11
        } else if s <= base_sec + 8.0 {
            0.77 + ((s - (base_sec + 6.0)) / 2.0) * 0.10
        } else {
            let top_span = (total_sec - (base_sec + 8.0)).max(2.0);
            (0.87 + ((s - (base_sec + 8.0)) / top_span) * 0.10).clamp(0.87, 0.98)
        }
    };
    let rem_frac = map_oni_sec(rem_sec).clamp(0.0, 1.0);
    let r = 10.0 * scale;

    fill_linear_round_rect(pm, x, y, w, h, r, [34, 24, 28, 246], [22, 18, 21, 250], false);
    stroke_round_rect(pm, x, y, w, h, r, 1.25 * scale, [132, 42, 56, 232]);

    // Left Oni portrait tile (official bundled Oni portrait cleanly masked into rounded square)
    let badge_s = h - 12.0 * scale;
    let bx = x + 7.0 * scale;
    let by = y + 6.0 * scale;
    fill_round_rect(pm, bx, by, badge_s, badge_s, 7.5 * scale, [26, 12, 16, 248]);
    if let Some(oni_pm) = bundled_perk_icon("oni_portrait") {
        if let Some(clip_path) = rounded_rect_path(bx + 1.0, by + 1.0, badge_s - 2.0, badge_s - 2.0, 6.8 * scale) {
            if let Some(mut mask) = Mask::new(pm.width(), pm.height()) {
                mask.fill_path(&clip_path, FillRule::Winding, true, Transform::identity());
                let s = badge_s / oni_pm.width().min(oni_pm.height()).max(1) as f32;
                let ox = bx + (badge_s - oni_pm.width() as f32 * s) * 0.5;
                let oy = by + (badge_s - oni_pm.height() as f32 * s) * 0.42;
                pm.draw_pixmap(
                    0,
                    0,
                    oni_pm.as_ref(),
                    &PixmapPaint {
                        opacity: 0.98,
                        quality: FilterQuality::Bilinear,
                        ..Default::default()
                    },
                    Transform::from_scale(s, s).post_translate(ox, oy),
                    Some(&mask),
                );
            }
        }
    }
    stroke_round_rect(pm, bx, by, badge_s, badge_s, 7.5 * scale, 1.15, [196, 54, 72, 220]);

    let content_x = bx + badge_s + 11.0 * scale;
    let content_w = (w - (content_x - x) - 12.0 * scale).max(80.0 * scale);
    let bar_h = 12.5 * scale;
    let bar_y = y + 26.5 * scale;

    // Top row: BLOOD FURY title + bold countdown top-right
    draw_text(
        pm,
        &fb.ui_bold,
        "BLOOD FURY",
        content_x,
        y + 8.0 * scale,
        content_w * 0.62,
        12.2 * scale,
        [248, 198, 204, 250],
        TextAlign::Left,
        false,
    );
    if show_seconds {
        let raw = format_countdown_digits(rem_sec, true);
        let txt = if raw.contains(':') { raw } else { format!("{raw}s") };
        let d_px = if txt.len() >= 6 {
            15.5 * scale
        } else {
            19.5 * scale
        };
        draw_neon_text(
            pm,
            fb.digits(square_font),
            &txt,
            content_x + content_w * 0.50,
            y + 4.5 * scale,
            content_w * 0.50,
            d_px,
            [255, 246, 248, 255],
            [236, 72, 92],
            TextAlign::Right,
            scale,
        );
    }

    // Track + smooth crimson-to-rose fill
    fill_round_rect(pm, content_x, bar_y, content_w, bar_h, 4.5 * scale, [12, 10, 14, 245]);
    let fill_w = (content_w * rem_frac).max(0.0);
    if fill_w > 2.0 {
        fill_linear_round_rect(
            pm,
            content_x,
            bar_y,
            fill_w,
            bar_h,
            4.5 * scale,
            [156, 36, 56, 255],
            [244, 96, 124, 255],
            false,
        );
    }

    // Rarity-colored tick markers directly inside the bar (white base, green +6s, blue +8s, purple +10s)
    let ticks: [(f32, [u8; 4], bool); 4] = [
        (0.66, [246, 232, 236, 235], addon_bonus_sec == 0),
        (0.77, [104, 224, 132, 255], addon_bonus_sec == 6),
        (0.84, [108, 178, 255, 255], addon_bonus_sec == 8),
        (0.91, [196, 134, 255, 255], addon_bonus_sec >= 10),
    ];
    for (frac, col, active) in ticks {
        let tx = content_x + content_w * frac;
        let tw = if active { 2.6 * scale } else { 1.8 * scale };
        fill_round_rect(pm, tx - tw * 0.5, bar_y, tw, bar_h, 0.8 * scale, col);
    }

    // Bottom legend: ADD-ONS (-5s/DOWN) left, rarity-colored +6s +8s +10s right
    let leg_y = bar_y + bar_h + 4.5 * scale;
    draw_text(
        pm,
        &fb.ui_bold,
        &format!("ADD-ONS · -{down_deduct_sec}s/DOWN"),
        content_x,
        leg_y,
        content_w * 0.58,
        9.4 * scale,
        [184, 172, 178, 230],
        TextAlign::Left,
        false,
    );
    let pills: [(&str, [u8; 4], bool, f32); 3] = [
        ("+6s", [110, 224, 136, 255], addon_bonus_sec == 6, 86.0),
        ("+8s", [116, 182, 255, 255], addon_bonus_sec == 8, 56.0),
        ("+10s", [200, 140, 255, 255], addon_bonus_sec >= 10, 26.0),
    ];
    for (lbl, col, active, off_r) in pills {
        let mut c = col;
        if !active && addon_bonus_sec > 0 {
            c[3] = 155;
        }
        draw_text(
            pm,
            &fb.ui_bold,
            lbl,
            content_x + content_w - off_r * scale,
            leg_y,
            28.0 * scale,
            9.8 * scale,
            c,
            TextAlign::Right,
            false,
        );
    }
}

/// Archetype 3: **Wiggle Timer** Circular Medallion (carried-survivor silhouette + outer progress arc + glowing digits below).
#[allow(clippy::too_many_arguments)]
fn draw_wiggle_medallion(
    pm: &mut Pixmap,
    cx: f32,
    cy: f32,
    radius: f32,
    rem_sec: f32,
    elapsed_frac: f32,
    show_seconds: bool,
    square_font: bool,
    scale: f32,
) {
    let fb = fonts();
    let rem_frac = (1.0 - elapsed_frac).clamp(0.0, 1.0);

    // Outer drop shadow
    if let Some(sh) = circle_path(cx, cy + 2.2 * scale, radius + 3.0 * scale) {
        let mut p = Paint::default();
        p.anti_alias = true;
        p.set_color(Color::from_rgba8(4, 3, 8, 168));
        pm.fill_path(&sh, &p, FillRule::Winding, Transform::identity(), None);
    }

    // Smoked circular body
    if let Some(body) = circle_path(cx, cy, radius) {
        let mut p = Paint::default();
        p.anti_alias = true;
        if let Some(grad) = LinearGradient::new(
            Point::from_xy(cx, cy - radius),
            Point::from_xy(cx, cy + radius),
            vec![
                GradientStop::new(0.0, Color::from_rgba8(54, 58, 66, 232)),
                GradientStop::new(0.55, Color::from_rgba8(22, 24, 30, 246)),
                GradientStop::new(1.0, Color::from_rgba8(14, 15, 20, 250)),
            ],
            SpreadMode::Pad,
            Transform::identity(),
        ) {
            p.shader = grad;
        } else {
            p.set_color(Color::from_rgba8(20, 22, 28, 246));
        }
        pm.fill_path(&body, &p, FillRule::Winding, Transform::identity(), None);

        let mut rim = Paint::default();
        rim.anti_alias = true;
        rim.set_color(Color::from_rgba8(96, 102, 116, 185));
        pm.stroke_path(
            &body,
            &rim,
            &Stroke {
                width: (1.4 * scale).max(1.0),
                ..Default::default()
            },
            Transform::identity(),
            None,
        );
    }

    // Official bundled carried-survivor silhouette centered cleanly inside the medallion (no `↔` arrows!)
    if let Some(carried_ic) = bundled_perk_icon("carried_icon") {
        let target = radius * 1.38;
        let s = target / carried_ic.width().max(carried_ic.height()).max(1) as f32;
        let ox = cx - (carried_ic.width() as f32 * s) * 0.5;
        let oy = cy - (carried_ic.height() as f32 * s) * 0.5;
        pm.draw_pixmap(
            0,
            0,
            carried_ic.as_ref(),
            &PixmapPaint {
                opacity: 0.96,
                quality: FilterQuality::Bilinear,
                ..Default::default()
            },
            Transform::from_scale(s, s).post_translate(ox, oy),
            None,
        );
    }

    // Outer luminous progress arc
    let ring_r = radius + 4.0 * scale;
    let ring_w = (4.2 * scale).max(2.4);
    stroke_arc(
        pm,
        cx,
        cy,
        ring_r,
        -std::f32::consts::FRAC_PI_2,
        -std::f32::consts::FRAC_PI_2 + std::f32::consts::TAU,
        ring_w,
        [52, 54, 66, 145],
        LineCap::Butt,
    );
    if rem_frac > 0.005 {
        let start = -std::f32::consts::FRAC_PI_2;
        let end = start + std::f32::consts::TAU * rem_frac;
        stroke_arc(
            pm,
            cx,
            cy,
            ring_r,
            start,
            end,
            ring_w + 2.8 * scale,
            [236, 240, 252, 64],
            LineCap::Round,
        );
        let arc_col = if rem_sec <= 4.0 {
            [255, 92, 102, 255]
        } else {
            [244, 246, 250, 255]
        };
        stroke_arc(pm, cx, cy, ring_r, start, end, ring_w, arc_col, LineCap::Round);
    }

    // Crisp glowing countdown digits cleanly BELOW the circle (matching wiggle.webp!)
    if show_seconds {
        let txt = format_countdown_digits(rem_sec, true);
        let d_px = if txt.len() >= 4 { 19.5 * scale } else { 24.5 * scale };
        draw_neon_text(
            pm,
            fb.digits(square_font),
            &txt,
            cx - radius * 1.15,
            cy + radius + 4.5 * scale,
            radius * 2.30,
            d_px,
            [255, 255, 255, 255],
            if rem_sec <= 4.0 {
                [255, 86, 98]
            } else {
                [192, 206, 228]
            },
            TextAlign::Center,
            scale,
        );
    }
}

/// Custom Countdown card (1s..=3600s, custom name, accent RGB, and completion `end_text` banner).
#[allow(clippy::too_many_arguments)]
fn draw_custom_countdown_bar(
    pm: &mut Pixmap,
    x: f32,
    y: f32,
    w: f32,
    h: f32,
    c: &CustomCountdownConfig,
    rem_sec: f32,
    showing_end_text: bool,
    square_font: bool,
    scale: f32,
) {
    let fb = fonts();
    let acc = c.accent_rgb;
    let rem_frac = (rem_sec / c.duration_sec.max(1) as f32).clamp(0.0, 1.0);
    let r = 8.5 * scale;

    fill_linear_round_rect(pm, x, y, w, h, r, [18, 16, 26, 240], [10, 10, 16, 246], true);
    stroke_round_rect(
        pm,
        x,
        y,
        w,
        h,
        r,
        1.2 * scale,
        [acc[0], acc[1], acc[2], if showing_end_text { 245 } else { 175 }],
    );
    // Left vertical accent rail
    fill_round_rect(
        pm,
        x + 4.5 * scale,
        y + 6.0 * scale,
        3.5 * scale,
        h - 12.0 * scale,
        1.8 * scale,
        [acc[0], acc[1], acc[2], 255],
    );

    let left_x = x + 14.0 * scale;
    let right_w = 88.0 * scale;
    let bar_w = (w - 22.0 * scale - right_w).max(60.0 * scale);

    if showing_end_text && !c.end_text.trim().is_empty() {
        // Full-width glowing completion banner so up to 40-char end_text is never clipped in a corner!
        fill_round_rect(
            pm,
            x + 10.0 * scale,
            y + 3.0 * scale,
            w - 14.0 * scale,
            h - 6.0 * scale,
            6.5 * scale,
            [acc[0], acc[1], acc[2], 32],
        );
        let end_msg = c.end_text.trim();
        let full_w = (w - 26.0 * scale).max(80.0 * scale);
        draw_text(
            pm,
            &fb.ui_bold,
            &c.name.to_uppercase(),
            left_x,
            y + 5.0 * scale,
            full_w,
            9.2 * scale,
            [220, 222, 238, 225],
            TextAlign::Center,
            false,
        );
        let msg_chars = end_msg.chars().count();
        let end_px = if msg_chars > 28 {
            10.2 * scale
        } else if msg_chars > 18 {
            12.2 * scale
        } else {
            14.5 * scale
        };
        draw_neon_text(
            pm,
            &fb.ui_bold,
            end_msg,
            left_x,
            y + h - end_px - 9.0 * scale,
            full_w,
            end_px,
            [255, 255, 255, 255],
            acc,
            TextAlign::Center,
            scale,
        );
        return;
    }

    draw_text(
        pm,
        &fb.ui_bold,
        &c.name.to_uppercase(),
        left_x,
        y + 5.5 * scale,
        bar_w,
        10.5 * scale,
        [244, 242, 250, 250],
        TextAlign::Left,
        false,
    );

    let bar_y = y + h - 13.0 * scale;
    let bar_h = 7.5 * scale;
    fill_round_rect(pm, left_x, bar_y, bar_w, bar_h, 3.8 * scale, [28, 28, 38, 232]);
    let fw = (bar_w * rem_frac).max(0.0);
    if fw > 2.0 {
        fill_round_rect(pm, left_x, bar_y, fw, bar_h, 3.8 * scale, [acc[0], acc[1], acc[2], 238]);
    }

    if c.show_seconds {
        let digits = format_countdown_digits(rem_sec, true);
        let d_px = if digits.len() >= 6 { 15.0 * scale } else { 19.0 * scale };
        draw_neon_text(
            pm,
            fb.digits(square_font),
            &digits,
            x + w - right_w - 6.0 * scale,
            y + (h - d_px) * 0.42,
            right_w,
            d_px,
            [255, 255, 255, 255],
            acc,
            TextAlign::Right,
            scale,
        );
    }
}

/// Renders an individual built-in timer preview (used by QA sheets & UI inspections).
#[cfg(test)]
pub fn render_single_builtin_preview(
    cfg: &Config,
    id: BuiltinEventTimerId,
    remaining_frac: f32,
) -> Pixmap {
    let scale = (cfg.ot_suite.event_timers.pos.scale.clamp(50, 200) as f32 / 100.0).clamp(0.5, 2.0);
    let total = effective_builtin_duration(cfg, id) as f32;
    let rem_frac = remaining_frac.clamp(0.0, 1.0);
    let rem_sec = total * rem_frac;
    let elapsed_frac = 1.0 - rem_frac;
    let slot = cfg.ot_suite.event_timers.slot(id);

    if id == BuiltinEventTimerId::HookStage {
        let w = (336.0 * scale).ceil() as u32;
        let h = (68.0 * scale).ceil() as u32;
        let mut pm = Pixmap::new(w, h).unwrap();
        draw_hook_stage_bar(
            &mut pm,
            3.0 * scale,
            3.0 * scale,
            w as f32 - 6.0 * scale,
            h as f32 - 6.0 * scale,
            rem_sec,
            total,
            slot.show_seconds,
            cfg.use_square_font,
            scale,
        );
        pm
    } else if id == BuiltinEventTimerId::OniBloodFury {
        let w = (336.0 * scale).ceil() as u32;
        let h = (68.0 * scale).ceil() as u32;
        let mut pm = Pixmap::new(w, h).unwrap();
        draw_oni_blood_fury_bar(
            &mut pm,
            3.0 * scale,
            3.0 * scale,
            w as f32 - 6.0 * scale,
            h as f32 - 6.0 * scale,
            rem_sec,
            total,
            cfg.ot_suite.event_timers.oni_addon_bonus_sec,
            cfg.ot_suite.event_timers.oni_down_deduct_sec,
            slot.show_seconds,
            cfg.use_square_font,
            scale,
        );
        pm
    } else if id == BuiltinEventTimerId::Wiggle {
        let s = (114.0 * scale).ceil() as u32;
        let mut pm = Pixmap::new(s, s + (26.0 * scale).ceil() as u32).unwrap();
        draw_wiggle_medallion(
            &mut pm,
            s as f32 * 0.5,
            50.0 * scale,
            37.0 * scale,
            rem_sec,
            elapsed_frac,
            slot.show_seconds,
            cfg.use_square_font,
            scale,
        );
        pm
    } else {
        let s = (114.0 * scale).ceil() as u32;
        let mut pm = Pixmap::new(s, s + (26.0 * scale).ceil() as u32).unwrap();
        draw_perk_diamond(
            &mut pm,
            id,
            s as f32 * 0.5,
            52.0 * scale,
            44.0 * scale,
            rem_sec,
            elapsed_frac,
            slot.show_seconds,
            cfg.use_square_font,
            scale,
        );
        pm
    }
}

/// Renders the combined live Event Timers HUD overlay (Diamonds + Wiggle Medallion + Bars + Custom Countdowns).
/// Returns `None` when no timers are active and `preview == false` (zero idle HUD clutter!).
pub fn render_event_timers_overlay(
    cfg: &Config,
    runtime: &EventTimersRuntime,
    now: Instant,
    preview: bool,
) -> Option<Pixmap> {
    let et = &cfg.ot_suite.event_timers;
    let scale = (et.pos.scale.clamp(50, 200) as f32 / 100.0).clamp(0.5, 2.0);

    // Collect active (or sample preview) diamonds, wiggle, bars, and custom countdowns.
    let mut diamonds: Vec<(BuiltinEventTimerId, f32, f32, bool)> = Vec::new();
    let mut wiggle: Option<(f32, f32, bool)> = None;
    let mut hook_bar: Option<(f32, f32, bool)> = None;
    let mut oni_bar: Option<(f32, f32, bool)> = None;
    let mut custom_bars: Vec<(&CustomCountdownConfig, f32, bool)> = Vec::new();

    for id in BuiltinEventTimerId::ALL {
        let slot = et.slot(id);
        if !slot.enabled {
            continue;
        }
        if let Some((rem, tot, elap)) = runtime.remaining_builtin(id, now) {
            match id {
                BuiltinEventTimerId::Wiggle => wiggle = Some((rem, elap, slot.show_seconds)),
                BuiltinEventTimerId::HookStage => hook_bar = Some((rem, tot, slot.show_seconds)),
                BuiltinEventTimerId::OniBloodFury => oni_bar = Some((rem, tot, slot.show_seconds)),
                _ => diamonds.push((id, rem, elap, slot.show_seconds)),
            }
        }
    }
    for c in &et.custom {
        if !c.enabled {
            continue;
        }
        if let Some((rem, _, _, done)) = runtime.custom_state(c.id, now) {
            custom_bars.push((c, rem, done));
        }
    }

    let any_live = !diamonds.is_empty()
        || wiggle.is_some()
        || hook_bar.is_some()
        || oni_bar.is_some()
        || !custom_bars.is_empty();

    if !any_live {
        if !preview {
            return None;
        }
        // Rich sample showcase showing all enabled archetypes (or default trio if user disabled all)
        let mut idx = 0usize;
        for id in BuiltinEventTimerId::ALL {
            let slot = et.slot(id);
            if !slot.enabled {
                continue;
            }
            let tot = effective_builtin_duration(cfg, id) as f32;
            let frac_rem = [0.68_f32, 0.44, 0.78, 0.56, 0.35][idx % 5];
            idx += 1;
            match id {
                BuiltinEventTimerId::Wiggle => wiggle = Some((tot * frac_rem, 1.0 - frac_rem, slot.show_seconds)),
                BuiltinEventTimerId::HookStage => hook_bar = Some((tot * frac_rem, tot, slot.show_seconds)),
                BuiltinEventTimerId::OniBloodFury => oni_bar = Some((tot * frac_rem, tot, slot.show_seconds)),
                _ => {
                    if diamonds.len() < 4 {
                        diamonds.push((id, tot * frac_rem, 1.0 - frac_rem, slot.show_seconds));
                    }
                }
            }
        }
        for c in et.custom.iter().filter(|c| c.enabled).take(2) {
            custom_bars.push((c, c.duration_sec as f32 * 0.62, false));
        }
        if diamonds.is_empty() && wiggle.is_none() && hook_bar.is_none() && oni_bar.is_none() && custom_bars.is_empty() {
            diamonds.push((BuiltinEventTimerId::BorrowedTime, 14.0, 0.30, true));
            diamonds.push((BuiltinEventTimerId::DecisiveStrike, 38.0, 0.37, true));
            wiggle = Some((10.4, 0.35, true));
            hook_bar = Some((46.0, 70.0, true));
            oni_bar = Some((31.0, effective_builtin_duration(cfg, BuiltinEventTimerId::OniBloodFury) as f32, true));
        }
    }

    let pad = 8.0 * scale;
    let gap = 10.0 * scale;
    let icon_cell = 96.0 * scale;
    let icon_row_h = 114.0 * scale;
    let top_items = diamonds.len() + usize::from(wiggle.is_some());
    let top_cols = top_items.clamp(1, 5);
    let top_rows = if top_items == 0 { 0 } else { top_items.div_ceil(top_cols) };
    let top_w = if top_items == 0 {
        0.0
    } else {
        top_cols as f32 * icon_cell + (top_cols.saturating_sub(1)) as f32 * gap
    };

    let bar_w = (332.0 * scale).max(top_w);
    let hook_h = 62.0 * scale;
    let oni_h = 64.0 * scale;
    let custom_h = 46.0 * scale;

    let mut total_h = pad * 2.0;
    if top_rows > 0 {
        total_h += top_rows as f32 * icon_row_h + (top_rows.saturating_sub(1)) as f32 * gap;
    }
    let has_bars = hook_bar.is_some() || oni_bar.is_some() || !custom_bars.is_empty();
    if top_rows > 0 && has_bars {
        total_h += gap;
    }
    let mut bar_count = 0usize;
    if hook_bar.is_some() {
        total_h += hook_h;
        bar_count += 1;
    }
    if oni_bar.is_some() {
        if bar_count > 0 {
            total_h += gap * 0.7;
        }
        total_h += oni_h;
        bar_count += 1;
    }
    for _ in &custom_bars {
        if bar_count > 0 {
            total_h += gap * 0.7;
        }
        total_h += custom_h;
        bar_count += 1;
    }

    let canvas_w = (bar_w + pad * 2.0).ceil().max(64.0) as u32;
    let canvas_h = total_h.ceil().max(48.0) as u32;
    let mut pm = Pixmap::new(canvas_w, canvas_h)?;

    let mut cur_y = pad;
    if top_items > 0 {
        let mut idx = 0usize;
        for &(id, rem, elap, show_s) in &diamonds {
            let row = idx / top_cols;
            let col = idx % top_cols;
            let cx = pad + col as f32 * (icon_cell + gap) + icon_cell * 0.5;
            let cy = cur_y + row as f32 * (icon_row_h + gap) + 44.0 * scale;
            draw_perk_diamond(
                &mut pm,
                id,
                cx,
                cy,
                40.0 * scale,
                rem,
                elap,
                show_s,
                cfg.use_square_font,
                scale,
            );
            idx += 1;
        }
        if let Some((rem, elap, show_s)) = wiggle {
            let row = idx / top_cols;
            let col = idx % top_cols;
            let cx = pad + col as f32 * (icon_cell + gap) + icon_cell * 0.5;
            let cy = cur_y + row as f32 * (icon_row_h + gap) + 42.0 * scale;
            draw_wiggle_medallion(
                &mut pm,
                cx,
                cy,
                34.0 * scale,
                rem,
                elap,
                show_s,
                cfg.use_square_font,
                scale,
            );
        }
        cur_y += top_rows as f32 * icon_row_h + (top_rows.saturating_sub(1)) as f32 * gap;
        if has_bars {
            cur_y += gap;
        }
    }

    let mut drawn_bars = 0usize;
    if let Some((rem, tot, show_s)) = hook_bar {
        draw_hook_stage_bar(
            &mut pm,
            pad,
            cur_y,
            bar_w,
            hook_h,
            rem,
            tot,
            show_s,
            cfg.use_square_font,
            scale,
        );
        cur_y += hook_h;
        drawn_bars += 1;
    }
    if let Some((rem, tot, show_s)) = oni_bar {
        if drawn_bars > 0 {
            cur_y += gap * 0.7;
        }
        draw_oni_blood_fury_bar(
            &mut pm,
            pad,
            cur_y,
            bar_w,
            oni_h,
            rem,
            tot,
            et.oni_addon_bonus_sec,
            et.oni_down_deduct_sec,
            show_s,
            cfg.use_square_font,
            scale,
        );
        cur_y += oni_h;
        drawn_bars += 1;
    }
    for (c, rem, done) in custom_bars {
        if drawn_bars > 0 {
            cur_y += gap * 0.7;
        }
        draw_custom_countdown_bar(
            &mut pm,
            pad,
            cur_y,
            bar_w,
            custom_h,
            c,
            rem,
            done,
            cfg.use_square_font,
            scale,
        );
        cur_y += custom_h;
        drawn_bars += 1;
    }

    Some(pm)
}
