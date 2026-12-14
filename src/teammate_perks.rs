use std::time::Instant;
use tiny_skia::{Color, FillRule, Paint, PathBuilder, Pixmap, Stroke, Transform};

use crate::capture::Frame;
use crate::config::Config;
use crate::diag_log::TabOutcome;
use crate::overlay::stroke_round_rect;
use crate::vision::{bgr_to_hsv_cv, bgr_to_lab, resize_bgra, WinOcr};

/// Exact 1080p Tab & HUD geometry from AutoBloodWeb `match_layout.json`
const REF_H: f32 = 1080.0;
const TAB_ASPECT: f32 = 16.0 / 9.0;
const TAB_ROWS_Y: [f32; 4] = [255.0, 368.0, 482.0, 596.0];
const TAB_PERK_X: [f32; 4] = [744.0, 798.0, 852.0, 906.0];
const TAB_PERK_HALF: f32 = 26.0;
const TAB_PORTRAIT_X: f32 = 649.0;
const TAB_PORTRAIT_DY: f32 = -22.0;
const TAB_PORTRAIT_R: f32 = 31.0;
const TAB_BAND_X: [f32; 2] = [595.0, 715.0];
const TAB_BAND_DY: [f32; 2] = [-45.0, 25.0];

const HUD_PORTRAIT_X: f32 = 128.0;
const HUD_PORTRAIT_Y: [f32; 4] = [454.0, 543.0, 630.0, 719.0];
const HUD_PORTRAIT_R: f32 = 36.0;
const HUD_ANCHOR_Y: f32 = 1075.0;
const HUD_CLUSTER_X: f32 = 48.0;
const HUD_RIGHT_X: f32 = 330.0;

fn perk_layout_metrics(horizontal: bool, size: usize, k: f32) -> (f32, f32, f32) {
    let diamond = if horizontal { [46.0, 60.0, 72.0][size] } else { [35.0, 39.0, 41.2][size] } * k;
    // In a cluster there are four vertical icon centers per two rows. A quarter
    // of the HUD pitch gives the top and bottom diamonds the same gap between rows.
    let stack_y = 88.5 * k * 0.25;
    let stack_x = (diamond - stack_y + 4.0 * k).max(diamond * 0.5 + 2.0 * k);
    (diamond, stack_x, stack_y)
}

#[inline]
fn hud_y_px(ref_y: f32, screen_h: f32, hud_scale_pct: i32) -> f32 {
    let hud_s = (hud_scale_pct as f32 / 100.0).clamp(0.65, 1.15);
    let y_1080 = HUD_ANCHOR_Y - hud_s * (HUD_ANCHOR_Y - ref_y);
    y_1080 * (screen_h / REF_H)
}

/// 32x32 CIE Lab inner-circle portrait feature
#[derive(Clone)]
pub struct PortraitFeature {
    pub lab: Vec<[f32; 3]>, // 32*32
    pub mask: Vec<bool>,
    damage: Option<[bool; 1024]>,
}

impl PortraitFeature {
    pub fn extract(frame: &Frame, cx: i32, cy: i32, radius: i32) -> Option<Self> {
        Self::extract_portrait(frame, cx, cy, radius, false)
    }

    fn extract_portrait(frame: &Frame, cx: i32, cy: i32, radius: i32, hud: bool) -> Option<Self> {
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

    fn compare(&self, other: &Self, exclude_damage: bool) -> f32 {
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
struct TabRow {
    portrait: Option<PortraitFeature>,
    tiles: [Option<CapturedTile>; 4],
    name_region: Frame,
    tab_names: Vec<String>,
    name_slot: Option<usize>,
    bound_slot: Option<usize>,
    portrait_ambiguous: bool,
    is_obsession: bool,
}

fn same_tab_player(a: &TabRow, b: &TabRow) -> bool {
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

fn previous_tab_player<'a>(current: &TabRow, rows: &[TabRow], previous: &'a [TabRow]) -> Option<&'a TabRow> {
    let mut candidates = previous.iter().filter(|previous| same_tab_player(current, previous));
    let previous = candidates.next()?;
    (candidates.next().is_none() && rows.iter().filter(|row| same_tab_player(row, previous)).count() == 1)
        .then_some(previous)
}

#[derive(Clone)]
pub struct TabReadAnalysis {
    pub frame_w: u32,
    pub frame_h: u32,
    pub ui_scale_pct: i32,
    pub fitted_scale: Option<f32>,
    pub read_perks: usize,
    pub read_ms: u64,
    rows: Vec<TabRow>,
    failure: Option<TabOutcome>,
}

fn normalize_ocr_nick(s: &str) -> String {
    let folded = crate::map_overlay::fold(s);
    let mut out = String::with_capacity(folded.len());
    for ch in folded.chars() {
        let mapped = match ch {
            'а' => 'a',
            'б' => 'b',
            'в' | 'ь' => 'b',
            'е' => 'e',
            'з' => '3',
            'и' => 'u',
            'к' => 'k',
            'м' => 'm',
            'н' => 'h',
            'о' => 'o',
            'р' => 'p',
            'с' | '€' => 'c',
            'т' => 't',
            'у' => 'y',
            'х' => 'x',
            c => c,
        };
        if mapped.is_alphanumeric() {
            out.push(mapped);
        }
    }
    out
}

fn char_levenshtein(a: &[char], b: &[char]) -> usize {
    if a.is_empty() {
        return b.len();
    }
    if b.is_empty() {
        return a.len();
    }
    let mut prev: Vec<usize> = (0..=b.len()).collect();
    let mut curr = vec![0usize; b.len() + 1];
    for (i, &ca) in a.iter().enumerate() {
        curr[0] = i + 1;
        for (j, &cb) in b.iter().enumerate() {
            let cost = usize::from(ca != cb);
            curr[j + 1] = (prev[j + 1] + 1).min(curr[j] + 1).min(prev[j] + cost);
        }
        std::mem::swap(&mut prev, &mut curr);
    }
    prev[b.len()]
}

/// Checks if `tab_name` ends with `hud_name` allowing minor WinRT OCR character substitutions.
fn fuzzy_suffix_similarity(tab_name: &str, hud_name: &str) -> f32 {
    if hud_name.is_empty() || tab_name.is_empty() {
        return 0.0;
    }
    if tab_name.ends_with(hud_name) {
        return 1.0;
    }
    // Prevent Anonymous-mode numeric suffixes ("meg01" vs "meg02") from fuzzy-matching at 0.80!
    fn trailing_digits(s: &str) -> &str {
        let trimmed = s.trim_end_matches(|c: char| c.is_ascii_digit());
        &s[trimmed.len()..]
    }
    let td = trailing_digits(tab_name);
    let hd = trailing_digits(hud_name);
    if !td.is_empty() && !hd.is_empty() && td != hd {
        return 0.0;
    }
    let tc: Vec<char> = tab_name.chars().collect();
    let hc: Vec<char> = hud_name.chars().collect();
    let hlen = hc.len();
    if hlen < 3 || tc.len() + 2 < hlen {
        return 0.0;
    }
    let mut best = 0.0f32;
    let min_tail = hlen.saturating_sub(2).max(1).min(tc.len());
    let max_tail = (hlen + 2).min(tc.len());
    for tlen in min_tail..=max_tail {
        let tail = &tc[tc.len() - tlen..];
        let dist = char_levenshtein(tail, &hc);
        let denom = tlen.max(hlen) as f32;
        let sim = (1.0 - dist as f32 / denom).max(0.0);
        best = best.max(sim);
    }
    best
}

/// Enhances muted semi-transparent HUD nicknames (`min_c ~ 95..165`) over dark/medium backgrounds
/// for `WinOcr::recognize_prepared_with_mode` (black ink on pure white paper, padded to height >= 280).
fn enhance_hud_name_for_ocr(region: &Frame, thresh_delta: u8) -> Frame {
    if !region.is_valid() || region.width < 8 || region.height < 6 {
        return Frame::empty();
    }
    let target_h = 64u32;
    let target_w = ((region.width as u64 * target_h as u64) / region.height.max(1) as u64).max(32) as u32;
    let up = resize_bgra(region, target_w, target_h);
    let w = up.width as usize;
    let h = up.height as usize;
    let v_step = 13usize;
    let pad_x = 24usize;
    let pad_y = 112usize; // total height = 64 + 224 = 288 >= 280
    let out_w = w + pad_x * 2;
    let out_h = h + pad_y * 2;
    let mut out = vec![255u8; out_w * out_h * 4];
    for y in 0..h {
        let row = up.row_bytes(y as u32);
        let y_up = y.saturating_sub(v_step) as u32;
        let y_dn = (y + v_step).min(h - 1) as u32;
        let row_up = up.row_bytes(y_up);
        let row_dn = up.row_bytes(y_dn);
        for x in 0..w {
            let i = x * 4;
            let b = row[i];
            let g = row[i + 1];
            let r = row[i + 2];
            let min_c = b.min(g).min(r);
            let max_c = b.max(g).max(r);
            let bg_u = row_up[i].max(row_up[i + 1]).max(row_up[i + 2]);
            let bg_d = row_dn[i].max(row_dn[i + 1]).max(row_dn[i + 2]);
            let bg_ref = bg_u.min(bg_d);
            let is_ink = max_c.saturating_sub(min_c) <= 78
                && ((min_c >= 122 && min_c >= bg_ref.saturating_add(thresh_delta / 2))
                    || (min_c >= 90 && min_c >= bg_u.saturating_add(thresh_delta) && min_c >= bg_d.saturating_add(thresh_delta)));
            if is_ink {
                let di = ((y + pad_y) * out_w + (x + pad_x)) * 4;
                out[di] = 0;
                out[di + 1] = 0;
                out[di + 2] = 0;
                out[di + 3] = 255;
            }
        }
    }
    Frame::from_bgra_at(out_w as u32, out_h as u32, out, up.origin_x, up.origin_y, up.captured_at)
}

/// Snow-resilient HUD nickname enhancer: over bright Ormond snow (`luma >= 145`), white letters blend
/// into the snow, but every letter casts a dark drop-shadow 1..4 px down-right! Isolates either
/// bright neutral glyph pixels backed by a down-right dark shadow OR the crisp dark shadow strokes
/// themselves as black ink on pure white paper (`height = 288`).
fn enhance_hud_name_snow_for_ocr(region: &Frame, shadow_only: bool) -> Frame {
    if !region.is_valid() || region.width < 8 || region.height < 6 {
        return Frame::empty();
    }
    let target_h = 64u32;
    let target_w = ((region.width as u64 * target_h as u64) / region.height.max(1) as u64).max(32) as u32;
    let up = resize_bgra(region, target_w, target_h);
    let w = up.width as usize;
    let h = up.height as usize;
    let mut luma = vec![0u8; w * h];
    let mut chroma = vec![0u8; w * h];
    for y in 0..h {
        let row = up.row_bytes(y as u32);
        let base = y * w;
        for x in 0..w {
            let i = x * 4;
            let b = row[i];
            let g = row[i + 1];
            let r = row[i + 2];
            luma[base + x] = ((u16::from(b) * 29 + u16::from(g) * 150 + u16::from(r) * 77) >> 8) as u8;
            chroma[base + x] = b.max(g).max(r) - b.min(g).min(r);
        }
    }
    let pad_x = 24usize;
    let pad_y = 112usize;
    let out_w = w + pad_x * 2;
    let out_h = h + pad_y * 2;
    let mut out = vec![255u8; out_w * out_h * 4];
    let v_step = 13usize;
    for y in 0..h {
        let y_up = y.saturating_sub(v_step);
        let y_dn = (y + v_step).min(h - 1);
        for x in 0..w {
            let idx = y * w + x;
            let l = luma[idx];
            let c = chroma[idx];
            let bg_u = luma[y_up * w + x];
            let bg_d = luma[y_dn * w + x];
            let bg_hi = bg_u.max(bg_d);
            let bg_lo = bg_u.min(bg_d);
            let is_ink = if shadow_only {
                // Dark drop-shadow / outline stroke against bright snow background
                c <= 60 && l <= 125 && bg_hi >= l.saturating_add(24)
            } else {
                // Either bright white glyph paired with a darker down-right shadow, OR bright over dark bg
                let mut has_shadow = false;
                let y1 = (y + 5).min(h);
                let x1 = (x + 5).min(w);
                'sh: for sy in (y + 1)..y1 {
                    let sbase = sy * w;
                    for sx in (x + 1)..x1 {
                        let sl = luma[sbase + sx];
                        if sl <= 155 && l >= sl.saturating_add(28) {
                            has_shadow = true;
                            break 'sh;
                        }
                    }
                }
                c <= 68
                    && ((l >= 148 && has_shadow)
                        || (l >= 122 && l >= bg_lo.saturating_add(16) && l >= bg_hi.saturating_add(10)))
            };
            if is_ink {
                let di = ((y + pad_y) * out_w + (x + pad_x)) * 4;
                out[di] = 0;
                out[di + 1] = 0;
                out[di + 2] = 0;
                out[di + 3] = 255;
            }
        }
    }
    Frame::from_bgra_at(out_w as u32, out_h as u32, out, up.origin_x, up.origin_y, up.captured_at)
}

/// Enhances Tab scoreboard name strips so BOTH bright white character names AND muted gray player
/// nicknames (`min_c ~ 90..145`, e.g. `Senshirro 44 ms`, `Dancer帝 48 ms`) become crisp black ink on white.
fn enhance_tab_name_for_ocr(region: &Frame) -> Frame {
    if !region.is_valid() || region.width < 16 || region.height < 8 {
        return Frame::empty();
    }
    let up = resize_bgra(region, region.width.saturating_mul(2), region.height.saturating_mul(2));
    let w = up.width as usize;
    let h = up.height as usize;
    let pad_x = 24usize;
    let pad_y = 96usize;
    let out_w = w + pad_x * 2;
    let out_h = h + pad_y * 2;
    let mut out = vec![255u8; out_w * out_h * 4];
    // Adaptive background-relative threshold handles normal dark slate (~55) as well as
    // bright snow bleed-through or lifted-gamma ReShade without flooding solid black!
    let mut hist = [0u32; 256];
    let mut total_px = 0u32;
    for y in (0..h).step_by(2) {
        let row = up.row_bytes(y as u32);
        for x in (0..w).step_by(2) {
            let i = x * 4;
            let luma = ((u16::from(row[i]) * 29 + u16::from(row[i + 1]) * 150 + u16::from(row[i + 2]) * 77) >> 8) as usize;
            hist[luma] += 1;
            total_px += 1;
        }
    }
    let target_p30 = (total_px * 30) / 100;
    let mut acc = 0u32;
    let mut bg_p30 = 60u8;
    for (v, &c) in hist.iter().enumerate() {
        acc += c;
        if acc >= target_p30 {
            bg_p30 = v as u8;
            break;
        }
    }
    let text_min = bg_p30.saturating_add(24).clamp(86, 138);
    for y in 0..h {
        let row = up.row_bytes(y as u32);
        for x in 0..w {
            let i = x * 4;
            let b = row[i];
            let g = row[i + 1];
            let r = row[i + 2];
            let min_c = b.min(g).min(r);
            let max_c = b.max(g).max(r);
            if min_c >= text_min && max_c.saturating_sub(min_c) <= 58 {
                let di = ((y + pad_y) * out_w + (x + pad_x)) * 4;
                out[di] = 0;
                out[di + 1] = 0;
                out[di + 2] = 0;
                out[di + 3] = 255;
            }
        }
    }
    Frame::from_bgra_at(out_w as u32, out_h as u32, out, up.origin_x, up.origin_y, up.captured_at)
}

fn strip_tab_ping_suffix(line: &str) -> Option<&str> {
    let line = line.trim_end();
    for unit in ["ms", "мс", "m5", "rn5", "тв", "тs", "год"] {
        if let Some(before_unit) = line.strip_suffix(unit) {
            let before_unit = before_unit.trim_end();
            // Strip trailing ping digits, only treating `'o'`/`'c'` as misread `'0'` when they sit
            // inside or after digits/whitespace — never eating trailing letters of nicknames like `"senshirro44ms"`!
            let bytes = before_unit.as_bytes();
            let mut cut = bytes.len();
            let mut saw_digit = false;
            while cut > 0 {
                let c = bytes[cut - 1];
                if c.is_ascii_digit() {
                    saw_digit = true;
                    cut -= 1;
                } else if (c == b'o' || c == b'c')
                    && (cut == 1 || bytes[cut - 2].is_ascii_digit() || bytes[cut - 2].is_ascii_whitespace())
                {
                    cut -= 1;
                } else {
                    break;
                }
            }
            if saw_digit && cut < before_unit.len() {
                return Some(before_unit[..cut].trim_end());
            }
        }
    }
    None
}

fn extract_tab_names_from_lines(raw_lines: &[String]) -> Vec<String> {
    let mut names: Vec<String> = raw_lines
        .iter()
        .filter_map(|line| {
            let lower = line.trim_end().to_lowercase();
            strip_tab_ping_suffix(&lower).map(normalize_ocr_nick)
        })
        .filter(|s| s.chars().count() >= 3)
        .collect();
    if names.is_empty() {
        for line in raw_lines {
            let norm = normalize_ocr_nick(line);
            if norm.chars().count() >= 3 && norm.chars().any(|c| c.is_alphabetic()) {
                names.push(norm);
            }
        }
    }
    names
}

fn read_tab_nick_lines(region: &Frame, ocr: &WinOcr) -> Vec<String> {
    if !region.is_valid() {
        return Vec::new();
    }
    let has_ping_name = |lines: &[String]| {
        lines.iter().any(|l| {
            let low = l.trim_end().to_lowercase();
            strip_tab_ping_suffix(&low).is_some_and(|n| normalize_ocr_nick(n).chars().count() >= 3)
        })
    };
    let enhanced = enhance_tab_name_for_ocr(region);
    let mut out = if enhanced.is_valid() {
        ocr.recognize_prepared_with_mode(&enhanced, 1)
    } else {
        Vec::new()
    };
    if !has_ping_name(&out) {
        let scaled = resize_bgra(region, region.width.saturating_mul(2), region.height.saturating_mul(2));
        for extra in ocr.recognize_frame_with_mode(&scaled, 1) {
            if !out.contains(&extra) {
                out.push(extra);
            }
        }
        if !has_ping_name(&out) {
            // Also try all installed OCR languages (e.g. CJK nicknames like `Dancer帝`) on enhanced strip!
            if enhanced.is_valid() {
                for extra in ocr.recognize_prepared_with_mode(&enhanced, 0) {
                    if !out.contains(&extra) {
                        out.push(extra);
                    }
                }
            }
            if !has_ping_name(&out) {
                for extra in ocr.recognize_frame(&scaled) {
                    if !out.contains(&extra) {
                        out.push(extra);
                    }
                }
            }
        }
    }
    out
}

fn read_hud_nick_lines(region: &Frame, ocr: &WinOcr) -> Vec<String> {
    if !region.is_valid() {
        return Vec::new();
    }
    let has_usable = |lines: &[String]| {
        lines.iter().any(|l| normalize_ocr_nick(l).chars().count() >= 3)
    };
    // Compute strip mean luma to decide whether bright snow/sky enhancer should run early!
    let mut luma_sum = 0u64;
    let mut luma_cnt = 0u64;
    for row in region.rows().step_by(2) {
        for px in row.chunks_exact(4).step_by(2) {
            luma_sum += (u64::from(px[0]) * 29 + u64::from(px[1]) * 150 + u64::from(px[2]) * 77) >> 8;
            luma_cnt += 1;
        }
    }
    let mean_luma = (luma_sum / luma_cnt.max(1)) as u8;

    let mut out = Vec::new();
    let push_unique = |dst: &mut Vec<String>, src: Vec<String>| {
        for line in src {
            if !dst.contains(&line) {
                dst.push(line);
            }
        }
    };

    if mean_luma >= 125 {
        // Bright background (Ormond snow / sunlit sand): snow-shadow enhancer first (single-pass OCR!).
        for shadow_only in [false, true] {
            let snow = enhance_hud_name_snow_for_ocr(region, shadow_only);
            if snow.is_valid() {
                push_unique(&mut out, ocr.recognize_prepared_with_mode(&snow, 1));
                if has_usable(&out) {
                    return out;
                }
            }
        }
    }

    let scaled = resize_bgra(region, region.width.saturating_mul(2), region.height.saturating_mul(2));
    push_unique(&mut out, ocr.recognize_frame_with_mode(&scaled, 1));
    if !has_usable(&out) {
        for delta in [16u8, 24u8] {
            let enhanced = enhance_hud_name_for_ocr(region, delta);
            if enhanced.is_valid() {
                push_unique(&mut out, ocr.recognize_prepared_with_mode(&enhanced, 1));
                if has_usable(&out) {
                    break;
                }
            }
        }
    }
    if !has_usable(&out) && mean_luma < 125 {
        let snow = enhance_hud_name_snow_for_ocr(region, false);
        if snow.is_valid() {
            push_unique(&mut out, ocr.recognize_prepared_with_mode(&snow, 1));
        }
    }
    if !has_usable(&out) && mean_luma >= 125 {
        // CJK / non-Latin nicknames over bright snow: try all installed OCR languages on snow-enhanced strip!
        let snow = enhance_hud_name_snow_for_ocr(region, false);
        if snow.is_valid() {
            push_unique(&mut out, ocr.recognize_prepared_with_mode(&snow, 0));
        }
    }
    if !has_usable(&out) {
        push_unique(&mut out, ocr.recognize_frame(&scaled));
    }
    out
}

fn read_hud_slot_names(
    hud: &Frame,
    hud_scale: i32,
    ocr: &WinOcr,
    taken_hud_slots: u8,
    excluded_rects: &[(i32, i32, i32, i32)],
) -> Vec<Vec<String>> {
    let scale = hud.height as f32 / REF_H * (hud_scale as f32 / 100.0).clamp(0.65, 1.15);
    HUD_PORTRAIT_Y[1..].iter().enumerate().map(|(hi, &y)| {
        if taken_hud_slots & (1 << (hi + 1)) != 0 {
            return Vec::new();
        }
        let y = hud_y_px(y, hud.height as f32, hud_scale);
        let rx0 = (184.0 * scale).round() as i32;
        let ry0 = (y + 3.0 * scale).round() as i32;
        let mut rx1 = rx0 + (216.0 * scale).round() as i32;
        let rh = (23.0 * scale).round() as i32;
        let min_unoccluded_w = (44.0 * scale).round() as i32;
        for &(ex, ey, ew, eh) in excluded_rects {
            if ry0 < ey + eh && ry0 + rh > ey && ex < rx1 && ex + ew > rx0 {
                if ex >= rx0 + min_unoccluded_w {
                    rx1 = rx1.min(ex);
                } else if ex <= rx0 && ex + ew >= rx1 {
                    return Vec::new();
                }
            }
        }
        let rw = rx1 - rx0;
        if rw < min_unoccluded_w {
            return Vec::new();
        }
        let region = hud.crop(rx0, ry0, rw, rh);
        read_hud_nick_lines(&region, ocr)
            .iter()
            .map(|line| normalize_ocr_nick(line))
            .filter(|name| name.chars().count() >= 3)
            .collect()
    }).collect()
}

fn match_tab_names_to_hud_slots(
    tab_names_per_row: &[Vec<String>],
    hud_names: &[Vec<String>],
    row_mask: [bool; 4],
) -> [Option<usize>; 3] {
    let mut sim_matrix = [[0.0f32; 3]; 3];
    for ri in 0..3.min(tab_names_per_row.len()) {
        if !row_mask[ri] {
            continue;
        }
        let names = &tab_names_per_row[ri];
        for (hi, slot_names) in hud_names.iter().enumerate().take(3) {
            let mut best = 0.0f32;
            for hname in slot_names {
                let min_req = if hname.chars().count() <= 4 { 0.80 } else { 0.65 };
                for tname in names {
                    let sim = fuzzy_suffix_similarity(tname, hname);
                    if sim >= min_req {
                        best = best.max(sim);
                    }
                }
            }
            sim_matrix[ri][hi] = best;
        }
    }
    let mut out = [None; 3];
    for ri in 0..3 {
        if !row_mask[ri] {
            continue;
        }
        let mut best_hi = None;
        let mut best_sc = 0.0f32;
        let mut second_sc = 0.0f32;
        for hi in 0..3 {
            let sc = sim_matrix[ri][hi];
            if sc > best_sc {
                second_sc = best_sc;
                best_sc = sc;
                best_hi = Some(hi);
            } else if sc > second_sc {
                second_sc = sc;
            }
        }
        if let Some(hi) = best_hi.filter(|&hi| {
            best_sc >= 0.65
                && best_sc - second_sc >= 0.15
                && (0..3).all(|other_r| other_r == ri || sim_matrix[other_r][hi] + 0.15 <= best_sc)
        }) {
            out[ri] = Some(hi + 1);
        }
    }
    out
}

impl TabReadAnalysis {
    #[cfg(test)]
    pub fn resolve_duplicate_names(&mut self, hud: &Frame, hud_scale: i32, ocr: &WinOcr) {
        let mask = std::array::from_fn(|i| self.rows.get(i).is_some_and(|r| r.portrait_ambiguous));
        self.resolve_names_for_rows(hud, hud_scale, ocr, mask);
    }

