use std::time::Instant;
use tiny_skia::{Color, FillRule, Paint, PathBuilder, Pixmap, Stroke, Transform};

use crate::capture::Frame;
use crate::config::Config;
use crate::diag_log::TabOutcome;
use crate::overlay::stroke_round_rect;
use crate::vision::{bgr_to_hsv_cv, bgr_to_lab, resize_bgra, WinOcr};

/// Exact 1080p Tab & HUD geometry from AutoBloodWeb `match_layout.json`
pub(super) const REF_H: f32 = 1080.0;
pub(super) const TAB_ASPECT: f32 = 16.0 / 9.0;
pub(super) const TAB_ROWS_Y: [f32; 4] = [255.0, 368.0, 482.0, 596.0];
pub(super) const TAB_PERK_X: [f32; 4] = [744.0, 798.0, 852.0, 906.0];
pub(super) const TAB_PERK_HALF: f32 = 26.0;
pub(super) const TAB_PORTRAIT_X: f32 = 649.0;
pub(super) const TAB_PORTRAIT_DY: f32 = -22.0;
pub(super) const TAB_PORTRAIT_R: f32 = 31.0;
pub(super) const TAB_BAND_X: [f32; 2] = [595.0, 715.0];
pub(super) const TAB_BAND_DY: [f32; 2] = [-45.0, 25.0];

use crate::cv_util::{hud_y_px, HUD_PORTRAIT_X, HUD_PORTRAIT_Y};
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

/// 32x32 CIE Lab inner-circle portrait feature
#[derive(Clone)]
pub struct PortraitFeature {
    pub lab: Vec<[f32; 3]>, // 32*32
    pub mask: Vec<bool>,
    pub(super) damage: Option<[bool; 1024]>,
}

impl PortraitFeature {
    pub fn extract(frame: &Frame, cx: i32, cy: i32, radius: i32) -> Option<Self> {
        Self::extract_portrait(frame, cx, cy, radius, false)
    }

    pub(super) fn extract_portrait(frame: &Frame, cx: i32, cy: i32, radius: i32, hud: bool) -> Option<Self> {
        let patch = frame.crop(cx - radius, cy - radius, radius * 2, radius * 2);
        if !patch.is_valid() {
            return None;
        }
        let small = resize_bgra(&patch, 32, 32);
        let mut lab = Vec::with_capacity(1024);
        let mut mask = Vec::with_capacity(1024);
        // Exclude outer circular rim (>0.72r) so peripheral killer HUD rings (Wesker Uroboros,
        // Nemesis, Plague, Sadako) stay outside the compared face core while keeping enough
        // clean interior pixels on injured blood-splattered portraits.
        let inner_r2 = (16.0f32 * 0.72).powi(2);
        for y in 0..32 {
            for x in 0..32 {
                let (b, g, r) = small.pixel_bgr(x, y);
                lab.push(bgr_to_lab(b, g, r));
                let dx = x as f32 - 15.5;
                let dy = y as f32 - 15.5;
                mask.push(dx * dx + dy * dy <= inner_r2);
            }
        }
        let damage = if hud {
            // A wound paints diagonal red and white strokes over the face. Ignore each
            // red pixel and its neighbours so the bright center of a stroke is ignored too.
            let mut injury = [false; 1024];
            for y in 1..31 {
                for x in 1..31 {
                    let (b, g, r) = small.pixel_bgr(x, y);
                    if r >= 145 && r.saturating_sub(g.max(b)) >= 48 {
                        for yy in y - 1..=y + 1 {
                            for xx in x - 1..=x + 1 {
                                injury[(yy * 32 + xx) as usize] = true;
                            }
                        }
                    }
                }
            }
            Some(injury)
        } else {
            None
        };
        Some(Self { lab, mask, damage })
    }

    /// Weighted L/a/b correlation inside circle (AutoBloodWeb `portrait_similarity`)
    pub fn similarity(&self, other: &Self) -> f32 {
        self.compare(other, false)
    }

    pub(super) fn compare(&self, other: &Self, exclude_damage: bool) -> f32 {
        let included = |i: usize| self.mask[i] && other.mask[i]
            && (!exclude_damage || !other.damage.as_ref().is_some_and(|damage| damage[i]));
        let weights = [0.6f32, 0.2, 0.2];
        let mut total = 0.0f32;
        for c in 0..3 {
            let mut ma = 0.0f32;
            let mut mb = 0.0f32;
            let mut cnt = 0.0f32;
            for i in 0..1024 {
                if included(i) {
                    ma += self.lab[i][c];
                    mb += other.lab[i][c];
                    cnt += 1.0;
                }
            }
            if cnt < 160.0 {
                return -1.0;
            }
            ma /= cnt;
            mb /= cnt;
            let mut dot = 0.0f32;
            let mut na = 0.0f32;
            let mut nb = 0.0f32;
            for i in 0..1024 {
                if included(i) {
                    let da = self.lab[i][c] - ma;
                    let db = other.lab[i][c] - mb;
                    dot += da * db;
                    na += da * da;
                    nb += db * db;
                }
            }
            total += weights[c] * (dot / (na.sqrt() * nb.sqrt() + 1e-5));
        }
        total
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

pub(super) fn same_tab_player(a: &TabRow, b: &TabRow) -> bool {
    if a.name_slot.zip(b.name_slot).is_some_and(|(a, b)| a != b) {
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
            || (similarity.is_none() && a.name_slot.is_some() && a.name_slot == b.name_slot);
    }
    if similarity.is_some_and(|s| s < 0.84) {
        return false;
    }
    if let (Some(a), Some(b)) = (a.name_slot, b.name_slot) {
        return a == b;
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


mod matching;
mod render;
mod scoreboard;
#[cfg(test)]
mod scoreboard_tests;

use self::matching::*;

pub use matching::{resolve_cached_tab_names_against_hud, TabReadAnalysis, TeammatePerksState};
#[cfg(test)]
pub use matching::perk_diamond_score;
pub use render::{render_teammate_perks_overlay_ex, teammate_perks_bounds_ex};
pub use scoreboard::analyze_tab_for_overlay;
#[cfg(test)]
pub use render::render_teammate_perks_overlay;
#[cfg(test)]
pub use scoreboard::analyze_tab_scoreboard;
