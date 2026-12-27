use tiny_skia::{
    Color, FillRule, GradientStop, LinearGradient, Paint, PathBuilder, Pixmap, Point, Rect,
    SpreadMode, Stroke, Transform,
};

use crate::config::{Config, StreakMode, ALL_KILLERS_ROSTER_LEN};
use crate::onevone::accent;
use crate::overlay::{
    draw_text, draw_text_outlined, fill_round_rect, fill_soft_scrim_pill, fonts, measure_text,
    stroke_round_rect, TextAlign,
};

use super::StreakPortrait;

pub const OT_STREAK_THEMES: &[(&str, &str)] = &[
    ("Steaxs Chevron", "Steaxs Chevron"),
    ("Classic", "Classic"),
    ("Badges", "Badges"),
    ("Editorial", "Editorial Minimal"),
    ("Nano Glass", "Nano Glass"),
    ("Split Monolith", "Split Monolith"),
    ("Simple Text", "Simple Text"),
];

fn chevron_path(x: f32, y: f32, w: f32, h: f32, tip: f32, slant_left: f32) -> Option<tiny_skia::Path> {
    let mut pb = PathBuilder::new();
    pb.move_to(x + slant_left, y);
    pb.line_to(x + w - tip, y);
    pb.line_to(x + w, y + h * 0.5);
    pb.line_to(x + w - tip, y + h);
    pb.line_to(x, y + h);
    pb.close();
    pb.finish()
}

fn fill_chevron(
    pm: &mut Pixmap,
    x: f32,
    y: f32,
    w: f32,
    h: f32,
    tip: f32,
    slant_left: f32,
    c_left: [u8; 4],
    c_right: [u8; 4],
    border: [u8; 4],
) {
    let Some(path) = chevron_path(x, y, w, h, tip, slant_left) else {
        return;
    };
    let mut paint = Paint::default();
    paint.anti_alias = true;
    if let Some(grad) = LinearGradient::new(
        Point::from_xy(x, y),
        Point::from_xy(x + w, y),
        vec![
            GradientStop::new(0.0, Color::from_rgba8(c_left[0], c_left[1], c_left[2], c_left[3])),
            GradientStop::new(1.0, Color::from_rgba8(c_right[0], c_right[1], c_right[2], c_right[3])),
        ],
        SpreadMode::Pad,
        Transform::identity(),
    ) {
        paint.shader = grad;
    } else {
        paint.set_color(Color::from_rgba8(c_left[0], c_left[1], c_left[2], c_left[3]));
    }
    pm.fill_path(&path, &paint, FillRule::Winding, Transform::identity(), None);

    let mut sp = Paint::default();
    sp.anti_alias = true;
    sp.set_color(Color::from_rgba8(border[0], border[1], border[2], border[3]));
    pm.stroke_path(
        &path,
        &sp,
        &Stroke { width: 1.35, ..Default::default() },
        Transform::identity(),
        None,
    );
}

fn draw_flame_icon(pm: &mut Pixmap, cx: f32, cy: f32, r: f32, col: [u8; 4]) {
    let mut pb = PathBuilder::new();
    pb.move_to(cx, cy - r);
    pb.cubic_to(cx + r * 0.72, cy - r * 0.25, cx + r * 0.78, cy + r * 0.55, cx, cy + r);
    pb.cubic_to(cx - r * 0.78, cy + r * 0.55, cx - r * 0.72, cy - r * 0.25, cx, cy - r);
    pb.close();
    if let Some(path) = pb.finish() {
        let mut p = Paint::default();
        p.anti_alias = true;
        p.set_color(Color::from_rgba8(col[0], col[1], col[2], col[3]));
        pm.fill_path(&path, &p, FillRule::Winding, Transform::identity(), None);
    }
}

