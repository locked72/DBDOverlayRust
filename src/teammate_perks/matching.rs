use super::*;

#[derive(Clone)]
pub struct TabReadAnalysis {
    pub frame_w: u32,
    pub frame_h: u32,
    pub ui_scale_pct: i32,
    pub fitted_scale: Option<f32>,
    pub read_perks: usize,
    pub read_ms: u64,
    pub(super) rows: Vec<TabRow>,
    pub(super) failure: Option<TabOutcome>,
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
pub(super) fn fuzzy_suffix_similarity(tab_name: &str, hud_name: &str) -> f32 {
    if hud_name.is_empty() || tab_name.is_empty() {
        return 0.0;
    }
    if tab_name.ends_with(hud_name) {
        return 1.0;
    }
    // Prevent Anonymous-mode numeric suffixes ("meg01" vs "meg02") from fuzzy-matching at 0.80!
    pub(super) fn trailing_digits(s: &str) -> &str {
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
pub(super) fn enhance_hud_name_for_ocr(region: &Frame, thresh_delta: u8) -> Frame {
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
pub(super) fn enhance_tab_name_for_ocr(region: &Frame) -> Frame {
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

pub(super) fn strip_tab_ping_suffix(line: &str) -> Option<&str> {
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

pub(super) fn extract_tab_names_from_lines(raw_lines: &[String]) -> Vec<String> {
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

pub(super) fn read_tab_nick_lines(region: &Frame, ocr: &WinOcr) -> Vec<String> {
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

pub(super) fn read_hud_nick_lines(region: &Frame, ocr: &WinOcr) -> Vec<String> {
    if !region.is_valid() {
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

    let scaled = resize_bgra(region, region.width.saturating_mul(2), region.height.saturating_mul(2));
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

pub(super) fn read_hud_slot_names(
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

pub(super) fn match_tab_names_to_hud_slots(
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

pub struct TeammatePerksState {
    pub(super) hud_portraits: [Vec<PortraitFeature>; 4],
    pub(super) hud_occluded: [bool; 4],
    pub(super) hud_obsession: Option<usize>,
    pub slots: [Option<TeammateSlotPerks>; 4], // slots 1..3 used for teammates
    pub status: String,
    pub(super) last_tab_read_complete: bool,
    pub(super) pending_rows: Vec<TabRow>,
    pub(super) unresolved_rows: bool,
    pub(super) is_demo: bool,
    pub(super) generation: u64,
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
        let any_ambiguous = rows.iter().any(|r| r.portrait_ambiguous);
        if (allow_unanchored_pigeonhole || has_explicit_anchor || !any_ambiguous)
            && rows.len() == 3
            && slots[..3].iter().flatten().count() == 2
        {
            let row = slots[..3].iter().position(Option::is_none).unwrap();
            let hud = (1..=3).find(|&j| !slots.contains(&Some(j))).unwrap();
            if (self.hud_occluded[hud] || !self.hud_portraits[hud].is_empty() || raw_scores[row][hud] >= 0.30)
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

    pub(super) fn assign_pending_rows(&mut self) -> bool {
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

pub(super) fn band_colours_excluding_portrait(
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
pub(super) fn perk_center_symmetry_score(frame: &Frame, cx: i32, cy: i32, half: i32) -> f32 {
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

pub(super) fn perk_diamond_score_step(frame: &Frame, cx: i32, cy: i32, half: i32, min_step: usize) -> f32 {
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

pub(super) fn capture_diamond_tile(frame: &Frame, cx: i32, cy: i32, half: i32) -> Option<CapturedTile> {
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

pub(super) fn cached_sharpened_tile(tile: &CapturedTile, target_u: u32) -> Option<std::sync::Arc<Vec<u8>>> {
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

