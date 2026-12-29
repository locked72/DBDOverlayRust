use std::sync::OnceLock;
use std::time::Instant;
use tiny_skia::{Color, FillRule, Paint, PathBuilder, Pixmap, Stroke, Transform};

use crate::capture::Frame;
use crate::config::Config;
use crate::diag_log::TabOutcome;
use crate::overlay::stroke_round_rect;
use crate::vision::{bgr_to_lab, resize_bgra, resize_bgra_into, WinOcr};

/// Exact 1080p Tab & HUD geometry from AutoBloodWeb `match_layout.json`
pub(super) const REF_H: f32 = 1080.0;
pub(super) const TAB_ASPECT: f32 = 16.0 / 9.0;
pub(super) const TAB_ROWS_Y: [f32; 4] = [255.0, 368.0, 482.0, 596.0];
pub(super) const TAB_KILLER_ROWS_Y: [f32; 2] = [710.0, 728.0];
pub(super) const TAB_PERK_X: [f32; 4] = [744.0, 798.0, 852.0, 906.0];
pub(super) const TAB_PERK_HALF: f32 = 26.0;
pub(super) const TAB_PORTRAIT_X: f32 = 649.0;
pub(super) const TAB_PORTRAIT_DY: f32 = -22.0;
pub(super) const TAB_PORTRAIT_R: f32 = 31.0;
pub(super) const TAB_BAND_X: [f32; 2] = [595.0, 715.0];
pub(super) const TAB_BAND_DY: [f32; 2] = [-45.0, 25.0];

use crate::cv_util::{HUD_PORTRAIT_X, HUD_PORTRAIT_Y};
pub(super) const HUD_PORTRAIT_R: f32 = 36.0;
pub(super) const HUD_CLUSTER_X: f32 = 48.0;
pub(super) const HUD_RIGHT_X: f32 = 330.0;

pub(super) fn perk_layout_metrics(horizontal: bool, size: usize, k: f32) -> (f32, f32, f32) {
    let diamond = if horizontal { [46.0, 60.0, 72.0][size] } else { [35.0, 39.0, 41.2][size] } * k;
    // In a cluster there are four vertical icon centers per two rows. A quarter
    // of the HUD pitch gives the top and bottom diamonds the same gap between rows.
    let stack_y = 88.5 * k * 0.25;
    let stack_x = (diamond - stack_y + 4.0 * k).max(diamond * 0.5 + 2.0 * k);
    (diamond, stack_x, stack_y)
}

fn portrait_inner_coords() -> &'static [(usize, u32, u32)] {
    static COORDS: OnceLock<Vec<(usize, u32, u32)>> = OnceLock::new();
    COORDS.get_or_init(|| {
        // Exclude outer circular rim (>0.72r) so peripheral killer HUD rings (Wesker Uroboros,
        // Nemesis, Plague, Sadako) stay outside the compared face core while keeping enough
        // clean interior pixels (~416) on injured blood-splattered portraits.
        let inner_r2 = (16.0f32 * 0.72).powi(2);
        let mut out = Vec::with_capacity(432);
        for y in 0..32u32 {
            let dy = y as f32 - 15.5;
            for x in 0..32u32 {
                let dx = x as f32 - 15.5;
                if dx * dx + dy * dy <= inner_r2 {
                    out.push(((y * 32 + x) as usize, x, y));
                }
            }
        }
        out
    })
}

/// 32x32 CIE Lab inner-circle portrait feature (~416 interior pixels, pre-centered & normed).
#[derive(Clone)]
pub struct PortraitFeature {
    zm_lab: Vec<[f32; 3]>,
    norm: [f32; 3],
    pub(super) damage: Option<Vec<bool>>,
    clean_pixels: usize,
}

impl PortraitFeature {
    #[cfg(test)]
    pub fn extract(frame: &Frame, cx: i32, cy: i32, radius: i32) -> Option<Self> {
        Self::extract_portrait_aniso(frame, cx, cy, radius, radius, false)
    }

    pub(super) fn extract_aniso(frame: &Frame, cx: i32, cy: i32, rx: i32, ry: i32) -> Option<Self> {
        Self::extract_portrait_aniso(frame, cx, cy, rx, ry, false)
    }

    pub(super) fn clean_pixel_count(&self) -> usize {
        self.clean_pixels
    }

