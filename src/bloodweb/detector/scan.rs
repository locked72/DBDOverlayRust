use super::super::*;
use super::{BloodwebDetector, WebLayout};

impl BloodwebDetector {
    /// Ultra-fast (< 1 ms) within-level state update on a locked-in Bloodweb layout:
    /// verifies the center is still present, refreshes every node's Available/Purchased/Locked ring state,
    /// prunes Entity-swallowed nodes (thick pitch-black smoky rim), and preserves stable icon IDs & graph edges!
    /// Returns `None` if the web transitioned or no confirmed available nodes remain (triggering a full rescan).
    pub(in crate::bloodweb) fn refresh_cached_web_states(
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
    pub(in crate::bloodweb) fn refresh_cached_web_states_with_rematch(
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
        let probe_shrunk_purchased = |x: i32, y: i32, cur_r: i32, allow_weak_red: bool| -> Option<(i32, f32, f32)> {
            let mut prev_r = cur_r;
            let shrunk_from_center = ((center.2 as f32 * 0.60).round() as i32).max(10);
            let candidates = [
                ((cur_r as f32 * 0.76).round() as i32).max(10),
                ((cur_r as f32 * 0.66).round() as i32).max(10),
                ((cur_r as f32 * 0.58).round() as i32).max(10),
                shrunk_from_center,
            ];
            for shrunk_r in candidates {
                if shrunk_r < prev_r - 1 {
                    prev_r = shrunk_r;
                    let (sr, sg) = Self::ring_fractions(frame, x, y, shrunk_r);
                    if node_ring_state(sr, sg) == BwNodeState::Purchased || (allow_weak_red && sr > 0.25) {
                        return Some((shrunk_r, sr, sg));
                    }
                }
            }
            None
        };
        let has_inner_red_hint = |x: i32, y: i32| -> bool {
            let rf = (center.2 as f32 * 0.60).max(10.0);
            let mut hits = 0u32;
            for step in 0..8usize {
                let (ca, sa) = trig[step * 8];
                let px = (x as f32 + ca * rf).round() as i32;
                let py = (y as f32 + sa * rf).round() as i32;
                if px >= 0 && py >= 0 && px < w && py < h {
                    let (b, g, r) = frame.pixel_bgr(px as u32, py as u32);
                    if is_red_ring_bgr(b, g, r) {
                        hits += 1;
                        if hits >= 3 {
                            return true;
                        }
                    }
                }
            }
            false
        };
        for (idx, node) in updated.iter_mut().enumerate().skip(1) {
            let prev_state = node.state;
            let (mut red, mut gold) = Self::ring_fractions(frame, node.x, node.y, node.radius);
            let mut next_state = node_ring_state(red, gold);
            // DBD 10.3.x shrinks Purchased nodes from full size (~0.90*base_r) to ~0.60*base_r ~150ms
            // after turning red. Probe shrunk radii for Available, already-Purchased (which may shrink
            // on the poll AFTER turning red!), AND Locked nodes that show an inner crimson hint during
            // rapid Center Auto-Buy sweeps (zero extra ring_fractions work on untouched Locked nodes!).
            let can_shrink = (node.radius as f32) >= (center.2 as f32 * 0.64);
            if next_state != BwNodeState::Purchased
                && can_shrink
                && (prev_state == BwNodeState::Available
                    || (prev_state == BwNodeState::Purchased && red <= 0.25)
                    || (prev_state == BwNodeState::Locked
                        && next_state == BwNodeState::Locked
                        && has_inner_red_hint(node.x, node.y)))
            {
                let allow_weak = prev_state == BwNodeState::Purchased;
                if let Some((shrunk_r, sr, sg)) = probe_shrunk_purchased(node.x, node.y, node.radius, allow_weak) {
                    red = sr;
                    gold = sg;
                    next_state = BwNodeState::Purchased;
                    node.radius = shrunk_r;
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
                    // Trust the full-brightness match whenever it identifies an icon OR positively
                    // confirms a Perk via `NodeBadge::PerkTier` (dimmed Locked perks can fall below
                    // the bright-tick threshold and falsely match a catalog add-on/item).
                    if prev_id.is_some() && updated[idx].icon_id.is_none() && !updated[idx].is_perk {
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

    pub(in crate::bloodweb) fn scan_view(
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

/// Matches a single Bloodweb node against the catalog using two crop radii (tight 0.74 inner crop
/// immune to campfire/edge bleed + wider 0.84 crop for near-tied siblings like Commodious vs Mechanic's Toolbox).
pub(in crate::bloodweb) fn match_single_node_icon(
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
                    // Allow headroom for the 16x16 ZNCC shading adjustment (+0.035 max) + rarity bonus
                    // (+0.025 max), AND on Pass 1 keep an extra 0.04 margin so near-tied sibling
                    // runner-ups still update `pass_second` and trigger Pass 2 disambiguation!
                    let min_needed = if pass_i == 0 {
                        (best_sc - 0.105).max(0.66)
                    } else {
                        (best_sc - 0.065).max(0.66)
                    };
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

