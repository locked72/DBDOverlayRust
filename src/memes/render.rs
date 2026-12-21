use tiny_skia::Pixmap;

use crate::config::Config;
use crate::onevone::{accent, OneVOneLogic};
use crate::overlay::{draw_text, fill_round_rect, fonts, glass_plate, measure_text, stroke_round_rect, TextAlign};

use super::timer::ChaseTimerState;

/// Renders the static card backdrop, headers, breakdown, and 3-chase history of the Pablo overlay
/// (everything except the live `t_str` digits) so 20 Hz chase updates only rasterize 1 text draw!
pub fn render_chase_timer_backdrop(cfg: &Config, ct: &ChaseTimerState) -> Pixmap {
    let scale = (cfg.chase_timer.scale as f32 / 100.0).clamp(0.5, 2.0);
    let base_w = 430.0f32;
    let base_h = 114.0f32;
    let w = (base_w * scale).ceil() as u32;
    let h = (base_h * scale).ceil() as u32;
    let mut pm = Pixmap::new(w.max(16), h.max(16)).unwrap();

    let acc = accent(cfg.accent_index);
    let fb = fonts();
    let digit_font = if cfg.use_square_font { &fb.square } else { &fb.ui_bold };
    let s = |v: f32| v * scale;
    let glass = cfg.ui_theme.is_glass();
    let radius = if glass { 15.0 } else { 10.0 };

    if glass {
        glass_plate(&mut pm, s(1.0), s(1.0), s(base_w - 2.0), s(base_h - 2.0), s(radius));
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
    if !glass {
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
    draw_text(&mut pm, &fb.ui_bold, chase_title, lx + s(14.0), s(17.0), s(120.0), s(17.0), [186, 194, 212, 255], TextAlign::Left, false);

    let (badge_txt, badge_col) = if ct.running {
        (cfg.ui_lang.t("ИДЁТ", "LIVE"), if glass { [159, 221, 197, 255] } else { [16, 185, 129, 255] })
    } else {
        (cfg.ui_lang.t("ЖДЁТ", "IDLE"), [135, 145, 165, 255])
    };
    let bx = lx + lw - s(66.0);
    fill_round_rect(&mut pm, bx, s(16.0), s(54.0), s(20.0), s(5.0), [badge_col[0], badge_col[1], badge_col[2], 45]);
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
            [202, 214, 233, 255],
            TextAlign::Center,
            false,
        );
    }

    // RIGHT: Recent 3 Chases History Card
    let rx = s(267.0);
    let rw = s(152.0);
    if glass {
        fill_round_rect(&mut pm, rx, s(11.0), s(1.0), card_h, s(0.5), [211, 224, 255, 52]);
    } else {
        fill_round_rect(&mut pm, rx, s(11.0), rw, card_h, s(8.0), [18, 21, 29, 255]);
        stroke_round_rect(&mut pm, rx, s(11.0), rw, card_h, s(8.0), s(1.0), [38, 43, 58, 255]);
    }

    draw_text(&mut pm, &fb.ui_bold, cfg.ui_lang.t("ИСТОРИЯ", "HISTORY"), rx + s(8.0), s(15.0), rw - s(16.0), s(13.0), [138, 146, 166, 255], TextAlign::Center, false);

    for i in 0..3 {
        let ry = s(34.0 + i as f32 * 21.5);
        let idx_col = [110, 118, 138, 255];
        draw_text(&mut pm, &fb.ui_bold, &format!("#{}", i + 1), rx + s(12.0), ry + s(1.5), s(26.0), s(14.5), idx_col, TextAlign::Left, false);
        if let Some(result) = ct.history.get(i) {
            let h_str = OneVOneLogic::format_time(result.total_sec, cfg.timer_show_ms);
            let h_col = if i == 0 { [238, 242, 252, 255] } else { [172, 180, 198, 255] };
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
pub fn draw_chase_timer_digits(
    pm: &mut Pixmap,
    cfg: &Config,
    running: bool,
    has_breakdown: bool,
    t_str: &str,
) {
    let scale = (cfg.chase_timer.scale as f32 / 100.0).clamp(0.5, 2.0);
    let fb = fonts();
    let digit_font = if cfg.use_square_font { &fb.square } else { &fb.ui_bold };
    let s = |v: f32| v * scale;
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