    pub(super) fn has_damage(&self) -> bool {
        self.damage.as_ref().is_some_and(|d| d.iter().any(|&p| p))
    }

    pub(super) fn extract_portrait(frame: &Frame, cx: i32, cy: i32, radius: i32, hud: bool) -> Option<Self> {
        Self::extract_portrait_aniso(frame, cx, cy, radius, radius, hud)
    }

    fn extract_portrait_aniso(frame: &Frame, cx: i32, cy: i32, rx: i32, ry: i32, hud: bool) -> Option<Self> {
        let patch = frame.crop(cx - rx, cy - ry, rx * 2, ry * 2);
        if !patch.is_valid() {
            return None;
        }
        let mut small_buf = [0u8; 32 * 32 * 4];
        {
            let mut tmp = Vec::with_capacity(32 * 32 * 4);
            if !resize_bgra_into(&patch, 32, 32, &mut tmp) || tmp.len() != small_buf.len() {
                return None;
            }
            small_buf.copy_from_slice(&tmp);
        }
        let coords = portrait_inner_coords();
        let n = coords.len();
        let mut zm_lab = Vec::with_capacity(n);
        let mut mean = [0.0f32; 3];
        for &(idx, _, _) in coords {
            let off = idx * 4;
            let l = bgr_to_lab(small_buf[off], small_buf[off + 1], small_buf[off + 2]);
            mean[0] += l[0];
            mean[1] += l[1];
            mean[2] += l[2];
            zm_lab.push(l);
        }
        let inv_n = 1.0 / (n.max(1) as f32);
        mean[0] *= inv_n;
        mean[1] *= inv_n;
        mean[2] *= inv_n;
        let mut sq = [0.0f32; 3];
        for px in &mut zm_lab {
            px[0] -= mean[0];
            px[1] -= mean[1];
            px[2] -= mean[2];
            sq[0] += px[0] * px[0];
            sq[1] += px[1] * px[1];
            sq[2] += px[2] * px[2];
        }
        let norm = [sq[0].sqrt(), sq[1].sqrt(), sq[2].sqrt()];

        let (damage, clean_pixels) = if hud {
            // A wound paints diagonal red and white strokes over the face. Ignore each
            // red pixel and its neighbours so the bright center of a stroke is ignored too.
            let mut injury_grid = [false; 1024];
            for y in 1..31usize {
                let row_off = y * 32;
                for x in 1..31usize {
                    let off = (row_off + x) * 4;
                    let (b, g, r) = (small_buf[off], small_buf[off + 1], small_buf[off + 2]);
                    if r >= 145 && r.saturating_sub(g.max(b)) >= 48 {
                        for yy in y - 1..=y + 1 {
                            let yoff = yy * 32;
                            for xx in x - 1..=x + 1 {
                                injury_grid[yoff + xx] = true;
                            }
                        }
                    }
                }
            }
            let mut dmg = Vec::with_capacity(n);
            let mut clean = 0usize;
            for &(idx, _, _) in coords {
                let injured = injury_grid[idx];
                dmg.push(injured);
                if !injured {
                    clean += 1;
                }
            }
            (Some(dmg), clean)
        } else {
            (None, n)
        };
        Some(Self { zm_lab, norm, damage, clean_pixels })
    }

    /// Weighted L/a/b correlation inside circle (AutoBloodWeb `portrait_similarity`)
    pub fn similarity(&self, other: &Self) -> f32 {
        let mut dot = [0.0f32; 3];
        for (a, b) in self.zm_lab.iter().zip(other.zm_lab.iter()) {
            dot[0] += a[0] * b[0];
            dot[1] += a[1] * b[1];
            dot[2] += a[2] * b[2];
        }
        0.6 * (dot[0] / (self.norm[0] * other.norm[0] + 1e-5))
            + 0.2 * (dot[1] / (self.norm[1] * other.norm[1] + 1e-5))
            + 0.2 * (dot[2] / (self.norm[2] * other.norm[2] + 1e-5))
    }

