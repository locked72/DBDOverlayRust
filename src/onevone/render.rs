use tiny_skia::{Color, FillRule, Paint, PathBuilder, Pixmap, Transform};

use crate::config::Config;
use crate::overlay::{
    draw_text, draw_text_outlined, fill_round_rect, fill_soft_scrim_pill, fonts, glass_plate,
    measure_text, stroke_round_rect, TextAlign,
};

use super::logic::{OneVOneLogic, OneVOneState};

#[derive(Debug, Clone, Copy)]
pub struct AccentDef {
    pub name: &'static str,
    pub c1: [u8; 3],
    pub c2: [u8; 3],
    pub rainbow: bool,
}

/// Exact 2×14 (28-swatch) glossy gradient accent palette (with Pride Rainbow at Row 2 Col 9 = index 22).
pub const PALETTE: &[AccentDef] = &[
    // Row 1 (0..13)
    AccentDef { name: "Королевский синий (Default)", c1: [24, 54, 128], c2: [44, 88, 178], rainbow: false },
    AccentDef { name: "Розовый (Bubblegum)", c1: [234, 88, 168], c2: [250, 146, 200], rainbow: false },
    AccentDef { name: "Кораллово-красный (Coral Red)", c1: [220, 62, 68], c2: [248, 114, 114], rainbow: false },
    AccentDef { name: "Мандарин (Tangerine)", c1: [238, 112, 18], c2: [252, 158, 66], rainbow: false },
    AccentDef { name: "Золотой (Gold)", c1: [204, 166, 56], c2: [242, 218, 120], rainbow: false },
    AccentDef { name: "Солнечно-жёлтый (Sunburst)", c1: [248, 206, 18], c2: [255, 232, 92], rainbow: false },
    AccentDef { name: "Изумруд (Emerald)", c1: [22, 174, 90], c2: [64, 216, 134], rainbow: false },
    AccentDef { name: "Лайм (Lime Mint)", c1: [54, 218, 86], c2: [124, 240, 138], rainbow: false },
    AccentDef { name: "Кобальт (Cobalt)", c1: [26, 78, 182], c2: [60, 128, 238], rainbow: false },
    AccentDef { name: "Лазурный (Sky Azure)", c1: [58, 146, 238], c2: [114, 188, 252], rainbow: false },
    AccentDef { name: "Ледяной циан (Cyan Ice)", c1: [64, 198, 238], c2: [136, 230, 255], rainbow: false },
    AccentDef { name: "Пурпурный (Royal Purple)", c1: [144, 64, 202], c2: [186, 112, 238], rainbow: false },
    AccentDef { name: "Лавандовый (Lavender)", c1: [166, 118, 214], c2: [206, 164, 238], rainbow: false },
    AccentDef { name: "Бронзовый янтарь (Bronze)", c1: [144, 88, 34], c2: [192, 132, 68], rainbow: false },
    // Row 2 (14..27)
    AccentDef { name: "Сталь (Slate Steel)", c1: [66, 82, 104], c2: [110, 128, 152], rainbow: false },
    AccentDef { name: "Серебро (Silver Chrome)", c1: [164, 170, 178], c2: [216, 222, 228], rainbow: false },
    AccentDef { name: "Персик (Peach Salmon)", c1: [236, 112, 94], c2: [252, 164, 148], rainbow: false },
    AccentDef { name: "Бирюза (Aqua Teal)", c1: [18, 176, 164], c2: [74, 222, 212], rainbow: false },
    AccentDef { name: "Индиго (Periwinkle)", c1: [90, 120, 236], c2: [146, 168, 252], rainbow: false },
    AccentDef { name: "Неон-фуксия (Magenta)", c1: [212, 74, 244], c2: [242, 138, 255], rainbow: false },
    AccentDef { name: "Морская мята (Seafoam)", c1: [26, 184, 130], c2: [84, 228, 178], rainbow: false },
    AccentDef { name: "Абрикос (Apricot)", c1: [242, 156, 88], c2: [254, 204, 148], rainbow: false },
    AccentDef { name: "Радуга (Pride Rainbow)", c1: [251, 122, 184], c2: [95, 173, 255], rainbow: true },
    AccentDef { name: "Пыльная роза (Dusty Rose)", c1: [134, 78, 94], c2: [174, 118, 134], rainbow: false },
    AccentDef { name: "Какао (Warm Cocoa)", c1: [138, 96, 74], c2: [178, 136, 114], rainbow: false },
    AccentDef { name: "Шалфей (Sage Forest)", c1: [84, 126, 102], c2: [124, 168, 142], rainbow: false },
    AccentDef { name: "Северная сталь (Nordic)", c1: [78, 108, 136], c2: [120, 152, 182], rainbow: false },
    AccentDef { name: "Сумеречный фиолет (Dusk)", c1: [112, 98, 148], c2: [154, 140, 192], rainbow: false },
];

