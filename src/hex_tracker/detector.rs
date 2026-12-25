use crate::capture::Frame;
use crate::vision::{
    connected_components_into, match_template_ncc_with_scratch, resize_bgra, resize_bgra_into,
    ConnectedComp, GrayImage, GrayIntegral, NccTemplate,
};

use super::aliases::{adjacent_ocr_line, is_hex_status_header, parse_reveal};

pub fn hex_strip_width(client_width: i32, client_height: i32) -> i32 {
    // Wide enough for long localized Hex names (e.g. "ПОРЧА: НИКОМУ НЕ СКРЫТЬСЯ ОТ СМЕРТИ",
    // German/French/Spanish titles) across 70%..105% HUD scales, scaling properly on <16:9 (4:3/5:4).
    let ref_h = crate::cv_util::ui_ref_scale(client_width as f32, client_height as f32) * 1080.0;
    ((ref_h * 0.54).floor() as i32).clamp(1, client_width.max(1))
}

/// A solid black or blank DXGI/GDI frame cannot confirm that a status is gone.
/// Samples densely enough so dark indoor maps / Dredge Nightfall still count when HUD icons exist.
pub fn usable_hex_strip(strip: &Frame) -> bool {
    strip.is_valid()
        && strip
            .rows()
            .step_by(11)
            .flat_map(|row| row.chunks_exact(4).step_by(9))
            .filter(|pixel| pixel[..3].iter().any(|&value| value > 22))
            .take(6)
            .count()
            == 6
}

pub fn hex_notice_region(strip: &Frame) -> Frame {
    // Covers up to 6 stacked right-side notifications (`CURSED` / `EXPOSED` / `OBLIVIOUS` / BP toasts)
    // across 70%..115% HUD scales while staying cleanly above our default `HexTracker` overlay (`y >= 56%`)
    // and the bottom-right perk diamond cluster!
    let h = strip.height as i32;
    strip.crop(0, h * 3 / 100, strip.width as i32, h * 46 / 100)
}

/// Zeroes out an opaque screen-space rectangle (e.g. our own visible `HexTracker` overlay when
/// capture exclusion is OFF) inside `frame` so we never self-read our own overlay text!
pub fn mask_screen_rect_in_frame(frame: &mut Frame, rect: (i32, i32, i32, i32)) {
    frame.zero_screen_rect(rect.0, rect.1, rect.2, rect.3);
}

/// Builds a chroma-suppressed, locally stretched grayscale image upscaled by `scale`× so muted
/// silver-grey DBD Hex subtitles (`HEX: RUIN`, `HEX: BLOOD FAVOUR`, `HEX: PENTIMENTO`) over bright
/// sunlit straw/corn/snow pop out cleanly for WinRT OCR.
fn enhance_hex_toast_for_ocr(crop: &Frame, scale: u32) -> Frame {
    if !crop.is_valid() || crop.width < 8 || crop.height < 8 {
        return Frame::empty();
    }
    let up = if scale > 1 {
        resize_bgra(crop, crop.width.saturating_mul(scale), crop.height.saturating_mul(scale))
    } else {
        crop.clone()
    };
    let n = (up.width * up.height) as usize;
    let mut scores = vec![0u8; n];
    let mut hist = [0u32; 256];
    for (i, px) in up.rows().flat_map(|r| r.chunks_exact(4)).enumerate() {
        let (b, g, r) = (px[0], px[1], px[2]);
        let min_c = b.min(g).min(r);
        let max_c = b.max(g).max(r);
        let chroma = (max_c - min_c) as i32;
        let luma = ((u16::from(b) * 29 + u16::from(g) * 150 + u16::from(r) * 77) >> 8) as i32;
        // Suppress colorful warm straw/corn (`chroma = 60..110`) while preserving desaturated
        // bright & muted silver-white toast glyphs (`chroma <= 35`).
        let s = (luma - (chroma * 85) / 100).clamp(0, 255) as u8;
        scores[i] = s;
        hist[s as usize] += 1;
    }
    let total = n.max(1) as u32;
    let low_target = total * 15 / 100;
    let high_target = total * 995 / 1000;
    let mut acc = 0u32;
    let mut lo = 0u8;
    let mut hi = 255u8;
    for (v, &c) in hist.iter().enumerate() {
        let prev = acc;
        acc += c;
        if prev < low_target && acc >= low_target {
            lo = v as u8;
        }
        if prev < high_target && acc >= high_target {
            hi = v as u8;
            break;
        }
    }
    let span = i32::from(hi.saturating_sub(lo)).max(24);
    // Render dark letters on a clean white background (WinRT OCR is markedly more accurate
    // on black-on-white text for muted silver-grey subtitles over sunlit straw/corn!).
    let mut bgra = vec![255u8; n * 4];
    for (i, &s) in scores.iter().enumerate() {
        let norm = ((i32::from(s) - i32::from(lo)).max(0) * 255 / span).min(255) as u8;
        let v = 255u8.saturating_sub(norm);
        let off = i * 4;
        bgra[off] = v;
        bgra[off + 1] = v;
        bgra[off + 2] = v;
        bgra[off + 3] = 255;
    }
    Frame::from_bgra_at(up.width, up.height, bgra, up.origin_x, up.origin_y, up.captured_at)
}

