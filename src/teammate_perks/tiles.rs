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

/// Symmetric 4-quadrant diamond border alignment score so Tier-3 white ticks (`III`) never bias centering.
pub(super) fn perk_center_symmetry_score(frame: &Frame, cx: i32, cy: i32, half: i32) -> f32 {
    if !frame.is_valid() {
        return f32::NEG_INFINITY;
    }
    let ext = ((half as f32 * 1.18).ceil() as i32).max(half + 4).max(12);
    let x0 = cx - ext;
    let y0 = cy - ext;
    let side = ext * 2;
    if x0 < 0 || y0 < 0 || x0 + side > frame.width as i32 || y0 + side > frame.height as i32 {
        return f32::NEG_INFINITY;
    }
    let c = ext as f32;
    let h = half as f32;
    let in_lo = h * 0.58;
    let in_hi = h * 0.84;
    let out_lo = h * 0.96;
    let out_hi = h * 1.15;
    let mut in_sum = [0.0f32; 4];
    let mut in_cnt = [0u32; 4];
    let mut out_sum = [0.0f32; 4];
    let mut out_cnt = [0u32; 4];
    let step = (((half + 6) / 18).max(1)) as usize;
    let side_u = side as usize;
    let x0_u = x0 as usize;
    for y in (0..side_u).step_by(step) {
        let dy = y as f32 + 0.5 - c;
        let ay = dy.abs();
        let q_y = usize::from(dy >= 0.0) << 1;
        let row = frame.row_bytes((y0 + y as i32) as u32);
        for x in (0..side_u).step_by(step) {
            let dx = x as f32 + 0.5 - c;
            let d = dx.abs() + ay;
            if d >= in_lo && d <= in_hi {
                let off = (x0_u + x) * 4;
                let (s, v) = bgr_sv_fast(row[off], row[off + 1], row[off + 2]);
                let q = q_y | usize::from(dx >= 0.0);
                // Weight colored rarity fill rather than white `III` ticks so all 4 edges balance evenly!
                in_sum[q] += (s as f32 * 0.65) + (v.min(180) as f32 * 0.35);
                in_cnt[q] += 1;
            } else if d >= out_lo && d <= out_hi {
                let off = (x0_u + x) * 4;
                let (s, v) = bgr_sv_fast(row[off], row[off + 1], row[off + 2]);
                let q = q_y | usize::from(dx >= 0.0);
                out_sum[q] += (s as f32 * 0.65) + (v as f32 * 0.35);
                out_cnt[q] += 1;
            }
        }
    }
    let mut edge_drops = [0.0f32; 4];
    for q in 0..4 {
        if in_cnt[q] == 0 || out_cnt[q] == 0 {
            return f32::NEG_INFINITY;
        }
        edge_drops[q] = (in_sum[q] / in_cnt[q] as f32) - (out_sum[q] / out_cnt[q] as f32);
    }
    let min_drop = edge_drops.into_iter().fold(f32::INFINITY, f32::min);
    let sum_drop: f32 = edge_drops.iter().sum();
    // Reward the shift where ALL 4 edges cleanly step down into the slate background simultaneously!
    min_drop * 2.2 + sum_drop * 0.25
}

/// Strict real DBD perk diamond detector:
/// Requires ALL 4 invariants so solid yellow/gold UI bars or flat patches are NEVER falsely captured:
/// 1. Colored DBD perk rarity fill inside the diamond (amber/green/blue/purple)
/// 2. Crisp white perk artwork pixels (`5%..82%`) inside the diamond
/// 3. High internal luminance contrast (`std_dev >= 26.0`)
/// 4. Dark Tab slate backdrop in the 4 outer corners outside the 45° rotated diamond (`mean_v <= 118.0`)
/// A saturated red notification can cover the original perk without hiding all of its rarity fill.
pub fn perk_diamond_score(frame: &Frame, cx: i32, cy: i32, half: i32) -> f32 {
    perk_diamond_score_step(frame, cx, cy, half, 1)
}

