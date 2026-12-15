use super::*;

/// Phase-scoped stall watchdog for the Auto Bloodweb bot loop.
/// Isolates transient Level 50 -> Prestige -> Reward Modal -> Level 1 fade-in stalls so an animation
/// wait during Prestige can NEVER carry over and trip `no_avail` / `settle` / `capture` kill limits!
#[derive(Debug, Default)]
pub(super) struct BwLoopWatchdog {
    pub(super) capture_stalls: u32,
    pub(super) no_avail_stalls: u32,
    pub(super) settle_stalls: u32,
    pub(super) prestige_confirm_stalls: u32,
    pub(super) missing_center_stalls: u32,
    pub(super) missing_center_since: Option<Instant>,
    pub(super) prestige_wait_since: Option<Instant>,
}

impl BwLoopWatchdog {
    pub(super) fn reset_all(&mut self) {
        self.capture_stalls = 0;
        self.no_avail_stalls = 0;
        self.settle_stalls = 0;
        self.prestige_confirm_stalls = 0;
        self.missing_center_stalls = 0;
        self.missing_center_since = None;
        self.prestige_wait_since = None;
    }

    pub(super) fn on_prestige_clicked(&mut self, now: Instant) {
        self.reset_all();
        self.prestige_wait_since = Some(now);
    }

    pub(super) fn on_reward_ok_clicked(&mut self, now: Instant) {
        self.reset_all();
        self.prestige_wait_since = Some(now);
    }

    pub(super) fn on_valid_frame(&mut self) {
        self.capture_stalls = 0;
    }

    pub(super) fn note_missing_center(&mut self, now: Instant) {
        self.missing_center_stalls += 1;
        self.missing_center_since.get_or_insert(now);
    }

    pub(super) fn on_center_seen(&mut self, is_prestige: bool, avail_cnt: usize) {
        self.missing_center_stalls = 0;
        self.missing_center_since = None;
        if !is_prestige {
            self.prestige_confirm_stalls = 0;
            if avail_cnt > 0 {
                self.no_avail_stalls = 0;
                self.prestige_wait_since = None;
            }
        }
    }

    pub(super) fn on_level_ready(&mut self) {
        self.reset_all();
    }

    pub(super) fn missing_center_exceeded(&self, now: Instant) -> bool {
        if let Some(since) = self.prestige_wait_since {
            // Post-Prestige animation + P1-P9 reward modals + BHVR server sync can legitimately take 10-20s!
            now.saturating_duration_since(since) >= Duration::from_secs(24) && self.missing_center_stalls >= 55
        } else {
            self.missing_center_stalls >= 55
                && self
                    .missing_center_since
                    .is_none_or(|s| now.saturating_duration_since(s) >= Duration::from_millis(7500))
        }
    }
}

/// Saturated warm-gold ring predicate (classic/ReShade Available rings & badge exclusion).
#[inline]
pub(super) fn is_gold_ring_hsv(hh: u8, ss: u8, vv: u8) -> bool {
    (15..=40).contains(&hh) && ss >= 35 && vv > 125
}

/// Fast-path integer prefilter for saturated warm-gold ring BGR pixels.
#[inline]
pub(super) fn is_vivid_gold_ring_bgr(b: u8, g: u8, r: u8) -> bool {
    let max_c = r.max(g).max(b);
    if max_c <= 125 || b >= max_c {
        return false;
    }
    let (hh, ss, vv) = bgr_to_hsv_cv(b, g, r);
    is_gold_ring_hsv(hh, ss, vv)
}

/// Pale parchment-cream Available ring predicate for DBD 10.3.0 Winter Snow / cool-fog lobbies
/// (where cool ambient fog alpha-blends the cream Available ring down to `S=14..34` and `H=15..55`).
/// Strictly paired with `gold_ring_support(..., true) >= 0.58` circular radial ridge verification!
#[inline]
pub(super) fn is_pale_gold_ring_bgr(b: u8, g: u8, r: u8) -> bool {
    let max_c = r.max(g).max(b);
    if max_c <= 130 || (b > r.saturating_add(14) && b > g.saturating_add(10)) {
        return false;
    }
    let (hh, ss, vv) = bgr_to_hsv_cv(b, g, r);
    ((15..=55).contains(&hh) && ss >= 14 && vv >= 130)
        || (ss <= 38 && vv >= 152 && (hh <= 55 || hh >= 170))
}

/// Combined Available-edge pixel predicate (warm gold or pale parchment) for connector stripe detection.
#[inline]
pub(super) fn is_gold_ring_bgr(b: u8, g: u8, r: u8) -> bool {
    is_vivid_gold_ring_bgr(b, g, r) || is_pale_gold_ring_bgr(b, g, r)
}

/// Purchased Crimson Ring predicate (strict against pink/iridescent rarity & campfire glow).
#[inline]
pub(super) fn is_red_ring_hsv(hh: u8, ss: u8, vv: u8) -> bool {
    (hh < 10 || hh > 172) && ss > 150 && vv > 75
}

/// Fast-path integer prefilter for crimson ring BGR pixels (skips ~92% of pixels before float HSV!).
#[inline]
pub(super) fn is_red_ring_bgr(b: u8, g: u8, r: u8) -> bool {
    if r <= 75 || r <= g || r <= b {
        return false;
    }
    let (hh, ss, vv) = bgr_to_hsv_cv(b, g, r);
    is_red_ring_hsv(hh, ss, vv)
}

#[inline]
pub(super) fn rarities_compatible(detected: &str, catalog: &str) -> bool {
    detected == catalog || (detected == "yellow" && matches!(catalog, "green" | "brown" | "event"))
}

