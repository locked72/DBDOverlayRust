use super::*;

#[inline(always)]
fn bgr_sv_fast(b: u8, g: u8, r: u8) -> (u8, u8) {
    let max = r.max(g).max(b);
    let min = r.min(g).min(b);
    let diff = max - min;
    if max == 0 || diff == 0 {
        return (0, max);
    }
    let s = ((u32::from(diff) * 255) / u32::from(max)) as u8;
    (s, max)
}

#[inline(always)]
fn bgr_hue_cv_from_extrema(b: u8, g: u8, r: u8, max: u8, diff: u8) -> u8 {
    let d = diff as f32;
    let h_deg = if max == r {
        60.0 * ((g as f32 - b as f32) / d)
    } else if max == g {
        60.0 * (2.0 + (b as f32 - r as f32) / d)
    } else {
        60.0 * (4.0 + (r as f32 - g as f32) / d)
    };
    let h_deg = if h_deg < 0.0 { h_deg + 360.0 } else { h_deg };
    ((h_deg * 0.5).round() as i32).clamp(0, 179) as u8
}

pub(super) fn band_colours_excluding_portrait(
    frame: &Frame,
    x: i32,
    y: i32,
    w: i32,
    h: i32,
    pcx: i32,
    pcy: i32,
    pr: i32,
) -> (f32, f32, f32, f32) {
    let left = x.clamp(0, frame.width as i32);
    let top = y.clamp(0, frame.height as i32);
    let right = x.saturating_add(w).clamp(0, frame.width as i32);
    let bottom = y.saturating_add(h).clamp(0, frame.height as i32);
    let pr2 = pr.saturating_mul(pr);
    let step = ((frame.height / 540).max(2)) as usize;
    let (mut blue, mut gold, mut red, mut slate, mut total) = (0u32, 0u32, 0u32, 0u32, 0u32);
    for yy in (top..bottom).step_by(step) {
        let dy = yy - pcy;
        let dy2 = dy.saturating_mul(dy);
        let row = frame.row_bytes(yy as u32);
        for xx in (left..right).step_by(step) {
            let dx = xx - pcx;
            if dx.saturating_mul(dx) + dy2 <= pr2 {
                continue;
            }
            let off = (xx as usize) * 4;
            let (b, g, r) = (row[off], row[off + 1], row[off + 2]);
            let max_c = b.max(g).max(r);
            total += 1;
            // Fast integer prefilter: all four classes require V >= 24; pure grays skip Hue entirely.
            if max_c < 24 {
                continue;
            }
            let min_c = b.min(g).min(r);
            let diff = max_c - min_c;
            if diff == 0 {
                slate += u32::from(max_c >= 26 && max_c <= 168);
                continue;
            }
            let ss = ((u32::from(diff) * 255) / u32::from(max_c)) as u8;
            let vv = max_c;
            slate += u32::from(ss <= 95 && (26..=168).contains(&vv));
            let maybe_blue = (14..=148).contains(&ss) && (24..=158).contains(&vv);
            let maybe_gold = ss >= 34 && vv >= 48;
            let maybe_red = ss > 145 && vv > 60;
            if !maybe_blue && !maybe_gold && !maybe_red {
                continue;
            }
            let hh = bgr_hue_cv_from_extrema(b, g, r, max_c, diff);
            // ReShade-resilient ceilings: Vibrance/Curves/LiftGammaGain raise Tab band S & V above stock!
            blue += u32::from(maybe_blue && (76..=124).contains(&hh));
            gold += u32::from(maybe_gold && (6..=42).contains(&hh));
            red += u32::from(maybe_red && !(8..=172).contains(&hh));
        }
    }
    let total = total.max(1);
    (
        blue as f32 / total as f32,
        gold as f32 / total as f32,
        red as f32 / total as f32,
        slate as f32 / total as f32,
    )
}

