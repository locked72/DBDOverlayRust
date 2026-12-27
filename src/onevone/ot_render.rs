use tiny_skia::{
    Color, FillRule, GradientStop, LineCap, LinearGradient, Paint, PathBuilder, Pixmap, Point,
    SpreadMode, Stroke, Transform,
};

use crate::config::Config;
use crate::overlay::{
    draw_text, draw_text_outlined, fill_round_rect, fonts, measure_text, rounded_rect_path,
    stroke_round_rect, TextAlign,
};

use super::logic::{OneVOneLogic, OneVOneState};
use super::render::{accent, AccentDef};

pub const OT_TIMER_THEMES: &[(&str, &str)] = &[
    ("Default", "Default"),
    ("Minimal Glass", "Minimal Glass"),
    ("Circular", "Circular"),
    ("Nostalgia", "Nostalgia"),
    ("Arcade", "Arcade"),
    ("Nano Strip", "Nano Strip"),
    ("Slate Stack", "Slate Stack"),
];

pub const PRIDE_STOPS: [(f32, [u8; 3]); 6] = [
    (0.00, [228, 3, 3]),
    (0.20, [255, 140, 0]),
    (0.40, [255, 237, 0]),
    (0.60, [0, 180, 68]),
    (0.80, [36, 114, 242]),
    (1.00, [148, 56, 212]),
];

pub fn accent_gradient_stops(acc: AccentDef, alpha: u8) -> Vec<GradientStop> {
    if acc.rainbow {
        PRIDE_STOPS
            .iter()
            .map(|&(pos, rgb)| GradientStop::new(pos, Color::from_rgba8(rgb[0], rgb[1], rgb[2], alpha)))
            .collect()
    } else {
        vec![
            GradientStop::new(0.0, Color::from_rgba8(acc.c1[0], acc.c1[1], acc.c1[2], alpha)),
            GradientStop::new(1.0, Color::from_rgba8(acc.c2[0], acc.c2[1], acc.c2[2], alpha)),
        ]
    }
}

pub fn fill_accent_rect(
    pm: &mut Pixmap,
    x: f32,
    y: f32,
    w: f32,
    h: f32,
    r: f32,
    acc: AccentDef,
    alpha: u8,
) {
    let Some(path) = rounded_rect_path(x, y, w, h, r) else {
        return;
    };
    let mut paint = Paint::default();
    paint.anti_alias = true;
    if let Some(grad) = LinearGradient::new(
        Point::from_xy(x, y),
        Point::from_xy(x + w, y),
        accent_gradient_stops(acc, alpha),
        SpreadMode::Pad,
        Transform::identity(),
    ) {
        paint.shader = grad;
    } else {
        paint.set_color(Color::from_rgba8(acc.c1[0], acc.c1[1], acc.c1[2], alpha));
    }
    pm.fill_path(&path, &paint, FillRule::Winding, Transform::identity(), None);
}

pub fn stroke_accent_rect(
    pm: &mut Pixmap,
    x: f32,
    y: f32,
    w: f32,
    h: f32,
    r: f32,
    width: f32,
    acc: AccentDef,
    alpha: u8,
) {
    let Some(path) = rounded_rect_path(x, y, w, h, r) else {
        return;
    };
    let mut paint = Paint::default();
    paint.anti_alias = true;
    if let Some(grad) = LinearGradient::new(
        Point::from_xy(x, y),
        Point::from_xy(x + w, y + h),
        accent_gradient_stops(acc, alpha),
        SpreadMode::Pad,
        Transform::identity(),
    ) {
        paint.shader = grad;
    } else {
        paint.set_color(Color::from_rgba8(acc.c1[0], acc.c1[1], acc.c1[2], alpha));
    }
    let stroke = Stroke {
        width,
        ..Default::default()
    };
    pm.stroke_path(&path, &paint, &stroke, Transform::identity(), None);
}

fn pace_digit_color(is_active: bool, warn: u8, default_active: [u8; 4], inactive: [u8; 4]) -> [u8; 4] {
    if !is_active {
        return inactive;
    }
    match warn {
        3 => [68, 234, 112, 255],  // beating opponent (vivid green)
        2 => [255, 92, 92, 255],   // <10s left (coral red)
        1 => [255, 198, 72, 255],  // <20s left (amber gold)
        _ => default_active,
    }
}