#[inline]
pub(super) fn near_cursor(pos: Option<(i32, i32)>, target: (i32, i32), tol: i32) -> bool {
    pos.is_some_and(|(x, y)| (x - target.0).abs() <= tol && (y - target.1).abs() <= tol)
}

#[derive(Clone, Copy)]
pub(super) struct FramingMetrics {
    pub(super) valley: f32,
    pub(super) regular: f32,
    pub(super) dark_ring: f32,
    pub(super) opposite_dark: f32,
}

/// Ultra-fast 16-angle × 5-scale variant of `framing_metrics` (~10x faster) used ONLY during
/// coarse candidate center & radius refinement; surviving candidates are always verified with
/// exact 64-angle × 11-scale `framing_metrics`.
pub(super) fn framing_metrics_fast(gray: &GrayImage, x: i32, y: i32, r: i32) -> FramingMetrics {
    let w = gray.width as i32;
    let h = gray.height as i32;
    let stride = gray.width as usize;
    let data = &gray.data;
    let trig = trig_table_64();
    let delta = if r <= 28 {
        (2.0 + (r - 16).max(0) as f32 * (2.0 / 12.0)).clamp(2.0, 4.0)
    } else {
        (r as f32 * 0.105).clamp(4.0, 9.0)
    };
    let max_reach = (r as f32 * 1.28 + delta + 2.0).ceil() as i32;
    let interior = x >= max_reach && y >= max_reach && x + max_reach < w && y + max_reach < h;
    let xf = x as f32 + 0.5;
    let yf = y as f32 + 0.5;
    let max_x = w - 1;
    let max_y = h - 1;

    let mut max_valley = 0u32;
    let mut max_regular = 0u32;
    let mut max_dark = 0u32;

    for sc in [0.78f32, 0.85, 0.92, 0.99, 1.06, 1.13, 1.20, 1.27] {
        let rad = r as f32 * sc;
        let r0 = rad - delta;
        let r2 = rad + delta;
        let mut valley_cnt = 0u32;
        let mut edge_cnt = 0u32;
        let mut dark_cnt = 0u32;
        if interior {
            for ai in (0..64).step_by(4) {
                let (ca, sa) = trig[ai];
                let x0 = (xf + r0 * ca) as usize;
                let y0 = (yf + r0 * sa) as usize;
                let x1 = (xf + rad * ca) as usize;
                let y1 = (yf + rad * sa) as usize;
                let x2 = (xf + r2 * ca) as usize;
                let y2 = (yf + r2 * sa) as usize;
                let v0 = i32::from(data[y0 * stride + x0]);
                let v1 = i32::from(data[y1 * stride + x1]);
                let v2 = i32::from(data[y2 * stride + x2]);
                if v0 - v1 > 9 && v2 - v1 > 9 { valley_cnt += 1; }
                if (v2 - v0).abs() > 15 { edge_cnt += 1; }
                if v1 < 35 { dark_cnt += 1; }
            }
        } else {
            let xfb = x as f32;
            let yfb = y as f32;
            for ai in (0..64).step_by(4) {
                let (ca, sa) = trig[ai];
                let x0 = ((xfb + r0 * ca).round() as i32).clamp(0, max_x) as usize;
                let y0 = ((yfb + r0 * sa).round() as i32).clamp(0, max_y) as usize;
                let x1 = ((xfb + rad * ca).round() as i32).clamp(0, max_x) as usize;
                let y1 = ((yfb + rad * sa).round() as i32).clamp(0, max_y) as usize;
                let x2 = ((xfb + r2 * ca).round() as i32).clamp(0, max_x) as usize;
                let y2 = ((yfb + r2 * sa).round() as i32).clamp(0, max_y) as usize;
                let v0 = i32::from(data[y0 * stride + x0]);
                let v1 = i32::from(data[y1 * stride + x1]);
                let v2 = i32::from(data[y2 * stride + x2]);
                if v0 - v1 > 9 && v2 - v1 > 9 { valley_cnt += 1; }
                if (v2 - v0).abs() > 15 { edge_cnt += 1; }
                if v1 < 35 { dark_cnt += 1; }
            }
        }
        max_valley = max_valley.max(valley_cnt);
        max_regular = max_regular.max(edge_cnt);
        max_dark = max_dark.max(dark_cnt);
    }

    FramingMetrics {
        valley: max_valley as f32 / 16.0,
        regular: max_regular as f32 / 16.0,
        dark_ring: max_dark as f32 / 16.0,
        opposite_dark: 0.0,
    }
}

