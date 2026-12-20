use super::super::*;
use super::{BloodwebDetector, WebLayout};

/// Precomputed 61x61 annular white mask for the Level 50 Prestige wreath (masks out the P1..P100 numeral inside!)
pub(in crate::bloodweb) struct PrestigeWreathTemplate {
    pub(in crate::bloodweb) size: usize,
    pub(in crate::bloodweb) white: Vec<f32>, // 1.0 where white wreath pixel, 0.0 elsewhere
    pub(in crate::bloodweb) mask: Vec<bool>, // true only in annulus 10..28px (20..56px at 1080p)
    pub(in crate::bloodweb) norm: f32,
}

impl PrestigeWreathTemplate {
    pub(in crate::bloodweb) fn load(path: &Path) -> Option<Self> {
        let img = image::open(path).ok()?.to_rgba8();
        let size = 61usize;
        let resized = image::imageops::resize(&img, size as u32, size as u32, image::imageops::FilterType::Triangle);
        let half = (size / 2) as f32;
        let mut white = vec![0.0f32; size * size];
        let mut mask = vec![false; size * size];
        let mut sq = 0.0f32;
        for y in 0..size {
            for x in 0..size {
                let dx = x as f32 - half;
                let dy = y as f32 - half;
                let r2 = dx * dx + dy * dy;
                let idx = y * size + x;
                // Annulus strictly covers the white laurel wreath (r=8.5..14) + thin outer ring (r=18..20.5)
                // inside the dark crimson disk: masks out the P1..P100 numeral inside AND excludes 100% of
                // bright lobby background outside (Lery's / Ormond / Eyrie / ReShade)!
                if r2 >= 8.5 * 8.5 && r2 <= 20.5 * 20.5 {
                    mask[idx] = true;
                    let p = resized.get_pixel(x as u32, y as u32);
                    let (_, ss, vv) = bgr_to_hsv_cv(p[2], p[1], p[0]);
                    if ss < 100 && vv > 155 {
                        white[idx] = 1.0;
                        sq += 1.0;
                    }
                }
            }
        }
        let norm = sq.sqrt();
        if norm < 4.0 {
            return None;
        }
        Some(Self { size, white, mask, norm })
    }

    pub(in crate::bloodweb) fn score_at(&self, frame: &Frame, cx: i32, cy: i32, scale: f32) -> f32 {
        let w = frame.width as i32;
        let h = frame.height as i32;
        let half = (self.size / 2) as f32;
        let mut dot = 0.0f32;
        let mut obs_sq = 0.0f32;
        for y in 0..self.size {
            let fy = cy as f32 + (y as f32 - half) * 2.0 * scale;
            let py = fy.round() as i32;
            if py < 0 || py >= h {
                continue;
            }
            for x in 0..self.size {
                let idx = y * self.size + x;
                if !self.mask[idx] {
                    continue;
                }
                let fx = cx as f32 + (x as f32 - half) * 2.0 * scale;
                let px = fx.round() as i32;
                if px < 0 || px >= w {
                    continue;
                }
                let (b, g, r) = frame.pixel_bgr(px as u32, py as u32);
                let (_, ss, vv) = bgr_to_hsv_cv(b, g, r);
                if ss < 115 && vv > 125 {
                    obs_sq += 1.0;
                    dot += self.white[idx];
                }
            }
        }
        if obs_sq < 25.0 {
            return 0.0;
        }
        dot / (self.norm * obs_sq.sqrt() + 1e-5)
    }

    /// Verifies that a wreath correlation hit actually sits on a solid Level 50 Prestige medallion
    /// rather than DBD 10.3.x's transient white level-up swirl around a normal Bloodweb center:
    /// 1. The body annulus between the laurel wreath and outer ring (`r = 13.0..18.25` in template
    ///    coords, i.e. `26..36.5 * scale` px) must be solid dark-crimson (`>= 30%`; real P1..P100
    ///    medallions score `42%..85%`, while oversized matches on normal centers hit empty grey fog
    ///    at `0%..7%`).
    /// 2. The inner disk (`r <= 6.25`, i.e. `<= 12.5 * scale` px) must contain bright white pixels
    ///    from the P1..P100 numeral (`>= 2.5%`; even thin `"1"` scores `>= 6.8%`, while unhovered
    ///    normal Bloodweb centers have dark-red web artwork at `0%..1%`).
    pub(in crate::bloodweb) fn verify_medallion_body(
        &self,
        frame: &Frame,
        cx: i32,
        cy: i32,
        scale: f32,
    ) -> bool {
        let w = frame.width as i32;
        let h = frame.height as i32;
        let half = (self.size / 2) as f32;
        let mut mid_crim = 0u32;
        let mut mid_tot = 0u32;
        let mut in_white = 0u32;
        let mut in_tot = 0u32;
        for y in 0..self.size {
            let dy = y as f32 - half;
            let dy2 = dy * dy;
            if dy2 > 18.25 * 18.25 {
                continue;
            }
            let py = (cy as f32 + dy * 2.0 * scale).round() as i32;
            if py < 0 || py >= h {
                continue;
            }
            for x in 0..self.size {
                let dx = x as f32 - half;
                let r2 = dx * dx + dy2;
                let in_mid = (13.0 * 13.0..=18.25 * 18.25).contains(&r2);
                let in_core = r2 <= 6.25 * 6.25;
                if !in_mid && !in_core {
                    continue;
                }
                let px = (cx as f32 + dx * 2.0 * scale).round() as i32;
                if px < 0 || px >= w {
                    continue;
                }
                let (b, g, r) = frame.pixel_bgr(px as u32, py as u32);
                let (hh, ss, vv) = bgr_to_hsv_cv(b, g, r);
                if in_mid {
                    mid_tot += 1;
                    if (hh < 15 || hh > 165) && ss > 80 && vv >= 22 && r > g.max(b).saturating_add(14) {
                        mid_crim += 1;
                    }
                } else {
                    in_tot += 1;
                    if ss < 115 && vv > 130 {
                        in_white += 1;
                    }
                }
            }
        }
        mid_tot >= 40
            && mid_crim * 100 >= mid_tot * 30
            && in_tot >= 16
            && in_white * 1000 >= in_tot * 25
    }
}

