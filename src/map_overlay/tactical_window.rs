use std::cell::RefCell;
use std::sync::atomic::{AtomicBool, AtomicI32, AtomicIsize, AtomicU64, AtomicU8, Ordering};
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
use windows::Win32::System::Threading::{CreateEventW, GetCurrentThreadId, SetEvent};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetAsyncKeyState, VK_CONTROL, VK_ESCAPE, VK_F4, VK_MENU, VK_SHIFT,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CallNextHookEx, CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, GetCursorPos,
    GetForegroundWindow, GetMessageW, GetWindowLongPtrW, GetWindowThreadProcessId, IsIconic,
    LoadCursorW, MsgWaitForMultipleObjectsEx, PeekMessageW, PostMessageW, PostThreadMessageW,
    RegisterClassW, SetCursor, SetWindowDisplayAffinity, SetWindowLongPtrW, SetWindowPos,
    SetWindowsHookExW, ShowWindow, TranslateMessage, UnhookWindowsHookEx, UpdateLayeredWindow,
    GWLP_USERDATA, HC_ACTION, HCURSOR, HHOOK, HWND_TOPMOST, IDC_ARROW, IDC_CROSS, IDC_HAND,
    LLMHF_INJECTED, LLMHF_LOWER_IL_INJECTED, MA_NOACTIVATE, MSG, MSLLHOOKSTRUCT,
    MWMO_INPUTAVAILABLE, PM_NOREMOVE, PM_REMOVE, QS_ALLINPUT, SC_KEYMENU, SWP_NOACTIVATE,
    SWP_SHOWWINDOW, SW_HIDE, ULW_ALPHA, WDA_EXCLUDEFROMCAPTURE, WDA_NONE, WH_MOUSE_LL, WM_APP,
    WM_CHAR, WM_CLOSE, WM_KEYDOWN, WM_KEYUP, WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MBUTTONDOWN,
    WM_MBUTTONUP, WM_MOUSEACTIVATE, WM_MOUSEHWHEEL, WM_MOUSEMOVE, WM_MOUSEWHEEL, WM_QUIT,
    WM_RBUTTONDOWN, WM_RBUTTONUP, WM_SETCURSOR, WM_SYSCHAR, WM_SYSCOMMAND, WM_SYSKEYDOWN,
    WM_SYSKEYUP, WM_XBUTTONDOWN, WM_XBUTTONUP, WNDCLASSW, WS_EX_LAYERED, WS_EX_NOACTIVATE,
    WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_POPUP,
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
    pub expected_dbd: Option<(isize, u32)>,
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
    pub title_strip_h: f32,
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
    let ui_scale = ((gh as f32 / 1080.0).min(win_h as f32 / 640.0)).clamp(0.82, 1.85);

    let header_h = (72.0 * ui_scale).round();
    let title_strip_h = (30.0 * ui_scale).round();
    let ctrl_row_h = (56.0 * ui_scale).round();
    let hint_row_h = (38.0 * ui_scale).round();
    let footer_h = ctrl_row_h + hint_row_h;
    let pad = (14.0 * ui_scale).round();
    let map_pad_top = (6.0 * ui_scale).round();
    let map_pad_bot = (12.0 * ui_scale).round();

    let avail_map_h =
        (win_h as f32 - header_h - title_strip_h - footer_h - map_pad_top - map_pad_bot).max(160.0);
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

    let min_toolbar_w = (940.0 * ui_scale).round();
    let win_w = (map_w + pad * 2.0)
        .max(min_toolbar_w)
        .min(max_win_w)
        .round() as u32;
    let map_x = ((win_w as f32 - map_w) * 0.5).floor();
    let map_y = header_h + title_strip_h + map_pad_top + ((avail_map_h - map_h) * 0.5).floor();
    let map_rect = (map_x, map_y, map_w.round().max(64.0), map_h.round().max(64.0));

    let win_x = gx + (gw - win_w as i32) / 2;
    let win_y = gy + (gh - win_h as i32) / 2;

    // Top bar: prominent Close `×` on the far right + 7 roomy marker-type selector buttons
    let close_size = (46.0 * ui_scale).round();
    let close_y = ((header_h - close_size) * 0.5).round();
    let close_btn_rect = (win_w as f32 - pad - close_size, close_y, close_size, close_size);

    let fb = fonts();
    let right_limit = close_btn_rect.0 - (12.0 * ui_scale).round();
    let left_start = pad;
    let pills_avail = (right_limit - left_start).max(260.0);
    let gap = (8.0 * ui_scale).round();
    let pill_h = (48.0 * ui_scale).round();
    let pill_y = ((header_h - pill_h) * 0.5).round();
    let pill_font = 16.0 * ui_scale;

    let mut desired_widths = [0.0_f32; 7];
    let mut sum_w = 0.0_f32;
    for (i, kind) in SwfMapPinKind::ALL.iter().enumerate() {
        let tw = measure_text(&fb.ui_bold, kind.short_label(lang), pill_font);
        let w = ((56.0 * ui_scale) + tw + (16.0 * ui_scale))
            .clamp(88.0 * ui_scale, 168.0 * ui_scale);
        desired_widths[i] = w;
        sum_w += w;
    }
    let total_gaps = gap * 6.0;
    let compact_icons_only = sum_w + total_gaps > pills_avail + 64.0 * ui_scale;
    let pill_widths: [f32; 7] = if compact_icons_only {
        let each = ((pills_avail - total_gaps) / 7.0).clamp(42.0 * ui_scale, 84.0 * ui_scale);
        [each; 7]
    } else {
        let scale = ((pills_avail - total_gaps) / sum_w.max(1.0)).min(1.0);
        let mut arr = [0.0_f32; 7];
        for i in 0..7 {
            arr[i] = (desired_widths[i] * scale).floor().max(52.0 * ui_scale);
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
    let btn_h = (42.0 * ui_scale).round();
    let btn_y = (footer_top + (ctrl_row_h - btn_h) * 0.5).round();
    let ctrl_avail = (win_w as f32 - pad * 2.0).max(300.0);
    let ctrl_gap = (10.0 * ui_scale).round();
    let seg_pad = (3.5 * ui_scale).round();
    let seg_inner_h = (btn_h - seg_pad * 2.0).max(24.0);

    let measure_row = |font_px: f32, compact: bool| -> (f32, f32, f32, f32, f32) {
        let (temp_l, perm_l, close_l, clear_open_l, clear_l) =
            tactical_control_labels(lang, pin_ttl_sec, own_pin_count, compact);
        let pad_seg_x = (22.0 * ui_scale).max(14.0);
        let pad_tog_x = (34.0 * ui_scale).max(24.0);
        let pad_clr_x = (26.0 * ui_scale).max(16.0);
        let w_temp = (measure_text(&fb.ui_bold, &temp_l, font_px) + pad_seg_x).ceil();
        let w_perm = (measure_text(&fb.ui_bold, perm_l, font_px) + pad_seg_x).ceil();
        let w_close = (measure_text(&fb.ui_bold, close_l, font_px) + pad_tog_x).ceil();
        let w_clear_open = (measure_text(&fb.ui_bold, clear_open_l, font_px) + pad_tog_x).ceil();
        let w_clear = (measure_text(&fb.ui_bold, &clear_l, font_px) + pad_clr_x).ceil();
        (w_temp, w_perm, w_close, w_clear_open, w_clear)
    };

    let base_ctrl_font = 15.2 * ui_scale;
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
        title_strip_h,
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

/// Revalidates whether the current foreground window still authorizes showing the non-activating
/// tactical map after rendering finishes (prevents Alt+Tab during opening from showing over
/// Discord/browser or erasing pins).
#[inline]
fn is_foreground_valid_for_open(
    opened_from_preview: bool,
    opened_over_dbd: bool,
    expected_dbd_hwnd: isize,
    initial_fg: isize,
    current_fg: isize,
    current_fg_is_verified_dbd: bool,
) -> bool {
    if opened_from_preview {
        return true;
    }
    if opened_over_dbd {
        if current_fg == 0 {
            return false;
        }
        if expected_dbd_hwnd != 0 {
            return current_fg == expected_dbd_hwnd && current_fg_is_verified_dbd;
        }
        return current_fg_is_verified_dbd;
    }
    !current_fg_is_verified_dbd && current_fg == initial_fg
}

/// Pure foreground observer policy for a non-activating (`WS_EX_NOACTIVATE`) tactical map:
/// - Over DBD: DBD keeps real foreground focus (audio stays live, Space reaches skillchecks);
///   if foreground leaves `opened_fg` (Alt+Tab, Win key, DBD exit/minimize), close immediately.
/// - Preview: stay open while own-process Settings window or original foreground is active;
///   close if user switches to an unrelated external app.
#[inline]
fn should_close_on_foreground_poll_noactivate(
    opened_from_preview: bool,
    opened_over_dbd: bool,
    cur_fg: isize,
    opened_fg: isize,
    activating_own_app: bool,
) -> bool {
    if opened_over_dbd {
        return cur_fg != opened_fg || opened_fg == 0;
    }
    if cur_fg == 0 || cur_fg == opened_fg {
        return false;
    }
    should_close_on_deactivate(opened_from_preview, activating_own_app)
}

// ── Scoped Win32 WH_MOUSE_LL Camera/Click Blocker (EAC-safe, process-local, O(1)) ────────

const HOOK_BIT_LMB: u8 = 1 << 0;
const HOOK_BIT_RMB: u8 = 1 << 1;
const HOOK_BIT_MMB: u8 = 1 << 2;
const HOOK_BIT_X1: u8 = 1 << 3;
const HOOK_BIT_X2: u8 = 1 << 4;

const WM_APP_HOOK_MOVE: u32 = WM_APP + 0x41;
const WM_APP_HOOK_MOUSE: u32 = WM_APP + 0x42;
const WM_APP_HOOK_WHEEL: u32 = WM_APP + 0x43;
const WM_APP_HOOK_FG_LOST: u32 = WM_APP + 0x44;

const HOOK_BTN_LMB_DOWN: usize = 1;
const HOOK_BTN_RMB_DOWN: usize = 2;
const HOOK_BTN_MMB_DOWN: usize = 3;
const HOOK_BTN_X1_DOWN: usize = 4;
const HOOK_BTN_X2_DOWN: usize = 5;
const HOOK_BTN_MMB_UP: usize = 6;
const HOOK_BTN_X1_UP: usize = 7;
const HOOK_BTN_X2_UP: usize = 8;

static HOOK_ACTIVE: AtomicBool = AtomicBool::new(false);
static HOOK_EXPECTED_DBD_HWND: AtomicIsize = AtomicIsize::new(0);
static HOOK_TARGET_HWND: AtomicIsize = AtomicIsize::new(0);
static HOOK_WIN_X: AtomicI32 = AtomicI32::new(0);
static HOOK_WIN_Y: AtomicI32 = AtomicI32::new(0);
static HOOK_WIN_W: AtomicI32 = AtomicI32::new(64);
static HOOK_WIN_H: AtomicI32 = AtomicI32::new(64);
static HOOK_VIRT_X: AtomicI32 = AtomicI32::new(0);
static HOOK_VIRT_Y: AtomicI32 = AtomicI32::new(0);
static HOOK_CONSUMED_BUTTONS: AtomicU8 = AtomicU8::new(0);
static HOOK_MOVE_POSTED: AtomicBool = AtomicBool::new(false);
static HOOK_FG_LOST_POSTED: AtomicBool = AtomicBool::new(false);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum LlHookPost {
    None,
    Move,
    MouseBtn(usize, (i32, i32)),
    Wheel(i16),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct LlMouseDecision {
    swallow: bool,
    next_virt_pos: (i32, i32),
    next_consumed_buttons: u8,
    notify_fg_lost: bool,
    post: LlHookPost,
}

/// Pure low-level mouse hook decision engine.
/// - Immediately passes through (`swallow = false`, `notify_fg_lost = true`) whenever live
///   foreground no longer matches the verified DBD HWND so desktop cursor can NEVER freeze!
/// - Passes through injected events (`LLMHF_INJECTED` / `LLMHF_LOWER_IL_INJECTED`).
/// - Swallows `WM_MOUSEMOVE` (freezing DBD camera in FSE & Borderless) while deriving exact
///   relative hardware deltas from `pt - os_pt` and clamping the virtual cursor to the map window.
/// - Swallows button-downs (preventing swings/heals) and tracks `consumed_buttons` so releasing
///   a button that was ALREADY held before the map opened (e.g. M1 on a generator) passes cleanly
///   to DBD without sticking!
#[allow(clippy::too_many_arguments)]
fn evaluate_ll_mouse_event(
    active: bool,
    fg_matches_dbd: bool,
    injected: bool,
    msg: u32,
    mouse_data_hi: u16,
    pt: (i32, i32),
    os_pt: (i32, i32),
    win_rect: (i32, i32, i32, i32),
    virt_pos: (i32, i32),
    consumed_buttons: u8,
) -> LlMouseDecision {
    let passthrough = LlMouseDecision {
        swallow: false,
        next_virt_pos: virt_pos,
        next_consumed_buttons: consumed_buttons,
        notify_fg_lost: false,
        post: LlHookPost::None,
    };
    if !active {
        return passthrough;
    }
    if !fg_matches_dbd {
        return LlMouseDecision {
            notify_fg_lost: true,
            ..passthrough
        };
    }
    if injected {
        return passthrough;
    }
    let (wx, wy, ww, wh) = win_rect;
    let max_x = wx.saturating_add(ww.max(1) - 1);
    let max_y = wy.saturating_add(wh.max(1) - 1);
    let clamp_xy = |(vx, vy): (i32, i32)| (vx.clamp(wx, max_x), vy.clamp(wy, max_y));
    let local_xy = |v: (i32, i32)| (v.0.saturating_sub(wx), v.1.saturating_sub(wy));

    match msg {
        WM_MOUSEMOVE => {
            let dx = pt.0.saturating_sub(os_pt.0);
            let dy = pt.1.saturating_sub(os_pt.1);
            let next_v = clamp_xy((virt_pos.0.saturating_add(dx), virt_pos.1.saturating_add(dy)));
            LlMouseDecision {
                swallow: true,
                next_virt_pos: next_v,
                next_consumed_buttons: consumed_buttons,
                notify_fg_lost: false,
                post: if next_v != virt_pos {
                    LlHookPost::Move
                } else {
                    LlHookPost::None
                },
            }
        }
        WM_LBUTTONDOWN => {
            let v = clamp_xy(virt_pos);
            LlMouseDecision {
                swallow: true,
                next_virt_pos: v,
                next_consumed_buttons: consumed_buttons | HOOK_BIT_LMB,
                notify_fg_lost: false,
                post: LlHookPost::MouseBtn(HOOK_BTN_LMB_DOWN, local_xy(v)),
            }
        }
        WM_LBUTTONUP => {
            let was_consumed = (consumed_buttons & HOOK_BIT_LMB) != 0;
            LlMouseDecision {
                swallow: was_consumed,
                next_virt_pos: virt_pos,
                next_consumed_buttons: consumed_buttons & !HOOK_BIT_LMB,
                notify_fg_lost: false,
                post: LlHookPost::None,
            }
        }
        WM_RBUTTONDOWN => {
            let v = clamp_xy(virt_pos);
            LlMouseDecision {
                swallow: true,
                next_virt_pos: v,
                next_consumed_buttons: consumed_buttons | HOOK_BIT_RMB,
                notify_fg_lost: false,
                post: LlHookPost::MouseBtn(HOOK_BTN_RMB_DOWN, local_xy(v)),
            }
        }
        WM_RBUTTONUP => {
            let was_consumed = (consumed_buttons & HOOK_BIT_RMB) != 0;
            LlMouseDecision {
                swallow: was_consumed,
                next_virt_pos: virt_pos,
                next_consumed_buttons: consumed_buttons & !HOOK_BIT_RMB,
                notify_fg_lost: false,
                post: LlHookPost::None,
            }
        }
        WM_MBUTTONDOWN => {
            let v = clamp_xy(virt_pos);
            LlMouseDecision {
                swallow: true,
                next_virt_pos: v,
                next_consumed_buttons: consumed_buttons | HOOK_BIT_MMB,
                notify_fg_lost: false,
                post: LlHookPost::MouseBtn(HOOK_BTN_MMB_DOWN, local_xy(v)),
            }
        }
        WM_MBUTTONUP => {
            let was_consumed = (consumed_buttons & HOOK_BIT_MMB) != 0;
            let v = clamp_xy(virt_pos);
            LlMouseDecision {
                swallow: was_consumed,
                next_virt_pos: v,
                next_consumed_buttons: consumed_buttons & !HOOK_BIT_MMB,
                notify_fg_lost: false,
                post: LlHookPost::MouseBtn(HOOK_BTN_MMB_UP, local_xy(v)),
            }
        }
        WM_XBUTTONDOWN => {
            let (bit, code) = if mouse_data_hi == 1 {
                (HOOK_BIT_X1, HOOK_BTN_X1_DOWN)
            } else {
                (HOOK_BIT_X2, HOOK_BTN_X2_DOWN)
            };
            let v = clamp_xy(virt_pos);
            LlMouseDecision {
                swallow: true,
                next_virt_pos: v,
                next_consumed_buttons: consumed_buttons | bit,
                notify_fg_lost: false,
                post: LlHookPost::MouseBtn(code, local_xy(v)),
            }
        }
        WM_XBUTTONUP => {
            let (bit, code) = if mouse_data_hi == 1 {
                (HOOK_BIT_X1, HOOK_BTN_X1_UP)
            } else {
                (HOOK_BIT_X2, HOOK_BTN_X2_UP)
            };
            let was_consumed = (consumed_buttons & bit) != 0;
            let v = clamp_xy(virt_pos);
            LlMouseDecision {
                swallow: was_consumed,
                next_virt_pos: v,
                next_consumed_buttons: consumed_buttons & !bit,
                notify_fg_lost: false,
                post: LlHookPost::MouseBtn(code, local_xy(v)),
            }
        }
        WM_MOUSEWHEEL => LlMouseDecision {
            swallow: true,
            next_virt_pos: virt_pos,
            next_consumed_buttons: consumed_buttons,
            notify_fg_lost: false,
            post: LlHookPost::Wheel(mouse_data_hi as i16),
        },
        WM_MOUSEHWHEEL => LlMouseDecision {
            swallow: true,
            next_virt_pos: virt_pos,
            next_consumed_buttons: consumed_buttons,
            notify_fg_lost: false,
            post: LlHookPost::None,
        },
        _ => passthrough,
    }
}

#[inline]
fn pack_xy_lparam(x: i32, y: i32) -> LPARAM {
    let lx = (x.clamp(i16::MIN as i32, i16::MAX as i32) as i16 as u16) as u32;
    let ly = (y.clamp(i16::MIN as i32, i16::MAX as i32) as i16 as u16) as u32;
    LPARAM(((ly << 16) | lx) as isize)
}

unsafe extern "system" fn tactical_mouse_ll_proc(
    code: i32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    if code != HC_ACTION as i32 || lparam.0 == 0 || !HOOK_ACTIVE.load(Ordering::Acquire) {
        return CallNextHookEx(None, code, wparam, lparam);
    }
    let msll = &*(lparam.0 as *const MSLLHOOKSTRUCT);
    let expected = HOOK_EXPECTED_DBD_HWND.load(Ordering::Acquire);
    let fg_matches = expected != 0 && GetForegroundWindow().0 as isize == expected;
    let injected = (msll.flags & (LLMHF_INJECTED | LLMHF_LOWER_IL_INJECTED)) != 0;
    let msg = wparam.0 as u32;
    let mouse_data_hi = ((msll.mouseData >> 16) & 0xFFFF) as u16;
    let mut os_pt = POINT::default();
    if msg == WM_MOUSEMOVE && fg_matches && !injected {
        let _ = GetCursorPos(&mut os_pt);
    }
    let win_rect = (
        HOOK_WIN_X.load(Ordering::Relaxed),
        HOOK_WIN_Y.load(Ordering::Relaxed),
        HOOK_WIN_W.load(Ordering::Relaxed),
        HOOK_WIN_H.load(Ordering::Relaxed),
    );
    let virt_pos = (
        HOOK_VIRT_X.load(Ordering::Relaxed),
        HOOK_VIRT_Y.load(Ordering::Relaxed),
    );
    let consumed = HOOK_CONSUMED_BUTTONS.load(Ordering::Acquire);

    let dec = evaluate_ll_mouse_event(
        true,
        fg_matches,
        injected,
        msg,
        mouse_data_hi,
        (msll.pt.x, msll.pt.y),
        (os_pt.x, os_pt.y),
        win_rect,
        virt_pos,
        consumed,
    );

    if dec.notify_fg_lost {
        if HOOK_FG_LOST_POSTED
            .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
            .is_ok()
        {
            let target = HOOK_TARGET_HWND.load(Ordering::Acquire);
            if target != 0 {
                let _ = PostMessageW(
                    HWND(target as *mut _),
                    WM_APP_HOOK_FG_LOST,
                    WPARAM(0),
                    LPARAM(0),
                );
            }
        }
        return CallNextHookEx(None, code, wparam, lparam);
    }

    if dec.next_virt_pos != virt_pos {
        HOOK_VIRT_X.store(dec.next_virt_pos.0, Ordering::Release);
        HOOK_VIRT_Y.store(dec.next_virt_pos.1, Ordering::Release);
    }
    if dec.next_consumed_buttons != consumed {
        HOOK_CONSUMED_BUTTONS.store(dec.next_consumed_buttons, Ordering::Release);
    }

    let target = HOOK_TARGET_HWND.load(Ordering::Acquire);
    if target != 0 {
        let thwnd = HWND(target as *mut _);
        match dec.post {
            LlHookPost::None => {}
            LlHookPost::Move => {
                if HOOK_MOVE_POSTED
                    .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
                    .is_ok()
                {
                    let _ = PostMessageW(thwnd, WM_APP_HOOK_MOVE, WPARAM(0), LPARAM(0));
                }
            }
            LlHookPost::MouseBtn(btn_code, (lx, ly)) => {
                let _ = PostMessageW(
                    thwnd,
                    WM_APP_HOOK_MOUSE,
                    WPARAM(btn_code),
                    pack_xy_lparam(lx, ly),
                );
            }
            LlHookPost::Wheel(delta) => {
                let _ = PostMessageW(
                    thwnd,
                    WM_APP_HOOK_WHEEL,
                    WPARAM(delta as u16 as usize),
                    LPARAM(0),
                );
            }
        }
    }

    if dec.swallow {
        LRESULT(1)
    } else {
        CallNextHookEx(None, code, wparam, lparam)
    }
}

/// Clamps a window-local cursor position to `layout` bounds and computes the exact matching
/// virtual screen coordinates so rendered software cursor and `WH_MOUSE_LL` click coordinates
/// stay 1:1 aligned across any window move or resize.
#[inline]
fn rebase_cursor_for_layout(
    cursor_pos: Option<(f32, f32)>,
    layout: &TacticalMapLayout,
) -> Option<((f32, f32), (i32, i32))> {
    let (lx, ly) = cursor_pos?;
    let max_lx = (layout.win_w as i32).max(1) - 1;
    let max_ly = (layout.win_h as i32).max(1) - 1;
    let cx = (lx.round() as i32).clamp(0, max_lx);
    let cy = (ly.round() as i32).clamp(0, max_ly);
    Some((
        (cx as f32, cy as f32),
        (
            layout.win_x.saturating_add(cx),
            layout.win_y.saturating_add(cy),
        ),
    ))
}

#[inline]
fn should_rebase_hook_coords(
    prev_rect: (i32, i32, i32, i32),
    new_rect: (i32, i32, i32, i32),
    cur_virt: (i32, i32),
) -> bool {
    if prev_rect != new_rect {
        return true;
    }
    let (wx, wy, ww, wh) = new_rect;
    let max_x = wx.saturating_add(ww.max(1) - 1);
    let max_y = wy.saturating_add(wh.max(1) - 1);
    cur_virt.0 < wx || cur_virt.0 > max_x || cur_virt.1 < wy || cur_virt.1 > max_y
}

#[inline]
fn should_suppress_reopen_on_hold_dismiss(base_vk_down: bool) -> bool {
    base_vk_down
}

fn clear_hook_globals() {
    HOOK_ACTIVE.store(false, Ordering::Release);
    HOOK_CONSUMED_BUTTONS.store(0, Ordering::Release);
    HOOK_TARGET_HWND.store(0, Ordering::Release);
    HOOK_EXPECTED_DBD_HWND.store(0, Ordering::Release);
    HOOK_MOVE_POSTED.store(false, Ordering::Release);
    HOOK_FG_LOST_POSTED.store(false, Ordering::Release);
}

/// Dedicated lightweight `WH_MOUSE_LL` message-pump guard.
/// Runs zero rendering and zero mutex locks on the hook thread so `LowLevelHooksTimeout`
/// can never stall or silently drop the hook, never warps the physical OS cursor (`SetCursorPos`),
/// and guarantees synchronous `UnhookWindowsHookEx` completion on every close/abort/Drop path.
struct MouseHookGuard {
    hook_tid: u32,
    worker: Option<thread::JoinHandle<()>>,
}

impl MouseHookGuard {
    unsafe fn install(
        target_hwnd: HWND,
        expected_dbd_hwnd: HWND,
        layout: &TacticalMapLayout,
        init_local: (f32, f32),
    ) -> Option<Self> {
        let wx = layout.win_x;
        let wy = layout.win_y;
        let ww = layout.win_w as i32;
        let wh = layout.win_h as i32;
        let (_, (vx, vy)) = rebase_cursor_for_layout(Some(init_local), layout)
            .unwrap_or(((0.0, 0.0), (wx, wy)));

        HOOK_WIN_X.store(wx, Ordering::Release);
        HOOK_WIN_Y.store(wy, Ordering::Release);
        HOOK_WIN_W.store(ww, Ordering::Release);
        HOOK_WIN_H.store(wh, Ordering::Release);
        HOOK_VIRT_X.store(vx, Ordering::Release);
        HOOK_VIRT_Y.store(vy, Ordering::Release);
        HOOK_CONSUMED_BUTTONS.store(0, Ordering::Release);
        HOOK_MOVE_POSTED.store(false, Ordering::Release);
        HOOK_FG_LOST_POSTED.store(false, Ordering::Release);
        HOOK_TARGET_HWND.store(target_hwnd.0 as isize, Ordering::Release);
        HOOK_EXPECTED_DBD_HWND.store(expected_dbd_hwnd.0 as isize, Ordering::Release);
        HOOK_ACTIVE.store(true, Ordering::Release);

        let (tx, rx) = std::sync::mpsc::sync_channel::<Result<u32, ()>>(1);
        let Ok(worker) = thread::Builder::new()
            .name("tactical-mouse-ll".into())
            .spawn(move || {
                struct RawHook(HHOOK);
                impl Drop for RawHook {
                    fn drop(&mut self) {
                        clear_hook_globals();
                        if !self.0.is_invalid() {
                            unsafe {
                                let _ = UnhookWindowsHookEx(self.0);
                            }
                        }
                    }
                }
                unsafe {
                    // Force Win32 thread message queue creation BEFORE sharing `tid` so
                    // `PostThreadMessageW(tid, WM_QUIT, ...)` is always deliverable.
                    let mut msg = MSG::default();
                    let _ = PeekMessageW(&mut msg, None, 0, 0, PM_NOREMOVE);
                    let tid = GetCurrentThreadId();
                    match SetWindowsHookExW(WH_MOUSE_LL, Some(tactical_mouse_ll_proc), None, 0) {
                        Ok(hhook) if !hhook.is_invalid() => {
                            let _raw_guard = RawHook(hhook);
                            if tx.send(Ok(tid)).is_err() {
                                return;
                            }
                            while GetMessageW(&mut msg, None, 0, 0).0 > 0 {
                                let _ = TranslateMessage(&msg);
                                DispatchMessageW(&msg);
                            }
                        }
                        _ => {
                            clear_hook_globals();
                            let _ = tx.send(Err(()));
                        }
                    }
                }
            })
        else {
            clear_hook_globals();
            return None;
        };

        match rx.recv() {
            Ok(Ok(hook_tid)) => Some(Self {
                hook_tid,
                worker: Some(worker),
            }),
            _ => {
                clear_hook_globals();
                let _ = worker.join();
                None
            }
        }
    }

    fn update_bounds(layout: &TacticalMapLayout, clamped_local: Option<(f32, f32)>) {
        let wx = layout.win_x;
        let wy = layout.win_y;
        let ww = layout.win_w as i32;
        let wh = layout.win_h as i32;
        let prev_rect = (
            HOOK_WIN_X.load(Ordering::Acquire),
            HOOK_WIN_Y.load(Ordering::Acquire),
            HOOK_WIN_W.load(Ordering::Acquire),
            HOOK_WIN_H.load(Ordering::Acquire),
        );
        let cur_virt = (
            HOOK_VIRT_X.load(Ordering::Acquire),
            HOOK_VIRT_Y.load(Ordering::Acquire),
        );
        HOOK_WIN_X.store(wx, Ordering::Release);
        HOOK_WIN_Y.store(wy, Ordering::Release);
        HOOK_WIN_W.store(ww, Ordering::Release);
        HOOK_WIN_H.store(wh, Ordering::Release);
        if should_rebase_hook_coords(prev_rect, (wx, wy, ww, wh), cur_virt) {
            let (vx, vy) = rebase_cursor_for_layout(clamped_local, layout)
                .map(|(_, screen)| screen)
                .unwrap_or_else(|| {
                    (
                        cur_virt.0.clamp(wx, wx.saturating_add(ww.max(1) - 1)),
                        cur_virt.1.clamp(wy, wy.saturating_add(wh.max(1) - 1)),
                    )
                });
            HOOK_VIRT_X.store(vx, Ordering::Release);
            HOOK_VIRT_Y.store(vy, Ordering::Release);
        }
    }

    fn last_virt_screen_pos() -> (i32, i32) {
        (
            HOOK_VIRT_X.load(Ordering::Acquire),
            HOOK_VIRT_Y.load(Ordering::Acquire),
        )
    }
}

impl Drop for MouseHookGuard {
    fn drop(&mut self) {
        clear_hook_globals();
        if self.hook_tid != 0 {
            unsafe {
                for _ in 0..4 {
                    if PostThreadMessageW(self.hook_tid, WM_QUIT, WPARAM(0), LPARAM(0)).is_ok() {
                        break;
                    }
                    thread::sleep(Duration::from_millis(1));
                }
            }
        }
        if let Some(h) = self.worker.take() {
            let _ = h.join();
        }
    }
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
    let chrome_alpha = (0.78 + 0.22 * map_alpha).clamp(0.84, 1.0);
    let pin_alpha = (0.74 + 0.26 * map_alpha).clamp(0.80, 1.0);
    let pad = (14.0 * s).round();

    // 1. Outer frame matching Graphite / Liquid Glass / Quiet Graphite design system
    if state.theme.is_glass() {
        glass_plate(pm, 1.0, 1.0, w - 2.0, h - 2.0, 14.0 * s);
    } else if state.theme.is_quiet() {
        fill_round_rect(pm, 1.0, 1.0, w - 2.0, h - 2.0, 12.0 * s, [16, 17, 20, 248]);
        stroke_round_rect(pm, 1.0, 1.0, w - 2.0, h - 2.0, 12.0 * s, 1.4, [230, 232, 236, 72]);
    } else {
        fill_round_rect(pm, 1.0, 1.0, w - 2.0, h - 2.0, 12.0 * s, [16, 19, 26, 250]);
        stroke_round_rect(pm, 1.0, 1.0, w - 2.0, h - 2.0, 12.0 * s, 1.4, [82, 96, 124, 240]);
    }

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
    // compositing toolbar dock backing, buttons, and active markers so controls & pins stay crisp at 25–100%.
    let map_alpha_u16 = ((state.opacity_pct.clamp(25, 100) * 255 + 50) / 100) as u16;
    if map_alpha_u16 < 255 {
        for b in pm.data_mut() {
            *b = ((u16::from(*b) * map_alpha_u16 + 127) / 255) as u8;
        }
    }

    // Distinct elevated header & footer bar surfaces + crisp dividers framing the map cleanly
    // (Liquid Glass uses a translucent tint so the frosted `glass_plate` specular rim stays crisp).
    let bar_bg = if state.theme.is_glass() {
        [14, 20, 32, 138]
    } else if state.theme.is_quiet() {
        [20, 22, 26, 232]
    } else {
        [18, 22, 31, 232]
    };
    let bar_inset = if state.theme.is_glass() { 2.5 } else { 2.0 };
    let bar_rad = (if state.theme.is_glass() { 12.0 } else { 10.0 } * s).round();
    let bar_rgba = scale_rgba(bar_bg, chrome_alpha);
    let hdr_h = (layout.header_h - bar_inset).max(0.0);
    let hdr_sq = bar_rad.min(hdr_h * 0.5);
    fill_round_rect(pm, bar_inset, bar_inset, (w - bar_inset * 2.0).max(0.0), hdr_h, bar_rad, bar_rgba);
    fill_round_rect(pm, bar_inset, layout.header_h - hdr_sq, (w - bar_inset * 2.0).max(0.0), hdr_sq, 0.0, bar_rgba);
    let ftr_h = (layout.footer_h - bar_inset).max(0.0);
    let ftr_sq = bar_rad.min(ftr_h * 0.5);
    fill_round_rect(pm, bar_inset, h - layout.footer_h, (w - bar_inset * 2.0).max(0.0), ftr_h, bar_rad, bar_rgba);
    fill_round_rect(pm, bar_inset, h - layout.footer_h, (w - bar_inset * 2.0).max(0.0), ftr_sq, 0.0, bar_rgba);
    let div_col = if state.theme.is_quiet() {
        [230, 232, 236, 56]
    } else {
        [168, 199, 250, 74]
    };
    fill_round_rect(
        pm,
        pad,
        layout.header_h,
        (w - pad * 2.0).max(0.0),
        (1.5 * s).clamp(1.0, 2.0),
        0.5,
        scale_rgba(div_col, chrome_alpha),
    );
    fill_round_rect(
        pm,
        pad,
        h - layout.footer_h,
        (w - pad * 2.0).max(0.0),
        (1.5 * s).clamp(1.0, 2.0),
        0.5,
        scale_rgba(div_col, chrome_alpha),
    );

    // 3. Top toolbar: 7 prominent, high-contrast marker-type selector buttons
    let pill_rad = (11.0 * s).round();
    let pill_font = 16.0 * s;
    let digit_font = 13.0 * s;
    let icon_r = 11.2 * s;
    for (idx, (kind, rect)) in layout.kind_pills.iter().enumerate() {
        let selected = *kind == state.selected_kind;
        let hovered = matches!(hover_target, TacticalHoverTarget::Pill(h) if *h == idx);
        let [ar, ag, ab] = kind.accent_rgb();
        let pill_bg = if selected {
            if state.theme.is_quiet() {
                [32, 60, 49, 255]
            } else {
                [34, 48, 72, 255]
            }
        } else if hovered {
            if state.theme.is_quiet() {
                [54, 58, 67, 252]
            } else {
                [46, 54, 70, 252]
            }
        } else if state.theme.is_quiet() {
            [38, 41, 48, 246]
        } else {
            [32, 38, 52, 246]
        };
        let pill_border = if selected {
            if state.theme.is_quiet() {
                [92, 214, 154, 255]
            } else {
                [ar, ag, ab, 255]
            }
        } else if hovered {
            [ar, ag, ab, 224]
        } else if state.theme.is_quiet() {
            [138, 146, 160, 165]
        } else {
            [132, 148, 178, 160]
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
            if selected { (2.3 * s).min(3.2) } else if hovered { (1.7 * s).min(2.4) } else { (1.4 * s).min(2.0) },
            scale_rgba(pill_border, chrome_alpha),
        );
        // Subtle colored bottom accent bar on every pill (thicker on selected) so button identity pops immediately
        let bar_h = if selected { (3.0 * s).clamp(2.2, 4.2) } else { (2.0 * s).clamp(1.5, 3.0) };
        let bar_inset = (10.0 * s).min(rect.2 * 0.22);
        let bar_col = if selected && state.theme.is_quiet() {
            [92, 214, 154, 245]
        } else {
            [ar, ag, ab, if selected { 245 } else if hovered { 200 } else { 135 }]
        };
        fill_round_rect(
            pm,
            rect.0 + bar_inset,
            rect.1 + rect.3 - bar_h - 1.5,
            (rect.2 - bar_inset * 2.0).max(8.0),
            bar_h,
            bar_h * 0.5,
            scale_rgba(bar_col, chrome_alpha),
        );

        let show_text = !layout.pills_icons_only && rect.2 >= 78.0 * s;
        let keycap_w = (18.0 * s).round();
        let keycap_h = (20.0 * s).round();
        let keycap_x = rect.0 + 7.0 * s;
        let keycap_y = rect.1 + (rect.3 - keycap_h) * 0.5 - 1.0 * s;
        let keycap_bg = if selected {
            if state.theme.is_quiet() {
                [20, 38, 32, 240]
            } else {
                [18, 28, 44, 242]
            }
        } else {
            [22, 25, 31, 232]
        };
        let keycap_border = if selected {
            if state.theme.is_quiet() {
                [92, 214, 154, 180]
            } else {
                [ar, ag, ab, 210]
            }
        } else {
            [126, 134, 148, 120]
        };
        fill_round_rect(
            pm,
            keycap_x,
            keycap_y,
            keycap_w,
            keycap_h,
            (5.0 * s).round(),
            scale_rgba(keycap_bg, chrome_alpha),
        );
        stroke_round_rect(
            pm,
            keycap_x,
            keycap_y,
            keycap_w,
            keycap_h,
            (5.0 * s).round(),
            1.0,
            scale_rgba(keycap_border, chrome_alpha),
        );
        let digit = char::from_digit((idx + 1) as u32, 10)
            .map(|c| c.to_string())
            .unwrap_or_default();
        draw_text(
            pm,
            &fb.ui_bold,
            &digit,
            keycap_x,
            keycap_y + (keycap_h - digit_font) * 0.5 - 0.8 * s,
            keycap_w,
            digit_font,
            scale_rgba(
                if selected {
                    [248, 252, 255, 255]
                } else {
                    [204, 212, 226, 238]
                },
                chrome_alpha,
            ),
            TextAlign::Center,
            false,
        );

        let icon_cx = if show_text {
            keycap_x + keycap_w + 15.0 * s
        } else {
            keycap_x + keycap_w + (rect.0 + rect.2 - (keycap_x + keycap_w)) * 0.5
        };
        let icon_cy = rect.1 + rect.3 * 0.5 - 1.0 * s;
        draw_pin_icon(pm, icon_cx, icon_cy, icon_r, *kind, chrome_alpha);
        if show_text {
            let lbl = kind.short_label(state.lang);
            let tx = icon_cx + 15.5 * s;
            let tw = (rect.0 + rect.2 - tx - 7.0 * s).max(12.0);
            draw_text(
                pm,
                &fb.ui_bold,
                lbl,
                tx,
                rect.1 + (rect.3 - pill_font) * 0.5 - 1.5 * s,
                tw,
                pill_font,
                scale_rgba(
                    if selected {
                        [254, 255, 255, 255]
                    } else {
                        [234, 238, 246, 252]
                    },
                    chrome_alpha,
                ),
                TextAlign::Left,
                false,
            );
        }
    }

    // Prominent Close `×` button
    let xr = layout.close_btn_rect;
    let x_hov = matches!(hover_target, TacticalHoverTarget::Close);
    let x_rad = (10.0 * s).round();
    fill_round_rect(
        pm,
        xr.0,
        xr.1,
        xr.2,
        xr.3,
        x_rad,
        scale_rgba(
            if x_hov { [116, 36, 44, 255] } else { [44, 48, 56, 248] },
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
        if x_hov { 1.7 } else { 1.4 },
        scale_rgba(
            if x_hov { [248, 118, 122, 250] } else { [152, 160, 174, 175] },
            chrome_alpha,
        ),
    );
    let x_font = 26.0 * s;
    draw_text(
        pm,
        &fb.ui_bold,
        "×",
        xr.0,
        xr.1 + (xr.3 - x_font) * 0.5 - 2.0 * s,
        xr.2,
        x_font,
        scale_rgba([248, 250, 255, 255], chrome_alpha),
        TextAlign::Center,
        false,
    );

    // Crisp centered map title + rotation badge in dedicated strip ABOVE map_rect (zero overlap with map artwork)
    let title_str = if state.rotation != 0 {
        format!("{} · {}°", state.map_title, state.rotation)
    } else {
        state.map_title.clone()
    };
    let title_font = 15.0 * s;
    let title_h = (24.0 * s).round().min((layout.title_strip_h - 4.0 * s).max(18.0));
    let title_w =
        (measure_text(&fb.ui_bold, &title_str, title_font) + 24.0 * s).min((w - pad * 2.0).max(96.0));
    let title_x = ((w - title_w) * 0.5).floor();
    let title_y = (layout.header_h + (layout.title_strip_h - title_h) * 0.5 + 2.0 * s).round();
    fill_round_rect(
        pm,
        title_x,
        title_y,
        title_w,
        title_h,
        title_h * 0.5,
        scale_rgba(
            if state.theme.is_quiet() { [24, 27, 32, 232] } else { [22, 27, 38, 232] },
            chrome_alpha,
        ),
    );
    stroke_round_rect(
        pm,
        title_x,
        title_y,
        title_w,
        title_h,
        title_h * 0.5,
        1.1,
        scale_rgba(
            if state.theme.is_quiet() { [230, 236, 248, 86] } else { [168, 199, 250, 96] },
            chrome_alpha,
        ),
    );
    draw_text(
        pm,
        &fb.ui_bold,
        &title_str,
        title_x + 10.0 * s,
        title_y + (title_h - title_font) * 0.5 - 1.1 * s,
        (title_w - 20.0 * s).max(24.0),
        title_font,
        scale_rgba([246, 248, 254, 254], chrome_alpha),
        TextAlign::Center,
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
    let ctrl_rad = (10.0 * s).round();
    let accent_col = if state.theme.is_quiet() {
        [92, 214, 154]
    } else {
        [110, 178, 255]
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
        scale_rgba([26, 29, 36, 246], chrome_alpha),
    );
    stroke_round_rect(
        pm,
        dg.0,
        dg.1,
        dg.2,
        dg.3,
        ctrl_rad,
        1.4,
        scale_rgba([134, 142, 158, 168], chrome_alpha),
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
        let inner_rad = (ctrl_rad - 2.5 * s).max(5.0);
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
                        [34, 66, 54, 255]
                    } else {
                        [34, 58, 94, 255]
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
                1.8,
                scale_rgba([accent_col[0], accent_col[1], accent_col[2], 252], chrome_alpha),
            );
        } else {
            let idle_seg = if hov {
                [52, 58, 70, 246]
            } else if state.theme.is_quiet() {
                [38, 42, 49, 224]
            } else {
                [32, 38, 52, 224]
            };
            fill_round_rect(
                pm,
                seg_rect.0,
                seg_rect.1,
                seg_rect.2,
                seg_rect.3,
                inner_rad,
                scale_rgba(idle_seg, chrome_alpha),
            );
            stroke_round_rect(
                pm,
                seg_rect.0,
                seg_rect.1,
                seg_rect.2,
                seg_rect.3,
                inner_rad,
                if hov { 1.3 } else { 1.0 },
                scale_rgba(
                    if hov { [190, 200, 218, 175] } else { [116, 124, 140, 96] },
                    chrome_alpha,
                ),
            );
        }
        draw_text(
            pm,
            &fb.ui_bold,
            seg_lbl,
            seg_rect.0 + 4.0 * s,
            seg_rect.1 + (seg_rect.3 - ctrl_font) * 0.5 - 1.2 * s,
            (seg_rect.2 - 8.0 * s).max(12.0),
            ctrl_font,
            scale_rgba(
                if active {
                    [254, 255, 255, 255]
                } else {
                    [216, 224, 236, 246]
                },
                chrome_alpha,
            ),
            TextAlign::Center,
            false,
        );
    }

    // 5b. Quick behavior toggle buttons: Auto-close & Clear-on-open
    let draw_toggle_pill =
        |pm: &mut Pixmap,
         r: (f32, f32, f32, f32),
         label: &str,
         enabled: bool,
         hovered: bool,
         on_rgb: [u8; 3]| {
            let bg = if enabled {
                if state.theme.is_quiet() {
                    [34, 62, 50, 254]
                } else {
                    [32, 50, 76, 254]
                }
            } else if hovered {
                [54, 59, 70, 250]
            } else if state.theme.is_quiet() {
                [38, 42, 49, 246]
            } else {
                [32, 38, 52, 246]
            };
            let border = if enabled {
                [on_rgb[0], on_rgb[1], on_rgb[2], 250]
            } else if hovered {
                [198, 208, 226, 200]
            } else {
                [136, 144, 160, 165]
            };
            fill_round_rect(pm, r.0, r.1, r.2, r.3, ctrl_rad, scale_rgba(bg, chrome_alpha));
            stroke_round_rect(
                pm,
                r.0,
                r.1,
                r.2,
                r.3,
                ctrl_rad,
                if enabled { 1.9 } else if hovered { 1.6 } else { 1.4 },
                scale_rgba(border, chrome_alpha),
            );
            let dot_r = (4.6 * s).clamp(3.6, 7.2);
            let dot_cx = r.0 + 13.0 * s;
            let dot_cy = r.1 + r.3 * 0.5;
            if enabled {
                fill_circle(
                    pm,
                    dot_cx,
                    dot_cy,
                    dot_r,
                    scale_rgba([on_rgb[0], on_rgb[1], on_rgb[2], 255], chrome_alpha),
                );
            } else {
                stroke_circle(
                    pm,
                    dot_cx,
                    dot_cy,
                    dot_r,
                    1.5,
                    scale_rgba([184, 192, 206, 220], chrome_alpha),
                );
            }
            let tx = dot_cx + dot_r + 7.5 * s;
            let tw = (r.0 + r.2 - tx - 7.0 * s).max(16.0);
            draw_text(
                pm,
                &fb.ui_bold,
                label,
                tx,
                r.1 + (r.3 - ctrl_font) * 0.5 - 1.2 * s,
                tw,
                ctrl_font,
                scale_rgba(
                    if enabled {
                        [254, 255, 255, 255]
                    } else {
                        [226, 232, 242, 250]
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
        [92, 214, 154]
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

    // 5c. Always-visible "Clear mine" button on the right (highlighted when own pins > 0, clearly framed even when 0)
    let cr = layout.clear_btn_rect;
    let clr_hov = has_own_pins && matches!(hover_target, TacticalHoverTarget::Clear);
    let (clr_bg, clr_border, clr_text) = if has_own_pins {
        (
            if clr_hov { [126, 36, 46, 255] } else { [88, 30, 38, 250] },
            [248, 120, 124, if clr_hov { 255 } else { 232 }],
            [255, 238, 240, 255],
        )
    } else {
        ([34, 38, 46, 238], [126, 134, 150, 158], [190, 198, 212, 242])
    };
    fill_round_rect(pm, cr.0, cr.1, cr.2, cr.3, ctrl_rad, scale_rgba(clr_bg, chrome_alpha));
    stroke_round_rect(
        pm,
        cr.0,
        cr.1,
        cr.2,
        cr.3,
        ctrl_rad,
        if has_own_pins { 1.6 } else { 1.2 },
        scale_rgba(clr_border, chrome_alpha),
    );
    draw_text(
        pm,
        &fb.ui_bold,
        &clear_lbl,
        cr.0 + 7.0 * s,
        cr.1 + (cr.3 - ctrl_font) * 0.5 - 1.2 * s,
        (cr.2 - 14.0 * s).max(16.0),
        ctrl_font,
        scale_rgba(clr_text, chrome_alpha),
        TextAlign::Center,
        false,
    );

    // 6. Bottom Dock Row 2: readable hints + party member color legend strip
    let row2_top = h - layout.footer_h + layout.ctrl_row_h;
    let row2_h = (layout.footer_h - layout.ctrl_row_h).max(24.0);
    let hint_font = (13.8 * s).max(11.5);
    let fy = row2_top + (row2_h - hint_font) * 0.5 - 1.2 * s;
    let hk_lbl = state.hotkey_label.trim();
    let close_hint = if hk_lbl.is_empty() {
        state.lang.t("Esc — закрыть", "Esc — close").to_string()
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
    Prewarm {
        state: Box<TacticalMapState>,
    },
    Close {
        suppress_reopen: bool,
    },
}

#[cfg(test)]
type TestFgState = (isize, u32, bool, bool);

#[derive(Clone, Default)]
struct TestFgOverride {
    #[cfg(test)]
    inner: Arc<Mutex<Option<TestFgState>>>,
}

impl TestFgOverride {
    #[inline]
    fn get(&self) -> Option<(isize, u32, bool, bool)> {
        #[cfg(test)]
        {
            self.inner.lock().ok().and_then(|g| *g)
        }
        #[cfg(not(test))]
        {
            None
        }
    }

    #[inline]
    fn is_set(&self) -> bool {
        self.get().is_some()
    }

    #[cfg(test)]
    fn set(&self, val: Option<(isize, u32, bool, bool)>) {
        if let Ok(mut g) = self.inner.lock() {
            *g = val;
        }
    }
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
    is_opening: Arc<AtomicBool>,
    opened_over_dbd: Arc<AtomicBool>,
    open_gen: Arc<AtomicU64>,
    hold_dismissed_until_release: Arc<AtomicBool>,
    consumed_mouse_click: Arc<AtomicBool>,
    consumed_tactical_hotkey: Arc<AtomicBool>,
    close_pending: Arc<AtomicBool>,
    shutdown: Arc<AtomicBool>,
    hwnd_raw: Arc<AtomicIsize>,
    #[cfg(test)]
    pre_show_delay_ms: Arc<AtomicU64>,
    #[cfg(test)]
    fail_hook_install: Arc<AtomicBool>,
    #[cfg(test)]
    test_fg_override: TestFgOverride,
    wake: Option<Arc<WakeEvent>>,
    worker: Option<thread::JoinHandle<()>>,
}

impl TacticalMapHost {
    pub fn spawn() -> Self {
        let cmd = Arc::new(Mutex::new(None));
        let actions = Arc::new(Mutex::new((Vec::new(), 0u64)));
        let drained_action_seq = AtomicU64::new(0);
        let is_open = Arc::new(AtomicBool::new(false));
        let is_opening = Arc::new(AtomicBool::new(false));
        let opened_over_dbd = Arc::new(AtomicBool::new(false));
        let open_gen = Arc::new(AtomicU64::new(0));
        let hold_dismissed_until_release = Arc::new(AtomicBool::new(false));
        let consumed_mouse_click = Arc::new(AtomicBool::new(false));
        let consumed_tactical_hotkey = Arc::new(AtomicBool::new(false));
        let close_pending = Arc::new(AtomicBool::new(false));
        let shutdown = Arc::new(AtomicBool::new(false));
        let hwnd_raw = Arc::new(AtomicIsize::new(0));
        #[cfg(test)]
        let pre_show_delay_ms = Arc::new(AtomicU64::new(0));
        #[cfg(test)]
        let fail_hook_install = Arc::new(AtomicBool::new(false));
        let test_fg_override = TestFgOverride::default();
        let wake = WakeEvent::create().map(Arc::new);

        let cmd_bg = Arc::clone(&cmd);
        let actions_bg = Arc::clone(&actions);
        let is_open_bg = Arc::clone(&is_open);
        let is_opening_bg = Arc::clone(&is_opening);
        let over_dbd_bg = Arc::clone(&opened_over_dbd);
        let open_gen_bg = Arc::clone(&open_gen);
        let suppress_bg = Arc::clone(&hold_dismissed_until_release);
        let mouse_bg = Arc::clone(&consumed_mouse_click);
        let tac_hk_bg = Arc::clone(&consumed_tactical_hotkey);
        let close_bg = Arc::clone(&close_pending);
        let shutdown_bg = Arc::clone(&shutdown);
        let hwnd_bg = Arc::clone(&hwnd_raw);
        #[cfg(test)]
        let delay_bg = Arc::clone(&pre_show_delay_ms);
        #[cfg(test)]
        let fail_hook_bg = Arc::clone(&fail_hook_install);
        let test_fg_bg = test_fg_override.clone();
        let wake_bg = wake.clone();

        let worker = thread::spawn(move || {
            run_tactical_window_thread(
                cmd_bg,
                actions_bg,
                is_open_bg,
                is_opening_bg,
                over_dbd_bg,
                open_gen_bg,
                suppress_bg,
                mouse_bg,
                tac_hk_bg,
                close_bg,
                shutdown_bg,
                hwnd_bg,
                #[cfg(test)]
                delay_bg,
                #[cfg(test)]
                fail_hook_bg,
                test_fg_bg,
                wake_bg,
            );
        });

        Self {
            cmd,
            actions,
            drained_action_seq,
            is_open,
            is_opening,
            opened_over_dbd,
            open_gen,
            hold_dismissed_until_release,
            consumed_mouse_click,
            consumed_tactical_hotkey,
            close_pending,
            shutdown,
            hwnd_raw,
            #[cfg(test)]
            pre_show_delay_ms,
            #[cfg(test)]
            fail_hook_install,
            #[cfg(test)]
            test_fg_override,
            wake,
            worker: Some(worker),
        }
    }

    pub fn hwnd_raw(&self) -> isize {
        self.hwnd_raw.load(Ordering::Acquire)
    }

    /// Pre-renders the resized/rotated/cutout map + GDI DIB on the background window thread while
    /// the tactical map is hidden so the very first open of a match appears in ~1-3ms.
    pub fn prewarm(&self, state: TacticalMapState) {
        if self.is_open_or_opening() {
            return;
        }
        if let Ok(mut g) = self.cmd.lock() {
            if matches!(
                *g,
                Some(HostCommand::Open { .. }) | Some(HostCommand::Close { .. })
            ) {
                return;
            }
            *g = Some(HostCommand::Prewarm {
                state: Box::new(state),
            });
        }
        if let Some(ref w) = self.wake {
            w.signal();
        }
    }

    pub fn open(&self, state: TacticalMapState) {
        let gen = self.open_gen.fetch_add(1, Ordering::AcqRel).wrapping_add(1);
        self.opened_over_dbd
            .store(state.opened_over_dbd, Ordering::Release);
        self.is_opening.store(true, Ordering::Release);
        if let Ok(mut g) = self.cmd.lock() {
            self.close_pending.store(false, Ordering::Release);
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
        if !self.is_open_or_opening() {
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
        // Bump open_gen FIRST so any in-flight `open_with` rendering an image aborts before presentation!
        self.open_gen.fetch_add(1, Ordering::AcqRel);
        if suppress_reopen {
            self.hold_dismissed_until_release
                .store(true, Ordering::Release);
        }
        self.is_opening.store(false, Ordering::Release);
        self.is_open.store(false, Ordering::Release);
        self.opened_over_dbd.store(false, Ordering::Release);
        if let Ok(mut g) = self.cmd.lock() {
            *g = Some(HostCommand::Close { suppress_reopen });
            self.close_pending.store(true, Ordering::Release);
        }
        if let Some(ref w) = self.wake {
            w.signal();
        }
    }

    pub fn is_open(&self) -> bool {
        self.is_open.load(Ordering::Acquire)
    }

    pub fn is_open_or_opening(&self) -> bool {
        self.is_open.load(Ordering::Acquire) || self.is_opening.load(Ordering::Acquire)
    }

    pub fn was_opened_over_dbd(&self) -> bool {
        self.is_open_or_opening() && self.opened_over_dbd.load(Ordering::Acquire)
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

    /// Returns `true` if the tactical window thread consumed a tactical hotkey press
    /// (toggle close keypress or close mouse button) since the last engine tick, so shared-VK
    /// fallback actions (e.g. `t_main = F5` with `swf_map_ping = Alt+F5`) never double-dispatch.
    pub fn take_consumed_tactical_hotkey(&self) -> bool {
        self.consumed_tactical_hotkey.swap(false, Ordering::AcqRel)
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

    #[cfg(test)]
    fn set_test_fail_hook_install(&self, fail: bool) {
        self.fail_hook_install.store(fail, Ordering::Release);
    }

    #[cfg(test)]
    fn set_test_fg_override(&self, ov: Option<(isize, u32, bool, bool)>) {
        self.test_fg_override.set(ov);
    }
}

impl Drop for TacticalMapHost {
    fn drop(&mut self) {
        self.open_gen.fetch_add(1, Ordering::AcqRel);
        self.close_pending.store(true, Ordering::Release);
        self.shutdown.store(true, Ordering::Release);
        if let Some(ref w) = self.wake {
            w.signal();
        }
        if let Some(h) = self.worker.take() {
            let _ = h.join();
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SoftwareCursorKind {
    Crosshair,
    Hand,
    Arrow,
}

#[inline]
fn software_cursor_kind(
    hover: &TacticalHoverTarget,
    cursor_pos: (f32, f32),
    layout: &TacticalMapLayout,
) -> SoftwareCursorKind {
    match hover {
        TacticalHoverTarget::Pill(_)
        | TacticalHoverTarget::TempMode
        | TacticalHoverTarget::PermMode
        | TacticalHoverTarget::CloseOnPlace
        | TacticalHoverTarget::ClearOnOpen
        | TacticalHoverTarget::Clear
        | TacticalHoverTarget::Close
        | TacticalHoverTarget::OwnPin(_) => SoftwareCursorKind::Hand,
        TacticalHoverTarget::None => {
            if point_in_rect(cursor_pos.0, cursor_pos.1, layout.map_rect) {
                SoftwareCursorKind::Crosshair
            } else {
                SoftwareCursorKind::Arrow
            }
        }
    }
}

struct CursorSprite {
    pm: Pixmap,
    hot_x: i32,
    hot_y: i32,
}

fn build_software_cursor_sprite(kind: SoftwareCursorKind) -> CursorSprite {
    match kind {
        SoftwareCursorKind::Crosshair => {
            let mut pm = Pixmap::new(33, 33).expect("cursor sprite");
            let c = 16.5_f32;
            let mut dark = Paint::default();
            dark.set_color(Color::from_rgba8(8, 10, 14, 232));
            dark.anti_alias = true;
            let mut bright = Paint::default();
            bright.set_color(Color::from_rgba8(248, 250, 255, 255));
            bright.anti_alias = true;

            let stroke_arms = |pm: &mut Pixmap, paint: &Paint, width: f32, pad: f32| {
                let st = Stroke {
                    width,
                    line_cap: tiny_skia::LineCap::Round,
                    ..Default::default()
                };
                for (x0, y0, x1, y1) in [
                    (c - 12.5 - pad, c, c - 4.5 + pad, c),
                    (c + 4.5 - pad, c, c + 12.5 + pad, c),
                    (c, c - 12.5 - pad, c, c - 4.5 + pad),
                    (c, c + 4.5 - pad, c, c + 12.5 + pad),
                ] {
                    let mut pb = PathBuilder::new();
                    pb.move_to(x0, y0);
                    pb.line_to(x1, y1);
                    if let Some(p) = pb.finish() {
                        pm.stroke_path(&p, paint, &st, Transform::identity(), None);
                    }
                }
            };
            stroke_arms(&mut pm, &dark, 3.8, 0.5);
            stroke_arms(&mut pm, &bright, 1.8, 0.0);
            fill_circle(&mut pm, c, c, 2.7, [8, 10, 14, 235]);
            fill_circle(&mut pm, c, c, 1.6, [252, 254, 255, 255]);
            CursorSprite {
                pm,
                hot_x: 16,
                hot_y: 16,
            }
        }
        SoftwareCursorKind::Arrow | SoftwareCursorKind::Hand => {
            let mut pm = Pixmap::new(32, 32).expect("cursor sprite");
            if kind == SoftwareCursorKind::Hand {
                stroke_circle(&mut pm, 5.0, 5.0, 4.2, 1.5, [130, 224, 184, 210]);
            }
            let mut pb = PathBuilder::new();
            pb.move_to(4.0, 4.0);
            pb.line_to(4.0, 23.0);
            pb.line_to(9.2, 18.2);
            pb.line_to(13.2, 26.2);
            pb.line_to(16.0, 24.7);
            pb.line_to(12.0, 16.8);
            pb.line_to(19.0, 16.8);
            pb.close();
            if let Some(path) = pb.finish() {
                let mut dark = Paint::default();
                dark.set_color(Color::from_rgba8(10, 12, 16, 238));
                dark.anti_alias = true;
                let outline = Stroke {
                    width: 2.8,
                    line_join: tiny_skia::LineJoin::Round,
                    ..Default::default()
                };
                pm.stroke_path(&path, &dark, &outline, Transform::identity(), None);
                let mut fill = Paint::default();
                fill.set_color(if kind == SoftwareCursorKind::Hand {
                    Color::from_rgba8(236, 252, 244, 255)
                } else {
                    Color::from_rgba8(248, 250, 255, 255)
                });
                fill.anti_alias = true;
                pm.fill_path(&path, &fill, tiny_skia::FillRule::Winding, Transform::identity(), None);
            }
            CursorSprite {
                pm,
                hot_x: 4,
                hot_y: 4,
            }
        }
    }
}

#[derive(Default)]
struct RenderScratch {
    base_cache: BaseMapCache,
    cached_pm: Option<Pixmap>,
    /// Clean cursor-free BGRA32 premultiplied copy of `cached_pm` kept warm across closes so
    /// pure cursor moves restore only the previous ~33×33 bbox in microseconds.
    panel_bgra: Vec<u32>,
    panel_w: i32,
    panel_h: i32,
    cached_dib: Option<crate::win_gdi::CachedDib>,
    prev_cursor_bbox: Option<(i32, i32, i32, i32)>,
    sprite_crosshair: Option<CursorSprite>,
    sprite_hand: Option<CursorSprite>,
    sprite_arrow: Option<CursorSprite>,
}

impl RenderScratch {
    fn cursor_sprite(&mut self, kind: SoftwareCursorKind) -> &CursorSprite {
        let slot = match kind {
            SoftwareCursorKind::Crosshair => &mut self.sprite_crosshair,
            SoftwareCursorKind::Hand => &mut self.sprite_hand,
            SoftwareCursorKind::Arrow => &mut self.sprite_arrow,
        };
        slot.get_or_insert_with(|| build_software_cursor_sprite(kind))
    }

    fn restore_prev_cursor_bbox(&mut self) {
        let Some((rx, ry, rw, rh)) = self.prev_cursor_bbox.take() else {
            return;
        };
        let w = self.panel_w;
        let h = self.panel_h;
        if w <= 0 || h <= 0 || self.panel_bgra.len() != (w as usize) * (h as usize) {
            return;
        }
        let Some(dib) = self.cached_dib.as_mut() else {
            return;
        };
        if dib.width() != w || dib.height() != h {
            return;
        }
        let x0 = rx.clamp(0, w);
        let y0 = ry.clamp(0, h);
        let x1 = (rx + rw).clamp(0, w);
        let y1 = (ry + rh).clamp(0, h);
        let dst = dib.pixels_u32_mut();
        for y in y0..y1 {
            let row = (y as usize) * (w as usize);
            let s0 = row + (x0 as usize);
            let s1 = row + (x1 as usize);
            dst[s0..s1].copy_from_slice(&self.panel_bgra[s0..s1]);
        }
    }

    fn stamp_software_cursor(&mut self, pos: (f32, f32), kind: SoftwareCursorKind) {
        let w = self.panel_w;
        let h = self.panel_h;
        if w <= 0 || h <= 0 {
            return;
        }
        let (sw, sh, hot_x, hot_y) = {
            let sp = self.cursor_sprite(kind);
            (sp.pm.width() as i32, sp.pm.height() as i32, sp.hot_x, sp.hot_y)
        };
        let ox = pos.0.round() as i32 - hot_x;
        let oy = pos.1.round() as i32 - hot_y;
        let x0 = ox.max(0);
        let y0 = oy.max(0);
        let x1 = (ox + sw).min(w);
        let y1 = (oy + sh).min(h);
        if x0 >= x1 || y0 >= y1 {
            return;
        }
        let sp_ref = match kind {
            SoftwareCursorKind::Crosshair => self.sprite_crosshair.as_ref().unwrap(),
            SoftwareCursorKind::Hand => self.sprite_hand.as_ref().unwrap(),
            SoftwareCursorKind::Arrow => self.sprite_arrow.as_ref().unwrap(),
        };
        let Some(dib) = self.cached_dib.as_mut() else {
            return;
        };
        if dib.width() != w || dib.height() != h {
            return;
        }
        let src = sp_ref.pm.data();
        let dst = dib.pixels_u32_mut();
        for dy in y0..y1 {
            let sy = (dy - oy) as usize;
            let dst_row = (dy as usize) * (w as usize);
            let src_row = sy * (sw as usize);
            for dx in x0..x1 {
                let sx = (dx - ox) as usize;
                let si = (src_row + sx) * 4;
                let sa = u32::from(src[si + 3]);
                if sa == 0 {
                    continue;
                }
                let sr = u32::from(src[si]);
                let sg = u32::from(src[si + 1]);
                let sb = u32::from(src[si + 2]);
                let di = dst_row + (dx as usize);
                if sa == 255 {
                    dst[di] = (255 << 24) | (sr << 16) | (sg << 8) | sb;
                } else {
                    let d = dst[di];
                    let da = (d >> 24) & 0xFF;
                    let dr = (d >> 16) & 0xFF;
                    let dg = (d >> 8) & 0xFF;
                    let db = d & 0xFF;
                    let inv = 255 - sa;
                    let oa = (sa + (da * inv + 127) / 255).min(255);
                    let or = (sr + (dr * inv + 127) / 255).min(oa);
                    let og = (sg + (dg * inv + 127) / 255).min(oa);
                    let ob = (sb + (db * inv + 127) / 255).min(oa);
                    dst[di] = (oa << 24) | (or << 16) | (og << 8) | ob;
                }
            }
        }
        self.prev_cursor_bbox = Some((x0, y0, x1 - x0, y1 - y0));
    }
}

struct WindowRuntime {
    hwnd: HWND,
    visible: bool,
    session_committed: bool,
    hook_guard: Option<MouseHookGuard>,
    exclude_capture: bool,
    opened_fg: HWND,
    opened_at: Instant,
    open_key_seen_up: bool,
    prev_hotkey_down: bool,
    esc_was_down: bool,
    digits_was_down: [bool; 7],
    state: Option<TacticalMapState>,
    layout: Option<TacticalMapLayout>,
    cursor_pos: Option<(f32, f32)>,
    hover_target: TacticalHoverTarget,
    actions: Arc<Mutex<(Vec<TacticalMapAction>, u64)>>,
    is_open_flag: Arc<AtomicBool>,
    is_opening_flag: Arc<AtomicBool>,
    opened_over_dbd_flag: Arc<AtomicBool>,
    open_gen_flag: Arc<AtomicU64>,
    suppress_reopen_flag: Arc<AtomicBool>,
    consumed_mouse_flag: Arc<AtomicBool>,
    consumed_tactical_hotkey_flag: Arc<AtomicBool>,
    #[cfg(test)]
    pre_show_delay_ms: Arc<AtomicU64>,
    #[cfg(test)]
    fail_hook_install: Arc<AtomicBool>,
    test_fg_override: TestFgOverride,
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

/// Renders the tactical map into `scratch` (Pixmap + warm BGRA backing + CachedDib) WITHOUT
/// touching Win32 HWND visibility and WITHOUT holding any `WindowRuntime` borrow during rendering
/// or `UpdateLayeredWindow`.
#[allow(clippy::type_complexity)]
fn render_into_scratch(
    scratch: &mut RenderScratch,
    state: &TacticalMapState,
    cursor_pos: Option<(f32, f32)>,
    hover_in: &TacticalHoverTarget,
    draw_software_cursor: bool,
) -> Option<(
    TacticalMapLayout,
    TacticalHoverTarget,
    Option<(f32, f32)>,
    i32,
    i32,
    i32,
    i32,
)> {
    let layout = render_tactical_map_frame_into(
        state,
        hover_in,
        &mut scratch.base_cache,
        &mut scratch.cached_pm,
    );
    let clamped_cursor = rebase_cursor_for_layout(cursor_pos, &layout).map(|(local, _)| local);
    let synced_hover = compute_hover_target(clamped_cursor, &layout, state);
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
    let clamped_cursor = rebase_cursor_for_layout(clamped_cursor, &layout).map(|(local, _)| local);
    let pm = scratch.cached_pm.as_ref()?;
    let x = layout.win_x;
    let y = layout.win_y;
    let w = pm.width() as i32;
    let h = pm.height() as i32;
    let px_count = (w as usize) * (h as usize);

    if scratch.panel_bgra.len() != px_count {
        scratch.panel_bgra.resize(px_count, 0);
    }
    scratch.panel_w = w;
    scratch.panel_h = h;
    let src = pm.data();
    for (s, d) in src.as_chunks::<4>().0.iter().zip(scratch.panel_bgra.iter_mut()) {
        let rgba = u32::from_le_bytes([s[0], s[1], s[2], s[3]]);
        *d = (rgba & 0xFF00_FF00) | ((rgba & 0x00FF_0000) >> 16) | ((rgba & 0x0000_00FF) << 16);
    }

    let screen = crate::win_gdi::ScreenDc::acquire()?;
    let needs_realloc = scratch
        .cached_dib
        .as_ref()
        .is_none_or(|d| d.width() != w || d.height() != h);
    if needs_realloc {
        scratch.cached_dib = crate::win_gdi::CachedDib::create(&screen, w, h);
    }
    {
        let dib = scratch.cached_dib.as_mut()?;
        dib.pixels_u32_mut().copy_from_slice(&scratch.panel_bgra);
    }
    scratch.prev_cursor_bbox = None;
    if draw_software_cursor {
        if let Some(pos) = clamped_cursor {
            let kind = software_cursor_kind(&synced_hover, pos, &layout);
            scratch.stamp_software_cursor(pos, kind);
        }
    }
    Some((layout, synced_hover, clamped_cursor, x, y, w, h))
}

unsafe fn present_scratch_layered(
    hwnd: HWND,
    scratch: &RenderScratch,
    x: i32,
    y: i32,
    w: i32,
    h: i32,
) -> bool {
    let Some(screen) = crate::win_gdi::ScreenDc::acquire() else {
        return false;
    };
    let Some(dib) = scratch.cached_dib.as_ref() else {
        return false;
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
    UpdateLayeredWindow(
        hwnd,
        screen.raw(),
        Some(&pt_dst),
        Some(&sz),
        dib.dc(),
        Some(&pt_src),
        COLORREF(0),
        Some(&blend),
        ULW_ALPHA,
    )
    .is_ok()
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
        (
            rt.hwnd,
            st.clone(),
            rt.cursor_pos,
            rt.hover_target.clone(),
            rt.hook_guard.is_some(),
        )
    };
    let (hwnd, state, cursor_pos, hover_in, draw_cursor) = snapshot;
    let rendered = {
        let Ok(mut sc) = cell.scratch.try_borrow_mut() else {
            return;
        };
        let res = render_into_scratch(&mut sc, &state, cursor_pos, &hover_in, draw_cursor);
        if let Some((_, _, _, x, y, w, h)) = res {
            let _ = present_scratch_layered(hwnd, &sc, x, y, w, h);
        }
        res
    };
    if let Some((layout, synced_hover, clamped_cursor, ..)) = rendered {
        let update_hook = {
            if let Ok(mut rt) = cell.rt.try_borrow_mut() {
                let has_hook = rt.hook_guard.is_some();
                rt.layout = Some(layout.clone());
                rt.hover_target = synced_hover;
                if clamped_cursor.is_some() {
                    rt.cursor_pos = clamped_cursor;
                }
                has_hook
            } else {
                false
            }
        };
        if update_hook {
            MouseHookGuard::update_bounds(&layout, clamped_cursor);
        }
    }
}

/// Ultra-fast software-cursor-only repaint (~10µs pixel patch + `UpdateLayeredWindow`) used on
/// pure `WM_APP_HOOK_MOVE` updates when the hover target did not change.
unsafe fn paint_cursor_only_unborrowed(cell: &TacticalCell) {
    let info = {
        let Ok(rt) = cell.rt.try_borrow() else {
            return;
        };
        if !rt.visible || rt.hook_guard.is_none() {
            return;
        }
        let (Some(ref layout), Some(pos)) = (&rt.layout, rt.cursor_pos) else {
            return;
        };
        let kind = software_cursor_kind(&rt.hover_target, pos, layout);
        (
            rt.hwnd,
            layout.win_x,
            layout.win_y,
            layout.win_w as i32,
            layout.win_h as i32,
            pos,
            kind,
        )
    };
    let (hwnd, x, y, w, h, pos, kind) = info;
    let fast_ok = {
        let Ok(mut sc) = cell.scratch.try_borrow_mut() else {
            return;
        };
        if sc.panel_w == w
            && sc.panel_h == h
            && sc.cached_dib.as_ref().is_some_and(|d| d.width() == w && d.height() == h)
            && sc.panel_bgra.len() == (w as usize) * (h as usize)
        {
            sc.restore_prev_cursor_bbox();
            sc.stamp_software_cursor(pos, kind);
            let _ = present_scratch_layered(hwnd, &sc, x, y, w, h);
            true
        } else {
            false
        }
    };
    if !fast_ok {
        paint_current_unborrowed(cell);
    }
}

/// Validates whether the live foreground window currently belongs to the expected Shipping DBD
/// window `(hwnd, pid)`, returning `Some((hwnd, pid, is_iconic))` when verified.
unsafe fn verify_dbd_foreground_live(
    expected_dbd: Option<(isize, u32)>,
    test_fg_override: &TestFgOverride,
) -> Option<(HWND, u32, bool)> {
    if let Some((sim_hwnd, sim_pid, is_dbd, is_iconic)) = test_fg_override.get() {
        if !is_dbd || sim_hwnd == 0 || sim_pid == 0 {
            return None;
        }
        if let Some((exp_hwnd, exp_pid)) = expected_dbd {
            if sim_hwnd != exp_hwnd || sim_pid != exp_pid {
                return None;
            }
        }
        return Some((HWND(sim_hwnd as *mut _), sim_pid, is_iconic));
    }
    let fg = GetForegroundWindow();
    if fg.0.is_null() {
        return None;
    }
    if let Some((exp_hwnd, exp_pid)) = expected_dbd {
        if fg.0 as isize != exp_hwnd || exp_pid == 0 {
            return None;
        }
        let live_pid = crate::capture::verified_shipping_dbd_pid(fg)?;
        if live_pid != exp_pid {
            return None;
        }
        return Some((fg, live_pid, IsIconic(fg).as_bool()));
    }
    let live_pid = crate::capture::verified_shipping_dbd_pid(fg)?;
    Some((fg, live_pid, IsIconic(fg).as_bool()))
}

unsafe fn current_fg_raw(test_fg_override: &TestFgOverride) -> HWND {
    if let Some((sim_hwnd, ..)) = test_fg_override.get() {
        return HWND(sim_hwnd as *mut _);
    }
    GetForegroundWindow()
}

/// Drains already-queued `WM_APP_HOOK_MOUSE` button events for the current closing session
/// AFTER `WH_MOUSE_LL` has been uninstalled (so no further clicks can arrive) without running
/// any repaints or draining `WM_APP_HOOK_MOVE`. When `accept_clicks` is `true`, accepted button
/// clicks (e.g. a pin placed right before releasing Hold) are preserved in `rt.actions` before
/// hiding the window; otherwise stale queued button events are cleanly flushed.
unsafe fn drain_queued_hook_clicks_unborrowed(cell: &TacticalCell, accept_clicks: bool) {
    let hwnd = match cell.rt.try_borrow() {
        Ok(rt) => rt.hwnd,
        Err(_) => return,
    };
    let mut msg = MSG::default();
    let mut drained = 0usize;
    while drained < 16
        && PeekMessageW(
            &mut msg,
            hwnd,
            WM_APP_HOOK_MOUSE,
            WM_APP_HOOK_MOUSE,
            PM_REMOVE,
        )
        .as_bool()
    {
        drained += 1;
        if !accept_clicks {
            continue;
        }
        let (cx, cy) = lparam_xy(msg.lParam);
        let stop_draining = {
            let Ok(mut rt) = cell.rt.try_borrow_mut() else {
                break;
            };
            if !rt.visible || !rt.session_committed {
                true
            } else {
                match msg.wParam.0 {
                    HOOK_BTN_LMB_DOWN => {
                        rt.consumed_mouse_flag.store(true, Ordering::Release);
                        rt.cursor_pos = Some((cx, cy));
                        let action = rt
                            .layout
                            .as_ref()
                            .zip(rt.state.as_ref())
                            .and_then(|(l, s)| evaluate_left_click(cx, cy, l, s));
                        let close_on_place = rt.state.as_ref().is_some_and(|s| s.close_on_place);
                        match action {
                            Some(act @ TacticalMapAction::PlacePin { .. }) => {
                                rt.push_action(act);
                                close_on_place
                            }
                            Some(TacticalMapAction::Closed) => true,
                            Some(TacticalMapAction::SelectKind(kind)) => {
                                if let Some(st) = rt.state.as_mut() {
                                    st.selected_kind = kind;
                                }
                                rt.push_action(TacticalMapAction::SelectKind(kind));
                                false
                            }
                            Some(TacticalMapAction::SetPermanent(perm)) => {
                                if let Some(st) = rt.state.as_mut() {
                                    st.pin_permanent = perm;
                                }
                                rt.push_action(TacticalMapAction::SetPermanent(perm));
                                false
                            }
                            Some(TacticalMapAction::SetCloseOnPlace(val)) => {
                                if let Some(st) = rt.state.as_mut() {
                                    st.close_on_place = val;
                                }
                                rt.push_action(TacticalMapAction::SetCloseOnPlace(val));
                                false
                            }
                            Some(TacticalMapAction::SetClearOnOpen(val)) => {
                                if let Some(st) = rt.state.as_mut() {
                                    st.clear_on_open = val;
                                }
                                rt.push_action(TacticalMapAction::SetClearOnOpen(val));
                                false
                            }
                            Some(TacticalMapAction::ClearOwnPins { from_preview }) => {
                                if let Some(st) = rt.state.as_mut() {
                                    st.pins.retain(|p| !p.is_local);
                                    st.own_pin_count = 0;
                                }
                                rt.push_action(TacticalMapAction::ClearOwnPins { from_preview });
                                false
                            }
                            _ => false,
                        }
                    }
                    HOOK_BTN_RMB_DOWN => {
                        rt.consumed_mouse_flag.store(true, Ordering::Release);
                        rt.cursor_pos = Some((cx, cy));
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
                        }
                        false
                    }
                    _ => false,
                }
            }
        };
        if stop_draining {
            while drained < 32
                && PeekMessageW(
                    &mut msg,
                    hwnd,
                    WM_APP_HOOK_MOUSE,
                    WM_APP_HOOK_MOUSE,
                    PM_REMOVE,
                )
                .as_bool()
            {
                drained += 1;
            }
            break;
        }
    }
}

/// Drops `WH_MOUSE_LL` (`MouseHookGuard`) FIRST, preserves any already-intercepted hook button
/// clicks from the committed session without repainting, commits hidden visibility state, and
/// keeps `cached_pm` / `panel_bgra` / `cached_dib` / `base_cache` WARM for instant next opens!
/// Never changes foreground focus (DBD stays focused throughout).
unsafe fn close_now_unborrowed(
    cell: &TacticalCell,
    suppress_reopen: bool,
    emit_closed: bool,
) {
    let (hwnd_to_hide, hook_to_drop, was_visible, was_committed) = {
        let Ok(mut rt) = cell.rt.try_borrow_mut() else {
            return;
        };
        // Latch Hold-mode dismissal BEFORE clearing `is_open_flag` so the engine loop can NEVER
        // observe `!is_open` before `hold_dismissed_until_release` is set!
        if suppress_reopen {
            rt.suppress_reopen_flag.store(true, Ordering::Release);
        }
        rt.is_opening_flag.store(false, Ordering::Release);
        let hook = rt.hook_guard.take();
        if !rt.visible && hook.is_none() {
            rt.session_committed = false;
            rt.is_open_flag.store(false, Ordering::Release);
            rt.opened_over_dbd_flag.store(false, Ordering::Release);
            return;
        }
        (rt.hwnd, hook, rt.visible, rt.session_committed)
    };
    // 1. Uninstall WH_MOUSE_LL FIRST outside any RefCell borrow (joins hook thread so all
    //    swallowed clicks are already in our window queue and no new ones can arrive).
    drop(hook_to_drop);
    // 2. Preserve already-intercepted hook clicks for this committed session (zero repaints!).
    drain_queued_hook_clicks_unborrowed(cell, was_visible && was_committed);
    // 3. Now commit hidden state and emit `Closed` AFTER any accepted pin actions.
    if let Ok(mut rt) = cell.rt.try_borrow_mut() {
        rt.visible = false;
        rt.session_committed = false;
        rt.cursor_pos = None;
        rt.hover_target = TacticalHoverTarget::None;
        rt.is_open_flag.store(false, Ordering::Release);
        rt.opened_over_dbd_flag.store(false, Ordering::Release);
        if was_visible && emit_closed {
            rt.push_action(TacticalMapAction::Closed);
        }
    }
    // Keep `base_cache`, `cached_pm`, `panel_bgra`, and `cached_dib` WARM across closes so the
    // next open takes ~1-2ms; only clean any stamped software cursor pixels out of `cached_dib`.
    if let Ok(mut sc) = cell.scratch.try_borrow_mut() {
        sc.restore_prev_cursor_bbox();
    }
    let _ = ShowWindow(hwnd_to_hide, SW_HIDE);
}

unsafe fn prewarm_unborrowed(cell: &TacticalCell, state: TacticalMapState) {
    let busy = cell
        .rt
        .try_borrow()
        .is_ok_and(|rt| rt.visible || rt.is_opening_flag.load(Ordering::Acquire));
    if busy {
        return;
    }
    if let Ok(mut sc) = cell.scratch.try_borrow_mut() {
        let _ = render_into_scratch(&mut sc, &state, None, &TacticalHoverTarget::None, false);
        let _ = sc.cursor_sprite(SoftwareCursorKind::Crosshair);
        let _ = sc.cursor_sprite(SoftwareCursorKind::Hand);
        let _ = sc.cursor_sprite(SoftwareCursorKind::Arrow);
    }
}

unsafe fn open_with_unborrowed(cell: &TacticalCell, gen: u64, mut state: TacticalMapState) {
    let (
        hwnd,
        open_gen_flag,
        is_open_flag,
        is_opening_flag,
        over_dbd_flag,
        suppress_flag,
        test_fg_override,
    ) = {
        let Ok(rt) = cell.rt.try_borrow() else {
            return;
        };
        (
            rt.hwnd,
            Arc::clone(&rt.open_gen_flag),
            Arc::clone(&rt.is_open_flag),
            Arc::clone(&rt.is_opening_flag),
            Arc::clone(&rt.opened_over_dbd_flag),
            Arc::clone(&rt.suppress_reopen_flag),
            rt.test_fg_override.clone(),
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
            let was_visible_or_hooked = cell
                .rt
                .try_borrow()
                .is_ok_and(|rt| rt.visible || rt.hook_guard.is_some());
            if was_visible_or_hooked {
                close_now_unborrowed(cell, suppress, true);
            } else {
                is_opening_flag.store(false, Ordering::Release);
                is_open_flag.store(false, Ordering::Release);
                over_dbd_flag.store(false, Ordering::Release);
                if let Ok(rt) = cell.rt.try_borrow() {
                    rt.push_action(TacticalMapAction::Closed);
                }
            }
        }
    };

    // 1. Pre-render cancellation, Hold check, and initial foreground validation.
    if open_gen_flag.load(Ordering::Acquire) != gen {
        return;
    }
    if state.hold_mode && !state.opened_from_preview {
        if let Some(combo) = state.hotkey_combo {
            if !combo_is_held_async(combo) {
                abort_self_cancel(should_suppress_reopen_on_hold_dismiss(is_vk_down_async(
                    combo.vk,
                )));
                return;
            }
        }
    }

    let opened_from_preview = state.opened_from_preview;
    let over_dbd = state.opened_over_dbd;
    let expected_dbd = state.expected_dbd;

    let opened_fg = if over_dbd {
        let Some((dbd_hwnd, _dbd_pid, is_iconic)) =
            verify_dbd_foreground_live(expected_dbd, &test_fg_override)
        else {
            abort_self_cancel(true);
            return;
        };
        if is_iconic {
            abort_self_cancel(true);
            return;
        }
        dbd_hwnd
    } else {
        if !opened_from_preview
            && verify_dbd_foreground_live(None, &test_fg_override)
                .is_some_and(|(_, _, is_iconic)| !is_iconic)
        {
            // DBD regained foreground between the engine's desktop-open decision and worker
            // execution — abort instead of presenting an unhooked interactive map over DBD!
            abort_self_cancel(true);
            return;
        }
        current_fg_raw(&test_fg_override)
    };

    let esc_was_down = is_vk_down_async(VK_ESCAPE.0 as i32);
    let digits_was_down = sample_digit_keys_async();
    let open_key_seen_up = opened_from_preview
        || state
            .hotkey_combo
            .is_none_or(|c| !is_vk_down_async(c.vk));
    let prev_hotkey_down = state
        .hotkey_combo
        .is_some_and(|c| combo_is_held_async(c));

    // 2. Render panel into warm scratch BEFORE showing the HWND.
    //    If `clear_on_open` is active, strip local pins from our local copy so the first visible
    //    frame is clean, while deferring the authoritative `ClearOwnPins` action until AFTER
    //    successful presentation AND final generation/foreground validation!
    let clear_on_open_now = state.clear_on_open
        && (state.own_pin_count > 0 || state.pins.iter().any(|p| p.is_local));
    if clear_on_open_now {
        state.pins.retain(|p| !p.is_local);
        state.own_pin_count = 0;
    }

    #[cfg(test)]
    let test_force_hook_fail = cell
        .rt
        .try_borrow()
        .is_ok_and(|rt| rt.fail_hook_install.load(Ordering::Acquire));
    #[cfg(not(test))]
    let test_force_hook_fail = false;

    let want_hook = over_dbd && !opened_from_preview && (!test_fg_override.is_set() || test_force_hook_fail);
    let init_cursor = if want_hook {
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
        let vis_own = state.pins.iter().filter(|p| p.is_local).count();
        let pre_layout = compute_tactical_layout(
            state.target_bounds,
            state.height_pct,
            img_aspect,
            state.own_pin_count.max(vis_own),
            state.pin_ttl_sec,
            state.lang,
        );
        Some((
            pre_layout.map_rect.0 + pre_layout.map_rect.2 * 0.5,
            pre_layout.map_rect.1 + pre_layout.map_rect.3 * 0.5,
        ))
    } else {
        None
    };

    let rendered = {
        let Ok(mut sc) = cell.scratch.try_borrow_mut() else {
            return;
        };
        render_into_scratch(
            &mut sc,
            &state,
            init_cursor,
            &TacticalHoverTarget::None,
            want_hook,
        )
    };
    let Some((layout, synced_hover, init_cursor, x, y, w, h)) = rendered else {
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

    // 3. Post-render cancellation & foreground revalidation IMMEDIATELY BEFORE presenting:
    //    Spacebar is intentionally NOT checked so generator/healing skillchecks go straight to DBD!
    if open_gen_flag.load(Ordering::Acquire) != gen {
        return;
    }
    if state.hold_mode && !opened_from_preview {
        if let Some(combo) = state.hotkey_combo {
            if !combo_is_held_async(combo) {
                abort_self_cancel(should_suppress_reopen_on_hold_dismiss(is_vk_down_async(
                    combo.vk,
                )));
                return;
            }
        }
    }
    if !esc_was_down && is_vk_down_async(VK_ESCAPE.0 as i32) {
        abort_self_cancel(true);
        return;
    }
    let post_fg = current_fg_raw(&test_fg_override);
    let post_fg_is_dbd =
        verify_dbd_foreground_live(if over_dbd { expected_dbd } else { None }, &test_fg_override)
            .is_some_and(|(_, _, is_iconic)| !is_iconic);
    let post_fg_ok = is_foreground_valid_for_open(
        opened_from_preview,
        over_dbd,
        expected_dbd.map_or(0, |(h, _)| h),
        opened_fg.0 as isize,
        post_fg.0 as isize,
        post_fg_is_dbd,
    );
    if !post_fg_ok {
        abort_self_cancel(true);
        return;
    }

    let exclude = state.exclude_from_capture;
    let win_x = layout.win_x;
    let win_y = layout.win_y;
    let win_w = layout.win_w as i32;
    let win_h = layout.win_h as i32;

    // 4. Commit pre-show runtime state FIRST (without emitting `ClearOwnPins` or flipping
    //    `is_open_flag` yet!), then drop borrow BEFORE every Win32 call!
    let prev_hook = {
        let Ok(mut rt) = cell.rt.try_borrow_mut() else {
            return;
        };
        if open_gen_flag.load(Ordering::Acquire) != gen {
            return;
        }
        let old_hook = rt.hook_guard.take();
        rt.opened_fg = opened_fg;
        rt.opened_at = Instant::now();
        rt.open_key_seen_up = open_key_seen_up;
        rt.prev_hotkey_down = prev_hotkey_down;
        rt.esc_was_down = esc_was_down;
        rt.digits_was_down = digits_was_down;
        rt.cursor_pos = init_cursor;
        rt.hover_target = synced_hover;
        rt.layout = Some(layout.clone());
        rt.state = Some(state);
        rt.visible = true;
        rt.session_committed = false;
        rt.opened_over_dbd_flag.store(over_dbd, Ordering::Release);
        old_hook
    };
    drop(prev_hook);
    // Flush any stale queued WM_APP_HOOK_MOUSE before installing a fresh hook for this session.
    drain_queued_hook_clicks_unborrowed(cell, false);

    // 5. Present non-activating topmost layered window (`WS_EX_NOACTIVATE` + `SWP_NOACTIVATE`).
    //    DBD keeps foreground focus at all times -> audio stays live & Space reaches skillchecks!
    apply_exclude_affinity_unborrowed(cell, exclude);
    let mut installed_hook = if want_hook {
        if test_force_hook_fail {
            None
        } else {
            let init_pt = init_cursor.unwrap_or((
                layout.map_rect.0 + layout.map_rect.2 * 0.5,
                layout.map_rect.1 + layout.map_rect.3 * 0.5,
            ));
            MouseHookGuard::install(hwnd, opened_fg, &layout, init_pt)
        }
    } else {
        None
    };
    if want_hook && installed_hook.is_none() {
        // Never present an unprotected in-game map over DBD or erase pins when WH_MOUSE_LL fails!
        abort_self_cancel(true);
        return;
    }

    let presented = cell
        .scratch
        .try_borrow()
        .is_ok_and(|sc| present_scratch_layered(hwnd, &sc, x, y, w, h));
    if !presented {
        drop(installed_hook);
        abort_self_cancel(false);
        return;
    }
    let swp_ok = SetWindowPos(
        hwnd,
        HWND_TOPMOST,
        win_x,
        win_y,
        win_w,
        win_h,
        SWP_NOACTIVATE | SWP_SHOWWINDOW,
    )
    .is_ok();
    if !swp_ok {
        drop(installed_hook);
        abort_self_cancel(false);
        return;
    }
    if exclude && crate::overlay::supports_exclude_from_capture_os() {
        let _ = SetWindowDisplayAffinity(hwnd, WDA_EXCLUDEFROMCAPTURE);
    }

    // 6. Final generation & foreground validation AFTER presentation.
    let final_fg = current_fg_raw(&test_fg_override);
    let final_fg_is_dbd =
        verify_dbd_foreground_live(if over_dbd { expected_dbd } else { None }, &test_fg_override)
            .is_some_and(|(_, _, is_iconic)| !is_iconic);
    let final_fg_ok = is_foreground_valid_for_open(
        opened_from_preview,
        over_dbd,
        expected_dbd.map_or(0, |(h, _)| h),
        opened_fg.0 as isize,
        final_fg.0 as isize,
        final_fg_is_dbd,
    );

    let commit_ok = {
        let Ok(mut rt) = cell.rt.try_borrow_mut() else {
            drop(installed_hook);
            return;
        };
        if open_gen_flag.load(Ordering::Acquire) != gen || !rt.visible || !final_fg_ok {
            false
        } else {
            rt.hook_guard = installed_hook.take();
            rt.session_committed = true;
            if clear_on_open_now {
                rt.push_action(TacticalMapAction::ClearOwnPins {
                    from_preview: opened_from_preview,
                });
            }
            rt.is_open_flag.store(true, Ordering::Release);
            rt.is_opening_flag.store(false, Ordering::Release);
            true
        }
    };
    drop(installed_hook);
    if !commit_ok {
        if open_gen_flag
            .compare_exchange(gen, gen.wrapping_add(1), Ordering::AcqRel, Ordering::Acquire)
            .is_ok()
        {
            close_now_unborrowed(cell, !final_fg_ok, true);
        } else {
            let old_hook = if let Ok(mut rt) = cell.rt.try_borrow_mut() {
                rt.visible = false;
                rt.session_committed = false;
                rt.hook_guard.take()
            } else {
                None
            };
            drop(old_hook);
            drain_queued_hook_clicks_unborrowed(cell, false);
            if let Ok(mut sc) = cell.scratch.try_borrow_mut() {
                sc.restore_prev_cursor_bbox();
            }
            let _ = ShowWindow(hwnd, SW_HIDE);
        }
    }
}

/// Non-consuming keyboard & foreground observer (polled at ~8ms ONLY while the tactical map is open;
/// 0% CPU while closed). Handles Esc, Hold-mode release, Toggle re-press, foreground departure
/// (Alt+Tab), and 1–7 marker switching — intentionally letting Spacebar reach DBD for skillchecks!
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
        let opened_over_dbd = st.opened_over_dbd;
        let hotkey_combo = st.hotkey_combo;

        // 1. Instant Esc dismissal (rising edge).
        let esc_now = is_vk_down_async(VK_ESCAPE.0 as i32);
        let esc_edge = esc_now && !rt.esc_was_down;
        rt.esc_was_down = esc_now;
        if esc_edge {
            PollAction::Close {
                suppress_reopen: true,
            }
        } else {
            // 2. Hold release or Toggle re-press.
            let hk_down = hotkey_combo.is_some_and(|c| combo_is_held_async(c));
            let hk_edge = hk_down && !rt.prev_hotkey_down;
            rt.prev_hotkey_down = hk_down;
            if hold_mode && hotkey_combo.is_some() && !hk_down {
                let base_still_down = hotkey_combo.is_some_and(|c| is_vk_down_async(c.vk));
                PollAction::Close {
                    suppress_reopen: should_suppress_reopen_on_hold_dismiss(base_still_down),
                }
            } else if !hold_mode && rt.open_key_seen_up && hk_edge {
                rt.consumed_tactical_hotkey_flag
                    .store(true, Ordering::Release);
                PollAction::Close {
                    suppress_reopen: true,
                }
            } else {
                // 3. Foreground departure observer (Alt+Tab / Win key / DBD exit or minimize).
                let cur_fg = current_fg_raw(&rt.test_fg_override);
                let mut next_pid = 0u32;
                if !cur_fg.0.is_null() {
                    let _ = GetWindowThreadProcessId(cur_fg, Some(&mut next_pid));
                }
                let activating_own_app = crate::glass_scene::menu_hwnd()
                    .is_some_and(|m| m == cur_fg)
                    || (next_pid != 0 && next_pid == std::process::id());
                let dbd_iconic = opened_over_dbd
                    && !rt.test_fg_override.is_set()
                    && !rt.opened_fg.0.is_null()
                    && IsIconic(rt.opened_fg).as_bool();
                if dbd_iconic
                    || should_close_on_foreground_poll_noactivate(
                        opened_from_preview,
                        opened_over_dbd,
                        cur_fg.0 as isize,
                        rt.opened_fg.0 as isize,
                        activating_own_app,
                    )
                {
                    PollAction::Close {
                        suppress_reopen: true,
                    }
                } else {
                    // 4. Non-consuming 1..7 / Numpad 1..7 marker switching (exempting the active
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

#[inline]
fn should_accept_pointer_move(is_hook_move: bool, hook_owns_cursor: bool) -> bool {
    is_hook_move || !hook_owns_cursor
}

unsafe fn handle_pointer_move_unborrowed(cell: &TacticalCell, pos: (f32, f32), is_hook_move: bool) {
    enum MoveRepaint {
        None,
        Full,
        CursorOnly,
    }
    let mode = {
        let Ok(mut rt) = cell.rt.try_borrow_mut() else {
            return;
        };
        let hook_owns_cursor = rt.hook_guard.is_some()
            || HOOK_ACTIVE.load(Ordering::Acquire)
            || rt
                .state
                .as_ref()
                .is_some_and(|s| s.opened_over_dbd && !s.opened_from_preview);
        if !rt.visible || !should_accept_pointer_move(is_hook_move, hook_owns_cursor) {
            MoveRepaint::None
        } else {
            rt.refresh_open_key_seen_up();
            rt.cursor_pos = Some(pos);
            if let (Some(ref layout), Some(ref st)) = (&rt.layout, &rt.state) {
                let next_hover = compute_hover_target(Some(pos), layout, st);
                if next_hover != rt.hover_target {
                    rt.hover_target = next_hover;
                    MoveRepaint::Full
                } else if is_hook_move && rt.hook_guard.is_some() {
                    MoveRepaint::CursorOnly
                } else {
                    MoveRepaint::None
                }
            } else {
                MoveRepaint::None
            }
        }
    };
    match mode {
        MoveRepaint::None => {}
        MoveRepaint::Full => paint_current_unborrowed(cell),
        MoveRepaint::CursorOnly => paint_cursor_only_unborrowed(cell),
    }
}

unsafe fn handle_left_click_unborrowed(cell: &TacticalCell, cx: f32, cy: f32) {
    enum LmbOutcome {
        None,
        PlaceAndClose(TacticalMapAction),
        Close,
        Repaint,
    }
    let outcome = {
        let Ok(mut rt) = cell.rt.try_borrow_mut() else {
            return;
        };
        if !rt.visible {
            LmbOutcome::None
        } else {
            // Mark mouse click consumed BEFORE closing so 1v1 auto-start suppresses it!
            rt.consumed_mouse_flag.store(true, Ordering::Release);
            rt.cursor_pos = Some((cx, cy));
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
}

unsafe fn handle_right_click_unborrowed(cell: &TacticalCell, cx: f32, cy: f32) {
    let repaint = {
        let Ok(mut rt) = cell.rt.try_borrow_mut() else {
            return;
        };
        if !rt.visible {
            false
        } else {
            rt.consumed_mouse_flag.store(true, Ordering::Release);
            rt.cursor_pos = Some((cx, cy));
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
}

unsafe fn handle_aux_button_unborrowed(cell: &TacticalCell, vk: i32, is_down: bool) {
    let should_close = {
        let Ok(mut rt) = cell.rt.try_borrow_mut() else {
            return;
        };
        if !rt.visible {
            None
        } else if is_down {
            rt.consumed_mouse_flag.store(true, Ordering::Release);
            let is_hold = rt
                .state
                .as_ref()
                .is_some_and(|s| s.hold_mode && !s.opened_from_preview);
            let close_match = !is_hold && rt.open_key_seen_up && rt.hotkey_matches_vk(vk);
            if close_match {
                rt.consumed_tactical_hotkey_flag
                    .store(true, Ordering::Release);
                Some(true)
            } else {
                None
            }
        } else {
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
            close_hold.then_some(false)
        }
    };
    if let Some(suppress_reopen) = should_close {
        close_now_unborrowed(cell, suppress_reopen, true);
    }
}

unsafe fn handle_wheel_unborrowed(cell: &TacticalCell, delta: i16) {
    if delta == 0 {
        return;
    }
    let repaint = {
        let Ok(mut rt) = cell.rt.try_borrow_mut() else {
            return;
        };
        if !rt.visible {
            false
        } else if let Some(st) = rt.state.as_mut() {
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
    };
    if repaint {
        paint_current_unborrowed(cell);
    }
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
        // NEVER steal foreground activation from DBD -> game audio stays 100% live and Spacebar
        // skillchecks go straight to DBD while WH_MOUSE_LL intercepts clicks & virtual pointer!
        WM_MOUSEACTIVATE => LRESULT(MA_NOACTIVATE as isize),
        // Hide cleanly on WM_CLOSE (e.g. Alt+F4) instead of letting DefWindowProcW destroy our reusable HWND.
        WM_CLOSE => {
            close_now_unborrowed(cell, true, true);
            LRESULT(0)
        }
        // Scoped WH_MOUSE_LL events posted from `tactical_mouse_ll_proc` when open over DBD:
        WM_APP_HOOK_FG_LOST => {
            close_now_unborrowed(cell, true, true);
            LRESULT(0)
        }
        WM_APP_HOOK_MOVE => {
            // Clear coalescing flag BEFORE reading `HOOK_VIRT_X/Y` so no concurrent move is lost.
            HOOK_MOVE_POSTED.store(false, Ordering::Release);
            let (vx, vy) = MouseHookGuard::last_virt_screen_pos();
            let local_opt = cell.rt.try_borrow().ok().and_then(|rt| {
                rt.visible
                    .then_some(rt.layout.as_ref())
                    .flatten()
                    .map(|l| ((vx - l.win_x) as f32, (vy - l.win_y) as f32))
            });
            if let Some(pos) = local_opt {
                handle_pointer_move_unborrowed(cell, pos, true);
            }
            LRESULT(0)
        }
        WM_APP_HOOK_MOUSE => {
            let (cx, cy) = lparam_xy(lparam);
            match wparam.0 {
                HOOK_BTN_LMB_DOWN => handle_left_click_unborrowed(cell, cx, cy),
                HOOK_BTN_RMB_DOWN => handle_right_click_unborrowed(cell, cx, cy),
                HOOK_BTN_MMB_DOWN => handle_aux_button_unborrowed(cell, 0x04, true),
                HOOK_BTN_X1_DOWN => handle_aux_button_unborrowed(cell, 0x05, true),
                HOOK_BTN_X2_DOWN => handle_aux_button_unborrowed(cell, 0x06, true),
                HOOK_BTN_MMB_UP => handle_aux_button_unborrowed(cell, 0x04, false),
                HOOK_BTN_X1_UP => handle_aux_button_unborrowed(cell, 0x05, false),
                HOOK_BTN_X2_UP => handle_aux_button_unborrowed(cell, 0x06, false),
                _ => {}
            }
            LRESULT(0)
        }
        WM_APP_HOOK_WHEEL => {
            handle_wheel_unborrowed(cell, wparam.0 as u16 as i16);
            LRESULT(0)
        }
        // Suppress DefWindowProcW system beep on Alt+<key> and Alt menu-loop hang.
        WM_SYSCHAR | WM_CHAR => LRESULT(0),
        WM_SYSCOMMAND => {
            if ((wparam.0 & 0xFFF0) as u32) == SC_KEYMENU {
                return LRESULT(0);
            }
            DefWindowProcW(hwnd, msg, wparam, lparam)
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
                    if vk == VK_ESCAPE.0 as i32
                        || (vk == VK_F4.0 as i32 && is_vk_down_async(VK_MENU.0 as i32))
                    {
                        if vk == VK_ESCAPE.0 as i32 {
                            rt.esc_was_down = true;
                        }
                        KeyOutcome::Close {
                            suppress_reopen: true,
                        }
                    } else {
                        let hotkey_combo = rt.state.as_ref().and_then(|s| s.hotkey_combo);
                        let is_hold = rt
                            .state
                            .as_ref()
                            .is_some_and(|s| s.hold_mode && !s.opened_from_preview);
                        let mod_busy = digit_hotkey_modifiers_busy(
                            is_vk_down_async(VK_CONTROL.0 as i32),
                            is_vk_down_async(VK_MENU.0 as i32),
                            is_hold,
                            hotkey_combo,
                        );
                        let is_bound_vk = hotkey_combo.is_some_and(|c| c.vk == vk);
                        if !is_repeat
                            && !mod_busy
                            && !is_bound_vk
                            && key_vk_to_pin_kind(vk).is_some()
                        {
                            let kind = key_vk_to_pin_kind(vk).unwrap();
                            rt.digits_was_down[kind.index()] = true;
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
                        } else if !is_repeat
                            && !is_hold
                            && (rt.open_key_seen_up
                                || rt.opened_at.elapsed() >= Duration::from_millis(120))
                            && rt.hotkey_matches_vk(vk)
                        {
                            rt.consumed_tactical_hotkey_flag
                                .store(true, Ordering::Release);
                            KeyOutcome::Close {
                                suppress_reopen: true,
                            }
                        } else {
                            KeyOutcome::None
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
                let vk = wparam.0 as i32;
                if vk == VK_ESCAPE.0 as i32 {
                    rt.esc_was_down = false;
                }
                if !rt.visible {
                    None
                } else {
                    let mut close_suppress = None;
                    if let Some(combo) = rt.state.as_ref().and_then(|s| s.hotkey_combo) {
                        let is_hold = rt
                            .state
                            .as_ref()
                            .is_some_and(|s| s.hold_mode && !s.opened_from_preview);
                        if vk == combo.vk {
                            rt.open_key_seen_up = true;
                            if is_hold {
                                close_suppress = Some(false);
                            }
                        } else if is_hold
                            && ((combo.alt && vk == VK_MENU.0 as i32)
                                || (combo.ctrl && vk == VK_CONTROL.0 as i32)
                                || (combo.shift && vk == VK_SHIFT.0 as i32))
                        {
                            close_suppress = Some(should_suppress_reopen_on_hold_dismiss(
                                is_vk_down_async(combo.vk),
                            ));
                        }
                    }
                    close_suppress
                }
            };
            if let Some(suppress_reopen) = should_close {
                close_now_unborrowed(cell, suppress_reopen, true);
            }
            LRESULT(0)
        }
        WM_MBUTTONDOWN | WM_XBUTTONDOWN => {
            let vk = if msg == WM_MBUTTONDOWN {
                0x04
            } else if ((wparam.0 >> 16) & 0xFFFF) == 1 {
                0x05
            } else {
                0x06
            };
            handle_aux_button_unborrowed(cell, vk, true);
            LRESULT(0)
        }
        WM_MBUTTONUP | WM_XBUTTONUP => {
            let vk = if msg == WM_MBUTTONUP {
                0x04
            } else if ((wparam.0 >> 16) & 0xFFFF) == 1 {
                0x05
            } else {
                0x06
            };
            handle_aux_button_unborrowed(cell, vk, false);
            LRESULT(0)
        }
        WM_MOUSEWHEEL => {
            let delta = ((wparam.0 >> 16) & 0xFFFF) as i16;
            handle_wheel_unborrowed(cell, delta);
            LRESULT(0)
        }
        WM_MOUSEMOVE => {
            handle_pointer_move_unborrowed(cell, lparam_xy(lparam), false);
            LRESULT(0)
        }
        WM_SETCURSOR => {
            enum CursorChoice {
                Default,
                HideOs,
                System(PCWSTR),
            }
            let choice = {
                let Ok(rt) = cell.rt.try_borrow() else {
                    return DefWindowProcW(hwnd, msg, wparam, lparam);
                };
                if !rt.visible {
                    CursorChoice::Default
                } else if rt.hook_guard.is_some() || HOOK_ACTIVE.load(Ordering::Acquire) {
                    // Software cursor is rendered directly into the layered DIB; hide the parked OS
                    // cursor even on the initial `SWP_SHOWWINDOW` `WM_SETCURSOR` before `rt.hook_guard` is stored.
                    CursorChoice::HideOs
                } else {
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
                    CursorChoice::System(id)
                }
            };
            match choice {
                CursorChoice::Default => DefWindowProcW(hwnd, msg, wparam, lparam),
                CursorChoice::HideOs => {
                    SetCursor(HCURSOR::default());
                    LRESULT(1)
                }
                CursorChoice::System(cursor_id) => {
                    if let Ok(cur) = LoadCursorW(None, cursor_id) {
                        SetCursor(cur);
                    }
                    LRESULT(1)
                }
            }
        }
        WM_LBUTTONDOWN => {
            let (cx, cy) = lparam_xy(lparam);
            handle_left_click_unborrowed(cell, cx, cy);
            LRESULT(0)
        }
        WM_RBUTTONDOWN => {
            let (cx, cy) = lparam_xy(lparam);
            handle_right_click_unborrowed(cell, cx, cy);
            LRESULT(0)
        }
        _ => DefWindowProcW(hwnd, msg, wparam, lparam),
    }
}

const MAX_WINDOW_MSGS_PER_ITER: usize = 12;

#[allow(clippy::too_many_arguments)]
fn run_tactical_window_thread(
    cmd: Arc<Mutex<Option<HostCommand>>>,
    actions: Arc<Mutex<(Vec<TacticalMapAction>, u64)>>,
    is_open_flag: Arc<AtomicBool>,
    is_opening_flag: Arc<AtomicBool>,
    opened_over_dbd_flag: Arc<AtomicBool>,
    open_gen_flag: Arc<AtomicU64>,
    suppress_reopen_flag: Arc<AtomicBool>,
    consumed_mouse_flag: Arc<AtomicBool>,
    consumed_tactical_hotkey_flag: Arc<AtomicBool>,
    close_pending: Arc<AtomicBool>,
    shutdown: Arc<AtomicBool>,
    hwnd_raw: Arc<AtomicIsize>,
    #[cfg(test)] pre_show_delay_ms: Arc<AtomicU64>,
    #[cfg(test)] fail_hook_install: Arc<AtomicBool>,
    test_fg_override: TestFgOverride,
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
        // Non-activating topmost layered popup: DBD keeps foreground focus (game audio stays 100%
        // live, Space hits skillchecks directly), while scoped `WH_MOUSE_LL` blocks clicks/scroll/
        // legacy cursor movement over DBD and drives a crisp software cursor on the tactical map.
        let ex = WS_EX_LAYERED | WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE;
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
        hwnd_raw.store(hwnd.0 as isize, Ordering::Release);

        let cell = Box::new(TacticalCell {
            rt: RefCell::new(WindowRuntime {
                hwnd,
                visible: false,
                session_committed: false,
                hook_guard: None,
                exclude_capture: false,
                opened_fg: HWND::default(),
                opened_at: Instant::now(),
                open_key_seen_up: true,
                prev_hotkey_down: false,
                esc_was_down: false,
                digits_was_down: [false; 7],
                state: None,
                layout: None,
                cursor_pos: None,
                hover_target: TacticalHoverTarget::None,
                actions,
                is_open_flag,
                is_opening_flag,
                opened_over_dbd_flag,
                open_gen_flag,
                suppress_reopen_flag,
                consumed_mouse_flag,
                consumed_tactical_hotkey_flag,
                #[cfg(test)]
                pre_show_delay_ms,
                #[cfg(test)]
                fail_hook_install,
                test_fg_override,
            }),
            scratch: RefCell::new(RenderScratch::default()),
        });
        SetWindowLongPtrW(hwnd, GWLP_USERDATA, (&*cell as *const TacticalCell) as isize);

        let take_next_cmd = || {
            cmd.lock().ok().and_then(|mut g| {
                let c = g.take();
                close_pending.store(false, Ordering::Release);
                c
            })
        };
        let handle_cmd = |c: HostCommand| match c {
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
            HostCommand::Prewarm { state } => prewarm_unborrowed(&cell, *state),
            HostCommand::Close { suppress_reopen } => {
                close_now_unborrowed(&cell, suppress_reopen, false);
            }
        };

        let mut msg = MSG::default();
        loop {
            if shutdown.load(Ordering::Acquire) {
                break;
            }
            // Prioritize pending Close commands BEFORE draining queued mouse repaints so
            // continuous high-frequency mouse traffic can never delay unhooking or shutdown.
            if close_pending.load(Ordering::Acquire) {
                if let Some(c) = take_next_cmd() {
                    handle_cmd(c);
                }
                if shutdown.load(Ordering::Acquire) {
                    break;
                }
            }
            let mut processed = 0usize;
            while processed < MAX_WINDOW_MSGS_PER_ITER {
                if shutdown.load(Ordering::Acquire) || close_pending.load(Ordering::Acquire) {
                    break;
                }
                if !PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE).as_bool() {
                    break;
                }
                let _ = TranslateMessage(&msg);
                DispatchMessageW(&msg);
                processed += 1;
            }
            if shutdown.load(Ordering::Acquire) {
                break;
            }
            poll_nonconsuming_input(&cell);
            if let Some(c) = take_next_cmd() {
                handle_cmd(c);
            }
            if shutdown.load(Ordering::Acquire) {
                break;
            }
            let more_msgs = processed >= MAX_WINDOW_MSGS_PER_ITER
                && PeekMessageW(&mut msg, None, 0, 0, PM_NOREMOVE).as_bool();
            if more_msgs {
                continue;
            }
            let fast_poll = cell.rt.try_borrow().is_ok_and(|rt| rt.visible);
            if let Some(ref w) = wake {
                let handles = [w.0];
                // When hidden: block infinitely (60s) with 0% CPU until woken;
                // when open: 8ms poll for Esc / Hold release / Toggle / 1-7 / foreground guard!
                let timeout_ms = if fast_poll { 8 } else { 60_000 };
                let _ = MsgWaitForMultipleObjectsEx(
                    Some(&handles),
                    timeout_ms,
                    QS_ALLINPUT,
                    MWMO_INPUTAVAILABLE,
                );
            } else {
                thread::sleep(Duration::from_millis(if fast_poll { 8 } else { 50 }));
            }
        }

        // Ensure WH_MOUSE_LL is unconditionally unhooked before thread exit!
        let leftover_hook = cell.rt.try_borrow_mut().ok().and_then(|mut rt| rt.hook_guard.take());
        drop(leftover_hook);
        hwnd_raw.store(0, Ordering::Release);
        SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
        if let Ok(mut sc) = cell.scratch.try_borrow_mut() {
            sc.cached_pm = None;
            sc.panel_bgra.clear();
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
            expected_dbd: None,
            exclude_from_capture: false,
        }
    }

    #[test]
    fn tactical_layout_targets_80_percent_height_scales_cleanly_and_maps_all_controls() {
        let layout = compute_tactical_layout((0, 0, 1920, 1080), 80, 1.0, 0, 15, UiLang::Ru);
        assert_eq!(layout.win_h, 864, "80% of 1080p must be 864px");
        assert!(
            layout.header_h >= 70.0 && layout.footer_h >= 90.0 && layout.ctrl_font_px >= 14.5,
            "1080p tactical chrome must be roomy and easy to read (header={}, footer={}, ctrl_font={})",
            layout.header_h,
            layout.footer_h,
            layout.ctrl_font_px
        );
        assert!(
            layout.win_w >= 900,
            "1080p tactical toolbar must have generous width around the map (got {}px)",
            layout.win_w
        );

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
    fn tactical_host_noactivate_hook_events_prewarm_cancel_race_and_controls() {
        use windows::Win32::UI::Input::KeyboardAndMouse::VK_SPACE;
        use windows::Win32::UI::WindowsAndMessaging::{
            IsWindow, IsWindowVisible, SendMessageW, GWL_EXSTYLE, MA_NOACTIVATE, WM_CLOSE,
        };

        let host = TacticalMapHost::spawn();
        // Pin deterministic own-process foreground for Steps 1–8 so unrelated live desktop focus
        // changes during test execution cannot close the non-activating preview window!
        host.set_test_fg_override(Some((0x1111, std::process::id(), false, false)));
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

        // 1. Window MUST be non-activating (WS_EX_NOACTIVATE + MA_NOACTIVATE on WM_MOUSEACTIVATE)
        //    so DBD keeps foreground focus (zero audio mute, Space hits skillchecks directly),
        //    while scoped WH_MOUSE_LL intercepts clicks/scroll/virtual pointer when open over DBD!
        unsafe {
            let ex = GetWindowLongPtrW(hwnd, GWL_EXSTYLE) as u32;
            assert_ne!(
                ex & WS_EX_NOACTIVATE.0,
                0,
                "Tactical map HWND must set WS_EX_NOACTIVATE so DBD audio & Space skillchecks stay live (ex={ex:#x})"
            );
            let ma = SendMessageW(hwnd, WM_MOUSEACTIVATE, WPARAM(0), LPARAM(0));
            assert_eq!(
                ma,
                LRESULT(MA_NOACTIVATE as isize),
                "WM_MOUSEACTIVATE must return MA_NOACTIVATE so clicks never steal focus from DBD"
            );
        }

        let make_offscreen_state = || {
            let mut st = sample_state(0, Vec::new());
            st.target_bounds = (-4000, -4000, 1280, 720);
            st.opened_from_preview = true;
            st
        };

        // 1b. Prewarm renders buffers off-screen while hidden WITHOUT showing HWND or emitting actions!
        host.prewarm(make_offscreen_state());
        thread::sleep(Duration::from_millis(40));
        assert!(!host.is_open(), "prewarm must never open tactical map");
        unsafe {
            assert!(!IsWindowVisible(hwnd).as_bool(), "prewarm must keep HWND hidden");
        }
        assert!(host.take_actions().is_empty(), "prewarm must emit zero actions");

        // 2. Cancellation safety with `clear_on_open`: cancelling an open mid-render MUST NOT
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

        let close_and_wait = |suppress: bool| {
            host.close(suppress);
            let t0 = Instant::now();
            while t0.elapsed() < Duration::from_secs(2) {
                if !host.is_open() && !unsafe { IsWindowVisible(hwnd).as_bool() } {
                    return;
                }
                thread::sleep(Duration::from_millis(5));
            }
            panic!("TacticalMapHost did not close");
        };

        // 3. Open tactical map, verify WM_SYSCHAR/SC_KEYMENU don't beep/hang, gameplay keys
        //    INCLUDING Spacebar do NOT close the map (Spacebar hits DBD skillchecks directly!),
        //    and 1-7 + wheel change marker type!
        open_and_wait(make_offscreen_state());

        unsafe {
            let r_syschar = SendMessageW(hwnd, WM_SYSCHAR, WPARAM('m' as usize), LPARAM(0));
            assert_eq!(r_syschar, LRESULT(0));
            let r_sysmenu =
                SendMessageW(hwnd, WM_SYSCOMMAND, WPARAM(SC_KEYMENU as usize), LPARAM(0));
            assert_eq!(r_sysmenu, LRESULT(0));

            assert_eq!(SendMessageW(hwnd, WM_KEYDOWN, WPARAM(b'W' as usize), LPARAM(0)), LRESULT(0));
            assert_eq!(SendMessageW(hwnd, WM_KEYDOWN, WPARAM(b'E' as usize), LPARAM(0)), LRESULT(0));
            assert_eq!(SendMessageW(hwnd, WM_KEYDOWN, WPARAM(VK_CONTROL.0 as usize), LPARAM(0)), LRESULT(0));
            assert_eq!(SendMessageW(hwnd, WM_KEYDOWN, WPARAM(VK_SPACE.0 as usize), LPARAM(0)), LRESULT(0));
            assert!(
                host.is_open(),
                "Spacebar (DBD skillchecks) and gameplay keys must NOT close the non-activating tactical map"
            );

            let _ = SendMessageW(hwnd, WM_KEYDOWN, WPARAM(0x63), LPARAM(0));
            let wheel_down = ((-120i16 as u16) as usize) << 16;
            let _ = SendMessageW(hwnd, WM_MOUSEWHEEL, WPARAM(wheel_down), LPARAM(0));
            let _ = SendMessageW(hwnd, WM_KEYDOWN, WPARAM(VK_ESCAPE.0 as usize), LPARAM(0));
        }
        assert!(!host.is_open(), "Esc must immediately close tactical map");
        assert!(host.is_reopen_suppressed(), "Esc close must latch reopen suppression");
        host.clear_reopen_suppression();
        let actions = host.take_actions();
        assert!(actions.contains(&TacticalMapAction::SelectKind(SwfMapPinKind::ThreeGen)));
        assert!(actions.contains(&TacticalMapAction::SelectKind(SwfMapPinKind::Pallet)));
        assert!(actions.contains(&TacticalMapAction::Closed));

        // 3b. WM_CLOSE (e.g. Alt+F4) must hide cleanly without destroying reusable HWND!
        open_and_wait(make_offscreen_state());
        unsafe {
            let _ = SendMessageW(hwnd, WM_CLOSE, WPARAM(0), LPARAM(0));
            assert!(
                IsWindow(hwnd).as_bool(),
                "WM_CLOSE must hide the reusable tactical HWND instead of destroying it"
            );
        }
        assert!(!host.is_open(), "WM_CLOSE must close tactical map cleanly");
        host.clear_reopen_suppression();
        assert!(host.take_actions().contains(&TacticalMapAction::Closed));

        // 4. Scoped WH_MOUSE_LL posted messages (`WM_APP_HOOK_MOUSE`, `WM_APP_HOOK_WHEEL`,
        //    `WM_APP_HOOK_FG_LOST`) drive pin placement, marker cycling, and instant Alt+Tab close!
        let st_hook = make_offscreen_state();
        open_and_wait(st_hook.clone());
        let layout = compute_tactical_layout(
            st_hook.target_bounds,
            st_hook.height_pct,
            1.0,
            0,
            st_hook.pin_ttl_sec,
            st_hook.lang,
        );
        let cx_i = (layout.map_rect.0 + layout.map_rect.2 * 0.5).round() as i32;
        let cy_i = (layout.map_rect.1 + layout.map_rect.3 * 0.5).round() as i32;
        unsafe {
            let _ = SendMessageW(
                hwnd,
                WM_APP_HOOK_WHEEL,
                WPARAM((-120i16 as u16) as usize),
                LPARAM(0),
            );
            let _ = SendMessageW(
                hwnd,
                WM_APP_HOOK_MOUSE,
                WPARAM(HOOK_BTN_LMB_DOWN),
                pack_xy_lparam(cx_i, cy_i),
            );
            assert!(
                host.is_open(),
                "WH_MOUSE_LL LMB pin placement with close_on_place=false must stay open"
            );
            assert!(
                host.take_consumed_mouse_click(),
                "WH_MOUSE_LL LMB click must mark consumed_mouse_click for 1v1 suppression"
            );
            let _ = SendMessageW(hwnd, WM_APP_HOOK_FG_LOST, WPARAM(0), LPARAM(0));
        }
        assert!(!host.is_open(), "WM_APP_HOOK_FG_LOST must immediately close tactical map");
        assert!(host.is_reopen_suppressed());
        let hook_acts = host.take_actions();
        assert!(
            hook_acts.contains(&TacticalMapAction::SelectKind(SwfMapPinKind::Generator)),
            "WM_APP_HOOK_WHEEL down from Killer must select Generator (got {hook_acts:?})"
        );
        assert!(
            hook_acts.iter().any(|a| matches!(
                a,
                TacticalMapAction::PlacePin {
                    kind: SwfMapPinKind::Generator,
                    ..
                }
            )),
            "WM_APP_HOOK_MOUSE LMB must place Generator pin (got {hook_acts:?})"
        );
        assert!(hook_acts.contains(&TacticalMapAction::Closed));
        host.clear_reopen_suppression();

        // 5. Default stay-open behavior (`close_on_place == false`): LMB places a pin, keeps the
        //    tactical map OPEN, does NOT latch reopen suppression, and sets consumed_mouse_click!
        let st_lmb = make_offscreen_state();
        open_and_wait(st_lmb);
        let cx = cx_i as u32;
        let cy = cy_i as u32;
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

        // 6. Clicking bottom dock controls toggles Permanent / Auto-close / Clear-on-open inline,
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
        assert!(toggled.contains(&TacticalMapAction::SetPermanent(true)), "got {toggled:?}");
        assert!(toggled.contains(&TacticalMapAction::SetClearOnOpen(true)), "got {toggled:?}");
        assert!(toggled.contains(&TacticalMapAction::SetCloseOnPlace(true)), "got {toggled:?}");
        assert!(toggled.iter().any(|a| matches!(a, TacticalMapAction::PlacePin { .. })), "got {toggled:?}");
        assert!(toggled.contains(&TacticalMapAction::Closed), "got {toggled:?}");

        // 7. Successful open with `clear_on_open = true` and an existing own pin emits
        //    `ClearOwnPins { from_preview: true }` once the window genuinely opens, and a stale
        //    `host.update(...)` sent before `take_actions()` MUST NOT resurrect cleared pins or
        //    clobber an inline `SelectKind` pill click!
        host.clear_reopen_suppression();
        let mut st_clear_open = make_offscreen_state();
        st_clear_open.clear_on_open = true;
        st_clear_open.pins = vec![sample_own_pin];
        open_and_wait(st_clear_open.clone());
        host.update(st_clear_open);
        thread::sleep(Duration::from_millis(25));
        let clear_x = (layout.clear_btn_rect.0 + layout.clear_btn_rect.2 * 0.5).round() as u32;
        let clear_y = (layout.clear_btn_rect.1 + layout.clear_btn_rect.3 * 0.5).round() as u32;
        unsafe {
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

        // 8. Off-floor `clear_on_open` (`pins` empty on current floor, `own_pin_count == 1`)
        //    MUST still emit `ClearOwnPins` when the tactical window opens!
        close_and_wait(false);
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
        close_and_wait(false);
        host.clear_reopen_suppression();
        let _ = host.take_actions();

        // 9. Mid-render Alt+Tab to Discord over DBD MUST abort after render without showing HWND
        //    or emitting `ClearOwnPins`, and when DBD stays foreground, switching away after open
        //    auto-closes via the 8ms foreground poll!
        assert_eq!(
            host.hwnd_raw(),
            hwnd.0 as isize,
            "hwnd_raw must publish tactical HWND for OverlayHost"
        );
        let dbd_target = (0x6666_isize, 6666_u32);
        let discord_fg = (0x7777_isize, 7777_u32);
        let sample_pin = ActivePinView {
            id: "keep-pin-1".into(),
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
        let mut st_dbd = sample_state(0, vec![sample_pin]);
        st_dbd.target_bounds = (-4000, -4000, 1280, 720);
        st_dbd.opened_from_preview = false;
        st_dbd.opened_over_dbd = true;
        st_dbd.expected_dbd = Some(dbd_target);
        st_dbd.clear_on_open = true;

        host.set_test_fg_override(Some((dbd_target.0, dbd_target.1, true, false)));
        host.set_test_pre_show_delay_ms(80);
        host.open(st_dbd.clone());
        thread::sleep(Duration::from_millis(20));
        host.set_test_fg_override(Some((discord_fg.0, discord_fg.1, false, false)));
        let mut acts_b = Vec::new();
        let t_3b = Instant::now();
        while t_3b.elapsed() < Duration::from_secs(2) {
            acts_b.extend(host.take_actions());
            if !host.is_open_or_opening() && acts_b.contains(&TacticalMapAction::Closed) {
                break;
            }
            thread::sleep(Duration::from_millis(10));
        }
        assert!(!host.is_open(), "mid-render Alt+Tab must cancel open");
        unsafe {
            assert!(!IsWindowVisible(hwnd).as_bool(), "mid-render Alt+Tab must not show HWND");
        }
        assert!(
            !acts_b.iter().any(|a| matches!(a, TacticalMapAction::ClearOwnPins { .. })),
            "mid-render Alt+Tab must NEVER emit ClearOwnPins (got {acts_b:?})"
        );
        host.set_test_pre_show_delay_ms(0);
        host.clear_reopen_suppression();

        // Successful open over DBD (DBD keeps foreground!) -> switching to Discord auto-closes!
        host.set_test_fg_override(Some((dbd_target.0, dbd_target.1, true, false)));
        open_and_wait(st_dbd);
        let opened_acts = host.take_actions();
        assert!(
            opened_acts.contains(&TacticalMapAction::ClearOwnPins { from_preview: false }),
            "successful DBD open with clear_on_open must emit ClearOwnPins (got {opened_acts:?})"
        );
        host.set_test_fg_override(Some((discord_fg.0, discord_fg.1, false, false)));
        let t_away = Instant::now();
        while t_away.elapsed() < Duration::from_secs(2) {
            if !host.is_open() && !unsafe { IsWindowVisible(hwnd).as_bool() } {
                break;
            }
            thread::sleep(Duration::from_millis(5));
        }
        assert!(
            !host.is_open(),
            "Alt+Tab away from DBD must auto-close non-activating tactical map"
        );
        host.set_test_fg_override(None);
        drop(host);
    }

    #[test]
    fn tactical_noactivate_policy_ll_mouse_hook_and_software_cursor_roundtrip() {
        // 1. Non-activating foreground validation & poll policy.
        assert!(is_foreground_valid_for_open(true, false, 0, 20, 99, false));
        assert!(is_foreground_valid_for_open(false, true, 100, 100, 100, true));
        assert!(!is_foreground_valid_for_open(false, true, 100, 100, 200, false));
        assert!(!is_foreground_valid_for_open(false, true, 100, 100, 100, false));
        assert!(!is_foreground_valid_for_open(false, false, 0, 200, 300, false));

        assert!(!should_close_on_foreground_poll_noactivate(false, true, 100, 100, false));
        assert!(should_close_on_foreground_poll_noactivate(false, true, 200, 100, false));
        assert!(should_close_on_foreground_poll_noactivate(false, true, 0, 100, false));
        assert!(!should_close_on_foreground_poll_noactivate(true, false, 300, 100, true));
        assert!(should_close_on_foreground_poll_noactivate(true, false, 300, 100, false));

        // 2. Scoped WH_MOUSE_LL pure decision engine (`evaluate_ll_mouse_event`).
        let win = (100, 50, 800, 600);
        let park = (500, 350);

        // Foreground switched away from DBD -> NEVER swallow, immediately signal FG lost!
        let fg_lost = evaluate_ll_mouse_event(
            true,
            false,
            false,
            WM_MOUSEMOVE,
            0,
            (510, 360),
            park,
            win,
            (500, 350),
            0,
        );
        assert!(!fg_lost.swallow, "desktop cursor must NEVER freeze when DBD loses focus");
        assert!(fg_lost.notify_fg_lost);

        // Injected events pass through untouched.
        let inj = evaluate_ll_mouse_event(
            true,
            true,
            true,
            WM_LBUTTONDOWN,
            0,
            park,
            park,
            win,
            (500, 350),
            0,
        );
        assert!(!inj.swallow && inj.post == LlHookPost::None);

        // Relative mouse move derives exact dx/dy from `pt - os_pt`, clamps to window bounds, swallows!
        let mv = evaluate_ll_mouse_event(
            true,
            true,
            false,
            WM_MOUSEMOVE,
            0,
            (park.0 + 40, park.1 - 25),
            park,
            win,
            (500, 350),
            0,
        );
        assert!(mv.swallow);
        assert_eq!(mv.next_virt_pos, (540, 325));
        assert_eq!(mv.post, LlHookPost::Move);

        let mv_clamp = evaluate_ll_mouse_event(
            true,
            true,
            false,
            WM_MOUSEMOVE,
            0,
            (park.0 + 5000, park.1 - 5000),
            park,
            win,
            mv.next_virt_pos,
            0,
        );
        assert!(mv_clamp.swallow);
        assert_eq!(mv_clamp.next_virt_pos, (899, 50));

        // Pre-held M1 (e.g. repairing a gen before opening the map!) released while map is open:
        // consumed_buttons == 0 -> LBUTTONUP MUST PASS THROUGH to DBD so M1 never sticks!
        let pre_held_up = evaluate_ll_mouse_event(
            true,
            true,
            false,
            WM_LBUTTONUP,
            0,
            park,
            park,
            win,
            (400, 300),
            0,
        );
        assert!(
            !pre_held_up.swallow,
            "releasing M1 that was already held before map opened MUST pass through to DBD"
        );

        // Fresh click inside tactical map: LBUTTONDOWN swallowed + routed locally, LBUTTONUP swallowed!
        let lmb_dn = evaluate_ll_mouse_event(
            true,
            true,
            false,
            WM_LBUTTONDOWN,
            0,
            park,
            park,
            win,
            (400, 300),
            0,
        );
        assert!(lmb_dn.swallow);
        assert_eq!(lmb_dn.next_consumed_buttons, HOOK_BIT_LMB);
        assert_eq!(lmb_dn.post, LlHookPost::MouseBtn(HOOK_BTN_LMB_DOWN, (300, 250)));

        let lmb_up = evaluate_ll_mouse_event(
            true,
            true,
            false,
            WM_LBUTTONUP,
            0,
            park,
            park,
            win,
            (400, 300),
            lmb_dn.next_consumed_buttons,
        );
        assert!(lmb_up.swallow, "LBUTTONUP matching a consumed LBUTTONDOWN must be swallowed");
        assert_eq!(lmb_up.next_consumed_buttons, 0);

        // Wheel swallowed and posted with exact signed delta.
        let wh = evaluate_ll_mouse_event(
            true,
            true,
            false,
            WM_MOUSEWHEEL,
            (-120i16) as u16,
            park,
            park,
            win,
            (400, 300),
            0,
        );
        assert!(wh.swallow);
        assert_eq!(wh.post, LlHookPost::Wheel(-120));

        // 3. Software cursor stamp & restore roundtrip on RenderScratch DIB.
        let mut sc = RenderScratch::default();
        let st = sample_state(0, Vec::new());
        let (layout, ..) = render_into_scratch(&mut sc, &st, None, &TacticalHoverTarget::None, false)
            .expect("render scratch");
        let clean_pixels = sc.cached_dib.as_mut().unwrap().pixels_u32_mut().to_vec();
        let center = (
            layout.map_rect.0 + layout.map_rect.2 * 0.5,
            layout.map_rect.1 + layout.map_rect.3 * 0.5,
        );
        assert_eq!(
            software_cursor_kind(&TacticalHoverTarget::None, center, &layout),
            SoftwareCursorKind::Crosshair
        );
        assert_eq!(
            software_cursor_kind(&TacticalHoverTarget::Close, center, &layout),
            SoftwareCursorKind::Hand
        );
        sc.stamp_software_cursor(center, SoftwareCursorKind::Crosshair);
        assert!(sc.prev_cursor_bbox.is_some());
        assert_ne!(
            sc.cached_dib.as_mut().unwrap().pixels_u32_mut(),
            clean_pixels.as_slice(),
            "software crosshair stamp must draw visible cursor pixels into DIB"
        );
        sc.restore_prev_cursor_bbox();
        assert_eq!(
            sc.cached_dib.as_mut().unwrap().pixels_u32_mut(),
            clean_pixels.as_slice(),
            "restore_prev_cursor_bbox must restore exact clean panel pixels"
        );
    }

    #[test]
    fn tactical_quiet_graphite_theme_contrast_and_qa_render() {
        // Button contrast & visual QA render of Quiet Graphite Tactical Map with real map & markers.
        let loaded = LoadedMapImage {
            file_path: "hens-midwich.webp".into(),
            md5: None,
            creator: "Hens333".into(),
            title: "Midwich Elementary School".into(),
            picture: super::super::render::decode_map(include_bytes!(
                "../../tests/fixtures/map-ocr/hens-midwich.webp"
            ))
            .unwrap(),
        };
        let pins = vec![
            ActivePinView {
                id: "p1".into(),
                peer_id: "me".into(),
                nick: "Professional".into(),
                kind: SwfMapPinKind::Generator,
                x: 0.45,
                y: 0.52,
                is_local: true,
                is_permanent: true,
                color_rgb: [56, 189, 248],
                remaining_frac: 1.0,
                fade_alpha: 1.0,
            },
            ActivePinView {
                id: "p2".into(),
                peer_id: "ally".into(),
                nick: "Anna".into(),
                kind: SwfMapPinKind::Killer,
                x: 0.28,
                y: 0.25,
                is_local: false,
                is_permanent: false,
                color_rgb: [251, 191, 36],
                remaining_frac: 0.72,
                fade_alpha: 1.0,
            },
            ActivePinView {
                id: "p3".into(),
                peer_id: "me".into(),
                nick: "Professional".into(),
                kind: SwfMapPinKind::Pallet,
                x: 0.72,
                y: 0.68,
                is_local: true,
                is_permanent: false,
                color_rgb: [56, 189, 248],
                remaining_frac: 0.55,
                fade_alpha: 1.0,
            },
            ActivePinView {
                id: "p4".into(),
                peer_id: "ally2".into(),
                nick: "Max".into(),
                kind: SwfMapPinKind::Totem,
                x: 0.66,
                y: 0.28,
                is_local: false,
                is_permanent: true,
                color_rgb: [192, 132, 252],
                remaining_frac: 1.0,
                fade_alpha: 1.0,
            },
            ActivePinView {
                id: "p5".into(),
                peer_id: "ally".into(),
                nick: "Anna".into(),
                kind: SwfMapPinKind::ThreeGen,
                x: 0.30,
                y: 0.70,
                is_local: false,
                is_permanent: true,
                color_rgb: [251, 191, 36],
                remaining_frac: 1.0,
                fade_alpha: 1.0,
            },
            ActivePinView {
                id: "p6".into(),
                peer_id: "ally2".into(),
                nick: "Max".into(),
                kind: SwfMapPinKind::Danger,
                x: 0.80,
                y: 0.44,
                is_local: false,
                is_permanent: false,
                color_rgb: [192, 132, 252],
                remaining_frac: 0.40,
                fade_alpha: 1.0,
            },
            ActivePinView {
                id: "p7".into(),
                peer_id: "me".into(),
                nick: "Professional".into(),
                kind: SwfMapPinKind::GoingHere,
                x: 0.20,
                y: 0.50,
                is_local: true,
                is_permanent: false,
                color_rgb: [56, 189, 248],
                remaining_frac: 0.85,
                fade_alpha: 1.0,
            },
        ];
        let mut st = sample_state(0, pins.clone());
        st.theme = UiTheme::QuietGraphite;
        st.lang = UiLang::Ru;
        st.map_title = "Начальная школа Мидвич".into();
        st.map_image = Some(loaded.clone());
        st.selected_kind = SwfMapPinKind::Generator;
        st.pin_permanent = true;
        let mut cache = BaseMapCache::default();
        let (pm, layout, _) = render_tactical_map_frame(&st, None, &mut cache);

        // Verify map title sits in dedicated strip ABOVE map_rect (zero overlap with map artwork).
        assert!(
            layout.map_rect.1 >= layout.header_h + layout.title_strip_h,
            "Map canvas must sit cleanly below header + map title strip (map_y={}, header+strip={})",
            layout.map_rect.1,
            layout.header_h + layout.title_strip_h
        );

        // Verify unselected pill center luminance is distinctly brighter than header bar surface!
        let (_, pill0) = layout.kind_pills[0];
        let px = (pill0.0 + pill0.2 * 0.85).round() as usize;
        let py = (pill0.1 + pill0.3 * 0.20).round() as usize;
        let p_idx = (py * pm.width() as usize + px) * 4;
        let pill_luma = (u16::from(pm.data()[p_idx]) + u16::from(pm.data()[p_idx + 1]) + u16::from(pm.data()[p_idx + 2])) / 3;
        let bg_idx = (6 * pm.width() as usize + 6) * 4;
        let bg_luma = (u16::from(pm.data()[bg_idx]) + u16::from(pm.data()[bg_idx + 1]) + u16::from(pm.data()[bg_idx + 2])) / 3;
        assert!(
            pill_luma >= bg_luma + 10,
            "Unselected tactical pill must clearly stand out above header backdrop (pill_luma={pill_luma}, bg_luma={bg_luma})"
        );

        let save_over_bg = |pm: &Pixmap, path: std::path::PathBuf| {
            let mut img = image::RgbaImage::from_pixel(pm.width(), pm.height(), image::Rgba([28, 34, 38, 255]));
            for (dst, src) in img.as_mut().as_chunks_mut::<4>().0.iter_mut().zip(pm.data().as_chunks::<4>().0) {
                let sa = u16::from(src[3]);
                let inv = 255 - sa;
                dst[0] = (u16::from(src[0]) + (u16::from(dst[0]) * inv + 127) / 255).min(255) as u8;
                dst[1] = (u16::from(src[1]) + (u16::from(dst[1]) * inv + 127) / 255).min(255) as u8;
                dst[2] = (u16::from(src[2]) + (u16::from(dst[2]) * inv + 127) / 255).min(255) as u8;
                dst[3] = 255;
            }
            let _ = img.save(path);
        };

        let qa_dir = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("target/qa/quiet-graphite");
        let _ = std::fs::create_dir_all(&qa_dir);
        save_over_bg(&pm, qa_dir.join("tactical_map_quiet_graphite_1080p.png"));

        // Verify Google UI & Liquid Glass themes render cleanly with themed keycap accents (no hardcoded jade green!).
        let mut st_graph = st.clone();
        st_graph.theme = UiTheme::Graphite;
        st_graph.lang = UiLang::En;
        st_graph.map_title = "Midwich Elementary School".into();
        st_graph.selected_kind = SwfMapPinKind::Killer;
        st_graph.own_pin_count = 0;
        st_graph.pins.retain(|p| !p.is_local);
        let (pm_graph, lay_graph, _) = render_tactical_map_frame(&st_graph, None, &mut cache);
        let (_, k_pill) = lay_graph.kind_pills[0];
        let kc_x = (k_pill.0 + 7.0 * lay_graph.ui_scale).round() as usize;
        let kc_y = (k_pill.1 + (k_pill.3 - (20.0 * lay_graph.ui_scale).round()) * 0.5 - lay_graph.ui_scale).round() as usize;
        let kc_idx = (kc_y * pm_graph.width() as usize + kc_x + 4) * 4;
        assert!(
            pm_graph.data()[kc_idx] > pm_graph.data()[kc_idx + 1],
            "Graphite theme Killer selected keycap border must use crimson accent, not Quiet Graphite green (rgba={:?})",
            &pm_graph.data()[kc_idx..kc_idx + 4]
        );
        save_over_bg(&pm_graph, qa_dir.join("tactical_map_graphite_1080p_en.png"));

        let mut st_glass = st.clone();
        st_glass.theme = UiTheme::LiquidGlass;
        st_glass.selected_kind = SwfMapPinKind::Totem;
        let (pm_glass, _, _) = render_tactical_map_frame(&st_glass, None, &mut cache);
        save_over_bg(&pm_glass, qa_dir.join("tactical_map_glass_1080p.png"));

        let mut st_720 = st_graph.clone();
        st_720.target_bounds = (0, 0, 1280, 720);
        let (pm_720, lay_720, _) = render_tactical_map_frame(&st_720, None, &mut cache);
        assert!(
            !lay_720.pills_icons_only,
            "720p EN tactical map must keep full pill labels readable"
        );
        save_over_bg(&pm_720, qa_dir.join("tactical_map_720p_en.png"));

        // Also render 280x280 minimap with ALL 7 pin kinds for direct visual verification!
        let mut cfg_mini = crate::config::Config {
            ui_theme: UiTheme::QuietGraphite,
            ui_lang: UiLang::Ru,
            ..Default::default()
        };
        cfg_mini.map.scale = 100;
        let (pm_mini, _, _) = super::super::render::render_map_overlay_with_pins(
            &cfg_mini,
            Some(&loaded),
            None,
            0,
            false,
            false,
            &pins,
        );
        save_over_bg(&pm_mini, qa_dir.join("minimap_all_7_pins_1080p.png"));
    }

    #[test]
    fn astra_findings_1_to_5_tactical_hook_safety_cursor_rebase_and_hold_latch() {
        // Finding #1: High-frequency mouse traffic must NOT delay close or shutdown indefinitely.
        {
            let host = TacticalMapHost::spawn();
            let deadline = Instant::now() + Duration::from_secs(2);
            while host.test_hwnd().is_none() && Instant::now() < deadline {
                thread::sleep(Duration::from_millis(5));
            }
            let hwnd = host.test_hwnd().expect("tactical host HWND ready");
            let mut st = sample_state(0, Vec::new());
            st.opened_from_preview = true;
            st.opened_over_dbd = false;
            host.open(st);
            let open_deadline = Instant::now() + Duration::from_secs(2);
            while !host.is_open() && Instant::now() < open_deadline {
                thread::sleep(Duration::from_millis(5));
            }
            assert!(host.is_open(), "tactical preview host must open cleanly");

            // Flood queue with 200 mouse-move messages then immediately close & drop.
            unsafe {
                for i in 0..200i32 {
                    let _ = PostMessageW(
                        hwnd,
                        WM_MOUSEMOVE,
                        WPARAM(0),
                        pack_xy_lparam(120 + (i % 60), 120 + (i % 40)),
                    );
                }
            }
            let t_close = Instant::now();
            host.close(true);
            drop(host);
            assert!(
                t_close.elapsed() < Duration::from_secs(2),
                "close + shutdown under mouse flood must finish promptly (took {:?})",
                t_close.elapsed()
            );
        }

        // Finding #2 (Part A) & Finding #5: When WH_MOUSE_LL installation fails on an in-game open
        // over DBD, abort BEFORE presenting, NEVER emit ClearOwnPins, and NEVER move the OS cursor.
        {
            let host = TacticalMapHost::spawn();
            let deadline = Instant::now() + Duration::from_secs(2);
            while host.test_hwnd().is_none() && Instant::now() < deadline {
                thread::sleep(Duration::from_millis(5));
            }
            let sim_dbd_hwnd = 0x55AA_1234isize;
            let sim_dbd_pid = 4242u32;
            host.set_test_fg_override(Some((sim_dbd_hwnd, sim_dbd_pid, true, false)));
            host.set_test_fail_hook_install(true);

            let mut cursor_before = POINT::default();
            let got_cursor = unsafe { GetCursorPos(&mut cursor_before).is_ok() };

            let mut st = sample_state(
                0,
                vec![ActivePinView {
                    id: "local-1".into(),
                    peer_id: "me".into(),
                    nick: "Me".into(),
                    kind: SwfMapPinKind::Killer,
                    x: 0.5,
                    y: 0.5,
                    is_local: true,
                    is_permanent: true,
                    color_rgb: [56, 189, 248],
                    remaining_frac: 1.0,
                    fade_alpha: 1.0,
                }],
            );
            st.opened_from_preview = false;
            st.opened_over_dbd = true;
            st.expected_dbd = Some((sim_dbd_hwnd, sim_dbd_pid));
            st.clear_on_open = true;
            st.own_pin_count = 1;

            host.open(st);
            let wait_done = Instant::now() + Duration::from_secs(2);
            while host.is_open_or_opening() && Instant::now() < wait_done {
                thread::sleep(Duration::from_millis(5));
            }
            assert!(
                !host.is_open_or_opening(),
                "failed WH_MOUSE_LL install must abort in-game open cleanly"
            );
            assert!(
                host.is_reopen_suppressed(),
                "failed in-game open must latch reopen suppression"
            );
            let actions = host.take_actions();
            assert!(
                actions.iter().any(|a| matches!(a, TacticalMapAction::Closed)),
                "aborted open must emit Closed action"
            );
            assert!(
                !actions
                    .iter()
                    .any(|a| matches!(a, TacticalMapAction::ClearOwnPins { .. })),
                "failed WH_MOUSE_LL open MUST NOT erase local pins via Clear-on-open"
            );
            if got_cursor {
                let mut cursor_after = POINT::default();
                let _ = unsafe { GetCursorPos(&mut cursor_after) };
                assert_eq!(
                    (cursor_after.x, cursor_after.y),
                    (cursor_before.x, cursor_before.y),
                    "tactical map must NEVER warp physical OS cursor via SetCursorPos"
                );
            }
        }

        // Finding #3: Hold dismissal while physical base key remains down MUST latch reopen suppression.
        assert!(should_suppress_reopen_on_hold_dismiss(true));
        assert!(!should_suppress_reopen_on_hold_dismiss(false));

        // Finding #4: Moving/resizing DBD while the map is open rebases virtual hook coordinates
        // from the exact same clamped local position used for rendering (0px click divergence!).
        let layout_a = compute_tactical_layout((0, 0, 1920, 1080), 82, 1.0, 0, 15, UiLang::En);
        let layout_b = compute_tactical_layout((100, 60, 1920, 1080), 82, 1.0, 0, 15, UiLang::En);
        let local_before = (180.0f32, 220.0f32);
        let (clamped_a, virt_a) = rebase_cursor_for_layout(Some(local_before), &layout_a).unwrap();
        let rect_a = (layout_a.win_x, layout_a.win_y, layout_a.win_w as i32, layout_a.win_h as i32);
        let rect_b = (layout_b.win_x, layout_b.win_y, layout_b.win_w as i32, layout_b.win_h as i32);
        assert!(should_rebase_hook_coords(rect_a, rect_b, virt_a));

        let (clamped_b, virt_b) = rebase_cursor_for_layout(Some(clamped_a), &layout_b).unwrap();
        assert_eq!(clamped_b, (180.0, 220.0));
        assert_eq!(virt_b, (layout_b.win_x + 180, layout_b.win_y + 220));
        // Clicking BEFORE moving the mouse after window move hits the EXACT rendered local coord!
        let click = evaluate_ll_mouse_event(
            true,
            true,
            false,
            WM_LBUTTONDOWN,
            0,
            virt_b,
            virt_b,
            rect_b,
            virt_b,
            0,
        );
        assert_eq!(
            click.post,
            LlHookPost::MouseBtn(HOOK_BTN_LMB_DOWN, (180, 220)),
            "hook LMB click after +100,+60 window move must match rendered software cursor 1:1"
        );

        // Round 2 #2: Non-preview desktop open (`opened_over_dbd = false`) MUST abort if DBD
        // regained foreground between the engine's decision and worker execution!
        assert!(!is_foreground_valid_for_open(false, false, 0, 0x1234, 0x1234, true));
        assert!(is_foreground_valid_for_open(false, false, 0, 0x1234, 0x1234, false));
        {
            let host = TacticalMapHost::spawn();
            let deadline = Instant::now() + Duration::from_secs(2);
            while host.test_hwnd().is_none() && Instant::now() < deadline {
                thread::sleep(Duration::from_millis(5));
            }
            host.set_test_fg_override(Some((0x7777, 9999, true, false)));
            let mut st = sample_state(0, Vec::new());
            st.opened_from_preview = false;
            st.opened_over_dbd = false;
            host.open(st);
            let wait_done = Instant::now() + Duration::from_secs(2);
            while host.is_open_or_opening() && Instant::now() < wait_done {
                thread::sleep(Duration::from_millis(5));
            }
            assert!(
                !host.is_open_or_opening(),
                "unhooked desktop open must abort if DBD is already foreground"
            );
        }

        // Round 2 #4: OS-synthesized WM_MOUSEMOVE after repositioning MUST be ignored whenever
        // the hook owns the virtual cursor so rendered cursor and hook clicks never diverge.
        assert!(!should_accept_pointer_move(false, true));
        assert!(should_accept_pointer_move(true, true));
        assert!(should_accept_pointer_move(false, false));

        // Round 2 NEW P1: Intercepted hook click queued right before priority Hold-release Close
        // MUST be preserved (not silently discarded by priority close)!
        {
            let host = TacticalMapHost::spawn();
            let deadline = Instant::now() + Duration::from_secs(2);
            while host.test_hwnd().is_none() && Instant::now() < deadline {
                thread::sleep(Duration::from_millis(5));
            }
            let hwnd = host.test_hwnd().expect("tactical host HWND ready");
            let mut st = sample_state(0, Vec::new());
            st.opened_from_preview = true;
            st.opened_over_dbd = false;
            st.close_on_place = false;
            st.target_bounds = (0, 0, 1920, 1080);
            let layout = compute_tactical_layout(st.target_bounds, st.height_pct, 1.0, 0, 15, st.lang);
            let click_x = (layout.map_rect.0 + layout.map_rect.2 * 0.5).round() as i32;
            let click_y = (layout.map_rect.1 + layout.map_rect.3 * 0.5).round() as i32;
            host.open(st);
            let open_deadline = Instant::now() + Duration::from_secs(2);
            while !host.is_open() && Instant::now() < open_deadline {
                thread::sleep(Duration::from_millis(5));
            }
            assert!(host.is_open());
            // Queue an intercepted hook click AND immediately trigger priority Hold-release close!
            unsafe {
                let _ = PostMessageW(
                    hwnd,
                    WM_APP_HOOK_MOUSE,
                    WPARAM(HOOK_BTN_LMB_DOWN),
                    pack_xy_lparam(click_x, click_y),
                );
            }
            host.close(false);
            // Wait until worker processes Close and drains accepted clicks.
            let close_deadline = Instant::now() + Duration::from_secs(2);
            let mut saw_place = false;
            while Instant::now() < close_deadline {
                let acts = host.take_actions();
                if acts
                    .iter()
                    .any(|a| matches!(a, TacticalMapAction::PlacePin { .. }))
                {
                    saw_place = true;
                    break;
                }
                thread::sleep(Duration::from_millis(10));
            }
            assert!(
                saw_place,
                "already-intercepted WM_APP_HOOK_MOUSE click MUST be preserved across priority Hold close"
            );
        }
    }
}