fn format_history_strip(logic: &OneVOneLogic, show_ms: bool, sub60: bool) -> Option<String> {
    if logic.rounds.is_empty() {
        return None;
    }
    let mut pairs: Vec<String> = Vec::new();
    let mut i = 0usize;
    let mut round_no = 1usize;
    while i < logic.rounds.len() {
        let a = &logic.rounds[i];
        let ta = OneVOneLogic::format_time_compact(a.seconds, show_ms, sub60);
        if i + 1 < logic.rounds.len() && logic.rounds[i + 1].survivor != a.survivor {
            let b = &logic.rounds[i + 1];
            let tb = OneVOneLogic::format_time_compact(b.seconds, show_ms, sub60);
            let (p1, p2) = if a.survivor == 0 { (ta, tb) } else { (tb, ta) };
            pairs.push(format!("R{round_no} {p1}/{p2}"));
            i += 2;
        } else {
            let tag = if a.survivor == 0 { "P1" } else { "P2" };
            pairs.push(format!("R{round_no} {tag}:{ta}"));
            i += 1;
        }
        round_no += 1;
    }
    let keep = pairs.len().saturating_sub(3);
    Some(pairs[keep..].join("  ·  "))
}

fn append_history_strip(pm: Pixmap, cfg: &Config, logic: &OneVOneLogic, scale: f32) -> Pixmap {
    if !cfg.timer_show_history {
        return pm;
    }
    let Some(hist) = format_history_strip(logic, cfg.timer_show_ms, cfg.timer_sub60_compact) else {
        return pm;
    };
    let strip_h = (24.0 * scale).ceil().max(18.0) as u32;
    let gap = (4.0 * scale).ceil().max(2.0) as u32;
    let mut out = Pixmap::new(pm.width(), pm.height() + gap + strip_h).unwrap();
    out.draw_pixmap(
        0,
        0,
        pm.as_ref(),
        &tiny_skia::PixmapPaint::default(),
        Transform::identity(),
        None,
    );
    let y = (pm.height() + gap) as f32;
    let w = out.width() as f32;
    let h = strip_h as f32;
    fill_round_rect(&mut out, 2.0, y, (w - 4.0).max(8.0), h - 1.0, 6.0 * scale, [12, 12, 16, 224]);
    stroke_round_rect(&mut out, 2.0, y, (w - 4.0).max(8.0), h - 1.0, 6.0 * scale, 1.0, [48, 48, 56, 210]);
    let fb = fonts();
    draw_text(
        &mut out,
        &fb.ui_bold,
        &hist,
        8.0 * scale,
        y + 4.5 * scale,
        (w - 16.0 * scale).max(20.0),
        11.2 * scale,
        [192, 198, 212, 245],
        TextAlign::Center,
        false,
    );
    out
}

pub fn render_overlay_tools_timer(cfg: &Config, logic: &OneVOneLogic, scale: f32) -> Pixmap {
    let base = match cfg.ot_timer_theme.clamp(0, 6) {
        1 => render_ot_minimal_glass(cfg, logic, scale),
        2 => render_ot_circular(cfg, logic, scale),
        3 => render_ot_nostalgia(cfg, logic, scale),
        4 => render_ot_arcade(cfg, logic, scale),
        5 => render_ot_nano_strip(cfg, logic, scale),
        6 => render_ot_slate_stack(cfg, logic, scale),
        _ => render_ot_default(cfg, logic, scale),
    };
    append_history_strip(base, cfg, logic, scale)
}

