use std::path::Path;

use tiny_skia::{
    Color, FillRule, LineJoin, Paint, PathBuilder, Pixmap, Stroke, Transform,
};

use crate::config::Config;
use crate::onevone::accent;
use crate::overlay::{
    draw_text, draw_text_outlined, fill_round_rect, fill_soft_scrim_pill, fonts, measure_text,
    stroke_round_rect, TextAlign,
};

use super::{
    cached_character_portrait, circle_path, clean_character_display, draw_neon_text,
    draw_portrait_with_shadow, fill_linear_round_rect,
};

pub const OT_WINLOSS_STYLES: &[(&str, &str)] = &[
    ("Neon Pill", "Neon Pill"),
    ("Glass Split", "Glass Split"),
    ("Esports Bar", "Esports Bar"),
    ("Minimal Counter", "Minimal Counter"),
];

pub const OT_SCOREBOARD_STYLES: &[(&str, &str)] = &[
    ("Default Blue", "Default Blue"),
    ("White Name Plates", "White Name Plates"),
    ("Long Names", "Long Names"),
];

pub const OT_SCRIM_THEMES: &[(&str, &str)] = &[
    ("Smoked Glass", "Smoked Glass"),
    ("Frosted Glass", "Frosted Glassmorphism"),
    ("Signal Rail", "Signal Rail"),
    ("Esports Broadcast", "Esports Broadcast"),
    ("Ghost Rail", "Ghost Rail"),
];

pub const OT_TOURNAMENT_THEMES: &[(&str, &str)] = &[
    ("Classic", "Classic"),
    ("Classic Enhanced", "Classic Enhanced"),
    ("Bracket", "Bracket"),
    ("Showcase", "Showcase"),
    ("Neon HUD", "Neon HUD"),
    ("Blood & Ice", "Blood & Ice"),
    ("Gold & Silver", "Gold & Silver"),
];

pub const OT_BROADCAST_THEMES: &[(&str, &str)] = &[
    ("Worlds Glass", "Worlds Glass"),
    ("Worlds Compact", "Worlds Glass Compact"),
    ("Apex Chevron", "Apex Chevron"),
    ("Rail", "Rail"),
    ("Carbon", "Carbon"),
    ("Minimal League", "Minimal League"),
    ("Minimal Player", "Minimal Player"),
];

pub const OT_COUNTDOWN_THEMES: &[(&str, &str)] = &[
    ("Horizon", "Horizon"),
    ("Countdown Strip", "Countdown Strip"),
    ("Countdown Clear", "Countdown Clear"),
];

pub const OT_LADDER_THEMES: &[(&str, &str)] = &[
    ("Clean Minimalist", "Clean Minimalist"),
    ("Charcoal Steel", "Charcoal Steel"),
    ("Soft Glass", "Soft Glass"),
    ("Broadcast Strip", "Broadcast Strip"),
    ("Ladder Inline", "Ladder Inline"),
    ("Ladder Slate", "Ladder Slate"),
];

fn draw_team_emblem(pm: &mut Pixmap, kind: i32, cx: f32, cy: f32, r: f32, rgb: [u8; 3]) {
    let mut fill = Paint::default();
    fill.anti_alias = true;
    fill.set_color(Color::from_rgba8(rgb[0], rgb[1], rgb[2], 235));
    let mut stroke = Paint::default();
    stroke.anti_alias = true;
    stroke.set_color(Color::from_rgba8(255, 255, 255, 215));
    let st = Stroke {
        width: (r * 0.18).max(1.2),
        line_join: LineJoin::Round,
        ..Default::default()
    };

    match kind.clamp(0, 3) {
        1 => {
            // Shield
            let mut pb = PathBuilder::new();
            pb.move_to(cx, cy - r);
            pb.line_to(cx + r * 0.84, cy - r * 0.56);
            pb.line_to(cx + r * 0.72, cy + r * 0.34);
            pb.line_to(cx, cy + r);
            pb.line_to(cx - r * 0.72, cy + r * 0.34);
            pb.line_to(cx - r * 0.84, cy - r * 0.56);
            pb.close();
            if let Some(p) = pb.finish() {
                pm.fill_path(&p, &fill, FillRule::Winding, Transform::identity(), None);
                pm.stroke_path(&p, &stroke, &st, Transform::identity(), None);
            }
        }
        2 => {
            // Diamond
            let mut pb = PathBuilder::new();
            pb.move_to(cx, cy - r);
            pb.line_to(cx + r * 0.86, cy);
            pb.line_to(cx, cy + r);
            pb.line_to(cx - r * 0.86, cy);
            pb.close();
            if let Some(p) = pb.finish() {
                pm.fill_path(&p, &fill, FillRule::Winding, Transform::identity(), None);
                pm.stroke_path(&p, &stroke, &st, Transform::identity(), None);
            }
        }
        3 => {
            // Crown
            let mut pb = PathBuilder::new();
            pb.move_to(cx - r * 0.84, cy + r * 0.62);
            pb.line_to(cx - r * 0.92, cy - r * 0.42);
            pb.line_to(cx - r * 0.34, cy + r * 0.04);
            pb.line_to(cx, cy - r * 0.76);
            pb.line_to(cx + r * 0.34, cy + r * 0.04);
            pb.line_to(cx + r * 0.92, cy - r * 0.42);
            pb.line_to(cx + r * 0.84, cy + r * 0.62);
            pb.close();
            if let Some(p) = pb.finish() {
                pm.fill_path(&p, &fill, FillRule::Winding, Transform::identity(), None);
                pm.stroke_path(&p, &stroke, &st, Transform::identity(), None);
            }
        }
        _ => {
            // Ring
            if let Some(outer) = circle_path(cx, cy, r) {
                pm.fill_path(&outer, &fill, FillRule::Winding, Transform::identity(), None);
                pm.stroke_path(&outer, &stroke, &st, Transform::identity(), None);
            }
            if let Some(core) = circle_path(cx, cy, r * 0.42) {
                let mut dark = Paint::default();
                dark.anti_alias = true;
                dark.set_color(Color::from_rgba8(14, 14, 22, 235));
                pm.fill_path(&core, &dark, FillRule::Winding, Transform::identity(), None);
            }
        }
    }
}

fn draw_series_pips(
    pm: &mut Pixmap,
    cx: f32,
    y: f32,
    wins_needed: i32,
    score: i32,
    rgb: [u8; 3],
    scale: f32,
) {
    let count = wins_needed.clamp(1, 5) as usize;
    let pip_w = 14.0 * scale;
    let pip_h = 4.2 * scale;
    let gap = 4.0 * scale;
    let total_w = count as f32 * pip_w + (count.saturating_sub(1)) as f32 * gap;
    let x0 = cx - total_w * 0.5;
    for i in 0..count {
        let lit = (i as i32) < score;
        let col = if lit {
            [rgb[0], rgb[1], rgb[2], 255]
        } else {
            [56, 58, 72, 180]
        };
        fill_round_rect(
            pm,
            x0 + i as f32 * (pip_w + gap),
            y,
            pip_w,
            pip_h,
            2.0 * scale,
            col,
        );
    }
}

// ═══════════════════════════════════════════════════════════════════════════
// 1. WIN / LOSS COUNTER (4 styles)
// ═══════════════════════════════════════════════════════════════════════════

