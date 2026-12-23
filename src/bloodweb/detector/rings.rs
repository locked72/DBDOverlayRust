use super::super::*;
use super::BloodwebDetector;

impl BloodwebDetector {
    #[cfg(test)]
    pub(in crate::bloodweb) fn purchase_confirmed(frame: &Frame, target: &BwNode) -> bool {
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
        // Purchased nodes shrink from full radius to ~58–76% radius immediately upon committing.
        let mut prev_r = radius;
        for frac in [0.76f32, 0.66f32, 0.58f32] {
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

    /// Ultra-fast 16-angle × 3-scale coarse ring screener for candidate radius/center refinement;
    /// surviving refined candidates are always validated by exact 64-angle [`Self::ring_fractions`].
    /// Detects crimson Purchased rings (opposite-arc), vivid warm-gold Available rings (opposite-arc),
    /// AND ridge-verified pale-parchment Available rings (DBD 10.3.0 Lery's / Winter lobbies) while
    /// rejecting flat bright walls/fog completely so Locked nodes never drift off-center!
    pub(in crate::bloodweb) fn ring_fractions_fast(frame: &Frame, x: i32, y: i32, r: i32) -> (f32, f32) {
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

    pub(in crate::bloodweb) fn ring_fractions_detailed(frame: &Frame, x: i32, y: i32, r: i32) -> (f32, f32, u32) {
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

    pub(in crate::bloodweb) fn gold_ring_support(frame: &Frame, x: i32, y: i32, r: i32, allow_pale: bool) -> f32 {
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

}

pub(in crate::bloodweb) fn trig_table_64() -> &'static [(f32, f32); 64] {
    static TABLE: OnceLock<[(f32, f32); 64]> = OnceLock::new();
    TABLE.get_or_init(|| {
        std::array::from_fn(|i| {
            let a = (i as f32 / 64.0) * std::f32::consts::TAU;
            (a.cos(), a.sin())
        })
    })
}

pub(in crate::bloodweb) fn trig_table_48() -> &'static [(f32, f32); 48] {
    static TABLE: OnceLock<[(f32, f32); 48]> = OnceLock::new();
    TABLE.get_or_init(|| {
        std::array::from_fn(|i| {
            let a = (i as f32 / 48.0) * std::f32::consts::TAU;
            (a.cos(), a.sin())
        })
    })
}

