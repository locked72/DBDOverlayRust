use std::sync::LazyLock;

use crate::capture::Frame;
use crate::vision::{match_template_ncc, resize_bgra, GrayImage, NccTemplate};

/// The killer's hook counter can confirm a live HUD in a one-survivor match,
/// where the general HUD check sees only a single dim nickname.
pub fn killer_match_hud_visible(frame: &Frame, hud_scale_pct: i32) -> bool {
    static HOOK_COUNTER: LazyLock<Option<NccTemplate>> = LazyLock::new(|| {
        NccTemplate::from_png_bytes(include_bytes!("../../assets/ui/hud/killer-hook-counter.png"))
    });
    let Some(template) = HOOK_COUNTER.as_ref() else { return false };
    let res_scale = frame.height as f32 / 1080.0;
    let hud_scale = (hud_scale_pct as f32 / 100.0).clamp(0.65, 1.15);
    let scale = res_scale * hud_scale;
    let x = (125.0 * scale).round() as i32;
    let y = ((1075.0 - (1075.0 - 828.0) * hud_scale) * res_scale).round() as i32;
    let half_w = (26.0 * scale).round() as i32;
    let half_h = (30.0 * scale).round() as i32;
    let region = frame.crop(x - half_w, y - half_h, 2 * half_w, 2 * half_h);
    if !region.is_valid() {
        return false;
    }
    let region = resize_bgra(&region, 52, 60);
    let gray = GrayImage::from_bgra(&region);
    match_template_ncc(&gray, template, 2).0 >= 0.78
}