pub(in crate::bloodweb) struct CenterTemplateEntry {
    pub(in crate::bloodweb) tpl: NccTemplate,
    pub(in crate::bloodweb) coarse_2x: Option<NccTemplate>,
    pub(in crate::bloodweb) coarse_4x: Option<NccTemplate>,
    pub(in crate::bloodweb) base_r: i32,
    pub(in crate::bloodweb) skin: WebLayout,
}

impl CenterTemplateEntry {
    pub(in crate::bloodweb) fn from_gray(img: &GrayImage, base_r: i32, skin: WebLayout) -> Option<Self> {
        let tpl = NccTemplate::from_gray(img)?;
        let img_2x = (img.width >= 20 && img.height >= 20).then(|| img.downsample_2x());
        let coarse_2x = img_2x.as_ref().and_then(NccTemplate::from_gray);
        let coarse_4x = img_2x
            .as_ref()
            .filter(|g2| g2.width >= 10 && g2.height >= 10)
            .and_then(|g2| NccTemplate::from_gray(&g2.downsample_2x()));
        Some(Self { tpl, coarse_2x, coarse_4x, base_r, skin })
    }
}

impl BloodwebDetector {
    /// Detects the Level 50 Prestige-ready wreath medallion (works for P1..P100 — inner numeral is masked out!)
    /// Proposes centers from any known `hint`, the large bright-red 8-pointed Prestige star, and both
    /// DBD 10.3.0 (`y=0.491*h`) and legacy (`y=0.520*h`) pane positions, then verifies the annular white wreath!
    #[cfg(test)]
    pub fn find_prestige_center(&self, frame: &Frame) -> Option<(i32, i32, i32)> {
        self.find_prestige_center_with_hint(frame, None)
    }

