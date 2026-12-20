#[cfg(test)]
use crate::sync_util::MutexExt;
use serde::Deserialize;
use std::collections::{BinaryHeap, HashMap, HashSet};
use std::cmp::Ordering as CmpOrdering;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

use crate::capture::{find_dbd_window, focus_dbd_window, is_dbd_foreground, Frame, ScreenCapturer, WindowRect};
use crate::config::Config;
use crate::input::PhysicalMouse;
use crate::overlay::{draw_text, fill_round_rect, fonts, stroke_round_rect, TextAlign};
use crate::vision::{
    bgr_to_hsv_cv, connected_components, match_template_ncc_roi, match_template_ncc_top_k,
    resize_bgra, GrayImage, GrayIntegral, NccTemplate, WinOcr,
};
use tiny_skia::{Color, Paint, PathBuilder, Pixmap, Stroke, Transform};

#[derive(Debug, Clone, Deserialize)]
pub struct CatalogItem {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub name_ru: String,
    #[serde(skip)]
    pub(super) search_text: String,
    pub role: String,      // "killer" | "survivor"
    pub category: String,  // "items" | "addons" | "offerings" | "event"
    pub character: String, // "" for shared survivor/killer offerings
    pub rarity: String,    // "brown" | "yellow" | "green" | "purple" | "pink" | "event" | "unknown"
    pub image: String,     // relative path under project root
    #[serde(default)]
    pub description: String,
}

pub fn normalize_catalog_search(text: &str) -> String {
    text.to_lowercase().chars().map(|c| match c {
        'ё' => 'е',
        c if c.is_alphanumeric() => c,
        _ => ' ',
    }).collect()
}

impl CatalogItem {
    pub fn display_name(&self) -> &str {
        if self.name_ru.is_empty() { &self.name } else { &self.name_ru }
    }

    pub fn display_name_lang(&self, lang: crate::config::UiLang) -> &str {
        if lang.is_en() {
            &self.name
        } else {
            self.display_name()
        }
    }