pub fn render_win_loss_overlay(cfg: &Config) -> Pixmap {
    let wl = &cfg.ot_suite.win_loss;
    let scale = (wl.pos.scale.clamp(50, 200) as f32 / 100.0).clamp(0.5, 2.0);
    let fb = fonts();
    let num_font = fb.digits(cfg.use_square_font);
    let wr = wl.winrate_pct();
    let title = if wl.title.trim().is_empty() {
        "SESSION".to_owned()
    } else {
        wl.title.trim().to_uppercase()
    };

    match wl.style.clamp(0, 3) {
        // Style 1: Glass Split
        1 => {
            let w = (296.0 * scale).ceil() as u32;
            let h = (84.0 * scale).ceil() as u32;
            let mut pm = Pixmap::new(w, h).unwrap();
            let (fw, fh) = (w as f32, h as f32);
            fill_linear_round_rect(&mut pm, 2.0, 2.0, fw - 4.0, fh - 4.0, 12.0 * scale, [22, 22, 32, 232], [11, 11, 18, 242], true);
            stroke_round_rect(&mut pm, 2.0, 2.0, fw - 4.0, fh - 4.0, 12.0 * scale, 1.2 * scale, [84, 88, 112, 180]);
            // Top glossy sheen
            fill_round_rect(&mut pm, 6.0 * scale, 3.5 * scale, fw - 12.0 * scale, 14.0 * scale, 7.0 * scale, [255, 255, 255, 16]);
            // Left Win wing / Right Loss wing
            let half = (fw - 18.0 * scale) * 0.5;
            fill_round_rect(&mut pm, 7.0 * scale, 22.0 * scale, half - 4.0 * scale, 42.0 * scale, 8.0 * scale, [16, 42, 28, 195]);
            fill_round_rect(&mut pm, 11.0 * scale + half, 22.0 * scale, half - 4.0 * scale, 42.0 * scale, 8.0 * scale, [46, 16, 22, 195]);

            draw_text(&mut pm, &fb.ui_bold, &title, 12.0 * scale, 6.5 * scale, fw * 0.55, 10.2 * scale, [186, 190, 208, 235], TextAlign::Left, false);
            if wl.show_winrate {
                draw_text(&mut pm, &fb.ui_bold, &format!("{wr}% WR"), fw * 0.5, 6.5 * scale, fw * 0.5 - 12.0 * scale, 10.2 * scale, [192, 148, 255, 245], TextAlign::Right, false);
            }
            draw_neon_text(&mut pm, num_font, &format!("{}W", wl.wins), 8.0 * scale, 29.0 * scale, half - 6.0 * scale, 24.0 * scale, [232, 255, 242, 255], [52, 211, 122], TextAlign::Center, scale);
            draw_neon_text(&mut pm, num_font, &format!("{}L", wl.losses), 11.0 * scale + half, 29.0 * scale, half - 6.0 * scale, 24.0 * scale, [255, 236, 238, 255], [244, 72, 92], TextAlign::Center, scale);

            // Bottom winrate bar
            let bar_x = 10.0 * scale;
            let bar_w = fw - 20.0 * scale;
            let bar_y = fh - 11.0 * scale;
            fill_round_rect(&mut pm, bar_x, bar_y, bar_w, 4.5 * scale, 2.2 * scale, [216, 56, 76, 200]);
            let win_w = bar_w * (wr as f32 / 100.0);
            if win_w > 2.0 {
                fill_round_rect(&mut pm, bar_x, bar_y, win_w, 4.5 * scale, 2.2 * scale, [58, 218, 128, 245]);
            }
            pm
        }
        // Style 2: Esports Bar
        2 => {
            let w = (318.0 * scale).ceil() as u32;
            let h = (54.0 * scale).ceil() as u32;
            let mut pm = Pixmap::new(w, h).unwrap();
            let (fw, fh) = (w as f32, h as f32);
            let acc = accent(cfg.accent_index);
            fill_linear_round_rect(&mut pm, 2.0, 2.0, fw - 4.0, fh - 4.0, 7.0 * scale, [18, 16, 26, 244], [10, 10, 16, 250], false);
            stroke_round_rect(&mut pm, 2.0, 2.0, fw - 4.0, fh - 4.0, 7.0 * scale, 1.2 * scale, [acc.c1[0], acc.c1[1], acc.c1[2], 190]);
            fill_round_rect(&mut pm, 2.0, 2.0, 5.5 * scale, fh - 4.0, 3.0 * scale, [acc.c1[0], acc.c1[1], acc.c1[2], 255]);

            draw_text(&mut pm, &fb.ui_bold, &title, 15.0 * scale, 9.0 * scale, 110.0 * scale, 10.2 * scale, [176, 180, 198, 235], TextAlign::Left, false);
            if wl.show_winrate {
                draw_text(&mut pm, &fb.ui_bold, &format!("{wr}% WINRATE"), 15.0 * scale, 26.0 * scale, 115.0 * scale, 11.2 * scale, [acc.c2[0], acc.c2[1], acc.c2[2], 245], TextAlign::Left, false);
            }
            draw_neon_text(&mut pm, num_font, &format!("{}W", wl.wins), 130.0 * scale, 12.0 * scale, 78.0 * scale, 26.0 * scale, [236, 255, 244, 255], [52, 211, 122], TextAlign::Right, scale);
            draw_text(&mut pm, &fb.ui_bold, "-", 210.0 * scale, 14.5 * scale, 18.0 * scale, 20.0 * scale, [142, 146, 164, 220], TextAlign::Center, false);
            draw_neon_text(&mut pm, num_font, &format!("{}L", wl.losses), 230.0 * scale, 12.0 * scale, 74.0 * scale, 26.0 * scale, [255, 236, 240, 255], [244, 72, 92], TextAlign::Left, scale);
            pm
        }
        // Style 3: Minimal Counter (frameless crisp typography)
        3 => {
            let w = (264.0 * scale).ceil() as u32;
            let h = (56.0 * scale).ceil() as u32;
            let mut pm = Pixmap::new(w, h).unwrap();
            let (fw, fh) = (w as f32, h as f32);
            fill_soft_scrim_pill(&mut pm, 4.0, 4.0, fw - 8.0, fh - 8.0, 14.0 * scale, 120);
            draw_text_outlined(&mut pm, num_font, &format!("{}W", wl.wins), 14.0 * scale, 12.0 * scale, 88.0 * scale, 28.0 * scale, [106, 236, 152, 255], [0, 0, 0, 230], TextAlign::Right);
            draw_text_outlined(&mut pm, &fb.ui_bold, "·", 104.0 * scale, 14.0 * scale, 16.0 * scale, 24.0 * scale, [196, 200, 214, 220], [0, 0, 0, 220], TextAlign::Center);
            draw_text_outlined(&mut pm, num_font, &format!("{}L", wl.losses), 122.0 * scale, 12.0 * scale, 82.0 * scale, 28.0 * scale, [252, 114, 128, 255], [0, 0, 0, 230], TextAlign::Left);
            if wl.show_winrate {
                draw_text_outlined(&mut pm, &fb.ui_bold, &format!("{wr}%"), fw - 66.0 * scale, 20.0 * scale, 54.0 * scale, 14.5 * scale, [238, 232, 255, 245], [0, 0, 0, 220], TextAlign::Right);
            }
            pm
        }
        // Style 0: Neon Pill (default)
        _ => {
            let w = (if wl.show_winrate { 306.0 } else { 236.0 } * scale).ceil() as u32;
            let h = (56.0 * scale).ceil() as u32;
            let mut pm = Pixmap::new(w, h).unwrap();
            let (fw, fh) = (w as f32, h as f32);
            let r = fh * 0.46;
            fill_linear_round_rect(&mut pm, 2.0, 2.0, fw - 4.0, fh - 4.0, r, [20, 16, 30, 244], [10, 10, 16, 250], true);
            stroke_round_rect(&mut pm, 2.0, 2.0, fw - 4.0, fh - 4.0, r, 1.3 * scale, [126, 86, 214, 215]);

            // Win pill
            let pill_y = 9.0 * scale;
            let pill_h = fh - 18.0 * scale;
            fill_round_rect(&mut pm, 11.0 * scale, pill_y, 94.0 * scale, pill_h, pill_h * 0.46, [16, 46, 28, 225]);
            stroke_round_rect(&mut pm, 11.0 * scale, pill_y, 94.0 * scale, pill_h, pill_h * 0.46, 1.0, [68, 214, 128, 195]);
            draw_neon_text(&mut pm, num_font, &format!("{} W", wl.wins), 11.0 * scale, pill_y + 7.0 * scale, 94.0 * scale, 21.0 * scale, [232, 255, 240, 255], [52, 214, 122], TextAlign::Center, scale);

            // Loss pill
            let lx = 113.0 * scale;
            fill_round_rect(&mut pm, lx, pill_y, 94.0 * scale, pill_h, pill_h * 0.46, [50, 16, 22, 225]);
            stroke_round_rect(&mut pm, lx, pill_y, 94.0 * scale, pill_h, pill_h * 0.46, 1.0, [242, 82, 98, 195]);
            draw_neon_text(&mut pm, num_font, &format!("{} L", wl.losses), lx, pill_y + 7.0 * scale, 94.0 * scale, 21.0 * scale, [255, 236, 240, 255], [244, 72, 92], TextAlign::Center, scale);

            if wl.show_winrate {
                let wx = 215.0 * scale;
                let ww = fw - wx - 11.0 * scale;
                fill_round_rect(&mut pm, wx, pill_y, ww, pill_h, pill_h * 0.46, [34, 20, 56, 230]);
                stroke_round_rect(&mut pm, wx, pill_y, ww, pill_h, pill_h * 0.46, 1.0, [192, 118, 249, 200]);
                draw_text(&mut pm, &fb.ui_bold, &format!("{wr}%"), wx, pill_y + 4.5 * scale, ww, 15.5 * scale, [242, 230, 255, 255], TextAlign::Center, false);
                draw_text(&mut pm, &fb.ui_bold, "WINRATE", wx, pill_y + 22.0 * scale, ww, 7.6 * scale, [176, 148, 224, 230], TextAlign::Center, false);
            }
            pm
        }
    }
}

// ═══════════════════════════════════════════════════════════════════════════
// 2. SCOREBOARD (3 styles)
// ═══════════════════════════════════════════════════════════════════════════

