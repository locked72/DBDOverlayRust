use std::sync::OnceLock;

use ab_glyph::{Font, FontArc, PxScale, ScaleFont};
use tiny_skia::{
    Color, FillRule, GradientStop, LinearGradient, Paint, PathBuilder, Pixmap, Point,
    Rect, SpreadMode, Stroke, Transform,
};

/// Global crisp font collection (Poppins / Squarefont / Segoe UI / Hex display fonts with full Cyrillic!)
pub struct FontBank {
    pub ui_bold: FontArc,
    pub ui_regular: FontArc,
    pub square: FontArc,
    pub ds_heavy: FontArc,
    pub hex_gothic: FontArc,
    pub hex_tactical: FontArc,
    pub hex_modern: FontArc,
    pub hex_mono: FontArc,
}

impl FontBank {
    pub fn digits(&self, use_square: bool) -> &FontArc {
        if use_square {
            &self.square
        } else {
            &self.ui_bold
        }
    }

    pub fn hex_font(&self, style: crate::config::HexFontStyle) -> &FontArc {
        match style {
            crate::config::HexFontStyle::Gothic => &self.hex_gothic,
            crate::config::HexFontStyle::Tactical => &self.hex_tactical,
            crate::config::HexFontStyle::Modern => &self.hex_modern,
            crate::config::HexFontStyle::Mono => &self.hex_mono,
        }
    }
}

static FONTS: OnceLock<FontBank> = OnceLock::new();

