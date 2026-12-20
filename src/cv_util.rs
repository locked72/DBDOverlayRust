//! Shared DBD HUD geometry and bit-exact computer-vision primitives used across
//! `bloodweb`, `teammate_perks`, `ds_tracker`, and `memes`.

/// Canonical 1080p reference dimensions for Dead by Daylight HUD coordinates.
pub const REF_HUD_W: f32 = 1920.0;
pub const REF_HUD_H: f32 = 1080.0;
/// Bottom-anchored HUD origin in 1080p coordinates (DBD scales HUD upwards from `y = 1075`).
pub const HUD_BOTTOM_ANCHOR_Y: f32 = 1075.0;
/// Horizontal center of the left survivor portrait column in 1080p coordinates.
pub const HUD_PORTRAIT_X: f32 = 128.0;
/// Vertical centers of the 4 survivor portraits in 1080p coordinates (slot 0..3).
pub const HUD_PORTRAIT_Y: [f32; 4] = [454.0, 543.0, 630.0, 719.0];

/// Clamped HUD scale multiplier matching Dead by Daylight's supported 65%..=115% range.
#[inline]
pub fn hud_scale_factor(hud_scale_pct: i32) -> f32 {
    (hud_scale_pct as f32 / 100.0).clamp(0.65, 1.15)
}

/// UE5 DPI reference scale relative to 1920×1080:
/// - 16:9 & ultrawide (`aspect >= 16/9`): equals `screen_h / 1080.0` (bit-exact with legacy formula)
/// - `< 16:9` (16:10 native, 4:3, 5:4): constrained by `screen_w / 1920.0` so UI widgets do not overflow!
#[inline]
pub fn ui_ref_scale(screen_w: f32, screen_h: f32) -> f32 {
    (screen_w / REF_HUD_W).min(screen_h / REF_HUD_H).max(0.25)
}

/// Exact DBD bottom-anchored HUD Y coordinate in physical pixels at 16:9 / ultrawide resolutions.
#[inline]
pub fn hud_y_px(ref_y: f32, screen_h: f32, hud_scale_pct: i32) -> f32 {
    let hud_s = hud_scale_factor(hud_scale_pct);
    let y_1080 = HUD_BOTTOM_ANCHOR_Y - hud_s * (HUD_BOTTOM_ANCHOR_Y - ref_y);
    y_1080 * (screen_h / REF_HUD_H)
}

/// Exact DBD bottom-anchored HUD Y coordinate at ANY resolution (including `< 16:9` such as 4:3, 5:4,
/// and native 16:10). Identical to `hud_y_px` whenever `screen_w / screen_h >= 16/9`.
#[inline]
pub fn hud_y_px_for_size(ref_y: f32, screen_w: f32, screen_h: f32, hud_scale_pct: i32) -> f32 {
    let res_k = ui_ref_scale(screen_w, screen_h);
    let hud_s = hud_scale_factor(hud_scale_pct);
    screen_h - res_k * ((REF_HUD_H - HUD_BOTTOM_ANCHOR_Y) + hud_s * (HUD_BOTTOM_ANCHOR_Y - ref_y))
}

/// Fast Rec.601 integer BT.601 luma approximation `(29*B + 150*G + 77*R) >> 8`.
#[inline]
pub fn bgr_luma_u8(b: u8, g: u8, r: u8) -> u8 {
    ((u16::from(b) * 29 + u16::from(g) * 150 + u16::from(r) * 77) >> 8) as u8
}

/// Returns the first bin `0..=255` whose cumulative count reaches `target_count` (or `fallback`).
#[inline]
pub fn hist_percentile(hist: &[u32; 256], target_count: u32, fallback: u8) -> u8 {
    let mut acc = 0u32;
    for (v, &c) in hist.iter().enumerate() {
        acc += c;
        if acc >= target_count {
            return v as u8;
        }
    }
    fallback
}

/// Classic Otsu between-class variance maximizer over a 256-bin luminance histogram.
pub fn otsu_threshold(hist: &[u32; 256], total: usize) -> u8 {
    if total == 0 {
        return 128;
    }
    let total_f = total as f64;
    let sum_all: f64 = hist.iter().enumerate().map(|(i, &c)| i as f64 * c as f64).sum();
    let mut sum_b = 0.0f64;
    let mut wb = 0.0f64;
    let mut best_var = -1.0f64;
    let mut otsu = 128u8;
    for (t, &count) in hist.iter().enumerate() {
        wb += count as f64;
        if wb == 0.0 {
            continue;
        }
        let wf = total_f - wb;
        if wf == 0.0 {
            break;
        }
        sum_b += t as f64 * count as f64;
        let mb = sum_b / wb;
        let mf = (sum_all - sum_b) / wf;
        let var = wb * wf * (mb - mf) * (mb - mf);
        if var > best_var {
            best_var = var;
            otsu = t as u8;
        }
    }
    otsu
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hud_y_px_matches_bottom_anchored_reference_at_1080p_and_1440p() {
        assert!((hud_y_px(HUD_PORTRAIT_Y[0], 1080.0, 100) - 454.0).abs() < 1e-4);
        assert!((hud_y_px(HUD_PORTRAIT_Y[1], 1440.0, 100) - 543.0 * (1440.0 / 1080.0)).abs() < 1e-3);
        let at_70 = hud_y_px(454.0, 1080.0, 70);
        assert!((at_70 - (1075.0 - 0.70 * (1075.0 - 454.0))).abs() < 1e-3);
    }

    #[test]
    fn otsu_and_percentile_separate_bimodal_histogram_cleanly() {
        let mut hist = [0u32; 256];
        hist[30] = 400;
        hist[220] = 600;
        let t = otsu_threshold(&hist, 1000);
        assert!((30..220).contains(&t), "expected split between modes, got {t}");
        assert_eq!(hist_percentile(&hist, 300, 0), 30);
        assert_eq!(hist_percentile(&hist, 500, 0), 220);
        assert_eq!(bgr_luma_u8(255, 255, 255), 255);
        assert_eq!(bgr_luma_u8(0, 0, 0), 0);
    }
}