pub fn render_scoreboard_overlay(cfg: &Config) -> Pixmap {
    let sb = &cfg.ot_suite.scoreboard;
    let scale = (sb.pos.scale.clamp(50, 200) as f32 / 100.0).clamp(0.5, 2.0);
    let fb = fonts();
    let num_font = fb.digits(cfg.use_square_font);
    let p1 = if sb.player1.trim().is_empty() { "PLAYER 1" } else { sb.player1.trim() };
    let p2 = if sb.player2.trim().is_empty() { "PLAYER 2" } else { sb.player2.trim() };
    let hdr = sb.header.trim();
    let cond = sb.win_condition.trim();
    let top_banner = match (hdr.is_empty(), cond.is_empty()) {
        (false, false) => format!("{hdr}  ·  {cond}"),
        (false, true) => hdr.to_owned(),
        (true, false) => cond.to_owned(),
        (true, true) => "MATCH".to_owned(),
    };

    match sb.style.clamp(0, 2) {
        // Style 1: White Name Plates
        1 => {
            let w = (462.0 * scale).ceil() as u32;
            let h = (66.0 * scale).ceil() as u32;
            let mut pm = Pixmap::new(w, h).unwrap();
            let (fw, fh) = (w as f32, h as f32);

            // Top pill
            let top_w = (measure_text(&fb.ui_bold, &top_banner, 10.2 * scale) + 28.0 * scale).clamp(112.0 * scale, fw - 40.0 * scale);
            fill_round_rect(&mut pm, (fw - top_w) * 0.5, 2.0 * scale, top_w, 18.0 * scale, 6.0 * scale, [16, 16, 22, 242]);
            stroke_round_rect(&mut pm, (fw - top_w) * 0.5, 2.0 * scale, top_w, 18.0 * scale, 6.0 * scale, 1.0, [96, 100, 118, 200]);
            draw_text(&mut pm, &fb.ui_bold, &top_banner, (fw - top_w) * 0.5, 5.0 * scale, top_w, 10.0 * scale, [238, 240, 248, 250], TextAlign::Center, false);

            let row_y = 22.0 * scale;
            let row_h = fh - row_y - 3.0 * scale;
            let score_w = 46.0 * scale;
            let name_w = (fw - 16.0 * scale - score_w * 2.0 - 12.0 * scale) * 0.5;

            // Left white plate + dark score box
            fill_round_rect(&mut pm, 6.0 * scale, row_y, name_w, row_h, 7.0 * scale, [246, 248, 252, 248]);
            draw_text(&mut pm, &fb.ui_bold, &p1.to_uppercase(), 14.0 * scale, row_y + 11.5 * scale, name_w - 16.0 * scale, 15.5 * scale, [16, 18, 26, 255], TextAlign::Left, false);

            let s1x = 6.0 * scale + name_w + 3.0 * scale;
            fill_linear_round_rect(&mut pm, s1x, row_y, score_w, row_h, 7.0 * scale, [42, 104, 242, 252], [26, 70, 196, 252], true);
            draw_text(&mut pm, num_font, &sb.score1.to_string(), s1x, row_y + 8.5 * scale, score_w, 22.0 * scale, [255, 255, 255, 255], TextAlign::Center, false);

            let s2x = s1x + score_w + 6.0 * scale;
            fill_linear_round_rect(&mut pm, s2x, row_y, score_w, row_h, 7.0 * scale, [224, 52, 92, 252], [176, 30, 68, 252], true);
            draw_text(&mut pm, num_font, &sb.score2.to_string(), s2x, row_y + 8.5 * scale, score_w, 22.0 * scale, [255, 255, 255, 255], TextAlign::Center, false);

            let p2x = s2x + score_w + 3.0 * scale;
            fill_round_rect(&mut pm, p2x, row_y, name_w, row_h, 7.0 * scale, [246, 248, 252, 248]);
            draw_text(&mut pm, &fb.ui_bold, &p2.to_uppercase(), p2x + 8.0 * scale, row_y + 11.5 * scale, name_w - 16.0 * scale, 15.5 * scale, [16, 18, 26, 255], TextAlign::Right, false);
            pm
        }
        // Style 2: Long Names (spacious wide broadcast lane)
        2 => {
            let w = (580.0 * scale).ceil() as u32;
            let h = (72.0 * scale).ceil() as u32;
            let mut pm = Pixmap::new(w, h).unwrap();
            let (fw, fh) = (w as f32, h as f32);
            fill_linear_round_rect(&mut pm, 2.0, 2.0, fw - 4.0, fh - 4.0, 10.0 * scale, [16, 18, 28, 244], [9, 10, 16, 250], true);
            stroke_round_rect(&mut pm, 2.0, 2.0, fw - 4.0, fh - 4.0, 10.0 * scale, 1.2 * scale, [66, 74, 98, 210]);

            // Header bar
            fill_round_rect(&mut pm, 4.0 * scale, 4.0 * scale, fw - 8.0 * scale, 20.0 * scale, 7.0 * scale, [24, 28, 42, 236]);
            draw_text(&mut pm, &fb.ui_bold, &top_banner, 14.0 * scale, 8.0 * scale, fw - 28.0 * scale, 10.5 * scale, [168, 198, 255, 245], TextAlign::Center, false);

            let row_y = 28.0 * scale;
            let row_h = fh - row_y - 6.0 * scale;
            let center_w = 104.0 * scale;
            let cx = fw * 0.5;
            let side_w = (fw - center_w - 24.0 * scale) * 0.5;

            draw_text(&mut pm, &fb.ui_bold, &p1.to_uppercase(), 14.0 * scale, row_y + 9.0 * scale, side_w, 15.5 * scale, [246, 248, 255, 255], TextAlign::Left, false);
            draw_text(&mut pm, &fb.ui_bold, &p2.to_uppercase(), fw - side_w - 14.0 * scale, row_y + 9.0 * scale, side_w, 15.5 * scale, [246, 248, 255, 255], TextAlign::Right, false);

            // Center score badge
            fill_linear_round_rect(&mut pm, cx - center_w * 0.5, row_y, center_w, row_h, 8.0 * scale, [38, 86, 214, 245], [148, 66, 232, 245], false);
            draw_text(&mut pm, num_font, &format!("{} - {}", sb.score1, sb.score2), cx - center_w * 0.5, row_y + 6.5 * scale, center_w, 22.0 * scale, [255, 255, 255, 255], TextAlign::Center, false);
            pm
        }
        // Style 0: Default Blue
        _ => {
            let w = (462.0 * scale).ceil() as u32;
            let h = (66.0 * scale).ceil() as u32;
            let mut pm = Pixmap::new(w, h).unwrap();
            let (fw, fh) = (w as f32, h as f32);

            // Top cobalt tag
            let top_w = (measure_text(&fb.ui_bold, &top_banner, 10.2 * scale) + 30.0 * scale).clamp(116.0 * scale, fw - 36.0 * scale);
            fill_linear_round_rect(&mut pm, (fw - top_w) * 0.5, 2.0 * scale, top_w, 18.0 * scale, 6.0 * scale, [36, 98, 236, 245], [24, 68, 192, 248], false);
            draw_text(&mut pm, &fb.ui_bold, &top_banner, (fw - top_w) * 0.5, 5.0 * scale, top_w, 10.0 * scale, [246, 250, 255, 255], TextAlign::Center, false);

            let row_y = 22.0 * scale;
            let row_h = fh - row_y - 3.0 * scale;
            fill_linear_round_rect(&mut pm, 4.0 * scale, row_y, fw - 8.0 * scale, row_h, 8.5 * scale, [18, 28, 52, 244], [11, 16, 30, 250], true);
            stroke_round_rect(&mut pm, 4.0 * scale, row_y, fw - 8.0 * scale, row_h, 8.5 * scale, 1.2 * scale, [64, 134, 255, 200]);

            let mid_w = 96.0 * scale;
            let mx = (fw - mid_w) * 0.5;
            fill_linear_round_rect(&mut pm, mx, row_y + 2.5 * scale, mid_w, row_h - 5.0 * scale, 6.5 * scale, [40, 110, 250, 250], [26, 76, 208, 250], true);
            draw_text(&mut pm, num_font, &format!("{} : {}", sb.score1, sb.score2), mx, row_y + 8.5 * scale, mid_w, 22.0 * scale, [255, 255, 255, 255], TextAlign::Center, false);

            let side_w = mx - 18.0 * scale;
            draw_text(&mut pm, &fb.ui_bold, &p1.to_uppercase(), 14.0 * scale, row_y + 11.5 * scale, side_w, 15.5 * scale, [246, 250, 255, 255], TextAlign::Left, false);
            draw_text(&mut pm, &fb.ui_bold, &p2.to_uppercase(), mx + mid_w + 4.0 * scale, row_y + 11.5 * scale, side_w, 15.5 * scale, [246, 250, 255, 255], TextAlign::Right, false);
            pm
        }
    }
}

// ═══════════════════════════════════════════════════════════════════════════
// 3. SCRIMS (5 themes)
// ═══════════════════════════════════════════════════════════════════════════

pub fn render_scrims_overlay(root: &Path, cfg: &Config) -> Pixmap {
    let sc = &cfg.ot_suite.scrims;
    let scale = (sc.pos.scale.clamp(50, 200) as f32 / 100.0).clamp(0.5, 2.0);
    let fb = fonts();
    let acc = accent(cfg.accent_index);
    let portrait = cached_character_portrait(root, &sc.character);
    let char_name = clean_character_display(&sc.character, cfg.ui_lang).to_uppercase();
    let opp = if sc.opponent.trim().is_empty() { "OPPONENT" } else { sc.opponent.trim() }.to_uppercase();
    let side_lbl = if sc.side_survivor { "SURVIVOR SCRIM" } else { "KILLER SCRIM" };
    let side_rgb = if sc.side_survivor { [95, 173, 255] } else { [251, 96, 134] };

    let w = (368.0 * scale).ceil() as u32;
    let h = (102.0 * scale).ceil() as u32;
    let mut pm = Pixmap::new(w, h).unwrap();
    let (fw, fh) = (w as f32, h as f32);

    match sc.theme.clamp(0, 4) {
        // 1: Frosted Glassmorphism
        1 => {
            fill_linear_round_rect(&mut pm, 4.0, 8.0 * scale, fw - 8.0, fh - 12.0 * scale, 14.0 * scale, [46, 48, 66, 184], [22, 24, 36, 204], true);
            fill_round_rect(&mut pm, 8.0 * scale, 10.0 * scale, fw - 16.0 * scale, 16.0 * scale, 8.0 * scale, [255, 255, 255, 24]);
            stroke_round_rect(&mut pm, 4.0, 8.0 * scale, fw - 8.0, fh - 12.0 * scale, 14.0 * scale, 1.3 * scale, [216, 224, 248, 128]);
        }
        // 2: Signal Rail
        2 => {
            fill_linear_round_rect(&mut pm, 4.0, 10.0 * scale, fw - 8.0, fh - 14.0 * scale, 8.0 * scale, [14, 15, 22, 244], [8, 9, 14, 250], false);
            stroke_round_rect(&mut pm, 4.0, 10.0 * scale, fw - 8.0, fh - 14.0 * scale, 8.0 * scale, 1.1 * scale, [54, 58, 76, 210]);
            fill_round_rect(&mut pm, 4.0, 10.0 * scale, 6.0 * scale, fh - 14.0 * scale, 3.0 * scale, [side_rgb[0], side_rgb[1], side_rgb[2], 255]);
        }
        // 3: Esports Broadcast
        3 => {
            fill_linear_round_rect(&mut pm, 4.0, 10.0 * scale, fw - 8.0, fh - 14.0 * scale, 9.0 * scale, [24, 16, 38, 246], [10, 12, 22, 252], false);
            stroke_round_rect(&mut pm, 4.0, 10.0 * scale, fw - 8.0, fh - 14.0 * scale, 9.0 * scale, 1.4 * scale, [acc.c1[0], acc.c1[1], acc.c1[2], 230]);
            fill_linear_round_rect(&mut pm, 10.0 * scale, fh - 7.5 * scale, fw - 20.0 * scale, 3.2 * scale, 1.6 * scale, [acc.c1[0], acc.c1[1], acc.c1[2], 255], [acc.c2[0], acc.c2[1], acc.c2[2], 255], false);
        }
        // 4: Ghost Rail (minimalist floating)
        4 => {
            fill_soft_scrim_pill(&mut pm, 8.0 * scale, 14.0 * scale, fw - 16.0 * scale, fh - 22.0 * scale, 16.0 * scale, 128);
            fill_linear_round_rect(&mut pm, 94.0 * scale, fh - 14.0 * scale, fw - 110.0 * scale, 2.5 * scale, 1.2 * scale, [side_rgb[0], side_rgb[1], side_rgb[2], 235], [acc.c2[0], acc.c2[1], acc.c2[2], 60], false);
        }
        // 0: Smoked Glass (default)
        _ => {
            fill_linear_round_rect(&mut pm, 4.0, 10.0 * scale, fw - 8.0, fh - 14.0 * scale, 12.0 * scale, [20, 18, 28, 232], [10, 10, 16, 244], true);
            stroke_round_rect(&mut pm, 4.0, 10.0 * scale, fw - 8.0, fh - 14.0 * scale, 12.0 * scale, 1.15 * scale, [74, 72, 92, 185]);
        }
    }

    // Left Character Portrait
    if let Some(port) = portrait.as_deref() {
        draw_portrait_with_shadow(&mut pm, port, 12.0 * scale, 2.0 * scale, 78.0 * scale, fh - 6.0 * scale, 130);
    } else {
        fill_round_rect(&mut pm, 16.0 * scale, 20.0 * scale, 66.0 * scale, 66.0 * scale, 10.0 * scale, [28, 26, 40, 220]);
    }

    let tx = 98.0 * scale;
    let tw = fw - tx - 14.0 * scale;

    // Eyebrow pill (side + optional ruleset)
    let eyebrow = if sc.show_ruleset && !sc.ruleset.trim().is_empty() {
        format!("{side_lbl}  ·  {}", sc.ruleset.trim().to_uppercase())
    } else {
        side_lbl.to_owned()
    };
    draw_text(&mut pm, &fb.ui_bold, &eyebrow, tx, 20.0 * scale, tw, 9.8 * scale, [side_rgb[0], side_rgb[1], side_rgb[2], 245], TextAlign::Left, false);
    draw_text_outlined(&mut pm, &fb.ui_bold, &format!("VS {opp}"), tx, 35.0 * scale, tw, 22.0 * scale, [255, 255, 255, 255], [0, 0, 0, 210], TextAlign::Left);
    draw_text(&mut pm, &fb.ui_bold, &char_name, tx, 64.0 * scale, tw, 12.2 * scale, [196, 198, 214, 240], TextAlign::Left, false);

    pm
}

