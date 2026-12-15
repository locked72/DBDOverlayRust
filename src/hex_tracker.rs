use std::time::{Duration, Instant};

use tiny_skia::{Color, FillRule, Paint, PathBuilder, Pixmap, Transform};

use crate::capture::Frame;
use crate::config::{HexFontStyle, UiLang, UiTheme};
use crate::map_overlay::fold;
use crate::overlay::{draw_text, fill_round_rect, fonts, glass_plate, stroke_round_rect, TextAlign};
use crate::vision::{connected_components, match_template_ncc, resize_bgra, GrayImage, NccTemplate};

pub fn hex_strip_width(client_width: i32, client_height: i32) -> i32 {
    // Wide enough for long localized Hex names (e.g. "ПОРЧА: НИКОМУ НЕ СКРЫТЬСЯ ОТ СМЕРТИ",
    // German/French/Spanish titles) across 70%..105% HUD scales.
    (client_height * 54 / 100).clamp(1, client_width.max(1))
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

/// Produces targeted high-contrast upscaled fallback crops ONLY when raw WinRT OCR saw a Hex status
/// header without resolving its perk subtitle (or when the Cursed icon is active and still unnamed).
pub fn hex_toast_fallback_crops(
    roi: &Frame,
    pages: &[Vec<crate::vision::OcrLine>],
    needs_name: bool,
) -> Vec<Frame> {
    if !roi.is_valid() || roi.width < 32 || roi.height < 32 {
        return Vec::new();
    }
    let mut header_bands: Vec<(f32, f32, f32)> = Vec::new();
    for page in pages {
        for line in page {
            if is_hex_status_header(&line.text) {
                let (x1, y1, x2, y2) = line.bounds;
                let h = (y2 - y1).max(14.0);
                // Deduplicate the same header across multi-language OCR pages.
                if !header_bands.iter().any(|&(_, py, _)| (py - y1).abs() <= h * 0.8) {
                    header_bands.push((x2.max(x1 + 60.0), y1, h));
                }
            }
        }
    }
    let mut crops = Vec::new();
    for &(x2, y1, h) in header_bands.iter().take(2) {
        let cy0 = (y1 - h * 0.4).floor().max(0.0) as i32;
        let cy1 = (y1 + h * 3.4).ceil().min(roi.height as f32) as i32;
        let cw = (x2 + 28.0).ceil().min(roi.width as f32).max(64.0) as i32;
        let sub = roi.crop(0, cy0, cw, (cy1 - cy0).max(16));
        let enh = enhance_hex_toast_for_ocr(&sub, 3);
        if enh.is_valid() {
            crops.push(enh);
        }
    }
    if crops.is_empty() && needs_name {
        let sub = roi.crop(0, 0, roi.width as i32, ((roi.height as i32) * 65 / 100).max(32));
        let enh = enhance_hex_toast_for_ocr(&sub, 2);
        if enh.is_valid() {
            crops.push(enh);
        }
    }
    crops
}

pub fn hex_overlay_position(
    (x, y, width, height): (i32, i32, i32, i32),
    (panel_width, panel_height): (u32, u32),
    hud_scale: i32,
) -> (i32, i32) {
    // Leave room for the two in-game status columns. The wider OCR region
    // extends further left to read text and does not need a visual gutter.
    let status_gutter = (height * hud_scale.clamp(65, 115) / 1000 + 8).min(width / 6);
    (
        x + (width - status_gutter - panel_width as i32).max(0),
        y + (height * 56 / 100).min((height - panel_height as i32).max(0)),
    )
}

#[derive(Default)]
struct HexScratch {
    gray_min: GrayImage,
    gray_luma: GrayImage,
    mask: Vec<u8>,
}

pub struct HexDetector {
    templates: Vec<NccTemplate>,
    scratch: std::cell::RefCell<HexScratch>,
}

impl HexDetector {
    pub fn new() -> Self {
        // Recognition reference: Dead by Daylight Wiki, File:IconStatusEffects cursed.png.
        let png = include_bytes!("../assets/ui/hud/cursed_status_reference.png");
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

    fn visible_at_scale(&self, strip: &Frame, hud_scale: i32) -> bool {
        let hud_height = strip.height as f32 * (hud_scale as f32 / 100.0).clamp(0.65, 1.15);
        let factor = 720.0 / hud_height;
        let small_hud = hud_height < 820.0;
        let glyph_white = if small_hud { 112 } else { 140 };
        let (w, h) = (strip.width as i32, strip.height as i32);
        // Rightmost 17% of height covers both DBD status columns up to 115% HUD scale while
        // excluding 3D world geometry (red generators) and Bloodpoint text labels!
        let icon_w = (h * 17 / 100).clamp(1, w);
        let area = strip.crop(w - icon_w, h * 5 / 100, icon_w, h * 72 / 100);
        if !area.is_valid() {
            return false;
        }
        // Fast crimson prescan before `resize_bgra` + connected_components:
        // skips ~90%+ of match frames where no red Hex/status diamond exists on the right edge!
        let mut quick_crimson = 0u32;
        for y in (0..area.height).step_by(2) {
            let row = area.row_bytes(y);
            for px in row.chunks_exact(4).step_by(2) {
                let r = px[2];
                let gb = px[1].max(px[0]);
                let diff = r.saturating_sub(gb);
                if r >= 30 && diff >= 13 && u32::from(diff) * 100 >= u32::from(r) * 28 {
                    quick_crimson += 1;
                    if quick_crimson >= 8 {
                        break;
                    }
                }
            }
            if quick_crimson >= 8 {
                break;
            }
        }
        if quick_crimson < 8 {
            return false;
        }
        let scaled_owned;
        let scaled: &Frame = if (factor - 1.0).abs() <= 0.015 {
            &area
        } else {
            scaled_owned = resize_bgra(
                &area,
                ((icon_w as f32 * factor).round() as u32).max(1),
                ((area.height as f32 * factor).round() as u32).max(1),
            );
            &scaled_owned
        };
        let sw = scaled.width;
        let sh = scaled.height;
        let n_px = (sw * sh) as usize;
        let mut scratch = self.scratch.borrow_mut();
        scratch.gray_min.width = sw;
        scratch.gray_min.height = sh;
        scratch.gray_min.data.resize(n_px, 0);
        scratch.gray_luma.width = sw;
        scratch.gray_luma.height = sh;
        scratch.gray_luma.data.resize(n_px, 0);
        scratch.mask.resize(n_px, 0);
        let HexScratch { gray_min, gray_luma, mask } = &mut *scratch;

        // Pass 1 prep: fill reusable gray_min + gray_luma + standard red mask in one pass (0 heap allocs!).
        let mut std_hits = 0u32;
        for (i, pixel) in scaled
            .rows()
            .flat_map(|row| row.chunks_exact(4))
            .enumerate()
        {
            let (b, g, r) = (pixel[0], pixel[1], pixel[2]);
            gray_min.data[i] = r.min(g).min(b);
            gray_luma.data[i] =
                ((u16::from(b) * 29 + u16::from(g) * 150 + u16::from(r) * 77) >> 8) as u8;
            let gb = g.max(b);
            let diff = r.saturating_sub(gb);
            // Require genuine crimson red saturation (>=28%) so pinkish Ormond snow (`5% sat`) never matches!
            let hit = r >= 30 && diff >= 13 && u32::from(diff) * 100 >= u32::from(r) * 28;
            mask[i] = u8::from(hit);
            std_hits += u32::from(hit);
        }

        let templates = &self.templates;
        let check_mask = |mask: &[u8], gray: &GrayImage, luma: &GrayImage, white_cut: u8, ncc_cut: f32| -> bool {
            let sw = gray.width as usize;
            connected_components(mask, gray.width, gray.height)
                .into_iter()
                .any(|c| {
                    let (cw, ch) = (c.width() as i32, c.height() as i32);
                    if !(16..=46).contains(&cw)
                        || !(16..=46).contains(&ch)
                        || cw * 3 < ch * 2
                        || ch * 3 < cw * 2
                    {
                        return false;
                    }
                    // Validate hollow 4-quadrant circular ring geometry (rejects solid red blobs,
                    // partial crescent fills on `REPAIRS +407` / `COOP ACTION +363`, digits, and world edges!).
                    let bbox_area = (cw * ch).max(1) as f32;
                    let fill = c.area as f32 / bbox_area;
                    if !(0.15..=0.62).contains(&fill) {
                        return false;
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
                        return false;
                    }
                    if quad.iter().any(|&q| q < 2) {
                        return false;
                    }

                    let size = (cw + ch) / 2;
                    let tolerance = (size / 8).clamp(2, 4);
                    templates.iter().any(|tpl| {
                        let glyph = tpl.width as i32;
                        if glyph * 20 < size * 9 || glyph * 4 > size * 3 {
                            return false;
                        }
                        let px0 = c.min_x as i32 + (cw - glyph) / 2 - tolerance;
                        let py0 = c.min_y as i32 + (ch - glyph) / 2 - tolerance;
                        let pw = glyph + 2 * tolerance;
                        let ph = glyph + 2 * tolerance;
                        let patch = gray.crop(px0, py0, pw, ph);
                        let luma_patch = luma.crop(px0, py0, pw, ph);
                        if patch.data.is_empty() || luma_patch.data.is_empty() {
                            return false;
                        }
                        // Require BOTH bright glyph strokes AND a dark status-disc interior
                        // (real Cursed interior is ~80% dark < 55; bright Ormond snow 170..235 has 0% dark!).
                        let dark_cnt = luma_patch.data.iter().filter(|&&v| v < 95).count();
                        let min_l = *luma_patch.data.iter().min().unwrap_or(&255);
                        let max_l = *luma_patch.data.iter().max().unwrap_or(&0);
                        dark_cnt * 100 >= luma_patch.data.len() * 30
                            && max_l.saturating_sub(min_l) >= 85
                            && patch.data.iter().filter(|&&v| v >= white_cut).take(6).count() == 6
                            && match_template_ncc(&patch, tpl, 1).0 >= ncc_cut
                    })
                })
        };

        // Pass 1: exact standard red-ring + min-channel skull match (fastest & cleanest — skips all fallback masks!)
        if std_hits >= 20 && check_mask(mask, gray_min, gray_luma, glyph_white, 0.76) {
            return true;
        }

        // Pass 2 (lazy): orange-free crimson mask — isolates the Cursed ring cleanly over sunlit
        // golden hay bales, wooden walls, and Coldwind/Borgo; checked on BOTH min-channel & luma (ReShade)!
        let mut crimson_hits = 0u32;
        for (i, pixel) in scaled
            .rows()
            .flat_map(|row| row.chunks_exact(4))
            .enumerate()
        {
            let (b, g, r) = (pixel[0], pixel[1], pixel[2]);
            let gb = g.max(b);
            let diff = r.saturating_sub(gb);
            let rg = r.saturating_sub(g);
            let g_over_b = g.saturating_sub(b);
            let hit = r >= 42
                && diff >= 18
                && u32::from(diff) * 100 >= u32::from(r) * 28
                && u32::from(g_over_b) * 3 <= u32::from(rg);
            mask[i] = u8::from(hit);
            crimson_hits += u32::from(hit);
        }
        if crimson_hits >= 20
            && (check_mask(mask, gray_min, gray_luma, glyph_white, 0.76)
                || check_mask(mask, gray_luma, gray_luma, glyph_white.saturating_sub(6), 0.78))
        {
            return true;
        }

        // Pass 3 (lazy): pure burgundy-magenta mask (`G <= B + 10`) — isolates the Cursed ring
        // even directly on top of bright red barrels, pallets, or Borgo walls!
        let mut burgundy_hits = 0u32;
        for (i, pixel) in scaled
            .rows()
            .flat_map(|row| row.chunks_exact(4))
            .enumerate()
        {
            let (b, g, r) = (pixel[0], pixel[1], pixel[2]);
            let gb = g.max(b);
            let diff = r.saturating_sub(gb);
            let hit = r >= 42
                && diff >= 22
                && u32::from(diff) * 100 >= u32::from(r) * 32
                && g <= b.saturating_add(10);
            mask[i] = u8::from(hit);
            burgundy_hits += u32::from(hit);
        }
        if burgundy_hits >= 20 && check_mask(mask, gray_min, gray_luma, glyph_white, 0.76) {
            return true;
        }

        // Pass 4 (lazy): ReShade warm-LUT / tinted-white fallback with strict crimson ring (>=35% sat).
        let mut strict_hits = 0u32;
        for (i, pixel) in scaled
            .rows()
            .flat_map(|row| row.chunks_exact(4))
            .enumerate()
        {
            let (b, g, r) = (pixel[0], pixel[1], pixel[2]);
            let gb = g.max(b);
            let diff = r.saturating_sub(gb);
            let hit = r >= 38 && diff >= 24 && u32::from(diff) * 100 >= u32::from(r) * 35;
            mask[i] = u8::from(hit);
            strict_hits += u32::from(hit);
        }
        strict_hits >= 20 && check_mask(mask, gray_luma, gray_luma, glyph_white.saturating_sub(6), 0.78)
    }

    /// Scan the right HUD strip. Red rings delimit the status slots to search.
    pub fn visible(&self, strip: &Frame, hud_scale: i32) -> bool {
        if !strip.is_valid() {
            return false;
        }
        self.visible_at_scale(strip, hud_scale)
    }
}

/// Complete Hex perk catalog with official names/aliases across ALL Dead by Daylight languages:
/// EN (UK/US), RU, DE, FR, ES/ES-MX, IT, PT-BR, PL, TR, UK, JA, KO, ZH-Hans, ZH-Hant, TH.
/// Tuple: `(canonical_en, ru_display, localized_aliases)`.
const HEX_PERKS_MULTI: &[(&str, &str, &[&str])] = &[
    (
        "Blood Favour",
        "Благоволение крови",
        &[
            "blood favor",
            // RU (official + community)
            "благоволение крови", "кровавая благосклонность", "милость крови",
            // DE, FR, ES, IT, PT, PL, TR, UK
            "blutgunst", "faveur de sang", "favor de sangre", "favore di sangue",
            "favor de sangue", "przychylnosc krwi", "kan lutfu", "прихильність крові",
            // JA, KO, ZH-Hans, ZH-Hant, TH
            "血の恩恵", "피의 은총", "鲜血恩惠", "鮮血恩惠", "ความโปรดปรานแห่งโลหิต",
        ],
    ),
    (
        "Crowd Control",
        "Контроль толпы",
        &[
            // RU
            "контроль толпы",
            // DE, FR, ES, IT, PT, PL, TR, UK
            "massenkontrolle", "controle des foules", "control de masas", "controllo della folla",
            "controle de multidao", "kontrola tlumu", "kalabalik kontrolu", "контроль натовпу",
            // JA, KO, ZH, TH
            "クラウドコントロール", "군중 통제", "群体控制", "群體控制", "ควบคุมฝูงชน",
        ],
    ),
    (
        "Devour Hope",
        "Пожирание надежды",
        &[
            // RU
            "пожирание надежды",
            // DE, FR, ES, IT, PT, PL, TR, UK
            "hoffnung verschlingen", "mangeur d espoir", "mangeur despoir", "devorador de esperanza",
            "divora speranza", "devorar esperanca", "pozeracz nadziei", "umut yutan", "пожирання надії",
            // JA, KO, ZH, TH
            "貪られる希望", "희망을 삼키는 자", "吞噬希望", "กลืนกินความหวัง",
        ],
    ),
    (
        "Face the Darkness",
        "Лик мрака",
        &[
            // RU (official + community)
            "лик мрака", "лицом к лицу с тьмой",
            // DE, FR, ES, IT, PT, PL, TR, UK
            "blick in die dunkelheit", "affronter les tenebres", "enfrentar la oscuridad",
            "affronta l oscurita", "affronta loscurita", "encarar a escuridao",
            "stawic czola ciemnosci", "karanlikla yuzles", "обличчям до темряви",
            // JA, KO, ZH, TH
            "闇との対面", "어둠과 마주하라", "直面黑暗", "เผชิญความมืด",
        ],
    ),
    (
        "Fortune's Fool",
        "Шут судьбы",
        &[
            "fortunes fool",
            // RU
            "шут судьбы", "баловень судьбы",
            // DE, FR, ES, IT, PT, PL, TR, UK
            "spielball des schicksals", "jouet du destin", "juguete del destino",
            "zimbello del destino", "tolo da fortuna", "igraszka losu", "kaderin oyuncagi",
            "блазень долі",
            // JA, KO, ZH
            "運命の愚者", "운명의 광대", "命运愚者", "命運愚者",
        ],
    ),
    (
        "Haunted Ground",
        "Проклятая земля",
        &[
            // RU
            "проклятая земля",
            // DE, FR, ES, IT, PT, PL, TR, UK
            "verwunschener boden", "terrain hante", "tierra embrujada", "terra stregata",
            "solo assombrado", "nawiedzona ziemia", "lanetli toprak", "проклята земля",
            // JA, KO, ZH, TH
            "霊障の地", "저주받은 땅", "闹鬼之地", "鬧鬼之地", "พื้นดินต้องสาป",
        ],
    ),
    (
        "Hive Mind",
        "Разум улья",
        &[
            // RU
            "разум улья", "коллективный разум",
            // DE, FR, ES, IT, PT, PL, TR, UK
            "schwarmbewusstsein", "esprit de la ruche", "mente colmena", "mente alveare",
            "mente coletiva", "umysl roju", "kovan zihni", "розум вулика",
            // JA, KO, ZH
            "ハイヴマインド", "군체 의식", "蜂巢思维", "蜂巢思維",
        ],
    ),
    (
        "Huntress Lullaby",
        "Колыбельная Охотницы",
        &[
            "huntress s lullaby", "huntresss lullaby",
            // RU
            "колыбельная охотницы",
            // DE, FR, ES, IT, PT, PL, TR, UK
            "wiegenlied der jagerin", "berceuse de la chasseuse", "cancion de cuna de la cazadora",
            "ninna nanna della cacciatrice", "cancao de ninar da cacadora", "kolysanka lowczyni",
            "avcinin ninnisi", "avci nin ninnisi", "колискова мисливиці",
            // JA, KO, ZH, TH
            "女狩人の子守唄", "사냥꾼의 자장가", "女猎手的摇篮曲", "女獵手的搖籃曲",
            "เพลงกล่อมเด็กของพรานหญิง",
        ],
    ),
    (
        "No One Escapes Death",
        "Никому не скрыться от смерти",
        &[
            "noed",
            // RU
            "никому не скрыться от смерти", "никто не избежит смерти",
            // DE, FR, ES, IT, PT, PL, TR, UK
            "niemand entrinnt dem tod", "personne n echappe a la mort", "personne nechappe a la mort",
            "nadie escapa de la muerte", "nessuno sfugge alla morte", "ninguem escapa da morte",
            "nikt nie ucieknie smierci", "kimse olumden kacamaz", "ніхто не втече від смерті",
            // JA, KO, ZH, TH
            "誰も死から逃れられない", "한 치 앞도 보이지 않는 죽음", "无人逃脱死亡", "無人逃脫死亡",
            "ไม่มีใครหนีความตายพ้น",
        ],
    ),
    (
        "Nothing but Misery",
        "Только отчаяние",
        &[
            // RU
            "только отчаяние", "одни страдания", "сплошные страдания",
            // DE, FR, ES, IT, PT, PL, TR
            "nichts als elend", "rien que la misere", "solo miseria", "nient altro che miseria",
            "nientaltro che miseria", "nada alem de miseria", "tylko nedza",
            "sefaletten baska bir sey yok",
            // JA, KO, ZH
            "苦悩のみ", "고통뿐", "唯有痛苦",
        ],
    ),
    (
        "Overture of Doom",
        "Увертюра рока",
        &[
            // RU
            "предвестие рока", "увертюра рока", "увертюра гибели",
            // DE, FR, ES, IT, PT, PL, TR
            "ouventure des untergangs", "ouvertuere des untergangs", "ouverture des untergangs",
            "ouverture du destin", "obertura de la perdicion", "ouverture del destino",
            "abertura da perdicao", "uwertura zaglady", "kiyamet uverturu",
            // JA, KO, ZH
            "破滅の序曲", "파멸의 서곡", "毁灭序曲", "毀滅序曲",
        ],
    ),
    (
        "Pentimento",
        "Пентименто",
        &[
            // RU / UK
            "пентименто", "пентіменто",
            // JA, KO, ZH, TH
            "ペンティメント", "펜티멘토", "余痕", "餘痕", "เพนติเมนโต",
        ],
    ),
    (
        "Plaything",
        "Игрушка",
        &[
            // RU / UK
            "игрушка", "іграшка",
            // DE, FR, ES, IT, PT, PL, TR
            "spielzeug", "jouet", "juguete", "giocattolo", "brinquedo", "zabawka", "oyuncak",
            // JA, KO, ZH, TH
            "玩具", "장난감", "玩物", "ของเล่น",
        ],
    ),
    (
        "Retribution",
        "Кара",
        &[
            // RU (official + community)
            "кара", "возмездие",
            // DE, FR, ES, IT, PT, PL, TR, UK
            "vergeltung", "chatiment", "retribucion", "castigo", "retribuicao", "odwet",
            "intikam", "відплата",
            // JA, KO, ZH, TH
            "報復", "응보", "惩戒", "懲戒", "การแก้แค้น",
        ],
    ),
    (
        "Ruin",
        "Погибель",
        &[
            // RU / UK
            "погибель", "руин", "руїна",
            // DE, FR, ES, IT, PT, PL, TR
            "ruine", "ruina", "rovina", "harabe",
            // JA, KO, ZH, TH
            "破滅", "파멸", "毁灭", "毀滅", "ความพินาศ",
        ],
    ),
    (
        "The Third Seal",
        "Третья печать",
        &[
            "third seal",
            // RU / UK
            "третья печать", "третя печатка",
            // DE, FR, ES, IT, PT, PL, TR
            "das dritte siegel", "dritte siegel", "le troisieme sceau", "troisieme sceau",
            "el tercer sello", "tercer sello", "il terzo sigillo", "terzo sigillo",
            "o terceiro selo", "terceiro selo", "trzecia pieczec", "ucuncu muhur",
            // JA, KO, ZH, TH
            "第三の封印", "제3의 봉인", "第三封印", "ตราประทับที่สาม",
        ],
    ),
    (
        "Thrill of the Hunt",
        "Охотничий азарт",
        &[
            // RU / UK
            "охотничий азарт", "азарт охоты", "азарт полювання",
            // DE, FR, ES, IT, PT, PL, TR
            "nervenkitzel der jagd", "frisson de la chasse", "emocion de la caza",
            "brivido della caccia", "emocao da cacada", "dreszcz polowania", "av heyecani",
            // JA, KO, ZH, TH
            "狩りの興奮", "사냥의 전율", "猎杀快感", "獵殺快感", "ความตื่นเต้นแห่งการล่า",
        ],
    ),
    (
        "Two Can Play",
        "Игра для двоих",
        &[
            // RU / UK
            "игра для двоих", "гра для двох",
            // DE, FR, ES, IT, PT, PL, TR
            "zwei konnen spielen", "on peut jouer a deux", "dos pueden jugar", "gioco in due",
            "dois podem jogar", "w te gre moze grac dwoje", "iki kisi de oynayabilir",
            // JA, KO, ZH
            "二人で遊べる", "둘이서 하는 놀이", "以牙还牙", "以牙還牙",
        ],
    ),
    (
        "Under Your Thumb",
        "В твоей власти",
        &[
            // RU
            "в твоей власти", "под каблуком", "под твоей властью",
            // DE, FR, ES, IT, PT, PL, TR
            "unter deiner fuchtel", "sous ta coupe", "bajo tu control", "sotto il tuo controllo",
            "sob seu dominio", "pod twoim kciukiem", "emrin altinda",
            // JA, KO, ZH
            "意のままに", "손아귀 아래", "尽在掌握", "盡在掌握",
        ],
    ),
    (
        "Undying",
        "Не-смерть",
        &[
            // RU (official DBD RU is "Не-смерть" + common aliases)
            "не смерть", "несмерть", "неумирающий", "бессмертие",
            // DE, FR, ES, IT, PT, PL, TR, UK
            "unsterblich", "immortel", "inmortal", "immortale", "imortal", "niesmiertelny",
            "olumsuz", "безсмертний",
            // JA, KO, ZH, TH
            "不死", "불멸", "อมตะ",
        ],
    ),
    (
        "Wretched Fate",
        "Горькая участь",
        &[
            // RU (official DBD RU is "Горькая участь" + community alias)
            "горькая участь", "жалкая участь",
            // DE, FR, ES, IT, PT, PL, TR, UK
            "elendes schicksal", "sort miserable", "destino miserable", "destino infausto",
            "destino miseravel", "nedzny los", "sefil kader", "гірка доля",
            // JA, KO, ZH, TH
            "惨めな運命", "비참한 운명", "悲惨命运", "悲慘命運", "ชะตาอันน่าสังเวช",
        ],
    ),
];

/// Normalizes common OCR confusions (Cyrillic↔Latin homoglyphs, digits for letters, apostrophes).
fn hex_fold(text: &str) -> String {
    // Strip apostrophes BEFORE folding so "Fortune's" == "Fortunes" and "n'échappe" == "nechappe".
    let stripped: String = text
        .chars()
        .filter(|&c| !matches!(c, '\'' | '’' | '‘' | '`'))
        .collect();
    fold(&stripped)
}

/// Maps Cyrillic lookalikes onto Latin (for when RU WinRT OCR reads an English toast, e.g. `НЕХ: RUIN`).
fn cyrillic_to_latin_homoglyphs(s: &str) -> String {
    s.chars()
        .map(|c| match c {
            'а' => 'a',
            'в' => 'b',
            'с' => 'c',
            'е' => 'e',
            'н' => 'h',
            'к' => 'k',
            'м' => 'm',
            'о' | '0' => 'o',
            'р' => 'p',
            'т' => 't',
            'х' => 'x',
            'у' => 'y',
            '1' => 'i',
            _ => c,
        })
        .collect()
}

/// Maps Latin lookalikes onto Cyrillic (for when EN WinRT OCR reads a Russian toast, e.g. `ПOРЧА`).
fn latin_to_cyrillic_homoglyphs(s: &str) -> String {
    s.chars()
        .map(|c| match c {
            'a' => 'а',
            'b' => 'в',
            'c' => 'с',
            'e' => 'е',
            'h' => 'н',
            'k' => 'к',
            'm' => 'м',
            'o' | '0' => 'о',
            'p' => 'р',
            't' => 'т',
            'x' => 'х',
            'y' => 'у',
            _ => c,
        })
        .collect()
}

fn canonical_stored(en: &'static str) -> &'static str {
    if en == "Ruin" {
        "Погибель (Ruin)"
    } else {
        en
    }
}

fn display_for_lang(stored: &str, lang: UiLang) -> String {
    let entry = HEX_PERKS_MULTI
        .iter()
        .find(|&&(en, _, _)| canonical_stored(en) == stored || en == stored);
    match (entry, lang) {
        (Some(&(en, ru, _)), UiLang::Ru) => format!("{ru} ({en})"),
        (Some(&(en, _, _)), UiLang::En) => format!("Hex: {en}"),
        (None, _) => stored.to_string(),
    }
}

fn levenshtein_small(a: &str, b: &str) -> usize {
    let av: Vec<char> = a.chars().collect();
    let bv: Vec<char> = b.chars().collect();
    if av.len().abs_diff(bv.len()) > 3 {
        return 99;
    }
    let mut prev: Vec<usize> = (0..=bv.len()).collect();
    let mut cur = vec![0usize; bv.len() + 1];
    for i in 1..=av.len() {
        cur[0] = i;
        for j in 1..=bv.len() {
            let cost = usize::from(av[i - 1] != bv[j - 1]);
            cur[j] = (cur[j - 1] + 1).min(prev[j] + 1).min(prev[j - 1] + cost);
        }
        std::mem::swap(&mut prev, &mut cur);
    }
    prev[bv.len()]
}

fn is_hex_prefix_token(token: &str) -> bool {
    let k = hex_fold(token);
    if matches!(
        k.as_str(),
        "hex"
            | "порча"
            | "прокляття"
            | "fluch"
            | "sort"
            | "maleficio"
            | "maledizione"
            | "feitico"
            | "klatwa"
            | "efsun"
            | "呪術"
            | "주술"
            | "厄咒"
            | "คำสาป"
    ) {
        return true;
    }
    let lat = cyrillic_to_latin_homoglyphs(&k);
    if lat == "hex" {
        return true;
    }
    let cyr = latin_to_cyrillic_homoglyphs(&k);
    cyr == "порча" || (cyr.chars().count() == 5 && levenshtein_small(&cyr, "порча") <= 1)
}

fn is_cursed(text: &str) -> bool {
    let k = hex_fold(text);
    if matches!(
        k.as_str(),
        "cursed"
            | "проклятие"
            | "проклят"
            | "проклята"
            | "прокляття"
            | "verflucht"
            | "maudit"
            | "maudite"
            | "maldito"
            | "maldita"
            | "maledetto"
            | "maledetta"
            | "amaldicoado"
            | "amaldicoada"
            | "przeklety"
            | "przekleta"
            | "lanetli"
            | "呪い"
            | "저주"
            | "诅咒"
            | "詛咒"
            | "ถูกสาป"
    ) {
        return true;
    }
    let lat = cyrillic_to_latin_homoglyphs(&k);
    // Exact "cursed" or leading-noise OCR like "iCURSED"/"SCURSED" (strictly rejects "CURED" from
    // Plague/Wesker/Nemesis HUD, "CURSE", "CAUSED", "CURVED"!).
    lat == "cursed"
        || (lat.chars().count() <= 8 && lat.contains("cursed"))
        || (lat.chars().count() == 6 && lat.starts_with("curs") && levenshtein_small(&lat, "cursed") <= 1)
}

/// Secondary DBD status headers that frequently accompany Hex perk activation toasts
/// (e.g. NOED/Devour -> Exposed, Plaything -> Oblivious, Third Seal -> Blindness).
fn is_hex_status_header(text: &str) -> bool {
    if is_cursed(text) {
        return true;
    }
    let k = hex_fold(text);
    matches!(
        k.as_str(),
        "exposed"
            | "уязвимость"
            | "oblivious"
            | "забывчивость"
            | "blindness"
            | "слепота"
            | "undetectable"
            | "незаметность"
            | "gefahrdung"
            | "verletzlich"
            | "ahnungslos"
            | "blindheit"
            | "expose"
            | "inconscient"
            | "aveuglement"
            | "expuesto"
            | "inconsciente"
            | "ceguera"
            | "esposto"
            | "impreparato"
            | "cecita"
            | "exposto"
            | "alheio"
            | "cegueira"
            | "narazony"
            | "nieswiadomy"
            | "slepota"
            | "savunmasiz"
            | "habersiz"
            | "korluk"
            | "無防備"
            | "忘却"
            | "目眩まし"
            | "약점 노출"
            | "인지 불가능"
            | "실명"
            | "危险"
            | "浑然不觉"
            | "障目"
            | "危險"
            | "渾然不覺"
    )
}

/// Strips a leading localized Hex prefix (`"HEX: Ruin"`, `"ПОРЧА: Погибель"`, `"呪術：破滅"`, `"厄咒：毁灭"`, etc.).
fn strip_hex_prefix(text: &str) -> Option<&str> {
    let trimmed = text.trim();
    // Handle CJK/Thai prefixes without mandatory whitespace (`呪術：破滅`, `厄咒：毁灭`, `주술:파멸`, `คำสาป:...`).
    const INLINE_PREFIXES: &[&str] = &["呪術", "주술", "厄咒", "คำสาป"];
    for p in INLINE_PREFIXES {
        if let Some(rest) = trimmed.strip_prefix(p) {
            return Some(rest.trim_start_matches(|c: char| {
                matches!(c, ':' | '：' | '-' | '–' | '—' | '·' | '|' | '/') || c.is_whitespace()
            }));
        }
    }
    let sep = |c: char| matches!(c, ':' | '：' | '.' | '-' | '–' | '—' | '·' | '|' | '/') || c.is_whitespace();
    let idx = trimmed.find(sep).unwrap_or(trimmed.len());
    let (prefix, suffix) = trimmed.split_at(idx);
    if is_hex_prefix_token(prefix) {
        Some(suffix.trim_start_matches(sep))
    } else {
        None
    }
}

/// Strips either a normal Hex prefix OR a leading-letter-clipped `"EX:"` / `"ЕХ:"` OCR artifact
/// ONLY when accompanied by a confirmed status header (`CURSED` / `EXPOSED` / `OBLIVIOUS` / `BLINDNESS`).
fn strip_hex_prefix_after_status(text: &str) -> Option<&str> {
    if let Some(s) = strip_hex_prefix(text) {
        return Some(s);
    }
    let trimmed = text.trim();
    let sep = |c: char| matches!(c, ':' | '：' | '.' | '-' | '–' | '—' | '·' | '|' | '/');
    let idx = trimmed.find(sep)?;
    let (prefix, suffix) = trimmed.split_at(idx);
    let lat = cyrillic_to_latin_homoglyphs(&hex_fold(prefix));
    if lat == "ex" {
        Some(suffix.trim_start_matches(|c: char| sep(c) || c.is_whitespace()))
    } else {
        None
    }
}

/// Matches a raw OCR text fragment against the 21-perk multi-language Hex catalog.
/// Supports exact match, apostrophe/diacritic folding, Cyrillic↔Latin homoglyphs,
/// trailing/leading perk-icon OCR artifacts (e.g. `"RUIN /"`), and 1–2 char Levenshtein typos.
fn known_title(title: &str) -> Option<&'static str> {
    if let Some(found) = known_title_raw(title) {
        return Some(found);
    }
    if let Some(stripped) = strip_hex_prefix(title) {
        if !stripped.is_empty() && stripped != title.trim() {
            return known_title_raw(stripped);
        }
    }
    None
}

struct FoldedHexAlias {
    folded: String,
    padded: String,
    compact: String,
    char_len: usize,
    is_cjk: bool,
    canonical: &'static str,
}

fn folded_hex_aliases() -> &'static [FoldedHexAlias] {
    static CACHE: std::sync::OnceLock<Vec<FoldedHexAlias>> = std::sync::OnceLock::new();
    CACHE.get_or_init(|| {
        let mut out = Vec::with_capacity(240);
        for &(en, ru, aliases) in HEX_PERKS_MULTI {
            let canonical = canonical_stored(en);
            for t in [en, ru].into_iter().chain(aliases.iter().copied()) {
                let folded = hex_fold(t);
                let char_len = folded.chars().count();
                if char_len < 2 {
                    continue;
                }
                let is_cjk = folded.chars().any(|c| {
                    !c.is_ascii()
                        && !('\u{0400}'..='\u{04FF}').contains(&c)
                        && !('\u{00C0}'..='\u{024F}').contains(&c)
                });
                let padded = format!(" {folded} ");
                let compact = folded.replace(' ', "");
                out.push(FoldedHexAlias {
                    folded,
                    padded,
                    compact,
                    char_len,
                    is_cjk,
                    canonical,
                });
            }
        }
        out
    })
}

fn known_title_raw(cleaned: &str) -> Option<&'static str> {
    let key = hex_fold(cleaned);
    if key.chars().count() < 2 {
        return None;
    }
    let key_lat = cyrillic_to_latin_homoglyphs(&key);
    let key_cyr = latin_to_cyrillic_homoglyphs(&key);
    let table = folded_hex_aliases();

    // Pass 1: Zero-allocation exact match across pre-folded canonical EN, RU, and localized aliases.
    for entry in table {
        if entry.folded == key || entry.folded == key_lat || entry.folded == key_cyr {
            return Some(entry.canonical);
        }
    }

    // Pass 2: Whole-phrase containment inside a noisy OCR line, space-merged long multi-word names
    // (e.g. `"HAUNTEDGROUNDi"`), OR tight fuzzy match on >= 5 char names.
    let key_padded = format!(" {key} ");
    let lat_padded = format!(" {key_lat} ");
    let cyr_padded = format!(" {key_cyr} ");
    let key_compact = key.replace(' ', "");
    let lat_compact = key_lat.replace(' ', "");
    let cyr_compact = key_cyr.replace(' ', "");
    let mut best: Option<(usize, usize, &'static str)> = None; // (dist, neg_len, canonical)

    for entry in table {
        let compact_hit = !entry.is_cjk
            && entry.compact.chars().count() >= 8
            && (key_compact.contains(&entry.compact)
                || lat_compact.contains(&entry.compact)
                || cyr_compact.contains(&entry.compact));
        if (entry.is_cjk && entry.char_len >= 2 && key.contains(&entry.folded))
            || (entry.char_len >= 4
                && (key_padded.contains(&entry.padded)
                    || lat_padded.contains(&entry.padded)
                    || cyr_padded.contains(&entry.padded)))
            || compact_hit
        {
            let cand = (0usize, usize::MAX - entry.char_len, entry.canonical);
            if best.is_none_or(|b| cand < b) {
                best = Some(cand);
            }
            continue;
        }
        if entry.char_len >= 5 {
            let max_d = if entry.char_len >= 10 { 2 } else { 1 };
            let d = levenshtein_small(&key, &entry.folded)
                .min(levenshtein_small(&key_lat, &entry.folded))
                .min(levenshtein_small(&key_cyr, &entry.folded));
            if d <= max_d {
                let cand = (d, usize::MAX - entry.char_len, entry.canonical);
                if best.is_none_or(|b| cand < b) {
                    best = Some(cand);
                }
            }
        }
    }

    best.map(|(_, _, name)| name)
}

/// Unique prefix fallback ONLY when a line already has a confirmed `HEX:` / `ПОРЧА:` prefix
/// (and optional status header) but part of the right side of the Hex name was occluded by bright
/// corn/grass or the perk icon (e.g. `"HEX: PEN T"` -> `Pentimento`, `"HEX: HAUNTED $"` -> `Haunted Ground`).
/// Matches ONLY if `prefix` uniquely identifies 1 single perk out of all 21 Hex perks!
fn unique_hex_prefix_match(cleaned: &str) -> Option<&'static str> {
    let key = hex_fold(cleaned);
    let compact = cyrillic_to_latin_homoglyphs(&key).replace(' ', "");
    if compact.chars().count() < 4 {
        return None;
    }
    let mut found: Option<&'static str> = None;
    for entry in folded_hex_aliases() {
        if entry.is_cjk || entry.compact.chars().count() < 6 {
            continue;
        }
        // Check exact prefix match (e.g. `"pent"` -> `"pentimento"`, `"haunted"` -> `"hauntedground"`)
        let prefix_len = compact.chars().count().min(entry.compact.chars().count());
        if prefix_len < 4 {
            continue;
        }
        let target_prefix: String = entry.compact.chars().take(prefix_len).collect();
        let ok = if prefix_len >= 5 {
            compact == target_prefix || levenshtein_small(&compact, &target_prefix) <= 1
        } else {
            compact == target_prefix
        };
        if ok {
            match found {
                None => found = Some(entry.canonical),
                Some(prev) if prev == entry.canonical => {}
                Some(_) => return None, // Ambiguous across >= 2 perks -> reject!
            }
        }
    }
    found
}