/// Theme 0: Default (Dead by Timer v4 classic sharp top strip + accent score box + Square.ttf digits + active bottom bar)
fn render_ot_default(cfg: &Config, logic: &OneVOneLogic, scale: f32) -> Pixmap {
    let base_w = 544.0_f32;
    let base_h = 104.0_f32;
    let w = (base_w * scale).ceil().max(16.0) as u32;
    let h = (base_h * scale).ceil().max(16.0) as u32;
    let mut pm = Pixmap::new(w, h).unwrap();
    let s = |v: f32| v * scale;

    let acc = accent(cfg.accent_index);
    let (times, warn) = logic.shown();
    let fb = fonts();
    let digit_font = &fb.square;

    let top_h = 38.0_f32;
    let score_w = 100.0_f32;
    let side_w = (base_w - score_w) * 0.5;

    let (name_bg, name_fg) = match cfg.timer_name_bg {
        1 => ([16, 16, 20, 244], [248, 248, 252, 255]), // Dark
        2 => ([242, 243, 246, 246], [18, 18, 22, 255]), // White
        _ => ([62, 62, 68, 232], [248, 248, 252, 255]), // Default charcoal
    };

    // Bottom dark clock bar
    fill_round_rect(&mut pm, 0.0, s(top_h), s(base_w), s(base_h - top_h), 0.0, [14, 14, 18, 236]);
    // Left & right name headers
    fill_round_rect(&mut pm, 0.0, 0.0, s(side_w), s(top_h), 0.0, name_bg);
    fill_round_rect(&mut pm, s(side_w + score_w), 0.0, s(side_w), s(top_h), 0.0, name_bg);
    // Center glossy accent score block
    fill_accent_rect(&mut pm, s(side_w), 0.0, s(score_w), s(top_h), 0.0, acc, 248);
    // Crisp 1px top/mid divider
    fill_round_rect(&mut pm, 0.0, s(top_h - 1.0), s(base_w), s(1.0).max(1.0), 0.0, [255, 255, 255, 42]);

    // Names & score
    draw_text(&mut pm, &fb.ui_bold, &cfg.player1.to_uppercase(), s(8.0), s(9.5), s(side_w - 16.0), s(18.0), name_fg, TextAlign::Center, false);
    draw_text(&mut pm, &fb.ui_bold, &cfg.player2.to_uppercase(), s(side_w + score_w + 8.0), s(9.5), s(side_w - 16.0), s(18.0), name_fg, TextAlign::Center, false);
    let score_txt = format!("{} - {}", logic.score[0], logic.score[1]);
    draw_text(&mut pm, &fb.ui_bold, &score_txt, s(side_w + 4.0), s(8.5), s(score_w - 8.0), s(20.5), [255, 255, 255, 255], TextAlign::Center, true);

    // Timers + active side bottom bar
    let sides = [(0usize, 0.0_f32), (1usize, side_w + score_w)];
    for (idx, sx) in sides {
        let is_selected = logic.survivor == idx;
        let is_active = is_selected && matches!(logic.state, OneVOneState::Running | OneVOneState::Paused | OneVOneState::Armed);
        let t_str = OneVOneLogic::format_time_compact(times[idx], cfg.timer_show_ms, cfg.timer_sub60_compact);
        let col = pace_digit_color(is_active, warn, [255, 255, 255, 255], [244, 246, 252, 242]);
        draw_text(&mut pm, digit_font, &t_str, s(sx + 6.0), s(top_h + 15.0), s(side_w - 12.0), s(36.0), col, TextAlign::Center, true);
        if is_selected {
            let bar_h = s(3.5).max(2.5);
            fill_accent_rect(&mut pm, s(sx), s(base_h) - bar_h, s(side_w), bar_h, 0.0, acc, 255);
        }
    }

    if cfg.edit_mode {
        stroke_round_rect(&mut pm, 1.0, 1.0, s(base_w) - 2.0, s(base_h) - 2.0, 2.0, s(2.0), [245, 158, 11, 255]);
    }
    pm
}

