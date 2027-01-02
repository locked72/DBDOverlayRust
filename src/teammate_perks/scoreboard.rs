use super::*;

const STRETCH_RATIOS: [f32; 5] = [4.0 / 3.0, 1.20, 10.0 / 9.0, 16.0 / 15.0, 64.0 / 45.0];

#[derive(Clone, Copy)]
pub(super) struct SlotCenter {
    pub(super) grid_x: i32,
    pub(super) grid_y: i32,
    pub(super) best_x: i32,
    pub(super) best_y: i32,
}

struct ScoreboardGridMeta {
    half_x: i32,
    half_y: i32,
    row_slots: Vec<[SlotCenter; 4]>,
    own_slots: Option<[SlotCenter; 4]>,
}

#[derive(Clone, Copy)]
struct FitCandidate {
    ui_sx: f32,
    ui_sy: f32,
    tx: f32,
    ty: f32,
    quality: f32,
    sym: f32,
    perk_count: usize,
    row_is_own: [bool; 4],
}

#[derive(Clone, Copy)]
struct CoarseFit {
    ui_sx: f32,
    ui_sy: f32,
    tx: f32,
    ty: f32,
    perk_count: usize,
    score: f32,
    row_is_own: [bool; 4],
}

struct FitEval {
    perk_count: usize,
    rows_with_perks: usize,
    good_bands: usize,
    total_score: f32,
    row_is_own: [bool; 4],
    slot_scores: [f32; 16],
}

impl FitEval {
    fn is_valid(&self) -> bool {
        (self.perk_count >= 4 && self.rows_with_perks >= 2 && self.good_bands >= 2)
            || (self.perk_count > 0
                && self.good_bands == 4
                && self.row_is_own.iter().filter(|&&b| b).count() == 1)
    }
}

pub(super) fn recenter_search_radius(half_x: i32, half_y: i32, res_scale: f32) -> i32 {
    let max_r = (4.0 * res_scale.max(0.75)).round().clamp(3.0, 8.0);
    (half_x.min(half_y) as f32 * 0.115).round().clamp(2.0, max_r) as i32
}

pub(super) fn recenter_perk_slot(
    frame: &Frame,
    cx: i32,
    cy: i32,
    half_x: i32,
    half_y: i32,
    search_r: i32,
    res_scale: f32,
) -> (i32, i32) {
    let prior_step = 2.5 / res_scale.max(0.75);
    // Largest even radius <= search_r keeps coarse offsets symmetric around (0, 0) while
    // guaranteeing every offset in [-search_r..=search_r]^2 lies within ±1px of a coarse probe.
    let coarse_r = (search_r / 2) * 2;
    let mut peak = (0i32, 0i32);
    let mut best_sym = perk_center_symmetry_score_aniso(frame, cx, cy, half_x, half_y);
    for dy in (-coarse_r..=coarse_r).step_by(2) {
        for dx in (-coarse_r..=coarse_r).step_by(2) {
            if dx == 0 && dy == 0 {
                continue;
            }
            let sym = perk_center_symmetry_score_aniso(frame, cx + dx, cy + dy, half_x, half_y)
                - prior_step * (dx.abs() + dy.abs()) as f32;
            if sym > best_sym {
                best_sym = sym;
                peak = (dx, dy);
            }
        }
    }
    let (pdx, pdy) = peak;
    for ny in (pdy - 1).max(-search_r)..=(pdy + 1).min(search_r) {
        for nx in (pdx - 1).max(-search_r)..=(pdx + 1).min(search_r) {
            if nx == pdx && ny == pdy {
                continue;
            }
            let sym = perk_center_symmetry_score_aniso(frame, cx + nx, cy + ny, half_x, half_y)
                - prior_step * (nx.abs() + ny.abs()) as f32;
            if sym > best_sym {
                best_sym = sym;
                peak = (nx, ny);
            }
        }
    }
    peak
}

fn push_aniso_pair(pairs: &mut Vec<(f32, f32)>, sx: f32, sy: f32) {
    if (sx - sy).abs() >= 0.03
        && (0.65..=1.20).contains(&sx)
        && (0.46..=1.45).contains(&sy)
        && !pairs
            .iter()
            .any(|&(ex, ey)| (ex - sx).abs() < 0.015 && (ey - sy).abs() < 0.015)
    {
        pairs.push((sx, sy));
    }
}

fn failed_analysis(
    frame: &Frame,
    ui_scale_pct: i32,
    fitted_scale: Option<f32>,
    read_ms: u64,
    failure: TabOutcome,
    confirmed_killer_scoreboard: bool,
) -> (TabReadAnalysis, Option<ScoreboardGridMeta>) {
    (
        TabReadAnalysis {
            frame_w: frame.width,
            frame_h: frame.height,
            ui_scale_pct,
            fitted_scale,
            read_perks: 0,
            read_ms,
            rows: Vec::new(),
            own_row: None,
            failure: Some(failure),
            confirmed_killer_scoreboard,
        },
        None,
    )
}