    pub fn find_prestige_center_with_hint(
        &self,
        frame: &Frame,
        hint: Option<(i32, i32, i32)>,
    ) -> Option<(i32, i32, i32)> {
        let wreath = self.prestige_wreath.as_ref()?;
        if !frame.is_valid() {
            return None;
        }
        let w = frame.width;
        let h = frame.height;
        let aspect = w as f32 / h.max(1) as f32;
        let is_wide = aspect > 1.5;
        let is_ultrawide = aspect > 1.9;
        let x0 = if is_ultrawide {
            (w as f32 * 0.05) as u32
        } else if is_wide {
            (w as f32 * 0.14) as u32
        } else {
            0
        };
        let x1 = if is_wide { (w as f32 * 0.66) as u32 } else { w };
        let y0 = (h as f32 * 0.16) as u32;
        let y1 = (h as f32 * 0.88) as u32;

        // Build 2x-downsampled bright-red mask and apply a 5x5 morphological dilation so the white
        // laurel wreath / dark inner border of Prestige 1..100 stars cannot split the red halo into
        // tiny sub-threshold fragments (fixes cold no-hint Prestige 7 detection on winter snow fog!).
        let dw = ((x1 - x0) / 2).max(1);
        let dh = ((y1 - y0) / 2).max(1);
        let mut raw_red = vec![0u8; (dw * dh) as usize];
        for dy in 0..dh {
            let sy = y0 + dy * 2;
            for dx in 0..dw {
                let sx = x0 + dx * 2;
                let (b, g, r) = frame.pixel_bgr(sx, sy);
                let (hh, ss, vv) = bgr_to_hsv_cv(b, g, r);
                if (hh < 12 || hh > 168) && ss > 125 && vv > 50 {
                    raw_red[(dy * dw + dx) as usize] = 255;
                }
            }
        }
        // Separable 5x5 box dilation (horizontal then vertical): merges split star petals in ~0.2ms.
        let dwi = dw as usize;
        let dhi = dh as usize;
        let mut tmp_red = vec![0u8; dwi * dhi];
        for y in 0..dhi {
            let row = y * dwi;
            let mut run = 0u32;
            for x in 0..dwi {
                if raw_red[row + x] != 0 {
                    run = 3;
                }
                if run > 0 {
                    tmp_red[row + x] = 255;
                    run -= 1;
                }
            }
            let mut run_b = 0u32;
            for x in (0..dwi).rev() {
                if raw_red[row + x] != 0 {
                    run_b = 3;
                }
                if run_b > 0 {
                    tmp_red[row + x] = 255;
                    run_b -= 1;
                }
            }
        }
        let mut red_mask = vec![0u8; dwi * dhi];
        for x in 0..dwi {
            let mut run = 0u32;
            for y in 0..dhi {
                if tmp_red[y * dwi + x] != 0 {
                    run = 3;
                }
                if run > 0 {
                    red_mask[y * dwi + x] = 255;
                    run -= 1;
                }
            }
            let mut run_b = 0u32;
            for y in (0..dhi).rev() {
                if tmp_red[y * dwi + x] != 0 {
                    run_b = 3;
                }
                if run_b > 0 {
                    red_mask[y * dwi + x] = 255;
                    run_b -= 1;
                }
            }
        }

        let comps = connected_components(&red_mask, dw, dh);
        let ref_scale = crate::cv_util::ui_ref_scale(w as f32, h as f32);
        let base_scale = if aspect >= 1.20 && w >= 800 && h >= 540 {
            ref_scale
        } else if h > 1100 {
            h as f32 / 1080.0
        } else {
            1.0
        };
        let pane_x_modern = w as f32 * if is_wide { 0.354 } else { 0.5 };
        let pane_y_modern = h as f32 * 0.491;
        let pane_x_legacy = w as f32 * if is_wide { 0.356 } else { 0.5 };
        let pane_y_legacy = h as f32 * 0.520;

        let mut cands: Vec<(f32, i32, i32)> = Vec::new();
        for c in comps {
            let cw = (c.width() * 2) as f32;
            let ch = (c.height() * 2) as f32;
            let ratio = cw / ch.max(1.0);
            if cw >= 65.0 * base_scale
                && cw <= 280.0 * base_scale
                && ch >= 65.0 * base_scale
                && ch <= 280.0 * base_scale
                && ratio >= 0.62
                && ratio <= 1.55
                && (c.area as f32) >= 220.0 * base_scale * base_scale
            {
                let cx = x0 as f32 + c.cx * 2.0;
                let cy = y0 as f32 + c.cy * 2.0;
                let d = ((cx - pane_x_modern).abs() + (cy - pane_y_modern).abs())
                    .min((cx - pane_x_legacy).abs() + (cy - pane_y_legacy).abs());
                cands.push((d, cx.round() as i32, cy.round() as i32));
            }
        }
        cands.sort_by(|a, b| a.0.partial_cmp(&b.0).unwrap_or(CmpOrdering::Equal));
        cands.truncate(8);

        let scales: Vec<f32> = [0.62f32, 0.70, 0.78, 0.88, 1.0, 1.12, 1.25, 1.5, 1.65, 1.80, 1.95]
            .iter()
            .map(|&s| s * base_scale)
            .collect();

        let mut best: Option<(f32, i32, i32, i32)> = None;
        // Tuple: (cx, cy, at_pane, min_red_pct)
        let mut all_candidates: Vec<(i32, i32, bool, u32)> = Vec::with_capacity(cands.len() + 3);
        // Evaluate known center hint from the previous 49 levels first (catches bright/red lobbies &
        // fragmented stars), STILL requiring >= 12% crimson pixels so non-Prestige white artwork can never false-trigger!
        if let Some((hx, hy, _)) = hint {
            if hx > 0 && hx < w as i32 && hy > 0 && hy < h as i32 {
                all_candidates.push((hx, hy, false, 12));
            }
        }
        all_candidates.extend(cands.into_iter().map(|(_, x, y)| (x, y, false, 0)));
        if is_wide {
            all_candidates.push((pane_x_modern.round() as i32, pane_y_modern.round() as i32, true, 15));
            all_candidates.push((pane_x_legacy.round() as i32, pane_y_legacy.round() as i32, true, 15));
            if is_ultrawide {
                // On 21:9/32:9 monitors DBD may left-anchor the Bloodweb relative to 16:9 height.
                let uw_x_modern = (h as f32 * (16.0 / 9.0) * 0.354).min(pane_x_modern);
                let uw_x_legacy = (h as f32 * (16.0 / 9.0) * 0.356).min(pane_x_legacy);
                all_candidates.push((uw_x_modern.round() as i32, pane_y_modern.round() as i32, true, 15));
                all_candidates.push((uw_x_legacy.round() as i32, pane_y_legacy.round() as i32, true, 15));
            }
        }
        for (cx, cy, at_pane, min_red_pct) in all_candidates {
            if at_pane && best.is_some() {
                break;
            }
            // Confirm bright white laurel wreath pixels exist inside the red star (rejects ordinary red center glyph!)
            let wr_r = (48.0 * base_scale).round().max(24.0) as i32;
            let wx0 = (cx - wr_r).max(0) as u32;
            let wy0 = (cy - wr_r).max(0) as u32;
            let wx1 = (cx + wr_r).min(w as i32 - 1) as u32;
            let wy1 = (cy + wr_r).min(h as i32 - 1) as u32;
            let mut w_cnt = 0u32;
            let mut red_count = 0u32;
            let mut tot_cnt = 0u32;
            let mut yy = wy0;
            while yy <= wy1 {
                let mut xx = wx0;
                while xx <= wx1 {
                    let (b, g, r) = frame.pixel_bgr(xx, yy);
                    let (hue, ss, vv) = bgr_to_hsv_cv(b, g, r);
                    if (hue < 12 || hue > 168) && ss > 130 && vv > 50 {
                        red_count += 1;
                    }
                    if ss < 120 && vv > 145 {
                        w_cnt += 1;
                    }
                    tot_cnt += 1;
                    xx += 2;
                }
                yy += 2;
            }
            if (w_cnt as f32 / tot_cnt.max(1) as f32) < 0.045 {
                continue;
            }

            if min_red_pct > 0 && red_count * 100 < tot_cnt * min_red_pct {
                continue;
            }
            // Prestige 7 on winter-fog lobbies scores ~0.535 with red_pct >= 15% and white_pct >= 10%;
            // 0.48 keeps huge headroom above normal non-Prestige stars (<0.25) while catching cold P1-P100!
            let threshold = if at_pane { 0.48 } else { 0.42 };
            let off_s = (4.0 * base_scale).round().max(1.0) as i32;
            let pane_offsets = [-off_s * 3, -off_s * 2, -off_s, 0, off_s, off_s * 2, off_s * 3];
            let wide_offsets = [-off_s * 2, -off_s, 0, off_s, off_s * 2];
            let offsets: &[i32] = if at_pane { &pane_offsets } else { &wide_offsets };
            // Refine center and verify annular white wreath correlation + solid crimson medallion body
            for &sc in &scales {
                for &dy in offsets {
                    for &dx in offsets {
                        let tx = cx + dx;
                        let ty = cy + dy;
                        let s = wreath.score_at(frame, tx, ty, sc);
                        if s >= threshold
                            && best.map(|b| s > b.0).unwrap_or(true)
                            && wreath.verify_medallion_body(frame, tx, ty, sc)
                        {
                            best = Some((s, tx, ty, (42.0 * sc).round() as i32));
                        }
                    }
                }
            }
        }
        best.map(|(_, cx, cy, r)| (cx, cy, r))
    }