/// Theme 1: Minimal Glass (frosted translucent rounded pill, accent score chip, glowing bordered active timer box)
fn render_ot_minimal_glass(cfg: &Config, logic: &OneVOneLogic, scale: f32) -> Pixmap {
    let base_w = 500.0_f32;
    let base_h = 126.0_f32;
    let w = (base_w * scale).ceil().max(16.0) as u32;
    let h = (base_h * scale).ceil().max(16.0) as u32;
    let mut pm = Pixmap::new(w, h).unwrap();
    let s = |v: f32| v * scale;

    let acc = accent(cfg.accent_index);
    let (times, warn) = logic.shown();
    let fb = fonts();
    let digit_font = &fb.square;

    // Translucent frosted glass body
    fill_round_rect(&mut pm, s(2.0), s(2.0), s(base_w - 4.0), s(base_h - 4.0), s(18.0), [24, 24, 30, 158]);
    stroke_round_rect(&mut pm, s(2.0), s(2.0), s(base_w - 4.0), s(base_h - 4.0), s(18.0), s(1.2), [255, 255, 255, 52]);

    // Top row: P1 name, center accent-tinted score pill, P2 name
    let score_w = 104.0_f32;
    let score_x = (base_w - score_w) * 0.5;
    fill_accent_rect(&mut pm, s(score_x), s(14.0), s(score_w), s(34.0), s(9.0), acc, 110);
    stroke_accent_rect(&mut pm, s(score_x), s(14.0), s(score_w), s(34.0), s(9.0), s(1.0), acc, 155);
    let score_txt = format!("{} — {}", logic.score[0], logic.score[1]);
    draw_text_outlined(&mut pm, &fb.ui_bold, &score_txt, s(score_x), s(21.5), s(score_w), s(19.0), [255, 255, 255, 255], [10, 10, 14, 150], TextAlign::Center);

    draw_text_outlined(&mut pm, &fb.ui_bold, &cfg.player1.to_uppercase(), s(18.0), s(22.0), s(score_x - 28.0), s(18.5), [252, 252, 255, 255], [10, 10, 14, 170], TextAlign::Center);
    draw_text_outlined(&mut pm, &fb.ui_bold, &cfg.player2.to_uppercase(), s(score_x + score_w + 10.0), s(22.0), s(score_x - 28.0), s(18.5), [252, 252, 255, 255], [10, 10, 14, 170], TextAlign::Center);

    // Bottom row: timers (active timer sits in a glowing accent glass box)
    let box_w = 214.0_f32;
    let box_h = 50.0_f32;
    let box_y = 62.0_f32;
    let sides = [(0usize, 18.0_f32), (1usize, base_w - 18.0 - box_w)];
    for (idx, bx) in sides {
        let is_selected = logic.survivor == idx;
        let is_active = is_selected && matches!(logic.state, OneVOneState::Running | OneVOneState::Paused | OneVOneState::Armed);
        if is_selected {
            fill_accent_rect(&mut pm, s(bx), s(box_y), s(box_w), s(box_h), s(10.0), acc, 54);
            stroke_accent_rect(&mut pm, s(bx), s(box_y), s(box_w), s(box_h), s(10.0), s(1.8), acc, 238);
        }
        let t_str = OneVOneLogic::format_time_compact(times[idx], cfg.timer_show_ms, cfg.timer_sub60_compact);
        let col = pace_digit_color(is_active, warn, [255, 255, 255, 255], [244, 246, 252, 238]);
        draw_text_outlined(&mut pm, digit_font, &t_str, s(bx + 6.0), s(box_y + 10.0), s(box_w - 12.0), s(33.0), col, [8, 8, 12, 165], TextAlign::Center);
    }

    if cfg.edit_mode {
        stroke_round_rect(&mut pm, s(2.0), s(2.0), s(base_w - 4.0), s(base_h - 4.0), s(18.0), s(2.0), [245, 158, 11, 255]);
    }
    pm
}