/// Engine-aware variant of `hex_toast_fallback_crops`: skips headers whose adjacent line already
/// resolved a Hex name, and avoids 3× upscaling into Built-in PaddleOCR (whose DBNet downscales
/// huge crops back down).
pub fn hex_toast_fallback_crops_for_engine(
    roi: &Frame,
    pages: &[Vec<crate::vision::OcrLine>],
    needs_name: bool,
    using_builtin: bool,
) -> Vec<Frame> {
    if !roi.is_valid() || roi.width < 32 || roi.height < 32 {
        return Vec::new();
    }
    let mut resolved_bands: Vec<(f32, f32)> = Vec::new();
    let mut header_bands: Vec<(f32, f32, f32)> = Vec::new();
    for page in pages {
        for (i, line) in page.iter().enumerate() {
            if !is_hex_status_header(&line.text) {
                continue;
            }
            let next = page
                .iter()
                .enumerate()
                .filter(|&(j, cand)| j != i && adjacent_ocr_line(line, cand))
                .min_by(|(_, a), (_, b)| a.bounds.1.total_cmp(&b.bounds.1))
                .map(|(_, cand)| cand.text.as_str());
            let (x1, y1, x2, y2) = line.bounds;
            let h = (y2 - y1).max(14.0);
            // Already resolved on ANY language page -> cancel Stage 2 for this toast band!
            if parse_reveal(&line.text, next).is_some() {
                resolved_bands.push((y1, h));
                continue;
            }
            // Deduplicate the same header across multi-language OCR pages.
            if !header_bands.iter().any(|&(_, py, _)| (py - y1).abs() <= h * 0.8) {
                header_bands.push((x2.max(x1 + 60.0), y1, h));
            }
        }
    }
    header_bands.retain(|&(_, y1, h)| {
        !resolved_bands
            .iter()
            .any(|&(ry, rh)| (ry - y1).abs() <= h.max(rh) * 0.8)
    });
    let mut crops = Vec::new();
    for &(x2, y1, h) in header_bands.iter().take(2) {
        let cy0 = (y1 - h * 0.4).floor().max(0.0) as i32;
        let cy1 = (y1 + h * 3.4).ceil().min(roi.height as f32) as i32;
        let cw = (x2 + 28.0).ceil().min(roi.width as f32).max(64.0) as i32;
        let sub = roi.crop(0, cy0, cw, (cy1 - cy0).max(16));
        let scale = if using_builtin {
            if sub.height < 64 { 2 } else { 1 }
        } else {
            3
        };
        let enh = enhance_hex_toast_for_ocr(&sub, scale);
        if enh.is_valid() {
            crops.push(enh);
        }
    }
    if crops.is_empty() && needs_name {
        let sub = roi.crop(0, 0, roi.width as i32, ((roi.height as i32) * 65 / 100).max(32));
        let scale = if using_builtin { 1 } else { 2 };
        let enh = enhance_hex_toast_for_ocr(&sub, scale);
        if enh.is_valid() {
            crops.push(enh);
        }
    }
    crops
}

#[derive(Default)]
struct HexScratch {
    scaled_bgra: Vec<u8>,
    gray_min: GrayImage,
    gray_luma: GrayImage,
    bits: Vec<u8>,
    mask: Vec<u8>,
    cc_visited: Vec<bool>,
    cc_stack: Vec<(usize, usize)>,
    cc_comps: Vec<ConnectedComp>,
    patch_scratch: GrayImage,
    ncc_integral: GrayIntegral,
}

pub struct HexDetector {
    templates: Vec<NccTemplate>,
    scratch: std::cell::RefCell<HexScratch>,
}

impl HexDetector {
    pub fn new() -> Self {
        // Recognition reference: Dead by Daylight Wiki, File:IconStatusEffects cursed.png.
        let png = include_bytes!("../../assets/ui/hud/cursed_status_reference.png");
        let rgba = image::load_from_memory(png)
            .expect("embedded Cursed reference")
            .into_rgba8();
        let glyph = image::imageops::crop_imm(&rgba, 15, 12, 93, 95).to_image();
        let templates = [12, 14, 16, 18, 21, 24, 27, 30]
            .into_iter()
            .filter_map(|size| {
                let resized = image::imageops::resize(
                    &glyph,
                    size,
                    size,
                    image::imageops::FilterType::Triangle,
                );
                NccTemplate::from_gray(&GrayImage {
                    width: size,
                    height: size,
                    data: resized
                        .pixels()
                        .map(|p| {
                            (u16::from(p[0].min(p[1]).min(p[2])) * u16::from(p[3]) / 255) as u8
                        })
                        .collect(),
                })
            })
            .collect();
        Self {
            templates,
            scratch: std::cell::RefCell::new(HexScratch::default()),
        }
    }