    pub(in crate::bloodweb) fn find_center_with_shrink(
        &self,
        gray_full: &GrayImage,
        w: u32,
        h: u32,
        shrink: f32,
        hint: Option<(i32, i32, i32)>,
        hint_layout: Option<WebLayout>,
        ui_scale_pct: i32,
    ) -> Option<((i32, i32, i32), WebLayout)> {
        let gray_owned;
        let gray: &GrayImage = if (shrink - 1.0).abs() > 0.015 {
            gray_owned = gray_full.resize(
                (w as f32 * shrink).round() as u32,
                (h as f32 * shrink).round() as u32,
            );
            &gray_owned
        } else {
            gray_full
        };

        let expected_r = 40.0 * (ui_scale_pct.clamp(70, 110) as f32 / 100.0);
        let preferred_r = hint.map(|(_, _, r)| r as f32 * shrink).unwrap_or(expected_r);

        struct SearchPyramid {
            left: i32,
            top: i32,
            search: GrayImage,
            int_1x: GrayIntegral,
            pyr_2x: Option<(GrayImage, GrayIntegral)>,
            pyr_4x: Option<(GrayImage, GrayIntegral)>,
        }
        let build_pyramid = |left: i32, top: i32, width: i32, height: i32| -> SearchPyramid {
            let left = left.clamp(0, gray.width as i32 - 1);
            let top = top.clamp(0, gray.height as i32 - 1);
            let width = width.min(gray.width as i32 - left).max(1);
            let height = height.min(gray.height as i32 - top).max(1);
            let search = gray.crop(left, top, width, height);
            let int_1x = GrayIntegral::from_gray(&search);
            let pyr_2x = (search.width > 140 || search.height > 140).then(|| {
                let s2 = search.downsample_2x();
                let i2 = GrayIntegral::from_gray(&s2);
                (s2, i2)
            });
            let pyr_4x = pyr_2x
                .as_ref()
                .filter(|(s2, _)| s2.width > 140 || s2.height > 140)
                .map(|(s2, _)| {
                    let s4 = s2.downsample_2x();
                    let i4 = GrayIntegral::from_gray(&s4);
                    (s4, i4)
                });
            SearchPyramid { left, top, search, int_1x, pyr_2x, pyr_4x }
        };

        let match_pyramid = |pyr: &SearchPyramid, layout: Option<WebLayout>, threshold: f32, step: u32| -> Option<(f32, (i32, i32, i32), WebLayout)> {
            let search = &pyr.search;
            // Collect matching-layout templates sorted closest to `preferred_r` first so the true scale
            // hits immediately and early-exits after checking its ±3px neighbor!
            let mut ordered: Vec<&CenterTemplateEntry> = self
                .outlined_inner_templates
                .iter()
                .chain(self.center_templates.iter())
                .filter(|e| layout.is_none_or(|value| value == e.skin))
                .collect();
            ordered.sort_by(|a, b| {
                let da = (a.base_r as f32 - preferred_r).abs();
                let db = (b.base_r as f32 - preferred_r).abs();
                da.total_cmp(&db)
            });

            let mut best: Option<(f32, (i32, i32, i32), WebLayout)> = None;
            let mut best_rank = threshold;
            let mut strong_base_r: Option<i32> = None;
            for entry in ordered {
                if let Some(sbr) = strong_base_r {
                    if (entry.base_r - sbr).abs() > 3 {
                        continue;
                    }
                }
                let tpl = &entry.tpl;
                if search.width < tpl.width || search.height < tpl.height {
                    continue;
                }
                let max_x = search.width - tpl.width;
                let max_y = search.height - tpl.height;
                let (score, px, py) = if let (Some((ref s4, ref i4)), Some((ref s2, ref i2)), Some(ref c4), Some(ref c2)) =
                    (&pyr.pyr_4x, &pyr.pyr_2x, &entry.coarse_4x, &entry.coarse_2x)
                {
                    // 4x -> 2x -> 1x coarse-to-fine pyramid (40x-100x faster on large pane / full-frame scans!)
                    let max_x2 = s2.width.saturating_sub(c2.width);
                    let max_y2 = s2.height.saturating_sub(c2.height);
                    let peaks4 = match_template_ncc_top_k(s4, i4, c4, 1, 0.48, 6);
                    let mut p_best = (-1.0f32, 0u32, 0u32);
                    for (_, cx4, cy4) in peaks4 {
                        let r2x0 = (cx4 * 2).saturating_sub(3);
                        let r2y0 = (cy4 * 2).saturating_sub(3);
                        let r2x1 = (cx4 * 2 + 3).min(max_x2);
                        let r2y1 = (cy4 * 2 + 3).min(max_y2);
                        let (s2_sc, cx2, cy2) = match_template_ncc_roi(s2, i2, c2, r2x0, r2y0, r2x1, r2y1, 1);
                        if s2_sc < 0.52 {
                            continue;
                        }
                        let rx0 = (cx2 * 2).saturating_sub(4);
                        let ry0 = (cy2 * 2).saturating_sub(4);
                        let rx1 = (cx2 * 2 + 4).min(max_x);
                        let ry1 = (cy2 * 2 + 4).min(max_y);
                        let cand = match_template_ncc_roi(search, &pyr.int_1x, tpl, rx0, ry0, rx1, ry1, 1);
                        if cand.0 > p_best.0 {
                            p_best = cand;
                            if p_best.0 >= 0.95 {
                                break;
                            }
                        }
                    }
                    p_best
                } else if let (Some((ref s2, ref i2)), Some(ref c2)) = (&pyr.pyr_2x, &entry.coarse_2x) {
                    let c_step = if s2.width > 120 || s2.height > 120 { 2 } else { 1 };
                    let peaks = match_template_ncc_top_k(s2, i2, c2, c_step, 0.48, 6);
                    let mut p_best = (-1.0f32, 0u32, 0u32);
                    for (_, cx, cy) in peaks {
                        let rx0 = (cx * 2).saturating_sub(5);
                        let ry0 = (cy * 2).saturating_sub(5);
                        let rx1 = (cx * 2 + 5).min(max_x);
                        let ry1 = (cy * 2 + 5).min(max_y);
                        let cand = match_template_ncc_roi(search, &pyr.int_1x, tpl, rx0, ry0, rx1, ry1, 1);
                        if cand.0 > p_best.0 {
                            p_best = cand;
                        }
                    }
                    p_best
                } else {
                    match_template_ncc_roi(search, &pyr.int_1x, tpl, 0, 0, max_x, max_y, step)
                };
                if score < threshold {
                    continue;
                }
                // Tiny tie-breaker toward the user's configured UI scale template (within ±2.5px radius)
                let scale_bonus = if (entry.base_r as f32 - expected_r).abs() <= 2.5 { 0.008 } else { 0.0 };
                let rank = score + scale_bonus;
                if rank >= best_rank {
                    let x = ((pyr.left as f32 + px as f32 + tpl.width as f32 * 0.5) / shrink).round() as i32;
                    let y = ((pyr.top as f32 + py as f32 + tpl.height as f32 * 0.5) / shrink).round() as i32;
                    let radius = (entry.base_r as f32 / shrink).round() as i32;
                    if entry.skin == WebLayout::Outlined
                        && (x < radius || y < radius || x + radius >= w as i32 || y + radius >= h as i32)
                    {
                        continue;
                    }
                    best_rank = rank;
                    best = Some((score, (x, y, radius), entry.skin));
                    if score >= 0.93 && strong_base_r.is_none() {
                        strong_base_r = Some(entry.base_r);
                    }
                }
            }
            best
        };

        let is_wide = w as f32 / h.max(1) as f32 > 1.5;
        if let Some((x, y, radius)) = hint {
            let half = (radius as f32 * shrink * 1.9).round().max(62.0) as i32;
            let left = ((x as f32 * shrink).round() as i32 - half).max(0);
            let top = ((y as f32 * shrink).round() as i32 - half).max(0);
            let pyr = build_pyramid(left, top, 2 * half, 2 * half);
            // Match hint with threshold 0.76 (Outlined stars surrounded by 6 red purchased branches
            // score ~0.815; keeping Outlined ahead of Classic prevents late-web Classic hijacking!).
            if let Some(lay) = hint_layout {
                if let Some((_, center, skin)) = match_pyramid(&pyr, Some(lay), 0.76, 2) {
                    return Some((center, skin));
                }
                let other = match lay {
                    WebLayout::Outlined => WebLayout::Classic,
                    WebLayout::Classic => WebLayout::Outlined,
                };
                if let Some((_, center, skin)) = match_pyramid(&pyr, Some(other), 0.80, 2) {
                    return Some((center, skin));
                }
            } else {
                if let Some((_, center, skin)) = match_pyramid(&pyr, Some(WebLayout::Outlined), 0.80, 2) {
                    return Some((center, skin));
                }
                if let Some((_, center, skin)) = match_pyramid(&pyr, Some(WebLayout::Classic), 0.82, 2) {
                    return Some((center, skin));
                }
            }
        } else if is_wide {
            // The usual pane is a fast search hint (covers 70%-105% UI scales, ultrawide, AND both Outlined & Classic).
            // Compare Outlined (>=0.80) ahead of Classic (>=0.82) so 6-branch late-level 10.3.0 webs (~0.815)
            // never get hijacked into Classic (`r=36`)!
            let x = (gray.width as f32 * 0.354) as i32;
            let y = (gray.height as f32 * 0.49) as i32;
            let half_x = ((gray.height as f32 * 0.14).max(gray.width as f32 * 0.11)).round() as i32;
            let half_y = (gray.height as f32 * 0.14).round() as i32;
            let fx = (x - half_x).max(0);
            let fy = (y - half_y).max(0);
            let pyr = build_pyramid(fx, fy, 2 * half_x, 2 * half_y);
            let out_hit = match_pyramid(&pyr, Some(WebLayout::Outlined), 0.80, 2);
            if let Some((os, center, skin)) = out_hit {
                if os >= 0.85 {
                    return Some((center, skin));
                }
                if let Some((cs, cc, cskin)) = match_pyramid(&pyr, Some(WebLayout::Classic), 0.85, 2) {
                    if cs > os + 0.04 {
                        return Some((cc, cskin));
                    }
                }
                return Some((center, skin));
            }
            if let Some((_, center, skin)) = match_pyramid(&pyr, Some(WebLayout::Classic), 0.84, 2) {
                return Some((center, skin));
            }
        }
        let left_bound = if is_wide {
            (gray.width as f32 * 0.14).round() as i32
        } else {
            0
        };
        let top = (gray.height as f32 * 0.14).round() as i32;
        let bot = (gray.height as f32 * 0.88).round() as i32;
        let right = if is_wide {
            (gray.width as f32 * 0.66).round() as i32
        } else {
            gray.width as i32
        };
        let sw = (right - left_bound).max(1);
        let sh = (bot - top).max(1);
        let full_pyr = build_pyramid(left_bound, top, sw, sh);
        // Outlined >= 0.78 wins over weaker Classic hits; if Outlined already hit >= 0.96,
        // Classic can never satisfy `cs > os + 0.04` so skip the redundant Classic full-frame scan!
        let outlined = match_pyramid(&full_pyr, Some(WebLayout::Outlined), 0.78, 2);
        if let Some((os, oc, oskin)) = outlined {
            if os >= 0.96 {
                return Some((oc, oskin));
            }
        }
        let classic = match_pyramid(&full_pyr, Some(WebLayout::Classic), 0.78, 2);
        match (outlined, classic) {
            (Some((os, oc, oskin)), Some((cs, cc, cskin))) => {
                if cs > 0.94 && cs > os + 0.04 {
                    Some((cc, cskin))
                } else {
                    Some((oc, oskin))
                }
            }
            (Some((_, oc, oskin)), None) => Some((oc, oskin)),
            (None, Some((_, cc, cskin))) => Some((cc, cskin)),
            (None, None) => None,
        }
    }

