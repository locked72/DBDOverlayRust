use std::time::Instant;

use tiny_skia::{Color, FillRule, Paint, PathBuilder, Pixmap, Transform};

use crate::config::Config;
use crate::overlay::{
    draw_text, draw_text_outlined, fill_round_rect, fill_soft_scrim_pill, fonts, glass_plate,
    measure_text, stroke_round_rect, TextAlign,
};

use super::{SwfConnState, SwfStatusSnapshot};

fn fill_circle(pm: &mut Pixmap, cx: f32, cy: f32, r: f32, rgba: [u8; 4]) {
    let mut pb = PathBuilder::new();
    let k = r * 0.552_284_8;
    pb.move_to(cx, cy - r);
    pb.cubic_to(cx + k, cy - r, cx + r, cy - k, cx + r, cy);
    pb.cubic_to(cx + r, cy + k, cx + k, cy + r, cx, cy + r);
    pb.cubic_to(cx - k, cy + r, cx - r, cy + k, cx - r, cy);
    pb.cubic_to(cx - r, cy - k, cx - k, cy - r, cx, cy - r);
    pb.close();
    if let Some(path) = pb.finish() {
        let mut paint = Paint::default();
        paint.set_color(Color::from_rgba8(rgba[0], rgba[1], rgba[2], rgba[3]));
        paint.anti_alias = true;
        pm.fill_path(&path, &paint, FillRule::Winding, Transform::identity(), None);
    }
}

fn format_mm_ss(sec: f64) -> String {
    let total = sec.max(0.0).floor() as u64;
    format!("{}:{:02}", total / 60, total % 60)
}

pub fn swf_party_default_position(
    (gx, gy, gw, gh): (i32, i32, i32, i32),
    (pw, ph): (i32, i32),
) -> (i32, i32) {
    let x = gx + (gw - pw - 18).max(8);
    let max_y = (gh - ph - 12).max(12);
    let y = gy + (gh * 20 / 100).clamp(96.min(max_y), max_y);
    (x, y)
}