pub fn fonts() -> &'static FontBank {
    FONTS.get_or_init(|| {
        let exe_dir = std::env::current_exe()
            .ok()
            .and_then(|p| p.parent().map(|x| x.to_path_buf()))
            .unwrap_or_default();
        let proj_dir = exe_dir
            .parent()
            .and_then(|p| p.parent())
            .map(|p| p.to_path_buf())
            .unwrap_or_else(|| exe_dir.clone());
        let win_fonts = std::env::var("WINDIR")
            .map(|w| std::path::PathBuf::from(w).join("Fonts"))
            .unwrap_or_else(|_| std::path::PathBuf::from("C:\\Windows\\Fonts"));

        let load_any = |candidates: &[std::path::PathBuf]| -> Option<FontArc> {
            for p in candidates {
                if let Ok(b) = std::fs::read(p) {
                    if let Ok(f) = FontArc::try_from_vec(b) {
                        return Some(f);
                    }
                }
            }
            None
        };

        // Share loaded Google Sans bytes with `ui_kit` via `&'static [u8]` so the ~6 MB TTF files
        // are read from disk once and kept in ONE backing buffer across egui and tiny-skia (~12 MB saved!).
        let load_shared_or_any = |shared_opt: Option<&'static [u8]>, candidates: &[std::path::PathBuf]| -> Option<FontArc> {
            if let Some(bytes) = shared_opt {
                if let Ok(f) = FontArc::try_from_slice(bytes) {
                    return Some(f);
                }
            }
            load_any(candidates)
        };

        // Official Google Sans (OFL, full Latin + Cyrillic) with Windows Segoe UI fallback.
        // Prefer Medium for ui_regular so small in-game overlay captions stay crisp over live gameplay.
        let ui_regular = load_shared_or_any(
            crate::ui_kit::shared_google_sans_medium(),
            &[
                exe_dir.join("assets\\fonts\\google-sans\\GoogleSans-Medium.ttf"),
                proj_dir.join("assets\\fonts\\google-sans\\GoogleSans-Medium.ttf"),
                std::path::PathBuf::from("assets\\fonts\\google-sans\\GoogleSans-Medium.ttf"),
                exe_dir.join("assets\\fonts\\google-sans\\GoogleSans-Regular.ttf"),
                proj_dir.join("assets\\fonts\\google-sans\\GoogleSans-Regular.ttf"),
                std::path::PathBuf::from("assets\\fonts\\google-sans\\GoogleSans-Regular.ttf"),
                win_fonts.join("segoeui.ttf"),
                win_fonts.join("arial.ttf"),
                exe_dir.join("assets\\fonts\\Poppins-Regular.ttf"),
                proj_dir.join("assets\\fonts\\Poppins-Regular.ttf"),
                std::path::PathBuf::from("assets\\fonts\\Poppins-Regular.ttf"),
            ],
        )
        .unwrap_or_else(|| FontArc::try_from_slice(include_bytes!("../../assets/fonts/Poppins-Regular.ttf"))
            .expect("embedded UI font"));

        let ui_bold = load_shared_or_any(
            crate::ui_kit::shared_google_sans_bold(),
            &[
                exe_dir.join("assets\\fonts\\google-sans\\GoogleSans-Bold.ttf"),
                proj_dir.join("assets\\fonts\\google-sans\\GoogleSans-Bold.ttf"),
                std::path::PathBuf::from("assets\\fonts\\google-sans\\GoogleSans-Bold.ttf"),
                exe_dir.join("assets\\fonts\\google-sans\\GoogleSans-SemiBold.ttf"),
                proj_dir.join("assets\\fonts\\google-sans\\GoogleSans-SemiBold.ttf"),
                std::path::PathBuf::from("assets\\fonts\\google-sans\\GoogleSans-SemiBold.ttf"),
                win_fonts.join("segoeuib.ttf"),
                win_fonts.join("seguisb.ttf"),
                win_fonts.join("arialbd.ttf"),
                exe_dir.join("assets\\fonts\\Poppins-Medium.ttf"),
                proj_dir.join("assets\\fonts\\Poppins-Medium.ttf"),
            ],
        )
        .unwrap_or_else(|| ui_regular.clone());

        let square = load_any(&[
            exe_dir.join("assets\\fonts\\Square.ttf"),
            proj_dir.join("assets\\fonts\\Square.ttf"),
            std::path::PathBuf::from("assets\\fonts\\Square.ttf"),
            win_fonts.join("bahnschrift.ttf"),
        ])
        .unwrap_or_else(|| ui_bold.clone());

        // Extra-bold geometric numerals for the dbdoverlaytools-style DS perk timer
        let ds_heavy = load_any(&[
            win_fonts.join("ariblk.ttf"),
            win_fonts.join("seguibl.ttf"),
            win_fonts.join("impact.ttf"),
            win_fonts.join("segoeuib.ttf"),
        ])
        .unwrap_or_else(|| ui_bold.clone());

        // Dedicated crisp display fonts for revealed Hex perk names (full Russian Cyrillic + Latin)
        let hex_gothic = load_any(&[
            win_fonts.join("palab.ttf"),
            win_fonts.join("georgiab.ttf"),
            win_fonts.join("constanb.ttf"),
            win_fonts.join("cambriab.ttf"),
        ])
        .unwrap_or_else(|| ui_bold.clone());

        let hex_tactical = load_any(&[
            win_fonts.join("framd.ttf"),
            win_fonts.join("bahnschrift.ttf"),
            win_fonts.join("ARIALNB.TTF"),
            win_fonts.join("trebucbd.ttf"),
        ])
        .unwrap_or_else(|| ui_bold.clone());

        let hex_modern = load_any(&[
            exe_dir.join("assets\\fonts\\google-sans\\GoogleSans-SemiBold.ttf"),
            proj_dir.join("assets\\fonts\\google-sans\\GoogleSans-SemiBold.ttf"),
            std::path::PathBuf::from("assets\\fonts\\google-sans\\GoogleSans-SemiBold.ttf"),
            win_fonts.join("seguisb.ttf"),
            win_fonts.join("trebucbd.ttf"),
            exe_dir.join("assets\\fonts\\inter\\Inter-Variable.ttf"),
            proj_dir.join("assets\\fonts\\inter\\Inter-Variable.ttf"),
            std::path::PathBuf::from("assets\\fonts\\inter\\Inter-Variable.ttf"),
        ])
        .unwrap_or_else(|| ui_bold.clone());

        let hex_mono = load_any(&[
            win_fonts.join("consolab.ttf"),
            win_fonts.join("CascadiaMono.ttf"),
            win_fonts.join("CascadiaCode.ttf"),
        ])
        .unwrap_or_else(|| ui_bold.clone());

        FontBank {
            ui_bold,
            ui_regular,
            square,
            ds_heavy,
            hex_gothic,
            hex_tactical,
            hex_modern,
            hex_mono,
        }
    })
}

