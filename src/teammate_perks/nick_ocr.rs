use super::*;

pub type HudNameRetryCtx<'a> = (&'a Frame, i32, u8, &'a [(i32, i32, i32, i32)]);

#[derive(Clone)]
pub struct TabReadAnalysis {
    pub frame_w: u32,
    pub frame_h: u32,
    pub ui_scale_pct: i32,
    pub fitted_scale: Option<f32>,
    pub read_perks: usize,
    pub read_ms: u64,
    pub(super) rows: Vec<TabRow>,
    pub(super) own_row: Option<TabRow>,
    pub(super) failure: Option<TabOutcome>,
    pub(super) confirmed_killer_scoreboard: bool,
}

impl TabReadAnalysis {
    pub fn is_no_scoreboard(&self) -> bool {
        matches!(
            self.failure,
            Some(TabOutcome::NoScoreboardFit | TabOutcome::InsufficientBands)
        )
    }

    #[cfg(test)]
    pub fn is_killer_scoreboard(&self) -> bool {
        self.failure == Some(TabOutcome::KillerBandRejected)
    }

    /// True ONLY when `ScoreboardFitter::is_killer_scoreboard_at` verified a real Killer
    /// scoreboard layout (4 blue survivor rows + red Killer row 4 with perk) — NOT on weak
    /// red-band rejections with 0 valid rows.
    pub fn is_confirmed_killer_scoreboard(&self) -> bool {
        self.confirmed_killer_scoreboard
    }

    /// True when the analyzed frame shows positive Match Details scoreboard evidence:
    /// either a verified Killer scoreboard layout OR a fitted Survivor scoreboard with at least
    /// one recognized perk (including survivor scoreboards with < 4 teammate perks or 1v1 own perks).
    pub fn has_scoreboard_evidence(&self) -> bool {
        if self.confirmed_killer_scoreboard {
            return true;
        }
        let own_perks = self
            .own_row
            .as_ref()
            .map_or(0, |r| r.tiles.iter().flatten().count());
        let row_count = self.rows.len() + usize::from(self.own_row.is_some());
        self.read_perks >= 4
            || (self.fitted_scale.is_some()
                && (self.read_perks >= 1 || own_perks >= 1)
                && row_count >= 2)
    }

    #[cfg(test)]
    pub fn trim_teammate_perks_for_test(&mut self, max_perks: usize) {
        let mut kept = 0usize;
        for row in &mut self.rows {
            for tile in &mut row.tiles {
                if tile.is_some() {
                    if kept < max_perks {
                        kept += 1;
                    } else {
                        *tile = None;
                    }
                }
            }
        }
        self.read_perks = kept;
    }
}

