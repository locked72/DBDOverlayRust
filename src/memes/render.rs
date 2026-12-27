use tiny_skia::{Color, FillRule, Paint, PathBuilder, Pixmap, Transform};

use crate::config::Config;
use crate::onevone::{accent, fill_accent_rect, OneVOneLogic};
use crate::overlay::{
    draw_text, draw_text_outlined, fill_round_rect, fill_soft_scrim_pill, fonts, glass_plate,
    measure_text, stroke_round_rect, TextAlign,
};

use super::timer::{ChaseBreakdown, ChaseTimerState};

const QUIET_PABLO_W: f32 = 320.0;
const QUIET_PABLO_H_COMPACT: f32 = 46.0;
const QUIET_PABLO_H_SUBLINE: f32 = 66.0;

fn quiet_pablo_subline(cfg: &Config, ct: &ChaseTimerState) -> Option<String> {
    let lang = cfg.ui_lang;
    let fmt_short = |sec: f64| OneVOneLogic::format_time(sec, false);
    let fmt_split = |sec: f64| OneVOneLogic::format_time(sec, cfg.timer_show_ms);

    let mut parts: Vec<String> = Vec::new();
    if !ct.running {
        if let Some(bd) = ct.last_result.breakdown {
            match bd {
                ChaseBreakdown::FirstHit { before_sec, after_sec } => {
                    parts.push(if lang.is_en() {
                        format!("1st hit {}", fmt_split(before_sec))
                    } else {
                        format!("1-й хит {}", fmt_split(before_sec))
                    });
                    if ct.history.len() <= 1 {
                        parts.push(if lang.is_en() {
                            format!("after {}", fmt_split(after_sec))
                        } else {
                            format!("после {}", fmt_split(after_sec))
                        });
                    }
                }
                ChaseBreakdown::Down => {
                    parts.push(if lang.is_en() {
                        format!("to down {}", fmt_split(ct.last_result.total_sec))
                    } else {
                        format!("до падения {}", fmt_split(ct.last_result.total_sec))
                    });
                }
            }
        }
    }
    let skip_n = usize::from(!ct.running);
    let prior: Vec<String> = ct
        .history
        .iter()
        .skip(skip_n)
        .take(2)
        .map(|r| fmt_short(r.total_sec))
        .collect();
    if !prior.is_empty() {
        let prefix = lang.t("пред.", "prev");
        parts.push(format!("{prefix} {}", prior.join(" · ")));
    }
    (!parts.is_empty()).then(|| parts.join(" · "))
}

fn fill_dot(pm: &mut Pixmap, cx: f32, cy: f32, r: f32, fill: [u8; 4], outline: [u8; 4]) {
    if let Some(outer) = PathBuilder::from_circle(cx, cy, r + 1.1) {
        let mut p = Paint::default();
        p.set_color(Color::from_rgba8(outline[0], outline[1], outline[2], outline[3]));
        p.anti_alias = true;
        pm.fill_path(&outer, &p, FillRule::Winding, Transform::identity(), None);
    }
    if let Some(inner) = PathBuilder::from_circle(cx, cy, r) {
        let mut p = Paint::default();
        p.set_color(Color::from_rgba8(fill[0], fill[1], fill[2], fill[3]));
        p.anti_alias = true;
        pm.fill_path(&inner, &p, FillRule::Winding, Transform::identity(), None);
    }
}

/// Renders the static card backdrop, headers, breakdown, and 3-chase history of the Pablo overlay
/// (everything except the live `t_str` digits) so 20 Hz chase updates only rasterize 1 text draw!
#[cfg(test)]
pub fn render_chase_timer_backdrop(cfg: &Config, ct: &ChaseTimerState) -> Pixmap {
    render_chase_timer_backdrop_ex(cfg, ct, cfg.edit_mode)
}