/// Helper: rounded rectangle path for tiny-skia
pub fn rounded_rect_path(x: f32, y: f32, w: f32, h: f32, r: f32) -> Option<tiny_skia::Path> {
    let r = r.min(w * 0.5).min(h * 0.5).max(0.0);
    if r <= 0.5 {
        return Rect::from_xywh(x, y, w, h).map(PathBuilder::from_rect);
    }
    let k = r * 0.5522848;
    let mut pb = PathBuilder::new();
    pb.move_to(x + r, y);
    pb.line_to(x + w - r, y);
    pb.cubic_to(x + w - r + k, y, x + w, y + r - k, x + w, y + r);
    pb.line_to(x + w, y + h - r);
    pb.cubic_to(x + w, y + h - r + k, x + w - r + k, y + h, x + w - r, y + h);
    pb.line_to(x + r, y + h);
    pb.cubic_to(x + r - k, y + h, x, y + h - r + k, x, y + h - r);
    pb.line_to(x, y + r);
    pb.cubic_to(x, y + r - k, x + r - k, y, x + r, y);
    pb.close();
    pb.finish()
}

pub fn fill_round_rect(pm: &mut Pixmap, x: f32, y: f32, w: f32, h: f32, r: f32, rgba: [u8; 4]) {
    if let Some(path) = rounded_rect_path(x, y, w, h, r) {
        let mut paint = Paint::default();
        paint.set_color(Color::from_rgba8(rgba[0], rgba[1], rgba[2], rgba[3]));
        paint.anti_alias = true;
        pm.fill_path(&path, &paint, FillRule::Winding, Transform::identity(), None);
    }
}

pub fn stroke_round_rect(
    pm: &mut Pixmap,
    x: f32,
    y: f32,
    w: f32,
    h: f32,
    r: f32,
    width: f32,
    rgba: [u8; 4],
) {
    if let Some(path) = rounded_rect_path(x, y, w, h, r) {
        let mut paint = Paint::default();
        paint.set_color(Color::from_rgba8(rgba[0], rgba[1], rgba[2], rgba[3]));
        paint.anti_alias = true;
        let stroke = Stroke {
            width,
            ..Default::default()
        };
        pm.stroke_path(&path, &paint, &stroke, Transform::identity(), None);
    }
}

/// Sheer crystal-glass top coat used uniformly across ALL HUD overlays (Winstreak, 1v1 Timer,
/// Pablo Timer, Hex, DS, Map, Teammate Perks) when native GPU optical Liquid Glass is active,
/// letting ~80% of live D3D11 refraction, dispersion, and Kawase blur shine cleanly through.
const OPTICAL_GLASS_TINT: [[u8; 4]; 3] = [
    [36, 42, 52, 42],
    [16, 20, 27, 56],
    [12, 16, 22, 46],
];

/// A translucent material for layered windows; uses the unified sheer crystal coat whenever
/// native D3D11 optical Liquid Glass is active beneath the overlay.
pub fn glass_plate(pm: &mut Pixmap, x: f32, y: f32, w: f32, h: f32, r: f32) {
    let tint = if crate::glass_scene::is_optical_active() {
        OPTICAL_GLASS_TINT
    } else {
        [
            [52, 55, 61, 174],
            [26, 28, 33, 166],
            [20, 22, 27, 184],
        ]
    };
    paint_glass_plate(pm, (x, y, w, h), r, tint);
}

pub fn streak_glass_plate(pm: &mut Pixmap, x: f32, y: f32, w: f32, h: f32, r: f32) {
    let tint = if crate::glass_scene::is_optical_active() {
        OPTICAL_GLASS_TINT
    } else {
        [
            [32, 38, 45, 114],
            [16, 19, 24, 139],
            [14, 17, 21, 126],
        ]
    };
    paint_glass_plate(pm, (x, y, w, h), r, tint);
}