pub const PRIDE_STOPS: [(f32, [u8; 3]); 6] = [
    (0.00, [228, 3, 3]),
    (0.20, [255, 140, 0]),
    (0.40, [255, 237, 0]),
    (0.60, [0, 180, 68]),
    (0.80, [36, 114, 242]),
    (1.00, [148, 56, 212]),
];

pub fn accent(idx: usize) -> AccentDef {
    PALETTE[idx.min(PALETTE.len() - 1)]
}

#[inline]
fn timer_base_width(cfg: &Config) -> f32 {
    if cfg.ui_theme.is_quiet() {
        if cfg.timer_style == 1 {
            504.0
        } else {
            620.0
        }
    } else {
        560.0
    }
}

/// Computes the effective 1v1 timer rendering scale, fitting cleanly within `max_width` when
/// provided so enlarged overlays never clip past narrower game displays while leaving
/// `cfg.timer.scale` untouched.
pub fn effective_timer_scale(cfg: &Config, max_width: Option<i32>) -> f32 {
    let configured = (cfg.timer.scale as f32 / 100.0).clamp(0.5, 2.0);
    let Some(avail_w) = max_width.filter(|&w| w > 0) else {
        return configured;
    };
    let base_w = timer_base_width(cfg);
    if (base_w * configured).ceil() as i32 <= avail_w {
        return configured;
    }
    let fit_scale = ((avail_w as f32 - 0.5).max(16.0) / base_w).max(0.25);
    configured.min(fit_scale)
}

/// Crisp, flat modern dark 1v1 Timer renderer (large legible names & digits, ZERO Liquid Glass / blur!)
pub fn render_timer_overlay(cfg: &Config, logic: &OneVOneLogic) -> Pixmap {
    render_timer_overlay_for_width(cfg, logic, None)
}

