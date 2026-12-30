use std::cell::RefCell;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
#[cfg(test)]
use std::sync::atomic::AtomicIsize;
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use image::RgbaImage;
use tiny_skia::{Color, Paint, PathBuilder, Pixmap, Stroke, Transform};
use windows::core::PCWSTR;
use windows::Win32::Foundation::{
    CloseHandle, COLORREF, HANDLE, HINSTANCE, HWND, LPARAM, LRESULT, POINT, SIZE, WPARAM,
};
use windows::Win32::Graphics::Gdi::{AC_SRC_ALPHA, AC_SRC_OVER, BLENDFUNCTION};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Threading::{CreateEventW, SetEvent};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetAsyncKeyState, VK_CONTROL, VK_ESCAPE, VK_MENU, VK_SHIFT, VK_SPACE,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, GetForegroundWindow,
    GetWindowLongPtrW, GetWindowThreadProcessId, LoadCursorW, MsgWaitForMultipleObjectsEx,
    PeekMessageW, RegisterClassW, SetCursor, SetWindowDisplayAffinity, SetWindowLongPtrW,
    SetWindowPos, ShowWindow, TranslateMessage, UpdateLayeredWindow, GWLP_USERDATA, HWND_TOPMOST,
    IDC_ARROW, IDC_CROSS, IDC_HAND, MA_NOACTIVATE, MSG, MWMO_INPUTAVAILABLE, PM_REMOVE,
    QS_ALLINPUT, SC_KEYMENU, SWP_NOACTIVATE, SWP_SHOWWINDOW, SW_HIDE, SW_SHOWNOACTIVATE, ULW_ALPHA,
    WA_INACTIVE, WDA_EXCLUDEFROMCAPTURE, WDA_NONE, WM_ACTIVATE, WM_CHAR, WM_KEYDOWN, WM_KEYUP,
    WM_LBUTTONDOWN, WM_MBUTTONDOWN, WM_MBUTTONUP, WM_MOUSEACTIVATE, WM_MOUSEMOVE, WM_MOUSEWHEEL,
    WM_RBUTTONDOWN, WM_SETCURSOR, WM_SYSCHAR, WM_SYSCOMMAND, WM_SYSKEYDOWN, WM_SYSKEYUP,
    WM_XBUTTONDOWN, WM_XBUTTONUP, WNDCLASSW, WS_EX_LAYERED, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW,
    WS_EX_TOPMOST, WS_POPUP,
};

use crate::config::{UiLang, UiTheme};
use crate::input::KeyCombo;
use crate::overlay::{
    draw_text, fill_round_rect, fonts, glass_plate, measure_text, stroke_round_rect, TextAlign,
};
use crate::swf::{rotated_to_canonical, ActivePinView, SwfMapPinKind};

use super::pins_render::{
    draw_diagram_mismatch_badge, draw_map_pins, draw_pin_icon, fill_circle, hit_test_own_pin,
    stroke_circle,
};
use super::render::{apply_transparent_cutout, LoadedMapImage};