/// Scale-invariant port of AutoBloodWeb's `node_validation.framing(gray, x, y, r)`
pub(super) fn framing_metrics(gray: &GrayImage, x: i32, y: i32, r: i32) -> FramingMetrics {
    let w = gray.width as i32;
    let h = gray.height as i32;
    let stride = gray.width as usize;
    let data = &gray.data;
    let trig = trig_table_64();
    let delta = if r <= 28 {
        (2.0 + (r - 16).max(0) as f32 * (2.0 / 12.0)).clamp(2.0, 4.0)
    } else {
        (r as f32 * 0.105).max(4.0).min(9.0)
    };
    let max_reach = (r as f32 * 1.28 + delta + 2.0).ceil() as i32;
    let interior = x >= max_reach && y >= max_reach && x + max_reach < w && y + max_reach < h;
    let xf = x as f32;
    let yf = y as f32;
    let max_x = w - 1;
    let max_y = h - 1;

    let mut max_valley = 0u32;
    let mut max_regular = 0u32;
    let mut max_dark = 0u32;
    let mut max_opp = 0u32;

    let mut sc = 0.76f32;
    while sc <= 1.28 {
        let rad = r as f32 * sc;
        let r0 = rad - delta;
        let r2 = rad + delta;
        let mut valley_cnt = 0u32;
        let mut edge_cnt = 0u32;
        let mut dark_cnt = 0u32;
        let mut dark_bits = 0u64;
        if interior {
            for (i, &(ca, sa)) in trig.iter().enumerate() {
                let x0 = (xf + r0 * ca).round() as usize;
                let y0 = (yf + r0 * sa).round() as usize;
                let x1 = (xf + rad * ca).round() as usize;
                let y1 = (yf + rad * sa).round() as usize;
                let x2 = (xf + r2 * ca).round() as usize;
                let y2 = (yf + r2 * sa).round() as usize;
                let v0 = i32::from(data[y0 * stride + x0]);
                let v1 = i32::from(data[y1 * stride + x1]);
                let v2 = i32::from(data[y2 * stride + x2]);
                if v0 - v1 > 9 && v2 - v1 > 9 {
                    valley_cnt += 1;
                }
                if (v2 - v0).abs() > 15 {
                    edge_cnt += 1;
                }
                if v1 < 35 {
                    dark_cnt += 1;
                    dark_bits |= 1u64 << i;
                }
            }
        } else {
            for (i, &(ca, sa)) in trig.iter().enumerate() {
                let x0 = ((xf + r0 * ca).round() as i32).clamp(0, max_x) as usize;
                let y0 = ((yf + r0 * sa).round() as i32).clamp(0, max_y) as usize;
                let x1 = ((xf + rad * ca).round() as i32).clamp(0, max_x) as usize;
                let y1 = ((yf + rad * sa).round() as i32).clamp(0, max_y) as usize;
                let x2 = ((xf + r2 * ca).round() as i32).clamp(0, max_x) as usize;
                let y2 = ((yf + r2 * sa).round() as i32).clamp(0, max_y) as usize;
                let v0 = i32::from(data[y0 * stride + x0]);
                let v1 = i32::from(data[y1 * stride + x1]);
                let v2 = i32::from(data[y2 * stride + x2]);
                if v0 - v1 > 9 && v2 - v1 > 9 {
                    valley_cnt += 1;
                }
                if (v2 - v0).abs() > 15 {
                    edge_cnt += 1;
                }
                if v1 < 35 {
                    dark_cnt += 1;
                    dark_bits |= 1u64 << i;
                }
            }
        }
        let opp_cnt = ((dark_bits >> 32) & dark_bits).count_ones();
        max_valley = max_valley.max(valley_cnt);
        max_regular = max_regular.max(edge_cnt);
        max_dark = max_dark.max(dark_cnt);
        max_opp = max_opp.max(opp_cnt);
        sc += 0.05;
    }

    FramingMetrics {
        valley: max_valley as f32 / 64.0,
        regular: max_regular as f32 / 64.0,
        dark_ring: max_dark as f32 / 64.0,
        opposite_dark: max_opp as f32 / 32.0,
    }
}

/// Measures thick pitch-black smoky Entity-consumed rim fraction.
/// Requires >= 2 of 3 concentric radii (0.84, 0.94, 1.04) to be pitch black (< 22) at each angle,
/// so a normal Locked node's thin 2px border against a dark night sky is NEVER falsely rejected!
pub(super) fn dark_rim_fraction(gray: &GrayImage, x: i32, y: i32, r: i32) -> f32 {
    let w = gray.width as i32;
    let h = gray.height as i32;
    let trig = trig_table_64();
    let rf = r as f32;
    let mut thick_hits = 0u32;
    for &(ca, sa) in trig.iter() {
        let mut dark_bands = 0u32;
        for sc in [0.84f32, 0.94, 1.04] {
            let px = (x as f32 + ca * rf * sc).round().clamp(0.0, (w - 1) as f32) as usize;
            let py = (y as f32 + sa * rf * sc).round().clamp(0.0, (h - 1) as f32) as usize;
            if gray.data[py * gray.width as usize + px] < 22 {
                dark_bands += 1;
            }
        }
        if dark_bands >= 2 {
            thick_hits += 1;
        }
    }
    thick_hits as f32 / 64.0
}

pub(super) fn inner_contrast(gray: &GrayImage, x: i32, y: i32, r: i32) -> f32 {
    let inner_r = ((r as f32 * 0.65).round() as i32).max(6);
    let inner_r2 = inner_r * inner_r;
    let w = gray.width as i32;
    let h = gray.height as i32;
    let mut hist = [0u32; 256];
    let mut cnt = 0u32;
    for dy in (-inner_r..=inner_r).step_by(2) {
        let py = y + dy;
        if py < 0 || py >= h {
            continue;
        }
        let row = py as usize * gray.width as usize;
        for dx in (-inner_r..=inner_r).step_by(2) {
            if dx * dx + dy * dy > inner_r2 {
                continue;
            }
            let px = x + dx;
            if px >= 0 && px < w {
                hist[gray.data[row + px as usize] as usize] += 1;
                cnt += 1;
            }
        }
    }
    if cnt < 12 {
        return 0.0;
    }
    let t15 = (cnt * 15) / 100;
    let t90 = (cnt * 90) / 100;
    let mut acc = 0u32;
    let mut p15 = 0.0f32;
    let mut p90 = 255.0f32;
    let mut got15 = false;
    for (v, &c) in hist.iter().enumerate() {
        acc += c;
        if !got15 && acc > t15 {
            p15 = v as f32;
            got15 = true;
        }
        if acc > t90 {
            p90 = v as f32;
            break;
        }
    }
    p90 - p15
}