fn paint_glass_plate(pm: &mut Pixmap, (x, y, w, h): (f32, f32, f32, f32), r: f32, tint: [[u8; 4]; 3]) {
    crate::glass_scene::plate(x, y, w, h, r);
    let optical = crate::glass_scene::is_optical_active();
    let Some(path) = rounded_rect_path(x, y, w, h, r) else { return };
    let mut paint = Paint::default();
    let stops = [0.0, 0.36, 1.0].into_iter().zip(tint).map(|(at, [r, g, b, a])| {
        GradientStop::new(at, Color::from_rgba8(r, g, b, a))
    }).collect();
    if let Some(gradient) = LinearGradient::new(
        Point::from_xy(x, y), Point::from_xy(x + w * 0.19, y + h), stops,
        SpreadMode::Pad, Transform::identity(),
    ) {
        paint.shader = gradient;
    } else {
        let [r, g, b, a] = tint[1];
        paint.set_color(Color::from_rgba8(r, g, b, a));
    }
    paint.anti_alias = true;
    pm.fill_path(&path, &paint, FillRule::Winding, Transform::identity(), None);
    let (rim_top, rim_mid, rim_bot) = if optical {
        (165, 26, 94)
    } else {
        (130, 22, 76)
    };
    if let Some(rim) = LinearGradient::new(Point::from_xy(x, y), Point::from_xy(x + w, y + h),
        vec![GradientStop::new(0.0, Color::from_rgba8(255, 255, 255, rim_top)),
             GradientStop::new(0.55, Color::from_rgba8(255, 255, 255, rim_mid)),
             GradientStop::new(1.0, Color::from_rgba8(238, 245, 255, rim_bot))],
        SpreadMode::Pad, Transform::identity()) {
        paint.shader = rim;
        pm.stroke_path(&path, &paint, &Stroke { width: 1.25, ..Default::default() }, Transform::identity(), None);
    }
}

/// Decorates an overlay pixmap for Free Layout Studio mode: adds a crisp status border
/// (emerald = active, coral red = disabled) and a compact bottom-left status badge (`● ВКЛ` / `● НЕ ВКЛ` or `● ON` / `● OFF`).
/// For compact frameless overlays (`height < 78px`), appends a dedicated bottom strip so the
/// studio badge never paints over the overlay's own digits or labels.
pub fn decorate_layout_studio(
    mut pm: Pixmap,
    label: &str,
    enabled: bool,
    glass: bool,
    lang: crate::config::UiLang,
) -> Pixmap {
    if !enabled {
        for px in pm.data_mut().as_chunks_mut::<4>().0 {
            px[0] = ((px[0] as u16 * 184) / 255) as u8;
            px[1] = ((px[1] as u16 * 184) / 255) as u8;
            px[2] = ((px[2] as u16 * 184) / 255) as u8;
            px[3] = ((px[3] as u16 * 196) / 255) as u8;
        }
    }

    let orig_h = pm.height();
    let extra_strip = orig_h < 78;
    if extra_strip {
        if let Some(mut expanded) = Pixmap::new(pm.width(), orig_h + 24) {
            expanded.draw_pixmap(
                0,
                0,
                pm.as_ref(),
                &tiny_skia::PixmapPaint::default(),
                Transform::identity(),
                None,
            );
            pm = expanded;
        }
    }

    let w = pm.width() as f32;
    let h = pm.height() as f32;
    let radius = if glass { 14.0_f32 } else { 9.0_f32 }.min(w * 0.45).min(h * 0.45);
    let border_col = if enabled { [52, 211, 153, 220] } else { [248, 113, 113, 220] };
    stroke_round_rect(&mut pm, 1.0, 1.0, (w - 2.0).max(2.0), (h - 2.0).max(2.0), radius, 1.8, border_col);

    let fb = fonts();
    let status_word = if enabled { lang.t("ВКЛ", "ON") } else { lang.t("НЕ ВКЛ", "OFF") };
    let full_text = format!("{status_word} · {label}");
    let font_px = 11.5_f32;
    let max_pill_w = (w - 14.0).max(22.0);
    let chosen_text = if measure_text(&fb.ui_bold, &full_text, font_px) + 28.0 <= max_pill_w {
        full_text.as_str()
    } else if measure_text(&fb.ui_bold, status_word, font_px) + 26.0 <= max_pill_w {
        status_word
    } else {
        ""
    };
    let text_w = if chosen_text.is_empty() { 0.0 } else { measure_text(&fb.ui_bold, chosen_text, font_px) };
    let pill_h = 20.0_f32.min((h - 8.0).max(14.0));
    let pill_w = if chosen_text.is_empty() {
        pill_h
    } else {
        (text_w + 26.0).min(max_pill_w)
    };
    let px = 7.0_f32;
    let py = if extra_strip {
        (orig_h as f32 + 1.0).min((h - pill_h - 3.0).max(4.0))
    } else {
        (h - pill_h - 6.0).max(4.0)
    };
    fill_round_rect(&mut pm, px, py, pill_w, pill_h, pill_h * 0.5, [17, 18, 20, 232]);
    stroke_round_rect(&mut pm, px, py, pill_w, pill_h, pill_h * 0.5, 1.0, border_col);

    let dot_r = 3.8_f32;
    let dot_cx = if chosen_text.is_empty() { px + pill_w * 0.5 } else { px + 10.5 };
    let dot_cy = py + pill_h * 0.5;
    if let Some(circle) = PathBuilder::from_circle(dot_cx, dot_cy, dot_r) {
        let mut paint = Paint::default();
        let dot_col = if enabled {
            Color::from_rgba8(34, 197, 94, 255)
        } else {
            Color::from_rgba8(239, 68, 68, 255)
        };
        paint.set_color(dot_col);
        paint.anti_alias = true;
        pm.fill_path(&circle, &paint, FillRule::Winding, Transform::identity(), None);
    }

    if !chosen_text.is_empty() {
        let txt_col = if enabled { [230, 252, 242, 255] } else { [254, 226, 226, 255] };
        draw_text(
            &mut pm,
            &fb.ui_bold,
            chosen_text,
            px + 18.0,
            py + (pill_h - font_px) * 0.5 - 1.0,
            (pill_w - 24.0).max(8.0),
            font_px,
            txt_col,
            TextAlign::Left,
            false,
        );
    }
    pm
}