pub(super) fn resolve_row_tiles_in_frame(
    frame: &Frame,
    tiles: &mut [Option<CapturedTile>; 4],
    slots: &[SlotCenter; 4],
    half_x: i32,
    half_y: i32,
) {
    for (tile, slot) in tiles.iter_mut().zip(slots.iter()) {
        let had_tile = tile.is_some();
        let mut resolved = tile.as_ref().and_then(|raw| {
            crate::perk_artwork::resolve_in_frame(raw, |dx, dy| {
                capture_diamond_tile_aniso(frame, slot.best_x + dx, slot.best_y + dy, half_x, half_y)
            })
        });
        if had_tile && resolved.is_none() && (slot.best_x != slot.grid_x || slot.best_y != slot.grid_y) {
            if let Some(grid_tile) =
                capture_diamond_tile_aniso(frame, slot.grid_x, slot.grid_y, half_x, half_y)
            {
                resolved = crate::perk_artwork::resolve_in_frame(&grid_tile, |dx, dy| {
                    capture_diamond_tile_aniso(
                        frame,
                        slot.grid_x + dx,
                        slot.grid_y + dy,
                        half_x,
                        half_y,
                    )
                });
            }
        }
        // Locked scoreboard fallback: if `perk_diamond_score` skipped a valid perk (e.g. bright
        // backdrop or translucent perk over a red aura/hook-bubble/Borgo lighting) OR an off-center
        // pre-crop missed `resolve_in_frame`, verify the locked grid cell (plus unconditional
        // deduplicated 8-direction shifts around `grid`, and `peak` shifts when `peak_score >= 0.45`)
        // with `resolve_strict`, requiring independent diamond-border geometry on heavily red cells.
        if resolved.is_none() {
            let grid_kind = classify_locked_slot(frame, slot.grid_x, slot.grid_y, half_x, half_y);
            let grid_ok = grid_kind != LockedSlotKind::FlatEmpty;
            let peak_diff = slot.best_x != slot.grid_x || slot.best_y != slot.grid_y;
            let peak_kind = if peak_diff {
                classify_locked_slot(frame, slot.best_x, slot.best_y, half_x, half_y)
            } else {
                LockedSlotKind::FlatEmpty
            };
            let peak_ok = peak_kind != LockedSlotKind::FlatEmpty;
            let mut peak_score = 0.0f32;
            let mut tried = [(0i32, 0i32); 18];
            let mut tried_len = 0usize;
            let mut mark_tried = |pt: (i32, i32)| -> bool {
                if tried[..tried_len].contains(&pt) {
                    return false;
                }
                if tried_len < tried.len() {
                    tried[tried_len] = pt;
                    tried_len += 1;
                }
                true
            };
            let eval_locked_pt = |pt: (i32, i32), kind: LockedSlotKind| -> (Option<CapturedTile>, f32) {
                let red = kind == LockedSlotKind::RedContaminated;
                if red && !red_slot_has_diamond_border(frame, pt.0, pt.1, half_x, half_y) {
                    return (None, 0.0);
                }
                capture_diamond_tile_aniso(frame, pt.0, pt.1, half_x, half_y).map_or(
                    (None, 0.0),
                    |tile| crate::perk_artwork::resolve_strict_with_score(&tile, red),
                )
            };
            if grid_ok && mark_tried((slot.grid_x, slot.grid_y)) {
                resolved = eval_locked_pt((slot.grid_x, slot.grid_y), grid_kind).0;
            }
            if resolved.is_none() && peak_ok && mark_tried((slot.best_x, slot.best_y)) {
                let (hit, sc) = eval_locked_pt((slot.best_x, slot.best_y), peak_kind);
                resolved = hit;
                peak_score = sc;
            }
            // Probe all 8 `±step` grid shifts unconditionally for non-flat locked cells so 720p /
            // 70–85% UI shifted perks (scoring ~0.50 at center) always recover; shift `peak`
            // additionally only when `peak != grid` already scored `>= 0.45`.
            let anchors = [
                grid_ok.then_some((slot.grid_x, slot.grid_y)),
                (peak_ok && peak_score >= 0.45).then_some((slot.best_x, slot.best_y)),
            ];
            if resolved.is_none() && anchors.iter().any(Option::is_some) {
                let step_x = (half_x / 14).max(1);
                let step_y = (half_y / 14).max(1);
                let shifts = [
                    (0, -step_y),
                    (0, step_y),
                    (-step_x, 0),
                    (step_x, 0),
                    (-step_x, -step_y),
                    (step_x, -step_y),
                    (-step_x, step_y),
                    (step_x, step_y),
                ];
                'shift_search: for (ax, ay) in anchors.into_iter().flatten() {
                    for (dx, dy) in shifts {
                        let pt = (ax + dx, ay + dy);
                        if !mark_tried(pt) {
                            continue;
                        }
                        let pt_kind = classify_locked_slot(frame, pt.0, pt.1, half_x, half_y);
                        if pt_kind == LockedSlotKind::FlatEmpty {
                            continue;
                        }
                        if let (Some(hit), _) = eval_locked_pt(pt, pt_kind) {
                            resolved = Some(hit);
                            break 'shift_search;
                        }
                    }
                }
            }
        }
        *tile = resolved;
    }
}

pub fn analyze_tab_for_overlay(frame: &Frame, ui_scale_pct: i32) -> TabReadAnalysis {
    let (mut analysis, grid_meta) = analyze_tab_scoreboard_with_grid(frame, ui_scale_pct);
    if let Some(meta) = grid_meta {
        for (row, slots) in analysis.rows.iter_mut().zip(meta.row_slots.iter()) {
            resolve_row_tiles_in_frame(frame, &mut row.tiles, slots, meta.half_x, meta.half_y);
        }
        if let (Some(own), Some(own_slots)) = (analysis.own_row.as_mut(), meta.own_slots.as_ref()) {
            resolve_row_tiles_in_frame(frame, &mut own.tiles, own_slots, meta.half_x, meta.half_y);
        }
    } else {
        for row in &mut analysis.rows {
            for tile in &mut row.tiles {
                *tile = tile.as_ref().and_then(crate::perk_artwork::resolve);
            }
        }
        if let Some(own) = analysis.own_row.as_mut() {
            for tile in &mut own.tiles {
                *tile = tile.as_ref().and_then(crate::perk_artwork::resolve);
            }
        }
    }
    analysis.read_perks = analysis
        .rows
        .iter()
        .flat_map(|row| row.tiles.iter().flatten())
        .count();
    if analysis.read_perks > 0 && analysis.failure == Some(TabOutcome::ZeroPerkTiles) {
        analysis.failure = None;
    } else if analysis.read_perks == 0 && analysis.failure.is_none() {
        analysis.failure = Some(TabOutcome::ZeroPerkTiles);
    }
    analysis
}

#[cfg(test)]
pub fn analyze_tab_scoreboard(frame: &Frame, ui_scale_pct: i32) -> TabReadAnalysis {
    analyze_tab_scoreboard_with_grid(frame, ui_scale_pct).0
}

struct ScoreboardFitter<'a> {
    frame: &'a Frame,
    aspect: f32,
    res_scale: f32,
    tab_origin: f32,
    letterbox: f32,
    pref_s: f32,
    scale_candidates: Vec<f32>,
    saw_killer_band: bool,
    max_good_bands: usize,
    max_slate_bands: usize,
    killer_probe_cand: Option<(f32, f32, f32, usize)>,
}

impl<'a> ScoreboardFitter<'a> {
    fn new(frame: &'a Frame, ui_scale_pct: i32) -> Self {
        // Support both 16:9 / 21:9 ultrawide (pillarboxed) AND <16:9 (16:10 / 4:3 width-constrained).
        let aspect = frame.width as f32 / frame.height.max(1) as f32;
        let (res_scale, tab_origin) = if aspect >= TAB_ASPECT - 0.01 {
            let rs = frame.height as f32 / REF_H;
            (rs, (frame.width as f32 - frame.height as f32 * TAB_ASPECT) * 0.5)
        } else {
            let rs = frame.width as f32 / (REF_H * TAB_ASPECT);
            (rs, 0.0)
        };
        let letterbox = (frame.height as f32 / res_scale - REF_H) * 0.5;

        // Try user's configured UI scale first, then common DBD UI scales (deduplicated).
        let pref_s = (ui_scale_pct as f32 / 100.0).clamp(0.70, 1.05);
        let raw_scales = [pref_s, 1.0, 0.90, 0.85, 0.80, 0.75, 0.70, 0.95, 1.05];
        let mut scale_candidates: Vec<f32> = Vec::with_capacity(raw_scales.len());
        for s in raw_scales {
            if !scale_candidates.iter().any(|&ex| (ex - s).abs() < 0.015) {
                scale_candidates.push(s);
            }
        }

        Self {
            frame,
            aspect,
            res_scale,
            tab_origin,
            letterbox,
            pref_s,
            scale_candidates,
            saw_killer_band: false,
            max_good_bands: 0,
            max_slate_bands: 0,
            killer_probe_cand: None,
        }
    }