/// Renders the 1v1 Timer overlay while capping the effective rendering scale against `max_width`
/// (e.g. active game client width) before allocating the pixmap, without mutating `cfg.timer.scale`.
pub fn render_timer_overlay_for_width(
    cfg: &Config,
    logic: &OneVOneLogic,
    max_width: Option<i32>,
) -> Pixmap {
    let scale = effective_timer_scale(cfg, max_width);
    if cfg.ui_theme.is_quiet() {
        return render_quiet_timer_overlay(cfg, logic, scale);
    }

    let base_w = 560.0f32;
    let base_h = if cfg.timer_style == 1 { 108.0 } else { 114.0 };
    let w = (base_w * scale).ceil() as u32;
    let h = (base_h * scale).ceil() as u32;
    let mut pm = Pixmap::new(w.max(16), h.max(16)).unwrap();

    let acc = accent(cfg.accent_index);
    let (times, warn) = logic.shown();
    let fb = fonts();
    let digit_font = if cfg.use_square_font || cfg.timer_style == 1 {
        &fb.square
    } else {
        &fb.ui_bold
    };

    let s = |v: f32| v * scale;
    let glass = cfg.ui_theme.is_glass();
    let radius = if glass { 15.0 } else { 10.0 };

    if glass {
        glass_plate(&mut pm, s(1.0), s(1.0), s(base_w - 2.0), s(base_h - 2.0), s(radius));
    } else {
        fill_round_rect(&mut pm, s(1.0), s(1.0), s(base_w - 2.0), s(base_h - 2.0), s(radius), [14, 16, 22, 238]);
        stroke_round_rect(&mut pm, s(1.0), s(1.0), s(base_w - 2.0), s(base_h - 2.0), s(radius), s(1.5), [44, 50, 66, 255]);
        fill_round_rect(&mut pm, s(14.0), s(1.5), s(base_w - 28.0), s(3.0), s(1.5), [acc.c1[0], acc.c1[1], acc.c1[2], 255]);
    }

    // Center score column
    let score_x = s(221.0);
    let score_w = s(118.0);
    if glass {
        for edge in [score_x, score_x + score_w] {
            fill_round_rect(&mut pm, edge, s(11.0), s(1.0), s(base_h - 22.0), s(0.5), [211, 224, 255, 52]);
        }
    } else {
        fill_round_rect(&mut pm, score_x, s(11.0), score_w, s(base_h - 22.0), s(8.0), [22, 26, 36, 255]);
        stroke_round_rect(&mut pm, score_x, s(11.0), score_w, s(base_h - 22.0), s(8.0), s(1.0), [52, 58, 76, 255]);
    }

    let score_txt = format!("{} : {}", logic.score[0], logic.score[1]);
    draw_text(&mut pm, digit_font, &score_txt, score_x, s(17.0), score_w, s(38.0), [245, 247, 252, 255], TextAlign::Center, true);

    let (badge_txt, badge_col) = match logic.state {
        OneVOneState::Running => (cfg.ui_lang.t("ИДЁТ", "LIVE"), [16, 185, 129, 255]),
        OneVOneState::Armed => (cfg.ui_lang.t("ВЗВЕДЁН", "ARMED"), [245, 158, 11, 255]),
        OneVOneState::Paused => (cfg.ui_lang.t("ПАУЗА", "PAUSED"), [234, 179, 8, 255]),
        OneVOneState::Idle => (cfg.ui_lang.t("ГОТОВ", "READY"), [140, 150, 170, 255]),
    };
    fill_round_rect(&mut pm, score_x + s(14.0), s(base_h - 36.0), score_w - s(28.0), s(20.0), s(5.0), [badge_col[0], badge_col[1], badge_col[2], 45]);
    draw_text(&mut pm, &fb.ui_bold, badge_txt, score_x, s(base_h - 33.5), score_w, s(13.5), badge_col, TextAlign::Center, false);

    // Player 1 (Left) & Player 2 (Right) — generous width for big bold names & 40px digits!
    let sides = [
        (0usize, s(11.0), s(202.0), &cfg.player1),
        (1usize, s(347.0), s(202.0), &cfg.player2),
    ];

    for (idx, sx, sw, name) in sides {
        let is_selected = logic.survivor == idx;
        let is_active = is_selected && matches!(logic.state, OneVOneState::Running | OneVOneState::Armed | OneVOneState::Paused);
        let card_bg = if is_active {
            [24, 29, 42, 255]
        } else if is_selected {
            [20, 24, 34, 255]
        } else {
            [18, 21, 29, 255]
        };
        let border_col = if is_active {
            match warn {
                3 => [16, 185, 129, 255],
                2 => [239, 68, 68, 255],
                1 => [249, 115, 22, 255],
                _ => [acc.c1[0], acc.c1[1], acc.c1[2], 255],
            }
        } else if is_selected {
            // Subtle accent outline in Idle so Swap (F4) gives immediate visual feedback!
            [acc.c1[0], acc.c1[1], acc.c1[2], 145]
        } else {
            [36, 41, 56, 255]
        };

        if glass {
            if is_selected {
                let tint = [border_col[0], border_col[1], border_col[2], 34];
                fill_round_rect(&mut pm, sx, s(11.0), sw, s(base_h - 22.0), s(10.0), tint);
                fill_round_rect(&mut pm, sx + s(14.0), s(10.0), sw - s(28.0), s(1.5), s(1.0), border_col);
            }
        } else {
            fill_round_rect(&mut pm, sx, s(11.0), sw, s(base_h - 22.0), s(8.0), card_bg);
            stroke_round_rect(&mut pm, sx, s(11.0), sw, s(base_h - 22.0), s(8.0), if is_active { s(1.8) } else { s(1.0) }, border_col);
        }

        let name_col = if is_active { [248, 250, 255, 255] } else { [186, 194, 212, 255] };
        draw_text(&mut pm, &fb.ui_bold, &name.to_uppercase(), sx + s(8.0), s(16.0), sw - s(16.0), s(18.5), name_col, TextAlign::Center, false);

        let time_col = if is_active {
            match warn {
                3 => [52, 211, 153, 255],
                2 => [248, 113, 113, 255],
                1 => [251, 146, 60, 255],
                _ => [255, 255, 255, 255],
            }
        } else {
            [225, 230, 242, 255]
        };

        let t_str = OneVOneLogic::format_time(times[idx], cfg.timer_show_ms);
        draw_text(&mut pm, digit_font, &t_str, sx + s(4.0), s(44.0), sw - s(8.0), s(40.0), time_col, TextAlign::Center, true);
    }

    if cfg.edit_mode {
        stroke_round_rect(&mut pm, s(1.0), s(1.0), s(base_w - 2.0), s(base_h - 2.0), s(radius), s(2.0), [245, 158, 11, 255]);
    }
    pm
}