pub(super) fn frame_mean_luma(frame: &Frame) -> f32 {
    if !frame.is_valid() {
        return 0.0;
    }
    let mut sum = 0u64;
    let mut cnt = 0u64;
    for row in frame.rows().step_by(8) {
        for px in row.chunks_exact(4).step_by(8) {
            sum += (u64::from(px[0]) * 29 + u64::from(px[1]) * 150 + u64::from(px[2]) * 77) >> 8;
            cnt += 1;
        }
    }
    if cnt == 0 { 0.0 } else { sum as f32 / cnt as f32 }
}

/// Exact port of AutoBloodWeb's `BloodwebDetector._edges` (detects unpurchased dark-bordered gray connectors + purchased red lines!)
pub(super) fn detect_bloodweb_edges(
    frame: &Frame, gray: &GrayImage, nodes: &[BwNode], layout: WebLayout,
) -> Vec<(usize, usize)> {
    let mut edges = Vec::new();
    let w = frame.width as i32;
    let h = frame.height as i32;
    let gw = gray.width as usize;

    let sample_gray = |px: f32, py: f32| -> f32 {
        let xi = px.round().clamp(0.0, (w - 1) as f32) as usize;
        let yi = py.round().clamp(0.0, (h - 1) as f32) as usize;
        gray.data[yi * gw + xi] as f32
    };
    let is_red_px = |px: f32, py: f32| -> bool {
        let xi = px.round().clamp(0.0, (w - 1) as f32) as u32;
        let yi = py.round().clamp(0.0, (h - 1) as f32) as u32;
        let (b, g, r) = frame.pixel_bgr(xi, yi);
        is_red_ring_bgr(b, g, r)
    };
    let is_gold_px = |px: f32, py: f32| -> bool {
        let xi = px.round().clamp(0.0, (w - 1) as f32) as u32;
        let yi = py.round().clamp(0.0, (h - 1) as f32) as u32;
        let (b, g, r) = frame.pixel_bgr(xi, yi);
        is_gold_ring_bgr(b, g, r)
    };

    let center_r = nodes.first().map(|n| n.radius as f32).unwrap_or(0.0);
    for i in 0..nodes.len() {
        let a = &nodes[i];
        for j in (i + 1)..nodes.len() {
            let b = &nodes[j];
            // Center never connects directly to Ring 3 (avoid Ring 1<->3 pruning because 10.3.0 Outlined
            // Ring 2 nodes can sit past 6.4*base_r and get labeled `ring = 3`).
            if (a.ring == 0 && b.ring == 3) || (a.ring == 3 && b.ring == 0) {
                continue;
            }
            let dx = (b.x - a.x) as f32;
            let dy = (b.y - a.y) as f32;
            let dist = (dx * dx + dy * dy).sqrt();
            let radius = (a.radius + b.radius) as f32 * 0.5;
            // Use `center_r * 0.85` floor for the max-edge-length gate so smaller inner radii at 70-80%
            // UI scale never clip valid Ring-1 <-> Ring-2 cross-edges (dropping an entire subtree in BFS!).
            let max_edge_r = radius.max(center_r * 0.85);
            if dist < radius * 2.1 || dist > max_edge_r * 6.4 {
                continue;
            }
            if layout == WebLayout::Outlined && a.state == BwNodeState::Center
                && dist > a.radius as f32 * 3.85
            {
                continue;
            }

            // Obstruction test: reject segment if another node sits on it
            let mut obstructed = false;
            let dist2 = dist * dist;
            for (k, c) in nodes.iter().enumerate() {
                if k == i || k == j {
                    continue;
                }
                let cdx = (c.x - a.x) as f32;
                let cdy = (c.y - a.y) as f32;
                let pos = (cdx * dx + cdy * dy) / dist2;
                if pos > 0.0 && pos < 1.0 {
                    let rx = cdx - pos * dx;
                    let ry = cdy - pos * dy;
                    let obs_r = c.radius as f32 * if layout == WebLayout::Outlined { 0.55 } else { 0.90 };
                    if rx * rx + ry * ry < obs_r * obs_r {
                        obstructed = true;
                        break;
                    }
                }
            }
            if obstructed {
                continue;
            }

            let trim = |r: i32| {
                if r <= 28 {
                    (3.6 + (r - 16).max(0) as f32 * (2.4 / 12.0)).clamp(3.6, 6.0)
                } else {
                    (r as f32 * 0.155).max(6.0).min(11.0)
                }
            };
            let start = (a.radius as f32 + trim(a.radius)) / dist;
            let end = 1.0 - (b.radius as f32 + trim(b.radius)) / dist;
            if start >= end {
                continue;
            }

            let nx = -dy / dist;
            let ny = dx / dist;
            let owned = |node: &BwNode| matches!(node.state, BwNodeState::Center | BwNodeState::Purchased);
            if layout == WebLayout::Outlined {
                // A real connector has a narrow lighter fill bounded by two dark rails.
                // Check a continuous run along its length to reject floor seams and text.
                let can_have_red = (owned(a) && (owned(b) || b.state == BwNodeState::Available))
                    || (owned(b) && a.state == BwNodeState::Available);
                let can_have_gold = (owned(a) && b.state == BwNodeState::Available)
                    || (owned(b) && a.state == BwNodeState::Available);
                let mut found = false;
                // At 70-80% UI scale or 720p (`radius < 26`), the connector bright core is ~1.5px wide,
                // so 0.08*r (~1.85px) can straddle the centerline; use finer 0.05*r (~1.1px) steps!
                let offsets: &[f32] = if radius < 26.0 {
                    &[0.0, -0.05, 0.05, -0.10, 0.10, -0.15, 0.15, -0.20, 0.20, -0.25, 0.25]
                } else {
                    &[0.0, -0.08, 0.08, -0.16, 0.16, -0.24, 0.24]
                };
                for &offset in offsets {
                    let mut hits = 0;
                    for i in 0..18 {
                        let t = start + (end - start) * ((i as f32 + 0.5) / 18.0);
                        let x = a.x as f32 + dx * t;
                        let y = a.y as f32 + dy * t;
                        let sample = |side: f32| {
                            let delta = (offset + side) * radius;
                            sample_gray(x + nx * delta, y + ny * delta)
                        };
                        // At 70–80% UI scale or 720p (`radius < 26`), the connector inner fill is only
                        // ~1.5–2px wide so ±0.045*r steps onto the dark rail; sample the centerline directly!
                        let fill = if radius < 26.0 {
                            sample(0.0)
                        } else {
                            (sample(0.0) + sample(-0.045) + sample(0.045)) / 3.0
                        };
                        let rail = |sign: f32| [0.10, 0.15, 0.20, 0.25].into_iter()
                            .map(|side| sample(side * sign)).fold(255.0, f32::min);
                        let background = sample(-0.37).min(sample(0.37));
                        let contrast = fill - rail(-1.0).max(rail(1.0));
                        let red = |side: f32| {
                            let delta = (offset + side) * radius;
                            is_red_px(x + nx * delta, y + ny * delta)
                        };
                        let gold = |side: f32| {
                            let delta = (offset + side) * radius;
                            is_gold_px(x + nx * delta, y + ny * delta)
                        };
                        let outlined = contrast >= 16.0 && (fill >= background + 4.0 || contrast >= 37.0);
                        let red_stripe = !outlined
                            && can_have_red
                            && (red(0.0) || red(-0.08) || red(0.08))
                            && !red(-0.42) && !red(0.42);
                        let gold_stripe = !outlined
                            && !red_stripe
                            && can_have_gold
                            && (gold(0.0) || gold(-0.08) || gold(0.08))
                            && !gold(-0.42) && !gold(0.42);
                        if outlined || red_stripe || gold_stripe {
                            hits += 1;
                        } else if hits + (17 - i) < 12 {
                            // Mathematically impossible to reach 12/18 hits -> exact early exit!
                            break;
                        }
                    }
                    if hits >= 12 {
                        found = true;
                        break;
                    }
                }
                if found {
                    edges.push((a.id, b.id));
                }
                continue;
            }
            let samples = 26usize;
            let mut contrast_gt10 = 0u32;
            let mut contrast_gt15 = 0u32;
            let mut contrast_sum = 0.0f32;
            let mut colored_cnt = 0u32;
            let mut red_center_cnt = 0u32;
            let mut red_side_p_cnt = 0u32;
            let mut red_side_m_cnt = 0u32;

            for s in 0..samples {
                let t = start + (end - start) * (s as f32 / (samples - 1) as f32);
                let cx = a.x as f32 + dx * t;
                let cy = a.y as f32 + dy * t;

                // Minimum gray across the narrow connector stripe [-0.15*r .. +0.15*r]
                let mut stripe = 255.0f32;
                for oi in -4..=4 {
                    let off = (oi as f32 / 4.0) * radius * 0.15;
                    stripe = stripe.min(sample_gray(cx + nx * off, cy + ny * off));
                }
                let side_avg = (sample_gray(cx + nx * radius * 0.32, cy + ny * radius * 0.32)
                    + sample_gray(cx - nx * radius * 0.32, cy - ny * radius * 0.32))
                    * 0.5;
                let c_val = side_avg - stripe;
                if c_val > 10.0 {
                    contrast_gt10 += 1;
                }
                if c_val > 15.0 {
                    contrast_gt15 += 1;
                }
                contrast_sum += c_val;

                let xi = cx.round().clamp(0.0, (w - 1) as f32) as u32;
                let yi = cy.round().clamp(0.0, (h - 1) as f32) as u32;
                let (bb, gg, rr) = frame.pixel_bgr(xi, yi);
                let (hh, ss, vv) = bgr_to_hsv_cv(bb, gg, rr);
                if ss > 30 && vv > 38 && (hh < 42 || hh > 170) {
                    colored_cnt += 1;
                }
                if is_red_ring_hsv(hh, ss, vv) {
                    red_center_cnt += 1;
                }
                if is_red_px(cx + nx * radius * 0.5, cy + ny * radius * 0.5) {
                    red_side_p_cnt += 1;
                }
                if is_red_px(cx - nx * radius * 0.5, cy - ny * radius * 0.5) {
                    red_side_m_cnt += 1;
                }
            }

            let sf = samples as f32;
            let frac_c10 = contrast_gt10 as f32 / sf;
            let frac_c15 = contrast_gt15 as f32 / sf;
            let mean_c = contrast_sum / sf;
            let outlined = (frac_c15 > 0.72 && mean_c > 18.0) || (frac_c10 > 0.80 && mean_c > 12.5);

            let red_connection = owned(a)
                && owned(b)
                && (red_center_cnt as f32 / sf) > 0.85
                && (red_side_p_cnt.max(red_side_m_cnt) as f32 / sf) < 0.25;

            let colored_connection = (colored_cnt as f32 / sf) > 0.72 && frac_c15 > 0.70 && mean_c > 14.0;

            if red_connection || outlined || colored_connection {
                edges.push((a.id, b.id));
            }
        }
    }
    edges
}