// ═══════════════════════════════════════════════════════════════════════════
// 4. TOURNAMENT (7 themes, Bo1-Bo9 + bracket)
// ═══════════════════════════════════════════════════════════════════════════

pub fn render_tournament_overlay(root: &Path, cfg: &Config) -> Pixmap {
    let tm = &cfg.ot_suite.tournament;
    let scale = (tm.pos.scale.clamp(50, 200) as f32 / 100.0).clamp(0.5, 2.0);
    let fb = fonts();
    let num_font = fb.digits(cfg.use_square_font);
    let team_a = if tm.team_a.trim().is_empty() { "TEAM A" } else { tm.team_a.trim() }.to_uppercase();
    let team_b = if tm.team_b.trim().is_empty() { "TEAM B" } else { tm.team_b.trim() }.to_uppercase();
    let title = if tm.title.trim().is_empty() { "TOURNAMENT" } else { tm.title.trim() }.to_uppercase();
    let wins_needed = (tm.best_of.clamp(1, 9) / 2) + 1;

    let (col_a, col_b) = match tm.theme.clamp(0, 6) {
        5 => ([232, 46, 68], [86, 206, 255]),    // Blood & Ice
        6 => ([236, 192, 82], [198, 210, 224]),  // Gold & Silver
        _ => (tm.team_a_color, tm.team_b_color),
    };

    // Theme 2: Bracket view (multi-set bracket card, supports full Bo1-Bo9 up to 9 sets)
    if tm.theme == 2 {
        let round_rows = tm.rounds.len().clamp(1, 9);
        let row_h = if round_rows > 5 { 22.0 } else { 25.0 };
        let row_pitch = if round_rows > 5 { 26.0 } else { 30.0 };
        let w = (540.0 * scale).ceil() as u32;
        let h = ((96.0 + round_rows as f32 * row_pitch) * scale).ceil() as u32;
        let mut pm = Pixmap::new(w, h).unwrap();
        let (fw, fh) = (w as f32, h as f32);

        fill_linear_round_rect(&mut pm, 2.0, 2.0, fw - 4.0, fh - 4.0, 12.0 * scale, [18, 16, 28, 246], [10, 10, 16, 252], true);
        stroke_round_rect(&mut pm, 2.0, 2.0, fw - 4.0, fh - 4.0, 12.0 * scale, 1.3 * scale, [96, 86, 140, 210]);

        // Top series header
        draw_text(&mut pm, &fb.ui_bold, &format!("{title}  ·  BO{}  ·  SET {}", tm.best_of, tm.current_set), 14.0 * scale, 9.0 * scale, fw - 28.0 * scale, 10.6 * scale, [196, 168, 255, 240], TextAlign::Center, false);

        // Team A vs Team B bracket header bar
        let bar_y = 28.0 * scale;
        let bar_h = 46.0 * scale;
        let mid_w = 104.0 * scale;
        let side_w = (fw - mid_w - 32.0 * scale) * 0.5;
        fill_round_rect(&mut pm, 12.0 * scale, bar_y, side_w, bar_h, 8.0 * scale, [26, 24, 40, 236]);
        fill_round_rect(&mut pm, 12.0 * scale, bar_y, 5.0 * scale, bar_h, 2.5 * scale, [col_a[0], col_a[1], col_a[2], 255]);
        draw_text(&mut pm, &fb.ui_bold, &team_a, 24.0 * scale, bar_y + 10.0 * scale, side_w - 18.0 * scale, 15.0 * scale, [255, 255, 255, 255], TextAlign::Left, false);
        draw_series_pips(&mut pm, 12.0 * scale + side_w * 0.5, bar_y + 34.0 * scale, wins_needed, tm.score_a, col_a, scale);

        let mx = 16.0 * scale + side_w;
        fill_linear_round_rect(&mut pm, mx, bar_y, mid_w, bar_h, 8.0 * scale, [col_a[0], col_a[1], col_a[2], 210], [col_b[0], col_b[1], col_b[2], 210], false);
        draw_text(&mut pm, num_font, &format!("{} - {}", tm.score_a, tm.score_b), mx, bar_y + 10.0 * scale, mid_w, 23.0 * scale, [255, 255, 255, 255], TextAlign::Center, false);

        let rx = mx + mid_w + 4.0 * scale;
        fill_round_rect(&mut pm, rx, bar_y, side_w, bar_h, 8.0 * scale, [26, 24, 40, 236]);
        fill_round_rect(&mut pm, rx + side_w - 5.0 * scale, bar_y, 5.0 * scale, bar_h, 2.5 * scale, [col_b[0], col_b[1], col_b[2], 255]);
        draw_text(&mut pm, &fb.ui_bold, &team_b, rx + 6.0 * scale, bar_y + 10.0 * scale, side_w - 18.0 * scale, 15.0 * scale, [255, 255, 255, 255], TextAlign::Right, false);
        draw_series_pips(&mut pm, rx + side_w * 0.5, bar_y + 34.0 * scale, wins_needed, tm.score_b, col_b, scale);

        // Set-by-set bracket rows (full Bo1-Bo9 support)
        let mut ry = 84.0 * scale;
        let txt_off = if round_rows > 5 { 5.2 } else { 6.5 };
        for (idx, r) in tm.rounds.iter().take(9).enumerate() {
            let is_cur = (idx as i32 + 1) == tm.current_set;
            fill_round_rect(
                &mut pm,
                12.0 * scale,
                ry,
                fw - 24.0 * scale,
                row_h * scale,
                6.0 * scale,
                if is_cur { [36, 28, 56, 238] } else { [18, 18, 28, 224] },
            );
            if is_cur {
                stroke_round_rect(&mut pm, 12.0 * scale, ry, fw - 24.0 * scale, row_h * scale, 6.0 * scale, 1.0, [192, 118, 249, 215]);
            }
            let k_clean = clean_character_display(&r.killer, cfg.ui_lang);
            let res = if r.result.trim().is_empty() {
                if is_cur { "LIVE" } else { "—" }
            } else {
                r.result.trim()
            };
            let line = format!("SET {}  ·  {}  ({})  ·  {}", idx + 1, k_clean, r.player.trim(), r.map.trim());
            draw_text(&mut pm, &fb.ui_bold, &line, 20.0 * scale, ry + txt_off * scale, fw - 114.0 * scale, 10.2 * scale, [232, 232, 244, 245], TextAlign::Left, false);
            draw_text(&mut pm, &fb.ui_bold, res, fw - 92.0 * scale, ry + txt_off * scale, 72.0 * scale, 10.4 * scale, if is_cur { [110, 231, 154, 255] } else { [196, 174, 232, 240] }, TextAlign::Right, false);
            ry += row_pitch * scale;
        }
        return pm;
    }

    // Themes 0, 1, 3, 4, 5, 6: Broadcast Tournament Header / Showcase Banner
    let show_portrait = matches!(tm.theme, 1 | 3 | 5 | 6);
    let w = (548.0 * scale).ceil() as u32;
    let h = (if show_portrait { 94.0 } else { 82.0 } * scale).ceil() as u32;
    let mut pm = Pixmap::new(w, h).unwrap();
    let (fw, fh) = (w as f32, h as f32);

    let (bg0, bg1, brd) = match tm.theme {
        4 => ([12, 10, 20, 248], [8, 7, 14, 252], [192, 118, 249, 235]), // Neon HUD
        5 => ([32, 12, 18, 246], [10, 22, 34, 248], [186, 198, 224, 205]), // Blood & Ice
        6 => ([26, 22, 14, 248], [14, 15, 20, 252], [232, 192, 92, 228]),  // Gold & Silver
        3 => ([24, 15, 36, 246], [11, 12, 22, 252], [251, 122, 184, 220]), // Showcase
        _ => ([18, 18, 26, 244], [10, 10, 16, 250], [72, 74, 94, 205]),    // Classic / Classic Enhanced
    };
    fill_linear_round_rect(&mut pm, 2.0, 2.0, fw - 4.0, fh - 4.0, 11.0 * scale, bg0, bg1, false);
    stroke_round_rect(&mut pm, 2.0, 2.0, fw - 4.0, fh - 4.0, 11.0 * scale, 1.35 * scale, brd);

    // Side color rails
    fill_round_rect(&mut pm, 2.0, 2.0, 6.0 * scale, fh - 4.0, 3.0 * scale, [col_a[0], col_a[1], col_a[2], 255]);
    fill_round_rect(&mut pm, fw - 8.0 * scale, 2.0, 6.0 * scale, fh - 4.0, 3.0 * scale, [col_b[0], col_b[1], col_b[2], 255]);

    // Center title + BO pill
    let center_w = 148.0 * scale;
    let cx = fw * 0.5;
    fill_round_rect(&mut pm, cx - center_w * 0.5, 6.0 * scale, center_w, 19.0 * scale, 6.0 * scale, [28, 24, 42, 236]);
    draw_text(&mut pm, &fb.ui_bold, &format!("{title} · BO{}", tm.best_of), cx - center_w * 0.5, 9.5 * scale, center_w, 9.2 * scale, [224, 214, 248, 245], TextAlign::Center, false);

    // Center score plate
    let score_w = 112.0 * scale;
    let score_y = 28.0 * scale;
    fill_linear_round_rect(&mut pm, cx - score_w * 0.5, score_y, score_w, 34.0 * scale, 7.5 * scale, [col_a[0], col_a[1], col_a[2], 200], [col_b[0], col_b[1], col_b[2], 200], false);
    if tm.theme == 4 {
        draw_neon_text(&mut pm, num_font, &format!("{} - {}", tm.score_a, tm.score_b), cx - score_w * 0.5, score_y + 5.0 * scale, score_w, 22.5 * scale, [255, 255, 255, 255], [192, 118, 249], TextAlign::Center, scale);
    } else if tm.theme == 6 {
        draw_text_outlined(&mut pm, num_font, &format!("{} - {}", tm.score_a, tm.score_b), cx - score_w * 0.5, score_y + 5.0 * scale, score_w, 22.5 * scale, [255, 252, 240, 255], [18, 14, 8, 225], TextAlign::Center);
    } else {
        draw_text(&mut pm, num_font, &format!("{} - {}", tm.score_a, tm.score_b), cx - score_w * 0.5, score_y + 5.0 * scale, score_w, 22.5 * scale, [255, 255, 255, 255], TextAlign::Center, false);
    }

    // Optional Killer portrait badge on active killer side
    let port_pad_l = if show_portrait && !tm.killer_side_team_b { 58.0 * scale } else { 14.0 * scale };
    let port_pad_r = if show_portrait && tm.killer_side_team_b { 58.0 * scale } else { 14.0 * scale };
    if show_portrait {
        if let Some(port) = cached_character_portrait(root, &tm.killer_character) {
            let px = if tm.killer_side_team_b { fw - 56.0 * scale } else { 10.0 * scale };
            draw_portrait_with_shadow(&mut pm, &port, px, 6.0 * scale, 46.0 * scale, fh - 12.0 * scale, 110);
        }
    }

    // Team A & Team B labels + series pips + killer role pill
    let left_w = (cx - center_w * 0.5 - port_pad_l - 6.0 * scale).max(60.0 * scale);
    let right_x = cx + center_w * 0.5 + 6.0 * scale;
    let right_w = (fw - right_x - port_pad_r).max(60.0 * scale);

    draw_text(&mut pm, &fb.ui_bold, &team_a, port_pad_l, 22.0 * scale, left_w, 17.5 * scale, [255, 255, 255, 255], TextAlign::Left, false);
    draw_text(&mut pm, &fb.ui_bold, if !tm.killer_side_team_b { "KILLER" } else { "SURVIVOR" }, port_pad_l, 44.0 * scale, left_w, 9.2 * scale, [col_a[0], col_a[1], col_a[2], 245], TextAlign::Left, false);
    draw_series_pips(&mut pm, port_pad_l + left_w * 0.5, 58.0 * scale, wins_needed, tm.score_a, col_a, scale);

    draw_text(&mut pm, &fb.ui_bold, &team_b, right_x, 22.0 * scale, right_w, 17.5 * scale, [255, 255, 255, 255], TextAlign::Right, false);
    draw_text(&mut pm, &fb.ui_bold, if tm.killer_side_team_b { "KILLER" } else { "SURVIVOR" }, right_x, 44.0 * scale, right_w, 9.2 * scale, [col_b[0], col_b[1], col_b[2], 245], TextAlign::Right, false);
    draw_series_pips(&mut pm, right_x + right_w * 0.5, 58.0 * scale, wins_needed, tm.score_b, col_b, scale);

    // Bottom round telemetry strip
    let active_round = tm.rounds.get((tm.current_set - 1).max(0) as usize).or_else(|| tm.rounds.first());
    let foot = if let Some(r) = active_round {
        let k = clean_character_display(&r.killer, cfg.ui_lang);
        format!("SET {}  ·  {} ({})  ·  {}", tm.current_set, k, r.player.trim(), r.map.trim())
    } else {
        format!("SET {} / BO{}", tm.current_set, tm.best_of)
    };
    draw_text(&mut pm, &fb.ui_bold, &foot, 16.0 * scale, fh - 19.0 * scale, fw - 32.0 * scale, 9.8 * scale, [196, 200, 218, 232], TextAlign::Center, false);

    pm
}