/// Theme 2: Circular Progress (smoked rounded plate, dual radial progress rings, glowing center score)
fn render_ot_circular(cfg: &Config, logic: &OneVOneLogic, scale: f32) -> Pixmap {
    let base_w = 532.0_f32;
    let base_h = 172.0_f32;
    let w = (base_w * scale).ceil().max(16.0) as u32;
    let h = (base_h * scale).ceil().max(16.0) as u32;
    let mut pm = Pixmap::new(w, h).unwrap();
    let s = |v: f32| v * scale;

    let acc = accent(cfg.accent_index);
    let (times, warn) = logic.shown();
    let fb = fonts();
    let digit_font = &fb.square;

    fill_round_rect(&mut pm, s(2.0), s(2.0), s(base_w - 4.0), s(base_h - 4.0), s(18.0), [36, 36, 42, 206]);
    stroke_round_rect(&mut pm, s(2.0), s(2.0), s(base_w - 4.0), s(base_h - 4.0), s(18.0), s(1.0), [255, 255, 255, 38]);

    let centers = [(0usize, 134.0_f32, &cfg.player1), (1usize, base_w - 134.0, &cfg.player2)];
    let cy = 104.0_f32;
    let radius = 49.0_f32;

    for (idx, cx, name) in centers {
        let is_selected = logic.survivor == idx;
        let is_active = is_selected && matches!(logic.state, OneVOneState::Running | OneVOneState::Paused | OneVOneState::Armed);
        // Target duration for active ring progress (opponent's pending time only, else 60s lap)
        let pending_target = logic
            .pending_round()
            .filter(|r| r.survivor != idx && r.seconds > 1.0)
            .map(|r| r.seconds);
        draw_text_outlined(&mut pm, &fb.ui_bold, &name.to_uppercase(), s(cx - 105.0), s(14.0), s(210.0), s(18.0), [252, 252, 255, 255], [10, 10, 14, 180], TextAlign::Center);

        // Background track ring
        if let Some(circle) = PathBuilder::from_circle(s(cx), s(cy), s(radius)) {
            let mut p = Paint::default();
            p.set_color(Color::from_rgba8(255, 255, 255, 42));
            p.anti_alias = true;
            let st = Stroke { width: s(5.0), ..Default::default() };
            pm.stroke_path(&circle, &p, &st, Transform::identity(), None);
        }

        // Progress arc
        let frac = if is_selected {
            let t = times[idx].max(0.0);
            if let Some(target) = pending_target {
                (t / target).clamp(0.02, 1.0) as f32
            } else if t > 0.05 {
                let lap = (t % 60.0) / 60.0;
                if lap < 0.02 && t >= 60.0 { 1.0 } else { lap.max(0.05) as f32 }
            } else {
                0.04
            }
        } else if times[idx] > 0.05 {
            ((times[idx] % 60.0) / 60.0).max(0.04) as f32
        } else {
            0.0
        };

        if is_selected && frac > 0.01 {
            let steps = ((frac * 64.0).ceil() as usize).max(4);
            let start_a = -std::f32::consts::FRAC_PI_2;
            let end_a = start_a + frac * std::f32::consts::TAU;
            let mut pb = PathBuilder::new();
            for step in 0..=steps {
                let a = start_a + (end_a - start_a) * (step as f32 / steps as f32);
                let px = s(cx) + s(radius) * a.cos();
                let py = s(cy) + s(radius) * a.sin();
                if step == 0 {
                    pb.move_to(px, py);
                } else {
                    pb.line_to(px, py);
                }
            }
            if let Some(arc_path) = pb.finish() {
                let mut p = Paint::default();
                p.anti_alias = true;
                if let Some(grad) = LinearGradient::new(
                    Point::from_xy(s(cx - radius), s(cy - radius)),
                    Point::from_xy(s(cx + radius), s(cy + radius)),
                    accent_gradient_stops(acc, 255),
                    SpreadMode::Pad,
                    Transform::identity(),
                ) {
                    p.shader = grad;
                } else {
                    p.set_color(Color::from_rgba8(acc.c1[0], acc.c1[1], acc.c1[2], 255));
                }
                let st = Stroke { width: s(5.2), line_cap: LineCap::Round, ..Default::default() };
                pm.stroke_path(&arc_path, &p, &st, Transform::identity(), None);
            }
        } else if let Some(dot) = PathBuilder::from_circle(s(cx), s(cy - radius), s(3.2)) {
            let mut p = Paint::default();
            p.set_color(Color::from_rgba8(acc.c1[0], acc.c1[1], acc.c1[2], 220));
            p.anti_alias = true;
            pm.fill_path(&dot, &p, FillRule::Winding, Transform::identity(), None);
        }

        let t_str = OneVOneLogic::format_time_compact(times[idx], cfg.timer_show_ms, cfg.timer_sub60_compact);
        let col = pace_digit_color(is_active, warn, [255, 255, 255, 255], [242, 244, 250, 240]);
        draw_text_outlined(&mut pm, digit_font, &t_str, s(cx - 46.0), s(cy - 12.0), s(92.0), s(24.0), col, [8, 8, 12, 180], TextAlign::Center);
    }

    // Center glowing score
    let score_txt = format!("{} - {}", logic.score[0], logic.score[1]);
    let score_x = s(base_w * 0.5 - 52.0);
    draw_text_outlined(&mut pm, &fb.ui_bold, &score_txt, score_x, s(cy - 13.0), s(104.0), s(26.0), [255, 255, 255, 255], [acc.c1[0], acc.c1[1], acc.c1[2], 145], TextAlign::Center);

    if cfg.edit_mode {
        stroke_round_rect(&mut pm, s(2.0), s(2.0), s(base_w - 4.0), s(base_h - 4.0), s(18.0), s(2.0), [245, 158, 11, 255]);
    }
    pm
}

