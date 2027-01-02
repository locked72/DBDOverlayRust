use super::*;

#[derive(Debug, Clone, Copy)]
pub struct TabApplySummary {
    pub changed: bool,
    pub outcome: TabOutcome,
    pub fitted_scale: Option<f32>,
    pub read_perks: usize,
    pub assigned_perks: usize,
    pub assigned_teammates: usize,
    pub hud_known_slots: u8,
    pub read_ms: u64,
    pub frame_w: u32,
    pub frame_h: u32,
    pub ui_scale_pct: i32,
}

// Compare complete assignments, allowing unmatched rows. For each row keep the best
// total with each possible owner, including "unknown" (index 4).
pub(super) fn confident_slots(scores: &[[f32; 4]; 4], rows: usize) -> [Option<usize>; 4] {
    pub(super) fn visit(scores: &[[f32; 4]; 4], rows: usize, i: usize, used: u8, sum: f32,
             owners: &mut [usize; 4], best: &mut [[f32; 5]; 4]) {
        if i == rows {
            for (r, &owner) in owners[..rows].iter().enumerate() {
                best[r][owner] = best[r][owner].max(sum);
            }
            return;
        }
        owners[i] = 4;
        visit(scores, rows, i + 1, used, sum, owners, best);
        for (j, &score) in scores[i].iter().enumerate() {
            if score >= 0.48 && used & (1 << j) == 0 {
                owners[i] = j;
                visit(scores, rows, i + 1, used | (1 << j), sum + score - 0.44, owners, best);
            }
        }
    }
    let mut best = [[f32::NEG_INFINITY; 5]; 4];
    visit(scores, rows, 0, 0, 0.0, &mut [4; 4], &mut best);
    std::array::from_fn(|i| (0..4).find(|&j| {
        best[i][j].is_finite() && (0..5).all(|other| other == j || best[i][other] + 0.045 < best[i][j])
    }))
}

fn tiles_equal(a: &[Option<CapturedTile>; 4], b: &[Option<CapturedTile>; 4]) -> bool {
    a.iter().zip(b).all(|(old, new)| match (old, new) {
        (None, None) => true,
        (Some(a), Some(b)) => a.catalog_id == b.catalog_id && a.rgba == b.rgba,
        _ => false,
    })
}

fn slots_equal(a: &Option<TeammateSlotPerks>, b: &Option<TeammateSlotPerks>) -> bool {
    match (a, b) {
        (None, None) => true,
        (Some(x), Some(y)) => tiles_equal(&x.tiles, &y.tiles),
        _ => false,
    }
}

fn any_slot_lost_perks(
    prev_slots: &[Option<TeammateSlotPerks>; 4],
    cur_slots: &[Option<TeammateSlotPerks>; 4],
) -> bool {
    (1..4).any(|j| {
        let prev_cnt = prev_slots[j]
            .as_ref()
            .map_or(0, |s| s.tiles.iter().flatten().count());
        let cur_cnt = cur_slots[j]
            .as_ref()
            .map_or(0, |s| s.tiles.iter().flatten().count());
        cur_cnt < prev_cnt
    })
}

fn tab_rows_compatible_for_slot_merge(
    prev_row: Option<&TabRow>,
    prev_slot: &TeammateSlotPerks,
    cur_row: &TabRow,
) -> bool {
    if let Some(pr) = prev_row {
        if pr
            .portrait
            .as_ref()
            .zip(cur_row.portrait.as_ref())
            .is_some_and(|(a, b)| a.similarity(b) < 0.80)
        {
            return false;
        }
        if !pr.tab_names.is_empty()
            && !cur_row.tab_names.is_empty()
            && !tab_names_overlap(&pr.tab_names, &cur_row.tab_names)
        {
            return false;
        }
    }
    for (old_t, new_t) in prev_slot.tiles.iter().zip(&cur_row.tiles) {
        if let (Some(ca), Some(cb)) = (
            old_t.as_ref().and_then(|t| t.catalog_id),
            new_t.as_ref().and_then(|t| t.catalog_id),
        ) {
            if ca != cb {
                return false;
            }
        }
    }
    true
}

pub struct TeammatePerksState {
    pub(super) hud_portraits: [Vec<PortraitFeature>; 4],
    pub(super) hud_occluded: [bool; 4],
    pub(super) hud_obsession: Option<usize>,
    pub slots: [Option<TeammateSlotPerks>; 4], // slots 1..3 used for teammates
    pub status: String,
    pub(super) last_tab_read_complete: bool,
    pub(super) pending_rows: Vec<TabRow>,
    pub(super) pending_rows_allow_slot0: bool,
    pub(super) own_row: Option<TabRow>,
    pub(super) unresolved_rows: bool,
    pub(super) is_demo: bool,
    pub(super) generation: u64,
    pub(super) swf_rev: u64,
}

impl TeammatePerksState {
    pub fn new() -> Self {
        Self {
            hud_portraits: Default::default(),
            hud_occluded: [false; 4],
            hud_obsession: None,
            slots: [None, None, None, None],
            status: "Нажмите Tab в матче за выжившего для считывания перков".into(),
            last_tab_read_complete: false,
            pending_rows: Vec::new(),
            pending_rows_allow_slot0: false,
            own_row: None,
            unresolved_rows: false,
            is_demo: false,
            generation: 0,
            swf_rev: 0,
        }
    }

    pub fn generation(&self) -> u64 {
        self.generation
    }

    pub fn swf_revision(&self) -> u64 {
        self.swf_rev
    }

    pub fn bump_generation(&mut self) {
        self.generation = self.generation.wrapping_add(1);
    }