    #[inline]
    fn tab_pt(&self, ui_sx: f32, ui_sy: f32, tx: f32, ty: f32, x: f32, y: f32) -> (i32, i32) {
        let sx = 960.0 + ui_sx * (x - 960.0) + tx;
        let sy = ui_sy * y + ty;
        (
            (self.tab_origin + sx * self.res_scale).round() as i32,
            (sy * self.res_scale).round() as i32,
        )
    }

    #[inline]
    fn perk_half(&self, ui_sx: f32, ui_sy: f32) -> (i32, i32) {
        let half_x = (TAB_PERK_HALF * ui_sx * self.res_scale).round().max(10.0) as i32;
        let half_y = (TAB_PERK_HALF * ui_sy * self.res_scale).round().max(10.0) as i32;
        (half_x, half_y)
    }

    fn is_killer_scoreboard_at(&self, ui_sx: f32, ui_sy: f32, tx: f32, ty: f32) -> bool {
        let (half_x, half_y) = self.perk_half(ui_sx, ui_sy);
        let pr = ((TAB_PORTRAIT_R * ui_sx.max(ui_sy) * self.res_scale).round() as i32 + 4).max(10);
        for &kry in &TAB_KILLER_ROWS_Y {
            let (bx0, by0) = self.tab_pt(ui_sx, ui_sy, tx, ty, TAB_BAND_X[0], kry + TAB_BAND_DY[0]);
            let (bx1, by1) = self.tab_pt(ui_sx, ui_sy, tx, ty, TAB_BAND_X[1], kry + TAB_BAND_DY[1]);
            let (pcx, pcy) = self.tab_pt(ui_sx, ui_sy, tx, ty, TAB_PORTRAIT_X, kry + TAB_PORTRAIT_DY);
            let (_, gold_f, red_f, _) = band_colours_excluding_portrait(
                self.frame,
                bx0,
                by0,
                bx1 - bx0,
                by1 - by0,
                pcx,
                pcy,
                pr,
            );
            // Under Protanopia/Deuteranopia the crimson Killer row shifts to olive/gold; since
            // this probe only runs when all 4 survivor rows have 0 perks & 0 gold rows, either
            // crimson or gold on row 4 paired with a Killer perk diamond confirms a Killer Tab.
            if (red_f > 0.24 || gold_f > 0.24)
                && TAB_PERK_X.iter().any(|&px| {
                    let (cx, cy) = self.tab_pt(ui_sx, ui_sy, tx, ty, px, kry);
                    perk_diamond_score_aniso(self.frame, cx, cy, half_x, half_y, 2) > 0.0
                })
            {
                return true;
            }
        }
        false
    }

    fn eval_fit_aniso(&mut self, ui_sx: f32, ui_sy: f32, tx: f32, ty: f32, min_step: usize) -> FitEval {
        let (half_x, half_y) = self.perk_half(ui_sx, ui_sy);
        let mut perk_count = 0usize;
        let mut rows_with_perks = 0usize;
        let mut good_bands = 0usize;
        let mut total_score = 0.0f32;
        let mut row_is_own = [false; 4];
        let mut slate_bands = 0usize;
        let mut gold = [0.0f32; 4];
        let mut blue = [0.0f32; 4];
        let mut red = [0.0f32; 4];
        let mut slate = [0.0f32; 4];
        let mut slot_scores = [0.0f32; 16];

        let pr = ((TAB_PORTRAIT_R * ui_sx.max(ui_sy) * self.res_scale).round() as i32 + 4).max(10);
        for (ri, &ry) in TAB_ROWS_Y.iter().enumerate() {
            let (bx0, by0) = self.tab_pt(ui_sx, ui_sy, tx, ty, TAB_BAND_X[0], ry + TAB_BAND_DY[0]);
            let (bx1, by1) = self.tab_pt(ui_sx, ui_sy, tx, ty, TAB_BAND_X[1], ry + TAB_BAND_DY[1]);
            let (pcx, pcy) = self.tab_pt(ui_sx, ui_sy, tx, ty, TAB_PORTRAIT_X, ry + TAB_PORTRAIT_DY);
            let (blue_f, gold_f, red_f, slate_f) = band_colours_excluding_portrait(
                self.frame,
                bx0,
                by0,
                bx1 - bx0,
                by1 - by0,
                pcx,
                pcy,
                pr,
            );
            // Strictly reject red Killer row so Killer perks are NEVER captured!
            // With circular portrait pixels excluded, red survivor outfits cannot trigger false rejections.
            if red_f > 0.24 {
                self.saw_killer_band = true;
                return FitEval {
                    perk_count: 0,
                    rows_with_perks: 0,
                    good_bands: 0,
                    total_score: 0.0,
                    row_is_own: [false; 4],
                    slot_scores,
                };
            }
            if blue_f >= 0.22 || gold_f >= 0.20 {
                good_bands += 1;
            }
            if gold_f > blue_f && gold_f >= 0.20 {
                row_is_own[ri] = true;
            }
            gold[ri] = gold_f;
            blue[ri] = blue_f;
            red[ri] = red_f;
            slate[ri] = slate_f;
            slate_bands += usize::from(slate_f >= 0.42);
            // Exact early-exit after row 2: even if row 3 is both good and slate, `good_bands`
            // can reach at most 1 (<2) and `slate_bands` at most 2 (<3), so no fit is possible.
            if ri == 2 && good_bands == 0 && slate_bands < 2 && self.saw_killer_band {
                return FitEval {
                    perk_count: 0,
                    rows_with_perks: 0,
                    good_bands: 0,
                    total_score: 0.0,
                    row_is_own,
                    slot_scores,
                };
            }
        }
        // Under warm ReShade / sunlit sand bleeding through translucent Tab rows, 2 rows can pass `gold >= 0.20`.
        // Recover the single true local-player row by highest `gold - blue` margin.
        if row_is_own.iter().filter(|&&o| o).count() != 1 {
            let margins: [f32; 4] = std::array::from_fn(|i| gold[i] - blue[i]);
            if let Some((best_i, &best_m)) = margins
                .iter()
                .enumerate()
                .max_by(|a, b| a.1.total_cmp(b.1))
            {
                let second_m = margins
                    .iter()
                    .enumerate()
                    .filter(|&(i, _)| i != best_i)
                    .map(|(_, &m)| m)
                    .fold(f32::NEG_INFINITY, f32::max);
                if gold[best_i] >= 0.18 && best_m - second_m >= 0.14 {
                    row_is_own = std::array::from_fn(|i| i == best_i);
                }
            }
        }
        self.max_good_bands = self.max_good_bands.max(good_bands);
        self.max_slate_bands = self.max_slate_bands.max(slate_bands);
        // Some scenes tint the translucent non-local rows grey instead of blue.
        // Fall back only when a distinct gold row and the perk grid support the fit.
        let muted_own = if slate_bands >= 3
            && (good_bands < 2 || row_is_own.iter().filter(|&&own| own).count() != 1)
        {
            (0..4).find(|&i| gold[i] >= 0.45 && (0..4).all(|j| i == j || gold[i] - gold[j] >= 0.25))
        } else {
            None
        };
        // Colorblind (Tritanopia) & cool LUT fallback: 3 teammate rows stay strongly blue while
        // the gold local row shifts to neutral rose/tan (`blue == 0, slate >= 0.42`).
        let non_blue_own = if row_is_own.iter().filter(|&&own| own).count() == 0 && good_bands >= 3 {
            let (min_i, &min_b) = blue
                .iter()
                .enumerate()
                .min_by(|a, b| a.1.total_cmp(b.1))
                .unwrap();
            let second_min_b = blue
                .iter()
                .enumerate()
                .filter(|&(i, _)| i != min_i)
                .map(|(_, &b)| b)
                .fold(f32::INFINITY, f32::min);
            (second_min_b >= 0.30
                && second_min_b - min_b >= 0.28
                && red[min_i] < 0.15
                && slate[min_i] >= 0.42)
                .then_some(min_i)
        } else {
            None
        };
        if good_bands < 2 && muted_own.is_none() {
            return FitEval {
                perk_count: 0,
                rows_with_perks: 0,
                good_bands,
                total_score: 0.0,
                row_is_own,
                slot_scores,
            };
        }
        for (ri, &ry) in TAB_ROWS_Y.iter().enumerate() {
            let mut row_perks = 0usize;
            for (pi, &px) in TAB_PERK_X.iter().enumerate() {
                let (cx, cy) = self.tab_pt(ui_sx, ui_sy, tx, ty, px, ry);
                let sc = perk_diamond_score_aniso(self.frame, cx, cy, half_x, half_y, min_step);
                slot_scores[ri * 4 + pi] = sc;
                if sc > 0.0 {
                    row_perks += 1;
                    perk_count += 1;
                    total_score += sc;
                }
            }
            if row_perks > 0 {
                rows_with_perks += 1;
            }
        }
        if let Some(own) = muted_own.filter(|_| perk_count >= 6 && rows_with_perks >= 2) {
            row_is_own = std::array::from_fn(|i| i == own);
            good_bands = good_bands.max(3);
        } else if let Some(own) = non_blue_own.filter(|_| perk_count >= 6 && rows_with_perks >= 2) {
            row_is_own = std::array::from_fn(|i| i == own);
            good_bands = good_bands.max(4);
        }
        FitEval {
            perk_count,
            rows_with_perks,
            good_bands,
            total_score,
            row_is_own,
            slot_scores,
        }
    }