fn draw_trophy_icon(pm: &mut Pixmap, cx: f32, cy: f32, r: f32, col: [u8; 4]) {
    let mut p = Paint::default();
    p.anti_alias = true;
    p.set_color(Color::from_rgba8(col[0], col[1], col[2], col[3]));
    // Cup
    if let Some(cup) = Rect::from_xywh(cx - r * 0.68, cy - r * 0.85, r * 1.36, r * 0.95) {
        pm.fill_path(&PathBuilder::from_rect(cup), &p, FillRule::Winding, Transform::identity(), None);
    }
    // Stem + base
    if let Some(stem) = Rect::from_xywh(cx - r * 0.2, cy + r * 0.1, r * 0.4, r * 0.52) {
        pm.fill_path(&PathBuilder::from_rect(stem), &p, FillRule::Winding, Transform::identity(), None);
    }
    if let Some(base) = Rect::from_xywh(cx - r * 0.58, cy + r * 0.6, r * 1.16, r * 0.3) {
        pm.fill_path(&PathBuilder::from_rect(base), &p, FillRule::Winding, Transform::identity(), None);
    }
}

fn draw_star_badge_icon(pm: &mut Pixmap, cx: f32, cy: f32, r: f32, col: [u8; 4]) {
    let mut pb = PathBuilder::new();
    for i in 0..10 {
        let a = -std::f32::consts::FRAC_PI_2 + i as f32 * std::f32::consts::PI / 5.0;
        let rad = if i % 2 == 0 { r } else { r * 0.46 };
        let px = cx + rad * a.cos();
        let py = cy + rad * a.sin();
        if i == 0 {
            pb.move_to(px, py);
        } else {
            pb.line_to(px, py);
        }
    }
    pb.close();
    if let Some(path) = pb.finish() {
        let mut p = Paint::default();
        p.anti_alias = true;
        p.set_color(Color::from_rgba8(col[0], col[1], col[2], col[3]));
        pm.fill_path(&path, &p, FillRule::Winding, Transform::identity(), None);
    }
}

fn streak_headline(cfg: &Config) -> (String, String) {
    let char_disp = crate::i18n::format_character_name(&cfg.streak_character, cfg.ui_lang);
    let clean_char = char_disp
        .strip_prefix("Surv: ")
        .unwrap_or(char_disp)
        .to_string();
    match cfg.streak_mode {
        StreakMode::AllKillers => (
            if cfg.streak_title.trim().is_empty() {
                "ALL-KILLERS STREAK".into()
            } else {
                cfg.streak_title.to_uppercase()
            },
            clean_char,
        ),
        StreakMode::Copycat => (
            if cfg.streak_title.trim().is_empty() {
                "COPYCAT STREAK".into()
            } else {
                cfg.streak_title.to_uppercase()
            },
            clean_char,
        ),
        StreakMode::Standard => (
            if cfg.streak_title.trim().is_empty() {
                "4K STREAK".into()
            } else {
                cfg.streak_title.to_uppercase()
            },
            clean_char,
        ),
    }
}

fn streak_stat_strings(cfg: &Config) -> (String, String, String, &'static str, &'static str) {
    match cfg.streak_mode {
        StreakMode::AllKillers => {
            let done = cfg.all_killers_completed.len();
            let cur = format!("{done}/{ALL_KILLERS_ROSTER_LEN}");
            let pb = format!("{}/{ALL_KILLERS_ROSTER_LEN}", cfg.all_killers_best);
            let third = cfg.all_killers_runs.max(1).to_string();
            (cur, pb, third, "PB", "RUNS")
        }
        StreakMode::Standard | StreakMode::Copycat => (
            cfg.streak_current.to_string(),
            cfg.streak_best.to_string(),
            cfg.streak_world_record.to_string(),
            "PB",
            "WR",
        ),
    }
}