// ═══════════════════════════════════════════════════════════════════════════
// 5. BROADCAST MATCH (7 themes)
// ═══════════════════════════════════════════════════════════════════════════

pub fn render_broadcast_overlay(cfg: &Config) -> Pixmap {
    let bm = &cfg.ot_suite.broadcast;
    let scale = (bm.pos.scale.clamp(50, 200) as f32 / 100.0).clamp(0.5, 2.0);
    let fb = fonts();
    let num_font = fb.digits(cfg.use_square_font);
    let ta = if bm.team_a.trim().is_empty() { "TEAM A" } else { bm.team_a.trim() }.to_uppercase();
    let tb = if bm.team_b.trim().is_empty() { "TEAM B" } else { bm.team_b.trim() }.to_uppercase();
    let stage = if bm.stage_label.trim().is_empty() { "MATCH" } else { bm.stage_label.trim() }.to_uppercase();
    let ca = bm.team_a_color;
    let cb = bm.team_b_color;
    let wins_needed = (bm.best_of.clamp(1, 9) / 2) + 1;

    match bm.theme.clamp(0, 6) {
        // 3: Rail (sharp flat architectural telemetry rail with full-height side team beacons)
        3 => {
            let w = (564.0 * scale).ceil() as u32;
            let h = (46.0 * scale).ceil() as u32;
            let mut pm = Pixmap::new(w, h).unwrap();
            let (fw, fh) = (w as f32, h as f32);
            let cx = fw * 0.5;
            fill_round_rect(&mut pm, 2.0, 2.0, fw - 4.0, fh - 4.0, 4.0 * scale, [13, 14, 19, 246]);
            stroke_round_rect(&mut pm, 2.0, 2.0, fw - 4.0, fh - 4.0, 4.0 * scale, 1.0, [58, 62, 78, 210]);
            fill_round_rect(&mut pm, 2.0, 2.0, 6.0 * scale, fh - 4.0, 2.0 * scale, [ca[0], ca[1], ca[2], 255]);
            fill_round_rect(&mut pm, fw - 8.0 * scale, 2.0, 6.0 * scale, fh - 4.0, 2.0 * scale, [cb[0], cb[1], cb[2], 255]);

            let mid_w = 114.0 * scale;
            fill_round_rect(&mut pm, cx - mid_w * 0.5, 4.0 * scale, mid_w, fh - 8.0 * scale, 3.0 * scale, [24, 26, 36, 245]);
            draw_text(&mut pm, num_font, &format!("{} : {}", bm.score_a, bm.score_b), cx - mid_w * 0.5, 8.5 * scale, mid_w, 21.0 * scale, [255, 255, 255, 255], TextAlign::Center, false);

            let side_w = cx - mid_w * 0.5 - 24.0 * scale;
            draw_text(&mut pm, &fb.ui_bold, &ta, 16.0 * scale, 13.5 * scale, side_w * 0.58, 14.5 * scale, [255, 255, 255, 255], TextAlign::Left, false);
            draw_text(&mut pm, &fb.ui_bold, &format!("{}H {}G", bm.total_hooks_a, bm.gens_a), 16.0 * scale + side_w * 0.52, 15.5 * scale, side_w * 0.48, 11.2 * scale, [ca[0], ca[1], ca[2], 245], TextAlign::Right, false);

            let rx = cx + mid_w * 0.5 + 8.0 * scale;
            draw_text(&mut pm, &fb.ui_bold, &format!("{}H {}G", bm.total_hooks_b, bm.gens_b), rx, 15.5 * scale, side_w * 0.48, 11.2 * scale, [cb[0], cb[1], cb[2], 245], TextAlign::Left, false);
            draw_text(&mut pm, &fb.ui_bold, &tb, rx + side_w * 0.42, 13.5 * scale, side_w * 0.58, 14.5 * scale, [255, 255, 255, 255], TextAlign::Right, false);
            pm
        }
        // 5: Minimal League (clean frameless scrim typography + stage tag + series pips)
        5 => {
            let w = (548.0 * scale).ceil() as u32;
            let h = (64.0 * scale).ceil() as u32;
            let mut pm = Pixmap::new(w, h).unwrap();
            let (fw, fh) = (w as f32, h as f32);
            let cx = fw * 0.5;
            fill_soft_scrim_pill(&mut pm, 4.0, 4.0, fw - 8.0, fh - 8.0, 14.0 * scale, 136);
            draw_text_outlined(&mut pm, &fb.ui_bold, &format!("{stage} · BO{}", bm.best_of), 16.0 * scale, 7.0 * scale, fw - 32.0 * scale, 9.5 * scale, [212, 216, 236, 240], [0, 0, 0, 220], TextAlign::Center);
            let mid_w = 96.0 * scale;
            draw_text_outlined(&mut pm, num_font, &format!("{} - {}", bm.score_a, bm.score_b), cx - mid_w * 0.5, 22.0 * scale, mid_w, 24.5 * scale, [255, 255, 255, 255], [0, 0, 0, 235], TextAlign::Center);
            let side_w = cx - mid_w * 0.5 - 24.0 * scale;
            draw_text_outlined(&mut pm, &fb.ui_bold, &ta, 18.0 * scale, 22.0 * scale, side_w, 16.5 * scale, [255, 255, 255, 255], [0, 0, 0, 230], TextAlign::Right);
            draw_series_pips(&mut pm, 18.0 * scale + side_w * 0.72, 46.0 * scale, wins_needed, bm.score_a, ca, scale);
            let rx = cx + mid_w * 0.5 + 6.0 * scale;
            draw_text_outlined(&mut pm, &fb.ui_bold, &tb, rx, 22.0 * scale, side_w, 16.5 * scale, [255, 255, 255, 255], [0, 0, 0, 230], TextAlign::Left);
            draw_series_pips(&mut pm, rx + side_w * 0.28, 46.0 * scale, wins_needed, bm.score_b, cb, scale);
            pm
        }
        // 1: Worlds Glass Compact | 6: Minimal Player
        1 | 6 => {
            let compact_player = bm.theme == 6;
            let w = ((if compact_player { 430.0 } else { 560.0 }) * scale).ceil() as u32;
            let h = (58.0 * scale).ceil() as u32;
            let mut pm = Pixmap::new(w, h).unwrap();
            let (fw, fh) = (w as f32, h as f32);

            let r = 10.0 * scale;
            fill_linear_round_rect(&mut pm, 2.0, 2.0, fw - 4.0, fh - 4.0, r, [18, 20, 30, 236], [10, 11, 18, 246], true);
            stroke_round_rect(&mut pm, 2.0, 2.0, fw - 4.0, fh - 4.0, r, 1.15 * scale, [78, 84, 110, 195]);
            // Top dual team accent stripe
            fill_round_rect(&mut pm, 4.0 * scale, 2.0, fw * 0.5 - 6.0 * scale, 2.8 * scale, 1.4 * scale, [ca[0], ca[1], ca[2], 245]);
            fill_round_rect(&mut pm, fw * 0.5 + 2.0 * scale, 2.0, fw * 0.5 - 6.0 * scale, 2.8 * scale, 1.4 * scale, [cb[0], cb[1], cb[2], 245]);

            let cx = fw * 0.5;
            let mid_w = 102.0 * scale;
            fill_round_rect(&mut pm, cx - mid_w * 0.5, 7.0 * scale, mid_w, fh - 14.0 * scale, 7.0 * scale, [26, 28, 42, 240]);
            draw_text(&mut pm, num_font, &format!("{} - {}", bm.score_a, bm.score_b), cx - mid_w * 0.5, 9.5 * scale, mid_w, 20.0 * scale, [255, 255, 255, 255], TextAlign::Center, false);
            draw_text(&mut pm, &fb.ui_bold, &format!("SET {}/{}", bm.current_set, bm.best_of), cx - mid_w * 0.5, fh - 19.0 * scale, mid_w, 8.6 * scale, [178, 184, 210, 230], TextAlign::Center, false);

            if !compact_player {
                draw_team_emblem(&mut pm, bm.team_a_emblem, 24.0 * scale, fh * 0.5, 11.5 * scale, ca);
                draw_team_emblem(&mut pm, bm.team_b_emblem, fw - 24.0 * scale, fh * 0.5, 11.5 * scale, cb);
            }
            let lx = if compact_player { 12.0 * scale } else { 44.0 * scale };
            let lw = (cx - mid_w * 0.5 - lx - 8.0 * scale).max(60.0 * scale);
            let rx = cx + mid_w * 0.5 + 8.0 * scale;
            let rw = (fw - rx - if compact_player { 12.0 * scale } else { 44.0 * scale }).max(60.0 * scale);

            draw_text(&mut pm, &fb.ui_bold, &ta, lx, 11.0 * scale, lw, 14.5 * scale, [255, 255, 255, 255], TextAlign::Left, false);
            draw_text(&mut pm, &fb.ui_bold, &format!("{}H · {}G", bm.total_hooks_a, bm.gens_a), lx, fh - 21.0 * scale, lw, 10.0 * scale, [ca[0], ca[1], ca[2], 235], TextAlign::Left, false);

            draw_text(&mut pm, &fb.ui_bold, &tb, rx, 11.0 * scale, rw, 14.5 * scale, [255, 255, 255, 255], TextAlign::Right, false);
            draw_text(&mut pm, &fb.ui_bold, &format!("{}H · {}G", bm.total_hooks_b, bm.gens_b), rx, fh - 21.0 * scale, rw, 10.0 * scale, [cb[0], cb[1], cb[2], 235], TextAlign::Right, false);
            pm
        }
        // 2: Apex Chevron | 4: Carbon
        2 | 4 => {
            let is_apex = bm.theme == 2;
            let w = (608.0 * scale).ceil() as u32;
            let h = (82.0 * scale).ceil() as u32;
            let mut pm = Pixmap::new(w, h).unwrap();
            let (fw, fh) = (w as f32, h as f32);
            let cx = fw * 0.5;

            if is_apex {
                // Angled chevron wings converging on center diamond
                let mut pb_l = PathBuilder::new();
                pb_l.move_to(18.0 * scale, 10.0 * scale);
                pb_l.line_to(cx - 48.0 * scale, 10.0 * scale);
                pb_l.line_to(cx - 32.0 * scale, fh - 16.0 * scale);
                pb_l.line_to(4.0 * scale, fh - 16.0 * scale);
                pb_l.close();
                if let Some(p) = pb_l.finish() {
                    let mut paint = Paint::default();
                    paint.anti_alias = true;
                    paint.set_color(Color::from_rgba8(20, 18, 32, 244));
                    pm.fill_path(&p, &paint, FillRule::Winding, Transform::identity(), None);
                    paint.set_color(Color::from_rgba8(ca[0], ca[1], ca[2], 230));
                    pm.stroke_path(&p, &paint, &Stroke { width: 1.8 * scale, ..Default::default() }, Transform::identity(), None);
                }
                let mut pb_r = PathBuilder::new();
                pb_r.move_to(cx + 48.0 * scale, 10.0 * scale);
                pb_r.line_to(fw - 18.0 * scale, 10.0 * scale);
                pb_r.line_to(fw - 4.0 * scale, fh - 16.0 * scale);
                pb_r.line_to(cx + 32.0 * scale, fh - 16.0 * scale);
                pb_r.close();
                if let Some(p) = pb_r.finish() {
                    let mut paint = Paint::default();
                    paint.anti_alias = true;
                    paint.set_color(Color::from_rgba8(20, 18, 32, 244));
                    pm.fill_path(&p, &paint, FillRule::Winding, Transform::identity(), None);
                    paint.set_color(Color::from_rgba8(cb[0], cb[1], cb[2], 230));
                    pm.stroke_path(&p, &paint, &Stroke { width: 1.8 * scale, ..Default::default() }, Transform::identity(), None);
                }
            } else {
                // Carbon metallic chamfered plate
                fill_linear_round_rect(&mut pm, 4.0, 8.0 * scale, fw - 8.0, fh - 22.0 * scale, 6.0 * scale, [24, 26, 32, 248], [12, 13, 17, 252], true);
                stroke_round_rect(&mut pm, 4.0, 8.0 * scale, fw - 8.0, fh - 22.0 * scale, 6.0 * scale, 1.3 * scale, [84, 90, 104, 215]);
            }

            // Center score hub
            let mid_w = 112.0 * scale;
            fill_linear_round_rect(&mut pm, cx - mid_w * 0.5, 4.0 * scale, mid_w, 54.0 * scale, 8.0 * scale, [ca[0], ca[1], ca[2], 225], [cb[0], cb[1], cb[2], 225], false);
            draw_text(&mut pm, &fb.ui_bold, &format!("{stage} · BO{}", bm.best_of), cx - mid_w * 0.5, 8.0 * scale, mid_w, 8.2 * scale, [255, 255, 255, 238], TextAlign::Center, false);
            draw_text(&mut pm, num_font, &format!("{} - {}", bm.score_a, bm.score_b), cx - mid_w * 0.5, 22.0 * scale, mid_w, 25.0 * scale, [255, 255, 255, 255], TextAlign::Center, false);

            draw_team_emblem(&mut pm, bm.team_a_emblem, 36.0 * scale, 36.0 * scale, 13.0 * scale, ca);
            draw_team_emblem(&mut pm, bm.team_b_emblem, fw - 36.0 * scale, 36.0 * scale, 13.0 * scale, cb);

            let side_w = cx - mid_w * 0.5 - 64.0 * scale;
            draw_text(&mut pm, &fb.ui_bold, &ta, 58.0 * scale, 18.0 * scale, side_w, 16.5 * scale, [255, 255, 255, 255], TextAlign::Left, false);
            draw_text(&mut pm, &fb.ui_bold, &format!("1H:{}  H:{}  G:{}", bm.first_hooks_a, bm.total_hooks_a, bm.gens_a), 58.0 * scale, 41.0 * scale, side_w, 10.2 * scale, [206, 210, 228, 240], TextAlign::Left, false);

            let rx = cx + mid_w * 0.5 + 8.0 * scale;
            draw_text(&mut pm, &fb.ui_bold, &tb, rx, 18.0 * scale, side_w, 16.5 * scale, [255, 255, 255, 255], TextAlign::Right, false);
            draw_text(&mut pm, &fb.ui_bold, &format!("1H:{}  H:{}  G:{}", bm.first_hooks_b, bm.total_hooks_b, bm.gens_b), rx, 41.0 * scale, side_w, 10.2 * scale, [206, 210, 228, 240], TextAlign::Right, false);

            if !bm.prev_result.trim().is_empty() {
                let foot_w = 240.0 * scale;
                fill_round_rect(&mut pm, cx - foot_w * 0.5, fh - 19.0 * scale, foot_w, 16.0 * scale, 5.0 * scale, [14, 14, 22, 236]);
                draw_text(&mut pm, &fb.ui_bold, &format!("PREV: {}", bm.prev_result.trim()), cx - foot_w * 0.5, fh - 16.0 * scale, foot_w, 9.2 * scale, [196, 200, 222, 235], TextAlign::Center, false);
            }
            pm
        }
        // 0: Worlds Glass (full prestige broadcast HUD)
        _ => {
            let w = (624.0 * scale).ceil() as u32;
            let h = (98.0 * scale).ceil() as u32;
            let mut pm = Pixmap::new(w, h).unwrap();
            let (fw, fh) = (w as f32, h as f32);
            let cx = fw * 0.5;

            // Main frosted obsidian glass plate
            fill_linear_round_rect(&mut pm, 2.0, 2.0, fw - 4.0, fh - 20.0 * scale, 12.0 * scale, [24, 24, 38, 238], [11, 11, 19, 248], true);
            fill_round_rect(&mut pm, 8.0 * scale, 4.0 * scale, fw - 16.0 * scale, 16.0 * scale, 7.0 * scale, [255, 255, 255, 16]);
            stroke_round_rect(&mut pm, 2.0, 2.0, fw - 4.0, fh - 20.0 * scale, 12.0 * scale, 1.3 * scale, [104, 106, 138, 195]);

            // Center Worlds Stage & Score Core
            let mid_w = 136.0 * scale;
            fill_linear_round_rect(&mut pm, cx - mid_w * 0.5, 5.0 * scale, mid_w, 68.0 * scale, 9.0 * scale, [30, 26, 48, 248], [16, 14, 28, 252], true);
            stroke_round_rect(&mut pm, cx - mid_w * 0.5, 5.0 * scale, mid_w, 68.0 * scale, 9.0 * scale, 1.1 * scale, [168, 136, 246, 205]);
            draw_text(&mut pm, &fb.ui_bold, &stage, cx - mid_w * 0.5, 9.0 * scale, mid_w, 9.0 * scale, [202, 178, 255, 245], TextAlign::Center, false);
            draw_neon_text(&mut pm, num_font, &format!("{} - {}", bm.score_a, bm.score_b), cx - mid_w * 0.5, 22.0 * scale, mid_w, 27.0 * scale, [255, 255, 255, 255], [168, 130, 255], TextAlign::Center, scale);
            draw_text(&mut pm, &fb.ui_bold, &format!("SET {}  ·  BO{}", bm.current_set, bm.best_of), cx - mid_w * 0.5, 55.0 * scale, mid_w, 8.8 * scale, [176, 182, 206, 232], TextAlign::Center, false);

            // Team A left wing
            draw_team_emblem(&mut pm, bm.team_a_emblem, 32.0 * scale, 38.0 * scale, 15.0 * scale, ca);
            let lw = cx - mid_w * 0.5 - 66.0 * scale;
            draw_text(&mut pm, &fb.ui_bold, &ta, 56.0 * scale, 13.0 * scale, lw, 18.0 * scale, [255, 255, 255, 255], TextAlign::Left, false);
            draw_series_pips(&mut pm, 56.0 * scale + lw * 0.35, 39.0 * scale, wins_needed, bm.score_a, ca, scale);
            draw_text(&mut pm, &fb.ui_bold, &format!("1ST HOOK {}  ·  HOOKS {}  ·  GENS {}", bm.first_hooks_a, bm.total_hooks_a, bm.gens_a), 56.0 * scale, 51.0 * scale, lw + 6.0 * scale, 9.4 * scale, [198, 204, 226, 240], TextAlign::Left, false);

            // Team B right wing
            draw_team_emblem(&mut pm, bm.team_b_emblem, fw - 32.0 * scale, 38.0 * scale, 15.0 * scale, cb);
            let rx = cx + mid_w * 0.5 + 10.0 * scale;
            draw_text(&mut pm, &fb.ui_bold, &tb, rx, 13.0 * scale, lw, 18.0 * scale, [255, 255, 255, 255], TextAlign::Right, false);
            draw_series_pips(&mut pm, rx + lw * 0.65, 39.0 * scale, wins_needed, bm.score_b, cb, scale);
            draw_text(&mut pm, &fb.ui_bold, &format!("1ST HOOK {}  ·  HOOKS {}  ·  GENS {}", bm.first_hooks_b, bm.total_hooks_b, bm.gens_b), rx - 6.0 * scale, 51.0 * scale, lw + 6.0 * scale, 9.4 * scale, [198, 204, 226, 240], TextAlign::Right, false);

            // Bottom prev-result pill
            if !bm.prev_result.trim().is_empty() {
                let foot_w = 248.0 * scale;
                fill_round_rect(&mut pm, cx - foot_w * 0.5, fh - 19.0 * scale, foot_w, 17.0 * scale, 6.0 * scale, [16, 16, 26, 242]);
                stroke_round_rect(&mut pm, cx - foot_w * 0.5, fh - 19.0 * scale, foot_w, 17.0 * scale, 6.0 * scale, 1.0, [84, 88, 114, 195]);
                draw_text(&mut pm, &fb.ui_bold, &format!("PREVIOUS: {}", bm.prev_result.trim().to_uppercase()), cx - foot_w * 0.5, fh - 15.8 * scale, foot_w, 9.0 * scale, [210, 214, 232, 240], TextAlign::Center, false);
            }
            pm
        }
    }
}