/// Instant (< 0.1 ms) zero-OCR detector for DBD's wide horizontal crimson/red Lobby action button
/// (`PLAY` / `READY` / `ИГРАТЬ` / `ГОТОВО`) in the bottom-right crop (`x = 70..100%, y = 82..100%`).
/// Guarantees 1v1 Auto-Start can NEVER arm or fire on frame 1 in a Killer/Survivor/Custom Lobby
/// even if Winter Event sidebar icons + snow noise appear on the left side of the screen, or
/// if the mouse cursor obscures a letter of `PLAY`!
/// Rejects in-match 4-perk diamonds (narrow rotated squares), solid red walls, and red floors/carpets
/// extending to the bottom screen edge (e.g. RPD red carpet).
pub fn is_lobby_play_button_bar(bottom_right: &Frame) -> bool {
    if !bottom_right.is_valid() || bottom_right.width < 80 || bottom_right.height < 40 {
        return false;
    }
    let w = bottom_right.width as usize;
    let h = bottom_right.height as usize;

    let is_crimson = |b: u8, g: u8, r: u8| -> bool {
        let rg = r.saturating_sub(g);
        let gb = g.saturating_sub(b);
        // Reject warm golden/orange straw & wood (`G >> B`, e.g. Rotten Fields) while keeping
        // genuine DBD crimson-red lobby buttons (`PLAY` / `READY` / `CANCEL`).
        r >= 68
            && rg >= 26
            && r >= b.saturating_add(26)
            && u32::from(gb) * 3 <= u32::from(rg)
    };
    let is_bright_label = |b: u8, g: u8, r: u8| -> bool {
        b >= 150 && g >= 150 && r >= 150 && r.abs_diff(b) <= 45 && r.abs_diff(g) <= 45
    };
    let is_dark_button = |b: u8, g: u8, r: u8| -> bool {
        b.max(g).max(r) <= 62
    };

    // 1. Reject solid red walls / red flashes above the button (`y = 0..22%`).
    let top_y1 = (h * 22) / 100;
    let mut top_red = 0u32;
    let mut top_tot = 0u32;
    for y in (0..top_y1).step_by(3) {
        let row = bottom_right.row_bytes(y as u32);
        for x in (0..w).step_by(4) {
            let i = x * 4;
            if is_crimson(row[i], row[i + 1], row[i + 2]) {
                top_red += 1;
            }
            top_tot += 1;
        }
    }
    if top_tot > 0 && (top_red as f32 / top_tot as f32) >= 0.25 {
        return false;
    }

    // 2. Reject red floors / carpets (e.g. RPD) that extend all the way to the bottom edge (`y = 93..100%`).
    //    DBD's floating Lobby `PLAY`/`READY` bar always leaves a dark margin along the very bottom edge.
    let bot_y0 = (h * 93) / 100;
    let mut bot_red = 0u32;
    let mut bot_tot = 0u32;
    for y in (bot_y0..h).step_by(2) {
        let row = bottom_right.row_bytes(y as u32);
        for x in (0..w).step_by(4) {
            let i = x * 4;
            if is_crimson(row[i], row[i + 1], row[i + 2]) {
                bot_red += 1;
            }
            bot_tot += 1;
        }
    }
    if bot_tot > 0 && (bot_red as f32 / bot_tot as f32) >= 0.35 {
        return false;
    }

    // 3. Scan horizontal candidate bands inside `y = 28%..86%` for a wide continuous crimson bar.
    //    Anchor the minimum bar width to crop height (`ref_w` ≈ 16:9 equivalent width) so 21:9/32:9
    //    ultrawide monitors at 70% UI scale still match while narrow perk diamonds stay rejected!
    let x0 = (w * 4) / 100;
    let x1 = (w * 96) / 100;
    let bar_h = ((h * 16) / 100).max(8);
    let y_start = (h * 28) / 100;
    let y_end = ((h * 86) / 100).saturating_sub(bar_h);
    let ref_w = ((h * 576) / 194).min(w);
    let min_run_classic = ((ref_w * 30) / 100).max(26);
    let min_run_split = ((ref_w * 15) / 100).max(20);
    let y_step = (bar_h / 3).max(4);
    let col_step = (ref_w / 140).max(1);

    let mut y0 = y_start;
    while y0 <= y_end {
        let mut best_run = 0usize;
        let mut best_start = 0usize;
        let mut best_end = 0usize;
        let mut cur_start = x0;
        let mut cur_run = 0usize;
        let mut gap = 0usize;
        let mut x = x0;
        while x < x1 {
            let mut col_red = 0u32;
            let mut col_white = 0u32;
            let mut col_tot = 0u32;
            let mut y = y0;
            while y < y0 + bar_h {
                let (b, g, r) = bottom_right.pixel_bgr(x as u32, y as u32);
                if is_crimson(b, g, r) {
                    col_red += 1;
                } else if is_bright_label(b, g, r) {
                    col_white += 1;
                }
                col_tot += 1;
                y += 2;
            }
            // Columns crossing a vertical letter stem inside the red bar still have red above/below
            // plus white text strokes, so count crimson + embedded white text as continuous bar fill.
            let is_bar_col = col_tot > 0
                && (col_red * 100 >= col_tot * 42
                    || (col_red * 100 >= col_tot * 24 && col_white >= 1));
            if is_bar_col {
                if cur_run == 0 {
                    cur_start = x;
                }
                cur_run += col_step;
                gap = 0;
                if cur_run > best_run {
                    best_run = cur_run;
                    best_start = cur_start;
                    best_end = x + col_step;
                }
            } else {
                gap += col_step;
                if gap > col_step * 2 {
                    cur_run = 0;
                }
            }
            x += col_step;
        }
        if best_run >= min_run_split {
            // Confirm crimson body inside `[best_start, best_end]`
            let mut inner_red = 0u32;
            let mut inner_white = 0u32;
            let mut inner_tot = 0u32;
            let pad = (best_run / 12).max(2);
            let ix0 = (best_start + pad).min(best_end);
            let ix1 = best_end.saturating_sub(pad).max(ix0);
            let mut ix = ix0;
            while ix < ix1 {
                let mut iy = y0;
                while iy < y0 + bar_h {
                    let (b, g, r) = bottom_right.pixel_bgr(ix as u32, iy as u32);
                    if is_crimson(b, g, r) {
                        inner_red += 1;
                    } else if is_bright_label(b, g, r) {
                        inner_white += 1;
                    }
                    inner_tot += 1;
                    iy += 2;
                }
                ix += col_step;
            }
            // Path A: Classic full-crimson Lobby button (white `PLAY`/`READY` letters inside crimson)
            if best_run >= min_run_classic
                && inner_tot >= 40
                && inner_red * 100 >= inner_tot * 42
                && inner_white >= 4
                && inner_white * 100 <= inner_tot * 38
            {
                return true;
            }
            // Path B: Modern DBD Lobby button (`PLAY` / `READY` / `CANCEL` white text over a dark
            // button box immediately to the left of the crimson brush stroke, cleanly bordered above & below).
            if inner_tot >= 28 && inner_red * 100 >= inner_tot * 40 {
                let box_x0 = best_start.saturating_sub(bar_h * 5).max(x0);
                let box_x1 = best_end;
                let mut box_dark = 0u32;
                let mut box_red = 0u32;
                let mut box_white = 0u32;
                let mut box_tot = 0u32;
                let mut bx = box_x0;
                while bx < box_x1 {
                    let mut by = y0;
                    while by < y0 + bar_h {
                        let (b, g, r) = bottom_right.pixel_bgr(bx as u32, by as u32);
                        if is_crimson(b, g, r) {
                            box_red += 1;
                        } else if is_bright_label(b, g, r) {
                            box_white += 1;
                        } else if is_dark_button(b, g, r) {
                            box_dark += 1;
                        }
                        box_tot += 1;
                        by += 2;
                    }
                    bx += col_step;
                }
                // Verify clean non-crimson margins above and below the bar so random red surfaces fail.
                let margin_red_low = |my: usize| -> bool {
                    if my >= h {
                        return true;
                    }
                    let mut mr = 0u32;
                    let mut mt = 0u32;
                    let mut mx = box_x0;
                    while mx < box_x1 {
                        let (b, g, r) = bottom_right.pixel_bgr(mx as u32, my as u32);
                        if is_crimson(b, g, r) {
                            mr += 1;
                        }
                        mt += 1;
                        mx += col_step;
                    }
                    mt == 0 || mr * 100 < mt * 15
                };
                let above_y = y0.saturating_sub((bar_h / 2).max(6));
                let below_y = (y0 + bar_h + (bar_h / 2).max(6)).min(h.saturating_sub(1));
                if box_tot >= 60
                    && box_dark * 100 >= box_tot * 28
                    && (box_dark + box_red) * 100 >= box_tot * 56
                    && box_white >= 6
                    && box_white * 100 <= box_tot * 32
                    && margin_red_low(above_y)
                    && margin_red_low(below_y)
                {
                    return true;
                }
            }
        }
        y0 += y_step;
    }
    false
}