    pub(in crate::bloodweb) fn detect_center(
        &self,
        frame: &Frame,
        gray: &GrayImage,
        hint: Option<(i32, i32, i32)>,
        hint_layout: Option<WebLayout>,
        ui_scale_pct: i32,
    ) -> Option<((i32, i32, i32), WebLayout)> {
        if !frame.is_valid() || frame.width < 80 || frame.height < 80 {
            return None;
        }
        let w = frame.width;
        let h = frame.height;
        let ref_scale = crate::cv_util::ui_ref_scale(w as f32, h as f32);
        // Primary pass: native 1080p / 1920x1200 (or downscaled 1440p/1600p/4K). Works for 1080p+ and cropped 1080p frames.
        let primary_shrink = if ref_scale > 1.02 {
            (1.0 / ref_scale).clamp(0.4, 1.0)
        } else {
            1.0
        };
        if let Some(found) = self.find_center_with_shrink(gray, w, h, primary_shrink, hint, hint_layout, ui_scale_pct) {
            return Some(found);
        }
        // Fallback pass for sub-1080p and <16:9 displays (720p/900p/1050p, 4:3 1440x1080/1280x960/1024x768, 5:4 1280x1024, 1600x1080)
        if w >= 800 && h >= 540 && (w as f32 / h as f32) >= 1.20 && ref_scale < 0.98 {
            let up_shrink = (1.0 / ref_scale).clamp(1.02, 2.0);
            return self.find_center_with_shrink(gray, w, h, up_shrink, hint, hint_layout, ui_scale_pct);
        }
        None
    }

