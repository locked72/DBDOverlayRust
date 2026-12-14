use std::collections::HashMap;
use std::sync::{Arc, Mutex, OnceLock};
use std::thread;
use std::time::{Duration, Instant};

use ab_glyph::{Font, FontArc, PxScale, ScaleFont};
use tiny_skia::{
    Color, FillRule, GradientStop, LinearGradient, Paint, PathBuilder, Pixmap, Point,
    Rect, SpreadMode, Stroke, Transform,
};
use windows::core::PCWSTR;
use windows::Win32::Foundation::{CloseHandle, COLORREF, HANDLE, HINSTANCE, HWND, LPARAM, LRESULT, POINT, SIZE, WPARAM};
use windows::Win32::Graphics::Gdi::{
    CreateCompatibleDC, CreateDIBSection, DeleteDC, DeleteObject, GetDC, ReleaseDC, SelectObject,
    AC_SRC_ALPHA, AC_SRC_OVER, BITMAPINFO, BITMAPINFOHEADER, BI_RGB, BLENDFUNCTION, DIB_RGB_COLORS,
    HBITMAP, HDC, HGDIOBJ,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Threading::{CreateEventW, SetEvent};
use windows::Win32::UI::Input::KeyboardAndMouse::ReleaseCapture;
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, GetForegroundWindow,
    GetTopWindow, GetWindow, GetWindowLongPtrW, IsWindowVisible, LoadCursorW,
    MsgWaitForMultipleObjectsEx, PeekMessageW, RegisterClassW, SendMessageW,
    SetWindowDisplayAffinity, SetWindowLongPtrW, SetWindowPos, ShowWindow, TranslateMessage,
    UpdateLayeredWindow, GWL_EXSTYLE, GW_HWNDNEXT, HTCAPTION, HWND_TOPMOST, IDC_ARROW, MSG,
    MWMO_INPUTAVAILABLE, PM_REMOVE, QS_ALLINPUT, SWP_FRAMECHANGED, SWP_NOACTIVATE, SWP_NOMOVE,
    SWP_NOREDRAW, SWP_NOSIZE, SWP_NOZORDER, SWP_SHOWWINDOW, SW_HIDE, SW_SHOWNOACTIVATE, ULW_ALPHA,
    WDA_EXCLUDEFROMCAPTURE, WDA_NONE, WINDOWPOS, WM_DPICHANGED, WM_EXITSIZEMOVE, WM_LBUTTONDOWN,
    WM_MOVING, WM_NCHITTEST, WM_NCLBUTTONDOWN, WM_NCRBUTTONUP, WM_RBUTTONUP, WM_WINDOWPOSCHANGED,
    WM_WINDOWPOSCHANGING, WNDCLASSW, WS_EX_LAYERED, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW,
    WS_EX_TOPMOST, WS_EX_TRANSPARENT, WS_POPUP,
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

        // Share loaded Google Sans bytes with `ui_kit` via `Arc<Vec<u8>>` so the ~6 MB TTF files
        // are read from disk once and never duplicated across egui and tiny-skia font banks.
        let load_shared_or_any = |shared_opt: Option<Arc<Vec<u8>>>, candidates: &[std::path::PathBuf]| -> Option<FontArc> {
            if let Some(arc) = shared_opt {
                if let Ok(f) = FontArc::try_from_vec((*arc).clone()) {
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
        .unwrap_or_else(|| FontArc::try_from_slice(include_bytes!("../assets/fonts/Poppins-Regular.ttf"))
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
pub fn decorate_layout_studio(
    mut pm: Pixmap,
    label: &str,
    enabled: bool,
    glass: bool,
    lang: crate::config::UiLang,
) -> Pixmap {
    let w = pm.width() as f32;
    let h = pm.height() as f32;
    if !enabled {
        for px in pm.data_mut().as_chunks_mut::<4>().0 {
            px[0] = ((px[0] as u16 * 184) / 255) as u8;
            px[1] = ((px[1] as u16 * 184) / 255) as u8;
            px[2] = ((px[2] as u16 * 184) / 255) as u8;
            px[3] = ((px[3] as u16 * 196) / 255) as u8;
        }
    }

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
    let py = (h - pill_h - 6.0).max(4.0);
    fill_round_rect(&mut pm, px, py, pill_w, pill_h, pill_h * 0.5, [12, 15, 21, 228]);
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

    if shadow {
        draw_text_raw(pm, font, &fitted, start_x + 1.0, baseline + 1.0, px, [0, 0, 0, 190]);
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

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum OverlayId {
    Timer,
    ChaseTimer,
    HexTracker,
    Map,
    Ds,
    TeammatePerks,
    Streak,
    Crosshair,
    BloodwebPreview,
}

pub struct OverlayUpdate {
    pub id: OverlayId,
    pub visible: bool,
    pub x: i32,
    pub y: i32,
    pub opacity: u8,
    pub edit_mode: bool,
    pub exclude_from_capture: bool,
    pub pixmap: Option<Arc<Pixmap>>,
    pub surfaces: Vec<crate::glass_scene::Surface>,
}

/// Manages all native Win32 click-through topmost layered overlay windows on a dedicated GUI thread.
/// Actively refreshes HWND_TOPMOST without stealing focus so overlays stay visible over DX12 Fullscreen
/// (Fullscreen Optimizations) and Borderless Fullscreen with zero DWM blur/liquid-glass overhead.
struct OverlayWake(HANDLE);
unsafe impl Send for OverlayWake {}
unsafe impl Sync for OverlayWake {}
impl OverlayWake {
    fn create() -> Option<Self> {
        unsafe { CreateEventW(None, false, false, PCWSTR::null()).ok().map(Self) }
    }
    fn signal(&self) {
        if !self.0.is_invalid() {
            unsafe {
                let _ = SetEvent(self.0);
            }
        }
    }
}
impl Drop for OverlayWake {
    fn drop(&mut self) {
        if !self.0.is_invalid() {
            unsafe {
                let _ = CloseHandle(self.0);
            }
        }
    }
}

pub struct OverlayHost {
    pub optical: Arc<crate::optical_host::OpticalHost>,
    pending: Arc<Mutex<HashMap<OverlayId, OverlayUpdate>>>,
    moved: Arc<Mutex<HashMap<OverlayId, (i32, i32)>>>,
    toggled: Arc<Mutex<Vec<OverlayId>>>,
    error: Arc<Mutex<Option<String>>>,
    wake: Option<Arc<OverlayWake>>,
}

static OVERLAY_EDIT_FLAGS: OnceLock<Mutex<HashMap<isize, (OverlayId, bool)>>> = OnceLock::new();
static OVERLAY_MOVED_CB: OnceLock<Arc<Mutex<HashMap<OverlayId, (i32, i32)>>>> = OnceLock::new();
static OVERLAY_ACTUAL_POS: OnceLock<Mutex<HashMap<OverlayId, (i32, i32)>>> = OnceLock::new();
static OVERLAY_TOGGLED_CB: OnceLock<Arc<Mutex<Vec<OverlayId>>>> = OnceLock::new();

impl OverlayHost {
    pub fn spawn() -> Self {
        let pending = Arc::new(Mutex::new(HashMap::new()));
        let moved = Arc::new(Mutex::new(HashMap::new()));
        let toggled = Arc::new(Mutex::new(Vec::new()));
        let _ = OVERLAY_MOVED_CB.set(moved.clone());
        let _ = OVERLAY_TOGGLED_CB.set(toggled.clone());
        let pending_bg = pending.clone();
        let error = Arc::new(Mutex::new(None));
        let error_bg = error.clone();
        let wake = OverlayWake::create().map(Arc::new);
        let wake_bg = wake.clone();

        let optical: Arc<crate::optical_host::OpticalHost> = Default::default();
        let optical_bg = optical.clone();

        thread::spawn(move || {
            run_overlay_thread(pending_bg, error_bg, optical_bg, wake_bg);
        });

        Self { pending, moved, toggled, error, optical, wake }
    }

    pub fn push(&self, update: OverlayUpdate) {
        if let Ok(mut map) = self.pending.lock() {
            map.insert(update.id, update);
        }
        if let Some(ref wake) = self.wake {
            wake.signal();
        }
    }

    pub fn take_moved(&self) -> Vec<(OverlayId, i32, i32)> {
        if let Ok(mut map) = self.moved.lock() {
            map.drain().map(|(k, (x, y))| (k, x, y)).collect()
        } else {
            Vec::new()
        }
    }

    pub fn take_toggled(&self) -> Vec<OverlayId> {
        if let Ok(mut list) = self.toggled.lock() {
            std::mem::take(&mut *list)
        } else {
            Vec::new()
        }
    }

    pub fn take_error(&self) -> Option<String> {
        self.error.lock().ok()?.take()
    }
}

struct WinSlot {
    hwnd: HWND,
    visible: bool,
    edit_mode: bool,
    exclude_capture: bool,
    x: i32,
    y: i32,
    w: i32,
    h: i32,
    last_opacity: u8,
    last_pixmap: Option<Arc<Pixmap>>,
    // Cached GDI DIB section per overlay window (zero per-frame CreateDIBSection / SelectObject churn!)
    cached_dc: HDC,
    cached_hbm: HBITMAP,
    cached_old_hbm: HGDIOBJ,
    cached_bits: *mut core::ffi::c_void,
    cached_w: i32,
    cached_h: i32,
}

impl WinSlot {
    unsafe fn free_dib(&mut self) {
        if !self.cached_dc.is_invalid() && !self.cached_old_hbm.is_invalid() {
            SelectObject(self.cached_dc, self.cached_old_hbm);
            self.cached_old_hbm = HGDIOBJ::default();
        }
        if !self.cached_hbm.is_invalid() {
            let _ = DeleteObject(self.cached_hbm);
            self.cached_hbm = HBITMAP::default();
        }
        if !self.cached_dc.is_invalid() {
            let _ = DeleteDC(self.cached_dc);
            self.cached_dc = HDC::default();
        }
        self.cached_bits = std::ptr::null_mut();
        self.cached_w = 0;
        self.cached_h = 0;
    }
}

impl Drop for WinSlot {
    fn drop(&mut self) {
        unsafe {
            self.free_dib();
        }
    }
}

unsafe extern "system" fn overlay_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match msg {
        WM_NCHITTEST => {
            let editable = OVERLAY_EDIT_FLAGS
                .get()
                .and_then(|m| m.lock().ok())
                .and_then(|m| m.get(&(hwnd.0 as isize)).map(|x| x.1))
                .unwrap_or(false);
            if editable {
                return LRESULT(HTCAPTION as isize);
            }
            DefWindowProcW(hwnd, msg, wparam, lparam)
        }
        WM_LBUTTONDOWN => {
            let editable = OVERLAY_EDIT_FLAGS
                .get()
                .and_then(|m| m.lock().ok())
                .and_then(|m| m.get(&(hwnd.0 as isize)).map(|x| x.1))
                .unwrap_or(false);
            if editable {
                let _ = ReleaseCapture();
                let _ = SendMessageW(hwnd, WM_NCLBUTTONDOWN, WPARAM(HTCAPTION as usize), LPARAM(0));
                return LRESULT(0);
            }
            DefWindowProcW(hwnd, msg, wparam, lparam)
        }
        WM_NCRBUTTONUP | WM_RBUTTONUP => {
            if let Some((id, true)) = OVERLAY_EDIT_FLAGS
                .get()
                .and_then(|m| m.lock().ok())
                .and_then(|m| m.get(&(hwnd.0 as isize)).copied())
            {
                if let Some(toggled) = OVERLAY_TOGGLED_CB.get() {
                    if let Ok(mut list) = toggled.lock() {
                        list.push(id);
                    }
                }
                return LRESULT(0);
            }
            DefWindowProcW(hwnd, msg, wparam, lparam)
        }
        WM_DPICHANGED => {
            // All overlay positions and pixmaps are computed directly in physical desktop pixels
            // under Per-Monitor V2; ignore OS DPI auto-resize/reposition suggestions when moving
            // across heterogeneous-DPI monitors so crosshairs stay pixel-exact.
            LRESULT(0)
        }
        WM_MOVING => {
            crate::glass_scene::signal_optical_wake();
            DefWindowProcW(hwnd, msg, wparam, lparam)
        }
        WM_WINDOWPOSCHANGING | WM_WINDOWPOSCHANGED => {
            // Only wake the high-priority optical thread when an overlay actually MOVED in Edit Mode;
            // NEVER fire mid-loop on Z-order-only SetWindowPos (which caused optical plane preemption flicker!).
            let wp = if lparam.0 != 0 {
                Some(&*(lparam.0 as *const WINDOWPOS))
            } else {
                None
            };
            let moved = wp.is_some_and(|p| (p.flags.0 & SWP_NOMOVE.0) == 0);
            if moved {
                let editable = OVERLAY_EDIT_FLAGS
                    .get()
                    .and_then(|m| m.lock().ok())
                    .and_then(|m| m.get(&(hwnd.0 as isize)).map(|x| x.1))
                    .unwrap_or(false);
                if editable {
                    crate::glass_scene::signal_optical_wake();
                }
            }
            DefWindowProcW(hwnd, msg, wparam, lparam)
        }
        WM_EXITSIZEMOVE => {
            let mut rc = windows::Win32::Foundation::RECT::default();
            if windows::Win32::UI::WindowsAndMessaging::GetWindowRect(hwnd, &mut rc).is_ok() {
                if let Some(id) = OVERLAY_EDIT_FLAGS
                    .get()
                    .and_then(|m| m.lock().ok())
                    .and_then(|m| m.get(&(hwnd.0 as isize)).map(|x| x.0))
                {
                    if let Some(moved_map) = OVERLAY_MOVED_CB.get() {
                        if let Ok(mut mm) = moved_map.lock() {
                            mm.insert(id, (rc.left, rc.top));
                        }
                    }
                    if let Ok(mut actual) = OVERLAY_ACTUAL_POS.get_or_init(|| Mutex::new(HashMap::new())).lock() {
                        actual.insert(id, (rc.left, rc.top));
                    }
                }
            }
            crate::glass_scene::signal_optical_wake();
            LRESULT(0)
        }
        _ => DefWindowProcW(hwnd, msg, wparam, lparam),
    }
}

fn run_overlay_thread(
    pending: Arc<Mutex<HashMap<OverlayId, OverlayUpdate>>>,
    last_error: Arc<Mutex<Option<String>>>,
    optical: Arc<crate::optical_host::OpticalHost>,
    wake: Option<Arc<OverlayWake>>,
) {
    unsafe {
        let _ = OVERLAY_EDIT_FLAGS.set(Mutex::new(HashMap::new()));
        let hinst: HINSTANCE = GetModuleHandleW(None).unwrap_or_default().into();
        let class_name: Vec<u16> = "DBDOverlaySuiteLayeredClass\0".encode_utf16().collect();
        let wc = WNDCLASSW {
            lpfnWndProc: Some(overlay_wnd_proc),
            hInstance: hinst,
            hCursor: LoadCursorW(None, IDC_ARROW).unwrap_or_default(),
            lpszClassName: PCWSTR(class_name.as_ptr()),
            ..Default::default()
        };
        let _ = RegisterClassW(&wc);

        let all_ids = [
            OverlayId::Timer,
            OverlayId::Map,
            OverlayId::Ds,
            OverlayId::TeammatePerks,
            OverlayId::Streak,
            OverlayId::Crosshair,
            OverlayId::ChaseTimer,
            OverlayId::HexTracker,
            OverlayId::BloodwebPreview,
        ];
        let mut windows_map: HashMap<OverlayId, WinSlot> = HashMap::new();
        for id in all_ids {
            let ex = WS_EX_LAYERED | WS_EX_TRANSPARENT | WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE;
            if let Ok(hwnd) = CreateWindowExW(
                ex,
                PCWSTR(class_name.as_ptr()),
                PCWSTR(class_name.as_ptr()),
                WS_POPUP,
                0,
                0,
                64,
                64,
                None,
                None,
                hinst,
                None,
            ) {
                optical.register_hwnd(id, hwnd.0 as isize);
                if let Some(flags) = OVERLAY_EDIT_FLAGS.get() {
                    if let Ok(mut f) = flags.lock() {
                        f.insert(hwnd.0 as isize, (id, false));
                    }
                }
                windows_map.insert(
                    id,
                    WinSlot {
                        hwnd,
                        visible: false,
                        edit_mode: false,
                        exclude_capture: false,
                        x: 0,
                        y: 0,
                        w: 64,
                        h: 64,
                        last_opacity: 0,
                        last_pixmap: None,
                        cached_dc: HDC::default(),
                        cached_hbm: HBITMAP::default(),
                        cached_old_hbm: HGDIOBJ::default(),
                        cached_bits: std::ptr::null_mut(),
                        cached_w: 0,
                        cached_h: 0,
                    },
                );
            }
        }

        let mut last_z_pulse = Instant::now();
        let mut last_fg = HWND::default();
        let mut msg = MSG::default();

        loop {
            while PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE).as_bool() {
                let _ = TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }

            let updates: Vec<OverlayUpdate> = {
                if let Ok(mut map) = pending.lock() {
                    map.drain().map(|(_, v)| v).collect()
                } else {
                    Vec::new()
                }
            };

            let mut promoted_any = false;
            let mut optical_dirty = false;
            for upd in updates {
                if let Some(slot) = windows_map.get_mut(&upd.id) {
                    if slot.edit_mode != upd.edit_mode {
                        slot.edit_mode = upd.edit_mode;
                        let mut ex = GetWindowLongPtrW(slot.hwnd, GWL_EXSTYLE);
                        if upd.edit_mode {
                            ex &= !(WS_EX_TRANSPARENT.0 as isize);
                        } else {
                            ex |= WS_EX_TRANSPARENT.0 as isize;
                        }
                        SetWindowLongPtrW(slot.hwnd, GWL_EXSTYLE, ex);
                        let _ = SetWindowPos(
                            slot.hwnd,
                            None,
                            0,
                            0,
                            0,
                            0,
                            SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE | SWP_FRAMECHANGED,
                        );
                        if let Some(flags) = OVERLAY_EDIT_FLAGS.get() {
                            if let Ok(mut f) = flags.lock() {
                                f.insert(slot.hwnd.0 as isize, (upd.id, upd.edit_mode));
                            }
                        }
                    }

                    if slot.exclude_capture != upd.exclude_from_capture {
                        let aff = if upd.exclude_from_capture { WDA_EXCLUDEFROMCAPTURE } else { WDA_NONE };
                        match SetWindowDisplayAffinity(slot.hwnd, aff) {
                            Ok(()) => slot.exclude_capture = upd.exclude_from_capture,
                            Err(err) if upd.id != OverlayId::BloodwebPreview => {
                                if let Ok(mut state) = last_error.lock() {
                                    *state = Some(format!("Не удалось изменить видимость в записи ({})", err.code()));
                                }
                            }
                            Err(_) => {}
                        }
                    }

                    // Sync real HWND coordinates after an Edit Mode drag so edge-clamping back
                    // to the pre-drag position is NEVER skipped as `unchanged`!
                    if let Some(actual_pos) = OVERLAY_ACTUAL_POS
                        .get()
                        .and_then(|m| m.lock().ok())
                        .and_then(|mut m| m.remove(&upd.id))
                    {
                        slot.x = actual_pos.0;
                        slot.y = actual_pos.1;
                    }

                    if !upd.visible {
                        if slot.visible {
                            let _ = ShowWindow(slot.hwnd, SW_HIDE);
                            slot.visible = false;
                        }
                        // Reclaim large GDI DIB / RGBA buffers (e.g. 8-33 MB BloodwebPreview / Map) on hide.
                        if (slot.cached_w as i64) * (slot.cached_h as i64) >= 256 * 256 {
                            slot.free_dib();
                            slot.last_pixmap = None;
                        }
                        if optical.record(upd.id, &[], 0, 0, false) {
                            optical_dirty = true;
                        }
                        continue;
                    }

                    // Prevent post-drag snap-back flicker: if the user just dragged this window and
                    // the engine hasn't consumed `moved` yet, honor the freshly dropped (x, y)!
                    let (eff_x, eff_y) = OVERLAY_MOVED_CB
                        .get()
                        .and_then(|m| m.lock().ok())
                        .and_then(|m| m.get(&upd.id).copied())
                        .unwrap_or((upd.x, upd.y));

                    if let Some(pm) = upd.pixmap {
                        let nw = pm.width() as i32;
                        let nh = pm.height() as i32;
                        let pixels_same = slot.cached_w == nw
                            && slot.cached_h == nh
                            && !slot.cached_bits.is_null()
                            && slot.last_pixmap.as_ref().is_some_and(|prev| {
                                Arc::ptr_eq(prev, &pm) || prev.data() == pm.data()
                            });
                        let unchanged = slot.visible
                            && pixels_same
                            && slot.x == eff_x
                            && slot.y == eff_y
                            && slot.w == nw
                            && slot.h == nh
                            && slot.last_opacity == upd.opacity;
                        if !unchanged {
                            if slot.visible && pixels_same && slot.last_opacity == upd.opacity {
                                // Position-only move: SetWindowPos avoids UpdateLayeredWindow overhead.
                                let _ = SetWindowPos(
                                    slot.hwnd,
                                    HWND::default(),
                                    eff_x,
                                    eff_y,
                                    0,
                                    0,
                                    SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE,
                                );
                            } else if let Err(err) = push_pixmap_to_layered_window(
                                slot,
                                &pm,
                                eff_x,
                                eff_y,
                                upd.opacity,
                                !pixels_same,
                            ) {
                                if let Ok(mut state) = last_error.lock() {
                                    *state = Some(format!("Ошибка отрисовки оверлея ({})", err.code()));
                                }
                                continue;
                            }
                            slot.x = eff_x;
                            slot.y = eff_y;
                            slot.w = nw;
                            slot.h = nh;
                            slot.last_opacity = upd.opacity;
                            slot.last_pixmap = Some(pm);
                        }
                    }

                    if !slot.visible {
                        let _ = ShowWindow(slot.hwnd, SW_SHOWNOACTIVATE);
                        let _ = SetWindowPos(
                            slot.hwnd,
                            HWND_TOPMOST,
                            0,
                            0,
                            0,
                            0,
                            SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_SHOWWINDOW,
                        );
                        slot.visible = true;
                        promoted_any = true;
                    }
                    // Record optical glass surfaces AFTER the layered window is actually drawn & shown,
                    // so the glass plane NEVER flashes on screen 1 frame before the overlay text/icons!
                    if optical.record(upd.id, &upd.surfaces, eff_x, eff_y, true) {
                        optical_dirty = true;
                    }
                }
            }

            let any_visible = windows_map.values().any(|s| s.visible);
            let cur_fg = GetForegroundWindow();
            let fg_switched = !cur_fg.0.is_null() && cur_fg != last_fg;
            if !cur_fg.0.is_null() {
                last_fg = cur_fg;
            }

            // Re-assert HWND_TOPMOST ONLY when an overlay genuinely lost WS_EX_TOPMOST / visibility,
            // or when the foreground app (e.g. ReShade/DX12 swapchain) or optical plane actually slipped
            // ABOVE any of our visible overlays! (Never compares against invisible Windows Shell bands!)
            if any_visible && (fg_switched || last_z_pulse.elapsed() >= Duration::from_millis(1500)) {
                last_z_pulse = Instant::now();
                let visible_count = windows_map.values().filter(|s| s.visible).count();
                let plane_raw = optical.plane_hwnd();
                let plane_hwnd = HWND(plane_raw as *mut _);
                let cur_fg_is_ours = cur_fg.0.is_null()
                    || cur_fg == plane_hwnd
                    || windows_map.values().any(|s| s.hwnd == cur_fg);
                let plane_visible = plane_raw != 0 && IsWindowVisible(plane_hwnd).as_bool();
                if fg_switched && plane_raw != 0 {
                    // Always re-verify optical plane Z-order on focus switches (e.g. clicking into
                    // fullscreen DBD can elevate the game strictly between our overlays and the glass plane!).
                    optical_dirty = true;
                }
                let mut need_promote = false;
                for slot in windows_map.values() {
                    if slot.visible {
                        let lost_topmost = (GetWindowLongPtrW(slot.hwnd, GWL_EXSTYLE) as u32 & WS_EX_TOPMOST.0) == 0;
                        if lost_topmost || !IsWindowVisible(slot.hwnd).as_bool() {
                            need_promote = true;
                            break;
                        }
                    }
                }
                if !need_promote {
                    let mut seen_ours = 0usize;
                    if let Ok(mut cur) = GetTopWindow(None) {
                        for _ in 0..256 {
                            if windows_map.values().any(|s| s.visible && s.hwnd == cur) {
                                seen_ours += 1;
                                if seen_ours >= visible_count && (!plane_visible || cur_fg_is_ours) {
                                    break;
                                }
                            } else if plane_raw != 0 && cur == plane_hwnd {
                                if seen_ours < visible_count {
                                    // Optical glass plane slipped ABOVE at least one visible overlay!
                                    need_promote = true;
                                }
                                // Either plane slipped above overlays, or all overlays are above plane
                                // and plane sits cleanly above `cur_fg` -> done walking!
                                break;
                            } else if !cur_fg_is_ours && cur == cur_fg {
                                if seen_ours < visible_count {
                                    // Foreground app slipped ABOVE at least one visible overlay!
                                    need_promote = true;
                                } else if plane_visible {
                                    // Foreground app (e.g. fullscreen DBD) slipped strictly between our overlays
                                    // and the optical Liquid Glass plane -> wake optical Z-sync immediately!
                                    optical_dirty = true;
                                }
                                break;
                            }
                            let Ok(next) = GetWindow(cur, GW_HWNDNEXT) else {
                                break;
                            };
                            cur = next;
                        }
                    }
                }
                if need_promote {
                    for id in all_ids {
                        if let Some(slot) = windows_map.get(&id) {
                            if slot.visible {
                                if !IsWindowVisible(slot.hwnd).as_bool() {
                                    let _ = ShowWindow(slot.hwnd, SW_SHOWNOACTIVATE);
                                }
                                let _ = SetWindowPos(
                                    slot.hwnd,
                                    HWND_TOPMOST,
                                    0,
                                    0,
                                    0,
                                    0,
                                    SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_NOREDRAW,
                                );
                                promoted_any = true;
                            }
                        }
                    }
                }
            }

            let all_visible_excluded = windows_map
                .values()
                .filter(|slot| slot.visible)
                .all(|slot| slot.exclude_capture);
            optical.set_overlays_excluded_confirmed(all_visible_excluded);

            if promoted_any || optical_dirty {
                optical.signal_z_sync();
            }

            if let Some(ref w) = wake {
                let handles = [w.0];
                let timeout_ms = if any_visible { 300 } else { 2000 };
                let _ = MsgWaitForMultipleObjectsEx(Some(&handles), timeout_ms, QS_ALLINPUT, MWMO_INPUTAVAILABLE);
            } else {
                thread::sleep(Duration::from_millis(if any_visible { 16 } else { 50 }));
            }
        }

        #[allow(unreachable_code)]
        for slot in windows_map.values_mut() {
            slot.free_dib();
            let _ = DestroyWindow(slot.hwnd);
        }
    }
}

unsafe fn push_pixmap_to_layered_window(
    slot: &mut WinSlot,
    pm: &Pixmap,
    x: i32,
    y: i32,
    opacity: u8,
    mut write_pixels: bool,
) -> windows::core::Result<()> {
    let w = pm.width() as i32;
    let h = pm.height() as i32;
    if w <= 0 || h <= 0 {
        return Ok(());
    }

    let hdc_screen = GetDC(HWND(std::ptr::null_mut()));
    if hdc_screen.is_invalid() {
        return Err(windows::core::Error::from_win32());
    }

    if slot.cached_w != w || slot.cached_h != h || slot.cached_dc.is_invalid() || slot.cached_hbm.is_invalid() || slot.cached_bits.is_null() {
        slot.free_dib();
        write_pixels = true;
        let hdc_mem = CreateCompatibleDC(hdc_screen);
        if !hdc_mem.is_invalid() {
            let mut bi = BITMAPINFO::default();
            bi.bmiHeader.biSize = std::mem::size_of::<BITMAPINFOHEADER>() as u32;
            bi.bmiHeader.biWidth = w;
            bi.bmiHeader.biHeight = -h; // top-down DIB
            bi.bmiHeader.biPlanes = 1;
            bi.bmiHeader.biBitCount = 32;
            bi.bmiHeader.biCompression = BI_RGB.0;
            let mut bits_ptr: *mut core::ffi::c_void = std::ptr::null_mut();
            if let Ok(hbm) = CreateDIBSection(hdc_mem, &bi, DIB_RGB_COLORS, &mut bits_ptr, None, 0) {
                if !bits_ptr.is_null() {
                    let old_hbm = SelectObject(hdc_mem, hbm);
                    slot.cached_dc = hdc_mem;
                    slot.cached_hbm = hbm;
                    slot.cached_old_hbm = old_hbm;
                    slot.cached_bits = bits_ptr;
                    slot.cached_w = w;
                    slot.cached_h = h;
                } else {
                    let _ = DeleteObject(hbm);
                    let _ = DeleteDC(hdc_mem);
                }
            } else {
                let _ = DeleteDC(hdc_mem);
            }
        }
    }

    let result = if !slot.cached_dc.is_invalid() && !slot.cached_hbm.is_invalid() && !slot.cached_bits.is_null() {
        if write_pixels {
            // tiny-skia stores premultiplied RGBA; Win32 UpdateLayeredWindow expects premultiplied BGRA.
            // 32-bit word swizzle swaps R and B in-place so LLVM auto-vectorizes cleanly.
            let src = pm.data();
            let dst = std::slice::from_raw_parts_mut(slot.cached_bits as *mut u32, (w * h) as usize);
            for (s, d) in src.chunks_exact(4).zip(dst.iter_mut()) {
                let rgba = u32::from_le_bytes([s[0], s[1], s[2], s[3]]);
                *d = (rgba & 0xFF00_FF00) | ((rgba & 0x00FF_0000) >> 16) | ((rgba & 0x0000_00FF) << 16);
            }
        }
        let pt_dst = POINT { x, y };
        let sz = SIZE { cx: w, cy: h };
        let pt_src = POINT { x: 0, y: 0 };
        let blend = BLENDFUNCTION {
            BlendOp: AC_SRC_OVER as u8,
            BlendFlags: 0,
            SourceConstantAlpha: opacity,
            AlphaFormat: AC_SRC_ALPHA as u8,
        };
        UpdateLayeredWindow(
            slot.hwnd,
            hdc_screen,
            Some(&pt_dst),
            Some(&sz),
            slot.cached_dc,
            Some(&pt_src),
            COLORREF(0),
            Some(&blend),
            ULW_ALPHA,
        )
    } else {
        Err(windows::core::Error::from_win32())
    };
    ReleaseDC(HWND(std::ptr::null_mut()), hdc_screen);
    result
}