#[derive(Clone, Copy)]
pub enum TextAlign {
    Left,
    Center,
    Right,
}

pub fn measure_text(font: &FontArc, text: &str, px: f32) -> f32 {
    let scaled = font.as_scaled(PxScale::from(px));
    let mut w = 0.0f32;
    let mut prev = None;
    for ch in text.chars() {
        let gid = scaled.glyph_id(ch);
        if let Some(p) = prev {
            w += scaled.kern(p, gid);
        }
        w += scaled.h_advance(gid);
        prev = Some(gid);
    }
    w
}

/// Renders a smooth, borderless local dark stadium/pill scrim using a signed-distance cubic
/// smoothstep feather so frameless white HUD typography stays legible on both dark Midwich
/// and pure white `#FFFFFF` Mount Ormond snow without any rectangular box edge.
pub fn fill_soft_scrim_pill(
    pm: &mut Pixmap,
    x: f32,
    y: f32,
    w: f32,
    h: f32,
    feather: f32,
    max_alpha: u8,
) {
    if w <= 1.0 || h <= 1.0 || max_alpha == 0 {
        return;
    }
    let pw = pm.width() as i32;
    let ph = pm.height() as i32;
    let x0 = (x.floor() as i32).clamp(0, pw);
    let y0 = (y.floor() as i32).clamp(0, ph);
    let x1 = ((x + w).ceil() as i32).clamp(0, pw);
    let y1 = ((y + h).ceil() as i32).clamp(0, ph);
    if x0 >= x1 || y0 >= y1 {
        return;
    }
    let f = feather.clamp(2.0, (w * 0.49).min(h * 0.49).max(2.0));
    let inv_f = 1.0 / f;
    let cx = x + w * 0.5;
    let cy = y + h * 0.5;
    let hx = (w * 0.5 - f).max(0.0);
    let hy = (h * 0.5 - f).max(0.0);
    let max_a = f32::from(max_alpha);
    let data = pm.data_mut();
    let stride = pw as usize;

    for py in y0..y1 {
        let dy = ((py as f32 + 0.5) - cy).abs() - hy;
        let dy_pos = dy.max(0.0);
        if dy_pos >= f {
            continue;
        }
        let dy2 = dy_pos * dy_pos;
        let row_off = py as usize * stride;
        for px in x0..x1 {
            let dx = ((px as f32 + 0.5) - cx).abs() - hx;
            let dx_pos = dx.max(0.0);
            if dx_pos >= f {
                continue;
            }
            let dist = if dx_pos == 0.0 {
                dy_pos
            } else if dy_pos == 0.0 {
                dx_pos
            } else {
                (dx_pos * dx_pos + dy2).sqrt()
            };
            if dist >= f {
                continue;
            }
            let t = 1.0 - dist * inv_f;
            let smooth = t * t * (3.0 - 2.0 * t);
            let a = (smooth * max_a + 0.5) as u32;
            if a == 0 {
                continue;
            }
            let idx = (row_off + px as usize) * 4;
            let inv = 255 - a;
            data[idx] = div255_round(10 * a + u32::from(data[idx]) * inv);
            data[idx + 1] = div255_round(10 * a + u32::from(data[idx + 1]) * inv);
            data[idx + 2] = div255_round(12 * a + u32::from(data[idx + 2]) * inv);
            data[idx + 3] = div255_round(a * 255 + u32::from(data[idx + 3]) * inv);
        }
    }
}

