use std::sync::LazyLock;

use crate::capture::Frame;
use crate::vision::{match_template_ncc, resize_bgra, GrayImage, NccTemplate};

/// The killer's hook counter can confirm a live HUD in a one-survivor match,
/// where the general HUD check sees only a single dim nickname.
pub fn killer_match_hud_visible(frame: &Frame, hud_scale_pct: i32) -> bool {
    static HOOK_COUNTER_V103: LazyLock<Option<NccTemplate>> = LazyLock::new(|| {
        NccTemplate::from_png_bytes(include_bytes!("../../assets/ui/hud/killer-hook-counter-v103.png"))
    });
    static HOOK_COUNTER_LEGACY: LazyLock<Option<NccTemplate>> = LazyLock::new(|| {
        NccTemplate::from_png_bytes(include_bytes!("../../assets/ui/hud/killer-hook-counter.png"))
    });
    let res_scale = frame.ui_ref_scale();
    let hud_scale = (hud_scale_pct as f32 / 100.0).clamp(0.65, 1.15);
    let scale = res_scale * hud_scale;
    let x = (125.0 * scale).round() as i32;
    let y = frame.hud_y_px(828.0, hud_scale_pct).round() as i32;
    let half_w = (26.0 * scale).round() as i32;
    let half_h = (30.0 * scale).round() as i32;
    let region = frame.crop(x - half_w, y - half_h, 2 * half_w, 2 * half_h);
    if !region.is_valid() {
        return false;
    }
    let region = resize_bgra(&region, 52, 60);
    let gray = GrayImage::from_bgra(&region);
    HOOK_COUNTER_V103
        .as_ref()
        .is_some_and(|tpl| match_template_ncc(&gray, tpl, 2).0 >= 0.78)
        || HOOK_COUNTER_LEGACY
            .as_ref()
            .is_some_and(|tpl| match_template_ncc(&gray, tpl, 2).0 >= 0.78)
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
            // Path A: Classic full-crimson Lobby button (white `PLAY`/`READY` letters inside crimson).
            // Verify vertical button bounds so tall red walls, lockers, jackets, or floors touching
            // the top/bottom crop edges never pass as a bounded horizontal Lobby action bar.
            if best_run >= min_run_classic
                && inner_tot >= 40
                && inner_red * 100 >= inner_tot * 42
                && inner_white >= 4
                && inner_white * 100 <= inner_tot * 38
            {
                let row_red_pct = |ry: usize| -> u32 {
                    let mut rr = 0u32;
                    let mut rt = 0u32;
                    let mut rx = ix0;
                    while rx < ix1 {
                        let (b, g, r) = bottom_right.pixel_bgr(rx as u32, ry as u32);
                        if is_crimson(b, g, r) {
                            rr += 1;
                        }
                        rt += 1;
                        rx += col_step;
                    }
                    if rt == 0 { 0 } else { (rr * 100) / rt }
                };
                let mut red_top = y0;
                while red_top > 0 && row_red_pct(red_top.saturating_sub(2)) >= 28 {
                    red_top = red_top.saturating_sub(2);
                }
                let mut red_bot = (y0 + bar_h).min(h.saturating_sub(1));
                while red_bot + 2 < h && row_red_pct(red_bot + 2) >= 28 {
                    red_bot += 2;
                }
                let span_h = red_bot.saturating_sub(red_top);
                let above_y = red_top.saturating_sub(8);
                let below_y = (red_bot + 8).min(h.saturating_sub(1));
                if red_top >= (h * 12) / 100
                    && red_bot < (h * 93) / 100
                    && span_h <= (h * 45) / 100
                    && row_red_pct(above_y) < 18
                    && row_red_pct(below_y) < 18
                {
                    return true;
                }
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
                let mut left_dark = 0u32;
                let mut left_white = 0u32;
                let mut left_tot = 0u32;
                let mut bx = box_x0;
                while bx < box_x1 {
                    let in_left_box = bx < best_start;
                    let mut by = y0;
                    while by < y0 + bar_h {
                        let (b, g, r) = bottom_right.pixel_bgr(bx as u32, by as u32);
                        if is_crimson(b, g, r) {
                            box_red += 1;
                        } else if is_bright_label(b, g, r) {
                            box_white += 1;
                            if in_left_box {
                                left_white += 1;
                            }
                        } else if is_dark_button(b, g, r) {
                            box_dark += 1;
                            if in_left_box {
                                left_dark += 1;
                            }
                        }
                        box_tot += 1;
                        if in_left_box {
                            left_tot += 1;
                        }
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
                // Require genuine white label text on the dark left button box (`left_white >= 5`)
                // so a glowing red perk diamond with a white perk icon inside cannot pass Path B.
                if box_tot >= 60
                    && left_tot >= 24
                    && left_white >= 5
                    && left_dark * 100 >= left_tot * 42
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
            // Path C: Survivor/Killer Lobby `READY` split button (crimson brush stroke with white
            // `READY`/`PLAY` text on the LEFT, paired with a dark right-hand tally-mark box).
            let min_run_ready_left = ((ref_w * 20) / 100).max(24);
            if best_run >= min_run_ready_left
                && inner_tot >= 32
                && inner_red * 100 >= inner_tot * 38
                && inner_white >= 5
                && inner_white * 100 <= inner_tot * 38
            {
                // Count horizontal white text transitions inside the crimson left brush so a solid
                // white perk glyph icon inside a glowing red perk diamond cannot match.
                let mut inner_trans = 0u32;
                let mut iy = y0;
                while iy < y0 + bar_h {
                    let mut prev_w = false;
                    let mut ix = ix0;
                    while ix < ix1 {
                        let (b, g, r) = bottom_right.pixel_bgr(ix as u32, iy as u32);
                        let is_w = is_bright_label(b, g, r);
                        if is_w && !prev_w {
                            inner_trans += 1;
                        }
                        prev_w = is_w;
                        ix += 1;
                    }
                    iy += 2;
                }
                let right_x0 = best_end;
                let right_x1 = (best_end + bar_h * 6).min(x1);
                if inner_trans >= 14 && right_x1 > right_x0 + 24 {
                    let mut r_dark = 0u32;
                    let mut r_white = 0u32;
                    let mut r_tot = 0u32;
                    let mut rx = right_x0;
                    while rx < right_x1 {
                        let mut ry = y0;
                        while ry < y0 + bar_h {
                            let (b, g, r) = bottom_right.pixel_bgr(rx as u32, ry as u32);
                            if is_bright_label(b, g, r) {
                                r_white += 1;
                            } else if is_dark_button(b, g, r) {
                                r_dark += 1;
                            }
                            r_tot += 1;
                            ry += 2;
                        }
                        rx += col_step;
                    }
                    let margin_red_low_c = |my: usize| -> bool {
                        if my >= h {
                            return true;
                        }
                        let mut mr = 0u32;
                        let mut mt = 0u32;
                        let mut mx = best_start;
                        while mx < right_x1 {
                            let (b, g, r) = bottom_right.pixel_bgr(mx as u32, my as u32);
                            if is_crimson(b, g, r) {
                                mr += 1;
                            }
                            mt += 1;
                            mx += col_step;
                        }
                        mt == 0 || mr * 100 < mt * 18
                    };
                    let above_y = y0.saturating_sub((bar_h / 2).max(6));
                    let below_y = (y0 + bar_h + (bar_h / 2).max(6)).min(h.saturating_sub(1));
                    if r_tot >= 40
                        && r_dark * 100 >= r_tot * 48
                        && r_white * 100 <= r_tot * 32
                        && margin_red_low_c(above_y)
                        && margin_red_low_c(below_y)
                    {
                        return true;
                    }
                }
            }
        }
        y0 += y_step;
    }
    false
}

/// Instant (< 0.1 ms) zero-OCR detector for DBD's Post-Match Tally / Scoreboard bottom-right
/// `CONTINUE |` / `ПРОДОЛЖИТЬ |` button (dark bordered box with wide crisp white label and a
/// narrow vertical crimson accent bar at its right inner edge).
/// Distinguishes `CONTINUE` (`text_span >= 62px@1080p`, `trans >= 95`) from the narrow 4-letter
/// mid-match pause `QUIT |` (`~44px`, `~83`) AND callers additionally require `!menu_esc_bar`!
pub fn is_post_match_continue_bar(bottom_right: &Frame) -> bool {
    if !bottom_right.is_valid() || bottom_right.width < 120 || bottom_right.height < 60 {
        return false;
    }
    let w = bottom_right.width as usize;
    let h = bottom_right.height as usize;
    // Anchor scale to bottom-right ROI height (`195px` at 1080p) so 720p..4K & ultrawide match cleanly.
    let res_k = (h as f32 / 195.0).clamp(0.5, 2.5);

    let is_accent_red = |b: u8, g: u8, r: u8| -> bool {
        let rg = r.saturating_sub(g);
        let gb = g.saturating_sub(b);
        r >= 80 && rg >= 35 && r >= b.saturating_add(35) && u32::from(gb) * 3 <= u32::from(rg)
    };
    let is_bright_text = |b: u8, g: u8, r: u8| -> bool {
        let min_c = b.min(g).min(r);
        let max_c = b.max(g).max(r);
        min_c >= 150 && max_c - min_c <= 50
    };

    let x_start = (w * 52) / 100;
    let x_end = w.saturating_sub((6.0 * res_k).round().max(3.0) as usize);
    let y_start = (h * 35) / 100;
    let y_end = (h * 92) / 100;
    let min_bar_h = (16.0 * res_k).round().max(8.0) as usize;
    let max_bar_h = (46.0 * res_k).round().max(22.0) as usize;
    let max_bar_w = (14.0 * res_k).round().max(6.0) as usize;
    let box_w = (172.0 * res_k).round().max(64.0) as usize;
    let bar_gap = (5.0 * res_k).round().max(2.0) as usize;
    let min_span_x = (62.0 * res_k).round().max(24.0) as usize;
    let min_trans = (95.0 * res_k).round().max(40.0) as u32;

    let mut x = x_start;
    while x < x_end {
        let mut best_run = 0usize;
        let mut ry0 = 0usize;
        let mut ry1 = 0usize;
        let mut cur_run = 0usize;
        let mut cur_y0 = y_start;
        for y in y_start..y_end {
            let (b, g, r) = bottom_right.pixel_bgr(x as u32, y as u32);
            if is_accent_red(b, g, r) {
                if cur_run == 0 {
                    cur_y0 = y;
                }
                cur_run += 1;
                if cur_run > best_run {
                    best_run = cur_run;
                    ry0 = cur_y0;
                    ry1 = y;
                }
            } else {
                cur_run = 0;
            }
        }
        if best_run >= min_bar_h && best_run <= max_bar_h {
            // Confirm this vertical crimson stripe is genuinely narrow (`<= max_bar_w`, not a red wall/bar)
            // and vertically bounded (non-red cleanly above and below).
            let mid_y = (ry0 + ry1) / 2;
            let mut bar_left = x;
            while bar_left > x_start
                && x - bar_left <= max_bar_w
                && {
                    let (b, g, r) = bottom_right.pixel_bgr((bar_left - 1) as u32, mid_y as u32);
                    is_accent_red(b, g, r)
                }
            {
                bar_left -= 1;
            }
            let mut bar_right = x;
            while bar_right + 1 < w
                && bar_right - bar_left <= max_bar_w
                && {
                    let (b, g, r) = bottom_right.pixel_bgr((bar_right + 1) as u32, mid_y as u32);
                    is_accent_red(b, g, r)
                }
            {
                bar_right += 1;
            }
            let bar_w = bar_right - bar_left + 1;
            let above_y = ry0.saturating_sub((8.0 * res_k).round().max(4.0) as usize);
            let below_y = (ry1 + (8.0 * res_k).round().max(4.0) as usize).min(h - 1);
            let (ab, ag, ar) = bottom_right.pixel_bgr(x as u32, above_y as u32);
            let (bb, bg, br) = bottom_right.pixel_bgr(x as u32, below_y as u32);
            // Verify vertical stripe straightness (top & bottom rows stay bounded horizontally
            // inside `bar_left..=bar_right`, rejecting diagonal red Cenobite chains crossing perks!).
            let top_y = (ry0 + 1).min(mid_y);
            let bot_y = ry1.saturating_sub(1).max(mid_y);
            let left_out = bar_left.saturating_sub(2);
            let right_out = (bar_right + 2).min(w - 1);
            let straight_bar = {
                let is_red_at = |px: usize, py: usize| {
                    let (b, g, r) = bottom_right.pixel_bgr(px as u32, py as u32);
                    is_accent_red(b, g, r)
                };
                !is_red_at(left_out, top_y)
                    && !is_red_at(left_out, bot_y)
                    && !is_red_at(right_out, top_y)
                    && !is_red_at(right_out, bot_y)
            };
            if bar_w <= max_bar_w
                && straight_bar
                && !is_accent_red(ab, ag, ar)
                && !is_accent_red(bb, bg, br)
            {
                let bx1 = bar_left.saturating_sub(bar_gap);
                let bx0 = bar_left.saturating_sub(box_w);
                if bx1 > bx0 + min_span_x {
                    // Confirm clean low-red margins above AND below the full button box
                    // (rejects red killer screen overlays / Cenobite barbed chains wrapping around perks).
                    let margin_red_low = |my: usize| -> bool {
                        let row = bottom_right.row_bytes(my as u32);
                        let mut mr = 0u32;
                        let mut mt = 0u32;
                        for xx in (bx0..=bar_right).step_by(2) {
                            let off = xx * 4;
                            if is_accent_red(row[off], row[off + 1], row[off + 2]) {
                                mr += 1;
                            }
                            mt += 1;
                        }
                        mt == 0 || mr * 100 < mt * 15
                    };
                    if !margin_red_low(above_y) || !margin_red_low(below_y) {
                        x = bar_right + 2;
                        continue;
                    }
                    let mut dark = 0u32;
                    let mut white = 0u32;
                    let mut red_in_box = 0u32;
                    let mut tot = 0u32;
                    let mut trans = 0u32;
                    let mut min_wx = bx1;
                    let mut max_wx = bx0;
                    for y in ry0..=ry1 {
                        let row = bottom_right.row_bytes(y as u32);
                        let mut prev_w = false;
                        for xx in bx0..bx1 {
                            let off = xx * 4;
                            let (b, g, r) = (row[off], row[off + 1], row[off + 2]);
                            let is_w = is_bright_text(b, g, r);
                            if is_w {
                                white += 1;
                                if !prev_w {
                                    trans += 1;
                                }
                                min_wx = min_wx.min(xx);
                                max_wx = max_wx.max(xx);
                            } else if is_accent_red(b, g, r) {
                                red_in_box += 1;
                            } else if b.max(g).max(r) <= 68 {
                                dark += 1;
                            }
                            prev_w = is_w;
                            tot += 1;
                        }
                    }
                    let text_span = if max_wx >= min_wx { max_wx - min_wx + 1 } else { 0 };
                    if tot >= 400
                        && dark * 100 >= tot * 55
                        && red_in_box * 100 <= tot * 5
                        && white * 1000 >= tot * 50
                        && white * 100 <= tot * 32
                        && trans >= min_trans
                        && text_span >= min_span_x
                    {
                        return true;
                    }
                }
            }
            x = bar_right + 2;
            continue;
        }
        x += 1;
    }
    false
}

/// Instant (< 0.08 ms) zero-OCR detector for DBD's unmistakable bottom-left `< QUIT [ESC]` /
/// `< BACK [ESC]` / `< LEAVE PARTY [ESC]` menu navigation pill present in the Main Menu, Play
/// Submenu, Killer/Survivor Lobbies, Friends Panel, Custom Game, Bloodweb, Loadout, Store, and
/// Pause Menu — NEVER in live gameplay!
/// Runs directly on the already-captured left HUD strip (works across all languages and 70..115% UI scales).
pub fn is_menu_esc_bar(left_hud: &Frame) -> bool {
    if !left_hud.is_valid() || left_hud.width < 120 || left_hud.height < 360 {
        return false;
    }
    let res_k = left_hud.ui_ref_scale();
    let rx0 = (48.0 * res_k).round() as i32;
    // Covers `< BACK/QUIT/LEAVE PARTY [ESC]` across 70..115% UI scales (1080p y=982..1035)
    // and Friends glowing red brush (y=986..1028), while excluding upper 100% HUD survivor
    // Visceral addons (y=915..970) and sidebar `!` notification badges (y=940..970).
    let ry0 = (left_hud.height as f32 - 108.0 * res_k).round().max(0.0) as i32;
    let rw = (260.0 * res_k).round().max(40.0) as i32;
    let rh = (80.0 * res_k).round().max(24.0) as i32;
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

    let left_limit = (w * 42) / 100;
    let min_chev_px = (28.0 * res_k * res_k).round().max(10.0) as u32;
    let max_chev_w = (30.0 * res_k).round().max(10.0) as usize;
    let min_chev_h = (10.0 * res_k).round().max(5.0) as usize;
    let max_chev_h = (42.0 * res_k).round().max(16.0) as usize;
    let pad_y = (5.0 * res_k).round().max(3.0) as usize;

    // 1. Fast zero-alloc crimson prescan: skip `red_mask` + `connected_components` on 99%+ of
    //    live gameplay frames where there is no crimson chevron/brush in the bottom-left pill area!
    let total_px = (w * h).max(1) as u32;
    let mut total_red = 0u32;
    let mut left_red = 0u32;
    for y in 0..h {
        let row = roi.row_bytes(y as u32);
        for x in 0..w {
            let off = x * 4;
            if is_chevron_red(row[off], row[off + 1], row[off + 2]) {
                total_red += 1;
                if x < left_limit {
                    left_red += 1;
                }
            }
        }
    }
    if left_red == 0 || total_red < min_chev_px || total_red * 100 > total_px * 45 {
        return false;
    }

    // Reuse thread-local scratch buffers so even red-accent gameplay scenes allocate 0 bytes.
    use std::cell::RefCell;
    thread_local! {
        static ESC_SCRATCH: RefCell<(Vec<u8>, Vec<bool>, Vec<(usize, usize)>, Vec<crate::vision::ConnectedComp>)> =
            const { RefCell::new((Vec::new(), Vec::new(), Vec::new(), Vec::new())) };
    }
    ESC_SCRATCH.with(|cell| {
        let mut scratch = cell.borrow_mut();
        let (red_mask, visited, stack, comps) = &mut *scratch;
        red_mask.clear();
        red_mask.resize(w * h, 0);
        for y in 0..h {
            let row = roi.row_bytes(y as u32);
            let row_off = y * w;
            for x in 0..w {
                let off = x * 4;
                if is_chevron_red(row[off], row[off + 1], row[off + 2]) {
                    red_mask[row_off + x] = 1;
                }
            }
        }
        crate::vision::connected_components_into(red_mask, w as u32, h as u32, visited, stack, comps);

        // 2. Path A: Standard compact crimson `<` chevron cluster immediately left of a dark translucent
        //    pill with crisp white UI text (`QUIT [ESC]` / `BACK [ESC]` / `LEAVE PARTY [ESC]` / `НАЗАД [ESC]`).
        //    Using connected components prevents campfire embers or red `!` badges above the pill from
        //    merging into the `<` chevron's bounding box!
        for c in comps.iter() {
            let cw = c.width() as usize;
            let ch = c.height() as usize;
            let cy0 = c.min_y as usize;
            let cy1 = c.max_y as usize;
            if (c.min_x as usize) >= left_limit
                || c.area < min_chev_px
                || cw < 3
                || cw > max_chev_w
                || ch < min_chev_h
                || ch > max_chev_h
                // Real `<` chevrons sit vertically bounded inside the dark pill; reject red
                // survivor addons / badges clipped across the top or bottom ROI boundary.
                || cy0 <= 1
                || cy1 + 2 >= h
            {
                continue;
            }
            let pill_y0 = cy0.saturating_sub(pad_y);
            let pill_y1 = (cy1 + pad_y + 1).min(h);
            let pill_x0 = (c.max_x as usize + 2).min(w);
            let pill_x1 = (c.max_x as usize + (165.0 * res_k).round().max(48.0) as usize).min(w);
            if pill_x1 <= pill_x0 + 20 || pill_y1 <= pill_y0 + 8 {
                continue;
            }
            let top_border_end = cy0.saturating_sub(1);
            let bot_border_start = (cy1 + 2).min(pill_y1);
            let mut pill_dark = 0u32;
            let mut pill_white = 0u32;
            let mut pill_red = 0u32;
            let mut pill_tot = 0u32;
            let mut inner_white = 0u32;
            let mut inner_tot = 0u32;
            let mut top_white = 0u32;
            let mut top_tot = 0u32;
            let mut bot_white = 0u32;
            let mut bot_tot = 0u32;
            let mut white_transitions = 0u32;
            for y in pill_y0..pill_y1 {
                let row = roi.row_bytes(y as u32);
                let mask_row = y * w;
                let mut prev_w = false;
                let in_top = y < top_border_end;
                let in_bot = y >= bot_border_start;
                let in_inner = y >= cy0 && y <= cy1;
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
                    if red_mask[mask_row + x] != 0 {
                        pill_red += 1;
                    }
                    if in_inner {
                        inner_tot += 1;
                        if is_w {
                            inner_white += 1;
                        }
                    } else if in_top {
                        top_tot += 1;
                        if is_w {
                            top_white += 1;
                        }
                    } else if in_bot {
                        bot_tot += 1;
                        if is_w {
                            bot_white += 1;
                        }
                    }
                    prev_w = is_w;
                    pill_tot += 1;
                }
            }
            // Single-line dark pill invariants:
            // - Virtually zero crimson clutter inside the dark text box (rejects split Visceral
            //   red addons whose right red half lands inside `pill_x0..pill_x1`).
            // - Top & bottom dark padding strips carry <= 30% of the inner text line's white
            //   density (rejects tall white survivor Med-Kit/Toolbox icons extending past the band).
            let clean_borders = inner_white > 0
                && (top_tot == 0
                    || u64::from(top_white) * u64::from(inner_tot) * 10
                        <= u64::from(inner_white) * u64::from(top_tot) * 3)
                && (bot_tot == 0
                    || u64::from(bot_white) * u64::from(inner_tot) * 10
                        <= u64::from(inner_white) * u64::from(bot_tot) * 3);
            if pill_tot >= 120
                && pill_dark * 100 >= pill_tot * 38
                && pill_red * 100 <= pill_tot * 4
                && pill_white * 1000 >= pill_tot * 35
                && pill_white * 100 <= pill_tot * 42
                && white_transitions >= 18
                && clean_borders
            {
                return true;
            }
        }

        // 3. Path B: Glowing red-brush `< BACK [ESC]` / `< QUIT [ESC]` button (Friends Panel & hovered
        //    ESC button), where a horizontally bounded crimson brush stroke spans behind the white label
        //    with clean non-red margins above and below.
        let min_glow_w = (90.0 * res_k).round().max(36.0) as usize;
        let min_glow_h = (20.0 * res_k).round().max(10.0) as usize;
        let max_glow_h = (60.0 * res_k).round().max(26.0) as usize;
        let min_glow_area = (1200.0 * res_k * res_k).round().max(240.0) as u32;
        let margin_pad = (8.0 * res_k).round().max(4.0) as usize;
        for c in comps.iter() {
            let cw = c.width() as usize;
            let ch = c.height() as usize;
            let cy0 = c.min_y as usize;
            let cy1 = c.max_y as usize;
            let cx0 = c.min_x as usize;
            let cx1 = c.max_x as usize;
            if cx0 >= left_limit
                || c.area < min_glow_area
                || cw < min_glow_w
                || ch < min_glow_h
                || ch > max_glow_h
                || cy0 < (h * 6) / 100
                || cy1 >= (h * 94) / 100
            {
                continue;
            }
            let row_red_low = |ry: usize| -> bool {
                let mut rr = 0u32;
                let mut rt = 0u32;
                for x in cx0..=cx1 {
                    if red_mask[ry * w + x] != 0 {
                        rr += 1;
                    }
                    rt += 1;
                }
                rt == 0 || rr * 100 < rt * 20
            };
            let above_y = cy0.saturating_sub(margin_pad);
            let below_y = (cy1 + margin_pad).min(h - 1);
            if !row_red_low(above_y) || !row_red_low(below_y) {
                continue;
            }
            let mut box_red = 0u32;
            let mut box_white = 0u32;
            let mut box_tot = 0u32;
            let mut white_transitions = 0u32;
            for y in cy0..=cy1 {
                let row = roi.row_bytes(y as u32);
                let mut prev_w = false;
                for x in cx0..=cx1 {
                    let off = x * 4;
                    let (b, g, r) = (row[off], row[off + 1], row[off + 2]);
                    let is_w = is_bright_text(b, g, r);
                    if is_w {
                        box_white += 1;
                        if !prev_w {
                            white_transitions += 1;
                        }
                    } else if red_mask[y * w + x] != 0 {
                        box_red += 1;
                    }
                    prev_w = is_w;
                    box_tot += 1;
                }
            }
            if box_tot >= 400
                && box_red * 100 >= box_tot * 28
                && box_white * 1000 >= box_tot * 35
                && box_white * 100 <= box_tot * 38
                && white_transitions >= 28
            {
                return true;
            }
        }
        false
    })
}