/// Renders the compact SWF Party status overlay (teammate chases & online status).
/// Returns `None` when disconnected (unless `preview == true`) or when `swf_party_only_in_chase`
/// is enabled and nobody in the party is currently in chase.
pub fn render_swf_party_overlay(
    cfg: &Config,
    snap: &SwfStatusSnapshot,
    now: Instant,
    preview: bool,
) -> Option<Pixmap> {
    struct Row {
        nick: String,
        in_chase: bool,
        right_text: String,
        is_local: bool,
    }

    let lang = cfg.ui_lang;
    let mut rows: Vec<Row> = Vec::with_capacity(4);
    let header_code: String;

    if snap.state == SwfConnState::Connected && !snap.members.is_empty() {
        header_code = snap.room_code.clone();
        // When "Only during chase" is enabled, don't duplicate your own chase pill when Pablo is
        // already on screen or when you're alone in the room!
        let suppress_local =
            cfg.swf_party_only_in_chase && !preview && (cfg.chase_timer.enabled || snap.members.len() <= 1);
        for m in &snap.members {
            let active_chase = m.is_active_chase(now);
            if cfg.swf_party_only_in_chase && !preview && (!active_chase || (suppress_local && m.is_local)) {
                continue;
            }
            let right_text = if active_chase {
                format!(
                    "{} {}",
                    lang.t("ПОГОНЯ", "CHASE"),
                    format_mm_ss(m.live_chase_sec(now))
                )
            } else if let Some(last) = m.last_chase_sec {
                format!("{} {}", lang.t("посл.", "last"), format_mm_ss(last))
            } else if m.is_local {
                lang.t("вы", "you").to_string()
            } else {
                lang.t("онлайн", "online").to_string()
            };
            rows.push(Row {
                nick: m.nick.clone(),
                in_chase: active_chase,
                right_text,
                is_local: m.is_local,
            });
        }
        // Show chasing players first so the active chase jumps out immediately!
        rows.sort_by_key(|r| (!r.in_chase, r.is_local));
    } else if preview {
        header_code = "K7M9P2".to_string();
        rows.push(Row {
            nick: "Max".into(),
            in_chase: true,
            right_text: format!("{} 0:24", lang.t("ПОГОНЯ", "CHASE")),
            is_local: false,
        });
        rows.push(Row {
            nick: "Anna".into(),
            in_chase: false,
            right_text: lang.t("онлайн", "online").into(),
            is_local: false,
        });
    } else {
        return None;
    }

    if rows.is_empty() {
        return None;
    }

    let scale = (cfg.swf_party.scale.clamp(70, 160) as f32) / 100.0;
    if cfg.ui_theme.is_quiet() {
        // Frameless Quiet Graphite SWF Party: clean `● Nick  0:24` rows, no `SWF · CODE · HOST` header or coral border
        let fb = fonts();
        let row_h = 26.0 * scale;
        let pad_y = 5.0 * scale;
        let pad_x = 14.0 * scale;
        let dot_r = 3.2 * scale;
        let nick_px = 12.6 * scale;
        let time_px = 12.6 * scale;
        let out_col = [8, 8, 10, 236];

        let mut max_row_w = 108.0 * scale;
        let quiet_rows: Vec<(String, String, bool)> = rows
            .iter()
            .map(|r| {
                let compact_right = if r.in_chase {
                    // Strip verbose "ПОГОНЯ " / "CHASE " prefix -> crisp `● Nick 0:24`
                    r.right_text
                        .split_whitespace()
                        .last()
                        .unwrap_or(&r.right_text)
                        .to_string()
                } else {
                    r.right_text.clone()
                };
                let nw = measure_text(&fb.ui_bold, &r.nick, nick_px).min(110.0 * scale);
                let rw = measure_text(&fb.ui_bold, &compact_right, time_px).min(80.0 * scale);
                let needed = pad_x * 2.0 + dot_r * 2.0 + 22.0 * scale + nw + rw;
                max_row_w = max_row_w.max(needed);
                (r.nick.clone(), compact_right, r.in_chase)
            })
            .collect();

        let w = max_row_w.ceil().clamp(108.0 * scale, 240.0 * scale) as u32;
        let h = (pad_y * 2.0 + quiet_rows.len() as f32 * row_h).ceil().max(24.0) as u32;
        let mut pm = Pixmap::new(w, h)?;

        for (idx, (nick, right_txt, in_chase)) in quiet_rows.iter().enumerate() {
            let ry = pad_y + idx as f32 * row_h;
            fill_soft_scrim_pill(
                &mut pm,
                2.0 * scale,
                ry,
                (w as f32 - 4.0 * scale).max(20.0),
                row_h,
                11.0 * scale,
                if *in_chase { 154 } else { 132 },
            );

            let dot_cx = pad_x + dot_r;
            let dot_cy = ry + row_h * 0.50;
            fill_circle(&mut pm, dot_cx, dot_cy, dot_r + 1.1, [8, 8, 10, 225]);
            let dot_col = if *in_chase {
                [78, 196, 139, 255] // calm jade
            } else {
                [144, 150, 160, 220]
            };
            fill_circle(&mut pm, dot_cx, dot_cy, dot_r, dot_col);

            let nick_x = dot_cx + dot_r + 8.0 * scale;
            let right_w = (measure_text(&fb.ui_bold, right_txt, time_px) + 6.0 * scale).min(84.0 * scale);
            let nick_w = (w as f32 - pad_x - right_w - nick_x - 6.0 * scale).max(32.0 * scale);
            let nick_col = if *in_chase { [237, 239, 242, 255] } else { [196, 202, 212, 235] };
            let right_col = if *in_chase { [230, 232, 236, 255] } else { [156, 162, 172, 225] };
            draw_text_outlined(
                &mut pm,
                if *in_chase { &fb.ui_bold } else { &fb.ui_regular },
                nick,
                nick_x,
                ry + 5.5 * scale,
                nick_w,
                nick_px,
                nick_col,
                out_col,
                TextAlign::Left,
            );
            draw_text_outlined(
                &mut pm,
                &fb.ui_bold,
                right_txt,
                w as f32 - pad_x - right_w,
                ry + 5.5 * scale,
                right_w,
                time_px,
                right_col,
                out_col,
                TextAlign::Right,
            );
        }

        if cfg.edit_mode {
            stroke_round_rect(
                &mut pm,
                1.0,
                1.0,
                w as f32 - 2.0,
                h as f32 - 2.0,
                10.0 * scale,
                1.8 * scale,
                [224, 172, 82, 235],
            );
        }
        return Some(pm);
    }

    let w = (242.0 * scale).round().max(170.0) as u32;
    let header_h = 30.0 * scale;
    let row_h = 24.0 * scale;
    let pad_bottom = 8.0 * scale;
    let h = (header_h + rows.len() as f32 * row_h + pad_bottom).round() as u32;
    let mut pm = Pixmap::new(w, h)?;

    let ot = cfg.ui_theme.is_overlay_tools();
    let any_chase = rows.iter().any(|r| r.in_chase);
    let r_card = if ot { 11.0 * scale } else { 10.0 * scale };
    if cfg.ui_theme.is_glass() {
        glass_plate(&mut pm, 1.0, 1.0, w as f32 - 2.0, h as f32 - 2.0, r_card);
        if any_chase {
            stroke_round_rect(
                &mut pm,
                1.0,
                1.0,
                w as f32 - 2.0,
                h as f32 - 2.0,
                r_card,
                1.2 * scale,
                [245, 130, 96, 175],
            );
        }
    } else if ot {
        fill_round_rect(
            &mut pm,
            1.0,
            1.0,
            w as f32 - 2.0,
            h as f32 - 2.0,
            r_card,
            [14, 14, 18, 244],
        );
        let border = if any_chase {
            [192, 118, 249, 230]
        } else {
            [42, 42, 50, 255]
        };
        stroke_round_rect(
            &mut pm,
            1.0,
            1.0,
            w as f32 - 2.0,
            h as f32 - 2.0,
            r_card,
            1.0 * scale,
            border,
        );
    } else {
        fill_round_rect(
            &mut pm,
            1.0,
            1.0,
            w as f32 - 2.0,
            h as f32 - 2.0,
            r_card,
            [19, 23, 31, 240],
        );
        let border = if any_chase {
            [236, 114, 82, 245]
        } else {
            [72, 114, 166, 225]
        };
        stroke_round_rect(
            &mut pm,
            1.0,
            1.0,
            w as f32 - 2.0,
            h as f32 - 2.0,
            r_card,
            1.2 * scale,
            border,
        );
    }

    let fb = fonts();
    let pad_x = 12.0 * scale;
    let header_left = format!("SWF · {header_code}");
    draw_text(
        &mut pm,
        &fb.ui_bold,
        &header_left,
        pad_x,
        7.5 * scale,
        (w as f32) * 0.62,
        12.0 * scale,
        if ot {
            if any_chase {
                [251, 148, 200, 255]
            } else {
                [171, 141, 255, 255]
            }
        } else if any_chase {
            [255, 186, 148, 255]
        } else {
            [168, 199, 250, 255]
        },
        TextAlign::Left,
        false,
    );
    let is_local_host = snap.mode == super::SwfMode::DirectHost
        || snap.members.iter().any(|m| m.is_local && m.is_host);
    let header_right = if snap.state == SwfConnState::Connected {
        if is_local_host {
            "HOST".to_string()
        } else if let Some(rtt) = snap.rtt_ms {
            if rtt == 0 {
                "<1ms".to_string()
            } else {
                format!("{rtt}ms")
            }
        } else {
            format!("{}/4", rows.len().max(1))
        }
    } else {
        format!("{}/4", rows.len().max(1))
    };
    draw_text(
        &mut pm,
        &fb.ui_bold,
        &header_right,
        w as f32 - pad_x - 68.0 * scale,
        8.0 * scale,
        68.0 * scale,
        10.5 * scale,
        [156, 170, 192, 235],
        TextAlign::Right,
        false,
    );
    fill_round_rect(
        &mut pm,
        pad_x,
        header_h - 3.5 * scale,
        (w as f32 - pad_x * 2.0).max(0.0),
        1.0,
        0.5,
        if cfg.ui_theme.is_glass() {
            [255, 255, 255, 36]
        } else if ot {
            [38, 38, 46, 255]
        } else {
            [168, 199, 250, 38]
        },
    );

    for (idx, row) in rows.iter().enumerate() {
        let ry = header_h + idx as f32 * row_h;
        if row.in_chase {
            fill_round_rect(
                &mut pm,
                7.0 * scale,
                ry + 1.0 * scale,
                (w as f32 - 14.0 * scale).max(10.0),
                row_h - 3.0 * scale,
                5.0 * scale,
                if ot { [251, 122, 184, 34] } else { [238, 92, 68, 42] },
            );
        }
        let dot_col = if row.in_chase {
            if ot { [251, 122, 184, 255] } else { [255, 118, 86, 255] }
        } else if ot {
            [52, 199, 89, 255]
        } else {
            [110, 214, 158, 230]
        };
        fill_circle(&mut pm, pad_x + 4.0 * scale, ry + row_h * 0.48, 3.3 * scale, dot_col);

        let nick_x = pad_x + 13.0 * scale;
        let right_w = 102.0 * scale;
        let nick_w = (w as f32 - nick_x - right_w - pad_x).max(40.0);
        let nick_col = if row.in_chase {
            [255, 246, 242, 255]
        } else {
            [218, 226, 238, 240]
        };
        draw_text(
            &mut pm,
            if row.in_chase { &fb.ui_bold } else { &fb.ui_regular },
            &row.nick,
            nick_x,
            ry + 4.5 * scale,
            nick_w,
            12.2 * scale,
            nick_col,
            TextAlign::Left,
            false,
        );
        let right_col = if row.in_chase {
            [255, 168, 132, 255]
        } else {
            [156, 168, 188, 225]
        };
        draw_text(
            &mut pm,
            &fb.ui_bold,
            &row.right_text,
            w as f32 - pad_x - right_w,
            ry + 5.0 * scale,
            right_w,
            11.2 * scale,
            right_col,
            TextAlign::Right,
            false,
        );
    }

    if cfg.edit_mode {
        stroke_round_rect(
            &mut pm,
            1.0,
            1.0,
            w as f32 - 2.0,
            h as f32 - 2.0,
            r_card,
            2.0 * scale,
            [245, 158, 11, 255],
        );
    }

    Some(pm)
}