    // Score a candidate `(ui_sx, ui_sy, tx, ty)` by BOTH perk diamond quality AND background-invariant
    // 4-edge dark diamond frame alignment.
    fn eval_aligned_aniso(&mut self, ui_sx: f32, ui_sy: f32, tx: f32, ty: f32) -> Option<FitCandidate> {
        let eval = self.eval_fit_aniso(ui_sx, ui_sy, tx, ty, 1);
        if !eval.is_valid() {
            return None;
        }
        let (half_x, half_y) = self.perk_half(ui_sx, ui_sy);
        let mut sym_sum = 0.0f32;
        let sample_all = eval.perk_count < 4;
        for (ri, &ry) in TAB_ROWS_Y.iter().enumerate() {
            for (pi, &px) in TAB_PERK_X.iter().enumerate() {
                // Sample 8 spread slots (all 4 outer corners + 4 inner diagonals) when full grid is present.
                if !sample_all
                    && !(((ri == 0 || ri == 3) && (pi == 0 || pi == 3))
                        || ((ri == 1 || ri == 2) && (pi == 1 || pi == 2)))
                {
                    continue;
                }
                if eval.slot_scores[ri * 4 + pi] > 0.0 {
                    let (cx, cy) = self.tab_pt(ui_sx, ui_sy, tx, ty, px, ry);
                    let sym = perk_center_symmetry_score_aniso(self.frame, cx, cy, half_x, half_y);
                    if sym.is_finite() {
                        sym_sum += sym.clamp(-20.0, 200.0);
                    }
                }
            }
        }
        // Divide by a fixed denominator (never by sample count), so hitting 1 corner at a wrong
        // scale can never outscore hitting all 8 grid slots cleanly at the true scale.
        let sym_term = if sample_all { sym_sum / 16.0 } else { sym_sum / 8.0 };
        let band_bonus = eval.good_bands as f32 * 0.35;
        let iso = (ui_sx - ui_sy).abs() < 0.005;
        let pref_bonus = if iso && eval.perk_count < 4 && (ui_sx - self.pref_s).abs() < 0.015 {
            15.0
        } else {
            0.0
        };
        Some(FitCandidate {
            ui_sx,
            ui_sy,
            tx,
            ty,
            quality: eval.total_score * 4.0 + sym_term + band_bonus + pref_bonus,
            sym: sym_term,
            perk_count: eval.perk_count,
            row_is_own: eval.row_is_own,
        })
    }

    fn refine_translation(
        &mut self,
        ui_sx: f32,
        ui_sy: f32,
        base_tx: f32,
        base_ty: f32,
        coarse_offsets: &[f32],
    ) -> Option<FitCandidate> {
        let mut best: Option<FitCandidate> = None;
        for &dtx in coarse_offsets {
            for &dty in coarse_offsets {
                if let Some(cand) = self.eval_aligned_aniso(ui_sx, ui_sy, base_tx + dtx, base_ty + dty) {
                    if best.is_none_or(|b| cand.quality > b.quality) {
                        best = Some(cand);
                    }
                }
            }
        }
        let mut best = best?;
        let (mid_tx, mid_ty) = (best.tx, best.ty);
        for dtx in [-2.0f32, 0.0, 2.0] {
            for dty in [-2.0f32, 0.0, 2.0] {
                if dtx == 0.0 && dty == 0.0 {
                    continue;
                }
                if let Some(cand) = self.eval_aligned_aniso(ui_sx, ui_sy, mid_tx + dtx, mid_ty + dty) {
                    if cand.quality > best.quality {
                        best = cand;
                    }
                }
            }
        }
        Some(best)
    }