    fn locate_at_scale(&self, strip: &Frame, hud_scale: i32) -> Option<(i32, i32, i32, i32)> {
        let ref_h = strip.ui_ref_scale() * 1080.0;
        let hud_height = ref_h * (hud_scale as f32 / 100.0).clamp(0.65, 1.15);
        let factor = 720.0 / hud_height;
        let small_hud = hud_height < 820.0;
        let glyph_white: u8 = if small_hud { 112 } else { 140 };
        let (w, h) = (strip.width as i32, strip.height as i32);
        // Rightmost 17% of reference HUD height covers both DBD status columns up to 115% HUD scale while
        // excluding 3D world geometry (red generators) and Bloodpoint text labels!
        let icon_w = ((ref_h * 0.17).floor() as i32).clamp(1, w);
        let area = strip.crop(w - icon_w, h * 5 / 100, icon_w, h * 72 / 100);
        if !area.is_valid() {
            return None;
        }
        // Fast crimson prescan before `resize_bgra` + connected_components:
        // skips ~90%+ of match frames where no red Hex/status diamond exists on the right edge!
        // Includes orange-free translucent crimson (`sat >= 18%`) for Patch 10.3+ discs over bright snow/sky.
        let quick_step = if hud_height < 600.0 { 1usize } else { 2usize };
        let quick_min = if small_hud { 4u32 } else { 6u32 };
        let mut quick_crimson = 0u32;
        for y in (0..area.height).step_by(quick_step) {
            let row = area.row_bytes(y);
            for px in row.chunks_exact(4).step_by(quick_step) {
                let (b, g, r) = (px[0], px[1], px[2]);
                let gb = g.max(b);
                let diff = r.saturating_sub(gb);
                let std_hit = r >= 30 && diff >= 13 && u32::from(diff) * 100 >= u32::from(r) * 28;
                let crimson_hit = !std_hit
                    && r >= 42
                    && diff >= 18
                    && u32::from(diff) * 100 >= u32::from(r) * 18
                    && u32::from(g.saturating_sub(b)) * 3 <= u32::from(r.saturating_sub(g));
                if std_hit || crimson_hit {
                    quick_crimson += 1;
                    if quick_crimson >= quick_min {
                        break;
                    }
                }
            }
            if quick_crimson >= quick_min {
                break;
            }
        }
        if quick_crimson < quick_min {
            return None;
        }
        let mut scratch = self.scratch.borrow_mut();
        let (sw, sh, use_scaled_buf) = if (factor - 1.0).abs() <= 0.015 {
            (area.width, area.height, false)
        } else {
            let tw = ((icon_w as f32 * factor).round() as u32).max(1);
            let th = ((area.height as f32 * factor).round() as u32).max(1);
            if !resize_bgra_into(&area, tw, th, &mut scratch.scaled_bgra) {
                return None;
            }
            (tw, th, true)
        };
        let inv_scale = if use_scaled_buf { 1.0 / factor } else { 1.0 };
        let to_screen_rect = |x0: i32, y0: i32, x1: i32, y1: i32| -> (i32, i32, i32, i32) {
            let sx = area.origin_x + (x0 as f32 * inv_scale).floor() as i32;
            let sy = area.origin_y + (y0 as f32 * inv_scale).floor() as i32;
            let sw_s = (((x1 - x0 + 1).max(1) as f32) * inv_scale).ceil() as i32;
            let sh_s = (((y1 - y0 + 1).max(1) as f32) * inv_scale).ceil() as i32;
            (sx, sy, sw_s.max(8), sh_s.max(8))
        };
        let n_px = (sw * sh) as usize;
        scratch.gray_min.width = sw;
        scratch.gray_min.height = sh;
        scratch.gray_min.data.resize(n_px, 0);
        scratch.gray_luma.width = sw;
        scratch.gray_luma.height = sh;
        scratch.gray_luma.data.resize(n_px, 0);
        scratch.bits.resize(n_px, 0);
        scratch.mask.resize(n_px, 0);
        let HexScratch {
            scaled_bgra,
            gray_min,
            gray_luma,
            bits,
            mask,
            cc_visited,
            cc_stack,
            cc_comps,
            patch_scratch,
            ncc_integral,
        } = &mut *scratch;

        // Single-pass pixel prep: compute gray_min, gray_luma, and all 4 red-mask predicates as
        // bitflags in ONE pass while filling Pass 1 `mask`.
        // Note: `BIT_CRIMSON` intentionally accepts lower saturation (`>= 18%`) for orange-free
        // translucent Patch 10.3+ crimson rings over bright Ormond snow / Eyrie / Dead Sands sky!
        const BIT_STD: u8 = 1 << 0;
        const BIT_CRIMSON: u8 = 1 << 1;
        const BIT_BURGUNDY: u8 = 1 << 2;
        const BIT_STRICT: u8 = 1 << 3;
        let mut std_hits = 0u32;
        let mut crimson_hits = 0u32;
        let mut burgundy_hits = 0u32;
        let mut strict_hits = 0u32;
        let mut crimson_diff_std = false;
        let mut burgundy_diff_crimson = false;
        let mut strict_diff_crimson = false;
        let mut prep_pixel = |i: usize, b: u8, g: u8, r: u8| {
            gray_min.data[i] = r.min(g).min(b);
            gray_luma.data[i] =
                ((u16::from(b) * 29 + u16::from(g) * 150 + u16::from(r) * 77) >> 8) as u8;
            let gb = g.max(b);
            let diff = r.saturating_sub(gb);
            let std_hit = r >= 30 && diff >= 13 && u32::from(diff) * 100 >= u32::from(r) * 28;
            let rg = r.saturating_sub(g);
            let g_over_b = g.saturating_sub(b);
            let is_crimson = r >= 42
                && diff >= 18
                && u32::from(diff) * 100 >= u32::from(r) * 18
                && u32::from(g_over_b) * 3 <= u32::from(rg);
            mask[i] = u8::from(std_hit);
            if is_crimson != std_hit {
                crimson_diff_std = true;
            }
            if !std_hit && !is_crimson {
                bits[i] = 0;
                return;
            }
            let mut flags = 0u8;
            if std_hit {
                std_hits += 1;
                flags |= BIT_STD;
            }
            if is_crimson {
                crimson_hits += 1;
                flags |= BIT_CRIMSON;
            }
            let is_burgundy = std_hit
                && r >= 42
                && diff >= 22
                && u32::from(diff) * 100 >= u32::from(r) * 32
                && g <= b.saturating_add(10);
            if is_burgundy {
                flags |= BIT_BURGUNDY;
                burgundy_hits += 1;
            }
            if is_burgundy != is_crimson {
                burgundy_diff_crimson = true;
            }
            let is_strict =
                std_hit && r >= 38 && diff >= 24 && u32::from(diff) * 100 >= u32::from(r) * 35;
            if is_strict {
                flags |= BIT_STRICT;
                strict_hits += 1;
            }
            if is_strict != is_crimson {
                strict_diff_crimson = true;
            }
            bits[i] = flags;
        };
        if use_scaled_buf {
            for (i, pixel) in scaled_bgra.chunks_exact(4).enumerate() {
                prep_pixel(i, pixel[0], pixel[1], pixel[2]);
            }
        } else {
            for (i, pixel) in area.rows().flat_map(|row| row.chunks_exact(4)).enumerate() {
                prep_pixel(i, pixel[0], pixel[1], pixel[2]);
            }
        }

        if std_hits < 20 && crimson_hits < 20 {
            return None;
        }

        let templates = &self.templates;
        let luma_patch_has_contrast = |luma: &GrayImage, px0: i32, py0: i32, pw: i32, ph: i32| -> bool {
            if pw <= 0 || ph <= 0 || luma.width == 0 || luma.height == 0 {
                return false;
            }
            let lw_i = luma.width as i32;
            let lh_i = luma.height as i32;
            let x0 = px0.clamp(0, lw_i) as usize;
            let y0 = py0.clamp(0, lh_i) as usize;
            let x1 = px0.saturating_add(pw).clamp(0, lw_i) as usize;
            let y1 = py0.saturating_add(ph).clamp(0, lh_i) as usize;
            if x1 <= x0 || y1 <= y0 {
                return false;
            }
            let lw = luma.width as usize;
            let total = (x1 - x0) * (y1 - y0);
            let mut dark_cnt = 0usize;
            let mut min_l = 255u8;
            let mut max_l = 0u8;
            for yy in y0..y1 {
                let row = &luma.data[yy * lw + x0..yy * lw + x1];
                for &v in row {
                    if v < 95 {
                        dark_cnt += 1;
                    }
                    min_l = min_l.min(v);
                    max_l = max_l.max(v);
                }
            }
            if max_l.saturating_sub(min_l) < 85 {
                return false;
            }
            if dark_cnt * 100 >= total * 30 {
                return true;
            }
            // Patch 10.3+ translucent status disc over bright snow/sky (`outside_luma >= 165`):
            // dark interior sits around `luma 95..148` — still >= 35 below the surrounding bright
            // map background and >= 70 below the white skull glyph peak, while plain snow fails!
            // Use the 2nd-brightest of the 4 border sides so an adjacent dark status icon directly
            // below/above Cursed (e.g. Broken at +10px) cannot drag `outside_luma` below 165, while
            // a single bright toast edge on a dark map still has 3 dark sides and rejects!
            let pad = (pw.max(ph) / 2).clamp(8, 16);
            let bx0 = px0.saturating_sub(pad).clamp(0, lw_i - 1) as usize;
            let bx1 = px0.saturating_add(pw + pad).clamp(0, lw_i - 1) as usize;
            let by0 = py0.saturating_sub(pad).clamp(0, lh_i - 1) as usize;
            let by1 = py0.saturating_add(ph + pad).clamp(0, lh_i - 1) as usize;
            let (mut top_sum, mut bot_sum, mut h_n) = (0u32, 0u32, 0u32);
            for xx in (bx0..=bx1).step_by(2) {
                top_sum += u32::from(luma.data[by0 * lw + xx]);
                bot_sum += u32::from(luma.data[by1 * lw + xx]);
                h_n += 1;
            }
            let (mut left_sum, mut right_sum, mut v_n) = (0u32, 0u32, 0u32);
            for yy in (by0..=by1).step_by(2) {
                left_sum += u32::from(luma.data[yy * lw + bx0]);
                right_sum += u32::from(luma.data[yy * lw + bx1]);
                v_n += 1;
            }
            let mut sides = [
                (top_sum / h_n.max(1)) as u8,
                (bot_sum / h_n.max(1)) as u8,
                (left_sum / v_n.max(1)) as u8,
                (right_sum / v_n.max(1)) as u8,
            ];
            sides.sort_unstable();
            let outside_luma = sides[2];
            if outside_luma < 165 {
                return false;
            }
            let rel_cut = max_l
                .saturating_sub(70)
                .min(outside_luma.saturating_sub(35))
                .min(155);
            let mut rel_dark = 0usize;
            for yy in y0..y1 {
                for &v in &luma.data[yy * lw + x0..yy * lw + x1] {
                    if v <= rel_cut {
                        rel_dark += 1;
                    }
                }
            }
            rel_dark * 100 >= total * 30
        };
        let mut saw_oversized_red = false;
        let mut check_mask_dual = |mask: &[u8],
                                   gray_a: &GrayImage,
                                   luma: &GrayImage,
                                   white_cut_a: u8,
                                   ncc_cut_a: f32,
                                   also_check_luma: bool,
                                   oversized_flag: &mut bool|
         -> Option<(i32, i32, i32, i32)> {
            let sw = gray_a.width as usize;
            connected_components_into(mask, gray_a.width, gray_a.height, cc_visited, cc_stack, cc_comps);
            cc_comps.iter().find_map(|c| {
                let (cw, ch) = (c.width() as i32, c.height() as i32);
                if cw > 40 || ch > 40 || c.area > 420 {
                    *oversized_flag = true;
                }
                if !(16..=46).contains(&cw)
                    || !(16..=46).contains(&ch)
                    || cw * 3 < ch * 2
                    || ch * 3 < cw * 2
                {
                    return None;
                }
                // Validate hollow 4-quadrant circular ring geometry (rejects solid red blobs,
                // partial crescent fills on `REPAIRS +407` / `COOP ACTION +363`, digits, and world edges!).
                let bbox_area = (cw * ch).max(1) as f32;
                let fill = c.area as f32 / bbox_area;
                if !(0.15..=0.62).contains(&fill) {
                    return None;
                }
                let mid_x = (c.min_x + c.max_x) / 2;
                let mid_y = (c.min_y + c.max_y) / 2;
                let rx = (cw as f32 * 0.5).max(4.0);
                let ry = (ch as f32 * 0.5).max(4.0);
                let mut center_tot = 0u32;
                let mut center_red = 0u32;
                let mut quad = [0u32; 4]; // top, bottom, left, right arcs
                for yy in c.min_y..=c.max_y {
                    let ny = (yy as f32 - mid_y as f32) / ry;
                    for xx in c.min_x..=c.max_x {
                        let nx = (xx as f32 - mid_x as f32) / rx;
                        let r2 = nx * nx + ny * ny;
                        let is_red = mask[yy as usize * sw + xx as usize] != 0;
                        if r2 <= 0.36 * 0.36 {
                            center_tot += 1;
                            if is_red {
                                center_red += 1;
                            }
                        } else if is_red && r2 >= 0.45 * 0.45 {
                            if ny.abs() >= nx.abs() {
                                if ny < 0.0 { quad[0] += 1; } else { quad[1] += 1; }
                            } else if nx < 0.0 {
                                quad[2] += 1;
                            } else {
                                quad[3] += 1;
                            }
                        }
                    }
                }
                if center_tot > 0 && center_red * 100 > center_tot * 18 {
                    return None;
                }
                if quad.iter().any(|&q| q < 2) {
                    return None;
                }

                let size = (cw + ch) / 2;
                let tolerance = (size / 8).clamp(2, 4);
                let mut match_on = |img: &GrayImage, white_cut: u8, ncc_cut: f32| -> bool {
                    templates.iter().any(|tpl| {
                        let glyph = tpl.width as i32;
                        if glyph * 20 < size * 9 || glyph * 4 > size * 3 {
                            return false;
                        }
                        let px0 = c.min_x as i32 + (cw - glyph) / 2 - tolerance;
                        let py0 = c.min_y as i32 + (ch - glyph) / 2 - tolerance;
                        let pw = glyph + 2 * tolerance;
                        let ph = glyph + 2 * tolerance;
                        // Require BOTH bright glyph strokes AND a dark/translucent status-disc interior
                        // (rejects plain Ormond snow 170..235 with 0% dark interior!).
                        if !luma_patch_has_contrast(luma, px0, py0, pw, ph) {
                            return false;
                        }
                        img.crop_into(px0, py0, pw, ph, patch_scratch);
                        !patch_scratch.data.is_empty()
                            && patch_scratch.data.iter().filter(|&&v| v >= white_cut).take(6).count() == 6
                            && match_template_ncc_with_scratch(patch_scratch, ncc_integral, tpl, 1).0 >= ncc_cut
                    })
                };
                let ok = match_on(gray_a, white_cut_a, ncc_cut_a)
                    || (also_check_luma && match_on(luma, glyph_white.saturating_sub(6), 0.74));
                ok.then(|| to_screen_rect(c.min_x as i32, c.min_y as i32, c.max_x as i32, c.max_y as i32))
            })
        };

        // Pass 1: exact standard red-ring + min-channel skull match (fastest & cleanest).
        // When `BIT_STD == BIT_CRIMSON` (`!crimson_diff_std`), also check `gray_luma` right here
        // so skipping Pass 2 never drops clean crimson Cursed icons under warm ReShade LUTs!
        if std_hits >= 20 {
            let check_luma_in_p1 = !crimson_diff_std && crimson_hits >= 20;
            if let Some(r) = check_mask_dual(
                mask,
                gray_min,
                gray_luma,
                glyph_white,
                0.72,
                check_luma_in_p1,
                &mut saw_oversized_red,
            ) {
                return Some(r);
            }
        }

        // Pass 2: orange-free crimson mask — checked on BOTH min-channel & luma in ONE connected_components run!
        if crimson_hits >= 20 && (crimson_diff_std || std_hits < 20) {
            for (m, &f) in mask.iter_mut().zip(bits.iter()) {
                *m = u8::from((f & BIT_CRIMSON) != 0);
            }
            if let Some(r) = check_mask_dual(mask, gray_min, gray_luma, glyph_white, 0.72, true, &mut saw_oversized_red) {
                return Some(r);
            }
        }

        // Pass 3: pure burgundy-magenta mask (`G <= B + 10`) — skip only if bit-for-bit identical to Pass 2!
        if burgundy_hits >= 20 && burgundy_diff_crimson {
            for (m, &f) in mask.iter_mut().zip(bits.iter()) {
                *m = u8::from((f & BIT_BURGUNDY) != 0);
            }
            if let Some(r) = check_mask_dual(mask, gray_min, gray_luma, glyph_white, 0.72, false, &mut saw_oversized_red) {
                return Some(r);
            }
        }

        // Pass 4: ReShade warm-LUT / tinted-white fallback with strict crimson ring (>=35% sat).
        if strict_hits >= 20 && strict_diff_crimson {
            for (m, &f) in mask.iter_mut().zip(bits.iter()) {
                *m = u8::from((f & BIT_STRICT) != 0);
            }
            if let Some(r) = check_mask_dual(
                mask,
                gray_luma,
                gray_luma,
                glyph_white.saturating_sub(6),
                0.74,
                false,
                &mut saw_oversized_red,
            ) {
                return Some(r);
            }
        }
        drop(check_mask_dual);

        // Pass 5 (red-map / red-wall resilience): when a reddish 3D map wall, grass, or generator aura
        // touches the Cursed circle and merges it into a >40px red component, anchor on compact bright
        // white (or warm-ReShade tinted white) totem clusters instead and verify BOTH a 4-quadrant
        // crimson ring surrounding the glyph AND a dark disc interior + strict Cursed template NCC!
        if saw_oversized_red && crimson_hits >= 40 {
            let white_cut = glyph_white.saturating_sub(14);
            let mut white_hits = 0u32;
            let mut fill_white = |i: usize, b: u8, g: u8, r: u8| {
                let mn = b.min(g).min(r);
                let mx = b.max(g).max(r);
                let neutral_w = mn >= white_cut && mx - mn <= 55;
                let warm_lut_w = r >= white_cut
                    && g >= white_cut
                    && r.abs_diff(g) <= 35
                    && b <= r
                    && mx - mn <= 115;
                let is_w = neutral_w || warm_lut_w;
                mask[i] = u8::from(is_w);
                if is_w {
                    white_hits += 1;
                }
            };
            if use_scaled_buf {
                for (i, pixel) in scaled_bgra.chunks_exact(4).enumerate() {
                    fill_white(i, pixel[0], pixel[1], pixel[2]);
                }
            } else {
                for (i, pixel) in area.rows().flat_map(|row| row.chunks_exact(4)).enumerate() {
                    fill_white(i, pixel[0], pixel[1], pixel[2]);
                }
            }
            if white_hits >= 14 {
                let sw_usize = sw as usize;
                let sh_usize = sh as usize;
                connected_components_into(mask, sw, sh, cc_visited, cc_stack, cc_comps);
                // Keep only compact glyph-sized white clusters (10..=30px at 720p) to skip wide UI banners/snow.
                for c in cc_comps.iter() {
                    let cw = c.width() as i32;
                    let ch = c.height() as i32;
                    if c.area < 14
                        || !(9..=30).contains(&cw)
                        || !(9..=30).contains(&ch)
                        || cw * 3 < ch * 2
                        || ch * 3 < cw * 2
                    {
                        continue;
                    }
                    let gsize = cw.max(ch);
                    let cx = (c.min_x + c.max_x) as i32 / 2;
                    let cy = (c.min_y + c.max_y) as i32 / 2;
                    let ring_r_in = ((gsize as f32) * 0.52).max(6.0);
                    let ring_r_out = ((gsize as f32) * 1.18).max(ring_r_in + 5.0);
                    let r_scan = ring_r_out.ceil() as i32;
                    let x0 = (cx - r_scan).max(0) as usize;
                    let x1 = (cx + r_scan).min(sw_usize as i32 - 1) as usize;
                    let y0 = (cy - r_scan).max(0) as usize;
                    let y1 = (cy + r_scan).min(sh_usize as i32 - 1) as usize;
                    let r_in2 = ring_r_in * ring_r_in;
                    let r_out2 = ring_r_out * ring_r_out;
                    let mut quad = [0u32; 4];
                    for yy in y0..=y1 {
                        let dy = yy as f32 - cy as f32;
                        let row_off = yy * sw_usize;
                        for xx in x0..=x1 {
                            let dx = xx as f32 - cx as f32;
                            let d2 = dx * dx + dy * dy;
                            if d2 >= r_in2 && d2 <= r_out2 && (bits[row_off + xx] & BIT_CRIMSON) != 0 {
                                if dy.abs() >= dx.abs() {
                                    if dy < 0.0 { quad[0] += 1; } else { quad[1] += 1; }
                                } else if dx < 0.0 {
                                    quad[2] += 1;
                                } else {
                                    quad[3] += 1;
                                }
                            }
                        }
                    }
                    if quad.iter().any(|&q| q < 3) {
                        continue;
                    }
                    let tolerance = (gsize / 6).clamp(2, 4);
                    let matched = templates.iter().any(|tpl| {
                        let glyph = tpl.width as i32;
                        if glyph * 10 < gsize * 7 || glyph * 10 > gsize * 16 {
                            return false;
                        }
                        let px0 = cx - glyph / 2 - tolerance;
                        let py0 = cy - glyph / 2 - tolerance;
                        let pw = glyph + 2 * tolerance;
                        let ph = glyph + 2 * tolerance;
                        if !luma_patch_has_contrast(gray_luma, px0, py0, pw, ph) {
                            return false;
                        }
                        gray_min.crop_into(px0, py0, pw, ph, patch_scratch);
                        if !patch_scratch.data.is_empty()
                            && patch_scratch.data.iter().filter(|&&v| v >= glyph_white).take(6).count() == 6
                            && match_template_ncc_with_scratch(patch_scratch, ncc_integral, tpl, 1).0 >= 0.72
                        {
                            return true;
                        }
                        gray_luma.crop_into(px0, py0, pw, ph, patch_scratch);
                        !patch_scratch.data.is_empty()
                            && patch_scratch
                                .data
                                .iter()
                                .filter(|&&v| v >= glyph_white.saturating_sub(6))
                                .take(6)
                                .count()
                                == 6
                            && match_template_ncc_with_scratch(patch_scratch, ncc_integral, tpl, 1).0 >= 0.74
                    });
                    if matched {
                        return Some(to_screen_rect(
                            cx - gsize,
                            cy - gsize,
                            cx + gsize,
                            cy + gsize,
                        ));
                    }
                }
            }
        }
        None
    }