    /// Compact per-channel scale-normalized int8 representation (~1.2 KB) for SWF party sync;
    /// preserves >0.999 cosine similarity with zero float headers.
    pub fn to_quantized_bytes(&self) -> Vec<u8> {
        let mut max_abs = [1e-5f32; 3];
        for px in &self.zm_lab {
            for c in 0..3 {
                max_abs[c] = max_abs[c].max(px[c].abs());
            }
        }
        let mut out = Vec::with_capacity(self.zm_lab.len() * 3);
        for px in &self.zm_lab {
            for c in 0..3 {
                let q = ((px[c] / max_abs[c]) * 127.0).round().clamp(-127.0, 127.0) as i8;
                out.push(q as u8);
            }
        }
        out
    }

    pub fn from_quantized_bytes(raw: &[u8]) -> Option<Self> {
        let expected = portrait_inner_coords().len();
        if raw.len() != expected * 3 {
            return None;
        }
        let mut zm_lab = Vec::with_capacity(expected);
        let mut mean = [0.0f32; 3];
        for chunk in raw.chunks_exact(3) {
            let v = [
                f32::from(chunk[0] as i8),
                f32::from(chunk[1] as i8),
                f32::from(chunk[2] as i8),
            ];
            mean[0] += v[0];
            mean[1] += v[1];
            mean[2] += v[2];
            zm_lab.push(v);
        }
        let inv_n = 1.0 / (expected.max(1) as f32);
        for m in &mut mean {
            *m *= inv_n;
        }
        let mut sq = [0.0f32; 3];
        for px in &mut zm_lab {
            for c in 0..3 {
                px[c] -= mean[c];
                sq[c] += px[c] * px[c];
            }
        }
        let norm = [sq[0].sqrt(), sq[1].sqrt(), sq[2].sqrt()];
        Some(Self {
            zm_lab,
            norm,
            damage: None,
            clean_pixels: expected,
        })
    }

    pub(super) fn compare(&self, other: &Self, exclude_damage: bool) -> f32 {
        if !exclude_damage {
            return self.similarity(other);
        }
        let Some(damage) = other.damage.as_deref() else {
            return self.similarity(other);
        };
        self.masked_similarity(other, damage, false)
    }

    // Some status rings cover part of the usual portrait crop. Keep the full
    // feature for normal comparisons and SWF, and retry only unresolved owners.
    fn face_similarity(&self, hud: &Self) -> f32 {
        hud.damage.as_deref().map_or(-1.0, |mask| self.masked_similarity(hud, mask, true))
    }

    fn masked_similarity(&self, other: &Self, damage: &[bool], face_only: bool) -> f32 {
        let coords = portrait_inner_coords();
        let usable = |i: usize| {
            // The injury detector also flags warm skin and red light.
            // Test the core independently from the wound-masked comparison.
            if !face_only { return !damage[i]; }
            let (_, x, y) = coords[i];
            let dx = x as f32 - 15.5;
            let dy = y as f32 - 15.5;
            dx * dx + dy * dy <= 8.0 * 8.0
        };
        let mut ma = [0.0f32; 3];
        let mut mb = [0.0f32; 3];
        let mut cnt = 0.0f32;
        for (i, (a, b)) in self.zm_lab.iter().zip(&other.zm_lab).enumerate() {
            if usable(i) {
                ma[0] += a[0];
                ma[1] += a[1];
                ma[2] += a[2];
                mb[0] += b[0];
                mb[1] += b[1];
                mb[2] += b[2];
                cnt += 1.0;
            }
        }
        if cnt < 160.0 {
            return -1.0;
        }
        let inv = 1.0 / cnt;
        for c in 0..3 {
            ma[c] *= inv;
            mb[c] *= inv;
        }
        let mut dot = [0.0f32; 3];
        let mut na = [0.0f32; 3];
        let mut nb = [0.0f32; 3];
        for (i, (a, b)) in self.zm_lab.iter().zip(&other.zm_lab).enumerate() {
            if usable(i) {
                for c in 0..3 {
                    let da = a[c] - ma[c];
                    let db = b[c] - mb[c];
                    dot[c] += da * db;
                    na[c] += da * da;
                    nb[c] += db * db;
                }
            }
        }
        0.6 * (dot[0] / (na[0].sqrt() * nb[0].sqrt() + 1e-5))
            + 0.2 * (dot[1] / (na[1].sqrt() * nb[1].sqrt() + 1e-5))
            + 0.2 * (dot[2] / (na[2].sqrt() * nb[2].sqrt() + 1e-5))
    }
}