/// Dijkstra priority path planner (exact port of AutoBloodWeb's `path_planner.py`)
/// Returns `(next_step_node_id, full_dijkstra_route_node_ids, human_reason)`.
/// When `allow_center_autobuy` is true and `cfg.bw_use_center_node` is enabled and NO priority / perk / event
/// targets remain on the Bloodweb, returns `None` so the caller clicks the Center Auto-Buy node!
pub fn choose_next_node_ex(
    scan: &BwScanSummary,
    cfg: &Config,
    blacklisted: &HashSet<(i32, i32)>,
    allow_center_autobuy: bool,
) -> Option<(usize, Vec<usize>, String)> {
    let priorities = cfg.current_priorities();
    let prio_rank: HashMap<&str, usize> = priorities
        .iter()
        .enumerate()
        .map(|(i, id)| (id.as_str(), i))
        .collect();

    let n = scan.nodes.len();
    if n <= 1 {
        return None;
    }

    let mut adj = vec![Vec::<usize>::new(); n];
    for &(a, b) in &scan.edges {
        if a < n && b < n {
            adj[a].push(b);
            adj[b].push(a);
        }
    }

    let is_blacklisted = |node: &BwNode| {
        let tol = (node.radius as f32 * 0.38).round().max(10.0) as i32;
        blacklisted
            .iter()
            .any(|&(bx, by)| (bx - node.x).abs() <= tol && (by - node.y).abs() <= tol)
    };

    // Weighted Dijkstra from all owned nodes (Center + Purchased):
    // Primary cost = hop count (~100/hop); secondary tie-breaker = cheaper BP cost (Brown 2000 BP
    // over Pink 5000 BP) and passing through other preferred/priority items on equal-hop routes!
    let step_cost = |node: &BwNode| -> usize {
        if matches!(node.state, BwNodeState::Center | BwNodeState::Purchased) {
            return 0;
        }
        let preferred = cfg.bw_priority_mode != 2
            && (node.icon_id.as_deref().is_some_and(|id| prio_rank.contains_key(id))
                || (cfg.bw_prefer_events && (node.is_event || node.rarity == "event"))
                || (cfg.bw_prefer_any_perk && node.is_perk));
        if preferred {
            return 96;
        }
        let bp_tie = match node.rarity.as_str() {
            "brown" | "event" => 0,
            "yellow" => 1,
            "green" => 2,
            "blue" => 3,
            "purple" => 4,
            "pink" => 5,
            _ => 3,
        };
        100 + bp_tie
    };
    let mut dist = vec![usize::MAX; n];
    let mut parent = vec![usize::MAX; n];
    let mut pq = BinaryHeap::new();
    for node in &scan.nodes {
        if matches!(node.state, BwNodeState::Center | BwNodeState::Purchased) {
            dist[node.id] = 0;
            pq.push((std::cmp::Reverse(0usize), node.id));
        }
    }
    while let Some((std::cmp::Reverse(d), u)) = pq.pop() {
        if d > dist[u] {
            continue;
        }
        for &v in &adj[u] {
            if is_blacklisted(&scan.nodes[v]) {
                continue;
            }
            let cost = step_cost(&scan.nodes[v]);
            if d + cost < dist[v] {
                dist[v] = d + cost;
                parent[v] = u;
                pq.push((std::cmp::Reverse(d + cost), v));
            }
        }
    }

    let route_to = |target: usize| -> Option<(usize, Vec<usize>)> {
        if dist[target] == usize::MAX {
            return None;
        }
        let mut chain = Vec::new();
        let mut cur = target;
        let mut step = target;
        chain.push(cur);
        while parent[cur] != usize::MAX {
            if !matches!(scan.nodes[cur].state, BwNodeState::Center | BwNodeState::Purchased) {
                step = cur;
            }
            cur = parent[cur];
            chain.push(cur);
        }
        chain.reverse();
        if scan.nodes[step].state == BwNodeState::Available && !is_blacklisted(&scan.nodes[step]) {
            Some((step, chain))
        } else {
            None
        }
    };

    let avail_nodes: Vec<&BwNode> = scan
        .nodes
        .iter()
        .filter(|n| n.state == BwNodeState::Available && !is_blacklisted(n))
        .collect();
    if avail_nodes.is_empty() {
        return None;
    }

    // Helper: route to a target node via Dijkstra, or if a connector edge was momentarily occluded,
    // pick the closest Available node toward that target so we NEVER ignore a priority item!
    let resolve_toward = |target: &BwNode| -> Option<(usize, Vec<usize>)> {
        if let Some(r) = route_to(target.id) {
            return Some(r);
        }
        if target.state == BwNodeState::Available && !is_blacklisted(target) {
            return Some((target.id, vec![0, target.id]));
        }
        avail_nodes
            .iter()
            .min_by_key(|a| (a.x - target.x).pow(2) + (a.y - target.y).pow(2))
            .map(|a| (a.id, vec![0, a.id, target.id]))
    };

    // Mode 2 ("Дешёвый престиж") skips user priorities & event/perk hunting and buys strictly cheapest nodes!
    if cfg.bw_priority_mode != 2 {
        // 1. Exact icon priorities from user's per-character priority list (strictly reachable first, then highest priority!)
        let mut best_prio: Option<(bool, usize, usize, usize, Vec<usize>, String)> = None;
        for node in &scan.nodes {
            if !matches!(node.state, BwNodeState::Available | BwNodeState::Locked) || is_blacklisted(node) {
                continue;
            }
            if let Some(ref iid) = node.icon_id {
                if let Some(&rank) = prio_rank.get(iid.as_str()) {
                    let d = dist[node.id];
                    let unreachable = d == usize::MAX && node.state != BwNodeState::Available;
                    if let Some((sid, chain)) = resolve_toward(node) {
                        let cand = (
                            unreachable,
                            rank,
                            d,
                            sid,
                            chain,
                            format!("Приоритет #{}: {}", rank + 1, node.icon_name),
                        );
                        if best_prio
                            .as_ref()
                            .map(|b| (cand.0, cand.1, cand.2) < (b.0, b.1, b.2))
                            .unwrap_or(true)
                        {
                            best_prio = Some(cand);
                        }
                    }
                }
            }
        }
        if let Some((_, _, _, sid, chain, reason)) = best_prio {
            return Some((sid, chain, reason));
        }

        // 2. "Event" or "Any Perk" preferences (supports both Available AND Locked via Dijkstra!)
        if cfg.bw_prefer_events {
            let mut best_ev: Option<(usize, usize, Vec<usize>, String)> = None;
            for node in &scan.nodes {
                if matches!(node.state, BwNodeState::Available | BwNodeState::Locked)
                    && (node.is_event || node.rarity == "event")
                    && !is_blacklisted(node)
                {
                    if let Some((sid, chain)) = resolve_toward(node) {
                        let d = if node.state == BwNodeState::Available && dist[node.id] == usize::MAX {
                            100
                        } else {
                            dist[node.id]
                        };
                        let lbl = if !node.icon_name.is_empty() {
                            format!("Ивент: {}", node.icon_name)
                        } else {
                            "Ивентовый предмет".into()
                        };
                        if best_ev.as_ref().map(|b| d < b.0).unwrap_or(true) {
                            best_ev = Some((d, sid, chain, lbl));
                        }
                    }
                }
            }
            if let Some((_, sid, chain, lbl)) = best_ev {
                return Some((sid, chain, lbl));
            }
        }
        if cfg.bw_prefer_any_perk {
            let mut best_pk: Option<(usize, usize, Vec<usize>)> = None;
            for node in &scan.nodes {
                if matches!(node.state, BwNodeState::Available | BwNodeState::Locked)
                    && node.is_perk
                    && !is_blacklisted(node)
                {
                    if let Some((sid, chain)) = resolve_toward(node) {
                        let d = if node.state == BwNodeState::Available && dist[node.id] == usize::MAX {
                            100
                        } else {
                            dist[node.id]
                        };
                        if best_pk.as_ref().map(|b| d < b.0).unwrap_or(true) {
                            best_pk = Some((d, sid, chain));
                        }
                    }
                }
            }
            if let Some((_, sid, chain)) = best_pk {
                return Some((sid, chain, "Любой перк".into()));
            }
        }
    }

    // 3. NO priority / event / perk targets remain on this Bloodweb!
    // If "Авто-покупка через центр" is enabled & available, return None so the controller
    // clicks the Center Node to auto-complete the ENTIRE rest of this level in 1 click!
    if allow_center_autobuy && cfg.bw_use_center_node && cfg.bw_priority_mode != 2 {
        return None;
    }

    // 4. Fallback node selection (used when Center Auto-Buy is off or not yet unlocked on level 1-9, or Cheap Prestige)
    choose_fallback_node(scan, cfg, &avail_nodes, &route_to)
}