    /// Fast-path lock: probes configured `pref_s` (and 1.00) at canonical centered/top offsets first.
    /// Requires >= 12 perks across >= 3 rows, symmetry >= 60, a unique own row, and a strict local
    /// peak against neighboring UI scales & stretched aspect ratios so mismatched scales never bypass
    /// multi-scale / anisotropic refinement.
    fn fast_lock(&mut self) -> Result<Option<FitCandidate>, (TabOutcome, Option<f32>)> {
        let mut fast_scales = vec![self.pref_s];
        if (self.pref_s - 1.0).abs() >= 0.015 {
            fast_scales.push(1.0);
        }
        for ui_s in fast_scales {
            let base_ty = 540.0 * (1.0 - ui_s);
            let mut init_tys = vec![base_ty + self.letterbox.max(0.0)];
            if self.letterbox > 1.0 {
                init_tys.push(base_ty);
            }
            for init_ty in init_tys {
                let eval = self.eval_fit_aniso(ui_s, ui_s, 0.0, init_ty, 2);
                if eval.perk_count == 0
                    && eval.good_bands >= 3
                    && eval.row_is_own == [false; 4]
                    && self.is_killer_scoreboard_at(ui_s, ui_s, 0.0, init_ty)
                {
                    return Err((TabOutcome::KillerBandRejected, Some(ui_s)));
                }
                if eval.perk_count >= 12
                    && eval.rows_with_perks >= 3
                    && eval.good_bands >= 3
                    && eval.row_is_own.iter().filter(|&&b| b).count() == 1
                {
                    if let Some(local) = self.refine_translation(ui_s, ui_s, 0.0, init_ty, &[-6.0, 0.0, 6.0]) {
                        if local.perk_count >= 12
                            && local.sym >= 60.0
                            && local.row_is_own.iter().filter(|&&b| b).count() == 1
                            && self.fast_lock_is_local_peak(local)
                        {
                            return Ok(Some(local));
                        }
                    }
                }
            }
        }
        Ok(None)
    }

    fn fast_lock_is_local_peak(&mut self, local: FitCandidate) -> bool {
        let ls = local.ui_sx;
        for ds in [-0.05f32, -0.02, 0.02, 0.05] {
            let ns = ls + ds;
            if !(0.68..=1.06).contains(&ns) {
                continue;
            }
            let ntx = local.tx + 135.0 * (ns - ls);
            let nty = local.ty + 425.0 * (ls - ns);
            if self
                .eval_aligned_aniso(ns, ns, ntx, nty)
                .is_some_and(|n| n.quality > local.quality)
            {
                return false;
            }
        }
        let (ax, ay) = if ls <= 0.95 {
            ((ls * (10.0 / 9.0)).min(1.05), ls)
        } else {
            (ls, (ls * 0.90).max(0.68))
        };
        let ntx = local.tx + 135.0 * (ax - ls);
        let nty = local.ty + 425.0 * (ls - ay);
        if self
            .eval_aligned_aniso(ax, ay, ntx, nty)
            .is_some_and(|n| n.quality > local.quality)
        {
            return false;
        }
        if self.aspect < TAB_ASPECT - 0.02 {
            let v_stretch = (self.frame.height as f32 / (self.res_scale * REF_H)).clamp(1.02, 1.45);
            let ay = ls * v_stretch;
            let nty = local.ty + 425.0 * (ls - ay);
            if self
                .eval_aligned_aniso(ls, ay, local.tx, nty)
                .is_some_and(|n| n.quality > local.quality)
            {
                return false;
            }
        }
        true
    }

    /// Stage 1: Coarse 2D grid search across ALL candidate UI scales.
    fn coarse_isotropic_search(&mut self) -> Vec<CoarseFit> {
        let mut scale_fits: Vec<CoarseFit> = Vec::new();
        let scales = self.scale_candidates.clone();
        for ui_s in scales {
            let base_ty = 540.0 * (1.0 - ui_s);
            let mut y_shifts = if (ui_s - 1.0).abs() < 0.015 {
                vec![0.0f32, -16.0, 16.0, -32.0, 32.0, -48.0, 48.0]
            } else {
                let mut v = vec![
                    base_ty,
                    base_ty - 20.0,
                    base_ty + 20.0,
                    base_ty - 40.0,
                    base_ty + 40.0,
                    base_ty * 0.5,
                    0.0,
                ];
                v.dedup_by(|a, b| (*a - *b).abs() < 4.0);
                v
            };
            if self.letterbox > 1.0 {
                let top_aligned = y_shifts.clone();
                for shift in &mut y_shifts {
                    *shift += self.letterbox;
                }
                y_shifts.extend(top_aligned);
            }
            let x_shifts = [0.0f32, -20.0, 20.0, -42.0, 42.0];
            let mut best_for_scale: Option<CoarseFit> = None;
            for &tx in &x_shifts {
                for &ty in &y_shifts {
                    let eval = self.eval_fit_aniso(ui_s, ui_s, tx, ty, 2);
                    if eval.perk_count == 0
                        && eval.good_bands >= 3
                        && eval.row_is_own == [false; 4]
                        && self.killer_probe_cand.is_none_or(|(_, _, _, gb)| eval.good_bands > gb)
                    {
                        self.killer_probe_cand = Some((ui_s, tx, ty, eval.good_bands));
                    }
                    if eval.is_valid()
                        && best_for_scale.is_none_or(|b| {
                            eval.total_score > b.score
                                || (eval.total_score == b.score && eval.perk_count > b.perk_count)
                        })
                    {
                        best_for_scale = Some(CoarseFit {
                            ui_sx: ui_s,
                            ui_sy: ui_s,
                            tx,
                            ty,
                            perk_count: eval.perk_count,
                            score: eval.total_score,
                            row_is_own: eval.row_is_own,
                        });
                    }
                }
            }
            if let Some(fit) = best_for_scale {
                scale_fits.push(fit);
            }
        }
        scale_fits
    }

