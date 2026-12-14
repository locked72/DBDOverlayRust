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
    search_text: String,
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

    fn index_search_text(&mut self) {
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

fn node_ring_state(red: f32, gold: f32) -> BwNodeState {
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

#[derive(Debug, Clone)]
pub struct BwScanSummary {
    pub center: Option<(i32, i32, i32)>,
    pub nodes: Vec<BwNode>,
    pub edges: Vec<(usize, usize)>,
    pub chosen_id: Option<usize>,
    pub route: Vec<usize>,
    pub reason: String,
}

pub type BloodwebPreview = Arc<(i32, i32, i32, i32, BwScanSummary)>;

/// 32x32 normalized blurred binary glyph feature (exact spirit of AutoBloodWeb node_classifier.py)
#[derive(Clone)]
struct GlyphFeature {
    id: String,
    name: String,
    rarity: String,
    category: String,
    vec: [f32; 1024], // 32x32 blurred float glyph
    /// Exact 8x8 dilated (6x6 window) block L2 norms for mathematically exact 64-FMA Cauchy-Schwarz
    /// prefiltering across ALL 5 ±1px shifts (provably 0 false negatives even on 1px strokes!).
    dilated_block_norms: [f32; 64],
    norm_sq: f32,
}

fn compute_block_norms_8x8(v: &[f32; 1024]) -> [f32; 64] {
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
fn compute_dilated_block_norms_8x8(v: &[f32; 1024]) -> [f32; 64] {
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

pub struct IconCatalog {
    pub root: PathBuf,
    pub items: Vec<CatalogItem>,
    pub killers: Vec<String>,
    by_id: HashMap<String, usize>,
    /// Bounded 4-entry LRU cache of extracted 32x32 glyph feature sets (Survivor + recent Killers).
    matcher_cache: Mutex<Vec<(String, Arc<Vec<GlyphFeature>>)>>,
    /// Single-flight guard preventing concurrent prewarm + scan threads from decoding the same PNGs twice.
    prepare_lock: Mutex<()>,
}

impl IconCatalog {
    pub fn load(root: &Path) -> Self {
        let path = root.join("assets").join("data").join("icon_catalog.json");
        let mut items: Vec<CatalogItem> = std::fs::read_to_string(&path)
            .ok()
            .and_then(|s| serde_json::from_str(&s).ok())
            .unwrap_or_default();

        let mut killers_set: HashSet<String> = HashSet::new();
        let mut by_id = HashMap::with_capacity(items.len());
        for (i, it) in items.iter_mut().enumerate() {
            it.index_search_text();
            by_id.insert(it.id.clone(), i);
            if it.role == "killer" && !it.character.is_empty() {
                killers_set.insert(it.character.clone());
            }
        }
        let mut killers: Vec<String> = killers_set.into_iter().collect();
        killers.sort();
        if killers.is_empty() {
            killers.push("blight".into());
        }

        Self {
            root: root.to_path_buf(),
            items,
            killers,
            by_id,
            matcher_cache: Mutex::new(Vec::with_capacity(4)),
            prepare_lock: Mutex::new(()),
        }
    }

    pub fn by_id(&self, id: &str) -> Option<&CatalogItem> {
        self.by_id.get(id).and_then(|&i| self.items.get(i))
    }

    pub fn filter(&self, role: &str, character: &str) -> Vec<&CatalogItem> {
        self.items
            .iter()
            .filter(|it| {
                if it.role != role {
                    return false;
                }
                if role == "killer" {
                    it.character.is_empty() || it.character.eq_ignore_ascii_case(character)
                } else {
                    true
                }
            })
            .collect()
    }

    fn prepare_features(&self, role: &str, character: &str) -> Arc<Vec<GlyphFeature>> {
        const MAX_CACHE_ENTRIES: usize = 4;
        let key = if role == "survivor" {
            "survivor:all".to_string()
        } else {
            format!("{}:{}", role, character)
        };
        let cache_lookup = || -> Option<Arc<Vec<GlyphFeature>>> {
            let mut guard = self.matcher_cache.lock().ok()?;
            let pos = guard.iter().position(|(k, _)| k == &key)?;
            let last = guard.len() - 1;
            if pos != last {
                let entry = guard.remove(pos);
                guard.push(entry);
            }
            Some(Arc::clone(&guard.last()?.1))
        };
        if let Some(hit) = cache_lookup() {
            return hit;
        }

        // Single-flight guard: if another thread just finished decoding this character, reuse it immediately.
        let _flight = self.prepare_lock.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(hit) = cache_lookup() {
            return hit;
        }

        let filtered = self.filter(role, character);
        let extract_one = |item: &CatalogItem| -> Option<GlyphFeature> {
            let p = self.root.join(&item.image);
            let img = image::open(&p).ok()?;
            let rgba = img.to_rgba8();
            let (vec, norm_sq) = extract_glyph_from_rgba(&rgba)?;
            let dilated_block_norms = compute_dilated_block_norms_8x8(&vec);
            Some(GlyphFeature {
                id: item.id.clone(),
                name: item.name.clone(),
                rarity: item.rarity.clone(),
                category: item.category.clone(),
                vec,
                dilated_block_norms,
                norm_sq,
            })
        };

        let threads = if filtered.len() >= 24 {
            std::thread::available_parallelism()
                .map(|n| n.get().clamp(1, 4))
                .unwrap_or(2)
        } else {
            1
        };
        let feats: Vec<GlyphFeature> = if threads > 1 {
            let chunk_size = filtered.len().div_ceil(threads);
            let mut buckets: Vec<Vec<GlyphFeature>> = std::thread::scope(|scope| {
                let handles: Vec<_> = filtered
                    .chunks(chunk_size)
                    .map(|chunk| {
                        scope.spawn(move || {
                            let mut local = Vec::with_capacity(chunk.len());
                            for item in chunk {
                                if let Some(feat) = extract_one(item) {
                                    local.push(feat);
                                }
                            }
                            local
                        })
                    })
                    .collect();
                handles
                    .into_iter()
                    .map(|h| h.join().unwrap_or_default())
                    .collect()
            });
            let total: usize = buckets.iter().map(Vec::len).sum();
            let mut merged = Vec::with_capacity(total);
            for mut b in buckets.drain(..) {
                merged.append(&mut b);
            }
            merged
        } else {
            filtered.into_iter().filter_map(extract_one).collect()
        };

        let arc = Arc::new(feats);
        if let Ok(mut guard) = self.matcher_cache.lock() {
            if let Some(pos) = guard.iter().position(|(k, _)| k == &key) {
                guard.remove(pos);
            } else if guard.len() >= MAX_CACHE_ENTRIES {
                guard.remove(0);
            }
            guard.push((key, Arc::clone(&arc)));
        }
        arc
    }

    /// Pre-warms icon glyph features asynchronously on a single bounded background worker so the
    /// very first Bloodweb scan never stalls decoding 150-350 PNG files, rapid character switches
    /// never spawn unbounded threads, and the latest selected character is ALWAYS warmed!
    pub fn prewarm_features(self: &Arc<Self>, role: String, character: String) {
        static PREWARM_IN_FLIGHT: AtomicBool = AtomicBool::new(false);
        static PREWARM_PENDING: Mutex<Option<(String, String)>> = Mutex::new(None);
        if let Ok(mut slot) = PREWARM_PENDING.lock() {
            *slot = Some((role, character));
        }
        if PREWARM_IN_FLIGHT
            .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
            .is_err()
        {
            return;
        }
        let cat = Arc::clone(self);
        std::thread::spawn(move || {
            loop {
                let next = PREWARM_PENDING.lock().ok().and_then(|mut s| s.take());
                let Some((r, c)) = next else {
                    PREWARM_IN_FLIGHT.store(false, Ordering::Release);
                    // Re-check once after releasing flag to close the race between take() and store(false).
                    let has_more = PREWARM_PENDING.lock().ok().is_some_and(|s| s.is_some());
                    if has_more
                        && PREWARM_IN_FLIGHT
                            .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
                            .is_ok()
                    {
                        continue;
                    }
                    break;
                };
                let _ = cat.prepare_features(&r, &c);
            }
        });
    }
}

/// Attenuates high-saturation colored rarity tile gradients (Pink/Purple/Blue/Green/Brown)
/// before Otsu binarization while keeping neutral-white icon artwork intact (even under ReShade).
#[inline]
fn suppress_rarity_chroma(luma: u8, sat: u8) -> u8 {
    if sat > 95 {
        ((luma as u32 * (255u32 - sat as u32)) / 255) as u8
    } else {
        luma
    }
}

/// Extracts Otsu-thresholded 32x32 bounding-box-normalized blurred glyph from a reference RGBA icon.
/// Handles BOTH transparent-background `wiki_normalized` PNGs (compositing alpha over black so Otsu
/// separates background 0 from full icon artwork instead of slicing shaded strokes at >=175!) AND
/// opaque tiled PNGs (applying chroma suppression symmetrically with live Bloodweb crops).
fn extract_glyph_from_rgba(rgba: &image::RgbaImage) -> Option<([f32; 1024], f32)> {
    let w = rgba.width();
    let h = rgba.height();
    let n_px = (w * h) as usize;
    if n_px < 30 {
        return None;
    }

    let mut transparent_cnt = 0usize;
    for p in rgba.pixels() {
        if p[3] <= 100 {
            transparent_cnt += 1;
        }
    }
    let has_transparent_bg = transparent_cnt * 10 >= n_px;

    if has_transparent_bg {
        let mut gray = vec![0u8; n_px];
        let mask = vec![true; n_px];
        let mut fg_vals = Vec::with_capacity(n_px / 4);
        for y in 0..h {
            for x in 0..w {
                let p = rgba.get_pixel(x, y);
                let idx = (y * w + x) as usize;
                let luma = ((p[2] as u32 * 29 + p[1] as u32 * 150 + p[0] as u32 * 77) >> 8) as u8;
                let comp = ((luma as u32 * p[3] as u32) / 255) as u8;
                gray[idx] = comp;
                if p[3] > 16 {
                    fg_vals.push(comp);
                }
            }
        }
        // Balance foreground pixels with an equal count of 0-background pixels so ultra-thin
        // transparent PNGs (`Blond Hair`, `Knitting Needle`, `Rusted Needle`) always keep `p15 = 0`
        // and `p95 = foreground peak`, preventing Otsu from collapsing on large empty canvases!
        let mut vals = Vec::with_capacity(fg_vals.len() * 2);
        vals.resize(fg_vals.len(), 0u8);
        vals.extend_from_slice(&fg_vals);
        return build_glyph_32(&gray, &mask, w, h, &mut vals, false);
    }

    let mut gray_raw = vec![0u8; n_px];
    let mut gray_sup = vec![0u8; n_px];
    let mut mask = vec![false; n_px];
    let mut vals_raw = Vec::with_capacity(n_px);
    let mut vals_sup = Vec::with_capacity(n_px);
    for y in 0..h {
        for x in 0..w {
            let p = rgba.get_pixel(x, y);
            let idx = (y * w + x) as usize;
            let (rr, gg, bb) = (p[0], p[1], p[2]);
            let luma = ((bb as u32 * 29 + gg as u32 * 150 + rr as u32 * 77) >> 8) as u8;
            gray_raw[idx] = luma;
            if p[3] > 100 {
                let (_, ss, _) = bgr_to_hsv_cv(bb, gg, rr);
                let sup = suppress_rarity_chroma(luma, ss);
                gray_sup[idx] = sup;
                mask[idx] = true;
                vals_raw.push(luma);
                vals_sup.push(sup);
            }
        }
    }
    build_glyph_32(&gray_sup, &mask, w, h, &mut vals_sup, false)
        .or_else(|| build_glyph_32(&gray_raw, &mask, w, h, &mut vals_raw, false))
}

/// Extracts Otsu-thresholded 32x32 glyph from a live Bloodweb node BGRA crop.
/// Suppresses colored rarity tile gradients on ALL rarities (Event, Pink, Purple, Blue, Green, Brown)
/// so thin/small icons (`Focus Lens`, `Braided Bauble`, `Brand New Part`, `Syringe`) never flood Otsu!
fn extract_node_glyph(
    frame: &Frame,
    cx: i32,
    cy: i32,
    radius: i32,
    inner_frac: f32,
) -> Option<([f32; 1024], f32, String, bool)> {
    let r = radius.max(12);
    let patch = frame.crop(cx - r, cy - r, r * 2 + 1, r * 2 + 1);
    if !patch.is_valid() {
        return None;
    }
    let w = patch.width;
    let h = patch.height;
    let mid_x = w as f32 * 0.5;
    let mid_y = h as f32 * 0.5;
    let inner_r2 = (r as f32 * inner_frac).powi(2);

    let n_px = (w * h) as usize;
    let mut mask = vec![false; n_px];
    let mut gray_raw = vec![0u8; n_px];
    let mut gray_sup = vec![0u8; n_px];
    let mut sat_raw = vec![0u8; n_px];
    let mut orange_bright_cnt = 0u32;
    let mut orange_dim_cnt = 0u32;
    let mut v_sum = 0u64;
    let mut mask_cnt = 0u32;
    let mut hue_counts = [0u32; 6]; // pink, purple, blue, green, yellow, brown

    for y in 0..h {
        let dy = y as f32 - mid_y;
        let dy2 = dy * dy;
        for x in 0..w {
            let dx = x as f32 - mid_x;
            if dx * dx + dy2 <= inner_r2 {
                let idx = (y * w + x) as usize;
                mask[idx] = true;
                mask_cnt += 1;
                let (b, g, rr) = patch.pixel_bgr(x, y);
                let (hh, ss, vv) = bgr_to_hsv_cv(b, g, rr);
                let luma = ((b as u32 * 29 + g as u32 * 150 + rr as u32 * 77) >> 8) as u8;
                gray_raw[idx] = luma;
                gray_sup[idx] = suppress_rarity_chroma(luma, ss);
                sat_raw[idx] = ss;
                v_sum += u64::from(vv);
                // Event gold-orange tiles: bright (vv >= 105, ss >= 155) when Available,
                // or vivid-dim (vv >= 72, ss >= 175) when dimmed/Locked (while dark brown tiles stay ss < 155 / vv < 95).
                if (12..=28).contains(&hh) && ss >= 155 && vv >= 105 {
                    orange_bright_cnt += 1;
                } else if (12..=28).contains(&hh) && ss >= 175 && vv >= 72 {
                    orange_dim_cnt += 1;
                }
                if ss > 48 && vv > 22 {
                    if hh > 155 || hh < 8 {
                        hue_counts[0] += 1; // pink
                    } else if hh > 125 {
                        hue_counts[1] += 1; // purple
                    } else if hh > 85 {
                        hue_counts[2] += 1; // blue
                    } else if hh > 38 {
                        hue_counts[3] += 1; // green
                    } else if hh > 20 {
                        hue_counts[4] += 1; // yellow
                    } else {
                        hue_counts[5] += 1; // brown
                    }
                }
            }
        }
    }

    let avg_v = if mask_cnt > 0 { (v_sum / u64::from(mask_cnt)) as u8 } else { 128 };
    let is_event = mask_cnt > 0
        && ((orange_bright_cnt as f32 / mask_cnt as f32) >= 0.24
            || (avg_v < 95 && ((orange_bright_cnt + orange_dim_cnt) as f32 / mask_cnt as f32) >= 0.28));

    let rarity_names = ["pink", "purple", "blue", "green", "yellow", "brown"];
    let min_hue_px = (mask_cnt / 85).max(15);
    let best_ri = hue_counts
        .iter()
        .enumerate()
        .max_by_key(|&(_, &c)| c)
        .filter(|&(_, &c)| c >= min_hue_px)
        .map(|(i, _)| rarity_names[i])
        .unwrap_or("unknown");
    let rarity = if is_event { "event" } else { best_ri }.to_string();

    let (vec, norm_sq) = if is_event {
        let mut vals = Vec::with_capacity(mask_cnt as usize);
        let mut gray_ev = gray_raw.clone();
        for idx in 0..n_px {
            if !mask[idx] {
                continue;
            }
            if sat_raw[idx] > 100 {
                gray_ev[idx] = 0;
            }
            vals.push(gray_ev[idx]);
        }
        build_glyph_32(&gray_ev, &mask, w, h, &mut vals, true)?
    } else {
        let mut vals_sup = Vec::with_capacity(mask_cnt as usize);
        for idx in 0..n_px {
            if mask[idx] {
                vals_sup.push(gray_sup[idx]);
            }
        }
        if let Some(res) = build_glyph_32(&gray_sup, &mask, w, h, &mut vals_sup, true) {
            res
        } else {
            let mut vals_raw = Vec::with_capacity(mask_cnt as usize);
            for idx in 0..n_px {
                if mask[idx] {
                    vals_raw.push(gray_raw[idx]);
                }
            }
            build_glyph_32(&gray_raw, &mask, w, h, &mut vals_raw, true)?
        }
    };
    Some((vec, norm_sq, rarity, is_event))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum NodeBadge {
    None,
    PerkTier,
    AddOn,
}

fn outlined_node_badge(frame: &Frame, x: i32, y: i32, base_r: i32) -> NodeBadge {
    let scale = base_r as f32 / 40.0;
    const W: u32 = 25;
    const H: u32 = 30;
    let mut mask = [0u8; (W * H) as usize];
    let mut luma_grid = [0u8; (W * H) as usize];
    let mut bright_cnt = 0u32;
    let mut dark_cnt = 0u32;
    for row in 0..H {
        let dy_n = row as f32 - 35.0;
        for col in 0..W {
            let dx_n = col as f32 + 6.0;
            let px = x + (dx_n * scale).round() as i32;
            let py = y + (dy_n * scale).round() as i32;
            if px < 0 || py < 0 || px >= frame.width as i32 || py >= frame.height as i32 {
                return NodeBadge::None;
            }
            let (b, g, r) = frame.pixel_bgr(px as u32, py as u32);
            let luma = ((b as u32 * 29 + g as u32 * 150 + r as u32 * 77) >> 8) as u8;
            let chroma = b.max(g).max(r) - b.min(g).min(r);
            let idx = (row * W + col) as usize;
            luma_grid[idx] = luma;
            if luma < 110 {
                dark_cnt += 1;
            }
            // Exclude vivid gold/crimson node ring pixels so Available/Purchased rings never bleed into white badges!
            if is_vivid_gold_ring_bgr(b, g, r) || is_red_ring_bgr(b, g, r) {
                continue;
            }
            if b.min(g).min(r) >= 175 || (luma >= 165 && chroma <= 68) {
                mask[idx] = 255;
                bright_cnt += 1;
            }
        }
    }
    // Reject washed-out bright lobby backgrounds (e.g. Lery's/Ormond walls or lifted ReShade)
    // that lack the dark badge backing.
    if bright_cnt > (W * H * 55) / 100 || dark_cnt < (W * H * 15) / 100 {
        return NodeBadge::None;
    }

    let border_dark_ratio = |c: &crate::vision::ConnectedComp| -> f32 {
        let bx0 = c.min_x.saturating_sub(2);
        let by0 = c.min_y.saturating_sub(2);
        let bx1 = (c.max_x + 2).min(W - 1);
        let by1 = (c.max_y + 2).min(H - 1);
        let mut tot = 0u32;
        let mut dk = 0u32;
        for yy in by0..=by1 {
            for xx in bx0..=bx1 {
                if xx >= c.min_x && xx <= c.max_x && yy >= c.min_y && yy <= c.max_y {
                    continue;
                }
                tot += 1;
                if luma_grid[(yy * W + xx) as usize] < 115 {
                    dk += 1;
                }
            }
        }
        if tot == 0 { 0.0 } else { dk as f32 / tot as f32 }
    };

    let is_plus_cross_shape = |c: &crate::vision::ConnectedComp| -> bool {
        let cw = c.width();
        let ch = c.height();
        if (cw as i32 - ch as i32).abs() > 5 {
            return false;
        }
        let bbox_area = (cw * ch).max(1) as f32;
        let fill = c.area as f32 / bbox_area;
        // A true '+' cross fills ~0.38..0.72 of its bounding box (solid circles/squares/slashes exceed 0.72).
        if !(0.34..=0.74).contains(&fill) {
            return false;
        }
        let mid_x = (c.min_x + c.max_x) / 2;
        let mid_y = (c.min_y + c.max_y) / 2;
        // Central 3x3 intersection of the '+' must be solidly lit
        let mut center_lit = 0u32;
        for yy in mid_y.saturating_sub(1)..=(mid_y + 1).min(H - 1) {
            for xx in mid_x.saturating_sub(1)..=(mid_x + 1).min(W - 1) {
                if mask[(yy * W + xx) as usize] != 0 {
                    center_lit += 1;
                }
            }
        }
        if center_lit < 6 {
            return false;
        }
        // Horizontal and vertical arms through the center must span >= 75% of the bounding box
        let mut h_span = 0u32;
        for xx in c.min_x..=c.max_x {
            let lit = (mid_y.saturating_sub(1)..=(mid_y + 1).min(c.max_y))
                .any(|yy| mask[(yy * W + xx) as usize] != 0);
            if lit {
                h_span += 1;
            }
        }
        let mut v_span = 0u32;
        for yy in c.min_y..=c.max_y {
            let lit = (mid_x.saturating_sub(1)..=(mid_x + 1).min(c.max_x))
                .any(|xx| mask[(yy * W + xx) as usize] != 0);
            if lit {
                v_span += 1;
            }
        }
        if h_span * 4 < cw * 3 || v_span * 4 < ch * 3 {
            return false;
        }
        // At least 3 of the 4 outer 2x2 corners of the bounding box must be dark (distinguishes '+' from blobs!)
        let corners = [
            (c.min_x, c.min_y),
            (c.max_x.saturating_sub(1), c.min_y),
            (c.min_x, c.max_y.saturating_sub(1)),
            (c.max_x.saturating_sub(1), c.max_y.saturating_sub(1)),
        ];
        let mut dark_corners = 0u32;
        for (cx0, cy0) in corners {
            let mut lit = 0u32;
            for yy in cy0..=(cy0 + 1).min(c.max_y) {
                for xx in cx0..=(cx0 + 1).min(c.max_x) {
                    if mask[(yy * W + xx) as usize] != 0 {
                        lit += 1;
                    }
                }
            }
            if lit <= 1 {
                dark_corners += 1;
            }
        }
        dark_corners >= 3
    };

    let components = connected_components(&mask, W, H);
    // Add-on '+' badge: compact square-ish '+' cross emblem in the outer top-right corner with
    // real dark backing and hollow outer corners (rejects solid offering/item artwork completely).
    if components.iter().any(|c| {
        let cx_n = (c.min_x + c.max_x) as f32 * 0.5 + 6.0;
        let cy_n = (c.min_y + c.max_y) as f32 * 0.5 - 35.0;
        cx_n * cx_n + cy_n * cy_n >= 18.0 * 18.0
            && c.width() >= 10
            && c.height() >= 10
            && c.width() <= 21
            && c.height() <= 22
            && (48..=260).contains(&c.area)
            && border_dark_ratio(c) >= 0.32
            && is_plus_cross_shape(c)
    }) {
        return NodeBadge::AddOn;
    }

    // Perk Tier ticks: Tier II / III have >= 2 aligned vertical ticks on a dark backing;
    // Tier I has 1 crisp vertical tick on a dark backing; 720p/low-scale Tier II/III can merge
    // into a 6..=11 px wide component with >= 2 vertical stroke columns.
    let ticks: Vec<&crate::vision::ConnectedComp> = components
        .iter()
        .filter(|c| (2..=5).contains(&c.width()) && (5..=11).contains(&c.height()) && c.area >= 10)
        .collect();
    if ticks.len() >= 2 {
        let has_aligned_pair = ticks.iter().enumerate().any(|(i, a)| {
            ticks.iter().skip(i + 1).any(|b| {
                let (left, right) = if a.min_x <= b.min_x { (a, b) } else { (b, a) };
                // Perk Tier II / III ticks sit side-by-side along the 45° top-right diamond edge.
                let dy = (left.min_y as i32 - right.min_y as i32).abs();
                let dx = right.min_x as i32 - left.max_x as i32;
                if dy > 10 || dx < -1 || dx > 14 {
                    return false;
                }
                let combined = crate::vision::ConnectedComp {
                    min_x: left.min_x.min(right.min_x),
                    max_x: left.max_x.max(right.max_x),
                    min_y: left.min_y.min(right.min_y),
                    max_y: left.max_y.max(right.max_y),
                    area: left.area + right.area,
                    cx: 0.0,
                    cy: 0.0,
                };
                border_dark_ratio(&combined) >= 0.22
            })
        });
        if has_aligned_pair {
            return NodeBadge::PerkTier;
        }
    }
    if ticks.len() == 1 {
        let t = ticks[0];
        if t.height() >= t.width() + 2
            && (6..=11).contains(&t.height())
            && (12..=48).contains(&t.area)
            && t.min_x >= 2
            && t.max_x <= W - 3
            && t.min_y >= 2
            && t.max_y <= H - 3
            && border_dark_ratio(t) >= 0.55
        {
            return NodeBadge::PerkTier;
        }
    }
    // Merged Tier II/III ticks at 720p or 70-85% UI scale
    let has_merged_ticks = components.iter().any(|c| {
        if !(6..=11).contains(&c.width())
            || !(5..=11).contains(&c.height())
            || !(24..=95).contains(&c.area)
            || border_dark_ratio(c) < 0.50
        {
            return false;
        }
        let mut col_counts = [0u32; 12];
        let cw = c.width() as usize;
        for xx in c.min_x..=c.max_x {
            let mut cnt = 0u32;
            for yy in c.min_y..=c.max_y {
                if mask[(yy * W + xx) as usize] != 0 {
                    cnt += 1;
                }
            }
            col_counts[(xx - c.min_x) as usize] = cnt;
        }
        let ch = c.height();
        let mut peaks = 0u32;
        for i in 0..cw {
            let cur = col_counts[i];
            if cur >= ch.saturating_sub(2).max(4) {
                let left_lower = i == 0 || col_counts[i - 1] < cur;
                let right_le = i + 1 == cw || col_counts[i + 1] <= cur;
                if left_lower && right_le {
                    peaks += 1;
                }
            }
        }
        peaks >= 2
    });
    if has_merged_ticks { NodeBadge::PerkTier } else { NodeBadge::None }
}

fn build_glyph_32(
    gray: &[u8],
    mask: &[bool],
    w: u32,
    h: u32,
    vals: &mut Vec<u8>,
    remove_badge: bool,
) -> Option<([f32; 1024], f32)> {
    if vals.len() < 30 {
        return None;
    }
    // Single-pass 256-bin histogram computes exact p15, p95, and Otsu without sorting!
    let mut hist = [0u32; 256];
    for &v in vals.iter() {
        hist[v as usize] += 1;
    }
    let n = vals.len() as u32;
    let t15 = (n * 15) / 100;
    let t95 = (n * 95) / 100;
    let mut acc_h = 0u32;
    let mut p15 = 0u8;
    let mut p95 = 255u8;
    let mut got15 = false;
    for (v, &c) in hist.iter().enumerate() {
        acc_h += c;
        if !got15 && acc_h > t15 {
            p15 = v as u8;
            got15 = true;
        }
        if acc_h > t95 {
            p95 = v as u8;
            break;
        }
    }
    if p95.saturating_sub(p15) < 28 {
        return None;
    }

    // Otsu threshold
    let total = vals.len() as f64;
    let sum_all: f64 = hist.iter().enumerate().map(|(i, &c)| i as f64 * c as f64).sum();
    let mut sum_b = 0.0f64;
    let mut wb = 0.0f64;
    let mut best_var = -1.0f64;
    let mut otsu = 128u8;
    for t in 0..256 {
        wb += hist[t] as f64;
        if wb == 0.0 {
            continue;
        }
        let wf = total - wb;
        if wf == 0.0 {
            break;
        }
        sum_b += t as f64 * hist[t] as f64;
        let mb = sum_b / wb;
        let mf = (sum_all - sum_b) / wf;
        let var = wb * wf * (mb - mf) * (mb - mf);
        if var > best_var {
            best_var = var;
            otsu = t as u8;
        }
    }
    let floor_k = if !remove_badge && p15 <= 5 { 0.44f32 } else { 0.52f32 };
    let thresh = otsu.max((p95 as f32 * floor_k) as u8);

    // Binary mask + connected-component filtering (removes noise flecks & top-right '+' add-on badge)
    let mut bin = vec![0u8; (w * h) as usize];
    for y in 0..h {
        for x in 0..w {
            let idx = (y * w + x) as usize;
            if mask[idx] && gray[idx] > thresh {
                bin[idx] = 255;
            }
        }
    }

    // Pixel-exact connected-component filtering (removes noise flecks & top-right '+' add-on badge
    // without punching rectangular bounding-box holes in overlapping glyph strokes!).
    let min_area = ((w * h) as f32 * 0.001).max(3.0) as u32;
    let max_badge_area = ((w * h) as f32 * 0.06) as u32;
    let mut visited = vec![false; (w * h) as usize];
    let mut stack: Vec<(u32, u32)> = Vec::new();
    let mut pixels: Vec<usize> = Vec::new();
    for sy in 0..h {
        for sx in 0..w {
            let start_idx = (sy * w + sx) as usize;
            if bin[start_idx] == 0 || visited[start_idx] {
                continue;
            }
            visited[start_idx] = true;
            stack.clear();
            pixels.clear();
            stack.push((sx, sy));
            let (mut c_min_x, mut c_max_x) = (sx, sx);
            let (mut c_min_y, mut c_max_y) = (sy, sy);
            let mut sum_x = 0u64;
            while let Some((px, py)) = stack.pop() {
                let idx = (py * w + px) as usize;
                pixels.push(idx);
                sum_x += px as u64;
                c_min_x = c_min_x.min(px);
                c_max_x = c_max_x.max(px);
                c_min_y = c_min_y.min(py);
                c_max_y = c_max_y.max(py);
                for ny in py.saturating_sub(1)..=(py + 1).min(h - 1) {
                    for nx in px.saturating_sub(1)..=(px + 1).min(w - 1) {
                        let nidx = (ny * w + nx) as usize;
                        if bin[nidx] != 0 && !visited[nidx] {
                            visited[nidx] = true;
                            stack.push((nx, ny));
                        }
                    }
                }
            }
            let area = pixels.len() as u32;
            let cw = (c_max_x - c_min_x + 1) as f32;
            let cx = sum_x as f32 / area.max(1) as f32;
            let is_badge = remove_badge
                && (c_min_x as f32) > w as f32 * 0.55
                && cx > w as f32 * 0.65
                && (c_max_y as f32) < h as f32 * 0.42
                && cw < w as f32 * 0.32
                && area < max_badge_area;
            if area < min_area || is_badge {
                for idx in &pixels {
                    bin[*idx] = 0;
                }
            }
        }
    }

    let mut min_x = w;
    let mut max_x = 0u32;
    let mut min_y = h;
    let mut max_y = 0u32;
    let mut cnt = 0u32;
    for y in 0..h {
        for x in 0..w {
            let idx = (y * w + x) as usize;
            if bin[idx] > 0 {
                min_x = min_x.min(x);
                max_x = max_x.max(x);
                min_y = min_y.min(y);
                max_y = max_y.max(y);
                cnt += 1;
            }
        }
    }
    if cnt < 18 || max_x <= min_x || max_y <= min_y {
        return None;
    }

    let bw = (max_x - min_x + 1) as f32;
    let bh = (max_y - min_y + 1) as f32;
    let scale = 28.0 / bw.max(bh);
    let tw = (bw * scale).round().clamp(1.0, 28.0) as u32;
    let th = (bh * scale).round().clamp(1.0, 28.0) as u32;
    let ox = (32 - tw) / 2;
    let oy = (32 - th) / 2;

    let mut raw32 = [0.0f32; 1024];
    for y in 0..th {
        let sy = (min_y + ((y as f32 / th as f32) * bh) as u32).min(max_y);
        for x in 0..tw {
            let sx = (min_x + ((x as f32 / tw as f32) * bw) as u32).min(max_x);
            if bin[(sy * w + sx) as usize] > 0 {
                raw32[((oy + y) * 32 + (ox + x)) as usize] = 1.0;
            }
        }
    }

    // 3x3 Gaussian blur (sigma ~0.7) for translation tolerance
    let mut blurred = [0.0f32; 1024];
    let k = [0.075f32, 0.125, 0.075, 0.125, 0.20, 0.125, 0.075, 0.125, 0.075];
    let mut norm_sq = 0.0f32;
    for y in 0..32i32 {
        for x in 0..32i32 {
            let mut acc = 0.0f32;
            let mut ki = 0;
            for dy in -1..=1 {
                for dx in -1..=1 {
                    let nx = (x + dx).clamp(0, 31);
                    let ny = (y + dy).clamp(0, 31);
                    acc += raw32[(ny * 32 + nx) as usize] * k[ki];
                    ki += 1;
                }
            }
            blurred[(y * 32 + x) as usize] = acc;
            norm_sq += acc * acc;
        }
    }
    if norm_sq < 1.0 {
        return None;
    }
    Some((blurred, norm_sq))
}

#[inline]
fn dot_slice_8lane(a: &[f32], b: &[f32]) -> f32 {
    let n = a.len().min(b.len());
    let mut acc = [0.0f32; 8];
    let chunks = n / 8;
    for c in 0..chunks {
        let k = c * 8;
        acc[0] += a[k] * b[k];
        acc[1] += a[k + 1] * b[k + 1];
        acc[2] += a[k + 2] * b[k + 2];
        acc[3] += a[k + 3] * b[k + 3];
        acc[4] += a[k + 4] * b[k + 4];
        acc[5] += a[k + 5] * b[k + 5];
        acc[6] += a[k + 6] * b[k + 6];
        acc[7] += a[k + 7] * b[k + 7];
    }
    let mut tail = 0.0f32;
    for k in (chunks * 8)..n {
        tail += a[k] * b[k];
    }
    ((acc[0] + acc[1]) + (acc[2] + acc[3])) + ((acc[4] + acc[5]) + (acc[6] + acc[7])) + tail
}

/// Dice overlap with ±1px shift tolerance, provably exact 64-FMA dilated-block Cauchy-Schwarz
/// pruning (0 false negatives across all 5 shifts), and 8-lane dot products.
fn best_dice_score(
    a: &[f32; 1024],
    abn: &[f32; 64],
    na: f32,
    b: &[f32; 1024],
    b_dilated_bn: &[f32; 64],
    nb: f32,
    min_needed: f32,
) -> f32 {
    let denom = na + nb + 1e-6;
    // 1. Scalar Cauchy-Schwarz upper bound (~3ns, 0 false negatives)
    if min_needed > 0.0 && (2.0 * (na * nb).sqrt()) / denom <= min_needed {
        return 0.0;
    }
    let scale = 2.0 / denom;
    // 2. Provably exact 64-block Cauchy-Schwarz upper bound across ALL 5 shifts `(0,0),(±1,0),(0,±1)`:
    //    max_{shift} dot(a, b_shift) <= sum_k ||a_k||_2 * ||b_dilated_6x6_k||_2 (0 false negatives!).
    if min_needed > 0.0 {
        let upper_all_shifts = dot_slice_8lane(abn, b_dilated_bn) * scale;
        if upper_all_shifts + 1e-4 < min_needed {
            return 0.0;
        }
    }
    // (0, 0): full 1024-element contiguous dot product!
    let mut best = dot_slice_8lane(a, b) * scale;
    // (0, -1) and (0, +1): contiguous 992-element vertical shifts!
    let s_up = dot_slice_8lane(&a[32..1024], &b[0..992]) * scale;
    if s_up > best { best = s_up; }
    let s_dn = dot_slice_8lane(&a[0..992], &b[32..1024]) * scale;
    if s_dn > best { best = s_dn; }
    // (-1, 0) and (+1, 0): 31-wide row slices without inner bounds checks!
    let mut dot_l = 0.0f32;
    let mut dot_r = 0.0f32;
    for y in 0..32usize {
        let r = y * 32;
        dot_l += dot_slice_8lane(&a[r + 1..r + 32], &b[r..r + 31]);
        dot_r += dot_slice_8lane(&a[r..r + 31], &b[r + 1..r + 32]);
    }
    let s_l = dot_l * scale;
    if s_l > best { best = s_l; }
    let s_r = dot_r * scale;
    if s_r > best { best = s_r; }
    best
}

/// Precomputed 61x61 annular white mask for the Level 50 Prestige wreath (masks out the P1..P100 numeral inside!)
struct PrestigeWreathTemplate {
    size: usize,
    white: Vec<f32>, // 1.0 where white wreath pixel, 0.0 elsewhere
    mask: Vec<bool>, // true only in annulus 10..28px (20..56px at 1080p)
    norm: f32,
}

impl PrestigeWreathTemplate {
    fn load(path: &Path) -> Option<Self> {
        let img = image::open(path).ok()?.to_rgba8();
        let size = 61usize;
        let resized = image::imageops::resize(&img, size as u32, size as u32, image::imageops::FilterType::Triangle);
        let half = (size / 2) as f32;
        let mut white = vec![0.0f32; size * size];
        let mut mask = vec![false; size * size];
        let mut sq = 0.0f32;
        for y in 0..size {
            for x in 0..size {
                let dx = x as f32 - half;
                let dy = y as f32 - half;
                let r2 = dx * dx + dy * dy;
                let idx = y * size + x;
                // Annulus strictly covers the white laurel wreath (r=8.5..14) + thin outer ring (r=18..20.5)
                // inside the dark crimson disk: masks out the P1..P100 numeral inside AND excludes 100% of
                // bright lobby background outside (Lery's / Ormond / Eyrie / ReShade)!
                if r2 >= 8.5 * 8.5 && r2 <= 20.5 * 20.5 {
                    mask[idx] = true;
                    let p = resized.get_pixel(x as u32, y as u32);
                    let (_, ss, vv) = bgr_to_hsv_cv(p[2], p[1], p[0]);
                    if ss < 100 && vv > 155 {
                        white[idx] = 1.0;
                        sq += 1.0;
                    }
                }
            }
        }
        let norm = sq.sqrt();
        if norm < 4.0 {
            return None;
        }
        Some(Self { size, white, mask, norm })
    }

    fn score_at(&self, frame: &Frame, cx: i32, cy: i32, scale: f32) -> f32 {
        let w = frame.width as i32;
        let h = frame.height as i32;
        let half = (self.size / 2) as f32;
        let mut dot = 0.0f32;
        let mut obs_sq = 0.0f32;
        for y in 0..self.size {
            let fy = cy as f32 + (y as f32 - half) * 2.0 * scale;
            let py = fy.round() as i32;
            if py < 0 || py >= h {
                continue;
            }
            for x in 0..self.size {
                let idx = y * self.size + x;
                if !self.mask[idx] {
                    continue;
                }
                let fx = cx as f32 + (x as f32 - half) * 2.0 * scale;
                let px = fx.round() as i32;
                if px < 0 || px >= w {
                    continue;
                }
                let (b, g, r) = frame.pixel_bgr(px as u32, py as u32);
                let (_, ss, vv) = bgr_to_hsv_cv(b, g, r);
                if ss < 115 && vv > 125 {
                    obs_sq += 1.0;
                    dot += self.white[idx];
                }
            }
        }
        if obs_sq < 25.0 {
            return 0.0;
        }
        dot / (self.norm * obs_sq.sqrt() + 1e-5)
    }
}

struct CenterTemplateEntry {
    tpl: NccTemplate,
    coarse_2x: Option<NccTemplate>,
    coarse_4x: Option<NccTemplate>,
    base_r: i32,
    skin: WebLayout,
}

impl CenterTemplateEntry {
    fn from_gray(img: &GrayImage, base_r: i32, skin: WebLayout) -> Option<Self> {
        let tpl = NccTemplate::from_gray(img)?;
        let img_2x = (img.width >= 20 && img.height >= 20).then(|| img.downsample_2x());
        let coarse_2x = img_2x.as_ref().and_then(NccTemplate::from_gray);
        let coarse_4x = img_2x
            .as_ref()
            .filter(|g2| g2.width >= 10 && g2.height >= 10)
            .and_then(|g2| NccTemplate::from_gray(&g2.downsample_2x()));
        Some(Self { tpl, coarse_2x, coarse_4x, base_r, skin })
    }
}

pub struct BloodwebDetector {
    center_templates: Vec<CenterTemplateEntry>,
    outlined_inner_templates: Vec<CenterTemplateEntry>,
    prestige_wreath: Option<PrestigeWreathTemplate>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum WebLayout {
    Classic,
    Outlined,
}

impl BloodwebDetector {
    pub fn load(root: &Path) -> Self {
        let mut center_templates = Vec::new();
        let mut outlined_inner_templates = Vec::new();
        let mut prestige_wreath = None;
        let ref_dir = root.join("assets").join("bloodweb_refs");
        if let Ok(rd) = std::fs::read_dir(&ref_dir) {
            let mut paths: Vec<PathBuf> = rd.flatten().map(|e| e.path()).collect();
            // Sort deterministically so 100%-scale templates always load before any ui90 variants!
            paths.sort_by(|a, b| {
                let fa = a.file_name().and_then(|n| n.to_str()).unwrap_or("");
                let fb = b.file_name().and_then(|n| n.to_str()).unwrap_or("");
                fa.contains("ui90")
                    .cmp(&fb.contains("ui90"))
                    .then_with(|| fa.cmp(fb))
            });
            let mut seen_bytes: Vec<Vec<u8>> = Vec::new();
            for p in paths {
                if !p.extension().and_then(|e| e.to_str()).map(|e| e.eq_ignore_ascii_case("png")).unwrap_or(false) {
                    continue;
                }
                let fname = p.file_name().and_then(|n| n.to_str()).unwrap_or("");
                if fname.contains("prestige_wreath") {
                    prestige_wreath = PrestigeWreathTemplate::load(&p);
                    continue;
                }
                let Ok(bytes) = std::fs::read(&p) else {
                    continue;
                };
                // Skip byte-identical duplicates (e.g. ui90_center_level11.png == center_level11.png,
                // v56_early_center_glyph.png == glyph.png) which otherwise corrupt base_r or double NCC work!
                if seen_bytes.iter().any(|prev| prev == &bytes) {
                    continue;
                }
                seen_bytes.push(bytes.clone());
                let Ok(img) = image::load_from_memory(&bytes) else {
                    continue;
                };
                let luma = img.to_luma8();
                let g = GrayImage {
                    width: luma.width(),
                    height: luma.height(),
                    data: luma.into_raw(),
                };
                if fname == "v103_center.png" {
                    // The outer pixels change when connected branches turn gold or red.
                    // Match the emblem inside the frame across both fresh and active webs
                    // across the full 70..110% UI scale range in 5% steps!
                    let inset = (g.width / 12) as i32;
                    let size = g.width as i32 - 2 * inset;
                    let glyph = g.crop(inset, inset, size, size);
                    for scale in [1.0f32, 0.95, 0.90, 0.85, 0.80, 0.75, 0.70, 1.05, 1.10] {
                        let radius = (40.0 * scale).round() as i32;
                        for (reference, templates) in [(&g, &mut center_templates), (&glyph, &mut outlined_inner_templates)] {
                            let dim = (reference.width as f32 * scale).round().max(18.0) as u32;
                            if let Some(entry) = CenterTemplateEntry::from_gray(&reference.resize(dim, dim), radius, WebLayout::Outlined) {
                                templates.push(entry);
                            }
                        }
                    }
                    continue;
                }
                // Real 100%-scale center glyphs are ~49x49 -> base_r = 40; real 90%-scale are <=45x45 -> base_r = 36
                let is_true_90 = g.width <= 45 && g.height <= 45;
                if let Some(entry) = CenterTemplateEntry::from_gray(&g, if is_true_90 { 36 } else { 40 }, WebLayout::Classic) {
                    center_templates.push(entry);
                }
                // Synthesize scaled Classic center templates across 70%..105% UI scales (5% steps)!
                if !is_true_90 && g.width >= 46 {
                    let mut seen_dims = vec![g.width];
                    for scale in [0.95f32, 0.90, 0.85, 0.80, 0.75, 0.70, 1.05] {
                        let dim = ((g.width as f32 * scale).round() as u32).max(20);
                        if seen_dims.contains(&dim) {
                            continue;
                        }
                        seen_dims.push(dim);
                        let gs = g.resize(dim, dim);
                        let radius = (40.0 * scale).round() as i32;
                        if let Some(entry) = CenterTemplateEntry::from_gray(&gs, radius, WebLayout::Classic) {
                            center_templates.push(entry);
                        }
                    }
                }
            }
        }
        Self {
            center_templates,
            outlined_inner_templates,
            prestige_wreath,
        }
    }

    /// Detects the Level 50 Prestige-ready wreath medallion (works for P1..P100 — inner numeral is masked out!)
    /// Proposes centers from any known `hint`, the large bright-red 8-pointed Prestige star, and both
    /// DBD 10.3.0 (`y=0.491*h`) and legacy (`y=0.520*h`) pane positions, then verifies the annular white wreath!
    pub fn find_prestige_center(&self, frame: &Frame) -> Option<(i32, i32, i32)> {
        self.find_prestige_center_with_hint(frame, None)
    }

    pub fn find_prestige_center_with_hint(
        &self,
        frame: &Frame,
        hint: Option<(i32, i32, i32)>,
    ) -> Option<(i32, i32, i32)> {
        let wreath = self.prestige_wreath.as_ref()?;
        if !frame.is_valid() {
            return None;
        }
        let w = frame.width;
        let h = frame.height;
        let aspect = w as f32 / h.max(1) as f32;
        let is_wide = aspect > 1.5;
        let is_ultrawide = aspect > 1.9;
        let x0 = if is_ultrawide {
            (w as f32 * 0.05) as u32
        } else if is_wide {
            (w as f32 * 0.14) as u32
        } else {
            0
        };
        let x1 = if is_wide { (w as f32 * 0.66) as u32 } else { w };
        let y0 = (h as f32 * 0.16) as u32;
        let y1 = (h as f32 * 0.88) as u32;

        // Build 2x-downsampled bright-red mask and apply a 5x5 morphological dilation so the white
        // laurel wreath / dark inner border of Prestige 1..100 stars cannot split the red halo into
        // tiny sub-threshold fragments (fixes cold no-hint Prestige 7 detection on winter snow fog!).
        let dw = ((x1 - x0) / 2).max(1);
        let dh = ((y1 - y0) / 2).max(1);
        let mut raw_red = vec![0u8; (dw * dh) as usize];
        for dy in 0..dh {
            let sy = y0 + dy * 2;
            for dx in 0..dw {
                let sx = x0 + dx * 2;
                let (b, g, r) = frame.pixel_bgr(sx, sy);
                let (hh, ss, vv) = bgr_to_hsv_cv(b, g, r);
                if (hh < 12 || hh > 168) && ss > 125 && vv > 50 {
                    raw_red[(dy * dw + dx) as usize] = 255;
                }
            }
        }
        // Separable 5x5 box dilation (horizontal then vertical): merges split star petals in ~0.2ms.
        let dwi = dw as usize;
        let dhi = dh as usize;
        let mut tmp_red = vec![0u8; dwi * dhi];
        for y in 0..dhi {
            let row = y * dwi;
            let mut run = 0u32;
            for x in 0..dwi {
                if raw_red[row + x] != 0 {
                    run = 3;
                }
                if run > 0 {
                    tmp_red[row + x] = 255;
                    run -= 1;
                }
            }
            let mut run_b = 0u32;
            for x in (0..dwi).rev() {
                if raw_red[row + x] != 0 {
                    run_b = 3;
                }
                if run_b > 0 {
                    tmp_red[row + x] = 255;
                    run_b -= 1;
                }
            }
        }
        let mut red_mask = vec![0u8; dwi * dhi];
        for x in 0..dwi {
            let mut run = 0u32;
            for y in 0..dhi {
                if tmp_red[y * dwi + x] != 0 {
                    run = 3;
                }
                if run > 0 {
                    red_mask[y * dwi + x] = 255;
                    run -= 1;
                }
            }
            let mut run_b = 0u32;
            for y in (0..dhi).rev() {
                if tmp_red[y * dwi + x] != 0 {
                    run_b = 3;
                }
                if run_b > 0 {
                    red_mask[y * dwi + x] = 255;
                    run_b -= 1;
                }
            }
        }

        let comps = connected_components(&red_mask, dw, dh);
        let base_scale = if is_wide || h > 1100 { h as f32 / 1080.0 } else { 1.0 };
        let pane_x_modern = w as f32 * if is_wide { 0.354 } else { 0.5 };
        let pane_y_modern = h as f32 * 0.491;
        let pane_x_legacy = w as f32 * if is_wide { 0.356 } else { 0.5 };
        let pane_y_legacy = h as f32 * 0.520;

        let mut cands: Vec<(f32, i32, i32)> = Vec::new();
        for c in comps {
            let cw = (c.width() * 2) as f32;
            let ch = (c.height() * 2) as f32;
            let ratio = cw / ch.max(1.0);
            if cw >= 65.0 * base_scale
                && cw <= 280.0 * base_scale
                && ch >= 65.0 * base_scale
                && ch <= 280.0 * base_scale
                && ratio >= 0.62
                && ratio <= 1.55
                && (c.area as f32) >= 220.0 * base_scale * base_scale
            {
                let cx = x0 as f32 + c.cx * 2.0;
                let cy = y0 as f32 + c.cy * 2.0;
                let d = ((cx - pane_x_modern).abs() + (cy - pane_y_modern).abs())
                    .min((cx - pane_x_legacy).abs() + (cy - pane_y_legacy).abs());
                cands.push((d, cx.round() as i32, cy.round() as i32));
            }
        }
        cands.sort_by(|a, b| a.0.partial_cmp(&b.0).unwrap_or(CmpOrdering::Equal));
        cands.truncate(8);

        let scales: Vec<f32> = [0.62f32, 0.70, 0.78, 0.88, 1.0, 1.12, 1.25, 1.5, 1.65, 1.80, 1.95]
            .iter()
            .map(|&s| s * base_scale)
            .collect();

        let mut best: Option<(f32, i32, i32, i32)> = None;
        // Tuple: (cx, cy, at_pane, min_red_pct)
        let mut all_candidates: Vec<(i32, i32, bool, u32)> = Vec::with_capacity(cands.len() + 3);
        // Evaluate known center hint from the previous 49 levels first (catches bright/red lobbies &
        // fragmented stars), STILL requiring >= 12% crimson pixels so non-Prestige white artwork can never false-trigger!
        if let Some((hx, hy, _)) = hint {
            if hx > 0 && hx < w as i32 && hy > 0 && hy < h as i32 {
                all_candidates.push((hx, hy, false, 12));
            }
        }
        all_candidates.extend(cands.into_iter().map(|(_, x, y)| (x, y, false, 0)));
        if is_wide {
            all_candidates.push((pane_x_modern.round() as i32, pane_y_modern.round() as i32, true, 15));
            all_candidates.push((pane_x_legacy.round() as i32, pane_y_legacy.round() as i32, true, 15));
            if is_ultrawide {
                // On 21:9/32:9 monitors DBD may left-anchor the Bloodweb relative to 16:9 height.
                let uw_x_modern = (h as f32 * (16.0 / 9.0) * 0.354).min(pane_x_modern);
                let uw_x_legacy = (h as f32 * (16.0 / 9.0) * 0.356).min(pane_x_legacy);
                all_candidates.push((uw_x_modern.round() as i32, pane_y_modern.round() as i32, true, 15));
                all_candidates.push((uw_x_legacy.round() as i32, pane_y_legacy.round() as i32, true, 15));
            }
        }
        for (cx, cy, at_pane, min_red_pct) in all_candidates {
            if at_pane && best.is_some() {
                break;
            }
            // Confirm bright white laurel wreath pixels exist inside the red star (rejects ordinary red center glyph!)
            let wr_r = (48.0 * base_scale).round().max(24.0) as i32;
            let wx0 = (cx - wr_r).max(0) as u32;
            let wy0 = (cy - wr_r).max(0) as u32;
            let wx1 = (cx + wr_r).min(w as i32 - 1) as u32;
            let wy1 = (cy + wr_r).min(h as i32 - 1) as u32;
            let mut w_cnt = 0u32;
            let mut red_count = 0u32;
            let mut tot_cnt = 0u32;
            let mut yy = wy0;
            while yy <= wy1 {
                let mut xx = wx0;
                while xx <= wx1 {
                    let (b, g, r) = frame.pixel_bgr(xx, yy);
                    let (hue, ss, vv) = bgr_to_hsv_cv(b, g, r);
                    if (hue < 12 || hue > 168) && ss > 130 && vv > 50 {
                        red_count += 1;
                    }
                    if ss < 120 && vv > 145 {
                        w_cnt += 1;
                    }
                    tot_cnt += 1;
                    xx += 2;
                }
                yy += 2;
            }
            if (w_cnt as f32 / tot_cnt.max(1) as f32) < 0.045 {
                continue;
            }

            if min_red_pct > 0 && red_count * 100 < tot_cnt * min_red_pct {
                continue;
            }
            // Prestige 7 on winter-fog lobbies scores ~0.535 with red_pct >= 15% and white_pct >= 10%;
            // 0.48 keeps huge headroom above normal non-Prestige stars (<0.25) while catching cold P1-P100!
            let threshold = if at_pane { 0.48 } else { 0.42 };
            let off_s = (4.0 * base_scale).round().max(1.0) as i32;
            let pane_offsets = [-off_s * 3, -off_s * 2, -off_s, 0, off_s, off_s * 2, off_s * 3];
            let wide_offsets = [-off_s * 2, -off_s, 0, off_s, off_s * 2];
            let offsets: &[i32] = if at_pane { &pane_offsets } else { &wide_offsets };
            // Refine center and verify annular white wreath correlation
            for &sc in &scales {
                for &dy in offsets {
                    for &dx in offsets {
                        let s = wreath.score_at(frame, cx + dx, cy + dy, sc);
                        if s >= threshold && best.map(|b| s > b.0).unwrap_or(true) {
                            best = Some((s, cx + dx, cy + dy, (42.0 * sc).round() as i32));
                        }
                    }
                }
            }
        }
        best.map(|(_, cx, cy, r)| (cx, cy, r))
    }

    /// Detects the Prestige Reward / Unlock modal ("UNLOCKED" / "РАЗБЛОКИРОВАНО" / "НАВЫКИ РАЗБЛОКИРОВАНЫ"
    /// + bottom-right "OK" button) and returns the clickable `(x, y)` coordinates in window-local pixels!
    pub fn find_reward_ok_button(frame: &Frame, ocr: &WinOcr) -> Option<(i32, i32)> {
        Self::find_reward_ok_button_ex(frame, ocr, false)
    }

    pub fn find_reward_ok_button_ex(
        frame: &Frame,
        ocr: &WinOcr,
        allow_titleless_ok: bool,
    ) -> Option<(i32, i32)> {
        if !frame.is_valid() {
            return None;
        }
        let view = frame.clone().into_game_view();
        let dx = view.origin_x - frame.origin_x;
        let dy = view.origin_y - frame.origin_y;
        let frame = &view;
        let w = frame.width as i32;
        let h = frame.height as i32;
        // 1. Check bottom-right OK button zone (76%..95% x, 76%..94% y)
        let ok_roi = frame.crop(
            (w as f32 * 0.76) as i32,
            (h as f32 * 0.76) as i32,
            (w as f32 * 0.19) as i32,
            (h as f32 * 0.18) as i32,
        );
        let pages = ocr.recognize_positioned(&ok_roi, true);
        let button = pages.iter().flatten().find(|line| is_reward_ok_token(&line.text))?;
        let click_pt = {
            let (x1, y1, x2, y2) = button.bounds;
            (
                dx + ok_roi.origin_x - frame.origin_x + ((x1 + x2) * 0.5).round() as i32,
                dy + ok_roi.origin_y - frame.origin_y + ((y1 + y2) * 0.5).round() as i32,
            )
        };
        // 2. Confirm top-center reward banner using fast RU+EN mode (widened ROI for 70-100% UI scale
        //    and multi-line Russian titles like "ОБЩИЕ НАВЫКИ РАЗБЛОКИРОВАНЫ" / "АМУЛЕТ РАЗБЛОКИРОВАН").
        let title_roi = frame.crop(
            (w as f32 * 0.16) as i32,
            (h as f32 * 0.10) as i32,
            (w as f32 * 0.68) as i32,
            (h as f32 * 0.32) as i32,
        );
        let mut title_lines = ocr.recognize_frame_with_mode(&title_roi, 1);
        let mut has_title = title_lines.iter().any(|l| is_reward_modal_title(l));
        if !has_title {
            // Fall back to all installed Windows OCR languages (DE/FR/ES/PL/IT/PT/JA/KO/ZH/TH).
            title_lines = ocr.recognize_frame(&title_roi);
            has_title = title_lines.iter().any(|l| is_reward_modal_title(l));
        }
        if has_title {
            return Some(click_pt);
        }
        // Fallback while explicitly awaiting post-Prestige modal dismissal on systems where Windows lacks
        // the Russian OCR language pack (so Cyrillic title fails to OCR even though bottom-right "OK" reads cleanly!).
        if allow_titleless_ok && is_strict_ok_token(&button.text) {
            return Some(click_pt);
        }
        None
    }

    fn purchase_confirmed(frame: &Frame, target: &BwNode) -> bool {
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
        // Purchased nodes shrink from full radius to ~76% radius immediately upon committing.
        let shrunk_r = ((radius as f32 * 0.76).round() as i32).max(10);
        if shrunk_r < radius - 1 {
            let (sred, sgold) = Self::ring_fractions(roi, x, y, shrunk_r);
            if node_ring_state(sred, sgold) == BwNodeState::Purchased {
                return true;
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

    fn find_center_with_shrink(
        &self,
        gray_full: &GrayImage,
        w: u32,
        h: u32,
        shrink: f32,
        hint: Option<(i32, i32, i32)>,
        hint_layout: Option<WebLayout>,
        ui_scale_pct: i32,
    ) -> Option<((i32, i32, i32), WebLayout)> {
        let gray_owned;
        let gray: &GrayImage = if (shrink - 1.0).abs() > 0.015 {
            gray_owned = gray_full.resize(
                (w as f32 * shrink).round() as u32,
                (h as f32 * shrink).round() as u32,
            );
            &gray_owned
        } else {
            gray_full
        };

        let expected_r = 40.0 * (ui_scale_pct.clamp(70, 110) as f32 / 100.0);
        let preferred_r = hint.map(|(_, _, r)| r as f32 * shrink).unwrap_or(expected_r);

        struct SearchPyramid {
            left: i32,
            top: i32,
            search: GrayImage,
            int_1x: GrayIntegral,
            pyr_2x: Option<(GrayImage, GrayIntegral)>,
            pyr_4x: Option<(GrayImage, GrayIntegral)>,
        }
        let build_pyramid = |left: i32, top: i32, width: i32, height: i32| -> SearchPyramid {
            let left = left.clamp(0, gray.width as i32 - 1);
            let top = top.clamp(0, gray.height as i32 - 1);
            let width = width.min(gray.width as i32 - left).max(1);
            let height = height.min(gray.height as i32 - top).max(1);
            let search = gray.crop(left, top, width, height);
            let int_1x = GrayIntegral::from_gray(&search);
            let pyr_2x = (search.width > 140 || search.height > 140).then(|| {
                let s2 = search.downsample_2x();
                let i2 = GrayIntegral::from_gray(&s2);
                (s2, i2)
            });
            let pyr_4x = pyr_2x
                .as_ref()
                .filter(|(s2, _)| s2.width > 140 || s2.height > 140)
                .map(|(s2, _)| {
                    let s4 = s2.downsample_2x();
                    let i4 = GrayIntegral::from_gray(&s4);
                    (s4, i4)
                });
            SearchPyramid { left, top, search, int_1x, pyr_2x, pyr_4x }
        };

        let match_pyramid = |pyr: &SearchPyramid, layout: Option<WebLayout>, threshold: f32, step: u32| -> Option<(f32, (i32, i32, i32), WebLayout)> {
            let search = &pyr.search;
            // Collect matching-layout templates sorted closest to `preferred_r` first so the true scale
            // hits immediately and early-exits after checking its ±3px neighbor!
            let mut ordered: Vec<&CenterTemplateEntry> = self
                .outlined_inner_templates
                .iter()
                .chain(self.center_templates.iter())
                .filter(|e| layout.is_none_or(|value| value == e.skin))
                .collect();
            ordered.sort_by(|a, b| {
                let da = (a.base_r as f32 - preferred_r).abs();
                let db = (b.base_r as f32 - preferred_r).abs();
                da.total_cmp(&db)
            });

            let mut best: Option<(f32, (i32, i32, i32), WebLayout)> = None;
            let mut best_rank = threshold;
            let mut strong_base_r: Option<i32> = None;
            for entry in ordered {
                if let Some(sbr) = strong_base_r {
                    if (entry.base_r - sbr).abs() > 3 {
                        continue;
                    }
                }
                let tpl = &entry.tpl;
                if search.width < tpl.width || search.height < tpl.height {
                    continue;
                }
                let max_x = search.width - tpl.width;
                let max_y = search.height - tpl.height;
                let (score, px, py) = if let (Some((ref s4, ref i4)), Some((ref s2, ref i2)), Some(ref c4), Some(ref c2)) =
                    (&pyr.pyr_4x, &pyr.pyr_2x, &entry.coarse_4x, &entry.coarse_2x)
                {
                    // 4x -> 2x -> 1x coarse-to-fine pyramid (40x-100x faster on large pane / full-frame scans!)
                    let max_x2 = s2.width.saturating_sub(c2.width);
                    let max_y2 = s2.height.saturating_sub(c2.height);
                    let peaks4 = match_template_ncc_top_k(s4, i4, c4, 1, 0.45, 6);
                    let mut p_best = (-1.0f32, 0u32, 0u32);
                    for (_, cx4, cy4) in peaks4 {
                        let r2x0 = (cx4 * 2).saturating_sub(3);
                        let r2y0 = (cy4 * 2).saturating_sub(3);
                        let r2x1 = (cx4 * 2 + 3).min(max_x2);
                        let r2y1 = (cy4 * 2 + 3).min(max_y2);
                        let (s2_sc, cx2, cy2) = match_template_ncc_roi(s2, i2, c2, r2x0, r2y0, r2x1, r2y1, 1);
                        if s2_sc < 0.50 {
                            continue;
                        }
                        let rx0 = (cx2 * 2).saturating_sub(4);
                        let ry0 = (cy2 * 2).saturating_sub(4);
                        let rx1 = (cx2 * 2 + 4).min(max_x);
                        let ry1 = (cy2 * 2 + 4).min(max_y);
                        let cand = match_template_ncc_roi(search, &pyr.int_1x, tpl, rx0, ry0, rx1, ry1, 1);
                        if cand.0 > p_best.0 {
                            p_best = cand;
                        }
                    }
                    p_best
                } else if let (Some((ref s2, ref i2)), Some(ref c2)) = (&pyr.pyr_2x, &entry.coarse_2x) {
                    let c_step = if s2.width > 120 || s2.height > 120 { 2 } else { 1 };
                    let peaks = match_template_ncc_top_k(s2, i2, c2, c_step, 0.48, 6);
                    let mut p_best = (-1.0f32, 0u32, 0u32);
                    for (_, cx, cy) in peaks {
                        let rx0 = (cx * 2).saturating_sub(5);
                        let ry0 = (cy * 2).saturating_sub(5);
                        let rx1 = (cx * 2 + 5).min(max_x);
                        let ry1 = (cy * 2 + 5).min(max_y);
                        let cand = match_template_ncc_roi(search, &pyr.int_1x, tpl, rx0, ry0, rx1, ry1, 1);
                        if cand.0 > p_best.0 {
                            p_best = cand;
                        }
                    }
                    p_best
                } else {
                    match_template_ncc_roi(search, &pyr.int_1x, tpl, 0, 0, max_x, max_y, step)
                };
                if score < threshold {
                    continue;
                }
                // Tiny tie-breaker toward the user's configured UI scale template (within ±2.5px radius)
                let scale_bonus = if (entry.base_r as f32 - expected_r).abs() <= 2.5 { 0.008 } else { 0.0 };
                let rank = score + scale_bonus;
                if rank >= best_rank {
                    let x = ((pyr.left as f32 + px as f32 + tpl.width as f32 * 0.5) / shrink).round() as i32;
                    let y = ((pyr.top as f32 + py as f32 + tpl.height as f32 * 0.5) / shrink).round() as i32;
                    let radius = (entry.base_r as f32 / shrink).round() as i32;
                    if entry.skin == WebLayout::Outlined
                        && (x < radius || y < radius || x + radius >= w as i32 || y + radius >= h as i32)
                    {
                        continue;
                    }
                    best_rank = rank;
                    best = Some((score, (x, y, radius), entry.skin));
                    if score >= 0.93 && strong_base_r.is_none() {
                        strong_base_r = Some(entry.base_r);
                    }
                }
            }
            best
        };

        let is_wide = w as f32 / h.max(1) as f32 > 1.5;
        if let Some((x, y, radius)) = hint {
            let half = (radius as f32 * shrink * 1.9).round().max(62.0) as i32;
            let left = ((x as f32 * shrink).round() as i32 - half).max(0);
            let top = ((y as f32 * shrink).round() as i32 - half).max(0);
            let pyr = build_pyramid(left, top, 2 * half, 2 * half);
            // Match hint with threshold 0.76 (Outlined stars surrounded by 6 red purchased branches
            // score ~0.815; keeping Outlined ahead of Classic prevents late-web Classic hijacking!).
            if let Some(lay) = hint_layout {
                if let Some((_, center, skin)) = match_pyramid(&pyr, Some(lay), 0.76, 2) {
                    return Some((center, skin));
                }
                let other = match lay {
                    WebLayout::Outlined => WebLayout::Classic,
                    WebLayout::Classic => WebLayout::Outlined,
                };
                if let Some((_, center, skin)) = match_pyramid(&pyr, Some(other), 0.80, 2) {
                    return Some((center, skin));
                }
            } else {
                if let Some((_, center, skin)) = match_pyramid(&pyr, Some(WebLayout::Outlined), 0.80, 2) {
                    return Some((center, skin));
                }
                if let Some((_, center, skin)) = match_pyramid(&pyr, Some(WebLayout::Classic), 0.82, 2) {
                    return Some((center, skin));
                }
            }
        } else if is_wide {
            // The usual pane is a fast search hint (covers 70%-105% UI scales, ultrawide, AND both Outlined & Classic).
            // Compare Outlined (>=0.80) ahead of Classic (>=0.82) so 6-branch late-level 10.3.0 webs (~0.815)
            // never get hijacked into Classic (`r=36`)!
            let x = (gray.width as f32 * 0.354) as i32;
            let y = (gray.height as f32 * 0.49) as i32;
            let half_x = ((gray.height as f32 * 0.14).max(gray.width as f32 * 0.11)).round() as i32;
            let half_y = (gray.height as f32 * 0.14).round() as i32;
            let fx = (x - half_x).max(0);
            let fy = (y - half_y).max(0);
            let pyr = build_pyramid(fx, fy, 2 * half_x, 2 * half_y);
            let out_hit = match_pyramid(&pyr, Some(WebLayout::Outlined), 0.80, 2);
            if let Some((os, center, skin)) = out_hit {
                if os >= 0.85 {
                    return Some((center, skin));
                }
                if let Some((cs, cc, cskin)) = match_pyramid(&pyr, Some(WebLayout::Classic), 0.85, 2) {
                    if cs > os + 0.04 {
                        return Some((cc, cskin));
                    }
                }
                return Some((center, skin));
            }
            if let Some((_, center, skin)) = match_pyramid(&pyr, Some(WebLayout::Classic), 0.84, 2) {
                return Some((center, skin));
            }
        }
        let left_bound = if is_wide {
            (gray.width as f32 * 0.14).round() as i32
        } else {
            0
        };
        let top = (gray.height as f32 * 0.14).round() as i32;
        let bot = (gray.height as f32 * 0.88).round() as i32;
        let right = if is_wide {
            (gray.width as f32 * 0.66).round() as i32
        } else {
            gray.width as i32
        };
        let sw = (right - left_bound).max(1);
        let sh = (bot - top).max(1);
        let full_pyr = build_pyramid(left_bound, top, sw, sh);
        // Outlined >= 0.78 wins over weaker Classic hits (matching Classic's 0.78 floor).
        let outlined = match_pyramid(&full_pyr, Some(WebLayout::Outlined), 0.78, 2);
        let classic = match_pyramid(&full_pyr, Some(WebLayout::Classic), 0.78, 2);
        match (outlined, classic) {
            (Some((os, oc, oskin)), Some((cs, cc, cskin))) => {
                if cs > 0.94 && cs > os + 0.04 {
                    Some((cc, cskin))
                } else {
                    Some((oc, oskin))
                }
            }
            (Some((_, oc, oskin)), None) => Some((oc, oskin)),
            (None, Some((_, cc, cskin))) => Some((cc, cskin)),
            (None, None) => None,
        }
    }

    fn detect_center(
        &self,
        frame: &Frame,
        gray: &GrayImage,
        hint: Option<(i32, i32, i32)>,
        hint_layout: Option<WebLayout>,
        ui_scale_pct: i32,
    ) -> Option<((i32, i32, i32), WebLayout)> {
        if !frame.is_valid() || frame.width < 80 || frame.height < 80 {
            return None;
        }
        let w = frame.width;
        let h = frame.height;
        // Primary pass: native 1080p (or downscaled 1440p/4K). Works for 1080p+ and cropped 1080p frames.
        let primary_shrink = if h > 1100 {
            (1080.0 / h as f32).clamp(0.4, 1.0)
        } else {
            1.0
        };
        if let Some(found) = self.find_center_with_shrink(gray, w, h, primary_shrink, hint, hint_layout, ui_scale_pct) {
            return Some(found);
        }
        // Fallback pass for 720p/900p/1050p displays (upscale to 1080p reference when primary 1:1 didn't match)
        if (540..1060).contains(&h) && (w as f32 / h as f32) >= 1.50 {
            let up_shrink = (1080.0 / h as f32).clamp(1.02, 1.8);
            return self.find_center_with_shrink(gray, w, h, up_shrink, hint, hint_layout, ui_scale_pct);
        }
        None
    }

    /// Scale-invariant + ReShade-resilient port of AutoBloodWeb's `ring_fractions` + `gold_ring_support`!
    pub fn ring_fractions(frame: &Frame, x: i32, y: i32, r: i32) -> (f32, f32) {
        let (red, gold, _) = Self::ring_fractions_detailed(frame, x, y, r);
        (red, gold)
    }

    fn ring_fractions_detailed(frame: &Frame, x: i32, y: i32, r: i32) -> (f32, f32, u32) {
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

    fn gold_ring_support(frame: &Frame, x: i32, y: i32, r: i32, allow_pale: bool) -> f32 {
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

    /// Scans the full Bloodweb: center, all rings' nodes (Available/Purchased/Locked),
    /// states, icon IDs, and graph edges via Gradient Circle Hough + AutoBloodWeb framing & edge validation.
    pub fn scan(
        &self,
        frame: &Frame,
        catalog: &IconCatalog,
        role: &str,
        character: &str,
        hint: Option<(i32, i32, i32)>,
    ) -> BwScanSummary {
        self.scan_with_ui_scale(frame, catalog, role, character, hint, 100)
    }

    pub fn scan_with_ui_scale(
        &self,
        frame: &Frame,
        catalog: &IconCatalog,
        role: &str,
        character: &str,
        hint: Option<(i32, i32, i32)>,
        ui_scale_pct: i32,
    ) -> BwScanSummary {
        self.scan_with_layout_hint(frame, catalog, role, character, hint, None, ui_scale_pct).0
    }

    pub(crate) fn scan_with_layout_hint(
        &self,
        frame: &Frame,
        catalog: &IconCatalog,
        role: &str,
        character: &str,
        hint: Option<(i32, i32, i32)>,
        hint_layout: Option<WebLayout>,
        ui_scale_pct: i32,
    ) -> (BwScanSummary, Option<WebLayout>) {
        self.scan_with_layout_hint_ex(frame, catalog, role, character, hint, hint_layout, ui_scale_pct, true)
    }

    /// Scans Bloodweb geometry and node ring states, optionally skipping catalog icon matching
    /// (`match_icons = false`) during rapid new-level fade-in settle probes (then matching icons
    /// once on the final settled frame for 3-4x faster level startup with zero accuracy loss!).
    pub(crate) fn scan_with_layout_hint_ex(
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
        let view = frame.clone().into_game_view();
        let dx = view.origin_x - frame.origin_x;
        let dy = view.origin_y - frame.origin_y;
        let normalized;
        let input = if view.height > 1100 {
            let w = ((view.width as f32 * 1080.0 / view.height as f32).round() as u32).max(1);
            normalized = resize_bgra(&view, w, 1080);
            &normalized
        } else {
            &view
        };
        let sx = view.width.max(1) as f32 / input.width.max(1) as f32;
        let sy = view.height.max(1) as f32 / input.height.max(1) as f32;
        let to_view = |x: i32, y: i32, r: i32| (
            (x as f32 * sx).round() as i32 + dx,
            (y as f32 * sy).round() as i32 + dy,
            (r as f32 * sy).round() as i32,
        );
        let (mut scan, layout) = self.scan_view(
            input,
            catalog,
            role,
            character,
            hint.map(|(x, y, r)| (
                ((x - dx) as f32 / sx).round() as i32,
                ((y - dy) as f32 / sy).round() as i32,
                (r as f32 / sy).round() as i32,
            )),
            hint_layout,
            ui_scale_pct,
            match_icons,
        );
        scan.center = scan.center.map(|(x, y, r)| to_view(x, y, r));
        for node in &mut scan.nodes {
            (node.x, node.y, node.radius) = to_view(node.x, node.y, node.radius);
        }
        (scan, layout)
    }

    /// Runs full catalog icon matching in-place on a geometry-only settled `BwScanSummary`.
    /// Uses `std::thread::scope` across up to 4 threads on large L49–50 webs (`>= 8` non-purchased nodes)
    /// for a ~3–4x speedup with identical deterministic results!
    pub(crate) fn match_icons_on_scan(
        frame: &Frame,
        scan: &mut BwScanSummary,
        layout: Option<WebLayout>,
        catalog: &IconCatalog,
        role: &str,
        character: &str,
    ) {
        let Some((_, _, base_r)) = scan.center else { return };
        if scan.nodes.len() <= 1 || scan.nodes[0].state == BwNodeState::Prestige {
            return;
        }
        let eff_layout = layout.unwrap_or(WebLayout::Outlined);
        let feats = catalog.prepare_features(role, character);
        let br = base_r.max(16);
        let active_cnt = scan.nodes.iter().skip(1).filter(|n| n.state != BwNodeState::Purchased).count();
        if active_cnt >= 8 {
            let threads = std::thread::available_parallelism().map(|n| n.get()).unwrap_or(2).clamp(2, 4);
            let slice = &mut scan.nodes[1..];
            let chunk = slice.len().div_ceil(threads).max(1);
            std::thread::scope(|scope| {
                for part in slice.chunks_mut(chunk) {
                    let feats_ref = &feats;
                    scope.spawn(move || {
                        for node in part.iter_mut() {
                            if node.state != BwNodeState::Purchased {
                                match_single_node_icon(frame, node, br, eff_layout, feats_ref);
                            }
                        }
                    });
                }
            });
        } else {
            for node in scan.nodes.iter_mut().skip(1) {
                if node.state == BwNodeState::Purchased {
                    continue;
                }
                match_single_node_icon(frame, node, br, eff_layout, &feats);
            }
        }
    }

    /// Confirms a Level-50 Prestige medallion on a 1080p-normalized game view so 1440p/4K frames
    /// never pay 4x pixel cost or miss the freshness deadline.
    pub fn confirm_prestige_normalized(&self, frame: &Frame, expected: (i32, i32, i32)) -> bool {
        if !frame.is_valid() {
            return false;
        }
        let view = frame.clone().into_game_view();
        let dx = view.origin_x - frame.origin_x;
        let dy = view.origin_y - frame.origin_y;
        let normalized;
        let input = if view.height > 1100 {
            let w = ((view.width as f32 * 1080.0 / view.height as f32).round() as u32).max(1);
            normalized = resize_bgra(&view, w, 1080);
            &normalized
        } else {
            &view
        };
        let sx = view.width.max(1) as f32 / input.width.max(1) as f32;
        let sy = view.height.max(1) as f32 / input.height.max(1) as f32;
        let norm_hint = (
            ((expected.0 - dx) as f32 / sx).round() as i32,
            ((expected.1 - dy) as f32 / sy).round() as i32,
            ((expected.2 as f32) / sy).round().max(12.0) as i32,
        );
        self.find_prestige_center_with_hint(input, Some(norm_hint)).is_some_and(|(x, y, r)| {
            let fx = (x as f32 * sx).round() as i32 + dx;
            let fy = (y as f32 * sy).round() as i32 + dy;
            let fr = (r as f32 * sy).round() as i32;
            (fx - expected.0).abs().max((fy - expected.1).abs()) <= (fr / 3).max(8)
        })
    }

    /// Fast (< 1 ms) local center presence check around a known center hint without full-frame resize/GrayImage.
    fn center_present_at_hint(
        &self,
        frame: &Frame,
        hint: (i32, i32, i32),
        hint_layout: Option<WebLayout>,
        ui_scale_pct: i32,
    ) -> bool {
        if !frame.is_valid() {
            return false;
        }
        let view = frame.clone().into_game_view();
        let dx = view.origin_x - frame.origin_x;
        let dy = view.origin_y - frame.origin_y;
        let (hx, hy, hr) = (hint.0 - dx, hint.1 - dy, hint.2);
        let half = (hr as f32 * 1.85).round().max(64.0) as i32;
        let x0 = (hx - half).clamp(0, view.width as i32 - 1);
        let y0 = (hy - half).clamp(0, view.height as i32 - 1);
        let cw = ((hx + half).min(view.width as i32) - x0).max(1);
        let ch = ((hy + half).min(view.height as i32) - y0).max(1);
        if cw < 32 || ch < 32 {
            return false;
        }
        let patch = view.crop(x0, y0, cw, ch);
        let scale_to_1080 = if view.height > 1100 {
            (1080.0 / view.height as f32).clamp(0.4, 1.0)
        } else if (540..1060).contains(&view.height) && (view.width as f32 / view.height as f32) >= 1.50 {
            (1080.0 / view.height as f32).clamp(1.02, 1.8)
        } else {
            1.0
        };
        let norm_patch;
        let src = if (scale_to_1080 - 1.0).abs() > 0.015 {
            let nw = ((patch.width as f32 * scale_to_1080).round() as u32).max(16);
            let nh = ((patch.height as f32 * scale_to_1080).round() as u32).max(16);
            norm_patch = resize_bgra(&patch, nw, nh);
            &norm_patch
        } else {
            &patch
        };
        let gray = GrayImage::from_bgra(src);
        let integral = GrayIntegral::from_gray(&gray);
        let expected_r = 40.0 * (ui_scale_pct.clamp(70, 110) as f32 / 100.0);
        let hint_r_norm = (hr as f32 * scale_to_1080).clamp(24.0, 48.0);
        let mut best_score = 0.0f32;
        for templates in [&self.outlined_inner_templates, &self.center_templates] {
            for entry in templates {
                if hint_layout.is_some_and(|l| l != entry.skin) {
                    continue;
                }
                if hint_layout.is_some()
                    && (entry.base_r as f32 - hint_r_norm).abs() > 6.0
                    && (entry.base_r as f32 - expected_r).abs() > 14.0
                {
                    continue;
                }
                if gray.width < entry.tpl.width || gray.height < entry.tpl.height {
                    continue;
                }
                let (score, _, _) = match_template_ncc_roi(
                    &gray,
                    &integral,
                    &entry.tpl,
                    0,
                    0,
                    gray.width - entry.tpl.width,
                    gray.height - entry.tpl.height,
                    2,
                );
                if score > best_score {
                    best_score = score;
                    if best_score >= 0.85 {
                        return true;
                    }
                }
            }
        }
        best_score >= 0.82
    }

    /// Ultra-fast (< 0.4ms) tight-ROI center presence check safe to run inside an active
    /// `MOUSEEVENTF_LEFTDOWN` hold loop without capturing or resizing the full desktop!
    fn center_present_in_roi(
        &self,
        roi: &Frame,
        hr: i32,
        full_w: u32,
        full_h: u32,
        hint_layout: Option<WebLayout>,
        ui_scale_pct: i32,
    ) -> bool {
        if !roi.is_valid() || roi.width < 32 || roi.height < 32 {
            return false;
        }
        let scale_to_1080 = if full_h > 1100 {
            (1080.0 / full_h as f32).clamp(0.4, 1.0)
        } else if (540..1060).contains(&full_h) && (full_w as f32 / full_h.max(1) as f32) >= 1.50 {
            (1080.0 / full_h as f32).clamp(1.02, 1.8)
        } else {
            1.0
        };
        let norm_patch;
        let src = if (scale_to_1080 - 1.0).abs() > 0.015 {
            let nw = ((roi.width as f32 * scale_to_1080).round() as u32).max(16);
            let nh = ((roi.height as f32 * scale_to_1080).round() as u32).max(16);
            norm_patch = resize_bgra(roi, nw, nh);
            &norm_patch
        } else {
            roi
        };
        let gray = GrayImage::from_bgra(src);
        let integral = GrayIntegral::from_gray(&gray);
        let expected_r = 40.0 * (ui_scale_pct.clamp(70, 110) as f32 / 100.0);
        let hint_r_norm = (hr as f32 * scale_to_1080).clamp(24.0, 48.0);
        let mut best_score = 0.0f32;
        for templates in [&self.outlined_inner_templates, &self.center_templates] {
            for entry in templates {
                if hint_layout.is_some_and(|l| l != entry.skin) {
                    continue;
                }
                if hint_layout.is_some()
                    && (entry.base_r as f32 - hint_r_norm).abs() > 6.0
                    && (entry.base_r as f32 - expected_r).abs() > 14.0
                {
                    continue;
                }
                if gray.width < entry.tpl.width || gray.height < entry.tpl.height {
                    continue;
                }
                let (score, _, _) = match_template_ncc_roi(
                    &gray,
                    &integral,
                    &entry.tpl,
                    0,
                    0,
                    gray.width - entry.tpl.width,
                    gray.height - entry.tpl.height,
                    2,
                );
                if score > best_score {
                    best_score = score;
                    if best_score >= 0.85 {
                        return true;
                    }
                }
            }
        }
        best_score >= 0.82
    }

    /// Ultra-fast (< 0.6ms) tight-ROI Prestige medallion presence check safe to run inside
    /// `hold_click_reactive` without blocking on full-screen capture or 4K resize!
    /// Handles DBD's hover-zoom (1.0x -> ~1.65x) AND the crimson blood-swirl hold progress fill
    /// so holding LMB on Prestige NEVER triggers premature early release!
    fn prestige_present_in_roi(&self, roi: &Frame, local_cx: i32, local_cy: i32, expected_r: i32) -> bool {
        let Some(wreath) = self.prestige_wreath.as_ref() else {
            return false;
        };
        if !roi.is_valid() || roi.width < 32 || roi.height < 32 {
            return false;
        }
        let base_sc = (expected_r as f32 / 42.0).clamp(0.45, 2.5);
        let off = (3.0 * base_sc).round().max(1.0) as i32;
        for &sc_mult in &[0.90f32, 1.0, 1.15, 1.35, 1.55, 1.75] {
            let sc = base_sc * sc_mult;
            for dy in [-off, 0, off] {
                for dx in [-off, 0, off] {
                    if wreath.score_at(roi, local_cx + dx, local_cy + dy, sc) >= 0.40 {
                        return true;
                    }
                }
            }
        }
        // Fallback during active LMB blood-swirl fill animation: the hovered Prestige star
        // maintains a strong crimson core disk (`>= 18%` red pixels) until the hold actually completes!
        let rr = (expected_r as f32 * 0.95).round().max(18.0) as i32;
        let x0 = (local_cx - rr).max(0) as u32;
        let y0 = (local_cy - rr).max(0) as u32;
        let x1 = (local_cx + rr).min(roi.width as i32 - 1) as u32;
        let y1 = (local_cy + rr).min(roi.height as i32 - 1) as u32;
        let (mut red_cnt, mut tot_cnt) = (0u32, 0u32);
        let mut yy = y0;
        while yy <= y1 {
            let mut xx = x0;
            while xx <= x1 {
                let (b, g, r) = roi.pixel_bgr(xx, yy);
                let (hh, ss, vv) = bgr_to_hsv_cv(b, g, r);
                if (hh < 12 || hh > 168) && ss > 125 && vv > 50 {
                    red_cnt += 1;
                }
                tot_cnt += 1;
                xx += 2;
            }
            yy += 2;
        }
        tot_cnt >= 32 && red_cnt * 100 >= tot_cnt * 18
    }

    /// Ultra-fast (< 1 ms) within-level state update on a locked-in Bloodweb layout:
    /// verifies the center is still present, refreshes every node's Available/Purchased/Locked ring state,
    /// prunes Entity-swallowed nodes (thick pitch-black smoky rim), and preserves stable icon IDs & graph edges!
    /// Returns `None` if the web transitioned or no confirmed available nodes remain (triggering a full rescan).
    fn refresh_cached_web_states(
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
    fn refresh_cached_web_states_with_rematch(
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
        for (idx, node) in updated.iter_mut().enumerate().skip(1) {
            let prev_state = node.state;
            let (mut red, mut gold) = Self::ring_fractions(frame, node.x, node.y, node.radius);
            let mut next_state = node_ring_state(red, gold);
            // Purchased nodes shrink from full radius to ~76%; only previously Available nodes can
            // become newly shrunk Purchased nodes, halving `ring_fractions` calls on 20+ Locked nodes!
            if prev_state == BwNodeState::Available
                && next_state != BwNodeState::Purchased
                && (node.radius as f32) >= (center.2 as f32 * 0.68)
            {
                let shrunk_r = ((node.radius as f32 * 0.76).round() as i32).max(10);
                if shrunk_r < node.radius - 1 {
                    let (sr, sg) = Self::ring_fractions(frame, node.x, node.y, shrunk_r);
                    if node_ring_state(sr, sg) == BwNodeState::Purchased {
                        red = sr;
                        gold = sg;
                        next_state = BwNodeState::Purchased;
                        node.radius = shrunk_r;
                    }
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
                    // Trust the full-brightness match whenever it identifies an icon (dimmed Locked
                    // crops can mis-match a wrong glyph with an inflated score); only keep `prev_id`
                    // if the bright rematch returned `None` due to a transient frame artifact.
                    if prev_id.is_some() && updated[idx].icon_id.is_none() {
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

    fn scan_view(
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
        let r_max = ((base_r as f32 * 1.10).round() as i32).max(r_min + 4);
        let min_dist = (base_r as f32 * 1.55).round() as i32;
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

        let gw = gray.width as i32;
        let mut y = roi_y0;
        while y < roi_y1 {
            let row_m1 = ((y - 1) * gw) as usize;
            let row_0 = (y * gw) as usize;
            let row_p1 = ((y + 1) * gw) as usize;
            let mut x = roi_x0;
            while x < roi_x1 {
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
                let mag2 = (gx * gx + gy * gy) as f32;
                if mag2 >= 68.0 * 68.0 {
                    let inv = 1.0 / mag2.sqrt();
                    let nx = gx as f32 * inv;
                    let ny = gy as f32 * inv;

                    let (b, g, rr) = frame.pixel_bgr(x as u32, y as u32);
                    // Only boost saturated red/gold ring pixels in Hough so bright white snow/fog
                    // gradients stay weight=1 and never crowd out dark Locked Ring-2/3 nodes!
                    let is_ring_color = is_red_ring_bgr(b, g, rr) || is_vivid_gold_ring_bgr(b, g, rr);
                    let wt = if is_ring_color { 3u32 } else { 1u32 };

                    for &rad in &radii_hough {
                        for dir in [-1.0f32, 1.0f32] {
                            let vx = (x as f32 + nx * rad * dir).round() as i32 - roi_x0;
                            let vy = (y as f32 + ny * rad * dir).round() as i32 - roi_y0;
                            if vx >= 0 && vy >= 0 {
                                let ax = (vx / 2) as usize;
                                let ay = (vy / 2) as usize;
                                if ax < acc_w && ay < acc_h {
                                    acc[ay * acc_w + ax] += wt;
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
            // Coarse radius selection at (px, py) while caching (red, gold, fr) to avoid redundant recomputation.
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
                let (tr_red, tr_gold) = Self::ring_fractions(frame, px, py, tr);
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
            // Early-reject clearly flat/empty non-seed Hough background peaks before 10x fine refinement;
            // canonical polar seeds ALWAYS run ±3px fine refinement so slightly offset Ring-3 slots are never missed!
            if !is_seed
                && (best_sc < 0.22
                    || (best_red.max(best_gold) < 0.18 && best_fr.valley < 0.14 && best_fr.dark_ring < 0.12))
            {
                continue;
            }

            // Fine center refinement (±3px, 3x3 grid) at best_r (fast 32-angle framing during search)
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
                    let (tr_red, tr_gold) = Self::ring_fractions(frame, tx, ty, best_r);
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

            // Final radius tweak ±2px (fast 32-angle search), then EXACT 64-angle framing on the winning (rx, ry, rr)!
            let mut rr = best_r;
            for dr in [-2, 2] {
                let nr = (best_r + dr).clamp(r_min, r_max);
                let (tr_red, tr_gold) = Self::ring_fractions(frame, rx, ry, nr);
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
            // Exact 64-angle validation on surviving candidates (rejects clearly flat non-ring peaks cheaply)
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
            if connected[i] || (layout == WebLayout::Classic && strong_ring && c.strong_frame) {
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

fn trig_table_64() -> &'static [(f32, f32); 64] {
    static TABLE: OnceLock<[(f32, f32); 64]> = OnceLock::new();
    TABLE.get_or_init(|| {
        std::array::from_fn(|i| {
            let a = (i as f32 / 64.0) * std::f32::consts::TAU;
            (a.cos(), a.sin())
        })
    })
}

fn trig_table_48() -> &'static [(f32, f32); 48] {
    static TABLE: OnceLock<[(f32, f32); 48]> = OnceLock::new();
    TABLE.get_or_init(|| {
        std::array::from_fn(|i| {
            let a = (i as f32 / 48.0) * std::f32::consts::TAU;
            (a.cos(), a.sin())
        })
    })
}

fn is_strict_ok_token(raw: &str) -> bool {
    let folded = crate::map_overlay::fold(raw);
    let toks: Vec<&str> = folded.split_whitespace().collect();
    match toks.as_slice() {
        ["ok"] | ["ок"] | ["oк"] | ["оk"] | ["0k"] | ["0к"] => true,
        // DBD draws a vertical red accent bar right next to the OK label that OCR often reads as `I` / `l` / `1`
        // (either separated by a space or merged into a single token like `oki`/`okl`/`ok1`/`ок1`).
        ["oki" | "okl" | "ok1" | "окі" | "ок1" | "окl" | "iok" | "lok" | "1ok"] => true,
        ["ok" | "ок" | "oк" | "оk" | "0k" | "0к", "i" | "l" | "1"]
        | ["i" | "l" | "1", "ok" | "ок" | "oк" | "оk" | "0k" | "0к"] => true,
        _ => false,
    }
}

fn is_reward_ok_token(raw: &str) -> bool {
    if is_strict_ok_token(raw) {
        return true;
    }
    let folded = crate::map_overlay::fold(raw);
    matches!(
        folded.as_str(),
        "продолжить" | "continue" | "принять" | "закрыть" | "далее" | "подтвердить" | "accept" | "close" | "next"
    )
}

fn is_reward_modal_title(raw: &str) -> bool {
    let f = crate::map_overlay::fold(raw);
    const STEMS: &[&str] = &[
        "unlocked",
        "unlock",
        "prestige",
        "reward",
        "perk",
        "charm",
        "blood soaked",
        "bloody",
        "outfit",
        "shared",
        "teachable",
        "level",
        "разблокиров",
        "получен",
        "открыт",
        "навык",
        "амулет",
        "общие",
        "окровавлен",
        "одежд",
        "костюм",
        "наград",
        "престиж",
        "уровень",
        "обучаем",
        "предмет",
        "подношен",
        "freigeschaltet",
        "debloque",
        "desbloqueado",
        "sbloccato",
        "odblokowano",
    ];
    STEMS.iter().any(|stem| f.contains(stem))
}

/// Matches a single Bloodweb node against the catalog using two crop radii (tight 0.74 inner crop
/// immune to campfire/edge bleed + wider 0.84 crop for near-tied siblings like Commodious vs Mechanic's Toolbox).
fn match_single_node_icon(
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
    let badge = if layout == WebLayout::Outlined {
        outlined_node_badge(frame, node.x, node.y, base_r)
    } else {
        NodeBadge::None
    };

    let pad_r = (base_r / 12).max(3);
    for (pass_i, &(crop_r, inner_frac)) in [
        (norm_content_r, 0.74f32),
        (node.radius.min(norm_content_r + pad_r), 0.84f32),
    ]
    .iter()
    .enumerate()
    {
        if let Some((gvec, gnorm, rar, ev)) = extract_node_glyph(frame, node.x, node.y, crop_r, inner_frac) {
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
                    let min_needed = (best_sc - 0.04).max(0.66);
                    let mut sc = best_dice_score(&gvec, &gbn, gnorm, &f.vec, &f.dilated_block_norms, f.norm_sq, min_needed);
                    if sc == 0.0 {
                        continue;
                    }
                    if layout == WebLayout::Outlined && badge == NodeBadge::AddOn && f.category == "offerings" {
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
        node.ring >= 2
            && matches!(node.rarity.as_str(), "purple" | "blue" | "green")
            && node.icon_id.is_none()
    };
}

/// Phase-scoped stall watchdog for the Auto Bloodweb bot loop.
/// Isolates transient Level 50 -> Prestige -> Reward Modal -> Level 1 fade-in stalls so an animation
/// wait during Prestige can NEVER carry over and trip `no_avail` / `settle` / `capture` kill limits!
#[derive(Debug, Default)]
struct BwLoopWatchdog {
    capture_stalls: u32,
    no_avail_stalls: u32,
    settle_stalls: u32,
    prestige_confirm_stalls: u32,
    missing_center_stalls: u32,
    missing_center_since: Option<Instant>,
    prestige_wait_since: Option<Instant>,
}

impl BwLoopWatchdog {
    fn reset_all(&mut self) {
        self.capture_stalls = 0;
        self.no_avail_stalls = 0;
        self.settle_stalls = 0;
        self.prestige_confirm_stalls = 0;
        self.missing_center_stalls = 0;
        self.missing_center_since = None;
        self.prestige_wait_since = None;
    }

    fn on_prestige_clicked(&mut self, now: Instant) {
        self.reset_all();
        self.prestige_wait_since = Some(now);
    }

    fn on_reward_ok_clicked(&mut self, now: Instant) {
        self.reset_all();
        self.prestige_wait_since = Some(now);
    }

    fn on_valid_frame(&mut self) {
        self.capture_stalls = 0;
    }

    fn note_missing_center(&mut self, now: Instant) {
        self.missing_center_stalls += 1;
        self.missing_center_since.get_or_insert(now);
    }

    fn on_center_seen(&mut self, is_prestige: bool, avail_cnt: usize) {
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

    fn on_level_ready(&mut self) {
        self.reset_all();
    }

    fn missing_center_exceeded(&self, now: Instant) -> bool {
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
fn is_gold_ring_hsv(hh: u8, ss: u8, vv: u8) -> bool {
    (15..=40).contains(&hh) && ss >= 35 && vv > 125
}

/// Fast-path integer prefilter for saturated warm-gold ring BGR pixels.
#[inline]
fn is_vivid_gold_ring_bgr(b: u8, g: u8, r: u8) -> bool {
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
fn is_pale_gold_ring_bgr(b: u8, g: u8, r: u8) -> bool {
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
fn is_gold_ring_bgr(b: u8, g: u8, r: u8) -> bool {
    is_vivid_gold_ring_bgr(b, g, r) || is_pale_gold_ring_bgr(b, g, r)
}

/// Purchased Crimson Ring predicate (strict against pink/iridescent rarity & campfire glow).
#[inline]
fn is_red_ring_hsv(hh: u8, ss: u8, vv: u8) -> bool {
    (hh < 10 || hh > 172) && ss > 150 && vv > 75
}

/// Fast-path integer prefilter for crimson ring BGR pixels (skips ~92% of pixels before float HSV!).
#[inline]
fn is_red_ring_bgr(b: u8, g: u8, r: u8) -> bool {
    if r <= 75 || r <= g || r <= b {
        return false;
    }
    let (hh, ss, vv) = bgr_to_hsv_cv(b, g, r);
    is_red_ring_hsv(hh, ss, vv)
}

#[inline]
fn rarities_compatible(detected: &str, catalog: &str) -> bool {
    detected == catalog || (detected == "yellow" && matches!(catalog, "green" | "brown" | "event"))
}

#[inline]
fn near_cursor(pos: Option<(i32, i32)>, target: (i32, i32), tol: i32) -> bool {
    pos.is_some_and(|(x, y)| (x - target.0).abs() <= tol && (y - target.1).abs() <= tol)
}

#[derive(Clone, Copy)]
struct FramingMetrics {
    valley: f32,
    regular: f32,
    dark_ring: f32,
    opposite_dark: f32,
}

/// Fast 32-angle / coarser-radius variant of `framing_metrics` (~4x faster) used ONLY during
/// candidate center & radius refinement; surviving candidates are verified with exact 64-angle `framing_metrics`.
fn framing_metrics_fast(gray: &GrayImage, x: i32, y: i32, r: i32) -> FramingMetrics {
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

    let mut sc = 0.76f32;
    while sc <= 1.28 {
        let rad = r as f32 * sc;
        let r0 = rad - delta;
        let r2 = rad + delta;
        let mut valley_cnt = 0u32;
        let mut edge_cnt = 0u32;
        let mut dark_cnt = 0u32;
        if interior {
            for &(ca, sa) in trig.iter().step_by(2) {
                let x0 = (xf + r0 * ca).round() as usize;
                let y0 = (yf + r0 * sa).round() as usize;
                let x1 = (xf + rad * ca).round() as usize;
                let y1 = (yf + rad * sa).round() as usize;
                let x2 = (xf + r2 * ca).round() as usize;
                let y2 = (yf + r2 * sa).round() as usize;
                let v0 = i32::from(data[y0 * stride + x0]);
                let v1 = i32::from(data[y1 * stride + x1]);
                let v2 = i32::from(data[y2 * stride + x2]);
                if v0 - v1 > 9 && v2 - v1 > 9 { valley_cnt += 1; }
                if (v2 - v0).abs() > 15 { edge_cnt += 1; }
                if v1 < 35 { dark_cnt += 1; }
            }
        } else {
            for &(ca, sa) in trig.iter().step_by(2) {
                let x0 = ((xf + r0 * ca).round() as i32).clamp(0, max_x) as usize;
                let y0 = ((yf + r0 * sa).round() as i32).clamp(0, max_y) as usize;
                let x1 = ((xf + rad * ca).round() as i32).clamp(0, max_x) as usize;
                let y1 = ((yf + rad * sa).round() as i32).clamp(0, max_y) as usize;
                let x2 = ((xf + r2 * ca).round() as i32).clamp(0, max_x) as usize;
                let y2 = ((yf + r2 * sa).round() as i32).clamp(0, max_y) as usize;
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
        sc += 0.05;
    }

    FramingMetrics {
        valley: max_valley as f32 / 32.0,
        regular: max_regular as f32 / 32.0,
        dark_ring: max_dark as f32 / 32.0,
        opposite_dark: 0.0,
    }
}

/// Scale-invariant port of AutoBloodWeb's `node_validation.framing(gray, x, y, r)`
fn framing_metrics(gray: &GrayImage, x: i32, y: i32, r: i32) -> FramingMetrics {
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
fn dark_rim_fraction(gray: &GrayImage, x: i32, y: i32, r: i32) -> f32 {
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

fn inner_contrast(gray: &GrayImage, x: i32, y: i32, r: i32) -> f32 {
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

fn frame_mean_luma(frame: &Frame) -> f32 {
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
fn detect_bloodweb_edges(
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
            if dist < radius * 2.1 || dist > radius * 6.4 {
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
                for offset in [0.0, -0.08, 0.08, -0.16, 0.16, -0.24, 0.24] {
                    let mut hits = 0;
                    for i in 0..18 {
                        let t = start + (end - start) * ((i as f32 + 0.5) / 18.0);
                        let x = a.x as f32 + dx * t;
                        let y = a.y as f32 + dy * t;
                        let sample = |side: f32| {
                            let delta = (offset + side) * radius;
                            sample_gray(x + nx * delta, y + ny * delta)
                        };
                        let fill = (sample(0.0) + sample(-0.045) + sample(0.045)) / 3.0;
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

fn choose_fallback_node<F>(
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

fn bloodweb_cursor_rest(window: WindowRect) -> (i32, i32) {
    // The right edge halfway down the client is away from the navigation rail,
    // Bloodweb, chat and Play button. Stay inside the window on mixed-DPI displays.
    let inset = (window.width / 240).clamp(3, 12);
    (window.x + (window.width - inset).max(0), window.y + window.height / 2)
}

fn is_preferred_target(node: &BwNode, cfg: &Config) -> bool {
    cfg.bw_priority_mode != 2
        && (node.icon_id.as_ref().is_some_and(|id| cfg.current_priorities().contains(id))
            || (cfg.bw_prefer_events && (node.is_event || node.rarity == "event"))
            || (cfg.bw_prefer_any_perk && node.is_perk))
}

fn same_bloodweb_nodes(first: &BwScanSummary, second: &BwScanSummary) -> bool {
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
fn geometry_settled_match(first: &BwScanSummary, second: &BwScanSummary) -> bool {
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
fn mean_nodes_inner_luma(frame: &Frame, nodes: &[BwNode]) -> f32 {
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
fn new_level_settled_match(first: &BwScanSummary, second: &BwScanSummary, cfg: &Config) -> bool {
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
/// requires identical node count, positions, states, and zero preferred targets on BOTH scans,
/// without failing when an irrelevant non-priority filler flickers near the 0.72 icon match cutoff.
fn center_autobuy_safe_match(first: &BwScanSummary, second: &BwScanSummary, cfg: &Config) -> bool {
    let tolerance = first.center.map_or(4, |(_, _, r)| (r / 5).max(4));
    if first.nodes.len() != second.nodes.len() {
        return false;
    }
    let any_pref = |s: &BwScanSummary| {
        s.nodes.iter().any(|n| {
            matches!(n.state, BwNodeState::Available | BwNodeState::Locked) && is_preferred_target(n, cfg)
        })
    };
    if any_pref(first) || any_pref(second) {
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

#[derive(Debug, Clone)]
pub struct BloodwebStatus {
    pub running: bool,
    pub paused: bool,
    pub status_text: String,
    pub nodes_bought: u32,
    pub webs_completed: u32,
    pub last_detected_nodes: usize,
    pub last_available_nodes: usize,
    pub last_preview: Option<BloodwebPreview>,
}

impl Default for BloodwebStatus {
    fn default() -> Self {
        Self {
            running: false,
            paused: false,
            status_text: "Готов — откройте паутину крови в DBD".into(),
            nodes_bought: 0,
            webs_completed: 0,
            last_detected_nodes: 0,
            last_available_nodes: 0,
            last_preview: None,
        }
    }
}

pub struct BloodwebController {
    closing: bool,
    stop_flag: Arc<AtomicBool>,
    pub status: Arc<Mutex<BloodwebStatus>>,
    worker: Option<std::thread::JoinHandle<()>>,
}

impl BloodwebController {
    pub fn new() -> Self {
        Self {
            closing: false,
            stop_flag: Arc::new(AtomicBool::new(false)),
            status: Arc::new(Mutex::new(BloodwebStatus::default())),
            worker: None,
        }
    }

    pub fn is_running(&self) -> bool {
        self.status.lock().map(|s| s.running).unwrap_or(false)
    }

    pub fn stop(&mut self, reason: &str) {
        self.stop_flag.store(true, Ordering::SeqCst);
        if let Ok(mut s) = self.status.lock() {
            s.running = false;
            s.paused = false;
            s.status_text = reason.to_string();
        }
    }

    pub fn shutdown(&mut self) {
        self.closing = true;
        self.stop("Завершение работы");
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
    }

    pub fn start(
        &mut self,
        cfg_provider: Arc<dyn Fn() -> Config + Send + Sync>,
        catalog: Arc<IconCatalog>,
        detector: Arc<BloodwebDetector>,
    ) {
        if self.closing || self.is_running() {
            return;
        }
        // Each run owns its cancellation flag and status while the previous run winds down.
        let previous = self.worker.take();
        self.stop_flag = Arc::new(AtomicBool::new(false));
        self.status = Arc::new(Mutex::new(BloodwebStatus::default()));
        let stop = self.stop_flag.clone();
        let status = self.status.clone();

        if let Ok(mut s) = status.lock() {
            s.running = true;
            s.paused = false;
            s.nodes_bought = 0;
            s.webs_completed = 0;
            s.status_text = "Запуск Авто Бладвеба...".into();
        }

        self.worker = Some(std::thread::spawn(move || {
            // Scoped 1ms Windows multimedia timer precision so sleep chunks aren't inflated by 15.6ms!
            #[link(name = "winmm")]
            extern "system" {
                fn timeBeginPeriod(u_period: u32) -> u32;
                fn timeEndPeriod(u_period: u32) -> u32;
            }
            struct HighResTimerGuard(bool);
            impl Drop for HighResTimerGuard {
                fn drop(&mut self) {
                    if self.0 {
                        unsafe {
                            let _ = timeEndPeriod(1);
                        }
                    }
                }
            }
            let _hi_res_timer = HighResTimerGuard(unsafe { timeBeginPeriod(1) == 0 });

            if let Some(previous) = previous {
                let _ = previous.join();
            }
            if stop.load(Ordering::Acquire) {
                return;
            }
            // Deadline-based sleep under 1ms timer resolution for exact low-latency polling.
            let sleep_stop = |ms: u64, stop: &Arc<AtomicBool>| -> bool {
                let deadline = Instant::now() + Duration::from_millis(ms);
                loop {
                    if stop.load(Ordering::Relaxed) {
                        return true;
                    }
                    let Some(rem) = deadline.checked_duration_since(Instant::now()) else {
                        break;
                    };
                    if rem.is_zero() {
                        break;
                    }
                    std::thread::sleep(rem.min(Duration::from_millis(8)));
                }
                stop.load(Ordering::Relaxed)
            };

            let already_focused = is_dbd_foreground();
            if !already_focused {
                let _ = focus_dbd_window();
            }
            let init_cfg = cfg_provider();
            let mut capturer = ScreenCapturer::new();
            let mut mouse = PhysicalMouse::new();
            let startup_ms = if already_focused { 80u64 } else { 220u64 };
            let startup_deadline = Instant::now() + Duration::from_millis(startup_ms);
            if let Ok(mut s) = status.lock() {
                s.status_text = "Готовлю скан паутины (F9 = СТОП)...".into();
            }
            // Warm icon catalog features during the tiny focus-settle window so scan #1 has zero cold-load stall!
            let _ = catalog.prepare_features(&init_cfg.bw_role, &init_cfg.bw_character);
            if let Some(rem) = startup_deadline.checked_duration_since(Instant::now()) {
                if !rem.is_zero() && sleep_stop(rem.as_millis() as u64, &stop) {
                    if let Ok(mut s) = status.lock() {
                        s.running = false;
                        s.status_text = "Остановлено".into();
                    }
                    return;
                }
            }
            if stop.load(Ordering::Relaxed) {
                if let Ok(mut s) = status.lock() {
                    s.running = false;
                    s.status_text = "Остановлено".into();
                }
                return;
            }

            let mut win_ocr: Option<WinOcr> = None;
            let mut center_hint: Option<(i32, i32, i32)> = None;
            let mut center_layout: Option<WebLayout> = None;
            let mut cached_level: Option<BwScanSummary> = None;
            let mut blacklisted: HashSet<(i32, i32)> = HashSet::new();
            let mut watchdog = BwLoopWatchdog::default();
            let mut confirm_stall = 0u32;
            let mut preferred_retry_node: Option<(i32, i32)> = None;
            let mut prestige_retries = 0u32;
            let mut consecutive_failed_passes = 0u32;
            let mut consecutive_input_errors = 0u32;
            let mut center_confirm_misses = 0u32;
            let mut center_autobuy_unavailable = false;
            let mut center_autobuy_permanently_unavailable = false;
            let mut center_unavail_levels = 0u32;
            let mut prev_had_nodes = false;
            let mut web_had_purchases = false;
            let mut pending_final_purchase = false;
            let mut pending_prestige_complete = false;
            let mut prestige_clicked_at: Option<Instant> = None;
            let mut last_reward_ocr_at = Instant::now() - Duration::from_secs(5);
            let mut miss_center_frames = 0u32;
            let mut last_char_key = String::new();

            #[derive(Clone, Copy, PartialEq, Eq)]
            enum ParkOutcome {
                Ok,
                FocusLost,
                Stopped,
            }

            'run: while !stop.load(Ordering::Relaxed) {
                let cfg = cfg_provider();
                let cur_char_key = cfg.char_key();
                if last_char_key != cur_char_key {
                    last_char_key = cur_char_key;
                    blacklisted.clear();
                    center_autobuy_unavailable = false;
                    center_autobuy_permanently_unavailable = false;
                    center_unavail_levels = 0;
                    web_had_purchases = false;
                    pending_final_purchase = false;
                    pending_prestige_complete = false;
                    prestige_clicked_at = None;
                    prev_had_nodes = false;
                    center_hint = None;
                    center_layout = None;
                    cached_level = None;
                    confirm_stall = 0;
                    preferred_retry_node = None;
                    prestige_retries = 0;
                    consecutive_failed_passes = 0;
                    center_confirm_misses = 0;
                    watchdog.reset_all();
                }

                if !is_dbd_foreground() {
                    let _ = mouse.release();
                    if let Ok(mut s) = status.lock() {
                        s.status_text = "Пауза: окно Dead by Daylight не в фокусе".into();
                    }
                    if sleep_stop(250, &stop) {
                        break;
                    }
                    continue;
                }

                let wr = match find_dbd_window() {
                    Some(w) => w,
                    None => {
                        if let Ok(mut s) = status.lock() {
                            s.status_text = "Окно Dead by Daylight не найдено".into();
                        }
                        if sleep_stop(400, &stop) {
                            break;
                        }
                        continue;
                    }
                };
                capturer.set_game_client(Some(wr));
                let dpi = wr.dpi();
                let same_game_window = || is_dbd_foreground()
                    && find_dbd_window().is_some_and(|current| current == wr && current.dpi() == dpi);
                let rest = bloodweb_cursor_rest(wr);
                let park_cursor = |mouse: &mut PhysicalMouse| -> ParkOutcome {
                    if stop.load(Ordering::Relaxed) {
                        return ParkOutcome::Stopped;
                    }
                    if !same_game_window() {
                        let _ = mouse.release();
                        return ParkOutcome::FocusLost;
                    }
                    match mouse.move_to(rest.0, rest.1) {
                        Ok(()) => ParkOutcome::Ok,
                        Err(error) => {
                            if let Ok(mut s) = status.lock() {
                                s.status_text = format!("Остановлено: {error}");
                            }
                            ParkOutcome::Stopped
                        }
                    }
                };

                // Clear any tooltip already open when started or resumed (6px DPI rounding tolerance!).
                if !near_cursor(PhysicalMouse::position(), rest, 6) {
                    match park_cursor(&mut mouse) {
                        ParkOutcome::Ok => {
                            if sleep_stop(60, &stop) {
                                break;
                            }
                        }
                        ParkOutcome::FocusLost => continue,
                        ParkOutcome::Stopped => break,
                    }
                }

                let mut frame = capturer.capture_rect_fresh(wr.x, wr.y, wr.width, wr.height);
                if !frame.is_valid() || frame.captured_at.elapsed() > Duration::from_millis(450) {
                    watchdog.capture_stalls += 1;
                    if watchdog.capture_stalls >= 24 {
                        if let Ok(mut s) = status.lock() {
                            s.status_text = "Остановлено: захват окна игры не возвращает кадры".into();
                        }
                        break;
                    }
                    if sleep_stop(100, &stop) {
                        break;
                    }
                    continue;
                }
                watchdog.on_valid_frame();

                // Fast path (< 1 ms): on a locked-in level, refresh node ring states, prune Entity removals,
                // and unconditionally re-match any Locked -> Available node at full brightness!
                // On a brand-new level (`!prev_had_nodes`), scan geometry ONLY first so fade-in settle doesn't
                // waste full icon-matching passes before running ONE exact icon match on the settled frame!
                let allow_fast_cache = prev_had_nodes
                    && preferred_retry_node.is_none()
                    && consecutive_failed_passes == 0;
                let mut used_fast_cache = false;
                let mut scan_icons_matched = true;
                let mut scan = if allow_fast_cache {
                    if let Some(ref cached) = cached_level {
                        if let Some(fast) = detector.refresh_cached_web_states_with_rematch(
                            &frame,
                            cached,
                            center_layout,
                            cfg.ui_scale_pct,
                            Some((&catalog, &cfg.bw_role, &cfg.bw_character)),
                        ) {
                            used_fast_cache = true;
                            fast
                        } else {
                            cached_level = None;
                            let (full, lay) = detector.scan_with_layout_hint(
                                &frame, &catalog, &cfg.bw_role, &cfg.bw_character,
                                center_hint, center_layout, cfg.ui_scale_pct,
                            );
                            if lay.is_some() {
                                center_layout = lay;
                            }
                            full
                        }
                    } else {
                        let (full, lay) = detector.scan_with_layout_hint(
                            &frame, &catalog, &cfg.bw_role, &cfg.bw_character,
                            center_hint, center_layout, cfg.ui_scale_pct,
                        );
                        if lay.is_some() {
                            center_layout = lay;
                        }
                        full
                    }
                } else {
                    let want_icons_now = prev_had_nodes;
                    scan_icons_matched = want_icons_now;
                    let (full, lay) = detector.scan_with_layout_hint_ex(
                        &frame, &catalog, &cfg.bw_role, &cfg.bw_character,
                        center_hint, center_layout, cfg.ui_scale_pct, want_icons_now,
                    );
                    if lay.is_some() {
                        center_layout = lay;
                    }
                    full
                };
                if used_fast_cache {
                    cached_level = Some(scan.clone());
                }
                let mut avail_cnt = scan.nodes.iter().filter(|n| n.state == BwNodeState::Available).count();
                let mut purch_cnt = scan.nodes.iter().filter(|n| n.state == BwNodeState::Purchased).count();
                if let Ok(mut s) = status.lock() {
                    s.last_detected_nodes = scan.nodes.len();
                    s.last_available_nodes = avail_cnt;
                }

                let mut just_settled = false;
                if let Some(c) = scan.center {
                    miss_center_frames = 0;
                    let is_prestige = scan.nodes.first().map(|n| n.state) == Some(BwNodeState::Prestige);
                    watchdog.on_center_seen(is_prestige, avail_cnt);
                    if !is_prestige && avail_cnt == 0 {
                        cached_level = None;
                        watchdog.no_avail_stalls += 1;
                        let limit = if pending_prestige_complete { 40 } else { 28 };
                        if let Ok(mut s) = status.lock() {
                            s.last_preview = Some(Arc::new((wr.x, wr.y, wr.width, wr.height, scan)));
                            s.status_text = if watchdog.no_avail_stalls >= limit {
                                "Остановлено: нет подтверждённых доступных узлов".into()
                            } else {
                                "Жду подтверждённые доступные узлы".into()
                            };
                        }
                        if watchdog.no_avail_stalls >= limit || sleep_stop(220, &stop) {
                            break;
                        }
                        continue;
                    }
                    if !is_prestige {
                        center_hint = Some(c);
                        prestige_retries = 0;
                        if pending_prestige_complete {
                            pending_prestige_complete = false;
                            web_had_purchases = false;
                            cached_level = None;
                            center_autobuy_permanently_unavailable = false;
                            center_unavail_levels = 0;
                            if let Ok(mut s) = status.lock() {
                                s.webs_completed += 1;
                                if cfg.bw_stop_after_levels > 0 && s.webs_completed >= cfg.bw_stop_after_levels as u32 {
                                    s.running = false;
                                    s.status_text = format!("Готово! Пройдено уровней: {}", s.webs_completed);
                                    break;
                                }
                            }
                        } else if (web_had_purchases || pending_final_purchase) && purch_cnt == 0 {
                            // Fast level-up transition where new web center appeared without >=2 missing frames!
                            web_had_purchases = false;
                            prev_had_nodes = false;
                            cached_level = None;
                            if let Ok(mut s) = status.lock() {
                                s.nodes_bought += u32::from(pending_final_purchase);
                                s.webs_completed += 1;
                                if cfg.bw_stop_after_levels > 0 && s.webs_completed >= cfg.bw_stop_after_levels as u32 {
                                    s.running = false;
                                    s.status_text = format!("Готово! Пройдено уровней: {}", s.webs_completed);
                                    break;
                                }
                            }
                        }
                        pending_final_purchase = false;
                        if purch_cnt > 0 {
                            web_had_purchases = true;
                        }
                        // Reactive new-level stability check: waits until TWO consecutive scans agree
                        // on structure & priority targets so Ring 2/3 items finish fading in quickly!
                        // If nodes are ALREADY purchased (`purch_cnt > 0`), the level is already loaded — skip wait!
                        if !prev_had_nodes {
                            blacklisted.clear();
                            center_autobuy_unavailable = center_autobuy_permanently_unavailable;
                            consecutive_failed_passes = 0;
                            confirm_stall = 0;
                            preferred_retry_node = None;
                            cached_level = None;
                            if purch_cnt > 0 && scan.nodes.len() > 1 && avail_cnt > 0 {
                                if !scan_icons_matched {
                                    BloodwebDetector::match_icons_on_scan(
                                        &frame, &mut scan, center_layout, &catalog, &cfg.bw_role, &cfg.bw_character,
                                    );
                                }
                                prev_had_nodes = true;
                                cached_level = Some(scan.clone());
                            } else {
                                if let Ok(mut s) = status.lock() {
                                    s.status_text = "Новый уровень паутины — жду прогрузку всех колец...".into();
                                }
                                // Split settle: fast geometry + ring + inner-luma stability check (~50-105ms),
                                // requiring a genuinely newer DXGI present (or 2 static timeout polls on an
                                // already-settled web) before running exact full icon matching!
                                let mut prev_settle = scan;
                                let mut prev_luma = mean_nodes_inner_luma(&frame, &prev_settle.nodes);
                                let mut prev_present_seq = frame.present_seq;
                                let mut static_polls = 0u8;
                                let mut settled = false;
                                for wait_ms in [50u64, 55, 70, 90] {
                                    if sleep_stop(wait_ms, &stop) {
                                        break 'run;
                                    }
                                    let sf = capturer.capture_rect_fresh(wr.x, wr.y, wr.width, wr.height);
                                    if !sf.is_valid() {
                                        continue;
                                    }
                                    let is_fresh_present = sf.present_seq == 0 || sf.present_seq != prev_present_seq;
                                    if is_fresh_present {
                                        static_polls = 0;
                                    } else {
                                        static_polls = static_polls.saturating_add(1);
                                        if static_polls < 2 {
                                            // Wait one more poll so a single DXGI WAIT_TIMEOUT on a fading
                                            // frame can never masquerade as a settled static web!
                                            continue;
                                        }
                                    }
                                    let (next_scan, lay) = detector.scan_with_layout_hint_ex(
                                        &sf, &catalog, &cfg.bw_role, &cfg.bw_character,
                                        center_hint, center_layout, cfg.ui_scale_pct, false,
                                    );
                                    if lay.is_some() {
                                        center_layout = lay;
                                    }
                                    let next_luma = mean_nodes_inner_luma(&sf, &next_scan.nodes);
                                    let stable = next_scan.nodes.len() > 1
                                        && next_scan.nodes.iter().any(|n| n.state == BwNodeState::Available)
                                        && geometry_settled_match(&prev_settle, &next_scan)
                                        && (next_luma - prev_luma).abs() <= 6.5;
                                    prev_settle = next_scan;
                                    prev_luma = next_luma;
                                    prev_present_seq = sf.present_seq;
                                    frame = sf;
                                    if stable {
                                        settled = true;
                                        break;
                                    }
                                }
                                scan = prev_settle;
                                avail_cnt = scan.nodes.iter().filter(|n| n.state == BwNodeState::Available).count();
                                purch_cnt = scan.nodes.iter().filter(|n| n.state == BwNodeState::Purchased).count();
                                // Never mark `prev_had_nodes = true` unless the new level actually settled!
                                prev_had_nodes = settled && scan.nodes.len() > 1 && avail_cnt > 0;
                                if !prev_had_nodes {
                                    watchdog.settle_stalls += 1;
                                    if watchdog.settle_stalls >= 24 {
                                        if let Ok(mut s) = status.lock() {
                                            s.status_text = "Остановлено: состояние паутины не стабилизировалось".into();
                                        }
                                        break;
                                    }
                                    if sleep_stop(80, &stop) {
                                        break;
                                    }
                                    continue;
                                }
                                // Run exact icon matching ONCE on the fully settled frame!
                                BloodwebDetector::match_icons_on_scan(
                                    &frame, &mut scan, center_layout, &catalog, &cfg.bw_role, &cfg.bw_character,
                                );
                                just_settled = true;
                                cached_level = Some(scan.clone());
                            }
                        } else {
                            if !scan_icons_matched {
                                BloodwebDetector::match_icons_on_scan(
                                    &frame, &mut scan, center_layout, &catalog, &cfg.bw_role, &cfg.bw_character,
                                );
                            }
                            prev_had_nodes = scan.nodes.len() > 1;
                            if cached_level.is_none() && prev_had_nodes {
                                cached_level = Some(scan.clone());
                            }
                        }
                    } else {
                        // Explicit Level 50 Prestige-ready wreath medallion detected!
                        cached_level = None;
                        if !cfg.bw_auto_prestige {
                            if let Ok(mut s) = status.lock() {
                                s.running = false;
                                s.status_text = "Достигнут Престиж (ур. 50) — включите Авто-Престиж для продолжения".into();
                            }
                            break;
                        }
                        if prestige_retries >= 3 {
                            if let Ok(mut s) = status.lock() {
                                s.running = false;
                                s.status_text = "Остановлено: недостаточно Bloodpoints для Престижа (нужно 20 000 BP)".into();
                            }
                            break;
                        }
                        let fresh = capturer.capture_rect_fresh(wr.x, wr.y, wr.width, wr.height);
                        let confirmed = fresh.is_valid()
                            && fresh.captured_at.elapsed() <= Duration::from_millis(450)
                            && detector.confirm_prestige_normalized(&fresh, c);
                        if !confirmed || fresh.captured_at.elapsed() > Duration::from_millis(1200) {
                            watchdog.prestige_confirm_stalls += 1;
                            if watchdog.prestige_confirm_stalls >= 24 {
                                if let Ok(mut s) = status.lock() {
                                    s.running = false;
                                    s.status_text = "Остановлено: не удалось подтвердить медальон Престижа".into();
                                }
                                break;
                            }
                            if sleep_stop(180, &stop) {
                                break;
                            }
                            continue;
                        }
                        watchdog.prestige_confirm_stalls = 0;
                        if let Ok(mut s) = status.lock() {
                            s.nodes_bought += u32::from(pending_final_purchase);
                            s.last_preview = Some(Arc::new((wr.x, wr.y, wr.width, wr.height, scan.clone())));
                            s.status_text = format!("Повышаю Престиж (ур. 50, попытка {})...", prestige_retries + 1);
                        }
                        let sx = frame.origin_x + c.0;
                        let sy = frame.origin_y + c.1;
                        pending_final_purchase = false;
                        // DBD Level 50 Prestige hold is ~1.4–1.8s (and hovering zooms the medallion up ~1.65x!).
                        // Hold at least 1400ms on attempt 0 (full 2400ms on retry with early release disabled!),
                        // use a generous 3.0x ROI so the hovered 1.65x wreath isn't clipped, and require 3
                        // distinct fresh DXGI frames missing the medallion before early-releasing!
                        let prestige_hold_ms = if prestige_retries == 0 { 1850 } else { 2400 };
                        let prestige_min_hold_ms = if prestige_retries == 0 { 1400 } else { prestige_hold_ms };
                        let hold_started = Instant::now();
                        let mut last_prestige_probe = hold_started;
                        let mut prestige_gone_streak = 0u8;
                        let mut last_prestige_seq = 0u64;
                        let p_half = (c.2 as f32 * 3.0).round().max(110.0) as i32;
                        let p_rx = (sx - p_half).max(wr.x);
                        let p_ry = (sy - p_half).max(wr.y);
                        let p_rw = ((sx + p_half).min(wr.x + wr.width) - p_rx).max(1);
                        let p_rh = ((sy + p_half).min(wr.y + wr.height) - p_ry).max(1);
                        let p_lcx = sx - p_rx;
                        let p_lcy = sy - p_ry;
                        let click_res = mouse.hold_click_reactive(
                            sx,
                            sy,
                            prestige_min_hold_ms,
                            prestige_hold_ms,
                            &stop,
                            same_game_window,
                            || {
                                if last_prestige_probe.elapsed() < Duration::from_millis(80) {
                                    return false;
                                }
                                last_prestige_probe = Instant::now();
                                let pf = capturer.capture_roi_nonblocking(p_rx, p_ry, p_rw, p_rh, None);
                                if !pf.is_valid()
                                    || (pf.present_seq != 0 && pf.present_seq == last_prestige_seq)
                                {
                                    return false;
                                }
                                last_prestige_seq = pf.present_seq;
                                if frame_mean_luma(&pf) > 4.0
                                    && !detector.prestige_present_in_roi(&pf, p_lcx, p_lcy, c.2)
                                {
                                    prestige_gone_streak = prestige_gone_streak.saturating_add(1);
                                    prestige_gone_streak >= 3
                                } else {
                                    prestige_gone_streak = 0;
                                    false
                                }
                            },
                        );
                        let mut prestige_committed_via_recenter = false;
                        if let Err(e) = click_res {
                            if e == "user moved mouse" {
                                // When DBD pops the Prestige reward modal right as the hold completes,
                                // UE5 Slate recenters the cursor to the viewport / game_view center.
                                // Allow ±20px tolerance around both centers and up to 400ms fade-out grace!
                                let vcx = wr.x + wr.width / 2;
                                let vcy = wr.y + wr.height / 2;
                                let gview = frame.clone().into_game_view();
                                let gcx = gview.origin_x + (gview.width as i32) / 2;
                                let gcy = gview.origin_y + (gview.height as i32) / 2;
                                let recentered_to_viewport = PhysicalMouse::position().is_some_and(|(mx, my)| {
                                    ((mx - vcx).abs() <= 20 && (my - vcy).abs() <= 20)
                                        || ((mx - gcx).abs() <= 20 && (my - gcy).abs() <= 20)
                                });
                                if recentered_to_viewport && hold_started.elapsed() >= Duration::from_millis(650) {
                                    for _ in 0..4 {
                                        let pf = capturer.capture_rect_fresh(wr.x, wr.y, wr.width, wr.height);
                                        if pf.is_valid()
                                            && frame_mean_luma(&pf) > 4.0
                                            && !detector.confirm_prestige_normalized(&pf, c)
                                        {
                                            prestige_committed_via_recenter = true;
                                            break;
                                        }
                                        if sleep_stop(100, &stop) {
                                            break 'run;
                                        }
                                    }
                                }
                                if !prestige_committed_via_recenter {
                                    if let Ok(mut s) = status.lock() {
                                        s.running = false;
                                        s.status_text = "Остановлено: обнаружено движение мыши пользователя".into();
                                    }
                                    break;
                                }
                            } else {
                                if e != "cancelled" {
                                    consecutive_input_errors += 1;
                                    if let Ok(mut s) = status.lock() {
                                        s.status_text = format!("Ошибка клика: {}", e);
                                        if consecutive_input_errors >= 4 {
                                            s.running = false;
                                            break;
                                        }
                                    }
                                }
                                if sleep_stop(200, &stop) {
                                    break;
                                }
                                continue;
                            }
                        }
                        consecutive_input_errors = 0;
                        if !prestige_committed_via_recenter {
                            match park_cursor(&mut mouse) {
                                ParkOutcome::Ok => {}
                                ParkOutcome::FocusLost => continue,
                                ParkOutcome::Stopped => break,
                            }
                        }
                        prestige_retries += 1;
                        pending_prestige_complete = true;
                        prestige_clicked_at = Some(Instant::now());
                        web_had_purchases = false;
                        blacklisted.clear();
                        center_autobuy_unavailable = false;
                        center_autobuy_permanently_unavailable = false;
                        center_unavail_levels = 0;
                        prev_had_nodes = false;
                        confirm_stall = 0;
                        preferred_retry_node = None;
                        watchdog.on_prestige_clicked(Instant::now());
                        // Reactively wait up to 2.6s for the Prestige medallion to finish animating out
                        // so slow BHVR backend confirmation doesn't burn a retry on the fading medallion!
                        for _ in 0..10 {
                            if sleep_stop(260, &stop) {
                                break 'run;
                            }
                            let pf = capturer.capture_rect_fresh(wr.x, wr.y, wr.width, wr.height);
                            if pf.is_valid() && !detector.confirm_prestige_normalized(&pf, c) {
                                break;
                            }
                        }
                        continue;
                    }
                } else {
                    cached_level = None;
                    if let Ok(mut s) = status.lock() {
                        s.last_preview = None;
                    }
                    miss_center_frames += 1;
                    // Gate Reward OK modal OCR behind pending prestige or late missing-center frames,
                    // throttled to >= 220ms so post-Prestige animation waits don't hammer WinRT OCR!
                    let should_check_reward = cfg.bw_auto_prestige
                        && last_reward_ocr_at.elapsed() >= Duration::from_millis(220)
                        && (pending_prestige_complete
                            || (miss_center_frames >= 6 && miss_center_frames % 4 == 2));
                    if should_check_reward {
                        last_reward_ocr_at = Instant::now();
                        let ocr = win_ocr.get_or_insert_with(WinOcr::new);
                        // Reuse already-captured frame if <350ms fresh instead of stalling on a duplicate capture!
                        let fresh = if frame.is_valid() && frame.captured_at.elapsed() <= Duration::from_millis(350) {
                            frame.clone()
                        } else {
                            capturer.capture_rect_fresh(wr.x, wr.y, wr.width, wr.height)
                        };
                        let allow_titleless_ok = pending_prestige_complete
                            && prestige_clicked_at.is_some_and(|t| t.elapsed() <= Duration::from_secs(22));
                        if let Some((ok_x, ok_y)) = (fresh.is_valid()
                            && fresh.captured_at.elapsed() <= Duration::from_millis(450))
                            .then(|| {
                                BloodwebDetector::find_reward_ok_button_ex(
                                    &fresh,
                                    ocr,
                                    allow_titleless_ok,
                                )
                            })
                            .flatten()
                            .filter(|_| fresh.captured_at.elapsed() <= Duration::from_millis(3500))
                        {
                            if let Ok(mut s) = status.lock() {
                                s.status_text = "Нажимаю OK на окне награды Престижа...".into();
                            }
                            if let Err(e) = mouse.hold_click(
                                fresh.origin_x + ok_x,
                                fresh.origin_y + ok_y,
                                135,
                                &stop,
                                same_game_window,
                            ) {
                                if e == "user moved mouse" {
                                    if let Ok(mut s) = status.lock() {
                                        s.running = false;
                                        s.status_text = "Остановлено: обнаружено движение мыши пользователя".into();
                                    }
                                    break;
                                }
                                if sleep_stop(240, &stop) {
                                    break;
                                }
                                continue;
                            }
                            match park_cursor(&mut mouse) {
                                ParkOutcome::Ok => {}
                                ParkOutcome::FocusLost => continue,
                                ParkOutcome::Stopped => break,
                            }
                            // Keep `pending_prestige_complete = true` until a normal Level 1 web center
                            // actually appears so multi-modal P1-P9 rewards and fade-in clicks all clear cleanly!
                            let now_ok = Instant::now();
                            prestige_clicked_at = Some(now_ok);
                            watchdog.on_reward_ok_clicked(now_ok);
                            prestige_retries = 0;
                            if sleep_stop(450, &stop) {
                                break;
                            }
                            continue;
                        }
                    }
                    // A missing center can also mean the player left the screen. Count the
                    // level only after a fresh web is recognized.
                    if prev_had_nodes && miss_center_frames >= 2 {
                        prev_had_nodes = false;
                        blacklisted.clear();
                        center_autobuy_unavailable = center_autobuy_permanently_unavailable;
                        consecutive_failed_passes = 0;
                        confirm_stall = 0;
                        preferred_retry_node = None;
                    }
                    watchdog.note_missing_center(Instant::now());
                    if let Ok(mut s) = status.lock() {
                        s.status_text = if pending_prestige_complete {
                            format!(
                                "Жду окно награды / новую паутину после Престижа... ({})",
                                watchdog.missing_center_stalls
                            )
                        } else {
                            format!(
                                "Жду Кровавую Паутину / анимацию уровня... ({})",
                                watchdog.missing_center_stalls
                            )
                        };
                    }
                    if watchdog.missing_center_exceeded(Instant::now()) {
                        if let Ok(mut s) = status.lock() {
                            s.running = false;
                            s.status_text = "Остановлено: Bloodweb не найден на экране".into();
                        }
                        break;
                    }
                    if sleep_stop(if pending_prestige_complete { 100 } else { 55 }, &stop) {
                        break;
                    }
                    continue;
                }
                watchdog.on_level_ready();

                // Pick next target using weighted Dijkstra Priority Planner
                let mut decision = choose_next_node_ex(
                    &scan,
                    &cfg,
                    &blacklisted,
                    !center_autobuy_unavailable && !center_autobuy_permanently_unavailable,
                );

                // If all available nodes were blacklisted (NOT because priorities are gone!), clear blacklist and retry
                // instead of falling through to Center Auto-Buy or looping infinitely at 0 Bloodpoints!
                let all_avail_blacklisted = avail_cnt > 0
                    && !blacklisted.is_empty()
                    && scan.nodes.iter().filter(|n| n.state == BwNodeState::Available).all(|n| {
                        let tol = (n.radius as f32 * 0.38).round().max(10.0) as i32;
                        blacklisted.iter().any(|&(bx, by)| (bx - n.x).abs() <= tol && (by - n.y).abs() <= tol)
                    });
                if decision.is_none() && all_avail_blacklisted {
                    consecutive_failed_passes += 1;
                    cached_level = None;
                    if consecutive_failed_passes >= 2 {
                        if let Ok(mut s) = status.lock() {
                            s.running = false;
                            s.status_text = "Остановлено: не удалось купить узел (закончились Bloodpoints или нет прав администратора)".into();
                        }
                        break;
                    }
                    blacklisted.clear();
                    decision = choose_next_node_ex(&scan, &cfg, &blacklisted, false);
                }

                if let Some((node_id, route, reason)) = decision {
                    center_confirm_misses = 0;
                    let preferred = route.last()
                        .and_then(|&id| scan.nodes.get(id))
                        .is_some_and(|node| is_preferred_target(node, &cfg));
                    scan.chosen_id = Some(node_id);
                    scan.route = route;
                    scan.reason = reason.clone();
                    if let Ok(mut s) = status.lock() {
                        s.last_preview = Some(Arc::new((wr.x, wr.y, wr.width, wr.height, scan.clone())));
                    }
                    let target = &scan.nodes[node_id];
                    let sx = frame.origin_x + target.x;
                    let sy = frame.origin_y + target.y;
                    let half = (target.radius * 2).max(24);
                    let left = (target.x - half).max(0);
                    let top = (target.y - half).max(0);
                    let roi_w = ((target.x + half).min(frame.width as i32) - left).max(1);
                    let roi_h = ((target.y + half).min(frame.height as i32) - top).max(1);
                    let roi_x = frame.origin_x + left;
                    let roi_y = frame.origin_y + top;
                    let local_tx = target.x - left;
                    let local_ty = target.y - top;

                    // Pre-click freshness check: skip redundant GPU readback if `frame` itself is <= 150 ms old
                    // (covers both 1 ms fast-cache scans and ~90 ms L49–50 full scans without `confirm_stall`!).
                    let confirmed_available = if frame.captured_at.elapsed() <= Duration::from_millis(150) {
                        true
                    } else {
                        let sample = capturer.capture_roi_fresh(roi_x, roi_y, roi_w, roi_h, Some(frame.captured_at));
                        sample.is_valid()
                            && sample.captured_at.elapsed() <= Duration::from_millis(250)
                            && {
                                let (red, gold) = BloodwebDetector::ring_fractions(&sample, local_tx, local_ty, target.radius);
                                node_ring_state(red, gold) == BwNodeState::Available
                            }
                    };
                    if !confirmed_available {
                        cached_level = None;
                        confirm_stall += 1;
                        if let Ok(mut s) = status.lock() {
                            s.status_text = if confirm_stall >= 16 {
                                "Остановлено: не удалось подтвердить доступный узел".into()
                            } else {
                                "Жду свежий кадр с доступным узлом".into()
                            };
                        }
                        if confirm_stall >= 16 || sleep_stop(140, &stop) {
                            break;
                        }
                        continue;
                    }
                    confirm_stall = 0;
                    if let Ok(mut s) = status.lock() {
                        s.status_text = format!("Покупаю: {} ({},{})", reason, target.x, target.y);
                    }

                    let retry_tol = (14.0 * (wr.height as f32 / 1080.0)).round().max(14.0) as i32;
                    let is_retry = preferred_retry_node.is_some_and(|(rx, ry)| {
                        (rx - target.x).abs() <= retry_tol && (ry - target.y).abs() <= retry_tol
                    });
                    let hold_max = if is_retry { cfg.bw_hold_ms + 160 } else { cfg.bw_hold_ms };
                    // Allow early release as soon as the full 360-degree crimson (or shrunk purchased) ring
                    // is confirmed twice after `hold_min`, while always holding full `hold_max` on retry!
                    let hold_min = if is_retry {
                        hold_max
                    } else {
                        (hold_max * 62 / 100).max(185).min(hold_max)
                    };
                    let mut hold_red_streak = 0u8;
                    let mut last_probe_seq = 0u64;
                    let click_res = mouse.hold_click_reactive(
                        sx,
                        sy,
                        hold_min,
                        hold_max,
                        &stop,
                        same_game_window,
                        || {
                            let probe = capturer.capture_roi_nonblocking(roi_x, roi_y, roi_w, roi_h, None);
                            // Ignore empty WAIT_TIMEOUT frames and identical DXGI presents so `hold_red_streak`
                            // ONLY evaluates genuinely distinct live frames (never resetting between 60Hz presents
                            // and never double-counting the same frame twice!).
                            if !probe.is_valid()
                                || (probe.present_seq != 0 && probe.present_seq == last_probe_seq)
                            {
                                return false;
                            }
                            last_probe_seq = probe.present_seq;
                            // Strict 360-degree crimson completion check (red >= 0.86, opposite >= 26, gold <= 0.12)
                            // so DBD's 62.5% hold-progress arc NEVER triggers premature LMB release!
                            if BloodwebDetector::purchase_ring_complete_roi(&probe, local_tx, local_ty, target.radius) {
                                hold_red_streak = hold_red_streak.saturating_add(1);
                                hold_red_streak >= 2
                            } else {
                                hold_red_streak = 0;
                                false
                            }
                        },
                    );
                    let early_confirmed = match click_res {
                        Ok(flag) => flag,
                        Err(e) => {
                            if e == "user moved mouse" {
                                if let Ok(mut s) = status.lock() {
                                    s.running = false;
                                    s.status_text = "Остановлено: обнаружено движение мыши пользователя".into();
                                }
                                break;
                            }
                            if e != "cancelled" {
                                consecutive_input_errors += 1;
                                if let Ok(mut s) = status.lock() {
                                    s.status_text = format!("Ошибка клика: {}", e);
                                    if consecutive_input_errors >= 4 {
                                        s.running = false;
                                        break;
                                    }
                                }
                            }
                            if sleep_stop(150, &stop) {
                                break;
                            }
                            continue;
                        }
                    };
                    consecutive_input_errors = 0;

                    let click_done_at = Instant::now();
                    match park_cursor(&mut mouse) {
                        ParkOutcome::Ok => {}
                        ParkOutcome::FocusLost => continue,
                        ParkOutcome::Stopped => break,
                    }

                    // Fast subregion ROI purchase confirmation: verifies in 22-65ms on normal frames
                    // (including shrunk purchased rings!), exits early on level-up fade, tolerates server lag,
                    // and reads the live VRAM shadow on static post-purchase frames (zero false aborts!).
                    let mut confirmed = false;
                    let mut any_valid_roi = false;
                    let mut ring_vanished_streak = 0u8;
                    let delays: &[u64] = if early_confirmed {
                        &[22, 42, 70, 110, 180]
                    } else {
                        &[25, 45, 70, 105, 150, 210]
                    };
                    for (probe_i, &delay) in delays.iter().enumerate() {
                        if sleep_stop(delay, &stop) {
                            break 'run;
                        }
                        if !same_game_window() {
                            continue 'run;
                        }
                        let mut after_roi = capturer.capture_roi_fresh(roi_x, roi_y, roi_w, roi_h, Some(click_done_at));
                        if !after_roi.is_valid() && probe_i + 1 == delays.len() && !any_valid_roi {
                            after_roi = capturer.read_last_shadow_roi(roi_x, roi_y, roi_w, roi_h);
                        }
                        if after_roi.is_valid() {
                            any_valid_roi = true;
                            if BloodwebDetector::purchase_confirmed_roi(&after_roi, local_tx, local_ty, target.radius) {
                                confirmed = true;
                                break;
                            }
                            let (red, gold) = BloodwebDetector::ring_fractions(&after_roi, local_tx, local_ty, target.radius);
                            let st = node_ring_state(red, gold);
                            if st != BwNodeState::Available && probe_i >= 1 {
                                // Neither gold nor red -> web is likely already fading out for level-up!
                                ring_vanished_streak += 1;
                                if ring_vanished_streak >= 2 {
                                    break;
                                }
                            } else {
                                ring_vanished_streak = 0;
                            }
                        }
                    }
                    if !any_valid_roi {
                        if preferred {
                            if let Ok(mut s) = status.lock() {
                                s.status_text = format!("Остановлено: не удалось проверить покупку. {reason}");
                            }
                            break;
                        }
                        continue;
                    }
                    pending_final_purchase = false;
                    // Check for level completion / Entity eating the last 1..3 nodes on ANY unconfirmed click!
                    if !confirmed {
                        let after_frame = capturer.capture_rect_fresh(wr.x, wr.y, wr.width, wr.height);
                        if after_frame.is_valid() {
                            let (next, lay) = detector.scan_with_layout_hint_ex(
                                &after_frame, &catalog, &cfg.bw_role, &cfg.bw_character,
                                center_hint, center_layout, cfg.ui_scale_pct, false,
                            );
                            if lay.is_some() {
                                center_layout = lay;
                            }
                            // The new web may already be visible before the first verification frame,
                            // or the Entity may have consumed the remaining node(s) on this purchase!
                            let fresh_web = purch_cnt > 0
                                && next.nodes.iter().any(|n| n.state == BwNodeState::Available)
                                && !next.nodes.iter().any(|n| n.state == BwNodeState::Purchased)
                                && !same_bloodweb_nodes(&scan, &next);
                            pending_final_purchase = next.center.is_none()
                                || fresh_web
                                || next.nodes.first().is_some_and(|n| n.state == BwNodeState::Prestige);
                            if pending_final_purchase {
                                cached_level = None;
                            }
                        }
                    }
                    if confirmed {
                        if let Ok(mut s) = status.lock() {
                            s.nodes_bought += 1;
                        }
                        web_had_purchases = true;
                        blacklisted.clear();
                        consecutive_failed_passes = 0;
                        preferred_retry_node = None;
                    } else if !pending_final_purchase {
                        cached_level = None;
                        if preferred {
                            if !is_retry {
                                // Never skip a priority/route node on a single lag spike: retry ONCE with full +160ms hold!
                                preferred_retry_node = Some((target.x, target.y));
                                if let Ok(mut s) = status.lock() {
                                    s.status_text = format!("Повторная попытка покупки: {reason}");
                                }
                                continue;
                            }
                            if let Ok(mut s) = status.lock() {
                                s.status_text = format!("Остановлено: покупка по маршруту не подтверждена. {reason}");
                            }
                            break;
                        }
                        blacklisted.insert((target.x, target.y));
                    }
                } else if avail_cnt > 0
                    && cfg.bw_use_center_node
                    && !center_autobuy_unavailable
                    && !center_autobuy_permanently_unavailable
                    && cfg.bw_priority_mode != 2
                {
                    // Click/hold verified Center node (Auto-Buy remaining web — NEVER for Prestige, which has its own branch!)
                    let (cx, cy, _) = scan.center.unwrap();

                    // Mandatory fresh full-scan double-check before clicking Center Auto-Buy whenever user has
                    // priorities/prefs (even right after split settle, since settle only runs 1 icon match!).
                    let has_priorities = !cfg.current_priorities().is_empty()
                        || cfg.bw_prefer_events
                        || cfg.bw_prefer_any_perk;
                    let _ = just_settled;
                    if has_priorities {
                        if sleep_stop(25, &stop) {
                            break;
                        }
                        if !near_cursor(PhysicalMouse::position(), rest, 6) || !same_game_window() {
                            continue;
                        }
                        let confirm_frame = capturer.capture_rect_fresh(wr.x, wr.y, wr.width, wr.height);
                        let (confirm_scan, lay) = detector.scan_with_layout_hint(
                            &confirm_frame, &catalog, &cfg.bw_role, &cfg.bw_character,
                            center_hint, center_layout, cfg.ui_scale_pct,
                        );
                        if lay.is_some() {
                            center_layout = lay;
                        }
                        if !center_autobuy_safe_match(&scan, &confirm_scan, &cfg)
                            || !confirm_scan.nodes.iter().any(|n| n.state == BwNodeState::Available)
                            || choose_next_node_ex(&confirm_scan, &cfg, &blacklisted, true).is_some()
                        {
                            cached_level = None;
                            center_confirm_misses += 1;
                            if center_confirm_misses >= 24 {
                                if let Ok(mut s) = status.lock() {
                                    s.status_text = "Остановлено: повторная проверка паутины не прошла".into();
                                }
                                break;
                            }
                            continue;
                        }
                    }
                    center_confirm_misses = 0;

                    scan.chosen_id = Some(0);
                    scan.route = vec![0];
                    scan.reason = "Центр: Авто-добор паутины".into();
                    if let Ok(mut s) = status.lock() {
                        s.last_preview = Some(Arc::new((wr.x, wr.y, wr.width, wr.height, scan.clone())));
                        s.status_text = "Нажимаю центр (Авто-покупка остатка паутины)...".into();
                    }
                    let sx = frame.origin_x + cx;
                    let sy = frame.origin_y + cy;
                    let center_info = scan.center.unwrap();
                    let hold_max = cfg.bw_hold_ms.clamp(240, 420);
                    let center_hold_started = Instant::now();
                    let mut last_center_probe = center_hold_started;
                    // Tight non-blocking ROI around center medallion (~0.3ms, 0ms DXGI wait) so F9 / Alt-Tab /
                    // mouse-move aborts inside `hold_click_reactive` stay responsive every <= 4ms!
                    let c_half = (center_info.2 as f32 * 1.85).round().max(64.0) as i32;
                    let c_rx = (sx - c_half).max(wr.x);
                    let c_ry = (sy - c_half).max(wr.y);
                    let c_rw = ((sx + c_half).min(wr.x + wr.width) - c_rx).max(1);
                    let c_rh = ((sy + c_half).min(wr.y + wr.height) - c_ry).max(1);
                    let game_view = frame.clone().into_game_view();
                    let (view_w, view_h) = (game_view.width.max(1), game_view.height.max(1));
                    let click_res = mouse.hold_click_reactive(
                        sx,
                        sy,
                        140,
                        hold_max,
                        &stop,
                        same_game_window,
                        || {
                            if last_center_probe.elapsed() < Duration::from_millis(35) {
                                return false;
                            }
                            last_center_probe = Instant::now();
                            let pf = capturer.capture_roi_nonblocking(c_rx, c_ry, c_rw, c_rh, Some(center_hold_started));
                            pf.is_valid()
                                && !detector.center_present_in_roi(
                                    &pf,
                                    center_info.2,
                                    view_w,
                                    view_h,
                                    center_layout,
                                    cfg.ui_scale_pct,
                                )
                        },
                    );
                    if let Err(e) = click_res {
                        if e == "user moved mouse" {
                            if let Ok(mut s) = status.lock() {
                                s.running = false;
                                s.status_text = "Остановлено: обнаружено движение мыши пользователя".into();
                            }
                            break;
                        }
                        if e != "cancelled" {
                            consecutive_input_errors += 1;
                            if let Ok(mut s) = status.lock() {
                                s.status_text = format!("Ошибка клика: {}", e);
                                if consecutive_input_errors >= 4 {
                                    s.running = false;
                                    break;
                                }
                            }
                        }
                        if sleep_stop(160, &stop) {
                            break;
                        }
                        continue;
                    }
                    consecutive_input_errors = 0;
                    match park_cursor(&mut mouse) {
                        ParkOutcome::Ok => {}
                        ParkOutcome::FocusLost => continue,
                        ParkOutcome::Stopped => break,
                    }
                    // Reactive Center Auto-Buy confirmation: exits in ~100ms on fast level-ups while
                    // still tolerating up to 1.1s+ server lag!
                    let mut center_changed = false;
                    let mut center_gone = false;
                    for (poll_i, wait_ms) in [100u64, 90, 110, 140, 180, 220, 260].into_iter().enumerate() {
                        if sleep_stop(wait_ms, &stop) {
                            break 'run;
                        }
                        let check_frame = capturer.capture_rect_fresh(wr.x, wr.y, wr.width, wr.height);
                        if !check_frame.is_valid() {
                            continue;
                        }
                        // Fast path: verify center + ring states in <1ms without redoing full Hough + icon matching!
                        if let Some(fast_post) = detector.refresh_cached_web_states(
                            &check_frame,
                            &scan,
                            center_layout,
                            cfg.ui_scale_pct,
                        ) {
                            let post_avail = fast_post.nodes.iter().filter(|n| n.state == BwNodeState::Available).count();
                            let post_purch = fast_post.nodes.iter().filter(|n| n.state == BwNodeState::Purchased).count();
                            if fast_post.nodes.len() != scan.nodes.len()
                                || post_avail != avail_cnt
                                || post_purch != purch_cnt
                            {
                                center_changed = true;
                                break;
                            }
                        } else if !detector.center_present_at_hint(
                            &check_frame,
                            scan.center.unwrap(),
                            center_layout,
                            cfg.ui_scale_pct,
                        ) {
                            center_changed = true;
                            center_gone = true;
                            break;
                        } else if poll_i >= 2 {
                            let (post, lay) = detector.scan_with_layout_hint_ex(
                                &check_frame, &catalog, &cfg.bw_role, &cfg.bw_character,
                                center_hint, center_layout, cfg.ui_scale_pct, false,
                            );
                            if lay.is_some() {
                                center_layout = lay;
                            }
                            if post.center.is_none() {
                                center_changed = true;
                                center_gone = true;
                                break;
                            }
                            let post_avail = post.nodes.iter().filter(|n| n.state == BwNodeState::Available).count();
                            let post_purch = post.nodes.iter().filter(|n| n.state == BwNodeState::Purchased).count();
                            if post.nodes.len() != scan.nodes.len()
                                || post_avail != avail_cnt
                                || post_purch != purch_cnt
                            {
                                center_changed = true;
                                break;
                            }
                        }
                    }
                    // If Center Auto-Buy started sweeping a large Level 49–50 web (which takes 2.5–4.5s!)
                    // and the center is still visible, wait out the sweep with ultra-lightweight ~1ms checks
                    // instead of thrashing 24 pairs of full 28-node scans and tripping `center_confirm_misses >= 24`!
                    if center_changed && !center_gone {
                        let sweep_start = Instant::now();
                        let mut last_progress = sweep_start;
                        let mut sweep_scan = scan.clone();
                        let mut last_sig = (sweep_scan.nodes.len(), avail_cnt, purch_cnt);
                        while sweep_start.elapsed() < Duration::from_secs(6) {
                            if sleep_stop(100, &stop) {
                                break 'run;
                            }
                            if !same_game_window() {
                                break;
                            }
                            let sf = capturer.capture_rect_fresh(wr.x, wr.y, wr.width, wr.height);
                            if !sf.is_valid() {
                                continue;
                            }
                            if let Some(fast_post) = detector.refresh_cached_web_states(
                                &sf,
                                &sweep_scan,
                                center_layout,
                                cfg.ui_scale_pct,
                            ) {
                                let pa = fast_post.nodes.iter().filter(|n| n.state == BwNodeState::Available).count();
                                let pp = fast_post.nodes.iter().filter(|n| n.state == BwNodeState::Purchased).count();
                                let sig = (fast_post.nodes.len(), pa, pp);
                                sweep_scan = fast_post;
                                if sig != last_sig {
                                    last_sig = sig;
                                    last_progress = Instant::now();
                                } else if last_progress.elapsed() >= Duration::from_millis(750) {
                                    break;
                                }
                            } else {
                                center_gone = true;
                                break;
                            }
                        }
                    }
                    cached_level = None;
                    if !center_changed {
                        // Center click had zero effect -> Center Auto-Buy not unlocked on this level/prestige yet!
                        center_autobuy_unavailable = true;
                        center_unavail_levels = center_unavail_levels.saturating_add(1);
                        if center_unavail_levels >= 2 {
                            // Prestige 0 character: stop wasting 2s per level until character switches or Prestige completes!
                            center_autobuy_permanently_unavailable = true;
                        }
                        if let Ok(mut s) = status.lock() {
                            s.status_text = "Авто-покупка через центр недоступна на этом уровне — докачиваю по узлам...".into();
                        }
                    } else {
                        center_unavail_levels = 0;
                        blacklisted.clear();
                        consecutive_failed_passes = 0;
                        web_had_purchases = true;
                        if center_gone {
                            prev_had_nodes = false;
                        } else if sleep_stop(45, &stop) {
                            break;
                        }
                    }
                } else {
                    if sleep_stop(220, &stop) {
                        break;
                    }
                }
            }

            let _ = mouse.release();
            if let Ok(mut s) = status.lock() {
                s.running = false;
            }
        }));
    }
}

/// Renders the Bloodweb Scanner Debug Preview overlay:
/// - Semi-transparent outer rings (at r * 1.28 so they NEVER overlap the 0.86..1.22*r detection annulus!)
/// - Green = target/chosen next step, Yellow = available, Red = purchased, Gray = locked, Indigo = center
/// - Bright emerald Dijkstra route line from owned root to priority target + compact top status bar
pub fn render_bloodweb_preview(
    scan: &BwScanSummary,
    win_x: i32,
    win_y: i32,
    win_w: i32,
    win_h: i32,
) -> Option<(Pixmap, i32, i32)> {
    render_bloodweb_preview_lang(scan, win_x, win_y, win_w, win_h, crate::config::UiLang::Ru)
}

pub fn render_bloodweb_preview_lang(
    scan: &BwScanSummary,
    win_x: i32,
    win_y: i32,
    win_w: i32,
    win_h: i32,
    lang: crate::config::UiLang,
) -> Option<(Pixmap, i32, i32)> {
    let (cx, cy, base_r) = scan.center?;
    if scan.nodes.is_empty() {
        return None;
    }

    // Tight bounding box covering all detected nodes + header pill
    let pad = (base_r * 2).max(64);
    let mut min_x = cx - pad;
    let mut max_x = cx + pad;
    let mut min_y = cy - pad;
    let mut max_y = cy + pad;
    for n in &scan.nodes {
        let nr = (n.radius as f32 * 1.5).ceil() as i32 + 12;
        min_x = min_x.min(n.x - nr);
        max_x = max_x.max(n.x + nr);
        min_y = min_y.min(n.y - nr);
        max_y = max_y.max(n.y + nr);
    }
    min_y -= 36; // space for top status banner

    // Ensure box is wide enough that the top status pill never clips
    let min_pill_w = 460.min(win_w.max(64));
    if max_x - min_x < min_pill_w {
        let mid = (min_x + max_x) / 2;
        min_x = mid - min_pill_w / 2;
        max_x = min_x + min_pill_w;
    }

    min_x = min_x.clamp(0, (win_w - min_pill_w).max(0));
    min_y = min_y.clamp(0, (win_h - 64).max(0));
    max_x = max_x.clamp(min_x + min_pill_w, win_w.max(min_x + min_pill_w));
    max_y = max_y.clamp(min_y + 64, win_h.max(min_y + 64));

    let bw = (max_x - min_x) as u32;
    let bh = (max_y - min_y) as u32;
    let mut pm = Pixmap::new(bw, bh)?;
    let ox = min_x as f32;
    let oy = min_y as f32;

    // 1. Subtle graph connectivity edges
    let mut edge_paint = Paint::default();
    edge_paint.set_color(Color::from_rgba8(200, 212, 235, 70));
    edge_paint.anti_alias = true;
    let edge_stroke = Stroke { width: 1.5, ..Default::default() };
    for &(a, b) in &scan.edges {
        if a < scan.nodes.len() && b < scan.nodes.len() {
            let na = &scan.nodes[a];
            let nb = &scan.nodes[b];
            let mut pb = PathBuilder::new();
            pb.move_to(na.x as f32 - ox, na.y as f32 - oy);
            pb.line_to(nb.x as f32 - ox, nb.y as f32 - oy);
            if let Some(p) = pb.finish() {
                pm.stroke_path(&p, &edge_paint, &edge_stroke, Transform::identity(), None);
            }
        }
    }

    // 2. Bright emerald Dijkstra route line
    if scan.route.len() >= 2 {
        let mut pb = PathBuilder::new();
        let mut started = false;
        for &nid in &scan.route {
            if let Some(n) = scan.nodes.get(nid) {
                let px = n.x as f32 - ox;
                let py = n.y as f32 - oy;
                if !started {
                    pb.move_to(px, py);
                    started = true;
                } else {
                    pb.line_to(px, py);
                }
            }
        }
        if let Some(p) = pb.finish() {
            let mut glow = Paint::default();
            glow.set_color(Color::from_rgba8(16, 185, 129, 95));
            glow.anti_alias = true;
            pm.stroke_path(&p, &glow, &Stroke { width: 7.0, ..Default::default() }, Transform::identity(), None);

            let mut route_paint = Paint::default();
            route_paint.set_color(Color::from_rgba8(52, 211, 153, 235));
            route_paint.anti_alias = true;
            pm.stroke_path(&p, &route_paint, &Stroke { width: 3.0, ..Default::default() }, Transform::identity(), None);
        }
    }

    let final_target_id = scan.route.last().copied();
    let fb = fonts();

    // 3. Semi-transparent rings around every detected node (drawn at 1.28*r outside the detector annulus!)
    for n in &scan.nodes {
        let nx = n.x as f32 - ox;
        let ny = n.y as f32 - oy;
        let is_chosen = scan.chosen_id == Some(n.id);
        let is_final_target = final_target_id == Some(n.id) && n.id != 0;
        let ring_r = n.radius as f32 * if is_chosen || is_final_target { 1.32 } else { 1.26 };

        let (col, width) = if is_chosen || is_final_target {
            (Color::from_rgba8(16, 220, 140, 235), 3.6)
        } else {
            match n.state {
                BwNodeState::Center | BwNodeState::Prestige => (Color::from_rgba8(129, 140, 248, 200), 2.6),
                BwNodeState::Available => (Color::from_rgba8(250, 204, 21, 215), 2.6),
                BwNodeState::Purchased => (Color::from_rgba8(239, 68, 68, 130), 1.8),
                BwNodeState::Locked => (Color::from_rgba8(148, 163, 184, 125), 1.6),
            }
        };

        if let Some(circle) = PathBuilder::from_circle(nx, ny, ring_r) {
            let mut paint = Paint::default();
            paint.set_color(col);
            paint.anti_alias = true;
            pm.stroke_path(&circle, &paint, &Stroke { width, ..Default::default() }, Transform::identity(), None);
        }

        // Small tag under target or identified priority node (pure ASCII/Cyrillic so Poppins never renders □)
        if is_chosen || is_final_target {
            let lbl = if is_chosen && !n.icon_name.is_empty() {
                format!(">> {}", n.icon_name)
            } else if is_chosen {
                ">> NEXT".to_string()
            } else if !n.icon_name.is_empty() {
                format!("GOAL: {}", n.icon_name)
            } else {
                "GOAL".to_string()
            };
            let lw = (lbl.chars().count() as f32 * 6.8 + 14.0).clamp(58.0, 175.0);
            let lx = (nx - lw * 0.5).clamp(2.0, (bw as f32 - lw - 2.0).max(2.0));
            let ly = (ny + ring_r + 3.0).clamp(2.0, (bh as f32 - 20.0).max(2.0));
            fill_round_rect(&mut pm, lx, ly, lw, 18.0, 4.0, [14, 18, 26, 220]);
            stroke_round_rect(&mut pm, lx, ly, lw, 18.0, 4.0, 1.0, [16, 185, 129, 240]);
            draw_text(&mut pm, &fb.ui_bold, &lbl, lx + 4.0, ly + 3.0, lw - 8.0, 10.5, [240, 253, 244, 255], TextAlign::Center, false);
        }
    }

    // 4. Compact header banner at top of preview box
    let avail_cnt = scan.nodes.iter().filter(|n| n.state == BwNodeState::Available).count();
    let identified = scan.nodes.iter().filter(|n| n.icon_id.is_some() || n.is_perk).count();
    let reason = crate::i18n::localize_status(&scan.reason, lang);
    let header = if lang.is_en() {
        format!("Nodes {} · Available {} · Matched {}{}", scan.nodes.len(), avail_cnt, identified,
            if reason.is_empty() { String::new() } else { format!(" · {}", reason) })
    } else {
        format!("Узлов {} · Доступно {} · Опознано {}{}", scan.nodes.len(), avail_cnt, identified,
            if reason.is_empty() { String::new() } else { format!(" · {}", reason) })
    };
    let bar_w = (bw as f32 - 8.0).min(520.0).max(220.0);
    let bar_x = ((bw as f32 - bar_w) * 0.5).max(4.0);
    fill_round_rect(&mut pm, bar_x, 4.0, bar_w, 24.0, 6.0, [14, 16, 22, 228]);
    stroke_round_rect(&mut pm, bar_x, 4.0, bar_w, 24.0, 6.0, 1.0, [52, 211, 153, 210]);
    draw_text(&mut pm, &fb.ui_bold, &header, bar_x + 8.0, 9.0, bar_w - 16.0, 11.5, [235, 245, 248, 255], TextAlign::Center, false);

    Some((pm, win_x + min_x, win_y + min_y))
}

#[cfg(test)]
mod controller_tests {
    use super::*;
    use std::sync::mpsc::channel;

    #[test]
    fn cursor_rests_at_the_right_edge_of_the_game_client() {
        for (x, y, width, height) in [(0, 0, 1920, 1080), (-2560, 120, 2560, 1440), (100, 50, 800, 600)] {
            let window = WindowRect { hwnd: 0, pid: 0, x, y, width, height };
            let (rest_x, rest_y) = bloodweb_cursor_rest(window);
            assert!((3..=12).contains(&(x + width - rest_x)));
            assert_eq!(rest_y, y + height / 2);
        }
    }

    #[test]
    fn center_confirmation_rejects_a_changed_priority_even_if_node_count_is_unchanged() {
        let mut cfg = Config::default();
        cfg.bw_role = "survivor".into();
        cfg.bw_priorities_by_char.insert(cfg.char_key(), vec!["marked".into()]);
        let target = BwNode {
            id: 1, x: 180, y: 160, radius: 28, ring: 1, state: BwNodeState::Available,
            icon_id: None, icon_name: String::new(), icon_score: 0.0, rarity: "blue".into(),
            is_perk: false, is_event: false, gold_score: 1.0, red_score: 0.0,
        };
        let first = BwScanSummary {
            center: Some((100, 120, 40)), nodes: vec![target], edges: vec![],
            chosen_id: None, route: vec![], reason: String::new(),
        };
        let mut second = first.clone();
        second.nodes[0].x += 3;
        assert!(same_bloodweb_nodes(&first, &second));
        assert!(!is_preferred_target(&second.nodes[0], &cfg));
        second.nodes[0].icon_id = Some("marked".into());
        assert!(is_preferred_target(&second.nodes[0], &cfg));
        assert!(!same_bloodweb_nodes(&first, &second));
    }

    #[test]
    fn restart_waits_for_stopping_worker_and_keeps_its_cancel_flag_set() {
        let mut controller = BloodwebController::new();
        let old_stop = Arc::clone(&controller.stop_flag);
        let old_status = Arc::clone(&controller.status);
        let (finish, wait) = channel();
        controller.worker = Some(std::thread::spawn(move || {
            wait.recv().unwrap();
            assert!(old_stop.load(Ordering::Acquire));
            old_status.lock().unwrap().status_text = "old worker finished".into();
        }));
        controller.stop("first stop");
        let root = Path::new(env!("CARGO_MANIFEST_DIR"));
        controller.start(Arc::new(Config::default), Arc::new(IconCatalog::load(root)), Arc::new(BloodwebDetector::load(root)));
        assert!(controller.is_running());
        controller.stop("second stop");
        finish.send(()).unwrap();
        controller.worker.take().unwrap().join().unwrap();
        assert_eq!(controller.status.lock().unwrap().status_text, "second stop");
    }

    #[test]
    fn purchase_requires_a_visible_purchased_ring() {
        let target = BwNode {
            id: 1, x: 32, y: 32, radius: 10, ring: 1, state: BwNodeState::Available,
            icon_id: None, icon_name: String::new(), icon_score: 0.0, rarity: String::new(),
            is_perk: false, is_event: false, gold_score: 1.0, red_score: 0.0,
        };
        assert!(!BloodwebDetector::purchase_confirmed(&Frame::empty(), &target));
        let mut frame = Frame::from_bgra(64, 64, vec![0; 64 * 64 * 4]);
        assert!(!BloodwebDetector::purchase_confirmed(&frame, &target));
        let raw = frame.bgra_mut();
        for y in 0..64_i32 {
            for x in 0..64_i32 {
                let d = ((x - target.x).pow(2) + (y - target.y).pow(2)) as f32;
                if (81.0..=121.0).contains(&d) {
                    raw[((y * 64 + x) * 4 + 2) as usize] = 220;
                }
            }
        }
        assert!(BloodwebDetector::purchase_confirmed(&frame, &target));
    }

    #[test]
    fn reshade_vibrant_gold_ring_and_4k_ridge_support() {
        // Test BOTH small 720p/70%-scale radius (r=22) and large 4K radius (r=76) with high-saturation ReShade gold!
        for r in [22i32, 36, 76] {
            let side = (r * 4) as u32;
            let cx = (side / 2) as i32;
            let cy = (side / 2) as i32;
            let mut bgra = vec![24u8; (side * side * 4) as usize];
            for y in 0..side as i32 {
                for x in 0..side as i32 {
                    let dist = (((x - cx).pow(2) + (y - cy).pow(2)) as f32).sqrt();
                    let band = (r as f32 * 0.045).max(1.5);
                    if (dist - r as f32).abs() <= band {
                        // Vibrant ReShade gold: BGR=(20, 185, 228) -> HSV S≈233 (> old 180 cap!), H≈23, V=228
                        let idx = ((y as u32 * side + x as u32) * 4) as usize;
                        bgra[idx] = 20;
                        bgra[idx + 1] = 185;
                        bgra[idx + 2] = 228;
                        bgra[idx + 3] = 255;
                    }
                }
            }
            let frame = Frame::from_bgra(side, side, bgra);
            let (red, gold) = BloodwebDetector::ring_fractions(&frame, cx, cy, r);
            assert_eq!(
                node_ring_state(red, gold),
                BwNodeState::Available,
                "ReShade vibrant gold ring must confirm as Available at r={r} (red={red:.2}, gold={gold:.2})"
            );
        }
    }

    #[test]
    fn yellow_rarity_is_compatible_with_green_and_brown_catalog_and_near_cursor_tolerates_dpi() {
        assert!(rarities_compatible("yellow", "green"));
        assert!(rarities_compatible("yellow", "brown"));
        assert!(rarities_compatible("purple", "purple"));
        assert!(!rarities_compatible("purple", "green"));

        assert!(near_cursor(Some((102, 198)), (100, 200), 6));
        assert!(!near_cursor(Some((112, 200)), (100, 200), 6));
        assert!(!near_cursor(None, (100, 200), 6));
    }

    #[test]
    fn purchase_ring_complete_rejects_partial_hold_arc_and_accepts_full_ring() {
        let side = 160u32;
        let cx = 80i32;
        let cy = 80i32;
        let r = 34i32;

        // 1. Simulate DBD's 62.5% clockwise hold-progress arc (225 deg crimson + 135 deg remaining gold).
        let mut bgra = vec![22u8; (side * side * 4) as usize];
        for y in 0..side as i32 {
            for x in 0..side as i32 {
                let dx = (x - cx) as f32;
                let dy = (y - cy) as f32;
                let dist = (dx * dx + dy * dy).sqrt();
                if (dist - r as f32).abs() <= 2.2 {
                    let ang = dy.atan2(dx).rem_euclid(std::f32::consts::TAU);
                    let idx = ((y as u32 * side + x as u32) * 4) as usize;
                    if ang <= std::f32::consts::TAU * 0.625 {
                        // Crimson progress arc
                        bgra[idx] = 16;
                        bgra[idx + 1] = 20;
                        bgra[idx + 2] = 220;
                    } else {
                        // Remaining unpurchased gold arc
                        bgra[idx] = 25;
                        bgra[idx + 1] = 185;
                        bgra[idx + 2] = 228;
                    }
                    bgra[idx + 3] = 255;
                }
            }
        }
        let partial = Frame::from_bgra(side, side, bgra);
        assert!(
            !BloodwebDetector::purchase_ring_complete_roi(&partial, cx, cy, r),
            "62.5% red hold-progress arc must NEVER trigger mid-hold early LMB release"
        );

        // 2. Complete 360-degree crimson ring -> MUST confirm immediately!
        let mut full_bgra = vec![22u8; (side * side * 4) as usize];
        for y in 0..side as i32 {
            for x in 0..side as i32 {
                let dist = (((x - cx).pow(2) + (y - cy).pow(2)) as f32).sqrt();
                if (dist - r as f32).abs() <= 2.2 {
                    let idx = ((y as u32 * side + x as u32) * 4) as usize;
                    full_bgra[idx] = 16;
                    full_bgra[idx + 1] = 20;
                    full_bgra[idx + 2] = 220;
                    full_bgra[idx + 3] = 255;
                }
            }
        }
        let complete = Frame::from_bgra(side, side, full_bgra);
        assert!(
            BloodwebDetector::purchase_ring_complete_roi(&complete, cx, cy, r),
            "complete 360-degree crimson ring must confirm"
        );
    }

    #[test]
    fn outlined_badge_detects_tier1_perk_addon_and_rejects_bright_background() {
        let side = 180u32;
        let cx = 90i32;
        let cy = 90i32;
        let base_r = 40i32;
        let paint_px = |buf: &mut [u8], col: i32, row: i32, bgr: (u8, u8, u8)| {
            let px = (cx + col + 6) as u32;
            let py = (cy + row - 35) as u32;
            let idx = ((py * side + px) * 4) as usize;
            buf[idx] = bgr.0;
            buf[idx + 1] = bgr.1;
            buf[idx + 2] = bgr.2;
            buf[idx + 3] = 255;
        };

        // Case A: Tier-I single vertical tick on dark backing -> NodeBadge::PerkTier
        let mut tier1 = vec![16u8; (side * side * 4) as usize];
        for r in 9..=18 {
            for c in 11..=13 {
                paint_px(&mut tier1, c, r, (240, 240, 240));
            }
        }
        assert_eq!(
            outlined_node_badge(&Frame::from_bgra(side, side, tier1), cx, cy, base_r),
            NodeBadge::PerkTier,
            "Tier-I single vertical tick must be detected as PerkTier"
        );

        // Case B: Tier-II two vertical ticks -> NodeBadge::PerkTier
        let mut tier2 = vec![16u8; (side * side * 4) as usize];
        for r in 9..=18 {
            for c in [8, 9, 10, 14, 15, 16] {
                paint_px(&mut tier2, c, r, (240, 240, 240));
            }
        }
        assert_eq!(
            outlined_node_badge(&Frame::from_bgra(side, side, tier2), cx, cy, base_r),
            NodeBadge::PerkTier
        );

        // Case C: Bright lobby background behind an Offering -> MUST be NodeBadge::None
        let bright = vec![215u8; (side * side * 4) as usize];
        assert_eq!(
            outlined_node_badge(&Frame::from_bgra(side, side, bright), cx, cy, base_r),
            NodeBadge::None,
            "bright lobby background must never falsely trigger AddOn badge"
        );

        // Case D: Valid Add-on '+' badge on dark backing -> NodeBadge::AddOn
        let mut addon = vec![16u8; (side * side * 4) as usize];
        for r in 9..=20 {
            for c in 11..=14 {
                paint_px(&mut addon, c, r, (240, 240, 240));
            }
        }
        for r in 13..=16 {
            for c in 7..=18 {
                paint_px(&mut addon, c, r, (240, 240, 240));
            }
        }
        assert_eq!(
            outlined_node_badge(&Frame::from_bgra(side, side, addon), cx, cy, base_r),
            NodeBadge::AddOn
        );
    }

    #[test]
    fn reshade_dark_brown_tile_is_not_classified_as_event() {
        let make_node = |bg_bgr: (u8, u8, u8)| -> Frame {
            let side = 120u32;
            let cx = 60i32;
            let cy = 60i32;
            let mut bgra = vec![0u8; (side * side * 4) as usize];
            for y in 0..side as i32 {
                for x in 0..side as i32 {
                    let idx = ((y as u32 * side + x as u32) * 4) as usize;
                    let on_cross = ((x - cx).abs() <= 3 && (y - cy).abs() <= 14)
                        || ((y - cy).abs() <= 3 && (x - cx).abs() <= 14);
                    let (b, g, r) = if on_cross { (245, 245, 245) } else { bg_bgr };
                    bgra[idx] = b;
                    bgra[idx + 1] = g;
                    bgra[idx + 2] = r;
                    bgra[idx + 3] = 255;
                }
            }
            Frame::from_bgra(side, side, bgra)
        };

        // ReShade-saturated dark brown common tile (H≈16, S≈201, V=85 < 105 floor)
        let dark_brown = make_node((18, 52, 85));
        let (_, _, rar_b, ev_b) = extract_node_glyph(&dark_brown, 60, 60, 34, 0.74)
            .expect("extracts brown glyph");
        assert!(!ev_b, "dark brown tile under ReShade must NOT classify as is_event");
        assert_eq!(rar_b, "brown");

        // Bright orange-gold Event tile (H≈17, S≈229, V=195 >= 105)
        let bright_event = make_node((20, 118, 195));
        let (_, _, rar_e, ev_e) = extract_node_glyph(&bright_event, 60, 60, 34, 0.74)
            .expect("extracts event glyph");
        assert!(ev_e, "bright orange event tile must classify as is_event");
        assert_eq!(rar_e, "event");
    }

    #[test]
    fn weighted_dijkstra_prefers_cheap_equal_hop_path_unlinked_and_perk_rarity_order() {
        let mk_node = |id, x, y, state, rarity: &str, icon: Option<&str>, is_perk, is_event| BwNode {
            id, x, y, radius: 34, ring: 1, state,
            icon_id: icon.map(str::to_string),
            icon_name: icon.unwrap_or("").to_string(),
            icon_score: if icon.is_some() { 0.95 } else { 0.0 },
            rarity: rarity.to_string(),
            is_perk, is_event,
            gold_score: if state == BwNodeState::Available { 1.0 } else { 0.0 },
            red_score: if matches!(state, BwNodeState::Center | BwNodeState::Purchased) { 1.0 } else { 0.0 },
        };

        // 1. Equal 2-hop diamond: Center(0) -> Pink(1) -> Priority(3) vs Center(0) -> Brown(2) -> Priority(3)
        let scan_diamond = BwScanSummary {
            center: Some((500, 500, 40)),
            nodes: vec![
                mk_node(0, 500, 500, BwNodeState::Center, "center", None, false, false),
                mk_node(1, 400, 400, BwNodeState::Available, "pink", None, false, false),
                mk_node(2, 600, 400, BwNodeState::Available, "brown", None, false, false),
                mk_node(3, 500, 280, BwNodeState::Locked, "purple", Some("target_item"), false, false),
            ],
            edges: vec![(0, 1), (0, 2), (1, 3), (2, 3)],
            chosen_id: None, route: vec![], reason: String::new(),
        };
        let mut cfg = Config::default();
        cfg.bw_role = "survivor".into();
        cfg.bw_priority_mode = 0;
        cfg.bw_use_center_node = false;
        cfg.bw_priorities_by_char.insert(cfg.char_key(), vec!["target_item".into()]);
        let (step, route, _) = choose_next_node(&scan_diamond, &cfg, &HashSet::new()).unwrap();
        assert_eq!(step, 2, "weighted Dijkstra must prefer cheaper Brown intermediate over Pink on equal hops");
        assert_eq!(route, vec![0, 2, 3]);

        // 2. Unlinked Available event node (no edge to 0) must beat a 2-hop Locked event node!
        let scan_unlinked = BwScanSummary {
            center: Some((500, 500, 40)),
            nodes: vec![
                mk_node(0, 500, 500, BwNodeState::Center, "center", None, false, false),
                mk_node(1, 400, 400, BwNodeState::Available, "brown", None, false, false),
                mk_node(2, 320, 300, BwNodeState::Locked, "event", None, false, true),
                mk_node(3, 620, 400, BwNodeState::Available, "event", None, false, true),
            ],
            edges: vec![(0, 1), (1, 2)], // node 3 is directly Available but its edge to 0 was occluded
            chosen_id: None, route: vec![], reason: String::new(),
        };
        let mut cfg_ev = Config::default();
        cfg_ev.bw_role = "survivor".into();
        cfg_ev.bw_prefer_events = true;
        cfg_ev.bw_prefer_any_perk = false;
        cfg_ev.bw_use_center_node = false;
        let (ev_step, _, _) = choose_next_node(&scan_unlinked, &cfg_ev, &HashSet::new()).unwrap();
        assert_eq!(ev_step, 3, "directly Available unlinked event node must beat a 2-hop Locked event node");

        // 3. Fallback `bw_rarity_order` with "perk" first must select an Available perk node!
        let scan_perk_fb = BwScanSummary {
            center: Some((500, 500, 40)),
            nodes: vec![
                mk_node(0, 500, 500, BwNodeState::Center, "center", None, false, false),
                mk_node(1, 400, 400, BwNodeState::Available, "brown", None, false, false),
                mk_node(2, 600, 400, BwNodeState::Available, "purple", None, true, false),
            ],
            edges: vec![(0, 1), (0, 2)],
            chosen_id: None, route: vec![], reason: String::new(),
        };
        let mut cfg_fb = Config::default();
        cfg_fb.bw_role = "survivor".into();
        cfg_fb.bw_priority_mode = 0;
        cfg_fb.bw_use_center_node = false;
        cfg_fb.bw_prefer_any_perk = false;
        cfg_fb.bw_prefer_events = false;
        cfg_fb.bw_rarity_order = vec!["perk".into(), "brown".into(), "purple".into()];
        let (fb_step, _, _) = choose_next_node(&scan_perk_fb, &cfg_fb, &HashSet::new()).unwrap();
        assert_eq!(fb_step, 2, "bw_rarity_order containing 'perk' must select the Available perk node");
    }

    #[test]
    fn center_autobuy_safe_match_ignores_filler_flicker_and_rejects_priority_change() {
        let mut cfg = Config::default();
        cfg.bw_role = "survivor".into();
        cfg.bw_prefer_events = true;
        cfg.bw_prefer_any_perk = false;
        cfg.bw_priorities_by_char.insert(cfg.char_key(), vec!["marked".into()]);

        let filler = BwNode {
            id: 1, x: 180, y: 160, radius: 28, ring: 1, state: BwNodeState::Available,
            icon_id: None, icon_name: String::new(), icon_score: 0.0, rarity: "brown".into(),
            is_perk: false, is_event: false, gold_score: 1.0, red_score: 0.0,
        };
        let first = BwScanSummary {
            center: Some((100, 120, 40)), nodes: vec![filler], edges: vec![],
            chosen_id: None, route: vec![], reason: String::new(),
        };

        // Irrelevant filler icon_id flickering across 0.72 must NOT block Center Auto-Buy
        let mut flicker = first.clone();
        flicker.nodes[0].icon_id = Some("bandages".into());
        assert!(center_autobuy_safe_match(&first, &flicker, &cfg));

        // Priority item appearing on second scan MUST block Center Auto-Buy
        let mut prio = first.clone();
        prio.nodes[0].icon_id = Some("marked".into());
        assert!(!center_autobuy_safe_match(&first, &prio, &cfg));

        // Event flag appearing when bw_prefer_events=true MUST block Center Auto-Buy
        let mut ev = first.clone();
        ev.nodes[0].is_event = true;
        assert!(!center_autobuy_safe_match(&first, &ev, &cfg));

        // Node state change MUST block Center Auto-Buy
        let mut st = first.clone();
        st.nodes[0].state = BwNodeState::Locked;
        assert!(!center_autobuy_safe_match(&first, &st, &cfg));
    }

    #[test]
    fn refresh_cached_web_states_updates_purchases_and_prunes_entity_nodes() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR"));
        let path = root.join("tests/fixtures/bloodweb/10_3_0_level14.png");
        let mut img = image::open(path).unwrap().into_rgba8();
        let (w, h) = img.dimensions();
        for p in img.pixels_mut() {
            p.0.swap(0, 2);
        }
        let mut frame = Frame::from_bgra(w, h, img.into_raw());
        let detector = BloodwebDetector::load(root);
        let catalog = IconCatalog::load(root);

        let (initial, layout) = detector.scan_with_layout_hint(&frame, &catalog, "survivor", "", None, None, 100);
        assert!(initial.center.is_some());
        let avail_node = initial.nodes.iter().find(|n| n.state == BwNodeState::Available).unwrap().clone();
        let locked_node = initial.nodes.iter().find(|n| n.state == BwNodeState::Locked).unwrap().clone();

        // 1. Paint one Available node as Purchased (crimson ring) and one Locked node as Entity-consumed (thick pitch-black rim)
        {
            let raw = frame.bgra_mut();
            for y in (avail_node.y - 46).max(0)..=(avail_node.y + 46).min(h as i32 - 1) {
                for x in (avail_node.x - 46).max(0)..=(avail_node.x + 46).min(w as i32 - 1) {
                    let d = (((x - avail_node.x).pow(2) + (y - avail_node.y).pow(2)) as f32).sqrt();
                    let idx = ((y as u32 * w + x as u32) * 4) as usize;
                    if (d - avail_node.radius as f32).abs() <= 4.0 {
                        raw[idx] = 16;
                        raw[idx + 1] = 18;
                        raw[idx + 2] = 220;
                    }
                }
            }
            for y in (locked_node.y - 48).max(0)..=(locked_node.y + 48).min(h as i32 - 1) {
                for x in (locked_node.x - 48).max(0)..=(locked_node.x + 48).min(w as i32 - 1) {
                    let d = (((x - locked_node.x).pow(2) + (y - locked_node.y).pow(2)) as f32).sqrt();
                    if d >= locked_node.radius as f32 * 0.78 && d <= locked_node.radius as f32 * 1.15 {
                        let idx = ((y as u32 * w + x as u32) * 4) as usize;
                        raw[idx] = 6;
                        raw[idx + 1] = 6;
                        raw[idx + 2] = 6;
                    }
                }
            }
        }

        let refreshed = detector
            .refresh_cached_web_states(&frame, &initial, layout, 100)
            .expect("cached level refresh succeeds while center & available nodes remain");
        let after_avail = refreshed.nodes.iter().find(|n| (n.x - avail_node.x).abs() <= 4 && (n.y - avail_node.y).abs() <= 4)
            .expect("purchased node stays in graph");
        assert_eq!(after_avail.state, BwNodeState::Purchased, "newly purchased node must transition to Purchased");
        assert!(
            !refreshed.nodes.iter().any(|n| (n.x - locked_node.x).abs() <= 4 && (n.y - locked_node.y).abs() <= 4),
            "Entity-consumed thick-black-rim node must be pruned from cached web"
        );
        assert_eq!(refreshed.nodes.len(), initial.nodes.len() - 1);

        // 2. Wiping center emblem forces full rescan (returns None)
        let (cx, cy, cr) = initial.center.unwrap();
        {
            let raw = frame.bgra_mut();
            for y in (cy - cr).max(0)..=(cy + cr).min(h as i32 - 1) {
                for x in (cx - cr).max(0)..=(cx + cr).min(w as i32 - 1) {
                    let idx = ((y as u32 * w + x as u32) * 4) as usize;
                    raw[idx] = 10;
                    raw[idx + 1] = 10;
                    raw[idx + 2] = 10;
                }
            }
        }
        assert!(
            detector.refresh_cached_web_states(&frame, &initial, layout, 100).is_none(),
            "missing center must invalidate level cache and trigger full rescan"
        );
    }

    #[test]
    fn non_100_ui_scale_killer_catalog_and_4k_prestige_confirm() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR"));
        let detector = BloodwebDetector::load(root);
        let catalog = IconCatalog::load(root);

        // 1. 80% UI scale Bloodweb inside a 1920x1080 frame
        let path14 = root.join("tests/fixtures/bloodweb/10_3_0_level14.png");
        let mut img14 = image::open(path14).unwrap().into_rgba8();
        let (w14, h14) = img14.dimensions();
        for p in img14.pixels_mut() {
            p.0.swap(0, 2);
        }
        let f1080 = Frame::from_bgra(w14, h14, img14.into_raw());
        let sw = (w14 as f32 * 0.80).round() as u32;
        let sh = (h14 as f32 * 0.80).round() as u32;
        let shrunk = resize_bgra(&f1080, sw, sh);
        let mut canvas = vec![14u8; (w14 * h14 * 4) as usize];
        // Anchor scaled Bloodweb around the normal 1080p pane center (680, 530)
        let ox = 680 - (680.0 * 0.80f32).round() as i32;
        let oy = 530 - (530.0 * 0.80f32).round() as i32;
        for y in 0..sh {
            let dy = y as i32 + oy;
            if dy < 0 || dy >= h14 as i32 { continue; }
            for x in 0..sw {
                let dx = x as i32 + ox;
                if dx < 0 || dx >= w14 as i32 { continue; }
                let (b, g, r) = shrunk.pixel_bgr(x, y);
                let idx = ((dy as u32 * w14 + dx as u32) * 4) as usize;
                canvas[idx] = b;
                canvas[idx + 1] = g;
                canvas[idx + 2] = r;
                canvas[idx + 3] = 255;
            }
        }
        let frame_80 = Frame::from_bgra(w14, h14, canvas);
        let scan_80 = detector.scan_with_ui_scale(&frame_80, &catalog, "survivor", "", None, 80);
        let (cx80, cy80, r80) = scan_80.center.expect("must detect Bloodweb center at 80% UI scale");
        assert!((cx80 - 680).abs() <= 10 && (cy80 - 530).abs() <= 10, "80% center ({cx80},{cy80})");
        assert!((28..=36).contains(&r80), "80% center radius should be ~32, got {r80}");
        assert!(scan_80.nodes.len() >= 9, "80% UI scale scan should detect nodes, got {}", scan_80.nodes.len());
        assert!(scan_80.nodes.iter().any(|n| n.state == BwNodeState::Available), "80% UI scale must detect Available nodes");

        // 2. Killer Bloodweb catalog + scan path (verifies Killer add-ons & offerings pipeline)
        assert!(!catalog.killers.is_empty());
        let killer = catalog.killers.iter()
            .find(|k| k.to_lowercase().contains("blight"))
            .cloned()
            .unwrap_or_else(|| catalog.killers[0].clone());
        let killer_feats = catalog.prepare_features("killer", &killer);
        assert!(killer_feats.len() >= 25, "killer catalog for {killer} should have add-ons + offerings, got {}", killer_feats.len());
        let killer_scan = detector.scan(&f1080, &catalog, "killer", &killer, None);
        assert!(killer_scan.center.is_some() && killer_scan.nodes.len() >= 10);

        // 3. 4K (3840x2160) Prestige confirmation via confirm_prestige_normalized
        let path_p = root.join("tests/fixtures/bloodweb/native_ready.png");
        let mut img_p = image::open(path_p).unwrap().into_rgba8();
        let (wp, hp) = img_p.dimensions();
        for p in img_p.pixels_mut() {
            p.0.swap(0, 2);
        }
        let frame_p_1080 = Frame::from_bgra(wp, hp, img_p.into_raw());
        let frame_p_4k = resize_bgra(&frame_p_1080, 3840, 2160);
        let scan_4k = detector.scan(&frame_p_4k, &catalog, "survivor", "", None);
        let c4k = scan_4k.center.expect("must detect 4K Prestige center");
        assert_eq!(scan_4k.nodes.first().map(|n| n.state), Some(BwNodeState::Prestige));
        assert!(
            detector.confirm_prestige_normalized(&frame_p_4k, c4k),
            "confirm_prestige_normalized must confirm 4K Prestige center"
        );
        let blank_4k = Frame::from_bgra(3840, 2160, vec![12u8; 3840 * 2160 * 4]);
        assert!(!detector.confirm_prestige_normalized(&blank_4k, c4k));
    }

    #[test]
    fn pyramid_missing_center_scan_is_fast_and_settle_ignores_filler_flicker() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR"));
        let detector = BloodwebDetector::load(root);
        let catalog = IconCatalog::load(root);

        // 1. Missing-center 1080p frame (level-up animation / non-Bloodweb lobby):
        //    With 2x coarse-to-fine pyramid + integral image + 8-lane NCC, scanning ALL 34 templates
        //    must take milliseconds instead of 8-10 seconds!
        let mut raw = vec![0u8; 1920 * 1080 * 4];
        for (i, px) in raw.chunks_exact_mut(4).enumerate() {
            let v = ((i * 37) % 180) as u8;
            px[0] = v;
            px[1] = v.wrapping_add(11);
            px[2] = v.wrapping_add(23);
            px[3] = 255;
        }
        let noisy_1080 = Frame::from_bgra(1920, 1080, raw);
        let t0 = Instant::now();
        let miss = detector.scan(&noisy_1080, &catalog, "survivor", "", None);
        let elapsed_ms = t0.elapsed().as_millis();
        assert!(miss.center.is_none());
        let max_ms = if cfg!(debug_assertions) { 3000 } else { 1200 };
        assert!(
            elapsed_ms <= max_ms,
            "missing-center 1080p scan took {elapsed_ms}ms (limit {max_ms}ms)"
        );

        // 2. `new_level_settled_match` ignores irrelevant filler flicker while rejecting priority changes!
        let mut cfg = Config::default();
        cfg.bw_priorities_by_char.insert(cfg.char_key(), vec!["prio_cake".into()]);
        let mk_node = |id, x, y, icon_id: Option<&str>| BwNode {
            id,
            x,
            y,
            radius: 34,
            ring: 1,
            state: BwNodeState::Available,
            icon_id: icon_id.map(str::to_string),
            icon_name: String::new(),
            icon_score: 0.8,
            rarity: "brown".into(),
            is_event: false,
            is_perk: false,
            gold_score: 1.0,
            red_score: 0.0,
        };
        let a = BwScanSummary {
            center: Some((680, 530, 40)),
            nodes: vec![mk_node(0, 680, 530, None), mk_node(1, 780, 530, Some("filler_a"))],
            edges: vec![(0, 1)],
            chosen_id: None,
            route: Vec::new(),
            reason: String::new(),
        };
        let mut b_filler_flicker = a.clone();
        b_filler_flicker.nodes[1].icon_id = None;
        assert!(
            new_level_settled_match(&a, &b_filler_flicker, &cfg),
            "irrelevant filler icon flicker must not stall new-level settlement"
        );
        let mut b_prio_changed = a.clone();
        b_prio_changed.nodes[1].icon_id = Some("prio_cake".into());
        assert!(
            !new_level_settled_match(&a, &b_prio_changed, &cfg),
            "priority item appearing must require another settle frame"
        );
    }

    #[test]
    fn catalog_glyph_extraction_covers_all_items_and_level45_chroma_suppressed_nodes() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR"));
        let catalog = IconCatalog::load(root);
        let detector = BloodwebDetector::load(root);

        // 1. Every single catalog icon (including low-contrast transparent icons like Cracked Turtle Egg,
        //    Bloody Party Streamers, Gel Dressings) MUST extract a valid glyph feature!
        let mut missing = Vec::new();
        for item in &catalog.items {
            let p = root.join(&item.image);
            if let Ok(img) = image::open(&p) {
                if extract_glyph_from_rgba(&img.to_rgba8()).is_none() {
                    missing.push(item.name.clone());
                }
            }
        }
        assert!(
            missing.is_empty(),
            "All catalog icons must extract valid glyph features; missing: {:?}",
            missing
        );

        // 2. Real 10.3.0 Level 45 screenshot: previously missed green/blue/pink gradient nodes
        //    Focus Lens (841, 386) and Braided Bauble (846, 685) MUST now be recognized!
        let path45 = root.join("tests/fixtures/bloodweb/10_3_0_level45.png");
        let mut img45 = image::open(path45).unwrap().into_rgba8();
        let (w45, h45) = img45.dimensions();
        for p in img45.pixels_mut() {
            p.0.swap(0, 2);
        }
        let f45 = Frame::from_bgra(w45, h45, img45.into_raw());
        let scan45 = detector.scan(&f45, &catalog, "survivor", "", None);
        let focus = scan45
            .nodes
            .iter()
            .find(|n| (n.x - 841).abs() <= 10 && (n.y - 386).abs() <= 10)
            .expect("Focus Lens node at (841, 386)");
        assert!(
            focus.icon_id.is_some() && focus.icon_name.to_lowercase().contains("focus lens"),
            "Focus Lens at (841, 386) must be recognized after chroma suppression, got {:?} ({})",
            focus.icon_id,
            focus.icon_name
        );
        let bauble = scan45
            .nodes
            .iter()
            .find(|n| (n.x - 846).abs() <= 10 && (n.y - 685).abs() <= 10)
            .expect("Braided Bauble node at (846, 685)");
        assert!(
            bauble.icon_id.is_some() && bauble.icon_name.to_lowercase().contains("braided bauble"),
            "Braided Bauble at (846, 685) must be recognized after chroma suppression, got {:?} ({})",
            bauble.icon_id,
            bauble.icon_name
        );
    }

    #[test]
    fn outlined_badge_never_falsely_marks_offerings_or_medkits_as_addon() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR"));
        let catalog = IconCatalog::load(root);
        let side = 140u32;
        let cx = 70i32;
        let cy = 70i32;
        let base_r = 40i32;

        // Composite real catalog offerings/items onto a dark Bloodweb tile + bright gold Available ring
        // and confirm outlined_node_badge NEVER falsely returns AddOn!
        let targets = [
            "Survivor Pudding",
            "Memento Mori",
            "Bloody Party Streamers",
            "Ranger Med-Kit",
            "Escape! Cake",
            "Jigsaw Piece",
        ];
        let mut tested = 0usize;
        for item in &catalog.items {
            if !targets.iter().any(|t| item.name.contains(t)) {
                continue;
            }
            let p = root.join(&item.image);
            let Ok(img) = image::open(&p) else { continue };
            let resized = image::imageops::resize(&img.to_rgba8(), 68, 68, image::imageops::FilterType::Triangle);
            let mut buf = vec![18u8; (side * side * 4) as usize];
            // Draw gold Available ring around r = 34..39
            for y in 0..side as i32 {
                for x in 0..side as i32 {
                    let dx = (x - cx) as f32;
                    let dy = (y - cy) as f32;
                    let r = (dx * dx + dy * dy).sqrt();
                    let off = ((y as u32 * side + x as u32) * 4) as usize;
                    if (34.0..=39.0).contains(&r) {
                        buf[off] = 65;
                        buf[off + 1] = 195;
                        buf[off + 2] = 242;
                        buf[off + 3] = 255;
                    }
                }
            }
            // Alpha-composite the offering/item icon centered at (cx, cy)
            for (ix, iy, px) in resized.enumerate_pixels() {
                let a = px[3] as f32 / 255.0;
                if a <= 0.05 { continue; }
                let x = (cx - 34 + ix as i32) as u32;
                let y = (cy - 34 + iy as i32) as u32;
                let off = ((y * side + x) * 4) as usize;
                buf[off] = (buf[off] as f32 * (1.0 - a) + px[2] as f32 * a) as u8;
                buf[off + 1] = (buf[off + 1] as f32 * (1.0 - a) + px[1] as f32 * a) as u8;
                buf[off + 2] = (buf[off + 2] as f32 * (1.0 - a) + px[0] as f32 * a) as u8;
                buf[off + 3] = 255;
            }
            let badge = outlined_node_badge(&Frame::from_bgra(side, side, buf), cx, cy, base_r);
            assert_ne!(
                badge,
                NodeBadge::AddOn,
                "Offering/item '{}' must NEVER falsely trigger NodeBadge::AddOn!",
                item.name
            );
            tested += 1;
        }
        assert!(tested >= 5, "expected to test at least 5 offerings/medkits, tested {tested}");
    }

    #[test]
    fn prestige_watchdog_and_russian_reward_modal_tokens_never_stop_prematurely() {
        // 1. Russian + English reward modal title & noisy "OK |" OCR tokens
        for title in [
            "РАЗБЛОКИРОВАНО",
            "ОБЩИЕ НАВЫКИ РАЗБЛОКИРОВАНЫ",
            "АМУЛЕТ РАЗБЛОКИРОВАН",
            "НАГРАДА РАЗБЛОКИРОВАНА",
            "ОТКРЫТО: ОКРОВАВЛЕННАЯ ОДЕЖДА",
            "ПРЕСТИЖ 1",
            "PERKS UNLOCKED",
            "CHARM UNLOCKED",
            "BLOOD-SOAKED OUTFIT",
        ] {
            assert!(is_reward_modal_title(title), "title '{title}' must be recognized as Prestige reward modal");
        }
        for tok in ["OK", "ОК", "OK |", "OK I", "OK 1", "OK l", "0K", "ПРОДОЛЖИТЬ", "ПРИНЯТЬ", "CONTINUE"] {
            assert!(is_reward_ok_token(tok), "button token '{tok}' must be recognized as reward OK button");
        }
        assert!(!is_reward_ok_token("BLOODWEB"));
        assert!(!is_reward_modal_title("МАГАЗИН"));

        // 2. Post-Prestige watchdog sequence:
        //    Level 50 -> 20 missing frames -> Prestige click -> 40 missing frames (12s) ->
        //    Reward modal OK click -> 30 missing frames (8s) -> Level 1 fade-in with 3 avail=0 frames ->
        //    Level 1 ready: MUST NEVER trip any stall limit!
        let mut wd = BwLoopWatchdog::default();
        let t0 = Instant::now();
        for _ in 0..20 {
            wd.missing_center_stalls += 1;
            assert!(!wd.missing_center_exceeded(t0 + Duration::from_secs(2)));
        }
        wd.on_prestige_clicked(t0 + Duration::from_secs(3));
        assert_eq!(wd.missing_center_stalls, 0);
        for i in 0..60 {
            wd.missing_center_stalls += 1;
            // Even past 55 missing frames, within 24s post-Prestige window it must keep waiting!
            assert!(
                !wd.missing_center_exceeded(t0 + Duration::from_secs(3) + Duration::from_millis(i * 200)),
                "post-Prestige animation wait must not stop at frame {i}"
            );
        }
        // First reward modal OK clicked -> resets counters and refreshes wait budget for possible 2nd modal!
        wd.on_reward_ok_clicked(t0 + Duration::from_secs(16));
        assert_eq!(wd.missing_center_stalls, 0);
        // Level 1 center fades in with 3 frames of avail_cnt == 0 before gold rings brighten:
        for _ in 0..3 {
            wd.on_center_seen(false, 0);
            wd.no_avail_stalls += 1;
            assert!(wd.no_avail_stalls < 40, "fresh Level 1 fade-in must not inherit prior missing-center count!");
        }
        // Level 1 ready!
        wd.on_center_seen(false, 5);
        wd.on_level_ready();
        assert_eq!(wd.no_avail_stalls, 0);
        assert!(wd.prestige_wait_since.is_none());
    }

    #[test]
    fn refresh_cached_web_rematches_locked_node_when_it_becomes_available() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR"));
        let detector = BloodwebDetector::load(root);
        let catalog = IconCatalog::load(root);
        let path = root.join("tests/fixtures/bloodweb/10_3_0_level14.png");
        let mut img = image::open(path).unwrap().into_rgba8();
        let (w, h) = img.dimensions();
        for p in img.pixels_mut() {
            p.0.swap(0, 2);
        }
        let frame = Frame::from_bgra(w, h, img.into_raw());
        let (mut cached, layout) = detector.scan_with_layout_hint(&frame, &catalog, "survivor", "", None, None, 100);
        // Simulate the purple Flashlight at (680, 643) starting as dimmed Locked with icon_id = None,
        // then transitioning to Available on the live frame!
        let fl_idx = cached
            .nodes
            .iter()
            .position(|n| (n.x - 680).abs() <= 8 && (n.y - 643).abs() <= 8)
            .expect("flashlight node");
        let expected_id = cached.nodes[fl_idx].icon_id.clone().expect("flashlight id");
        cached.nodes[fl_idx].state = BwNodeState::Locked;
        cached.nodes[fl_idx].icon_id = None;
        cached.nodes[fl_idx].icon_name.clear();
        cached.nodes[fl_idx].icon_score = 0.0;

        let refreshed = detector
            .refresh_cached_web_states_with_rematch(&frame, &cached, layout, 100, Some((&catalog, "survivor", "")))
            .expect("cached refresh should succeed");
        let updated = refreshed
            .nodes
            .iter()
            .find(|n| (n.x - 680).abs() <= 8 && (n.y - 643).abs() <= 8)
            .expect("updated flashlight node");
        assert_eq!(updated.state, BwNodeState::Available);
        assert_eq!(
            updated.icon_id.as_deref(),
            Some(expected_id.as_str()),
            "Locked -> Available transition must re-match previously unrecognized node!"
        );
    }

    #[test]
    fn prestige_hover_zoom_and_centered_medallion_stay_detected_without_early_release() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR"));
        let detector = BloodwebDetector::load(root);
        let path_p = root.join("tests/fixtures/bloodweb/native_ready.png");
        let mut img_p = image::open(path_p).unwrap().into_rgba8();
        let (wp, hp) = img_p.dimensions();
        for p in img_p.pixels_mut() {
            p.0.swap(0, 2);
        }
        let frame = Frame::from_bgra(wp, hp, img_p.into_raw());
        let (cx, cy, r) = detector
            .find_prestige_center_with_hint(&frame, None)
            .expect("must detect 1080p prestige center");
        let half = ((r as f32 * 3.0).round() as i32).max(110);
        let roi_1x = frame.crop(cx - half, cy - half, half * 2, half * 2);
        assert!(
            detector.prestige_present_in_roi(&roi_1x, half, half, r),
            "1.0x unhovered prestige medallion must be detected in hold ROI"
        );

        // Simulate DBD's 1.60x Prestige hover-zoom animation around center (cx, cy)
        let zoomed_src = frame.crop(cx - 72, cy - 72, 144, 144);
        let zoomed = resize_bgra(&zoomed_src, 230, 230);
        let mut roi_zoom = vec![14u8; ((half * 2) * (half * 2) * 4) as usize];
        let side = half * 2;
        let ox = (side - 230) / 2;
        let oy = (side - 230) / 2;
        for y in 0..230i32 {
            let dy = y + oy;
            if dy < 0 || dy >= side { continue; }
            for x in 0..230i32 {
                let dx = x + ox;
                if dx < 0 || dx >= side { continue; }
                let (b, g, r_c) = zoomed.pixel_bgr(x as u32, y as u32);
                let idx = ((dy * side + dx) * 4) as usize;
                roi_zoom[idx] = b;
                roi_zoom[idx + 1] = g;
                roi_zoom[idx + 2] = r_c;
                roi_zoom[idx + 3] = 255;
            }
        }
        let roi_16x = Frame::from_bgra(side as u32, side as u32, roi_zoom);
        assert!(
            detector.prestige_present_in_roi(&roi_16x, half, half, r),
            "1.60x hovered prestige medallion MUST stay detected so reactive hold never releases early!"
        );

        let blank_roi = Frame::from_bgra(side as u32, side as u32, vec![16u8; (side * side * 4) as usize]);
        assert!(
            !detector.prestige_present_in_roi(&blank_roi, half, half, r),
            "blank post-prestige backdrop must NOT falsely report prestige medallion present"
        );

        // Verify mathematically exact dilated-block Cauchy-Schwarz prefilter never rejects a
        // 1-px stroke shifted by ±1 px across a 4-px block boundary (x=15 -> x=16, y=15 -> y=16)!
        let mut a = [0.0f32; 1024];
        let mut b_x = [0.0f32; 1024];
        let mut b_y = [0.0f32; 1024];
        for i in 6..26 {
            a[i * 32 + 15] = 1.0;
            b_x[i * 32 + 16] = 1.0;
            a[15 * 32 + i] = 1.0;
            b_y[16 * 32 + i] = 1.0;
        }
        let na: f32 = a.iter().map(|v| v * v).sum();
        let nbx: f32 = b_x.iter().map(|v| v * v).sum();
        let nby: f32 = b_y.iter().map(|v| v * v).sum();
        let abn = compute_block_norms_8x8(&a);
        let bdx = compute_dilated_block_norms_8x8(&b_x);
        let bdy = compute_dilated_block_norms_8x8(&b_y);
        let mut bx_only = [0.0f32; 1024];
        let mut ax_only = [0.0f32; 1024];
        for i in 6..26 {
            ax_only[i * 32 + 15] = 1.0;
            bx_only[i * 32 + 16] = 1.0;
        }
        let nax: f32 = ax_only.iter().map(|v| v * v).sum();
        let s_exact = best_dice_score(
            &ax_only,
            &compute_block_norms_8x8(&ax_only),
            nax,
            &bx_only,
            &compute_dilated_block_norms_8x8(&bx_only),
            nax,
            0.95,
        );
        assert!(
            s_exact >= 0.999,
            "dilated-block Cauchy-Schwarz prefilter must NEVER reject shifted 1px cross-boundary stroke (got {s_exact})"
        );
        // Also verify upper bound >= true best_dice_score on mixed cross strokes
        let sx = best_dice_score(&a, &abn, na, &b_x, &bdx, nbx, 0.0);
        let sy = best_dice_score(&a, &abn, na, &b_y, &bdy, nby, 0.0);
        assert!(sx > 0.5 && sy > 0.5);
    }

    #[test]
    fn winter_lobby_pale_cream_available_ring_and_locked_node_distinction() {
        let side = 160u32;
        let cx = 80i32;
        let cy = 80i32;
        let r = 28i32;
        // Bright icy-blue winter snow lobby backdrop (BGR ~(140, 128, 118))
        let mut avail_bgra = vec![0u8; (side * side * 4) as usize];
        let mut locked_bgra = vec![0u8; (side * side * 4) as usize];
        for y in 0..side as i32 {
            for x in 0..side as i32 {
                let d = (((x - cx) * (x - cx) + (y - cy) * (y - cy)) as f32).sqrt();
                let idx = ((y as u32 * side + x as u32) * 4) as usize;
                // Available node: dark icon interior + pale parchment-cream ring (S~24, V~168) + cool snow outside
                let av = if d < r as f32 - 3.0 {
                    (52u8, 66u8, 48u8)
                } else if (d - r as f32).abs() <= 2.2 {
                    (144u8, 165u8, 168u8) // pale cream gold over cool winter fog: S~26, H~28, V~168
                } else {
                    (136u8, 126u8, 118u8) // bright icy snow fog
                };
                avail_bgra[idx..idx + 4].copy_from_slice(&[av.0, av.1, av.2, 255]);

                // Locked node: dark interior + dark rim + same bright icy snow fog outside
                let lk = if d < r as f32 - 2.5 {
                    (58u8, 70u8, 56u8)
                } else if (d - r as f32).abs() <= 2.5 {
                    (28u8, 28u8, 30u8)
                } else {
                    (136u8, 126u8, 118u8)
                };
                locked_bgra[idx..idx + 4].copy_from_slice(&[lk.0, lk.1, lk.2, 255]);
            }
        }
        let f_avail = Frame::from_bgra(side, side, avail_bgra);
        let f_locked = Frame::from_bgra(side, side, locked_bgra);
        let (r_av, g_av) = BloodwebDetector::ring_fractions(&f_avail, cx, cy, r);
        let (r_lk, g_lk) = BloodwebDetector::ring_fractions(&f_locked, cx, cy, r);
        assert_eq!(
            node_ring_state(r_av, g_av),
            BwNodeState::Available,
            "pale cream Available ring over bright winter snow fog must classify as Available (r={r_av}, g={g_av})"
        );
        assert_eq!(
            node_ring_state(r_lk, g_lk),
            BwNodeState::Locked,
            "dark-rimmed Locked node over bright winter snow fog must stay Locked (r={r_lk}, g={g_lk})"
        );
    }
}