pub(super) fn choose_fallback_node<F>(
    _scan: &BwScanSummary,
    cfg: &Config,
    avail: &[&BwNode],
    route_to: &F,
) -> Option<(usize, Vec<usize>, String)>
where
    F: Fn(usize) -> Option<(usize, Vec<usize>)>,
{
    if avail.is_empty() {
        return None;
    }

    if matches!(cfg.bw_priority_mode, 1 | 2) {
        // Event & brown nodes both cost 2,000 BP (cheapest), pink costs 5,000 BP!
        let cheap = ["brown", "event", "yellow", "green", "blue", "purple", "pink", "unknown"];
        let best = avail
            .iter()
            .copied()
            .min_by_key(|n| cheap.iter().position(|&r| r == n.rarity).unwrap_or(99))
            .unwrap();
        let chain = route_to(best.id).map(|(_, c)| c).unwrap_or_else(|| vec![0, best.id]);
        return Some((best.id, chain, format!("Дешёвый узел ({})", best.rarity)));
    }

    let best = avail
        .iter()
        .copied()
        .min_by_key(|n| {
            let key = if n.is_perk { "perk" } else { n.rarity.as_str() };
            cfg.bw_rarity_order
                .iter()
                .position(|r| r == key)
                .unwrap_or_else(|| {
                    cfg.bw_rarity_order
                        .iter()
                        .position(|r| r == &n.rarity)
                        .unwrap_or(99)
                })
        })
        .unwrap();
    let chain = route_to(best.id).map(|(_, c)| c).unwrap_or_else(|| vec![0, best.id]);
    Some((
        best.id,
        chain,
        if !best.icon_name.is_empty() {
            format!("Филлер: {}", best.icon_name)
        } else {
            format!("Филлер ({})", best.rarity)
        },
    ))
}