    /// Confirms a Level-50 Prestige medallion on a 1080p-normalized game view so 1440p/4K frames
    /// never pay 4x pixel cost or miss the freshness deadline.
    pub fn confirm_prestige_normalized(&self, frame: &Frame, expected: (i32, i32, i32)) -> bool {
        if !frame.is_valid() {
            return false;
        }
        let view = if frame.viewport_size.is_some() {
            frame.clone()
        } else {
            frame.clone().into_game_view()
        };
        let dx = view.origin_x - frame.origin_x;
        let dy = view.origin_y - frame.origin_y;
        let ref_scale = crate::cv_util::ui_ref_scale(view.width as f32, view.height as f32);
        let normalized;
        let input = if ref_scale > 1.02 {
            let w = ((view.width as f32 / ref_scale).round() as u32).max(1);
            let h = ((view.height as f32 / ref_scale).round() as u32).max(1);
            normalized = resize_bgra(&view, w, h);
            &normalized
        } else {
            &view
        };
        let sx = view.width.max(1) as f32 / input.width.max(1) as f32;
        let sy = view.height.max(1) as f32 / input.height.max(1) as f32;
        let norm_hint = (
            ((expected.0 - dx) as f32 / sx).round() as i32,
            ((expected.1 - dy) as f32 / sy).round() as i32,
            ((expected.2 as f32) / sy).round().max(12.0) as i32,
        );
        self.find_prestige_center_with_hint(input, Some(norm_hint)).is_some_and(|(x, y, r)| {
            let fx = (x as f32 * sx).round() as i32 + dx;
            let fy = (y as f32 * sy).round() as i32 + dy;
            let fr = (r as f32 * sy).round() as i32;
            (fx - expected.0).abs().max((fy - expected.1).abs()) <= (fr / 3).max(8)
        })
    }