    pub fn render_signature(&self) -> u64 {
        let mut h = 0xcbf29ce484222325u64 ^ self.generation ^ (u64::from(self.is_demo) << 63);
        let mut mix = |v: u64| {
            h ^= v;
            h = h.wrapping_mul(0x100000001b3);
        };
        for slot in &self.slots {
            match slot {
                None => mix(0),
                Some(sp) => {
                    mix(1);
                    for tile in &sp.tiles {
                        match tile {
                            None => mix(0),
                            Some(t) => {
                                mix(2 | (u64::from(t.demo) << 2));
                                mix(t.width as u64);
                                mix(t.height as u64);
                                mix(t.rgba.len() as u64);
                                mix(t.rgba.as_ptr() as usize as u64);
                                if t.rgba.len() >= 3 {
                                    mix((u64::from(t.rgba[0]) << 16)
                                        | (u64::from(t.rgba[1]) << 8)
                                        | u64::from(t.rgba[2]));
                                }
                                if let Some(cid) = t.catalog_id {
                                    for &b in cid.as_bytes() {
                                        mix(u64::from(b));
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }
        h
    }

    pub fn clear(&mut self) {
        self.generation = self.generation.wrapping_add(1);
        self.swf_rev = self.swf_rev.wrapping_add(1);
        self.hud_portraits = Default::default();
        self.hud_occluded = [false; 4];
        self.hud_obsession = None;
        self.slots = [None, None, None, None];
        self.pending_rows.clear();
        self.pending_rows_allow_slot0 = false;
        self.own_row = None;
        self.unresolved_rows = false;
        self.last_tab_read_complete = false;
        self.is_demo = false;
        self.status = "Очищено — нажмите Tab в матче за выжившего".into();
    }

    pub fn is_demo(&self) -> bool {
        self.is_demo
    }

    pub fn has_match_perks(&self) -> bool {
        !self.pending_rows.is_empty() || (!self.is_demo && self.any_assigned())
    }

    pub fn clear_if_match_ended(&mut self) -> bool {
        if self.is_demo || !self.has_any_match_state() {
            return false;
        }
        self.clear();
        true
    }

    /// Clears leftover perks from a previous match when a missed-endgame Match B map intro arrives.
    /// Does NOT bump `generation` (match-boundary staleness is enforced by `MatchState::accepts_tab_epoch`),
    /// and preserves freshly sampled live Match B HUD portraits when `keep_live_hud_portraits` is true
    /// so an in-flight early-spawn Tab OCR job commits cleanly!
    pub fn clear_perks_for_new_match_intro(&mut self, keep_live_hud_portraits: bool) -> bool {
        if self.is_demo {
            return false;
        }
        let had_perks = self.has_match_perks();
        let had_hud = !keep_live_hud_portraits && self.has_any_match_state();
        if !had_perks && !had_hud {
            return false;
        }
        if !keep_live_hud_portraits {
            self.hud_portraits = Default::default();
            self.hud_occluded = [false; 4];
            self.hud_obsession = None;
        }
        self.slots = [None, None, None, None];
        self.pending_rows.clear();
        self.pending_rows_allow_slot0 = false;
        self.own_row = None;
        self.unresolved_rows = false;
        self.last_tab_read_complete = false;
        self.swf_rev = self.swf_rev.wrapping_add(1);
        self.status = "Нажмите Tab в матче за выжившего для считывания перков".into();
        true
    }

    pub fn any_assigned(&self) -> bool {
        self.slots[1..4].iter().any(|s| s.is_some())
    }

    pub fn all_assigned(&self) -> bool {
        self.slots[1..4].iter().all(|s| s.is_some())
    }

    /// Builds a preview-only state keeping any live recognized slots and filling unassigned
    /// rows from `sample` so Settings always previews all 3 teammate slots cleanly.
    pub fn with_sample_fallback_slots(&self, sample: &Self) -> Self {
        let mut st = Self::new();
        for idx in 1..4 {
            st.slots[idx] = self.slots[idx].clone().or_else(|| sample.slots[idx].clone());
        }
        st.is_demo = self.is_demo;
        st
    }

    /// Builds a read-only 3-teammate sample state using bundled survivor perk artwork
    /// so the Settings live preview works even without Dead by Daylight running.
    pub fn sample_preview_state() -> Self {
        let mut st = Self::new();
        let sample_slots = crate::perk_artwork::preview_sample_slot_tiles();
        let all_ok = sample_slots
            .iter()
            .all(|tiles| tiles.iter().all(Option::is_some));
        if all_ok {
            for (idx, tiles) in sample_slots.iter().enumerate() {
                st.slots[idx + 1] = Some(TeammateSlotPerks {
                    tiles: tiles.clone(),
                });
            }
            st.is_demo = true;
        } else {
            st.toggle_demo();
        }
        st
    }

    pub fn toggle_demo(&mut self) {
        if self.any_assigned() {
            self.clear();
            return;
        }
        self.generation = self.generation.wrapping_add(1);
        self.pending_rows.clear();
        self.pending_rows_allow_slot0 = false;
        self.own_row = None;
        self.unresolved_rows = false;
        // Generate 3 distinct realistic demo perk clusters (purple/green/blue diamonds with crisp white center symbols!)
        let palette: [[u8; 3]; 4] = [
            [116, 62, 198],  // Tier 3 purple
            [36, 134, 72],   // Tier 2 green
            [116, 62, 198],  // Tier 3 purple
            [44, 108, 186],  // blue
        ];
        for slot in 1..4 {
            let mut tiles: [Option<CapturedTile>; 4] = [None, None, None, None];
            for pi in 0..4 {
                let sz = 56u32;
                let mut rgba = vec![0u8; (sz * sz * 4) as usize];
                let c = palette[(slot + pi) % 4];
                let hw = sz as f32 * 0.5;
                let rad = hw * 0.92;
                for y in 0..sz {
                    for x in 0..sz {
                        let dx = x as f32 - hw;
                        let dy = y as f32 - hw;
                        let d = dx.abs() + dy.abs();
                        let i = ((y * sz + x) * 4) as usize;
                        if d <= rad {
                            let edge = d > rad - 2.6;
                            // Simple crisp white geometric perk glyph inside each demo diamond
                            let glyph = match pi {
                                0 => (dx.abs() < 3.2 && dy.abs() < 11.0) || (dy.abs() < 3.2 && dx.abs() < 11.0), // Med cross
                                1 => (dx * dx + dy * dy <= 100.0) && (dx * dx + dy * dy >= 42.0),              // Ring
                                2 => dy > -9.0 && dy < 9.0 && dx.abs() < (9.0 - dy) * 0.65,                    // Arrow/chevron
                                _ => (dx + dy).abs() < 3.5 && dx.abs() < 9.5 || (dx - dy).abs() < 3.5 && dx.abs() < 9.5, // X
                            };
                            if edge {
                                rgba[i] = 225;
                                rgba[i + 1] = 230;
                                rgba[i + 2] = 242;
                            } else if glyph {
                                rgba[i] = 246;
                                rgba[i + 1] = 248;
                                rgba[i + 2] = 252;
                            } else {
                                rgba[i] = c[0];
                                rgba[i + 1] = c[1];
                                rgba[i + 2] = c[2];
                            }
                            rgba[i + 3] = 255;
                        }
                    }
                }
                tiles[pi] = Some(CapturedTile { width: sz, height: sz, rgba, catalog_id: None, demo: true });
            }
            self.slots[slot] = Some(TeammateSlotPerks {
                tiles,
            });
        }
        self.is_demo = true;
        self.swf_rev = self.swf_rev.wrapping_add(1);
        self.status = "Демо-режим: показаны 3 тестовых слота тиммейтов".into();
    }

    pub fn clear_hud_portraits(&mut self) {
        self.hud_portraits = Default::default();
        self.hud_occluded = [false; 4];
        self.hud_obsession = None;
    }

    pub fn all_teammates_assigned(&self) -> bool {
        !self.is_demo && self.slots[1..4].iter().all(Option::is_some)
    }

    /// True when teammate perks still need HUD Obsession claws (either before all 3 teammates are
    /// resolved or while duplicate/ambiguous Tab rows remain unbound).
    pub fn has_unresolved_ambiguous_rows(&self) -> bool {
        !self.all_teammates_assigned()
            && (self.pending_rows.is_empty()
                || self.pending_rows.iter().any(|r| {
                    r.bound_slot.is_none()
                        && (r.portrait_ambiguous || r.is_obsession)
                        && r.tiles.iter().any(Option::is_some)
                }))
    }

    /// Records the live HUD Obsession slot (`0..=3`) and immediately attempts to resolve any
    /// pending duplicate-portrait Tab rows (e.g. 2 identical Dwights where 1 is the Obsession!).
    /// If the Obsession changed mid-match (e.g. DS / Nemesis / Furtive Chase), clears stale
    /// `is_obsession` flags on previously captured Tab rows so a pre-swap snapshot never misbinds!
    pub fn update_hud_obsession(&mut self, obs: Option<usize>) -> bool {
        let Some(slot) = obs.filter(|&s| s < 4) else {
            return false;
        };
        if self.hud_obsession == Some(slot) {
            return false;
        }
        if self.hud_obsession.is_some() {
            for row in &mut self.pending_rows {
                row.is_obsession = false;
            }
            if let Some(own) = self.own_row.as_mut() {
                own.is_obsession = false;
            }
            self.swf_rev = self.swf_rev.wrapping_add(1);
        }
        self.hud_obsession = Some(slot);
        self.pending_rows.iter().any(|row| row.bound_slot.is_none()) && self.assign_pending_rows()
    }

    /// Returns cached `(tab_names_per_row, row_mask, taken_hud_slots, allow_slot0)` when pending
    /// Tab rows still need lazy HUD nickname OCR (supports 3-row local Tab AND 1–4-row SWF payloads!).
    pub fn pending_lazy_name_ocr_spec(&self) -> Option<(Vec<Vec<String>>, [bool; 4], u8, bool)> {
        let allow_slot0 = self.pending_rows.len() == 4 || self.pending_rows_allow_slot0;
        let valid_len = if allow_slot0 {
            !self.pending_rows.is_empty() && self.pending_rows.len() <= 4
        } else {
            matches!(self.pending_rows.len(), 3 | 4)
        };
        if !valid_len || !self.unresolved_rows {
            return None;
        }
        let mut mask = [false; 4];
        let mut taken = 0u8;
        let mut any = false;
        let mut tab_names = Vec::with_capacity(self.pending_rows.len());
        for (i, row) in self.pending_rows.iter().enumerate() {
            tab_names.push(row.tab_names.clone());
            if let Some(slot) = row.bound_slot {
                if (allow_slot0 && slot < 4) || (!allow_slot0 && (1..=3).contains(&slot)) {
                    taken |= 1 << slot;
                }
            } else if !row.tab_names.is_empty() && row.tiles.iter().any(Option::is_some) {
                mask[i] = true;
                any = true;
            }
        }
        any.then_some((tab_names, mask, taken, allow_slot0))
    }

    /// Applies lazy HUD nickname OCR matches ONLY if `pending_rows` still matches the exact
    /// `swf_rev`, row count, and per-row `tab_names` order captured when the job was dispatched
    /// (prevents concurrent SWF updates that reorder rows from swapping duplicate survivor owners).
    pub fn apply_lazy_name_slots_checked(
        &mut self,
        matched: [Option<usize>; 4],
        expected_swf_rev: u64,
        expected_tab_names: &[Vec<String>],
    ) -> bool {
        if self.swf_rev != expected_swf_rev
            || self.pending_rows.len() != expected_tab_names.len()
            || !self
                .pending_rows
                .iter()
                .zip(expected_tab_names)
                .all(|(row, names)| row.tab_names == *names)
        {
            return false;
        }
        self.apply_lazy_name_slots(matched)
    }

    /// Applies lazy HUD nickname OCR matches back into `pending_rows` and triggers re-assignment.
    pub fn apply_lazy_name_slots(&mut self, matched: [Option<usize>; 4]) -> bool {
        let allow_slot0 = self.pending_rows.len() == 4 || self.pending_rows_allow_slot0;
        let valid_len = if allow_slot0 {
            !self.pending_rows.is_empty() && self.pending_rows.len() <= 4
        } else {
            matches!(self.pending_rows.len(), 3 | 4)
        };
        if !valid_len {
            return false;
        }
        let mut updated = false;
        let occupied: Vec<_> = self.pending_rows.iter().filter_map(|row| row.bound_slot).collect();
        let candidates = &matched[..self.pending_rows.len()];
        for (row, slot) in self.pending_rows.iter_mut().zip(matched) {
            if let Some(s) = slot.filter(|&j| (allow_slot0 && j < 4) || (!allow_slot0 && (1..=3).contains(&j))) {
                // Late nickname results must not displace a confirmed owner.
                if row.bound_slot.is_none() && row.name_slot != Some(s)
                    && !occupied.contains(&s)
                    && candidates.iter().filter(|&&candidate| candidate == Some(s)).count() == 1
                {
                    row.name_slot = Some(s);
                    updated = true;
                }
            }
        }
        if updated {
            self.swf_rev = self.swf_rev.wrapping_add(1);
            self.assign_pending_rows()
        } else {
            false
        }
    }

    pub fn has_all_twelve_perks(&self) -> bool {
        self.scoreboard_read_complete()
            && self.slots[1..4]
                .iter()
                .all(|s| s.as_ref().is_some_and(|sl| sl.tiles.iter().all(Option::is_some)))
    }

    /// True when the local player's own survivor row has all 4 perks captured (used by SWF sync
    /// so Tab probing doesn't stop while our own row is still missing a fading perk).
    pub fn has_complete_own_perks(&self) -> bool {
        self.own_row
            .as_ref()
            .is_some_and(|r| r.tiles.iter().all(Option::is_some))
            || (self.pending_rows.len() == 4
                && self
                    .pending_rows
                    .iter()
                    .all(|r| r.tiles.iter().all(Option::is_some)))
    }

    /// Returns `true` if any per-match state (assigned perks, pending rows, or cached HUD portraits)
    /// exists and must be wiped on lobby transition (prevents leaking previous-match portraits!).
    pub fn has_any_match_state(&self) -> bool {
        self.has_match_perks()
            || self.hud_portraits.iter().any(|looks| !looks.is_empty())
            || self.hud_obsession.is_some()
    }

    /// Returns `true` once all non-occluded HUD slots already have >= 2 cached portrait looks,
    /// allowing `run_engine_loop` to throttle pre-Tab portrait caching from 65ms -> 400ms.
    pub fn has_warm_hud_portraits(&self) -> bool {
        (0..4).all(|slot| self.hud_occluded[slot] || self.hud_portraits[slot].len() >= 2)
    }

    /// Pure CPU extraction of survivor HUD portraits (`slots 0..4`) from `frame`, safe to run
    /// completely outside `SharedRuntime::write_or_recover()` so UI and workers are never blocked.
    pub fn extract_hud_portraits(
        frame: &Frame,
        hud_scale_pct: i32,
        occluded: [bool; 4],
    ) -> [Option<PortraitFeature>; 4] {
        if !frame.is_valid() {
            return Default::default();
        }
        let k = frame.ui_ref_scale() * (hud_scale_pct as f32 / 100.0).clamp(0.65, 1.15);
        let px = (HUD_PORTRAIT_X * k).round() as i32;
        let pr = (HUD_PORTRAIT_R * k).round().max(12.0) as i32;
        std::array::from_fn(|slot| {
            if occluded[slot] {
                None
            } else {
                let py = frame.hud_y_px(HUD_PORTRAIT_Y[slot], hud_scale_pct).round() as i32;
                PortraitFeature::extract_portrait(frame, px, py, pr, true)
            }
        })
    }

    /// Commits pre-extracted HUD portraits under the write lock (fast O(1) dot-products only).
    pub fn apply_extracted_hud_portraits(
        &mut self,
        extracted: [Option<PortraitFeature>; 4],
        occluded: [bool; 4],
    ) -> bool {
        let mut changed = self.hud_occluded != occluded;
        self.hud_occluded = occluded;
        if self.all_teammates_assigned() {
            return false;
        }
        for (slot, feat_opt) in extracted.into_iter().enumerate() {
            let Some(feat) = feat_opt else {
                continue;
            };
            let looks = &mut self.hud_portraits[slot];
            if let Some(existing) = looks.iter().position(|p| p.similarity(&feat) >= 0.95) {
                // Keep the less occluded sample when both show the same face.
                if feat.clean_pixel_count() > looks[existing].clean_pixel_count() {
                    looks[existing] = feat;
                    changed = true;
                }
            } else {
                // Keep the cleanest earliest look pinned at `looks[0]` (breaking ties toward
                // earlier index via `Reverse(i)`) so animated killer status rings (e.g. Wesker
                // Uroboros) cannot evict a clean pre-infection portrait!
                if looks.len() == 4 {
                    let best_idx = (0..looks.len())
                        .max_by_key(|&i| (looks[i].clean_pixel_count(), std::cmp::Reverse(i)))
                        .unwrap_or(0);
                    if best_idx != 0 {
                        looks.swap(0, best_idx);
                    }
                    // Evict the most damaged/occluded non-pinned look (oldest on tie) so a clean
                    // full-opacity portrait is never dropped while bloodied looks remain cached.
                    let evict_idx = (1..looks.len())
                        .min_by_key(|&i| (looks[i].clean_pixel_count(), i))
                        .unwrap_or(1);
                    looks.remove(evict_idx);
                }
                looks.push(feat);
                changed = true;
            }
        }
        changed
            && self.pending_rows.iter().any(|row| row.bound_slot.is_none())
            && self.assign_pending_rows()
    }

    /// Refresh cached HUD portraits while Tab is NOT open (anchored cleanly to bottom-left y=1075!).
    /// Skips any slot currently occluded by a white status glyph (Hooked/Dying/Carried/Dead) so clean portraits are preserved,
    /// and returns immediately once all 3 teammates are already bound (saves ~189k cbrt()/s at 65ms cadence!).
    #[cfg_attr(not(test), allow(dead_code))]
    pub fn update_hud_portraits(&mut self, frame: &Frame, hud_scale_pct: i32, occluded: [bool; 4]) -> bool {
        if !frame.is_valid() {
            return false;
        }
        if self.all_teammates_assigned() {
            self.hud_occluded = occluded;
            return false;
        }
        let extracted = Self::extract_hud_portraits(frame, hud_scale_pct, occluded);
        self.apply_extracted_hud_portraits(extracted, occluded)
    }

    pub fn has_full_scoreboard_read(&self) -> bool {
        self.last_tab_read_complete
    }

    pub fn scoreboard_read_complete(&self) -> bool {
        self.has_full_scoreboard_read() && !self.unresolved_rows
    }

    /// Returns `(row_mask, taken_hud_slots)` for rows of `analysis` that still need name OCR
    /// and HUD slots already confidently owned by unmasked rows.
    /// Delegates to the exact same `solve_row_assignments` solver as `assign_pending_rows` so
    /// OCR skipping, injured-portrait fallback, and 2-of-3 pigeonhole can never drift!
    pub fn unresolved_row_mask_and_taken(&self, analysis: &TabReadAnalysis) -> ([bool; 4], u8) {
        let mut mask = [false; 4];
        let mut taken = 0u8;
        if analysis.failure.is_some() || !matches!(analysis.rows.len(), 3 | 4) {
            return (mask, taken);
        }
        let allow_slot0 = analysis.rows.len() == 4;
        let valid_slot = |j: usize| (allow_slot0 && j < 4) || (!allow_slot0 && (1..=3).contains(&j));
        let mut name_overrides = [None; 4];
        let mut prev_bound = [None; 4];
        for (i, row) in analysis.rows.iter().enumerate() {
            let prev = previous_tab_player(row, &analysis.rows, &self.pending_rows);
            name_overrides[i] = row
                .name_slot
                .filter(|&j| valid_slot(j))
                .or_else(|| prev.and_then(|p| p.name_slot.filter(|&j| valid_slot(j))));
            prev_bound[i] = prev.and_then(|p| p.bound_slot.filter(|&j| valid_slot(j)));
        }
        let (resolved, still_ambig) =
            self.solve_row_assignments(&analysis.rows, Some(&name_overrides), false, allow_slot0);
        for (i, row) in analysis.rows.iter().enumerate() {
            let resolved_slot = if still_ambig[i] { None } else { resolved[i] };
            let disagrees = prev_bound[i].zip(resolved_slot).is_some_and(|(old, new)| old != new);
            if row.tiles.iter().any(Option::is_some)
                && (resolved_slot.is_none() || disagrees)
            {
                mask[i] = true;
            } else if let Some(slot) = resolved_slot.or(prev_bound[i]) {
                if !still_ambig[i] && valid_slot(slot) {
                    taken |= 1 << slot;
                }
            }
        }
        (mask, taken)
    }

    #[allow(dead_code)]
    pub fn unresolved_row_mask(&self, analysis: &TabReadAnalysis) -> [bool; 4] {
        self.unresolved_row_mask_and_taken(analysis).0
    }

    pub fn hud_summary(&self) -> (usize, usize, u8) {
        let assigned_perks = self.slots[1..4]
            .iter()
            .flatten()
            .flat_map(|s| &s.tiles)
            .flatten()
            .count();
        let assigned_teammates = self.slots[1..4].iter().flatten().count();
        let hud_known_slots = self.hud_portraits.iter().filter(|v| !v.is_empty()).count() as u8;
        (assigned_perks, assigned_teammates, hud_known_slots)
    }

    /// Monotonically merges `incoming` into `self.own_row` when in 3-row mode, preserving existing
    /// tiles/portrait/names and ignoring mismatched-portrait reads. On rejected fading frames
    /// (`from_rejected_frame == true`), never clobbers `self.own_row` metadata on no-ops and
    /// refuses to populate an empty `self.own_row` with a misclassified teammate row.
    fn merge_own_row(&mut self, incoming: Option<TabRow>, from_rejected_frame: bool) -> bool {
        if self.pending_rows.len() != 3 {
            return false;
        }
        let Some(mut own) = incoming else {
            return false;
        };
        own.name_region = Frame::empty();
        if let Some(prev_own) = self.own_row.as_ref() {
            if prev_own
                .portrait
                .as_ref()
                .zip(own.portrait.as_ref())
                .is_some_and(|(a, b)| a.similarity(b) < 0.80)
            {
                return false;
            }
            if !prev_own.tab_names.is_empty()
                && !own.tab_names.is_empty()
                && !tab_names_overlap(&prev_own.tab_names, &own.tab_names)
            {
                return false;
            }
            for (old_t, new_t) in prev_own.tiles.iter().zip(&own.tiles) {
                if let (Some(ca), Some(cb)) = (
                    old_t.as_ref().and_then(|t| t.catalog_id),
                    new_t.as_ref().and_then(|t| t.catalog_id),
                ) {
                    if ca != cb {
                        return false;
                    }
                }
            }
            if own.portrait.is_none() || (from_rejected_frame && prev_own.portrait.is_some()) {
                own.portrait = prev_own.portrait.clone();
            }
            for name in &prev_own.tab_names {
                if !own.tab_names.contains(name) {
                    own.tab_names.push(name.clone());
                }
            }
            for (tile, saved) in own.tiles.iter_mut().zip(&prev_own.tiles) {
                if tile.is_none() {
                    *tile = saved.clone();
                }
            }
            if from_rejected_frame {
                own.is_obsession |= prev_own.is_obsession;
            }
            let own_tiles = own.tiles.iter().flatten().count();
            let prev_own_tiles = prev_own.tiles.iter().flatten().count();
            let upgraded = own_tiles > prev_own_tiles
                || (own_tiles >= prev_own_tiles
                    && own_tiles > 0
                    && ((prev_own.portrait.is_none() && own.portrait.is_some())
                        || own.tab_names.len() > prev_own.tab_names.len()));
            if upgraded || (!from_rejected_frame && own_tiles >= prev_own_tiles && own_tiles > 0) {
                self.own_row = Some(own);
            }
            return upgraded;
        }

        let own_tiles = own.tiles.iter().flatten().count();
        if own_tiles == 0 {
            return false;
        }
        if from_rejected_frame {
            // Never install a brand-new `own_row` from a rejected/fading frame without HUD slot-0
            // identity confirmation and zero collision with already-known teammate rows.
            let collides_with_teammate = self.pending_rows.iter().any(|row| {
                if tab_names_overlap(&own.tab_names, &row.tab_names) {
                    return true;
                }
                let portrait_same = own
                    .portrait
                    .as_ref()
                    .zip(row.portrait.as_ref())
                    .is_some_and(|(a, b)| a.similarity(b) >= 0.85);
                if !portrait_same {
                    return false;
                }
                let mut matches = 0usize;
                let mut conflict = false;
                for (ta, tb) in own.tiles.iter().zip(&row.tiles) {
                    if let (Some(ca), Some(cb)) = (
                        ta.as_ref().and_then(|t| t.catalog_id),
                        tb.as_ref().and_then(|t| t.catalog_id),
                    ) {
                        if ca == cb {
                            matches += 1;
                        } else {
                            conflict = true;
                        }
                    }
                }
                !conflict && matches >= 2
            });
            let matches_hud_slot0 = !self.hud_portraits[0].is_empty()
                && own.portrait.as_ref().is_some_and(|p| {
                    self.hud_portraits[0]
                        .iter()
                        .any(|look| p.similarity(look) >= 0.48 || p.compare(look, true) >= 0.48)
                });
            if collides_with_teammate || !matches_hud_slot0 {
                return false;
            }
        }
        self.own_row = Some(own);
        true
    }

    /// For each already-bound teammate slot `1..4`, monotonically preserves missing perk tiles
    /// (and missing portrait / cached Tab nicknames / `name_slot`) from the compatible prior
    /// binding into both `self.pending_rows` and `self.slots[j]`.
    fn preserve_bound_slot_tiles(
        &mut self,
        backup_rows: &[TabRow],
        backup_slots: &[Option<TeammateSlotPerks>; 4],
    ) -> bool {
        let allow_slot0 = self.pending_rows.len() == 4 || self.pending_rows_allow_slot0;
        let valid = |j: usize| (allow_slot0 && j < 4) || (!allow_slot0 && (1..=3).contains(&j));
        let mut merged_any = false;
        for j in 1..4 {
            let Some(prev_slot) = backup_slots[j].as_ref() else {
                continue;
            };
            let Some(cur_row) = self.pending_rows.iter_mut().find(|r| r.bound_slot == Some(j))
            else {
                continue;
            };
            let prev_row = backup_rows.iter().find(|r| r.bound_slot == Some(j));
            if !tab_rows_compatible_for_slot_merge(prev_row, prev_slot, cur_row) {
                continue;
            }
            let mut slot_merged = false;
            for (tile, saved) in cur_row.tiles.iter_mut().zip(&prev_slot.tiles) {
                if tile.is_none() && saved.is_some() {
                    *tile = saved.clone();
                    slot_merged = true;
                }
            }
            if let Some(pr) = prev_row {
                if cur_row.portrait.is_none() && pr.portrait.is_some() {
                    cur_row.portrait = pr.portrait.clone();
                }
                for name in &pr.tab_names {
                    if !cur_row.tab_names.contains(name) {
                        cur_row.tab_names.push(name.clone());
                    }
                }
                if cur_row.name_slot.is_none() {
                    cur_row.name_slot = pr.name_slot.filter(|&s| valid(s));
                }
            }
            if slot_merged {
                merged_any = true;
                self.slots[j] = Some(TeammateSlotPerks {
                    tiles: cur_row.tiles.clone(),
                });
            }
        }
        merged_any
    }

    /// Read the table once it becomes visible after a Tab press.
    #[cfg(test)]
    pub fn try_read_tab_scoreboard(&mut self, frame: &Frame, ui_scale_pct: i32) -> bool {
        let analysis = analyze_tab_scoreboard(frame, ui_scale_pct);
        self.apply_tab_analysis(analysis).changed
    }

    pub fn apply_tab_analysis(&mut self, analysis: TabReadAnalysis) -> TabApplySummary {
        let TabReadAnalysis {
            frame_w,
            frame_h,
            ui_scale_pct,
            fitted_scale,
            read_perks,
            read_ms,
            mut rows,
            own_row,
            failure,
            confirmed_killer_scoreboard: _,
        } = analysis;

        if let Some(reason) = failure {
            if reason != TabOutcome::CaptureInvalid
                && reason != TabOutcome::ZeroPerkTiles
                && !self.has_match_perks()
            {
                self.status = format!(
                    "Таблица Tab не распознана ({}×{}, масштаб интерфейса {}%)",
                    frame_w, frame_h, ui_scale_pct
                );
            }
            let (assigned_perks, assigned_teammates, hud_known_slots) = self.hud_summary();
            return TabApplySummary {
                changed: false,
                outcome: reason,
                fitted_scale,
                read_perks: 0,
                assigned_perks,
                assigned_teammates,
                hud_known_slots,
                read_ms,
                frame_w,
                frame_h,
                ui_scale_pct,
            };
        }

        let (prev_assigned_perks, prev_assigned_teammates) = if self.is_demo {
            (0, 0)
        } else {
            let summary = self.hud_summary();
            (summary.0, summary.1)
        };

        // Only a complete, one-to-one name read can invalidate a previously
        // assigned loadout. Check BEFORE filling gaps from the cached rows.
        let confirmed_remap = rows.len() == 3
            && (1..=3).all(|slot| rows.iter().any(|r| r.name_slot == Some(slot)))
            && rows.iter().any(|row| self.pending_rows.iter().any(|old| {
                old.bound_slot.is_some() && old.bound_slot != row.name_slot
                    && !old.portrait_ambiguous && !row.portrait_ambiguous
                    && old.portrait.as_ref().zip(row.portrait.as_ref())
                        .is_some_and(|(a, b)| a.similarity(b) >= 0.85)
            }));

        let retained: Vec<_> = rows.iter().map(|current| {
            previous_tab_player(current, &rows, &self.pending_rows)
        }).collect();
        let allow_slot0 = rows.len() == 4;
        for (row, previous) in rows.iter_mut().zip(retained) {
            let valid = |j: usize| (allow_slot0 && j < 4) || (!allow_slot0 && (1..=3).contains(&j));
            if let Some(previous) = previous {
                row.name_slot = row
                    .name_slot
                    .filter(|&j| valid(j))
                    .or_else(|| previous.name_slot.filter(|&j| valid(j)));
                row.bound_slot = previous.bound_slot.filter(|&j| valid(j));
                if row.tab_names.is_empty() && !previous.tab_names.is_empty() {
                    row.tab_names = previous.tab_names.clone();
                }
                for (tile, saved) in row.tiles.iter_mut().zip(&previous.tiles) {
                    if tile.is_none() {
                        *tile = saved.clone();
                    }
                }
            } else {
                row.name_slot = row.name_slot.filter(|&j| valid(j));
                row.bound_slot = row.bound_slot.filter(|&j| valid(j));
            }
            row.name_region = Frame::empty();
        }
        // A nickname can correct an owner, but it does not prove that the rest
        // of a fading Tab frame was readable. Check coverage even after OCR.
        let mut own_row = own_row;
        if let Some(own) = own_row.as_mut() {
            own.name_region = Frame::empty();
        }
        let new_total_tiles: usize = rows.iter().flat_map(|r| r.tiles.iter().flatten()).count();
        if prev_assigned_teammates > 0 && !matches!(rows.len(), 3 | 4) {
            if !self.is_demo && self.merge_own_row(own_row, true) {
                self.swf_rev = self.swf_rev.wrapping_add(1);
            }
            let (assigned_perks, assigned_teammates, hud_known_slots) = self.hud_summary();
            return TabApplySummary {
                changed: false,
                outcome: TabOutcome::UnchangedPerks,
                fitted_scale,
                read_perks,
                assigned_perks,
                assigned_teammates,
                hud_known_slots,
                read_ms,
                frame_w,
                frame_h,
                ui_scale_pct,
            };
        }

        let backup_rows = self.pending_rows.clone();
        let backup_allow_slot0 = self.pending_rows_allow_slot0;
        let backup_own = self.own_row.clone();
        let backup_slots = self.slots.clone();
        let backup_complete = self.last_tab_read_complete;
        let backup_unresolved = self.unresolved_rows;
        let backup_status = self.status.clone();
        let backup_is_demo = self.is_demo;
        let rollback_own = (!backup_is_demo && backup_rows.len() == 3)
            .then(|| own_row.clone())
            .flatten();
        let incoming_weaker = !confirmed_remap && new_total_tiles < prev_assigned_perks;

        self.pending_rows = rows;
        self.pending_rows_allow_slot0 = self.pending_rows.len() == 4;
        if self.pending_rows.len() >= 4 {
            self.own_row = None;
        } else {
            self.merge_own_row(own_row, false);
        }
        let mut changed = self.assign_pending_rows();
        if !confirmed_remap && !backup_is_demo
            && self.preserve_bound_slot_tiles(&backup_rows, &backup_slots)
        {
            changed = (1..4).any(|j| !slots_equal(&backup_slots[j], &self.slots[j]));
            if changed || self.unresolved_rows != backup_unresolved {
                let count = self
                    .slots
                    .iter()
                    .flatten()
                    .flat_map(|s| &s.tiles)
                    .flatten()
                    .count();
                let assigned = self.slots.iter().flatten().count();
                let waiting = if self.unresolved_rows {
                    " · ожидаю оставшиеся портреты"
                } else {
                    ""
                };
                self.status = format!("Считано {count} перков для {assigned} тиммейтов{waiting}");
            } else {
                self.status = backup_status.clone();
            }
        }
        let (after_perks, after_teammates, _) = self.hud_summary();
        let slot_lost = !backup_is_demo && any_slot_lost_perks(&backup_slots, &self.slots);
        let gained_metadata = self.unresolved_rows != backup_unresolved
            || self
                .pending_rows
                .iter()
                .map(|r| r.tab_names.len())
                .sum::<usize>()
                > backup_rows.iter().map(|r| r.tab_names.len()).sum::<usize>();
        if prev_assigned_teammates > 0
            && (after_teammates < prev_assigned_teammates
                || (!confirmed_remap
                    && (after_perks < prev_assigned_perks
                        || slot_lost
                        || (incoming_weaker && !changed && !gained_metadata))))
        {
            // Restore previous richer assignment so fading/partial Tab frames NEVER erase displayed perks!
            self.pending_rows = backup_rows;
            self.pending_rows_allow_slot0 = backup_allow_slot0;
            self.own_row = backup_own;
            self.slots = backup_slots;
            self.last_tab_read_complete = backup_complete;
            self.unresolved_rows = backup_unresolved;
            self.status = backup_status;
            self.is_demo = backup_is_demo;
            if !self.is_demo && self.merge_own_row(rollback_own, true) {
                self.swf_rev = self.swf_rev.wrapping_add(1);
            }
            let (assigned_perks, assigned_teammates, hud_known_slots) = self.hud_summary();
            return TabApplySummary {
                changed: false,
                outcome: TabOutcome::UnchangedPerks,
                fitted_scale,
                read_perks,
                assigned_perks,
                assigned_teammates,
                hud_known_slots,
                read_ms,
                frame_w,
                frame_h,
                ui_scale_pct,
            };
        }
        let all_four_perks = matches!(self.pending_rows.len(), 3 | 4)
            && self
                .pending_rows
                .iter()
                .all(|row| row.tiles.iter().all(Option::is_some));
        self.last_tab_read_complete = all_four_perks
            || (!self.unresolved_rows
                && matches!(self.pending_rows.len(), 3 | 4)
                && self.pending_rows.iter().all(|row| row.tiles.iter().any(Option::is_some)));
        self.swf_rev = self.swf_rev.wrapping_add(1);
        let outcome = if self.unresolved_rows {
            TabOutcome::PendingPortraits
        } else if changed {
            TabOutcome::Assigned
        } else {
            TabOutcome::UnchangedPerks
        };
        let (assigned_perks, assigned_teammates, hud_known_slots) = self.hud_summary();
        TabApplySummary {
            changed,
            outcome,
            fitted_scale,
            read_perks,
            assigned_perks,
            assigned_teammates,
            hud_known_slots,
            read_ms,
            frame_w,
            frame_h,
            ui_scale_pct,
        }
    }
}


impl TeammatePerksState {

    /// Pure shared slot-assignment solver used identically by both `assign_pending_rows` and
    /// `unresolved_row_mask_and_taken` so portrait matching, Obsession anchoring, injured fallback,
    /// and 2-of-3 pigeonhole resolution can never drift!
    /// When `allow_unanchored_pigeonhole == false` (OCR pre-masking), 2-of-3 pigeonhole fires
    /// whenever all 3 teammates have distinct portraits (`!any_ambiguous`, e.g. 1 occluded/Dying
    /// HUD slot with 2 unique portraits already matched -> 0 ms OCR!) OR when an explicit anchor
    /// (Obsession or Name OCR) disambiguated a duplicate pair — ensuring unanchored duplicate
    /// pairs still request OCR confirmation.
    pub(super) fn solve_row_assignments(
        &self,
        rows: &[TabRow],
        name_slot_overrides: Option<&[Option<usize>; 4]>,
        allow_unanchored_pigeonhole: bool,
        allow_slot0: bool,
    ) -> ([Option<usize>; 4], [bool; 4]) {
        if rows.is_empty() {
            return ([None; 4], [false; 4]);
        }
        let valid_slot = |j: usize| if allow_slot0 || rows.len() == 4 { j < 4 } else { (1..=3).contains(&j) };
        let effective_name_slot = |i: usize| -> Option<usize> {
            name_slot_overrides
                .map_or_else(|| rows[i].name_slot, |ov| ov[i])
                .filter(|&j| valid_slot(j))
        };
        let mut scores = [[-1.0f32; 4]; 4];
        for (i, row) in rows.iter().enumerate() {
            for (j, hud) in self.hud_portraits.iter().enumerate() {
                if !valid_slot(j) {
                    continue;
                }
                if let Some(tab) = &row.portrait {
                    scores[i][j] = hud.iter().fold(-1.0f32, |best, look| best.max(tab.similarity(look)));
                }
            }
        }
        let raw_scores = scores;
        let name_slots = (0..rows.len()).fold(0u8, |mask, i| {
            mask | effective_name_slot(i).map_or(0, |slot| 1 << slot)
        });
        let mut obsession_anchor: [Option<usize>; 4] = [None; 4];
        if let Some(obs_slot) = self.hud_obsession.filter(|&j| valid_slot(j)) {
            if name_slots & (1 << obs_slot) == 0 {
                let obs_rows: Vec<usize> = rows
                    .iter()
                    .enumerate()
                    .filter_map(|(i, r)| r.is_obsession.then_some(i))
                    .collect();
                if obs_rows.len() == 1 {
                    let oi = obs_rows[0];
                    let slot_taken_by_other = rows
                        .iter()
                        .enumerate()
                        .any(|(i, r)| i != oi && r.bound_slot == Some(obs_slot));
                    let obs_portrait_compat = self.hud_occluded[obs_slot]
                        || raw_scores[oi][obs_slot] >= 0.35
                        || rows[oi].portrait.as_ref().is_some_and(|tab| {
                            self.hud_portraits[obs_slot].iter().any(|look| {
                                (look.has_damage() && tab.compare(look, true) >= 0.35)
                                    || tab.face_similarity(look) >= 0.40
                            })
                        });
                    if effective_name_slot(oi).is_none()
                        && rows[oi].bound_slot.is_none()
                        && !slot_taken_by_other
                        && obs_portrait_compat
                    {
                        obsession_anchor[oi] = Some(obs_slot);
                    }
                }
            }
        }
        let has_explicit_anchor = obsession_anchor.iter().any(Option::is_some) || name_slots != 0;
        let bound: [Option<usize>; 4] = std::array::from_fn(|i| {
            let row = rows.get(i)?;
            effective_name_slot(i)
                .or(obsession_anchor[i])
                .or_else(|| {
                    row.bound_slot
                        .filter(|&j| valid_slot(j) && name_slots & (1 << j) == 0)
                })
        });
        let reserved = bound.into_iter().flatten().fold(0u8, |mask, slot| mask | (1 << slot));
        // An ambiguous row unlocks ONLY when a duplicate teammate row sharing its portrait has been
        // anchored (and no other unbound teammate row shares that portrait). If no duplicate teammate
        // row was anchored (e.g. local-player duplicate or unanchored pair), keep it ambiguous!
        let still_ambiguous: [bool; 4] = std::array::from_fn(|i| {
            let Some(row) = rows.get(i) else { return false };
            if !row.portrait_ambiguous || bound[i].is_some() {
                return false;
            }
            let Some(p) = row.portrait.as_ref() else {
                return true;
            };
            let mut any_dup_bound = false;
            let mut any_dup_unbound = false;
            for (j, other) in rows.iter().enumerate() {
                if j != i && other.portrait.as_ref().is_some_and(|op| p.similarity(op) >= 0.86) {
                    if bound[j].is_some() {
                        any_dup_bound = true;
                    } else {
                        any_dup_unbound = true;
                    }
                }
            }
            any_dup_unbound || !any_dup_bound
        });
        for (i, _row) in rows.iter().enumerate() {
            for j in 0..4 {
                if bound[i] == Some(j) {
                    scores[i][j] = 2.0;
                } else if still_ambiguous[i] || bound[i].is_some() || reserved & (1 << j) != 0 {
                    scores[i][j] = -1.0;
                }
            }
        }
        let mut slots = confident_slots(&scores, rows.len());
        let mut effective_scores = scores;
        let mut fallback = [[-1.0f32; 4]; 4];
        for (i, row) in rows.iter().enumerate() {
            if slots[i].is_some()
                || still_ambiguous[i]
                || effective_name_slot(i).is_some()
                || obsession_anchor[i].is_some()
            {
                continue;
            }
            let Some(tab) = &row.portrait else { continue };
            for (j, looks) in self.hud_portraits.iter().enumerate() {
                if !valid_slot(j)
                    || slots.contains(&Some(j))
                    || reserved & (1 << j) != 0
                {
                    continue;
                }
                for look in looks {
                    if look.has_damage() {
                        fallback[i][j] = fallback[i][j].max(tab.compare(look, true));
                    }
                    // Require stronger evidence from the smaller crop and keep
                    // the usual runner-up margin between competing owners.
                    fallback[i][j] = fallback[i][j].max(tab.face_similarity(look) - 0.06);
                }
            }
        }
        for (i, (slot, alternative)) in slots
            .iter_mut()
            .zip(confident_slots(&fallback, rows.len()))
            .enumerate()
        {
            if slot.is_none() {
                if let Some(j) = alternative {
                    *slot = Some(j);
                    effective_scores[i][j] = effective_scores[i][j].max(fallback[i][j]);
                }
            }
        }
        // With the local player identified and two distinct owners confirmed (via unique/injured
        // portrait, nickname OCR, or Obsession claws), the 3rd remaining teammate is uniquely determined!
        // Never run 2-of-3 pigeonhole when `allow_slot0` is true (e.g. partial 3-row SWF payload where
        // one of the 3 rows may actually be the receiver's own survivor at HUD slot 0!).
        let any_ambiguous = rows.iter().any(|r| r.portrait_ambiguous);
        if (allow_unanchored_pigeonhole || has_explicit_anchor || !any_ambiguous)
            && !allow_slot0
            && rows.len() == 3
            && slots[..3].iter().flatten().count() == 2
        {
            let row = slots[..3].iter().position(Option::is_none).unwrap();
            let hud = (1..=3).find(|&j| !slots.contains(&Some(j))).unwrap();
            if (self.hud_occluded[hud] || !self.hud_portraits[hud].is_empty() || raw_scores[row][hud] >= 0.30)
                && (0..rows.len()).all(|i| {
                    i == row
                        || ((effective_name_slot(i).is_some() || obsession_anchor[i].is_some() || !still_ambiguous[i])
                            && slots[i].is_some_and(|j| effective_scores[i][j] >= 0.55))
                })
            {
                slots[row] = Some(hud);
            }
        } else if (allow_unanchored_pigeonhole || has_explicit_anchor || !any_ambiguous)
            && rows.len() == 4
            && slots[..4].iter().flatten().count() == 3
        {
            let row = slots[..4].iter().position(Option::is_none).unwrap();
            let hud = (0..4).find(|&j| !slots.contains(&Some(j))).unwrap();
            if (self.hud_occluded[hud] || !self.hud_portraits[hud].is_empty() || raw_scores[row][hud] >= 0.30)
                && (0..rows.len()).all(|i| {
                    i == row
                        || ((effective_name_slot(i).is_some() || obsession_anchor[i].is_some() || !still_ambiguous[i])
                            && slots[i].is_some_and(|j| effective_scores[i][j] >= 0.55))
                })
            {
                slots[row] = Some(hud);
            }
        }
        (slots, still_ambiguous)
    }

    /// Exports all known Tab survivor rows (up to 4 including own gold row) for compact SWF sync,
    /// together with a deterministic signature to prevent duplicate broadcasts and echo loops.
    pub fn export_swf_perks(&self) -> Option<(u64, crate::swf::SwfPerksWire)> {
        if self.is_demo || self.pending_rows.is_empty() {
            return None;
        }
        let mut wire_rows = Vec::with_capacity(4);
        let mut sig = 0xcbf2_9ce4_8422_2325u64;
        let mut mix = |v: u64| {
            sig ^= v;
            sig = sig.wrapping_mul(0x0000_0100_0000_01b3);
        };
        let iter = self
            .pending_rows
            .iter()
            .chain(self.own_row.iter())
            .take(4);
        for row in iter {
            let mut perk_ids: [Option<String>; 4] = [None, None, None, None];
            let mut perk_bgs = [[82u8, 52, 100]; 4];
            let mut any_id = false;
            for (pi, tile) in row.tiles.iter().enumerate() {
                if let Some(t) = tile {
                    if let Some(cid) = t.catalog_id {
                        any_id = true;
                        perk_ids[pi] = Some(cid.to_string());
                        perk_bgs[pi] = crate::perk_artwork::tile_rarity_bg(t);
                    }
                }
            }
            if !any_id {
                continue;
            }
            let portrait_q = row
                .portrait
                .as_ref()
                .map(|p| crate::swf::base64_encode(&p.to_quantized_bytes()));
            for id in &perk_ids {
                mix(u64::from(id.is_some()));
                if let Some(s) = id {
                    for &b in s.as_bytes() {
                        mix(u64::from(b));
                    }
                }
            }
            mix(u64::from(row.is_obsession));
            mix(u64::from(portrait_q.is_some()));
            mix(row.tab_names.len() as u64);
            for name in &row.tab_names {
                mix(name.len() as u64);
                for &b in name.as_bytes() {
                    mix(u64::from(b));
                }
            }
            wire_rows.push(crate::swf::SwfPerkRowWire {
                portrait_q,
                perk_ids,
                perk_bgs,
                tab_names: row.tab_names.clone(),
                is_obsession: row.is_obsession,
            });
        }
        if wire_rows.is_empty() {
            return None;
        }
        Some((
            sig,
            crate::swf::SwfPerksWire {
                rows: wire_rows,
                sent_ms: crate::swf::now_epoch_ms(),
            },
        ))
    }

    /// Applies a teammate's synced Tab rows (up to 4 survivors) and remaps them against this
    /// player's own HUD slots `0..4`, automatically excluding own slot `0` and binding slots `1..3`!
    pub fn apply_swf_perks(&mut self, data: &crate::swf::SwfPerksWire, from_nick: &str) -> bool {
        // Fast-exit when this player already has all 3 teammates and all 12 perks bound locally.
        if !self.is_demo && self.all_teammates_assigned() && self.hud_summary().0 >= 12 {
            return false;
        }
        let mut rows: Vec<TabRow> = Vec::with_capacity(4);
        for wr in data.rows.iter().take(4) {
            let portrait = wr
                .portrait_q
                .as_deref()
                .and_then(crate::swf::base64_decode)
                .and_then(|bytes| PortraitFeature::from_quantized_bytes(&bytes));
            let mut tiles: [Option<CapturedTile>; 4] = [None, None, None, None];
            let mut any_tile = false;
            for pi in 0..4 {
                if let Some(id) = wr.perk_ids[pi].as_deref() {
                    if let Some(tile) = crate::perk_artwork::build_tile_from_id(id, wr.perk_bgs[pi]) {
                        tiles[pi] = Some(tile);
                        any_tile = true;
                    }
                }
            }
            if !any_tile {
                continue;
            }
            rows.push(TabRow {
                portrait,
                tiles,
                name_region: Frame::empty(),
                tab_names: wr.tab_names.clone(),
                name_slot: None,
                bound_slot: None,
                portrait_ambiguous: false,
                is_obsession: wr.is_obsession,
            });
        }
        if rows.is_empty() {
            return false;
        }
        for i in 0..rows.len() {
            rows[i].portrait_ambiguous = rows[i].portrait.as_ref().is_some_and(|portrait| {
                rows.iter().enumerate().any(|(j, other)| {
                    j != i
                        && other
                            .portrait
                            .as_ref()
                            .is_some_and(|op| portrait.similarity(op) >= 0.86)
                })
            });
        }
        let (prev_perks, prev_teammates) = if self.is_demo {
            (0, 0)
        } else {
            let s = self.hud_summary();
            (s.0, s.1)
        };
        let pending_tile_count = |list: &[TabRow]| -> usize {
            list.iter().flat_map(|r| r.tiles.iter().flatten()).count()
        };
        let pending_snapshot = |list: &[TabRow]| -> Vec<(Vec<String>, bool, [Option<&'static str>; 4])> {
            list.iter()
                .map(|r| {
                    (
                        r.tab_names.clone(),
                        r.is_obsession,
                        std::array::from_fn(|k| r.tiles[k].as_ref().and_then(|t| t.catalog_id)),
                    )
                })
                .collect()
        };
        let prev_pending_tiles = if self.is_demo { 0 } else { pending_tile_count(&self.pending_rows) };
        let prev_pending_meta = if self.is_demo {
            Vec::new()
        } else {
            pending_snapshot(&self.pending_rows)
        };

        // Merge incoming SWF rows with any existing local/remote rows (preserving tiles, cached
        // Tab names, name_slot/bound_slot, and unmatched existing rows up to 4) so partial reads
        // NEVER wipe richer perks or lose previously OCR'd nicknames!
        if !self.is_demo && (!self.pending_rows.is_empty() || self.own_row.is_some()) {
            let mut existing: Vec<TabRow> = self.pending_rows.clone();
            if existing.len() < 4 {
                if let Some(own) = self.own_row.as_ref() {
                    if own.tiles.iter().any(Option::is_some) {
                        let mut own_anchored = own.clone();
                        // Our own locally-read gold row is guaranteed to be HUD slot 0; anchoring it
                        // immediately disambiguates local-player-duplicate characters during 4-row SWF merge!
                        own_anchored.bound_slot = Some(0);
                        existing.push(own_anchored);
                    }
                }
            }
            let mut used_prev = vec![false; existing.len()];
            let mut merged_rows = rows;
            let inc_has_obs = merged_rows.iter().any(|r| r.is_obsession);
            let row_perk_ids = |r: &TabRow| -> Vec<&'static str> {
                let mut ids: Vec<&'static str> = r
                    .tiles
                    .iter()
                    .flatten()
                    .filter_map(|t| t.catalog_id)
                    .collect();
                ids.sort_unstable();
                ids
            };
            for idx in 0..merged_rows.len() {
                let matched_prev = {
                    let row = &merged_rows[idx];
                    // Prefer unique portrait match (same uniqueness logic as `previous_tab_player`),
                    // falling back to overlapping `tab_names`, then exact perk-ID signature so
                    // duplicate-portrait rows never duplicate or drop a 4th survivor!
                    let mut chosen: Option<usize> = None;
                    if let Some(p) = row.portrait.as_ref() {
                        let dup_in_inc = merged_rows.iter().enumerate().any(|(j, other)| {
                            j != idx && other.portrait.as_ref().is_some_and(|op| p.similarity(op) >= 0.86)
                        });
                        if !dup_in_inc {
                            let cands: Vec<(usize, f32)> = existing
                                .iter()
                                .enumerate()
                                .filter(|&(pi, _)| !used_prev[pi])
                                .filter_map(|(pi, pr)| {
                                    let sim = pr.portrait.as_ref().map(|pp| p.similarity(pp))?;
                                    (sim >= 0.86).then_some((pi, sim))
                                })
                                .collect();
                            if cands.len() == 1 {
                                chosen = Some(cands[0].0);
                            }
                        }
                    }
                    if chosen.is_none() && !row.tab_names.is_empty() {
                        let name_cands: Vec<usize> = existing
                            .iter()
                            .enumerate()
                            .filter(|&(pi, _)| !used_prev[pi])
                            .filter_map(|(pi, pr)| {
                                tab_names_overlap(&row.tab_names, &pr.tab_names).then_some(pi)
                            })
                            .collect();
                        if name_cands.len() == 1 {
                            chosen = Some(name_cands[0]);
                        }
                    }
                    if chosen.is_none() {
                        let inc_ids = row_perk_ids(row);
                        if !inc_ids.is_empty() {
                            chosen = existing
                                .iter()
                                .enumerate()
                                .filter(|&(pi, _)| !used_prev[pi])
                                .find_map(|(pi, pr)| {
                                    let portrait_compat = match (&row.portrait, &pr.portrait) {
                                        (Some(a), Some(b)) => a.similarity(b) >= 0.86,
                                        _ => true,
                                    };
                                    (portrait_compat && row_perk_ids(pr) == inc_ids).then_some(pi)
                                });
                            // Also allow mutually unique non-contradicting partial-subset merge
                            // (e.g. local read had 3/4 perks on a duplicate-portrait survivor and
                            // SWF supplies all 4), requiring uniqueness in BOTH tables so greedy
                            // iteration order can never misbind a duplicate row!
                            if chosen.is_none() {
                                let partial_compat = |a: &TabRow, b: &TabRow| -> bool {
                                    let portrait_compat = match (&a.portrait, &b.portrait) {
                                        (Some(pa), Some(pb)) => pa.similarity(pb) >= 0.86,
                                        _ => true,
                                    };
                                    if !portrait_compat {
                                        return false;
                                    }
                                    if !a.tab_names.is_empty()
                                        && !b.tab_names.is_empty()
                                        && !tab_names_overlap(&a.tab_names, &b.tab_names)
                                    {
                                        return false;
                                    }
                                    let mut matches = 0usize;
                                    let mut conflict = false;
                                    for (ta, tb) in a.tiles.iter().zip(&b.tiles) {
                                        if let (Some(ca), Some(cb)) = (
                                            ta.as_ref().and_then(|t| t.catalog_id),
                                            tb.as_ref().and_then(|t| t.catalog_id),
                                        ) {
                                            if ca == cb {
                                                matches += 1;
                                            } else {
                                                conflict = true;
                                            }
                                        }
                                    }
                                    !conflict && matches >= 2
                                };
                                let partial_cands: Vec<usize> = existing
                                    .iter()
                                    .enumerate()
                                    .filter(|&(pi, _)| !used_prev[pi])
                                    .filter_map(|(pi, pr)| partial_compat(row, pr).then_some(pi))
                                    .collect();
                                if partial_cands.len() == 1 {
                                    let cand_pi = partial_cands[0];
                                    let unique_in_incoming = merged_rows
                                        .iter()
                                        .filter(|other| partial_compat(other, &existing[cand_pi]))
                                        .count()
                                        == 1;
                                    if unique_in_incoming {
                                        chosen = Some(cand_pi);
                                    }
                                }
                            }
                        }
                    }
                    chosen
                };
                if let Some(pi) = matched_prev {
                    used_prev[pi] = true;
                    let prev = &existing[pi];
                    let row = &mut merged_rows[idx];
                    if row.portrait.is_none() {
                        row.portrait = prev.portrait.clone();
                    }
                    for (tile, saved) in row.tiles.iter_mut().zip(&prev.tiles) {
                        if tile.is_none() {
                            *tile = saved.clone();
                        }
                    }
                    for name in &prev.tab_names {
                        if !row.tab_names.contains(name) {
                            row.tab_names.push(name.clone());
                        }
                    }
                    row.name_slot = prev.name_slot.filter(|&j| j < 4);
                    row.bound_slot = prev.bound_slot.filter(|&j| j < 4);
                    if !inc_has_obs {
                        row.is_obsession |= prev.is_obsession;
                    }
                }
            }
            for (pi, mut prev) in existing.into_iter().enumerate() {
                if merged_rows.len() >= 4 {
                    break;
                }
                if !used_prev[pi] && prev.tiles.iter().any(Option::is_some) {
                    if inc_has_obs {
                        prev.is_obsession = false;
                    }
                    merged_rows.push(prev);
                }
            }
            rows = merged_rows;
        }
        // Any SWF payload (1..=4 rows) can include the receiver's own survivor (HUD slot 0),
        // so slot 0 must ALWAYS remain eligible and must NEVER be forced onto slots 1..=3!
        for i in 0..rows.len() {
            rows[i].portrait_ambiguous = rows[i].portrait.as_ref().is_some_and(|portrait| {
                rows.iter().enumerate().any(|(j, other)| {
                    j != i
                        && other
                            .portrait
                            .as_ref()
                            .is_some_and(|op| portrait.similarity(op) >= 0.86)
                })
            });
        }

        let backup_rows = self.pending_rows.clone();
        let backup_allow_slot0 = self.pending_rows_allow_slot0;
        let backup_own = self.own_row.clone();
        let backup_slots = self.slots.clone();
        let backup_complete = self.last_tab_read_complete;
        let backup_unresolved = self.unresolved_rows;
        let backup_status = self.status.clone();
        let backup_is_demo = self.is_demo;

        self.pending_rows = rows;
        self.pending_rows_allow_slot0 = true;
        if self.pending_rows.len() >= 4 {
            self.own_row = None;
        }
        let mut changed = self.assign_pending_rows();
        if !backup_is_demo && self.preserve_bound_slot_tiles(&backup_rows, &backup_slots) {
            changed = (1..4).any(|j| !slots_equal(&backup_slots[j], &self.slots[j]));
        }
        let (after_perks, after_teammates, _) = self.hud_summary();
        let after_pending_tiles = pending_tile_count(&self.pending_rows);
        let slot_lost = !backup_is_demo && any_slot_lost_perks(&backup_slots, &self.slots);
        if (prev_teammates > 0
            && (after_teammates < prev_teammates || after_perks < prev_perks || slot_lost))
            || (!backup_is_demo && after_pending_tiles < prev_pending_tiles)
        {
            self.pending_rows = backup_rows;
            self.pending_rows_allow_slot0 = backup_allow_slot0;
            self.own_row = backup_own;
            self.slots = backup_slots;
            self.last_tab_read_complete = backup_complete;
            self.unresolved_rows = backup_unresolved;
            self.status = backup_status;
            self.is_demo = backup_is_demo;
            return false;
        }
        let pending_changed = backup_is_demo
            || self.pending_rows_allow_slot0 != backup_allow_slot0
            || pending_snapshot(&self.pending_rows) != prev_pending_meta;
        if changed || pending_changed {
            self.swf_rev = self.swf_rev.wrapping_add(1);
        }
        if changed {
            self.status = format!(
                "SWF ({from_nick}): синхронизировано {after_perks} перков для {after_teammates} тиммейтов"
            );
        } else if pending_changed && !self.any_assigned() && !self.pending_rows.is_empty() {
            self.status = format!(
                "SWF ({from_nick}): получены перки — ожидаю портреты на HUD"
            );
        }
        changed || pending_changed
    }

    pub(super) fn assign_pending_rows(&mut self) -> bool {
        if self.pending_rows.is_empty() { return false; }
        let allow_slot0 = self.pending_rows.len() == 4 || self.pending_rows_allow_slot0;
        let (slots, _) = self.solve_row_assignments(&self.pending_rows, None, true, allow_slot0);
        self.unresolved_rows = self.pending_rows.iter().zip(slots).any(|(row, owner)| {
            owner.is_none() && row.tiles.iter().any(Option::is_some)
        });
        let full_party_rows = self.pending_rows.len() == 4
            || (!self.pending_rows_allow_slot0 && self.pending_rows.len() == 3);
        if !self.unresolved_rows
            && full_party_rows
            && self.pending_rows.iter().all(|row| row.tiles.iter().any(Option::is_some))
        {
            self.last_tab_read_complete = true;
        }
        if self.is_demo && !slots.iter().zip(&self.pending_rows).any(|(owner, row)| {
            owner.is_some_and(|j| j != 0) && row.tiles.iter().any(Option::is_some)
        }) {
            return false;
        }
        if self.is_demo {
            self.is_demo = false;
            self.swf_rev = self.swf_rev.wrapping_add(1);
        }
        let mut next = [None, None, None, None];
        for (row, owner) in self.pending_rows.iter_mut().zip(slots) {
            row.bound_slot = owner;
            if let Some(j) = owner.filter(|&j| j != 0 && row.tiles.iter().any(Option::is_some)) {
                next[j] = Some(&row.tiles);
            }
        }
        let mut changed = false;
        for (slot, tiles) in self.slots.iter_mut().zip(next) {
            let same = match (&*slot, tiles) {
                (None, None) => true,
                (Some(slot), Some(tiles)) => tiles_equal(&slot.tiles, tiles),
                _ => false,
            };
            if !same {
                *slot = tiles.map(|tiles| TeammateSlotPerks { tiles: tiles.clone() });
                changed = true;
            }
        }
        if changed {
            let count = self.slots.iter().flatten().flat_map(|s| &s.tiles).flatten().count();
            let assigned = self.slots.iter().flatten().count();
            let waiting = if self.unresolved_rows { " · ожидаю оставшиеся портреты" } else { "" };
            self.status = format!("Считано {count} перков для {assigned} тиммейтов{waiting}");
        } else if self.unresolved_rows && !self.any_assigned() {
            self.status = "Таблица считана — ожидаю портреты тиммейтов на HUD".into();
        }
        changed
    }
}

#[cfg(test)]
mod preview_fallback_tests {
    use super::*;

    #[test]
    fn partial_live_teammate_perks_fill_missing_preview_slots_from_sample() {
        let sample = TeammatePerksState::sample_preview_state();
        assert!(sample.all_assigned());

        let mut partial = TeammatePerksState::new();
        partial.slots[1] = sample.slots[3].clone();
        assert!(partial.any_assigned());
        assert!(!partial.all_assigned());

        let merged = partial.with_sample_fallback_slots(&sample);
        assert!(merged.all_assigned());
        assert!(merged.slots[1].is_some());
        assert!(merged.slots[2].is_some());
        assert!(merged.slots[3].is_some());
        // Live slot 1 must keep its own tiles rather than being replaced by sample slot 1.
        assert!(tiles_equal(
            &merged.slots[1].as_ref().unwrap().tiles,
            &sample.slots[3].as_ref().unwrap().tiles,
        ));
    }
}