fn fit_text_and_origin<'a>(
    font: &FontArc,
    text: &'a str,
    x: f32,
    y: f32,
    max_w: f32,
    px: f32,
    align: TextAlign,
) -> (std::borrow::Cow<'a, str>, f32, f32) {
    let scaled = font.as_scaled(PxScale::from(px));
    let full_w = measure_text(font, text, px);
    let (fitted, tw): (std::borrow::Cow<'_, str>, f32) = if max_w > 12.0 && full_w > max_w {
        let ell_w = measure_text(font, "...", px);
        let budget = (max_w - ell_w).max(0.0);
        // Single O(N) incremental glyph advance scan (replaces O(N^2) prefix re-measurement).
        let mut cur_w = 0.0f32;
        let mut prev_g = None;
        let mut end = 0usize;
        for (idx, ch) in text.char_indices() {
            let gid = font.glyph_id(ch);
            let kern = prev_g.map_or(0.0, |p| scaled.kern(p, gid));
            let adv = scaled.h_advance(gid);
            if cur_w + kern + adv > budget {
                break;
            }
            cur_w += kern + adv;
            prev_g = Some(gid);
            end = idx + ch.len_utf8();
        }
        let trimmed = text[..end].trim_end();
        let mut s = String::with_capacity(trimmed.len() + 3);
        s.push_str(trimmed);
        s.push_str("...");
        let final_w = measure_text(font, &s, px);
        (std::borrow::Cow::Owned(s), final_w)
    } else {
        (std::borrow::Cow::Borrowed(text), full_w)
    };
    let start_x = match align {
        TextAlign::Left => x,
        TextAlign::Center => x + (max_w - tw) * 0.5,
        TextAlign::Right => x + max_w - tw,
    };
    let baseline = y + scaled.ascent();
    (fitted, start_x, baseline)
}

/// Crisp anti-aliased text rasterizer onto a tiny-skia premultiplied RGBA Pixmap.
/// Automatically ellipsizes (`...`) strings that exceed `max_w` so long names/titles never overflow cards!
pub fn draw_text(
    pm: &mut Pixmap,
    font: &FontArc,
    text: &str,
    x: f32,
    y: f32,
    max_w: f32,
    px: f32,
    rgba: [u8; 4],
    align: TextAlign,
    shadow: bool,
) {
    if text.is_empty() {
        return;
    }
    let (fitted, start_x, baseline) = fit_text_and_origin(font, text, x, y, max_w, px, align);
    if shadow {
        draw_text_raw(pm, font, &fitted, start_x + 1.0, baseline + 1.0, px, [0, 0, 0, 190]);
    }
    draw_text_raw(pm, font, &fitted, start_x, baseline, px, rgba);
}