#[derive(Clone)]
pub struct TacticalMapState {
    pub theme: UiTheme,
    pub lang: UiLang,
    pub map_title: String,
    pub map_image: Option<LoadedMapImage>,
    pub map_frame: usize,
    pub rotation: i32,
    pub transparent_style: bool,
    pub height_pct: i32,
    pub opacity_pct: i32,
    pub hold_mode: bool,
    pub pin_ttl_sec: u16,
    pub pin_permanent: bool,
    pub close_on_place: bool,
    pub clear_on_open: bool,
    pub opened_from_preview: bool,
    pub hotkey_label: String,
    pub hotkey_combo: Option<KeyCombo>,
    pub selected_kind: SwfMapPinKind,
    pub pins: Vec<ActivePinView>,
    pub own_pin_count: usize,
    pub incompatible_pin_count: usize,
    pub party_legend: Vec<(String, [u8; 3])>,
    pub target_bounds: (i32, i32, i32, i32),
    pub opened_over_dbd: bool,
    pub exclude_from_capture: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub enum TacticalMapAction {
    PlacePin {
        kind: SwfMapPinKind,
        x: f32,
        y: f32,
        from_preview: bool,
    },
    RemovePin {
        pin_id: String,
        from_preview: bool,
    },
    ClearOwnPins {
        from_preview: bool,
    },
    SelectKind(SwfMapPinKind),
    SetPermanent(bool),
    SetCloseOnPlace(bool),
    SetClearOnOpen(bool),
    Closed,
}

#[derive(Debug, Clone)]
pub(crate) struct TacticalMapLayout {
    pub win_x: i32,
    pub win_y: i32,
    pub win_w: u32,
    pub win_h: u32,
    pub ui_scale: f32,
    pub header_h: f32,
    pub footer_h: f32,
    pub ctrl_row_h: f32,
    pub ctrl_font_px: f32,
    pub ctrl_compact: bool,
    pub pills_icons_only: bool,
    pub map_rect: (f32, f32, f32, f32),
    pub kind_pills: [(SwfMapPinKind, (f32, f32, f32, f32)); 7],
    pub duration_group_rect: (f32, f32, f32, f32),
    pub temp_mode_rect: (f32, f32, f32, f32),
    pub perm_mode_rect: (f32, f32, f32, f32),
    pub close_on_place_rect: (f32, f32, f32, f32),
    pub clear_on_open_rect: (f32, f32, f32, f32),
    pub clear_btn_rect: (f32, f32, f32, f32),
    pub close_btn_rect: (f32, f32, f32, f32),
}

#[inline]
fn point_in_rect(x: f32, y: f32, r: (f32, f32, f32, f32)) -> bool {
    x >= r.0 && x <= r.0 + r.2 && y >= r.1 && y <= r.1 + r.3
}

fn tactical_control_labels(
    lang: UiLang,
    ttl_sec: u16,
    own_pin_count: usize,
    compact: bool,
) -> (String, &'static str, &'static str, &'static str, String) {
    let clamped_ttl = ttl_sec.clamp(
        crate::swf::MIN_MAP_PIN_TTL_SEC,
        crate::swf::MAX_MAP_PIN_TTL_SEC,
    );
    let temp_lbl = if compact {
        if lang.is_en() {
            format!("{clamped_ttl}s")
        } else {
            format!("{clamped_ttl}с")
        }
    } else if lang.is_en() {
        format!("Temp ({clamped_ttl}s)")
    } else {
        format!("Временная ({clamped_ttl}с)")
    };
    let perm_lbl = if compact {
        lang.t("Навсегда", "Perm")
    } else {
        lang.t("Навсегда", "Permanent")
    };
    let auto_close_lbl = if compact {
        lang.t("Автозакр.", "Auto-close")
    } else {
        lang.t("Автозакрытие", "Auto-close")
    };
    let clear_open_lbl = if compact {
        lang.t("Автосброс", "Auto-clear")
    } else {
        lang.t("Сброс при открытии", "Clear on open")
    };
    let clear_lbl = if own_pin_count > 0 {
        if compact {
            format!("{} ({own_pin_count})", lang.t("Очистить", "Clear"))
        } else {
            format!("{} ({own_pin_count})", lang.t("Очистить свои", "Clear mine"))
        }
    } else if compact {
        lang.t("Очистить", "Clear").to_string()
    } else {
        lang.t("Очистить свои", "Clear mine").to_string()
    };
    (temp_lbl, perm_lbl, auto_close_lbl, clear_open_lbl, clear_lbl)
}

/// Computes the centered interactive map window & toolbar geometry (~80% screen height by default)
/// with resolution-aware UI scaling so marker pills & bottom controls stay large and crisp on
/// 1080p, 1440p, and 4K displays without ever overlapping on smaller windows.
fn compute_tactical_layout(
    target_bounds: (i32, i32, i32, i32),
    height_pct: i32,
    img_aspect: f32,
    own_pin_count: usize,
    pin_ttl_sec: u16,
    lang: UiLang,
) -> TacticalMapLayout {
    let (gx, gy, gw_raw, gh_raw) = target_bounds;
    let gw = gw_raw.max(640);
    let gh = gh_raw.max(400);
    let pct = height_pct.clamp(50, 95);

    let win_h = ((gh * pct) / 100).clamp(340, (gh - 16).max(340)) as u32;
    let ui_scale = ((gh as f32 / 1080.0).min(win_h as f32 / 640.0)).clamp(0.88, 1.85);

    let header_h = (60.0 * ui_scale).round();
    let ctrl_row_h = (46.0 * ui_scale).round();
    let hint_row_h = (34.0 * ui_scale).round();
    let footer_h = ctrl_row_h + hint_row_h;
    let pad = (10.0 * ui_scale).round();

    let avail_map_h = (win_h as f32 - header_h - footer_h - pad * 2.0).max(160.0);
    let max_win_w = ((gw * 92) / 100).clamp(580, (gw - 16).max(580)) as f32;
    let avail_map_w = (max_win_w - pad * 2.0).max(240.0);

    let aspect = if img_aspect.is_finite() && img_aspect > 0.1 {
        img_aspect.clamp(0.4, 2.5)
    } else {
        1.0
    };
    let mut map_h = avail_map_h;
    let mut map_w = map_h * aspect;
    if map_w > avail_map_w {
        map_w = avail_map_w;
        map_h = (map_w / aspect).min(avail_map_h);
    }

    let min_toolbar_w = (760.0 * ui_scale).round();
    let win_w = (map_w + pad * 2.0)
        .max(min_toolbar_w)
        .min(max_win_w)
        .round() as u32;
    let map_x = ((win_w as f32 - map_w) * 0.5).floor();
    let map_y = header_h + pad + ((avail_map_h - map_h) * 0.5).floor();
    let map_rect = (map_x, map_y, map_w.round().max(64.0), map_h.round().max(64.0));

    let win_x = gx + (gw - win_w as i32) / 2;
    let win_y = gy + (gh - win_h as i32) / 2;

    // Top bar: large Close `×` on the far right + 7 roomy marker-type selector pills
    let close_size = (38.0 * ui_scale).round();
    let close_y = ((header_h - close_size) * 0.5).round();
    let close_btn_rect = (win_w as f32 - pad - close_size, close_y, close_size, close_size);

    let fb = fonts();
    let right_limit = close_btn_rect.0 - (10.0 * ui_scale).round();
    let left_start = pad;
    let pills_avail = (right_limit - left_start).max(260.0);
    let gap = (6.0 * ui_scale).round();
    let pill_h = (40.0 * ui_scale).round();
    let pill_y = ((header_h - pill_h) * 0.5).round();
    let pill_font = 13.8 * ui_scale;

    let mut desired_widths = [0.0_f32; 7];
    let mut sum_w = 0.0_f32;
    for (i, kind) in SwfMapPinKind::ALL.iter().enumerate() {
        let tw = measure_text(&fb.ui_bold, kind.short_label(lang), pill_font);
        let w = ((44.0 * ui_scale) + tw + (14.0 * ui_scale))
            .clamp(72.0 * ui_scale, 138.0 * ui_scale);
        desired_widths[i] = w;
        sum_w += w;
    }
    let total_gaps = gap * 6.0;
    let compact_icons_only = sum_w + total_gaps > pills_avail + 42.0 * ui_scale;
    let pill_widths: [f32; 7] = if compact_icons_only {
        let each = ((pills_avail - total_gaps) / 7.0).clamp(36.0 * ui_scale, 76.0 * ui_scale);
        [each; 7]
    } else {
        let scale = ((pills_avail - total_gaps) / sum_w.max(1.0)).min(1.0);
        let mut arr = [0.0_f32; 7];
        for i in 0..7 {
            arr[i] = (desired_widths[i] * scale).floor().max(44.0 * ui_scale);
        }
        arr
    };
    let pills_total_w: f32 = pill_widths.iter().sum::<f32>() + total_gaps;
    let mut px = left_start + ((pills_avail - pills_total_w) * 0.5).max(0.0).floor();
    let mut kind_pills = [(SwfMapPinKind::Killer, (0.0, 0.0, 0.0, 0.0)); 7];
    for (i, kind) in SwfMapPinKind::ALL.iter().enumerate() {
        let pw = pill_widths[i];
        kind_pills[i] = (*kind, (px, pill_y, pw, pill_h));
        px += pw + gap;
    }

    // Bottom Dock Row 1: Temp/Permanent switch | Auto-close | Clear-on-open | Always-visible Clear mine
    let footer_top = win_h as f32 - footer_h;
    let btn_h = (34.0 * ui_scale).round();
    let btn_y = (footer_top + (ctrl_row_h - btn_h) * 0.5).round();
    let ctrl_avail = (win_w as f32 - pad * 2.0).max(300.0);
    let ctrl_gap = (8.0 * ui_scale).round();
    let seg_pad = (3.0 * ui_scale).round();
    let seg_inner_h = (btn_h - seg_pad * 2.0).max(20.0);

    let measure_row = |font_px: f32, compact: bool| -> (f32, f32, f32, f32, f32) {
        let (temp_l, perm_l, close_l, clear_open_l, clear_l) =
            tactical_control_labels(lang, pin_ttl_sec, own_pin_count, compact);
        let pad_seg_x = (18.0 * ui_scale).max(12.0);
        let pad_tog_x = (28.0 * ui_scale).max(20.0);
        let pad_clr_x = (22.0 * ui_scale).max(14.0);
        let w_temp = (measure_text(&fb.ui_bold, &temp_l, font_px) + pad_seg_x).ceil();
        let w_perm = (measure_text(&fb.ui_bold, perm_l, font_px) + pad_seg_x).ceil();
        let w_close = (measure_text(&fb.ui_bold, close_l, font_px) + pad_tog_x).ceil();
        let w_clear_open = (measure_text(&fb.ui_bold, clear_open_l, font_px) + pad_tog_x).ceil();
        let w_clear = (measure_text(&fb.ui_bold, &clear_l, font_px) + pad_clr_x).ceil();
        (w_temp, w_perm, w_close, w_clear_open, w_clear)
    };

    let base_ctrl_font = 13.0 * ui_scale;
    let mut ctrl_compact = false;
    let mut ctrl_font_px = base_ctrl_font;
    let (mut w_temp, mut w_perm, mut w_close, mut w_clear_open, mut w_clear) =
        measure_row(ctrl_font_px, false);
    let total_needed = |wt: f32, wp: f32, wc: f32, wco: f32, wcl: f32| {
        (wt + wp + seg_pad * 3.0) + wc + wco + wcl + ctrl_gap * 3.0
    };
    if total_needed(w_temp, w_perm, w_close, w_clear_open, w_clear) > ctrl_avail {
        ctrl_compact = true;
        (w_temp, w_perm, w_close, w_clear_open, w_clear) = measure_row(ctrl_font_px, true);
    }
    let needed_now = total_needed(w_temp, w_perm, w_close, w_clear_open, w_clear);
    if needed_now > ctrl_avail {
        let ratio = (ctrl_avail / needed_now.max(1.0)).clamp(0.72, 1.0);
        ctrl_font_px = (base_ctrl_font * ratio).max(10.0);
        let (wt, wp, wc, wco, wcl) = measure_row(ctrl_font_px, ctrl_compact);
        let sum_only = (wt + wp + wc + wco + wcl).max(1.0);
        let budget = (ctrl_avail - seg_pad * 3.0 - ctrl_gap * 3.0).max(200.0);
        let fit = (budget / sum_only).min(1.0);
        w_temp = (wt * fit).floor().max(42.0);
        w_perm = (wp * fit).floor().max(48.0);
        w_close = (wc * fit).floor().max(64.0);
        w_clear_open = (wco * fit).floor().max(64.0);
        w_clear = (wcl * fit).floor().max(64.0);
    }

    let dur_w = w_temp + w_perm + seg_pad * 3.0;
    let duration_group_rect = (pad, btn_y, dur_w, btn_h);
    let temp_mode_rect = (pad + seg_pad, btn_y + seg_pad, w_temp, seg_inner_h);
    let perm_mode_rect = (
        temp_mode_rect.0 + w_temp + seg_pad,
        btn_y + seg_pad,
        w_perm,
        seg_inner_h,
    );
    let close_on_place_rect = (
        duration_group_rect.0 + duration_group_rect.2 + ctrl_gap,
        btn_y,
        w_close,
        btn_h,
    );
    let clear_on_open_rect = (
        close_on_place_rect.0 + close_on_place_rect.2 + ctrl_gap,
        btn_y,
        w_clear_open,
        btn_h,
    );
    let clear_x = (win_w as f32 - pad - w_clear)
        .max(clear_on_open_rect.0 + clear_on_open_rect.2 + ctrl_gap);
    let clear_w = (win_w as f32 - pad - clear_x).max(48.0);
    let clear_btn_rect = (clear_x, btn_y, clear_w, btn_h);

    TacticalMapLayout {
        win_x,
        win_y,
        win_w,
        win_h,
        ui_scale,
        header_h,
        footer_h,
        ctrl_row_h,
        ctrl_font_px,
        ctrl_compact,
        pills_icons_only: compact_icons_only,
        map_rect,
        kind_pills,
        duration_group_rect,
        temp_mode_rect,
        perm_mode_rect,
        close_on_place_rect,
        clear_on_open_rect,
        clear_btn_rect,
        close_btn_rect,
    }
}

#[derive(PartialEq, Eq)]
struct BaseMapCacheKey {
    file_path: String,
    md5: Option<String>,
    frame: usize,
    rotation: i32,
    transparent_style: bool,
    dw: u32,
    dh: u32,
}

#[derive(Default)]
struct BaseMapCache {
    key: Option<BaseMapCacheKey>,
    rgba: Option<RgbaImage>,
}

impl BaseMapCache {
    fn get_or_build(
        &mut self,
        loaded: &LoadedMapImage,
        frame: usize,
        rotation: i32,
        transparent_style: bool,
        dw: u32,
        dh: u32,
    ) -> &RgbaImage {
        let key = BaseMapCacheKey {
            file_path: loaded.file_path.clone(),
            md5: loaded.md5.clone(),
            frame,
            rotation,
            transparent_style,
            dw,
            dh,
        };
        if self.key.as_ref() != Some(&key) || self.rgba.is_none() {
            let src = loaded.picture.frame(frame);
            let swapped = matches!(rotation, 90 | 270);
            let (pre_w, pre_h) = if swapped { (dh, dw) } else { (dw, dh) };
            let resized = image::imageops::resize(
                src,
                pre_w.max(1),
                pre_h.max(1),
                image::imageops::FilterType::Triangle,
            );
            let mut oriented = match rotation {
                90 => image::imageops::rotate90(&resized),
                180 => image::imageops::rotate180(&resized),
                270 => image::imageops::rotate270(&resized),
                _ => resized,
            };
            if transparent_style {
                apply_transparent_cutout(&mut oriented);
            }
            self.key = Some(key);
            self.rgba = Some(oriented);
        }
        self.rgba.as_ref().expect("base map cached")
    }
}

fn draw_preview_blueprint(
    pm: &mut Pixmap,
    map_rect: (f32, f32, f32, f32),
    rotation: i32,
    theme: UiTheme,
    lang: UiLang,
    opened_from_preview: bool,
) {
    let (mx, my, mw, mh) = map_rect;
    let bg = if theme.is_quiet() {
        [20, 21, 24, 232]
    } else if theme.is_glass() {
        [18, 22, 30, 206]
    } else {
        [18, 22, 30, 236]
    };
    let border = if theme.is_quiet() {
        [230, 232, 236, 40]
    } else {
        [120, 148, 196, 62]
    };
    fill_round_rect(pm, mx, my, mw, mh, 10.0, bg);
    stroke_round_rect(pm, mx, my, mw, mh, 10.0, 1.2, border);

    // Crisp tactical blueprint grid (8x8 sectors)
    let grid_col = if theme.is_quiet() {
        Color::from_rgba8(230, 232, 236, 16)
    } else {
        Color::from_rgba8(168, 199, 250, 20)
    };
    let mut paint = Paint::default();
    paint.set_color(grid_col);
    paint.anti_alias = true;
    let stroke = Stroke {
        width: 1.0,
        ..Default::default()
    };
    for i in 1..8 {
        let t = i as f32 / 8.0;
        let x = mx + mw * t;
        let y = my + mh * t;
        let mut pb = PathBuilder::new();
        pb.move_to(x, my + 8.0);
        pb.line_to(x, my + mh - 8.0);
        if let Some(p) = pb.finish() {
            pm.stroke_path(&p, &paint, &stroke, Transform::identity(), None);
        }
        let mut pb2 = PathBuilder::new();
        pb2.move_to(mx + 8.0, y);
        pb2.line_to(mx + mw - 8.0, y);
        if let Some(p) = pb2.finish() {
            pm.stroke_path(&p, &paint, &stroke, Transform::identity(), None);
        }
    }

    // Stylized central shack / main building landmarks so preview immediately feels like a map
    let shack_w = mw * 0.14;
    let shack_h = mh * 0.14;
    let (su, sv) = crate::swf::canonical_to_rotated(0.24, 0.24, rotation);
    let sx = mx + su * mw - shack_w * 0.5;
    let sy = my + sv * mh - shack_h * 0.5;
    fill_round_rect(pm, sx, sy, shack_w, shack_h, 4.0, [255, 255, 255, 14]);
    stroke_round_rect(pm, sx, sy, shack_w, shack_h, 4.0, 1.2, [255, 255, 255, 42]);

    let main_w = mw * 0.24;
    let main_h = mh * 0.18;
    let (mu, mv) = crate::swf::canonical_to_rotated(0.54, 0.50, rotation);
    let bx = mx + mu * mw - main_w * 0.5;
    let by = my + mv * mh - main_h * 0.5;
    fill_round_rect(pm, bx, by, main_w, main_h, 6.0, [255, 255, 255, 16]);
    stroke_round_rect(pm, bx, by, main_w, main_h, 6.0, 1.2, [255, 255, 255, 46]);

    // Rotated North compass marker (verifies rotation alignment visually in preview!)
    let (nu, nv) = crate::swf::canonical_to_rotated(0.5, 0.06, rotation);
    let nx = (mx + nu * mw).clamp(mx + 18.0, mx + mw - 18.0);
    let ny = (my + nv * mh).clamp(my + 18.0, my + mh - 18.0);
    fill_circle(pm, nx, ny, 12.0, [14, 16, 20, 215]);
    stroke_circle(pm, nx, ny, 12.0, 1.2, [168, 199, 250, 140]);
    let fb = fonts();
    draw_text(
        pm,
        &fb.ui_bold,
        "N",
        nx - 10.0,
        ny - 6.5,
        20.0,
        12.0,
        [226, 234, 246, 245],
        TextAlign::Center,
        false,
    );

    let sub = if opened_from_preview {
        lang.t(
            "Предпросмотр (без игры) — кликните в любую точку, чтобы поставить метку",
            "Preview (without game running) — click anywhere to place a marker",
        )
    } else {
        lang.t(
            "Карта матча не определена — метки на заглушке локальные и не уходят в SWF Пати",
            "Match map not detected yet — placeholder pins are local only and not sent to SWF Party",
        )
    };
    let sub_font = 12.0 * (mw / 520.0).clamp(0.84, 1.0);
    draw_text(
        pm,
        &fb.ui_regular,
        sub,
        mx + 14.0,
        my + mh - 28.0,
        (mw - 28.0).max(40.0),
        sub_font,
        [198, 208, 224, 226],
        TextAlign::Center,
        false,
    );
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
enum TacticalHoverTarget {
    #[default]
    None,
    Pill(usize),
    TempMode,
    PermMode,
    CloseOnPlace,
    ClearOnOpen,
    Clear,
    Close,
    OwnPin(String),
}

fn compute_hover_target(
    cursor_pos: Option<(f32, f32)>,
    layout: &TacticalMapLayout,
    state: &TacticalMapState,
) -> TacticalHoverTarget {
    let Some((cx, cy)) = cursor_pos else {
        return TacticalHoverTarget::None;
    };
    if point_in_rect(cx, cy, layout.close_btn_rect) {
        return TacticalHoverTarget::Close;
    }
    if point_in_rect(cx, cy, layout.temp_mode_rect) {
        return TacticalHoverTarget::TempMode;
    }
    if point_in_rect(cx, cy, layout.perm_mode_rect) {
        return TacticalHoverTarget::PermMode;
    }
    if point_in_rect(cx, cy, layout.close_on_place_rect) {
        return TacticalHoverTarget::CloseOnPlace;
    }
    if point_in_rect(cx, cy, layout.clear_on_open_rect) {
        return TacticalHoverTarget::ClearOnOpen;
    }
    let has_own_pins =
        state.own_pin_count > 0 || state.pins.iter().any(|p| p.is_local);
    if has_own_pins && point_in_rect(cx, cy, layout.clear_btn_rect) {
        return TacticalHoverTarget::Clear;
    }
    for (idx, (_, rect)) in layout.kind_pills.iter().enumerate() {
        if point_in_rect(cx, cy, *rect) {
            return TacticalHoverTarget::Pill(idx);
        }
    }
    if point_in_rect(cx, cy, layout.map_rect) {
        if let Some(pin_id) = hit_test_own_pin(
            cx,
            cy,
            layout.map_rect,
            layout.win_w as f32,
            layout.win_h as f32,
            state.rotation,
            &state.pins,
        ) {
            return TacticalHoverTarget::OwnPin(pin_id);
        }
    }
    TacticalHoverTarget::None
}

#[inline]
fn scale_rgba(rgba: [u8; 4], factor: f32) -> [u8; 4] {
    let a = ((f32::from(rgba[3]) * factor.clamp(0.0, 1.0)).round() as i32).clamp(0, 255) as u8;
    [rgba[0], rgba[1], rgba[2], a]
}

#[inline]
fn should_close_on_deactivate(opened_from_preview: bool, activating_own_app: bool) -> bool {
    !(opened_from_preview && activating_own_app)
}

#[inline]
fn digit_hotkey_modifiers_busy(
    ctrl_down: bool,
    alt_down: bool,
    hold_mode: bool,
    hotkey_combo: Option<KeyCombo>,
) -> bool {
    // Allow 1..7 marker switching while holding a Ctrl/Alt Hold-mode bind (e.g. default Alt+M),
    // while still ignoring unrelated Ctrl+1..7 or Alt+1..7 chords.
    let allow_ctrl = hold_mode && hotkey_combo.is_some_and(|c| c.ctrl);
    let allow_alt = hold_mode && hotkey_combo.is_some_and(|c| c.alt);
    (ctrl_down && !allow_ctrl) || (alt_down && !allow_alt)
}

#[inline]
fn key_vk_to_pin_kind(vk: i32) -> Option<SwfMapPinKind> {
    if (0x31..=0x37).contains(&vk) {
        SwfMapPinKind::from_index((vk - 0x31) as usize)
    } else if (0x61..=0x67).contains(&vk) {
        // Numpad 1..7
        SwfMapPinKind::from_index((vk - 0x61) as usize)
    } else {
        None
    }
}

/// Renders the full interactive tactical map frame (`tiny_skia::Pixmap`) + its exact hit-test layout.
/// Reuses `reuse_pm` when dimensions match so repaints do zero multi-MB allocations.
/// Applies `state.opacity_pct` to the outer frame and map backdrop while keeping toolbar controls
/// and active markers crisp even at low opacity (`25%`).
fn render_tactical_map_frame_into(
    state: &TacticalMapState,
    hover_target: &TacticalHoverTarget,
    base_cache: &mut BaseMapCache,
    reuse_pm: &mut Option<Pixmap>,
) -> TacticalMapLayout {
    let img_aspect = state.map_image.as_ref().map_or(1.0_f32, |img| {
        let rgba = img.picture.frame(state.map_frame);
        let swapped = matches!(state.rotation, 90 | 270);
        let (ew, eh) = if swapped {
            (rgba.height().max(1), rgba.width().max(1))
        } else {
            (rgba.width().max(1), rgba.height().max(1))
        };
        ew as f32 / eh as f32
    });
    let visible_own_count = state.pins.iter().filter(|p| p.is_local).count();
    let own_pin_count = state.own_pin_count.max(visible_own_count);
    let has_own_pins = own_pin_count > 0;
    let layout = compute_tactical_layout(
        state.target_bounds,
        state.height_pct,
        img_aspect,
        own_pin_count,
        state.pin_ttl_sec,
        state.lang,
    );
    let target_w = layout.win_w.max(64);
    let target_h = layout.win_h.max(64);
    let need_alloc = reuse_pm
        .as_ref()
        .is_none_or(|p| p.width() != target_w || p.height() != target_h);
    if need_alloc {
        *reuse_pm = Pixmap::new(target_w, target_h);
    }
    let pm = reuse_pm.as_mut().expect("tactical pixmap");
    pm.fill(Color::TRANSPARENT);
    let w = layout.win_w as f32;
    let h = layout.win_h as f32;
    let s = layout.ui_scale;
    let fb = fonts();

    let map_alpha = (state.opacity_pct.clamp(25, 100) as f32) / 100.0;
    let chrome_alpha = (0.50 + 0.50 * map_alpha).clamp(0.60, 1.0);
    let pin_alpha = (0.68 + 0.32 * map_alpha).clamp(0.75, 1.0);
    let pad = (10.0 * s).round();

    // 1. Outer frame matching Graphite / Liquid Glass / Quiet Graphite design system
    if state.theme.is_glass() {
        glass_plate(pm, 1.0, 1.0, w - 2.0, h - 2.0, 14.0 * s);
    } else if state.theme.is_quiet() {
        fill_round_rect(pm, 1.0, 1.0, w - 2.0, h - 2.0, 12.0 * s, [17, 18, 20, 246]);
        stroke_round_rect(pm, 1.0, 1.0, w - 2.0, h - 2.0, 12.0 * s, 1.2, [230, 232, 236, 44]);
    } else {
        fill_round_rect(pm, 1.0, 1.0, w - 2.0, h - 2.0, 12.0 * s, [17, 20, 27, 248]);
        stroke_round_rect(pm, 1.0, 1.0, w - 2.0, h - 2.0, 12.0 * s, 1.2, [58, 68, 88, 235]);
    }

    // Subtle header & footer dividers
    let div_col = if state.theme.is_quiet() {
        [230, 232, 236, 28]
    } else {
        [168, 199, 250, 38]
    };
    fill_round_rect(pm, pad, layout.header_h, (w - pad * 2.0).max(0.0), 1.0, 0.5, div_col);
    fill_round_rect(
        pm,
        pad,
        h - layout.footer_h,
        (w - pad * 2.0).max(0.0),
        1.0,
        0.5,
        div_col,
    );

    // 2. Map image canvas (cached resize/rotate) OR stylized tactical preview grid
    let (mx, my, mw, mh) = layout.map_rect;
    if let Some(ref loaded) = state.map_image {
        let dw = mw.round().max(1.0) as u32;
        let dh = mh.round().max(1.0) as u32;
        let oriented = base_cache.get_or_build(
            loaded,
            state.map_frame,
            state.rotation,
            state.transparent_style,
            dw,
            dh,
        );
        let ox = mx.round().max(0.0) as usize;
        let oy = my.round().max(0.0) as usize;
        let iw = oriented.width().min(layout.win_w.saturating_sub(ox as u32)) as usize;
        let ih = oriented.height().min(layout.win_h.saturating_sub(oy as u32)) as usize;
        let src_raw = oriented.as_raw();
        let src_stride = oriented.width() as usize * 4;
        let dst = pm.data_mut();
        let dst_stride = layout.win_w as usize * 4;
        for y in 0..ih {
            let srow = &src_raw[y * src_stride..y * src_stride + iw * 4];
            let drow = &mut dst[(oy + y) * dst_stride + ox * 4..(oy + y) * dst_stride + (ox + iw) * 4];
            for (s, d) in srow
                .as_chunks::<4>()
                .0
                .iter()
                .zip(drow.as_chunks_mut::<4>().0.iter_mut())
            {
                let sa = u16::from(s[3]);
                if sa == 0 {
                    continue;
                }
                let inv = 255 - sa;
                let sr = (u16::from(s[0]) * sa + 127) / 255;
                let sg = (u16::from(s[1]) * sa + 127) / 255;
                let sb = (u16::from(s[2]) * sa + 127) / 255;
                d[0] = (sr + (u16::from(d[0]) * inv + 127) / 255).min(255) as u8;
                d[1] = (sg + (u16::from(d[1]) * inv + 127) / 255).min(255) as u8;
                d[2] = (sb + (u16::from(d[2]) * inv + 127) / 255).min(255) as u8;
                d[3] = (sa + (u16::from(d[3]) * inv + 127) / 255).min(255) as u8;
            }
        }
    } else {
        draw_preview_blueprint(
            pm,
            layout.map_rect,
            state.rotation,
            state.theme,
            state.lang,
            state.opened_from_preview,
        );
    }

    // Apply exact configured translucency (default 65%) to the frame & map canvas BEFORE
    // compositing toolbar buttons and active markers so controls & pins stay legible at 25–100%.
    let map_alpha_u16 = ((state.opacity_pct.clamp(25, 100) * 255 + 50) / 100) as u16;
    if map_alpha_u16 < 255 {
        for b in pm.data_mut() {
            *b = ((u16::from(*b) * map_alpha_u16 + 127) / 255) as u8;
        }
    }

    // 3. Top toolbar: 7 roomy, scaled marker-type selector pills (drawn at crisp chrome_alpha)
    let pill_rad = (10.0 * s).round();
    let pill_font = 13.8 * s;
    let digit_font = 11.4 * s;
    let icon_r = 9.4 * s;
    for (idx, (kind, rect)) in layout.kind_pills.iter().enumerate() {
        let selected = *kind == state.selected_kind;
        let hovered = matches!(hover_target, TacticalHoverTarget::Pill(h) if *h == idx);
        let [ar, ag, ab] = kind.accent_rgb();
        let pill_bg = if selected {
            if state.theme.is_quiet() {
                [38, 42, 48, 248]
            } else {
                [30, 40, 56, 248]
            }
        } else if hovered {
            [32, 36, 45, 232]
        } else {
            [20, 23, 29, 210]
        };
        let pill_border = if selected {
            if state.theme.is_quiet() {
                [78, 196, 139, 248]
            } else {
                [ar, ag, ab, 244]
            }
        } else if hovered {
            [180, 192, 212, 140]
        } else {
            [255, 255, 255, 36]
        };
        fill_round_rect(
            pm,
            rect.0,
            rect.1,
            rect.2,
            rect.3,
            pill_rad,
            scale_rgba(pill_bg, chrome_alpha),
        );
        stroke_round_rect(
            pm,
            rect.0,
            rect.1,
            rect.2,
            rect.3,
            pill_rad,
            if selected { (1.8 * s).min(2.6) } else { 1.1 },
            scale_rgba(pill_border, chrome_alpha),
        );

        let show_text = !layout.pills_icons_only && rect.2 >= 66.0 * s;
        let icon_cx = if show_text {
            rect.0 + 25.0 * s
        } else {
            rect.0 + rect.2 * 0.5 + 5.0 * s
        };
        let icon_cy = rect.1 + rect.3 * 0.5;
        let digit = char::from_digit((idx + 1) as u32, 10)
            .map(|c| c.to_string())
            .unwrap_or_default();
        draw_text(
            pm,
            &fb.ui_bold,
            &digit,
            rect.0 + 6.0 * s,
            rect.1 + (rect.3 - digit_font) * 0.5 - 0.8 * s,
            12.0 * s,
            digit_font,
            scale_rgba(
                if selected {
                    [232, 238, 248, 232]
                } else {
                    [146, 154, 170, 185]
                },
                chrome_alpha,
            ),
            TextAlign::Left,
            false,
        );
        draw_pin_icon(pm, icon_cx, icon_cy, icon_r, *kind, chrome_alpha);
        if show_text {
            let lbl = kind.short_label(state.lang);
            let tx = icon_cx + 14.0 * s;
            let tw = (rect.0 + rect.2 - tx - 6.0 * s).max(10.0);
            draw_text(
                pm,
                if selected { &fb.ui_bold } else { &fb.ui_regular },
                lbl,
                tx,
                rect.1 + (rect.3 - pill_font) * 0.5 - 1.0 * s,
                tw,
                pill_font,
                scale_rgba(
                    if selected {
                        [246, 248, 252, 255]
                    } else {
                        [204, 212, 226, 236]
                    },
                    chrome_alpha,
                ),
                TextAlign::Left,
                false,
            );
        }
    }

    // Large Close `×` button
    let xr = layout.close_btn_rect;
    let x_hov = matches!(hover_target, TacticalHoverTarget::Close);
    let x_rad = (9.0 * s).round();
    fill_round_rect(
        pm,
        xr.0,
        xr.1,
        xr.2,
        xr.3,
        x_rad,
        scale_rgba(
            if x_hov { [68, 30, 36, 245] } else { [28, 31, 38, 225] },
            chrome_alpha,
        ),
    );
    stroke_round_rect(
        pm,
        xr.0,
        xr.1,
        xr.2,
        xr.3,
        x_rad,
        1.1,
        scale_rgba(
            if x_hov { [248, 113, 113, 230] } else { [255, 255, 255, 48] },
            chrome_alpha,
        ),
    );
    let x_font = 22.0 * s;
    draw_text(
        pm,
        &fb.ui_bold,
        "×",
        xr.0,
        xr.1 + (xr.3 - x_font) * 0.5 - 1.8 * s,
        xr.2,
        x_font,
        scale_rgba([238, 242, 250, 255], chrome_alpha),
        TextAlign::Center,
        false,
    );

    // Subtle map title + rotation badge at top-left inside map area
    let title_str = if state.rotation != 0 {
        format!("{} · {}°", state.map_title, state.rotation)
    } else {
        state.map_title.clone()
    };
    let title_font = 13.0 * s;
    let title_h = (28.0 * s).round();
    let title_w =
        (measure_text(&fb.ui_bold, &title_str, title_font) + 22.0 * s).min((mw - 16.0).max(72.0));
    fill_round_rect(
        pm,
        mx + 8.0 * s,
        my + 8.0 * s,
        title_w,
        title_h,
        title_h * 0.5,
        scale_rgba([12, 14, 18, 212], chrome_alpha),
    );
    stroke_round_rect(
        pm,
        mx + 8.0 * s,
        my + 8.0 * s,
        title_w,
        title_h,
        title_h * 0.5,
        1.0,
        scale_rgba([255, 255, 255, 42], chrome_alpha),
    );
    draw_text(
        pm,
        &fb.ui_bold,
        &title_str,
        mx + 18.0 * s,
        my + 8.0 * s + (title_h - title_font) * 0.5 - 1.0 * s,
        (title_w - 20.0 * s).max(20.0),
        title_font,
        scale_rgba([236, 240, 248, 248], chrome_alpha),
        TextAlign::Left,
        false,
    );

    // 4. Draw active markers at crisp pin_alpha
    let hovered_own_pin = match hover_target {
        TacticalHoverTarget::OwnPin(id) => Some(id.as_str()),
        _ => None,
    };
    draw_map_pins(
        pm,
        layout.map_rect,
        state.rotation,
        &state.pins,
        false,
        hovered_own_pin,
        state.lang,
        pin_alpha,
    );
    if state.incompatible_pin_count > 0 {
        draw_diagram_mismatch_badge(
            pm,
            layout.map_rect,
            state.incompatible_pin_count,
            false,
            state.lang,
            chrome_alpha,
        );
    }

    // 5. Bottom Control Dock Row 1: Duration (Temp / Permanent), Auto-close, Clear-on-open, Clear mine
    let (temp_lbl, perm_lbl, close_lbl, clear_open_lbl, clear_lbl) = tactical_control_labels(
        state.lang,
        state.pin_ttl_sec,
        own_pin_count,
        layout.ctrl_compact,
    );
    let ctrl_font = layout.ctrl_font_px;
    let ctrl_rad = (9.0 * s).round();
    let accent_col = if state.theme.is_quiet() {
        [78, 196, 139]
    } else {
        [96, 165, 250]
    };

    // 5a. Duration segmented switch container (Temporary vs Permanent)
    let dg = layout.duration_group_rect;
    fill_round_rect(
        pm,
        dg.0,
        dg.1,
        dg.2,
        dg.3,
        ctrl_rad,
        scale_rgba([16, 19, 25, 224], chrome_alpha),
    );
    stroke_round_rect(
        pm,
        dg.0,
        dg.1,
        dg.2,
        dg.3,
        ctrl_rad,
        1.1,
        scale_rgba([255, 255, 255, 44], chrome_alpha),
    );
    for (seg_rect, seg_lbl, active, hov) in [
        (
            layout.temp_mode_rect,
            temp_lbl.as_str(),
            !state.pin_permanent,
            matches!(hover_target, TacticalHoverTarget::TempMode),
        ),
        (
            layout.perm_mode_rect,
            perm_lbl,
            state.pin_permanent,
            matches!(hover_target, TacticalHoverTarget::PermMode),
        ),
    ] {
        let inner_rad = (ctrl_rad - 2.0 * s).max(4.0);
        if active {
            fill_round_rect(
                pm,
                seg_rect.0,
                seg_rect.1,
                seg_rect.2,
                seg_rect.3,
                inner_rad,
                scale_rgba(
                    if state.theme.is_quiet() {
                        [34, 54, 46, 246]
                    } else {
                        [30, 48, 76, 246]
                    },
                    chrome_alpha,
                ),
            );
            stroke_round_rect(
                pm,
                seg_rect.0,
                seg_rect.1,
                seg_rect.2,
                seg_rect.3,
                inner_rad,
                1.3,
                scale_rgba([accent_col[0], accent_col[1], accent_col[2], 238], chrome_alpha),
            );
        } else if hov {
            fill_round_rect(
                pm,
                seg_rect.0,
                seg_rect.1,
                seg_rect.2,
                seg_rect.3,
                inner_rad,
                scale_rgba([34, 38, 48, 200], chrome_alpha),
            );
        }
        draw_text(
            pm,
            if active { &fb.ui_bold } else { &fb.ui_regular },
            seg_lbl,
            seg_rect.0 + 4.0 * s,
            seg_rect.1 + (seg_rect.3 - ctrl_font) * 0.5 - 1.0 * s,
            (seg_rect.2 - 8.0 * s).max(12.0),
            ctrl_font,
            scale_rgba(
                if active {
                    [246, 249, 255, 255]
                } else {
                    [188, 198, 214, 226]
                },
                chrome_alpha,
            ),
            TextAlign::Center,
            false,
        );
    }

    // 5b. Quick behavior toggle pills: Auto-close & Clear-on-open
    let draw_toggle_pill =
        |pm: &mut Pixmap,
         r: (f32, f32, f32, f32),
         label: &str,
         enabled: bool,
         hovered: bool,
         on_rgb: [u8; 3]| {
            let bg = if enabled {
                if state.theme.is_quiet() {
                    [32, 48, 42, 242]
                } else {
                    [28, 40, 58, 242]
                }
            } else if hovered {
                [32, 36, 45, 230]
            } else {
                [20, 23, 29, 210]
            };
            let border = if enabled {
                [on_rgb[0], on_rgb[1], on_rgb[2], 230]
            } else if hovered {
                [180, 192, 212, 138]
            } else {
                [255, 255, 255, 38]
            };
            fill_round_rect(pm, r.0, r.1, r.2, r.3, ctrl_rad, scale_rgba(bg, chrome_alpha));
            stroke_round_rect(
                pm,
                r.0,
                r.1,
                r.2,
                r.3,
                ctrl_rad,
                if enabled { 1.4 } else { 1.0 },
                scale_rgba(border, chrome_alpha),
            );
            let dot_r = (3.8 * s).clamp(3.0, 6.5);
            let dot_cx = r.0 + 11.0 * s;
            let dot_cy = r.1 + r.3 * 0.5;
            if enabled {
                fill_circle(
                    pm,
                    dot_cx,
                    dot_cy,
                    dot_r,
                    scale_rgba([on_rgb[0], on_rgb[1], on_rgb[2], 252], chrome_alpha),
                );
            } else {
                stroke_circle(
                    pm,
                    dot_cx,
                    dot_cy,
                    dot_r,
                    1.2,
                    scale_rgba([154, 164, 180, 185], chrome_alpha),
                );
            }
            let tx = dot_cx + dot_r + 6.0 * s;
            let tw = (r.0 + r.2 - tx - 6.0 * s).max(16.0);
            draw_text(
                pm,
                if enabled { &fb.ui_bold } else { &fb.ui_regular },
                label,
                tx,
                r.1 + (r.3 - ctrl_font) * 0.5 - 1.0 * s,
                tw,
                ctrl_font,
                scale_rgba(
                    if enabled {
                        [246, 249, 255, 255]
                    } else {
                        [194, 202, 216, 228]
                    },
                    chrome_alpha,
                ),
                TextAlign::Left,
                false,
            );
        };

    draw_toggle_pill(
        pm,
        layout.close_on_place_rect,
        close_lbl,
        state.close_on_place,
        matches!(hover_target, TacticalHoverTarget::CloseOnPlace),
        accent_col,
    );
    let clear_open_rgb = if state.theme.is_quiet() {
        [78, 196, 139]
    } else {
        [251, 191, 36]
    };
    draw_toggle_pill(
        pm,
        layout.clear_on_open_rect,
        clear_open_lbl,
        state.clear_on_open,
        matches!(hover_target, TacticalHoverTarget::ClearOnOpen),
        clear_open_rgb,
    );

    // 5c. Always-visible "Clear mine" button on the right (highlighted when own pins > 0)
    let cr = layout.clear_btn_rect;
    let clr_hov = has_own_pins && matches!(hover_target, TacticalHoverTarget::Clear);
    let (clr_bg, clr_border, clr_text) = if has_own_pins {
        (
            if clr_hov { [86, 28, 36, 246] } else { [56, 24, 30, 232] },
            [248, 113, 113, if clr_hov { 248 } else { 190 }],
            [255, 226, 230, 255],
        )
    } else {
        ([20, 23, 29, 178], [255, 255, 255, 28], [136, 146, 162, 185])
    };
    fill_round_rect(pm, cr.0, cr.1, cr.2, cr.3, ctrl_rad, scale_rgba(clr_bg, chrome_alpha));
    stroke_round_rect(
        pm,
        cr.0,
        cr.1,
        cr.2,
        cr.3,
        ctrl_rad,
        if has_own_pins { 1.3 } else { 1.0 },
        scale_rgba(clr_border, chrome_alpha),
    );
    draw_text(
        pm,
        &fb.ui_bold,
        &clear_lbl,
        cr.0 + 6.0 * s,
        cr.1 + (cr.3 - ctrl_font) * 0.5 - 1.0 * s,
        (cr.2 - 12.0 * s).max(16.0),
        ctrl_font,
        scale_rgba(clr_text, chrome_alpha),
        TextAlign::Center,
        false,
    );

    // 6. Bottom Dock Row 2: readable hints + party member color legend strip
    let row2_top = h - layout.footer_h + layout.ctrl_row_h;
    let row2_h = (layout.footer_h - layout.ctrl_row_h).max(20.0);
    let hint_font = (12.2 * s).max(11.0);
    let fy = row2_top + (row2_h - hint_font) * 0.5 - 1.0 * s;
    let hk_lbl = state.hotkey_label.trim();
    let close_hint = if hk_lbl.is_empty() {
        state.lang.t("Esc / Space — закрыть", "Esc / Space — close").to_string()
    } else if state.hold_mode && !state.opened_from_preview {
        if state.lang.is_en() {
            format!("Release {hk_lbl} / Esc — close")
        } else {
            format!("Отпустить {hk_lbl} / Esc — закрыть")
        }
    } else if state.lang.is_en() {
        format!("Esc / {hk_lbl} — close")
    } else {
        format!("Esc / {hk_lbl} — закрыть")
    };
    let left_hint = state.lang.t(
        "ЛКМ — метка · ПКМ по своей — удалить · 1–7 / колесо — тип",
        "LMB — pin · RMB on own — delete · 1–7 / wheel — type",
    );
    let close_w = measure_text(&fb.ui_bold, &close_hint, hint_font) + 10.0 * s;

    // Party color legend dots between left hint and right close hint when space allows
    let mut legend_right = w - pad - close_w - 12.0 * s;
    let min_left_space = (measure_text(&fb.ui_regular, left_hint, hint_font) + 24.0 * s)
        .min(w * 0.56);
    if !state.party_legend.is_empty() && legend_right > min_left_space + 72.0 * s {
        let dot_r = (3.8 * s).clamp(3.0, 6.5);
        for (nick, [lr, lg, lb]) in state.party_legend.iter().rev().take(4) {
            let short = if nick.chars().count() > 10 {
                format!("{}…", nick.chars().take(9).collect::<String>())
            } else {
                nick.clone()
            };
            let tw = measure_text(&fb.ui_regular, &short, hint_font);
            let item_w = dot_r * 2.0 + 7.0 * s + tw + 10.0 * s;
            let lx = legend_right - item_w;
            if lx < min_left_space {
                break;
            }
            fill_circle(
                pm,
                lx + dot_r,
                row2_top + row2_h * 0.5,
                dot_r,
                scale_rgba([*lr, *lg, *lb, 248], chrome_alpha),
            );
            draw_text(
                pm,
                &fb.ui_regular,
                &short,
                lx + dot_r * 2.0 + 5.0 * s,
                fy,
                tw + 4.0 * s,
                hint_font,
                scale_rgba([220, 226, 238, 238], chrome_alpha),
                TextAlign::Left,
                false,
            );
            legend_right = lx - 4.0 * s;
        }
    }

    draw_text(
        pm,
        &fb.ui_regular,
        left_hint,
        pad,
        fy,
        (legend_right - pad - 8.0 * s).max(24.0),
        hint_font,
        scale_rgba([204, 214, 228, 240], chrome_alpha),
        TextAlign::Left,
        false,
    );
    draw_text(
        pm,
        &fb.ui_bold,
        &close_hint,
        w - pad - close_w,
        fy,
        close_w,
        hint_font,
        scale_rgba([222, 228, 240, 246], chrome_alpha),
        TextAlign::Right,
        false,
    );

    layout
}

#[cfg(test)]
fn render_tactical_map_frame(
    state: &TacticalMapState,
    cursor_pos: Option<(f32, f32)>,
    base_cache: &mut BaseMapCache,
) -> (Pixmap, TacticalMapLayout, Option<String>) {
    let mut pm = None;
    let layout = render_tactical_map_frame_into(
        state,
        &TacticalHoverTarget::None,
        base_cache,
        &mut pm,
    );
    let hover = compute_hover_target(cursor_pos, &layout, state);
    let hovered_own = match &hover {
        TacticalHoverTarget::OwnPin(id) => Some(id.clone()),
        _ => None,
    };
    if hover != TacticalHoverTarget::None {
        let _ = render_tactical_map_frame_into(state, &hover, base_cache, &mut pm);
    }
    (pm.expect("tactical pixmap"), layout, hovered_own)
}

/// Pure click dispatcher for unit testing & WndProc reuse.
fn evaluate_left_click(
    x: f32,
    y: f32,
    layout: &TacticalMapLayout,
    state: &TacticalMapState,
) -> Option<TacticalMapAction> {
    if point_in_rect(x, y, layout.close_btn_rect) {
        return Some(TacticalMapAction::Closed);
    }
    if point_in_rect(x, y, layout.temp_mode_rect) {
        return Some(TacticalMapAction::SetPermanent(false));
    }
    if point_in_rect(x, y, layout.perm_mode_rect) {
        return Some(TacticalMapAction::SetPermanent(true));
    }
    if point_in_rect(x, y, layout.close_on_place_rect) {
        return Some(TacticalMapAction::SetCloseOnPlace(!state.close_on_place));
    }
    if point_in_rect(x, y, layout.clear_on_open_rect) {
        return Some(TacticalMapAction::SetClearOnOpen(!state.clear_on_open));
    }
    if point_in_rect(x, y, layout.clear_btn_rect) {
        let has_own_pins =
            state.own_pin_count > 0 || state.pins.iter().any(|p| p.is_local);
        return has_own_pins.then_some(TacticalMapAction::ClearOwnPins {
            from_preview: state.opened_from_preview,
        });
    }
    for &(kind, rect) in &layout.kind_pills {
        if point_in_rect(x, y, rect) {
            return Some(TacticalMapAction::SelectKind(kind));
        }
    }
    if point_in_rect(x, y, layout.map_rect) {
        let (mx, my, mw, mh) = layout.map_rect;
        let u_rot = ((x - mx) / mw.max(1.0)).clamp(0.0, 1.0);
        let v_rot = ((y - my) / mh.max(1.0)).clamp(0.0, 1.0);
        let (u, v) = rotated_to_canonical(u_rot, v_rot, state.rotation);
        return Some(TacticalMapAction::PlacePin {
            kind: state.selected_kind,
            x: u,
            y: v,
            from_preview: state.opened_from_preview,
        });
    }
    None
}

/// Pure right-click dispatcher: removes the hovered own pin if clicking near it.
fn evaluate_right_click(
    x: f32,
    y: f32,
    layout: &TacticalMapLayout,
    rotation: i32,
    pins: &[ActivePinView],
    from_preview: bool,
) -> Option<TacticalMapAction> {
    if !point_in_rect(x, y, layout.map_rect) {
        return None;
    }
    hit_test_own_pin(
        x,
        y,
        layout.map_rect,
        layout.win_w as f32,
        layout.win_h as f32,
        rotation,
        pins,
    )
    .map(|pin_id| TacticalMapAction::RemovePin {
        pin_id,
        from_preview,
    })
}

// ── Native Win32 Event-Driven Interactive Layered Window Host ──────────────────────

struct WakeEvent(HANDLE);
unsafe impl Send for WakeEvent {}
unsafe impl Sync for WakeEvent {}
impl WakeEvent {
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
impl Drop for WakeEvent {
    fn drop(&mut self) {
        if !self.0.is_invalid() {
            unsafe {
                let _ = CloseHandle(self.0);
            }
        }
    }
}

enum HostCommand {
    Open {
        gen: u64,
        state: Box<TacticalMapState>,
    },
    Update {
        ack_seq: u64,
        state: Box<TacticalMapState>,
    },
    Close {
        suppress_reopen: bool,
    },
}

pub struct TacticalMapHost {
    cmd: Arc<Mutex<Option<HostCommand>>>,
    /// `(queued_actions, local_state_mutation_seq)` updated atomically under one mutex so
    /// stale `HostCommand::Update` snapshots built before the engine drained a local interaction
    /// (`ClearOwnPins`, `SelectKind`, `SetPermanent`, `SetCloseOnPlace`, `SetClearOnOpen`, `RemovePin`)
    /// can never clobber the window's live state.
    actions: Arc<Mutex<(Vec<TacticalMapAction>, u64)>>,
    drained_action_seq: AtomicU64,
    is_open: Arc<AtomicBool>,
    opened_over_dbd: Arc<AtomicBool>,
    open_gen: Arc<AtomicU64>,
    hold_dismissed_until_release: Arc<AtomicBool>,
    consumed_mouse_click: Arc<AtomicBool>,
    shutdown: Arc<AtomicBool>,
    #[cfg(test)]
    hwnd_raw: Arc<AtomicIsize>,
    #[cfg(test)]
    pre_show_delay_ms: Arc<AtomicU64>,
    wake: Option<Arc<WakeEvent>>,
    worker: Option<thread::JoinHandle<()>>,
}

impl TacticalMapHost {
    pub fn spawn() -> Self {
        let cmd = Arc::new(Mutex::new(None));
        let actions = Arc::new(Mutex::new((Vec::new(), 0u64)));
        let drained_action_seq = AtomicU64::new(0);
        let is_open = Arc::new(AtomicBool::new(false));
        let opened_over_dbd = Arc::new(AtomicBool::new(false));
        let open_gen = Arc::new(AtomicU64::new(0));
        let hold_dismissed_until_release = Arc::new(AtomicBool::new(false));
        let consumed_mouse_click = Arc::new(AtomicBool::new(false));
        let shutdown = Arc::new(AtomicBool::new(false));
        #[cfg(test)]
        let hwnd_raw = Arc::new(AtomicIsize::new(0));
        #[cfg(test)]
        let pre_show_delay_ms = Arc::new(AtomicU64::new(0));
        let wake = WakeEvent::create().map(Arc::new);

        let cmd_bg = Arc::clone(&cmd);
        let actions_bg = Arc::clone(&actions);
        let is_open_bg = Arc::clone(&is_open);
        let over_dbd_bg = Arc::clone(&opened_over_dbd);
        let open_gen_bg = Arc::clone(&open_gen);
        let suppress_bg = Arc::clone(&hold_dismissed_until_release);
        let mouse_bg = Arc::clone(&consumed_mouse_click);
        let shutdown_bg = Arc::clone(&shutdown);
        #[cfg(test)]
        let hwnd_bg = Arc::clone(&hwnd_raw);
        #[cfg(test)]
        let delay_bg = Arc::clone(&pre_show_delay_ms);
        let wake_bg = wake.clone();

        let worker = thread::spawn(move || {
            run_tactical_window_thread(
                cmd_bg,
                actions_bg,
                is_open_bg,
                over_dbd_bg,
                open_gen_bg,
                suppress_bg,
                mouse_bg,
                shutdown_bg,
                #[cfg(test)]
                hwnd_bg,
                #[cfg(test)]
                delay_bg,
                wake_bg,
            );
        });

        Self {
            cmd,
            actions,
            drained_action_seq,
            is_open,
            opened_over_dbd,
            open_gen,
            hold_dismissed_until_release,
            consumed_mouse_click,
            shutdown,
            #[cfg(test)]
            hwnd_raw,
            #[cfg(test)]
            pre_show_delay_ms,
            wake,
            worker: Some(worker),
        }
    }

    pub fn open(&self, state: TacticalMapState) {
        let gen = self.open_gen.fetch_add(1, Ordering::AcqRel).wrapping_add(1);
        self.opened_over_dbd
            .store(state.opened_over_dbd, Ordering::Release);
        self.is_open.store(true, Ordering::Release);
        if let Ok(mut g) = self.cmd.lock() {
            *g = Some(HostCommand::Open {
                gen,
                state: Box::new(state),
            });
        }
        if let Some(ref w) = self.wake {
            w.signal();
        }
    }

    pub fn update(&self, state: TacticalMapState) {
        if !self.is_open() {
            return;
        }
        let ack_seq = self.drained_action_seq.load(Ordering::Acquire);
        if let Ok(mut g) = self.cmd.lock() {
            if matches!(*g, Some(HostCommand::Close { .. }) | Some(HostCommand::Open { .. })) {
                return;
            }
            *g = Some(HostCommand::Update {
                ack_seq,
                state: Box::new(state),
            });
        }
        if let Some(ref w) = self.wake {
            w.signal();
        }
    }

    pub fn close(&self, suppress_reopen: bool) {
        // Bump open_gen FIRST so any in-flight `open_with` rendering an image aborts before ShowWindow!
        self.open_gen.fetch_add(1, Ordering::AcqRel);
        if suppress_reopen {
            self.hold_dismissed_until_release
                .store(true, Ordering::Release);
        }
        self.is_open.store(false, Ordering::Release);
        self.opened_over_dbd.store(false, Ordering::Release);
        if let Ok(mut g) = self.cmd.lock() {
            *g = Some(HostCommand::Close { suppress_reopen });
        }
        if let Some(ref w) = self.wake {
            w.signal();
        }
    }

    pub fn is_open(&self) -> bool {
        self.is_open.load(Ordering::Acquire)
    }

    pub fn was_opened_over_dbd(&self) -> bool {
        self.is_open.load(Ordering::Acquire) && self.opened_over_dbd.load(Ordering::Acquire)
    }

    /// Atomic Hold-mode dismissal latch: stays `true` until explicitly cleared once the physical
    /// hotkey base key is observed released (`clear_reopen_suppression`).
    pub fn is_reopen_suppressed(&self) -> bool {
        self.hold_dismissed_until_release.load(Ordering::Acquire)
    }

    pub fn latch_reopen_suppression(&self) {
        self.hold_dismissed_until_release
            .store(true, Ordering::Release);
    }

    pub fn clear_reopen_suppression(&self) {
        self.hold_dismissed_until_release
            .store(false, Ordering::Release);
    }

    pub fn take_consumed_mouse_click(&self) -> bool {
        self.consumed_mouse_click.swap(false, Ordering::AcqRel)
    }

    pub fn take_actions(&self) -> Vec<TacticalMapAction> {
        if let Ok(mut q) = self.actions.lock() {
            self.drained_action_seq.store(q.1, Ordering::Release);
            std::mem::take(&mut q.0)
        } else {
            Vec::new()
        }
    }

    #[cfg(test)]
    fn test_hwnd(&self) -> Option<HWND> {
        let raw = self.hwnd_raw.load(Ordering::Acquire);
        (raw != 0).then_some(HWND(raw as *mut _))
    }

    #[cfg(test)]
    fn set_test_pre_show_delay_ms(&self, ms: u64) {
        self.pre_show_delay_ms.store(ms, Ordering::Release);
    }
}

impl Drop for TacticalMapHost {
    fn drop(&mut self) {
        self.open_gen.fetch_add(1, Ordering::AcqRel);
        self.shutdown.store(true, Ordering::Release);
        if let Some(ref w) = self.wake {
            w.signal();
        }
        if let Some(h) = self.worker.take() {
            let _ = h.join();
        }
    }
}

#[derive(Default)]
struct RenderScratch {
    base_cache: BaseMapCache,
    cached_pm: Option<Pixmap>,
    cached_dib: Option<crate::win_gdi::CachedDib>,
}

struct WindowRuntime {
    hwnd: HWND,
    visible: bool,
    exclude_capture: bool,
    opened_fg: HWND,
    opened_at: Instant,
    open_key_seen_up: bool,
    prev_hotkey_down: bool,
    esc_was_down: bool,
    space_was_down: bool,
    digits_was_down: [bool; 7],
    state: Option<TacticalMapState>,
    layout: Option<TacticalMapLayout>,
    cursor_pos: Option<(f32, f32)>,
    hover_target: TacticalHoverTarget,
    actions: Arc<Mutex<(Vec<TacticalMapAction>, u64)>>,
    is_open_flag: Arc<AtomicBool>,
    opened_over_dbd_flag: Arc<AtomicBool>,
    open_gen_flag: Arc<AtomicU64>,
    suppress_reopen_flag: Arc<AtomicBool>,
    consumed_mouse_flag: Arc<AtomicBool>,
    #[cfg(test)]
    pre_show_delay_ms: Arc<AtomicU64>,
}

struct TacticalCell {
    rt: RefCell<WindowRuntime>,
    scratch: RefCell<RenderScratch>,
}

#[inline]
unsafe fn is_vk_down_async(vk: i32) -> bool {
    (GetAsyncKeyState(vk) as u16 & 0x8000) != 0
}

#[inline]
unsafe fn combo_is_held_async(combo: KeyCombo) -> bool {
    if !is_vk_down_async(combo.vk) {
        return false;
    }
    let c = is_vk_down_async(VK_CONTROL.0 as i32);
    let a = is_vk_down_async(VK_MENU.0 as i32);
    let s = is_vk_down_async(VK_SHIFT.0 as i32);
    let has_mod = combo.ctrl || combo.alt || combo.shift;
    if !has_mod {
        !a
    } else if combo.alt && !combo.ctrl && !combo.shift {
        a && !c
    } else {
        c == combo.ctrl && a == combo.alt && s == combo.shift
    }
}

#[inline]
unsafe fn sample_digit_keys_async() -> [bool; 7] {
    let mut arr = [false; 7];
    for (i, slot) in arr.iter_mut().enumerate() {
        *slot = is_vk_down_async(0x31 + i as i32) || is_vk_down_async(0x61 + i as i32);
    }
    arr
}

impl WindowRuntime {
    fn push_action(&self, act: TacticalMapAction) {
        let mutates_local_state = matches!(
            act,
            TacticalMapAction::SelectKind(_)
                | TacticalMapAction::SetPermanent(_)
                | TacticalMapAction::SetCloseOnPlace(_)
                | TacticalMapAction::SetClearOnOpen(_)
                | TacticalMapAction::RemovePin { .. }
                | TacticalMapAction::ClearOwnPins { .. }
        );
        if let Ok(mut q) = self.actions.lock() {
            q.0.push(act);
            if mutates_local_state {
                q.1 = q.1.wrapping_add(1);
            }
        }
    }

    unsafe fn refresh_open_key_seen_up(&mut self) {
        if self.open_key_seen_up {
            return;
        }
        let released = self
            .state
            .as_ref()
            .and_then(|s| s.hotkey_combo)
            .is_none_or(|c| !is_vk_down_async(c.vk));
        if released {
            self.open_key_seen_up = true;
        }
    }

    unsafe fn hotkey_matches_vk(&self, vk: i32) -> bool {
        let Some(combo) = self.state.as_ref().and_then(|s| s.hotkey_combo) else {
            return false;
        };
        if vk != combo.vk {
            return false;
        }
        let c = is_vk_down_async(VK_CONTROL.0 as i32);
        let a = is_vk_down_async(VK_MENU.0 as i32);
        let s = is_vk_down_async(VK_SHIFT.0 as i32);
        let has_mod = combo.ctrl || combo.alt || combo.shift;
        if !has_mod {
            !a
        } else if combo.alt && !combo.ctrl && !combo.shift {
            a && !c
        } else {
            c == combo.ctrl && a == combo.alt && s == combo.shift
        }
    }
}

/// Renders the tactical map into `scratch` (Pixmap + CachedDib) WITHOUT touching Win32 HWND visibility
/// and WITHOUT holding any `WindowRuntime` borrow during rendering or `UpdateLayeredWindow`.
fn render_into_scratch(
    scratch: &mut RenderScratch,
    state: &TacticalMapState,
    cursor_pos: Option<(f32, f32)>,
    hover_in: &TacticalHoverTarget,
) -> Option<(TacticalMapLayout, TacticalHoverTarget, i32, i32, i32, i32)> {
    let layout = render_tactical_map_frame_into(
        state,
        hover_in,
        &mut scratch.base_cache,
        &mut scratch.cached_pm,
    );
    let synced_hover = compute_hover_target(cursor_pos, &layout, state);
    let layout = if synced_hover != *hover_in {
        render_tactical_map_frame_into(
            state,
            &synced_hover,
            &mut scratch.base_cache,
            &mut scratch.cached_pm,
        )
    } else {
        layout
    };
    let pm = scratch.cached_pm.as_ref()?;
    let x = layout.win_x;
    let y = layout.win_y;
    let w = pm.width() as i32;
    let h = pm.height() as i32;

    let screen = crate::win_gdi::ScreenDc::acquire()?;
    let needs_realloc = scratch
        .cached_dib
        .as_ref()
        .is_none_or(|d| d.width() != w || d.height() != h);
    if needs_realloc {
        scratch.cached_dib = crate::win_gdi::CachedDib::create(&screen, w, h);
    }
    let dib = scratch.cached_dib.as_mut()?;
    let src = pm.data();
    let dst = dib.pixels_u32_mut();
    for (s, d) in src.as_chunks::<4>().0.iter().zip(dst.iter_mut()) {
        let rgba = u32::from_le_bytes([s[0], s[1], s[2], s[3]]);
        *d = (rgba & 0xFF00_FF00) | ((rgba & 0x00FF_0000) >> 16) | ((rgba & 0x0000_00FF) << 16);
    }
    Some((layout, synced_hover, x, y, w, h))
}

unsafe fn present_scratch_layered(
    hwnd: HWND,
    scratch: &RenderScratch,
    x: i32,
    y: i32,
    w: i32,
    h: i32,
) {
    let Some(screen) = crate::win_gdi::ScreenDc::acquire() else {
        return;
    };
    let Some(dib) = scratch.cached_dib.as_ref() else {
        return;
    };
    let pt_dst = POINT { x, y };
    let sz = SIZE { cx: w, cy: h };
    let pt_src = POINT { x: 0, y: 0 };
    let blend = BLENDFUNCTION {
        BlendOp: AC_SRC_OVER as u8,
        BlendFlags: 0,
        SourceConstantAlpha: 255,
        AlphaFormat: AC_SRC_ALPHA as u8,
    };
    let _ = UpdateLayeredWindow(
        hwnd,
        screen.raw(),
        Some(&pt_dst),
        Some(&sz),
        dib.dc(),
        Some(&pt_src),
        COLORREF(0),
        Some(&blend),
        ULW_ALPHA,
    );
}

unsafe fn apply_exclude_affinity_unborrowed(cell: &TacticalCell, exclude: bool) {
    let (hwnd, changed) = {
        let Ok(rt) = cell.rt.try_borrow() else {
            return;
        };
        (rt.hwnd, rt.exclude_capture != exclude)
    };
    if !changed {
        return;
    }
    let aff = if exclude && crate::overlay::supports_exclude_from_capture_os() {
        WDA_EXCLUDEFROMCAPTURE
    } else {
        WDA_NONE
    };
    if SetWindowDisplayAffinity(hwnd, aff).is_ok() {
        if let Ok(mut rt) = cell.rt.try_borrow_mut() {
            rt.exclude_capture = exclude;
        }
    }
}

/// Repaints the currently open tactical window with ZERO `WindowRuntime` borrows held during
/// rendering or `UpdateLayeredWindow`.
unsafe fn paint_current_unborrowed(cell: &TacticalCell) {
    let snapshot = {
        let Ok(rt) = cell.rt.try_borrow() else {
            return;
        };
        let Some(ref st) = rt.state else {
            return;
        };
        (rt.hwnd, st.clone(), rt.cursor_pos, rt.hover_target.clone())
    };
    let (hwnd, state, cursor_pos, hover_in) = snapshot;
    let rendered = {
        let Ok(mut sc) = cell.scratch.try_borrow_mut() else {
            return;
        };
        let res = render_into_scratch(&mut sc, &state, cursor_pos, &hover_in);
        if let Some((_, _, x, y, w, h)) = res {
            present_scratch_layered(hwnd, &sc, x, y, w, h);
        }
        res
    };
    if let Some((layout, synced_hover, ..)) = rendered {
        if let Ok(mut rt) = cell.rt.try_borrow_mut() {
            rt.layout = Some(layout);
            rt.hover_target = synced_hover;
        }
    }
}

/// Commits hidden visibility state FIRST and releases ALL `WindowRuntime` borrows BEFORE calling
/// `ShowWindow(SW_HIDE)`, eliminating Rust `&mut` aliasing UB on synchronous Win32 callbacks.
unsafe fn close_now_unborrowed(cell: &TacticalCell, suppress_reopen: bool, emit_closed: bool) {
    let hwnd_to_hide = {
        let Ok(mut rt) = cell.rt.try_borrow_mut() else {
            return;
        };
        // Latch Hold-mode dismissal BEFORE clearing `is_open_flag` so the engine loop can NEVER
        // observe `!is_open` before `hold_dismissed_until_release` is set!
        if suppress_reopen {
            rt.suppress_reopen_flag.store(true, Ordering::Release);
        }
        if !rt.visible {
            rt.is_open_flag.store(false, Ordering::Release);
            rt.opened_over_dbd_flag.store(false, Ordering::Release);
            return;
        }
        // Commit visibility & clear hover/cursor FIRST so any reentrant Win32 callback sees closed state.
        rt.visible = false;
        rt.cursor_pos = None;
        rt.hover_target = TacticalHoverTarget::None;
        rt.is_open_flag.store(false, Ordering::Release);
        rt.opened_over_dbd_flag.store(false, Ordering::Release);
        if emit_closed {
            rt.push_action(TacticalMapAction::Closed);
        }
        rt.hwnd
    };
    if let Ok(mut sc) = cell.scratch.try_borrow_mut() {
        sc.cached_pm = None;
        sc.cached_dib = None;
    }
    let _ = ShowWindow(hwnd_to_hide, SW_HIDE);
}

unsafe fn open_with_unborrowed(cell: &TacticalCell, gen: u64, mut state: TacticalMapState) {
    let (hwnd, open_gen_flag, is_open_flag, over_dbd_flag, suppress_flag) = {
        let Ok(rt) = cell.rt.try_borrow() else {
            return;
        };
        (
            rt.hwnd,
            Arc::clone(&rt.open_gen_flag),
            Arc::clone(&rt.is_open_flag),
            Arc::clone(&rt.opened_over_dbd_flag),
            Arc::clone(&rt.suppress_reopen_flag),
        )
    };

    let abort_self_cancel = |suppress: bool| {
        if suppress {
            suppress_flag.store(true, Ordering::Release);
        }
        // Only clear open flags & emit Closed if no newer `open()` superseded our token!
        if open_gen_flag
            .compare_exchange(gen, gen.wrapping_add(1), Ordering::AcqRel, Ordering::Acquire)
            .is_ok()
        {
            let was_visible = cell.rt.try_borrow().is_ok_and(|rt| rt.visible);
            if was_visible {
                close_now_unborrowed(cell, suppress, true);
            } else {
                is_open_flag.store(false, Ordering::Release);
                over_dbd_flag.store(false, Ordering::Release);
                if let Ok(rt) = cell.rt.try_borrow() {
                    rt.push_action(TacticalMapAction::Closed);
                }
            }
        }
    };

    // 1. Pre-render cancellation & Hold check.
    if open_gen_flag.load(Ordering::Acquire) != gen {
        return;
    }
    if state.hold_mode && !state.opened_from_preview {
        if let Some(combo) = state.hotkey_combo {
            if !combo_is_held_async(combo) {
                abort_self_cancel(false);
                return;
            }
        }
    }

    let opened_fg = GetForegroundWindow();
    let esc_was_down = is_vk_down_async(VK_ESCAPE.0 as i32);
    let space_was_down = is_vk_down_async(VK_SPACE.0 as i32);
    let digits_was_down = sample_digit_keys_async();
    let bound_is_space = state
        .hotkey_combo
        .is_some_and(|c| c.vk == VK_SPACE.0 as i32);
    let open_key_seen_up = state.opened_from_preview
        || state
            .hotkey_combo
            .is_none_or(|c| !is_vk_down_async(c.vk));
    let prev_hotkey_down = state
        .hotkey_combo
        .is_some_and(|c| combo_is_held_async(c));

    // 2. Perform potentially slow initial image resize/rotate/cutout BEFORE showing the HWND.
    //    If `clear_on_open` is active, strip local pins from our local copy so the first visible
    //    frame is clean, while deferring the authoritative `ClearOwnPins` action until AFTER the
    //    window is actually shown (so a cancelled open never deletes pins!).
    let clear_on_open_now = state.clear_on_open
        && (state.own_pin_count > 0 || state.pins.iter().any(|p| p.is_local));
    let opened_from_preview = state.opened_from_preview;
    if clear_on_open_now {
        state.pins.retain(|p| !p.is_local);
        state.own_pin_count = 0;
    }
    let rendered = {
        let Ok(mut sc) = cell.scratch.try_borrow_mut() else {
            return;
        };
        render_into_scratch(&mut sc, &state, None, &TacticalHoverTarget::None)
    };
    let Some((layout, synced_hover, x, y, w, h)) = rendered else {
        abort_self_cancel(false);
        return;
    };

    #[cfg(test)]
    {
        let delay = cell
            .rt
            .try_borrow()
            .map_or(0, |rt| rt.pre_show_delay_ms.load(Ordering::Acquire));
        if delay > 0 {
            thread::sleep(Duration::from_millis(delay));
        }
    }

    // 3. Post-render cancellation check IMMEDIATELY BEFORE showing the HWND (Finding #2):
    //    if close() was called, Hold was released, or Esc/Space was pressed during initial resize,
    //    abort with ZERO ShowWindow / UpdateLayeredWindow calls!
    if open_gen_flag.load(Ordering::Acquire) != gen {
        return;
    }
    if state.hold_mode && !state.opened_from_preview {
        if let Some(combo) = state.hotkey_combo {
            if !combo_is_held_async(combo) {
                abort_self_cancel(false);
                return;
            }
        }
    }
    if (!esc_was_down && is_vk_down_async(VK_ESCAPE.0 as i32))
        || (!bound_is_space && !space_was_down && is_vk_down_async(VK_SPACE.0 as i32))
    {
        abort_self_cancel(true);
        return;
    }

    let over_dbd = state.opened_over_dbd;
    let exclude = state.exclude_from_capture;
    let win_x = layout.win_x;
    let win_y = layout.win_y;
    let win_w = layout.win_w as i32;
    let win_h = layout.win_h as i32;

    // 4. Commit visible runtime state FIRST, then drop borrow BEFORE every Win32 call!
    //    Re-verify `open_gen_flag` immediately before flipping `visible`/`is_open_flag` so a
    //    concurrent `close()` cannot be overwritten back to `is_open = true`.
    {
        let Ok(mut rt) = cell.rt.try_borrow_mut() else {
            return;
        };
        if open_gen_flag.load(Ordering::Acquire) != gen {
            return;
        }
        rt.opened_fg = opened_fg;
        rt.opened_at = Instant::now();
        rt.open_key_seen_up = open_key_seen_up;
        rt.prev_hotkey_down = prev_hotkey_down;
        rt.esc_was_down = esc_was_down;
        rt.space_was_down = space_was_down;
        rt.digits_was_down = digits_was_down;
        rt.cursor_pos = None;
        rt.hover_target = synced_hover;
        rt.layout = Some(layout);
        rt.state = Some(state);
        rt.visible = true;
        rt.is_open_flag.store(true, Ordering::Release);
        rt.opened_over_dbd_flag.store(over_dbd, Ordering::Release);
    }

    // 5. Show non-activating layered window — NEVER steals keyboard focus from DBD, NEVER swallows
    //    Space/WASD skill checks, NEVER minimizes Exclusive Fullscreen DBD, NEVER calls ClipCursor!
    apply_exclude_affinity_unborrowed(cell, exclude);
    if let Ok(sc) = cell.scratch.try_borrow() {
        present_scratch_layered(hwnd, &sc, x, y, w, h);
    }
    let _ = ShowWindow(hwnd, SW_SHOWNOACTIVATE);
    let _ = SetWindowPos(
        hwnd,
        HWND_TOPMOST,
        win_x,
        win_y,
        win_w,
        win_h,
        SWP_NOACTIVATE | SWP_SHOWWINDOW,
    );
    if exclude && crate::overlay::supports_exclude_from_capture_os() {
        let _ = SetWindowDisplayAffinity(hwnd, WDA_EXCLUDEFROMCAPTURE);
    }

    // 6. Close any sub-millisecond cancellation race that landed during step 5;
    //    only emit `ClearOwnPins` when the window genuinely opened without cancellation.
    if open_gen_flag.load(Ordering::Acquire) != gen {
        close_now_unborrowed(cell, false, false);
    } else if clear_on_open_now {
        if let Ok(rt) = cell.rt.try_borrow() {
            rt.push_action(TacticalMapAction::ClearOwnPins {
                from_preview: opened_from_preview,
            });
        }
    }
}

/// Non-consuming keyboard & foreground observer (polled at ~8ms ONLY while the tactical map is open;
/// 0% CPU while closed). Because the window is `WS_EX_NOACTIVATE`, DBD retains keyboard focus and
/// receives Space (skill checks!) and WASD directly while we observe Esc / Space / Hold release /
/// Toggle re-press / app switch / 1–7 cleanly.
unsafe fn poll_nonconsuming_input(cell: &TacticalCell) {
    enum PollAction {
        None,
        Close { suppress_reopen: bool },
        Repaint,
    }

    let action = {
        let Ok(mut rt) = cell.rt.try_borrow_mut() else {
            return;
        };
        if !rt.visible {
            return;
        }
        rt.refresh_open_key_seen_up();
        let Some(ref st) = rt.state else {
            return;
        };
        let hold_mode = st.hold_mode && !st.opened_from_preview;
        let opened_from_preview = st.opened_from_preview;
        let hotkey_combo = st.hotkey_combo;
        let bound_is_space = hotkey_combo.is_some_and(|c| c.vk == VK_SPACE.0 as i32);

        // 1. Instant Esc dismissal (rising edge).
        let esc_now = is_vk_down_async(VK_ESCAPE.0 as i32);
        let esc_edge = esc_now && !rt.esc_was_down;
        rt.esc_was_down = esc_now;
        if esc_edge {
            PollAction::Close {
                suppress_reopen: true,
            }
        } else {
            // 2. Instant Space skill-check panic dismissal (DBD receives Space directly!).
            let space_now = is_vk_down_async(VK_SPACE.0 as i32);
            let space_edge = space_now && !rt.space_was_down;
            rt.space_was_down = space_now;
            if space_edge && !bound_is_space {
                PollAction::Close {
                    suppress_reopen: true,
                }
            } else {
                // 3. Hold release or Toggle re-press.
                let hk_down = hotkey_combo.is_some_and(|c| combo_is_held_async(c));
                let hk_edge = hk_down && !rt.prev_hotkey_down;
                rt.prev_hotkey_down = hk_down;
                if hold_mode && hotkey_combo.is_some() && !hk_down {
                    PollAction::Close {
                        suppress_reopen: false,
                    }
                } else if !hold_mode && rt.open_key_seen_up && hk_edge {
                    PollAction::Close {
                        suppress_reopen: true,
                    }
                } else {
                    // 4. Foreground application switch (e.g. Alt+Tab while holding Alt+M):
                    //    close AND latch dismissal until physical key release!
                    let mut fg_switched = false;
                    if rt.opened_at.elapsed() >= Duration::from_millis(80) {
                        let cur_fg = GetForegroundWindow();
                        if !cur_fg.0.is_null() && cur_fg != rt.hwnd && cur_fg != rt.opened_fg {
                            let mut next_pid = 0u32;
                            let _ = GetWindowThreadProcessId(cur_fg, Some(&mut next_pid));
                            let activating_own_app = crate::glass_scene::menu_hwnd()
                                .is_some_and(|m| m == cur_fg)
                                || (next_pid != 0 && next_pid == std::process::id());
                            if should_close_on_deactivate(opened_from_preview, activating_own_app) {
                                fg_switched = true;
                            }
                        }
                    }
                    if fg_switched {
                        PollAction::Close {
                            suppress_reopen: true,
                        }
                    } else {
                        // 5. Non-consuming 1..7 / Numpad 1..7 marker switching (exempting the active
                        //    Hold-mode hotkey's own Ctrl/Alt modifier so default Hold Alt+M works!).
                        let digits_now = sample_digit_keys_async();
                        let mod_busy = digit_hotkey_modifiers_busy(
                            is_vk_down_async(VK_CONTROL.0 as i32),
                            is_vk_down_async(VK_MENU.0 as i32),
                            hold_mode,
                            hotkey_combo,
                        );
                        let mut picked = None;
                        for i in 0..7 {
                            let edge = digits_now[i] && !rt.digits_was_down[i];
                            rt.digits_was_down[i] = digits_now[i];
                            if edge && !mod_busy {
                                let top_vk = 0x31 + i as i32;
                                let num_vk = 0x61 + i as i32;
                                let is_bound = hotkey_combo
                                    .is_some_and(|c| c.vk == top_vk || c.vk == num_vk);
                                if !is_bound {
                                    picked = SwfMapPinKind::from_index(i);
                                }
                            }
                        }
                        if let Some(kind) = picked {
                            if let Some(st_mut) = rt.state.as_mut() {
                                if st_mut.selected_kind != kind {
                                    st_mut.selected_kind = kind;
                                    rt.push_action(TacticalMapAction::SelectKind(kind));
                                    PollAction::Repaint
                                } else {
                                    PollAction::None
                                }
                            } else {
                                PollAction::None
                            }
                        } else {
                            PollAction::None
                        }
                    }
                }
            }
        }
    };

    match action {
        PollAction::None => {}
        PollAction::Close { suppress_reopen } => {
            close_now_unborrowed(cell, suppress_reopen, true);
        }
        PollAction::Repaint => {
            paint_current_unborrowed(cell);
        }
    }
}

#[inline]
fn lparam_xy(lparam: LPARAM) -> (f32, f32) {
    let raw = lparam.0 as u32;
    let x = (raw & 0xFFFF) as i16 as f32;
    let y = ((raw >> 16) & 0xFFFF) as i16 as f32;
    (x, y)
}

unsafe extern "system" fn tactical_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    let ptr = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *const TacticalCell;
    if ptr.is_null() {
        return DefWindowProcW(hwnd, msg, wparam, lparam);
    }
    let cell = &*ptr;

    match msg {
        // NEVER activate or steal foreground focus when clicked!
        WM_MOUSEACTIVATE => LRESULT(MA_NOACTIVATE as isize),
        // Suppress DefWindowProcW system beep on Alt+<key> (default Alt+M) and Alt menu-loop hang!
        WM_SYSCHAR | WM_CHAR => LRESULT(0),
        WM_SYSCOMMAND => {
            if ((wparam.0 & 0xFFF0) as u32) == SC_KEYMENU {
                return LRESULT(0);
            }
            DefWindowProcW(hwnd, msg, wparam, lparam)
        }
        WM_ACTIVATE => {
            let should_close = {
                let Ok(mut rt) = cell.rt.try_borrow_mut() else {
                    return LRESULT(0);
                };
                rt.refresh_open_key_seen_up();
                let state = (wparam.0 & 0xFFFF) as u32;
                if state == WA_INACTIVE && rt.visible && rt.opened_at.elapsed() >= Duration::from_millis(80) {
                    let lp_hwnd = HWND(lparam.0 as *mut _);
                    let next_fg = if !lp_hwnd.0.is_null() {
                        lp_hwnd
                    } else {
                        GetForegroundWindow()
                    };
                    let mut next_pid = 0u32;
                    if !next_fg.0.is_null() {
                        let _ = GetWindowThreadProcessId(next_fg, Some(&mut next_pid));
                    }
                    let activating_own_app = crate::glass_scene::menu_hwnd()
                        .is_some_and(|m| m == next_fg)
                        || (next_pid != 0 && next_pid == std::process::id());
                    let from_preview = rt.state.as_ref().is_some_and(|s| s.opened_from_preview);
                    should_close_on_deactivate(from_preview, activating_own_app)
                } else {
                    false
                }
            };
            if should_close {
                close_now_unborrowed(cell, true, true);
            }
            LRESULT(0)
        }
        WM_KEYDOWN | WM_SYSKEYDOWN => {
            enum KeyOutcome {
                None,
                Close { suppress_reopen: bool },
                Repaint,
            }
            let outcome = {
                let Ok(mut rt) = cell.rt.try_borrow_mut() else {
                    return LRESULT(0);
                };
                if !rt.visible {
                    KeyOutcome::None
                } else {
                    let vk = wparam.0 as i32;
                    let is_repeat = (lparam.0 & (1 << 30)) != 0;
                    if vk == VK_ESCAPE.0 as i32 {
                        KeyOutcome::Close {
                            suppress_reopen: true,
                        }
                    } else {
                        let bound_is_space = rt
                            .state
                            .as_ref()
                            .and_then(|s| s.hotkey_combo)
                            .is_some_and(|c| c.vk == VK_SPACE.0 as i32);
                        if !is_repeat && vk == VK_SPACE.0 as i32 && !bound_is_space {
                            KeyOutcome::Close {
                                suppress_reopen: true,
                            }
                        } else if !is_repeat && key_vk_to_pin_kind(vk).is_some() {
                            let kind = key_vk_to_pin_kind(vk).unwrap();
                            if let Some(st) = rt.state.as_mut() {
                                if st.selected_kind != kind {
                                    st.selected_kind = kind;
                                    rt.push_action(TacticalMapAction::SelectKind(kind));
                                    KeyOutcome::Repaint
                                } else {
                                    KeyOutcome::None
                                }
                            } else {
                                KeyOutcome::None
                            }
                        } else {
                            let is_hold = rt
                                .state
                                .as_ref()
                                .is_some_and(|s| s.hold_mode && !s.opened_from_preview);
                            if !is_repeat
                                && !is_hold
                                && (rt.open_key_seen_up
                                    || rt.opened_at.elapsed() >= Duration::from_millis(120))
                                && rt.hotkey_matches_vk(vk)
                            {
                                KeyOutcome::Close {
                                    suppress_reopen: true,
                                }
                            } else {
                                KeyOutcome::None
                            }
                        }
                    }
                }
            };
            match outcome {
                KeyOutcome::None => {}
                KeyOutcome::Close { suppress_reopen } => {
                    close_now_unborrowed(cell, suppress_reopen, true);
                }
                KeyOutcome::Repaint => {
                    paint_current_unborrowed(cell);
                }
            }
            LRESULT(0)
        }
        WM_KEYUP | WM_SYSKEYUP => {
            let should_close = {
                let Ok(mut rt) = cell.rt.try_borrow_mut() else {
                    return LRESULT(0);
                };
                if !rt.visible {
                    false
                } else {
                    let vk = wparam.0 as i32;
                    let mut close_hold = false;
                    if let Some(combo) = rt.state.as_ref().and_then(|s| s.hotkey_combo) {
                        let is_hold = rt
                            .state
                            .as_ref()
                            .is_some_and(|s| s.hold_mode && !s.opened_from_preview);
                        if vk == combo.vk {
                            rt.open_key_seen_up = true;
                            close_hold = is_hold;
                        } else if is_hold
                            && ((combo.alt && vk == VK_MENU.0 as i32)
                                || (combo.ctrl && vk == VK_CONTROL.0 as i32)
                                || (combo.shift && vk == VK_SHIFT.0 as i32))
                        {
                            close_hold = true;
                        }
                    }
                    close_hold
                }
            };
            if should_close {
                close_now_unborrowed(cell, false, true);
            }
            LRESULT(0)
        }
        WM_MBUTTONDOWN | WM_XBUTTONDOWN => {
            let should_close = {
                let Ok(rt) = cell.rt.try_borrow() else {
                    return LRESULT(0);
                };
                if !rt.visible {
                    false
                } else {
                    rt.consumed_mouse_flag.store(true, Ordering::Release);
                    let vk = if msg == WM_MBUTTONDOWN {
                        0x04
                    } else if ((wparam.0 >> 16) & 0xFFFF) == 1 {
                        0x05
                    } else {
                        0x06
                    };
                    let is_hold = rt
                        .state
                        .as_ref()
                        .is_some_and(|s| s.hold_mode && !s.opened_from_preview);
                    !is_hold && rt.open_key_seen_up && rt.hotkey_matches_vk(vk)
                }
            };
            if should_close {
                close_now_unborrowed(cell, true, true);
            }
            LRESULT(0)
        }
        WM_MBUTTONUP | WM_XBUTTONUP => {
            let should_close = {
                let Ok(mut rt) = cell.rt.try_borrow_mut() else {
                    return LRESULT(0);
                };
                if !rt.visible {
                    false
                } else {
                    let vk = if msg == WM_MBUTTONUP {
                        0x04
                    } else if ((wparam.0 >> 16) & 0xFFFF) == 1 {
                        0x05
                    } else {
                        0x06
                    };
                    let mut close_hold = false;
                    if let Some(combo) = rt.state.as_ref().and_then(|s| s.hotkey_combo) {
                        if vk == combo.vk {
                            rt.open_key_seen_up = true;
                            close_hold = rt
                                .state
                                .as_ref()
                                .is_some_and(|s| s.hold_mode && !s.opened_from_preview);
                        }
                    }
                    close_hold
                }
            };
            if should_close {
                close_now_unborrowed(cell, false, true);
            }
            LRESULT(0)
        }
        WM_MOUSEWHEEL => {
            let repaint = {
                let Ok(mut rt) = cell.rt.try_borrow_mut() else {
                    return LRESULT(0);
                };
                if !rt.visible {
                    false
                } else {
                    let delta = ((wparam.0 >> 16) & 0xFFFF) as i16;
                    if delta != 0 {
                        if let Some(st) = rt.state.as_mut() {
                            st.selected_kind = if delta > 0 {
                                st.selected_kind.prev()
                            } else {
                                st.selected_kind.next()
                            };
                            let next_kind = st.selected_kind;
                            rt.push_action(TacticalMapAction::SelectKind(next_kind));
                            true
                        } else {
                            false
                        }
                    } else {
                        false
                    }
                }
            };
            if repaint {
                paint_current_unborrowed(cell);
            }
            LRESULT(0)
        }
        WM_MOUSEMOVE => {
            let repaint = {
                let Ok(mut rt) = cell.rt.try_borrow_mut() else {
                    return LRESULT(0);
                };
                if !rt.visible {
                    false
                } else {
                    rt.refresh_open_key_seen_up();
                    let pos = lparam_xy(lparam);
                    rt.cursor_pos = Some(pos);
                    if let (Some(ref layout), Some(ref st)) = (&rt.layout, &rt.state) {
                        let next_hover = compute_hover_target(Some(pos), layout, st);
                        if next_hover != rt.hover_target {
                            rt.hover_target = next_hover;
                            true
                        } else {
                            false
                        }
                    } else {
                        false
                    }
                }
            };
            if repaint {
                paint_current_unborrowed(cell);
            }
            LRESULT(0)
        }
        WM_SETCURSOR => {
            let cursor_opt = {
                let Ok(rt) = cell.rt.try_borrow() else {
                    return DefWindowProcW(hwnd, msg, wparam, lparam);
                };
                if rt.visible {
                    let id = match rt.hover_target {
                        TacticalHoverTarget::Pill(_)
                        | TacticalHoverTarget::TempMode
                        | TacticalHoverTarget::PermMode
                        | TacticalHoverTarget::CloseOnPlace
                        | TacticalHoverTarget::ClearOnOpen
                        | TacticalHoverTarget::Clear
                        | TacticalHoverTarget::Close
                        | TacticalHoverTarget::OwnPin(_) => IDC_HAND,
                        TacticalHoverTarget::None => {
                            if let (Some((cx, cy)), Some(ref layout)) = (rt.cursor_pos, &rt.layout) {
                                if point_in_rect(cx, cy, layout.map_rect) {
                                    IDC_CROSS
                                } else {
                                    IDC_ARROW
                                }
                            } else {
                                IDC_CROSS
                            }
                        }
                    };
                    Some(id)
                } else {
                    None
                }
            };
            if let Some(cursor_id) = cursor_opt {
                if let Ok(cur) = LoadCursorW(None, cursor_id) {
                    SetCursor(cur);
                }
                return LRESULT(1);
            }
            DefWindowProcW(hwnd, msg, wparam, lparam)
        }
        WM_LBUTTONDOWN => {
            enum LmbOutcome {
                None,
                PlaceAndClose(TacticalMapAction),
                Close,
                Repaint,
            }
            let outcome = {
                let Ok(mut rt) = cell.rt.try_borrow_mut() else {
                    return LRESULT(0);
                };
                if !rt.visible {
                    LmbOutcome::None
                } else {
                    // Mark mouse click consumed BEFORE closing so 1v1 auto-start suppresses it!
                    rt.consumed_mouse_flag.store(true, Ordering::Release);
                    let (cx, cy) = lparam_xy(lparam);
                    let action = rt
                        .layout
                        .as_ref()
                        .zip(rt.state.as_ref())
                        .and_then(|(l, s)| evaluate_left_click(cx, cy, l, s));
                    let close_on_place = rt.state.as_ref().is_some_and(|s| s.close_on_place);
                    match action {
                        Some(act @ TacticalMapAction::PlacePin { .. }) => {
                            if close_on_place {
                                LmbOutcome::PlaceAndClose(act)
                            } else {
                                rt.push_action(act);
                                LmbOutcome::None
                            }
                        }
                        Some(TacticalMapAction::Closed) => LmbOutcome::Close,
                        Some(TacticalMapAction::SelectKind(kind)) => {
                            if let Some(st) = rt.state.as_mut() {
                                st.selected_kind = kind;
                            }
                            rt.push_action(TacticalMapAction::SelectKind(kind));
                            LmbOutcome::Repaint
                        }
                        Some(TacticalMapAction::SetPermanent(perm)) => {
                            if let Some(st) = rt.state.as_mut() {
                                st.pin_permanent = perm;
                            }
                            rt.push_action(TacticalMapAction::SetPermanent(perm));
                            LmbOutcome::Repaint
                        }
                        Some(TacticalMapAction::SetCloseOnPlace(val)) => {
                            if let Some(st) = rt.state.as_mut() {
                                st.close_on_place = val;
                            }
                            rt.push_action(TacticalMapAction::SetCloseOnPlace(val));
                            LmbOutcome::Repaint
                        }
                        Some(TacticalMapAction::SetClearOnOpen(val)) => {
                            if let Some(st) = rt.state.as_mut() {
                                st.clear_on_open = val;
                            }
                            rt.push_action(TacticalMapAction::SetClearOnOpen(val));
                            LmbOutcome::Repaint
                        }
                        Some(TacticalMapAction::ClearOwnPins { from_preview }) => {
                            if let Some(st) = rt.state.as_mut() {
                                st.pins.retain(|p| !p.is_local);
                                st.own_pin_count = 0;
                            }
                            rt.push_action(TacticalMapAction::ClearOwnPins { from_preview });
                            LmbOutcome::Repaint
                        }
                        _ => LmbOutcome::None,
                    }
                }
            };
            match outcome {
                LmbOutcome::None => {}
                LmbOutcome::PlaceAndClose(act) => {
                    // Queue PlacePin BEFORE close_now_unborrowed so engine processes PlacePin
                    // (with preview flag intact) and immediately follows with Closed.
                    if let Ok(rt) = cell.rt.try_borrow() {
                        rt.push_action(act);
                    }
                    close_now_unborrowed(cell, true, true);
                }
                LmbOutcome::Close => {
                    close_now_unborrowed(cell, true, true);
                }
                LmbOutcome::Repaint => {
                    paint_current_unborrowed(cell);
                }
            }
            LRESULT(0)
        }
        WM_RBUTTONDOWN => {
            let repaint = {
                let Ok(mut rt) = cell.rt.try_borrow_mut() else {
                    return LRESULT(0);
                };
                if !rt.visible {
                    false
                } else {
                    rt.consumed_mouse_flag.store(true, Ordering::Release);
                    let (cx, cy) = lparam_xy(lparam);
                    let action = rt.layout.as_ref().zip(rt.state.as_ref()).and_then(|(l, s)| {
                        evaluate_right_click(
                            cx,
                            cy,
                            l,
                            s.rotation,
                            &s.pins,
                            s.opened_from_preview,
                        )
                    });
                    if let Some(TacticalMapAction::RemovePin {
                        pin_id,
                        from_preview,
                    }) = action
                    {
                        if let Some(st) = rt.state.as_mut() {
                            let before = st.pins.len();
                            st.pins.retain(|p| !(p.is_local && p.id == pin_id));
                            if st.pins.len() < before {
                                st.own_pin_count = st.own_pin_count.saturating_sub(1);
                            }
                        }
                        rt.push_action(TacticalMapAction::RemovePin {
                            pin_id,
                            from_preview,
                        });
                        true
                    } else {
                        false
                    }
                }
            };
            if repaint {
                paint_current_unborrowed(cell);
            }
            LRESULT(0)
        }
        _ => DefWindowProcW(hwnd, msg, wparam, lparam),
    }
}

#[allow(clippy::too_many_arguments)]
fn run_tactical_window_thread(
    cmd: Arc<Mutex<Option<HostCommand>>>,
    actions: Arc<Mutex<(Vec<TacticalMapAction>, u64)>>,
    is_open_flag: Arc<AtomicBool>,
    opened_over_dbd_flag: Arc<AtomicBool>,
    open_gen_flag: Arc<AtomicU64>,
    suppress_reopen_flag: Arc<AtomicBool>,
    consumed_mouse_flag: Arc<AtomicBool>,
    shutdown: Arc<AtomicBool>,
    #[cfg(test)] hwnd_raw: Arc<AtomicIsize>,
    #[cfg(test)] pre_show_delay_ms: Arc<AtomicU64>,
    wake: Option<Arc<WakeEvent>>,
) {
    crate::set_background_thread_priority(false);
    unsafe {
        let hinst: HINSTANCE = GetModuleHandleW(None).unwrap_or_default().into();
        let class_name: Vec<u16> = "DBDOverlaySuiteTacticalMapClass\0".encode_utf16().collect();
        let wc = WNDCLASSW {
            lpfnWndProc: Some(tactical_wnd_proc),
            hInstance: hinst,
            hCursor: LoadCursorW(None, IDC_ARROW).unwrap_or_default(),
            lpszClassName: PCWSTR(class_name.as_ptr()),
            ..Default::default()
        };
        let _ = RegisterClassW(&wc);

        let title_w: Vec<u16> = "DBDOverlaySuite - Tactical Map\0".encode_utf16().collect();
        // WS_EX_NOACTIVATE keeps keyboard focus inside DBD (skill checks & WASD never swallowed,
        // Exclusive Fullscreen never minimized!) while still receiving mouse clicks & hover!
        let ex = WS_EX_NOACTIVATE | WS_EX_LAYERED | WS_EX_TOPMOST | WS_EX_TOOLWINDOW;
        let Ok(hwnd) = CreateWindowExW(
            ex,
            PCWSTR(class_name.as_ptr()),
            PCWSTR(title_w.as_ptr()),
            WS_POPUP,
            0,
            0,
            64,
            64,
            None,
            None,
            hinst,
            None,
        ) else {
            return;
        };
        #[cfg(test)]
        hwnd_raw.store(hwnd.0 as isize, Ordering::Release);

        let cell = Box::new(TacticalCell {
            rt: RefCell::new(WindowRuntime {
                hwnd,
                visible: false,
                exclude_capture: false,
                opened_fg: HWND::default(),
                opened_at: Instant::now(),
                open_key_seen_up: true,
                prev_hotkey_down: false,
                esc_was_down: false,
                space_was_down: false,
                digits_was_down: [false; 7],
                state: None,
                layout: None,
                cursor_pos: None,
                hover_target: TacticalHoverTarget::None,
                actions,
                is_open_flag,
                opened_over_dbd_flag,
                open_gen_flag,
                suppress_reopen_flag,
                consumed_mouse_flag,
                #[cfg(test)]
                pre_show_delay_ms,
            }),
            scratch: RefCell::new(RenderScratch::default()),
        });
        SetWindowLongPtrW(hwnd, GWLP_USERDATA, (&*cell as *const TacticalCell) as isize);

        let mut msg = MSG::default();
        loop {
            if shutdown.load(Ordering::Acquire) {
                break;
            }
            while PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE).as_bool() {
                let _ = TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
            poll_nonconsuming_input(&cell);
            let next_cmd = cmd.lock().ok().and_then(|mut g| g.take());
            if let Some(c) = next_cmd {
                match c {
                    HostCommand::Open { gen, state } => open_with_unborrowed(&cell, gen, *state),
                    HostCommand::Update { ack_seq, state: st } => {
                        let apply = cell.rt.try_borrow().is_ok_and(|rt| {
                            rt.visible && rt.actions.lock().is_ok_and(|q| q.1 == ack_seq)
                        });
                        if apply {
                            let exclude = st.exclude_from_capture;
                            if let Ok(mut rt) = cell.rt.try_borrow_mut() {
                                rt.state = Some(*st);
                            }
                            apply_exclude_affinity_unborrowed(&cell, exclude);
                            paint_current_unborrowed(&cell);
                        }
                    }
                    HostCommand::Close { suppress_reopen } => {
                        close_now_unborrowed(&cell, suppress_reopen, false);
                    }
                }
            }
            if shutdown.load(Ordering::Acquire) {
                break;
            }
            let is_vis = cell.rt.try_borrow().is_ok_and(|rt| rt.visible);
            if let Some(ref w) = wake {
                let handles = [w.0];
                // When hidden: block infinitely (60s) with 0% CPU until woken;
                // when open: 8ms non-consuming keyboard/Hold/Space/Esc poll!
                let timeout_ms = if is_vis { 8 } else { 60_000 };
                let _ = MsgWaitForMultipleObjectsEx(
                    Some(&handles),
                    timeout_ms,
                    QS_ALLINPUT,
                    MWMO_INPUTAVAILABLE,
                );
            } else {
                thread::sleep(Duration::from_millis(if is_vis { 8 } else { 50 }));
            }
        }

        #[cfg(test)]
        hwnd_raw.store(0, Ordering::Release);
        SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
        if let Ok(mut sc) = cell.scratch.try_borrow_mut() {
            sc.cached_pm = None;
            sc.cached_dib = None;
        }
        let _ = DestroyWindow(hwnd);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_state(rotation: i32, pins: Vec<ActivePinView>) -> TacticalMapState {
        TacticalMapState {
            theme: UiTheme::Graphite,
            lang: UiLang::Ru,
            map_title: "Coal Tower".into(),
            map_image: None,
            map_frame: 0,
            rotation,
            transparent_style: false,
            height_pct: 80,
            opacity_pct: 65,
            hold_mode: false,
            pin_ttl_sec: 15,
            pin_permanent: false,
            close_on_place: false,
            clear_on_open: false,
            opened_from_preview: true,
            hotkey_label: "Alt+M".into(),
            hotkey_combo: KeyCombo::parse("Alt+M"),
            selected_kind: SwfMapPinKind::Killer,
            own_pin_count: pins.iter().filter(|p| p.is_local).count(),
            pins,
            incompatible_pin_count: 0,
            party_legend: vec![
                ("Alice".into(), [56, 189, 248]),
                ("Bob".into(), [251, 191, 36]),
            ],
            target_bounds: (0, 0, 1920, 1080),
            opened_over_dbd: false,
            exclude_from_capture: false,
        }
    }

    #[test]
    fn tactical_layout_targets_80_percent_height_scales_cleanly_and_maps_all_controls() {
        let layout = compute_tactical_layout((0, 0, 1920, 1080), 80, 1.0, 0, 15, UiLang::Ru);
        assert_eq!(layout.win_h, 864, "80% of 1080p must be 864px");
        assert!(layout.header_h >= 58.0 && layout.footer_h >= 76.0);

        // Scaling on 1440p and 4K must grow toolbar controls proportionally and keep zero overlap
        let layout_1440 = compute_tactical_layout((0, 0, 2560, 1440), 80, 1.0, 2, 15, UiLang::Ru);
        assert!(
            layout_1440.header_h > layout.header_h && layout_1440.ctrl_font_px > layout.ctrl_font_px,
            "1440p toolbar must scale up cleanly vs 1080p"
        );
        for bounds in [
            (0, 0, 640, 400),
            (0, 0, 1280, 720),
            (0, 0, 1920, 1080),
            (0, 0, 2560, 1440),
            (0, 0, 3840, 2160),
        ] {
            for lang in [UiLang::Ru, UiLang::En] {
                let l = compute_tactical_layout(bounds, 80, 1.0, 3, 15, lang);
                let row = [
                    l.duration_group_rect,
                    l.close_on_place_rect,
                    l.clear_on_open_rect,
                    l.clear_btn_rect,
                ];
                for pair in row.windows(2) {
                    assert!(
                        pair[0].0 + pair[0].2 <= pair[1].0 + 0.5,
                        "bottom controls overlapped on {bounds:?} ({lang:?}): {:?} vs {:?}",
                        pair[0],
                        pair[1]
                    );
                }
                assert!(
                    row[3].0 + row[3].2 <= l.win_w as f32 + 0.5,
                    "clear button overflowed window width on {bounds:?} ({lang:?})"
                );
                assert!(
                    l.temp_mode_rect.0 + l.temp_mode_rect.2 <= l.perm_mode_rect.0 + 0.5,
                    "duration segments overlapped on {bounds:?} ({lang:?})"
                );
            }
        }

        // Clicking map center maps to canonical (0.5, 0.5) at any rotation
        let cx = layout.map_rect.0 + layout.map_rect.2 * 0.5;
        let cy = layout.map_rect.1 + layout.map_rect.3 * 0.5;
        for rot in [0, 90, 180, 270] {
            let mut st = sample_state(rot, Vec::new());
            st.selected_kind = SwfMapPinKind::Generator;
            let act = evaluate_left_click(cx, cy, &layout, &st);
            match act {
                Some(TacticalMapAction::PlacePin {
                    kind,
                    x,
                    y,
                    from_preview,
                }) => {
                    assert_eq!(kind, SwfMapPinKind::Generator);
                    assert!(from_preview);
                    assert!((x - 0.5).abs() < 0.01 && (y - 0.5).abs() < 0.01);
                }
                other => panic!("expected PlacePin, got {other:?}"),
            }
        }

        // Bottom dock controls dispatch cleanly (Clear is no-op when 0 own pins, active when >=1)
        let mut st = sample_state(0, Vec::new());
        let mid = |r: (f32, f32, f32, f32)| (r.0 + r.2 * 0.5, r.1 + r.3 * 0.5);
        let (tx, ty) = mid(layout.temp_mode_rect);
        let (px, py) = mid(layout.perm_mode_rect);
        let (acx, acy) = mid(layout.close_on_place_rect);
        let (cox, coy) = mid(layout.clear_on_open_rect);
        let (clx, cly) = mid(layout.clear_btn_rect);
        assert_eq!(evaluate_left_click(tx, ty, &layout, &st), Some(TacticalMapAction::SetPermanent(false)));
        assert_eq!(evaluate_left_click(px, py, &layout, &st), Some(TacticalMapAction::SetPermanent(true)));
        assert_eq!(evaluate_left_click(acx, acy, &layout, &st), Some(TacticalMapAction::SetCloseOnPlace(true)));
        assert_eq!(evaluate_left_click(cox, coy, &layout, &st), Some(TacticalMapAction::SetClearOnOpen(true)));
        assert_eq!(evaluate_left_click(clx, cly, &layout, &st), None, "Clear button must be no-op with 0 own pins");

        // Off-floor own pin (`own_pin_count == 1` with `pins: []` on current floor) MUST still enable Clear!
        st.own_pin_count = 1;
        assert_eq!(
            evaluate_left_click(clx, cly, &layout, &st),
            Some(TacticalMapAction::ClearOwnPins { from_preview: true }),
            "Clear button must stay enabled when an own pin exists on another floor/diagram"
        );
        st.own_pin_count = 0;

        st.pins.push(ActivePinView {
            id: "own-0".into(),
            peer_id: "me".into(),
            nick: "Max".into(),
            kind: SwfMapPinKind::Killer,
            x: 0.5,
            y: 0.5,
            is_local: true,
            is_permanent: true,
            color_rgb: [56, 189, 248],
            remaining_frac: 1.0,
            fade_alpha: 1.0,
        });
        assert_eq!(
            evaluate_left_click(clx, cly, &layout, &st),
            Some(TacticalMapAction::ClearOwnPins { from_preview: true })
        );

        // Clicking a marker pill selects that marker type instead of placing a pin
        let (target_kind, pill_rect) = layout.kind_pills[2];
        assert_eq!(target_kind, SwfMapPinKind::ThreeGen);
        let (plx, ply) = mid(pill_rect);
        assert_eq!(
            evaluate_left_click(plx, ply, &layout, &st),
            Some(TacticalMapAction::SelectKind(SwfMapPinKind::ThreeGen))
        );

        // Clicking close button closes cleanly
        let (xx, xy) = mid(layout.close_btn_rect);
        assert_eq!(evaluate_left_click(xx, xy, &layout, &st), Some(TacticalMapAction::Closed));
    }

    #[test]
    fn right_click_deletes_only_own_pin_across_rotations_and_renders_all_themes() {
        let own = ActivePinView {
            id: "own-1".into(),
            peer_id: "me".into(),
            nick: "Max".into(),
            kind: SwfMapPinKind::Totem,
            x: 0.25,
            y: 0.30,
            is_local: true,
            is_permanent: false,
            color_rgb: [56, 189, 248],
            remaining_frac: 0.7,
            fade_alpha: 1.0,
        };
        let remote = ActivePinView {
            id: "rem-1".into(),
            peer_id: "other".into(),
            nick: "Anna".into(),
            kind: SwfMapPinKind::Danger,
            x: 0.75,
            y: 0.70,
            is_local: false,
            is_permanent: true,
            color_rgb: [251, 191, 36],
            remaining_frac: 1.0,
            fade_alpha: 1.0,
        };
        let pins = vec![own.clone(), remote.clone()];
        let mut cache = BaseMapCache::default();

        for theme in [UiTheme::Graphite, UiTheme::LiquidGlass, UiTheme::QuietGraphite] {
            for lang in [UiLang::Ru, UiLang::En] {
                let mut st = sample_state(90, pins.clone());
                st.theme = theme;
                st.lang = lang;
                st.pin_permanent = true;
                st.close_on_place = true;
                st.clear_on_open = true;
                st.incompatible_pin_count = 1;
                let (pm, layout, _) = render_tactical_map_frame(&st, None, &mut cache);
                assert_eq!(pm.width(), layout.win_w);
                assert_eq!(pm.height(), layout.win_h);
                assert!(layout.clear_btn_rect.2 > 40.0);

                // Right-click on own pin at rotated 90° location deletes own-1
                let (ru, rv) = crate::swf::canonical_to_rotated(own.x, own.y, 90);
                let ox = layout.map_rect.0 + ru * layout.map_rect.2;
                let oy = layout.map_rect.1 + rv * layout.map_rect.3;
                assert_eq!(
                    evaluate_right_click(ox, oy, &layout, 90, &pins, true),
                    Some(TacticalMapAction::RemovePin {
                        pin_id: "own-1".into(),
                        from_preview: true,
                    })
                );

                // Right-click on teammate's pin must NOT delete it
                let (r2u, r2v) = crate::swf::canonical_to_rotated(remote.x, remote.y, 90);
                let rx = layout.map_rect.0 + r2u * layout.map_rect.2;
                let ry = layout.map_rect.1 + r2v * layout.map_rect.3;
                assert_eq!(evaluate_right_click(rx, ry, &layout, 90, &pins, true), None);
            }
        }
    }

    #[test]
    fn low_opacity_keeps_pins_brighter_than_backdrop_edge_pin_hits_and_deactivate_policy() {
        assert!(!should_close_on_deactivate(true, true));
        assert!(should_close_on_deactivate(true, false));
        assert!(should_close_on_deactivate(false, true));
        assert!(should_close_on_deactivate(false, false));

        for (i, kind) in SwfMapPinKind::ALL.iter().enumerate() {
            assert_eq!(key_vk_to_pin_kind(0x31 + i as i32), Some(*kind));
            assert_eq!(key_vk_to_pin_kind(0x61 + i as i32), Some(*kind));
        }
        assert_eq!(key_vk_to_pin_kind(0x38), None);

        // Hold Mode with default Alt+M must allow 1..7 while Alt is held, yet still reject Ctrl+1..7!
        let alt_m = KeyCombo::parse("Alt+M");
        assert!(!digit_hotkey_modifiers_busy(false, true, true, alt_m));
        assert!(digit_hotkey_modifiers_busy(true, true, true, alt_m));
        assert!(digit_hotkey_modifiers_busy(false, true, false, alt_m));
        let ctrl_m = KeyCombo::parse("Ctrl+M");
        assert!(!digit_hotkey_modifiers_busy(true, false, true, ctrl_m));
        assert!(digit_hotkey_modifiers_busy(false, true, true, ctrl_m));

        let edge_pin = ActivePinView {
            id: "edge-1".into(),
            peer_id: "me".into(),
            nick: "Max".into(),
            kind: SwfMapPinKind::Killer,
            x: 0.0,
            y: 0.0,
            is_local: true,
            is_permanent: false,
            color_rgb: [56, 189, 248],
            remaining_frac: 1.0,
            fade_alpha: 1.0,
        };
        let center_pin = ActivePinView {
            id: "mid-1".into(),
            peer_id: "me".into(),
            nick: "Max".into(),
            kind: SwfMapPinKind::Generator,
            x: 0.5,
            y: 0.5,
            is_local: true,
            is_permanent: true,
            color_rgb: [56, 189, 248],
            remaining_frac: 1.0,
            fade_alpha: 1.0,
        };
        let mut st = sample_state(0, vec![edge_pin, center_pin]);
        st.opacity_pct = 25;
        st.hotkey_label = String::new();
        st.hotkey_combo = None;
        let mut cache = BaseMapCache::default();
        let (pm, layout, _) = render_tactical_map_frame(&st, None, &mut cache);

        let bg_x = (layout.map_rect.0 + layout.map_rect.2 * 0.85) as usize;
        let bg_y = (layout.map_rect.1 + layout.map_rect.3 * 0.15) as usize;
        let bg_alpha = pm.data()[(bg_y * pm.width() as usize + bg_x) * 4 + 3];
        assert!(
            bg_alpha > 0 && bg_alpha <= 80,
            "at 25% opacity, map backdrop must be hit-testable (>0) and ~25% translucent (<=80), got {bg_alpha}"
        );

        let pin_x = (layout.map_rect.0 + layout.map_rect.2 * 0.5) as usize;
        let pin_y = (layout.map_rect.1 + layout.map_rect.3 * 0.5) as usize;
        let pin_alpha = pm.data()[(pin_y * pm.width() as usize + pin_x) * 4 + 3];
        assert!(
            pin_alpha >= 150,
            "at 25% map opacity, active marker disc must stay crisp (>=150 alpha), got {pin_alpha}"
        );

        let badge_r = super::super::pins_render::pin_badge_radius(layout.map_rect, false);
        let (edge_cx, edge_cy) = super::super::pins_render::pin_screen_center(
            &st.pins[0],
            layout.map_rect,
            0,
            layout.win_w as f32,
            layout.win_h as f32,
            badge_r,
            false,
        );
        assert_eq!(
            evaluate_right_click(edge_cx, edge_cy, &layout, 0, &st.pins, true),
            Some(TacticalMapAction::RemovePin {
                pin_id: "edge-1".into(),
                from_preview: true,
            })
        );

        // Bottom-edge pin at (0.5, 1.0) must flip its label pill ABOVE the pin and NEVER bleed
        // into the bottom control dock below `map_rect`!
        let base_empty = sample_state(0, Vec::new());
        let (pm_empty, layout_b, _) = render_tactical_map_frame(&base_empty, None, &mut cache);
        let bottom_pin = ActivePinView {
            id: "bot-1".into(),
            peer_id: "me".into(),
            nick: "BottomEdge".into(),
            kind: SwfMapPinKind::Killer,
            x: 0.5,
            y: 1.0,
            is_local: true,
            is_permanent: true,
            color_rgb: [56, 189, 248],
            remaining_frac: 1.0,
            fade_alpha: 1.0,
        };
        let st_bot = sample_state(0, vec![bottom_pin]);
        let (pm_bot, _, _) = render_tactical_map_frame(&st_bot, None, &mut cache);
        let dock_y = (layout_b.win_h as f32 - layout_b.footer_h).round() as usize;
        let mid_x = (layout_b.map_rect.0 + layout_b.map_rect.2 * 0.5).round() as usize;
        let mut dock_bleed = 0usize;
        for y in dock_y..(dock_y + 20).min(pm_bot.height() as usize) {
            for x in mid_x.saturating_sub(50)..(mid_x + 50).min(pm_bot.width() as usize) {
                let idx = (y * pm_bot.width() as usize + x) * 4;
                if pm_empty.data()[idx..idx + 4] != pm_bot.data()[idx..idx + 4] {
                    dock_bleed += 1;
                }
            }
        }
        assert_eq!(
            dock_bleed, 0,
            "bottom-edge pin pill must flip above pin and never overlap the bottom control dock"
        );
    }

    #[test]
    fn tactical_host_nonactivating_hwnd_open_cancel_race_reentrancy_and_input_controls() {
        use windows::Win32::UI::WindowsAndMessaging::{
            IsWindowVisible, SendMessageW, GWL_EXSTYLE,
        };

        let host = TacticalMapHost::spawn();
        let wait_hwnd = || {
            let t0 = Instant::now();
            while t0.elapsed() < Duration::from_secs(2) {
                if let Some(h) = host.test_hwnd() {
                    return h;
                }
                thread::sleep(Duration::from_millis(5));
            }
            panic!("TacticalMapHost failed to create Win32 HWND");
        };
        let hwnd = wait_hwnd();

        // 1. Finding #1: Window MUST be non-activating (WS_EX_NOACTIVATE) and return MA_NOACTIVATE
        //    on WM_MOUSEACTIVATE so DBD never loses keyboard focus or swallows Space skill checks!
        unsafe {
            let ex = GetWindowLongPtrW(hwnd, GWL_EXSTYLE) as u32;
            assert_ne!(
                ex & WS_EX_NOACTIVATE.0,
                0,
                "Tactical map HWND must carry WS_EX_NOACTIVATE (ex={ex:#x})"
            );
            let ma = SendMessageW(hwnd, WM_MOUSEACTIVATE, WPARAM(0), LPARAM(0));
            assert_eq!(
                ma,
                LRESULT(MA_NOACTIVATE as isize),
                "WM_MOUSEACTIVATE must return MA_NOACTIVATE"
            );
        }

        let make_offscreen_state = || {
            let mut st = sample_state(0, Vec::new());
            st.target_bounds = (-4000, -4000, 1280, 720);
            st.opened_from_preview = true;
            st
        };

        // 2. Finding #2 + clear_on_open cancellation safety: cancelling an open mid-render MUST NOT
        //    show the HWND, flip is_open=true, or emit ClearOwnPins!
        let sample_own_pin = ActivePinView {
            id: "cancel-own-1".into(),
            peer_id: "me".into(),
            nick: "Max".into(),
            kind: SwfMapPinKind::Totem,
            x: 0.4,
            y: 0.4,
            is_local: true,
            is_permanent: true,
            color_rgb: [56, 189, 248],
            remaining_frac: 1.0,
            fade_alpha: 1.0,
        };
        let mut st_cancel = make_offscreen_state();
        st_cancel.clear_on_open = true;
        st_cancel.pins = vec![sample_own_pin.clone()];
        host.set_test_pre_show_delay_ms(80);
        host.open(st_cancel);
        thread::sleep(Duration::from_millis(20));
        host.close(true);
        thread::sleep(Duration::from_millis(120));
        assert!(!host.is_open(), "cancelled open must remain closed");
        assert!(
            host.is_reopen_suppressed(),
            "dismissed close must latch reopen suppression atomically"
        );
        unsafe {
            assert!(
                !IsWindowVisible(hwnd).as_bool(),
                "cancelled open MUST NEVER show the HWND after rendering finishes"
            );
        }
        assert!(
            !host
                .take_actions()
                .iter()
                .any(|a| matches!(a, TacticalMapAction::ClearOwnPins { .. })),
            "cancelled open must NEVER emit ClearOwnPins"
        );
        host.set_test_pre_show_delay_ms(0);
        host.clear_reopen_suppression();

        let open_and_wait = |st: TacticalMapState| {
            host.open(st);
            let t0 = Instant::now();
            while t0.elapsed() < Duration::from_secs(2) {
                if host.is_open() && unsafe { IsWindowVisible(hwnd).as_bool() } {
                    return;
                }
                thread::sleep(Duration::from_millis(5));
            }
            panic!("TacticalMapHost did not open");
        };

        // 3. Opening tactical map MUST NOT steal foreground focus from current foreground window!
        let fg_before = unsafe { GetForegroundWindow() };
        open_and_wait(make_offscreen_state());
        let fg_after = unsafe { GetForegroundWindow() };
        assert_ne!(
            fg_after, hwnd,
            "Opening non-activating tactical map must NEVER steal foreground focus"
        );
        if !fg_before.0.is_null() {
            assert_eq!(fg_after, fg_before);
        }

        unsafe {
            let r_syschar = SendMessageW(hwnd, WM_SYSCHAR, WPARAM('m' as usize), LPARAM(0));
            assert_eq!(r_syschar, LRESULT(0));
            let r_sysmenu =
                SendMessageW(hwnd, WM_SYSCOMMAND, WPARAM(SC_KEYMENU as usize), LPARAM(0));
            assert_eq!(r_sysmenu, LRESULT(0));

            let _ = SendMessageW(hwnd, WM_KEYDOWN, WPARAM(0x63), LPARAM(0));
            let wheel_down = ((-120i16 as u16) as usize) << 16;
            let _ = SendMessageW(hwnd, WM_MOUSEWHEEL, WPARAM(wheel_down), LPARAM(0));

            // Spacebar closes cleanly AND latches reopen suppression!
            let _ = SendMessageW(hwnd, WM_KEYDOWN, WPARAM(VK_SPACE.0 as usize), LPARAM(0));
        }
        assert!(!host.is_open(), "Space must immediately close tactical map");
        assert!(host.is_reopen_suppressed(), "Space close must latch reopen suppression");
        host.clear_reopen_suppression();
        let actions = host.take_actions();
        assert!(actions.contains(&TacticalMapAction::SelectKind(SwfMapPinKind::ThreeGen)));
        assert!(actions.contains(&TacticalMapAction::SelectKind(SwfMapPinKind::Pallet)));
        assert!(actions.contains(&TacticalMapAction::Closed));

        // 4. Esc immediately closes & latches suppression.
        open_and_wait(make_offscreen_state());
        unsafe {
            let _ = SendMessageW(hwnd, WM_KEYDOWN, WPARAM(VK_ESCAPE.0 as usize), LPARAM(0));
        }
        assert!(!host.is_open(), "Esc must immediately close tactical map");
        assert!(host.is_reopen_suppressed());
        host.clear_reopen_suppression();
        assert!(host.take_actions().contains(&TacticalMapAction::Closed));

        // 5. Preview stays open on WA_INACTIVE to own-process HWND, while non-preview closes & latches!
        open_and_wait(make_offscreen_state());
        thread::sleep(Duration::from_millis(90));
        unsafe {
            let _ = SendMessageW(
                hwnd,
                WM_ACTIVATE,
                WPARAM(WA_INACTIVE as usize),
                LPARAM(hwnd.0 as isize),
            );
        }
        assert!(
            host.is_open(),
            "Preview must remain open when activating own-process settings window"
        );

        // 6. Default stay-open behavior (`close_on_place == false`): LMB places a pin, keeps the
        //    tactical map OPEN, does NOT latch reopen suppression, and sets consumed_mouse_click!
        let st_lmb = make_offscreen_state();
        let layout = compute_tactical_layout(
            st_lmb.target_bounds,
            st_lmb.height_pct,
            1.0,
            0,
            st_lmb.pin_ttl_sec,
            st_lmb.lang,
        );
        let cx = (layout.map_rect.0 + layout.map_rect.2 * 0.5).round() as u32;
        let cy = (layout.map_rect.1 + layout.map_rect.3 * 0.5).round() as u32;
        let lp = LPARAM(((cy << 16) | (cx & 0xFFFF)) as isize);
        unsafe {
            let _ = SendMessageW(hwnd, WM_LBUTTONDOWN, WPARAM(1), lp);
        }
        assert!(
            host.is_open(),
            "LMB pin placement must keep tactical map open by default (close_on_place=false)"
        );
        assert!(
            !host.is_reopen_suppressed(),
            "stay-open pin placement must not latch reopen suppression"
        );
        assert!(
            host.take_consumed_mouse_click(),
            "LMB click on tactical map must set consumed_mouse_click for 1v1 timer suppression"
        );
        let placed = host.take_actions();
        assert!(
            placed.iter().any(|a| matches!(a, TacticalMapAction::PlacePin { x, y, .. } if (*x - 0.5).abs() < 0.02 && (*y - 0.5).abs() < 0.02)),
            "expected PlacePin near map center, got {placed:?}"
        );
        assert!(!placed.contains(&TacticalMapAction::Closed));

        // 7. Clicking bottom dock controls toggles Permanent / Auto-close / Clear-on-open inline,
        //    and with Auto-close ON, the next LMB pin placement closes & latches suppression!
        let perm_x = (layout.perm_mode_rect.0 + layout.perm_mode_rect.2 * 0.5).round() as u32;
        let perm_y = (layout.perm_mode_rect.1 + layout.perm_mode_rect.3 * 0.5).round() as u32;
        let ac_x = (layout.close_on_place_rect.0 + layout.close_on_place_rect.2 * 0.5).round() as u32;
        let ac_y = (layout.close_on_place_rect.1 + layout.close_on_place_rect.3 * 0.5).round() as u32;
        let co_x = (layout.clear_on_open_rect.0 + layout.clear_on_open_rect.2 * 0.5).round() as u32;
        let co_y = (layout.clear_on_open_rect.1 + layout.clear_on_open_rect.3 * 0.5).round() as u32;
        unsafe {
            let _ = SendMessageW(hwnd, WM_LBUTTONDOWN, WPARAM(1), LPARAM(((perm_y << 16) | (perm_x & 0xFFFF)) as isize));
            let _ = SendMessageW(hwnd, WM_LBUTTONDOWN, WPARAM(1), LPARAM(((co_y << 16) | (co_x & 0xFFFF)) as isize));
            let _ = SendMessageW(hwnd, WM_LBUTTONDOWN, WPARAM(1), LPARAM(((ac_y << 16) | (ac_x & 0xFFFF)) as isize));
            let _ = SendMessageW(hwnd, WM_LBUTTONDOWN, WPARAM(1), lp);
        }
        assert!(
            !host.is_open(),
            "LMB pin placement with close_on_place=true must auto-close tactical map immediately"
        );
        assert!(
            host.is_reopen_suppressed(),
            "auto-close pin placement must latch reopen suppression"
        );
        let toggled = host.take_actions();
        assert!(toggled.contains(&TacticalMapAction::SetPermanent(true)));
        assert!(toggled.contains(&TacticalMapAction::SetClearOnOpen(true)));
        assert!(toggled.contains(&TacticalMapAction::SetCloseOnPlace(true)));
        assert!(toggled.iter().any(|a| matches!(a, TacticalMapAction::PlacePin { .. })));
        assert!(toggled.contains(&TacticalMapAction::Closed));

        // 8. Successful open with `clear_on_open = true` and an existing own pin emits
        //    `ClearOwnPins { from_preview: true }` once the window genuinely opens, and a stale
        //    `host.update(...)` sent before `take_actions()` MUST NOT resurrect cleared pins or
        //    clobber an inline `SelectKind` pill click!
        host.clear_reopen_suppression();
        let mut st_clear_open = make_offscreen_state();
        st_clear_open.clear_on_open = true;
        st_clear_open.pins = vec![sample_own_pin];
        open_and_wait(st_clear_open.clone());
        // Simulate stale same-tick engine `update()` arriving BEFORE `take_actions()` drained ClearOwnPins:
        host.update(st_clear_open.clone());
        thread::sleep(Duration::from_millis(25));
        let clear_x = (layout.clear_btn_rect.0 + layout.clear_btn_rect.2 * 0.5).round() as u32;
        let clear_y = (layout.clear_btn_rect.1 + layout.clear_btn_rect.3 * 0.5).round() as u32;
        unsafe {
            // Clicking "Clear mine" right now must be a NO-OP (0 own pins left — stale Update was dropped!).
            let _ = SendMessageW(
                hwnd,
                WM_LBUTTONDOWN,
                WPARAM(1),
                LPARAM(((clear_y << 16) | (clear_x & 0xFFFF)) as isize),
            );
        }
        let clear_acts = host.take_actions();
        assert_eq!(
            clear_acts
                .iter()
                .filter(|a| matches!(a, TacticalMapAction::ClearOwnPins { from_preview: true }))
                .count(),
            1,
            "stale pre-drain Update must NOT resurrect cleared pins (got {clear_acts:?})"
        );

        // Select Totem (pill index 4), then send a stale `update()` with `selected_kind = Killer`
        // BEFORE draining `SelectKind(Totem)`, then click map center -> MUST place Totem, NOT Killer!
        let (_, totem_rect) = layout.kind_pills[SwfMapPinKind::Totem.index()];
        let tx = (totem_rect.0 + totem_rect.2 * 0.5).round() as u32;
        let ty = (totem_rect.1 + totem_rect.3 * 0.5).round() as u32;
        unsafe {
            let _ = SendMessageW(
                hwnd,
                WM_LBUTTONDOWN,
                WPARAM(1),
                LPARAM(((ty << 16) | (tx & 0xFFFF)) as isize),
            );
        }
        let mut stale_killer = make_offscreen_state();
        stale_killer.selected_kind = SwfMapPinKind::Killer;
        host.update(stale_killer);
        thread::sleep(Duration::from_millis(25));
        unsafe {
            let _ = SendMessageW(hwnd, WM_LBUTTONDOWN, WPARAM(1), lp);
        }
        let seq_acts = host.take_actions();
        assert!(
            seq_acts.iter().any(|a| matches!(a, TacticalMapAction::PlacePin { kind: SwfMapPinKind::Totem, .. })),
            "stale Update must NOT clobber inline SelectKind(Totem) before map click (got {seq_acts:?})"
        );

        // 9. Off-floor `clear_on_open` (`pins` empty on current floor, `own_pin_count == 1`)
        //    MUST still emit `ClearOwnPins` when the tactical window opens!
        host.close(false);
        thread::sleep(Duration::from_millis(25));
        let _ = host.take_actions();
        let mut st_off_floor = make_offscreen_state();
        st_off_floor.clear_on_open = true;
        st_off_floor.pins = Vec::new();
        st_off_floor.own_pin_count = 1;
        open_and_wait(st_off_floor);
        let off_floor_acts = host.take_actions();
        assert!(
            off_floor_acts
                .iter()
                .any(|a| matches!(a, TacticalMapAction::ClearOwnPins { from_preview: true })),
            "clear_on_open must still emit ClearOwnPins when own pin is on another floor (got {off_floor_acts:?})"
        );

        drop(host);
    }
}
