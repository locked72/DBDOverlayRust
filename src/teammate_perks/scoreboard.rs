use super::*;

pub fn analyze_tab_for_overlay(frame: &Frame, ui_scale_pct: i32) -> TabReadAnalysis {
    let mut analysis = analyze_tab_scoreboard(frame, ui_scale_pct);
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
    analysis.read_perks = analysis.rows.iter().flat_map(|row| row.tiles.iter().flatten()).count();
    if analysis.read_perks == 0 && analysis.failure.is_none() {
        analysis.failure = Some(TabOutcome::ZeroPerkTiles);
    }
    analysis
}

pub fn analyze_tab_scoreboard(frame: &Frame, ui_scale_pct: i32) -> TabReadAnalysis {
    let started = Instant::now();
    if !frame.is_valid() {
        return TabReadAnalysis {
            frame_w: frame.width,
            frame_h: frame.height,
            ui_scale_pct,
            fitted_scale: None,
            read_perks: 0,
            read_ms: 0,
            rows: Vec::new(),
            own_row: None,
            failure: Some(TabOutcome::CaptureInvalid),
        };
    }
    // Support both 16:9 / 21:9 ultrawide (pillarboxed) AND <16:9 (16:10 / 4:3 width-constrained)!
    let aspect = frame.width as f32 / frame.height.max(1) as f32;
    let (res_scale, tab_origin) = if aspect >= TAB_ASPECT - 0.01 {
        let rs = frame.height as f32 / REF_H;
        (rs, (frame.width as f32 - frame.height as f32 * TAB_ASPECT) * 0.5)
    } else {
        let rs = frame.width as f32 / (REF_H * TAB_ASPECT);
        (rs, 0.0)
    };

    // Try user's configured UI scale first, then common DBD UI scales (deduplicated properly!)
    let pref_s = (ui_scale_pct as f32 / 100.0).clamp(0.70, 1.05);
    let raw_scales = [pref_s, 1.0, 0.90, 0.85, 0.80, 0.75, 0.70, 0.95, 1.05];
    let mut scale_candidates: Vec<f32> = Vec::with_capacity(raw_scales.len());
    for s in raw_scales {
        if !scale_candidates.iter().any(|&ex| (ex - s).abs() < 0.015) {
            scale_candidates.push(s);
        }
    }

    let saw_killer_band = std::cell::Cell::new(false);
    let max_good_bands = std::cell::Cell::new(0usize);

    let is_killer_scoreboard_at = |ui_s: f32, tx: f32, ty: f32| -> bool {
        let tab_pt = |x: f32, y: f32| -> (i32, i32) {
            let sx = 960.0 + ui_s * (x - 960.0) + tx;
            let sy = ui_s * y + ty;
            ((tab_origin + sx * res_scale).round() as i32, (sy * res_scale).round() as i32)
        };
        let half = (TAB_PERK_HALF * ui_s * res_scale).round().max(10.0) as i32;
        let pr = ((TAB_PORTRAIT_R as f32 * ui_s * res_scale).round() as i32 + 4).max(10);
        for &kry in &TAB_KILLER_ROWS_Y {
            let (bx0, by0) = tab_pt(TAB_BAND_X[0], kry + TAB_BAND_DY[0]);
            let (bx1, by1) = tab_pt(TAB_BAND_X[1], kry + TAB_BAND_DY[1]);
            let (pcx, pcy) = tab_pt(TAB_PORTRAIT_X, kry + TAB_PORTRAIT_DY);
            let (_, _, red_f, _) =
                band_colours_excluding_portrait(frame, bx0, by0, bx1 - bx0, by1 - by0, pcx, pcy, pr);
            if red_f > 0.24
                && TAB_PERK_X.iter().any(|&px| {
                    let (cx, cy) = tab_pt(px, kry);
                    perk_diamond_score_step(frame, cx, cy, half, 2) > 0.0
                })
            {
                return true;
            }
        }
        false
    };

    let eval_fit = |ui_s: f32, tx: f32, ty: f32, min_step: usize| -> (usize, usize, usize, f32, [bool; 4], [f32; 16]) {
        let tab_pt = |x: f32, y: f32| -> (i32, i32) {
            let sx = 960.0 + ui_s * (x - 960.0) + tx;
            let sy = ui_s * y + ty;
            ((tab_origin + sx * res_scale).round() as i32, (sy * res_scale).round() as i32)
        };
        let half = (TAB_PERK_HALF * ui_s * res_scale).round().max(10.0) as i32;
        let mut perk_count = 0usize;
        let mut rows_with_perks = 0usize;
        let mut good_bands = 0usize;
        let mut total_score = 0.0f32;
        let mut row_is_own = [false; 4];
        let mut slate_bands = 0;
        let mut gold = [0.0f32; 4];
        let mut blue = [0.0f32; 4];
        let mut slot_scores = [0.0f32; 16];

        for (ri, &ry) in TAB_ROWS_Y.iter().enumerate() {
            let (bx0, by0) = tab_pt(TAB_BAND_X[0], ry + TAB_BAND_DY[0]);
            let (bx1, by1) = tab_pt(TAB_BAND_X[1], ry + TAB_BAND_DY[1]);
            let (pcx, pcy) = tab_pt(TAB_PORTRAIT_X, ry + TAB_PORTRAIT_DY);
            let pr = ((TAB_PORTRAIT_R as f32 * ui_s * res_scale).round() as i32 + 4).max(10);
            let (blue_f, gold_f, red_f, slate_f) =
                band_colours_excluding_portrait(frame, bx0, by0, bx1 - bx0, by1 - by0, pcx, pcy, pr);
            // Strictly reject red Killer row so Killer perks are NEVER captured!
            // With circular portrait pixels excluded, Ada Wong's red dress / Meg's jacket can no
            // longer trigger a false KillerBandRejected on Survivor rows!
            if red_f > 0.24 {
                saw_killer_band.set(true);
                return (0, 0, 0, 0.0, [false; 4], slot_scores);
            }
            if blue_f >= 0.22 || gold_f >= 0.20 {
                good_bands += 1;
            }
            if gold_f > blue_f && gold_f >= 0.20 {
                row_is_own[ri] = true;
            }
            gold[ri] = gold_f;
            blue[ri] = blue_f;
            slate_bands += usize::from(slate_f >= 0.42);
            // Exact early-exit after row 2: even if row 3 is both good and slate, `good_bands`
            // can reach at most 1 (<2) and `slate_bands` at most 2 (<3), so no fit is possible.
            if ri == 2 && good_bands == 0 && slate_bands < 2 && saw_killer_band.get() {
                return (0, 0, 0, 0.0, row_is_own, slot_scores);
            }
        }
        // Under warm ReShade / sunlit sand bleeding through translucent Tab rows, 2 rows can pass `gold >= 0.20`.
        // Recover the single true local-player row by highest `gold - blue` margin!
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
        max_good_bands.set(max_good_bands.get().max(good_bands));
        // Some scenes tint the translucent non-local rows grey instead of blue.
        // Fall back only when a distinct gold row and the perk grid support the fit.
        let muted_own = if slate_bands >= 3 && (good_bands < 2 || row_is_own.iter().filter(|&&own| own).count() != 1) {
            (0..4).find(|&i| gold[i] >= 0.45 && (0..4).all(|j| i == j || gold[i] - gold[j] >= 0.25))
        } else {
            None
        };
        if good_bands < 2 && muted_own.is_none() {
            return (0, 0, good_bands, 0.0, row_is_own, slot_scores);
        }
        for (ri, &ry) in TAB_ROWS_Y.iter().enumerate() {
            let mut row_perks = 0usize;
            for (pi, &px) in TAB_PERK_X.iter().enumerate() {
                let (cx, cy) = tab_pt(px, ry);
                let sc = perk_diamond_score_step(frame, cx, cy, half, min_step);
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
        }
        (perk_count, rows_with_perks, good_bands, total_score, row_is_own, slot_scores)
    };

    let valid_fit = |pc: usize, rwp: usize, gb: usize, own: &[bool; 4]| {
        (pc >= 4 && rwp >= 2 && gb >= 2)
            || (pc > 0 && gb == 4 && own.iter().filter(|&&b| b).count() == 1)
    };

    // Score a candidate (ui_s, tx, ty) by BOTH perk diamond quality AND exact 4-edge diamond border symmetry.
    // Sampling up to 8 spread diamonds keeps alignment blazing fast (< 15ms even at 4K) while pinning exact pitch.
    let eval_aligned = |ui_s: f32, tx: f32, ty: f32| -> Option<(f32, f32, usize, [bool; 4])> {
        let (pc, rwp, gb, sc, own, slot_scores) = eval_fit(ui_s, tx, ty, 1);
        if !valid_fit(pc, rwp, gb, &own) {
            return None;
        }
        let tab_pt = |x: f32, y: f32| -> (i32, i32) {
            let sx = 960.0 + ui_s * (x - 960.0) + tx;
            let sy = ui_s * y + ty;
            ((tab_origin + sx * res_scale).round() as i32, (sy * res_scale).round() as i32)
        };
        let half = (TAB_PERK_HALF * ui_s * res_scale).round().max(10.0) as i32;
        let mut sym_sum = 0.0f32;
        let sample_all = pc < 4;
        for (ri, &ry) in TAB_ROWS_Y.iter().enumerate() {
            for (pi, &px) in TAB_PERK_X.iter().enumerate() {
                // Sample 8 spread slots (all 4 outer corners + 4 inner diagonals) when full grid is present.
                if !sample_all
                    && !(((ri == 0 || ri == 3) && (pi == 0 || pi == 3))
                        || ((ri == 1 || ri == 2) && (pi == 1 || pi == 2)))
                {
                    continue;
                }
                if slot_scores[ri * 4 + pi] > 0.0 {
                    let (cx, cy) = tab_pt(px, ry);
                    let sym = perk_center_symmetry_score(frame, cx, cy, half);
                    if sym.is_finite() {
                        sym_sum += sym.clamp(-20.0, 120.0);
                    }
                }
            }
        }
        // Divide by a fixed denominator (never by `sym_cnt`), so hitting 1 corner at a wrong scale
        // can never outscore hitting all 8 grid slots cleanly at the true scale!
        let sym_term = if sample_all { sym_sum / 16.0 } else { sym_sum / 8.0 };
        let band_bonus = gb as f32 * 0.35;
        let pref_bonus = if pc < 4 && (ui_s - pref_s).abs() < 0.015 { 15.0 } else { 0.0 };
        Some((sc * 4.0 + sym_term + band_bonus + pref_bonus, sym_term, pc, own))
    };

    // Fast-path lock: try exact user-configured `pref_s` (and 1.00) at canonical centered/top offsets first.
    // On 99% of standard matches (full scoreboard at matching UI scale), this locks on in ~6-15ms
    // instead of evaluating ~580 multi-scale grid candidates!
    let letterbox = (frame.height as f32 / res_scale - REF_H) * 0.5;
    let mut fast_lock: Option<(f32, f32, f32, f32, usize, [bool; 4])> = None;
    let mut killer_probe_cand: Option<(f32, f32, f32, usize)> = None;
    let mut fast_scales = vec![pref_s];
    if (pref_s - 1.0).abs() >= 0.015 {
        fast_scales.push(1.0);
    }
    'fast: for &ui_s in &fast_scales {
        let base_ty = 540.0 * (1.0 - ui_s);
        let mut init_tys = vec![base_ty + letterbox.max(0.0)];
        if letterbox > 1.0 {
            init_tys.push(base_ty);
        }
        for init_ty in init_tys {
            let (pc, rwp, gb, _, own, _) = eval_fit(ui_s, 0.0, init_ty, 2);
            if pc == 0 && gb >= 3 && own == [false; 4] && is_killer_scoreboard_at(ui_s, 0.0, init_ty) {
                return TabReadAnalysis {
                    frame_w: frame.width,
                    frame_h: frame.height,
                    ui_scale_pct,
                    fitted_scale: Some(ui_s),
                    read_perks: 0,
                    read_ms: started.elapsed().as_millis() as u64,
                    rows: Vec::new(),
                    own_row: None,
                    failure: Some(TabOutcome::KillerBandRejected),
                };
            }
            if pc >= 12 && rwp == 4 && gb >= 3 && own.iter().filter(|&&b| b).count() == 1 {
                let mut best_local: Option<(f32, f32, f32, f32, f32, usize, [bool; 4])> = None;
                for dtx in [-6.0f32, 0.0, 6.0] {
                    for dty in [-6.0f32, 0.0, 6.0] {
                        if let Some((q, sym, fpc, fown)) = eval_aligned(ui_s, dtx, init_ty + dty) {
                            if best_local.as_ref().is_none_or(|b| q > b.3) {
                                best_local = Some((ui_s, dtx, init_ty + dty, q, sym, fpc, fown));
                            }
                        }
                    }
                }
                if let Some((ls, mut ltx, mut lty, mut lq, mut lsym, mut lpc, mut lown)) = best_local {
                    let (m_tx, m_ty) = (ltx, lty);
                    for dtx in [-2.0f32, 0.0, 2.0] {
                        for dty in [-2.0f32, 0.0, 2.0] {
                            if dtx == 0.0 && dty == 0.0 { continue; }
                            if let Some((q, sym, fpc, fown)) = eval_aligned(ls, m_tx + dtx, m_ty + dty) {
                                if q > lq {
                                    lq = q;
                                    lsym = sym;
                                    ltx = m_tx + dtx;
                                    lty = m_ty + dty;
                                    lpc = fpc;
                                    lown = fown;
                                }
                            }
                        }
                    }
                    if lpc >= 12 && lsym >= 52.0 && lown.iter().filter(|&&b| b).count() == 1 {
                        fast_lock = Some((ls, ltx, lty, lq, lpc, lown));
                        break 'fast;
                    }
                }
            }
        }
    }

    let (best_ui_s, mut best_tx, mut best_ty, mut best_quality, mut best_own) =
        if let Some((ls, ltx, lty, lq, _, lown)) = fast_lock {
            (ls, ltx, lty, lq, lown)
        } else {
            // Stage 1: Coarse 2D grid search across ALL candidate UI scales (never break out of the scale loop early!).
            // Keeping the best fit per scale ensures a mismatched config scale (e.g. cfg=100% on an 88% or 90% scoreboard)
            // cannot short-circuit and lock onto an oversized grid.
            let better_fit = |pc: usize, sc: f32, best_pc: usize, best_sc: f32| {
                sc > best_sc || (sc == best_sc && pc > best_pc)
            };
            let mut scale_fits: Vec<(f32, f32, f32, usize, usize, f32, [bool; 4])> = Vec::new();
            for &ui_s in &scale_candidates {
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
                if letterbox > 1.0 {
                    // Some clients center a 16:9 viewport inside a taller window.
                    let top_aligned = y_shifts.clone();
                    for shift in &mut y_shifts {
                        *shift += letterbox;
                    }
                    y_shifts.extend(top_aligned);
                }
                let x_shifts = [0.0f32, -20.0, 20.0, -42.0, 42.0];
                let mut best_for_scale: Option<(f32, f32, f32, usize, usize, f32, [bool; 4])> = None;
                for &tx in &x_shifts {
                    for &ty in &y_shifts {
                        let (pc, rwp, gb, sc, own, _) = eval_fit(ui_s, tx, ty, 2);
                        if pc == 0 && gb >= 3 && own == [false; 4]
                            && killer_probe_cand.is_none_or(|(_, _, _, best_gb)| gb > best_gb)
                        {
                            killer_probe_cand = Some((ui_s, tx, ty, gb));
                        }
                        if valid_fit(pc, rwp, gb, &own) {
                            let better = best_for_scale
                                .as_ref()
                                .map(|b| better_fit(pc, sc, b.3, b.5))
                                .unwrap_or(true);
                            if better {
                                best_for_scale = Some((ui_s, tx, ty, pc, rwp, sc, own));
                            }
                        }
                    }
                }
                if let Some(fit) = best_for_scale {
                    scale_fits.push(fit);
                }
            }

            if scale_fits.is_empty() {
                // Real Killer scoreboards have 4 blue survivor rows (`max_good_bands == 4`), 0 own-gold
                // rows, 0 survivor perks, and the Killer's own crimson row 4 below them with perk diamonds!
                let killer_row4 = killer_probe_cand
                    .is_some_and(|(ks, ktx, kty, _)| is_killer_scoreboard_at(ks, ktx, kty));
                let reason = if killer_row4 || (saw_killer_band.get() && max_good_bands.get() < 2) {
                    TabOutcome::KillerBandRejected
                } else if max_good_bands.get() < 2 {
                    TabOutcome::InsufficientBands
                } else {
                    TabOutcome::NoScoreboardFit
                };
                return TabReadAnalysis {
                    frame_w: frame.width,
                    frame_h: frame.height,
                    ui_scale_pct,
                    fitted_scale: None,
                    read_perks: 0,
                    read_ms: started.elapsed().as_millis() as u64,
                    rows: Vec::new(),
                    own_row: None,
                    failure: Some(reason),
                };
            }

            // Stage 2A: Coarse-then-fine (tx, ty) refinement across top 4 coarse scale candidates.
            scale_fits.sort_by(|a, b| {
                let a_pref = a.3 < 4 && (a.0 - pref_s).abs() < 0.015;
                let b_pref = b.3 < 4 && (b.0 - pref_s).abs() < 0.015;
                b_pref.cmp(&a_pref).then_with(|| b.5.total_cmp(&a.5)).then_with(|| b.3.cmp(&a.3))
            });
            scale_fits.truncate(4);

            let mut best_ui_s = scale_fits[0].0;
            let mut best_tx = scale_fits[0].1;
            let mut best_ty = scale_fits[0].2;
            let mut best_pc = scale_fits[0].3;
            let mut best_own = scale_fits[0].6;
            let mut best_quality = f32::NEG_INFINITY;

            for &(cand_s, coarse_tx, coarse_ty, _, _, _, _) in &scale_fits {
                let mut s_tx = coarse_tx;
                let mut s_ty = coarse_ty;
                let mut s_pc = best_pc;
                let mut s_q = f32::NEG_INFINITY;
                let mut s_own = best_own;
                // Coarse step 6px (±12), then fine step 2px (±4)
                for dtx in [-12.0f32, -6.0, 0.0, 6.0, 12.0] {
                    for dty in [-12.0f32, -6.0, 0.0, 6.0, 12.0] {
                        if let Some((q, _, pc, own)) = eval_aligned(cand_s, coarse_tx + dtx, coarse_ty + dty) {
                            if q > s_q {
                                s_q = q;
                                s_pc = pc;
                                s_tx = coarse_tx + dtx;
                                s_ty = coarse_ty + dty;
                                s_own = own;
                            }
                        }
                    }
                }
                let (mid_tx, mid_ty) = (s_tx, s_ty);
                for dtx in [-4.0f32, -2.0, 0.0, 2.0, 4.0] {
                    for dty in [-4.0f32, -2.0, 0.0, 2.0, 4.0] {
                        if dtx == 0.0 && dty == 0.0 { continue; }
                        if let Some((q, _, pc, own)) = eval_aligned(cand_s, mid_tx + dtx, mid_ty + dty) {
                            if q > s_q {
                                s_q = q;
                                s_pc = pc;
                                s_tx = mid_tx + dtx;
                                s_ty = mid_ty + dty;
                                s_own = own;
                            }
                        }
                    }
                }
                if s_q > best_quality {
                    best_quality = s_q;
                    best_ui_s = cand_s;
                    best_tx = s_tx;
                    best_ty = s_ty;
                    best_pc = s_pc;
                    best_own = s_own;
                }
            }

            // Stage 2B: Fine joint scale refinement (±4% in 1% steps) ONLY when enough perks constrain the grid,
            // requiring a genuine >4% quality gain to deviate from a canonical 5% UI scale (so 100% stays exact 1.00!).
            if best_pc >= 4 {
                let anchor_s = best_ui_s;
                let anchor_tx = best_tx;
                let anchor_ty = best_ty;
                let canonical_q = best_quality;
                let max_s = 1.06f32;
                for ds_pct in -4i32..=4 {
                    if ds_pct == 0 { continue; }
                    let cand_s = ((anchor_s * 100.0).round() as i32 + ds_pct) as f32 / 100.0;
                    if !(0.68..=max_s).contains(&cand_s) {
                        continue;
                    }
                    let comp_ty = anchor_ty + 425.0 * (anchor_s - cand_s);
                    for dty in [-3.0f32, 0.0, 3.0] {
                        for dtx in [-2.0f32, 0.0, 2.0] {
                            if let Some((q, _, _, own)) = eval_aligned(cand_s, anchor_tx + dtx, comp_ty + dty) {
                                let threshold = if ((cand_s * 20.0).round() - cand_s * 20.0).abs() < 0.01 {
                                    best_quality
                                } else {
                                    best_quality.max(canonical_q * 1.04)
                                };
                                if q > threshold {
                                    best_quality = q;
                                    best_ui_s = cand_s;
                                    best_tx = anchor_tx + dtx;
                                    best_ty = comp_ty + dty;
                                    best_own = own;
                                }
                            }
                        }
                    }
                }
            }
            (best_ui_s, best_tx, best_ty, best_quality, best_own)
        };

    // Stage 2C: Final 1px ref-grid polish around the winning scale.
    let polish_tx = best_tx;
    let polish_ty = best_ty;
    for dtx in [-1.0f32, 0.0, 1.0] {
        for dty in [-1.0f32, 0.0, 1.0] {
            if dtx == 0.0 && dty == 0.0 { continue; }
            if let Some((q, _, _, own)) = eval_aligned(best_ui_s, polish_tx + dtx, polish_ty + dty) {
                if q > best_quality {
                    best_quality = q;
                    best_tx = polish_tx + dtx;
                    best_ty = polish_ty + dty;
                    best_own = own;
                }
            }
        }
    }
    let ui_s = best_ui_s;
    let row_is_own = best_own;

    let tab_pt = |x: f32, y: f32| -> (i32, i32) {
        let sx = 960.0 + ui_s * (x - 960.0) + best_tx;
        let sy = ui_s * y + best_ty;
        ((tab_origin + sx * res_scale).round() as i32, (sy * res_scale).round() as i32)
    };
    let half = (TAB_PERK_HALF * ui_s * res_scale).round().max(10.0) as i32;
    let search_r = (half as f32 * 0.16).round().clamp(3.0, 8.0) as i32;

    // Detect which of the 4 Tab survivor rows wears the white Obsession claws (including local player
    // row so if local player is the Obsession, no teammate row can falsely claim `is_obsession = true`!).
    let obs_half = (TAB_PORTRAIT_R * 1.48 * ui_s * res_scale).round().max(12.0) as i32;
    let mut tab_obs_scores = [0.0f32; 4];
    for (ri, &ry) in TAB_ROWS_Y.iter().enumerate() {
        let (pcx, pcy) = tab_pt(TAB_PORTRAIT_X, ry + TAB_PORTRAIT_DY);
        let patch_raw = frame.crop(pcx - obs_half, pcy - obs_half, obs_half * 2, obs_half * 2);
        if patch_raw.is_valid() {
            let patch = if patch_raw.width != 96 || patch_raw.height != 96 {
                resize_bgra(&patch_raw, 96, 96)
            } else {
                patch_raw
            };
            tab_obs_scores[ri] = crate::ds_tracker::obsession_bracket_score_masked(&patch, 0, 0, 96, 96, &[]);
        }
    }
    let tab_obsession_row = crate::ds_tracker::select_obsession_slot(tab_obs_scores);

    let own_highlighted = row_is_own.iter().filter(|&&own| own).count() == 1;
    let mut rows = Vec::new();
    let mut own_row: Option<TabRow> = None;
    let pr = (TAB_PORTRAIT_R * ui_s * res_scale).round().max(10.0) as i32;

    for (ri, &ry) in TAB_ROWS_Y.iter().enumerate() {
        let is_own = own_highlighted && row_is_own[ri];
        let (pcx, pcy) = tab_pt(TAB_PORTRAIT_X, ry + TAB_PORTRAIT_DY);
        let portrait = PortraitFeature::extract(frame, pcx, pcy, pr);
        let mut tiles: [Option<CapturedTile>; 4] = [None, None, None, None];
        for (pi, &px) in TAB_PERK_X.iter().enumerate() {
            let (cx, cy) = tab_pt(px, ry);
            // Resolution-scaled per-diamond local recentering: 2-pass coarse+fine for search_r >= 3 (2.7x faster!).
            let mut best_pt = None;
            let mut best_sym = f32::NEG_INFINITY;
            if search_r <= 2 {
                for dy in -search_r..=search_r {
                    for dx in -search_r..=search_r {
                        if perk_diamond_score(frame, cx + dx, cy + dy, half) <= 0.0 {
                            continue;
                        }
                        let sym = perk_center_symmetry_score(frame, cx + dx, cy + dy, half);
                        if sym > best_sym {
                            best_sym = sym;
                            best_pt = Some((cx + dx, cy + dy));
                        }
                    }
                }
            } else {
                let mut coarse_best = None;
                let mut coarse_sym = f32::NEG_INFINITY;
                for dy in (-search_r..=search_r).step_by(2) {
                    for dx in (-search_r..=search_r).step_by(2) {
                        if perk_diamond_score(frame, cx + dx, cy + dy, half) <= 0.0 {
                            continue;
                        }
                        let sym = perk_center_symmetry_score(frame, cx + dx, cy + dy, half);
                        if sym > coarse_sym {
                            coarse_sym = sym;
                            coarse_best = Some((cx + dx, cy + dy));
                        }
                    }
                }
                if let Some((bx, by)) = coarse_best {
                    best_sym = coarse_sym;
                    best_pt = Some((bx, by));
                    for dy in -2i32..=2 {
                        for dx in -2i32..=2 {
                            let nx = bx + dx;
                            let ny = by + dy;
                            let off_x = nx - cx;
                            let off_y = ny - cy;
                            if off_x.abs() > search_r || off_y.abs() > search_r {
                                continue;
                            }
                            // Skip points already scored during the stride-2 coarse grid pass.
                            if (off_x + search_r) % 2 == 0 && (off_y + search_r) % 2 == 0 {
                                continue;
                            }
                            if perk_diamond_score(frame, nx, ny, half) <= 0.0 {
                                continue;
                            }
                            let sym = perk_center_symmetry_score(frame, nx, ny, half);
                            if sym > best_sym {
                                best_sym = sym;
                                best_pt = Some((nx, ny));
                            }
                        }
                    }
                }
            }
            if let Some((bx, by)) = best_pt {
                tiles[pi] = capture_diamond_tile(frame, bx, by, half);
            }
        }
        let (name_x, name_y) = tab_pt(710.0, ry - 70.0);
        let (name_right, name_bottom) = tab_pt(1285.0, ry - 32.0);
        let name_region = if is_own {
            Frame::empty()
        } else {
            frame.crop(name_x, name_y, name_right - name_x, name_bottom - name_y)
        };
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
        } else {
            rows.push(row);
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
    let read_ms = started.elapsed().as_millis() as u64;
    if read_perks == 0 {
        return TabReadAnalysis {
            frame_w: frame.width,
            frame_h: frame.height,
            ui_scale_pct,
            fitted_scale: Some(ui_s),
            read_perks: 0,
            read_ms,
            rows: Vec::new(),
            own_row: None,
            failure: Some(TabOutcome::ZeroPerkTiles),
        };
    }

    TabReadAnalysis {
        frame_w: frame.width,
        frame_h: frame.height,
        ui_scale_pct,
        fitted_scale: Some(ui_s),
        read_perks,
        read_ms,
        rows,
        own_row,
        failure: None,
    }
}