    #[allow(dead_code)]
    pub fn resolve_names_for_rows(&mut self, hud: &Frame, hud_scale: i32, ocr: &WinOcr, row_mask: [bool; 4]) {
        self.resolve_names_for_rows_masked(hud, hud_scale, ocr, row_mask, 0, &[]);
    }

    #[allow(dead_code)]
    pub fn resolve_names_for_rows_excluding(
        &mut self,
        hud: &Frame,
        hud_scale: i32,
        ocr: &WinOcr,
        row_mask: [bool; 4],
        taken_hud_slots: u8,
    ) {
        self.resolve_names_for_rows_masked(hud, hud_scale, ocr, row_mask, taken_hud_slots, &[]);
    }

    /// Runs fast RU+EN-first WinRT OCR for unresolved rows, excluding HUD slots already confidently
    /// bound to other non-ambiguous rows (`taken_hud_slots` bitmask on bits 1..=3) AND clipping out
    /// any capture-visible own overlay rects (`excluded_rects`, e.g. "Справа от аватара" perks at
    /// `x = 330..405`) so our own perk diamonds NEVER contaminate WinRT nickname OCR!
    /// Also caches normalized Tab names on each unresolved row so lazy HUD OCR retries can finish
    /// binding later if the HUD was momentarily over blinding snow!
    pub fn resolve_names_for_rows_masked(
        &mut self,
        hud: &Frame,
        hud_scale: i32,
        ocr: &WinOcr,
        row_mask: [bool; 4],
        taken_hud_slots: u8,
        excluded_rects: &[(i32, i32, i32, i32)],
    ) {
        if !hud.is_valid() || self.rows.len() != 3 || !(0..3).any(|i| row_mask[i]) {
            return;
        }
        let hud_names = read_hud_slot_names(hud, hud_scale, ocr, taken_hud_slots, excluded_rects);
        let mut tab_names_per_row: Vec<Vec<String>> = vec![Vec::new(); 3];
        for (ri, row) in self.rows.iter_mut().enumerate() {
            if !row_mask[ri] {
                continue;
            }
            if row.tab_names.is_empty() && row.name_region.is_valid() {
                let raw_lines = read_tab_nick_lines(&row.name_region, ocr);
                row.tab_names = extract_tab_names_from_lines(&raw_lines);
            }
            tab_names_per_row[ri] = row.tab_names.clone();
        }
        let matched = match_tab_names_to_hud_slots(&tab_names_per_row, &hud_names, row_mask);
        for (ri, slot) in matched.into_iter().enumerate() {
            if let Some(s) = slot {
                self.rows[ri].name_slot = Some(s);
            }
        }
    }

    /// Extracts and caches normalized Tab nicknames for unresolved rows even if no HUD frame is
    /// available yet (e.g. Tab pressed during intro), enabling automatic lazy HUD OCR later.
    pub fn extract_unresolved_tab_names(&mut self, ocr: &WinOcr, row_mask: [bool; 4]) {
        if self.rows.len() != 3 {
            return;
        }
        for (ri, row) in self.rows.iter_mut().enumerate() {
            if row_mask[ri] && row.tab_names.is_empty() && row.name_region.is_valid() {
                let raw_lines = read_tab_nick_lines(&row.name_region, ocr);
                row.tab_names = extract_tab_names_from_lines(&raw_lines);
            }
        }
    }
}

/// Runs HUD-only nickname OCR against already-cached Tab nicknames for unresolved duplicate-portrait
/// rows (used lazily after Tab closes if the initial HUD strip was unreadable over blinding snow).
pub fn resolve_cached_tab_names_against_hud(
    tab_names_per_row: &[Vec<String>],
    hud: &Frame,
    hud_scale: i32,
    ocr: &WinOcr,
    row_mask: [bool; 4],
    taken_hud_slots: u8,
    excluded_rects: &[(i32, i32, i32, i32)],
) -> [Option<usize>; 3] {
    if !hud.is_valid() || tab_names_per_row.len() != 3 || !(0..3).any(|i| row_mask[i]) {
        return [None; 3];
    }
    let hud_names = read_hud_slot_names(hud, hud_scale, ocr, taken_hud_slots, excluded_rects);
    match_tab_names_to_hud_slots(tab_names_per_row, &hud_names, row_mask)
}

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
fn confident_slots(scores: &[[f32; 4]; 4], rows: usize) -> [Option<usize>; 4] {
    fn visit(scores: &[[f32; 4]; 4], rows: usize, i: usize, used: u8, sum: f32,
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

pub struct TeammatePerksState {
    hud_portraits: [Vec<PortraitFeature>; 4],
    hud_occluded: [bool; 4],
    hud_obsession: Option<usize>,
    pub slots: [Option<TeammateSlotPerks>; 4], // slots 1..3 used for teammates
    pub status: String,
    last_tab_read_complete: bool,
    pending_rows: Vec<TabRow>,
    unresolved_rows: bool,
    is_demo: bool,
    generation: u64,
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
            unresolved_rows: false,
            is_demo: false,
            generation: 0,
        }
    }

    pub fn generation(&self) -> u64 {
        self.generation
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
        self.hud_portraits = Default::default();
        self.hud_occluded = [false; 4];
        self.hud_obsession = None;
        self.slots = [None, None, None, None];
        self.pending_rows.clear();
        self.unresolved_rows = false;
        self.last_tab_read_complete = false;
        self.is_demo = false;
        self.status = "Очищено — нажмите Tab в матче за выжившего".into();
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
        self.unresolved_rows = false;
        self.last_tab_read_complete = false;
        self.status = "Нажмите Tab в матче за выжившего для считывания перков".into();
        true
    }

    pub fn any_assigned(&self) -> bool {
        self.slots[1..4].iter().any(|s| s.is_some())
    }

    pub fn toggle_demo(&mut self) {
        if self.any_assigned() {
            self.clear();
            return;
        }
        self.generation = self.generation.wrapping_add(1);
        self.pending_rows.clear();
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
        }
        self.hud_obsession = Some(slot);
        self.pending_rows.iter().any(|row| row.bound_slot.is_none()) && self.assign_pending_rows()
    }

    /// Returns cached `(tab_names_per_row, row_mask, taken_hud_slots)` when pending Tab rows still
    /// need lazy HUD nickname OCR (e.g., initial HUD frame was over blinding Ormond snow).
    pub fn pending_lazy_name_ocr_spec(&self) -> Option<(Vec<Vec<String>>, [bool; 4], u8)> {
        if self.pending_rows.len() != 3 || !self.unresolved_rows {
            return None;
        }
        let mut mask = [false; 4];
        let mut taken = 0u8;
        let mut any = false;
        let mut tab_names = Vec::with_capacity(3);
        for (i, row) in self.pending_rows.iter().enumerate() {
            tab_names.push(row.tab_names.clone());
            if let Some(slot) = row.bound_slot {
                if (1..=3).contains(&slot) {
                    taken |= 1 << slot;
                }
            } else if !row.tab_names.is_empty() && row.tiles.iter().any(Option::is_some) {
                mask[i] = true;
                any = true;
            }
        }
        any.then_some((tab_names, mask, taken))
    }