/// Convenience wrapper for UI preview & tests (shows Center Auto-Buy when priorities are exhausted)
pub fn choose_next_node(
    scan: &BwScanSummary,
    cfg: &Config,
    blacklisted: &HashSet<(i32, i32)>,
) -> Option<(usize, Vec<usize>, String)> {
    choose_next_node_ex(scan, cfg, blacklisted, true)
}

pub(super) fn bloodweb_cursor_rest(window: WindowRect) -> (i32, i32) {
    // The right edge halfway down the client is away from the navigation rail,
    // Bloodweb, chat and Play button. Stay inside the window on mixed-DPI displays.
    let inset = (window.width / 240).clamp(3, 12);
    (window.x + (window.width - inset).max(0), window.y + window.height / 2)
}

pub(super) fn is_preferred_target(node: &BwNode, cfg: &Config) -> bool {
    cfg.bw_priority_mode != 2
        && (node.icon_id.as_ref().is_some_and(|id| cfg.current_priorities().contains(id))
            || (cfg.bw_prefer_events && (node.is_event || node.rarity == "event"))
            || (cfg.bw_prefer_any_perk && node.is_perk))
}

pub(super) fn same_bloodweb_nodes(first: &BwScanSummary, second: &BwScanSummary) -> bool {
    let tolerance = first.center.map_or(4, |(_, _, r)| (r / 5).max(4));
    if first.nodes.len() != second.nodes.len() {
        return false;
    }
    first.nodes.iter().all(|node| {
        second.nodes.iter().any(|other| {
            (other.x - node.x).abs() <= tolerance
                && (other.y - node.y).abs() <= tolerance
                && other.state == node.state
                && other.icon_id == node.icon_id
                && other.is_perk == node.is_perk
                && other.is_event == node.is_event
        })
    })
}