    /// Stage 2A + 2B: Coarse-then-fine `(tx, ty)` refinement across top 3 isotropic candidates,
    /// followed by fine ±4% joint scale refinement when enough perks constrain the grid.
    fn refine_isotropic(&mut self, mut scale_fits: Vec<CoarseFit>) -> FitCandidate {
        let pref_s = self.pref_s;
        scale_fits.sort_by(|a, b| {
            let a_pref = a.perk_count < 4 && (a.ui_sx - pref_s).abs() < 0.015;
            let b_pref = b.perk_count < 4 && (b.ui_sx - pref_s).abs() < 0.015;
            b_pref
                .cmp(&a_pref)
                .then_with(|| b.score.total_cmp(&a.score))
                .then_with(|| b.perk_count.cmp(&a.perk_count))
        });
        scale_fits.truncate(3);

        let mut best = FitCandidate {
            ui_sx: scale_fits[0].ui_sx,
            ui_sy: scale_fits[0].ui_sy,
            tx: scale_fits[0].tx,
            ty: scale_fits[0].ty,
            quality: f32::NEG_INFINITY,
            sym: f32::NEG_INFINITY,
            perk_count: scale_fits[0].perk_count,
            row_is_own: scale_fits[0].row_is_own,
        };
        for cand in &scale_fits {
            if let Some(refined) = self.refine_translation(
                cand.ui_sx,
                cand.ui_sy,
                cand.tx,
                cand.ty,
                &[-12.0, -6.0, 0.0, 6.0, 12.0],
            ) {
                if refined.quality > best.quality {
                    best = refined;
                }
            }
        }

        // Stage 2B: Fine joint scale refinement (±4% in 1% steps) requiring >4% gain to deviate
        // from a canonical 5% UI scale so exact 100% stays 1.00.
        if best.perk_count >= 4 {
            let anchor_s = best.ui_sx;
            let anchor_tx = best.tx;
            let anchor_ty = best.ty;
            let canonical_q = best.quality;
            for ds_pct in -4i32..=4 {
                if ds_pct == 0 {
                    continue;
                }
                let cand_s = ((anchor_s * 100.0).round() as i32 + ds_pct) as f32 / 100.0;
                if !(0.68..=1.06).contains(&cand_s) {
                    continue;
                }
                let comp_tx = anchor_tx + 135.0 * (cand_s - anchor_s);
                let comp_ty = anchor_ty + 425.0 * (anchor_s - cand_s);
                for dty in [-3.0f32, 0.0, 3.0] {
                    for dtx in [-2.0f32, 0.0, 2.0] {
                        if let Some(cand) = self.eval_aligned_aniso(cand_s, cand_s, comp_tx + dtx, comp_ty + dty) {
                            let threshold = if ((cand_s * 20.0).round() - cand_s * 20.0).abs() < 0.01 {
                                best.quality
                            } else {
                                best.quality.max(canonical_q * 1.04)
                            };
                            if cand.quality > threshold {
                                best = cand;
                            }
                        }
                    }
                }
            }
        }
        best
    }

    /// Fallback stretched search when isotropic Stage 1 found zero fits (e.g. heavily stretched
    /// 4:3 / 5:4 / 16:10 at 70%..105% UI scale), or classifies the final failure outcome along
    /// with whether a genuine Killer scoreboard layout (`killer_row4`) was verified.
    fn anisotropic_fallback_search(&mut self) -> Result<FitCandidate, (TabOutcome, bool)> {
        let killer_row4 = self
            .killer_probe_cand
            .is_some_and(|(ks, ktx, kty, _)| self.is_killer_scoreboard_at(ks, ks, ktx, kty));
        let mut aniso_rescue: Option<FitCandidate> = None;
        if !killer_row4 && (self.max_good_bands >= 2 || self.max_slate_bands >= 3) {
            let mut pairs: Vec<(f32, f32)> = Vec::with_capacity(32);
            for &base_s in &self.scale_candidates {
                for ratio in STRETCH_RATIOS {
                    push_aniso_pair(&mut pairs, base_s, base_s / ratio);
                }
            }
            if self.aspect < TAB_ASPECT - 0.02 {
                let v_stretch = (self.frame.height as f32 / (self.res_scale * REF_H)).clamp(1.02, 1.45);
                for base_s in [self.pref_s, 1.0, 0.90, 0.80, 0.70] {
                    push_aniso_pair(&mut pairs, base_s, base_s * v_stretch);
                }
            }
            let mut coarse_aniso: Vec<CoarseFit> = Vec::new();
            for (sx, sy) in pairs {
                let base_ty = 540.0 * (1.0 - sy) + self.letterbox.max(0.0);
                let mut best_p: Option<CoarseFit> = None;
                for ty in [base_ty, base_ty - 20.0, base_ty + 20.0, 0.0] {
                    for tx in [0.0f32, -20.0, 20.0] {
                        let eval = self.eval_fit_aniso(sx, sy, tx, ty, 2);
                        if eval.is_valid()
                            && best_p.is_none_or(|b| {
                                eval.total_score > b.score
                                    || (eval.total_score == b.score && eval.perk_count > b.perk_count)
                            })
                        {
                            best_p = Some(CoarseFit {
                                ui_sx: sx,
                                ui_sy: sy,
                                tx,
                                ty,
                                perk_count: eval.perk_count,
                                score: eval.total_score,
                                row_is_own: eval.row_is_own,
                            });
                        }
                    }
                }
                if let Some(hit) = best_p {
                    coarse_aniso.push(hit);
                }
            }
            coarse_aniso.sort_by(|a, b| {
                b.perk_count
                    .cmp(&a.perk_count)
                    .then_with(|| b.score.total_cmp(&a.score))
            });
            coarse_aniso.truncate(4);
            for cand in coarse_aniso {
                for dtx in [-6.0f32, 0.0, 6.0] {
                    for dty in [-6.0f32, 0.0, 6.0] {
                        if let Some(aligned) =
                            self.eval_aligned_aniso(cand.ui_sx, cand.ui_sy, cand.tx + dtx, cand.ty + dty)
                        {
                            if aniso_rescue.is_none_or(|b| aligned.quality > b.quality) {
                                aniso_rescue = Some(aligned);
                            }
                        }
                    }
                }
            }
        }
        aniso_rescue.ok_or(if killer_row4 {
            (TabOutcome::KillerBandRejected, true)
        } else if self.saw_killer_band && self.max_good_bands < 2 {
            (TabOutcome::KillerBandRejected, false)
        } else if self.max_good_bands < 2 {
            (TabOutcome::InsufficientBands, false)
        } else {
            (TabOutcome::NoScoreboardFit, false)
        })
    }