/// Preview-aware variant so HUD Editor / Move HUD / Settings preview always render Pablo at full clarity.
pub fn render_chase_timer_backdrop_ex(cfg: &Config, ct: &ChaseTimerState, preview: bool) -> Pixmap {
    let scale = (cfg.chase_timer.scale as f32 / 100.0).clamp(0.5, 2.0);
    let s = |v: f32| v * scale;

    if cfg.ui_theme.is_quiet() {
        let subline = quiet_pablo_subline(cfg, ct);
        let base_w = QUIET_PABLO_W;
        let base_h = if subline.is_some() { QUIET_PABLO_H_SUBLINE } else { QUIET_PABLO_H_COMPACT };
        let w = (base_w * scale).ceil() as u32;
        let h = (base_h * scale).ceil() as u32;
        let mut pm = Pixmap::new(w.max(16), h.max(16)).unwrap();

        let dimmed = cfg.pablo_dim_idle && !ct.running && !preview;
        let scrim_alpha = if dimmed { 92 } else { 154 };
        if let Some(ref sub) = subline {
            let fb = fonts();
            let max_sub_w = s(base_w - 36.0);
            let mut sub_px = s(11.6);
            let nat_w = measure_text(&fb.ui_regular, sub, sub_px);
            if nat_w > max_sub_w && nat_w > 0.0 {
                sub_px = (sub_px * ((max_sub_w - s(2.0)).max(1.0) / nat_w)).max(s(9.0));
            }
            let pill_w = (measure_text(&fb.ui_regular, sub, sub_px) + s(56.0))
                .clamp(s(176.0), s(base_w - 8.0));
            let pill_x = (s(base_w) - pill_w) * 0.5;
            fill_soft_scrim_pill(&mut pm, pill_x, s(2.0), pill_w, s(base_h - 4.0), s(18.0), scrim_alpha);
            let sub_col = if dimmed { [186, 192, 200, 165] } else { [202, 208, 218, 240] };
            let out_col = [8, 8, 10, if dimmed { 150 } else { 228 }];
            draw_text_outlined(
                &mut pm,
                &fb.ui_regular,
                sub,
                s(18.0),
                s(41.5),
                max_sub_w,
                sub_px,
                sub_col,
                out_col,
                TextAlign::Center,
            );
        } else {
            let pill_w = s(184.0);
            let pill_x = (s(base_w) - pill_w) * 0.5;
            fill_soft_scrim_pill(&mut pm, pill_x, s(2.0), pill_w, s(base_h - 4.0), s(16.0), scrim_alpha);
        }

        if cfg.edit_mode {
            stroke_round_rect(
                &mut pm,
                s(1.0),
                s(1.0),
                s(base_w - 2.0),
                s(base_h - 2.0),
                s(10.0),
                s(1.8),
                [224, 172, 82, 235],
            );
        }
        return pm;
    }

    let base_w = 430.0f32;
    let base_h = 114.0f32;
    let w = (base_w * scale).ceil() as u32;
    let h = (base_h * scale).ceil() as u32;
    let mut pm = Pixmap::new(w.max(16), h.max(16)).unwrap();

    let acc = accent(cfg.accent_index);
    let fb = fonts();
    let digit_font = if cfg.use_square_font { &fb.square } else { &fb.ui_bold };
    let glass = cfg.ui_theme.is_glass();
    let ot = cfg.ui_theme.is_overlay_tools();
    let radius = if glass { 15.0 } else if ot { 12.0 } else { 10.0 };

    if glass {
        glass_plate(&mut pm, s(1.0), s(1.0), s(base_w - 2.0), s(base_h - 2.0), s(radius));
    } else if ot {
        fill_round_rect(&mut pm, s(1.0), s(1.0), s(base_w - 2.0), s(base_h - 2.0), s(radius), [13, 13, 17, 246]);
        let outer_brd = if ct.running { [52, 199, 89, 220] } else { [42, 42, 50, 255] };
        stroke_round_rect(&mut pm, s(1.0), s(1.0), s(base_w - 2.0), s(base_h - 2.0), s(radius), s(1.2), outer_brd);
        if ct.running {
            fill_round_rect(&mut pm, s(14.0), s(1.5), s(base_w - 28.0), s(3.0), s(1.5), [52, 199, 89, 255]);
        } else {
            fill_accent_rect(&mut pm, s(14.0), s(1.5), s(base_w - 28.0), s(3.0), s(1.5), acc, 245);
        }
    } else {
        fill_round_rect(&mut pm, s(1.0), s(1.0), s(base_w - 2.0), s(base_h - 2.0), s(radius), [14, 16, 22, 238]);
        stroke_round_rect(&mut pm, s(1.0), s(1.0), s(base_w - 2.0), s(base_h - 2.0), s(radius), s(1.5), [44, 50, 66, 255]);
        let top_bar_col = if ct.running { [16, 185, 129, 255] } else { [acc.c1[0], acc.c1[1], acc.c1[2], 255] };
        fill_round_rect(&mut pm, s(14.0), s(1.5), s(base_w - 28.0), s(3.0), s(1.5), top_bar_col);
    }

    // LEFT: Single Live Chase Timer Card
    let lx = s(11.0);
    let lw = s(248.0);
    let card_h = s(base_h - 22.0);
    if ot {
        let left_bg = if ct.running { [15, 22, 18, 250] } else { [20, 20, 24, 250] };
        let left_border = if ct.running { [44, 138, 72, 240] } else { [36, 36, 44, 255] };
        fill_round_rect(&mut pm, lx, s(11.0), lw, card_h, s(9.0), left_bg);
        stroke_round_rect(&mut pm, lx, s(11.0), lw, card_h, s(9.0), if ct.running { s(1.4) } else { s(1.0) }, left_border);
    } else if !glass {
        let left_bg = if ct.running { [22, 30, 38, 255] } else { [19, 22, 30, 255] };
        let left_border = if ct.running { [16, 185, 129, 255] } else { [42, 48, 64, 255] };
        fill_round_rect(&mut pm, lx, s(11.0), lw, card_h, s(8.0), left_bg);
        stroke_round_rect(&mut pm, lx, s(11.0), lw, card_h, s(8.0), if ct.running { s(1.8) } else { s(1.0) }, left_border);
    }

    let chase_title = match (cfg.ui_lang, glass) {
        (crate::config::UiLang::Ru, true) => "Погоня",
        (crate::config::UiLang::Ru, false) => "ПОГОНЯ",
        (crate::config::UiLang::En, true) => "Chase",
        (crate::config::UiLang::En, false) => "CHASE",
    };
    let title_col = if ot { [176, 176, 188, 255] } else { [186, 194, 212, 255] };
    draw_text(&mut pm, &fb.ui_bold, chase_title, lx + s(14.0), s(17.0), s(120.0), s(15.5), title_col, TextAlign::Left, false);

    let (badge_txt, badge_col, badge_bg) = if ct.running {
        (
            cfg.ui_lang.t("ИДЁТ", "LIVE"),
            if glass {
                [159, 221, 197, 255]
            } else if ot {
                [74, 222, 128, 255]
            } else {
                [16, 185, 129, 255]
            },
            if ot { [14, 28, 19, 245] } else { [16, 185, 129, 45] },
        )
    } else {
        (
            cfg.ui_lang.t("ЖДЁТ", "IDLE"),
            if ot { [126, 126, 138, 255] } else { [135, 145, 165, 255] },
            if ot { [28, 28, 34, 245] } else { [135, 145, 165, 45] },
        )
    };
    let bx = lx + lw - s(66.0);
    fill_round_rect(&mut pm, bx, s(16.0), s(54.0), s(20.0), s(5.0), badge_bg);
    if ot {
        stroke_round_rect(
            &mut pm,
            bx,
            s(16.0),
            s(54.0),
            s(20.0),
            s(5.0),
            s(1.0),
            if ct.running { [25, 86, 48, 240] } else { [46, 46, 56, 235] },
        );
    }
    draw_text(&mut pm, &fb.ui_bold, badge_txt, bx, s(18.5), s(54.0), s(13.0), badge_col, TextAlign::Center, false);

    if let Some(label) = ct.last_breakdown_label_lang(cfg.timer_show_ms, cfg.ui_lang) {
        let max_label_w = lw - s(12.0);
        let mut label_px = s(13.0);
        let natural_w = measure_text(&fb.ui_bold, &label, label_px);
        if natural_w > max_label_w && natural_w > 0.0 {
            // Shrink slightly when milliseconds are shown so "После удара 0:17.00" is never ellipsized.
            label_px = (label_px * ((max_label_w - s(2.0)).max(1.0) / natural_w)).max(s(9.5));
        }
        draw_text(
            &mut pm,
            &fb.ui_bold,
            &label,
            lx + s(6.0),
            s(80.0),
            max_label_w,
            label_px,
            if ot { [198, 198, 212, 255] } else { [202, 214, 233, 255] },
            TextAlign::Center,
            false,
        );
    }

    // RIGHT: Recent 3 Chases History Card
    let rx = s(267.0);
    let rw = s(152.0);
    if glass {
        fill_round_rect(&mut pm, rx, s(11.0), s(1.0), card_h, s(0.5), [211, 224, 255, 52]);
    } else if ot {
        fill_round_rect(&mut pm, rx, s(11.0), rw, card_h, s(9.0), [17, 17, 21, 250]);
        stroke_round_rect(&mut pm, rx, s(11.0), rw, card_h, s(9.0), s(1.0), [36, 36, 44, 255]);
    } else {
        fill_round_rect(&mut pm, rx, s(11.0), rw, card_h, s(8.0), [18, 21, 29, 255]);
        stroke_round_rect(&mut pm, rx, s(11.0), rw, card_h, s(8.0), s(1.0), [38, 43, 58, 255]);
    }

    draw_text(&mut pm, &fb.ui_bold, cfg.ui_lang.t("ИСТОРИЯ", "HISTORY"), rx + s(8.0), s(15.0), rw - s(16.0), s(12.5), if ot { [126, 126, 138, 255] } else { [138, 146, 166, 255] }, TextAlign::Center, false);

    for i in 0..3 {
        let ry = s(34.0 + i as f32 * 21.5);
        let idx_col = if ot { [108, 108, 120, 255] } else { [110, 118, 138, 255] };
        draw_text(&mut pm, &fb.ui_bold, &format!("#{}", i + 1), rx + s(12.0), ry + s(1.5), s(26.0), s(14.5), idx_col, TextAlign::Left, false);
        if let Some(result) = ct.history.get(i) {
            let h_str = OneVOneLogic::format_time(result.total_sec, cfg.timer_show_ms);
            let h_col = if i == 0 {
                [255, 255, 255, 255]
            } else if ot {
                [164, 164, 176, 255]
            } else {
                [172, 180, 198, 255]
            };
            draw_text(&mut pm, digit_font, &h_str, rx + s(38.0), ry, rw - s(48.0), s(17.5), h_col, TextAlign::Right, false);
        } else {
            draw_text(&mut pm, &fb.ui_regular, "—", rx + s(38.0), ry + s(1.0), rw - s(48.0), s(15.0), [86, 92, 110, 255], TextAlign::Right, false);
        }
    }

    if cfg.edit_mode {
        stroke_round_rect(&mut pm, s(1.0), s(1.0), s(base_w - 2.0), s(base_h - 2.0), s(radius), s(2.0), [245, 158, 11, 255]);
    }
    pm
}