    pub fn rarity_label(&self) -> &'static str {
        self.rarity_label_lang(crate::config::UiLang::Ru)
    }

    pub fn rarity_label_lang(&self, lang: crate::config::UiLang) -> &'static str {
        crate::i18n::rarity_label(&self.rarity, lang)
    }

    pub(super) fn index_search_text(&mut self) {
        let category = match self.category.as_str() {
            "addons" => "аддон аддоны улучшение улучшения",
            "offerings" => "подношение подношения",
            "items" => "предмет предметы",
            _ => "",
        };
        let colors = match self.rarity.as_str() {
            "brown" => "коричневый обычная обычные common",
            "yellow" => "желтый необычная необычные uncommon",
            "green" => "зеленый необычная необычные uncommon",
            "blue" => "синий редкая редкие rare",
            "purple" => "фиолетовый очень редкая очень редкие very rare",
            "pink" => "розовый красный ультраредкая ультраредкие visceral",
            _ => "",
        };
        self.search_text = normalize_catalog_search(&format!("{} {} {} {} {} {} {} {}",
            self.name_ru, self.name, self.rarity, self.rarity_label(), colors, category, self.category, self.description));
    }

    pub fn matches_search(&self, normalized_query: &str) -> bool {
        normalized_query.split_whitespace().all(|word| self.search_text.contains(word))
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BwNodeState {
    Center,
    Available,
    Purchased,
    Locked,
    Prestige,
}

pub(super) fn node_ring_state(red: f32, gold: f32) -> BwNodeState {
    if red > 0.42 && red >= gold {
        BwNodeState::Purchased
    } else if gold > 0.42 {
        BwNodeState::Available
    } else {
        BwNodeState::Locked
    }
}

#[derive(Debug, Clone)]
pub struct BwNode {
    pub id: usize,
    pub x: i32,
    pub y: i32,
    pub radius: i32,
    pub ring: u8,
    pub state: BwNodeState,
    pub icon_id: Option<String>,
    pub icon_name: String,
    pub icon_score: f32,
    pub rarity: String,
    pub is_perk: bool,
    pub is_event: bool,
    pub gold_score: f32,
    pub red_score: f32,
}

#[derive(Debug, Clone, Default)]
pub struct BwScanSummary {
    pub center: Option<(i32, i32, i32)>,
    pub nodes: Vec<BwNode>,
    pub edges: Vec<(usize, usize)>,
    pub chosen_id: Option<usize>,
    pub route: Vec<usize>,
    pub reason: String,
}

pub type BloodwebPreview = Arc<(i32, i32, i32, i32, BwScanSummary)>;

/// 32x32 normalized blurred binary glyph feature + 16x16 zero-mean unit-norm shading descriptor.
#[derive(Clone)]
pub(super) struct GlyphFeature {
    pub(super) id: String,
    pub(super) name: String,
    pub(super) rarity: String,
    pub(super) category: String,
    pub(super) vec: [f32; 1024], // 32x32 blurred float glyph
    /// Exact 8x8 dilated (6x6 window) block L2 norms for mathematically exact 64-FMA Cauchy-Schwarz
    /// prefiltering across ALL 5 ±1px shifts (provably 0 false negatives even on 1px strokes!).
    pub(super) dilated_block_norms: [f32; 64],
    pub(super) norm_sq: f32,
    /// Zero-mean unit-norm 16x16 continuous intensity descriptor inside the glyph bounding box,
    /// separating near-tied siblings & rejecting false Perk matches via internal shading/linework.
    pub(super) shade16: [f32; 256],
    pub(super) has_shade: bool,
}

pub(super) fn compute_block_norms_8x8(v: &[f32; 1024]) -> [f32; 64] {
    let mut out = [0.0f32; 64];
    for by in 0..8usize {
        for bx in 0..8usize {
            let mut sum = 0.0f32;
            for dy in 0..4usize {
                let row = (by * 4 + dy) * 32 + bx * 4;
                sum += v[row] * v[row]
                    + v[row + 1] * v[row + 1]
                    + v[row + 2] * v[row + 2]
                    + v[row + 3] * v[row + 3];
            }
            out[by * 8 + bx] = sum.sqrt();
        }
    }
    out
}

/// Computes the exact L2 norm of the clamped `6×6` dilated neighborhood around each `4×4` block:
/// because every `(x + dx, y + dy)` for `(dx, dy) ∈ {(0,0), (±1,0), (0,±1)}` lies inside this `6×6`
/// window, `sum_k ||a_k||_2 * ||b_dilated_k||_2` is a provably exact upper bound over ALL 5 shifts!
pub(super) fn compute_dilated_block_norms_8x8(v: &[f32; 1024]) -> [f32; 64] {
    let mut out = [0.0f32; 64];
    for by in 0..8usize {
        let y0 = (by * 4).saturating_sub(1);
        let y1 = (by * 4 + 5).min(32);
        for bx in 0..8usize {
            let x0 = (bx * 4).saturating_sub(1);
            let x1 = (bx * 4 + 5).min(32);
            let mut sum = 0.0f32;
            for y in y0..y1 {
                let row = y * 32;
                for x in x0..x1 {
                    let val = v[row + x];
                    sum += val * val;
                }
            }
            out[by * 8 + bx] = sum.sqrt();
        }
    }
    out
}


mod catalog;
mod controller;
mod detector;
mod heuristics;
mod planner;
mod preview;
#[cfg(test)]
mod controller_tests;

use self::catalog::*;
use self::detector::*;
use self::heuristics::*;
#[cfg(not(test))]
use self::planner::choose_next_node_ex;

pub use catalog::IconCatalog;
pub use controller::BloodwebController;
pub use detector::BloodwebDetector;
pub(crate) use detector::WebLayout;
pub use planner::choose_next_node;
#[cfg(test)]
pub use planner::choose_next_node_ex;
pub use preview::{project_scan_to_viewport, render_bloodweb_preview_lang};
#[cfg(test)]
pub use preview::render_bloodweb_preview;