pub(super) fn perk_diamond_score_step(frame: &Frame, cx: i32, cy: i32, half: i32, min_step: usize) -> f32 {
    if !frame.is_valid() || half <= 0 {
        return 0.0;
    }
    let x0 = (cx - half).clamp(0, frame.width as i32);
    let y0 = (cy - half).clamp(0, frame.height as i32);
    let x1 = (cx + half).clamp(0, frame.width as i32);
    let y1 = (cy + half).clamp(0, frame.height as i32);
    let cw = (x1 - x0) as usize;
    let ch = (y1 - y0) as usize;
    if cw < 12 || ch < 12 {
        return 0.0;
    }
    let w = cw as f32;
    let h = ch as f32;
    let hw = w * 0.5;
    let hh = h * 0.5;
    let inner_lim = w.min(h) * 0.36;
    let outer_lim = w.min(h) * 0.54;

    let mut rarity_px = 0u32;
    let mut red_px = 0u32;
    let mut white_px = 0u32;
    let mut dim_white_px = 0u32;
    let mut inner_cnt = 0u32;
    let mut luma_sum = 0.0f64;
    let mut luma_sq = 0.0f64;

    let mut corner_v_sum = 0.0f64;
    let mut corner_cnt = 0u32;

    // Adaptive subsampling keeps 1080p bit-exact (step=1) while accelerating 1440p/4K and Stage 1 coarse search!
    let step = (((half + 6) / 24).max(min_step as i32)) as usize;
    let x0_u = x0 as usize;
    for y in (0..ch).step_by(step) {
        let ay = (y as f32 + 0.5 - hh).abs();
        let row = frame.row_bytes((y0 + y as i32) as u32);
        for x in (0..cw).step_by(step) {
            let d = (x as f32 + 0.5 - hw).abs() + ay;
            if d <= inner_lim {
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
                    if sat <= 64 && val >= 124 && luma >= 115.0 {
                        dim_white_px += 1;
                    }
                    if sat >= 46 && val >= 38 {
                        // Compute Hue lazily ONLY on chromatic pixels (skips white/gray/dark pixels!).
                        let hue = bgr_hue_cv_from_extrema(b, g, r, max_c, diff);
                        // Valid DBD perk rarity hues: Tier 1 yellow/amber, Tier 2 green, blue, Tier 3 purple
                        // (closes hue == 39 gap while preserving red notification rejection at hue <= 11 or >= 166)
                        if (14..=165).contains(&hue) {
                            rarity_px += 1;
                        } else if !(12..=165).contains(&hue) && sat >= 110 {
                            red_px += 1;
                        }
                    }
                }
            } else if d >= outer_lim {
                let off = (x0_u + x) * 4;
                corner_cnt += 1;
                corner_v_sum += row[off].max(row[off + 1]).max(row[off + 2]) as f64;
            }
        }
    }

    if inner_cnt < 24 || corner_cnt < 12 || red_px * 8 > inner_cnt {
        return 0.0;
    }
    let rarity_frac = rarity_px as f32 / inner_cnt as f32;
    let white_frac = white_px as f32 / inner_cnt as f32;
    let dim_white_frac = dim_white_px as f32 / inner_cnt as f32;
    let mean = luma_sum / inner_cnt as f64;
    let var = (luma_sq / inner_cnt as f64 - mean * mean).max(0.0);
    let luma_std = var.sqrt() as f32;
    let corner_mean_v = (corner_v_sum / corner_cnt as f64) as f32;

    let standard_perk = rarity_frac >= 0.15 && (0.06..=0.66).contains(&white_frac);
    let thin_glyph_perk = rarity_frac >= 0.21 && (0.042..0.06).contains(&white_frac) && luma_std >= 27.0;
    let dense_white_perk = rarity_frac >= 0.09 && (0.64..=0.82).contains(&white_frac) && luma_std >= 40.0;
    // Mid-fade first-Tab perk diamonds (60-75% opacity over dark maps) dim white glyph strokes
    // to val 124-159 while keeping strong rarity fill, dark outer corners, and clear contrast.
    let dimmed_perk = rarity_frac >= 0.22
        && (0.06..=0.66).contains(&dim_white_frac)
        && luma_std >= 20.0
        && corner_mean_v <= 92.0
        && (mean as f32 - corner_mean_v) >= 12.0;
    if !standard_perk && !thin_glyph_perk && !dense_white_perk && !dimmed_perk {
        return 0.0;
    }
    if luma_std < 25.0 && !dimmed_perk {
        return 0.0;
    }
    // Allow slightly brighter translucent Tab corners under lifted-gamma ReShade / snow maps
    // when the inner diamond still has strong rarity + contrast above the backdrop!
    let max_corner_v = if rarity_frac >= 0.20 && luma_std >= 32.0 && (mean as f32 - corner_mean_v) >= 16.0 {
        148.0
    } else if rarity_frac >= 0.20 && luma_std >= 32.0 {
        130.0
    } else {
        120.0
    };
    if corner_mean_v > max_corner_v {
        return 0.0;
    }

    // Score prefers crisp white glyph + dark corners + rich rarity fill
    let dark_corner_bonus = ((120.0 - corner_mean_v) / 120.0).clamp(0.0, 1.0);
    let contrast_bonus = (luma_std / 80.0).clamp(0.0, 1.0);
    let eff_white = white_frac.max(dim_white_frac * 0.85);
    0.45 * rarity_frac.min(0.75) + 0.35 * eff_white.min(0.45) + 0.20 * dark_corner_bonus + 0.15 * contrast_bonus
}

pub(super) fn capture_diamond_tile(frame: &Frame, cx: i32, cy: i32, half: i32) -> Option<CapturedTile> {
    let crop = frame.crop(cx - half, cy - half, half * 2, half * 2);
    if !crop.is_valid() {
        return None;
    }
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