// ═══════════════════════════════════════════════════════════════════════════
// 6. EVENT COUNTDOWN (3 themes)
// ═══════════════════════════════════════════════════════════════════════════

fn format_event_countdown_clock(rem_sec: i64) -> String {
    let s = rem_sec.max(0);
    let days = s / 86_400;
    let hours = (s % 86_400) / 3600;
    let mins = (s % 3600) / 60;
    let secs = s % 60;
    if days > 0 {
        format!("{days}d {hours:02}:{mins:02}:{secs:02}")
    } else if hours > 0 {
        format!("{hours:02}:{mins:02}:{secs:02}")
    } else {
        format!("{mins:02}:{secs:02}")
    }
}

pub fn render_countdown_overlay(cfg: &Config, now_unix_sec: i64) -> Pixmap {
    let cd = &cfg.ot_suite.countdown;
    let scale = (cd.pos.scale.clamp(50, 200) as f32 / 100.0).clamp(0.5, 2.0);
    let fb = fonts();
    let num_font = fb.digits(cfg.use_square_font);
    let rem = cd.remaining_sec(now_unix_sec);
    let prog = cd.progress_frac(now_unix_sec);
    let is_live = rem == 0;
    let acc = cd.accent_rgb;
    let tag = if cd.tag.trim().is_empty() { "EVENT" } else { cd.tag.trim() }.to_uppercase();
    let title = if cd.title.trim().is_empty() { "Upcoming Event" } else { cd.title.trim() };
    let subtitle = cd.subtitle.trim();
    let live_msg = if cd.live_message.trim().is_empty() { "LIVE NOW" } else { cd.live_message.trim() }.to_uppercase();
    let clock_txt = if is_live { live_msg } else { format_event_countdown_clock(rem) };

    match cd.theme.clamp(0, 2) {
        // 1: Countdown Strip
        1 => {
            let w = (468.0 * scale).ceil() as u32;
            let h = (58.0 * scale).ceil() as u32;
            let mut pm = Pixmap::new(w, h).unwrap();
            let (fw, fh) = (w as f32, h as f32);

            fill_linear_round_rect(&mut pm, 2.0, 2.0, fw - 4.0, fh - 4.0, 9.0 * scale, [18, 20, 30, 244], [10, 11, 18, 250], false);
            stroke_round_rect(&mut pm, 2.0, 2.0, fw - 4.0, fh - 4.0, 9.0 * scale, 1.2 * scale, [acc[0], acc[1], acc[2], 210]);

            // Tag pill
            let tag_w = (measure_text(&fb.ui_bold, &tag, 10.0 * scale) + 18.0 * scale).clamp(44.0 * scale, 96.0 * scale);
            fill_round_rect(&mut pm, 12.0 * scale, 14.0 * scale, tag_w, 22.0 * scale, 6.0 * scale, [acc[0], acc[1], acc[2], 48]);
            stroke_round_rect(&mut pm, 12.0 * scale, 14.0 * scale, tag_w, 22.0 * scale, 6.0 * scale, 1.0, [acc[0], acc[1], acc[2], 220]);
            draw_text(&mut pm, &fb.ui_bold, &tag, 12.0 * scale, 19.0 * scale, tag_w, 10.0 * scale, [255, 255, 255, 255], TextAlign::Center, false);

            let tx = 18.0 * scale + tag_w;
            let clock_w = 152.0 * scale;
            let tw = (fw - tx - clock_w - 14.0 * scale).max(70.0 * scale);
            draw_text(&mut pm, &fb.ui_bold, title, tx, 11.0 * scale, tw, 13.8 * scale, [255, 255, 255, 255], TextAlign::Left, false);
            if !subtitle.is_empty() {
                draw_text(&mut pm, &fb.ui_bold, subtitle, tx, 29.0 * scale, tw, 9.6 * scale, [172, 178, 198, 232], TextAlign::Left, false);
            }
            draw_neon_text(&mut pm, if is_live { &fb.ui_bold } else { num_font }, &clock_txt, fw - clock_w - 12.0 * scale, 13.5 * scale, clock_w, if is_live { 19.0 * scale } else { 22.0 * scale }, [255, 255, 255, 255], if is_live { [68, 234, 132] } else { acc }, TextAlign::Right, scale);

            // Integrated bottom progress bar
            let bar_w = fw - 16.0 * scale;
            fill_round_rect(&mut pm, 8.0 * scale, fh - 7.5 * scale, bar_w, 3.2 * scale, 1.6 * scale, [40, 44, 58, 210]);
            fill_round_rect(&mut pm, 8.0 * scale, fh - 7.5 * scale, (bar_w * prog).max(4.0 * scale), 3.2 * scale, 1.6 * scale, [acc[0], acc[1], acc[2], 245]);
            pm
        }
        // 2: Countdown Clear (frameless glowing typography)
        2 => {
            let w = (360.0 * scale).ceil() as u32;
            let h = (88.0 * scale).ceil() as u32;
            let mut pm = Pixmap::new(w, h).unwrap();
            let (fw, fh) = (w as f32, h as f32);

            fill_soft_scrim_pill(&mut pm, 6.0 * scale, 6.0 * scale, fw - 12.0 * scale, fh - 12.0 * scale, 16.0 * scale, 118);
            draw_text_outlined(&mut pm, &fb.ui_bold, &format!("{tag}  ·  {}", title.to_uppercase()), 14.0 * scale, 12.0 * scale, fw - 28.0 * scale, 11.2 * scale, [acc[0], acc[1], acc[2], 255], [0, 0, 0, 225], TextAlign::Center);
            draw_neon_text(&mut pm, if is_live { &fb.ui_bold } else { num_font }, &clock_txt, 14.0 * scale, 30.0 * scale, fw - 28.0 * scale, 32.0 * scale, [255, 255, 255, 255], if is_live { [68, 234, 132] } else { acc }, TextAlign::Center, scale);

            let bar_w = fw - 64.0 * scale;
            fill_round_rect(&mut pm, 32.0 * scale, fh - 14.0 * scale, bar_w, 3.0 * scale, 1.5 * scale, [255, 255, 255, 42]);
            fill_round_rect(&mut pm, 32.0 * scale, fh - 14.0 * scale, (bar_w * prog).max(4.0 * scale), 3.0 * scale, 1.5 * scale, [acc[0], acc[1], acc[2], 245]);
            pm
        }
        // 0: Horizon (full obsidian glass card)
        _ => {
            let w = (412.0 * scale).ceil() as u32;
            let h = (118.0 * scale).ceil() as u32;
            let mut pm = Pixmap::new(w, h).unwrap();
            let (fw, fh) = (w as f32, h as f32);

            fill_linear_round_rect(&mut pm, 2.0, 2.0, fw - 4.0, fh - 4.0, 14.0 * scale, [20, 22, 34, 244], [10, 10, 18, 250], true);
            stroke_round_rect(&mut pm, 2.0, 2.0, fw - 4.0, fh - 4.0, 14.0 * scale, 1.3 * scale, [acc[0], acc[1], acc[2], 215]);
            fill_round_rect(&mut pm, 10.0 * scale, 4.0 * scale, fw - 20.0 * scale, 14.0 * scale, 7.0 * scale, [255, 255, 255, 14]);

            let tag_w = (measure_text(&fb.ui_bold, &tag, 9.6 * scale) + 16.0 * scale).clamp(42.0 * scale, 88.0 * scale);
            fill_round_rect(&mut pm, 14.0 * scale, 12.0 * scale, tag_w, 19.0 * scale, 5.5 * scale, [acc[0], acc[1], acc[2], 54]);
            stroke_round_rect(&mut pm, 14.0 * scale, 12.0 * scale, tag_w, 19.0 * scale, 5.5 * scale, 1.0, [acc[0], acc[1], acc[2], 230]);
            draw_text(&mut pm, &fb.ui_bold, &tag, 14.0 * scale, 16.0 * scale, tag_w, 9.5 * scale, [255, 255, 255, 255], TextAlign::Center, false);

            draw_text(&mut pm, &fb.ui_bold, title, 22.0 * scale + tag_w, 12.5 * scale, fw - 36.0 * scale - tag_w, 15.0 * scale, [255, 255, 255, 255], TextAlign::Left, false);
            if !subtitle.is_empty() {
                draw_text(&mut pm, &fb.ui_bold, subtitle, 16.0 * scale, 36.0 * scale, fw - 32.0 * scale, 10.2 * scale, [170, 178, 200, 232], TextAlign::Left, false);
            }

            // Large glowing countdown panel
            fill_round_rect(&mut pm, 14.0 * scale, 54.0 * scale, fw - 28.0 * scale, 44.0 * scale, 9.0 * scale, [11, 12, 20, 236]);
            stroke_round_rect(&mut pm, 14.0 * scale, 54.0 * scale, fw - 28.0 * scale, 44.0 * scale, 9.0 * scale, 1.0, [52, 56, 76, 195]);
            draw_neon_text(&mut pm, if is_live { &fb.ui_bold } else { num_font }, &clock_txt, 18.0 * scale, 61.0 * scale, fw - 36.0 * scale, 28.0 * scale, [255, 255, 255, 255], if is_live { [68, 234, 132] } else { acc }, TextAlign::Center, scale);

            // Bottom progress rail
            let bar_w = fw - 28.0 * scale;
            fill_round_rect(&mut pm, 14.0 * scale, fh - 11.0 * scale, bar_w, 4.5 * scale, 2.2 * scale, [36, 40, 54, 220]);
            fill_round_rect(&mut pm, 14.0 * scale, fh - 11.0 * scale, (bar_w * prog).max(6.0 * scale), 4.5 * scale, 2.2 * scale, [acc[0], acc[1], acc[2], 248]);
            pm
        }
    }
}