/// Theme 3: Nostalgia (pure black bar, classic glowing cyan & vivid green Square.ttf retro digits)
fn render_ot_nostalgia(cfg: &Config, logic: &OneVOneLogic, scale: f32) -> Pixmap {
    let base_w = 486.0_f32;
    let base_h = 74.0_f32;
    let w = (base_w * scale).ceil().max(16.0) as u32;
    let h = (base_h * scale).ceil().max(16.0) as u32;
    let mut pm = Pixmap::new(w, h).unwrap();
    let s = |v: f32| v * scale;

    let (times, warn) = logic.shown();
    let fb = fonts();
    let digit_font = &fb.square;

    fill_round_rect(&mut pm, 0.0, 0.0, s(base_w), s(base_h), 0.0, [4, 4, 6, 248]);

    let p1_col = if logic.survivor == 0 {
        pace_digit_color(matches!(logic.state, OneVOneState::Running | OneVOneState::Paused), warn, [78, 206, 255, 255], [78, 206, 255, 240])
    } else {
        [78, 206, 255, 225]
    };
    let p2_col = if logic.survivor == 1 {
        pace_digit_color(matches!(logic.state, OneVOneState::Running | OneVOneState::Paused), warn, [56, 242, 78, 255], [56, 242, 78, 240])
    } else {
        [56, 242, 78, 225]
    };

    let t0 = OneVOneLogic::format_time_compact(times[0], cfg.timer_show_ms, cfg.timer_sub60_compact);
    let t1 = OneVOneLogic::format_time_compact(times[1], cfg.timer_show_ms, cfg.timer_sub60_compact);
    draw_text_outlined(&mut pm, digit_font, &t0, s(12.0), s(16.0), s(206.0), s(42.0), p1_col, [p1_col[0] / 3, p1_col[1] / 3, p1_col[2] / 3, 130], TextAlign::Center);
    draw_text_outlined(&mut pm, digit_font, &t1, s(base_w - 218.0), s(16.0), s(206.0), s(42.0), p2_col, [p2_col[0] / 3, p2_col[1] / 3, p2_col[2] / 3, 130], TextAlign::Center);

    if logic.score != [0, 0] {
        let sc = format!("{}-{}", logic.score[0], logic.score[1]);
        draw_text(&mut pm, &fb.ui_bold, &sc, s(base_w * 0.5 - 32.0), s(29.0), s(64.0), s(15.0), [150, 156, 168, 210], TextAlign::Center, false);
    }

    if cfg.edit_mode {
        stroke_round_rect(&mut pm, 1.0, 1.0, s(base_w) - 2.0, s(base_h) - 2.0, 0.0, s(2.0), [245, 158, 11, 255]);
    }
    pm
}

/// Theme 4: Arcade (retro neon double-bordered black cabinet, P1/P2 yellow tags, active glowing timer box)
fn render_ot_arcade(cfg: &Config, logic: &OneVOneLogic, scale: f32) -> Pixmap {
    let base_w = 544.0_f32;
    let base_h = 132.0_f32;
    let w = (base_w * scale).ceil().max(16.0) as u32;
    let h = (base_h * scale).ceil().max(16.0) as u32;
    let mut pm = Pixmap::new(w, h).unwrap();
    let s = |v: f32| v * scale;

    let acc = accent(cfg.accent_index);
    let (times, warn) = logic.shown();
    let fb = fonts();
    let digit_font = &fb.square;

    // Black cabinet + double glowing neon frame
    fill_round_rect(&mut pm, s(2.0), s(2.0), s(base_w - 4.0), s(base_h - 4.0), s(4.0), [6, 5, 9, 246]);
    stroke_accent_rect(&mut pm, s(3.0), s(3.0), s(base_w - 6.0), s(base_h - 6.0), s(4.0), s(4.5), acc, 72);
    stroke_accent_rect(&mut pm, s(4.0), s(4.0), s(base_w - 8.0), s(base_h - 8.0), s(3.0), s(2.0), acc, 255);

    // Top marquee header
    let hdr_x = 16.0_f32;
    let hdr_y = 14.0_f32;
    let hdr_w = base_w - 32.0;
    let hdr_h = 34.0_f32;
    stroke_accent_rect(&mut pm, s(hdr_x), s(hdr_y), s(hdr_w), s(hdr_h), s(2.0), s(1.0), acc, 92);

    let neon_pink = [acc.c2[0], acc.c2[1], acc.c2[2], 255];
    draw_text(&mut pm, digit_font, "P1", s(hdr_x + 10.0), s(hdr_y + 8.0), s(34.0), s(18.0), [255, 214, 48, 255], TextAlign::Left, true);
    draw_text(&mut pm, digit_font, "P2", s(hdr_x + hdr_w - 44.0), s(hdr_y + 8.0), s(34.0), s(18.0), [255, 214, 48, 255], TextAlign::Right, true);

    let score_txt = format!("{}-{}", logic.score[0], logic.score[1]);
    draw_text(&mut pm, &fb.ui_bold, &score_txt, s(base_w * 0.5 - 32.0), s(hdr_y + 9.0), s(64.0), s(16.0), [255, 86, 98, 255], TextAlign::Center, true);
    draw_text(&mut pm, &fb.ui_bold, &cfg.player1.to_uppercase(), s(hdr_x + 48.0), s(hdr_y + 9.0), s(hdr_w * 0.5 - 84.0), s(16.5), neon_pink, TextAlign::Center, false);
    draw_text(&mut pm, &fb.ui_bold, &cfg.player2.to_uppercase(), s(base_w * 0.5 + 36.0), s(hdr_y + 9.0), s(hdr_w * 0.5 - 84.0), s(16.5), neon_pink, TextAlign::Center, false);

    // Dual bordered digital boxes
    let box_y = 58.0_f32;
    let box_h = 56.0_f32;
    let box_w = (hdr_w - 14.0) * 0.5;
    let boxes = [(0usize, hdr_x), (1usize, hdr_x + box_w + 14.0)];
    for (idx, bx) in boxes {
        let is_selected = logic.survivor == idx;
        let is_active = is_selected && matches!(logic.state, OneVOneState::Running | OneVOneState::Paused | OneVOneState::Armed);
        if is_selected {
            stroke_accent_rect(&mut pm, s(bx), s(box_y), s(box_w), s(box_h), s(2.0), s(4.0), acc, 60);
            stroke_accent_rect(&mut pm, s(bx), s(box_y), s(box_w), s(box_h), s(2.0), s(1.8), acc, 255);
        } else {
            stroke_round_rect(&mut pm, s(bx), s(box_y), s(box_w), s(box_h), s(2.0), s(1.2), [56, 62, 74, 210]);
        }
        let t_str = OneVOneLogic::format_time_compact(times[idx], cfg.timer_show_ms, cfg.timer_sub60_compact);
        let col = if is_selected {
            pace_digit_color(is_active, warn, neon_pink, neon_pink)
        } else {
            [74, 136, 168, 225]
        };
        draw_text(&mut pm, digit_font, &t_str, s(bx + 6.0), s(box_y + 12.0), s(box_w - 12.0), s(33.0), col, TextAlign::Center, true);
    }

    if cfg.edit_mode {
        stroke_round_rect(&mut pm, 1.0, 1.0, s(base_w) - 2.0, s(base_h) - 2.0, s(3.0), s(2.0), [245, 158, 11, 255]);
    }
    pm
}