    /// Fast (< 1 ms) local center presence check around a known center hint without full-frame resize/GrayImage.
    pub(in crate::bloodweb) fn center_present_at_hint(
        &self,
        frame: &Frame,
        hint: (i32, i32, i32),
        hint_layout: Option<WebLayout>,
        ui_scale_pct: i32,
    ) -> bool {
        if !frame.is_valid() {
            return false;
        }
        let view = if frame.viewport_size.is_some() {
            frame.clone()
        } else {
            frame.clone().into_game_view()
        };
        let dx = view.origin_x - frame.origin_x;
        let dy = view.origin_y - frame.origin_y;
        let (hx, hy, hr) = (hint.0 - dx, hint.1 - dy, hint.2);
        let half = (hr as f32 * 1.85).round().max(64.0) as i32;
        let x0 = (hx - half).clamp(0, view.width as i32 - 1);
        let y0 = (hy - half).clamp(0, view.height as i32 - 1);
        let cw = ((hx + half).min(view.width as i32) - x0).max(1);
        let ch = ((hy + half).min(view.height as i32) - y0).max(1);
        if cw < 32 || ch < 32 {
            return false;
        }
        let patch = view.crop(x0, y0, cw, ch);
        let ref_scale = crate::cv_util::ui_ref_scale(view.width as f32, view.height as f32);
        let scale_to_1080 = if ref_scale > 1.02 {
            (1.0 / ref_scale).clamp(0.4, 1.0)
        } else if view.width >= 800
            && view.height >= 540
            && (view.width as f32 / view.height.max(1) as f32) >= 1.20
            && ref_scale < 0.98
        {
            (1.0 / ref_scale).clamp(1.02, 2.0)
        } else {
            1.0
        };
        let norm_patch;
        let src = if (scale_to_1080 - 1.0).abs() > 0.015 {
            let nw = ((patch.width as f32 * scale_to_1080).round() as u32).max(16);
            let nh = ((patch.height as f32 * scale_to_1080).round() as u32).max(16);
            norm_patch = resize_bgra(&patch, nw, nh);
            &norm_patch
        } else {
            &patch
        };
        let gray = GrayImage::from_bgra(src);
        let integral = GrayIntegral::from_gray(&gray);
        let expected_r = 40.0 * (ui_scale_pct.clamp(70, 110) as f32 / 100.0);
        let hint_r_norm = (hr as f32 * scale_to_1080).clamp(24.0, 48.0);
        // Evaluate closest-scale matching templates first so cached levels verify on template #1 (<0.6ms)!
        let mut ordered: Vec<&CenterTemplateEntry> = self
            .outlined_inner_templates
            .iter()
            .chain(self.center_templates.iter())
            .filter(|e| {
                hint_layout.is_none_or(|l| l == e.skin)
                    && (hint_layout.is_none()
                        || (e.base_r as f32 - hint_r_norm).abs() <= 5.0
                        || (e.base_r as f32 - expected_r).abs() <= 4.0)
            })
            .collect();
        ordered.sort_by(|a, b| {
            let da = (a.base_r as f32 - hint_r_norm).abs();
            let db = (b.base_r as f32 - hint_r_norm).abs();
            da.total_cmp(&db)
        });
        let min_score = if hint_layout.is_some() { 0.76 } else { 0.80 };
        let mut best_score = 0.0f32;
        for entry in ordered {
            if gray.width < entry.tpl.width || gray.height < entry.tpl.height {
                continue;
            }
            let (score, _, _) = match_template_ncc_roi(
                &gray,
                &integral,
                &entry.tpl,
                0,
                0,
                gray.width - entry.tpl.width,
                gray.height - entry.tpl.height,
                2,
            );
            if score > best_score {
                best_score = score;
                if best_score >= 0.85 {
                    return true;
                }
            }
        }
        best_score >= min_score
    }