/// Crisp frameless HUD text with a 1px dark 8-direction halo + subtle drop shadow so light
/// glyphs remain cleanly legible over both dark Midwich and pure white `#FFFFFF` Mount Ormond snow.
#[allow(clippy::too_many_arguments)]
pub fn draw_text_outlined(
    pm: &mut Pixmap,
    font: &FontArc,
    text: &str,
    x: f32,
    y: f32,
    max_w: f32,
    px: f32,
    rgba: [u8; 4],
    outline_rgba: [u8; 4],
    align: TextAlign,
) {
    if text.is_empty() || rgba[3] == 0 {
        return;
    }
    let (fitted, start_x, baseline) = fit_text_and_origin(font, text, x, y, max_w, px, align);
    let o = (px / 18.0).clamp(0.85, 1.45);
    let diag = o * 0.72;
    let out_a = outline_rgba[3];
    if out_a > 0 {
        let shadow_col = [0, 0, 0, ((u16::from(out_a) * 140) / 255) as u8];
        draw_text_raw(pm, font, &fitted, start_x, baseline + o * 1.45, px, shadow_col);

        let diag_col = [
            outline_rgba[0],
            outline_rgba[1],
            outline_rgba[2],
            ((u16::from(out_a) * 185) / 255) as u8,
        ];
        for (dx, dy) in [(-diag, -diag), (diag, -diag), (-diag, diag), (diag, diag)] {
            draw_text_raw(pm, font, &fitted, start_x + dx, baseline + dy, px, diag_col);
        }
        for (dx, dy) in [(-o, 0.0), (o, 0.0), (0.0, -o), (0.0, o)] {
            draw_text_raw(pm, font, &fitted, start_x + dx, baseline + dy, px, outline_rgba);
        }
    }
    draw_text_raw(pm, font, &fitted, start_x, baseline, px, rgba);
}

#[inline(always)]
fn div255_round(v: u32) -> u8 {
    (((v + 128) + ((v + 128) >> 8)) >> 8).min(255) as u8
}

fn draw_text_raw(
    pm: &mut Pixmap,
    font: &FontArc,
    text: &str,
    start_x: f32,
    baseline: f32,
    px: f32,
    rgba: [u8; 4],
) {
    let scaled = font.as_scaled(PxScale::from(px));
    let pw = pm.width() as i32;
    let ph = pm.height() as i32;
    let data = pm.data_mut();
    let mut caret = start_x;
    let mut prev = None;

    let sr = u32::from(rgba[0]);
    let sg = u32::from(rgba[1]);
    let sb = u32::from(rgba[2]);
    let sa_base = f32::from(rgba[3]);

    for ch in text.chars() {
        let gid = scaled.glyph_id(ch);
        if let Some(p) = prev {
            caret += scaled.kern(p, gid);
        }
        let glyph = gid.with_scale_and_position(PxScale::from(px), ab_glyph::point(caret, baseline));
        if let Some(outlined) = font.outline_glyph(glyph) {
            let bb = outlined.px_bounds();
            outlined.draw(|gx, gy, cov| {
                let px_x = bb.min.x as i32 + gx as i32;
                let px_y = bb.min.y as i32 + gy as i32;
                if px_x < 0 || px_y < 0 || px_x >= pw || px_y >= ph {
                    return;
                }
                let a = (cov.clamp(0.0, 1.0) * sa_base + 0.5) as u32;
                if a == 0 {
                    return;
                }
                let idx = ((px_y * pw + px_x) * 4) as usize;
                // Exact integer premultiplied alpha src-over onto tiny-skia RGBA buffer
                let inv = 255 - a;
                data[idx] = div255_round(sr * a + u32::from(data[idx]) * inv);
                data[idx + 1] = div255_round(sg * a + u32::from(data[idx + 1]) * inv);
                data[idx + 2] = div255_round(sb * a + u32::from(data[idx + 2]) * inv);
                data[idx + 3] = div255_round(a * 255 + u32::from(data[idx + 3]) * inv);
            });
        }
        caret += scaled.h_advance(gid);
        prev = Some(gid);
    }
}