/// Instant (< 0.05 ms) zero-OCR detector for DBD's unmistakable bottom-left `< QUIT [ESC]` /
/// `< BACK [ESC]` menu navigation pill present in the Main Menu, Play Submenu, Killer/Survivor
/// Lobbies, Custom Game, Bloodweb, Loadout, Store, and Pause Menu — NEVER in live gameplay!
/// Runs directly on the already-captured left HUD strip (works across all languages and 70..115% UI scales).
pub fn is_menu_esc_bar(left_hud: &Frame) -> bool {
    if !left_hud.is_valid() || left_hud.width < 120 || left_hud.height < 360 {
        return false;
    }
    let res_k = left_hud.height as f32 / 1080.0;
    let rx0 = (48.0 * res_k).round() as i32;
    let ry0 = (955.0 * res_k).round() as i32;
    let rw = (260.0 * res_k).round().max(40.0) as i32;
    let rh = (96.0 * res_k).round().max(24.0) as i32;
    let roi = left_hud.crop(rx0, ry0, rw, rh);
    if !roi.is_valid() || roi.width < 40 || roi.height < 20 {
        return false;
    }
    let w = roi.width as usize;
    let h = roi.height as usize;

    let is_chevron_red = |b: u8, g: u8, r: u8| -> bool {
        let rg = r.saturating_sub(g);
        let gb = g.saturating_sub(b);
        r >= 88 && rg >= 35 && r >= b.saturating_add(35) && u32::from(gb) * 3 <= u32::from(rg)
    };
    let is_bright_text = |b: u8, g: u8, r: u8| -> bool {
        let min_c = b.min(g).min(r);
        let max_c = b.max(g).max(r);
        min_c >= 160 && max_c - min_c <= 48
    };

    // 1. Reject red-flooded scenes (e.g. RPD red carpet / bright flames covering bottom-left).
    let mut total_red = 0u32;
    let mut chev_cnt = 0u32;
    let mut chev_x0 = w;
    let mut chev_x1 = 0usize;
    let mut chev_y0 = h;
    let mut chev_y1 = 0usize;
    let left_limit = (w * 42) / 100;
    for y in 0..h {
        let row = roi.row_bytes(y as u32);
        for x in 0..w {
            let off = x * 4;
            if is_chevron_red(row[off], row[off + 1], row[off + 2]) {
                total_red += 1;
                if x < left_limit {
                    chev_cnt += 1;
                    chev_x0 = chev_x0.min(x);
                    chev_x1 = chev_x1.max(x);
                    chev_y0 = chev_y0.min(y);
                    chev_y1 = chev_y1.max(y);
                }
            }
        }
    }
    let total_px = (w * h).max(1) as u32;
    if total_red * 100 > total_px * 14 {
        return false;
    }

    // 2. Verify a compact crimson `<` chevron cluster exists on the left side of the pill.
    let min_chev_px = (28.0 * res_k * res_k).round().max(10.0) as u32;
    let max_chev_w = (30.0 * res_k).round().max(10.0) as usize;
    let min_chev_h = (10.0 * res_k).round().max(5.0) as usize;
    let max_chev_h = (42.0 * res_k).round().max(16.0) as usize;
    if chev_cnt < min_chev_px || chev_x1 < chev_x0 || chev_y1 < chev_y0 {
        return false;
    }
    let cw = chev_x1 - chev_x0 + 1;
    let ch = chev_y1 - chev_y0 + 1;
    if cw < 3 || cw > max_chev_w || ch < min_chev_h || ch > max_chev_h {
        return false;
    }

    // 3. Immediately right of the `<` chevron (`QUIT [ESC]` / `BACK [ESC]` / `ВЫХОД [ESC]` / `НАЗАД [ESC]`):
    //    require BOTH a dark translucent pill backdrop AND crisp white UI text strokes!
    let pad_y = (5.0 * res_k).round().max(2.0) as usize;
    let pill_y0 = chev_y0.saturating_sub(pad_y);
    let pill_y1 = (chev_y1 + pad_y + 1).min(h);
    let pill_x0 = (chev_x1 + 2).min(w);
    let pill_x1 = (chev_x1 + (165.0 * res_k).round().max(48.0) as usize).min(w);
    if pill_x1 <= pill_x0 + 20 || pill_y1 <= pill_y0 + 8 {
        return false;
    }

    let mut pill_dark = 0u32;
    let mut pill_white = 0u32;
    let mut pill_tot = 0u32;
    let mut white_transitions = 0u32;
    for y in pill_y0..pill_y1 {
        let row = roi.row_bytes(y as u32);
        let mut prev_w = false;
        for x in pill_x0..pill_x1 {
            let off = x * 4;
            let (b, g, r) = (row[off], row[off + 1], row[off + 2]);
            let is_w = is_bright_text(b, g, r);
            if is_w {
                pill_white += 1;
                if !prev_w {
                    white_transitions += 1;
                }
            } else if b.max(g).max(r) <= 72 {
                pill_dark += 1;
            }
            prev_w = is_w;
            pill_tot += 1;
        }
    }
    if pill_tot < 120 {
        return false;
    }
    pill_dark * 100 >= pill_tot * 38
        && pill_white * 1000 >= pill_tot * 35
        && pill_white * 100 <= pill_tot * 42
        && white_transitions >= 18
}