/// Background-invariant 4-quadrant diamond frame alignment score.
/// Anchors on the measured DBD dark 45° rotated diamond border (`nd ∈ [0.80, 0.91]`, i.e. `d ∈ [21, 24]`
/// at 1080p) between the brighter interior (`[0.54, 0.75]`) and exterior backdrop (`[0.98, 1.10]`),
/// ignoring pure white `III` tier ticks and the white survivor silhouette above slot 0 without ever
/// degenerating to `-inf` on bright snow/sky backdrops.
pub(super) fn perk_center_symmetry_score_aniso(
    frame: &Frame,
    cx: i32,
    cy: i32,
    half_x: i32,
    half_y: i32,
) -> f32 {
    if !frame.is_valid() || half_x <= 0 || half_y <= 0 {
        return f32::NEG_INFINITY;
    }
    let ext_x = ((half_x as f32 * 1.12).ceil() as i32).max(half_x + 3).max(12);
    let ext_y = ((half_y as f32 * 1.12).ceil() as i32).max(half_y + 3).max(12);
    let x0 = cx - ext_x;
    let y0 = cy - ext_y;
    let side_w = ext_x * 2;
    let side_h = ext_y * 2;
    if x0 < 0
        || y0 < 0
        || x0 + side_w > frame.width as i32
        || y0 + side_h > frame.height as i32
    {
        return f32::NEG_INFINITY;
    }
    let c_x = ext_x as f32;
    let c_y = ext_y as f32;
    let inv_hx = 1.0 / half_x as f32;
    let inv_hy = 1.0 / half_y as f32;
    let mut in_sum = [0.0f32; 4];
    let mut in_cnt = [0u32; 4];
    let mut border_sum = [0.0f32; 4];
    let mut border_cnt = [0u32; 4];
    let mut border_raw_sum = [0.0f32; 4];
    let mut border_raw_cnt = [0u32; 4];
    let mut out_sum = [0.0f32; 4];
    let mut out_cnt = [0u32; 4];
    let mut out_any = [false; 4];
    let step = (((half_x.min(half_y) + 6) / 18).max(1)) as usize;
    let sw_u = side_w as usize;
    let sh_u = side_h as usize;
    let x0_u = x0 as usize;
    for y in (0..sh_u).step_by(step) {
        let dy = y as f32 + 0.5 - c_y;
        let nay = dy.abs() * inv_hy;
        let q_y = usize::from(dy >= 0.0) << 1;
        let row = frame.row_bytes((y0 + y as i32) as u32);
        for x in (0..sw_u).step_by(step) {
            let dx = x as f32 + 0.5 - c_x;
            let nd = dx.abs() * inv_hx + nay;
            if (0.54..=0.75).contains(&nd) {
                let off = (x0_u + x) * 4;
                let (s, v) = bgr_sv_fast(row[off], row[off + 1], row[off + 2]);
                let q = q_y | usize::from(dx >= 0.0);
                // Both white perk artwork and colored rarity fill sit above the dark border groove.
                in_sum[q] += (v.min(200) as f32) + (s as f32 * 0.25);
                in_cnt[q] += 1;
            } else if (0.80..=0.91).contains(&nd) {
                let off = (x0_u + x) * 4;
                let (s, v) = bgr_sv_fast(row[off], row[off + 1], row[off + 2]);
                let q = q_y | usize::from(dx >= 0.0);
                border_raw_sum[q] += v as f32;
                border_raw_cnt[q] += 1;
                // Ignore bright white Tier-3 `III` ticks that cross the top-right diamond frame.
                if q == 1 && s <= 52 && v >= 165 {
                    continue;
                }
                border_sum[q] += v as f32;
                border_cnt[q] += 1;
            } else if (0.98..=1.10).contains(&nd) {
                let off = (x0_u + x) * 4;
                let (s, v) = bgr_sv_fast(row[off], row[off + 1], row[off + 2]);
                let q = q_y | usize::from(dx >= 0.0);
                out_any[q] = true;
                // Ignore white `III` ticks (top-right) and white survivor silhouette above slot 0 (top-left).
                if q_y == 0 && s <= 52 && v >= 165 {
                    continue;
                }
                out_sum[q] += v.min(140) as f32;
                out_cnt[q] += 1;
            }
        }
    }
    let mut edge_scores = [0.0f32; 4];
    for q in 0..4 {
        if in_cnt[q] == 0 || border_raw_cnt[q] == 0 || !out_any[q] {
            return f32::NEG_INFINITY;
        }
        let in_mean = in_sum[q] / in_cnt[q] as f32;
        let border_mean = if border_cnt[q] > 0 {
            border_sum[q] / border_cnt[q] as f32
        } else {
            border_raw_sum[q] / border_raw_cnt[q] as f32
        };
        // If all exterior pixels in a top quadrant were bright snow/sky (`v >= 165`), treat
        // exterior as capped bright (`140.0`) rather than aborting with `-inf`.
        let out_mean = if out_cnt[q] > 0 {
            out_sum[q] / out_cnt[q] as f32
        } else {
            140.0
        };
        let in_drop = in_mean - border_mean;
        let out_drop = (out_mean - border_mean).max(-12.0);
        edge_scores[q] = in_drop + 0.55 * out_drop;
    }
    let min_edge = edge_scores.into_iter().fold(f32::INFINITY, f32::min);
    let mean_edge = edge_scores.iter().sum::<f32>() * 0.25;
    // Normalized luma-unit alignment score (~90..150 on-center, sharp drop off-center, never saturates).
    min_edge * 0.65 + mean_edge * 0.35
}