    /// Stage 2D: Automatic anisotropic (stretched) rescue whenever `fast_lock` did not lock
    /// with strong symmetry (or perks were missed), using fast `min_step = 2` screening first
    /// followed by top-3 refinement and ±3% independent `(ui_sx, ui_sy)` polish.
    fn anisotropic_rescue(&mut self, best: &mut FitCandidate) {
        if best.perk_count >= 15 && best.sym >= 88.0 {
            return;
        }
        let anchor = *best;
        let mut aniso_cands: Vec<(f32, f32)> = Vec::with_capacity(40);
        // 1. Canonical UI scales × common stretch ratios (covers 4:3 / 5:4 / 16:10 down to 70% UI).
        for &base_sx in &self.scale_candidates {
            for ratio in STRETCH_RATIOS {
                push_aniso_pair(&mut aniso_cands, base_sx, base_sx / ratio);
            }
        }
        // 2. Non-canonical stretches anchored to the current isotropic fit.
        push_aniso_pair(&mut aniso_cands, 1.0, anchor.ui_sy);
        push_aniso_pair(&mut aniso_cands, self.pref_s, anchor.ui_sy);
        for ratio in STRETCH_RATIOS {
            push_aniso_pair(&mut aniso_cands, anchor.ui_sy * ratio, anchor.ui_sy);
            push_aniso_pair(&mut aniso_cands, anchor.ui_sx, anchor.ui_sx / ratio);
        }
        // 3. Vertical stretch (e.g. 1920x1080 stretched onto a 1920x1200 16:10 monitor).
        if self.aspect < TAB_ASPECT - 0.02 {
            let v_stretch = (self.frame.height as f32 / (self.res_scale * REF_H)).clamp(1.02, 1.45);
            for base_s in [1.0f32, self.pref_s, 0.90, 0.80, 0.70] {
                push_aniso_pair(&mut aniso_cands, base_s, base_s * v_stretch);
            }
        }

        let mut coarse_hits: Vec<CoarseFit> = Vec::new();
        for (cand_sx, cand_sy) in aniso_cands {
            let comp_tx = anchor.tx + 135.0 * (cand_sx - anchor.ui_sx);
            let mut tx_cands: Vec<f32> = vec![-24.0, -12.0, 0.0, 12.0, 24.0];
            if comp_tx.abs() > 28.0 {
                tx_cands.push(comp_tx);
            }
            let centered_ty = 540.0 * (1.0 - cand_sy) + self.letterbox.max(0.0);
            let comp_ty = anchor.ty + 425.0 * (anchor.ui_sy - cand_sy);
            let mut ty_cands: Vec<f32> = vec![centered_ty - 12.0, centered_ty, centered_ty + 12.0];
            if (comp_ty - centered_ty).abs() > 16.0 {
                ty_cands.push(comp_ty);
            }
            let mut best_for_pair: Option<CoarseFit> = None;
            for &tx in &tx_cands {
                for &ty in &ty_cands {
                    let eval = self.eval_fit_aniso(cand_sx, cand_sy, tx, ty, 2);
                    if eval.is_valid()
                        && best_for_pair.is_none_or(|b| {
                            eval.perk_count > b.perk_count
                                || (eval.perk_count == b.perk_count && eval.total_score > b.score)
                        })
                    {
                        best_for_pair = Some(CoarseFit {
                            ui_sx: cand_sx,
                            ui_sy: cand_sy,
                            tx,
                            ty,
                            perk_count: eval.perk_count,
                            score: eval.total_score,
                            row_is_own: eval.row_is_own,
                        });
                    }
                }
            }
            if let Some(hit) = best_for_pair {
                coarse_hits.push(hit);
            }
        }
        coarse_hits.sort_by(|a, b| {
            b.perk_count
                .cmp(&a.perk_count)
                .then_with(|| b.score.total_cmp(&a.score))
        });
        coarse_hits.truncate(3);

        let mut refined_aniso: Option<FitCandidate> = None;
        for cand in coarse_hits {
            if let Some(refined) =
                self.refine_translation(cand.ui_sx, cand.ui_sy, cand.tx, cand.ty, &[-6.0, 0.0, 6.0])
            {
                if refined_aniso.is_none_or(|b| refined.quality > b.quality) {
                    refined_aniso = Some(refined);
                }
            }
        }
        let Some(cand) = refined_aniso else {
            return;
        };
        let beats_iso = (cand.perk_count > anchor.perk_count && cand.quality >= anchor.quality * 0.96)
            || (cand.perk_count >= anchor.perk_count && cand.quality > anchor.quality * 1.05)
            || (cand.perk_count + 1 >= anchor.perk_count && cand.quality > anchor.quality * 1.12);
        if !beats_iso {
            return;
        }
        *best = cand;

        // Fine ±3% polish on independent `(ui_sx, ui_sy)` around the winning stretched lock.
        let (asx, asy, atx, aty) = (best.ui_sx, best.ui_sy, best.tx, best.ty);
        for dsx in [-0.03f32, -0.02, -0.01, 0.0, 0.01, 0.02, 0.03] {
            let csx = (asx + dsx).clamp(0.65, 1.20);
            let ctx = atx + 135.0 * (csx - asx);
            for dtx in [-3.0f32, 0.0, 3.0] {
                if let Some(c) = self.eval_aligned_aniso(csx, best.ui_sy, ctx + dtx, best.ty) {
                    if c.perk_count > best.perk_count
                        || (c.perk_count == best.perk_count && c.quality > best.quality)
                    {
                        *best = c;
                    }
                }
            }
        }
        for dsy in [-0.03f32, -0.02, -0.01, 0.0, 0.01, 0.02, 0.03] {
            let csy = (asy + dsy).clamp(0.46, 1.45);
            let cty = aty + 425.0 * (asy - csy);
            for dty in [-3.0f32, 0.0, 3.0] {
                if let Some(c) = self.eval_aligned_aniso(best.ui_sx, csy, best.tx, cty + dty) {
                    if c.perk_count > best.perk_count
                        || (c.perk_count == best.perk_count && c.quality > best.quality)
                    {
                        *best = c;
                    }
                }
            }
        }
    }

    /// Stage 2C: Final 1px ref-grid polish around the winning scale.
    fn polish_translation(&mut self, best: &mut FitCandidate) {
        let (polish_tx, polish_ty) = (best.tx, best.ty);
        for dtx in [-1.0f32, 0.0, 1.0] {
            for dty in [-1.0f32, 0.0, 1.0] {
                if dtx == 0.0 && dty == 0.0 {
                    continue;
                }
                if let Some(c) =
                    self.eval_aligned_aniso(best.ui_sx, best.ui_sy, polish_tx + dtx, polish_ty + dty)
                {
                    if c.quality > best.quality {
                        *best = c;
                    }
                }
            }
        }
    }