fn parse_reveal(line: &str, next: Option<&str>) -> Option<&'static str> {
    let separator = |c: char| matches!(c, ':' | '：' | '-' | '–' | '—' | '·' | '|') || c.is_whitespace();
    let split = |text: &str| text.find(separator).unwrap_or(text.len());
    let line = line.trim();
    if line.is_empty() {
        return None;
    }

    let (status, rest) = line.split_at(split(line));
    let has_status = is_hex_status_header(status);
    let title = if has_status {
        rest.trim_start_matches(separator)
    } else {
        line
    };

    let stripped = strip_hex_prefix(title);
    let has_prefix = stripped.is_some();
    if !has_status && !has_prefix {
        return None;
    }

    let name = stripped.unwrap_or(title).trim();
    if !name.is_empty() {
        // 1. Direct match on the remainder of this line (handles `"HEX: RUIN"`, `"Порча: Погибель"`, `"Проклятие — Погибель"`).
        if let Some(found) = known_title(name) {
            return Some(found);
        }
        // 2. Wrapped 2-line Hex title (e.g. `"ПОРЧА: НИКОМУ НЕ"` + `"СКРЫТЬСЯ ОТ СМЕРТИ"`).
        if let Some(n) = next {
            let combined = format!("{name} {}", n.trim());
            if let Some(found) = known_title(&combined) {
                return Some(found);
            }
        }
        if has_prefix {
            if let Some(found) = unique_hex_prefix_match(name) {
                return Some(found);
            }
        }
    }
    // 3. Two-line toast (`"CURSED"` + `"HEX: RUIN"`, `"EXPOSED"` + `"ЕХ: HAUNTEDGROUNDi."`, `"ПОРЧА:"` + `"Игрушка"`).
    if let Some(n) = next {
        let next_prefixed = if has_status {
            strip_hex_prefix_after_status(n)
        } else {
            strip_hex_prefix(n)
        };
        let next_clean = next_prefixed.unwrap_or(n).trim();
        if let Some(found) = known_title(next_clean) {
            return Some(found);
        }
        if next_prefixed.is_some() {
            if let Some(found) = unique_hex_prefix_match(next_clean) {
                return Some(found);
            }
        }
    }
    None
}