#[derive(Clone)]
pub struct CapturedTile {
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>, // non-premultiplied RGBA
    pub(crate) catalog_id: Option<&'static str>,
    pub(crate) demo: bool,
}

#[derive(Clone)]
pub struct TeammateSlotPerks {
    pub tiles: [Option<CapturedTile>; 4], // Tab perk slots 1..4 (bottom, right, left, top)
}

#[derive(Clone)]
pub(super) struct TabRow {
    pub(super) portrait: Option<PortraitFeature>,
    pub(super) tiles: [Option<CapturedTile>; 4],
    pub(super) name_region: Frame,
    pub(super) tab_names: Vec<String>,
    pub(super) name_slot: Option<usize>,
    pub(super) bound_slot: Option<usize>,
    pub(super) portrait_ambiguous: bool,
    pub(super) is_obsession: bool,
}

pub(super) fn tab_names_overlap(a: &[String], b: &[String]) -> bool {
    !a.is_empty()
        && !b.is_empty()
        && a.iter().any(|na| {
            b.iter().any(|nb| {
                na == nb
                    || nick_ocr::fuzzy_suffix_similarity_opt(na, nb, false) >= 0.85
                    || nick_ocr::fuzzy_suffix_similarity_opt(nb, na, false) >= 0.85
            })
        })
}

pub(super) fn same_tab_player(a: &TabRow, b: &TabRow) -> bool {
    if a.name_slot.zip(b.name_slot).is_some_and(|(a, b)| a != b) {
        return false;
    }
    let names_overlap = tab_names_overlap(&a.tab_names, &b.tab_names);
    if !a.tab_names.is_empty() && !b.tab_names.is_empty() && !names_overlap {
        return false;
    }
    let similarity = a.portrait.as_ref().zip(b.portrait.as_ref()).map(|(a, b)| a.similarity(b));
    let mut perk_matches = 0usize;
    let mut perk_conflict = false;
    for (ta, tb) in a.tiles.iter().zip(&b.tiles) {
        if let (Some(ca), Some(cb)) = (ta.as_ref().and_then(|t| t.catalog_id), tb.as_ref().and_then(|t| t.catalog_id)) {
            if ca != cb {
                perk_conflict = true;
            } else {
                perk_matches += 1;
            }
        }
    }
    if !a.portrait_ambiguous && !b.portrait_ambiguous {
        return similarity.is_some_and(|s| s >= 0.85 || (s >= 0.75 && !perk_conflict && perk_matches >= 2))
            || names_overlap
            || (similarity.is_none() && a.name_slot.is_some() && a.name_slot == b.name_slot);
    }
    if similarity.is_some_and(|s| s < 0.84) {
        return false;
    }
    if let (Some(a), Some(b)) = (a.name_slot, b.name_slot) {
        return a == b;
    }
    if names_overlap {
        return !perk_conflict;
    }
    // Same character with duplicate portraits: require multiple matching perk IDs,
    // without any contradictions. The caller also checks uniqueness in both tables.
    !perk_conflict && perk_matches >= 2
}

pub(super) fn previous_tab_player<'a>(current: &TabRow, rows: &[TabRow], previous: &'a [TabRow]) -> Option<&'a TabRow> {
    let mut candidates = previous.iter().filter(|previous| same_tab_player(current, previous));
    let previous = candidates.next()?;
    (candidates.next().is_none() && rows.iter().filter(|row| same_tab_player(row, previous)).count() == 1)
        .then_some(previous)
}


mod nick_ocr;
mod render;
mod scoreboard;
#[cfg(test)]
mod scoreboard_tests;
mod state;
mod tiles;

#[cfg(test)]
use self::nick_ocr::*;
use self::tiles::*;

pub use nick_ocr::{resolve_cached_tab_names_against_hud, TabReadAnalysis};
pub use state::TeammatePerksState;
#[cfg(test)]
pub use tiles::perk_diamond_score;
pub use render::{
    render_teammate_perks_overlay_vp, render_teammate_perks_preview_vp, teammate_perks_bounds_vp,
};
pub use scoreboard::analyze_tab_for_overlay;
#[cfg(test)]
pub use render::render_teammate_perks_overlay;
#[cfg(test)]
pub use scoreboard::analyze_tab_scoreboard;
