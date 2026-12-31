use tiny_skia::{Color, FillRule, Paint, PathBuilder, Pixmap, Transform};

use crate::config::{HexFontStyle, UiLang, UiTheme};
use crate::overlay::{
    draw_text, draw_text_outlined, fill_round_rect, fill_soft_scrim_pill, fonts, glass_plate,
    measure_text, stroke_round_rect, TextAlign,
};

pub fn hex_overlay_position(
    (x, y, width, height): (i32, i32, i32, i32),
    (panel_width, panel_height): (u32, u32),
    hud_scale: i32,
) -> (i32, i32) {
    // Leave room for the two in-game status columns. The wider OCR region
    // extends further left to read text and does not need a visual gutter.
    let ref_h = (crate::cv_util::ui_ref_scale(width as f32, height as f32) * 1080.0).round() as i32;
    let status_gutter = (ref_h * hud_scale.clamp(65, 115) / 1000 + 8).min(width / 6);
    (
        x + (width - status_gutter - panel_width as i32).max(0),
        y + (height * 56 / 100).min((height - panel_height as i32).max(0)),
    )
}

fn fill_hex_diamond(pm: &mut Pixmap, cx: f32, cy: f32, r: f32, rgba: [u8; 4]) {
    let mut pb = PathBuilder::new();
    pb.move_to(cx, cy - r);
    pb.line_to(cx + r, cy);
    pb.line_to(cx, cy + r);
    pb.line_to(cx - r, cy);
    pb.close();
    if let Some(path) = pb.finish() {
        let mut paint = Paint::default();
        paint.set_color(Color::from_rgba8(rgba[0], rgba[1], rgba[2], rgba[3]));
        paint.anti_alias = true;
        pm.fill_path(&path, &paint, FillRule::Winding, Transform::identity(), None);
    }
}

pub(super) fn render_hex_overlay(
    names: &[&str],
    show_markers: bool,
    theme: UiTheme,
    lang: UiLang,
    font_style: HexFontStyle,
    width: u32,
) -> Option<Pixmap> {
    let fb = fonts();
    let (hex_font, hex_px, y_nudge) = match font_style {
        HexFontStyle::Gothic => (fb.hex_font(font_style), 16.0_f32, -0.5_f32),
        HexFontStyle::Tactical => (fb.hex_font(font_style), 15.5_f32, 0.0_f32),
        HexFontStyle::Modern => (fb.hex_font(font_style), 15.0_f32, 0.0_f32),
        HexFontStyle::Mono => (fb.hex_font(font_style), 14.5_f32, 0.5_f32),
    };

    if theme.is_quiet() {
        // Frameless right-aligned floating perk lines with crisp ◆ marker (no pink box or header)
        let q_px = hex_px * 1.18;
        let row_h = 30.0_f32;
        let pad_y = 6.0_f32;
        let marker_reserve = if show_markers { 22.0_f32 } else { 0.0_f32 };
        let max_line_w = names
            .iter()
            .map(|n| measure_text(hex_font, n, q_px))
            .fold(0.0_f32, f32::max);
        let w = (max_line_w + marker_reserve + 36.0)
            .ceil()
            .clamp(132.0, width.max(132) as f32) as u32;
        let h = (pad_y * 2.0 + names.len() as f32 * row_h).round().max(28.0) as u32;
        let mut pm = Pixmap::new(w, h)?;
        let out_col = [8, 8, 10, 238];
        let right_edge = w as f32 - 14.0;

        for (row, name) in names.iter().enumerate() {
            let row_y = pad_y + row as f32 * row_h;
            let text_right = right_edge - marker_reserve;
            let max_tw = (text_right - 14.0).max(28.0);
            let tw = measure_text(hex_font, name, q_px).min(max_tw);
            let scrim_w = (tw + marker_reserve + 30.0).min(w as f32 - 2.0);
            let scrim_x = (w as f32 - scrim_w - 1.0).max(1.0);
            fill_soft_scrim_pill(&mut pm, scrim_x, row_y - 1.0, scrim_w, row_h + 1.0, 13.0, 168);

            draw_text_outlined(
                &mut pm,
                hex_font,
                name,
                14.0,
                row_y + 4.0 + y_nudge,
                max_tw,
                q_px,
                if show_markers { [242, 244, 247, 255] } else { [202, 206, 214, 240] },
                out_col,
                TextAlign::Right,
            );
            if show_markers {
                let dcx = right_edge - 6.0;
                let dcy = row_y + row_h * 0.48;
                fill_hex_diamond(&mut pm, dcx, dcy, 5.8, [8, 8, 10, 228]);
                fill_hex_diamond(&mut pm, dcx, dcy, 4.4, [192, 140, 222, 250]);
            }
        }
        return Some(pm);
    }

    let row_h = 26.0_f32;
    let header_h = 37.0_f32;
    let pad_bottom = 9.0_f32;
    let (w, h) = (
        width,
        (header_h + names.len() as f32 * row_h + pad_bottom).round() as u32,
    );
    let mut pm = Pixmap::new(w, h)?;
    if theme.is_glass() {
        glass_plate(&mut pm, 1.0, 1.0, w as f32 - 2.0, h as f32 - 2.0, 12.0);
    } else {
        fill_round_rect(
            &mut pm,
            1.0,
            1.0,
            w as f32 - 2.0,
            h as f32 - 2.0,
            10.0,
            [20, 23, 31, 245],
        );
        stroke_round_rect(
            &mut pm,
            1.0,
            1.0,
            w as f32 - 2.0,
            h as f32 - 2.0,
            10.0,
            1.2,
            [138, 72, 112, 255],
        );
    }
    let header = lang.t("Раскрытые порчи", "Revealed Hexes");
    draw_text(
        &mut pm,
        &fb.ui_bold,
        header,
        14.0,
        9.0,
        w as f32 - 28.0,
        14.0,
        [232, 178, 212, 255],
        TextAlign::Left,
        false,
    );
    // Subtle header hairline divider
    fill_round_rect(
        &mut pm,
        14.0,
        30.5,
        (w as f32 - 28.0).max(0.0),
        1.0,
        0.5,
        if theme.is_glass() {
            [255, 255, 255, 36]
        } else {
            [229, 177, 210, 44]
        },
    );
    let text_x = if show_markers { 27.0 } else { 14.0 };
    let text_w = (w as f32 - text_x - 14.0).max(20.0);
    for (row, name) in names.iter().enumerate() {
        let row_y = header_h + row as f32 * row_h;
        if show_markers {
            fill_hex_diamond(&mut pm, 18.0, row_y + 9.5, 3.6, [229, 128, 188, 240]);
        }
        draw_text(
            &mut pm,
            hex_font,
            name,
            text_x,
            row_y + 2.0 + y_nudge,
            text_w,
            hex_px,
            if show_markers {
                [252, 248, 254, 255]
            } else {
                [215, 208, 220, 235]
            },
            TextAlign::Left,
            true,
        );
    }
    Some(pm)
}