fn adjacent_ocr_line(line: &crate::vision::OcrLine, next: &crate::vision::OcrLine) -> bool {
    let (x1, y1, x2, y2) = line.bounds;
    let (nx1, ny1, nx2, _) = next.bounds;
    let height = (y2 - y1).max(1.0);
    let mid1 = (x1 + x2) * 0.5;
    let mid2 = (nx1 + nx2) * 0.5;
    ny1 > y1
        && ny1 - y2 <= height * 2.5
        && ((x1 - nx1).abs() <= height * 3.0
            || (x2 - nx2).abs() <= height * 3.0
            || (mid1 - mid2).abs() <= height * 3.0)
}

/// A negative icon match counts only when the gameplay HUD is independently visible.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum HexSignal {
    Present,
    AbsentWithHud,
    Unavailable,
}

/// Fast (<0.2ms) prefilter checking whether the right-side Hex toast notice ROI contains
/// concentrated horizontal bright text strokes (or saturated crimson status accents) before invoking WinRT OCR!
pub fn hex_notice_has_toast_text(roi: &Frame) -> bool {
    if !roi.is_valid() || roi.width < 16 || roi.height < 16 {
        return false;
    }
    let mut contrast_edges = 0u32;
    let mut red_accents = 0u32;
    let step_y = 2usize;
    let step_x = 2usize;
    // Sliding vertical window (~44px = 22 sampled rows) to require text strokes to concentrate in
    // a real horizontal toast band rather than 18 scattered snow/lamp pixels across 700px of screen!
    const WIN_ROWS: usize = 22;
    let mut ring_edges = [0u16; WIN_ROWS];
    let mut ring_active = [0u8; WIN_ROWS];
    let mut win_edges = 0u32;
    let mut win_active_rows = 0u32;
    let mut ring_i = 0usize;

    for y in (2..roi.height as usize - 2).step_by(step_y) {
        let row = roi.row_bytes(y as u32);
        let row_up = roi.row_bytes((y - 2) as u32);
        let row_dn = roi.row_bytes((y + 2) as u32);
        let mut row_edges = 0u16;
        for x in (0..roi.width as usize).step_by(step_x) {
            let off = x * 4;
            let (b, g, r) = (row[off], row[off + 1], row[off + 2]);
            let min_c = b.min(g).min(r);
            let max_c = b.max(g).max(r);
            let gb = g.max(b);
            if r >= 95 && r >= gb.saturating_add(40) {
                red_accents += 1;
            }
            if min_c >= 155 && max_c - min_c <= 65 {
                let luma = ((u16::from(b) * 29 + u16::from(g) * 150 + u16::from(r) * 77) >> 8) as u8;
                let up = ((u16::from(row_up[off]) * 29 + u16::from(row_up[off + 1]) * 150 + u16::from(row_up[off + 2]) * 77) >> 8) as u8;
                let dn = ((u16::from(row_dn[off]) * 29 + u16::from(row_dn[off + 1]) * 150 + u16::from(row_dn[off + 2]) * 77) >> 8) as u8;
                if luma >= up.saturating_add(45) || luma >= dn.saturating_add(45) {
                    row_edges = row_edges.saturating_add(1);
                }
            }
        }
        contrast_edges += u32::from(row_edges);
        win_edges = win_edges.saturating_sub(u32::from(ring_edges[ring_i])) + u32::from(row_edges);
        let is_text_row = u8::from(row_edges >= 3);
        win_active_rows = win_active_rows.saturating_sub(u32::from(ring_active[ring_i])) + u32::from(is_text_row);
        ring_edges[ring_i] = row_edges;
        ring_active[ring_i] = is_text_row;
        ring_i = (ring_i + 1) % WIN_ROWS;
        if win_active_rows >= 4 && win_edges >= 22 {
            return true;
        }
    }
    red_accents >= 25 && contrast_edges >= 10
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
            let xb = ((x as usize) * X_BANDS / w).min(X_BANDS - 1);
            let cell = row_base + xb;
            if min_c >= 150 && (max_c - min_c) <= 75 {
                white_cnt[cell] = white_cnt[cell].saturating_add(1);
            } else if r >= 135 && r.saturating_sub(g.max(b)) >= 45 && g <= 130 && b <= 130 {
                red_cnt[cell] = red_cnt[cell].saturating_add(1);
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

#[derive(Default)]
pub struct HexTracker {
    names: Vec<&'static str>,
    last_notice: Vec<&'static str>,
    active: bool,
    seen_icon: bool,
    present_streak: Option<(Instant, Instant, u8)>,
    missing: Option<(Instant, Instant, u8)>,
    last_sample: Option<Instant>,
}

impl HexTracker {
    pub fn is_active(&self) -> bool {
        self.active
    }

    pub fn needs_name(&self) -> bool {
        self.active && self.names.is_empty()
    }

    pub fn clear(&mut self) -> bool {
        let changed = self.active;
        *self = Self::default();
        changed
    }

    pub fn interrupt_observation(&mut self) {
        self.missing = None;
    }

    pub fn render_signature(&self) -> u64 {
        let mut h = 0xcbf29ce484222325u64 ^ u64::from(self.active);
        for name in &self.names {
            h ^= name.len() as u64;
            h = h.wrapping_mul(0x100000001b3);
            for &b in name.as_bytes() {
                h ^= u64::from(b);
                h = h.wrapping_mul(0x100000001b3);
            }
        }
        h
    }

    fn extract_positioned_page(
        signal: HexSignal,
        page: &[crate::vision::OcrLine],
        result: &mut Vec<&'static str>,
    ) {
        for (i, line) in page.iter().enumerate() {
            // Find nearest adjacent line below (doesn't assume strictly `i + 1` in case
            // OCR sorted a side badge between the two toast lines).
            let next = page
                .iter()
                .enumerate()
                .filter(|&(j, cand)| j != i && adjacent_ocr_line(line, cand))
                .min_by(|(_, a), (_, b)| {
                    a.bounds.1.partial_cmp(&b.bounds.1).unwrap_or(std::cmp::Ordering::Equal)
                })
                .map(|(_, cand)| cand.text.as_str());

            if let Some(name) = parse_reveal(&line.text, next) {
                if !result.contains(&name) {
                    result.push(name);
                }
            } else if is_cursed(&line.text) && signal == HexSignal::Present {
                if !result.contains(&"") {
                    result.push("");
                }
            } else if signal == HexSignal::Present {
                // Only match unprefixed catalog Hex names when the Cursed status icon is
                // actually present (non-Hex EXPOSED/OBLIVIOUS/BLINDNESS headers are handled
                // strictly on the immediately adjacent line via `parse_reveal` above!).
                if let Some(name) = known_title(&line.text) {
                    if !result.contains(&name) {
                        result.push(name);
                    }
                } else if let Some(n) = next {
                    let combined = format!("{} {}", line.text.trim(), n.trim());
                    if let Some(name) = known_title(&combined) {
                        if !result.contains(&name) {
                            result.push(name);
                        }
                    }
                }
            }
        }
    }

    fn extract_positioned_notices(
        signal: HexSignal,
        pages: &[Vec<crate::vision::OcrLine>],
    ) -> Vec<&'static str> {
        let mut result = Vec::new();
        for page in pages {
            Self::extract_positioned_page(signal, page, &mut result);
        }
        result
    }

    /// Stateless early-exit predicate for `WinOcr::recognize_positioned_until`: returns `true`
    /// as soon as a single OCR language page resolves at least one concrete Hex perk name!
    pub fn page_resolves_hex_name(signal: HexSignal, page: &[crate::vision::OcrLine]) -> bool {
        let mut names = Vec::new();
        Self::extract_positioned_page(signal, page, &mut names);
        names.iter().any(|name| !name.is_empty())
    }

    pub fn observe_positioned(
        &mut self,
        now: Instant,
        signal: HexSignal,
        pages: Option<&[Vec<crate::vision::OcrLine>]>,
    ) -> bool {
        let notice = pages.map(|p| Self::extract_positioned_notices(signal, p));
        self.observe_notice(now, signal, notice)
    }

    #[cfg(test)]
    fn observe(&mut self, now: Instant, signal: HexSignal, lines: Option<&[String]>) -> bool {
        let notice = lines.map(|lines| {
            lines
                .iter()
                .enumerate()
                .filter_map(|(i, line)| {
                    parse_reveal(line, lines.get(i + 1).map(String::as_str))
                        .or_else(|| is_cursed(line).then_some(""))
                })
                .collect()
        });
        self.observe_notice(now, signal, notice)
    }

    fn observe_notice(
        &mut self,
        now: Instant,
        signal: HexSignal,
        notice: Option<Vec<&'static str>>,
    ) -> bool {
        if self.last_sample.is_some_and(|at| now <= at) {
            return false;
        }
        self.last_sample = Some(now);

        let mut changed = false;
        let mut fresh_named_notice = false;
        if let Some(notice) = notice {
            for &name in &notice {
                let fresh = !self.last_notice.contains(&name);
                if !name.is_empty() {
                    fresh_named_notice |= fresh;
                }
                if !name.is_empty()
                    && (fresh || signal == HexSignal::Present || self.active)
                    && self.names.len() < 8
                    && !self.names.contains(&name)
                {
                    self.names.push(name);
                    changed = true;
                }
            }
            self.last_notice = notice;
        }

        // Track consecutive icon-only confirmation (>= 3 frames spanning >= 500ms) so a 1-frame
        // red world/UI flicker NEVER pops up a false Hex overlay!
        let confirmed_icon = if signal == HexSignal::Present {
            let (start, count) = self
                .present_streak
                .filter(|&(_, last, _)| now.saturating_duration_since(last) <= Duration::from_millis(850))
                .map_or((now, 1), |(start, _, count)| (start, count.saturating_add(1)));
            self.present_streak = Some((start, now, count));
            self.active || (count >= 3 && now.saturating_duration_since(start) >= Duration::from_millis(500))
        } else {
            if signal == HexSignal::AbsentWithHud {
                self.present_streak = None;
            }
            false
        };

        if fresh_named_notice || confirmed_icon {
            changed |= !self.active;
            self.active = true;
            self.missing = None;
            self.seen_icon |= signal == HexSignal::Present;
        } else if signal == HexSignal::AbsentWithHud
            && self.active
            && (self.seen_icon || self.last_notice.is_empty())
        {
            // Confirm the loss of the shared Cursed status with consecutive fresh HUD frames.
            // If the Cursed icon was confirmed (`seen_icon`), clear after 3s (8 frames).
            // If revealed by OCR toast without ever seeing the icon AND the toast has faded,
            // allow a longer 8s (24 frames) grace so a cleansed/missed-icon Hex never stays stuck forever!
            let (start, count) = self
                .missing
                .filter(|&(_, last, _)| now.saturating_duration_since(last) <= Duration::from_millis(700))
                .map_or((now, 1), |(start, _, count)| (start, count.saturating_add(1)));
            self.missing = Some((start, now, count));
            let (min_frames, min_dur) = if self.seen_icon {
                (8u8, Duration::from_secs(3))
            } else {
                (24u8, Duration::from_secs(8))
            };
            if count >= min_frames && now.saturating_duration_since(start) >= min_dur {
                self.names.clear();
                self.last_notice.clear();
                self.active = false;
                self.seen_icon = false;
                self.missing = None;
                changed = true;
            }
        } else {
            self.interrupt_observation();
        }
        changed
    }

    /// Applies delayed multi-language OCR notice lines for an already-observed frame WITHOUT
    /// re-incrementing `present_streak` or `missing` counters, so slow WinRT OCR on `rising_edge`
    /// never stalls icon presence past the 850ms streak gap!
    pub fn apply_ocr_lines(
        &mut self,
        signal: HexSignal,
        pages: &[Vec<crate::vision::OcrLine>],
    ) -> bool {
        let notice = Self::extract_positioned_notices(signal, pages);
        let mut changed = false;
        let mut fresh_named_notice = false;
        for &name in &notice {
            let fresh = !self.last_notice.contains(&name);
            if !name.is_empty() {
                fresh_named_notice |= fresh;
            }
            if !name.is_empty()
                && (fresh || signal == HexSignal::Present || self.active)
                && self.names.len() < 8
                && !self.names.contains(&name)
            {
                self.names.push(name);
                changed = true;
            }
        }
        self.last_notice = notice;
        if fresh_named_notice {
            changed |= !self.active;
            self.active = true;
            self.missing = None;
            self.seen_icon |= signal == HexSignal::Present;
        }
        changed
    }

    #[cfg(test)]
    pub fn render(&self, theme: UiTheme) -> Option<Pixmap> {
        self.render_in(theme, 304, 232)
    }

    #[allow(dead_code)]
    pub fn render_in(&self, theme: UiTheme, max_width: u32, max_height: u32) -> Option<Pixmap> {
        self.render_in_lang(theme, UiLang::Ru, max_width, max_height)
    }

    #[allow(dead_code)]
    pub fn render_in_lang(
        &self,
        theme: UiTheme,
        lang: UiLang,
        max_width: u32,
        max_height: u32,
    ) -> Option<Pixmap> {
        self.render_in_lang_styled(theme, lang, HexFontStyle::default(), max_width, max_height)
    }

    pub fn render_in_lang_styled(
        &self,
        theme: UiTheme,
        lang: UiLang,
        font_style: HexFontStyle,
        max_width: u32,
        max_height: u32,
    ) -> Option<Pixmap> {
        if !self.active || max_width < 48 || max_height < 64 {
            return None;
        }
        let max_rows = (max_height.saturating_sub(42) / 26) as usize;
        let unrecognized = self.names.is_empty();
        let rows: Vec<String> = if unrecognized {
            vec![lang.t("Название не распознано", "Name not recognized").to_string()]
        } else {
            self.names
                .iter()
                .take(max_rows)
                .map(|n| display_for_lang(n, lang))
                .collect()
        };
        let refs: Vec<&str> = rows.iter().map(String::as_str).collect();
        render_hex_overlay(&refs, !unrecognized, theme, lang, font_style, max_width.min(328))
    }

    /// Renders either the active hex list or a realistic sample preview for Edit / Free Layout mode.
    #[allow(dead_code)]
    pub fn render_preview_in(
        &self,
        theme: UiTheme,
        max_width: u32,
        max_height: u32,
    ) -> Option<Pixmap> {
        self.render_preview_in_lang_styled(theme, UiLang::Ru, HexFontStyle::default(), max_width, max_height)
    }

    #[allow(dead_code)]
    pub fn render_preview_in_lang(
        &self,
        theme: UiTheme,
        lang: UiLang,
        max_width: u32,
        max_height: u32,
    ) -> Option<Pixmap> {
        self.render_preview_in_lang_styled(theme, lang, HexFontStyle::default(), max_width, max_height)
    }

    pub fn render_preview_in_lang_styled(
        &self,
        theme: UiTheme,
        lang: UiLang,
        font_style: HexFontStyle,
        max_width: u32,
        max_height: u32,
    ) -> Option<Pixmap> {
        if self.active {
            return self.render_in_lang_styled(theme, lang, font_style, max_width, max_height);
        }
        if max_width < 48 || max_height < 64 {
            return None;
        }
        let sample = if lang.is_en() {
            ["Hex: Ruin", "Hex: Undying", "Hex: Blood Favour"]
        } else {
            ["Погибель (Ruin)", "Не-смерть (Undying)", "Благоволение крови"]
        };
        render_hex_overlay(&sample, true, theme, lang, font_style, max_width.min(328))
    }
}

fn fill_hex_diamond(pm: &mut Pixmap, cx: f32, cy: f32, r: f32, rgba: [u8; 4]) {
    let mut pb = PathBuilder::new();
    pb.move_to(cx, cy - r);
    pb.line_to(cx + r, cy);
    pb.line_to(cx, cy + r);
    pb.line_to(cx - r, cy);
    pb.close();
    if let Some(path) = pb.finish() {
        let mut paint = Paint::default();
        paint.set_color(Color::from_rgba8(rgba[0], rgba[1], rgba[2], rgba[3]));
        paint.anti_alias = true;
        pm.fill_path(&path, &paint, FillRule::Winding, Transform::identity(), None);
    }
}

fn render_hex_overlay(
    names: &[&str],
    show_markers: bool,
    theme: UiTheme,
    lang: UiLang,
    font_style: HexFontStyle,
    width: u32,
) -> Option<Pixmap> {
    let row_h = 26.0_f32;
    let header_h = 37.0_f32;
    let pad_bottom = 9.0_f32;
    let (w, h) = (
        width,
        (header_h + names.len() as f32 * row_h + pad_bottom).round() as u32,
    );
    let mut pm = Pixmap::new(w, h)?;
    if theme.is_glass() {
        glass_plate(&mut pm, 1.0, 1.0, w as f32 - 2.0, h as f32 - 2.0, 12.0);
    } else {
        fill_round_rect(
            &mut pm,
            1.0,
            1.0,
            w as f32 - 2.0,
            h as f32 - 2.0,
            10.0,
            [20, 23, 31, 245],
        );
        stroke_round_rect(
            &mut pm,
            1.0,
            1.0,
            w as f32 - 2.0,
            h as f32 - 2.0,
            10.0,
            1.2,
            [138, 72, 112, 255],
        );
    }
    let fb = fonts();
    let header = lang.t("Раскрытые порчи", "Revealed Hexes");
    draw_text(
        &mut pm,
        &fb.ui_bold,
        header,
        14.0,
        9.0,
        w as f32 - 28.0,
        14.0,
        [232, 178, 212, 255],
        TextAlign::Left,
        false,
    );
    // Subtle header hairline divider
    fill_round_rect(
        &mut pm,
        14.0,
        30.5,
        (w as f32 - 28.0).max(0.0),
        1.0,
        0.5,
        if theme.is_glass() {
            [255, 255, 255, 36]
        } else {
            [229, 177, 210, 44]
        },
    );
    let (hex_font, hex_px, y_nudge) = match font_style {
        HexFontStyle::Gothic => (fb.hex_font(font_style), 16.0_f32, -0.5_f32),
        HexFontStyle::Tactical => (fb.hex_font(font_style), 15.5_f32, 0.0_f32),
        HexFontStyle::Modern => (fb.hex_font(font_style), 15.0_f32, 0.0_f32),
        HexFontStyle::Mono => (fb.hex_font(font_style), 14.5_f32, 0.5_f32),
    };
    let text_x = if show_markers { 27.0 } else { 14.0 };
    let text_w = (w as f32 - text_x - 14.0).max(20.0);
    for (row, name) in names.iter().enumerate() {
        let row_y = header_h + row as f32 * row_h;
        if show_markers {
            fill_hex_diamond(&mut pm, 18.0, row_y + 9.5, 3.6, [229, 128, 188, 240]);
        }
        draw_text(
            &mut pm,
            hex_font,
            name,
            text_x,
            row_y + 2.0 + y_nudge,
            text_w,
            hex_px,
            if show_markers {
                [252, 248, 254, 255]
            } else {
                [215, 208, 220, 235]
            },
            TextAlign::Left,
            true,
        );
    }
    Some(pm)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hex_panel_stays_near_the_right_side_at_each_hud_scale() {
        let size = (304, 88);
        let fhd = (0, 0, 1920, 1080);
        assert_eq!(hex_overlay_position(fhd, size, 100), (1500, 604));
        assert!(hex_overlay_position(fhd, size, 115).0 < 1500);
        assert_eq!(hex_overlay_position((-1920, 60, 1920, 1080), size, 100), (-420, 664));
        let (x, y) = hex_overlay_position((30, 80, 640, 360), (304, 232), 100);
        assert_eq!((x, y), (322, 208));
    }

    use HexSignal::{AbsentWithHud, Present, Unavailable};

    #[test]
    fn hex_names_survive_ocr_loss_and_confirmation_requires_a_fresh_hud_sequence() {
        let start = Instant::now();
        let mut tracker = HexTracker::default();
        assert!(tracker.observe(start, Present, Some(&["HEX: RUIN".into(), "ПОРЧА: Погибель".into()])));
        assert!(tracker.observe(
            start + Duration::from_millis(250),
            Present,
            Some(&["ПОРЧА:".into(), "Игрушка".into(), "CURSED".into()])
        ));
        assert!(!tracker.observe(start + Duration::from_millis(500), AbsentWithHud, None));
        assert!(!tracker.observe(start + Duration::from_secs(12), AbsentWithHud, None));
        assert!(!tracker.observe(start + Duration::from_secs(13), Unavailable, None));
        assert!(!tracker.observe(start + Duration::from_secs(14), Present, Some(&[])));
        assert_eq!(tracker.names, ["Погибель (Ruin)", "Plaything"]);
        assert!(tracker.render(UiTheme::Graphite).is_some());
        // Twelve fresh negatives stay below the confirmation interval.
        for n in 0..12 {
            assert!(!tracker.observe(
                start + Duration::from_secs(20) + Duration::from_millis(n * 250),
                AbsentWithHud,
                None
            ));
        }
        assert!(tracker.observe(start + Duration::from_secs(23), AbsentWithHud, None));
        assert!(tracker.names.is_empty());
        assert!(tracker.render(UiTheme::LiquidGlass).is_none());
    }

    #[test]
    fn a_reveal_can_precede_the_icon_and_does_not_expire() {
        let start = Instant::now();
        let mut tracker = HexTracker::default();
        let reveal = ["CURSED".into(), "PLAYTHING".into()];
        assert!(tracker.observe(start, AbsentWithHud, Some(&reveal)));
        for n in 1..=20 {
            assert!(!tracker.observe(
                start + Duration::from_millis(n * 250),
                AbsentWithHud,
                Some(&reveal)
            ));
        }
        assert_eq!(tracker.names, ["Plaything"]);
        assert!(tracker.clear());
        assert!(!tracker.is_active());
    }

    #[test]
    fn duplicate_frames_and_focus_interruptions_cannot_confirm_deactivation() {
        let start = Instant::now();
        let mut tracker = HexTracker::default();
        assert!(tracker.observe(start, Present, Some(&["Проклятие — Погибель".into()])));
        for n in 1..=12 {
            let at = start + Duration::from_millis(n * 250);
            assert!(!tracker.observe(at, AbsentWithHud, None));
            assert!(!tracker.observe(at, AbsentWithHud, None));
        }
        tracker.interrupt_observation();
        assert!(!tracker.observe(start + Duration::from_millis(3250), AbsentWithHud, None));
        assert_eq!(tracker.names, ["Погибель (Ruin)"]);
    }

    #[test]
    fn positioned_notice_requires_a_catalog_name_and_a_nearby_line() {
        use crate::vision::OcrLine;

        let line = |text: &str, x, y| OcrLine {
            text: text.into(),
            bounds: (x, y, x + 80.0, y + 20.0),
        };
        let mut tracker = HexTracker::default();
        let now = Instant::now();
        let unrelated = vec![
            line("Hex:", 20.0, 20.0),
            line("Killer Power", 20.0, 45.0),
            line("Hex:", 20.0, 120.0),
            line("Plaything", 200.0, 145.0),
        ];
        assert!(!tracker.observe_positioned(now, Unavailable, Some(&[unrelated])));
        let same_perk = vec![
            line("Hex:", 20.0, 20.0),
            line("Ruin", 20.0, 45.0),
            line("Порча: Погибель", 20.0, 110.0),
        ];
        assert!(tracker.observe_positioned(now + Duration::from_millis(250), Present, Some(&[same_perk])));
        assert_eq!(tracker.names, ["Погибель (Ruin)"]);
        assert!(tracker.clear());
        assert!(tracker.render(UiTheme::Graphite).is_none());
    }

    #[test]
    fn standard_two_line_cursed_plus_hex_prefix_and_all_languages_resolve_names() {
        use crate::vision::OcrLine;

        let line = |text: &str, x, y| OcrLine {
            text: text.into(),
            bounds: (x, y, x + 140.0, y + 20.0),
        };
        // Regression for the #1 bug: DBD renders "CURSED" on line 0 and "HEX: RUIN" on line 1.
        assert_eq!(parse_reveal("CURSED", Some("HEX: RUIN")), Some("Погибель (Ruin)"));
        assert_eq!(parse_reveal("ПРОКЛЯТИЕ", Some("ПОРЧА: НЕ-СМЕРТЬ")), Some("Undying"));
        assert_eq!(parse_reveal("ПРОКЛЯТИЕ", Some("ПОРЧА: БЛАГОВОЛЕНИЕ КРОВИ")), Some("Blood Favour"));
        assert_eq!(parse_reveal("ПРОКЛЯТИЕ", Some("ПОРЧА: ЛИК МРАКА")), Some("Face the Darkness"));
        assert_eq!(parse_reveal("ПРОКЛЯТИЕ", Some("ПОРЧА: КАРА")), Some("Retribution"));
        assert_eq!(parse_reveal("ПРОКЛЯТИЕ", Some("ПОРЧА: ГОРЬКАЯ УЧАСТЬ")), Some("Wretched Fate"));
        // Wrapped 2-line titles + trailing icon artifacts + OCR typos/homoglyphs
        assert_eq!(
            parse_reveal("ПОРЧА: НИКОМУ НЕ", Some("СКРЫТЬСЯ ОТ СМЕРТИ")),
            Some("No One Escapes Death")
        );
        assert_eq!(parse_reveal("HEX: FORTUNES FOOL /", None), Some("Fortune's Fool"));
        assert_eq!(parse_reveal("НЕХ: RU1N", None), Some("Погибель (Ruin)"));
        // Multi-language DBD support (DE, FR, ES, IT, PT-BR, PL, TR, JA, KO, ZH-Hans, ZH-Hant, TH)
        assert_eq!(parse_reveal("Fluch: Blutgunst", None), Some("Blood Favour"));
        assert_eq!(parse_reveal("Sort : Mangeur d'espoir", None), Some("Devour Hope"));
        assert_eq!(parse_reveal("Maleficio: Nadie escapa de la muerte", None), Some("No One Escapes Death"));
        assert_eq!(parse_reveal("Maledizione: Rovina", None), Some("Погибель (Ruin)"));
        assert_eq!(parse_reveal("Feitiço: Imortal", None), Some("Undying"));
        assert_eq!(parse_reveal("Klątwa: Pożeracz nadziei", None), Some("Devour Hope"));
        assert_eq!(parse_reveal("Efsun: Harabe", None), Some("Погибель (Ruin)"));
        assert_eq!(parse_reveal("呪術：破滅", None), Some("Погибель (Ruin)"));
        assert_eq!(parse_reveal("주술: 불멸", None), Some("Undying"));
        assert_eq!(parse_reveal("厄咒：吞噬希望", None), Some("Devour Hope"));
        assert_eq!(parse_reveal("คำสาป: อมตะ", None), Some("Undying"));

        // Exposed/Oblivious toast + clipped prefix while Cursed icon is visible
        let mut tracker = HexTracker::default();
        let now = Instant::now();
        let toast = vec![line("EXPOSED", 40.0, 20.0), line("No One Escapes Death", 40.0, 44.0)];
        assert!(tracker.observe_positioned(now, Present, Some(&[toast])));
        assert_eq!(tracker.names, ["No One Escapes Death"]);
        assert!(tracker.render_in_lang(UiTheme::LiquidGlass, UiLang::En, 312, 232).is_some());
        assert!(tracker.render_in_lang(UiTheme::Graphite, UiLang::Ru, 312, 232).is_some());
    }

    #[test]
    fn blank_capture_does_not_count_as_hud_evidence() {
        let blank = Frame::from_bgra(200, 720, vec![0; 200 * 720 * 4]);
        assert!(!usable_hex_strip(&blank));
        let gameplay = Frame::from_bgra(200, 720, vec![80; 200 * 720 * 4]);
        assert!(usable_hex_strip(&gameplay));
    }

    #[test]
    fn cursed_icon_is_distinguished_from_other_red_statuses() {
        // Gameplay HUD crop from reddit.com/r/deadbydaylight/comments/1liv0h5/.
        let screenshot = image::load_from_memory(include_bytes!(
            "../tests/fixtures/pablo/cursed-and-other-statuses.png"
        ))
        .unwrap()
        .into_rgba8();
        let make_strip = |with_curse: bool| {
            let mut strip = image::RgbaImage::new(324, 1080);
            image::imageops::replace(&mut strip, &screenshot, 215, 296);
            if !with_curse {
                for y in 309..352 {
                    for x in 260..304 {
                        strip.put_pixel(x, y, image::Rgba([9, 9, 9, 255]));
                    }
                }
            }
            let mut pixels = strip.into_raw();
            for px in pixels.chunks_exact_mut(4) {
                px.swap(0, 2);
            }
            Frame::from_bgra(324, 1080, pixels)
        };
        let detector = HexDetector::new();
        for height in [720, 1080, 1440, 2160] {
            for has_curse in [false, true] {
                let frame = make_strip(has_curse);
                let resized = resize_bgra(&frame, height * 3 / 10, height);
                assert_eq!(detector.visible(&resized, 100), has_curse, "fixture at {height}p");
            }
        }
    }

    #[test]
    fn all_twenty_one_hex_perks_have_russian_aliases() {
        assert_eq!(HEX_PERKS_MULTI.len(), 21);
        for &(name, ru, aliases) in HEX_PERKS_MULTI {
            assert!(!aliases.is_empty(), "Missing aliases for Hex: {name}");
            let expected = canonical_stored(name);
            let sample_ru = format!("Порча: {ru}");
            assert_eq!(parse_reveal(&sample_ru, None), Some(expected), "Failed RU display: {sample_ru}");
            for &alias in aliases {
                let sample = format!("Порча: {alias}");
                assert_eq!(parse_reveal(&sample, None), Some(expected), "Failed alias: {sample}");
            }
        }
    }

    #[test]
    fn all_hex_font_styles_render_distinct_non_empty_cards() {
        let tracker = HexTracker::default();
        let mut rendered = Vec::new();
        for style in HexFontStyle::ALL {
            for theme in [UiTheme::Graphite, UiTheme::LiquidGlass] {
                for lang in [UiLang::Ru, UiLang::En] {
                    let pm = tracker
                        .render_preview_in_lang_styled(theme, lang, style, 360, 240)
                        .expect("hex preview renders");
                    assert!(pm.width() >= 200 && pm.height() >= 100);
                    if theme == UiTheme::Graphite && lang == UiLang::Ru {
                        rendered.push(pm.data().to_vec());
                    }
                }
            }
        }
        // Verify styles actually change the rendered pixels (not all falling back identically).
        assert!(rendered[0] != rendered[1], "Gothic and Tactical should render distinct glyphs");
        assert!(rendered[0] != rendered[2], "Gothic and Modern should render distinct glyphs");
        assert!(rendered[0] != rendered[3], "Gothic and Mono should render distinct glyphs");
    }

    #[test]
    #[ignore]
    fn export_hex_font_previews() {
        let out_dir = std::path::PathBuf::from("target/qa/hex-fonts");
        std::fs::create_dir_all(&out_dir).unwrap();
        let tracker = HexTracker::default();
        for (idx, style) in HexFontStyle::ALL.into_iter().enumerate() {
            for (t_name, theme) in [("graphite", UiTheme::Graphite), ("glass", UiTheme::LiquidGlass)] {
                let pm = tracker
                    .render_preview_in_lang_styled(theme, UiLang::Ru, style, 360, 240)
                    .unwrap();
                let path = out_dir.join(format!("{idx}-{t_name}.png"));
                pm.save_png(&path).unwrap();
            }
        }
    }

    #[test]
    fn ormond_snow_repairs_toast_and_false_ocr_never_trigger_hex() {
        let now = Instant::now();

        // 1. 1-frame and 2-frame (<500ms) icon-only flickers must NOT activate Hex!
        let mut tracker = HexTracker::default();
        assert!(!tracker.observe_positioned(now, HexSignal::Present, None));
        assert!(!tracker.is_active(), "1-frame Present flicker must not activate Hex");
        assert!(!tracker.observe_positioned(now + Duration::from_millis(250), HexSignal::Present, None));
        assert!(!tracker.is_active(), "2-frame / 250ms Present flicker must not activate Hex");
        assert!(tracker.observe_positioned(now + Duration::from_millis(550), HexSignal::Present, None));
        assert!(tracker.is_active(), "3-frame >=500ms sustained Present must activate Hex");

        // 2. Non-Hex status strings ("CURED", "CURSE", "CAUSED", unprefixed "EXPOSED" from Myers/Ghost Face)
        //    must NEVER activate a false Hex!
        let mut tracker2 = HexTracker::default();
        let bogus_pages = vec![vec![
            crate::vision::OcrLine { text: "CURED".into(), bounds: (10.0, 10.0, 110.0, 32.0) },
            crate::vision::OcrLine { text: "REPAIRS +407".into(), bounds: (10.0, 44.0, 180.0, 68.0) },
            crate::vision::OcrLine { text: "EXPOSED".into(), bounds: (10.0, 120.0, 140.0, 145.0) },
            crate::vision::OcrLine { text: "NO ONE ESCAPES DEATH".into(), bounds: (10.0, 260.0, 260.0, 285.0) },
        ]];
        assert!(!tracker2.observe_positioned(now, HexSignal::AbsentWithHud, Some(&bogus_pages)));
        assert!(!tracker2.is_active(), "CURED / distant EXPOSED without HEX prefix must never trigger false Hex");

        // 3. Real Ormond snow screenshot with red REPAIRS +407 / COOP ACTION +363 rings on right edge:
        //    HexDetector must report `visible == false`!
        let up_dir = std::path::Path::new(
            r"C:\Users\Professional\.gemini\antigravity\brain\ab3ae201-49ef-4577-804f-8df11c70dd12\.user_uploaded",
        );
        let hud_path = up_dir.join("media_1797114880934_6e462cf2.jpg");
        if hud_path.exists() {
            let mut img = image::open(&hud_path).unwrap().to_rgba8();
            if (img.width(), img.height()) != (1920, 1080) {
                img = image::imageops::resize(&img, 1920, 1080, image::imageops::FilterType::Lanczos3);
            }
            let (w, h) = img.dimensions();
            let mut bgra = img.into_raw();
            for px in bgra.chunks_exact_mut(4) {
                px.swap(0, 2);
            }
            let full = Frame::from_bgra(w, h, bgra);
            let strip_w = ((h as f32 * 0.42).round() as i32).min(w as i32);
            let right_strip = full.crop(w as i32 - strip_w, 0, strip_w, h as i32);
            let det = HexDetector::new();
            assert!(
                !det.visible(&right_strip, 100),
                "Ormond snow REPAIRS +407 / COOP ACTION +363 right strip must NOT falsely trigger Cursed icon!"
            );
        }
    }

    #[test]
    fn apply_ocr_lines_does_not_double_increment_present_streak() {
        let mut tracker = HexTracker::default();
        let t0 = Instant::now();
        // Frame 1: icon present committed immediately before slow OCR -> streak=1, not yet active
        assert!(!tracker.observe_positioned(t0, HexSignal::Present, None));
        assert!(!tracker.is_active());
        // Applying empty OCR lines for the same frame must NOT inflate present_streak!
        assert!(!tracker.apply_ocr_lines(HexSignal::Present, &[]));
        assert!(!tracker.apply_ocr_lines(HexSignal::Present, &[]));
        assert!(!tracker.is_active(), "apply_ocr_lines must never increment present_streak");

        // Applying a real named reveal toast immediately activates and records the Hex name!
        let pages = vec![vec![
            crate::vision::OcrLine { text: "CURSED".into(), bounds: (10.0, 10.0, 140.0, 32.0) },
            crate::vision::OcrLine { text: "HEX: RUIN".into(), bounds: (10.0, 36.0, 190.0, 60.0) },
        ]];
        assert!(tracker.apply_ocr_lines(HexSignal::Present, &pages));
        assert!(tracker.is_active());
        assert_eq!(tracker.names, &["Погибель (Ruin)"]);

        // After the Hex expires via >= 8 AbsentWithHud frames spanning >= 3s, `last_notice` must clear
        // so the same Hex (e.g. Pentimento / Plaything) re-triggers cleanly on a later reveal!
        for i in 0..9u64 {
            let ts = t0 + Duration::from_millis(1000 + i * 420);
            let _ = tracker.observe_positioned(ts, HexSignal::AbsentWithHud, None);
        }
        assert!(!tracker.is_active(), "Hex must clear after 8+ absent HUD frames spanning >= 3s");
        assert!(
            tracker.apply_ocr_lines(HexSignal::AbsentWithHud, &pages),
            "re-triggered Hex toast after expiry must activate immediately (last_notice cleared)"
        );
        assert!(tracker.is_active());
        assert_eq!(tracker.names, &["Погибель (Ruin)"]);
    }

    #[test]
    fn hex_notice_signature_detects_thin_secondary_toast_anywhere_in_roi() {
        let (w, h) = (520u32, 648u32);
        let base = Frame::from_bgra(w, h, vec![28u8; (w * h * 4) as usize]);
        let base_sig = hex_notice_signature(&base);
        // Place a compact 18px-tall white secondary Hex toast at every 18px vertical offset:
        // a sparse 12x12 grid (`sy = 54px`) would miss rows between sample lines, whereas our
        // dense band fingerprint MUST change on EVERY vertical slot!
        for y0 in (0..=(h - 18)).step_by(18) {
            let mut buf = vec![28u8; (w * h * 4) as usize];
            for y in y0..(y0 + 18) {
                for x in 260..390 {
                    let off = ((y * w + x) * 4) as usize;
                    buf[off] = 235;
                    buf[off + 1] = 235;
                    buf[off + 2] = 235;
                    buf[off + 3] = 255;
                }
            }
            let with_toast = Frame::from_bgra(w, h, buf);
            assert_ne!(
                hex_notice_signature(&with_toast),
                base_sig,
                "18px secondary Hex toast at y={y0} must flip hex_notice_signature"
            );
        }
    }

    #[test]
    fn hex_detector_isolates_cursed_ring_over_warm_golden_hay_and_clears_when_unseen_toast_fades() {
        // 1. Real Cursed icon composited over Rotten Fields golden-orange hay (`RGB(150, 102, 50)`),
        //    which previously merged with `red_std` into one giant 36,000px background blob!
        let screenshot = image::load_from_memory(include_bytes!(
            "../tests/fixtures/pablo/cursed-and-other-statuses.png"
        ))
        .unwrap()
        .into_rgba8();
        let mut strip = image::RgbaImage::from_pixel(324, 1080, image::Rgba([150, 102, 50, 255]));
        for y in 12..58u32 {
            for x in 42..90u32 {
                let p = *screenshot.get_pixel(x, y);
                let dx = x as i32 - 66;
                let dy = y as i32 - 35;
                if dx * dx + dy * dy <= 24 * 24 {
                    strip.put_pixel(215 + x, 296 + y, p);
                }
            }
        }
        let mut bgra = strip.into_raw();
        for px in bgra.chunks_exact_mut(4) {
            px.swap(0, 2);
        }
        let frame = Frame::from_bgra(324, 1080, bgra);
        let det = HexDetector::new();
        assert!(
            det.visible(&frame, 100),
            "Cursed ring over warm golden Rotten Fields hay must still be detected"
        );

        // 2. Occluded / noisy bright-background Hex OCR lines resolve cleanly without false positives.
        assert_eq!(parse_reveal("iCURSED", Some("HEX: RUIN")), Some("Погибель (Ruin)"));
        assert_eq!(parse_reveal("SCURSED", Some("HEX: BLOOD FAVOUR")), Some("Blood Favour"));
        assert_eq!(parse_reveal("EXPOSED", Some("ЕХ: HAUNTEDGROUNDi.")), Some("Haunted Ground"));
        assert_eq!(parse_reveal("CURSED", Some("HEX: PEN T")), Some("Pentimento"));
        assert_eq!(parse_reveal("CURSED", Some("HEX: HAUNTED $")), Some("Haunted Ground"));
        assert_eq!(parse_reveal("CURED", Some("HEX: PEN T")), None);

        // 3. Masking our own HexTracker overlay rect zeroes out only the overlapping region.
        let mut own = Frame::from_bgra(200, 200, vec![220; 200 * 200 * 4]);
        own.origin_x = 1500;
        own.origin_y = 500;
        mask_screen_rect_in_frame(&mut own, (1520, 560, 100, 60));
        assert_eq!(own.pixel_bgr(10, 10), (220, 220, 220));
        assert_eq!(own.pixel_bgr(50, 80), (0, 0, 0));

        // 4. Reveal without ever seeing the Cursed icon MUST expire cleanly once the toast fades
        //    and >= 8s (24 frames) of continuous AbsentWithHud pass (never stuck permanently!).
        let t0 = Instant::now();
        let mut tracker = HexTracker::default();
        assert!(tracker.observe(t0, AbsentWithHud, Some(&["CURSED".into(), "HEX: FORTUNES FOOL".into()])));
        assert!(tracker.is_active());
        // Toast fades (`Some(&[])`) -> after 25 AbsentWithHud frames over 8.5s it clears!
        for n in 1..=26u64 {
            let _ = tracker.observe(
                t0 + Duration::from_millis(n * 350),
                AbsentWithHud,
                Some(&[]),
            );
        }
        assert!(!tracker.is_active(), "Hex revealed without icon must clear after 8s once toast fades");

        // 5. Early-exit WinRT OCR predicate stops immediately once a concrete Hex name resolves,
        //    while returning `false` on header-only `"CURSED"` or unrelated UI text!
        let mk_line = |text: &str, y: f32| crate::vision::OcrLine {
            text: text.to_string(),
            bounds: (100.0, y, 260.0, y + 22.0),
        };
        assert!(HexTracker::page_resolves_hex_name(
            Present,
            &[mk_line("CURSED", 40.0), mk_line("HEX: RUIN", 66.0)]
        ));
        assert!(HexTracker::page_resolves_hex_name(
            AbsentWithHud,
            &[mk_line("ПРОКЛЯТИЕ", 40.0), mk_line("ПОРЧА: ПОГИБЕЛЬ", 66.0)]
        ));
        assert!(!HexTracker::page_resolves_hex_name(
            Present,
            &[mk_line("CURSED", 40.0)]
        ));
        assert!(!HexTracker::page_resolves_hex_name(
            AbsentWithHud,
            &[mk_line("REPAIRS +407", 40.0)]
        ));
    }
}