    /// Scan the right HUD strip and return the logical screen-space rect of the matched Cursed icon.
    pub fn locate(&self, strip: &Frame, hud_scale: i32) -> Option<(i32, i32, i32, i32)> {
        if !strip.is_valid() {
            return None;
        }
        self.locate_at_scale(strip, hud_scale)
    }

    /// Scan the right HUD strip. Red rings delimit the status slots to search.
    #[cfg(test)]
    pub fn visible(&self, strip: &Frame, hud_scale: i32) -> bool {
        self.locate(strip, hud_scale).is_some()
    }
}

/// Fast (<0.2ms) prefilter checking whether the right-side Hex toast notice ROI contains
/// horizontal multi-character text strokes (bright white/silver or saturated crimson header ink
/// with repeated horizontal ink<->gap transitions) before invoking WinRT OCR!
/// Rejects bright sky/snow/clouds, tree silhouettes, and solid red generator/hook auras.
#[cfg(test)]
pub fn hex_notice_has_toast_text(roi: &Frame) -> bool {
    hex_notice_toast_profile(roi).0
}

/// Returns `(has_toast_text, has_crimson_status_accent)` in a single pass (<0.2ms):
/// - `has_toast_text`: multi-character horizontal white or red text strokes exist in `roi`.
/// - `has_crimson_status_accent`: a crimson status header OR a compact crimson status icon/ring
///   exists along the right notification column (true for every DBD Hex/Debuff toast `CURSED`,
///   `EXPOSED`, `OBLIVIOUS`, `BLINDNESS`, while false for pure white Bloodpoint / Tome popups).
pub fn hex_notice_toast_profile(roi: &Frame) -> (bool, bool) {
    if !roi.is_valid() || roi.width < 16 || roi.height < 16 {
        return (false, false);
    }
    // Scale sampling stride & thresholds with true UE5 HUD scale (`ui_ref_scale`) when viewport
    // dimensions are known (fixes 4:3 1440x1080 & 5:4 1280x1024 where height > width*9/16!),
    // falling back to `roi.height / 496.0` for standalone cropped frames.
    let res_k = roi
        .viewport_size
        .map_or(roi.height as f32 / 496.0, |(vw, vh)| {
            crate::cv_util::ui_ref_scale(vw as f32, vh as f32)
        })
        .clamp(0.5, 2.5);
    let step_y = (2.0 * res_k).round().clamp(1.0, 4.0) as usize;
    let step_x = step_y;
    let edge_dy = step_y.min((roi.height as usize / 4).max(1));
    let eff_k = res_k / (step_y as f32 / 2.0);
    let area_k = eff_k * eff_k;

    let sampled_cols = (roi.width as usize).div_ceil(step_x).max(1);
    let right_half_x = (roi.width as usize) / 2;
    let right_half_cols = (roi.width as usize)
        .saturating_sub(right_half_x)
        .div_ceil(step_x)
        .max(1);
    let right_icon_x = (roi.width as usize) * 74 / 100;
    let right_sampled_cols = (roi.width as usize)
        .saturating_sub(right_icon_x)
        .div_ceil(step_x)
        .max(1);
    let row_min_edges = (4.0 * eff_k).round().clamp(3.0, 6.0) as u16;
    let row_min_trans = (6.0 * eff_k).round().clamp(4.0, 8.0) as u16;
    let row_min_red_px = (8.0 * eff_k).round().clamp(5.0, 12.0) as usize;
    let row_min_red_trans = (8.0 * eff_k).round().clamp(6.0, 12.0) as u16;

    let min_white_rows = (4.0 * eff_k).round().clamp(3.0, 6.0) as u32;
    let min_white_edges = (26.0 * area_k).round().clamp(16.0, 48.0) as u32;
    let min_white_trans = (34.0 * area_k).round().clamp(22.0, 64.0) as u32;
    let min_soft_rows = (2.0 * eff_k).round().clamp(2.0, 4.0) as u32;
    let min_soft_edges = (14.0 * area_k).round().clamp(10.0, 28.0) as u32;
    let min_soft_trans = (18.0 * area_k).round().clamp(14.0, 36.0) as u32;
    let min_red_rows = (3.0 * eff_k).round().clamp(2.0, 5.0) as u32;
    let min_red_trans = (24.0 * area_k).round().clamp(16.0, 44.0) as u32;
    let min_right_red = (14.0 * area_k).round().max(10.0) as u32;
    let max_right_red = (520.0 * area_k).round().max(320.0) as u32;

    // Sliding vertical window (~44px@1080p = 22 sampled rows) to require text strokes to concentrate
    // in a real horizontal toast band rather than scattered snow/lamp pixels across 500px of screen!
    const WIN_ROWS: usize = 22;
    let mut ring_edges = [0u16; WIN_ROWS];
    let mut ring_trans = [0u16; WIN_ROWS];
    let mut ring_active = [0u8; WIN_ROWS];
    let mut ring_red_trans = [0u16; WIN_ROWS];
    let mut ring_red_active = [0u8; WIN_ROWS];
    let mut ring_right_red = [0u16; WIN_ROWS];
    let mut ring_bright_flood = [0u8; WIN_ROWS];
    let mut win_edges = 0u32;
    let mut win_trans = 0u32;
    let mut win_active_rows = 0u32;
    let mut win_red_trans = 0u32;
    let mut win_red_rows = 0u32;
    let mut win_right_red = 0u32;
    let mut win_bright_flood_rows = 0u32;
    let mut ring_i = 0usize;
    let mut has_white_text = false;
    let mut has_crimson_accent = false;

    let y_end = (roi.height as usize).saturating_sub(edge_dy);
    for y in (edge_dy..y_end).step_by(step_y) {
        let row = roi.row_bytes(y as u32);
        let row_up = roi.row_bytes((y - edge_dy) as u32);
        let row_dn = roi.row_bytes((y + edge_dy) as u32);
        let mut row_edges = 0u16;
        let mut row_bright_px = 0usize;
        let mut row_right_bright_px = 0usize;
        let mut row_ink_trans = 0u16;
        let mut prev_bright_ink = false;
        let mut row_red_px = 0usize;
        let mut row_red_trans = 0u16;
        let mut prev_red_ink = false;
        let mut row_right_icon = 0u16;
        for x in (0..roi.width as usize).step_by(step_x) {
            let off = x * 4;
            let (b, g, r) = (row[off], row[off + 1], row[off + 2]);
            let min_c = b.min(g).min(r);
            let max_c = b.max(g).max(r);
            let gb = g.max(b);
            let diff = r.saturating_sub(gb);
            let rg = r.saturating_sub(g);
            let g_over_b = g.saturating_sub(b);
            // Match both rich crimson text/badges AND semi-transparent red headers over bright snow/sky.
            let is_red = (r >= 135 && diff >= 50 && g <= 115 && b <= 115)
                || (r >= 165 && diff >= 42 && g <= 145 && b <= 145)
                || (r >= 165
                    && diff >= 36
                    && g <= 165
                    && b <= 165
                    && u32::from(g_over_b) * 3 <= u32::from(rg));
            // Match DBD's dark-maroon untimed status rings AND translucent Patch 10.3+ crimson rings
            // over bright snow/sky strictly inside the right-hand notification icon column (`x >= 74%`).
            let is_right_maroon = x >= right_icon_x
                && !is_red
                && r >= 40
                && diff >= 18
                && ((g <= 65 && b <= 65)
                    || (g <= 98 && b <= 98 && u32::from(diff) * 100 >= u32::from(r) * 28)
                    || (r >= 130
                        && diff >= 22
                        && u32::from(diff) * 100 >= u32::from(r) * 18
                        && u32::from(g_over_b) * 3 <= u32::from(rg)));
            if is_red {
                row_red_px += 1;
                if x >= right_icon_x {
                    row_right_icon = row_right_icon.saturating_add(1);
                }
            } else if is_right_maroon {
                row_right_icon = row_right_icon.saturating_add(1);
            }
            if is_red != prev_red_ink {
                row_red_trans = row_red_trans.saturating_add(1);
                prev_red_ink = is_red;
            }
            let is_bright = min_c >= 162 && max_c - min_c <= 60;
            if is_bright {
                row_bright_px += 1;
                if x >= right_half_x {
                    row_right_bright_px += 1;
                }
                let luma = ((u16::from(b) * 29 + u16::from(g) * 150 + u16::from(r) * 77) >> 8) as u8;
                let up = ((u16::from(row_up[off]) * 29 + u16::from(row_up[off + 1]) * 150 + u16::from(row_up[off + 2]) * 77) >> 8) as u8;
                let dn = ((u16::from(row_dn[off]) * 29 + u16::from(row_dn[off + 1]) * 150 + u16::from(row_dn[off + 2]) * 77) >> 8) as u8;
                if luma >= up.saturating_add(44) || luma >= dn.saturating_add(44) {
                    row_edges = row_edges.saturating_add(1);
                }
            }
            if is_bright != prev_bright_ink {
                row_ink_trans = row_ink_trans.saturating_add(1);
                prev_bright_ink = is_bright;
            }
        }
        let not_bright_flood = row_bright_px * 100 <= sampled_cols * 55;
        let is_bright_flood_row =
            u8::from(!not_bright_flood || row_right_bright_px * 100 > right_half_cols * 60);
        let is_text_row = u8::from(not_bright_flood && row_edges >= row_min_edges && row_ink_trans >= row_min_trans);
        let eff_edges = if is_text_row != 0 { row_edges } else { 0 };
        let eff_trans = if is_text_row != 0 { row_ink_trans } else { 0 };

        let not_red_blob = row_red_px * 100 <= sampled_cols * 42;
        let not_right_flood = usize::from(row_right_icon) * 100 <= right_sampled_cols * 75;
        let is_red_text_row = u8::from(not_red_blob && row_red_px >= row_min_red_px && row_red_trans >= row_min_red_trans);
        let eff_red_trans = if is_red_text_row != 0 { row_red_trans } else { 0 };
        let eff_right_red = if not_red_blob && not_right_flood { row_right_icon } else { 0 };

        win_edges = win_edges.saturating_sub(u32::from(ring_edges[ring_i])) + u32::from(eff_edges);
        win_trans = win_trans.saturating_sub(u32::from(ring_trans[ring_i])) + u32::from(eff_trans);
        win_active_rows = win_active_rows.saturating_sub(u32::from(ring_active[ring_i])) + u32::from(is_text_row);
        win_red_trans = win_red_trans.saturating_sub(u32::from(ring_red_trans[ring_i])) + u32::from(eff_red_trans);
        win_red_rows = win_red_rows.saturating_sub(u32::from(ring_red_active[ring_i])) + u32::from(is_red_text_row);
        win_right_red = win_right_red.saturating_sub(u32::from(ring_right_red[ring_i])) + u32::from(eff_right_red);
        win_bright_flood_rows = win_bright_flood_rows
            .saturating_sub(u32::from(ring_bright_flood[ring_i]))
            + u32::from(is_bright_flood_row);

        ring_edges[ring_i] = eff_edges;
        ring_trans[ring_i] = eff_trans;
        ring_active[ring_i] = is_text_row;
        ring_red_trans[ring_i] = eff_red_trans;
        ring_red_active[ring_i] = is_red_text_row;
        ring_right_red[ring_i] = eff_right_red;
        ring_bright_flood[ring_i] = is_bright_flood_row;
        ring_i = (ring_i + 1) % WIN_ROWS;

        let white_band = win_active_rows >= min_white_rows
            && win_edges >= min_white_edges
            && win_trans >= min_white_trans;
        let soft_white_band = win_active_rows >= min_soft_rows
            && win_edges >= min_soft_edges
            && win_trans >= min_soft_trans;
        let red_header = win_red_rows >= min_red_rows && win_red_trans >= min_red_trans;
        // Restrict the bright-snow/sky textless right-icon fallback strictly to the upper toast
        // notification zone (`y < 76%` of `notice_roi`, i.e. screen `3%..38%`) so persistent
        // status icons at `y = 44%..49%` (Cursed / Broken / Mangled) over Ormond snow never
        // trigger continuous OCR storms when no toast is on screen!
        let in_toast_zone = y < (roi.height as usize) * 76 / 100;
        let bright_bg_hiding_white = in_toast_zone && win_bright_flood_rows >= min_white_rows;
        if white_band {
            has_white_text = true;
        }
        // Right-side DBD status toast icons sit alongside white toast text; when bright snow/sky
        // floods the right half and washes out white-on-white contrast, still trigger Stage 1/2 OCR
        // on a compact right-column crimson/maroon status icon!
        if (white_band || soft_white_band || bright_bg_hiding_white)
            && win_right_red >= min_right_red
            && win_right_red <= max_right_red
        {
            has_white_text = true;
            has_crimson_accent = true;
        }
        if red_header {
            return (true, true);
        }
        if has_white_text && has_crimson_accent {
            return (true, true);
        }
    }
    (has_white_text || has_crimson_accent, has_crimson_accent)
}