/// Real DBD perk diamond detector (supports normal, ReShade, bright snow, dark fade-in,
/// and Protanopia/Deuteranopia/Tritanopia colorblind filters while rejecting empty slots,
/// flat UI bars, and saturated red notification popups).
#[cfg(test)]
pub fn perk_diamond_score(frame: &Frame, cx: i32, cy: i32, half: i32) -> f32 {
    perk_diamond_score_aniso(frame, cx, cy, half, half, 1)
}

#[inline(always)]
fn is_saturated_red_notification_pixel(b: u8, g: u8, r: u8, max_c: u8, diff: u8, sat: u8) -> bool {
    // Deep crimson/burgundy notification banners (`terrifier-invalid-perk`: S_avg ≈ 215, 47% >= 155)
    // vs Tier-1 amber perks under 100% Tritanopia (`S ∈ [120, 140]`): 155 separates both cleanly.
    if sat < 155 || max_c < 45 {
        return false;
    }
    let hue = bgr_hue_cv_from_extrema(b, g, r, max_c, diff);
    !(14..=165).contains(&hue)
}

fn inner_diamond_stats(
    frame: &Frame,
    cx: i32,
    cy: i32,
    half_x: i32,
    half_y: i32,
) -> Option<(u32, u32, f64)> {
    if !frame.is_valid() || half_x <= 0 || half_y <= 0 {
        return None;
    }
    let x0 = (cx - half_x).clamp(0, frame.width as i32);
    let y0 = (cy - half_y).clamp(0, frame.height as i32);
    let x1 = (cx + half_x).clamp(0, frame.width as i32);
    let y1 = (cy + half_y).clamp(0, frame.height as i32);
    let cw = (x1 - x0) as usize;
    let ch = (y1 - y0) as usize;
    if cw < 12 || ch < 12 {
        return None;
    }
    let hw = cw as f32 * 0.5;
    let hh = ch as f32 * 0.5;
    let inv_hx = 1.0 / hw.max(1.0);
    let inv_hy = 1.0 / hh.max(1.0);
    let step = (((half_x.min(half_y) + 6) / 24).max(1)) as usize;
    let x0_u = x0 as usize;
    let mut cnt = 0u32;
    let mut red_px = 0u32;
    let mut luma_sum = 0.0f64;
    let mut luma_sq = 0.0f64;
    for y in (0..ch).step_by(step) {
        let nay = (y as f32 + 0.5 - hh).abs() * inv_hy;
        let row = frame.row_bytes((y0 + y as i32) as u32);
        for x in (0..cw).step_by(step) {
            if (x as f32 + 0.5 - hw).abs() * inv_hx + nay <= 0.72 {
                let off = (x0_u + x) * 4;
                let (b, g, r) = (row[off], row[off + 1], row[off + 2]);
                let max_c = r.max(g).max(b);
                let min_c = r.min(g).min(b);
                let diff = max_c - min_c;
                let sat = if max_c == 0 || diff == 0 {
                    0
                } else {
                    ((u32::from(diff) * 255) / u32::from(max_c)) as u8
                };
                if is_saturated_red_notification_pixel(b, g, r, max_c, diff, sat) {
                    red_px += 1;
                }
                let luma = 0.114 * b as f64 + 0.587 * g as f64 + 0.299 * r as f64;
                luma_sum += luma;
                luma_sq += luma * luma;
                cnt += 1;
            }
        }
    }
    if cnt < 24 {
        return None;
    }
    let mean = luma_sum / cnt as f64;
    let std_dev = (luma_sq / cnt as f64 - mean * mean).max(0.0).sqrt();
    Some((cnt, red_px, std_dev))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum LockedSlotKind {
    FlatEmpty,
    Clean,
    RedContaminated,
}

/// Classifies an already-locked scoreboard grid slot before direct-frame `resolve_strict`:
/// skips flat empty dark slate slots (`luma_std < 13`) and tags heavily red-contaminated cells
/// (`red_px * 8 > cnt`) so callers require independent 45° diamond-border geometry and stricter
/// template matching (recovering translucent perks over red auras while rejecting red Borgo scenery).
pub(super) fn classify_locked_slot(
    frame: &Frame,
    cx: i32,
    cy: i32,
    half_x: i32,
    half_y: i32,
) -> LockedSlotKind {
    match inner_diamond_stats(frame, cx, cy, half_x, half_y) {
        None => LockedSlotKind::FlatEmpty,
        Some((_, _, std_dev)) if std_dev < 13.0 => LockedSlotKind::FlatEmpty,
        Some((cnt, red_px, _)) if red_px * 8 > cnt => LockedSlotKind::RedContaminated,
        Some(_) => LockedSlotKind::Clean,
    }
}

fn red_diamond_border_at(
    frame: &Frame,
    cx: i32,
    cy: i32,
    half_x: i32,
    half_y: i32,
) -> bool {
    if !frame.is_valid() || half_x <= 0 || half_y <= 0 {
        return false;
    }
    let ext_x = ((half_x as f32 * 1.12).ceil() as i32).max(half_x + 3).max(12);
    let ext_y = ((half_y as f32 * 1.12).ceil() as i32).max(half_y + 3).max(12);
    let x0 = cx - ext_x;
    let y0 = cy - ext_y;
    let side_w = ext_x * 2;
    let side_h = ext_y * 2;
    if x0 < 0
        || y0 < 0
        || x0 + side_w > frame.width as i32
        || y0 + side_h > frame.height as i32
    {
        return false;
    }
    let c_x = ext_x as f32;
    let c_y = ext_y as f32;
    let inv_hx = 1.0 / half_x as f32;
    let inv_hy = 1.0 / half_y as f32;
    let mut in_sum = [0.0f32; 4];
    let mut in_cnt = [0u32; 4];
    let mut b_sum = [0.0f32; 4];
    let mut b_cnt = [0u32; 4];
    let mut b_raw_sum = [0.0f32; 4];
    let mut b_raw_cnt = [0u32; 4];
    let mut out_sum = [0.0f32; 4];
    let mut out_cnt = [0u32; 4];
    let mut out_any = [false; 4];
    let step = (((half_x.min(half_y) + 6) / 18).max(1)) as usize;
    let sw_u = side_w as usize;
    let sh_u = side_h as usize;
    let x0_u = x0 as usize;
    for y in (0..sh_u).step_by(step) {
        let dy = y as f32 + 0.5 - c_y;
        let nay = dy.abs() * inv_hy;
        let q_y = usize::from(dy >= 0.0) << 1;
        let row = frame.row_bytes((y0 + y as i32) as u32);
        for x in (0..sw_u).step_by(step) {
            let dx = x as f32 + 0.5 - c_x;
            let nd = dx.abs() * inv_hx + nay;
            let in_band = (0.50..=0.74).contains(&nd);
            let border_band = !in_band && (0.80..=0.92).contains(&nd);
            let out_band = !in_band && !border_band && (0.98..=1.12).contains(&nd);
            if !in_band && !border_band && !out_band {
                continue;
            }
            let off = (x0_u + x) * 4;
            let (b, g, r) = (row[off], row[off + 1], row[off + 2]);
            // Pure luminance stays linearly proportional under translucent red aura blending.
            let luma = 0.114 * b as f32 + 0.587 * g as f32 + 0.299 * r as f32;
            let q = q_y | usize::from(dx >= 0.0);
            if in_band {
                in_sum[q] += luma;
                in_cnt[q] += 1;
            } else {
                let max_c = b.max(g).max(r);
                let min_c = b.min(g).min(r);
                let is_white_tick = (g.min(b) >= 120 && luma >= 145.0)
                    || (max_c >= 165 && max_c - min_c <= 52);
                if border_band {
                    b_raw_sum[q] += luma;
                    b_raw_cnt[q] += 1;
                    if q == 1 && is_white_tick {
                        continue;
                    }
                    b_sum[q] += luma;
                    b_cnt[q] += 1;
                } else {
                    out_any[q] = true;
                    if q_y == 0 && is_white_tick {
                        continue;
                    }
                    out_sum[q] += luma.min(160.0);
                    out_cnt[q] += 1;
                }
            }
        }
    }
    let mut sum_in = 0.0f32;
    let mut sum_out = 0.0f32;
    let mut sum_in_out = 0.0f32;
    let mut max_border = 0.0f32;
    let mut max_out = 0.0f32;
    let mut quads_in_ok = 0u8;
    let mut quads_io_ok = 0u8;
    for q in 0..4 {
        if in_cnt[q] == 0 || b_raw_cnt[q] == 0 || !out_any[q] {
            return false;
        }
        let in_mean = in_sum[q] / in_cnt[q] as f32;
        let b_mean = if b_cnt[q] > 0 {
            b_sum[q] / b_cnt[q] as f32
        } else {
            b_raw_sum[q] / b_raw_cnt[q] as f32
        };
        let out_mean = if out_cnt[q] > 0 {
            out_sum[q] / out_cnt[q] as f32
        } else {
            150.0
        };
        let in_drop = in_mean - b_mean;
        let in_vs_out = in_mean - out_mean;
        sum_in += in_drop;
        sum_out += out_mean - b_mean;
        sum_in_out += in_vs_out;
        max_border = max_border.max(b_mean);
        max_out = max_out.max(out_mean);
        if in_drop >= 8.0 {
            quads_in_ok += 1;
        }
        if in_vs_out >= 8.0 {
            quads_io_ok += 1;
        }
    }
    let mean_in = sum_in * 0.25;
    let mean_out = sum_out * 0.25;
    let mean_in_out = sum_in_out * 0.25;
    // Standard/bright backdrop dark diamond groove, mid-fade red groove, OR dark indoor exterior
    // where both border and exterior sit dark (`<= 68`) while interior rises sharply in >=3 quadrants.
    let standard_groove =
        mean_in >= 22.0 && mean_out >= 0.5 && max_border <= 120.0 && quads_in_ok >= 3;
    let faded_groove =
        mean_in >= 14.0 && mean_out >= 8.0 && max_border <= 72.0 && quads_in_ok >= 3;
    let dark_exterior_diamond = mean_in >= 18.0
        && mean_in_out >= 18.0
        && max_border <= 68.0
        && max_out <= 68.0
        && quads_in_ok >= 3
        && quads_io_ok >= 3;
    standard_groove || faded_groove || dark_exterior_diamond
}

/// Verifies independent 45° dark diamond-frame geometry around a heavily red-contaminated
/// candidate (allowing a small `±2px` local offset for 720p shifted perks) so random red-tinted
/// Borgo scenery cannot impersonate a translucent perk.
pub(super) fn red_slot_has_diamond_border(
    frame: &Frame,
    cx: i32,
    cy: i32,
    half_x: i32,
    half_y: i32,
) -> bool {
    if red_diamond_border_at(frame, cx, cy, half_x, half_y) {
        return true;
    }
    let r = if half_x.min(half_y) >= 14 { 2 } else { 1 };
    for (dx, dy) in [
        (-r, -r),
        (0, -r),
        (r, -r),
        (-r, 0),
        (r, 0),
        (-r, r),
        (0, r),
        (r, r),
    ] {
        if red_diamond_border_at(frame, cx + dx, cy + dy, half_x, half_y) {
            return true;
        }
    }
    false
}

/// Rejects empty dark slate slots (`luma_std < 13`) and saturated red notification overlays.
#[cfg(test)]
pub(super) fn slot_is_empty_or_red_notification(
    frame: &Frame,
    cx: i32,
    cy: i32,
    half_x: i32,
    half_y: i32,
) -> bool {
    inner_diamond_stats(frame, cx, cy, half_x, half_y)
        .is_none_or(|(cnt, red_px, std_dev)| red_px * 8 > cnt || std_dev < 13.0)
}

pub(super) fn perk_diamond_score_aniso(
    frame: &Frame,
    cx: i32,
    cy: i32,
    half_x: i32,
    half_y: i32,
    min_step: usize,
) -> f32 {
    if !frame.is_valid() || half_x <= 0 || half_y <= 0 {
        return 0.0;
    }
    let x0 = (cx - half_x).clamp(0, frame.width as i32);
    let y0 = (cy - half_y).clamp(0, frame.height as i32);
    let x1 = (cx + half_x).clamp(0, frame.width as i32);
    let y1 = (cy + half_y).clamp(0, frame.height as i32);
    let cw = (x1 - x0) as usize;
    let ch = (y1 - y0) as usize;
    if cw < 12 || ch < 12 {
        return 0.0;
    }
    let hw = cw as f32 * 0.5;
    let hh = ch as f32 * 0.5;
    let inv_hx = 1.0 / hw.max(1.0);
    let inv_hy = 1.0 / hh.max(1.0);

    let mut rarity_px = 0u32;
    let mut red_px = 0u32;
    let mut white_px = 0u32;
    let mut dim_white_px = 0u32;
    let mut inner_cnt = 0u32;
    let mut luma_sum = 0.0f64;
    let mut luma_sq = 0.0f64;

    let mut border_v_sum = 0.0f64;
    let mut border_cnt = 0u32;
    let mut border_raw_v_sum = 0.0f64;
    let mut border_raw_cnt = 0u32;
    let mut border_top_v_sum = 0.0f64;
    let mut border_top_cnt = 0u32;
    let mut border_top_raw_cnt = 0u32;

    let mut corner_v_sum = 0.0f64;
    let mut corner_cnt = 0u32;
    let mut corner_raw_v_sum = 0.0f64;
    let mut corner_raw_cnt = 0u32;

    let step = (((half_x.min(half_y) + 6) / 24).max(min_step as i32)) as usize;
    let x0_u = x0 as usize;
    for y in (0..ch).step_by(step) {
        let dy = y as f32 + 0.5 - hh;
        let nay = dy.abs() * inv_hy;
        let row = frame.row_bytes((y0 + y as i32) as u32);
        for x in (0..cw).step_by(step) {
            let dx = x as f32 + 0.5 - hw;
            let nd = dx.abs() * inv_hx + nay;
            if nd <= 0.72 {
                let off = (x0_u + x) * 4;
                let (b, g, r) = (row[off], row[off + 1], row[off + 2]);
                let max_c = r.max(g).max(b);
                let min_c = r.min(g).min(b);
                let diff = max_c - min_c;
                let val = max_c;
                let sat = if max_c == 0 || diff == 0 {
                    0
                } else {
                    ((u32::from(diff) * 255) / u32::from(max_c)) as u8
                };
                inner_cnt += 1;
                let luma = 0.114 * b as f64 + 0.587 * g as f64 + 0.299 * r as f64;
                luma_sum += luma;
                luma_sq += luma * luma;

                if (sat <= 72 && val >= 160) || (sat <= 108 && val >= 178 && luma >= 156.0) {
                    white_px += 1;
                    dim_white_px += 1;
                } else {
                    if sat <= 68 && val >= 104 && luma >= 96.0 {
                        dim_white_px += 1;
                    }
                    if sat >= 46 && val >= 38 {
                        let hue = bgr_hue_cv_from_extrema(b, g, r, max_c, diff);
                        if (14..=165).contains(&hue) {
                            rarity_px += 1;
                        } else if is_saturated_red_notification_pixel(b, g, r, max_c, diff, sat) {
                            red_px += 1;
                        }
                    }
                }
            } else if (0.80..=0.91).contains(&nd) {
                let off = (x0_u + x) * 4;
                let (s, v) = bgr_sv_fast(row[off], row[off + 1], row[off + 2]);
                border_raw_cnt += 1;
                border_raw_v_sum += v as f64;
                if dy < 0.0 {
                    border_top_raw_cnt += 1;
                }
                // Ignore top-right white `III` tier ticks and top-left white survivor silhouette
                // crossing the dark border groove.
                if !(dy < 0.0 && s <= 52 && v >= 165) {
                    border_cnt += 1;
                    border_v_sum += v as f64;
                    if dy < 0.0 {
                        border_top_cnt += 1;
                        border_top_v_sum += v as f64;
                    }
                }
            } else if nd >= 1.04 {
                let off = (x0_u + x) * 4;
                let (s, v) = bgr_sv_fast(row[off], row[off + 1], row[off + 2]);
                corner_raw_cnt += 1;
                corner_raw_v_sum += v as f64;
                if !(dy < 0.0 && s <= 52 && v >= 165) {
                    corner_cnt += 1;
                    corner_v_sum += v as f64;
                }
            }
        }
    }

    if inner_cnt < 24 || corner_raw_cnt < 10 || red_px * 8 > inner_cnt {
        return 0.0;
    }
    let rarity_frac = rarity_px as f32 / inner_cnt as f32;
    let white_frac = white_px as f32 / inner_cnt as f32;
    let dim_white_frac = dim_white_px as f32 / inner_cnt as f32;
    let mean = luma_sum / inner_cnt as f64;
    let var = (luma_sq / inner_cnt as f64 - mean * mean).max(0.0);
    let luma_std = var.sqrt() as f32;
    // Only trust upper-quadrant white exclusion when the upper diamond border is intact AND
    // forms a dark groove (prevents false positives on flat horizontal white-over-purple or
    // white-over-dark boundaries while supporting white UI overlays and snow above slot 0
    // even at small 70%@720p UI scales).
    let corner_raw_mean_v = (corner_raw_v_sum / corner_raw_cnt as f64) as f32;
    let upper_border_intact = border_top_raw_cnt == 0 || border_top_cnt * 4 >= border_top_raw_cnt;
    let border_mean_v = if border_raw_cnt < 8 {
        255.0
    } else if upper_border_intact && border_cnt >= 4 {
        (border_v_sum / border_cnt as f64) as f32
    } else {
        (border_raw_v_sum / border_raw_cnt as f64) as f32
    };
    let has_dark_frame = border_raw_cnt >= 8
        && border_mean_v <= 118.0
        && (mean as f32 - border_mean_v) >= 15.0;
    let border_top_dark = border_top_cnt > 0
        && (border_top_v_sum / border_top_cnt as f64) as f32 <= 64.0;
    let corner_mean_v = if upper_border_intact && (has_dark_frame || border_top_dark) && corner_cnt > 0 {
        (corner_v_sum / corner_cnt as f64) as f32
    } else {
        corner_raw_mean_v
    };

    let standard_perk = rarity_frac >= 0.14 && (0.06..=0.66).contains(&white_frac) && luma_std >= 25.0;
    let thin_glyph_perk = rarity_frac >= 0.18 && (0.042..0.06).contains(&white_frac) && luma_std >= 27.0;
    let dense_white_perk = rarity_frac >= 0.09 && (0.56..=0.82).contains(&white_frac) && luma_std >= 36.0;
    // Mid-fade first-Tab perk diamonds (55-75% opacity over dark maps) dim white glyph strokes
    // while keeping clear rarity fill (or dark 45° frame), dark outer corners, and internal contrast.
    let dimmed_perk = (rarity_frac >= 0.18 || (rarity_frac >= 0.10 && has_dark_frame))
        && (0.06..=0.68).contains(&dim_white_frac)
        && luma_std >= 16.0
        && corner_mean_v <= 92.0
        && (mean as f32 - corner_mean_v) >= 10.0;
    // Colorblind (Protanopia / Deuteranopia / Tritanopia) & desaturated ReShade perks lose purple
    // chroma while preserving crisp white glyph contrast AND the dark 45° rotated diamond border
    // (on bright backdrops the border sits darker than corners; on dark indoor maps it sits below interior).
    let frame_sep = (corner_mean_v - border_mean_v) >= 8.0
        || (corner_mean_v <= 52.0 && corner_raw_mean_v <= 78.0 && (mean as f32 - corner_mean_v) >= 22.0);
    let achromatic_framed_perk = has_dark_frame
        && border_mean_v <= 104.0
        && (0.045..=0.82).contains(&white_frac)
        && luma_std >= 25.0
        && frame_sep;

    if !standard_perk && !thin_glyph_perk && !dense_white_perk && !dimmed_perk && !achromatic_framed_perk {
        return 0.0;
    }

    // Allow bright translucent gold-banner / sunlit snow / lifted-gamma corners when the dark
    // 45° diamond border groove cleanly separates the perk interior from the bright backdrop!
    let max_corner_v = if has_dark_frame
        && (corner_mean_v - border_mean_v) >= 14.0
        && luma_std >= 22.0
    {
        196.0
    } else if rarity_frac >= 0.20 && luma_std >= 32.0 && (mean as f32 - corner_mean_v) >= 16.0 {
        148.0
    } else if rarity_frac >= 0.20 && luma_std >= 32.0 {
        130.0
    } else {
        120.0
    };
    if corner_mean_v > max_corner_v {
        return 0.0;
    }

    let dark_corner_bonus = ((120.0 - corner_mean_v) / 120.0).clamp(0.0, 1.0);
    let contrast_bonus = (luma_std / 80.0).clamp(0.0, 1.0);
    let eff_white = white_frac.max(dim_white_frac * 0.85);
    let eff_rarity = if achromatic_framed_perk && rarity_frac < 0.14 {
        0.25
    } else {
        rarity_frac.min(0.75)
    };
    0.45 * eff_rarity + 0.35 * eff_white.min(0.45) + 0.20 * dark_corner_bonus + 0.15 * contrast_bonus
}

#[cfg(test)]
pub(super) fn capture_diamond_tile(frame: &Frame, cx: i32, cy: i32, half: i32) -> Option<CapturedTile> {
    capture_diamond_tile_aniso(frame, cx, cy, half, half)
}

pub(super) fn capture_diamond_tile_aniso(
    frame: &Frame,
    cx: i32,
    cy: i32,
    half_x: i32,
    half_y: i32,
) -> Option<CapturedTile> {
    let raw_crop = frame.crop(cx - half_x, cy - half_y, half_x * 2, half_y * 2);
    if !raw_crop.is_valid() {
        return None;
    }
    let crop = if half_x != half_y {
        let side = (half_x.max(half_y) * 2).clamp(24, 128) as u32;
        resize_bgra(&raw_crop, side, side)
    } else {
        raw_crop
    };
    let w = crop.width;
    let h = crop.height;
    let mut rgba = vec![0u8; (w * h * 4) as usize];
    let hw = w as f32 * 0.5;
    let hh = h as f32 * 0.5;
    // Strip outer Tab slate frame (`> 0.885 * hw`) and clamp outer RGB inward so Lanczos3
    // resampling never bleeds black/gray background into the perk diamond edges!
    let rad = hw.min(hh) * 0.885;
    let clamp_rad = (rad - 1.2).max(4.0);
    for y in 0..h {
        let dy = y as f32 + 0.5 - hh;
        for x in 0..w {
            let dx = x as f32 + 0.5 - hw;
            let d = dx.abs() + dy.abs();
            let i = ((y * w + x) * 4) as usize;
            if d <= rad {
                let (b, g, r) = crop.pixel_bgr(x, y);
                rgba[i] = r;
                rgba[i + 1] = g;
                rgba[i + 2] = b;
                rgba[i + 3] = 255;
            } else {
                let scale = clamp_rad / d.max(0.001);
                let sx = (hw + dx * scale - 0.5).round().clamp(0.0, (w - 1) as f32) as u32;
                let sy = (hh + dy * scale - 0.5).round().clamp(0.0, (h - 1) as f32) as u32;
                let (b, g, r) = crop.pixel_bgr(sx, sy);
                rgba[i] = r;
                rgba[i + 1] = g;
                rgba[i + 2] = b;
                rgba[i + 3] = 0;
            }
        }
    }
    Some(CapturedTile { width: w, height: h, rgba, catalog_id: None, demo: false })
}

pub(super) fn cached_sharpened_tile(tile: &CapturedTile, target_u: u32) -> Option<std::sync::Arc<Vec<u8>>> {
    use std::collections::HashMap;
    use std::sync::{Arc, Mutex, OnceLock};

    static CACHE: OnceLock<Mutex<HashMap<(u64, u32), Arc<Vec<u8>>>>> = OnceLock::new();
    let mut hash = 0xcbf2_9ce4_8422_2325u64 ^ ((tile.width as u64) << 32) ^ (tile.height as u64);
    for &b in tile.rgba.iter().step_by(7) {
        hash ^= u64::from(b);
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    let key = (hash, target_u);
    let map_lock = CACHE.get_or_init(|| Mutex::new(HashMap::new()));
    if let Ok(map) = map_lock.lock() {
        if let Some(hit) = map.get(&key) {
            return Some(Arc::clone(hit));
        }
    }

    let mut src_rgba = tile.rgba.clone();
    let sw = tile.width;
    let sh = tile.height;
    let shw = sw as f32 * 0.5;
    let shh = sh as f32 * 0.5;
    let srad = shw.min(shh) * 0.86;
    for y in 0..sh {
        let dy = y as f32 + 0.5 - shh;
        for x in 0..sw {
            let i = ((y * sw + x) * 4) as usize;
            if src_rgba[i + 3] == 0 && src_rgba[i] == 0 && src_rgba[i + 1] == 0 && src_rgba[i + 2] == 0 {
                let dx = x as f32 + 0.5 - shw;
                let d = (dx.abs() + dy.abs()).max(0.001);
                let k = (srad / d).min(1.0);
                let sx = (shw + dx * k - 0.5).round().clamp(0.0, (sw - 1) as f32) as u32;
                let sy = (shh + dy * k - 0.5).round().clamp(0.0, (sh - 1) as f32) as u32;
                let si = ((sy * sw + sx) * 4) as usize;
                src_rgba[i] = src_rgba[si];
                src_rgba[i + 1] = src_rgba[si + 1];
                src_rgba[i + 2] = src_rgba[si + 2];
            }
            src_rgba[i + 3] = 255;
        }
    }
    let src_img = image::RgbaImage::from_raw(sw, sh, src_rgba)?;
    let resized = image::imageops::resize(&src_img, target_u, target_u, image::imageops::FilterType::Lanczos3);
    let rw = resized.width() as i32;
    let rh = resized.height() as i32;
    let rbuf = resized.as_raw();

    let mut sharp = rbuf.clone();
    for y in 1..(rh - 1) {
        for x in 1..(rw - 1) {
            let idx = ((y * rw + x) * 4) as usize;
            let u = (((y - 1) * rw + x) * 4) as usize;
            let d = (((y + 1) * rw + x) * 4) as usize;
            let l = ((y * rw + (x - 1)) * 4) as usize;
            let r = ((y * rw + (x + 1)) * 4) as usize;
            for c in 0..3 {
                let center = rbuf[idx + c] as f32;
                let blur = (rbuf[u + c] as f32 + rbuf[d + c] as f32 + rbuf[l + c] as f32 + rbuf[r + c] as f32) * 0.25;
                sharp[idx + c] = (center + 0.28 * (center - blur)).round().clamp(0.0, 255.0) as u8;
            }
        }
    }
    let arc = Arc::new(sharp);
    if let Ok(mut map) = map_lock.lock() {
        if map.len() >= 64 {
            map.clear();
        }
        map.insert(key, Arc::clone(&arc));
    }
    Some(arc)
}