/// Fast geometry + ring-state stability check used during new-level fade-in before running
/// the single full catalog icon-matching pass.
pub(super) fn geometry_settled_match(first: &BwScanSummary, second: &BwScanSummary) -> bool {
    let tolerance = first.center.map_or(4, |(_, _, r)| (r / 5).max(4));
    if first.nodes.len() != second.nodes.len() || first.nodes.len() <= 1 {
        return false;
    }
    first.nodes.iter().all(|node| {
        second.nodes.iter().any(|other| {
            (other.x - node.x).abs() <= tolerance
                && (other.y - node.y).abs() <= tolerance
                && other.state == node.state
        })
    })
}

/// Samples mean inner-glyph luma across non-purchased nodes (<0.05ms) to confirm new-level
/// fade-in brightness has stabilized before running the single full icon-matching pass.
pub(super) fn mean_nodes_inner_luma(frame: &Frame, nodes: &[BwNode]) -> f32 {
    if !frame.is_valid() {
        return 0.0;
    }
    let w = frame.width as i32;
    let h = frame.height as i32;
    let mut sum = 0u64;
    let mut cnt = 0u64;
    for node in nodes.iter().skip(1) {
        if node.state == BwNodeState::Purchased {
            continue;
        }
        let step = (node.radius / 3).max(4);
        for dy in [-step, 0, step] {
            let py = node.y + dy;
            if py < 0 || py >= h { continue; }
            for dx in [-step, 0, step] {
                let px = node.x + dx;
                if px < 0 || px >= w { continue; }
                let (b, g, r) = frame.pixel_bgr(px as u32, py as u32);
                sum += (u64::from(b) * 29 + u64::from(g) * 150 + u64::from(r) * 77) >> 8;
                cnt += 1;
            }
        }
    }
    if cnt == 0 { 0.0 } else { sum as f32 / cnt as f32 }
}

/// Flicker-immune new-level stability check:
/// requires identical node count, positions, states, perks, events, and priority-item identities
/// without retrying for another 150ms when an irrelevant non-priority filler flickers near 0.72!
#[cfg(test)]
pub(super) fn new_level_settled_match(first: &BwScanSummary, second: &BwScanSummary, cfg: &Config) -> bool {
    let tolerance = first.center.map_or(4, |(_, _, r)| (r / 5).max(4));
    if first.nodes.len() != second.nodes.len() {
        return false;
    }
    let priorities = cfg.current_priorities();
    first.nodes.iter().all(|node| {
        let node_is_prio = node.icon_id.as_ref().is_some_and(|id| priorities.contains(id));
        second.nodes.iter().any(|other| {
            let other_is_prio = other.icon_id.as_ref().is_some_and(|id| priorities.contains(id));
            (other.x - node.x).abs() <= tolerance
                && (other.y - node.y).abs() <= tolerance
                && other.state == node.state
                && other.is_perk == node.is_perk
                && other.is_event == node.is_event
                && node_is_prio == other_is_prio
                && (!node_is_prio || other.icon_id == node.icon_id)
        })
    })
}

/// Stability check specifically for Center Auto-Buy confirmation:
/// requires matching center, zero preferred targets on BOTH scans, exact 1-to-1 agreement on ALL
/// Available, Purchased, and Ring-1 nodes, and tolerates at most 1 flickering outer (`ring >= 2`)
/// Locked non-priority/non-perk/non-event filler (prevents 24x confirmation stalls on small 70–80%
/// UI scale Ring-3 dark circles while preserving 100% protection against missed priorities!).
pub(super) fn center_autobuy_safe_match(first: &BwScanSummary, second: &BwScanSummary, cfg: &Config) -> bool {
    let tolerance = first.center.map_or(4, |(_, _, r)| (r / 5).max(4));
    match (first.center, second.center) {
        (Some((x1, y1, _)), Some((x2, y2, _))) => {
            if (x1 - x2).abs() > tolerance || (y1 - y2).abs() > tolerance {
                return false;
            }
        }
        (None, None) => {}
        _ => return false,
    }
    let any_pref = |s: &BwScanSummary| {
        s.nodes.iter().any(|n| {
            matches!(n.state, BwNodeState::Available | BwNodeState::Locked) && is_preferred_target(n, cfg)
        })
    };
    if any_pref(first) || any_pref(second) {
        return false;
    }
    let has_match = |nodes: &[BwNode], target: &BwNode| {
        nodes.iter().any(|other| {
            (other.x - target.x).abs() <= tolerance
                && (other.y - target.y).abs() <= tolerance
                && other.state == target.state
        })
    };
    let is_ignorable_outer_filler = |n: &BwNode| {
        n.state == BwNodeState::Locked
            && n.ring >= 2
            && !n.is_perk
            && !n.is_event
            && !is_preferred_target(n, cfg)
    };
    let mut outer_diff = 0usize;
    for node in &first.nodes {
        if !has_match(&second.nodes, node) {
            if is_ignorable_outer_filler(node) {
                outer_diff += 1;
            } else {
                return false;
            }
        }
    }
    for node in &second.nodes {
        if !has_match(&first.nodes, node) {
            if is_ignorable_outer_filler(node) {
                outer_diff += 1;
            } else {
                return false;
            }
        }
    }
    outer_diff <= 1
}