/// Fast (<0.05ms) dense band-quantized visual fingerprint of the Hex notice ROI to skip redundant
/// steady-state multi-language WinRT OCR when no new white-text or crimson Hex toast has appeared.
/// Uses fine strided sampling (`step <= h/96`) aggregated into 32 vertical × 4 horizontal bands so
/// compact secondary Hex toasts (18–26px tall) are never skipped between sparse grid lines.
pub fn hex_notice_signature(roi: &Frame) -> u64 {
    if !roi.is_valid() || roi.width < 16 || roi.height < 16 {
        return 0;
    }
    const Y_BANDS: usize = 32;
    const X_BANDS: usize = 4;
    let mut white_cnt = [0u16; Y_BANDS * X_BANDS];
    let mut red_cnt = [0u16; Y_BANDS * X_BANDS];
    let step_y = (roi.height / 96).max(2);
    let step_x = (roi.width / 96).max(2);
    let h = roi.height as usize;
    let w = roi.width as usize;
    let mut y = 0u32;
    while y < roi.height {
        let row = roi.row_bytes(y);
        let yb = ((y as usize) * Y_BANDS / h).min(Y_BANDS - 1);
        let row_base = yb * X_BANDS;
        let mut x = 0u32;
        while x < roi.width {
            let off = (x as usize) * 4;
            let b = row[off];
            let g = row[off + 1];
            let r = row[off + 2];
            let max_c = r.max(g).max(b);
            let min_c = r.min(g).min(b);
            let gb = g.max(b);
            let diff = r.saturating_sub(gb);
            let xb = ((x as usize) * X_BANDS / w).min(X_BANDS - 1);
            let cell = row_base + xb;
            let is_crimson_sig = (r >= 135 && diff >= 45 && g <= 130 && b <= 130)
                || (r >= 40
                    && diff >= 18
                    && ((g <= 65 && b <= 65)
                        || (r >= 130
                            && diff >= 22
                            && u32::from(diff) * 100 >= u32::from(r) * 18
                            && u32::from(g.saturating_sub(b)) * 3 <= u32::from(r.saturating_sub(g)))));
            if is_crimson_sig {
                red_cnt[cell] = red_cnt[cell].saturating_add(1);
            } else if min_c >= 150 && (max_c - min_c) <= 75 {
                white_cnt[cell] = white_cnt[cell].saturating_add(1);
            }
            x += step_x;
        }
        y += step_y;
    }
    let quant = |c: u16| -> u64 {
        match c {
            0 => 0,
            1..=3 => 1,
            4..=11 => 2,
            12..=27 => 3,
            28..=63 => 4,
            _ => 5,
        }
    };
    let mut hash = 0xcbf29ce484222325u64;
    for i in 0..(Y_BANDS * X_BANDS) {
        let code = (quant(white_cnt[i]) << 3) | quant(red_cnt[i]);
        hash ^= code;
        hash = hash.wrapping_mul(0x100000001b3);
    }
    hash
}