/// Frameless Quiet Graphite 1v1 Timer:
/// - Style 0: clean horizontal `[P1 1:12.45]  1 : 0  [0:00.00 P2]` with subtle 2px active underline
/// - Style 1 (`Digital Banner`): ultra-compact single-line competitive strip
fn render_quiet_timer_overlay(cfg: &Config, logic: &OneVOneLogic, scale: f32) -> Pixmap {
    let compact = cfg.timer_style == 1;
    let base_w = if compact { 504.0_f32 } else { 620.0_f32 };
    let base_h = if compact { 58.0_f32 } else { 76.0_f32 };
    let w = (base_w * scale).ceil() as u32;
    let h = (base_h * scale).ceil() as u32;
    let mut pm = Pixmap::new(w.max(16), h.max(16)).unwrap();
    let s = |v: f32| v * scale;

    let (times, warn) = logic.shown();
    let fb = fonts();
    let digit_font = if cfg.use_square_font { &fb.square } else { &fb.ui_bold };
    let out_col = [8, 8, 10, 238];

    let center_x = s(base_w * 0.5);
    let score_txt = format!("{} : {}", logic.score[0], logic.score[1]);
    let score_px = s(if compact { 18.0 } else { 22.0 });
    let score_w = (measure_text(&fb.ui_bold, &score_txt, score_px) + s(20.0))
        .max(s(if compact { 68.0 } else { 86.0 }))
        .min(s(132.0));
    let score_y = s(if compact { 20.5 } else { 25.0 });
    let time_px = s(if compact { 25.5 } else { 33.5 });
    let name_px = s(if compact { 14.2 } else { 16.2 });
    let time_y = s(if compact { 13.5 } else { 16.5 });
    let name_y = s(if compact { 21.0 } else { 26.5 });
    let gap_name_time = s(if compact { 9.0 } else { 11.0 });
    let side_gap = s(if compact { 10.0 } else { 14.0 });
    let outer_pad = s(if compact { 18.0 } else { 20.0 });
    let underline_y = s(if compact { 45.5 } else { 57.5 });
    let underline_h = s(if compact { 2.2 } else { 2.6 }).max(1.8);

    // Pre-measure both player sides so the soft scrim hugs the exact content width symmetrically!
    let side_avail = (center_x - score_w * 0.5 - side_gap - outer_pad).max(s(80.0));
    let mut side_geom: [(String, f32, f32, f32); 2] = Default::default();
    let mut min_content_x = center_x - score_w * 0.5;
    let mut max_content_x = center_x + score_w * 0.5;
    for idx in 0..2 {
        let name = if idx == 0 { cfg.player1.trim() } else { cfg.player2.trim() };
        let t_str = OneVOneLogic::format_time(times[idx], cfg.timer_show_ms);
        let tw = measure_text(digit_font, &t_str, time_px);
        let max_name_w = (side_avail - tw - gap_name_time).max(0.0);
        let nw = if name.is_empty() || max_name_w < s(16.0) {
            0.0
        } else {
            measure_text(&fb.ui_bold, name, name_px).min(max_name_w)
        };
        let extra_name = if nw > 0.0 { gap_name_time + nw } else { 0.0 };
        if idx == 0 {
            let right_edge = center_x - score_w * 0.5 - side_gap;
            min_content_x = min_content_x.min(right_edge - tw - extra_name);
        } else {
            let left_edge = center_x + score_w * 0.5 + side_gap;
            max_content_x = max_content_x.max(left_edge + tw + extra_name);
        }
        side_geom[idx] = (t_str, tw, max_name_w, nw);
    }

    // Soft feathered local dark scrim snugly hugging `[P1 1:12.45  1 : 0  0:00.00 P2]`
    let scrim_pad = s(if compact { 20.0 } else { 26.0 });
    let scrim_x = (min_content_x - scrim_pad).max(s(2.0));
    let scrim_r = (max_content_x + scrim_pad).min(s(base_w - 2.0));
    fill_soft_scrim_pill(
        &mut pm,
        scrim_x,
        s(2.0),
        (scrim_r - scrim_x).max(s(96.0)),
        s(base_h - 4.0),
        s(if compact { 16.0 } else { 22.0 }),
        168,
    );

    draw_text_outlined(
        &mut pm,
        &fb.ui_bold,
        &score_txt,
        center_x - score_w * 0.5,
        score_y,
        score_w,
        score_px,
        [194, 200, 210, 248],
        out_col,
        TextAlign::Center,
    );

    // Subtle status indicator dot centered above score only while live/armed/paused (no loud green pill)
    let state_dot = match logic.state {
        OneVOneState::Running => Some([84, 206, 146, 255]),
        OneVOneState::Armed | OneVOneState::Paused => Some([224, 172, 82, 255]),
        OneVOneState::Idle => None,
    };
    if let Some(dc) = state_dot {
        let dr = s(if compact { 2.6 } else { 3.2 });
        let dy = s(if compact { 11.5 } else { 15.0 });
        if let Some(outer) = PathBuilder::from_circle(center_x, dy, dr + 1.0) {
            let mut p = Paint::default();
            p.set_color(Color::from_rgba8(8, 8, 10, 225));
            p.anti_alias = true;
            pm.fill_path(&outer, &p, FillRule::Winding, Transform::identity(), None);
        }
        if let Some(inner) = PathBuilder::from_circle(center_x, dy, dr) {
            let mut p = Paint::default();
            p.set_color(Color::from_rgba8(dc[0], dc[1], dc[2], dc[3]));
            p.anti_alias = true;
            pm.fill_path(&inner, &p, FillRule::Winding, Transform::identity(), None);
        }
    }

    let active_accent = |is_running_side: bool| -> [u8; 4] {
        if is_running_side {
            match warn {
                3 => [78, 196, 139, 255],
                2 => [240, 122, 128, 255],
                1 => [224, 172, 82, 255],
                _ => [230, 232, 236, 255], // matte titanium
            }
        } else {
            [230, 232, 236, 150]
        }
    };

    for idx in 0..2 {
        let is_selected = logic.survivor == idx;
        let is_active = is_selected
            && matches!(logic.state, OneVOneState::Running | OneVOneState::Armed | OneVOneState::Paused);
        let name = if idx == 0 { cfg.player1.trim() } else { cfg.player2.trim() };
        let (ref t_str, tw, max_name_w, nw) = side_geom[idx];

        let time_col = if is_active {
            match warn {
                3 => [102, 214, 158, 255],
                2 => [244, 136, 140, 255],
                1 => [234, 184, 96, 255],
                _ => [237, 239, 242, 255],
            }
        } else if is_selected {
            [237, 239, 242, 245]
        } else {
            [188, 194, 204, 218]
        };
        let name_col = if is_selected {
            [186, 192, 202, 245]
        } else {
            [154, 160, 170, 210]
        };

        let (block_x0, block_x1) = if idx == 0 {
            // Left side (P1): right-aligned toward center -> `[P1  1:12.45]`
            let right_edge = center_x - score_w * 0.5 - side_gap;
            let time_x = right_edge - tw;
            let name_left = if nw > 0.0 {
                let name_box_x = time_x - gap_name_time - max_name_w;
                draw_text_outlined(&mut pm, &fb.ui_bold, name, name_box_x, name_y, max_name_w, name_px, name_col, out_col, TextAlign::Right);
                time_x - gap_name_time - nw
            } else {
                time_x
            };
            draw_text_outlined(&mut pm, digit_font, t_str, time_x, time_y, tw + s(4.0), time_px, time_col, out_col, TextAlign::Left);
            (name_left, right_edge)
        } else {
            // Right side (P2): left-aligned away from center -> `[0:00.00  P2]`
            let left_edge = center_x + score_w * 0.5 + side_gap;
            draw_text_outlined(&mut pm, digit_font, t_str, left_edge, time_y, tw + s(4.0), time_px, time_col, out_col, TextAlign::Left);
            let block_right = if nw > 0.0 {
                let name_x = left_edge + tw + gap_name_time;
                draw_text_outlined(&mut pm, &fb.ui_bold, name, name_x, name_y, max_name_w, name_px, name_col, out_col, TextAlign::Left);
                name_x + nw
            } else {
                left_edge + tw
            };
            (left_edge, block_right)
        };

        if is_selected {
            let line_col = active_accent(is_active);
            let uw = (block_x1 - block_x0).max(s(24.0));
            fill_round_rect(&mut pm, block_x0 - 1.0, underline_y - 1.0, uw + 2.0, underline_h + 2.0, s(1.5), [8, 8, 10, 210]);
            fill_round_rect(&mut pm, block_x0, underline_y, uw, underline_h, s(1.0), line_col);
        }
    }

    if cfg.edit_mode {
        stroke_round_rect(&mut pm, s(1.0), s(1.0), s(base_w - 2.0), s(base_h - 2.0), s(10.0), s(1.8), [224, 172, 82, 235]);
    }
    pm
}