    /// Ultra-fast (< 0.4ms) tight-ROI center presence check safe to run inside an active
    /// `MOUSEEVENTF_LEFTDOWN` hold loop without capturing or resizing the full desktop!
    pub(in crate::bloodweb) fn center_present_in_roi(
        &self,
        roi: &Frame,
        hr: i32,
        full_w: u32,
        full_h: u32,
        hint_layout: Option<WebLayout>,
        ui_scale_pct: i32,
    ) -> bool {
        if !roi.is_valid() || roi.width < 32 || roi.height < 32 {
            return false;
        }
        let ref_scale = crate::cv_util::ui_ref_scale(full_w as f32, full_h as f32);
        let scale_to_1080 = if ref_scale > 1.02 {
            (1.0 / ref_scale).clamp(0.4, 1.0)
        } else if full_w >= 800
            && full_h >= 540
            && (full_w as f32 / full_h.max(1) as f32) >= 1.20
            && ref_scale < 0.98
        {
            (1.0 / ref_scale).clamp(1.02, 2.0)
        } else {
            1.0
        };
        let norm_patch;
        let src = if (scale_to_1080 - 1.0).abs() > 0.015 {
            let nw = ((roi.width as f32 * scale_to_1080).round() as u32).max(16);
            let nh = ((roi.height as f32 * scale_to_1080).round() as u32).max(16);
            norm_patch = resize_bgra(roi, nw, nh);
            &norm_patch
        } else {
            roi
        };
        let gray = GrayImage::from_bgra(src);
        let integral = GrayIntegral::from_gray(&gray);
        let expected_r = 40.0 * (ui_scale_pct.clamp(70, 110) as f32 / 100.0);
        let hint_r_norm = (hr as f32 * scale_to_1080).clamp(24.0, 48.0);
        // Evaluate closest-scale matching templates first so cached levels verify on template #1 (<0.6ms)!
        let mut ordered: Vec<&CenterTemplateEntry> = self
            .outlined_inner_templates
            .iter()
            .chain(self.center_templates.iter())
            .filter(|e| {
                hint_layout.is_none_or(|l| l == e.skin)
                    && (hint_layout.is_none()
                        || (e.base_r as f32 - hint_r_norm).abs() <= 5.0
                        || (e.base_r as f32 - expected_r).abs() <= 4.0)
            })
            .collect();
        ordered.sort_by(|a, b| {
            let da = (a.base_r as f32 - hint_r_norm).abs();
            let db = (b.base_r as f32 - hint_r_norm).abs();
            da.total_cmp(&db)
        });
        let min_score = if hint_layout.is_some() { 0.76 } else { 0.80 };
        let mut best_score = 0.0f32;
        for entry in ordered {
            if gray.width < entry.tpl.width || gray.height < entry.tpl.height {
                continue;
            }
            let (score, _, _) = match_template_ncc_roi(
                &gray,
                &integral,
                &entry.tpl,
                0,
                0,
                gray.width - entry.tpl.width,
                gray.height - entry.tpl.height,
                2,
            );
            if score > best_score {
                best_score = score;
                if best_score >= 0.85 {
                    return true;
                }
            }
        }
        best_score >= min_score
    }

    /// Ultra-fast (< 0.6ms) tight-ROI Prestige medallion presence check safe to run inside
    /// `hold_click_reactive` without blocking on full-screen capture or 4K resize!
    /// Handles DBD's hover-zoom (1.0x -> ~1.65x) AND the crimson blood-swirl hold progress fill
    /// so holding LMB on Prestige NEVER triggers premature early release!
    pub(in crate::bloodweb) fn prestige_present_in_roi(&self, roi: &Frame, local_cx: i32, local_cy: i32, expected_r: i32) -> bool {
        let Some(wreath) = self.prestige_wreath.as_ref() else {
            return false;
        };
        if !roi.is_valid() || roi.width < 32 || roi.height < 32 {
            return false;
        }
        let base_sc = (expected_r as f32 / 42.0).clamp(0.45, 2.5);
        let off = (3.0 * base_sc).round().max(1.0) as i32;
        for &sc_mult in &[0.90f32, 1.0, 1.15, 1.35, 1.55, 1.75] {
            let sc = base_sc * sc_mult;
            for dy in [-off, 0, off] {
                for dx in [-off, 0, off] {
                    if wreath.score_at(roi, local_cx + dx, local_cy + dy, sc) >= 0.40 {
                        return true;
                    }
                }
            }
        }
        // Fallback during active LMB blood-swirl fill animation: the hovered Prestige star
        // maintains a strong crimson core disk (`>= 18%` red pixels) until the hold actually completes!
        let rr = (expected_r as f32 * 0.95).round().max(18.0) as i32;
        let x0 = (local_cx - rr).max(0) as u32;
        let y0 = (local_cy - rr).max(0) as u32;
        let x1 = (local_cx + rr).min(roi.width as i32 - 1) as u32;
        let y1 = (local_cy + rr).min(roi.height as i32 - 1) as u32;
        let (mut red_cnt, mut tot_cnt) = (0u32, 0u32);
        let mut yy = y0;
        while yy <= y1 {
            let mut xx = x0;
            while xx <= x1 {
                let (b, g, r) = roi.pixel_bgr(xx, yy);
                let (hh, ss, vv) = bgr_to_hsv_cv(b, g, r);
                if (hh < 12 || hh > 168) && ss > 125 && vv > 50 {
                    red_cnt += 1;
                }
                tot_cnt += 1;
                xx += 2;
            }
            yy += 2;
        }
        tot_cnt >= 32 && red_cnt * 100 >= tot_cnt * 18
    }

}