    /// Applies lazy HUD nickname OCR matches back into `pending_rows` and triggers re-assignment.
    pub fn apply_lazy_name_slots(&mut self, matched: [Option<usize>; 3]) -> bool {
        if self.pending_rows.len() != 3 {
            return false;
        }
        let mut updated = false;
        for (row, slot) in self.pending_rows.iter_mut().zip(matched) {
            if let Some(s) = slot {
                if row.bound_slot.is_none() && row.name_slot != Some(s) {
                    row.name_slot = Some(s);
                    updated = true;
                }
            }
        }
        if updated {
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

    /// Refresh cached HUD portraits while Tab is NOT open (anchored cleanly to bottom-left y=1075!).
    /// Skips any slot currently occluded by a white status glyph (Hooked/Dying/Carried/Dead) so clean portraits are preserved,
    /// and returns immediately once all 3 teammates are already bound (saves ~189k cbrt()/s at 65ms cadence!).
    pub fn update_hud_portraits(&mut self, frame: &Frame, hud_scale_pct: i32, occluded: [bool; 4]) -> bool {
        if !frame.is_valid() {
            return false;
        }
        let mut changed = self.hud_occluded != occluded;
        self.hud_occluded = occluded;
        if self.all_teammates_assigned() {
            return false;
        }
        let k = (frame.height as f32 / REF_H) * (hud_scale_pct as f32 / 100.0).clamp(0.65, 1.15);
        let px = (HUD_PORTRAIT_X * k).round() as i32;
        let pr = (HUD_PORTRAIT_R * k).round().max(12.0) as i32;
        for slot in 0..4 {
            if occluded[slot] {
                continue;
            }
            let py = hud_y_px(HUD_PORTRAIT_Y[slot], frame.height as f32, hud_scale_pct).round() as i32;
            if let Some(feat) = PortraitFeature::extract_portrait(frame, px, py, pr, true) {
                let looks = &mut self.hud_portraits[slot];
                if let Some(existing) = looks.iter().position(|p| p.similarity(&feat) >= 0.95) {
                    // Keep the less occluded sample when both show the same face.
                    let visible = |p: &PortraitFeature| p.mask.iter().enumerate().filter(|&(i, &inside)| {
                        inside && !p.damage.as_ref().is_some_and(|damage| damage[i])
                    }).count();
                    if visible(&feat) > visible(&looks[existing]) {
                        looks[existing] = feat;
                        changed = true;
                    }
                } else {
                    // Keep the cleanest earliest look pinned at `looks[0]` (breaking ties toward
                    // earlier index via `Reverse(i)`) so animated killer status rings (e.g. Wesker
                    // Uroboros) cannot evict a clean pre-infection portrait!
                    if looks.len() == 4 {
                        let visible = |p: &PortraitFeature| p.mask.iter().enumerate().filter(|&(i, &inside)| {
                            inside && !p.damage.as_ref().is_some_and(|damage| damage[i])
                        }).count();
                        let best_idx = (0..looks.len())
                            .max_by_key(|&i| (visible(&looks[i]), std::cmp::Reverse(i)))
                            .unwrap_or(0);
                        if best_idx != 0 {
                            looks.swap(0, best_idx);
                        }
                        looks.remove(1);
                    }
                    looks.push(feat);
                    changed = true;
                }
            }
        }
        changed
            && self.pending_rows.iter().any(|row| row.bound_slot.is_none())
            && self.assign_pending_rows()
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
        if analysis.failure.is_some() || analysis.rows.len() != 3 {
            return (mask, taken);
        }
        let mut preview_rows: Vec<TabRow> = analysis.rows.clone();
        let mut prev_bound = [None; 4];
        for (i, row) in preview_rows.iter_mut().enumerate() {
            if let Some(prev) = previous_tab_player(row, &analysis.rows, &self.pending_rows) {
                row.name_slot = row.name_slot.or(prev.name_slot);
                prev_bound[i] = prev.bound_slot;
            }
        }
        let (resolved, still_ambig) = self.solve_row_assignments(&preview_rows, false);
        for (i, row) in preview_rows.iter().enumerate() {
            let resolved_slot = if still_ambig[i] { None } else { resolved[i] };
            let disagrees = prev_bound[i].zip(resolved_slot).is_some_and(|(old, new)| old != new);
            if row.tiles.iter().any(Option::is_some)
                && (resolved_slot.is_none() || disagrees)
            {
                mask[i] = true;
            } else if let Some(slot) = resolved_slot.or(prev_bound[i]) {
                if !still_ambig[i] && (1..=3).contains(&slot) {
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
            failure,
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

        let prev_assigned_perks = self.hud_summary().0;
        let prev_assigned_teammates = self.hud_summary().1;
        let has_name_override = rows.iter().any(|r| r.name_slot.is_some());

        let retained: Vec<_> = rows.iter().map(|current| {
            previous_tab_player(current, &rows, &self.pending_rows)
        }).collect();
        for (row, previous) in rows.iter_mut().zip(retained) {
            if let Some(previous) = previous {
                row.name_slot = row.name_slot.or(previous.name_slot);
                row.bound_slot = previous.bound_slot;
                if row.tab_names.is_empty() && !previous.tab_names.is_empty() {
                    row.tab_names = previous.tab_names.clone();
                }
                for (tile, saved) in row.tiles.iter_mut().zip(&previous.tiles) {
                    if tile.is_none() {
                        *tile = saved.clone();
                    }
                }
            }
            row.name_region = Frame::empty();
        }
        // Monotonic guard: if we ALREADY have assigned teammates in this match and a weak/fading
        // follow-up Tab frame has fewer perks (and no explicit name OCR correction), never wipe perks!
        let new_total_tiles: usize = rows.iter().flat_map(|r| r.tiles.iter().flatten()).count();
        if prev_assigned_teammates > 0
            && !has_name_override
            && (rows.len() != 3 || new_total_tiles < prev_assigned_perks)
        {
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
        let backup_slots = self.slots.clone();
        let backup_complete = self.last_tab_read_complete;
        let backup_unresolved = self.unresolved_rows;
        let backup_status = self.status.clone();

        let all_four_perks = rows.len() == 3 && rows.iter().all(|row| row.tiles.iter().all(Option::is_some));
        self.pending_rows = rows;
        let changed = self.assign_pending_rows();
        let (after_perks, after_teammates, _) = self.hud_summary();
        if prev_assigned_teammates > 0
            && !has_name_override
            && (after_teammates < prev_assigned_teammates || after_perks < prev_assigned_perks)
        {
            // Restore previous richer assignment so fading/partial Tab frames NEVER erase displayed perks!
            self.pending_rows = backup_rows;
            self.slots = backup_slots;
            self.last_tab_read_complete = backup_complete;
            self.unresolved_rows = backup_unresolved;
            self.status = backup_status;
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
        self.last_tab_read_complete = all_four_perks
            || (!self.unresolved_rows
                && self.pending_rows.len() == 3
                && self.pending_rows.iter().all(|row| row.tiles.iter().any(Option::is_some)));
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

pub fn analyze_tab_for_overlay(frame: &Frame, ui_scale_pct: i32) -> TabReadAnalysis {
    let mut analysis = analyze_tab_scoreboard(frame, ui_scale_pct);
    for row in &mut analysis.rows {
        for tile in &mut row.tiles {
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
            if pc >= 12 && rwp == 4 && gb >= 3 && own.iter().filter(|&&b| b).count() == 1 {
                let mut best_local: Option<(f32, f32, f32, f32, usize, [bool; 4])> = None;
                for dtx in [-6.0f32, 0.0, 6.0] {
                    for dty in [-6.0f32, 0.0, 6.0] {
                        if let Some((q, sym, fpc, fown)) = eval_aligned(ui_s, dtx, init_ty + dty) {
                            if best_local.as_ref().is_none_or(|b| q > b.3) {
                                best_local = Some((ui_s, dtx, init_ty + dty, q, fpc, fown));
                                let _ = sym;
                            }
                        }
                    }
                }
                if let Some((ls, mut ltx, mut lty, mut lq, mut lpc, mut lown)) = best_local {
                    let (m_tx, m_ty) = (ltx, lty);
                    for dtx in [-2.0f32, 0.0, 2.0] {
                        for dty in [-2.0f32, 0.0, 2.0] {
                            if dtx == 0.0 && dty == 0.0 { continue; }
                            if let Some((q, _, fpc, fown)) = eval_aligned(ls, m_tx + dtx, m_ty + dty) {
                                if q > lq {
                                    lq = q;
                                    ltx = m_tx + dtx;
                                    lty = m_ty + dty;
                                    lpc = fpc;
                                    lown = fown;
                                }
                            }
                        }
                    }
                    if let Some((q, sym, fpc, fown)) = eval_aligned(ls, ltx, lty) {
                        if fpc >= 12 && sym >= 52.0 && fown.iter().filter(|&&b| b).count() == 1 {
                            fast_lock = Some((ls, ltx, lty, q, fpc, fown));
                            break 'fast;
                        }
                    }
                    let _ = (lpc, lown);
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
                let reason = if saw_killer_band.get() && max_good_bands.get() < 2 {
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
    let pr = (TAB_PORTRAIT_R * ui_s * res_scale).round().max(10.0) as i32;

    for (ri, &ry) in TAB_ROWS_Y.iter().enumerate() {
        if own_highlighted && row_is_own[ri] {
            continue;
        }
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
                    for dy in -2i32..=2 {
                        for dx in -2i32..=2 {
                            let nx = bx + dx;
                            let ny = by + dy;
                            if (nx - cx).abs() > search_r || (ny - cy).abs() > search_r {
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
        let name_region = frame.crop(name_x, name_y, name_right - name_x, name_bottom - name_y);
        rows.push(TabRow {
            portrait,
            tiles,
            name_region,
            tab_names: Vec::new(),
            name_slot: None,
            bound_slot: None,
            portrait_ambiguous: false,
            is_obsession: tab_obsession_row == Some(ri),
        });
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
        failure: None,
    }
}

impl TeammatePerksState {

    /// Pure shared slot-assignment solver used identically by both `assign_pending_rows` and
    /// `unresolved_row_mask_and_taken` so portrait matching, Obsession anchoring, injured fallback,
    /// and 2-of-3 pigeonhole resolution can never drift!
    /// When `allow_unanchored_pigeonhole == false` (OCR pre-masking), 2-of-3 pigeonhole only fires
    /// if an explicit anchor (Obsession or Name OCR) disambiguated the duplicate pair — ensuring
    /// unanchored ambiguous rows still request OCR confirmation.
    fn solve_row_assignments(
        &self,
        rows: &[TabRow],
        allow_unanchored_pigeonhole: bool,
    ) -> ([Option<usize>; 4], [bool; 4]) {
        if rows.is_empty() {
            return ([None; 4], [false; 4]);
        }
        let mut scores = [[-1.0f32; 4]; 4];
        for (i, row) in rows.iter().enumerate() {
            for (j, hud) in self.hud_portraits.iter().enumerate() {
                if j == 0 && rows.len() == 3 {
                    continue;
                }
                if let Some(tab) = &row.portrait {
                    scores[i][j] = hud.iter().fold(-1.0f32, |best, look| best.max(tab.similarity(look)));
                }
            }
        }
        let raw_scores = scores;
        let name_slots = rows.iter().fold(0u8, |mask, row| {
            mask | row.name_slot.map_or(0, |slot| 1 << slot)
        });
        let mut obsession_anchor: [Option<usize>; 4] = [None; 4];
        if let Some(obs_slot) = self.hud_obsession.filter(|&j| (1..=3).contains(&j)) {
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
                    if rows[oi].name_slot.is_none()
                        && rows[oi].bound_slot.is_none()
                        && !slot_taken_by_other
                        && (self.hud_occluded[obs_slot] || raw_scores[oi][obs_slot] >= 0.35)
                    {
                        obsession_anchor[oi] = Some(obs_slot);
                    }
                }
            }
        }
        let has_explicit_anchor = obsession_anchor.iter().any(Option::is_some) || name_slots != 0;
        let bound: [Option<usize>; 4] = std::array::from_fn(|i| {
            let row = rows.get(i)?;
            row.name_slot
                .or(obsession_anchor[i])
                .or_else(|| row.bound_slot.filter(|&j| name_slots & (1 << j) == 0))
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
                || row.name_slot.is_some()
                || obsession_anchor[i].is_some()
            {
                continue;
            }
            let Some(tab) = &row.portrait else { continue };
            for (j, looks) in self.hud_portraits.iter().enumerate() {
                if (j == 0 && rows.len() == 3)
                    || slots.contains(&Some(j))
                    || reserved & (1 << j) != 0
                {
                    continue;
                }
                fallback[i][j] = looks
                    .iter()
                    .filter(|look| look.damage.as_ref().is_some_and(|damage| damage.iter().any(|&p| p)))
                    .fold(-1.0f32, |best, look| best.max(tab.compare(look, true)));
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
        if (allow_unanchored_pigeonhole || has_explicit_anchor)
            && rows.len() == 3
            && slots[..3].iter().flatten().count() == 2
        {
            let row = slots[..3].iter().position(Option::is_none).unwrap();
            let hud = (1..=3).find(|&j| !slots.contains(&Some(j))).unwrap();
            if (self.hud_occluded[hud] || raw_scores[row][hud] >= 0.30)
                && rows.iter().enumerate().all(|(i, r)| {
                    i == row
                        || ((r.name_slot.is_some() || obsession_anchor[i].is_some() || !still_ambiguous[i])
                            && slots[i].is_some_and(|j| effective_scores[i][j] >= 0.55))
                })
            {
                slots[row] = Some(hud);
            }
        }
        (slots, still_ambiguous)
    }

    fn assign_pending_rows(&mut self) -> bool {
        if self.pending_rows.is_empty() { return false; }
        let (slots, _) = self.solve_row_assignments(&self.pending_rows, true);
        self.unresolved_rows = self.pending_rows.iter().zip(slots).any(|(row, owner)| {
            owner.is_none() && row.tiles.iter().any(Option::is_some)
        });
        if !self.unresolved_rows
            && self.pending_rows.len() == 3
            && self.pending_rows.iter().all(|row| row.tiles.iter().any(Option::is_some))
        {
            self.last_tab_read_complete = true;
        }
        if self.is_demo && !slots.iter().zip(&self.pending_rows).any(|(owner, row)| {
            owner.is_some_and(|j| j != 0) && row.tiles.iter().any(Option::is_some)
        }) {
            return false;
        }
        self.is_demo = false;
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
                (Some(slot), Some(tiles)) => slot.tiles.iter().zip(tiles).all(|(old, new)| match (old, new) {
                    (None, None) => true,
                    (Some(a), Some(b)) => a.catalog_id == b.catalog_id && a.rgba == b.rgba,
                    _ => false,
                }),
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

fn band_colours_excluding_portrait(
    frame: &Frame,
    x: i32,
    y: i32,
    w: i32,
    h: i32,
    pcx: i32,
    pcy: i32,
    pr: i32,
) -> (f32, f32, f32, f32) {
    let left = x.clamp(0, frame.width as i32);
    let top = y.clamp(0, frame.height as i32);
    let right = x.saturating_add(w).clamp(0, frame.width as i32);
    let bottom = y.saturating_add(h).clamp(0, frame.height as i32);
    let pr2 = pr.saturating_mul(pr);
    let step = ((frame.height / 540).max(2)) as usize;
    let (mut blue, mut gold, mut red, mut slate, mut total) = (0u32, 0u32, 0u32, 0u32, 0u32);
    for yy in (top..bottom).step_by(step) {
        let dy = yy - pcy;
        let dy2 = dy.saturating_mul(dy);
        let row = frame.row_bytes(yy as u32);
        for xx in (left..right).step_by(step) {
            let dx = xx - pcx;
            if dx.saturating_mul(dx) + dy2 <= pr2 {
                continue;
            }
            let off = (xx as usize) * 4;
            let (b, g, r) = (row[off], row[off + 1], row[off + 2]);
            let max_c = b.max(g).max(r);
            total += 1;
            // Fast integer prefilter: all four classes require V >= 24; pure grays skip float HSV entirely.
            if max_c < 24 {
                continue;
            }
            let min_c = b.min(g).min(r);
            if max_c == min_c {
                slate += u32::from(max_c >= 26 && max_c <= 168);
                continue;
            }
            let (hh, ss, vv) = bgr_to_hsv_cv(b, g, r);
            // ReShade-resilient ceilings: Vibrance/Curves/LiftGammaGain raise Tab band S & V above stock!
            blue += u32::from((76..=124).contains(&hh) && (14..=148).contains(&ss) && (24..=158).contains(&vv));
            gold += u32::from((6..=42).contains(&hh) && ss >= 34 && vv >= 48);
            red += u32::from(!(8..=172).contains(&hh) && ss > 145 && vv > 60);
            slate += u32::from(ss <= 95 && (26..=168).contains(&vv));
        }
    }
    let total = total.max(1);
    (
        blue as f32 / total as f32,
        gold as f32 / total as f32,
        red as f32 / total as f32,
        slate as f32 / total as f32,
    )
}

/// Symmetric 4-quadrant diamond border alignment score so Tier-3 white ticks (`III`) never bias centering.
fn perk_center_symmetry_score(frame: &Frame, cx: i32, cy: i32, half: i32) -> f32 {
    let ext = ((half as f32 * 1.18).ceil() as i32).max(half + 4).max(12);
    let crop = frame.crop(cx - ext, cy - ext, ext * 2, ext * 2);
    if !crop.is_valid() || crop.width != (ext * 2) as u32 || crop.height != (ext * 2) as u32 {
        return f32::NEG_INFINITY;
    }
    let c = ext as f32;
    let h = half as f32;
    let mut in_sum = [0.0f32; 4];
    let mut in_cnt = [0u32; 4];
    let mut out_sum = [0.0f32; 4];
    let mut out_cnt = [0u32; 4];
    let step = (((half + 6) / 18).max(1)) as usize;
    for y in (0..crop.height).step_by(step) {
        let dy = y as f32 + 0.5 - c;
        for x in (0..crop.width).step_by(step) {
            let dx = x as f32 + 0.5 - c;
            let d = dx.abs() + dy.abs();
            let q = (usize::from(dy >= 0.0) << 1) | usize::from(dx >= 0.0);
            if (h * 0.58..=h * 0.84).contains(&d) {
                let (b, g, r) = crop.pixel_bgr(x, y);
                let (_, s, v) = bgr_to_hsv_cv(b, g, r);
                // Weight colored rarity fill rather than white `III` ticks so all 4 edges balance evenly!
                let rarity_energy = (s as f32 * 0.65) + (v.min(180) as f32 * 0.35);
                in_sum[q] += rarity_energy;
                in_cnt[q] += 1;
            } else if (h * 0.96..=h * 1.15).contains(&d) {
                let (b, g, r) = crop.pixel_bgr(x, y);
                let (_, s, v) = bgr_to_hsv_cv(b, g, r);
                let outer_energy = (s as f32 * 0.65) + (v as f32 * 0.35);
                out_sum[q] += outer_energy;
                out_cnt[q] += 1;
            }
        }
    }
    let mut edge_drops = [0.0f32; 4];
    for q in 0..4 {
        if in_cnt[q] == 0 || out_cnt[q] == 0 {
            return f32::NEG_INFINITY;
        }
        edge_drops[q] = (in_sum[q] / in_cnt[q] as f32) - (out_sum[q] / out_cnt[q] as f32);
    }
    let min_drop = edge_drops.into_iter().fold(f32::INFINITY, f32::min);
    let sum_drop: f32 = edge_drops.iter().sum();
    // Reward the shift where ALL 4 edges cleanly step down into the slate background simultaneously!
    min_drop * 2.2 + sum_drop * 0.25
}

/// Strict real DBD perk diamond detector:
/// Requires ALL 4 invariants so solid yellow/gold UI bars or flat patches are NEVER falsely captured:
/// 1. Colored DBD perk rarity fill inside the diamond (amber/green/blue/purple)
/// 2. Crisp white perk artwork pixels (`5%..82%`) inside the diamond
/// 3. High internal luminance contrast (`std_dev >= 26.0`)
/// 4. Dark Tab slate backdrop in the 4 outer corners outside the 45° rotated diamond (`mean_v <= 118.0`)
/// A saturated red notification can cover the original perk without hiding all of its rarity fill.
pub fn perk_diamond_score(frame: &Frame, cx: i32, cy: i32, half: i32) -> f32 {
    perk_diamond_score_step(frame, cx, cy, half, 1)
}

fn perk_diamond_score_step(frame: &Frame, cx: i32, cy: i32, half: i32, min_step: usize) -> f32 {
    let crop = frame.crop(cx - half, cy - half, half * 2, half * 2);
    if !crop.is_valid() || crop.width < 12 || crop.height < 12 {
        return 0.0;
    }
    let w = crop.width as f32;
    let h = crop.height as f32;
    let hw = w * 0.5;
    let hh = h * 0.5;
    let inner_lim = w.min(h) * 0.36;
    let outer_lim = w.min(h) * 0.54;

    let mut rarity_px = 0u32;
    let mut red_px = 0u32;
    let mut white_px = 0u32;
    let mut inner_cnt = 0u32;
    let mut luma_sum = 0.0f64;
    let mut luma_sq = 0.0f64;

    let mut corner_v_sum = 0.0f64;
    let mut corner_cnt = 0u32;

    // Adaptive subsampling keeps 1080p bit-exact (step=1) while accelerating 1440p/4K and Stage 1 coarse search!
    let step = (((half + 6) / 24).max(min_step as i32)) as usize;
    for y in (0..crop.height).step_by(step) {
        for x in (0..crop.width).step_by(step) {
            let d = (x as f32 + 0.5 - hw).abs() + (y as f32 + 0.5 - hh).abs();
            if d <= inner_lim {
                let (b, g, r) = crop.pixel_bgr(x, y);
                let (hue, sat, val) = bgr_to_hsv_cv(b, g, r);
                inner_cnt += 1;
                let luma = 0.114 * b as f64 + 0.587 * g as f64 + 0.299 * r as f64;
                luma_sum += luma;
                luma_sq += luma * luma;

                if (sat <= 72 && val >= 160) || (sat <= 108 && val >= 178 && luma >= 156.0) {
                    white_px += 1;
                } else if sat >= 46 && val >= 38 {
                    // Valid DBD perk rarity hues: Tier 1 yellow/amber, Tier 2 green, blue, Tier 3 purple
                    // (closes hue == 39 gap while preserving red notification rejection at hue <= 11 or >= 166)
                    let is_perk_hue = (14..=165).contains(&hue);
                    if is_perk_hue {
                        rarity_px += 1;
                    } else if !(12..=165).contains(&hue) && sat >= 110 {
                        red_px += 1;
                    }
                }
            } else if d >= outer_lim {
                let (b, g, r) = crop.pixel_bgr(x, y);
                corner_cnt += 1;
                corner_v_sum += b.max(g).max(r) as f64;
            }
        }
    }

    if inner_cnt < 24 || corner_cnt < 12 || red_px * 8 > inner_cnt {
        return 0.0;
    }
    let rarity_frac = rarity_px as f32 / inner_cnt as f32;
    let white_frac = white_px as f32 / inner_cnt as f32;
    let mean = luma_sum / inner_cnt as f64;
    let var = (luma_sq / inner_cnt as f64 - mean * mean).max(0.0);
    let luma_std = var.sqrt() as f32;
    let corner_mean_v = (corner_v_sum / corner_cnt as f64) as f32;

    let standard_perk = rarity_frac >= 0.15 && (0.06..=0.66).contains(&white_frac);
    let thin_glyph_perk = rarity_frac >= 0.21 && (0.042..0.06).contains(&white_frac) && luma_std >= 27.0;
    let dense_white_perk = rarity_frac >= 0.09 && (0.64..=0.82).contains(&white_frac) && luma_std >= 40.0;
    if !standard_perk && !thin_glyph_perk && !dense_white_perk {
        return 0.0;
    }
    if luma_std < 25.0 {
        return 0.0;
    }
    // Allow slightly brighter translucent Tab corners under lifted-gamma ReShade / snow maps
    // when the inner diamond still has strong rarity + contrast above the backdrop!
    let max_corner_v = if rarity_frac >= 0.20 && luma_std >= 32.0 && (mean as f32 - corner_mean_v) >= 16.0 {
        148.0
    } else if rarity_frac >= 0.20 && luma_std >= 32.0 {
        130.0
    } else {
        120.0
    };
    if corner_mean_v > max_corner_v {
        return 0.0;
    }

    // Score prefers crisp white glyph + dark corners + rich rarity fill
    let dark_corner_bonus = ((120.0 - corner_mean_v) / 120.0).clamp(0.0, 1.0);
    let contrast_bonus = (luma_std / 80.0).clamp(0.0, 1.0);
    0.45 * rarity_frac.min(0.75) + 0.35 * white_frac.min(0.45) + 0.20 * dark_corner_bonus + 0.15 * contrast_bonus
}

fn capture_diamond_tile(frame: &Frame, cx: i32, cy: i32, half: i32) -> Option<CapturedTile> {
    let crop = frame.crop(cx - half, cy - half, half * 2, half * 2);
    if !crop.is_valid() {
        return None;
    }
    let w = crop.width;
    let h = crop.height;
    let mut rgba = vec![0u8; (w * h * 4) as usize];
    let hw = w as f32 * 0.5;
    let hh = h as f32 * 0.5;
    // Strip outer Tab slate frame (`> 0.885 * hw`) and clamp outer RGB inward so Lanczos3
    // resampling never bleeds black/gray background into the perk diamond edges!
    let rad = hw.min(hh) * 0.885;
    let clamp_rad = (rad - 1.2).max(4.0);
    for y in 0..h {
        let dy = y as f32 + 0.5 - hh;
        for x in 0..w {
            let dx = x as f32 + 0.5 - hw;
            let d = dx.abs() + dy.abs();
            let i = ((y * w + x) * 4) as usize;
            if d <= rad {
                let (b, g, r) = crop.pixel_bgr(x, y);
                rgba[i] = r;
                rgba[i + 1] = g;
                rgba[i + 2] = b;
                rgba[i + 3] = 255;
            } else {
                let scale = clamp_rad / d.max(0.001);
                let sx = (hw + dx * scale - 0.5).round().clamp(0.0, (w - 1) as f32) as u32;
                let sy = (hh + dy * scale - 0.5).round().clamp(0.0, (h - 1) as f32) as u32;
                let (b, g, r) = crop.pixel_bgr(sx, sy);
                rgba[i] = r;
                rgba[i + 1] = g;
                rgba[i + 2] = b;
                rgba[i + 3] = 0;
            }
        }
    }
    Some(CapturedTile { width: w, height: h, rgba, catalog_id: None, demo: false })
}

fn cached_sharpened_tile(tile: &CapturedTile, target_u: u32) -> Option<std::sync::Arc<Vec<u8>>> {
    use std::collections::HashMap;
    use std::sync::{Arc, Mutex, OnceLock};

    static CACHE: OnceLock<Mutex<HashMap<(u64, u32), Arc<Vec<u8>>>>> = OnceLock::new();
    let mut hash = 0xcbf2_9ce4_8422_2325u64 ^ ((tile.width as u64) << 32) ^ (tile.height as u64);
    for &b in tile.rgba.iter().step_by(7) {
        hash ^= u64::from(b);
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    let key = (hash, target_u);
    let map_lock = CACHE.get_or_init(|| Mutex::new(HashMap::new()));
    if let Ok(map) = map_lock.lock() {
        if let Some(hit) = map.get(&key) {
            return Some(Arc::clone(hit));
        }
    }

    let mut src_rgba = tile.rgba.clone();
    let sw = tile.width;
    let sh = tile.height;
    let shw = sw as f32 * 0.5;
    let shh = sh as f32 * 0.5;
    let srad = shw.min(shh) * 0.86;
    for y in 0..sh {
        let dy = y as f32 + 0.5 - shh;
        for x in 0..sw {
            let i = ((y * sw + x) * 4) as usize;
            if src_rgba[i + 3] == 0 && src_rgba[i] == 0 && src_rgba[i + 1] == 0 && src_rgba[i + 2] == 0 {
                let dx = x as f32 + 0.5 - shw;
                let d = (dx.abs() + dy.abs()).max(0.001);
                let k = (srad / d).min(1.0);
                let sx = (shw + dx * k - 0.5).round().clamp(0.0, (sw - 1) as f32) as u32;
                let sy = (shh + dy * k - 0.5).round().clamp(0.0, (sh - 1) as f32) as u32;
                let si = ((sy * sw + sx) * 4) as usize;
                src_rgba[i] = src_rgba[si];
                src_rgba[i + 1] = src_rgba[si + 1];
                src_rgba[i + 2] = src_rgba[si + 2];
            }
            src_rgba[i + 3] = 255;
        }
    }
    let src_img = image::RgbaImage::from_raw(sw, sh, src_rgba)?;
    let resized = image::imageops::resize(&src_img, target_u, target_u, image::imageops::FilterType::Lanczos3);
    let rw = resized.width() as i32;
    let rh = resized.height() as i32;
    let rbuf = resized.as_raw();

    let mut sharp = rbuf.clone();
    for y in 1..(rh - 1) {
        for x in 1..(rw - 1) {
            let idx = ((y * rw + x) * 4) as usize;
            let u = (((y - 1) * rw + x) * 4) as usize;
            let d = (((y + 1) * rw + x) * 4) as usize;
            let l = ((y * rw + (x - 1)) * 4) as usize;
            let r = ((y * rw + (x + 1)) * 4) as usize;
            for c in 0..3 {
                let center = rbuf[idx + c] as f32;
                let blur = (rbuf[u + c] as f32 + rbuf[d + c] as f32 + rbuf[l + c] as f32 + rbuf[r + c] as f32) * 0.25;
                sharp[idx + c] = (center + 0.28 * (center - blur)).round().clamp(0.0, 255.0) as u8;
            }
        }
    }
    let arc = Arc::new(sharp);
    if let Ok(mut map) = map_lock.lock() {
        if map.len() >= 64 {
            map.clear();
        }
        map.insert(key, Arc::clone(&arc));
    }
    Some(arc)
}

fn blit_crisp_diamond_tile(pm: &mut Pixmap, tile: &CapturedTile, cx: f32, cy: f32, diameter: f32) {
    if tile.width < 4 || tile.height < 4 || diameter < 6.0 {
        return;
    }
    let target_u = diameter.round().max(6.0) as u32;
    let Some(sharp) = cached_sharpened_tile(tile, target_u) else {
        return;
    };
    let rw = target_u as i32;
    let rh = target_u as i32;

    let pw = pm.width() as i32;
    let ph = pm.height() as i32;
    let dst = pm.data_mut();
    let ox = (cx - rw as f32 * 0.5).round() as i32;
    let oy = (cy - rh as f32 * 0.5).round() as i32;
    let clip_r = diameter * 0.485;

    for y in 0..rh {
        let py = oy + y;
        if py < 0 || py >= ph {
            continue;
        }
        let dy = (py as f32 + 0.5) - cy;
        for x in 0..rw {
            let px = ox + x;
            if px < 0 || px >= pw {
                continue;
            }
            let dx = (px as f32 + 0.5) - cx;
            let dist = dx.abs() + dy.abs();
            let cov = (clip_r + 0.5 - dist).clamp(0.0, 1.0);
            if cov <= 0.002 {
                continue;
            }
            let si = ((y * rw + x) * 4) as usize;
            let sr = sharp[si] as f32 / 255.0;
            let sg = sharp[si + 1] as f32 / 255.0;
            let sb = sharp[si + 2] as f32 / 255.0;

            let di = ((py * pw + px) * 4) as usize;
            let dr = dst[di] as f32 / 255.0;
            let dg = dst[di + 1] as f32 / 255.0;
            let db = dst[di + 2] as f32 / 255.0;
            let da = dst[di + 3] as f32 / 255.0;
            let inv = 1.0 - cov;

            dst[di] = ((sr * cov + dr * inv).clamp(0.0, 1.0) * 255.0).round() as u8;
            dst[di + 1] = ((sg * cov + dg * inv).clamp(0.0, 1.0) * 255.0).round() as u8;
            dst[di + 2] = ((sb * cov + db * inv).clamp(0.0, 1.0) * 255.0).round() as u8;
            dst[di + 3] = ((cov + da * inv).clamp(0.0, 1.0) * 255.0).round() as u8;
        }
    }

    draw_diamond_border(pm, cx, cy, diameter * 0.49);
}

struct PerksLayout {
    x: i32,
    y: i32,
    width: u32,
    height: u32,
    scale: f32,
    pitch: f32,
    diamond: f32,
    step_x: f32,
    step_y: f32,
}

pub fn teammate_perks_bounds_ex(
    cfg: &Config,
    state: &TeammatePerksState,
    game: Option<crate::capture::WindowRect>,
    hud_scale_pct: i32,
    enabled_override: bool,
    edit_override: bool,
) -> Option<(i32, i32, u32, u32)> {
    let layout = teammate_perks_layout_ex(cfg, state, game, hud_scale_pct, enabled_override, edit_override)?;
    Some((layout.x, layout.y, layout.width, layout.height))
}

fn teammate_perks_layout_ex(
    cfg: &Config,
    state: &TeammatePerksState,
    game: Option<crate::capture::WindowRect>,
    hud_scale_pct: i32,
    enabled_override: bool,
    edit_override: bool,
) -> Option<PerksLayout> {
    if !enabled_override || !(state.any_assigned() || edit_override) {
        return None;
    }
    let (gx, gy, sh) = game.map(|w| (w.x, w.y, w.height))
        .unwrap_or_else(|| (0, 0, crate::capture::primary_screen_size().1));
    let (vx, vy, vw, vh) = crate::capture::virtual_screen_bounds();
    let k = (sh as f32 / REF_H) * (hud_scale_pct as f32 / 100.0).clamp(0.65, 1.15);
    let pitch = 88.5 * k;
    let horizontal_mode = cfg.tp_layout_mode == 0;

    let size = cfg.tp_size_mode.clamp(0, 2) as usize;
    let (diamond, stack_x, stack_y) = perk_layout_metrics(horizontal_mode, size, k);

    let (cluster_w, total_h, def_x, def_y) = if horizontal_mode {
        let step_x = diamond + 4.0 * k;
        let cw = (step_x * 3.0 + diamond + 14.0).ceil() as u32;
        let th = (pitch * 2.0 + diamond + 16.0).ceil() as u32;
        let dx = if cfg.tp_position_mode == 1 || cw as f32 > (HUD_PORTRAIT_X - 42.0) * k {
            (HUD_RIGHT_X * k).round() as i32
        } else {
            ((HUD_PORTRAIT_X - 42.0) * k - cw as f32).round().max(4.0) as i32
        };
        let slot1_y = hud_y_px(HUD_PORTRAIT_Y[1], sh as f32, hud_scale_pct);
        let dy = (slot1_y - diamond * 0.5 - 8.0).round().max(2.0) as i32;
        (cw, th, dx, dy)
    } else {
        let cw = (stack_x * 2.0 + diamond + 10.0).ceil() as u32;
        let th = (pitch * 2.0 + stack_y * 2.0 + diamond + 14.0).ceil() as u32;
        let dx = if cfg.tp_position_mode == 1 {
            (HUD_RIGHT_X * k).round() as i32
        } else {
            (HUD_CLUSTER_X * k - cw as f32 * 0.5).round().max(2.0) as i32
        };
        let slot1_y = hud_y_px(HUD_PORTRAIT_Y[1], sh as f32, hud_scale_pct);
        let dy = (slot1_y - (stack_y + diamond * 0.5 + 7.0)).round().max(2.0) as i32;
        (cw, th, dx, dy)
    };

    let custom = !(cfg.teammate_perks.x == -1 && cfg.teammate_perks.y == -1);
    let ox = if custom { cfg.teammate_perks.x } else { gx + def_x }.clamp(vx, (vx + vw - cluster_w as i32).max(vx));
    let oy = if custom { cfg.teammate_perks.y } else { gy + def_y }.clamp(vy, (vy + vh - total_h as i32).max(vy));

    Some(PerksLayout {
        x: ox, y: oy, width: cluster_w.max(16), height: total_h.max(16),
        scale: k, pitch, diamond, step_x: stack_x, step_y: stack_y,
    })
}

/// Renders the horizontal or diamond layout next to the portrait HUD.
#[cfg(test)]
pub fn render_teammate_perks_overlay(
    cfg: &Config,
    state: &TeammatePerksState,
    game: Option<crate::capture::WindowRect>,
) -> Option<(Pixmap, i32, i32)> {
    render_teammate_perks_overlay_ex(
        cfg,
        state,
        game,
        cfg.hud_scale_pct,
        cfg.tp_enabled || cfg.teammate_perks.enabled,
        cfg.edit_mode,
    )
}

/// Zero-clone variant of `render_teammate_perks_overlay` taking explicit HUD scale / enable / edit overrides.
pub fn render_teammate_perks_overlay_ex(
    cfg: &Config,
    state: &TeammatePerksState,
    game: Option<crate::capture::WindowRect>,
    hud_scale_pct: i32,
    enabled_override: bool,
    edit_override: bool,
) -> Option<(Pixmap, i32, i32)> {
    let PerksLayout { x: ox, y: oy, width: cluster_w, height: total_h,
        scale: k, pitch, diamond, step_x: stack_x, step_y: stack_y } =
        teammate_perks_layout_ex(cfg, state, game, hud_scale_pct, enabled_override, edit_override)?;
    let horizontal_mode = cfg.tp_layout_mode == 0;
    let mut pm = Pixmap::new(cluster_w.max(16), total_h.max(16))?;

    for slot in 1..4 {
        let positions: [(f32, f32); 4] = if horizontal_mode {
            let cy = diamond * 0.5 + 8.0 + (slot - 1) as f32 * pitch;
            let step_x = diamond + 4.0 * k;
            let x0 = diamond * 0.5 + 7.0;
            [
                (x0, cy),
                (x0 + step_x, cy),
                (x0 + step_x * 2.0, cy),
                (x0 + step_x * 3.0, cy),
            ]
        } else {
            let cx = cluster_w as f32 * 0.5;
            let cy = stack_y + diamond * 0.5 + 7.0 + (slot - 1) as f32 * pitch;
            [
                (cx, cy + stack_y),
                (cx + stack_x, cy),
                (cx - stack_x, cy),
                (cx, cy - stack_y),
            ]
        };

        if cfg.ui_theme.is_glass() && (state.slots[slot].is_some() || edit_override) {
            let half = diamond * 0.5 + 2.0;
            let top = positions.iter().map(|pos| pos.1).fold(f32::INFINITY, f32::min) - half;
            let bottom = positions.iter().map(|pos| pos.1).fold(f32::NEG_INFINITY, f32::max) + half;
            crate::overlay::glass_plate(&mut pm, 1.0, top, cluster_w as f32 - 2.0, bottom - top, 8.0 * k);
        }
        if let Some(ref sp) = state.slots[slot] {
            for (pi, &(px, py)) in positions.iter().enumerate() {
                if let Some(tile) = sp.tiles[pi].as_ref().filter(|tile| tile.demo || tile.catalog_id.is_some()) {
                    draw_diamond_backing(&mut pm, px, py, diamond * 0.50);
                    blit_crisp_diamond_tile(&mut pm, tile, px, py, diamond);
                } else {
                    draw_empty_diamond(&mut pm, px, py, diamond * 0.45);
                }
            }
        } else if edit_override {
            for &(px, py) in &positions {
                draw_empty_diamond(&mut pm, px, py, diamond * 0.45);
            }
        }
    }

    if edit_override {
        stroke_round_rect(&mut pm, 1.0, 1.0, cluster_w as f32 - 2.0, total_h as f32 - 2.0, 6.0, 2.0, [245, 158, 11, 255]);
    }
    Some((pm, ox, oy))
}

fn draw_diamond_backing(pm: &mut Pixmap, cx: f32, cy: f32, r: f32) {
    let mut pb = PathBuilder::new();
    pb.move_to(cx, cy - r);
    pb.line_to(cx + r, cy);
    pb.line_to(cx, cy + r);
    pb.line_to(cx - r, cy);
    pb.close();
    if let Some(p) = pb.finish() {
        let mut fill = Paint::default();
        fill.set_color(Color::from_rgba8(10, 12, 16, 232));
        fill.anti_alias = true;
        pm.fill_path(&p, &fill, FillRule::Winding, Transform::identity(), None);
    }
}

fn draw_diamond_border(pm: &mut Pixmap, cx: f32, cy: f32, r: f32) {
    let mut pb = PathBuilder::new();
    pb.move_to(cx, cy - r);
    pb.line_to(cx + r, cy);
    pb.line_to(cx, cy + r);
    pb.line_to(cx - r, cy);
    pb.close();
    if let Some(p) = pb.finish() {
        let mut outer = Paint::default();
        outer.set_color(Color::from_rgba8(8, 10, 14, 215));
        outer.anti_alias = true;
        pm.stroke_path(&p, &outer, &Stroke { width: 2.2, ..Default::default() }, Transform::identity(), None);

        let mut stroke = Paint::default();
        stroke.set_color(Color::from_rgba8(212, 220, 238, 210));
        stroke.anti_alias = true;
        pm.stroke_path(&p, &stroke, &Stroke { width: 1.15, ..Default::default() }, Transform::identity(), None);
    }
}

fn draw_empty_diamond(pm: &mut Pixmap, cx: f32, cy: f32, r: f32) {
    let mut pb = PathBuilder::new();
    pb.move_to(cx, cy - r);
    pb.line_to(cx + r, cy);
    pb.line_to(cx, cy + r);
    pb.line_to(cx - r, cy);
    pb.close();
    if let Some(p) = pb.finish() {
        let mut fill = Paint::default();
        fill.set_color(Color::from_rgba8(18, 20, 28, 200));
        fill.anti_alias = true;
        pm.fill_path(&p, &fill, FillRule::Winding, Transform::identity(), None);
        let mut stroke = Paint::default();
        stroke.set_color(Color::from_rgba8(70, 78, 98, 210));
        stroke.anti_alias = true;
        pm.stroke_path(&p, &stroke, &Stroke { width: 1.2, ..Default::default() }, Transform::identity(), None);
    }
}

#[cfg(test)]
mod scoreboard_tests {
    use super::*;
    fn sample(name: &str) -> Frame {
        let image = image::open(std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join(format!("tests/fixtures/teammate-perks/{name}.png"))).unwrap().to_rgba8();
        let mut bgra = image.into_raw();
        for p in bgra.chunks_exact_mut(4) { p.swap(0, 2); }
        Frame::from_bgra(1920, 1080, bgra)
    }

    fn eyrie_scoreboard(png: &[u8]) -> Frame {
        let image = image::load_from_memory(png).unwrap().into_rgba8();
        let mut frame = Frame::from_bgra(1920, 1080, vec![65; 1920 * 1080 * 4]);
        for (x, y, pixel) in image.enumerate_pixels() {
            let offset = (((165 + y) * 1920 + 565 + x) * 4) as usize;
            frame.bgra_mut()[offset..offset + 4].copy_from_slice(&[pixel[2], pixel[1], pixel[0], 255]);
        }
        frame
    }

    fn assert_full_eyrie_read(frame: &Frame) {
        let analysis = analyze_tab_scoreboard(frame, 100);
        let counts: Vec<_> = analysis.rows.iter().map(|row| row.tiles.iter().flatten().count()).collect();
        assert_eq!(analysis.fitted_scale, Some(1.0));
        assert_eq!(counts, [4, 4, 4]);
    }

    #[test]
    fn ormond_meg_keeps_all_four_scoreboard_perks() {
        let frame = eyrie_scoreboard(include_bytes!("../tests/fixtures/teammate-perks/ormond-tab.png"));
        let result = analyze_tab_for_overlay(&frame, 100);
        assert_eq!(result.read_perks, 12);
        assert_eq!(result.rows[0].tiles[3].as_ref().unwrap().catalog_id, Some("perk_survivor_d_j_vu"));
        assert_eq!(result.rows[2].tiles[3].as_ref().unwrap().catalog_id, Some("perk_survivor_kindred"));
    }

    #[test]
    fn bright_eyrie_scoreboard_reads_all_four_perks_per_teammate() {
        let frame = eyrie_scoreboard(include_bytes!("../tests/fixtures/teammate-perks/eyrie-bright-tab.png"));
        assert_full_eyrie_read(&frame);
    }

    #[test]
    fn eyrie_scoreboard_over_bright_backdrop_does_not_fit_the_wrong_scale() {
        // The same screen blended with the matching gameplay crop to simulate the Tab transition.
        let frame = eyrie_scoreboard(include_bytes!("../tests/fixtures/teammate-perks/eyrie-tab-transition.png"));
        assert_full_eyrie_read(&frame);
    }

    #[test]
    fn reported_scoreboard_resolves_to_builtin_perk_artwork() {
        let fixture = image::load_from_memory(include_bytes!("../tests/fixtures/teammate-perks/wreckers-tab.png"))
            .unwrap().into_rgba8();
        let mut screen = image::RgbaImage::from_pixel(1920, 1080, image::Rgba([48, 48, 48, 255]));
        image::imageops::replace(&mut screen, &fixture, 583, 178);
        let mut bgra = screen.into_raw();
        for pixel in bgra.chunks_exact_mut(4) { pixel.swap(0, 2); }
        let frame = Frame::from_bgra(1920, 1080, bgra);
        let raw = analyze_tab_scoreboard(&frame, 100);
        let scores: Vec<_> = raw.rows.iter().flat_map(|row| row.tiles.iter())
            .map(|tile| tile.as_ref().and_then(crate::perk_artwork::match_details)).collect();
        let processed = analyze_tab_for_overlay(&frame, 100);
        assert_eq!(processed.read_perks, 12, "{scores:?}");
        let ids: Vec<_> = processed.rows.iter().flat_map(|row| row.tiles.iter().flatten())
            .map(|tile| tile.catalog_id.unwrap()).collect();
        assert_eq!(ids, [
            "perk_survivor_plot_twist", "perk_survivor_decisive_strike", "perk_survivor_resilience", "perk_survivor_dead_hard",
            "perk_survivor_lithe", "perk_survivor_d_j_vu", "perk_survivor_resilience", "perk_survivor_decisive_strike",
            "perk_survivor_smash_hit", "perk_survivor_sole_survivor", "perk_survivor_any_means_necessary",
            "perk_survivor_cross_examination",
        ]);
    }

    #[test]
    fn reported_letter_fragments_cannot_be_promoted_to_perk_icons() {
        let fixture = image::load_from_memory(include_bytes!("../tests/fixtures/teammate-perks/wreckers-text.png"))
            .unwrap().into_rgba8();
        let (w, h) = fixture.dimensions();
        let mut bgra = fixture.into_raw();
        for pixel in bgra.chunks_exact_mut(4) { pixel.swap(0, 2); }
        let frame = Frame::from_bgra(w, h, bgra);
        for (x, y) in [(39, 20), (17, 42)] {
            let tile = capture_diamond_tile(&frame, x, y, 17).unwrap();
            assert!(crate::perk_artwork::resolve(&tile).is_none(),
                "letter fragment looked like {:?}", crate::perk_artwork::match_details(&tile));
        }
        let tile = capture_diamond_tile(&frame, 39, 20, 17).unwrap();
        let mut state = TeammatePerksState::new();
        state.slots[1] = Some(TeammateSlotPerks { tiles: [Some(tile), None, None, None] });
        let mut cfg = Config::default();
        cfg.tp_enabled = true;
        let (rendered, ..) = render_teammate_perks_overlay(&cfg, &state, None).unwrap();
        state.slots[1].as_mut().unwrap().tiles[0] = None;
        let (empty, ..) = render_teammate_perks_overlay(&cfg, &state, None).unwrap();
        assert_eq!(rendered.data(), empty.data(), "raw text must render exactly like an unknown slot");
    }

    #[test]
    fn a_corrected_owner_cannot_inherit_a_missing_perk_from_a_conflicting_owner() {
        let frame = sample("pair02");
        let mut state = TeammatePerksState::new();
        let mut first = analyze_tab_scoreboard(&frame, 100);
        for (row, slot) in first.rows.iter_mut().zip([1, 2, 3]) {
            row.name_slot = Some(slot);
        }
        state.apply_tab_analysis(first);

        let mut correction = analyze_tab_scoreboard(&frame, 100);
        for (row, slot) in correction.rows.iter_mut().zip([2, 1, 3]) {
            row.name_slot = Some(slot);
        }
        correction.rows[0].tiles[0] = None;
        state.apply_tab_analysis(correction);
        assert!(state.slots[2].as_ref().unwrap().tiles[0].is_none());
    }

    #[test]
    fn scoreboard_rejects_red_notification_text_and_recovers_the_true_perk() {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/teammate-perks");
        let scoreboard = image::open(root.join("terrifier-scoreboard-perks.png")).unwrap().into_rgba8();
        let notification = image::open(root.join("terrifier-invalid-perk.png")).unwrap().into_rgba8();
        let mut clean = Frame::from_bgra(1920, 1080, vec![48; 1920 * 1080 * 4]);
        for (x, y, pixel) in scoreboard.enumerate_pixels() {
            let offset = (((178 + y) * 1920 + 583 + x) * 4) as usize;
            clean.bgra_mut()[offset..offset + 4].copy_from_slice(&[pixel[2], pixel[1], pixel[0], 255]);
        }
        let clean_read = analyze_tab_scoreboard(&clean, 100);
        assert_eq!(clean_read.rows.len(), 3);
        assert_eq!(clean_read.read_perks, 12);
        let expected_perk = clean_read.rows[1].tiles[1].as_ref().unwrap().rgba.clone();

        let mut obscured = clean;
        for dy in -18i32..=18 {
            for dx in -18i32..=18 {
                if dx.abs() + dy.abs() <= 18 {
                    let pixel = notification.get_pixel((21 + dx) as u32, (23 + dy) as u32);
                    let offset = (((484 + dy) * 1920 + 798 + dx) * 4) as usize;
                    obscured.bgra_mut()[offset..offset + 4].copy_from_slice(&[pixel[2], pixel[1], pixel[0], 255]);
                }
            }
        }
        let read = analyze_tab_scoreboard(&obscured, 100);
        assert_eq!(read.rows.len(), 3);
        assert_eq!(read.read_perks, 11);
        assert!(read.rows[1].tiles[1].is_none(), "notification text cannot replace a perk");
        for (before, after) in clean_read.rows.iter().zip(&read.rows) {
            for (expected, captured) in before.tiles.iter().zip(&after.tiles) {
                if let Some(captured) = captured {
                    assert_eq!(expected.as_ref().unwrap().rgba, captured.rgba, "other perks must stay aligned");
                }
            }
        }
        let mut state = TeammatePerksState::new();
        state.apply_tab_analysis(read);
        state.apply_tab_analysis(clean_read);
        assert_eq!(state.pending_rows[1].tiles[1].as_ref().unwrap().rgba, expected_perk);
    }

    #[test]
    fn cluster_separates_diamonds_within_and_between_hud_rows() {
        for size in 0..3 {
            for scale in [0.65, 1.0, 1.15, 1.5] {
                let (diameter, x, y) = perk_layout_metrics(false, size, scale);
                assert!(2.0 * y - diameter >= 3.0 * scale);
                assert!((88.5 * scale) - 2.0 * y - diameter >= 3.0 * scale);
                assert!(x + y - diameter >= 3.0 * scale);
                assert!(2.0 * x - diameter >= 3.0 * scale);
            }
        }
    }

    #[test]
    fn large_row_fits_four_sixty_pixel_icons_clear_of_the_hud() {
        let mut tp = TeammatePerksState::new();
        tp.toggle_demo();
        let cfg = Config { tp_enabled: true, tp_layout_mode: 0, tp_size_mode: 1,
                           tp_position_mode: 1, ..Config::default() };
        let (vx, vy, _, _) = crate::capture::virtual_screen_bounds();
        let game = crate::capture::WindowRect { hwnd: 0, pid: 0, x: vx, y: vy, width: 1920, height: 1080 };
        let (image, x, _) = render_teammate_perks_overlay(&cfg, &tp, Some(game)).unwrap();
        assert_eq!(x - vx, 330);
        assert_eq!(image.width(), 60 * 4 + 4 * 3 + 14);
    }

    #[test]
    fn live_match_recovers_late_portrait_and_keeps_perks_already_assigned() {
        let hud = sample("live-hudslice");
        let tab = sample("live-tabslice");
        let mut tp = TeammatePerksState::new();

        // Ash's HUD portrait is covered by a hook icon in this frame, and
        // Geralt was occluded just before the read. Only Eleven is available.
        tp.update_hud_portraits(&hud, 100, [false, true, true, false]);
        assert!(tp.try_read_tab_scoreboard(&tab, 100));
        assert!(tp.slots[1].is_none() && tp.slots[2].is_none());
        assert_eq!(tp.slots[3].as_ref().unwrap().tiles.iter().flatten().count(), 4);

        assert!(tp.has_full_scoreboard_read());
        assert!(tp.update_hud_portraits(&hud, 100, [false, false, true, false]));
        assert_eq!(tp.slots[1].as_ref().unwrap().tiles.iter().flatten().count(), 4);
        assert_eq!(tp.slots[2].as_ref().unwrap().tiles.iter().flatten().count(), 4);
        assert!(tp.scoreboard_read_complete());
        assert!(tp.clear_if_match_ended());
        assert!(tp.pending_rows.is_empty() && !tp.any_assigned());
    }

    #[test]
    fn injured_live_portrait_recovers_the_correct_loadout() {
        let mut tp = TeammatePerksState::new();
        let hud = sample("live-hudslice-injured");
        let tab = sample("live-tabslice");
        tp.update_hud_portraits(&hud, 100, [false; 4]);
        assert!(tp.try_read_tab_scoreboard(&tab, 100));
        assert_eq!(tp.slots[1].as_ref().unwrap().tiles.iter().flatten().count(), 4);
        // First perk in Geralt's row: mirrored white figure over a low horizontal stripe.
        let tile = tp.slots[1].as_ref().unwrap().tiles[0].as_ref().unwrap();
        let original = capture_diamond_tile(&tab, 744, 597, 26).unwrap();
        let mut original_match = false;
        for dy in -4..=4 {
            for dx in -4..=4 {
                let candidate = capture_diamond_tile(&tab, 744 + dx, 597 + dy, 26).unwrap();
                original_match |= candidate.rgba == tile.rgba;
            }
        }
        assert!(original_match || original.rgba == tile.rgba, "the injured slot got the wrong Tab row");
    }

    #[test]
    fn game_exit_forgets_cached_portraits_before_next_scoreboard() {
        let frame = sample("pair02");
        let mut tp = TeammatePerksState::new();
        tp.update_hud_portraits(&frame, 100, [false; 4]);
        assert!(tp.clear_if_match_ended());
        assert!(!tp.try_read_tab_scoreboard(&frame, 100));
        assert!(!tp.any_assigned());
        tp.clear();
        tp.toggle_demo();
        assert!(!tp.clear_if_match_ended() && tp.any_assigned());
    }

    #[test]
    fn delayed_hud_resolves_only_visible_portraits() {
        let frame = sample("pair02");
        let mut tp = TeammatePerksState::new();
        assert!(!tp.try_read_tab_scoreboard(&frame, 100));
        assert!(!tp.any_assigned());
        assert!(tp.update_hud_portraits(&frame, 100, [false, true, false, false]));
        assert!(tp.slots[1].is_some(), "the two known teammates determine the only occluded owner");
        assert!(tp.slots[2].is_some() && tp.slots[3].is_some());
        assert!(!tp.update_hud_portraits(&frame, 100, [false; 4]));
        assert!(tp.slots[1].is_some());
        assert!(!tp.unresolved_rows);
    }

    #[test]
    fn real_duplicate_portraits_get_their_own_perks_by_name() {
        let tab = sample("10_3_duplicate_portraits_tab");
        let hud = sample("10_3_duplicate_portraits_hud");
        let mut state = TeammatePerksState::new();
        state.update_hud_portraits(&hud, 100, [false; 4]);
        let mut analysis = analyze_tab_scoreboard(&tab, 100);
        let old = state.apply_tab_analysis(analyze_tab_scoreboard(&tab, 100));
        assert_eq!((old.read_perks, old.assigned_perks), (12, 4));
        let ocr = WinOcr::new();
        if !ocr.installed_languages().iter().any(|tag| tag.starts_with("en")) {
            return;
        }
        analysis.resolve_duplicate_names(&hud, 100, &ocr);
        assert_eq!(analysis.rows.iter().map(|r| r.name_slot).collect::<Vec<_>>(), [Some(1), None, Some(3)]);
        let first_perk = analysis.rows[0].tiles[0].as_ref().unwrap().rgba.clone();
        let last_perk = analysis.rows[2].tiles[0].as_ref().unwrap().rgba.clone();
        assert_ne!(first_perk, last_perk);
        state.apply_tab_analysis(analysis);
        assert_eq!(state.hud_summary(), (12, 3, 4));
        assert_eq!(state.slots[1].as_ref().unwrap().tiles[0].as_ref().unwrap().rgba, first_perk);
        assert_eq!(state.slots[3].as_ref().unwrap().tiles[0].as_ref().unwrap().rgba, last_perk);
    }

    #[test]
    fn identical_portraits_do_not_swap_loadouts() {
        let frame = sample("pair02");
        let mut tp = TeammatePerksState::new();
        tp.update_hud_portraits(&frame, 100, [false; 4]);
        tp.hud_portraits[1] = tp.hud_portraits[2].clone();
        assert!(tp.try_read_tab_scoreboard(&frame, 100));
        assert!(tp.slots[1].is_none() && tp.slots[2].is_none());
        assert!(tp.slots[3].is_some());
        assert!(tp.clear_if_match_ended());
        assert!(!tp.update_hud_portraits(&frame, 100, [false; 4]));
        assert!(!tp.any_assigned());
    }

    #[test]
    fn a_single_visible_perk_maps_to_its_owner() {
        let mut frame = sample("pair02");
        let mut previous = TeammatePerksState::new();
        previous.update_hud_portraits(&frame, 100, [false; 4]);
        assert!(previous.try_read_tab_scoreboard(&frame, 100));
        let previous_tile = previous.slots[2].as_ref().unwrap().tiles[0].as_ref().unwrap().rgba.clone();
        for (row, &cy) in TAB_ROWS_Y.iter().enumerate() {
            for (perk, &cx) in TAB_PERK_X.iter().enumerate() {
                if row == 1 && perk == 2 { continue; }
                let w = frame.width as usize;
                for y in cy as usize - 27..=cy as usize + 27 {
                    let start = (y * w + cx as usize - 27) * 4;
                    for pixel in frame.bgra_mut()[start..start + 54 * 4].chunks_exact_mut(4) {
                        pixel.copy_from_slice(&[28, 23, 20, 255]);
                    }
                }
            }
        }
        let mut tp = TeammatePerksState::new();
        tp.update_hud_portraits(&frame, 100, [false; 4]);
        assert!(tp.try_read_tab_scoreboard(&frame, 100));
        assert!(tp.slots[1].is_none() && tp.slots[3].is_none());
        let tiles = &tp.slots[2].as_ref().unwrap().tiles;
        assert!(tiles[2].is_some());
        assert_eq!(tiles.iter().flatten().count(), 1);
        assert!(!tp.has_full_scoreboard_read());
        assert!(!previous.try_read_tab_scoreboard(&frame, 100));
        let retained = previous.slots[2].as_ref().unwrap().tiles[0].as_ref().unwrap();
        assert_eq!(retained.rgba, previous_tile);
    }

    #[test]
    fn game_window_controls_automatic_perk_position() {
        use crate::capture::WindowRect;
        let mut tp = TeammatePerksState::new();
        tp.toggle_demo();
        let mut cfg = Config::default();
        cfg.tp_enabled = true;
        let (vx, vy, _, _) = crate::capture::virtual_screen_bounds();
        let window = WindowRect { hwnd: 0, pid: 0, x: vx, y: vy, width: 800, height: 450 };
        for mode in [0, 1] {
            cfg.tp_layout_mode = mode;
            let (pix, x, y) = render_teammate_perks_overlay(&cfg, &tp, Some(window)).unwrap();
            let moved = WindowRect { x: vx + 51, y: vy + 64, ..window };
            let (same, mx, my) = render_teammate_perks_overlay(&cfg, &tp, Some(moved)).unwrap();
            assert_eq!((mx - x, my - y), (51, 64));
            assert_eq!(same.data(), pix.data());
            let taller = WindowRect { height: 600, ..window };
            let (large, _, _) = render_teammate_perks_overlay(&cfg, &tp, Some(taller)).unwrap();
            assert!(large.height() > pix.height());
        }
        cfg.teammate_perks.x = vx + 35;
        cfg.teammate_perks.y = vy + 41;
        let (_, x, y) = render_teammate_perks_overlay(&cfg, &tp, Some(window)).unwrap();
        assert_eq!((x, y), (vx + 35, vy + 41));
    }

    #[test]
    fn centered_scoreboard_and_hud_map_all_teammates_in_a_tall_window() {
        let source = sample("pair02");
        let mut tp = TeammatePerksState::new();
        let rgb = image::RgbaImage::from_raw(source.width, source.height, source.contiguous_bgra().into_owned()).unwrap();
        let scaled = image::imageops::resize(&rgb, 1440, 810, image::imageops::FilterType::Triangle);
        let mut canvas = image::RgbaImage::new(1440, 1080);
        image::imageops::replace(&mut canvas, &scaled, 0, 135);
        let frame = Frame::from_bgra(1440, 1080, canvas.into_raw());
        let strip = frame.crop(0, 0, 518, 1080).into_hud_view(1440);
        assert_eq!((strip.origin_y, strip.height), (135, 810));
        tp.update_hud_portraits(&strip, 100, [false; 4]);
        assert!(tp.try_read_tab_scoreboard(&frame, 100));
        for slot in &tp.slots[1..] {
            assert_eq!(slot.as_ref().unwrap().tiles.iter().flatten().count(), 4);
        }
    }

    #[test]
    fn real_perks_follow_portraits_from_tab_to_hud() {
        for pair in ["pair02", "pair03"] {
            let frame = sample(pair);
            let mut tp = TeammatePerksState::new();
            tp.update_hud_portraits(&frame, 100, [false; 4]);
            assert!(tp.try_read_tab_scoreboard(&frame, 100), "{pair}");
            // Annotated order from the AutoBloodWeb screenshot pairs: Tab rows 4, 2, 3.
            for (slot, row) in [(1, 3), (2, 1), (3, 2)] {
                let captured = &tp.slots[slot].as_ref().expect("mapped portrait").tiles;
                for (i, tile) in captured.iter().enumerate() {
                    if pair == "pair03" && row == 1 && i == 3 {
                        assert!(tile.is_none(), "empty slot read as a perk");
                        continue;
                    }
                    let tile = tile.as_ref().unwrap_or_else(|| panic!("missing {pair} slot {slot} perk {i}"));
                    // Compare central artwork with the original row, allowing recentering.
                    let mut best = f32::MAX;
                    for dy in -6..=6 {
                        for dx in -6..=6 {
                            let mut error = 0;
                            for y in -9..=9 {
                                for x in -9..=9 {
                                    let k = (((tile.height as i32 / 2 + y) * tile.width as i32 + tile.width as i32 / 2 + x) * 4) as usize;
                                    let (b,g,r) = frame.pixel_bgr((TAB_PERK_X[i] as i32 + x + dx) as u32, (TAB_ROWS_Y[row] as i32 + y + dy) as u32);
                                    error += tile.rgba[k].abs_diff(r) as u32 + tile.rgba[k+1].abs_diff(g) as u32 + tile.rgba[k+2].abs_diff(b) as u32;
                                }
                            }
                            best = best.min(error as f32 / (19.0 * 19.0 * 3.0));
                        }
                    }
                    assert!(best < 8.0, "{pair} slot {slot} perk {i}, artwork mismatch {best}");
                }
            }
        }
    }

    #[test]
    fn reported_matches_assign_each_of_the_four_icons_to_the_right_hud_slot() {
        fn place(crop: &[u8], x: i64, y: i64) -> Frame {
            let crop = image::load_from_memory(crop).unwrap().into_rgba8();
            let mut canvas = image::RgbaImage::from_pixel(1920, 1080, image::Rgba([48, 48, 48, 255]));
            image::imageops::replace(&mut canvas, &crop, x, y);
            let mut pixels = canvas.into_raw();
            for pix in pixels.chunks_exact_mut(4) { pix.swap(0, 2); }
            Frame::from_bgra(1920, 1080, pixels)
        }
        let mut state = TeammatePerksState::new();
        for (tab_bytes, hud_bytes, order, occluded, expected) in [
            (
                include_bytes!("../tests/fixtures/teammate-perks/dec1-coal-tab.png").as_slice(),
                include_bytes!("../tests/fixtures/teammate-perks/dec1-coal-hud.png").as_slice(),
                [2, 0, 1], [false; 4],
                [
                    ["dead_hard", "five_moves_ahead", "iron_will", "resurgence"],
                    ["dead_hard", "dramaturgy", "plot_twist", "decisive_strike"],
                    ["lithe", "kindred", "d_j_vu", "we_ll_make_it"],
                ],
            ),
            (
                include_bytes!("../tests/fixtures/teammate-perks/dec1-midwich-tab.png").as_slice(),
                include_bytes!("../tests/fixtures/teammate-perks/dec1-midwich-hud.png").as_slice(),
                [2, 0, 1], [false, true, false, false],
                [
                    ["dead_hard", "dramaturgy", "plot_twist", "decisive_strike"],
                    ["left_behind", "sole_survivor", "diversion", "d_j_vu"],
                    ["urban_evasion", "kindred", "bond", "iron_will"],
                ],
            ),
        ] {
            state.clear_if_match_ended();
            assert!(!state.any_assigned());
            let tab = place(tab_bytes, 583, 178);
            let hud = place(hud_bytes, 88, 407);
            state.update_hud_portraits(&hud, 100, occluded);
            let raw = analyze_tab_scoreboard(&tab, 100);
            let diagnostics: Vec<_> = raw.rows.iter().map(|row| row.tiles.iter()
                .map(|tile| tile.as_ref().and_then(crate::perk_artwork::match_details)).collect::<Vec<_>>()).collect();
            let resolved = analyze_tab_for_overlay(&tab, 100);
            assert_eq!(resolved.read_perks, 12, "{diagnostics:?}");
            state.apply_tab_analysis(resolved);
            assert_eq!(state.hud_summary().0, 12, "{diagnostics:?}");
            for (slot, expected_ids) in expected.into_iter().enumerate() {
                let tiles = &state.slots[slot + 1].as_ref().unwrap().tiles;
                let ids = |tiles: &[Option<CapturedTile>; 4]| tiles.each_ref().map(|tile| {
                    tile.as_ref().unwrap().catalog_id.unwrap().strip_prefix("perk_survivor_").unwrap()
                });
                assert_eq!(ids(tiles), expected_ids);
                assert_eq!(ids(&state.pending_rows[order[slot]].tiles), expected_ids);
            }
        }
    }

    #[test]
    fn a_new_owner_mapping_replaces_a_wrong_slot_and_survives_reordered_tab_rows() {
        let frame = sample("pair02");
        let mut state = TeammatePerksState::new();
        let mut first = analyze_tab_scoreboard(&frame, 100);
        for (row, slot) in first.rows.iter_mut().zip([1, 2, 3]) {
            row.name_slot = Some(slot);
        }
        let wrong = first.rows[0].tiles[0].as_ref().unwrap().rgba.clone();
        state.apply_tab_analysis(first);
        assert_eq!(state.slots[1].as_ref().unwrap().tiles[0].as_ref().unwrap().rgba, wrong);

        let mut confirmed = analyze_tab_scoreboard(&frame, 100);
        for (row, slot) in confirmed.rows.iter_mut().zip([2, 3, 1]) {
            row.name_slot = Some(slot);
        }
        let correct = confirmed.rows[2].tiles[0].as_ref().unwrap().rgba.clone();
        assert_ne!(wrong, correct);
        state.apply_tab_analysis(confirmed);
        assert_eq!(state.slots[1].as_ref().unwrap().tiles[0].as_ref().unwrap().rgba, correct);

        let mut partial = analyze_tab_scoreboard(&frame, 100);
        for (row, slot) in partial.rows.iter_mut().zip([2, 3, 1]) {
            row.name_slot = Some(slot);
        }
        partial.rows[2].tiles[0] = None;
        partial.rows.rotate_left(2);
        assert!(!state.apply_tab_analysis(partial).changed);
        assert_eq!(state.slots[1].as_ref().unwrap().tiles[0].as_ref().unwrap().rgba, correct);
    }

    #[test]
    fn muted_hud_names_caged_slot_elodie_and_crisp_2x2_perks_regression() {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
        let glyph_det = crate::ds_tracker::HudGlyphDetector::load(&root.join("assets"));

        // 1. Muted gray survivor HUD nicknames (`RGB ~ 118` over `35` dark indoor wood) must report `hud_visible == true`
        //    without falsely raising `strong_in_match_hud` on endgame scoreboards.
        let mut dark_indoor = Frame::from_bgra(500, 1080, vec![34u8; 500 * 1080 * 4]);
        for &py in &HUD_PORTRAIT_Y[1..4] {
            let y_text = py as usize + 13;
            for x in (188..252).step_by(3) {
                for dy in 0..2usize {
                    let off = ((y_text + dy) * 500 + x) * 4;
                    dark_indoor.bgra_mut()[off..off + 3].fill(118);
                    dark_indoor.bgra_mut()[off + 3] = 255;
                }
            }
        }
        let (_, _, muted_vis, _) = glyph_det.scan_frame_with_strength(&dark_indoor, 100);
        assert!(muted_vis, "muted semi-transparent HUD nicknames over dark walls must keep HUD visible");

        // 2. Verify crisp Lanczos3 2x2 left-of-portraits rendering centers perk diamonds without gray border slabs.
        let hud_fix = sample("live-hudslice");
        let tab_fix = sample("live-tabslice");
        let mut tp_fix = TeammatePerksState::new();
        tp_fix.update_hud_portraits(&hud_fix, 100, [false; 4]);
        let ana_fix = analyze_tab_for_overlay(&tab_fix, 100);
        for (idx, r) in ana_fix.rows.into_iter().take(3).enumerate() {
            tp_fix.slots[idx + 1] = Some(TeammateSlotPerks { tiles: r.tiles });
        }
        let (vx, vy, _, _) = crate::capture::virtual_screen_bounds();
        let game = crate::capture::WindowRect { hwnd: 0, pid: 0, x: vx, y: vy, width: 1920, height: 1080 };
        let mut cfg = Config::default();
        cfg.tp_enabled = true;
        cfg.tp_layout_mode = 1;
        cfg.tp_size_mode = 1;
        cfg.tp_position_mode = 0;
        let (pm, ox, _) = render_teammate_perks_overlay(&cfg, &tp_fix, Some(game)).expect("rendered 2x2 overlay");
        assert!(ox - vx >= 2 && (ox - vx + pm.width() as i32) <= 96, "2x2 cluster must fit cleanly left of HUD portraits");

        // 3. If the saved Yamaoka screenshots (with Élodie Rakoto, dense-white perk, and Pyramid Head cage) are present,
        //    verify 100% assignment of all 3 teammates and all 11 perks at both native and 1080p scales!
        let up_dir = std::path::Path::new(r"C:\Users\Professional\.gemini\antigravity\brain\ab3ae201-49ef-4577-804f-8df11c70dd12\.user_uploaded");
        let tab1_path = up_dir.join("media_1795774866508_3f600224.jpg");
        if !tab1_path.exists() {
            return;
        }
        let hud1_path = up_dir.join("media_1795774878304_1044a173.jpg");
        let tab2_path = up_dir.join("media_1795774889582_fab51f84.jpg");
        let hud2_path = up_dir.join("media_1795774896701_259e3d4f.jpg");
        let load_frame = |p: &std::path::Path, target_w: u32, target_h: u32| -> Frame {
            let mut img = image::open(p).unwrap().to_rgba8();
            if (img.width(), img.height()) != (target_w, target_h) {
                img = image::imageops::resize(&img, target_w, target_h, image::imageops::FilterType::Lanczos3);
            }
            let (w, h) = img.dimensions();
            let mut bgra = img.into_raw();
            for px in bgra.chunks_exact_mut(4) { px.swap(0, 2); }
            Frame::from_bgra(w, h, bgra)
        };

        let ocr = WinOcr::new();
        for (rw, rh) in [(1920u32, 1080u32), (2560, 1440)] {
            let tab1 = load_frame(&tab1_path, rw, rh);
            let hud1 = load_frame(&hud1_path, rw, rh);
            let tab2 = load_frame(&tab2_path, rw, rh);
            let hud2 = load_frame(&hud2_path, rw, rh);

            for (tname, tframe) in [("tab1", &tab1), ("tab2", &tab2)] {
                for (hname, hframe) in [("hud1", &hud1), ("hud2", &hud2)] {
                    let (sts, _, vis, _) = glyph_det.scan_frame_with_strength(hframe, 100);
                    assert!(vis, "HUD must be visible on {hname} ({rw}x{rh})");
                    let mut occ = [false; 4];
                    for i in 0..4 { occ[i] = sts[i] != crate::ds_tracker::SurvivorHudStatus::Other; }

                    let mut tp = TeammatePerksState::new();
                    tp.update_hud_portraits(hframe, 100, occ);
                    let mut analysis = analyze_tab_scoreboard(tframe, 100);
                    assert_eq!(analysis.read_perks, 11, "{tname} must read all 11 teammate perks (3+4+4) at {rw}x{rh}");
                    let mask = tp.unresolved_row_mask(&analysis);
                    if mask.iter().any(|&b| b) {
                        analysis.resolve_names_for_rows(hframe, 100, &ocr, mask);
                    }
                    let summary = tp.apply_tab_analysis(analysis);
                    assert_eq!(summary.assigned_teammates, 3, "all 3 teammates must be assigned on {tname}+{hname} at {rw}x{rh}");
                    assert_eq!(summary.assigned_perks, 11, "all 11 perks must be assigned on {tname}+{hname} at {rw}x{rh}");
                    assert_eq!(tp.slots[1].as_ref().unwrap().tiles.iter().flatten().count(), 4);
                    assert_eq!(tp.slots[2].as_ref().unwrap().tiles.iter().flatten().count(), 3);
                    assert_eq!(tp.slots[3].as_ref().unwrap().tiles.iter().flatten().count(), 4);
                }
            }
        }

        // Verify playing AS Élodie (Élodie's dark portrait on the gold-highlighted local survivor row).
        let mut elodie_own_tab = load_frame(&tab1_path, 1920, 1080);
        let elodie_face = elodie_own_tab.crop(649 - 35, 482 - 22 - 35, 70, 70);
        for dy in 0..70 {
            for dx in 0..70 {
                let (b, g, r) = elodie_face.pixel_bgr(dx, dy);
                let idx = (((255 - 22 - 35 + dy as usize) * 1920) + (649 - 35 + dx as usize)) * 4;
                let raw = elodie_own_tab.bgra_mut();
                raw[idx] = b;
                raw[idx + 1] = g;
                raw[idx + 2] = r;
            }
        }
        let elodie_own_ana = analyze_tab_scoreboard(&elodie_own_tab, 100);
        assert_eq!(elodie_own_ana.rows.len(), 3);
        assert_eq!(elodie_own_ana.read_perks, 11);
    }
    fn judgment_frame(png: &[u8], width: u32, x: i64, y: i64) -> Frame {
        let part = image::load_from_memory(png).unwrap().into_rgba8();
        let mut canvas = image::RgbaImage::from_pixel(width, 1080, image::Rgba([48, 48, 48, 255]));
        image::imageops::replace(&mut canvas, &part, x, y);
        let mut pixels = canvas.into_raw();
        for pixel in pixels.chunks_exact_mut(4) {
            pixel.swap(0, 2);
        }
        Frame::from_bgra(width, 1080, pixels)
    }

    #[test]
    fn judgment_tab_and_status_frames_keep_all_teammate_perks() {
        let tab = judgment_frame(
            include_bytes!("../tests/fixtures/teammate-perks/judgment-tab.png"), 1920, 530, 165,
        );
        let expected = [
            ["d_j_vu", "one_two_three_four", "built_to_last", "resurgence"], // Nea
            ["finesse", "decisive_strike", "lithe", "wicked"], // Lara
            ["dead_hard", "botany_knowledge", "plot_twist", "d_j_vu"], // Cheryl
        ];
        let assert_slots = |state: &TeammatePerksState| {
            assert!(state.slots[0].is_none());
            for (slot, expected_ids) in state.slots[1..].iter().zip(expected) {
                let tiles = &slot.as_ref().unwrap().tiles;
                let actual = tiles.each_ref().map(|tile| {
                    tile.as_ref().and_then(|tile| tile.catalog_id)
                        .and_then(|id| id.strip_prefix("perk_survivor_"))
                });
                assert_eq!(actual, expected_ids.map(Some));
            }
        };
        let glyphs = crate::ds_tracker::HudGlyphDetector::load(
            &std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("assets"),
        );
        let hud_frames = [
            (include_bytes!("../tests/fixtures/teammate-perks/judgment-hud-exits.png").as_slice(), 1920),
            (include_bytes!("../tests/fixtures/teammate-perks/judgment-hud-lara-frame.png").as_slice(), 1920),
            (include_bytes!("../tests/fixtures/teammate-perks/judgment-hud-nea-frame.png").as_slice(), 1910),
            (include_bytes!("../tests/fixtures/teammate-perks/judgment-hud-cheryl-frame.png").as_slice(), 1920),
        ];
        let mut state = TeammatePerksState::new();
        for (index, (png, width)) in hud_frames.into_iter().enumerate() {
            let hud = judgment_frame(png, width, 0, 395);
            let (statuses, _, visible, _) = glyphs.scan_frame_with_strength(&hud, 100);
            assert!(visible);
            let occluded = statuses.map(|s| s != crate::ds_tracker::SurvivorHudStatus::Other);
            state.update_hud_portraits(&hud, 100, occluded);
            if index == 0 {
                let summary = state.apply_tab_analysis(analyze_tab_for_overlay(&tab, 100));
                assert_eq!((summary.read_perks, summary.assigned_perks), (12, 12));
            }
            assert_slots(&state);
        }
        // A temporary misleading look can make two HUD candidates visually identical.
        // Reopening Tab with a weaker capture must keep the known assignments and tiles.
        state.hud_portraits[1] = state.hud_portraits[2].clone();
        let mut partial = analyze_tab_for_overlay(&tab, 100);
        partial.rows[0].tiles[3] = None;
        partial.read_perks -= 1;
        partial.rows.rotate_left(1);
        assert!(!state.apply_tab_analysis(partial).changed);
        assert!(state.scoreboard_read_complete());
        assert_slots(&state);

        assert!(state.clear_if_match_ended());
        state.apply_tab_analysis(analyze_tab_for_overlay(&tab, 100));
        assert!(!state.any_assigned(), "the previous match's HUD bindings were reused");
    }

    #[test]
    fn multi_resolution_and_ui_scale_scoreboard_resolution_stays_exact() {
        let make_frame = |rgba: &image::RgbaImage, w: u32, h: u32, ui_scale: f32| -> Frame {
            let mut base = rgba.clone();
            if (ui_scale - 1.0).abs() > 0.001 {
                let sw = (1920.0 * ui_scale).round() as u32;
                let sh = (1080.0 * ui_scale).round() as u32;
                let scaled = image::imageops::resize(&base, sw, sh, image::imageops::FilterType::Triangle);
                let mut canvas = image::RgbaImage::from_pixel(1920, 1080, image::Rgba([38, 40, 46, 255]));
                let ox = ((1920 - sw as i32) / 2) as i64;
                let oy = ((1080 - sh as i32) / 2) as i64;
                image::imageops::replace(&mut canvas, &scaled, ox, oy);
                base = canvas;
            }
            let aspect = w as f32 / h as f32;
            let out = if (aspect - 16.0 / 9.0).abs() < 0.02 {
                image::imageops::resize(&base, w, h, image::imageops::FilterType::Triangle)
            } else if aspect > 16.0 / 9.0 {
                let cw = (h as f32 * 16.0 / 9.0).round() as u32;
                let resized = image::imageops::resize(&base, cw, h, image::imageops::FilterType::Triangle);
                let mut canvas = image::RgbaImage::from_pixel(w, h, image::Rgba([28, 30, 36, 255]));
                image::imageops::replace(&mut canvas, &resized, ((w - cw) / 2) as i64, 0);
                canvas
            } else {
                let ch = (w as f32 * 9.0 / 16.0).round() as u32;
                let resized = image::imageops::resize(&base, w, ch, image::imageops::FilterType::Triangle);
                let mut canvas = image::RgbaImage::from_pixel(w, h, image::Rgba([28, 30, 36, 255]));
                image::imageops::replace(&mut canvas, &resized, 0, ((h - ch) / 2) as i64);
                canvas
            };
            let mut bgra = out.into_raw();
            for px in bgra.chunks_exact_mut(4) {
                px.swap(0, 2);
            }
            Frame::from_bgra(w, h, bgra)
        };

        let load_1080 = |png: &[u8], paste: Option<(i64, i64)>| -> image::RgbaImage {
            let img = image::load_from_memory(png).unwrap().into_rgba8();
            if let Some((x, y)) = paste {
                let mut canvas = image::RgbaImage::from_pixel(1920, 1080, image::Rgba([48, 48, 48, 255]));
                image::imageops::replace(&mut canvas, &img, x, y);
                canvas
            } else {
                img
            }
        };

        let ormond = load_1080(include_bytes!("../tests/fixtures/teammate-perks/ormond-tab.png"), Some((565, 165)));
        let live = load_1080(include_bytes!("../tests/fixtures/teammate-perks/live-tabslice.png"), None);

        // Verify all aspect ratios & resolutions (720p, 1080p, 1440p, ultrawide 21:9, 4K 2160p, 5:4)
        for (name, img) in [("ormond", &ormond), ("live", &live)] {
            for (w, h) in [(1280u32, 720u32), (1920, 1080), (2560, 1440), (3440, 1440), (3840, 2160), (1280, 1024)] {
                let frame = make_frame(img, w, h, 1.0);
                let result = analyze_tab_for_overlay(&frame, 100);
                assert_eq!(result.read_perks, 12, "{name} missed perks at {w}x{h} (scale={:?})", result.fitted_scale);
                if name == "ormond" {
                    assert_eq!(result.rows[0].tiles[3].as_ref().unwrap().catalog_id, Some("perk_survivor_d_j_vu"));
                    assert_eq!(result.rows[2].tiles[3].as_ref().unwrap().catalog_id, Some("perk_survivor_kindred"));
                }
            }
        }
        // Verify mismatched UI scales (70%..95% including non-5% 88% & 92% when config says 100%)
        for ui_pct in [70, 80, 88, 90, 92, 95] {
            let frame = make_frame(&ormond, 1920, 1080, ui_pct as f32 / 100.0);
            let result = analyze_tab_for_overlay(&frame, 100);
            assert_eq!(result.read_perks, 12, "ormond missed perks at ui={ui_pct}% (fitted={:?})", result.fitted_scale);
            assert_eq!(result.rows[2].tiles[3].as_ref().unwrap().catalog_id, Some("perk_survivor_kindred"));
        }
    }

    #[test]
    fn monotonic_tab_guard_anonymous_digits_and_taken_slot_exclusion() {
        // 1. Anonymous-mode numeric suffixes ("meg01" vs "meg02") must NEVER fuzzy-match!
        assert_eq!(fuzzy_suffix_similarity("meg01", "meg02"), 0.0);
        assert_eq!(fuzzy_suffix_similarity("sableward03", "sableward04"), 0.0);
        assert!(fuzzy_suffix_similarity("meg01", "meg01") >= 0.99);

        // 2. Monotonic guard: a weaker follow-up Tab frame must NEVER drop already-assigned perks!
        let frame_full = sample("pair02");
        let mut tp = TeammatePerksState::new();
        tp.update_hud_portraits(&frame_full, 100, [false; 4]);
        let full_analysis = analyze_tab_scoreboard(&frame_full, 100);
        let summary_full = tp.apply_tab_analysis(full_analysis.clone());
        assert_eq!(summary_full.assigned_perks, 12);
        assert!(tp.has_all_twelve_perks());

        // Simulate a partial/fading follow-up Tab analysis with only 1 perk per row and no OCR override.
        let mut weak = full_analysis.clone();
        for row in &mut weak.rows {
            row.tiles[1] = None;
            row.tiles[2] = None;
            row.tiles[3] = None;
            row.portrait = None;
            row.name_slot = None;
        }
        weak.read_perks = 3;
        let summary_weak = tp.apply_tab_analysis(weak);
        assert!(!summary_weak.changed, "weak fading Tab frame must not overwrite assigned perks");
        assert_eq!(tp.hud_summary().0, 12, "all 12 assigned perks must remain intact");

        // 3. `unresolved_row_mask_and_taken` marks confidently matched slots in `taken` so masked rows
        //    cannot steal already-bound teammate slots!
        let mut partial = full_analysis;
        partial.rows[2].portrait_ambiguous = true;
        let (mask, taken) = tp.unresolved_row_mask_and_taken(&partial);
        assert!(mask[2] && !mask[0] && !mask[1]);
        assert_eq!(taken.count_ones(), 2, "two confidently bound HUD slots must be marked taken: {taken:#b}");

        // 4. "Справа от аватара" self-occlusion regression: bright purple/white perk icons stamped at
        //    x=330..405 (inside the 184..400 HUD nickname band) must be cleanly clipped out by
        //    `resolve_names_for_rows_masked` so duplicate-portrait teammates still resolve accurately!
        let ocr = WinOcr::new();
        if ocr.installed_languages().iter().any(|tag| tag.starts_with("en")) {
            let tab = sample("10_3_duplicate_portraits_tab");
            let mut hud = sample("10_3_duplicate_portraits_hud");
            let hw = hud.width as usize;
            let hh = hud.height as usize;
            let raw = hud.bgra_mut();
            for y in 500..760usize.min(hh) {
                for x in 330..405usize.min(hw) {
                    let off = (y * hw + x) * 4;
                    if (x + y) % 4 == 0 {
                        raw[off..off + 3].fill(250);
                    } else {
                        raw[off] = 185;
                        raw[off + 1] = 64;
                        raw[off + 2] = 140;
                    }
                    raw[off + 3] = 255;
                }
            }
            let mut analysis = analyze_tab_scoreboard(&tab, 100);
            let mask = [true, false, true, false];
            let own_tp_rect = [(326, 496, 84, 268)];
            analysis.resolve_names_for_rows_masked(&hud, 100, &ocr, mask, 1 << 2, &own_tp_rect);
            assert_eq!(
                analysis.rows.iter().map(|r| r.name_slot).collect::<Vec<_>>(),
                [Some(1), None, Some(3)],
                "right-of-avatar own overlay must not corrupt duplicate-portrait nickname OCR"
            );
        }
    }

    #[test]
    fn ormond_duplicate_dwights_resolve_all_three_teammates_via_obsession_and_snow_ocr() {
        let up_dir = std::path::Path::new(
            r"C:\Users\Professional\.gemini\antigravity\brain\ab3ae201-49ef-4577-804f-8df11c70dd12\.user_uploaded",
        );
        let tab_path = up_dir.join("media_1797114880950_9cd04cea.jpg");
        let hud_path = up_dir.join("media_1797114880934_6e462cf2.jpg");
        if !tab_path.exists() || !hud_path.exists() {
            return;
        }
        let load_1080 = |p: &std::path::Path| -> Frame {
            let mut img = image::open(p).unwrap().to_rgba8();
            if (img.width(), img.height()) != (1920, 1080) {
                img = image::imageops::resize(&img, 1920, 1080, image::imageops::FilterType::Lanczos3);
            }
            let (w, h) = img.dimensions();
            let mut bgra = img.into_raw();
            for px in bgra.chunks_exact_mut(4) {
                px.swap(0, 2);
            }
            Frame::from_bgra(w, h, bgra)
        };
        let tab = load_1080(&tab_path);
        let hud = load_1080(&hud_path);
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
        let glyphs = crate::ds_tracker::HudGlyphDetector::load(&root.join("assets"));

        let (statuses, _, hud_vis, strong_hud) = glyphs.scan_frame_with_strength(&hud, 100);
        assert!(hud_vis && strong_hud, "Ormond live snow HUD must be detected cleanly");
        let obs = glyphs.detect_obsession_slot(&hud, 100);
        assert_eq!(obs, Some(3), "HUD Slot 3 (Dancer) must be detected as Obsession over Ormond snow");
        let analysis = analyze_tab_for_overlay(&tab, 100);
        assert_eq!(analysis.rows.len(), 3);
        assert_eq!(analysis.read_perks, 12, "all 12 teammate perks must be read from Ormond Tab");
        assert!(
            analysis.rows[0].portrait_ambiguous && analysis.rows[1].portrait_ambiguous && !analysis.rows[2].portrait_ambiguous,
            "the two teammate Dwights must be marked portrait_ambiguous while Lara is unique"
        );
        assert!(
            !analysis.rows[0].is_obsession && analysis.rows[1].is_obsession && !analysis.rows[2].is_obsession,
            "Tab Row 2 (teammate index 1 = Dancer) must be detected as Obsession"
        );

        // Path A: Obsession + fixed pigeonhole resolves ALL 3 teammates in 0ms with ZERO WinRT OCR!
        let mut tp_obs = TeammatePerksState::new();
        let occ = statuses.map(|s| s != crate::ds_tracker::SurvivorHudStatus::Other);
        tp_obs.update_hud_portraits(&hud, 100, occ);
        tp_obs.update_hud_obsession(obs);
        let (mask_obs, _) = tp_obs.unresolved_row_mask_and_taken(&analysis);
        assert!(
            !mask_obs.iter().any(|&b| b),
            "Obsession + pigeonhole must skip WinRT OCR completely on Ormond: {mask_obs:?}"
        );
        let summary_obs = tp_obs.apply_tab_analysis(analysis.clone());
        assert_eq!(summary_obs.assigned_teammates, 3, "all 3 teammates must be assigned via Obsession + pigeonhole");
        assert_eq!(summary_obs.assigned_perks, 12, "all 12 perks must be assigned");
        // Verify exact row -> slot mapping: Row 2 (Lara) -> Slot 1, Row 0 (Senshirro) -> Slot 2, Row 1 (Dancer) -> Slot 3
        let slot_ids = |tp: &TeammatePerksState, slot: usize| -> Vec<Option<&'static str>> {
            tp.slots[slot]
                .as_ref()
                .unwrap()
                .tiles
                .iter()
                .map(|t| t.as_ref().and_then(|x| x.catalog_id))
                .collect()
        };
        let row_ids = |ri: usize| -> Vec<Option<&'static str>> {
            analysis.rows[ri]
                .tiles
                .iter()
                .map(|t| t.as_ref().and_then(|x| x.catalog_id))
                .collect()
        };
        assert_eq!(slot_ids(&tp_obs, 1), row_ids(2), "Slot 1 must receive Lara's perks");
        assert_eq!(slot_ids(&tp_obs, 2), row_ids(0), "Slot 2 must receive Senshirro's perks");
        assert_eq!(slot_ids(&tp_obs, 3), row_ids(1), "Slot 3 must receive Dancer's perks");

        // Path B: Even WITHOUT Obsession, muted-gray Tab OCR reads "Senshirro" and matching JUST ONE
        // duplicate Dwight triggers fixed 2-of-3 pigeonhole to resolve the 2nd Dwight (Dancer)!
        let ocr = WinOcr::new();
        if ocr.installed_languages().iter().any(|tag| tag.to_ascii_lowercase().starts_with("en")) {
            let tab_lines_0 = read_tab_nick_lines(&analysis.rows[0].name_region, &ocr);
            let tab_ext_0 = extract_tab_names_from_lines(&tab_lines_0);
            assert!(
                tab_ext_0.iter().any(|n| fuzzy_suffix_similarity(n, "senshirro") >= 0.85),
                "muted gray Tab nickname 'Senshirro' must be extracted cleanly: {tab_ext_0:?}"
            );
            let mut tp_pigeon = TeammatePerksState::new();
            tp_pigeon.update_hud_portraits(&hud, 100, occ);
            let mut ana_pigeon = analysis.clone();
            for r in &mut ana_pigeon.rows {
                r.is_obsession = false;
            }
            // Only Senshirro (Row 0 -> Slot 2) resolved by name; Dancer (Row 1) has NO name_slot & NO Obsession!
            ana_pigeon.rows[0].name_slot = Some(2);
            let summary_pigeon = tp_pigeon.apply_tab_analysis(ana_pigeon);
            assert_eq!(
                summary_pigeon.assigned_teammates, 3,
                "fixed pigeonhole must resolve the remaining ambiguous Dwight once 2 of 3 are bound"
            );
            assert_eq!(slot_ids(&tp_pigeon, 1), row_ids(2));
            assert_eq!(slot_ids(&tp_pigeon, 2), row_ids(0));
            assert_eq!(slot_ids(&tp_pigeon, 3), row_ids(1));
        }
    }

    #[test]
    fn strip_tab_ping_suffix_preserves_trailing_letters_and_handles_obsession_swap() {
        assert_eq!(strip_tab_ping_suffix("senshirro44ms"), Some("senshirro"));
        assert_eq!(strip_tab_ping_suffix("senshirro 44 ms"), Some("senshirro"));
        assert_eq!(strip_tab_ping_suffix("dancer 4oms"), Some("dancer"));
        assert_eq!(strip_tab_ping_suffix("tonic 4cms"), Some("tonic"));

        // Obsession swap invalidates stale `is_obsession` on previously captured Tab rows
        let mut tp = TeammatePerksState::new();
        tp.hud_obsession = Some(2);
        tp.pending_rows.push(TabRow {
            portrait: None,
            tiles: [None, None, None, None],
            name_region: Frame::empty(),
            name_slot: None,
            tab_names: Vec::new(),
            portrait_ambiguous: true,
            is_obsession: true,
            bound_slot: None,
        });
        // Live HUD Obsession switches from slot 2 -> slot 3 (e.g. DS / Nemesis)
        let _ = tp.update_hud_obsession(Some(3));
        assert!(
            !tp.pending_rows[0].is_obsession,
            "mid-match Obsession swap must clear stale Tab `is_obsession` to prevent misbinding"
        );
    }

    #[test]
    fn fuzzy_suffix_similarity_never_panics_on_multibyte_utf8_and_blocks_digit_mismatch() {
        // Multi-byte Cyrillic, CJK, and accented UTF-8 characters before optional trailing digits
        let a = normalize_ocr_nick("Ваня01");
        let b = normalize_ocr_nick("Ваня02");
        assert_eq!(fuzzy_suffix_similarity(&a, &b), 0.0);
        let c = normalize_ocr_nick("Dancer帝");
        let d = normalize_ocr_nick("Dancer帝01");
        let _ = fuzzy_suffix_similarity(&c, &d);
        let _ = fuzzy_suffix_similarity("игрокя", "игрокю");
        let _ = fuzzy_suffix_similarity("игрокя12", "игрокю12");
        let _ = fuzzy_suffix_similarity("é01", "è02");
    }
}