#[cfg(test)]
mod width_cap_tests {
    use super::*;
    use crate::config::UiTheme;

    #[test]
    fn quiet_graphite_1v1_timer_caps_effective_scale_on_1024x768_without_mutating_config() {
        // Reproduces Astra #9: 1024x768 display, standard Quiet Graphite timer at 180% scale,
        // milliseconds enabled, and a long second-player name.
        let mut cfg = Config {
            ui_theme: UiTheme::QuietGraphite,
            timer_style: 0,
            timer_show_ms: true,
            player1: "SurvivorAlpha".into(),
            player2: "VeryLongSecondPlayerName".into(),
            ..Default::default()
        };
        cfg.timer.scale = 180;
        let mut logic = OneVOneLogic::sample_preview(72.45, [2, 1]);
        logic.survivor = 1;
        logic.state = OneVOneState::Running;

        // Uncapped (e.g. 1920x1080): keeps full 180% width (1116px)
        let pm_1080 = render_timer_overlay_for_width(&cfg, &logic, Some(1920));
        assert_eq!(pm_1080.width(), 1116);
        assert_eq!(cfg.timer.scale, 180);

        // Narrow display (1024x768): caps effective scale before pixmap allocation so width <= 1024,
        // preserving cfg.timer.scale = 180 and keeping rendered pixels strictly inside [0, 1024).
        let pm_1024 = render_timer_overlay_for_width(&cfg, &logic, Some(1024));
        assert!(
            pm_1024.width() <= 1024,
            "1024x768 Quiet Graphite timer must fit within 1024px width, got {}px",
            pm_1024.width()
        );
        assert!(
            pm_1024.width() >= 960,
            "1024x768 capped timer should still use nearly full available width (got {}px)",
            pm_1024.width()
        );
        assert_eq!(cfg.timer.scale, 180, "configured user scale must never be mutated");
        assert!(
            effective_timer_scale(&cfg, Some(1024)) < 1.8,
            "effective scale must be capped below 1.8 on 1024px width"
        );

        // Verify right-edge pixels of the pixmap do not suffer hard clipping (outer padding stays transparent
        // at the rightmost column while P2 content sits visibly inside).
        let w = pm_1024.width() as usize;
        let h = pm_1024.height() as usize;
        let right_col_max_a = (0..h)
            .map(|y| pm_1024.data()[(y * w + (w - 1)) * 4 + 3])
            .max()
            .unwrap_or(0);
        assert!(
            right_col_max_a < 200,
            "rightmost column should remain feathered/unclipped (max_a={right_col_max_a})"
        );

        // Stress case: square font + double-digit score + 59:59.99 + long P1 & P2 names on 1024x768 @ 180%
        let mut cfg_sq = cfg.clone();
        cfg_sq.use_square_font = true;
        let mut logic_sq = OneVOneLogic::sample_preview(3599.99, [12, 11]);
        logic_sq.rounds = vec![
            crate::onevone::logic::ChaseRound { survivor: 0, seconds: 3599.99 },
            crate::onevone::logic::ChaseRound { survivor: 1, seconds: 3599.99 },
        ];
        logic_sq.survivor = 1;
        logic_sq.state = OneVOneState::Idle;
        let pm_sq = render_timer_overlay_for_width(&cfg_sq, &logic_sq, Some(1024));
        assert!(pm_sq.width() <= 1024);
        let sw = pm_sq.width() as usize;
        let sh = pm_sq.height() as usize;
        let sq_left_max_a = (0..sh)
            .map(|y| pm_sq.data()[(y * sw) * 4 + 3])
            .max()
            .unwrap_or(0);
        let sq_right_max_a = (0..sh)
            .map(|y| pm_sq.data()[(y * sw + (sw - 1)) * 4 + 3])
            .max()
            .unwrap_or(0);
        assert!(
            sq_left_max_a < 200 && sq_right_max_a < 200,
            "square-font 59:59.99 1024x768 timer must not clip left/right edges (left={sq_left_max_a}, right={sq_right_max_a})"
        );

        // Compact Digital Banner + square font + 59:59.99 + [12, 11] on 1024x768 @ 180%
        let mut cfg_compact_sq = cfg_sq.clone();
        cfg_compact_sq.timer_style = 1;
        let pm_compact_sq = render_timer_overlay_for_width(&cfg_compact_sq, &logic_sq, Some(1024));
        assert!(pm_compact_sq.width() <= 1024);
        let cw = pm_compact_sq.width() as usize;
        let ch = pm_compact_sq.height() as usize;
        let c_left_max_a = (0..ch)
            .map(|y| pm_compact_sq.data()[(y * cw) * 4 + 3])
            .max()
            .unwrap_or(0);
        let c_right_max_a = (0..ch)
            .map(|y| pm_compact_sq.data()[(y * cw + (cw - 1)) * 4 + 3])
            .max()
            .unwrap_or(0);
        assert!(
            c_left_max_a < 200 && c_right_max_a < 200,
            "compact square-font 59:59.99 1024x768 timer must not clip edges (left={c_left_max_a}, right={c_right_max_a})"
        );

        // Export visual QA render of the 1024x768@180% capped timer over dark Midwich & bright Ormond backdrops
        let mut qa_img = image::RgbaImage::new(1024, pm_1024.height() * 2 + 48);
        let mid_y = qa_img.height() / 2;
        for (x, y, px) in qa_img.enumerate_pixels_mut() {
            let _ = x;
            *px = if y < mid_y {
                image::Rgba([20, 23, 25, 255])
            } else {
                image::Rgba([244, 247, 252, 255])
            };
        }
        let blend = |dst: &mut image::RgbaImage, src: &Pixmap, ox: i32, oy: i32| {
            let dw = dst.width() as i32;
            let dh = dst.height() as i32;
            let sw = src.width() as i32;
            let sh = src.height() as i32;
            for sy in 0..sh {
                let dy = oy + sy;
                if dy < 0 || dy >= dh {
                    continue;
                }
                for sx in 0..sw {
                    let dx = ox + sx;
                    if dx < 0 || dx >= dw {
                        continue;
                    }
                    let si = ((sy * sw + sx) * 4) as usize;
                    let sa = u32::from(src.data()[si + 3]);
                    if sa == 0 {
                        continue;
                    }
                    let inv = 255 - sa;
                    let p = dst.get_pixel_mut(dx as u32, dy as u32);
                    p.0[0] = (u32::from(src.data()[si]) + (u32::from(p.0[0]) * inv + 127) / 255).min(255) as u8;
                    p.0[1] = (u32::from(src.data()[si + 1]) + (u32::from(p.0[1]) * inv + 127) / 255).min(255) as u8;
                    p.0[2] = (u32::from(src.data()[si + 2]) + (u32::from(p.0[2]) * inv + 127) / 255).min(255) as u8;
                    p.0[3] = 255;
                }
            }
        };
        let ox = ((1024 - pm_1024.width() as i32) / 2).max(0);
        blend(&mut qa_img, &pm_1024, ox, 12);
        blend(&mut qa_img, &pm_1024, ox, mid_y as i32 + 12);
        let qa_dir = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("target/qa/quiet-graphite");
        let _ = std::fs::create_dir_all(&qa_dir);
        let _ = qa_img.save(qa_dir.join("timer_1v1_1024x768_180pct.png"));
    }
}
