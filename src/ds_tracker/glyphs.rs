use super::*;

#[derive(Clone, Copy)]
enum PatchView<'a> {
    Frame(&'a Frame),
    Flat(&'a [u8]),
}

impl<'a> PatchView<'a> {
    #[inline]
    fn row(&self, y: usize) -> &'a [u8] {
        match *self {
            Self::Frame(f) => f.row_bytes(y as u32),
            Self::Flat(buf) => &buf[y * PATCH_SIDE * 4..(y + 1) * PATCH_SIDE * 4],
        }
    }

    #[inline]
    fn pixel_bgr(&self, x: u32, y: u32) -> (u8, u8, u8) {
        let row = self.row(y as usize);
        let off = (x as usize) * 4;
        (row[off], row[off + 1], row[off + 2])
    }
}

fn with_normalized_patch<R>(patch_raw: &Frame, f: impl FnOnce(PatchView<'_>) -> R) -> Option<R> {
    if !patch_raw.is_valid() {
        return None;
    }
    if patch_raw.width == PATCH_SIZE && patch_raw.height == PATCH_SIZE {
        return Some(f(PatchView::Frame(patch_raw)));
    }
    thread_local! {
        static PATCH_BUF: std::cell::RefCell<Vec<u8>> = const { std::cell::RefCell::new(Vec::new()) };
    }
    PATCH_BUF.with(|cell| {
        let mut buf = cell.borrow_mut();
        if !crate::vision::resize_bgra_into(patch_raw, PATCH_SIZE, PATCH_SIZE, &mut buf)
            || buf.len() != PATCH_SIDE * PATCH_SIDE * 4
        {
            return None;
        }
        Some(f(PatchView::Flat(&buf)))
    })
}

pub struct HudGlyphDetector {
    pub(super) templates: [(SurvivorHudStatus, Option<GlyphTemplate>); 4],
    pub(super) inside_circle: Vec<bool>,
}

pub(super) struct GlyphTemplate {
    pub(super) ncc: NccTemplate,
    pub(super) binary: Option<BinaryGlyph>,
}

impl GlyphTemplate {
    pub(super) fn load(path: &Path) -> Option<Self> {
        let bytes = std::fs::read(path).ok()?;
        let image = image::load_from_memory(&bytes).ok()?.to_luma8();
        Self::from_gray(&GrayImage {
            width: image.width(),
            height: image.height(),
            data: image.into_raw(),
        })
    }

    pub(super) fn from_gray(image: &GrayImage) -> Option<Self> {
        let ncc = NccTemplate::from_gray(image)?;
        let binary = BinaryGlyph::from_gray(image);
        Some(Self { ncc, binary })
    }
}

pub(super) struct BinaryGlyph {
    pub(super) width: usize,
    pub(super) rows: Vec<u64>,
    pub(super) foreground: u32,
}

impl BinaryGlyph {
    pub(super) fn from_gray(image: &GrayImage) -> Option<Self> {
        let width = image.width as usize;
        if width == 0 || width > PATCH_SIDE.min(u64::BITS as usize)
            || image.height == 0 || image.height as usize > PATCH_SIDE
        {
            return None;
        }
        let low = *image.data.iter().min()?;
        let high = *image.data.iter().max()?;
        if low == high || image.data.iter().any(|&v| v != low && v != high) {
            return None;
        }
        let rows: Vec<u64> = image.data.chunks_exact(width).map(|row| {
            row.iter().enumerate().fold(0, |bits, (x, &v)| bits | (u64::from(v == high) << x))
        }).collect();
        let foreground = rows.iter().map(|row| row.count_ones()).sum();
        Some(Self { width, rows, foreground })
    }

    pub(super) fn best_score(&self, patch: &[u128; PATCH_SIDE], floor: f32) -> f32 {
        #[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
        if std::arch::is_x86_feature_detected!("popcnt") {
            return unsafe { self.best_score_popcnt(patch, floor) };
        }
        self.best_score_impl(patch, floor)
    }

    #[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
    #[target_feature(enable = "popcnt")]
    unsafe fn best_score_popcnt(&self, patch: &[u128; PATCH_SIDE], floor: f32) -> f32 {
        self.best_score_impl(patch, floor)
    }

    #[inline(always)]
    fn best_score_impl(&self, patch: &[u128; PATCH_SIDE], floor: f32) -> f32 {
        let th = self.rows.len();
        let area = (self.width * th) as u32;
        let t_fg = self.foreground;
        let template_variance = (t_fg * (area - t_fg)) as f32;
        let window_mask = u64::MAX >> (u64::BITS as usize - self.width);

        // Tight vertical & horizontal active support of `patch` (typically circle [6..82]).
        let mut patch_or = 0u128;
        let mut min_nz_y = PATCH_SIDE;
        let mut max_nz_y = 0usize;
        for (y, &row) in patch.iter().enumerate() {
            if row != 0 {
                patch_or |= row;
                if y < min_nz_y {
                    min_nz_y = y;
                }
                max_nz_y = y;
            }
        }
        if patch_or == 0 {
            return -1.0;
        }
        let y_start = min_nz_y.saturating_sub(th - 1);
        let y_end = max_nz_y.min(PATCH_SIDE - th);
        let shift_hi = (y_end + th).min(PATCH_SIDE);

        let mut best = floor.max(-1.0f32);
        let mut found = false;
        let mut guard = (best - 1e-4).max(0.0);
        let mut best_sq_tv = guard * guard * template_variance;
        let g_rows = self.rows.as_slice();

        let mut col_bits = [0u64; PATCH_SIDE];
        let mut col_pop = [0u32; PATCH_SIDE];

        for x in 0..=PATCH_SIDE - self.width {
            if (((patch_or >> x) as u64) & window_mask) == 0 {
                continue;
            }
            // Pre-shift active patch rows ONCE per column `x` (u64, zero u128 shifts in inner loop!).
            for y in y_start..shift_hi {
                let w = ((patch[y] >> x) as u64) & window_mask;
                col_bits[y] = w;
                col_pop[y] = w.count_ones();
            }

            let mut fg: u32 = 0;
            for &p in &col_pop[y_start..y_start + th] {
                fg += p;
            }

            for y in y_start..=y_end {
                if y > y_start {
                    fg = fg + col_pop[y + th - 1] - col_pop[y - 1];
                }
                if fg == 0 || fg == area {
                    continue;
                }
                let var_fg = (fg * (area - fg)) as f32;
                // Exact mathematical upper bound (`overlap <= min(fg, t_fg)`): prunes impossible
                // windows in O(1) without touching the inner overlap loop or `sqrt()`.
                if guard > 0.0 {
                    let max_ov = fg.min(t_fg);
                    let max_cov = (max_ov * area) as i32 - (fg * t_fg) as i32;
                    if max_cov <= 0 {
                        continue;
                    }
                    let mc = max_cov as f32;
                    if mc * mc <= best_sq_tv * var_fg {
                        continue;
                    }
                }
                let slice = &col_bits[y..y + th];
                let mut overlap = 0u32;
                let mut i = 0usize;
                while i + 4 <= th {
                    overlap += (slice[i] & g_rows[i]).count_ones()
                        + (slice[i + 1] & g_rows[i + 1]).count_ones()
                        + (slice[i + 2] & g_rows[i + 2]).count_ones()
                        + (slice[i + 3] & g_rows[i + 3]).count_ones();
                    i += 4;
                }
                while i < th {
                    overlap += (slice[i] & g_rows[i]).count_ones();
                    i += 1;
                }
                let covariance = (overlap * area) as i32 - (fg * t_fg) as i32;
                if guard > 0.0 {
                    if covariance <= 0 {
                        continue;
                    }
                    let cf = covariance as f32;
                    if cf * cf <= best_sq_tv * var_fg {
                        continue;
                    }
                }
                let score = covariance as f32 / (var_fg * template_variance).sqrt();
                if score > best {
                    best = score;
                    found = true;
                    guard = (best - 1e-4).max(0.0);
                    best_sq_tv = guard * guard * template_variance;
                }
            }
        }
        if found { best } else { -1.0 }
    }
}

impl HudGlyphDetector {
    pub fn load(assets_dir: &Path) -> Self {
        let dir = assets_dir.join("ui").join("killer_hud");
        let mut inside_circle = vec![false; (PATCH_SIZE * PATCH_SIZE) as usize];
        let r2 = GLYPH_RADIUS * GLYPH_RADIUS;
        for y in 0..PATCH_SIZE as i32 {
            for x in 0..PATCH_SIZE as i32 {
                let dx = x - PATCH_HALF;
                let dy = y - PATCH_HALF;
                inside_circle[(y as u32 * PATCH_SIZE + x as u32) as usize] = dx * dx + dy * dy <= r2;
            }
        }
        Self {
            templates: [
                (SurvivorHudStatus::Hooked, GlyphTemplate::load(&dir.join("hooked.png"))),
                (SurvivorHudStatus::Dead, GlyphTemplate::load(&dir.join("dead.png"))),
                (SurvivorHudStatus::Dying, GlyphTemplate::load(&dir.join("dying.png"))),
                (SurvivorHudStatus::Carried, GlyphTemplate::load(&dir.join("carried.png"))),
            ],
            inside_circle,
        }
    }

    #[cfg(test)]
    pub fn templates_count(&self) -> usize {
        self.templates.iter().filter(|(_, template)| template.is_some()).count()
    }

    #[cfg(test)]
    pub fn scan_frame(
        &self,
        frame: &Frame,
        hud_scale_pct: i32,
    ) -> ([SurvivorHudStatus; 4], [f32; 4], bool) {
        let (statuses, scores, hud_vis, _) = self.scan_frame_with_strength(frame, hud_scale_pct);
        (statuses, scores, hud_vis)
    }

    #[cfg(test)]
    pub fn scan_frame_with_strength(
        &self,
        frame: &Frame,
        hud_scale_pct: i32,
    ) -> ([SurvivorHudStatus; 4], [f32; 4], bool, bool) {
        self.scan_frame_with_strength_masked(frame, hud_scale_pct, &[])
    }

    /// Scans HUD status glyphs & survivor nickname strips while ignoring pixels inside our own
    /// visible capture-included overlays (`excluded_rects` in frame-local pixel coordinates) so
    /// right-of-avatar Teammate Perks / DS overlays can NEVER spoof a live HUD in lobby or post-match!
    /// Detects which of the 4 survivor HUD slots currently wears the white Obsession claws/brackets.
    /// Compares symmetric left+right white claw arcs (`r = 37..47 px`) against top/bottom background
    /// across all 4 slots and returns `Some(slot)` only when one slot clearly dominates.
    #[allow(dead_code)]
    pub fn detect_obsession_slot(&self, frame: &Frame, hud_scale_pct: i32) -> Option<usize> {
        self.detect_obsession_slot_masked(frame, hud_scale_pct, &[])
    }

    pub fn detect_obsession_slot_masked(
        &self,
        frame: &Frame,
        hud_scale_pct: i32,
        excluded_rects: &[(i32, i32, i32, i32)],
    ) -> Option<usize> {
        if !frame.is_valid() {
            return None;
        }
        let res_k = frame.ui_ref_scale();
        let hud_s = (hud_scale_pct as f32 / 100.0).clamp(0.65, 1.15);
        let h_scale = res_k * hud_s;
        let px = (REF_PORTRAIT_X * h_scale).round() as i32;

        let mut scores = [0.0f32; 4];
        const OBS_HALF: f32 = 48.0;
        const OBS_SIZE: u32 = 96;
        let obs_half = (OBS_HALF * h_scale).round().max(12.0) as i32;
        for slot in 0..4 {
            let py = frame.hud_y_px(REF_PORTRAIT_Y[slot], hud_scale_pct).round() as i32;
            let patch_raw = frame.crop(px - obs_half, py - obs_half, obs_half * 2, obs_half * 2);
            if !patch_raw.is_valid() {
                continue;
            }
            let p_ox = patch_raw.origin_x - frame.origin_x;
            let p_oy = patch_raw.origin_y - frame.origin_y;
            let p_w = patch_raw.width;
            let p_h = patch_raw.height;
            let patch = if p_w != OBS_SIZE || p_h != OBS_SIZE {
                resize_bgra(&patch_raw, OBS_SIZE, OBS_SIZE)
            } else {
                patch_raw
            };
            scores[slot] = obsession_bracket_score_masked(&patch, p_ox, p_oy, p_w, p_h, excluded_rects);
        }

        select_obsession_slot(scores)
    }

    /// Detects a live 1-survivor match HUD (1v1 as Survivor, where only 1 survivor portrait exists so the
    /// 3-slot public-match quorum never triggers): DBD anchors a lone survivor at the bottom HUD slot
    /// (`REF_PORTRAIT_Y[3]`, right above the generator counter), with fallback to `REF_PORTRAIT_Y[0]`.
    /// Requires balanced portrait contrast + nickname text strokes AND bottom-left generator/objective counter strokes.
    /// Returns the matched HUD slot index (`Some(3)` or `Some(0)`).
    pub fn single_survivor_hud_slot(
        &self,
        frame: &Frame,
        hud_scale_pct: i32,
        excluded_rects: &[(i32, i32, i32, i32)],
    ) -> Option<usize> {
        if !frame.is_valid() {
            return None;
        }
        let is_excluded = |fx: i32, fy: i32| -> bool {
            excluded_rects
                .iter()
                .any(|&(rx, ry, rw, rh)| fx >= rx && fx < rx + rw && fy >= ry && fy < ry + rh)
        };
        let res_k = frame.ui_ref_scale();
        let hud_s = (hud_scale_pct as f32 / 100.0).clamp(0.65, 1.15);
        let h_scale = res_k * hud_s;
        let half = (PATCH_HALF as f32 * h_scale).round().max(10.0) as i32;
        let px = (REF_PORTRAIT_X * h_scale).round() as i32;
        let v_step = (3.0 * h_scale).round().clamp(2.0, 5.0) as u32;

        // 1 + 2. Check slot 0 BEFORE slot 3: in a real 1v1 Survivor match anchored at bottom slot 3,
        //    slot 0 is empty so slot 3 matches cleanly; in a 4v1 match where multi-slot HUD dipped on
        //    bright snow/fog, checking slot 0 first prevents hijacking Teammate #4's chase at slot 3!
        let matched_slot = [0usize, 3usize].into_iter().find(|&slot| {
            let py_f = frame.hud_y_px(REF_PORTRAIT_Y[slot], hud_scale_pct);
            let py = py_f.round() as i32;
            let patch_raw = frame.crop(px - half, py - half, half * 2, half * 2);
            if !patch_raw.is_valid() {
                return false;
            }
            let patch = if patch_raw.width != PATCH_SIZE || patch_raw.height != PATCH_SIZE {
                resize_bgra(&patch_raw, PATCH_SIZE, PATCH_SIZE)
            } else {
                patch_raw
            };
            let (mut p_sum, mut p_sq, mut p_cnt, mut p_min, mut p_max) = (0.0f64, 0.0f64, 0u32, 255u8, 0u8);
            let (mut l_sum, mut l_sq, mut l_cnt) = (0.0f64, 0.0f64, 0u32);
            let (mut r_sum, mut r_sq, mut r_cnt) = (0.0f64, 0.0f64, 0u32);
            for sy in (8..PATCH_SIZE.saturating_sub(8)).step_by(4) {
                for sx in (8..PATCH_SIZE.saturating_sub(8)).step_by(4) {
                    let (b, g, r) = patch.pixel_bgr(sx, sy);
                    let luma = ((u16::from(b) * 29 + u16::from(g) * 150 + u16::from(r) * 77) >> 8) as u8;
                    p_min = p_min.min(luma);
                    p_max = p_max.max(luma);
                    let lf = f64::from(luma);
                    p_sum += lf;
                    p_sq += lf * lf;
                    p_cnt += 1;
                    if sx < PATCH_SIZE / 2 {
                        l_sum += lf;
                        l_sq += lf * lf;
                        l_cnt += 1;
                    } else {
                        r_sum += lf;
                        r_sq += lf * lf;
                        r_cnt += 1;
                    }
                }
            }
            if p_cnt < 16 || l_cnt < 8 || r_cnt < 8 {
                return false;
            }
            let p_mean = p_sum / f64::from(p_cnt);
            let p_std = (p_sq / f64::from(p_cnt) - p_mean * p_mean).max(0.0).sqrt();
            let l_mean = l_sum / f64::from(l_cnt);
            let l_std = (l_sq / f64::from(l_cnt) - l_mean * l_mean).max(0.0).sqrt();
            let r_mean = r_sum / f64::from(r_cnt);
            let r_std = (r_sq / f64::from(r_cnt) - r_mean * r_mean).max(0.0).sqrt();
            if !(p_std >= 18.0 && l_std >= 13.0 && r_std >= 13.0 && p_min <= 145 && p_max >= 90) {
                return false;
            }

            let nx0 = (178.0 * h_scale).round() as i32;
            let nw = (108.0 * h_scale).round().max(24.0) as i32;
            let ny = (py_f + 13.0 * h_scale).round() as i32;
            let nh = (26.0 * h_scale).round().max(8.0) as i32;
            let strip = frame.crop(nx0, ny - nh / 2, nw, nh);
            if !strip.is_valid() {
                return false;
            }
            let s_x0 = strip.origin_x - frame.origin_x;
            let s_y0 = strip.origin_y - frame.origin_y;
            let (mut bright_px, mut gray_px, mut dark_px, mut edge_px, mut unmasked_px) = (0u32, 0u32, 0u32, 0u32, 0u32);
            for (y, row) in strip.rows().enumerate() {
                let y_u = y as u32;
                let fy = s_y0 + y as i32;
                let can_v = y_u >= v_step && y_u + v_step < strip.height;
                for (x, p) in row.chunks_exact(4).enumerate() {
                    let fx = s_x0 + x as i32;
                    if is_excluded(fx, fy) {
                        continue;
                    }
                    unmasked_px += 1;
                    let min_c = p[0].min(p[1]).min(p[2]);
                    let max_c = p[0].max(p[1]).max(p[2]);
                    let luma = ((u16::from(p[0]) * 29 + u16::from(p[1]) * 150 + u16::from(p[2]) * 77) >> 8) as u8;
                    let chroma = max_c - min_c;
                    if min_c > 175 || (luma >= 188 && chroma <= 78) {
                        bright_px += 1;
                    } else if (min_c >= 125 && chroma <= 48) || (luma >= 136 && chroma <= 72) {
                        gray_px += 1;
                    } else if max_c < 125 || luma < 118 {
                        dark_px += 1;
                    }
                    if can_v {
                        let (ub, ug, ur) = strip.pixel_bgr(x as u32, y_u - v_step);
                        let (db, dg, dr) = strip.pixel_bgr(x as u32, y_u + v_step);
                        let up = ((u16::from(ub) * 29 + u16::from(ug) * 150 + u16::from(ur) * 77) >> 8) as u8;
                        let dn = ((u16::from(db) * 29 + u16::from(dg) * 150 + u16::from(dr) * 77) >> 8) as u8;
                        let bright_tone = (min_c >= 96 && chroma <= 65) || (luma >= 104 && chroma <= 82);
                        if (bright_tone && luma >= up.saturating_add(24) && luma >= dn.saturating_add(24))
                            || (luma <= 155
                                && up >= 135
                                && dn >= 135
                                && up >= luma.saturating_add(22)
                                && dn >= luma.saturating_add(22))
                        {
                            edge_px += 1;
                        }
                    }
                }
            }
            if unmasked_px < 40 {
                return false;
            }
            let denom = unmasked_px as f32;
            let b_frac = bright_px as f32 / denom;
            let g_frac = (bright_px + gray_px) as f32 / denom;
            let d_frac = dark_px as f32 / denom;
            let e_frac = edge_px as f32 / denom;
            (0.003..=0.38).contains(&e_frac)
                && (((0.004..=0.65).contains(&b_frac) && (d_frac >= 0.06 || e_frac >= 0.005))
                    || ((0.008..=0.55).contains(&g_frac) && (0.14..=0.98).contains(&d_frac)))
        })?;

        // 3. Bottom-left generator objective counter strip (anchored identically to Killer hook counter
        //    at `x = 65..195, y = 788..868` in 1080p) must exhibit crisp HUD icon/digit strokes!
        let gx0 = (65.0 * h_scale).round() as i32;
        let gw = (130.0 * h_scale).round().max(32.0) as i32;
        let gy = frame.hud_y_px(828.0, hud_scale_pct).round() as i32;
        let gh = (76.0 * h_scale).round().max(24.0) as i32;
        let gen_roi = frame.crop(gx0, gy - gh / 2, gw, gh);
        if !gen_roi.is_valid() {
            return None;
        }
        let mut g_edges = 0u32;
        let mut g_total = 0u32;
        let g_step = v_step.max(2);
        for y in g_step..gen_roi.height.saturating_sub(g_step) {
            for x in 0..gen_roi.width {
                g_total += 1;
                let (b, g, r) = gen_roi.pixel_bgr(x, y);
                let min_c = b.min(g).min(r);
                let max_c = b.max(g).max(r);
                let luma = ((u16::from(b) * 29 + u16::from(g) * 150 + u16::from(r) * 77) >> 8) as u8;
                let chroma = max_c - min_c;
                let (ub, ug, ur) = gen_roi.pixel_bgr(x, y - g_step);
                let (db, dg, dr) = gen_roi.pixel_bgr(x, y + g_step);
                let up = ((u16::from(ub) * 29 + u16::from(ug) * 150 + u16::from(ur) * 77) >> 8) as u8;
                let dn = ((u16::from(db) * 29 + u16::from(dg) * 150 + u16::from(dr) * 77) >> 8) as u8;
                if ((min_c >= 120 && chroma <= 65) && luma >= up.saturating_add(24) && luma >= dn.saturating_add(24))
                    || (luma <= 140
                        && up >= 135
                        && dn >= 135
                        && up >= luma.saturating_add(22)
                        && dn >= luma.saturating_add(22))
                {
                    g_edges += 1;
                }
            }
        }
        (g_total >= 100 && (0.008..=0.42).contains(&(g_edges as f32 / g_total as f32)))
            .then_some(matched_slot)
    }

    #[cfg(test)]
    pub fn has_single_survivor_hud(
        &self,
        frame: &Frame,
        hud_scale_pct: i32,
        excluded_rects: &[(i32, i32, i32, i32)],
    ) -> bool {
        self.single_survivor_hud_slot(frame, hud_scale_pct, excluded_rects)
            .is_some()
    }

    #[cfg(test)]
    pub fn scan_frame_with_strength_masked(
        &self,
        frame: &Frame,
        hud_scale_pct: i32,
        excluded_rects: &[(i32, i32, i32, i32)],
    ) -> ([SurvivorHudStatus; 4], [f32; 4], bool, bool) {
        let (statuses, scores, _occluded, hud_visible, strong_in_match_hud, _, _, _) =
            self.scan_frame_metrics(frame, hud_scale_pct, excluded_rects, [false; 4]);
        (statuses, scores, hud_visible, strong_in_match_hud)
    }

    #[cfg(test)]
    pub fn scan_frame_with_strength_masked_ex(
        &self,
        frame: &Frame,
        hud_scale_pct: i32,
        excluded_rects: &[(i32, i32, i32, i32)],
        prev_hooked: [bool; 4],
    ) -> ([SurvivorHudStatus; 4], [f32; 4], [bool; 4], bool, bool) {
        let (statuses, scores, occluded, hud_visible, strong_in_match_hud, _, _, _) =
            self.scan_frame_metrics(frame, hud_scale_pct, excluded_rects, prev_hooked);
        (statuses, scores, occluded, hud_visible, strong_in_match_hud)
    }

    #[allow(dead_code)]
    pub fn scan_frame_with_portraits_masked_ex(
        &self,
        frame: &Frame,
        hud_scale_pct: i32,
        excluded_rects: &[(i32, i32, i32, i32)],
        prev_hooked: [bool; 4],
    ) -> ([SurvivorHudStatus; 4], [f32; 4], [bool; 4], bool, bool, u8) {
        let (statuses, scores, occluded, hud_visible, strong_in_match_hud, _, portrait_slots, _) =
            self.scan_frame_metrics(frame, hud_scale_pct, excluded_rects, prev_hooked);
        (statuses, scores, occluded, hud_visible, strong_in_match_hud, portrait_slots)
    }

    /// Full HUD scan returning `(statuses, scores, slot_occluded, hud_visible, strong_hud,
    /// portrait_slots, hud_occluded_inconclusive)`.
    /// `hud_occluded_inconclusive` is `true` when gameplay HUD could not be confirmed (`!hud_visible`)
    /// while our own capture-included overlays (`excluded_rects`) materially obscured >= 2 survivor
    /// HUD slots (portrait core or >= 25% of nickname strip), preventing self-occlusion blink loops.
    #[allow(clippy::type_complexity)]
    pub fn scan_frame_with_occlusion_masked_ex(
        &self,
        frame: &Frame,
        hud_scale_pct: i32,
        excluded_rects: &[(i32, i32, i32, i32)],
        prev_hooked: [bool; 4],
    ) -> ([SurvivorHudStatus; 4], [f32; 4], [bool; 4], bool, bool, u8, bool) {
        let (
            statuses,
            scores,
            occluded,
            hud_visible,
            strong_in_match_hud,
            _,
            portrait_slots,
            hud_occluded_inconclusive,
        ) = self.scan_frame_metrics(frame, hud_scale_pct, excluded_rects, prev_hooked);
        (
            statuses,
            scores,
            occluded,
            hud_visible,
            strong_in_match_hud,
            portrait_slots,
            hud_occluded_inconclusive,
        )
    }

    /// Ultra-lightweight (<0.1ms) single-slot glyph classification for intermediate 60ms Pablo chase
    /// ticks so `ChaseDetector::update_with_health_slot` always receives a fresh live health status
    /// (slot 0 in 4v1, or slot 3 in bottom-anchored 1v1 Survivor) without replaying stale statuses!
    #[allow(dead_code)]
    pub fn classify_slot0_masked(
        &self,
        frame: &Frame,
        hud_scale_pct: i32,
        excluded_rects: &[(i32, i32, i32, i32)],
        prev_hooked: bool,
    ) -> SurvivorHudStatus {
        self.classify_slot_masked(frame, 0, hud_scale_pct, excluded_rects, prev_hooked)
    }

    pub fn classify_slot_masked(
        &self,
        frame: &Frame,
        slot: usize,
        hud_scale_pct: i32,
        excluded_rects: &[(i32, i32, i32, i32)],
        prev_hooked: bool,
    ) -> SurvivorHudStatus {
        if !frame.is_valid() {
            return SurvivorHudStatus::Other;
        }
        let res_k = frame.ui_ref_scale();
        let hud_s = (hud_scale_pct as f32 / 100.0).clamp(0.65, 1.15);
        let h_scale = res_k * hud_s;
        let half = (PATCH_HALF as f32 * h_scale).round().max(10.0) as i32;
        let px = (REF_PORTRAIT_X * h_scale).round() as i32;
        let py = frame
            .hud_y_px(REF_PORTRAIT_Y[slot.min(3)], hud_scale_pct)
            .round() as i32;
        let patch_raw = frame.crop(px - half, py - half, half * 2, half * 2);
        if !patch_raw.is_valid() {
            return SurvivorHudStatus::Other;
        }
        let p_ox = patch_raw.origin_x - frame.origin_x;
        let p_oy = patch_raw.origin_y - frame.origin_y;
        let p_w = patch_raw.width;
        let p_h = patch_raw.height;
        let patch_has_occ = excluded_rects.iter().any(|&(rx, ry, rw, rh)| {
            p_ox < rx + rw && p_ox + p_w as i32 > rx && p_oy < ry + rh && p_oy + p_h as i32 > ry
        });
        let mut allowed_vec: Option<Vec<bool>> = None;
        if patch_has_occ {
            let mut allowed = vec![false; PATCH_SIDE * PATCH_SIDE];
            let sx_k = p_w as f32 / PATCH_SIZE as f32;
            let sy_k = p_h as f32 / PATCH_SIZE as f32;
            let mut core_total = 0u32;
            let mut core_excluded = 0u32;
            for sy in 0..PATCH_SIDE {
                let dy = sy as i32 - PATCH_HALF;
                let fy = p_oy + ((sy as f32 + 0.5) * sy_k) as i32;
                let row_base = sy * PATCH_SIDE;
                for sx in 0..PATCH_SIDE {
                    let idx = row_base + sx;
                    if !self.inside_circle[idx] {
                        continue;
                    }
                    let dx = sx as i32 - PATCH_HALF;
                    let fx = p_ox + ((sx as f32 + 0.5) * sx_k) as i32;
                    let is_occ = excluded_rects
                        .iter()
                        .any(|&(rx, ry, rw, rh)| fx >= rx && fx < rx + rw && fy >= ry && fy < ry + rh);
                    if dx * dx + dy * dy <= (PATCH_HALF - 4) * (PATCH_HALF - 4) {
                        core_total += 1;
                        if is_occ {
                            core_excluded += 1;
                        }
                    }
                    allowed[idx] = !is_occ;
                }
            }
            if core_total > 0 && core_excluded * 100 >= core_total * 55 {
                return SurvivorHudStatus::Other;
            }
            allowed_vec = Some(allowed);
        }
        let mask_opt = allowed_vec.as_deref();
        with_normalized_patch(&patch_raw, |patch| {
            let (mut st, sc, mut hooked_sc) = self.classify_patch_view_masked_with_floor(patch, mask_opt, 0.27);
            if st == SurvivorHudStatus::Other {
                let (rst, _rsc, rhook) = self.classify_patch_view_reshade_fallback_masked(
                    patch,
                    mask_opt,
                    sc >= 0.30 || hooked_sc >= 0.28 || prev_hooked,
                );
                hooked_sc = hooked_sc.max(rhook);
                if rst != SurvivorHudStatus::Other {
                    st = rst;
                }
            }
            if st == SurvivorHudStatus::Other && prev_hooked && hooked_sc >= HOOKED_HOLD_THRESHOLD {
                st = SurvivorHudStatus::Hooked;
            }
            st
        })
        .unwrap_or(SurvivorHudStatus::Other)
    }

    /// Lightweight (<0.05ms) live HUD visibility check directly on the 316px `PabloOnly` strip so
    /// intermediate 60ms Pablo ticks immediately detect Post-Match Tally / Sacrifice camera HUD loss
    /// instead of trusting a stale 220ms-old `prev_hud_visible = true`!
    pub fn quick_hud_visible_on_strip(
        &self,
        frame: &Frame,
        hud_scale_pct: i32,
        excluded_rects: &[(i32, i32, i32, i32)],
    ) -> bool {
        if !frame.is_valid() {
            return false;
        }
        let is_excluded = |fx: i32, fy: i32| -> bool {
            excluded_rects
                .iter()
                .any(|&(rx, ry, rw, rh)| fx >= rx && fx < rx + rw && fy >= ry && fy < ry + rh)
        };
        let rect_overlaps_excluded = |x0: i32, y0: i32, w: i32, h: i32| -> bool {
            excluded_rects
                .iter()
                .any(|&(rx, ry, rw, rh)| x0 < rx + rw && x0 + w > rx && y0 < ry + rh && y0 + h > ry)
        };
        let res_k = frame.ui_ref_scale();
        let hud_s = (hud_scale_pct as f32 / 100.0).clamp(0.65, 1.15);
        let h_scale = res_k * hud_s;
        let v_step = (3.0 * h_scale).round().clamp(2.0, 5.0) as u32;
        let nx0 = (178.0 * h_scale).round() as i32;
        let nw = (108.0 * h_scale).round().max(24.0) as i32;
        let nh = (26.0 * h_scale).round().max(8.0) as i32;

        let mut bright_names = 0u8;
        let mut gray_names = 0u8;
        let mut stroke_names = 0u8;
        let mut edge_names = 0u8;
        let mut occluded_name_strips = 0u8;

        for slot in 0..4 {
            let py_f = frame.hud_y_px(REF_PORTRAIT_Y[slot], hud_scale_pct);
            let ny = (py_f + 13.0 * h_scale).round() as i32;
            let strip = frame.crop(nx0, ny - nh / 2, nw, nh);
            if !strip.is_valid() {
                continue;
            }
            let strip_x0 = strip.origin_x - frame.origin_x;
            let strip_y0 = strip.origin_y - frame.origin_y;
            let has_strip_occ =
                rect_overlaps_excluded(strip_x0, strip_y0, strip.width as i32, strip.height as i32);
            let mut bright_px = 0u32;
            let mut gray_px = 0u32;
            let mut dark_px = 0u32;
            let mut stroke_px = 0u32;
            let mut text_edge_px = 0u32;
            let mut unmasked_px = 0u32;
            let total = (strip.width * strip.height).max(1);
            for (y, row) in strip.rows().enumerate() {
                let y_u = y as u32;
                let fy = strip_y0 + y as i32;
                let can_v = y_u >= v_step && y_u + v_step < strip.height;
                let can_adj = y_u >= 1 && y_u + 1 < strip.height;
                for (x, px) in row.chunks_exact(4).enumerate() {
                    let fx = strip_x0 + x as i32;
                    if has_strip_occ && is_excluded(fx, fy) {
                        continue;
                    }
                    unmasked_px += 1;
                    let min_c = px[0].min(px[1]).min(px[2]);
                    let max_c = px[0].max(px[1]).max(px[2]);
                    let luma = ((u16::from(px[0]) * 29 + u16::from(px[1]) * 150 + u16::from(px[2]) * 77) >> 8) as u8;
                    let chroma = max_c - min_c;
                    if (min_c > 175) || (luma >= 188 && chroma <= 78) {
                        bright_px += 1;
                    } else if (min_c >= 125 && chroma <= 48) || (luma >= 136 && chroma <= 72) {
                        gray_px += 1;
                    } else if max_c < 125 || luma < 118 {
                        dark_px += 1;
                    }
                    let mut is_edge = false;
                    if can_v
                        && (!has_strip_occ
                            || (!is_excluded(fx, fy - v_step as i32) && !is_excluded(fx, fy + v_step as i32)))
                    {
                        let (ub, ug, ur) = strip.pixel_bgr(x as u32, y_u - v_step);
                        let (db, dg, dr) = strip.pixel_bgr(x as u32, y_u + v_step);
                        let bg_above = ((u16::from(ub) * 29 + u16::from(ug) * 150 + u16::from(ur) * 77) >> 8) as u8;
                        let bg_below = ((u16::from(db) * 29 + u16::from(dg) * 150 + u16::from(dr) * 77) >> 8) as u8;
                        let bright_text_tone = (min_c >= 96 && chroma <= 65) || (luma >= 104 && chroma <= 82);
                        if bright_text_tone
                            && luma >= bg_above.saturating_add(30)
                            && luma >= bg_below.saturating_add(30)
                        {
                            stroke_px += 1;
                            is_edge = true;
                        } else if bright_text_tone
                            && luma >= bg_above.saturating_add(24)
                            && luma >= bg_below.saturating_add(24)
                        {
                            is_edge = true;
                        } else if luma <= 155
                            && bg_above >= 135
                            && bg_below >= 135
                            && bg_above >= luma.saturating_add(22)
                            && bg_below >= luma.saturating_add(22)
                        {
                            is_edge = true;
                        }
                    }
                    if !is_edge
                        && can_adj
                        && luma >= 175
                        && chroma <= 80
                        && (!has_strip_occ || (!is_excluded(fx, fy - 1) && !is_excluded(fx, fy + 1)))
                    {
                        let (ub, ug, ur) = strip.pixel_bgr(x as u32, y_u - 1);
                        let (db, dg, dr) = strip.pixel_bgr(x as u32, y_u + 1);
                        let up_l = ((u16::from(ub) * 29 + u16::from(ug) * 150 + u16::from(ur) * 77) >> 8) as u8;
                        let dn_l = ((u16::from(db) * 29 + u16::from(dg) * 150 + u16::from(dr) * 77) >> 8) as u8;
                        if luma >= up_l.saturating_add(38) || luma >= dn_l.saturating_add(38) {
                            is_edge = true;
                        }
                    }
                    if is_edge {
                        text_edge_px += 1;
                    }
                }
            }
            if unmasked_px * 4 < total {
                occluded_name_strips += 1;
                continue;
            }
            let denom = unmasked_px as f32;
            let frac = bright_px as f32 / denom;
            let gray_frac = (bright_px + gray_px) as f32 / denom;
            let stroke_frac = stroke_px as f32 / denom;
            let edge_frac = text_edge_px as f32 / denom;
            let dark_frac = dark_px as f32 / denom;
            let has_text_edges = (0.003..=0.38).contains(&edge_frac);
            if has_text_edges {
                edge_names += 1;
            }
            if ((0.004..=0.65).contains(&frac) && (dark_frac >= 0.06 || has_text_edges))
                || (frac > 0.65 && (0.002..=0.45).contains(&dark_frac))
            {
                bright_names += 1;
            }
            if (0.008..=0.55).contains(&gray_frac) && (0.14..=0.98).contains(&dark_frac) {
                gray_names += 1;
            }
            if (0.0035..=0.35).contains(&stroke_frac) && dark_frac >= 0.16 {
                stroke_names += 1;
            }
        }

        if bright_names >= 2 || stroke_names >= 2 || (gray_names >= 3 && edge_names >= 2) {
            return true;
        }
        if !(bright_names >= 1 || gray_names >= 1 || edge_names >= 2 || occluded_name_strips >= 2) {
            return false;
        }
        let half = (PATCH_HALF as f32 * h_scale).round().max(10.0) as i32;
        let px = (REF_PORTRAIT_X * h_scale).round() as i32;
        let mut portrait_slots = 0u8;
        for slot in 0..4 {
            let py = frame.hud_y_px(REF_PORTRAIT_Y[slot], hud_scale_pct).round() as i32;
            let patch_raw = frame.crop(px - half, py - half, half * 2, half * 2);
            let matched = with_normalized_patch(&patch_raw, |patch| {
                let (mut p_sum, mut p_sq, mut p_cnt, mut p_min, mut p_max) =
                    (0.0f64, 0.0f64, 0u32, 255u8, 0u8);
                let (mut l_sum, mut l_sq, mut l_cnt) = (0.0f64, 0.0f64, 0u32);
                let (mut r_sum, mut r_sq, mut r_cnt) = (0.0f64, 0.0f64, 0u32);
                for sy in (8..PATCH_SIZE.saturating_sub(8)).step_by(4) {
                    for sx in (8..PATCH_SIZE.saturating_sub(8)).step_by(4) {
                        let (b, g, r) = patch.pixel_bgr(sx, sy);
                        let luma = ((u16::from(b) * 29 + u16::from(g) * 150 + u16::from(r) * 77) >> 8) as u8;
                        p_min = p_min.min(luma);
                        p_max = p_max.max(luma);
                        let lf = f64::from(luma);
                        p_sum += lf;
                        p_sq += lf * lf;
                        p_cnt += 1;
                        if sx < PATCH_SIZE / 2 {
                            l_sum += lf;
                            l_sq += lf * lf;
                            l_cnt += 1;
                        } else {
                            r_sum += lf;
                            r_sq += lf * lf;
                            r_cnt += 1;
                        }
                    }
                }
                if p_cnt < 16 || l_cnt < 8 || r_cnt < 8 {
                    return false;
                }
                let mean = p_sum / f64::from(p_cnt);
                let std = (p_sq / f64::from(p_cnt) - mean * mean).max(0.0).sqrt();
                let lm = l_sum / f64::from(l_cnt);
                let ls = (l_sq / f64::from(l_cnt) - lm * lm).max(0.0).sqrt();
                let rm = r_sum / f64::from(r_cnt);
                let rs = (r_sq / f64::from(r_cnt) - rm * rm).max(0.0).sqrt();
                std >= 18.0 && ls >= 12.0 && rs >= 12.0 && p_min <= 145 && p_max >= 90
            })
            .unwrap_or(false);
            if matched {
                portrait_slots += 1;
            }
        }
        portrait_slots >= 3
            && (bright_names >= 1 || gray_names >= 1 || edge_names >= 2 || occluded_name_strips >= 2)
    }

    #[allow(clippy::type_complexity)]
    pub(super) fn scan_frame_metrics(
        &self,
        frame: &Frame,
        hud_scale_pct: i32,
        excluded_rects: &[(i32, i32, i32, i32)],
        prev_hooked: [bool; 4],
    ) -> ([SurvivorHudStatus; 4], [f32; 4], [bool; 4], bool, bool, u8, u8, bool) {
        let mut statuses = [SurvivorHudStatus::Other; 4];
        let mut scores = [0.0f32; 4];
        let mut slot_occluded = [false; 4];
        if !frame.is_valid() {
            return (statuses, scores, slot_occluded, false, false, 0, 0, false);
        }
        let is_excluded = |fx: i32, fy: i32| -> bool {
            excluded_rects
                .iter()
                .any(|&(rx, ry, rw, rh)| fx >= rx && fx < rx + rw && fy >= ry && fy < ry + rh)
        };
        let rect_overlaps_excluded = |x0: i32, y0: i32, w: i32, h: i32| -> bool {
            excluded_rects
                .iter()
                .any(|&(rx, ry, rw, rh)| x0 < rx + rw && x0 + w > rx && y0 < ry + rh && y0 + h > ry)
        };

        let res_k = frame.ui_ref_scale();
        let hud_s = (hud_scale_pct as f32 / 100.0).clamp(0.65, 1.15);
        let h_scale = res_k * hud_s;
        let half = (PATCH_HALF as f32 * h_scale).round().max(10.0) as i32;
        let px = (REF_PORTRAIT_X * h_scale).round() as i32;

        let mut bright_names = 0u8;
        let mut gray_names = 0u8;
        let mut stroke_names = 0u8;
        let mut edge_names = 0u8;
        let mut occluded_name_strips = 0u8;
        let mut occluded_hud_slots = 0u8;
        let mut portrait_slots = 0u8;
        let v_step = (3.0 * h_scale).round().clamp(2.0, 5.0) as u32;
        for slot in 0..4 {
            let py_f = frame.hud_y_px(REF_PORTRAIT_Y[slot], hud_scale_pct);
            let py = py_f.round() as i32;
            let patch_x0 = px - half;
            let patch_y0 = py - half;
            let patch_raw = frame.crop(patch_x0, patch_y0, half * 2, half * 2);
            if patch_raw.is_valid() {
                let p_ox = patch_raw.origin_x - frame.origin_x;
                let p_oy = patch_raw.origin_y - frame.origin_y;
                let p_w = patch_raw.width;
                let p_h = patch_raw.height;
                let patch_has_occ = rect_overlaps_excluded(p_ox, p_oy, p_w as i32, p_h as i32);
                let mut allowed_vec: Option<Vec<bool>> = None;
                let mut core_total = 0u32;
                let mut core_excluded = 0u32;
                if patch_has_occ {
                    let mut allowed = vec![false; PATCH_SIDE * PATCH_SIDE];
                    let sx_k = p_w as f32 / PATCH_SIZE as f32;
                    let sy_k = p_h as f32 / PATCH_SIZE as f32;
                    for sy in 0..PATCH_SIDE {
                        let dy = sy as i32 - PATCH_HALF;
                        let fy = p_oy + ((sy as f32 + 0.5) * sy_k) as i32;
                        let row_base = sy * PATCH_SIDE;
                        for sx in 0..PATCH_SIDE {
                            let idx = row_base + sx;
                            if !self.inside_circle[idx] {
                                continue;
                            }
                            let dx = sx as i32 - PATCH_HALF;
                            let in_core = dx * dx + dy * dy <= 26 * 26;
                            let fx = p_ox + ((sx as f32 + 0.5) * sx_k) as i32;
                            let excl = is_excluded(fx, fy);
                            if in_core {
                                core_total += 1;
                                if excl {
                                    core_excluded += 1;
                                }
                            }
                            allowed[idx] = !excl;
                        }
                    }
                    allowed_vec = Some(allowed);
                }
                if patch_has_occ && core_total > 0 && core_excluded * 4 > core_total {
                    // > 25% of the inner glyph core is genuinely occluded by our own overlay!
                    slot_occluded[slot] = true;
                } else {
                    let mask_opt = allowed_vec.as_deref();
                    with_normalized_patch(&patch_raw, |patch| {
                        // Quick centered portrait contrast check: real survivor portraits have facial/ring
                        // contrast on BOTH left & right halves centered at `x = 128`, rejecting off-center
                        // DBD Lobby sidebar icons (`x = 55..112`) that only clip the left 25% of the patch!
                        let mut p_sum = 0.0f64;
                        let mut p_sq = 0.0f64;
                        let mut p_cnt = 0u32;
                        let mut l_sum = 0.0f64;
                        let mut l_sq = 0.0f64;
                        let mut l_cnt = 0u32;
                        let mut r_sum = 0.0f64;
                        let mut r_sq = 0.0f64;
                        let mut r_cnt = 0u32;
                        let mut p_min = 255u8;
                        let mut p_max = 0u8;
                        for sy in (8..PATCH_SIZE.saturating_sub(8)).step_by(4) {
                            for sx in (8..PATCH_SIZE.saturating_sub(8)).step_by(4) {
                                let idx = (sy as usize) * PATCH_SIDE + sx as usize;
                                if let Some(m) = mask_opt {
                                    if !m[idx] {
                                        continue;
                                    }
                                }
                                let (b, g, r) = patch.pixel_bgr(sx, sy);
                                let luma = ((u16::from(b) * 29 + u16::from(g) * 150 + u16::from(r) * 77) >> 8) as u8;
                                p_min = p_min.min(luma);
                                p_max = p_max.max(luma);
                                let lf = f64::from(luma);
                                p_sum += lf;
                                p_sq += lf * lf;
                                p_cnt += 1;
                                if sx < PATCH_SIZE / 2 {
                                    l_sum += lf;
                                    l_sq += lf * lf;
                                    l_cnt += 1;
                                } else {
                                    r_sum += lf;
                                    r_sq += lf * lf;
                                    r_cnt += 1;
                                }
                            }
                        }
                        if p_cnt >= 16 {
                            let mean = p_sum / f64::from(p_cnt);
                            let std = (p_sq / f64::from(p_cnt) - mean * mean).max(0.0).sqrt();
                            let balanced = if mask_opt.is_none() && l_cnt >= 8 && r_cnt >= 8 {
                                let lm = l_sum / f64::from(l_cnt);
                                let ls = (l_sq / f64::from(l_cnt) - lm * lm).max(0.0).sqrt();
                                let rm = r_sum / f64::from(r_cnt);
                                let rs = (r_sq / f64::from(r_cnt) - rm * rm).max(0.0).sqrt();
                                ls >= 12.0 && rs >= 12.0
                            } else {
                                true
                            };
                            if std >= 18.0 && balanced && p_min <= 145 && p_max >= 90 {
                                portrait_slots += 1;
                            }
                        }

                        let (mut st, mut sc, mut hooked_sc) =
                            self.classify_patch_view_masked_with_floor(patch, mask_opt, 0.27);
                        if st == SurvivorHudStatus::Other {
                            let (rst, rsc, rhook) = self.classify_patch_view_reshade_fallback_masked(
                                patch,
                                mask_opt,
                                sc >= 0.30 || hooked_sc >= 0.28 || prev_hooked[slot],
                            );
                            hooked_sc = hooked_sc.max(rhook);
                            if rst != SurvivorHudStatus::Other {
                                st = rst;
                                sc = rsc;
                            }
                        }
                        // Hooked hold hysteresis: during Stage-2 Entity claws/flashes `hooked.png` briefly
                        // dips from ~0.68 to 0.49..0.57; hold Hooked while the hook glyph is still clearly present!
                        if st == SurvivorHudStatus::Other && prev_hooked[slot] && hooked_sc >= HOOKED_HOLD_THRESHOLD {
                            st = SurvivorHudStatus::Hooked;
                            sc = hooked_sc;
                        }
                        statuses[slot] = st;
                        scores[slot] = sc;
                    });
                }
            }

            // Quick HUD nickname presence check right where survivor names start (`x = 178..286`).
            // Keeping width at 108px avoids Bloodweb nodes (`x >= 295`) and post-match TOTAL columns (`x >= 310`).
            let nx0 = (178.0 * h_scale).round() as i32;
            let nw = (108.0 * h_scale).round().max(24.0) as i32;
            let ny = (py_f + 13.0 * h_scale).round() as i32;
            let nh = (26.0 * h_scale).round().max(8.0) as i32;
            let ny0 = ny - nh / 2;
            let strip = frame.crop(nx0, ny0, nw, nh);
            let mut strip_meaningfully_occluded = false;
            if strip.is_valid() {
                let strip_x0 = strip.origin_x - frame.origin_x;
                let strip_y0 = strip.origin_y - frame.origin_y;
                let has_strip_occ = rect_overlaps_excluded(strip_x0, strip_y0, strip.width as i32, strip.height as i32);
                let mut bright_px = 0u32;
                let mut gray_px = 0u32;
                let mut dark_px = 0u32;
                let mut stroke_px = 0u32;
                let mut text_edge_px = 0u32;
                let mut unmasked_px = 0u32;
                let total = (strip.width * strip.height).max(1);
                for (y, row) in strip.rows().enumerate() {
                    let y_u = y as u32;
                    let fy = strip_y0 + y as i32;
                    let can_v = y_u >= v_step && y_u + v_step < strip.height;
                    let can_adj = y_u >= 1 && y_u + 1 < strip.height;
                    for (x, px) in row.chunks_exact(4).enumerate() {
                        let fx = strip_x0 + x as i32;
                        if has_strip_occ && is_excluded(fx, fy) {
                            continue;
                        }
                        unmasked_px += 1;
                        let min_c = px[0].min(px[1]).min(px[2]);
                        let max_c = px[0].max(px[1]).max(px[2]);
                        let luma = ((u16::from(px[0]) * 29 + u16::from(px[1]) * 150 + u16::from(px[2]) * 77) >> 8) as u8;
                        let chroma = max_c - min_c;
                        // Widened chroma tolerance keeps ReShade warm/cool tinted HUD names visible!
                        if (min_c > 175) || (luma >= 188 && chroma <= 78) {
                            bright_px += 1;
                        } else if (min_c >= 125 && chroma <= 48) || (luma >= 136 && chroma <= 72) {
                            gray_px += 1;
                        } else if max_c < 125 || luma < 118 {
                            dark_px += 1;
                        }
                        let mut is_edge = false;
                        // Muted semi-transparent survivor HUD nicknames over dark walls/foliage (`luma ~ 96..170`)
                        // still stand out sharply against pixels `v_step` above and below the letter stroke.
                        if can_v
                            && (!has_strip_occ
                                || (!is_excluded(fx, fy - v_step as i32) && !is_excluded(fx, fy + v_step as i32)))
                        {
                            let (ub, ug, ur) = strip.pixel_bgr(x as u32, y_u - v_step);
                            let (db, dg, dr) = strip.pixel_bgr(x as u32, y_u + v_step);
                            let bg_above = ((u16::from(ub) * 29 + u16::from(ug) * 150 + u16::from(ur) * 77) >> 8) as u8;
                            let bg_below = ((u16::from(db) * 29 + u16::from(dg) * 150 + u16::from(dr) * 77) >> 8) as u8;
                            let bright_text_tone = (min_c >= 96 && chroma <= 65) || (luma >= 104 && chroma <= 82);
                            if bright_text_tone
                                && luma >= bg_above.saturating_add(30)
                                && luma >= bg_below.saturating_add(30)
                            {
                                stroke_px += 1;
                                is_edge = true;
                            } else if bright_text_tone
                                && luma >= bg_above.saturating_add(24)
                                && luma >= bg_below.saturating_add(24)
                            {
                                is_edge = true;
                            } else if luma <= 155
                                && bg_above >= 135
                                && bg_below >= 135
                                && bg_above >= luma.saturating_add(22)
                                && bg_below >= luma.saturating_add(22)
                            {
                                // Dark drop-shadow stroke on sunlit desert/snow + ReShade backgrounds!
                                // Require genuinely bright backdrop (`>= 135`) so pitch-black Post-Match
                                // Scoreboard borders never spoof survivor nickname text edges!
                                is_edge = true;
                            }
                        }
                        if !is_edge
                            && can_adj
                            && luma >= 175
                            && chroma <= 80
                            && (!has_strip_occ || (!is_excluded(fx, fy - 1) && !is_excluded(fx, fy + 1)))
                        {
                            let (ub, ug, ur) = strip.pixel_bgr(x as u32, y_u - 1);
                            let (db, dg, dr) = strip.pixel_bgr(x as u32, y_u + 1);
                            let up_l = ((u16::from(ub) * 29 + u16::from(ug) * 150 + u16::from(ur) * 77) >> 8) as u8;
                            let dn_l = ((u16::from(db) * 29 + u16::from(dg) * 150 + u16::from(dr) * 77) >> 8) as u8;
                            if luma >= up_l.saturating_add(38) || luma >= dn_l.saturating_add(38) {
                                is_edge = true;
                            }
                        }
                        if is_edge {
                            text_edge_px += 1;
                        }
                    }
                }
                if has_strip_occ && total.saturating_sub(unmasked_px) * 4 >= total {
                    strip_meaningfully_occluded = true;
                }
                if unmasked_px * 4 < total {
                    occluded_name_strips += 1;
                    if slot_occluded[slot] || strip_meaningfully_occluded {
                        occluded_hud_slots += 1;
                    }
                    continue;
                }
                let denom = unmasked_px as f32;
                let frac = bright_px as f32 / denom;
                let gray_frac = (bright_px + gray_px) as f32 / denom;
                let stroke_frac = stroke_px as f32 / denom;
                let edge_frac = text_edge_px as f32 / denom;
                let dark_frac = dark_px as f32 / denom;
                let has_text_edges = (0.003..=0.38).contains(&edge_frac);
                if has_text_edges {
                    edge_names += 1;
                }
                // Reject flat sunlit desert sand/stone (`bright_px` with neither dark backdrop nor text edges).
                if ((0.004..=0.65).contains(&frac) && (dark_frac >= 0.06 || has_text_edges))
                    || (frac > 0.65 && (0.002..=0.45).contains(&dark_frac))
                {
                    bright_names += 1;
                }
                if (0.008..=0.55).contains(&gray_frac) && (0.14..=0.98).contains(&dark_frac) {
                    gray_names += 1;
                }
                if (0.0035..=0.35).contains(&stroke_frac) && dark_frac >= 0.16 {
                    stroke_names += 1;
                }
            }
            if slot_occluded[slot] || strip_meaningfully_occluded {
                occluded_hud_slots += 1;
            }
        }

        let any_glyph = statuses.iter().any(|&s| s != SurvivorHudStatus::Other);
        let occluded_names_hud = occluded_name_strips >= 2 && portrait_slots >= 3;
        // Require multi-slot or portrait-backed evidence so DBD lobby/Bloodweb/Scoreboard screens
        // (which can touch 1 strip or 2 low-contrast boxes) NEVER spoof a live match HUD!
        let hud_visible = any_glyph
            || bright_names >= 2
            || stroke_names >= 2
            || (portrait_slots >= 3 && (bright_names >= 1 || gray_names >= 1 || edge_names >= 2))
            || (gray_names >= 3 && edge_names >= 2)
            || occluded_names_hud;
        let strong_in_match_hud = any_glyph
            || (portrait_slots >= 3 && edge_names >= 2 && (bright_names >= 2 || gray_names >= 2 || stroke_names >= 2))
            || ((portrait_slots >= 2 || occluded_name_strips >= 2) && edge_names >= 3 && stroke_names >= 2)
            || (occluded_name_strips >= 3 && portrait_slots >= 4);
        let hud_occluded_inconclusive = !hud_visible && occluded_hud_slots >= 2;
        (
            statuses,
            scores,
            slot_occluded,
            hud_visible,
            strong_in_match_hud,
            edge_names,
            portrait_slots,
            hud_occluded_inconclusive,
        )
    }

    /// Auto-calibrates the live DBD HUD scale (`70..=100%`) when the user's configured
    /// `preferred_scale` truly misses the match HUD (e.g. player changed DBD HUD scale in-game).
    /// Requires multi-slot glyph or text-edge + portrait confirmation so bright maps (Dead Sands,
    /// Ormond, ReShade) can NEVER falsely shift a working 100% HUD down to 75%!
    #[cfg(test)]
    pub fn probe_alternate_hud_scale(
        &self,
        frame: &Frame,
        preferred_scale: i32,
    ) -> Option<(i32, [SurvivorHudStatus; 4], [f32; 4], bool)> {
        self.probe_alternate_hud_scale_masked(frame, preferred_scale, &[])
            .map(|(scale, st, sc, _occ, strong)| (scale, st, sc, strong))
    }

    pub fn probe_alternate_hud_scale_masked(
        &self,
        frame: &Frame,
        preferred_scale: i32,
        excluded_rects: &[(i32, i32, i32, i32)],
    ) -> Option<(i32, [SurvivorHudStatus; 4], [f32; 4], [bool; 4], bool)> {
        if !frame.is_valid() {
            return None;
        }
        // Never override a preferred scale that already matches >= 3 slots cleanly.
        // If preferred scale only has partial overlap (e.g. configured at 75% while live HUD is 100%,
        // where 75%'s nickname strip x=133 clips 100%'s bottom portraits), allow recovery ONLY when
        // an alternate scale beats preferred by a decisive margin across >= 3 confirmed slots!
        let (pref_st, pref_sc, _, _, pref_strong, pref_edges, pref_portraits, _) =
            self.scan_frame_metrics(frame, preferred_scale, excluded_rects, [false; 4]);
        let pref_glyphs = pref_st.iter().filter(|&&s| s != SurvivorHudStatus::Other).count();
        if pref_strong && (pref_glyphs >= 1 || (pref_edges == 4 && pref_portraits == 4)) {
            return None;
        }
        let pref_score_sum: f32 = pref_st
            .iter()
            .zip(pref_sc.iter())
            .filter_map(|(&s, &c)| (s != SurvivorHudStatus::Other).then_some(c))
            .sum();
        let pref_rank = pref_glyphs as f32 * 3.0
            + pref_score_sum
            + f32::from(pref_edges) * 0.6
            + f32::from(pref_portraits) * 0.35;
        const CANDIDATES: [i32; 7] = [100, 90, 80, 70, 95, 85, 75];
        let mut best: Option<(f32, i32, [SurvivorHudStatus; 4], [f32; 4], [bool; 4], bool)> = None;
        for scale in CANDIDATES {
            if (scale - preferred_scale).abs() <= 2 {
                continue;
            }
            let (st, sc, occ, vis, strong, edge_names, portrait_slots, _) =
                self.scan_frame_metrics(frame, scale, excluded_rects, [false; 4]);
            if !vis || !strong {
                continue;
            }
            let glyph_hits = st.iter().filter(|&&s| s != SurvivorHudStatus::Other).count();
            let confirmed = (glyph_hits >= 1 && (edge_names >= 1 || portrait_slots >= 2))
                || (edge_names == 4 && portrait_slots == 4)
                || (pref_edges < 2 && edge_names >= 3 && portrait_slots >= 3);
            if !confirmed {
                continue;
            }
            let score_sum: f32 = st
                .iter()
                .zip(sc.iter())
                .filter_map(|(&s, &c)| (s != SurvivorHudStatus::Other).then_some(c))
                .sum();
            let rank = glyph_hits as f32 * 3.0
                + score_sum
                + f32::from(edge_names) * 0.6
                + f32::from(portrait_slots) * 0.35;
            if rank < pref_rank + 0.9 {
                continue;
            }
            if best.as_ref().is_none_or(|b| rank > b.0) {
                best = Some((rank, scale, st, sc, occ, strong));
            }
        }
        best.map(|(_, scale, st, sc, occ, strong)| (scale, st, sc, occ, strong))
    }

    /// ReShade-resilient adaptive-luma fallback for tinted LUTs or lifted-gamma presets
    /// where `min(B,G,R)` fixed cuts `[195, 150, 110, 80]` miss white HUD status icons.
    fn classify_patch_view_reshade_fallback_masked(
        &self,
        patch: PatchView<'_>,
        allowed: Option<&[bool]>,
        primary_hint: bool,
    ) -> (SurvivorHudStatus, f32, f32) {
        let inside_mask = allowed.unwrap_or(&self.inside_circle);
        let mut luma_hist = [0u32; 256];
        let mut lumas = [0u8; PATCH_SIDE * PATCH_SIDE];
        let mut chromas = [0u8; PATCH_SIDE * PATCH_SIDE];
        let mut inside_cnt = 0u32;
        let mut chroma_sum = 0u32;
        let mut min_luma = 255u8;
        for (y, inside_row) in inside_mask.chunks_exact(PATCH_SIDE).enumerate() {
            let row = patch.row(y);
            let base = y * PATCH_SIDE;
            for (x, (pixel, &inside)) in row.chunks_exact(4).zip(inside_row.iter()).enumerate() {
                if !inside {
                    continue;
                }
                let i = base + x;
                let min_c = pixel[0].min(pixel[1]).min(pixel[2]);
                let max_c = pixel[0].max(pixel[1]).max(pixel[2]);
                let luma = ((u16::from(pixel[0]) * 29 + u16::from(pixel[1]) * 150 + u16::from(pixel[2]) * 77) >> 8) as u8;
                let ch = max_c - min_c;
                lumas[i] = luma;
                chromas[i] = ch;
                luma_hist[luma as usize] += 1;
                min_luma = min_luma.min(luma);
                chroma_sum += u32::from(ch);
                inside_cnt += 1;
            }
        }
        if inside_cnt < 100 {
            return (SurvivorHudStatus::Other, 0.0, 0.0);
        }
        // Compute p50/p75/p86/p93 (`hooked.png` covers ~4% of the circle, so p93 isolates thin hooks cleanly!).
        let mut p50 = 0u8;
        let mut p75 = 0u8;
        let mut p86 = 0u8;
        let mut p93 = 0u8;
        let mut acc = 0u32;
        let t50 = inside_cnt / 2;
        let t75 = (inside_cnt * 3) / 4;
        let t86 = (inside_cnt * 86) / 100;
        let t93 = (inside_cnt * 93) / 100;
        for (v, &c) in luma_hist.iter().enumerate() {
            let prev = acc;
            acc += c;
            if prev < t50 && acc >= t50 { p50 = v as u8; }
            if prev < t75 && acc >= t75 { p75 = v as u8; }
            if prev < t86 && acc >= t86 { p86 = v as u8; }
            if prev < t93 && acc >= t93 { p93 = v as u8; break; }
        }
        let mean_chroma = chroma_sum / inside_cnt;
        if (mean_chroma < 22 && p50 < 108 && p93 < p50.saturating_add(35))
            || (p93.saturating_sub(min_luma) <= 20 && p50 <= 115)
        {
            return (SurvivorHudStatus::Other, 0.0, 0.0);
        }
        // Fast-exit on normal untinted stock DBD portraits (`p50 < 108`, low tint, no primary glyph hint):
        // fixed `min(B,G,R)` cuts `[195, 150, 110, 80]` already cover all neutral white status icons!
        if !primary_hint && mean_chroma < 24 && p50 < 108 && min_luma < 42 {
            let mut hi_chroma = 0u32;
            let mut hi_cnt = 0u32;
            for (i, &inside) in inside_mask.iter().enumerate() {
                if inside && lumas[i] > p86 {
                    hi_chroma += u32::from(chromas[i]);
                    hi_cnt += 1;
                }
            }
            if hi_cnt == 0 || (hi_chroma / hi_cnt) < 30 {
                return (SurvivorHudStatus::Other, 0.0, 0.0);
            }
        }
        let cuts = [
            p93.max(p50.saturating_add(30)),
            p86.max(p50.saturating_add(24)),
            p75.max(p50.saturating_add(18)),
        ];
        let mut masks = [[0u128; PATCH_SIDE]; 3];
        for (y, inside_row) in inside_mask.chunks_exact(PATCH_SIDE).enumerate() {
            let base = y * PATCH_SIDE;
            for (x, &inside) in inside_row.iter().enumerate() {
                if !inside {
                    continue;
                }
                let l = lumas[base + x];
                if l > cuts[0] { masks[0][y] |= 1 << x; }
                if l > cuts[1] { masks[1][y] |= 1 << x; }
                if l > cuts[2] { masks[2][y] |= 1 << x; }
            }
        }
        let mut best_st = SurvivorHudStatus::Other;
        let mut best_accepted_sc = 0.0f32;
        let mut best_raw_sc = 0.0f32;
        let mut best_hooked_sc = 0.0f32;
        for (i, mask) in masks.iter().enumerate() {
            if (i > 0 && masks[i - 1] == *mask) || mask.iter().all(|&row| row == 0) {
                continue;
            }
            for (status, template) in &self.templates {
                let Some(template) = template else { continue };
                if let Some(binary) = &template.binary {
                    // ReShade fallback only accepts `>= 0.62` (non-Hooked) or `>= 0.48` (Hooked hold),
                    // so pruning below `0.45` is 100% exact for all callers and skips ~90% of windows!
                    // IMPORTANT: prune against `best_accepted_sc` (NEVER a rejected `Carried` score in 0.62..0.70!).
                    let floor = if *status == SurvivorHudStatus::Hooked {
                        best_hooked_sc.max(0.45)
                    } else {
                        best_accepted_sc.max(0.45)
                    };
                    let score = binary.best_score(mask, floor);
                    if *status == SurvivorHudStatus::Hooked {
                        best_hooked_sc = best_hooked_sc.max(score);
                    }
                    best_raw_sc = best_raw_sc.max(score);
                    if score >= (glyph_threshold_for(*status) + 0.04) && score > best_accepted_sc {
                        best_accepted_sc = score;
                        best_st = *status;
                    }
                }
            }
        }
        let best_sc = if best_st != SurvivorHudStatus::Other {
            best_accepted_sc
        } else {
            best_raw_sc
        };
        (best_st, best_sc, best_hooked_sc)
    }

    #[cfg(test)]
    pub(super) fn classify_patch(&self, patch: &Frame) -> (SurvivorHudStatus, f32) {
        let (st, sc, _) = self.classify_patch_masked(patch, None);
        (st, sc)
    }

    #[cfg(test)]
    pub(super) fn classify_patch_masked(&self, patch: &Frame, allowed: Option<&[bool]>) -> (SurvivorHudStatus, f32, f32) {
        self.classify_patch_masked_with_floor(patch, allowed, 0.0)
    }

    /// Classifies a normalized 88×88 portrait patch against the 4 HUD status templates.
    /// Production callers pass `min_floor = 0.27` (strictly below `primary_hint` 0.28/0.30,
    /// `HOOKED_HOLD_THRESHOLD` 0.48, and status thresholds 0.58/0.66) so `BinaryGlyph::best_score`
    /// prunes ~80% of impossible windows in O(1) without changing any classification outcome!
    #[cfg(test)]
    pub(super) fn classify_patch_masked_with_floor(
        &self,
        patch: &Frame,
        allowed: Option<&[bool]>,
        min_floor: f32,
    ) -> (SurvivorHudStatus, f32, f32) {
        with_normalized_patch(patch, |view| {
            self.classify_patch_view_masked_with_floor(view, allowed, min_floor)
        })
        .unwrap_or((SurvivorHudStatus::Other, 0.0, 0.0))
    }

    fn classify_patch_view_masked_with_floor(
        &self,
        patch: PatchView<'_>,
        allowed: Option<&[bool]>,
        min_floor: f32,
    ) -> (SurvivorHudStatus, f32, f32) {
        let inside_mask = allowed.unwrap_or(&self.inside_circle);
        let mut best_st = SurvivorHudStatus::Other;
        let mut best_accepted_sc = 0.0f32;
        let mut best_raw_sc = 0.0f32;
        let mut best_hooked_sc = 0.0f32;

        let mut masks = [[0u128; PATCH_SIDE]; GLYPH_WHITE_LEVELS.len()];
        for (y, inside) in inside_mask.chunks_exact(PATCH_SIDE).enumerate() {
            let row = patch.row(y);
            for (x, (pixel, &inside)) in row.chunks_exact(4).zip(inside).enumerate() {
                if !inside {
                    continue;
                }
                let white = pixel[0].min(pixel[1]).min(pixel[2]);
                for (&level, mask) in GLYPH_WHITE_LEVELS.iter().zip(&mut masks) {
                    if white > level {
                        mask[y] |= 1 << x;
                    }
                }
            }
        }

        for (i, mask) in masks.iter().enumerate() {
            if (i > 0 && masks[i - 1] == *mask) || mask.iter().all(|&row| row == 0) {
                continue;
            }

            let mut gray = None;
            for (status, template) in &self.templates {
                let Some(template) = template else { continue };
                let score = if let Some(binary) = &template.binary {
                    // Never prune against a rejected `Carried` score (`0.58..0.66`): only accepted
                    // matches raise the search floor for other glyphs!
                    let floor = if *status == SurvivorHudStatus::Hooked {
                        best_hooked_sc.max(min_floor)
                    } else {
                        best_accepted_sc.max(min_floor)
                    };
                    binary.best_score(mask, floor)
                } else {
                    let gray = gray.get_or_insert_with(|| {
                        let mut gray = GrayImage::new(PATCH_SIZE, PATCH_SIZE);
                        for (row, &bits) in gray.data.chunks_exact_mut(PATCH_SIDE).zip(mask) {
                            for (x, pixel) in row.iter_mut().enumerate() {
                                *pixel = if bits & (1 << x) == 0 { 0 } else { 255 };
                            }
                        }
                        gray
                    });
                    match_template_ncc(gray, &template.ncc, 1).0
                };
                if *status == SurvivorHudStatus::Hooked {
                    best_hooked_sc = best_hooked_sc.max(score);
                }
                best_raw_sc = best_raw_sc.max(score);
                if score >= glyph_threshold_for(*status) && score > best_accepted_sc {
                    best_accepted_sc = score;
                    best_st = *status;
                }
            }
        }

        let best_sc = if best_st != SurvivorHudStatus::Other {
            best_accepted_sc
        } else {
            best_raw_sc
        };
        (best_st, best_sc, best_hooked_sc)
    }
}