    /// Extracts portraits, obsession claws, locally recentered perk tiles, and name regions.
    fn extract_scoreboard_rows(
        &self,
        fit: &FitCandidate,
        ui_scale_pct: i32,
        started: Instant,
    ) -> (TabReadAnalysis, Option<ScoreboardGridMeta>) {
        let (ui_sx, ui_sy, best_tx, best_ty) = (fit.ui_sx, fit.ui_sy, fit.tx, fit.ty);
        let ui_s = ui_sy;
        let (half_x, half_y) = self.perk_half(ui_sx, ui_sy);
        // Resolution-scaled local recentering radius with center-inclusive coarse-to-fine search.
        let search_r = recenter_search_radius(half_x, half_y, self.res_scale);

        // Detect which of the 4 Tab survivor rows wears the white Obsession claws (including local
        // player row so if local player is Obsession, no teammate row can falsely claim it).
        let obs_half_x = (TAB_PORTRAIT_R * 1.48 * ui_sx * self.res_scale).round().max(12.0) as i32;
        let obs_half_y = (TAB_PORTRAIT_R * 1.48 * ui_sy * self.res_scale).round().max(12.0) as i32;
        let mut tab_obs_scores = [0.0f32; 4];
        for (ri, &ry) in TAB_ROWS_Y.iter().enumerate() {
            let (pcx, pcy) = self.tab_pt(ui_sx, ui_sy, best_tx, best_ty, TAB_PORTRAIT_X, ry + TAB_PORTRAIT_DY);
            let patch_raw = self
                .frame
                .crop(pcx - obs_half_x, pcy - obs_half_y, obs_half_x * 2, obs_half_y * 2);
            if patch_raw.is_valid() {
                let patch = if patch_raw.width != 96 || patch_raw.height != 96 {
                    resize_bgra(&patch_raw, 96, 96)
                } else {
                    patch_raw
                };
                tab_obs_scores[ri] =
                    crate::ds_tracker::obsession_bracket_score_masked(&patch, 0, 0, 96, 96, &[]);
            }
        }
        let tab_obsession_row = crate::ds_tracker::select_obsession_slot(tab_obs_scores);

        let own_highlighted = fit.row_is_own.iter().filter(|&&own| own).count() == 1;
        let mut rows = Vec::new();
        let mut own_row: Option<TabRow> = None;
        let mut row_slots: Vec<[SlotCenter; 4]> = Vec::new();
        let mut own_slots: Option<[SlotCenter; 4]> = None;
        let pr_x = (TAB_PORTRAIT_R * ui_sx * self.res_scale).round().max(10.0) as i32;
        let pr_y = (TAB_PORTRAIT_R * ui_sy * self.res_scale).round().max(10.0) as i32;

        for (ri, &ry) in TAB_ROWS_Y.iter().enumerate() {
            let is_own = own_highlighted && fit.row_is_own[ri];
            let (pcx, pcy) = self.tab_pt(ui_sx, ui_sy, best_tx, best_ty, TAB_PORTRAIT_X, ry + TAB_PORTRAIT_DY);
            let portrait = PortraitFeature::extract_aniso(self.frame, pcx, pcy, pr_x, pr_y);
            let mut tiles: [Option<CapturedTile>; 4] = [None, None, None, None];
            let mut slots_meta = [SlotCenter {
                grid_x: 0,
                grid_y: 0,
                best_x: 0,
                best_y: 0,
            }; 4];
            for (pi, &px) in TAB_PERK_X.iter().enumerate() {
                let (cx, cy) = self.tab_pt(ui_sx, ui_sy, best_tx, best_ty, px, ry);
                let peak = recenter_perk_slot(self.frame, cx, cy, half_x, half_y, search_r, self.res_scale);
                let cand_pt = (cx + peak.0, cy + peak.1);
                let best_pt =
                    if perk_diamond_score_aniso(self.frame, cand_pt.0, cand_pt.1, half_x, half_y, 1) > 0.0 {
                        Some(cand_pt)
                    } else if perk_diamond_score_aniso(self.frame, cx, cy, half_x, half_y, 1) > 0.0 {
                        Some((cx, cy))
                    } else {
                        None
                    };
                let (bx, by) = best_pt.unwrap_or(cand_pt);
                slots_meta[pi] = SlotCenter {
                    grid_x: cx,
                    grid_y: cy,
                    best_x: bx,
                    best_y: by,
                };
                if let Some((bx, by)) = best_pt {
                    tiles[pi] = capture_diamond_tile_aniso(self.frame, bx, by, half_x, half_y);
                }
            }
            let (name_x, name_y) = self.tab_pt(ui_sx, ui_sy, best_tx, best_ty, 710.0, ry - 70.0);
            let (name_right, name_bottom) = self.tab_pt(ui_sx, ui_sy, best_tx, best_ty, 1285.0, ry - 32.0);
            let name_region = self
                .frame
                .crop(name_x, name_y, name_right - name_x, name_bottom - name_y);
            let row = TabRow {
                portrait,
                tiles,
                name_region,
                tab_names: Vec::new(),
                name_slot: None,
                bound_slot: None,
                portrait_ambiguous: false,
                is_obsession: tab_obsession_row == Some(ri),
            };
            if is_own {
                own_row = Some(row);
                own_slots = Some(slots_meta);
            } else {
                rows.push(row);
                row_slots.push(slots_meta);
            }
        }
        for i in 0..rows.len() {
            rows[i].portrait_ambiguous = rows[i].portrait.as_ref().is_some_and(|portrait| {
                rows.iter().enumerate().any(|(j, row)| {
                    j != i && row.portrait.as_ref().is_some_and(|other| portrait.similarity(other) >= 0.86)
                })
            });
        }

        let read_perks = rows.iter().flat_map(|row| &row.tiles).flatten().count();
        let own_perks = own_row
            .as_ref()
            .map_or(0, |r| r.tiles.iter().flatten().count());
        let read_ms = started.elapsed().as_millis() as u64;
        if read_perks == 0 && own_perks == 0 {
            return failed_analysis(
                self.frame,
                ui_scale_pct,
                Some(ui_s),
                read_ms,
                TabOutcome::ZeroPerkTiles,
                false,
            );
        }

        (
            TabReadAnalysis {
                frame_w: self.frame.width,
                frame_h: self.frame.height,
                ui_scale_pct,
                fitted_scale: Some(ui_s),
                read_perks,
                read_ms,
                rows,
                own_row,
                failure: (read_perks == 0).then_some(TabOutcome::ZeroPerkTiles),
                confirmed_killer_scoreboard: false,
            },
            Some(ScoreboardGridMeta {
                half_x,
                half_y,
                row_slots,
                own_slots,
            }),
        )
    }
}

fn analyze_tab_scoreboard_with_grid(
    frame: &Frame,
    ui_scale_pct: i32,
) -> (TabReadAnalysis, Option<ScoreboardGridMeta>) {
    let started = Instant::now();
    if !frame.is_valid() {
        return failed_analysis(frame, ui_scale_pct, None, 0, TabOutcome::CaptureInvalid, false);
    }
    let mut fitter = ScoreboardFitter::new(frame, ui_scale_pct);
    let (mut best, fast_locked) = match fitter.fast_lock() {
        Ok(Some(locked)) => (locked, true),
        Ok(None) => {
            let scale_fits = fitter.coarse_isotropic_search();
            let fit = if scale_fits.is_empty() {
                match fitter.anisotropic_fallback_search() {
                    Ok(f) => f,
                    Err((reason, confirmed_killer)) => {
                        return failed_analysis(
                            frame,
                            ui_scale_pct,
                            None,
                            started.elapsed().as_millis() as u64,
                            reason,
                            confirmed_killer,
                        );
                    }
                }
            } else {
                fitter.refine_isotropic(scale_fits)
            };
            (fit, false)
        }
        Err((reason, scale)) => {
            return failed_analysis(
                frame,
                ui_scale_pct,
                scale,
                started.elapsed().as_millis() as u64,
                reason,
                reason == TabOutcome::KillerBandRejected,
            );
        }
    };
    if !fast_locked {
        fitter.anisotropic_rescue(&mut best);
    }
    fitter.polish_translation(&mut best);
    fitter.extract_scoreboard_rows(&best, ui_scale_pct, started)
}