/// Theme 5: Nano Strip (ultra-compact single horizontal rounded dark strip + glowing active bottom line)
fn render_ot_nano_strip(cfg: &Config, logic: &OneVOneLogic, scale: f32) -> Pixmap {
    let base_w = 504.0_f32;
    let base_h = 46.0_f32;
    let w = (base_w * scale).ceil().max(16.0) as u32;
    let h = (base_h * scale).ceil().max(16.0) as u32;
    let mut pm = Pixmap::new(w, h).unwrap();
    let s = |v: f32| v * scale;

    let acc = accent(cfg.accent_index);
    let (times, warn) = logic.shown();
    let fb = fonts();
    let digit_font = &fb.square;

    fill_round_rect(&mut pm, s(1.0), s(1.0), s(base_w - 2.0), s(base_h - 2.0), s(9.0), [36, 36, 42, 238]);
    stroke_round_rect(&mut pm, s(1.0), s(1.0), s(base_w - 2.0), s(base_h - 2.0), s(9.0), s(1.0), [64, 64, 74, 195]);

    // Center score chip
    let sc_w = 64.0_f32;
    let sc_x = (base_w - sc_w) * 0.5;
    fill_accent_rect(&mut pm, s(sc_x), s(7.0), s(sc_w), s(base_h - 14.0), s(6.0), acc, 145);
    let sc_txt = format!("{}—{}", logic.score[0], logic.score[1]);
    draw_text(&mut pm, &fb.ui_bold, &sc_txt, s(sc_x), s(14.5), s(sc_w), s(16.0), [255, 255, 255, 255], TextAlign::Center, false);

    // Left half: Player 1 (left) + time (near center)
    let t0 = OneVOneLogic::format_time_compact(times[0], cfg.timer_show_ms, cfg.timer_sub60_compact);
    let t1 = OneVOneLogic::format_time_compact(times[1], cfg.timer_show_ms, cfg.timer_sub60_compact);
    let active0 = logic.survivor == 0 && matches!(logic.state, OneVOneState::Running | OneVOneState::Paused | OneVOneState::Armed);
    let active1 = logic.survivor == 1 && matches!(logic.state, OneVOneState::Running | OneVOneState::Paused | OneVOneState::Armed);
    let c0 = pace_digit_color(active0, warn, [252, 252, 255, 255], [196, 200, 210, 235]);
    let c1 = pace_digit_color(active1, warn, [252, 252, 255, 255], [196, 200, 210, 235]);

    draw_text(&mut pm, &fb.ui_bold, &cfg.player1.to_uppercase(), s(14.0), s(15.5), s(106.0), s(14.0), [245, 246, 250, 255], TextAlign::Left, false);
    draw_text(&mut pm, digit_font, &t0, s(122.0), s(11.0), s(sc_x - 132.0), s(23.0), c0, TextAlign::Right, false);

    draw_text(&mut pm, digit_font, &t1, s(sc_x + sc_w + 10.0), s(11.0), s(sc_x - 132.0), s(23.0), c1, TextAlign::Left, false);
    draw_text(&mut pm, &fb.ui_bold, &cfg.player2.to_uppercase(), s(base_w - 120.0), s(15.5), s(106.0), s(14.0), [245, 246, 250, 255], TextAlign::Right, false);

    // Thin active underline along the active half
    let bar_h = s(2.5).max(2.0);
    if logic.survivor == 0 {
        fill_accent_rect(&mut pm, s(12.0), s(base_h - 1.5) - bar_h, s(sc_x - 16.0), bar_h, s(1.0), acc, 255);
    } else {
        fill_accent_rect(&mut pm, s(sc_x + sc_w + 4.0), s(base_h - 1.5) - bar_h, s(sc_x - 16.0), bar_h, s(1.0), acc, 255);
    }

    if cfg.edit_mode {
        stroke_round_rect(&mut pm, s(1.0), s(1.0), s(base_w - 2.0), s(base_h - 2.0), s(9.0), s(2.0), [245, 158, 11, 255]);
    }
    pm
}

