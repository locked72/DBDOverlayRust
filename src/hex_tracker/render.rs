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
        // Frameless right-aligned floating perk lines with subtle ◆ marker (no pink box or header)
        let row_h = 25.0_f32;
        let pad_y = 6.0_f32;
        let marker_reserve = if show_markers { 18.0_f32 } else { 0.0_f32 };
        let max_line_w = names
            .iter()
            .map(|n| measure_text(hex_font, n, hex_px))
            .fold(0.0_f32, f32::max);
        let w = (max_line_w + marker_reserve + 32.0)
            .ceil()
            .clamp(112.0, width.max(112) as f32) as u32;
        let h = (pad_y * 2.0 + names.len() as f32 * row_h).round().max(24.0) as u32;
        let mut pm = Pixmap::new(w, h)?;
        let out_col = [8, 8, 10, 236];
        let right_edge = w as f32 - 12.0;

        for (row, name) in names.iter().enumerate() {
            let row_y = pad_y + row as f32 * row_h;
            let text_right = right_edge - marker_reserve;
            let max_tw = (text_right - 12.0).max(24.0);
            let tw = measure_text(hex_font, name, hex_px).min(max_tw);
            let scrim_w = (tw + marker_reserve + 26.0).min(w as f32 - 2.0);
            let scrim_x = (w as f32 - scrim_w - 1.0).max(1.0);
            fill_soft_scrim_pill(&mut pm, scrim_x, row_y - 1.0, scrim_w, row_h + 1.0, 11.0, 148);

            draw_text_outlined(
                &mut pm,
                hex_font,
                name,
                12.0,
                row_y + 3.0 + y_nudge,
                max_tw,
                hex_px,
                if show_markers { [237, 239, 242, 255] } else { [196, 200, 208, 235] },
                out_col,
                TextAlign::Right,
            );
            if show_markers {
                let dcx = right_edge - 5.0;
                let dcy = row_y + row_h * 0.48;
                fill_hex_diamond(&mut pm, dcx, dcy, 4.9, [8, 8, 10, 225]);
                fill_hex_diamond(&mut pm, dcx, dcy, 3.6, [185, 131, 214, 248]);
            }
        }
        return Some(pm);
    }

    if theme.is_overlay_tools() {
        let row_h = 26.0_f32;
        let header_h = 36.0_f32;
        let pad_bottom = 9.0_f32;
        let (w, h) = (
            width,
            (header_h + names.len() as f32 * row_h + pad_bottom).round() as u32,
        );
        let mut pm = Pixmap::new(w, h)?;
        let fw = w as f32;
        let fh = h as f32;

        // Obsidian #0E0E12 card + crisp #2A2A32 hairline border
        fill_round_rect(&mut pm, 1.0, 1.0, fw - 2.0, fh - 2.0, 11.0, [14, 14, 18, 244]);
        stroke_round_rect(&mut pm, 1.0, 1.0, fw - 2.0, fh - 2.0, 11.0, 1.0, [42, 42, 50, 255]);

        // Signature OverlayTools violet-rose vertical left accent rail
        if let Some(rail) = crate::overlay::rounded_rect_path(4.5, 8.0, 3.0, (fh - 16.0).max(8.0), 1.5) {
            let mut rp = Paint::default();
            rp.anti_alias = true;
            if let Some(grad) = tiny_skia::LinearGradient::new(
                tiny_skia::Point::from_xy(4.5, 8.0),
                tiny_skia::Point::from_xy(4.5, fh - 8.0),
                vec![
                    tiny_skia::GradientStop::new(0.0, Color::from_rgba8(251, 122, 184, 255)),
                    tiny_skia::GradientStop::new(0.55, Color::from_rgba8(192, 118, 249, 255)),
                    tiny_skia::GradientStop::new(1.0, Color::from_rgba8(124, 77, 219, 255)),
                ],
                tiny_skia::SpreadMode::Pad,
                Transform::identity(),
            ) {
                rp.shader = grad;
            } else {
                rp.set_color(Color::from_rgba8(192, 118, 249, 255));
            }
            pm.fill_path(&rail, &rp, FillRule::Winding, Transform::identity(), None);
        }

        // Compact violet HEX badge + uppercase title
        let badge_x = 14.0;
        fill_round_rect(&mut pm, badge_x, 8.5, 32.0, 16.0, 4.5, [30, 18, 52, 245]);
        stroke_round_rect(&mut pm, badge_x, 8.5, 32.0, 16.0, 4.5, 1.0, [124, 77, 219, 235]);
        draw_text(
            &mut pm,
            &fb.ui_bold,
            "HEX",
            badge_x,
            10.5,
            32.0,
            10.2,
            [171, 141, 255, 255],
            TextAlign::Center,
            false,
        );
        let header = lang.t("РАСКРЫТЫЕ ПОРЧИ", "REVEALED HEXES");
        draw_text(
            &mut pm,
            &fb.ui_bold,
            header,
            badge_x + 39.0,
            10.5,
            (fw - badge_x - 51.0).max(20.0),
            11.4,
            [208, 208, 220, 245],
            TextAlign::Left,
            false,
        );
        fill_round_rect(
            &mut pm,
            14.0,
            30.0,
            (fw - 26.0).max(0.0),
            1.0,
            0.5,
            [38, 38, 46, 255],
        );

        let text_x = if show_markers { 28.0 } else { 15.0 };
        let text_w = (fw - text_x - 14.0).max(20.0);
        for (row, name) in names.iter().enumerate() {
            let row_y = header_h + row as f32 * row_h;
            if show_markers {
                fill_hex_diamond(&mut pm, 19.0, row_y + 9.5, 3.6, [192, 118, 249, 250]);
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
                    [255, 255, 255, 255]
                } else {
                    [196, 196, 208, 235]
                },
                TextAlign::Left,
                true,
            );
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