#[allow(clippy::too_many_arguments)]
pub fn render_overlay_tools_streak(
    cfg: &Config,
    portrait: Option<&StreakPortrait>,
    mut scale: f32,
    (gx, gy, sw, sh): (i32, i32, i32, i32),
    (vx, vy, vw, vh): (i32, i32, i32, i32),
    (fit_w, fit_h): (i32, i32),
    custom_xy: bool,
) -> (Pixmap, i32, i32) {
    let theme = cfg.ot_streak_theme.clamp(0, 6);
    let (base_w, base_h) = match theme {
        0 => (if portrait.is_some() { 430.0 } else { 300.0 }, 168.0), // Steaxs Chevron
        1 => (if portrait.is_some() { 442.0 } else { 310.0 }, 168.0), // Classic
        2 => (if portrait.is_some() { 386.0 } else { 276.0 }, 128.0), // Badges
        3 => (318.0, 128.0),                                         // Editorial Minimal
        4 => (if portrait.is_some() { 422.0 } else { 314.0 }, 114.0), // Nano Glass
        5 => (348.0, 132.0),                                         // Split Monolith
        _ => (356.0, 56.0),                                          // Simple Text
    };
    scale = scale.min(fit_w as f32 / base_w).min(fit_h as f32 / base_h);
    let w = ((base_w * scale).ceil() as u32).max(16).min(fit_w as u32);
    let h = ((base_h * scale).ceil() as u32).max(16).min(fit_h as u32);
    let mut pm = Pixmap::new(w, h).unwrap();
    let s = |v: f32| v * scale;
    let fb = fonts();
    let acc = accent(cfg.accent_index);
    let digit_font = &fb.square;
    let out_col = [8, 8, 12, 235];
    let (eyebrow, char_name) = streak_headline(cfg);
    let (cur_str, pb_str, third_str, pb_lbl, third_lbl) = streak_stat_strings(cfg);

    match theme {
        // 0: Steaxs Chevron (portrait + eyebrow + uppercase title + divider + 3 numeric/chevron rows)
        0 => {
            fill_soft_scrim_pill(&mut pm, s(2.0), s(2.0), s(base_w - 4.0), s(base_h - 4.0), s(16.0), 178);
            let rx = if let Some(p) = portrait {
                if let Some(region) = Rect::from_xywh(s(8.0), s(8.0), s(122.0), s(base_h - 14.0)) {
                    p.draw(&mut pm, region, s(4.0));
                }
                138.0_f32
            } else {
                16.0_f32
            };
            let rw = base_w - rx - 14.0;
            draw_text_outlined(&mut pm, &fb.ui_bold, &eyebrow, s(rx), s(10.0), s(rw), s(12.5), [184, 192, 212, 245], out_col, TextAlign::Left);
            draw_text_outlined(&mut pm, &fb.ui_bold, &char_name.to_uppercase(), s(rx), s(25.0), s(rw), s(22.0), [255, 255, 255, 255], out_col, TextAlign::Left);
            fill_round_rect(&mut pm, s(rx), s(52.0), s(rw), s(1.5).max(1.0), 0.5, [255, 255, 255, 118]);

            let num_w = 88.0_f32;
            let chev_x = rx + num_w + 8.0;
            let chev_w = (rw - num_w - 8.0).max(96.0);
            let rows = [
                (
                    62.0_f32,
                    cur_str.as_str(),
                    "STRK",
                    [255, 192, 68, 255],
                    [218, 128, 24, 242],
                    [78, 42, 12, 215],
                    [255, 178, 62, 245],
                    0u8,
                ),
                (
                    96.0_f32,
                    pb_str.as_str(),
                    pb_lbl,
                    [255, 255, 255, 255],
                    [28, 178, 224, 242],
                    [16, 98, 152, 215],
                    [82, 218, 255, 245],
                    1u8,
                ),
                (
                    130.0_f32,
                    third_str.as_str(),
                    third_lbl,
                    [255, 255, 255, 255],
                    [218, 64, 186, 242],
                    [114, 34, 122, 215],
                    [246, 118, 226, 245],
                    2u8,
                ),
            ];
            for (ry, val, tag, val_col, cl, cr, brd, icon_kind) in rows {
                let fsz = if val.len() > 3 { 19.5 } else { 24.0 };
                draw_text_outlined(&mut pm, digit_font, val, s(rx), s(ry + (26.0 - fsz) * 0.4), s(num_w), s(fsz), val_col, out_col, TextAlign::Right);
                fill_chevron(&mut pm, s(chev_x), s(ry), s(chev_w), s(27.0), s(11.0), 0.0, cl, cr, brd);
                let icx = s(chev_x + 17.0);
                let icy = s(ry + 13.5);
                match icon_kind {
                    0 => draw_flame_icon(&mut pm, icx, icy, s(6.5), [255, 228, 148, 255]),
                    1 => draw_trophy_icon(&mut pm, icx, icy, s(6.2), [224, 250, 255, 255]),
                    _ => draw_star_badge_icon(&mut pm, icx, icy, s(6.5), [255, 224, 250, 255]),
                }
                draw_text(&mut pm, &fb.ui_bold, tag, s(chev_x + 30.0), s(ry + 6.5), s(chev_w - 42.0), s(14.5), [255, 255, 255, 250], TextAlign::Left, true);
            }
        }

        // 1: Classic (portrait + bold killer title + angled dark value tab + vibrant bordered ribbon chevrons)
        1 => {
            fill_soft_scrim_pill(&mut pm, s(2.0), s(2.0), s(base_w - 4.0), s(base_h - 4.0), s(14.0), 170);
            let rx = if let Some(p) = portrait {
                if let Some(region) = Rect::from_xywh(s(8.0), s(6.0), s(126.0), s(base_h - 10.0)) {
                    p.draw(&mut pm, region, s(4.0));
                }
                142.0_f32
            } else {
                16.0_f32
            };
            let rw = base_w - rx - 14.0;
            draw_text_outlined(&mut pm, &fb.ui_bold, &eyebrow, s(rx), s(10.0), s(rw), s(12.0), [204, 210, 224, 245], out_col, TextAlign::Left);
            draw_text_outlined(&mut pm, &fb.ui_bold, &char_name.to_uppercase(), s(rx), s(24.0), s(rw), s(25.0), [255, 255, 255, 255], out_col, TextAlign::Left);

            let num_w = 78.0_f32;
            let chev_x = rx + num_w - 4.0;
            let chev_w = (rw - num_w + 4.0).max(118.0);
            let rows = [
                (60.0_f32, cur_str.as_str(), "STREAK", [198, 28, 108, 245], [76, 12, 46, 225], [244, 72, 154, 255], 0u8),
                (94.0_f32, pb_str.as_str(), if cfg.streak_mode == StreakMode::AllKillers { "BEST" } else { "P. BEST" }, [108, 42, 198, 245], [38, 18, 92, 225], [164, 98, 255, 255], 1u8),
                (128.0_f32, third_str.as_str(), third_lbl, [18, 148, 188, 245], [10, 56, 78, 225], [68, 216, 255, 255], 2u8),
            ];
            for (ry, val, tag, cl, cr, brd, icon_kind) in rows {
                fill_round_rect(&mut pm, s(rx), s(ry), s(num_w + 6.0), s(28.0), s(5.0), [20, 22, 28, 238]);
                let fsz = if val.len() > 3 { 16.5 } else { 21.0 };
                draw_text(&mut pm, digit_font, val, s(rx + 2.0), s(ry + (28.0 - fsz) * 0.42), s(num_w - 6.0), s(fsz), [255, 255, 255, 255], TextAlign::Center, true);
                fill_chevron(&mut pm, s(chev_x), s(ry), s(chev_w), s(28.0), s(11.0), s(10.0), cl, cr, brd);
                let icx = s(chev_x + 22.0);
                let icy = s(ry + 14.0);
                match icon_kind {
                    0 => draw_flame_icon(&mut pm, icx, icy, s(6.2), [255, 210, 232, 255]),
                    1 => draw_trophy_icon(&mut pm, icx, icy, s(6.0), [232, 214, 255, 255]),
                    _ => draw_star_badge_icon(&mut pm, icx, icy, s(6.2), [198, 246, 255, 255]),
                }
                draw_text(&mut pm, &fb.ui_bold, tag, s(chev_x + 36.0), s(ry + 6.5), s(chev_w - 48.0), s(14.5), [255, 255, 255, 252], TextAlign::Left, true);
            }
        }

        // 2: Badges (portrait + eyebrow + bold title + inline big streak number + violet PB pill)
        2 => {
            fill_soft_scrim_pill(&mut pm, s(2.0), s(2.0), s(base_w - 4.0), s(base_h - 4.0), s(14.0), 178);
            let rx = if let Some(p) = portrait {
                if let Some(region) = Rect::from_xywh(s(10.0), s(10.0), s(96.0), s(base_h - 20.0)) {
                    p.draw(&mut pm, region, s(4.0));
                }
                118.0_f32
            } else {
                18.0_f32
            };
            let rw = base_w - rx - 14.0;
            draw_text_outlined(&mut pm, &fb.ui_bold, &eyebrow, s(rx), s(16.0), s(rw), s(12.5), [182, 186, 206, 245], out_col, TextAlign::Left);

            // Character name + bold inline streak counter right beside it
            let cur_px = 27.0_f32;
            let cur_w = measure_text(&fb.ui_bold, &cur_str, cur_px);
            let name_max_w = (rw - cur_w - 10.0).max(80.0);
            let name_w = measure_text(&fb.ui_bold, &char_name, 26.0).min(name_max_w);
            draw_text_outlined(&mut pm, &fb.ui_bold, &char_name, s(rx), s(34.0), s(name_max_w), s(26.0), [255, 255, 255, 255], out_col, TextAlign::Left);
            draw_text_outlined(&mut pm, &fb.ui_bold, &cur_str, s(rx + name_w + 10.0), s(34.0), s(cur_w + 12.0), s(cur_px), [226, 224, 248, 255], [acc.c1[0], acc.c1[1], acc.c1[2], 140], TextAlign::Left);

            // Violet PB pill + numeric value (+ optional WR / % pill)
            let pill_y = 74.0_f32;
            fill_round_rect(&mut pm, s(rx), s(pill_y), s(44.0), s(32.0), s(7.0), [124, 77, 219, 255]);
            draw_text(&mut pm, &fb.ui_bold, pb_lbl, s(rx), s(pill_y + 8.5), s(44.0), s(14.5), [255, 255, 255, 255], TextAlign::Center, false);
            draw_text_outlined(&mut pm, &fb.ui_bold, &pb_str, s(rx + 54.0), s(pill_y + 6.0), s(64.0), s(21.0), [252, 252, 255, 255], out_col, TextAlign::Left);

            let show_third = cfg.streak_mode == StreakMode::AllKillers || cfg.streak_world_record > 0;
            if show_third {
                let x2 = rx + 122.0;
                fill_round_rect(&mut pm, s(x2), s(pill_y + 2.0), s(44.0), s(28.0), s(7.0), [36, 44, 62, 232]);
                stroke_round_rect(&mut pm, s(x2), s(pill_y + 2.0), s(44.0), s(28.0), s(7.0), 1.0, [acc.c2[0], acc.c2[1], acc.c2[2], 170]);
                draw_text(&mut pm, &fb.ui_bold, third_lbl, s(x2), s(pill_y + 9.0), s(44.0), s(12.0), [216, 224, 242, 255], TextAlign::Center, false);
                draw_text_outlined(&mut pm, &fb.ui_bold, &third_str, s(x2 + 52.0), s(pill_y + 7.5), s(58.0), s(18.5), [212, 220, 238, 255], out_col, TextAlign::Left);
            }
        }

        // 3: Editorial Minimal (clean typographic magazine layout: eyebrow + huge current + stacked PB/WR)
        3 => {
            fill_soft_scrim_pill(&mut pm, s(2.0), s(2.0), s(base_w - 4.0), s(base_h - 4.0), s(14.0), 162);
            draw_text_outlined(&mut pm, &fb.ui_bold, &eyebrow, s(18.0), s(14.0), s(base_w - 36.0), s(13.0), [182, 186, 198, 245], out_col, TextAlign::Left);
            let cur_sz = if cur_str.len() > 3 { 36.0 } else { 48.0 };
            draw_text_outlined(&mut pm, &fb.ui_bold, &cur_str, s(18.0), s(36.0), s(148.0), s(cur_sz), [255, 255, 255, 255], out_col, TextAlign::Left);
            draw_text_outlined(&mut pm, &fb.ui_bold, "C U R R E N T", s(20.0), s(95.0), s(140.0), s(11.5), [168, 174, 188, 240], out_col, TextAlign::Left);

            fill_round_rect(&mut pm, s(174.0), s(38.0), s(1.0), s(74.0), 0.5, [255, 255, 255, 58]);

            draw_text_outlined(&mut pm, &fb.ui_bold, &pb_str, s(190.0), s(38.0), s(72.0), s(26.0), [244, 246, 252, 255], out_col, TextAlign::Left);
            draw_text_outlined(&mut pm, &fb.ui_bold, pb_lbl, s(266.0), s(47.0), s(42.0), s(13.0), [168, 174, 188, 240], out_col, TextAlign::Left);

            draw_text_outlined(&mut pm, &fb.ui_bold, &third_str, s(190.0), s(78.0), s(72.0), s(26.0), [244, 246, 252, 255], out_col, TextAlign::Left);
            draw_text_outlined(&mut pm, &fb.ui_bold, third_lbl, s(266.0), s(87.0), s(46.0), s(13.0), [168, 174, 188, 240], out_col, TextAlign::Left);
        }

        // 4: Nano Glass (sleek dark frosted horizontal card with portrait + golden counter + light Personal Best pill)
        4 => {
            fill_round_rect(&mut pm, s(2.0), s(2.0), s(base_w - 4.0), s(base_h - 4.0), s(15.0), [24, 20, 38, 224]);
            stroke_round_rect(&mut pm, s(2.0), s(2.0), s(base_w - 4.0), s(base_h - 4.0), s(15.0), s(1.2), [255, 255, 255, 42]);

            let rx = if let Some(p) = portrait {
                if let Some(region) = Rect::from_xywh(s(12.0), s(10.0), s(86.0), s(base_h - 18.0)) {
                    p.draw(&mut pm, region, s(4.0));
                }
                110.0_f32
            } else {
                18.0_f32
            };
            let rw = base_w - rx - 16.0;
            draw_text(&mut pm, &fb.ui_bold, &eyebrow, s(rx), s(15.0), s(rw), s(11.5), [168, 170, 190, 245], TextAlign::Left, false);

            let num_w = measure_text(&fb.ui_bold, &cur_str, 24.0);
            let title_max = (rw - num_w - 10.0).max(90.0);
            let title_w = measure_text(&fb.ui_bold, &char_name, 22.0).min(title_max);
            draw_text(&mut pm, &fb.ui_bold, &char_name, s(rx), s(31.0), s(title_max), s(22.0), [255, 255, 255, 255], TextAlign::Left, true);
            draw_text(&mut pm, &fb.ui_bold, &cur_str, s(rx + title_w + 10.0), s(30.0), s(num_w + 8.0), s(24.0), [248, 196, 56, 255], TextAlign::Left, true);

            let pb_pill_w = 96.0_f32;
            fill_round_rect(&mut pm, s(rx), s(68.0), s(pb_pill_w), s(28.0), s(14.0), [182, 188, 198, 236]);
            draw_text(&mut pm, &fb.ui_bold, cfg.ui_lang.t("Рекорд", "Personal Best"), s(rx + 6.0), s(75.5), s(pb_pill_w - 12.0), s(12.0), [22, 22, 30, 255], TextAlign::Center, false);
            draw_text(&mut pm, &fb.ui_bold, &pb_str, s(rx + pb_pill_w + 10.0), s(72.0), s(64.0), s(19.0), [252, 252, 255, 255], TextAlign::Left, true);

            if cfg.streak_mode == StreakMode::AllKillers {
                let pct = format!("{}% · {} {}", cfg.all_killers_percent(), cfg.all_killers_runs, cfg.ui_lang.t("поп.", "runs"));
                draw_text(&mut pm, &fb.ui_regular, &pct, s(rx + pb_pill_w + 76.0), s(75.5), s(rw - pb_pill_w - 76.0), s(12.0), [168, 222, 200, 240], TextAlign::Right, false);
            } else if cfg.streak_world_record > 0 {
                let wr_txt = format!("WR {}", cfg.streak_world_record);
                draw_text(&mut pm, &fb.ui_bold, &wr_txt, s(rx + pb_pill_w + 76.0), s(75.5), s(rw - pb_pill_w - 76.0), s(12.5), [168, 206, 255, 245], TextAlign::Right, false);
            }
        }

        // 5: Split Monolith (vertical rainbow/gradient bar + uppercase heading + CURRENT X/45 + % badge + BEST & RUNS/WR split)
        5 => {
            fill_soft_scrim_pill(&mut pm, s(2.0), s(2.0), s(base_w - 4.0), s(base_h - 4.0), s(12.0), 168);

            // Vertical 3-stop gradient bar on far left
            if let Some(bar) = crate::overlay::rounded_rect_path(s(10.0), s(10.0), s(4.5), s(base_h - 20.0), s(2.2)) {
                let mut p = Paint::default();
                p.anti_alias = true;
                if let Some(grad) = LinearGradient::new(
                    Point::from_xy(s(10.0), s(10.0)),
                    Point::from_xy(s(10.0), s(base_h - 10.0)),
                    vec![
                        GradientStop::new(0.0, Color::from_rgba8(64, 198, 238, 255)),
                        GradientStop::new(0.5, Color::from_rgba8(248, 198, 52, 255)),
                        GradientStop::new(1.0, Color::from_rgba8(162, 114, 248, 255)),
                    ],
                    SpreadMode::Pad,
                    Transform::identity(),
                ) {
                    p.shader = grad;
                }
                pm.fill_path(&bar, &p, FillRule::Winding, Transform::identity(), None);
            }

            let rx = 24.0_f32;
            let rw = base_w - rx - 14.0;
            let mono_title = if cfg.streak_mode == StreakMode::AllKillers {
                eyebrow.clone()
            } else {
                format!("{} · {}", char_name.to_uppercase(), eyebrow)
            };
            draw_text_outlined(&mut pm, &fb.ui_bold, &mono_title, s(rx), s(10.0), s(rw), s(16.0), [255, 255, 255, 255], out_col, TextAlign::Left);
            draw_text_outlined(&mut pm, &fb.ui_bold, "CURRENT", s(rx), s(32.0), s(120.0), s(10.0), [182, 188, 200, 245], out_col, TextAlign::Left);

            if cfg.streak_mode == StreakMode::AllKillers {
                let done_s = cfg.all_killers_completed.len().to_string();
                let dw = measure_text(&fb.ui_bold, &done_s, 36.0);
                draw_text_outlined(&mut pm, &fb.ui_bold, &done_s, s(rx), s(43.0), s(dw + 6.0), s(36.0), [255, 255, 255, 255], out_col, TextAlign::Left);
                draw_text_outlined(&mut pm, &fb.ui_bold, &format!("/{ALL_KILLERS_ROSTER_LEN}"), s(rx + dw + 2.0), s(56.0), s(64.0), s(20.0), [184, 190, 202, 240], out_col, TextAlign::Left);
            } else {
                draw_text_outlined(&mut pm, &fb.ui_bold, &cur_str, s(rx), s(43.0), s(160.0), s(36.0), [255, 255, 255, 255], out_col, TextAlign::Left);
            }

            // Right-aligned % badge: All-Killers completion %, else session win rate (when played), else progress toward WR
            let pct_opt: Option<u32> = if cfg.streak_mode == StreakMode::AllKillers {
                Some(u32::from(cfg.all_killers_percent()))
            } else if cfg.session_wins + cfg.session_losses > 0 {
                Some(u32::from(cfg.session_win_rate()))
            } else if cfg.streak_world_record > 0 {
                Some(
                    ((cfg.streak_current.max(0) as f32 / cfg.streak_world_record as f32) * 100.0)
                        .round()
                        .clamp(0.0, 999.0) as u32,
                )
            } else {
                None
            };
            if let Some(pct_val) = pct_opt {
                let pct_txt = format!("{pct_val}%");
                let badge_w = 50.0_f32;
                let badge_x = base_w - badge_w - 14.0;
                fill_round_rect(&mut pm, s(badge_x), s(52.0), s(badge_w), s(24.0), s(4.0), [24, 34, 48, 232]);
                stroke_round_rect(&mut pm, s(badge_x), s(52.0), s(badge_w), s(24.0), s(4.0), 1.0, [56, 189, 248, 220]);
                draw_text(&mut pm, &fb.ui_bold, &pct_txt, s(badge_x), s(57.5), s(badge_w), s(13.5), [98, 214, 252, 255], TextAlign::Center, false);
            }

            // Bottom split stats: | BEST  and  | RUNS (or WR)
            let by = 92.0_f32;
            fill_round_rect(&mut pm, s(rx), s(by + 2.0), s(3.0), s(26.0), s(1.5), [248, 192, 36, 255]);
            draw_text_outlined(&mut pm, &fb.ui_bold, "BEST", s(rx + 9.0), s(by), s(120.0), s(9.5), [182, 188, 200, 240], out_col, TextAlign::Left);
            draw_text_outlined(&mut pm, &fb.ui_bold, &pb_str, s(rx + 9.0), s(by + 11.0), s(120.0), s(18.5), [252, 252, 255, 255], out_col, TextAlign::Left);

            let col2_x = rx + 156.0;
            fill_round_rect(&mut pm, s(col2_x), s(by + 2.0), s(3.0), s(26.0), s(1.5), [156, 114, 248, 255]);
            draw_text_outlined(&mut pm, &fb.ui_bold, third_lbl, s(col2_x + 9.0), s(by), s(120.0), s(9.5), [182, 188, 200, 240], out_col, TextAlign::Left);
            draw_text_outlined(&mut pm, &fb.ui_bold, &third_str, s(col2_x + 9.0), s(by + 11.0), s(120.0), s(18.5), [252, 252, 255, 255], out_col, TextAlign::Left);
        }

        // 6: Simple Text (minimalist 2-line typographic overlay, zero card clutter)
        _ => {
            fill_soft_scrim_pill(&mut pm, s(2.0), s(2.0), s(base_w - 4.0), s(base_h - 4.0), s(12.0), 152);
            let line1 = if cfg.streak_mode == StreakMode::AllKillers {
                format!("{eyebrow} · {}%", cfg.all_killers_percent())
            } else {
                format!("{} · {eyebrow}", char_name.to_uppercase())
            };
            let line2 = format!("STRK {cur_str}  ·  {pb_lbl} {pb_str}  ·  {third_lbl} {third_str}");
            draw_text_outlined(&mut pm, &fb.ui_bold, &line1, s(14.0), s(8.0), s(base_w - 28.0), s(12.5), [acc.c2[0], acc.c2[1], acc.c2[2], 255], out_col, TextAlign::Left);
            draw_text_outlined(&mut pm, &fb.ui_bold, &line2, s(14.0), s(26.0), s(base_w - 28.0), s(18.5), [255, 255, 255, 255], out_col, TextAlign::Left);
        }
    }

    if cfg.edit_mode {
        stroke_round_rect(&mut pm, s(1.0), s(1.0), s(base_w - 2.0), s(base_h - 2.0), s(10.0), s(2.0), [245, 158, 11, 255]);
    }

    let ox = if cfg.streak_anchor_right {
        gx + (sw - w as i32 - cfg.streak_right_margin).max(0)
    } else if custom_xy && cfg.streak.x != -1 {
        cfg.streak.x.clamp(vx, (vx + vw - w as i32).max(vx))
    } else {
        gx + (sw - w as i32 - 16).max(0)
    };
    let oy = if !cfg.streak_anchor_right && custom_xy && cfg.streak.y != -1 {
        cfg.streak.y.clamp(vy, (vy + vh - h as i32).max(vy))
    } else if cfg.streak_anchor_right && custom_xy && cfg.streak.y != -1 {
        cfg.streak.y.clamp(gy, (gy + sh - h as i32).max(gy))
    } else {
        gy + (sh - h as i32).clamp(0, 16)
    };
    (pm, ox, oy)
}