/// Draws only the live chase timer digits onto a backdrop produced by `render_chase_timer_backdrop`.
#[cfg(test)]
pub fn draw_chase_timer_digits(
    pm: &mut Pixmap,
    cfg: &Config,
    running: bool,
    has_breakdown: bool,
    t_str: &str,
) {
    draw_chase_timer_digits_ex(pm, cfg, running, has_breakdown, t_str, cfg.edit_mode);
}

/// Preview-aware digit draw matching `render_chase_timer_backdrop_ex`.
pub fn draw_chase_timer_digits_ex(
    pm: &mut Pixmap,
    cfg: &Config,
    running: bool,
    has_breakdown: bool,
    t_str: &str,
    preview: bool,
) {
    let scale = (cfg.chase_timer.scale as f32 / 100.0).clamp(0.5, 2.0);
    let fb = fonts();
    let digit_font = if cfg.use_square_font { &fb.square } else { &fb.ui_bold };
    let s = |v: f32| v * scale;

    if cfg.ui_theme.is_quiet() {
        let dimmed = cfg.pablo_dim_idle && !running && !preview;
        let px = s(27.0);
        let tw = measure_text(digit_font, t_str, px);
        let dot_r = s(3.2);
        let gap = s(8.0);
        let group_w = dot_r * 2.0 + gap + tw;
        let start_x = (pm.width() as f32 - group_w) * 0.5;
        let dot_cx = start_x + dot_r;
        let dot_cy = s(23.0);
        let out_col = [8, 8, 10, if dimmed { 150 } else { 235 }];
        let dot_col = if running {
            [78, 196, 139, 255] // calm jade
        } else if dimmed {
            [144, 150, 160, 150]
        } else {
            [174, 179, 188, 228]
        };
        fill_dot(pm, dot_cx, dot_cy, dot_r, dot_col, out_col);
        let t_col = if running {
            [237, 239, 242, 255]
        } else if dimmed {
            [210, 214, 222, 165]
        } else {
            [232, 235, 240, 248]
        };
        draw_text_outlined(
            pm,
            digit_font,
            t_str,
            start_x + dot_r * 2.0 + gap,
            s(8.5),
            tw + s(12.0),
            px,
            t_col,
            out_col,
            TextAlign::Left,
        );
        return;
    }

    let lx = s(11.0);
    let lw = s(248.0);
    let t_col = if running { [255, 255, 255, 255] } else { [218, 224, 238, 255] };
    let time_y = if has_breakdown { 34.0 } else { 44.0 };
    draw_text(pm, digit_font, t_str, lx + s(6.0), s(time_y), lw - s(12.0), s(42.0), t_col, TextAlign::Center, true);
}

/// Renders the pablo chase overlay.
/// Left box = single live chase timer (big readable digits), Right box = up to 3 recent chases history.
#[cfg(test)]
pub fn render_chase_timer_overlay(cfg: &Config, ct: &ChaseTimerState) -> Pixmap {
    let mut pm = render_chase_timer_backdrop(cfg, ct);
    let t_str = OneVOneLogic::format_time(ct.current_sec(), cfg.timer_show_ms);
    let has_breakdown = ct.last_breakdown_label_lang(cfg.timer_show_ms, cfg.ui_lang).is_some();
    draw_chase_timer_digits(&mut pm, cfg, ct.running, has_breakdown, &t_str);
    pm
}