pub(super) fn normalize_ocr_nick(s: &str) -> String {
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

pub(super) fn char_levenshtein(a: &[char], b: &[char]) -> usize {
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
/// When `allow_interior` is `true` (right-clipped HUD strip or trailing ellipsis `...`) — OR when
/// an unclipped long HUD name (>= 6 chars) fails suffix matching due to DBD's HUD truncation —
/// also checks sliding prefix/interior windows inside `tab_name` while preserving numeric suffix guards.
#[cfg(test)]
pub(super) fn fuzzy_suffix_similarity(tab_name: &str, hud_name: &str) -> f32 {
    fuzzy_suffix_similarity_opt(tab_name, hud_name, false)
}

pub(super) fn fuzzy_suffix_similarity_opt(tab_name: &str, hud_name: &str, allow_interior: bool) -> f32 {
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
    if !td.is_empty() && !hd.is_empty() && td != hd && !(allow_interior && td.starts_with(hd)) {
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
    // Right-clipped HUD crop (e.g. own overlay clipping the right half of a long nickname) or
    // DBD's native HUD ellipsis (`LongPlayerNa...`): match the visible prefix/interior inside `tab_name`.
    let try_interior = (allow_interior && hlen >= 4)
        || (best < 0.65 && hlen >= 6 && tc.len() > hlen && (td.is_empty() || hd.is_empty() || td == hd));
    if try_interior {
        if tab_name.contains(hud_name) {
            return 0.96;
        }
        let min_w = hlen.saturating_sub(1).max(4).min(tc.len());
        let max_w = (hlen + 1).min(tc.len());
        for wlen in min_w..=max_w {
            for win in tc.windows(wlen) {
                let dist = char_levenshtein(win, &hc);
                let denom = wlen.max(hlen) as f32;
                let sim = ((1.0 - dist as f32 / denom) * 0.96).max(0.0);
                best = best.max(sim);
            }
        }
    }
    best
}

/// Enhances muted semi-transparent HUD nicknames (`min_c ~ 95..165`) over dark/medium backgrounds
/// for `WinOcr::recognize_prepared_with_mode` (black ink on pure white paper, padded to height >= 280).
pub(super) fn enhance_hud_name_for_ocr(region: &Frame, thresh_delta: u8) -> Frame {
    enhance_hud_name_for_ocr_padded(region, thresh_delta, false)
}

fn enhance_hud_name_for_ocr_padded(region: &Frame, thresh_delta: u8, compact_pad: bool) -> Frame {
    if !region.is_valid() || region.width < 8 || region.height < 6 {
        return Frame::empty();
    }
    let target_h = 64u32;
    let target_w = ((region.width as u64 * target_h as u64) / region.height.max(1) as u64).clamp(32, 1200) as u32;
    let up = resize_bgra(region, target_w, target_h);
    let w = up.width as usize;
    let h = up.height as usize;
    let v_step = 13usize;
    let pad_x = if compact_pad { 12usize } else { 24usize };
    let pad_y = if compact_pad { 12usize } else { 112usize }; // WinRT: 64 + 224 = 288 >= 280; Builtin: compact 88px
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
            let bg_u_r = row_up[i + 2];
            let bg_d_r = row_dn[i + 2];
            let bg_r_ref = bg_u_r.min(bg_d_r);
            let is_white_ink = max_c.saturating_sub(min_c) <= 78
                && ((min_c >= 122 && min_c >= bg_ref.saturating_add(thresh_delta / 2))
                    || (min_c >= 90 && min_c >= bg_u.saturating_add(thresh_delta) && min_c >= bg_d.saturating_add(thresh_delta)));
            // Also preserve bright crimson Dying/Hooked HUD nicknames (e.g. red `x_killa` when downed)
            // so WinRT OCR reads them on the first pass instead of falling through 5+ slow fallbacks!
            let is_red_ink = r >= 135
                && r.saturating_sub(g.max(b)) >= 45
                && ((r >= 165 && r >= bg_r_ref.saturating_add(thresh_delta / 2))
                    || (r >= bg_u_r.saturating_add(thresh_delta) && r >= bg_d_r.saturating_add(thresh_delta)));
            let is_ink = is_white_ink || is_red_ink;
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
pub(super) fn enhance_hud_name_snow_for_ocr(region: &Frame, shadow_only: bool) -> Frame {
    enhance_hud_name_snow_for_ocr_padded(region, shadow_only, false)
}

fn enhance_hud_name_snow_for_ocr_padded(region: &Frame, shadow_only: bool, compact_pad: bool) -> Frame {
    if !region.is_valid() || region.width < 8 || region.height < 6 {
        return Frame::empty();
    }
    let target_h = 64u32;
    let target_w = ((region.width as u64 * target_h as u64) / region.height.max(1) as u64).clamp(32, 1200) as u32;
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
    let pad_x = if compact_pad { 12usize } else { 24usize };
    let pad_y = if compact_pad { 12usize } else { 112usize };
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
/// Scales to a resolution-independent `target_h = 72` (`target_w <= 1600`) so 4K @ 105% never
/// exceeds OCR image width limits or crushes Built-in DBNet text boxes!
fn enhance_tab_name_for_ocr_padded(region: &Frame, compact_pad: bool) -> Frame {
    if !region.is_valid() || region.width < 16 || region.height < 8 {
        return Frame::empty();
    }
    let target_h = 72u32;
    let target_w = ((region.width as u64 * target_h as u64) / region.height.max(1) as u64).clamp(32, 1600) as u32;
    let up = resize_bgra(region, target_w, target_h);
    let w = up.width as usize;
    let h = up.height as usize;
    let pad_x = if compact_pad { 12usize } else { 24usize };
    let pad_y = if compact_pad { 12usize } else { 104usize }; // WinRT: 72 + 208 = 280px; Builtin: compact 96px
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
            let luma = crate::cv_util::bgr_luma_u8(row[i], row[i + 1], row[i + 2]) as usize;
            hist[luma] += 1;
            total_px += 1;
        }
    }
    let target_p30 = (total_px * 30) / 100;
    let bg_p30 = crate::cv_util::hist_percentile(&hist, target_p30, 60);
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

#[inline]
fn is_ambiguous_ping_unit(unit: &str) -> bool {
    matches!(unit, "mc" | "m c" | "m5" | "м5" | "rn5" | "тв" | "тs" | "год")
}

fn strip_tab_ping_suffix_with_unit(line: &str) -> Option<(&str, &'static str)> {
    let line = line.trim_end_matches(|c: char| !c.is_alphanumeric());
    for unit in [
        "ms", "мс", "mс", "мc", "мs", "m5", "м5", "rn5", "тв", "тs", "год", "mc", "м с", "m s",
        "m c",
    ] {
        if let Some(before_unit) = line.strip_suffix(unit) {
            let before_unit = before_unit.trim_end();
            // Strip trailing ping digits, only treating Latin/Cyrillic `'o'`/`'c'`/`'о'`/`'с'` as
            // misread `'0'` when they sit inside or after digits/whitespace — never eating trailing
            // letters of nicknames like `"senshirro44ms"`!
            let chars: Vec<(usize, char)> = before_unit.char_indices().collect();
            let mut cut = before_unit.len();
            let mut digit_count = 0usize;
            let mut idx = chars.len();
            while idx > 0 {
                let (pos, ch) = chars[idx - 1];
                if ch.is_ascii_digit() {
                    digit_count += 1;
                    cut = pos;
                    idx -= 1;
                } else if matches!(ch, 'o' | 'c' | 'о' | 'с')
                    && (idx == 1
                        || chars[idx - 2].1.is_ascii_digit()
                        || chars[idx - 2].1.is_whitespace())
                {
                    cut = pos;
                    idx -= 1;
                } else {
                    break;
                }
            }
            let separated = idx == 0 || chars[idx - 1].1.is_whitespace();
            // Latin `"mc"` / `"m c"` is a frequent EN-OCR misread of Russian `"мс"`; require >=2
            // ping digits or whitespace before the ping number so `"r2mc"` stays intact.
            let unit_ok = !matches!(unit, "mc" | "m c") || digit_count >= 2 || separated;
            if digit_count > 0 && unit_ok && cut < before_unit.len() {
                return Some((before_unit[..cut].trim_end(), unit));
            }
        }
    }
    None
}

pub(super) fn strip_tab_ping_suffix(line: &str) -> Option<&str> {
    strip_tab_ping_suffix_with_unit(line).map(|(name, _)| name)
}

pub(super) fn extract_tab_names_from_lines(raw_lines: &[String]) -> Vec<String> {
    fn push_unique(names: &mut Vec<String>, cand: String) {
        if !names.contains(&cand) {
            names.push(cand);
        }
    }
    let mut unambiguous: Vec<String> = Vec::new();
    let mut ambiguous: Vec<String> = Vec::new();
    for line in raw_lines {
        let lower = line.trim_end().to_lowercase();
        if let Some((stripped, unit)) = strip_tab_ping_suffix_with_unit(&lower) {
            let norm_stripped = normalize_ocr_nick(stripped);
            if is_ambiguous_ping_unit(unit) {
                if norm_stripped.chars().count() >= 3 {
                    push_unique(&mut ambiguous, norm_stripped);
                }
                // Keep both the stripped and original full normalized candidates when stripping an
                // ambiguous ping unit so nicknames like `"Alex 12 mc"` / `"Alex12mc"` stay
                // matchable if the real ping wasn't captured on this OCR line.
                let norm_full = normalize_ocr_nick(&lower);
                if norm_full.chars().count() >= 3 && norm_full.chars().any(|c| c.is_alphabetic()) {
                    push_unique(&mut ambiguous, norm_full);
                }
            } else if norm_stripped.chars().count() >= 3 {
                push_unique(&mut unambiguous, norm_stripped);
            }
        }
    }
    // Prefer lines where an unambiguous ping unit (`ms`, `мс`, etc.) was captured so multi-pass
    // OCR seeing both `"Alex 12 mc"` and `"Alex 12 mc 44 ms"` keeps the exact `"alex12mc"`
    // without carrying a speculative `"alex"` strip.
    let mut names = if !unambiguous.is_empty() {
        unambiguous
    } else {
        ambiguous
    };
    if names.is_empty() {
        for line in raw_lines {
            let norm = normalize_ocr_nick(line);
            if norm.chars().count() >= 3 && norm.chars().any(|c| c.is_alphabetic()) {
                push_unique(&mut names, norm);
            }
        }
    }
    names
}

pub(super) fn read_tab_nick_lines(region: &Frame, ocr: &WinOcr) -> Vec<String> {
    if !region.is_valid() || ocr.needs_builtin_download() {
        return Vec::new();
    }
    let has_ping_name = |lines: &[String]| {
        lines.iter().any(|l| {
            let low = l.trim_end().to_lowercase();
            strip_tab_ping_suffix(&low).is_some_and(|n| normalize_ocr_nick(n).chars().count() >= 3)
        })
    };
    if ocr.is_using_builtin() {
        // Built-in PaddleOCR prefers natural unpadded contrast first; fall back once to compact-padded mask.
        let mut out = ocr.recognize_frame_with_mode(region, 1);
        if !has_ping_name(&out) {
            let enhanced = enhance_tab_name_for_ocr_padded(region, true);
            if enhanced.is_valid() {
                for extra in ocr.recognize_prepared_with_mode(&enhanced, 1) {
                    if !out.contains(&extra) {
                        out.push(extra);
                    }
                }
            }
        }
        return out;
    }
    let enhanced = enhance_tab_name_for_ocr_padded(region, false);
    let mut out = if enhanced.is_valid() {
        ocr.recognize_prepared_with_mode(&enhanced, 1)
    } else {
        Vec::new()
    };
    if !has_ping_name(&out) {
        let target_h = 72u32;
        let target_w = ((region.width as u64 * target_h as u64) / region.height.max(1) as u64).clamp(32, 1600) as u32;
        let scaled = resize_bgra(region, target_w, target_h);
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

pub(super) fn read_hud_nick_lines(region: &Frame, ocr: &WinOcr) -> Vec<String> {
    if !region.is_valid() || ocr.needs_builtin_download() {
        return Vec::new();
    }
    let has_usable = |lines: &[String]| {
        lines.iter().any(|l| normalize_ocr_nick(l).chars().count() >= 3)
    };
    // Compute strip mean luma & red-text density to choose the fastest winning enhancer first!
    let mut luma_sum = 0u64;
    let mut luma_cnt = 0u64;
    let mut red_text_px = 0u32;
    for row in region.rows().step_by(2) {
        for px in row.chunks_exact(4).step_by(2) {
            let (b, g, r) = (px[0], px[1], px[2]);
            luma_sum += (u64::from(b) * 29 + u64::from(g) * 150 + u64::from(r) * 77) >> 8;
            luma_cnt += 1;
            if r >= 145 && r.saturating_sub(g.max(b)) >= 55 {
                red_text_px += 1;
            }
        }
    }
    let mean_luma = (luma_sum / luma_cnt.max(1)) as u8;
    let likely_red_nick = red_text_px >= 12;

    let mut out = Vec::new();
    let push_unique = |dst: &mut Vec<String>, src: Vec<String>| {
        for line in src {
            if !dst.contains(&line) {
                dst.push(line);
            }
        }
    };

    if ocr.is_using_builtin() {
        // Built-in PaddleOCR: try natural strip first, then at most 1 targeted compact-padded enhancer.
        push_unique(&mut out, ocr.recognize_frame_with_mode(region, 1));
        if !has_usable(&out) {
            let enhanced = if mean_luma >= 125 && !likely_red_nick {
                enhance_hud_name_snow_for_ocr_padded(region, false, true)
            } else {
                enhance_hud_name_for_ocr_padded(region, 16, true)
            };
            if enhanced.is_valid() {
                push_unique(&mut out, ocr.recognize_prepared_with_mode(&enhanced, 1));
            }
        }
        return out;
    }

    if likely_red_nick {
        // Dying/Hooked bright crimson nickname: isolated black-on-white mask reads on pass 1 (~60ms)
        // instead of wasting 1.5-2.5s falling through white-only text masks!
        let enhanced = enhance_hud_name_for_ocr(region, 16);
        if enhanced.is_valid() {
            push_unique(&mut out, ocr.recognize_prepared_with_mode(&enhanced, 1));
            if has_usable(&out) {
                return out;
            }
        }
    }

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

    let target_h = 64u32;
    let target_w = ((region.width as u64 * target_h as u64) / region.height.max(1) as u64).clamp(32, 1200) as u32;
    let scaled = resize_bgra(region, target_w, target_h);
    push_unique(&mut out, ocr.recognize_frame_with_mode(&scaled, 1));
    if !has_usable(&out) {
        let deltas: &[u8] = if likely_red_nick { &[24u8] } else { &[16u8, 24u8] };
        for &delta in deltas {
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

fn read_hud_name_band_with_reader(
    hud: &Frame,
    (rx0, orig_rx1, ry0, rh): (i32, i32, i32, i32),
    min_unoccluded_w: i32,
    excluded_rects: &[(i32, i32, i32, i32)],
    read_lines: &impl Fn(&Frame) -> Vec<String>,
) -> Vec<(String, bool)> {
    let mut rx1 = orig_rx1;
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
    let clipped = rx1 < orig_rx1;
    let region = hud.crop(rx0, ry0, rw, rh);
    read_lines(&region)
        .iter()
        .filter_map(|line| {
            let trimmed = line.trim_end();
            let truncated = clipped || trimmed.ends_with('.') || trimmed.ends_with('…');
            let norm = normalize_ocr_nick(line);
            (norm.chars().count() >= 3).then_some((norm, truncated))
        })
        .collect()
}

fn hud_slot_row_score(row_tab_names: &[String], candidates: &[(String, bool)]) -> f32 {
    let mut best = 0.0f32;
    for (hname, truncated) in candidates {
        let min_req = if hname.chars().count() <= 4 { 0.80 } else { 0.65 };
        for tname in row_tab_names {
            let sim = fuzzy_suffix_similarity_opt(tname, hname, *truncated);
            if sim >= min_req {
                best = best.max(sim);
            }
        }
    }
    best
}

fn hud_candidates_match_unique_tab_row(
    candidates: &[(String, bool)],
    tab_names_per_row: &[Vec<String>],
    row_mask: [bool; 4],
) -> bool {
    let n = tab_names_per_row.len().min(4);
    let mut has_target = false;
    let mut has_unnamed_masked_row = false;
    let mut best_sc = 0.0f32;
    let mut second_sc = 0.0f32;
    for ri in 0..n {
        if !row_mask[ri] {
            continue;
        }
        if tab_names_per_row[ri].is_empty() {
            has_unnamed_masked_row = true;
            continue;
        }
        has_target = true;
        let sc = hud_slot_row_score(&tab_names_per_row[ri], candidates);
        if sc > best_sc {
            second_sc = best_sc;
            best_sc = sc;
        } else if sc > second_sc {
            second_sc = sc;
        }
    }
    if !has_target {
        return !candidates.is_empty();
    }
    // Mirror `match_tab_names_to_hud_slots_n`: only short-circuit the primary HUD band when it
    // uniquely identifies a single target row with >= 0.15 separation over the runner-up row.
    // If another masked row has empty/unknown `tab_names`, also require a near-exact match
    // (`>= 0.92`) so a shared partial prefix (`"Player"` at 0.75) never suppresses the alternate band.
    let min_best = if has_unnamed_masked_row { 0.92 } else { 0.65 };
    best_sc >= min_best && best_sc - second_sc >= 0.15
}

/// Detects a bounded thin horizontal hooked/bleedout (red) or mending (amber) progress bar
/// (`2..=11px` tall at 1080p, with non-bar rows above and below) beneath a shifted HUD nickname
/// so OCR targets the upper nickname band (`y - 15..y + 10`) first without false-triggering on
/// solid red/amber Borgo walls, fires, or 1px scratch marks.
pub(super) fn hud_slot_has_status_bar(hud: &Frame, rx0: i32, y: f32, scale: f32) -> bool {
    let x0 = rx0.max(0) as u32;
    let x1 = ((rx0 as f32 + 145.0 * scale).round() as i32)
        .clamp(0, hud.width as i32) as u32;
    let y0 = ((y + 9.0 * scale).round() as i32).clamp(0, hud.height as i32) as u32;
    let y1 = ((y + 30.0 * scale).round() as i32).clamp(0, hud.height as i32) as u32;
    let min_run = (28.0 * scale).round().max(12.0) as u32;
    let min_h = (2.0 * scale).round().max(2.0) as u32;
    let max_h = (11.0 * scale).round().max(6.0) as u32;
    if x1 <= x0 + min_run || y1 < y0 + min_h + 2 {
        return false;
    }
    let mut run_start: Option<u32> = None;
    for py in y0..y1 {
        let mut run = 0u32;
        let mut row_hit = false;
        for px in x0..x1 {
            let (b, g, r) = hud.pixel_bgr(px, py);
            let is_red_bar = r >= 165 && r.saturating_sub(g) >= 100 && r.saturating_sub(b) >= 100;
            let is_yellow_bar = r >= 185 && g >= 145 && b <= 65 && r.saturating_sub(b) >= 120;
            if is_red_bar || is_yellow_bar {
                run += 1;
                if run >= min_run {
                    row_hit = true;
                    break;
                }
            } else {
                run = 0;
            }
        }
        if row_hit {
            run_start.get_or_insert(py);
        } else if let Some(start) = run_start.take() {
            let h = py - start;
            if start > y0 && (min_h..=max_h).contains(&h) {
                return true;
            }
        }
    }
    false
}

pub(super) fn read_hud_slot_names_range_with_reader(
    hud: &Frame,
    hud_scale: i32,
    taken_hud_slots: u8,
    excluded_rects: &[(i32, i32, i32, i32)],
    start_slot: usize,
    (tab_names_per_row, row_mask): (&[Vec<String>], [bool; 4]),
    read_lines: impl Fn(&Frame) -> Vec<String>,
) -> Vec<Vec<(String, bool)>> {
    let scale = hud.ui_ref_scale() * (hud_scale as f32 / 100.0).clamp(0.65, 1.15);
    HUD_PORTRAIT_Y[start_slot..]
        .iter()
        .enumerate()
        .map(|(hi, &y)| {
            let slot_idx = start_slot + hi;
            if taken_hud_slots & (1 << slot_idx) != 0 {
                return Vec::new();
            }
            let y = hud.hud_y_px(y, hud_scale);
            let rx0 = (184.0 * scale).round() as i32;
            let orig_rx1 = rx0 + (216.0 * scale).round() as i32;
            let min_unoccluded_w = (44.0 * scale).round() as i32;
            let normal_band = ((y + 3.0 * scale).round() as i32, (23.0 * scale).round() as i32);
            // Hooked, dying, and mending survivors shift their nickname above the progress bar
            // (`y + 12..y + 20`), so keep the upper crop cleanly above `y + 10` to avoid pulling
            // bright red bar pixels into `likely_red_nick` / ink thresholding.
            let shifted_band = ((y - 15.0 * scale).round() as i32, (25.0 * scale).round() as i32);
            let (first, second) = if hud_slot_has_status_bar(hud, rx0, y, scale) {
                (shifted_band, normal_band)
            } else {
                (normal_band, shifted_band)
            };
            let mut primary = read_hud_name_band_with_reader(
                hud,
                (rx0, orig_rx1, first.0, first.1),
                min_unoccluded_w,
                excluded_rects,
                &read_lines,
            );
            if hud_candidates_match_unique_tab_row(&primary, tab_names_per_row, row_mask) {
                return primary;
            }
            let secondary = read_hud_name_band_with_reader(
                hud,
                (rx0, orig_rx1, second.0, second.1),
                min_unoccluded_w,
                excluded_rects,
                &read_lines,
            );
            // If the alternate band uniquely identifies a target row while the primary band was
            // ambiguous across two rows (e.g. `"longplayername"` matching both `"longplayername01"`
            // and `"longplayername02"` at 0.875), return `secondary` directly so the ambiguous
            // primary candidate cannot poison the runner-up separation in `match_tab_names_to_hud_slots_n`.
            if hud_candidates_match_unique_tab_row(&secondary, tab_names_per_row, row_mask) {
                return secondary;
            }
            for extra in secondary {
                if !primary.contains(&extra) {
                    primary.push(extra);
                }
            }
            primary
        })
        .collect()
}

fn read_hud_slot_names_range(
    hud: &Frame,
    hud_scale: i32,
    ocr: &WinOcr,
    taken_hud_slots: u8,
    excluded_rects: &[(i32, i32, i32, i32)],
    start_slot: usize,
    targets: (&[Vec<String>], [bool; 4]),
) -> Vec<Vec<(String, bool)>> {
    read_hud_slot_names_range_with_reader(
        hud,
        hud_scale,
        taken_hud_slots,
        excluded_rects,
        start_slot,
        targets,
        |region| read_hud_nick_lines(region, ocr),
    )
}

pub(super) fn match_tab_names_to_hud_slots_n(
    tab_names_per_row: &[Vec<String>],
    hud_names: &[Vec<(String, bool)>],
    row_mask: [bool; 4],
    slot_offset: usize,
) -> [Option<usize>; 4] {
    let n = tab_names_per_row.len().min(4);
    let m = hud_names.len().min(4);
    let mut sim_matrix = [[0.0f32; 4]; 4];
    for ri in 0..n {
        if !row_mask[ri] {
            continue;
        }
        let names = &tab_names_per_row[ri];
        for (hi, slot_names) in hud_names.iter().enumerate().take(m) {
            sim_matrix[ri][hi] = hud_slot_row_score(names, slot_names);
        }
    }
    let mut out = [None; 4];
    for ri in 0..n {
        if !row_mask[ri] {
            continue;
        }
        let mut best_hi = None;
        let mut best_sc = 0.0f32;
        let mut second_sc = 0.0f32;
        for hi in 0..m {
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
                && (0..n).all(|other_r| other_r == ri || sim_matrix[other_r][hi] + 0.15 <= best_sc)
        }) {
            out[ri] = Some(hi + slot_offset);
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
        let n = self.rows.len();
        if !hud.is_valid() || !matches!(n, 3 | 4) || !(0..n).any(|i| row_mask[i]) {
            return;
        }
        let start_slot = if n == 4 { 0 } else { 1 };
        let mut tab_names_per_row: Vec<Vec<String>> = vec![Vec::new(); n];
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
        let has_target = tab_names_per_row
            .iter()
            .enumerate()
            .any(|(ri, names)| ri < 4 && row_mask[ri] && !names.is_empty());
        if has_target {
            let hud_names = read_hud_slot_names_range(
                hud,
                hud_scale,
                ocr,
                taken_hud_slots,
                excluded_rects,
                start_slot,
                (&tab_names_per_row, row_mask),
            );
            let matched =
                match_tab_names_to_hud_slots_n(&tab_names_per_row, &hud_names, row_mask, start_slot);
            for (ri, slot) in matched.into_iter().take(n).enumerate() {
                if let Some(s) = slot {
                    self.rows[ri].name_slot = Some(s);
                }
            }
        }
        self.extract_own_duplicate_tab_name(ocr);
    }

    /// Returns `true` when the local survivor's portrait matches one or more teammate rows
    /// (`similarity >= 0.86`) and at least one of those rows still lacks cached Tab nicknames.
    pub fn own_duplicates_teammate(&self) -> bool {
        let Some(own) = self.own_row.as_ref() else {
            return false;
        };
        let Some(op) = own.portrait.as_ref() else {
            return false;
        };
        self.rows.iter().any(|r| {
            r.portrait.as_ref().is_some_and(|rp| op.similarity(rp) >= 0.86)
                && (own.tab_names.is_empty() || r.tab_names.is_empty())
        })
    }

    /// Extracts `tab_names` for BOTH `own_row` AND any teammate row sharing `own_row`'s portrait
    /// (`similarity >= 0.86`), so SWF friends who receive all 4 rows can still disambiguate
    /// duplicate characters even when the local player's 3 teammates were all unique!
    pub fn extract_own_duplicate_tab_name(&mut self, ocr: &WinOcr) {
        let Some(op) = self
            .own_row
            .as_ref()
            .and_then(|own| own.portrait.as_ref())
            .cloned()
        else {
            return;
        };
        let dup_indices: Vec<usize> = self
            .rows
            .iter()
            .enumerate()
            .filter_map(|(ri, r)| {
                r.portrait
                    .as_ref()
                    .is_some_and(|rp| op.similarity(rp) >= 0.86)
                    .then_some(ri)
            })
            .collect();
        if dup_indices.is_empty() {
            return;
        }
        if let Some(own) = self.own_row.as_mut() {
            if own.tab_names.is_empty() && own.name_region.is_valid() {
                let raw_lines = read_tab_nick_lines(&own.name_region, ocr);
                own.tab_names = extract_tab_names_from_lines(&raw_lines);
            }
        }
        for ri in dup_indices {
            let row = &mut self.rows[ri];
            if row.tab_names.is_empty() && row.name_region.is_valid() {
                let raw_lines = read_tab_nick_lines(&row.name_region, ocr);
                row.tab_names = extract_tab_names_from_lines(&raw_lines);
            }
        }
    }

    /// Extracts and caches normalized Tab nicknames for unresolved rows even if no HUD frame is
    /// available yet (e.g. Tab pressed during intro), enabling automatic lazy HUD OCR later.
    pub fn extract_unresolved_tab_names(&mut self, ocr: &WinOcr, row_mask: [bool; 4]) {
        if !matches!(self.rows.len(), 3 | 4) {
            return;
        }
        for (ri, row) in self.rows.iter_mut().enumerate() {
            if row_mask[ri] && row.tab_names.is_empty() && row.name_region.is_valid() {
                let raw_lines = read_tab_nick_lines(&row.name_region, ocr);
                row.tab_names = extract_tab_names_from_lines(&raw_lines);
            }
        }
        self.extract_own_duplicate_tab_name(ocr);
    }

    /// Rescues missing (or still-unbound) Tab nicknames from an earlier sharp `prev` analysis of
    /// the same scoreboard when a fresher equal-perk frame had fading/blank/garbled nickname crops,
    /// and optionally retries HUD nickname matching for any still-unbound rows that gained names.
    pub fn rescue_missing_names_from(
        &mut self,
        prev: &TabReadAnalysis,
        hud: Option<HudNameRetryCtx<'_>>,
        ocr: &WinOcr,
        row_mask: [bool; 4],
    ) -> bool {
        let (gained, rescued_clean) = self.rescue_tab_names_from_with_reader_ex(
            prev,
            row_mask,
            true,
            |region| read_tab_nick_lines(region, ocr),
        );
        if !gained {
            return false;
        }
        if let Some((hud_frame, hud_scale, taken_hud_slots, excluded_rects)) = hud {
            let n = self.rows.len();
            if hud_frame.is_valid() && matches!(n, 3 | 4) {
                let start_slot = if n == 4 { 0 } else { 1 };
                let mut retry_mask = [false; 4];
                let mut retry_taken = taken_hud_slots;
                let mut clean_names: Vec<Vec<String>> = vec![Vec::new(); n];
                let mut merged_names: Vec<Vec<String>> = vec![Vec::new(); n];
                for ri in 0..n {
                    if let Some(slot) = self.rows[ri].name_slot.filter(|&s| s < 4) {
                        retry_taken |= 1 << slot;
                    } else if ri < 4 && row_mask[ri] && !self.rows[ri].tab_names.is_empty() {
                        retry_mask[ri] = true;
                        clean_names[ri] = if !rescued_clean[ri].is_empty() {
                            rescued_clean[ri].clone()
                        } else {
                            self.rows[ri].tab_names.clone()
                        };
                        merged_names[ri] = self.rows[ri].tab_names.clone();
                    }
                }
                if retry_mask.iter().any(|&b| b) {
                    // Read HUD slots once using clean rescued names as target hints, then try
                    // matching clean rescued names first (so a failed fading prefix from the newer
                    // frame cannot poison runner-up separation) before falling back to merged names.
                    let hud_names = read_hud_slot_names_range(
                        hud_frame,
                        hud_scale,
                        ocr,
                        retry_taken,
                        excluded_rects,
                        start_slot,
                        (&clean_names, retry_mask),
                    );
                    let clean_matched = match_tab_names_to_hud_slots_n(
                        &clean_names,
                        &hud_names,
                        retry_mask,
                        start_slot,
                    );
                    for (ri, slot) in clean_matched.into_iter().take(n).enumerate() {
                        if let Some(s) = slot {
                            self.rows[ri].name_slot = Some(s);
                            if !rescued_clean[ri].is_empty() {
                                self.rows[ri].tab_names = rescued_clean[ri].clone();
                            }
                            retry_mask[ri] = false;
                        }
                    }
                    if retry_mask.iter().any(|&b| b) {
                        let merged_matched = match_tab_names_to_hud_slots_n(
                            &merged_names,
                            &hud_names,
                            retry_mask,
                            start_slot,
                        );
                        for (ri, slot) in merged_matched.into_iter().take(n).enumerate() {
                            if let Some(s) = slot {
                                self.rows[ri].name_slot = Some(s);
                            }
                        }
                    }
                }
            }
        }
        true
    }

    #[cfg(test)]
    pub(super) fn rescue_tab_names_from_with_reader(
        &mut self,
        prev: &TabReadAnalysis,
        row_mask: [bool; 4],
        retry_unbound: bool,
        read_lines: impl Fn(&Frame) -> Vec<String>,
    ) -> bool {
        self.rescue_tab_names_from_with_reader_ex(prev, row_mask, retry_unbound, read_lines)
            .0
    }

    fn rescue_tab_names_from_with_reader_ex(
        &mut self,
        prev: &TabReadAnalysis,
        row_mask: [bool; 4],
        retry_unbound: bool,
        read_lines: impl Fn(&Frame) -> Vec<String>,
    ) -> (bool, Vec<Vec<String>>) {
        fn rows_index_compatible(cur: &TabRow, old: &TabRow) -> bool {
            if let (Some(a), Some(b)) = (cur.portrait.as_ref(), old.portrait.as_ref()) {
                if a.similarity(b) < 0.72 {
                    return false;
                }
            }
            for (ta, tb) in cur.tiles.iter().zip(&old.tiles) {
                if let (Some(ca), Some(cb)) = (
                    ta.as_ref().and_then(|t| t.catalog_id),
                    tb.as_ref().and_then(|t| t.catalog_id),
                ) {
                    if ca != cb {
                        return false;
                    }
                }
            }
            true
        }

        let n = self.rows.len();
        let mut prev_pool: Vec<&TabRow> = prev.rows.iter().collect();
        if n == 4 && prev.rows.len() == 3 {
            if let Some(prev_own) = prev.own_row.as_ref() {
                prev_pool.push(prev_own);
            }
        }
        let mut pairs: Vec<Option<usize>> = vec![None; n];
        let mut used_prev = vec![false; prev_pool.len()];
        if n == 4 && prev.rows.len() == 3 {
            let owned_pool: Vec<TabRow> = prev_pool.iter().map(|r| (*r).clone()).collect();
            for (ri, cur) in self.rows.iter().enumerate() {
                if let Some(matched) = previous_tab_player(cur, &self.rows, &owned_pool) {
                    if let Some(pi) = owned_pool.iter().position(|r| std::ptr::eq(r, matched)) {
                        pairs[ri] = Some(pi);
                        used_prev[pi] = true;
                    }
                }
            }
        } else {
            for (ri, cur) in self.rows.iter().enumerate() {
                if let Some(matched) = previous_tab_player(cur, &self.rows, &prev.rows) {
                    if let Some(pi) = prev.rows.iter().position(|r| std::ptr::eq(r, matched)) {
                        pairs[ri] = Some(pi);
                        used_prev[pi] = true;
                    }
                }
            }
        }
        // Per-row index fallback when both analyses have the same row count: an unrelated degraded
        // row must never block compatible duplicate rows from pairing with their earlier slot!
        if n == prev.rows.len() {
            for ri in 0..n {
                if pairs[ri].is_none()
                    && !used_prev[ri]
                    && rows_index_compatible(&self.rows[ri], &prev.rows[ri])
                {
                    pairs[ri] = Some(ri);
                    used_prev[ri] = true;
                }
            }
        }

        let merge_from = |dst: &mut TabRow, src: &TabRow| -> (bool, Vec<String>) {
            let candidates: Vec<String> = if !src.tab_names.is_empty() {
                src.tab_names.clone()
            } else if src.name_region.is_valid() {
                extract_tab_names_from_lines(&read_lines(&src.name_region))
            } else {
                Vec::new()
            };
            if candidates.is_empty() {
                return (false, candidates);
            }
            // Drop any failed fading prefix/suffix that a rescued candidate strictly extends
            // (e.g. `"longplayername"` -> `"longplayername01"`) so lazy retries aren't poisoned.
            let before_len = dst.tab_names.len();
            dst.tab_names.retain(|old| {
                candidates.contains(old)
                    || !candidates.iter().any(|c| {
                        c.len() > old.len()
                            && (c.starts_with(old.as_str()) || c.ends_with(old.as_str()))
                    })
            });
            let mut changed = dst.tab_names.len() != before_len;
            for name in &candidates {
                if !dst.tab_names.contains(name) {
                    dst.tab_names.push(name.clone());
                    changed = true;
                }
            }
            (changed, candidates)
        };

        let own_dup_rows: Vec<usize> = self
            .own_row
            .as_ref()
            .and_then(|own| own.portrait.as_ref())
            .map(|op| {
                self.rows
                    .iter()
                    .enumerate()
                    .filter_map(|(ri, r)| {
                        r.portrait
                            .as_ref()
                            .is_some_and(|rp| op.similarity(rp) >= 0.86)
                            .then_some(ri)
                    })
                    .collect()
            })
            .unwrap_or_default();

        let mut gained = false;
        let mut rescued_clean = vec![Vec::new(); n];
        for ri in 0..n {
            let want_masked = ri < 4
                && row_mask[ri]
                && (self.rows[ri].tab_names.is_empty()
                    || (retry_unbound && self.rows[ri].name_slot.is_none()));
            let want_own_dup = own_dup_rows.contains(&ri) && self.rows[ri].tab_names.is_empty();
            if !(want_masked || want_own_dup) {
                continue;
            }
            if let Some(pi) = pairs[ri] {
                let (added, cands) = merge_from(&mut self.rows[ri], prev_pool[pi]);
                if !cands.is_empty() {
                    rescued_clean[ri] = cands;
                }
                if added {
                    gained = true;
                }
            }
        }
        if !own_dup_rows.is_empty() {
            if let (Some(own), Some(prev_own)) = (self.own_row.as_mut(), prev.own_row.as_ref()) {
                if own.tab_names.is_empty()
                    && rows_index_compatible(own, prev_own)
                    && merge_from(own, prev_own).0
                {
                    gained = true;
                }
            }
        }
        (gained, rescued_clean)
    }
}

/// Runs HUD-only nickname OCR against already-cached Tab nicknames for unresolved duplicate-portrait
/// rows (supports both 3-row local Tab reads on HUD slots `1..=3` AND 1–4-row SWF synced payloads
/// on HUD slots `0..=3` when `allow_slot0 == true`!).
pub fn resolve_cached_tab_names_against_hud(
    tab_names_per_row: &[Vec<String>],
    hud: &Frame,
    hud_scale: i32,
    ocr: &WinOcr,
    row_mask: [bool; 4],
    taken_hud_slots: u8,
    excluded_rects: &[(i32, i32, i32, i32)],
    allow_slot0: bool,
) -> [Option<usize>; 4] {
    let n = tab_names_per_row.len();
    let valid_len = if allow_slot0 {
        (1..=4).contains(&n)
    } else {
        matches!(n, 3 | 4)
    };
    if !hud.is_valid() || !valid_len || !(0..n).any(|i| row_mask[i]) {
        return [None; 4];
    }
    let start_slot = if allow_slot0 || n == 4 { 0 } else { 1 };
    let has_target = tab_names_per_row
        .iter()
        .enumerate()
        .any(|(ri, names)| ri < 4 && row_mask[ri] && !names.is_empty());
    if !has_target {
        return [None; 4];
    }
    let hud_names = read_hud_slot_names_range(
        hud,
        hud_scale,
        ocr,
        taken_hud_slots,
        excluded_rects,
        start_slot,
        (tab_names_per_row, row_mask),
    );
    match_tab_names_to_hud_slots_n(tab_names_per_row, &hud_names, row_mask, start_slot)
}