// ═══════════════════════════════════════════════════════════════════════════
// 7. DBDLEAGUE LADDER (6 themes)
// ═══════════════════════════════════════════════════════════════════════════

fn draw_form_dots(pm: &mut Pixmap, x: f32, cy: f32, results: &[bool], dot_r: f32, gap: f32) {
    for (i, &win) in results.iter().take(10).enumerate() {
        let cx = x + dot_r + i as f32 * (dot_r * 2.0 + gap);
        if let Some(c) = circle_path(cx, cy, dot_r) {
            let mut p = Paint::default();
            p.anti_alias = true;
            p.set_color(if win {
                Color::from_rgba8(62, 222, 132, 250)
            } else {
                Color::from_rgba8(242, 76, 94, 248)
            });
            pm.fill_path(&c, &p, FillRule::Winding, Transform::identity(), None);
        }
    }
}

pub fn render_ladder_overlay(cfg: &Config) -> Pixmap {
    let ld = &cfg.ot_suite.ladder;
    let scale = (ld.pos.scale.clamp(50, 200) as f32 / 100.0).clamp(0.5, 2.0);
    let fb = fonts();
    let num_font = fb.digits(cfg.use_square_font);
    let player = if ld.player_name.trim().is_empty() { "PLAYER" } else { ld.player_name.trim() };
    let elo_unit = if ld.use_pts_label { "PTS" } else { "ELO" };
    let opp_txt = if ld.show_opponent && !ld.opponent_name.trim().is_empty() {
        Some(if ld.opponent_rank > 0 {
            format!("VS {} (#{})", ld.opponent_name.trim(), ld.opponent_rank)
        } else {
            format!("VS {}", ld.opponent_name.trim())
        })
    } else {
        None
    };

    match ld.theme.clamp(0, 5) {
        // 3: Broadcast Strip (signature horizontal single-strip esports bar)
        3 => {
            let w = ((if opp_txt.is_some() { 648.0 } else { 518.0 }) * scale).ceil() as u32;
            let h = (52.0 * scale).ceil() as u32;
            let mut pm = Pixmap::new(w, h).unwrap();
            let (fw, fh) = (w as f32, h as f32);

            fill_linear_round_rect(&mut pm, 2.0, 2.0, fw - 4.0, fh - 4.0, 10.0 * scale, [18, 17, 28, 246], [10, 10, 17, 252], false);
            stroke_round_rect(&mut pm, 2.0, 2.0, fw - 4.0, fh - 4.0, 10.0 * scale, 1.2 * scale, [120, 88, 212, 210]);

            // Rank pill
            fill_linear_round_rect(&mut pm, 8.0 * scale, 9.0 * scale, 56.0 * scale, fh - 18.0 * scale, 7.0 * scale, [148, 86, 246, 245], [95, 148, 255, 245], true);
            draw_text(&mut pm, num_font, &format!("#{}", ld.rank), 8.0 * scale, 14.5 * scale, 56.0 * scale, 18.5 * scale, [255, 255, 255, 255], TextAlign::Center, false);

            // Player name
            draw_text(&mut pm, &fb.ui_bold, player, 74.0 * scale, 16.5 * scale, 102.0 * scale, 15.0 * scale, [255, 255, 255, 255], TextAlign::Left, false);

            // ELO / WR / Matches / Streak
            let stats_x = 180.0 * scale;
            draw_text(&mut pm, &fb.ui_bold, &format!("{} {elo_unit}", ld.elo), stats_x, 10.5 * scale, 84.0 * scale, 13.0 * scale, [132, 206, 255, 255], TextAlign::Left, false);
            draw_text(&mut pm, &fb.ui_bold, &format!("{}% WR · {}M · {}W", ld.winrate_pct, ld.matches, ld.streak), stats_x, 28.0 * scale, 134.0 * scale, 9.6 * scale, [186, 190, 210, 235], TextAlign::Left, false);

            // Recent 10 W/L form dots
            let dots_x = 326.0 * scale;
            draw_text(&mut pm, &fb.ui_bold, "RECENT", dots_x, 10.0 * scale, 110.0 * scale, 8.4 * scale, [152, 156, 178, 220], TextAlign::Left, false);
            draw_form_dots(&mut pm, dots_x, 31.0 * scale, &ld.recent_results, 4.4 * scale, 3.6 * scale);

            // Opponent pill
            if let Some(ref opp) = opp_txt {
                let ox = fw - 134.0 * scale;
                fill_round_rect(&mut pm, ox, 10.0 * scale, 124.0 * scale, fh - 20.0 * scale, 7.0 * scale, [38, 18, 32, 238]);
                stroke_round_rect(&mut pm, ox, 10.0 * scale, 124.0 * scale, fh - 20.0 * scale, 7.0 * scale, 1.0, [242, 92, 146, 205]);
                draw_text(&mut pm, &fb.ui_bold, opp, ox + 6.0 * scale, 18.5 * scale, 112.0 * scale, 11.4 * scale, [255, 224, 236, 255], TextAlign::Center, false);
            }
            pm
        }
        // 4: Ladder Inline (ultra-compact single line pill — dots always stay cleanly inside bounds!)
        4 => {
            let line = if let Some(ref opp) = opp_txt {
                format!("#{} {}  ·  {} {elo_unit}  ·  {}% WR  ·  {}W  ·  {opp}", ld.rank, player, ld.elo, ld.winrate_pct, ld.streak)
            } else {
                format!("#{} {}  ·  {} {elo_unit}  ·  {}% WR  ·  {}M  ·  {}W", ld.rank, player, ld.elo, ld.winrate_pct, ld.matches, ld.streak)
            };
            let dot_count = ld.recent_results.len().min(10);
            let dot_r = 3.3 * scale;
            let dot_gap = 2.4 * scale;
            let dots_w = if dot_count == 0 {
                0.0
            } else {
                dot_count as f32 * (dot_r * 2.0) + (dot_count - 1) as f32 * dot_gap
            };
            let text_w = measure_text(&fb.ui_bold, &line, 12.5 * scale);
            let dots_pad = if dot_count > 0 { 12.0 * scale } else { 0.0 };
            let w = ((text_w + dots_w + dots_pad + 28.0 * scale).clamp(280.0 * scale, 680.0 * scale)).ceil() as u32;
            let h = (38.0 * scale).ceil() as u32;
            let mut pm = Pixmap::new(w, h).unwrap();
            let (fw, fh) = (w as f32, h as f32);
            fill_round_rect(&mut pm, 2.0, 2.0, fw - 4.0, fh - 4.0, fh * 0.45, [14, 15, 22, 236]);
            stroke_round_rect(&mut pm, 2.0, 2.0, fw - 4.0, fh - 4.0, fh * 0.45, 1.1 * scale, [96, 102, 130, 195]);
            let max_text_w = (fw - 28.0 * scale - dots_w - dots_pad).max(120.0 * scale);
            draw_text(&mut pm, &fb.ui_bold, &line, 14.0 * scale, 12.0 * scale, max_text_w, 12.5 * scale, [244, 246, 255, 255], TextAlign::Left, false);
            if dot_count > 0 {
                let dots_x = fw - 14.0 * scale - dots_w;
                draw_form_dots(&mut pm, dots_x, fh * 0.5, &ld.recent_results, dot_r, dot_gap);
            }
            pm
        }
        // 0: Clean Minimalist | 1: Charcoal Steel | 2: Soft Glass | 5: Ladder Slate
        theme => {
            let w = (384.0 * scale).ceil() as u32;
            let h = ((if opp_txt.is_some() { 116.0 } else { 94.0 }) * scale).ceil() as u32;
            let mut pm = Pixmap::new(w, h).unwrap();
            let (fw, fh) = (w as f32, h as f32);

            let (c0, c1, brd) = match theme {
                1 => ([34, 38, 46, 248], [20, 23, 28, 252], [116, 124, 140, 215]), // Charcoal Steel
                2 => ([34, 30, 54, 198], [16, 18, 30, 214], [186, 174, 248, 165]), // Soft Glass
                5 => ([20, 24, 34, 246], [12, 14, 22, 252], [86, 148, 246, 205]),  // Ladder Slate
                _ => ([16, 16, 20, 236], [10, 10, 14, 244], [62, 64, 76, 185]),    // Clean Minimalist
            };
            fill_linear_round_rect(&mut pm, 2.0, 2.0, fw - 4.0, fh - 4.0, 12.0 * scale, c0, c1, true);
            stroke_round_rect(&mut pm, 2.0, 2.0, fw - 4.0, fh - 4.0, 12.0 * scale, 1.2 * scale, brd);
            if theme == 2 {
                fill_round_rect(&mut pm, 10.0 * scale, 4.0 * scale, fw - 20.0 * scale, 14.0 * scale, 7.0 * scale, [255, 255, 255, 22]);
            }

            // Row 1: Rank badge + Player + ELO
            fill_round_rect(&mut pm, 12.0 * scale, 12.0 * scale, 54.0 * scale, 28.0 * scale, 7.0 * scale, [132, 86, 242, 238]);
            draw_text(&mut pm, num_font, &format!("#{}", ld.rank), 12.0 * scale, 17.5 * scale, 54.0 * scale, 16.5 * scale, [255, 255, 255, 255], TextAlign::Center, false);
            draw_text(&mut pm, &fb.ui_bold, player, 76.0 * scale, 16.0 * scale, 172.0 * scale, 16.5 * scale, [255, 255, 255, 255], TextAlign::Left, false);
            draw_text(&mut pm, num_font, &format!("{} {elo_unit}", ld.elo), fw - 128.0 * scale, 17.5 * scale, 114.0 * scale, 15.5 * scale, [122, 202, 255, 255], TextAlign::Right, false);

            // Row 2: Stats + 10 W/L form dots
            draw_text(&mut pm, &fb.ui_bold, &format!("{}% WR  ·  {}M  ·  {}W", ld.winrate_pct, ld.matches, ld.streak), 14.0 * scale, 52.0 * scale, 192.0 * scale, 11.2 * scale, [196, 200, 218, 240], TextAlign::Left, false);
            draw_form_dots(&mut pm, fw - 146.0 * scale, 58.0 * scale, &ld.recent_results, 4.2 * scale, 3.6 * scale);

            // Row 3: Optional opponent duel bar
            if let Some(ref opp) = opp_txt {
                fill_round_rect(&mut pm, 12.0 * scale, 78.0 * scale, fw - 24.0 * scale, 26.0 * scale, 7.0 * scale, [36, 18, 30, 232]);
                stroke_round_rect(&mut pm, 12.0 * scale, 78.0 * scale, fw - 24.0 * scale, 26.0 * scale, 7.0 * scale, 1.0, [242, 92, 146, 195]);
                draw_text(&mut pm, &fb.ui_bold, &format!("NEXT MATCH  ·  {opp}"), 20.0 * scale, 84.5 * scale, fw - 40.0 * scale, 11.2 * scale, [255, 224, 236, 255], TextAlign::Center, false);
            }
            pm
        }
    }
}
