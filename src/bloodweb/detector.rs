use super::*;

/// Precomputed 61x61 annular white mask for the Level 50 Prestige wreath (masks out the P1..P100 numeral inside!)
pub(super) struct PrestigeWreathTemplate {
    pub(super) size: usize,
    pub(super) white: Vec<f32>, // 1.0 where white wreath pixel, 0.0 elsewhere
    pub(super) mask: Vec<bool>, // true only in annulus 10..28px (20..56px at 1080p)
    pub(super) norm: f32,
}

impl PrestigeWreathTemplate {
    pub(super) fn load(path: &Path) -> Option<Self> {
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

    pub(super) fn score_at(&self, frame: &Frame, cx: i32, cy: i32, scale: f32) -> f32 {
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
}

pub(super) struct CenterTemplateEntry {
    pub(super) tpl: NccTemplate,
    pub(super) coarse_2x: Option<NccTemplate>,
    pub(super) coarse_4x: Option<NccTemplate>,
    pub(super) base_r: i32,
    pub(super) skin: WebLayout,
}

impl CenterTemplateEntry {
    pub(super) fn from_gray(img: &GrayImage, base_r: i32, skin: WebLayout) -> Option<Self> {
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

pub struct BloodwebDetector {
    pub(super) center_templates: Vec<CenterTemplateEntry>,
    pub(super) outlined_inner_templates: Vec<CenterTemplateEntry>,
    pub(super) prestige_wreath: Option<PrestigeWreathTemplate>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum WebLayout {
    Classic,
    Outlined,
}

impl BloodwebDetector {
    pub fn load(root: &Path) -> Self {
        let mut center_templates = Vec::new();
        let mut outlined_inner_templates = Vec::new();
        let mut prestige_wreath = None;
        let ref_dir = root.join("assets").join("bloodweb_refs");
        if let Ok(rd) = std::fs::read_dir(&ref_dir) {
            let mut paths: Vec<PathBuf> = rd.flatten().map(|e| e.path()).collect();
            // Sort deterministically so 100%-scale templates always load before any ui90 variants!
            paths.sort_by(|a, b| {
                let fa = a.file_name().and_then(|n| n.to_str()).unwrap_or("");
                let fb = b.file_name().and_then(|n| n.to_str()).unwrap_or("");
                fa.contains("ui90")
                    .cmp(&fb.contains("ui90"))
                    .then_with(|| fa.cmp(fb))
            });
            let mut seen_bytes: Vec<Vec<u8>> = Vec::new();
            for p in paths {
                if !p.extension().and_then(|e| e.to_str()).map(|e| e.eq_ignore_ascii_case("png")).unwrap_or(false) {
                    continue;
                }
                let fname = p.file_name().and_then(|n| n.to_str()).unwrap_or("");
                if fname.contains("prestige_wreath") {
                    prestige_wreath = PrestigeWreathTemplate::load(&p);
                    continue;
                }
                let Ok(bytes) = std::fs::read(&p) else {
                    continue;
                };
                // Skip byte-identical duplicates (e.g. ui90_center_level11.png == center_level11.png,
                // v56_early_center_glyph.png == glyph.png) which otherwise corrupt base_r or double NCC work!
                if seen_bytes.iter().any(|prev| prev == &bytes) {
                    continue;
                }
                seen_bytes.push(bytes.clone());
                let Ok(img) = image::load_from_memory(&bytes) else {
                    continue;
                };
                let luma = img.to_luma8();
                let g = GrayImage {
                    width: luma.width(),
                    height: luma.height(),
                    data: luma.into_raw(),
                };
                if fname == "v103_center.png" {
                    // The outer pixels change when connected branches turn gold or red.
                    // Match the emblem inside the frame across both fresh and active webs
                    // across the full 70..110% UI scale range in 5% steps!
                    let inset = (g.width / 12) as i32;
                    let size = g.width as i32 - 2 * inset;
                    let glyph = g.crop(inset, inset, size, size);
                    for scale in [1.0f32, 0.95, 0.90, 0.85, 0.80, 0.75, 0.70, 1.05, 1.10] {
                        let radius = (40.0 * scale).round() as i32;
                        for (reference, templates) in [(&g, &mut center_templates), (&glyph, &mut outlined_inner_templates)] {
                            let dim = (reference.width as f32 * scale).round().max(18.0) as u32;
                            if let Some(entry) = CenterTemplateEntry::from_gray(&reference.resize(dim, dim), radius, WebLayout::Outlined) {
                                templates.push(entry);
                            }
                        }
                    }
                    continue;
                }
                // Real 100%-scale center glyphs are ~49x49 -> base_r = 40; real 90%-scale are <=45x45 -> base_r = 36
                let is_true_90 = g.width <= 45 && g.height <= 45;
                if let Some(entry) = CenterTemplateEntry::from_gray(&g, if is_true_90 { 36 } else { 40 }, WebLayout::Classic) {
                    center_templates.push(entry);
                }
                // Synthesize scaled Classic center templates across 70%..105% UI scales (5% steps)!
                if !is_true_90 && g.width >= 46 {
                    let mut seen_dims = vec![g.width];
                    for scale in [0.95f32, 0.90, 0.85, 0.80, 0.75, 0.70, 1.05] {
                        let dim = ((g.width as f32 * scale).round() as u32).max(20);
                        if seen_dims.contains(&dim) {
                            continue;
                        }
                        seen_dims.push(dim);
                        let gs = g.resize(dim, dim);
                        let radius = (40.0 * scale).round() as i32;
                        if let Some(entry) = CenterTemplateEntry::from_gray(&gs, radius, WebLayout::Classic) {
                            center_templates.push(entry);
                        }
                    }
                }
            }
        }
        Self {
            center_templates,
            outlined_inner_templates,
            prestige_wreath,
        }
    }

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
        let base_scale = if is_wide || h > 1100 { h as f32 / 1080.0 } else { 1.0 };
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
            // Refine center and verify annular white wreath correlation
            for &sc in &scales {
                for &dy in offsets {
                    for &dx in offsets {
                        let s = wreath.score_at(frame, cx + dx, cy + dy, sc);
                        if s >= threshold && best.map(|b| s > b.0).unwrap_or(true) {
                            best = Some((s, cx + dx, cy + dy, (42.0 * sc).round() as i32));
                        }
                    }
                }
            }
        }
        best.map(|(_, cx, cy, r)| (cx, cy, r))
    }

    /// Detects the Prestige Reward / Unlock modal ("UNLOCKED" / "РАЗБЛОКИРОВАНО" / "НАВЫКИ РАЗБЛОКИРОВАНЫ"
    /// + bottom-right "OK" button) and returns the clickable `(x, y)` coordinates in window-local pixels!
    #[cfg(test)]
    pub fn find_reward_ok_button(frame: &Frame, ocr: &WinOcr) -> Option<(i32, i32)> {
        Self::find_reward_ok_button_ex(frame, ocr, false)
    }

    pub fn find_reward_ok_button_ex(
        frame: &Frame,
        ocr: &WinOcr,
        allow_titleless_ok: bool,
    ) -> Option<(i32, i32)> {
        if !frame.is_valid() {
            return None;
        }
        let view = frame.clone().into_game_view();
        let dx = view.origin_x - frame.origin_x;
        let dy = view.origin_y - frame.origin_y;
        let frame = &view;
        let w = frame.width as i32;
        let h = frame.height as i32;
        // 1. Check bottom-right OK button zone (76%..95% x, 76%..94% y)
        let ok_roi = frame.crop(
            (w as f32 * 0.76) as i32,
            (h as f32 * 0.76) as i32,
            (w as f32 * 0.19) as i32,
            (h as f32 * 0.18) as i32,
        );
        let pages = ocr.recognize_positioned(&ok_roi, true);
        let button = pages.iter().flatten().find(|line| is_reward_ok_token(&line.text))?;
        let click_pt = {
            let (x1, y1, x2, y2) = button.bounds;
            (
                dx + ok_roi.origin_x - frame.origin_x + ((x1 + x2) * 0.5).round() as i32,
                dy + ok_roi.origin_y - frame.origin_y + ((y1 + y2) * 0.5).round() as i32,
            )
        };
        // 2. Confirm top-center reward banner using fast RU+EN mode (widened ROI for 70-100% UI scale
        //    and multi-line Russian titles like "ОБЩИЕ НАВЫКИ РАЗБЛОКИРОВАНЫ" / "АМУЛЕТ РАЗБЛОКИРОВАН").
        let title_roi = frame.crop(
            (w as f32 * 0.16) as i32,
            (h as f32 * 0.10) as i32,
            (w as f32 * 0.68) as i32,
            (h as f32 * 0.32) as i32,
        );
        let mut title_lines = ocr.recognize_frame_with_mode(&title_roi, 1);
        let mut has_title = title_lines.iter().any(|l| is_reward_modal_title(l));
        if !has_title {
            // Fall back to all installed Windows OCR languages (DE/FR/ES/PL/IT/PT/JA/KO/ZH/TH).
            title_lines = ocr.recognize_frame(&title_roi);
            has_title = title_lines.iter().any(|l| is_reward_modal_title(l));
        }
        if has_title {
            return Some(click_pt);
        }
        // Fallback while explicitly awaiting post-Prestige modal dismissal on systems where Windows lacks
        // the Russian OCR language pack (so Cyrillic title fails to OCR even though bottom-right "OK" reads cleanly!).
        if allow_titleless_ok && is_strict_ok_token(&button.text) {
            return Some(click_pt);
        }
        None
    }

    #[cfg(test)]
    pub(super) fn purchase_confirmed(frame: &Frame, target: &BwNode) -> bool {
        if !frame.is_valid() || target.state != BwNodeState::Available {
            return false;
        }
        Self::purchase_confirmed_roi(frame, target.x, target.y, target.radius)
    }

    pub fn purchase_confirmed_roi(roi: &Frame, x: i32, y: i32, radius: i32) -> bool {
        if !roi.is_valid() {
            return false;
        }
        let (red, gold) = Self::ring_fractions(roi, x, y, radius);
        if node_ring_state(red, gold) == BwNodeState::Purchased {
            return true;
        }
        // Purchased nodes shrink from full radius to ~66–76% radius immediately upon committing.
        let mut prev_r = radius;
        for frac in [0.76f32, 0.66f32] {
            let shrunk_r = ((radius as f32 * frac).round() as i32).max(10);
            if shrunk_r < prev_r - 1 {
                prev_r = shrunk_r;
                let (sred, sgold) = Self::ring_fractions(roi, x, y, shrunk_r);
                if node_ring_state(sred, sgold) == BwNodeState::Purchased {
                    return true;
                }
            }
        }
        false
    }

    /// Strict 360-degree completion check for mid-hold early LMB release:
    /// DBD's clockwise hold-progress ring reaches `opposite_pairs >= 8` at ~62.5% BEFORE
    /// committing the purchase, so early release MUST require a nearly complete crimson ring
    /// (`red >= 0.86`, `opposite_pairs >= 26`, and remaining gold `<= 0.12`) at either the
    /// normal radius OR the post-commit shrunk radius (`~0.76 * radius`)!
    pub fn purchase_ring_complete_roi(roi: &Frame, x: i32, y: i32, radius: i32) -> bool {
        if !roi.is_valid() {
            return false;
        }
        let (red, gold, opposite_pairs) = Self::ring_fractions_detailed(roi, x, y, radius);
        if red >= 0.86 && opposite_pairs >= 26 && gold <= 0.12 {
            return true;
        }
        let shrunk_r = ((radius as f32 * 0.76).round() as i32).max(10);
        if shrunk_r < radius - 1 {
            let (sred, sgold, sopp) = Self::ring_fractions_detailed(roi, x, y, shrunk_r);
            if sred >= 0.86 && sopp >= 26 && sgold <= 0.12 {
                return true;
            }
        }
        false
    }

    pub(super) fn find_center_with_shrink(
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

    pub(super) fn detect_center(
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
        // Primary pass: native 1080p (or downscaled 1440p/4K). Works for 1080p+ and cropped 1080p frames.
        let primary_shrink = if h > 1100 {
            (1080.0 / h as f32).clamp(0.4, 1.0)
        } else {
            1.0
        };
        if let Some(found) = self.find_center_with_shrink(gray, w, h, primary_shrink, hint, hint_layout, ui_scale_pct) {
            return Some(found);
        }
        // Fallback pass for 720p/900p/1050p displays (upscale to 1080p reference when primary 1:1 didn't match)
        if (540..1060).contains(&h) && (w as f32 / h as f32) >= 1.50 {
            let up_shrink = (1080.0 / h as f32).clamp(1.02, 1.8);
            return self.find_center_with_shrink(gray, w, h, up_shrink, hint, hint_layout, ui_scale_pct);
        }
        None
    }

    /// Ultra-fast 16-angle × 3-scale coarse ring screener for candidate radius/center refinement;
    /// surviving refined candidates are always validated by exact 64-angle [`Self::ring_fractions`].
    /// Detects crimson Purchased rings (opposite-arc), vivid warm-gold Available rings (opposite-arc),
    /// AND ridge-verified pale-parchment Available rings (DBD 10.3.0 Lery's / Winter lobbies) while
    /// rejecting flat bright walls/fog completely so Locked nodes never drift off-center!
    pub(super) fn ring_fractions_fast(frame: &Frame, x: i32, y: i32, r: i32) -> (f32, f32) {
        let w = frame.width as i32;
        let h = frame.height as i32;
        let scales = [0.90f32, 1.02, 1.14];
        let mut red_bits = 0u16;
        let mut gold_bits = 0u16;
        let mut pale_bits = 0u16;
        let trig = trig_table_64();
        let rf = r as f32;
        let delta = if r <= 28 {
            (2.0 + (r - 16).max(0) as f32 * (2.0 / 12.0)).clamp(2.0, 4.0)
        } else {
            (rf * 0.105).clamp(4.0, 9.0)
        };
        let margin = delta.ceil() as i32;
        let lum = |px: i32, py: i32| -> i32 {
            let (b, g, rr) = frame.pixel_bgr(px.clamp(0, w - 1) as u32, py.clamp(0, h - 1) as u32);
            (b as i32 * 29 + g as i32 * 150 + rr as i32 * 77) >> 8
        };
        for step in 0..16u16 {
            let (ca, sa) = trig[(step as usize) * 4];
            let mut any_red = false;
            let mut any_gold = false;
            let mut any_pale = false;
            for &sc in &scales {
                let rad = rf * sc;
                let px = (x as f32 + ca * rad).round() as i32;
                let py = (y as f32 + sa * rad).round() as i32;
                if px < 0 || py < 0 || px >= w || py >= h {
                    continue;
                }
                let (b, g, rr) = frame.pixel_bgr(px as u32, py as u32);
                if !any_red && is_red_ring_bgr(b, g, rr) {
                    any_red = true;
                }
                if !any_gold && is_vivid_gold_ring_bgr(b, g, rr) {
                    any_gold = true;
                    any_pale = true;
                } else if !any_pale
                    && px >= margin
                    && py >= margin
                    && px < w - margin
                    && py < h - margin
                    && is_pale_gold_ring_bgr(b, g, rr)
                {
                    let lm = (b as i32 * 29 + g as i32 * 150 + rr as i32 * 77) >> 8;
                    let ix = (x as f32 + ca * (rad - delta)).round() as i32;
                    let iy = (y as f32 + sa * (rad - delta)).round() as i32;
                    let ox = (x as f32 + ca * (rad + delta)).round() as i32;
                    let oy = (y as f32 + sa * (rad + delta)).round() as i32;
                    if lm - lum(ix, iy) > 11 && lm - lum(ox, oy) > 11 {
                        any_pale = true;
                    }
                }
                if any_red && any_gold {
                    break;
                }
            }
            if any_red { red_bits |= 1u16 << step; }
            if any_gold { gold_bits |= 1u16 << step; }
            if any_pale { pale_bits |= 1u16 << step; }
        }
        let red_opp = ((red_bits >> 8) & red_bits).count_ones();
        let gold_opp = ((gold_bits >> 8) & gold_bits).count_ones();
        let pale_opp = ((pale_bits >> 8) & pale_bits).count_ones();
        let red = if red_opp >= 2 { red_bits.count_ones() as f32 / 16.0 } else { 0.0 };
        let gold = if gold_opp >= 2 {
            gold_bits.count_ones() as f32 / 16.0
        } else if pale_opp >= 4 && pale_bits.count_ones() >= 9 {
            pale_bits.count_ones() as f32 / 16.0
        } else {
            0.0
        };
        (red, gold)
    }

    /// Scale-invariant + ReShade-resilient port of AutoBloodWeb's `ring_fractions` + `gold_ring_support`!
    pub fn ring_fractions(frame: &Frame, x: i32, y: i32, r: i32) -> (f32, f32) {
        let (red, gold, _) = Self::ring_fractions_detailed(frame, x, y, r);
        (red, gold)
    }

    pub(super) fn ring_fractions_detailed(frame: &Frame, x: i32, y: i32, r: i32) -> (f32, f32, u32) {
        let w = frame.width as i32;
        let h = frame.height as i32;
        let scales = [0.86f32, 0.95, 1.04, 1.13, 1.22];
        let mut red_angles = 0u64;
        let mut gold_hits = 0u32;
        let mut pale_hits = 0u32;
        let trig = trig_table_64();
        let rf = r as f32;

        for (ai, &(ca, sa)) in trig.iter().enumerate() {
            let mut any_red = false;
            let mut any_gold = false;
            let mut any_pale = false;
            for &sc in &scales {
                let px = (x as f32 + ca * rf * sc).round() as i32;
                let py = (y as f32 + sa * rf * sc).round() as i32;
                if px < 0 || py < 0 || px >= w || py >= h {
                    continue;
                }
                let (b, g, rr) = frame.pixel_bgr(px as u32, py as u32);
                if !any_red && is_red_ring_bgr(b, g, rr) {
                    any_red = true;
                }
                if !any_gold && is_vivid_gold_ring_bgr(b, g, rr) {
                    any_gold = true;
                    any_pale = true;
                } else if !any_pale && is_pale_gold_ring_bgr(b, g, rr) {
                    any_pale = true;
                }
                if any_red && any_gold {
                    break;
                }
            }
            if any_red {
                red_angles |= 1u64 << ai;
            }
            if any_gold {
                gold_hits += 1;
            }
            if any_pale {
                pale_hits += 1;
            }
        }

        // A purchased rim has red on opposing arcs. Fire and ground streaks often
        // cover nearly half a circle but cluster on the same side of its center.
        let opposite_pairs = ((red_angles >> 32) & red_angles).count_ones();
        let red = if opposite_pairs >= 8 { red_angles.count_ones() as f32 / 64.0 } else { 0.0 };
        let mut gold = gold_hits as f32 / 64.0;
        if gold > 0.42 && Self::gold_ring_support(frame, x, y, r, false) <= 0.62 {
            gold = 0.0;
        }
        // Winter-lobby / pale-parchment fallback (DBD 10.3.0 Bone Chill / cool snow fog where
        // the cream-gold Available ring drops to S=18..34): ONLY activates when a full circular
        // bright radial ridge (`support >= 0.58`, darker on BOTH inside and outside) confirms a real ring!
        if red <= 0.42 && gold <= 0.42 {
            let pale = pale_hits as f32 / 64.0;
            if pale >= 0.55 && Self::gold_ring_support(frame, x, y, r, true) >= 0.58 {
                gold = pale;
            }
        }
        (red, gold, opposite_pairs)
    }

    pub(super) fn gold_ring_support(frame: &Frame, x: i32, y: i32, r: i32, allow_pale: bool) -> f32 {
        let w = frame.width as i32;
        let h = frame.height as i32;
        let trig = trig_table_48();
        let mut hits = 0u32;
        // Smooth scale-continuous radial delta (exact 4.0 across 1080p r=28..38, zero cliff at r=25..26).
        let delta = if r <= 28 {
            (2.0 + (r - 16).max(0) as f32 * (2.0 / 12.0)).clamp(2.0, 4.0)
        } else {
            (r as f32 * 0.105).max(4.0).min(9.0)
        };
        let margin = delta.ceil() as i32;
        let ridge_min = if allow_pale { 11 } else { 14 };
        let lum = |px: i32, py: i32| -> i32 {
            let (b, g, rr) = frame.pixel_bgr(px.clamp(0, w - 1) as u32, py.clamp(0, h - 1) as u32);
            (b as i32 * 29 + g as i32 * 150 + rr as i32 * 77) >> 8
        };
        for &(ca, sa) in trig.iter() {
            let mut found = false;
            for step in 0..8 {
                let rad = r as f32 * (0.86 + step as f32 * 0.05);
                let mx = (x as f32 + ca * rad).round() as i32;
                let my = (y as f32 + sa * rad).round() as i32;
                if mx < margin || my < margin || mx >= w - margin || my >= h - margin {
                    continue;
                }
                let (b, g, rr) = frame.pixel_bgr(mx as u32, my as u32);
                let color_ok = if allow_pale {
                    is_vivid_gold_ring_bgr(b, g, rr) || is_pale_gold_ring_bgr(b, g, rr)
                } else {
                    is_vivid_gold_ring_bgr(b, g, rr)
                };
                if color_ok {
                    let ix = (x as f32 + ca * (rad - delta)).round() as i32;
                    let iy = (y as f32 + sa * (rad - delta)).round() as i32;
                    let ox = (x as f32 + ca * (rad + delta)).round() as i32;
                    let oy = (y as f32 + sa * (rad + delta)).round() as i32;
                    let lm = lum(mx, my);
                    if lm - lum(ix, iy) > ridge_min && lm - lum(ox, oy) > ridge_min {
                        found = true;
                        break;
                    }
                }
            }
            if found {
                hits += 1;
            }
        }
        hits as f32 / 48.0
    }

    /// Scans the full Bloodweb: center, all rings' nodes (Available/Purchased/Locked),
    /// states, icon IDs, and graph edges via Gradient Circle Hough + AutoBloodWeb framing & edge validation.
    #[cfg(test)]
    pub fn scan(
        &self,
        frame: &Frame,
        catalog: &IconCatalog,
        role: &str,
        character: &str,
        hint: Option<(i32, i32, i32)>,
    ) -> BwScanSummary {
        self.scan_with_ui_scale(frame, catalog, role, character, hint, 100)
    }

    #[cfg(test)]
    pub fn scan_with_ui_scale(
        &self,
        frame: &Frame,
        catalog: &IconCatalog,
        role: &str,
        character: &str,
        hint: Option<(i32, i32, i32)>,
        ui_scale_pct: i32,
    ) -> BwScanSummary {
        self.scan_with_layout_hint(frame, catalog, role, character, hint, None, ui_scale_pct).0
    }

    pub(crate) fn scan_with_layout_hint(
        &self,
        frame: &Frame,
        catalog: &IconCatalog,
        role: &str,
        character: &str,
        hint: Option<(i32, i32, i32)>,
        hint_layout: Option<WebLayout>,
        ui_scale_pct: i32,
    ) -> (BwScanSummary, Option<WebLayout>) {
        self.scan_with_layout_hint_ex(frame, catalog, role, character, hint, hint_layout, ui_scale_pct, true)
    }

    /// Scans Bloodweb geometry and node ring states, optionally skipping catalog icon matching
    /// (`match_icons = false`) during rapid new-level fade-in settle probes (then matching icons
    /// once on the final settled frame for 3-4x faster level startup with zero accuracy loss!).
    pub(crate) fn scan_with_layout_hint_ex(
        &self,
        frame: &Frame,
        catalog: &IconCatalog,
        role: &str,
        character: &str,
        hint: Option<(i32, i32, i32)>,
        hint_layout: Option<WebLayout>,
        ui_scale_pct: i32,
        match_icons: bool,
    ) -> (BwScanSummary, Option<WebLayout>) {
        let view = frame.clone().into_game_view();
        let dx = view.origin_x - frame.origin_x;
        let dy = view.origin_y - frame.origin_y;
        let normalized;
        let input = if view.height > 1100 {
            let w = ((view.width as f32 * 1080.0 / view.height as f32).round() as u32).max(1);
            normalized = resize_bgra(&view, w, 1080);
            &normalized
        } else {
            &view
        };
        let sx = view.width.max(1) as f32 / input.width.max(1) as f32;
        let sy = view.height.max(1) as f32 / input.height.max(1) as f32;
        let to_view = |x: i32, y: i32, r: i32| (
            (x as f32 * sx).round() as i32 + dx,
            (y as f32 * sy).round() as i32 + dy,
            (r as f32 * sy).round() as i32,
        );
        let (mut scan, layout) = self.scan_view(
            input,
            catalog,
            role,
            character,
            hint.map(|(x, y, r)| (
                ((x - dx) as f32 / sx).round() as i32,
                ((y - dy) as f32 / sy).round() as i32,
                (r as f32 / sy).round() as i32,
            )),
            hint_layout,
            ui_scale_pct,
            match_icons,
        );
        scan.center = scan.center.map(|(x, y, r)| to_view(x, y, r));
        for node in &mut scan.nodes {
            (node.x, node.y, node.radius) = to_view(node.x, node.y, node.radius);
        }
        (scan, layout)
    }

    /// Runs full catalog icon matching in-place on a geometry-only settled `BwScanSummary`.
    /// Uses `std::thread::scope` across up to 4 threads on large L49–50 webs (`>= 8` non-purchased nodes)
    /// for a ~3–4x speedup with identical deterministic results!
    pub(crate) fn match_icons_on_scan(
        frame: &Frame,
        scan: &mut BwScanSummary,
        layout: Option<WebLayout>,
        catalog: &IconCatalog,
        role: &str,
        character: &str,
    ) {
        let Some((_, _, base_r)) = scan.center else { return };
        if scan.nodes.len() <= 1 || scan.nodes[0].state == BwNodeState::Prestige {
            return;
        }
        let eff_layout = layout.unwrap_or(WebLayout::Outlined);
        let feats = catalog.prepare_features(role, character);
        let br = base_r.max(16);
        let active_cnt = scan.nodes.iter().skip(1).filter(|n| n.state != BwNodeState::Purchased).count();
        if active_cnt >= 8 {
            let threads = std::thread::available_parallelism().map(|n| n.get()).unwrap_or(2).clamp(2, 4);
            let slice = &mut scan.nodes[1..];
            let chunk = slice.len().div_ceil(threads).max(1);
            std::thread::scope(|scope| {
                for part in slice.chunks_mut(chunk) {
                    let feats_ref = &feats;
                    scope.spawn(move || {
                        for node in part.iter_mut() {
                            if node.state != BwNodeState::Purchased {
                                match_single_node_icon(frame, node, br, eff_layout, feats_ref);
                            }
                        }
                    });
                }
            });
        } else {
            for node in scan.nodes.iter_mut().skip(1) {
                if node.state == BwNodeState::Purchased {
                    continue;
                }
                match_single_node_icon(frame, node, br, eff_layout, &feats);
            }
        }
    }

    /// Confirms a Level-50 Prestige medallion on a 1080p-normalized game view so 1440p/4K frames
    /// never pay 4x pixel cost or miss the freshness deadline.
    pub fn confirm_prestige_normalized(&self, frame: &Frame, expected: (i32, i32, i32)) -> bool {
        if !frame.is_valid() {
            return false;
        }
        let view = frame.clone().into_game_view();
        let dx = view.origin_x - frame.origin_x;
        let dy = view.origin_y - frame.origin_y;
        let normalized;
        let input = if view.height > 1100 {
            let w = ((view.width as f32 * 1080.0 / view.height as f32).round() as u32).max(1);
            normalized = resize_bgra(&view, w, 1080);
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
    pub(super) fn center_present_at_hint(
        &self,
        frame: &Frame,
        hint: (i32, i32, i32),
        hint_layout: Option<WebLayout>,
        ui_scale_pct: i32,
    ) -> bool {
        if !frame.is_valid() {
            return false;
        }
        let view = frame.clone().into_game_view();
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
        let scale_to_1080 = if view.height > 1100 {
            (1080.0 / view.height as f32).clamp(0.4, 1.0)
        } else if (540..1060).contains(&view.height) && (view.width as f32 / view.height as f32) >= 1.50 {
            (1080.0 / view.height as f32).clamp(1.02, 1.8)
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
        best_score >= 0.82
    }

    /// Ultra-fast (< 0.4ms) tight-ROI center presence check safe to run inside an active
    /// `MOUSEEVENTF_LEFTDOWN` hold loop without capturing or resizing the full desktop!
    pub(super) fn center_present_in_roi(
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
        let scale_to_1080 = if full_h > 1100 {
            (1080.0 / full_h as f32).clamp(0.4, 1.0)
        } else if (540..1060).contains(&full_h) && (full_w as f32 / full_h.max(1) as f32) >= 1.50 {
            (1080.0 / full_h as f32).clamp(1.02, 1.8)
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
        best_score >= 0.82
    }

    /// Ultra-fast (< 0.6ms) tight-ROI Prestige medallion presence check safe to run inside
    /// `hold_click_reactive` without blocking on full-screen capture or 4K resize!
    /// Handles DBD's hover-zoom (1.0x -> ~1.65x) AND the crimson blood-swirl hold progress fill
    /// so holding LMB on Prestige NEVER triggers premature early release!
    pub(super) fn prestige_present_in_roi(&self, roi: &Frame, local_cx: i32, local_cy: i32, expected_r: i32) -> bool {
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

    /// Ultra-fast (< 1 ms) within-level state update on a locked-in Bloodweb layout:
    /// verifies the center is still present, refreshes every node's Available/Purchased/Locked ring state,
    /// prunes Entity-swallowed nodes (thick pitch-black smoky rim), and preserves stable icon IDs & graph edges!
    /// Returns `None` if the web transitioned or no confirmed available nodes remain (triggering a full rescan).
    pub(super) fn refresh_cached_web_states(
        &self,
        frame: &Frame,
        cached: &BwScanSummary,
        layout_hint: Option<WebLayout>,
        ui_scale_pct: i32,
    ) -> Option<BwScanSummary> {
        self.refresh_cached_web_states_with_rematch(frame, cached, layout_hint, ui_scale_pct, None)
    }

    /// Same ultra-fast cached refresh, plus unconditionally re-matching any node that transitions
    /// `Locked -> Available` at full brightness so dimmed Locked priority items and offerings that
    /// were missed or mis-matched are reliably identified the moment they unlock!
    pub(super) fn refresh_cached_web_states_with_rematch(
        &self,
        frame: &Frame,
        cached: &BwScanSummary,
        layout_hint: Option<WebLayout>,
        ui_scale_pct: i32,
        rematch: Option<(&IconCatalog, &str, &str)>,
    ) -> Option<BwScanSummary> {
        let center = cached.center?;
        if cached.nodes.len() <= 1 || !self.center_present_at_hint(frame, center, layout_hint, ui_scale_pct) {
            return None;
        }
        let w = frame.width as i32;
        let h = frame.height as i32;
        let trig = trig_table_64();
        let dark_rim_bgr = |x: i32, y: i32, r: i32| -> f32 {
            let rf = r as f32;
            let mut thick_hits = 0u32;
            for &(ca, sa) in trig.iter() {
                let mut dark_bands = 0u32;
                for sc in [0.84f32, 0.94, 1.04] {
                    let px = (x as f32 + ca * rf * sc).round().clamp(0.0, (w - 1) as f32) as u32;
                    let py = (y as f32 + sa * rf * sc).round().clamp(0.0, (h - 1) as f32) as u32;
                    let (b, g, rr) = frame.pixel_bgr(px, py);
                    let lum = (b as u32 * 29 + g as u32 * 150 + rr as u32 * 77) >> 8;
                    if lum < 22 {
                        dark_bands += 1;
                    }
                }
                if dark_bands >= 2 {
                    thick_hits += 1;
                }
            }
            thick_hits as f32 / 64.0
        };

        let mut keep = vec![true; cached.nodes.len()];
        let mut updated = cached.nodes.clone();
        let mut avail_cnt = 0usize;
        let mut newly_unlocked: Vec<usize> = Vec::new();
        for (idx, node) in updated.iter_mut().enumerate().skip(1) {
            let prev_state = node.state;
            let (mut red, mut gold) = Self::ring_fractions(frame, node.x, node.y, node.radius);
            let mut next_state = node_ring_state(red, gold);
            // Purchased nodes shrink from full radius to ~66–76%; only previously Available nodes can
            // become newly shrunk Purchased nodes, halving `ring_fractions` calls on 20+ Locked nodes!
            if prev_state == BwNodeState::Available
                && next_state != BwNodeState::Purchased
                && (node.radius as f32) >= (center.2 as f32 * 0.66)
            {
                let mut prev_r = node.radius;
                for frac in [0.76f32, 0.66f32] {
                    let shrunk_r = ((node.radius as f32 * frac).round() as i32).max(10);
                    if shrunk_r < prev_r - 1 {
                        prev_r = shrunk_r;
                        let (sr, sg) = Self::ring_fractions(frame, node.x, node.y, shrunk_r);
                        if node_ring_state(sr, sg) == BwNodeState::Purchased {
                            red = sr;
                            gold = sg;
                            next_state = BwNodeState::Purchased;
                            node.radius = shrunk_r;
                            break;
                        }
                    }
                }
            }
            if prev_state == BwNodeState::Purchased {
                // Once purchased on this level, never regress to Locked on transient particle flashes
                if next_state == BwNodeState::Purchased || red > 0.25 {
                    node.red_score = red.max(node.red_score);
                    continue;
                }
                // Purchased node vanished -> web likely transitioned, force full rescan
                return None;
            }
            let has_ring = red > 0.42 || gold > 0.42;
            if !has_ring && dark_rim_bgr(node.x, node.y, node.radius) > 0.38 {
                // Entity consumed this node -> drop it from the cached graph
                keep[idx] = false;
                continue;
            }
            node.state = next_state;
            node.red_score = red;
            node.gold_score = gold;
            if next_state == BwNodeState::Available {
                avail_cnt += 1;
                // Unconditionally re-match any Locked -> Available node at full brightness so dimmed
                // Locked items that initially mis-matched another icon are guaranteed to be identified!
                if prev_state == BwNodeState::Locked {
                    newly_unlocked.push(idx);
                }
            }
        }
        if avail_cnt == 0 {
            return None;
        }
        if !newly_unlocked.is_empty() {
            if let Some((catalog, role, character)) = rematch {
                let feats = catalog.prepare_features(role, character);
                let eff_layout = layout_hint.unwrap_or(WebLayout::Outlined);
                let base_r = center.2.max(16);
                for idx in newly_unlocked {
                    let prev_id = updated[idx].icon_id.clone();
                    let prev_name = updated[idx].icon_name.clone();
                    let prev_sc = updated[idx].icon_score;
                    let prev_rar = updated[idx].rarity.clone();
                    let prev_ev = updated[idx].is_event;
                    let prev_perk = updated[idx].is_perk;
                    match_single_node_icon(frame, &mut updated[idx], base_r, eff_layout, &feats);
                    // Trust the full-brightness match whenever it identifies an icon (dimmed Locked
                    // crops can mis-match a wrong glyph with an inflated score); only keep `prev_id`
                    // if the bright rematch returned `None` due to a transient frame artifact.
                    if prev_id.is_some() && updated[idx].icon_id.is_none() {
                        updated[idx].icon_id = prev_id;
                        updated[idx].icon_name = prev_name;
                        updated[idx].icon_score = prev_sc;
                        updated[idx].rarity = prev_rar;
                        updated[idx].is_event = prev_ev;
                        updated[idx].is_perk = prev_perk;
                    }
                }
            }
        }
        let mut remap = vec![usize::MAX; updated.len()];
        let mut nodes = Vec::with_capacity(updated.len());
        for (old_i, mut node) in updated.into_iter().enumerate() {
            if !keep[old_i] {
                continue;
            }
            let new_i = nodes.len();
            remap[old_i] = new_i;
            node.id = new_i;
            nodes.push(node);
        }
        let edges = cached
            .edges
            .iter()
            .filter_map(|&(a, b)| (keep[a] && keep[b]).then_some((remap[a], remap[b])))
            .collect();
        Some(BwScanSummary {
            center: Some(center),
            nodes,
            edges,
            chosen_id: None,
            route: Vec::new(),
            reason: String::new(),
        })
    }

    pub(super) fn scan_view(
        &self,
        frame: &Frame,
        catalog: &IconCatalog,
        role: &str,
        character: &str,
        hint: Option<(i32, i32, i32)>,
        hint_layout: Option<WebLayout>,
        ui_scale_pct: i32,
        match_icons: bool,
    ) -> (BwScanSummary, Option<WebLayout>) {
        let gray = GrayImage::from_bgra(frame);
        let (center, layout) = match self.detect_center(frame, &gray, hint, hint_layout, ui_scale_pct) {
            Some(found) => found,
            None => {
                // Check for Level 50 Prestige-ready wreath medallion (works for P1..P100!)
                if let Some((px, py, pr)) = self.find_prestige_center_with_hint(frame, hint) {
                    return (
                        BwScanSummary {
                            center: Some((px, py, pr)),
                            nodes: vec![BwNode {
                                id: 0,
                                x: px,
                                y: py,
                                radius: pr,
                                ring: 0,
                                state: BwNodeState::Prestige,
                                icon_id: None,
                                icon_name: "Prestige".into(),
                                icon_score: 1.0,
                                rarity: "prestige".into(),
                                is_perk: false,
                                is_event: false,
                                gold_score: 0.0,
                                red_score: 1.0,
                            }],
                            edges: Vec::new(),
                            chosen_id: Some(0),
                            route: vec![0],
                            reason: "Престиж готов (ур. 50 — удерживайте центр)".into(),
                        },
                        None,
                    );
                }
                return (
                    BwScanSummary {
                        center: None,
                        nodes: Vec::new(),
                        edges: Vec::new(),
                        chosen_id: None,
                        route: Vec::new(),
                        reason: "Центр Кровавой Паутины не найден (откройте Bloodweb в DBD)".into(),
                    },
                    None,
                );
            }
        };

        let (cx, cy, base_r) = center;
        let w = frame.width as i32;
        let h = frame.height as i32;
        let r_min = ((base_r as f32 * 0.68).round() as i32).max(10);
        // Shrunk Purchased (red) nodes on DBD 10.3.0 Outlined webs shrink to ~0.60 * base_r
        // (e.g. r = 24px at base_r = 40). Keep r_min = 0.68 * base_r for normal Available/Locked
        // nodes so full-size icons never shrink-crop, and allow `shrunk_red_r` ONLY for vivid red rings!
        let shrunk_red_r = (layout == WebLayout::Outlined)
            .then(|| ((base_r as f32 * 0.60).round() as i32).max(12))
            .filter(|&sr| sr < r_min);
        let shrunk_red_min = ((base_r as f32 * 0.56).round() as i32).max(10);
        let r_max = ((base_r as f32 * 1.10).round() as i32).max(r_min + 4);
        // Real Ring-1 nodes sit at ~3.05*base_r (Classic) and >=2.17*base_r (10.3.0 Outlined);
        // rejecting peaks inside 2.30*base_r (Classic) / 1.88*base_r (Outlined) kills phantom nodes
        // hallucinated on the center's gold branch spokes without risking any real Ring-1 node!
        let min_dist = (base_r as f32 * if layout == WebLayout::Classic { 2.30 } else { 1.88 }).round() as i32;
        // Keep Hough ROI at 10.5 * base_r so far-edge HUD/character gradients don't crowd out the top 160 peaks;
        // outer 10.3.0 Ring-3 slots up to 11.05 * base_r across all 12 angles are added explicitly as canonical seeds below!
        let max_dist = (base_r as f32 * 10.5).round() as i32;

        // 1. Pure-Rust Gradient Circle Hough Transform over Bloodweb ROI (finds gold, red, AND dark locked rims!)
        let roi_x0 = (cx - max_dist - r_max).clamp(2, (w - 3).max(2));
        let roi_y0 = (cy - max_dist - r_max).clamp(2, (h - 3).max(2));
        let roi_x1 = (cx + max_dist + r_max).clamp(roi_x0 + 1, (w - 2).max(roi_x0 + 1));
        let roi_y1 = (cy + max_dist + r_max).clamp(roi_y0 + 1, (h - 2).max(roi_y0 + 1));

        let acc_w = ((roi_x1 - roi_x0) / 2 + 2) as usize;
        let acc_h = ((roi_y1 - roi_y0) / 2 + 2) as usize;
        let mut acc = vec![0u32; acc_w * acc_h];

        let mut radii_hough = Vec::new();
        let mut rv = r_min;
        while rv <= r_max {
            radii_hough.push(rv as f32);
            rv += 2;
        }

        let outer_lim2 = ((max_dist + r_max) as i64).pow(2);
        let gw = gray.width as i32;
        let mut y = roi_y0;
        while y < roi_y1 {
            let dy_c = (y - cy) as i64;
            let dy_c2 = dy_c * dy_c;
            if dy_c2 > outer_lim2 {
                y += 2;
                continue;
            }
            let row_m1 = ((y - 1) * gw) as usize;
            let row_0 = (y * gw) as usize;
            let row_p1 = ((y + 1) * gw) as usize;
            let mut x = roi_x0;
            while x < roi_x1 {
                let dx_c = (x - cx) as i64;
                if dx_c * dx_c + dy_c2 > outer_lim2 {
                    x += 2;
                    continue;
                }
                let xu = x as usize;
                let gx = (gray.data[row_m1 + xu + 1] as i32
                    + 2 * gray.data[row_0 + xu + 1] as i32
                    + gray.data[row_p1 + xu + 1] as i32)
                    - (gray.data[row_m1 + xu - 1] as i32
                        + 2 * gray.data[row_0 + xu - 1] as i32
                        + gray.data[row_p1 + xu - 1] as i32);
                let gy = (gray.data[row_p1 + xu - 1] as i32
                    + 2 * gray.data[row_p1 + xu] as i32
                    + gray.data[row_p1 + xu + 1] as i32)
                    - (gray.data[row_m1 + xu - 1] as i32
                        + 2 * gray.data[row_m1 + xu] as i32
                        + gray.data[row_m1 + xu + 1] as i32);
                let mag2_i = gx * gx + gy * gy;
                if mag2_i >= 4624 {
                    let inv = 1.0 / (mag2_i as f32).sqrt();
                    let nx = gx as f32 * inv;
                    let ny = gy as f32 * inv;

                    let (b, g, rr) = frame.pixel_bgr(x as u32, y as u32);
                    // Only boost saturated red/gold ring pixels in Hough so bright white snow/fog
                    // gradients stay weight=1 and never crowd out dark Locked Ring-2/3 nodes!
                    let is_red_ring = is_red_ring_bgr(b, g, rr);
                    let is_ring_color = is_red_ring || is_vivid_gold_ring_bgr(b, g, rr);
                    let wt = if is_ring_color { 3u32 } else { 1u32 };

                    let xf = x as f32;
                    let yf = y as f32;
                    for &rad in &radii_hough {
                        let rx_step = nx * rad;
                        let ry_step = ny * rad;
                        for (vx_f, vy_f) in [(xf - rx_step, yf - ry_step), (xf + rx_step, yf + ry_step)] {
                            let vx = vx_f.round() as i32 - roi_x0;
                            let vy = vy_f.round() as i32 - roi_y0;
                            if vx >= 0 && vy >= 0 {
                                let ax = (vx >> 1) as usize;
                                let ay = (vy >> 1) as usize;
                                if ax < acc_w && ay < acc_h {
                                    acc[ay * acc_w + ax] += wt;
                                }
                            }
                        }
                    }
                    if is_red_ring || (rr >= 70 && rr.saturating_sub(g.max(b)) >= 28) {
                        if let Some(sr) = shrunk_red_r {
                            for rad_i in [sr - 2, sr, sr + 2] {
                                if rad_i < shrunk_red_min || rad_i >= r_min {
                                    continue;
                                }
                                let rad = rad_i as f32;
                                let rx_step = nx * rad;
                                let ry_step = ny * rad;
                                for (vx_f, vy_f) in [(xf - rx_step, yf - ry_step), (xf + rx_step, yf + ry_step)] {
                                    let vx = vx_f.round() as i32 - roi_x0;
                                    let vy = vy_f.round() as i32 - roi_y0;
                                    if vx >= 0 && vy >= 0 {
                                        let ax = (vx >> 1) as usize;
                                        let ay = (vy >> 1) as usize;
                                        if ax < acc_w && ay < acc_h {
                                            acc[ay * acc_w + ax] += wt;
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
                x += 2;
            }
            y += 2;
        }

        // 3x3 box-smooth the accumulator so slightly offset circle votes coalesce into crisp peaks
        let mut smooth_acc = vec![0u32; acc_w * acc_h];
        for ay in 1..acc_h.saturating_sub(1) {
            for ax in 1..acc_w.saturating_sub(1) {
                let mut sum = 0u32;
                for dy in 0..3 {
                    let row = (ay + dy - 1) * acc_w;
                    sum += acc[row + ax - 1] + acc[row + ax] + acc[row + ax + 1];
                }
                smooth_acc[ay * acc_w + ax] = sum;
            }
        }

        // Extract top local maxima in the Bloodweb annulus
        let mut peaks: Vec<(u32, i32, i32)> = Vec::new();
        let min_d2 = (min_dist as i64) * (min_dist as i64);
        let max_d2 = (max_dist as i64) * (max_dist as i64);
        let peak_rad = ((r_min / 3).max(4)) as usize;
        for ay in peak_rad..acc_h.saturating_sub(peak_rad) {
            for ax in peak_rad..acc_w.saturating_sub(peak_rad) {
                let v = smooth_acc[ay * acc_w + ax];
                if v < 30 {
                    continue;
                }
                let px = roi_x0 + (ax as i32) * 2;
                let py = roi_y0 + (ay as i32) * 2;
                if px < r_min || py < r_min || px + r_min >= w || py + r_min >= h {
                    continue;
                }
                let dx = (px - cx) as i64;
                let dy = (py - cy) as i64;
                let d2 = dx * dx + dy * dy;
                if d2 < min_d2 || d2 > max_d2 {
                    continue;
                }
                // 5x5 local maximum check in accumulator space (10x10 px)
                let mut is_max = true;
                'chk: for dy in (ay.saturating_sub(2))..=(ay + 2).min(acc_h - 1) {
                    for dx in (ax.saturating_sub(2))..=(ax + 2).min(acc_w - 1) {
                        if smooth_acc[dy * acc_w + dx] > v {
                            is_max = false;
                            break 'chk;
                        }
                    }
                }
                if is_max {
                    peaks.push((v, px, py));
                }
            }
        }
        peaks.sort_by(|a, b| b.0.cmp(&a.0));
        peaks.truncate(160);

        // Tightly deduplicate only nearly-identical Hough peaks (<= 4px); canonical seeds are added separately
        // and NEVER dropped by noisy off-center Hough votes!
        let mut candidates: Vec<(bool, i32, i32)> = Vec::with_capacity(peaks.len() + 48);
        for (_, px, py) in peaks {
            let dup = candidates.iter().any(|&(_, ex, ey)| {
                let dx = px - ex;
                let dy = py - ey;
                dx * dx + dy * dy <= 16
            });
            if !dup {
                candidates.push((false, px, py));
            }
        }

        // Append DBD's exact 30 canonical Bloodweb polar lattice slots (Ring 1: 6, Ring 2: 12, Ring 3: 12)
        // so dim dark-sky Ring-3 nodes and far outer Level 48-50 items are ALWAYS evaluated even when
        // 3D characters, UI text, or campfire flames dominate raw Hough votes!
        // Empty slots fail framing + edge-connectivity validation with zero false positives.
        let canonical_rings: [(f32, usize, f32); 3] = [
            (3.05, 6, -90.0),   // Ring 1: 6 slots every 60 deg
            (6.08, 12, -105.0), // Ring 2: 12 slots every 30 deg
            (8.95, 12, -90.0),  // Ring 3: 12 slots every 30 deg
        ];
        for (rad_mult, count, start_deg) in canonical_rings {
            let step_deg = 360.0 / count as f32;
            for k in 0..count {
                let ang = (start_deg + k as f32 * step_deg).to_radians();
                let sx = (cx as f32 + ang.cos() * base_r as f32 * rad_mult).round() as i32;
                let sy = (cy as f32 + ang.sin() * base_r as f32 * rad_mult).round() as i32;
                if sx >= r_min && sy >= r_min && sx + r_min < w && sy + r_min < h {
                    let dup = candidates.iter().any(|&(_, ex, ey)| (sx - ex).abs() <= 2 && (sy - ey).abs() <= 2);
                    if !dup {
                        candidates.push((true, sx, sy));
                    }
                }
            }
        }
        if layout == WebLayout::Outlined {
            // The outlined 10.3.0 web has a tighter inner ring AND outer Ring-3 slots up to ~11.05 * base_r
            // across all 12 polar angles. Every seed still requires image framing + graph connectivity evidence.
            for (dx, dy) in [
                (0.0, -2.2), (2.4, -0.9), (2.3, 1.3), (0.0, 2.8), (-2.3, 1.3), (-2.4, -0.8),
            ] {
                let x = cx + (dx * base_r as f32).round() as i32;
                let y = cy + (dy * base_r as f32).round() as i32;
                if x >= r_min && y >= r_min && x + r_min < w && y + r_min < h {
                    let dup = candidates.iter().any(|&(_, ex, ey)| (x - ex).abs() <= 2 && (y - ey).abs() <= 2);
                    if !dup {
                        candidates.push((true, x, y));
                    }
                }
            }
            for k in 0..12 {
                let ang = (-90.0 + k as f32 * 30.0).to_radians();
                let x = (cx as f32 + ang.cos() * base_r as f32 * 10.95).round() as i32;
                let y = (cy as f32 + ang.sin() * base_r as f32 * 10.95).round() as i32;
                if x >= r_min && y >= r_min && x + r_min < w && y + r_min < h {
                    let dup = candidates.iter().any(|&(_, ex, ey)| (x - ex).abs() <= 2 && (y - ey).abs() <= 2);
                    if !dup {
                        candidates.push((true, x, y));
                    }
                }
            }
        }

        // 2. Refine (x, y, r) & validate each candidate with AutoBloodWeb's ring_fractions + framing()
        #[derive(Clone)]
        struct ValidatedCand {
            quality: f32,
            x: i32,
            y: i32,
            r: i32,
            red: f32,
            gold: f32,
            strong_frame: bool,
        }

        let mut accepted: Vec<ValidatedCand> = Vec::new();
        let typical_r = (base_r as f32 * 0.90).round() as i32;
        let test_radii: Vec<i32> = ((base_r as f32 * 0.70).round() as i32
            ..=(base_r as f32 * 1.04).round() as i32)
            .step_by(4)
            .collect();

        for (is_seed, px, py) in candidates {
            // Coarse radius selection at (px, py) using ultra-fast 16-angle ring probe + 32-angle framing.
            let mut best_r = typical_r;
            let mut best_sc = -1.0f32;
            let mut best_red = 0.0f32;
            let mut best_gold = 0.0f32;
            let mut best_fr = FramingMetrics {
                valley: 0.0,
                regular: 0.0,
                dark_ring: 0.0,
                opposite_dark: 0.0,
            };
            for &tr in &test_radii {
                let (tr_red, tr_gold) = Self::ring_fractions_fast(frame, px, py, tr);
                let fr = framing_metrics_fast(&gray, px, py, tr);
                let sc = tr_red.max(tr_gold) * 1.8
                    + fr.valley * 0.9
                    + fr.dark_ring * 0.7
                    + fr.regular * 0.4;
                if sc > best_sc {
                    best_sc = sc;
                    best_r = tr;
                    best_red = tr_red;
                    best_gold = tr_gold;
                    best_fr = fr;
                }
            }
            // Outlined webs shrink Purchased (red) nodes to ~0.60 * base_r (e.g. 24px at 1080p);
            // probe `shrunk_red_r` ONLY when a vivid red ring is present so normal Locked/Available icons
            // never shrink-crop their inner artwork!
            if let Some(sr) = shrunk_red_r {
                if best_gold < 0.35 {
                    let (tr_red, tr_gold) = Self::ring_fractions_fast(frame, px, py, sr);
                    if tr_red >= 0.30 && tr_red > best_red + 0.08 {
                        let fr = framing_metrics_fast(&gray, px, py, sr);
                        let sc = tr_red.max(tr_gold) * 1.8
                            + fr.valley * 0.9
                            + fr.dark_ring * 0.7
                            + fr.regular * 0.4;
                        if sc > best_sc {
                            best_sc = sc;
                            best_r = sr;
                            best_red = tr_red;
                            best_gold = tr_gold;
                            best_fr = fr;
                        }
                    }
                }
            }
            // Early-reject clearly flat/empty non-seed Hough background peaks before 10x fine refinement;
            // canonical polar seeds ALWAYS run ±3px fine refinement so slightly offset Ring-3 slots are never missed!
            if !is_seed
                && (best_sc < 0.22
                    || (best_red.max(best_gold) < 0.18 && best_fr.valley < 0.14 && best_fr.dark_ring < 0.12))
            {
                continue;
            }

            // Fine center refinement (±3px, 3x3 grid) at best_r (fast 16-angle ring + 16-angle framing)
            let mut rx = px;
            let mut ry = py;
            let mut best_ref_sc = best_sc;
            let mut br = best_red;
            let mut bg = best_gold;
            let mut fr = best_fr;
            for dy in [-3, 0, 3] {
                for dx in [-3, 0, 3] {
                    if dx == 0 && dy == 0 {
                        continue;
                    }
                    let tx = px + dx;
                    let ty = py + dy;
                    if tx < best_r + 4 || ty < best_r + 4 || tx + best_r + 4 >= w || ty + best_r + 4 >= h {
                        continue;
                    }
                    let (tr_red, tr_gold) = Self::ring_fractions_fast(frame, tx, ty, best_r);
                    let tfr = framing_metrics_fast(&gray, tx, ty, best_r);
                    let sc = tr_red.max(tr_gold) * 1.8
                        + tfr.valley * 0.9
                        + tfr.dark_ring * 0.7
                        + tfr.regular * 0.4;
                    if sc > best_ref_sc {
                        best_ref_sc = sc;
                        rx = tx;
                        ry = ty;
                        br = tr_red;
                        bg = tr_gold;
                        fr = tfr;
                    }
                }
            }

            // Final radius tweak ±2px (fast 16-angle ring + 16-angle framing)
            let cand_r_min = if best_r < r_min { shrunk_red_min } else { r_min };
            let mut rr = best_r;
            for dr in [-2, 2] {
                let nr = (best_r + dr).clamp(cand_r_min, r_max);
                let (tr_red, tr_gold) = Self::ring_fractions_fast(frame, rx, ry, nr);
                let tfr = framing_metrics_fast(&gray, rx, ry, nr);
                if tr_red.max(tr_gold) > br.max(bg) + 0.04
                    || (br.max(bg) < 0.42 && (tfr.valley + tfr.dark_ring) > (fr.valley + fr.dark_ring) + 0.05)
                {
                    rr = nr;
                    br = tr_red;
                    bg = tr_gold;
                    fr = tfr;
                }
            }
            // Reject clearly flat refined peaks cheaply before micro-nudge & exact 64-angle validation
            if !is_seed && br.max(bg) < 0.30 && fr.regular < 0.28 && fr.valley < 0.16 && fr.dark_ring < 0.16 {
                continue;
            }
            // 1px/2px coordinate-descent polish ONLY on small 70-85% UI scale surviving peaks (`base_r <= 34`,
            // ~25-35 peaks, <0.6ms total) so tiny 20-25px nodes never sit 3-4px off-center and lose edges in BFS!
            if base_r <= 34 {
                let mut polish_sc = br.max(bg) * 1.8 + fr.valley * 0.9 + fr.dark_ring * 0.7 + fr.regular * 0.4;
                for step in [2i32, 1] {
                    let (cx0, cy0) = (rx, ry);
                    for (dx, dy) in [(-step, 0), (step, 0), (0, -step), (0, step)] {
                        let tx = cx0 + dx;
                        let ty = cy0 + dy;
                        if tx < rr + 4 || ty < rr + 4 || tx + rr + 4 >= w || ty + rr + 4 >= h {
                            continue;
                        }
                        let (tr_red, tr_gold) = Self::ring_fractions_fast(frame, tx, ty, rr);
                        let tfr = framing_metrics_fast(&gray, tx, ty, rr);
                        let sc = tr_red.max(tr_gold) * 1.8
                            + tfr.valley * 0.9
                            + tfr.dark_ring * 0.7
                            + tfr.regular * 0.4;
                        if sc > polish_sc + 0.02 {
                            polish_sc = sc;
                            rx = tx;
                            ry = ty;
                            fr = tfr;
                        }
                    }
                }
            }
            let (br, bg) = Self::ring_fractions(frame, rx, ry, rr);
            // Shrunk radius (< r_min) is strictly reserved for Purchased (vivid red) nodes.
            if rr < r_min && br < 0.55 {
                continue;
            }
            let has_ring = br > 0.42 || bg > 0.42;
            if !is_seed && !has_ring && fr.regular < 0.28 && fr.valley < 0.16 && fr.dark_ring < 0.16 {
                continue;
            }
            let fr = framing_metrics(&gray, rx, ry, rr);

            let contrast = inner_contrast(&gray, rx, ry, rr);
            let dark_rim = dark_rim_fraction(&gray, rx, ry, rr);
            let strong_frame = (fr.valley >= 0.40 && fr.regular >= 0.62)
                || (fr.valley >= 0.30 && fr.regular >= 0.68 && fr.dark_ring >= 0.22)
                || (fr.valley >= 0.24 && fr.regular >= 0.78)
                || (fr.dark_ring >= 0.40 && fr.regular >= 0.80)
                || (fr.dark_ring >= 0.58 && fr.regular >= 0.60);
            let moderate_frame = fr.regular >= 0.45
                && ((fr.dark_ring >= 0.30 && fr.opposite_dark >= 0.10)
                    || (fr.valley >= 0.28 && fr.dark_ring >= 0.15));
            // Strong geometric Bloodweb circles (valley >= 0.40) can hold low-contrast thin-line dark-blue
            // Ring-3 addons (e.g. contrast ~24), while moderate frames still require clear icon contrast >= 42!
            let has_content =
                (strong_frame && contrast >= 18.0) || contrast >= 42.0 || bg > 0.50 || br > 0.50;
            if !(has_ring || (has_content && (strong_frame || moderate_frame))) {
                continue;
            }

            // Skip Entity-consumed (absorbed) nodes that have a thick pitch-black smoky rim and neither red nor gold
            if !has_ring && dark_rim > 0.38 {
                continue;
            }

            let quality = br * 140.0
                + bg * 140.0
                + fr.valley * 85.0
                + fr.dark_ring * 70.0
                + fr.regular * 40.0
                + (contrast * 0.25).min(30.0);
            accepted.push(ValidatedCand {
                quality,
                x: rx,
                y: ry,
                r: rr,
                red: br,
                gold: bg,
                strong_frame,
            });
        }

        // Non-maximum suppression (keep non-overlapping circles with distance >= (r1 + r2) * 0.92)
        accepted.sort_by(|a, b| b.quality.partial_cmp(&a.quality).unwrap_or(CmpOrdering::Equal));
        let mut unique: Vec<ValidatedCand> = Vec::new();
        for c in accepted {
            let overlaps = unique.iter().any(|u| {
                let d = (((c.x - u.x) as f32).powi(2) + ((c.y - u.y) as f32).powi(2)).sqrt();
                d < (c.r + u.r) as f32 * 0.92
            });
            if !overlaps {
                unique.push(c);
            }
        }

        // 3. Build provisional nodes + detect real Bloodweb branch edges + BFS-prune disconnected noise!
        let mut prov_nodes: Vec<BwNode> = Vec::with_capacity(unique.len() + 1);
        prov_nodes.push(BwNode {
            id: 0,
            x: cx,
            y: cy,
            radius: base_r,
            ring: 0,
            state: BwNodeState::Center,
            icon_id: None,
            icon_name: "Center".into(),
            icon_score: 1.0,
            rarity: "center".into(),
            is_perk: false,
            is_event: false,
            gold_score: 0.0,
            red_score: 1.0,
        });

        for c in &unique {
            let state = node_ring_state(c.red, c.gold);
            let dist = (((c.x - cx) as f32).powi(2) + ((c.y - cy) as f32).powi(2)).sqrt();
            let ring = if dist < base_r as f32 * 3.8 {
                1
            } else if dist < base_r as f32 * 6.4 {
                2
            } else {
                3
            };
            prov_nodes.push(BwNode {
                id: prov_nodes.len(),
                x: c.x,
                y: c.y,
                radius: c.r,
                ring,
                state,
                icon_id: None,
                icon_name: String::new(),
                icon_score: 0.0,
                rarity: "unknown".into(),
                is_perk: false,
                is_event: false,
                gold_score: c.gold,
                red_score: c.red,
            });
        }

        let prov_edges = detect_bloodweb_edges(frame, &gray, &prov_nodes, layout);

        // BFS from Center (node 0) to identify true Bloodweb graph component
        let mut adj = vec![Vec::<usize>::new(); prov_nodes.len()];
        for &(a, b) in &prov_edges {
            adj[a].push(b);
            adj[b].push(a);
        }
        let mut connected = vec![false; prov_nodes.len()];
        connected[0] = true;
        let mut stack = vec![0usize];
        while let Some(u) = stack.pop() {
            for &v in &adj[u] {
                if !connected[v] {
                    connected[v] = true;
                    stack.push(v);
                }
            }
        }

        // Keep Center + graph-connected nodes + ultra-high-confidence gold/red nodes near web
        let mut keep = vec![false; prov_nodes.len()];
        keep[0] = true;
        for i in 1..prov_nodes.len() {
            let c = &unique[i - 1];
            let strong_ring = c.gold > 0.55 || c.red > 0.55;
            if connected[i]
                || (layout == WebLayout::Classic && strong_ring && c.strong_frame)
                || (layout == WebLayout::Outlined && c.gold >= 0.65 && c.strong_frame)
            {
                keep[i] = true;
            }
        }

        // Remap surviving nodes and edges cleanly
        let mut remap = vec![usize::MAX; prov_nodes.len()];
        let mut nodes: Vec<BwNode> = Vec::new();
        for (old_i, mut node) in prov_nodes.into_iter().enumerate() {
            if !keep[old_i] {
                continue;
            }
            let new_i = nodes.len();
            remap[old_i] = new_i;
            node.id = new_i;
            nodes.push(node);
        }

        let pruned_any = nodes.len() != keep.len();
        let edges = if layout == WebLayout::Outlined || !pruned_any {
            prov_edges.into_iter().filter_map(|(a, b)| {
                (keep[a] && keep[b]).then_some((remap[a], remap[b]))
            }).collect()
        } else {
            detect_bloodweb_edges(frame, &gray, &nodes, layout)
        };

        // 4. Match icons against the clean catalog on all non-purchased nodes (skipped during rapid geometry settle!)
        if match_icons {
            let feats = catalog.prepare_features(role, character);
            for node in nodes.iter_mut().skip(1) {
                if node.state == BwNodeState::Purchased {
                    continue;
                }
                match_single_node_icon(frame, node, base_r, layout, &feats);
            }
        }

        let reason = if nodes.len() == 1 {
            "Центр найден, жду подтверждённые узлы".into()
        } else {
            String::new()
        };
        (
            BwScanSummary {
                center: Some(center),
                nodes,
                edges,
                chosen_id: None,
                route: Vec::new(),
                reason,
            },
            Some(layout),
        )
    }
}

pub(super) fn trig_table_64() -> &'static [(f32, f32); 64] {
    static TABLE: OnceLock<[(f32, f32); 64]> = OnceLock::new();
    TABLE.get_or_init(|| {
        std::array::from_fn(|i| {
            let a = (i as f32 / 64.0) * std::f32::consts::TAU;
            (a.cos(), a.sin())
        })
    })
}

pub(super) fn trig_table_48() -> &'static [(f32, f32); 48] {
    static TABLE: OnceLock<[(f32, f32); 48]> = OnceLock::new();
    TABLE.get_or_init(|| {
        std::array::from_fn(|i| {
            let a = (i as f32 / 48.0) * std::f32::consts::TAU;
            (a.cos(), a.sin())
        })
    })
}

pub(super) fn is_strict_ok_token(raw: &str) -> bool {
    let folded = crate::map_overlay::fold(raw);
    let toks: Vec<&str> = folded.split_whitespace().collect();
    match toks.as_slice() {
        ["ok"] | ["ок"] | ["oк"] | ["оk"] | ["0k"] | ["0к"] => true,
        // DBD draws a vertical red accent bar right next to the OK label that OCR often reads as `I` / `l` / `1`
        // (either separated by a space or merged into a single token like `oki`/`okl`/`ok1`/`ок1`).
        ["oki" | "okl" | "ok1" | "окі" | "ок1" | "окl" | "iok" | "lok" | "1ok"] => true,
        ["ok" | "ок" | "oк" | "оk" | "0k" | "0к", "i" | "l" | "1"]
        | ["i" | "l" | "1", "ok" | "ок" | "oк" | "оk" | "0k" | "0к"] => true,
        _ => false,
    }
}

pub(super) fn is_reward_ok_token(raw: &str) -> bool {
    if is_strict_ok_token(raw) {
        return true;
    }
    let folded = crate::map_overlay::fold(raw);
    matches!(
        folded.as_str(),
        "продолжить" | "continue" | "принять" | "закрыть" | "далее" | "подтвердить" | "accept" | "close" | "next"
    )
}

pub(super) fn is_reward_modal_title(raw: &str) -> bool {
    let f = crate::map_overlay::fold(raw);
    const STEMS: &[&str] = &[
        "unlocked",
        "unlock",
        "prestige",
        "reward",
        "perk",
        "charm",
        "blood soaked",
        "bloody",
        "outfit",
        "shared",
        "teachable",
        "level",
        "разблокиров",
        "получен",
        "открыт",
        "навык",
        "амулет",
        "общие",
        "окровавлен",
        "одежд",
        "костюм",
        "наград",
        "престиж",
        "уровень",
        "обучаем",
        "предмет",
        "подношен",
        "freigeschaltet",
        "debloque",
        "desbloqueado",
        "sbloccato",
        "odblokowano",
    ];
    STEMS.iter().any(|stem| f.contains(stem))
}

/// Matches a single Bloodweb node against the catalog using two crop radii (tight 0.74 inner crop
/// immune to campfire/edge bleed + wider 0.84 crop for near-tied siblings like Commodious vs Mechanic's Toolbox).
pub(super) fn match_single_node_icon(
    frame: &Frame,
    node: &mut BwNode,
    base_r: i32,
    layout: WebLayout,
    feats: &[GlyphFeature],
) {
    let norm_content_r = (base_r as f32 * 0.88).round().max(16.0) as i32;
    let mut best_sc = 0.0f32;
    let mut second_sc = 0.0f32;
    let mut best_idx = None;
    let mut best_rar = "unknown".to_string();
    let mut best_ev = false;
    let badge = outlined_node_badge(frame, node.x, node.y, base_r);

    let pad_r = (base_r / 12).max(3);
    for (pass_i, &(crop_r, inner_frac)) in [
        (norm_content_r, 0.74f32),
        (node.radius.min(norm_content_r + pad_r), 0.84f32),
    ]
    .iter()
    .enumerate()
    {
        if let Some((gvec, gnorm, gshade, ghas_shade, rar, ev)) =
            extract_node_glyph(frame, node.x, node.y, crop_r, inner_frac)
        {
            let gbn = compute_block_norms_8x8(&gvec);
            if best_rar == "unknown" && rar != "unknown" {
                best_rar = rar.clone();
            }
            // Only accept event-gold from the tight 0.74 inner crop so orange campfire glow
            // around the outer border never triggers false-positive `is_event`!
            if pass_i == 0 {
                best_ev = ev;
            }
            let mut pass_best = 0.0f32;
            let mut pass_second = 0.0f32;
            // Rarity-first order: evaluate matching-rarity candidates first so `best_sc` jumps to
            // 0.90+ within the first ~15 items, tightening `min_needed` for the 64-FMA prefilter!
            for phase in 0..2u8 {
                for (fi, f) in feats.iter().enumerate() {
                    let is_same_rar = rar != "unknown" && (f.rarity == rar || rarities_compatible(&rar, &f.rarity));
                    if (phase == 0) != is_same_rar {
                        continue;
                    }
                    // Allow slight headroom for the 16x16 ZNCC shading adjustment (+0.035 max) + rarity bonus
                    let min_needed = (best_sc - 0.065).max(0.66);
                    let dice = best_dice_score(&gvec, &gbn, gnorm, &f.vec, &f.dilated_block_norms, f.norm_sq, min_needed);
                    if dice == 0.0 {
                        continue;
                    }
                    // Shift-tolerant 16x16 ZNCC tie-breaker: separates near-tied siblings & boosts
                    // true internal shading matches without penalizing thin 1px-shifted strokes!
                    let mut sc = if ghas_shade && f.has_shade {
                        let zncc = best_shade_zncc(&gshade, &f.shade16);
                        dice + ((zncc - 0.55) * 0.06).clamp(-0.020, 0.035)
                    } else {
                        dice
                    };
                    if badge == NodeBadge::AddOn && f.category == "offerings" {
                        sc -= 0.085;
                    }
                    if rar != "unknown" && f.rarity != "unknown" {
                        if f.rarity == rar {
                            sc += if layout == WebLayout::Outlined { 0.025 } else { 0.020 };
                        } else if rarities_compatible(&rar, &f.rarity) {
                            sc += 0.012;
                        } else if !(rar == "event" && f.rarity == "brown") {
                            sc -= if layout == WebLayout::Outlined { 0.055 } else { 0.035 };
                        }
                    }
                    if sc > pass_best {
                        pass_second = pass_best;
                        pass_best = sc;
                    } else if sc > pass_second {
                        pass_second = sc;
                    }
                    if sc > best_sc {
                        if best_idx != Some(fi) {
                            second_sc = second_sc.max(best_sc);
                        }
                        best_sc = sc;
                        best_idx = Some(fi);
                        if rar != "unknown" {
                            best_rar = rar.clone();
                        }
                    } else if best_idx != Some(fi) && sc > second_sc {
                        second_sc = sc;
                    }
                }
            }
            // High-confidence first-pass icon match with clear margin over #2, OR a clear PerkTier
            // node that cannot reach the 0.85 perk-override cutoff: skip redundant second crop pass!
            if pass_i == 0
                && ((best_sc >= 0.88 && (pass_best - pass_second) >= 0.04)
                    || (badge == NodeBadge::PerkTier && best_sc < 0.72))
            {
                break;
            }
        }
    }

    node.rarity = best_rar;
    node.is_event = best_ev;
    // Never let a false PerkTier badge hide an unambiguous >=0.85 catalog item/offering match,
    // while keeping genuine Perks (which do not match catalog items/add-ons strongly) marked `is_perk = true`.
    let matched_catalog = best_idx.filter(|_| {
        if badge == NodeBadge::PerkTier {
            best_sc >= 0.85
        } else {
            best_sc >= 0.72
        }
    });
    if let Some(fi) = matched_catalog {
        node.icon_id = Some(feats[fi].id.clone());
        node.icon_name = feats[fi].name.clone();
        node.icon_score = best_sc;
        // On a confident catalog match, adopt the authoritative catalog rarity (overrides noisy HSV/fire tint)
        if feats[fi].rarity != "unknown" {
            node.rarity = feats[fi].rarity.clone();
        }
    } else {
        node.icon_id = None;
        node.icon_name.clear();
        node.icon_score = 0.0;
    }
    node.is_perk = if layout == WebLayout::Outlined {
        badge == NodeBadge::PerkTier && node.icon_id.is_none()
    } else {
        (badge == NodeBadge::PerkTier
            || (node.ring >= 2 && matches!(node.rarity.as_str(), "purple" | "blue" | "green")))
            && node.icon_id.is_none()
    };
}