/// Theme 6: Slate Stack (2 stacked dark slate rows with left vertical active bar, Square.ttf timers, right score column)
fn render_ot_slate_stack(cfg: &Config, logic: &OneVOneLogic, scale: f32) -> Pixmap {
    let base_w = 436.0_f32;
    let row_h = 46.0_f32;
    let base_h = row_h * 2.0 + 1.0;
    let w = (base_w * scale).ceil().max(16.0) as u32;
    let h = (base_h * scale).ceil().max(16.0) as u32;
    let mut pm = Pixmap::new(w, h).unwrap();
    let s = |v: f32| v * scale;

    let acc = accent(cfg.accent_index);
    let (times, warn) = logic.shown();
    let fb = fonts();
    let digit_font = &fb.square;

    let score_col_w = 54.0_f32;
    let main_w = base_w - score_col_w;

    // Base slate rows + right score column
    fill_round_rect(&mut pm, 0.0, 0.0, s(main_w), s(base_h), 0.0, [26, 29, 34, 242]);
    fill_round_rect(&mut pm, s(main_w), 0.0, s(score_col_w), s(base_h), 0.0, [40, 44, 52, 246]);
    // Horizontal divider between P1 and P2
    fill_round_rect(&mut pm, 0.0, s(row_h), s(base_w), s(1.0).max(1.0), 0.0, [56, 60, 68, 220]);

    let rows = [(0usize, 0.0_f32, &cfg.player1), (1usize, row_h + 1.0, &cfg.player2)];
    for (idx, ry, name) in rows {
        let is_selected = logic.survivor == idx;
        let is_active = is_selected && matches!(logic.state, OneVOneState::Running | OneVOneState::Paused | OneVOneState::Armed);
        if is_selected {
            let bar_col = match warn {
                3 if is_active => [68, 234, 112, 255],
                2 if is_active => [255, 92, 92, 255],
                1 if is_active => [255, 198, 72, 255],
                _ => [acc.c2[0], acc.c2[1], acc.c2[2], 255],
            };
            fill_round_rect(&mut pm, 0.0, s(ry), s(4.5), s(row_h), 0.0, bar_col);
        }
        draw_text(&mut pm, &fb.ui_bold, &name.to_uppercase(), s(16.0), s(ry + 14.5), s(196.0), s(16.0), [245, 246, 250, 255], TextAlign::Left, false);

        let t_str = OneVOneLogic::format_time_compact(times[idx], cfg.timer_show_ms, cfg.timer_sub60_compact);
        let t_col = if is_selected {
            pace_digit_color(is_active, warn, [68, 234, 112, 255], [244, 246, 252, 255])
        } else {
            [170, 176, 188, 230]
        };
        let tw = measure_text(digit_font, &t_str, s(25.0)).max(s(90.0));
        draw_text(&mut pm, digit_font, &t_str, s(main_w - 14.0) - tw, s(ry + 10.5), tw + s(4.0), s(25.0), t_col, TextAlign::Right, false);

        let sc_str = logic.score[idx].to_string();
        draw_text(&mut pm, &fb.ui_bold, &sc_str, s(main_w), s(ry + 12.0), s(score_col_w), s(21.0), [252, 252, 255, 255], TextAlign::Center, false);
    }

    if cfg.edit_mode {
        stroke_round_rect(&mut pm, 1.0, 1.0, s(base_w) - 2.0, s(base_h) - 2.0, 0.0, s(2.0), [245, 158, 11, 255]);
    }
    pm
}
