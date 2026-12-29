//! Single-HWND DirectComposition (`WS_EX_NOREDIRECTIONBITMAP`) hardware overlay compositor.
//!
//! Replaces up to 9 separate `WS_EX_LAYERED` + GDI `UpdateLayeredWindow` windows during live
//! gameplay with **ONE** DXGI Flip-Model (`DXGI_SWAP_EFFECT_FLIP_SEQUENTIAL`, premultiplied BGRA)
//! swapchain bound to a single DirectComposition visual.
//!
//! Why this eliminates multi-overlay mouse input lag ("деревянная мышка" when Teammate Perks load
//! alongside Map & Pablo):
//! - Modern GPUs (e.g. NVIDIA RTX 20/30/40/50 on Windows 11) expose `MPO MaxPlanes: 4`.
//!   Showing 3+ disjoint topmost `WS_EX_LAYERED` windows exhausts hardware MPO planes and forces
//!   Windows DWM to demote the game from `Hardware Composed: Independent Flip` into `Composed: Flip`
//!   (+1..2 frames of DWM latency even at locked FPS).
//! - Consolidating ALL gameplay overlays into ONE monitor-aligned `CreateSwapChainForComposition`
//!   plane uses strictly 1 overlay plane regardless of whether 1 or 9 modules are enabled, updates
//!   only changed widget rectangles via 2-buffer `Present1` dirty rects (0 Hz when static, ~15 µs
//!   DMA when Pablo ticks), keeps `MaxFrameLatency(1)` without WDDM GPU priority (`-7`) throttling,
//!   and never resizes/moves/shows/hides HWNDs when Tab toggles Teammate Perks or Hex/DS appear.

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, OnceLock};

use tiny_skia::Pixmap;
use windows::core::{PCSTR, PCWSTR};
use windows::Win32::Foundation::{BOOL, E_NOTIMPL, HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Direct3D11::{
    ID3D11Device, ID3D11DeviceContext, ID3D11DeviceContext1, ID3D11RenderTargetView,
    ID3D11Texture2D, D3D11_BOX,
};
use windows::Win32::Graphics::DirectComposition::{
    IDCompositionDevice, IDCompositionTarget, IDCompositionVisual,
};
use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM;
use windows::Win32::Graphics::Dxgi::{IDXGISwapChain1, DXGI_SWAP_CHAIN_FLAG};
use windows::Win32::Graphics::Gdi::{
    EnumDisplayMonitors, GetMonitorInfoW, MonitorFromPoint, HDC, HMONITOR, MONITORINFO,
    MONITOR_DEFAULTTONEAREST,
};
use windows::Win32::System::LibraryLoader::{GetModuleHandleW, GetProcAddress};
use windows::Win32::UI::WindowsAndMessaging::{
    DefWindowProcW, DestroyWindow, GetWindowRect, IsWindowVisible, SetWindowDisplayAffinity,
    SetWindowPos, ShowWindow, HTTRANSPARENT, HWND_TOPMOST, SWP_NOACTIVATE, SWP_NOMOVE,
    SWP_NOREDRAW, SWP_NOSIZE, SWP_SHOWWINDOW, SW_HIDE, SW_SHOWNOACTIVATE, WDA_EXCLUDEFROMCAPTURE,
    WDA_NONE, WM_DISPLAYCHANGE, WM_DPICHANGED, WM_DWMCOMPOSITIONCHANGED, WM_ERASEBKGND,
    WM_NCHITTEST,
};

use super::gpu::{
    adapter_matches_monitor, create_dcomp_overlay_hwnd, present_dirty_hr, present_full_hr,
    present_test_hr, reapply_exclude_capture_if_active, DCompCore, PresentOutcome,
    MAX_DCOMP_CANVAS_DIM,
};
use super::OverlayId;

/// Deterministic bottom-to-top draw order for all gameplay overlays inside the unified DComp canvas.
/// (`BloodwebPreview` stays isolated on its own capture-excluded Lobby slot so it never forces
/// `WDA_EXCLUDEFROMCAPTURE` onto OBS-visible gameplay overlays.)
pub(super) const GAMEPLAY_Z_ORDER: [OverlayId; 19] = [
    OverlayId::Map,
    OverlayId::Streak,
    OverlayId::TeammatePerks,
    OverlayId::Ds,
    OverlayId::HexTracker,
    OverlayId::SwfParty,
    OverlayId::Timer,
    OverlayId::ChaseTimer,
    OverlayId::EventTimers,
    OverlayId::WinLoss,
    OverlayId::Scoreboard,
    OverlayId::Scrims,
    OverlayId::Tournament,
    OverlayId::Broadcast,
    OverlayId::EventCountdown,
    OverlayId::Ladder,
    OverlayId::SpinWheel,
    OverlayId::Crosshair,
    OverlayId::DiagTest,
];

/// Maximum single-surface canvas dimension we will allocate in VRAM (covers up to dual-4K spans).
const MAX_CANVAS_DIM: i32 = MAX_DCOMP_CANVAS_DIM;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct DirtyRect {
    pub(super) x: i32,
    pub(super) y: i32,
    pub(super) w: i32,
    pub(super) h: i32,
}

impl DirtyRect {
    #[inline]
    pub(super) fn right(self) -> i32 {
        self.x.saturating_add(self.w)
    }

    #[inline]
    pub(super) fn bottom(self) -> i32 {
        self.y.saturating_add(self.h)
    }

    #[inline]
    pub(super) fn is_valid(self) -> bool {
        self.w > 0 && self.h > 0
    }

    #[inline]
    pub(super) fn intersects(self, other: Self) -> bool {
        self.is_valid()
            && other.is_valid()
            && self.x < other.right()
            && other.x < self.right()
            && self.y < other.bottom()
            && other.y < self.bottom()
    }

    #[inline]
    pub(super) fn overlaps_or_adjacent(self, other: Self, pad: i32) -> bool {
        self.is_valid()
            && other.is_valid()
            && self.x <= other.right().saturating_add(pad)
            && other.x <= self.right().saturating_add(pad)
            && self.y <= other.bottom().saturating_add(pad)
            && other.y <= self.bottom().saturating_add(pad)
    }

    #[inline]
    pub(super) fn union(self, other: Self) -> Self {
        let x0 = self.x.min(other.x);
        let y0 = self.y.min(other.y);
        let x1 = self.right().max(other.right());
        let y1 = self.bottom().max(other.bottom());
        Self {
            x: x0,
            y: y0,
            w: (x1 - x0).max(0),
            h: (y1 - y0).max(0),
        }
    }

    #[inline]
    pub(super) fn clamp_to_canvas(self, cw: i32, ch: i32) -> Option<Self> {
        if cw <= 0 || ch <= 0 || !self.is_valid() {
            return None;
        }
        let x0 = self.x.clamp(0, cw);
        let y0 = self.y.clamp(0, ch);
        let x1 = self.right().clamp(0, cw);
        let y1 = self.bottom().clamp(0, ch);
        (x1 > x0 && y1 > y0).then_some(Self {
            x: x0,
            y: y0,
            w: x1 - x0,
            h: y1 - y0,
        })
    }
}

/// Merges overlapping/adjacent dirty rectangles into a small disjoint set so `UpdateSubresource`
/// and `Present1` never process duplicate pixels or blow up dirty-rect counts.
pub(super) fn merge_dirty_rects(mut rects: Vec<DirtyRect>) -> Vec<DirtyRect> {
    rects.retain(|r| r.is_valid());
    let mut i = 0;
    while i < rects.len() {
        let mut merged = false;
        let mut j = i + 1;
        while j < rects.len() {
            if rects[i].overlaps_or_adjacent(rects[j], 2) {
                let u = rects[i].union(rects[j]);
                rects[i] = u;
                rects.swap_remove(j);
                merged = true;
            } else {
                j += 1;
            }
        }
        if !merged {
            i += 1;
        }
    }
    rects
}

#[derive(Clone)]
pub(super) struct LayerState {
    pub(super) visible: bool,
    pub(super) edit_mode: bool,
    pub(super) exclude_capture: bool,
    pub(super) x: i32,
    pub(super) y: i32,
    pub(super) w: i32,
    pub(super) h: i32,
    pub(super) opacity: u8,
    pub(super) pixmap: Option<Arc<Pixmap>>,
    pub(super) surfaces: Vec<crate::glass_scene::Surface>,
}

impl Default for LayerState {
    fn default() -> Self {
        Self {
            visible: false,
            edit_mode: false,
            exclude_capture: false,
            x: 0,
            y: 0,
            w: 0,
            h: 0,
            opacity: 255,
            pixmap: None,
            surfaces: Vec::new(),
        }
    }
}

impl LayerState {
    pub(super) fn screen_rect(&self) -> Option<DirtyRect> {
        (self.visible && self.w > 0 && self.h > 0 && self.pixmap.is_some()).then_some(DirtyRect {
            x: self.x,
            y: self.y,
            w: self.w,
            h: self.h,
        })
    }
}

/// Swizzles a premultiplied RGBA `tiny_skia::Pixmap` slice into premultiplied BGRA32 pixels,
/// optionally scaling by `opacity` (`0..=255`).
pub(super) fn swizzle_premul_rgba_to_bgra(src_rgba: &[u8], dst_bgra: &mut [u32], opacity: u8) {
    debug_assert_eq!(src_rgba.len(), dst_bgra.len() * 4);
    if opacity == 255 {
        for (s, d) in src_rgba.chunks_exact(4).zip(dst_bgra.iter_mut()) {
            let rgba = u32::from_le_bytes([s[0], s[1], s[2], s[3]]);
            *d = (rgba & 0xFF00_FF00) | ((rgba & 0x00FF_0000) >> 16) | ((rgba & 0x0000_00FF) << 16);
        }
    } else {
        let sc = u32::from(opacity);
        for (s, d) in src_rgba.chunks_exact(4).zip(dst_bgra.iter_mut()) {
            let a = (u32::from(s[3]) * sc + 127) / 255;
            let r = ((u32::from(s[0]) * sc + 127) / 255).min(a);
            let g = ((u32::from(s[1]) * sc + 127) / 255).min(a);
            let b = ((u32::from(s[2]) * sc + 127) / 255).min(a);
            *d = b | (g << 8) | (r << 16) | (a << 24);
        }
    }
}

/// Composites a sub-rectangle of premultiplied RGBA `pm` onto a premultiplied BGRA32 destination
/// buffer (`dst_w × dst_h` anchored at canvas coords `(dst_x, dst_y)`) using Duff-Porter SrcOver.
pub(super) fn blend_layer_over_bgra(
    dst_bgra: &mut [u32],
    dst_x: i32,
    dst_y: i32,
    dst_w: i32,
    dst_h: i32,
    layer_x: i32,
    layer_y: i32,
    pm: &Pixmap,
    opacity: u8,
    overwrite_dest: bool,
) {
    if dst_w <= 0 || dst_h <= 0 || (opacity == 0 && !overwrite_dest) {
        return;
    }
    let lw = pm.width() as i32;
    let lh = pm.height() as i32;
    let x0 = dst_x.max(layer_x);
    let y0 = dst_y.max(layer_y);
    let x1 = (dst_x + dst_w).min(layer_x + lw);
    let y1 = (dst_y + dst_h).min(layer_y + lh);
    if x1 <= x0 || y1 <= y0 {
        return;
    }
    if opacity == 0 {
        let span = (x1 - x0) as usize;
        for y in y0..y1 {
            let dy = (y - dst_y) as usize;
            let dx = (x0 - dst_x) as usize;
            dst_bgra[dy * dst_w as usize + dx..dy * dst_w as usize + dx + span].fill(0);
        }
        return;
    }
    let src = pm.data();
    let span = (x1 - x0) as usize;
    let sc = u32::from(opacity);
    for y in y0..y1 {
        let sy = (y - layer_y) as usize;
        let sx = (x0 - layer_x) as usize;
        let dy = (y - dst_y) as usize;
        let dx = (x0 - dst_x) as usize;
        let s_row = &src[(sy * lw as usize + sx) * 4..(sy * lw as usize + sx + span) * 4];
        let d_row = &mut dst_bgra[dy * dst_w as usize + dx..dy * dst_w as usize + dx + span];
        if overwrite_dest {
            swizzle_premul_rgba_to_bgra(s_row, d_row, opacity);
        } else if opacity == 255 {
            for (s, d) in s_row.chunks_exact(4).zip(d_row.iter_mut()) {
                let sa = s[3];
                if sa == 0 {
                    continue;
                }
                if sa == 255 {
                    let rgba = u32::from_le_bytes([s[0], s[1], s[2], 255]);
                    *d = (rgba & 0xFF00_FF00)
                        | ((rgba & 0x00FF_0000) >> 16)
                        | ((rgba & 0x0000_00FF) << 16);
                } else {
                    let inv = 255 - u32::from(sa);
                    let prev = *d;
                    let db = prev & 0xFF;
                    let dg = (prev >> 8) & 0xFF;
                    let dr = (prev >> 16) & 0xFF;
                    let da = prev >> 24;
                    let oa = (u32::from(sa) + (da * inv + 127) / 255).min(255);
                    let ob = (u32::from(s[2]) + (db * inv + 127) / 255).min(oa);
                    let og = (u32::from(s[1]) + (dg * inv + 127) / 255).min(oa);
                    let or = (u32::from(s[0]) + (dr * inv + 127) / 255).min(oa);
                    *d = ob | (og << 8) | (or << 16) | (oa << 24);
                }
            }
        } else {
            for (s, d) in s_row.chunks_exact(4).zip(d_row.iter_mut()) {
                let sa_raw = s[3];
                if sa_raw == 0 {
                    continue;
                }
                let sa = (u32::from(sa_raw) * sc + 127) / 255;
                if sa == 0 {
                    continue;
                }
                let sr = ((u32::from(s[0]) * sc + 127) / 255).min(sa);
                let sg = ((u32::from(s[1]) * sc + 127) / 255).min(sa);
                let sb = ((u32::from(s[2]) * sc + 127) / 255).min(sa);
                let inv = 255 - sa;
                let prev = *d;
                let db = prev & 0xFF;
                let dg = (prev >> 8) & 0xFF;
                let dr = (prev >> 16) & 0xFF;
                let da = prev >> 24;
                let oa = (sa + (da * inv + 127) / 255).min(255);
                let ob = (sb + (db * inv + 127) / 255).min(oa);
                let og = (sg + (dg * inv + 127) / 255).min(oa);
                let or = (sr + (dr * inv + 127) / 255).min(oa);
                *d = ob | (og << 8) | (or << 16) | (oa << 24);
            }
        }
    }
}

/// Real OS build number via `ntdll!RtlGetVersion` (unspoofed by manifest).
/// `WDA_EXCLUDEFROMCAPTURE` requires Windows 10 2004 (Build 19041+); older builds silently fall
/// back to `WDA_MONITOR`, which would turn a full-monitor DComp window into a solid black box in OBS!
pub(crate) fn windows_build_number() -> u32 {
    static BUILD: OnceLock<u32> = OnceLock::new();
    *BUILD.get_or_init(|| {
        #[repr(C)]
        struct OsVersionInfoW {
            dw_os_version_info_size: u32,
            dw_major_version: u32,
            dw_minor_version: u32,
            dw_build_number: u32,
            dw_platform_id: u32,
            sz_csd_version: [u16; 128],
        }
        unsafe {
            let ntdll_w: Vec<u16> = "ntdll.dll\0".encode_utf16().collect();
            let Ok(hmod) = GetModuleHandleW(PCWSTR(ntdll_w.as_ptr())) else {
                return 0;
            };
            let Some(proc_fn) = GetProcAddress(hmod, PCSTR(c"RtlGetVersion".as_ptr().cast())) else {
                return 0;
            };
            let rtl_get_version: unsafe extern "system" fn(*mut OsVersionInfoW) -> i32 =
                std::mem::transmute(proc_fn);
            let mut info = OsVersionInfoW {
                dw_os_version_info_size: std::mem::size_of::<OsVersionInfoW>() as u32,
                dw_major_version: 0,
                dw_minor_version: 0,
                dw_build_number: 0,
                dw_platform_id: 0,
                sz_csd_version: [0; 128],
            };
            if rtl_get_version(&mut info) == 0 {
                info.dw_build_number
            } else {
                0
            }
        }
    })
}

pub fn supports_exclude_from_capture_os() -> bool {
    let build = windows_build_number();
    build == 0 || build >= 19041
}

/// Returns up to 4 overhanging screen rectangles (left, right, top, bottom) wherever `sr`
/// extends past `mon` by more than `seam_pad` pixels. Used with `EnumDisplayMonitors` to detect
/// overlays genuinely intersecting a different physical monitor (including offset/mixed-resolution
/// seams where a single midpoint probe would land in virtual-desktop dead space).
pub(super) fn multi_monitor_overhang_rects(
    sr: DirtyRect,
    mon: DirtyRect,
    seam_pad: i32,
) -> [Option<DirtyRect>; 4] {
    if !sr.is_valid() || !mon.is_valid() {
        return [None; 4];
    }
    let left_over = mon.x.saturating_sub(sr.x);
    let right_over = sr.right().saturating_sub(mon.right());
    let top_over = mon.y.saturating_sub(sr.y);
    let bottom_over = sr.bottom().saturating_sub(mon.bottom());
    let left = (left_over > seam_pad).then_some(DirtyRect {
        x: sr.x,
        y: sr.y,
        w: left_over,
        h: sr.h,
    });
    let right = (right_over > seam_pad).then_some(DirtyRect {
        x: mon.right(),
        y: sr.y,
        w: right_over,
        h: sr.h,
    });
    let top = (top_over > seam_pad).then_some(DirtyRect {
        x: sr.x,
        y: sr.y,
        w: sr.w,
        h: top_over,
    });
    let bottom = (bottom_over > seam_pad).then_some(DirtyRect {
        x: sr.x,
        y: mon.bottom(),
        w: sr.w,
        h: bottom_over,
    });
    [left, right, top, bottom]
}

unsafe fn rect_intersects_other_monitor(r: DirtyRect, primary_raw: isize) -> bool {
    struct EnumCtx {
        primary_raw: isize,
        found_other: bool,
    }
    unsafe extern "system" fn cb(
        hmon: HMONITOR,
        _hdc: HDC,
        _rc: *mut RECT,
        data: LPARAM,
    ) -> BOOL {
        let ctx = &mut *(data.0 as *mut EnumCtx);
        if !hmon.is_invalid() && hmon.0 as isize != ctx.primary_raw {
            ctx.found_other = true;
            return BOOL(0);
        }
        BOOL(1)
    }
    let clip = RECT {
        left: r.x,
        top: r.y,
        right: r.right(),
        bottom: r.bottom(),
    };
    let mut ctx = EnumCtx {
        primary_raw,
        found_other: false,
    };
    let _ = EnumDisplayMonitors(
        HDC::default(),
        Some(&clip),
        Some(cb),
        LPARAM(&mut ctx as *mut EnumCtx as isize),
    );
    ctx.found_other
}

/// Pure monitor partitioner: given visible overlay `(id, monitor_handle, monitor_rect)` entries,
/// selects the primary gaming monitor (hosting the largest count of visible overlays; on ties,
/// keeps `preferred_mon` sticky so transient overlays never bounce the swapchain across displays,
/// otherwise preferring the FIRST monitor in `GAMEPLAY_Z_ORDER`).
/// Overlays sitting on a secondary monitor stay in `overflow_ids` so a single full-monitor MPO
/// plane NEVER stretches across two physical displays (which would break MPO on both monitors!).
pub(super) fn partition_monitor_overlays(
    entries: &[(OverlayId, isize, DirtyRect)],
    preferred_mon: isize,
) -> Option<(isize, DirtyRect, Vec<OverlayId>)> {
    if entries.is_empty() {
        return None;
    }
    let mut counts: Vec<(isize, DirtyRect, usize)> = Vec::with_capacity(4);
    for &(_, mon, rect) in entries {
        if let Some(slot) = counts.iter_mut().find(|(m, _, _)| *m == mon) {
            slot.2 += 1;
        } else {
            counts.push((mon, rect, 1));
        }
    }
    let &(primary_mon, primary_rect, _) = counts.iter().fold(
        None,
        |best: Option<&(isize, DirtyRect, usize)>, item| match best {
            None => Some(item),
            Some(b) => {
                if item.2 > b.2
                    || (item.2 == b.2 && preferred_mon != 0 && item.0 == preferred_mon && b.0 != preferred_mon)
                {
                    Some(item)
                } else {
                    Some(b)
                }
            }
        },
    )?;
    if !primary_rect.is_valid()
        || primary_rect.w > MAX_CANVAS_DIM
        || primary_rect.h > MAX_CANVAS_DIM
    {
        return None;
    }
    let overflow: Vec<OverlayId> = entries
        .iter()
        .filter(|&&(_, mon, _)| mon != primary_mon)
        .map(|&(id, _, _)| id)
        .collect();
    Some((primary_mon, primary_rect, overflow))
}

#[derive(Clone, Debug)]
pub(super) struct MonitorCanvasPlan {
    pub(super) monitor: HMONITOR,
    pub(super) rect: DirtyRect,
    pub(super) dcomp_ids: Vec<OverlayId>,
    pub(super) overflow_ids: Vec<OverlayId>,
}

/// Resolves the exact monitor-aligned canvas for `UnifiedDCompHost` from current visible gameplay
/// layers. Single-monitor edge overhang (e.g. `x = -4` off-screen) stays inside the monitor-aligned
/// swapchain so it NEVER resizes mid-match; overlays genuinely straddling >8 px onto a DIFFERENT
/// adjacent physical monitor are routed to `overflow_ids` so zero pixels are clipped at the seam.
pub(super) fn plan_monitor_canvas(
    layers: &HashMap<OverlayId, LayerState>,
    preferred_mon: isize,
) -> Option<MonitorCanvasPlan> {
    let mut entries: Vec<(OverlayId, isize, DirtyRect)> = Vec::with_capacity(GAMEPLAY_Z_ORDER.len());
    let mut layer_rects: Vec<(OverlayId, DirtyRect)> = Vec::with_capacity(GAMEPLAY_Z_ORDER.len());
    for id in GAMEPLAY_Z_ORDER {
        let Some(sr) = layers.get(&id).and_then(LayerState::screen_rect) else {
            continue;
        };
        let cx = sr.x.saturating_add(sr.w / 2);
        let cy = sr.y.saturating_add(sr.h / 2);
        let mon = unsafe { MonitorFromPoint(POINT { x: cx, y: cy }, MONITOR_DEFAULTTONEAREST) };
        if mon.is_invalid() {
            continue;
        }
        let mut info = MONITORINFO {
            cbSize: std::mem::size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        if unsafe { GetMonitorInfoW(mon, &mut info).as_bool() } {
            let m = info.rcMonitor;
            let rect = DirtyRect {
                x: m.left,
                y: m.top,
                w: m.right - m.left,
                h: m.bottom - m.top,
            };
            entries.push((id, mon.0 as isize, rect));
            layer_rects.push((id, sr));
        }
    }
    let (primary_raw, primary_rect, mut overflow_ids) =
        partition_monitor_overlays(&entries, preferred_mon)?;
    let mut dcomp_ids: Vec<OverlayId> = Vec::with_capacity(entries.len());
    for &(id, mon, _) in &entries {
        if mon != primary_raw {
            continue;
        }
        let straddles_other_monitor = layer_rects
            .iter()
            .find(|&&(lid, _)| lid == id)
            .is_some_and(|&(_, sr)| {
                multi_monitor_overhang_rects(sr, primary_rect, 8)
                    .into_iter()
                    .flatten()
                    .any(|ov| unsafe { rect_intersects_other_monitor(ov, primary_raw) })
            });
        if straddles_other_monitor {
            overflow_ids.push(id);
        } else {
            dcomp_ids.push(id);
        }
    }
    if dcomp_ids.is_empty() {
        return None;
    }
    Some(MonitorCanvasPlan {
        monitor: HMONITOR(primary_raw as *mut _),
        rect: primary_rect,
        dcomp_ids,
        overflow_ids,
    })
}

pub(super) fn live_monitor_rect(mon: HMONITOR) -> Option<DirtyRect> {
    if mon.is_invalid() {
        return None;
    }
    let mut info = MONITORINFO {
        cbSize: std::mem::size_of::<MONITORINFO>() as u32,
        ..Default::default()
    };
    if unsafe { GetMonitorInfoW(mon, &mut info).as_bool() } {
        let m = info.rcMonitor;
        let rect = DirtyRect {
            x: m.left,
            y: m.top,
            w: m.right - m.left,
            h: m.bottom - m.top,
        };
        return rect.is_valid().then_some(rect);
    }
    None
}

pub(super) fn monitor_handle_for_rect(rect: (i32, i32, i32, i32)) -> isize {
    let cx = rect.0.saturating_add(rect.2 / 2);
    let cy = rect.1.saturating_add(rect.3 / 2);
    let mon = unsafe { MonitorFromPoint(POINT { x: cx, y: cy }, MONITOR_DEFAULTTONEAREST) };
    if mon.is_invalid() { 0 } else { mon.0 as isize }
}

static DCOMP_CLASS_REGISTERED: OnceLock<()> = OnceLock::new();
static DCOMP_DISPLAY_CHANGED: AtomicBool = AtomicBool::new(false);
static DCOMP_DISPLAY_CHANGE_GEN: AtomicU64 = AtomicU64::new(0);

pub(crate) fn note_display_changed() {
    DCOMP_DISPLAY_CHANGED.store(true, Ordering::Release);
    DCOMP_DISPLAY_CHANGE_GEN.fetch_add(1, Ordering::AcqRel);
}

/// Advances the cross-thread display topology generation WITHOUT re-arming `DCOMP_DISPLAY_CHANGED`
/// (used by `OverlayHost` when it already detected silent monitor rect drift on the current tick,
/// so `EngineState` and `placement::MONITOR_CACHE` invalidate immediately without self-looping).
pub(super) fn bump_display_change_generation() {
    DCOMP_DISPLAY_CHANGE_GEN.fetch_add(1, Ordering::AcqRel);
}

pub(super) fn take_display_changed() -> bool {
    DCOMP_DISPLAY_CHANGED.swap(false, Ordering::AcqRel)
}

pub(crate) fn display_change_generation() -> u64 {
    DCOMP_DISPLAY_CHANGE_GEN.load(Ordering::Acquire)
}

#[inline]
pub(super) fn is_display_or_dwm_reset_msg(msg: u32) -> bool {
    matches!(msg, WM_DISPLAYCHANGE | WM_DWMCOMPOSITIONCHANGED)
}

unsafe extern "system" fn dcomp_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match msg {
        WM_NCHITTEST => return LRESULT(HTTRANSPARENT as isize),
        WM_ERASEBKGND => return LRESULT(1),
        WM_DPICHANGED => {
            note_display_changed();
            return LRESULT(0);
        }
        m if is_display_or_dwm_reset_msg(m) => {
            note_display_changed();
        }
        _ => {}
    }
    DefWindowProcW(hwnd, msg, wparam, lparam)
}

pub(super) struct UnifiedDCompHost {
    hwnd: HWND,
    device: ID3D11Device,
    ctx: ID3D11DeviceContext,
    ctx1: Option<ID3D11DeviceContext1>,
    supports_clear_view: bool,
    adapter_luid: i64,
    last_monitor: isize,
    dcomp: IDCompositionDevice,
    target: IDCompositionTarget,
    visual: IDCompositionVisual,
    swap_chain: IDXGISwapChain1,
    swap_flags: DXGI_SWAP_CHAIN_FLAG,
    buffer_count: u32,
    supports_dirty_present: bool,
    back_tex: Option<ID3D11Texture2D>,
    rtv: Option<ID3D11RenderTargetView>,
    visible: bool,
    exclude_capture: bool,
    canvas: DirtyRect,
    hwnd_bounds_dirty: bool,
    swap_w: u32,
    swap_h: u32,
    last_present_hr: i32,
    /// Number of full-frame `Present(0, 0)` passes still needed to prime alternating
    /// `FLIP_SEQUENTIAL` buffers (never blocks by double-presenting in the same frame!).
    full_present_remaining: u8,
    /// `true` when the last `Present`/`Present1` returned `DXGI_STATUS_OCCLUDED` (UAC / Lock Screen /
    /// exclusive fullscreen) so `OverlayHost` probes `DXGI_PRESENT_TEST` and re-presents cleanly
    /// upon un-occlusion even when all overlays are static.
    present_occluded: bool,
    /// Dirty rects from the previous frame (in canvas-local coords) that must also be refreshed into
    /// the alternating `FLIP_SEQUENTIAL` backbuffer on the next present.
    prev_frame_dirty: Vec<DirtyRect>,
    /// Reusable CPU pixel staging buffer for dirty-rect swizzle / overlap compositing.
    scratch_bgra: Vec<u32>,
}

impl UnifiedDCompHost {
    pub(super) fn create() -> Result<Self, String> {
        Self::create_for_monitor(None)
    }

    pub(super) fn create_for_monitor(target_mon: Option<HMONITOR>) -> Result<Self, String> {
        let hwnd = create_dcomp_overlay_hwnd(
            "DBDOverlaySuiteUnifiedDCompClass\0",
            &DCOMP_CLASS_REGISTERED,
            dcomp_wnd_proc,
            2,
            2,
        )?;
        let core = match DCompCore::create(hwnd, target_mon, false) {
            Ok(core) => core,
            Err(e) => {
                unsafe {
                    let _ = DestroyWindow(hwnd);
                }
                return Err(format!("unified dcomp init: {e}"));
            }
        };
        let mut host = Self {
            hwnd,
            device: core.device,
            ctx: core.ctx,
            ctx1: core.ctx1,
            supports_clear_view: core.supports_clear_view,
            adapter_luid: core.adapter_luid,
            last_monitor: target_mon.map_or(0, |m| m.0 as isize),
            dcomp: core.dcomp,
            target: core.target,
            visual: core.visual,
            swap_chain: core.swap_chain,
            swap_flags: core.swap_flags,
            buffer_count: core.buffer_count,
            supports_dirty_present: core.supports_dirty_present,
            back_tex: None,
            rtv: None,
            visible: false,
            exclude_capture: false,
            canvas: DirtyRect { x: 0, y: 0, w: 2, h: 2 },
            hwnd_bounds_dirty: false,
            swap_w: 2,
            swap_h: 2,
            last_present_hr: 0,
            full_present_remaining: core.buffer_count as u8,
            present_occluded: false,
            prev_frame_dirty: Vec::with_capacity(8),
            scratch_bgra: Vec::new(),
        };
        host.rebuild_backbuffer()?;
        Ok(host)
    }

    pub(super) fn matches_monitor_adapter(&mut self, mon: HMONITOR) -> bool {
        adapter_matches_monitor(self.adapter_luid, &mut self.last_monitor, mon)
    }

    /// Queries real Win32 OS window visibility, DWM cloaking, and actual screen bounds.
    pub(super) fn actual_hwnd_state(&self) -> (bool, bool, Option<DirtyRect>) {
        unsafe {
            let os_vis = IsWindowVisible(self.hwnd).as_bool();
            let os_cloaked = crate::capture::is_window_cloaked(self.hwnd);
            let mut rc = RECT::default();
            let os_rect = GetWindowRect(self.hwnd, &mut rc).ok().and_then(|()| {
                let r = DirtyRect {
                    x: rc.left,
                    y: rc.top,
                    w: rc.right - rc.left,
                    h: rc.bottom - rc.top,
                };
                r.is_valid().then_some(r)
            });
            (os_vis, os_cloaked, os_rect)
        }
    }

    /// Verifies both D3D11 device health AND DirectComposition device state (`CheckDeviceState`).
    pub(super) fn check_device_valid(&self) -> bool {
        unsafe {
            if self.device.GetDeviceRemovedReason().is_err() {
                return false;
            }
            self.dcomp.CheckDeviceState().is_ok_and(|ok| ok.as_bool())
        }
    }

    /// Level 3 lightweight DirectComposition recovery: rebinds the swapchain visual to the target
    /// and commits without tearing down the HWND or D3D11 device.
    pub(super) fn rebind_visual_tree(&mut self) -> bool {
        unsafe {
            let ok = self.visual.SetContent(&self.swap_chain).is_ok()
                && self.target.SetRoot(&self.visual).is_ok()
                && self.dcomp.Commit().is_ok();
            if ok {
                self.full_present_remaining = self.buffer_count as u8;
                self.prev_frame_dirty.clear();
            }
            ok
        }
    }

    /// Returns `true` when OS window visibility/rect or DComp device state drifted from what we
    /// expect (e.g. silent resolution switch or DWM reset while all overlays were static).
    /// Suppresses repetitive reconciliation while `present_occluded` is true (pending `hwnd_bounds_dirty`
    /// remains armed and is applied cleanly the moment `probe_occlusion_cleared()` succeeds).
    pub(super) fn needs_os_reconcile(&self, expected_canvas: DirtyRect) -> bool {
        if !self.visible || self.present_occluded {
            return false;
        }
        let (os_vis, _, os_rect) = self.actual_hwnd_state();
        !os_vis
            || os_rect != Some(expected_canvas)
            || self.canvas != expected_canvas
            || self.hwnd_bounds_dirty
            || !self.check_device_valid()
    }

    pub(super) fn last_present_hr(&self) -> i32 {
        self.last_present_hr
    }

    /// Returns `true` when the unified DComp HWND is visible in Rust state yet DWM-cloaked
    /// (for example after a Windows Virtual Desktop switch).
    pub(super) fn is_cloaked(&self) -> bool {
        self.visible && !self.present_occluded && crate::capture::is_window_cloaked(self.hwnd)
    }

    /// Lightweight virtual-desktop uncloak attempt: hides & re-shows the DComp HWND on the active
    /// desktop, re-asserts TOPMOST + bounds + capture affinity, and returns `true` if uncloaked.
    pub(super) fn try_uncloak_in_place(&mut self) -> bool {
        if !self.visible {
            return true;
        }
        unsafe {
            let _ = ShowWindow(self.hwnd, SW_HIDE);
            let _ = ShowWindow(self.hwnd, SW_SHOWNOACTIVATE);
        }
        let _ = self.reassert_topmost();
        !crate::capture::is_window_cloaked(self.hwnd)
    }

    /// Re-asserts TOPMOST Z-order, restores visibility, and fixes any OS HWND bounds drift.
    /// Propagates `SetWindowPos` or `dcomp.Commit()` failure as `Err(device_lost)` so the caller
    /// escalates recovery instead of falsely assuming composition succeeded.
    pub(super) fn reassert_topmost(&mut self) -> Result<bool, bool> {
        if !self.visible {
            return Ok(false);
        }
        let (os_vis, _, os_rect) = self.actual_hwnd_state();
        let rect_drifted = os_rect != Some(self.canvas) && self.canvas.is_valid();
        unsafe {
            if !os_vis {
                let _ = ShowWindow(self.hwnd, SW_SHOWNOACTIVATE);
            }
            let swp_res = if rect_drifted || !os_vis {
                SetWindowPos(
                    self.hwnd,
                    HWND_TOPMOST,
                    self.canvas.x,
                    self.canvas.y,
                    self.canvas.w,
                    self.canvas.h,
                    SWP_NOACTIVATE | SWP_SHOWWINDOW,
                )
            } else {
                SetWindowPos(
                    self.hwnd,
                    HWND_TOPMOST,
                    0,
                    0,
                    0,
                    0,
                    SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_NOREDRAW,
                )
            };
            if let Err(err) = swp_res {
                self.last_present_hr = err.code().0;
                self.hwnd_bounds_dirty = true;
                return Err(self.is_device_lost());
            }
            if let Err(err) = self.dcomp.Commit() {
                self.last_present_hr = err.code().0;
                self.hwnd_bounds_dirty = true;
                return Err(self.is_device_lost());
            }
            if !os_vis || rect_drifted {
                reapply_exclude_capture_if_active(self.hwnd, &mut self.exclude_capture);
            }
        }
        Ok(true)
    }

    pub(super) fn invalidate_monitor_cache(&mut self) {
        self.last_monitor = 0;
    }

    pub(super) fn hwnd(&self) -> HWND {
        self.hwnd
    }

    pub(super) fn is_visible(&self) -> bool {
        self.visible
    }

    pub(super) fn is_excluded(&self) -> bool {
        self.exclude_capture
    }

    pub(super) fn is_occluded(&self) -> bool {
        self.present_occluded
    }

    /// Zero-GPU-work occlusion recovery check via `DXGI_PRESENT_TEST`: returns `Ok(true)` once
    /// desktop occlusion clears so the caller immediately triggers a full-frame `sync_and_present`.
    pub(super) fn probe_occlusion_cleared(&mut self) -> Result<bool, bool> {
        if !self.present_occluded {
            return Ok(false);
        }
        let (outcome, hr) = present_test_hr(&self.swap_chain, &self.device);
        self.last_present_hr = hr;
        match outcome {
            PresentOutcome::Occluded => Ok(false),
            PresentOutcome::Presented => {
                self.present_occluded = false;
                Ok(true)
            }
            PresentOutcome::DeviceLost => Err(true),
            PresentOutcome::Failed | PresentOutcome::DirtyRejected => Err(false),
        }
    }

    pub(super) fn is_device_lost(&self) -> bool {
        unsafe { self.device.GetDeviceRemovedReason().is_err() }
    }

    fn rebuild_backbuffer(&mut self) -> Result<(), String> {
        self.rtv = None;
        self.back_tex = None;
        let back: ID3D11Texture2D = unsafe { self.swap_chain.GetBuffer(0) }
            .map_err(|e| format!("GetBuffer(0): {e}"))?;
        let mut rtv = None;
        unsafe { self.device.CreateRenderTargetView(&back, None, Some(&mut rtv)) }
            .map_err(|e| format!("CreateRTV: {e}"))?;
        self.back_tex = Some(back);
        self.rtv = rtv;
        Ok(())
    }

    fn resize_swapchain(&mut self, w: u32, h: u32) -> Result<(), String> {
        let w = w.max(2);
        let h = h.max(2);
        if self.swap_w == w && self.swap_h == h && self.back_tex.is_some() && self.rtv.is_some() {
            return Ok(());
        }
        unsafe {
            self.ctx.OMSetRenderTargets(None, None);
        }
        self.rtv = None;
        self.back_tex = None;
        unsafe {
            self.swap_chain.ResizeBuffers(
                self.buffer_count,
                w,
                h,
                DXGI_FORMAT_B8G8R8A8_UNORM,
                self.swap_flags,
            )
        }
        .map_err(|e| format!("ResizeBuffers({w}x{h}): {e}"))?;
        self.swap_w = w;
        self.swap_h = h;
        self.full_present_remaining = self.buffer_count as u8;
        self.prev_frame_dirty.clear();
        self.rebuild_backbuffer()?;
        let _ = unsafe { self.dcomp.Commit() };
        Ok(())
    }

    /// Hides the unified DirectComposition window and shrinks the swapchain to 2×2 to free VRAM.
    pub(super) fn hide(&mut self) {
        if self.visible {
            unsafe {
                let _ = ShowWindow(self.hwnd, SW_HIDE);
            }
            self.visible = false;
        }
        if self.swap_w > 2 || self.swap_h > 2 {
            let _ = self.resize_swapchain(2, 2);
            self.canvas = DirtyRect { x: 0, y: 0, w: 2, h: 2 };
            self.scratch_bgra.clear();
            self.scratch_bgra.shrink_to_fit();
        }
        self.prev_frame_dirty.clear();
        self.present_occluded = false;
        self.hwnd_bounds_dirty = false;
    }

    pub(super) fn set_exclude_capture(&mut self, exclude: bool) -> windows::core::Result<()> {
        if self.exclude_capture == exclude {
            return Ok(());
        }
        if exclude && !supports_exclude_from_capture_os() {
            return Err(windows::core::Error::from(E_NOTIMPL));
        }
        let aff = if exclude {
            WDA_EXCLUDEFROMCAPTURE
        } else {
            WDA_NONE
        };
        unsafe { SetWindowDisplayAffinity(self.hwnd, aff) }?;
        self.exclude_capture = exclude;
        Ok(())
    }

    /// Synchronizes all visible overlays assigned to `plan.dcomp_ids` into the single DirectComposition
    /// swapchain aligned to `plan.rect`.
    /// Returns `Ok(true)` if the HWND transitioned from hidden -> visible (caller should signal Z-sync),
    /// or `Err(device_lost)` if the GPU device was removed/reset and should be rebuilt.
    pub(super) fn sync_and_present(
        &mut self,
        layers: &HashMap<OverlayId, LayerState>,
        target_canvas: DirtyRect,
        dcomp_ids: &[OverlayId],
        changed_screen_rects: &[DirtyRect],
        force_full: bool,
    ) -> Result<bool, bool> {
        if dcomp_ids.is_empty() || !target_canvas.is_valid() {
            self.hide();
            return Ok(false);
        }

        let mut was_occluded = false;
        if self.present_occluded {
            let (outcome, hr) = present_test_hr(&self.swap_chain, &self.device);
            self.last_present_hr = hr;
            match outcome {
                PresentOutcome::Occluded => {
                    self.full_present_remaining = self.buffer_count as u8;
                    self.prev_frame_dirty.clear();
                    return Ok(false);
                }
                PresentOutcome::Presented => {
                    self.present_occluded = false;
                    was_occluded = true;
                }
                PresentOutcome::DeviceLost => return Err(true),
                PresentOutcome::Failed | PresentOutcome::DirtyRejected => return Err(false),
            }
        }

        let (os_vis, _, os_rect) = self.actual_hwnd_state();
        let os_drifted = self.visible && (!os_vis || os_rect != Some(target_canvas));
        let bounds_changed = !self.visible || self.canvas != target_canvas || os_drifted;
        if bounds_changed {
            self.canvas = target_canvas;
            self.hwnd_bounds_dirty = true;
            if self
                .resize_swapchain(target_canvas.w as u32, target_canvas.h as u32)
                .is_err()
            {
                return Err(self.is_device_lost());
            }
        }

        // Convert screen-space changed rects to canvas-local coordinates.
        let mut cur_local_dirty: Vec<DirtyRect> = Vec::with_capacity(changed_screen_rects.len());
        for r in changed_screen_rects {
            let local = DirtyRect {
                x: r.x - target_canvas.x,
                y: r.y - target_canvas.y,
                w: r.w,
                h: r.h,
            };
            if let Some(clamped) = local.clamp_to_canvas(target_canvas.w, target_canvas.h) {
                cur_local_dirty.push(clamped);
            }
        }
        cur_local_dirty = merge_dirty_rects(cur_local_dirty);

        // If nothing changed and the window is already visible, do ZERO GPU/DWM work!
        // Both `full_present_remaining` (for buffer 1 priming) and `prev_frame_dirty` stay
        // preserved until the next real change arrives (0 Hz idle presents, zero VBlank stalls!).
        let force_full = force_full || was_occluded;
        let needs_present = bounds_changed || force_full || !cur_local_dirty.is_empty();
        if !needs_present {
            return Ok(false);
        }

        let do_full_frame = !self.supports_dirty_present
            || self.full_present_remaining > 0
            || bounds_changed
            || force_full;

        let gpu_t0 = crate::perf_diag::start();
        if do_full_frame {
            // Strictly ONE full-frame Present(0, 0) per update (never double-presents in the same
            // vblank, eliminating VBlank blocking under MaxFrameLatency(1) and VRR cadence spikes!):
            // - On bounds_changed/force_full: draws buffer 0 cleanly, sets `full_present_remaining = 1`
            //   so the next real change will full-draw buffer 1 before enabling Present1 dirty rects.
            // - On that next real change (`full_present_remaining == 1`): draws buffer 1 cleanly; now
            //   buffer 0 (= new backbuffer) differs from buffer 1 ONLY in `cur_local_dirty`!
            self.draw_full_frame(layers, target_canvas, dcomp_ids)?;
            match self.present_full()? {
                PresentOutcome::Occluded => {
                    // DXGI did NOT rotate flip buffers while occluded (UAC / Lock Screen / FSE):
                    // defer visibility & re-arm full priming so un-occlusion immediately recovers.
                    self.present_occluded = true;
                    self.full_present_remaining = self.buffer_count as u8;
                    self.prev_frame_dirty.clear();
                    return Ok(false);
                }
                _ => {
                    if !self.supports_dirty_present {
                        self.full_present_remaining = 0;
                        self.prev_frame_dirty.clear();
                    } else if bounds_changed || force_full {
                        self.full_present_remaining = self.buffer_count.saturating_sub(1) as u8;
                        self.prev_frame_dirty.clear();
                    } else {
                        self.full_present_remaining = self.full_present_remaining.saturating_sub(1);
                        self.prev_frame_dirty = cur_local_dirty;
                    }
                }
            }
        } else {
            // Combine current frame dirty rects with previous frame's dirty rects so the rotating
            // 2-buffer FLIP_SEQUENTIAL backbuffer is 100% up-to-date everywhere!
            let mut draw_rects = Vec::with_capacity(cur_local_dirty.len() + self.prev_frame_dirty.len());
            draw_rects.extend_from_slice(&cur_local_dirty);
            draw_rects.extend_from_slice(&self.prev_frame_dirty);
            draw_rects = merge_dirty_rects(draw_rects);

            if draw_rects.is_empty() {
                self.prev_frame_dirty.clear();
                return Ok(false);
            }

            // If dirty rects cover >65% of the canvas or exceed 8 rects, a single full pass is cheaper.
            let dirty_area: u64 = draw_rects
                .iter()
                .map(|r| u64::from(r.w.max(0) as u32) * u64::from(r.h.max(0) as u32))
                .sum();
            let total_area = (u64::from(self.swap_w) * u64::from(self.swap_h)).max(1);
            if draw_rects.len() > 8 || dirty_area.saturating_mul(100) > total_area.saturating_mul(65) {
                self.draw_full_frame(layers, target_canvas, dcomp_ids)?;
                match self.present_full()? {
                    PresentOutcome::Occluded => {
                        self.present_occluded = true;
                        self.full_present_remaining = self.buffer_count as u8;
                        self.prev_frame_dirty.clear();
                        return Ok(false);
                    }
                    _ => {
                        // After full present on FLIP_SEQUENTIAL, the new backbuffer is the previous
                        // frontbuffer, which only differs from the new state in `cur_local_dirty`.
                        self.prev_frame_dirty = cur_local_dirty;
                    }
                }
            } else {
                self.draw_dirty_rects(layers, target_canvas, dcomp_ids, &draw_rects)?;
                match self.try_present_dirty(&draw_rects)? {
                    PresentOutcome::Presented => {
                        self.prev_frame_dirty = cur_local_dirty;
                    }
                    PresentOutcome::Occluded => {
                        self.present_occluded = true;
                        self.full_present_remaining = self.buffer_count as u8;
                        self.prev_frame_dirty.clear();
                        return Ok(false);
                    }
                    PresentOutcome::DirtyRejected => {
                        // Present1 rejected dirty rects (non-device-lost): redraw a clean full frame
                        // before Present(0, 0) so we NEVER show stale/partially-drawn backbuffer pixels!
                        self.supports_dirty_present = false;
                        self.draw_full_frame(layers, target_canvas, dcomp_ids)?;
                        if matches!(self.present_full()?, PresentOutcome::Occluded) {
                            self.present_occluded = true;
                            self.full_present_remaining = self.buffer_count as u8;
                            self.prev_frame_dirty.clear();
                            return Ok(false);
                        }
                        self.full_present_remaining = 0;
                        self.prev_frame_dirty.clear();
                    }
                    PresentOutcome::DeviceLost | PresentOutcome::Failed => unreachable!(),
                }
            }
        }

        let mut became_visible = false;
        if !self.visible || !os_vis {
            unsafe {
                let _ = ShowWindow(self.hwnd, SW_SHOWNOACTIVATE);
                if let Err(err) = SetWindowPos(
                    self.hwnd,
                    HWND_TOPMOST,
                    target_canvas.x,
                    target_canvas.y,
                    target_canvas.w,
                    target_canvas.h,
                    SWP_NOACTIVATE | SWP_SHOWWINDOW,
                ) {
                    self.last_present_hr = err.code().0;
                    self.hwnd_bounds_dirty = true;
                    return Err(self.is_device_lost());
                }
                if let Err(err) = self.dcomp.Commit() {
                    self.last_present_hr = err.code().0;
                    self.hwnd_bounds_dirty = true;
                    return Err(self.is_device_lost());
                }
            }
            // Re-apply WDA_EXCLUDEFROMCAPTURE after hidden->visible DComp commit so Windows 10
            // (2004-22H2) never drops affinity on restored WS_EX_NOREDIRECTIONBITMAP targets!
            reapply_exclude_capture_if_active(self.hwnd, &mut self.exclude_capture);
            self.visible = true;
            self.hwnd_bounds_dirty = false;
            became_visible = true;
        } else if bounds_changed || self.hwnd_bounds_dirty || force_full {
            unsafe {
                if let Err(err) = SetWindowPos(
                    self.hwnd,
                    HWND_TOPMOST,
                    target_canvas.x,
                    target_canvas.y,
                    target_canvas.w,
                    target_canvas.h,
                    SWP_NOACTIVATE | SWP_SHOWWINDOW,
                ) {
                    self.last_present_hr = err.code().0;
                    self.hwnd_bounds_dirty = true;
                    return Err(self.is_device_lost());
                }
                if let Err(err) = self.dcomp.Commit() {
                    self.last_present_hr = err.code().0;
                    self.hwnd_bounds_dirty = true;
                    return Err(self.is_device_lost());
                }
            }
            self.hwnd_bounds_dirty = false;
            reapply_exclude_capture_if_active(self.hwnd, &mut self.exclude_capture);
            became_visible = true;
        }
        crate::perf_diag::record(crate::perf_diag::PerfMetric::GpuWait, gpu_t0);
        Ok(became_visible)
    }

    fn draw_full_frame(
        &mut self,
        layers: &HashMap<OverlayId, LayerState>,
        canvas: DirtyRect,
        dcomp_ids: &[OverlayId],
    ) -> Result<(), bool> {
        let Some(rtv) = self.rtv.as_ref() else {
            return Err(self.is_device_lost());
        };
        unsafe {
            self.ctx.ClearRenderTargetView(rtv, &[0.0, 0.0, 0.0, 0.0]);
        }
        let mut rects = Vec::with_capacity(dcomp_ids.len());
        for &id in dcomp_ids {
            if let Some(r) = layers.get(&id).and_then(LayerState::screen_rect) {
                let local = DirtyRect {
                    x: r.x - canvas.x,
                    y: r.y - canvas.y,
                    w: r.w,
                    h: r.h,
                };
                if let Some(clamped) = local.clamp_to_canvas(canvas.w, canvas.h) {
                    rects.push(clamped);
                }
            }
        }
        let merged = merge_dirty_rects(rects);
        self.upload_composited_rects(layers, canvas, dcomp_ids, &merged, false)
    }

    fn draw_dirty_rects(
        &mut self,
        layers: &HashMap<OverlayId, LayerState>,
        canvas: DirtyRect,
        dcomp_ids: &[OverlayId],
        dirty_rects: &[DirtyRect],
    ) -> Result<(), bool> {
        self.upload_composited_rects(layers, canvas, dcomp_ids, dirty_rects, true)
    }

    fn upload_composited_rects(
        &mut self,
        layers: &HashMap<OverlayId, LayerState>,
        canvas: DirtyRect,
        dcomp_ids: &[OverlayId],
        dirty_rects: &[DirtyRect],
        clear_empty_rects: bool,
    ) -> Result<(), bool> {
        let Some(back) = self.back_tex.clone() else {
            return Err(self.is_device_lost());
        };
        let mut max_needed_px = 0usize;
        for &dr in dirty_rects {
            if !dr.is_valid() {
                continue;
            }
            // Collect all visible layers whose canvas-local rect intersects `dr` in Z-order.
            let mut hitting: [Option<(i32, i32, u8, &Pixmap)>; GAMEPLAY_Z_ORDER.len()] =
                [None; GAMEPLAY_Z_ORDER.len()];
            let mut hit_count = 0usize;
            for &id in dcomp_ids {
                if hit_count >= hitting.len() {
                    break;
                }
                if let Some(ls) = layers.get(&id) {
                    if ls.opacity == 0 {
                        continue;
                    }
                    if let (Some(sr), Some(pm)) = (ls.screen_rect(), ls.pixmap.as_deref()) {
                        let lr = DirtyRect {
                            x: sr.x - canvas.x,
                            y: sr.y - canvas.y,
                            w: sr.w,
                            h: sr.h,
                        };
                        if lr.intersects(dr) {
                            hitting[hit_count] = Some((lr.x, lr.y, ls.opacity, pm));
                            hit_count += 1;
                        }
                    }
                }
            }

            if hit_count == 0 {
                if clear_empty_rects {
                    if self.supports_clear_view {
                        if let (Some(ctx1), Some(rtv)) = (self.ctx1.as_ref(), self.rtv.as_ref()) {
                            let rc = RECT {
                                left: dr.x,
                                top: dr.y,
                                right: dr.right(),
                                bottom: dr.bottom(),
                            };
                            unsafe {
                                ctx1.ClearView(rtv, &[0.0, 0.0, 0.0, 0.0], Some(&[rc]));
                            }
                            continue;
                        }
                    }
                    let needed = (dr.w as usize) * (dr.h as usize);
                    max_needed_px = max_needed_px.max(needed);
                    if self.scratch_bgra.len() < needed {
                        self.scratch_bgra.resize(needed, 0);
                    }
                    self.scratch_bgra[..needed].fill(0);
                    let dst_box = D3D11_BOX {
                        left: dr.x as u32,
                        top: dr.y as u32,
                        front: 0,
                        right: dr.right() as u32,
                        bottom: dr.bottom() as u32,
                        back: 1,
                    };
                    unsafe {
                        self.ctx.UpdateSubresource(
                            &back,
                            0,
                            Some(&dst_box),
                            self.scratch_bgra.as_ptr().cast(),
                            (dr.w as u32) * 4,
                            0,
                        );
                    }
                }
                continue;
            }

            let needed = (dr.w as usize) * (dr.h as usize);
            max_needed_px = max_needed_px.max(needed);
            // Fast path: 1 single layer completely covers `dr` (e.g. Pablo ticking, Perks appearing!)
            // -> direct SIMD RGBA->BGRA swizzle with ZERO clearing or alpha-blend loop!
            let single_exact = hit_count == 1
                && hitting[0].is_some_and(|(lx, ly, _, pm)| {
                    lx <= dr.x
                        && ly <= dr.y
                        && lx + pm.width() as i32 >= dr.right()
                        && ly + pm.height() as i32 >= dr.bottom()
                });
            if single_exact {
                if let Some((lx, ly, op, pm)) = hitting[0] {
                    if self.scratch_bgra.len() < needed {
                        self.scratch_bgra.resize(needed, 0);
                    }
                    let dst = &mut self.scratch_bgra[..needed];
                    if lx == dr.x
                        && ly == dr.y
                        && pm.width() as i32 == dr.w
                        && pm.height() as i32 == dr.h
                    {
                        swizzle_premul_rgba_to_bgra(pm.data(), dst, op);
                    } else {
                        blend_layer_over_bgra(dst, dr.x, dr.y, dr.w, dr.h, lx, ly, pm, op, true);
                    }
                }
            } else {
                if self.scratch_bgra.len() < needed {
                    self.scratch_bgra.resize(needed, 0);
                }
                let dst = &mut self.scratch_bgra[..needed];
                dst.fill(0);
                for &(lx, ly, op, pm) in hitting[..hit_count].iter().flatten() {
                    blend_layer_over_bgra(dst, dr.x, dr.y, dr.w, dr.h, lx, ly, pm, op, false);
                }
            }

            let dst_box = D3D11_BOX {
                left: dr.x as u32,
                top: dr.y as u32,
                front: 0,
                right: dr.right() as u32,
                bottom: dr.bottom() as u32,
                back: 1,
            };
            unsafe {
                self.ctx.UpdateSubresource(
                    &back,
                    0,
                    Some(&dst_box),
                    self.scratch_bgra.as_ptr().cast(),
                    (dr.w as u32) * 4,
                    0,
                );
            }
        }
        // Reclaim oversized temporary full-frame scratch buffer (> 2 MiB) once back to small dirty rects.
        if max_needed_px > 0
            && self.scratch_bgra.capacity() > 512 * 1024
            && self.scratch_bgra.capacity() > max_needed_px.saturating_mul(4)
        {
            self.scratch_bgra.truncate(max_needed_px);
            self.scratch_bgra.shrink_to_fit();
        }
        Ok(())
    }

    fn present_full(&mut self) -> Result<PresentOutcome, bool> {
        let (outcome, hr) = present_full_hr(&self.swap_chain, &self.device);
        self.last_present_hr = hr;
        match outcome {
            PresentOutcome::Presented => Ok(PresentOutcome::Presented),
            PresentOutcome::Occluded => Ok(PresentOutcome::Occluded),
            PresentOutcome::DeviceLost => Err(true),
            PresentOutcome::Failed | PresentOutcome::DirtyRejected => Err(false),
        }
    }

    /// Attempts `Present1` with dirty rects, returning `Presented`, `Occluded`, or `DirtyRejected`
    /// (caller redraws full frame before `present_full()`), or `Err(true)` on device loss.
    fn try_present_dirty(&mut self, dirty_rects: &[DirtyRect]) -> Result<PresentOutcome, bool> {
        let win_rects: Vec<RECT> = dirty_rects
            .iter()
            .map(|r| RECT {
                left: r.x,
                top: r.y,
                right: r.right(),
                bottom: r.bottom(),
            })
            .collect();
        let (outcome, hr) = present_dirty_hr(&self.swap_chain, &self.device, &win_rects);
        self.last_present_hr = hr;
        match outcome {
            PresentOutcome::Presented => Ok(PresentOutcome::Presented),
            PresentOutcome::Occluded => Ok(PresentOutcome::Occluded),
            PresentOutcome::DirtyRejected => Ok(PresentOutcome::DirtyRejected),
            PresentOutcome::DeviceLost => Err(true),
            PresentOutcome::Failed => Err(false),
        }
    }
}

impl Drop for UnifiedDCompHost {
    fn drop(&mut self) {
        self.rtv = None;
        self.back_tex = None;
        unsafe {
            let _ = self.visual.SetContent(None);
            let _ = self.target.SetRoot(None);
            let _ = self.dcomp.Commit();
            self.ctx.ClearState();
            self.ctx.Flush();
            let _ = ShowWindow(self.hwnd, SW_HIDE);
            let _ = DestroyWindow(self.hwnd);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows::Win32::Graphics::Dxgi::Common::DXGI_SAMPLE_DESC;

    fn solid_premul_pixmap(w: u32, h: u32, r: u8, g: u8, b: u8, a: u8) -> Arc<Pixmap> {
        let mut pm = Pixmap::new(w, h).expect("pixmap");
        for px in pm.data_mut().chunks_exact_mut(4) {
            px[0] = r;
            px[1] = g;
            px[2] = b;
            px[3] = a;
        }
        Arc::new(pm)
    }

    #[test]
    fn dirty_rect_merge_and_clamp_handles_overlaps_adjacency_and_bounds() {
        let r1 = DirtyRect { x: 10, y: 10, w: 40, h: 40 };
        let r2 = DirtyRect { x: 52, y: 10, w: 30, h: 40 }; // within 2px adjacency pad -> merges
        let r3 = DirtyRect { x: 300, y: 300, w: 50, h: 50 }; // disjoint
        let bad = DirtyRect { x: 0, y: 0, w: 0, h: 10 };
        let merged = merge_dirty_rects(vec![r1, bad, r3, r2]);
        assert_eq!(merged.len(), 2);
        assert!(merged.contains(&DirtyRect { x: 10, y: 10, w: 72, h: 40 }));
        assert!(merged.contains(&r3));

        let clipped = DirtyRect { x: -20, y: 100, w: 100, h: 50 }.clamp_to_canvas(60, 120);
        assert_eq!(clipped, Some(DirtyRect { x: 0, y: 100, w: 60, h: 20 }));
        assert_eq!(
            DirtyRect { x: 200, y: 200, w: 10, h: 10 }.clamp_to_canvas(100, 100),
            None
        );
        // Zero/negative canvas dimensions must return None cleanly instead of panicking in clamp().
        assert_eq!(
            DirtyRect { x: 0, y: 0, w: 10, h: 10 }.clamp_to_canvas(0, 100),
            None
        );
        assert_eq!(
            DirtyRect { x: 0, y: 0, w: 10, h: 10 }.clamp_to_canvas(-16, 100),
            None
        );
    }

    #[test]
    fn blend_layer_over_bgra_opacity_zero_overwrite_clears_stale_scratch() {
        let layer = solid_premul_pixmap(4, 4, 200, 100, 50, 255);
        let mut stale_buf = vec![0xDEAD_BEEFu32; 16];
        blend_layer_over_bgra(&mut stale_buf, 0, 0, 4, 4, 0, 0, &layer, 0, true);
        assert!(
            stale_buf.iter().all(|&px| px == 0),
            "overwrite_dest with opacity=0 must zero stale scratch pixels, got {:08X}",
            stale_buf[0]
        );
    }

    #[test]
    fn swizzle_and_blend_premul_srcover_exact_math() {
        // Premultiplied red (R=200, G=40, B=10, A=255) -> BGRA word = [B=10, G=40, R=200, A=255]
        let mut dst = [0u32; 1];
        swizzle_premul_rgba_to_bgra(&[200, 40, 10, 255], &mut dst, 255);
        assert_eq!(dst[0].to_le_bytes(), [10, 40, 200, 255]);

        // Opacity scaling (opacity = 128 ~ 50.2%)
        swizzle_premul_rgba_to_bgra(&[200, 100, 50, 255], &mut dst, 128);
        let [b, g, r, a] = dst[0].to_le_bytes();
        assert_eq!((r, g, b, a), (100, 50, 25, 128));

        // SrcOver: 50% green premul (0, 128, 0, 128) OVER opaque red (255, 0, 0, 255)
        // Result premul: R = 0 + 255*(127/255) = 127, G = 128, B = 0, A = 255
        let base = solid_premul_pixmap(4, 4, 255, 0, 0, 255);
        let top = solid_premul_pixmap(2, 2, 0, 128, 0, 128);
        let mut buf = vec![0u32; 16];
        blend_layer_over_bgra(&mut buf, 0, 0, 4, 4, 0, 0, &base, 255, true);
        blend_layer_over_bgra(&mut buf, 0, 0, 4, 4, 1, 1, &top, 255, false);
        // Corner (0,0) untouched opaque red -> BGRA [0, 0, 255, 255]
        assert_eq!(buf[0].to_le_bytes(), [0, 0, 255, 255]);
        // Overlap (1,1) -> BGRA [0, 128, 127, 255]
        assert_eq!(buf[5].to_le_bytes(), [0, 128, 127, 255]);
    }

    #[test]
    fn partition_monitor_overlays_handles_single_overhang_and_multi_monitor_split() {
        assert_eq!(partition_monitor_overlays(&[], 0), None);
        let mon1 = DirtyRect { x: 0, y: 0, w: 1920, h: 1080 };
        let mon2 = DirtyRect { x: 1920, y: 0, w: 2560, h: 1440 };

        // All 3 widgets on primary monitor -> 0 overflow
        let (m, rc, ov) = partition_monitor_overlays(
            &[
                (OverlayId::Map, 1, mon1),
                (OverlayId::ChaseTimer, 1, mon1),
                (OverlayId::TeammatePerks, 1, mon1),
            ],
            0,
        )
        .expect("single monitor plan");
        assert_eq!((m, rc), (1, mon1));
        assert!(ov.is_empty());

        // 3 widgets on gaming monitor + 1 widget moved to secondary monitor -> split cleanly!
        let (m, rc, ov) = partition_monitor_overlays(
            &[
                (OverlayId::Map, 1, mon1),
                (OverlayId::ChaseTimer, 1, mon1),
                (OverlayId::TeammatePerks, 1, mon1),
                (OverlayId::SwfParty, 2, mon2),
            ],
            0,
        )
        .expect("multi monitor split plan");
        assert_eq!((m, rc), (1, mon1));
        assert_eq!(ov, vec![OverlayId::SwfParty]);

        // Tie (2 vs 2) stays sticky on `preferred_mon` and otherwise picks first monitor deterministically.
        let tie = [
            (OverlayId::Map, 1, mon1),
            (OverlayId::ChaseTimer, 1, mon1),
            (OverlayId::HexTracker, 2, mon2),
            (OverlayId::SwfParty, 2, mon2),
        ];
        assert_eq!(partition_monitor_overlays(&tie, 0).unwrap().0, 1);
        assert_eq!(partition_monitor_overlays(&tie, 2).unwrap().0, 2);
    }

    #[test]
    fn multi_monitor_overhang_rects_detects_real_seam_straddling_including_offset_monitors() {
        let mon1 = DirtyRect { x: 0, y: 0, w: 1920, h: 1080 };
        // Completely inside monitor -> zero overhang rects
        let inside = DirtyRect { x: 100, y: 100, w: 300, h: 200 };
        assert_eq!(multi_monitor_overhang_rects(inside, mon1, 8), [None; 4]);

        // Small <=8px off-edge overhang -> stays inside monitor MPO plane (no overhang rects)
        let tiny_overhang = DirtyRect { x: -4, y: 100, w: 300, h: 200 };
        assert_eq!(multi_monitor_overhang_rects(tiny_overhang, mon1, 8), [None; 4]);

        // Straddling 90px past right seam onto adjacent monitor -> emits exact right overhang rect
        let straddle_right = DirtyRect { x: 1810, y: 100, w: 200, h: 120 };
        let rects = multi_monitor_overhang_rects(straddle_right, mon1, 8);
        assert_eq!(rects[0], None);
        assert_eq!(rects[1], Some(DirtyRect { x: 1920, y: 100, w: 90, h: 120 }));
        assert_eq!(rects[2], None);
        assert_eq!(rects[3], None);

        // Straddling onto a negative-coordinate left monitor -> emits exact left overhang rect
        let straddle_left = DirtyRect { x: -60, y: 100, w: 200, h: 120 };
        let rects_l = multi_monitor_overhang_rects(straddle_left, mon1, 8);
        assert_eq!(rects_l[0], Some(DirtyRect { x: -60, y: 100, w: 60, h: 120 }));
        assert_eq!(rects_l[1], None);

        // Offset dual-monitor seam: Monitor 2 sits at [1920, 400, 1920, 1080] (shifted down 400px).
        // Overlay [1820, 280, 200, 200] overlaps Monitor 2 over [1920..2020, 400..480], while its
        // vertical midpoint y=380 sits in dead space above Monitor 2 -> exact overhang rect intersects!
        let mon2_offset = DirtyRect { x: 1920, y: 400, w: 1920, h: 1080 };
        let straddle_offset = DirtyRect { x: 1820, y: 280, w: 200, h: 200 };
        let hits_mon2 = multi_monitor_overhang_rects(straddle_offset, mon1, 8)
            .into_iter()
            .flatten()
            .any(|ov| ov.intersects(mon2_offset));
        assert!(
            hits_mon2,
            "offset secondary monitor overlap [1920..2020, 400..480] must not be missed by seam detection"
        );
    }

    #[test]
    fn windows_build_number_detects_real_os_build() {
        let build = windows_build_number();
        assert!(build >= 10240, "expected real Windows 10/11 build, got {build}");
        if build >= 19041 {
            assert!(supports_exclude_from_capture_os());
        }
    }

    /// Reads back a single BGRA pixel `[b, g, r, a]` from the current `FLIP_SEQUENTIAL` backbuffer
    /// (`GetBuffer(0)`) via a tiny staging texture so we verify real GPU VRAM contents bit-for-bit!
    fn read_backbuffer_pixel(host: &UnifiedDCompHost, x: u32, y: u32) -> [u8; 4] {
        use windows::Win32::Graphics::Direct3D11::{
            D3D11_CPU_ACCESS_READ, D3D11_MAPPED_SUBRESOURCE, D3D11_MAP_READ, D3D11_TEXTURE2D_DESC,
            D3D11_USAGE_STAGING,
        };
        unsafe {
            let back = host.back_tex.as_ref().expect("backbuffer");
            let mut desc = D3D11_TEXTURE2D_DESC::default();
            back.GetDesc(&mut desc);
            let stg_desc = D3D11_TEXTURE2D_DESC {
                Width: 1,
                Height: 1,
                MipLevels: 1,
                ArraySize: 1,
                Format: desc.Format,
                SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
                Usage: D3D11_USAGE_STAGING,
                BindFlags: 0,
                CPUAccessFlags: D3D11_CPU_ACCESS_READ.0 as u32,
                MiscFlags: 0,
            };
            let mut stg = None;
            host.device
                .CreateTexture2D(&stg_desc, None, Some(&mut stg))
                .expect("staging 1x1");
            let stg = stg.unwrap();
            let src_box = D3D11_BOX {
                left: x,
                top: y,
                front: 0,
                right: x + 1,
                bottom: y + 1,
                back: 1,
            };
            host.ctx
                .CopySubresourceRegion(&stg, 0, 0, 0, 0, back, 0, Some(&src_box));
            let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
            host.ctx
                .Map(&stg, 0, D3D11_MAP_READ, 0, Some(&mut mapped))
                .expect("map staging");
            let px = *(mapped.pData as *const [u8; 4]);
            host.ctx.Unmap(&stg, 0);
            px
        }
    }

    #[test]
    fn unified_dcomp_host_gpu_pixel_readback_verifies_both_flip_buffers_and_clear() {
        let Ok(mut host) = UnifiedDCompHost::create() else {
            // Headless / software VM without D3D11 hardware device: skip cleanly.
            return;
        };
        let mut layers: HashMap<OverlayId, LayerState> = HashMap::new();
        // Frame 0: Map (red), Pablo (blue), Perks (green, opacity=200)
        layers.insert(
            OverlayId::Map,
            LayerState {
                visible: true,
                x: 20,
                y: 20,
                w: 120,
                h: 120,
                opacity: 255,
                pixmap: Some(solid_premul_pixmap(120, 120, 200, 30, 40, 255)),
                ..Default::default()
            },
        );
        layers.insert(
            OverlayId::ChaseTimer,
            LayerState {
                visible: true,
                x: 300,
                y: 20,
                w: 160,
                h: 70,
                opacity: 255,
                pixmap: Some(solid_premul_pixmap(160, 70, 20, 40, 200, 255)),
                ..Default::default()
            },
        );
        layers.insert(
            OverlayId::TeammatePerks,
            LayerState {
                visible: true,
                x: 20,
                y: 220,
                w: 140,
                h: 180,
                opacity: 200,
                pixmap: Some(solid_premul_pixmap(140, 180, 30, 200, 60, 255)),
                ..Default::default()
            },
        );

        let plan = plan_monitor_canvas(&layers, 0).expect("primary monitor canvas");
        let ox = plan.rect.x;
        let oy = plan.rect.y;
        let pref_mon = plan.monitor.0 as isize;
        // Shift layers relative to detected monitor origin so the test passes even if primary
        // monitor origin is shifted or negative in exotic multi-monitor topologies.
        for ls in layers.values_mut() {
            ls.x += ox;
            ls.y += oy;
        }
        let plan = plan_monitor_canvas(&layers, pref_mon).expect("monitor-anchored canvas");
        let px_at = |h: &UnifiedDCompHost, sx: i32, sy: i32| {
            read_backbuffer_pixel(h, (sx - ox) as u32, (sy - oy) as u32)
        };

        // Frame 0 (single Present(0, 0) primes Buffer 0; `full_present_remaining == 1`)
        let became_vis = host
            .sync_and_present(&layers, plan.rect, &plan.dcomp_ids, &[], false)
            .expect("frame 0");
        assert!(became_vis);
        assert!(host.is_visible());

        // Idle tick (no dirty rects) -> 0 presents, `full_present_remaining` preserved
        assert!(!host
            .sync_and_present(&layers, plan.rect, &plan.dcomp_ids, &[], false)
            .expect("idle no-op"));

        // Frame 1 (Pablo -> yellow): primes Buffer 1 with full frame; Buffer 0 (= Frame 0) rotates to GetBuffer(0)!
        layers.get_mut(&OverlayId::ChaseTimer).unwrap().pixmap =
            Some(solid_premul_pixmap(160, 70, 220, 200, 10, 255));
        host.sync_and_present(
            &layers,
            plan.rect,
            &plan.dcomp_ids,
            &[DirtyRect { x: ox + 300, y: oy + 20, w: 160, h: 70 }],
            false,
        )
        .expect("frame 1");
        if host.supports_dirty_present {
            // Inspect Buffer 0 (exact Frame 0 state): BGRA bytes!
            assert_eq!(px_at(&host, ox + 50, oy + 50), [40, 30, 200, 255], "Map red on buf0");
            assert_eq!(px_at(&host, ox + 340, oy + 40), [200, 40, 20, 255], "Pablo blue on buf0");
            let perks_px = px_at(&host, ox + 50, oy + 260);
            assert_eq!(perks_px[3], 200, "Perks opacity=200 alpha on buf0");
            assert_eq!(px_at(&host, ox + 200, oy + 200), [0, 0, 0, 0], "empty transparent background on buf0");
        }

        // Frame 2 (dirty Present1!): Pablo -> purple, Perks HIDDEN -> draws into Buffer 0; Buffer 1 (= Frame 1) is now GetBuffer(0)!
        layers.get_mut(&OverlayId::ChaseTimer).unwrap().pixmap =
            Some(solid_premul_pixmap(160, 70, 180, 20, 180, 255));
        layers.get_mut(&OverlayId::TeammatePerks).unwrap().visible = false;
        layers.get_mut(&OverlayId::TeammatePerks).unwrap().pixmap = None;
        let plan2 = plan_monitor_canvas(&layers, pref_mon).expect("plan2");
        host.sync_and_present(
            &layers,
            plan2.rect,
            &plan2.dcomp_ids,
            &[
                DirtyRect { x: ox + 300, y: oy + 20, w: 160, h: 70 },
                DirtyRect { x: ox + 20, y: oy + 220, w: 140, h: 180 },
            ],
            false,
        )
        .expect("frame 2 dirty");
        if host.supports_dirty_present {
            // Buffer 1 (= Frame 1): yellow Pablo, Map still red
            assert_eq!(px_at(&host, ox + 50, oy + 50), [40, 30, 200, 255], "Map red on buf1");
            assert_eq!(px_at(&host, ox + 340, oy + 40), [10, 200, 220, 255], "Pablo yellow on buf1");
        }

        // Frame 3 (dirty Present1!): Pablo -> white; draws into Buffer 1 (also clearing Perks via prev_frame_dirty!); Buffer 0 (= Frame 2) is now GetBuffer(0)!
        layers.get_mut(&OverlayId::ChaseTimer).unwrap().pixmap =
            Some(solid_premul_pixmap(160, 70, 240, 240, 240, 255));
        host.sync_and_present(
            &layers,
            plan2.rect,
            &plan2.dcomp_ids,
            &[DirtyRect { x: ox + 300, y: oy + 20, w: 160, h: 70 }],
            false,
        )
        .expect("frame 3 dirty");
        if host.supports_dirty_present {
            // Buffer 0 (= Frame 2): Map untouched, Pablo purple, hidden Perks MUST be 0,0,0,0 (zero ghosts!)
            assert_eq!(px_at(&host, ox + 50, oy + 50), [40, 30, 200, 255], "Map red preserved on buf0");
            assert_eq!(px_at(&host, ox + 340, oy + 40), [180, 20, 180, 255], "Pablo purple on buf0");
            assert_eq!(px_at(&host, ox + 50, oy + 260), [0, 0, 0, 0], "Perks cleared to zero on buf0");
        }

        // Frame 4 (dirty Present1!): Place semi-transparent SwfParty OVER Map (multi-layer hit_count > 1 SrcOver!),
        // then verify Buffer 1 (= Frame 3) has Perks cleared on BOTH buffers!
        layers.insert(
            OverlayId::SwfParty,
            LayerState {
                visible: true,
                x: ox + 40,
                y: oy + 40,
                w: 80,
                h: 80,
                opacity: 255,
                pixmap: Some(solid_premul_pixmap(80, 80, 0, 128, 0, 128)),
                ..Default::default()
            },
        );
        let plan3 = plan_monitor_canvas(&layers, pref_mon).expect("plan3");
        host.sync_and_present(
            &layers,
            plan3.rect,
            &plan3.dcomp_ids,
            &[DirtyRect { x: ox + 40, y: oy + 40, w: 80, h: 80 }],
            true,
        )
        .expect("frame 4 overlap");
        // Frame 5: hide SwfParty -> Map underneath must be restored cleanly on Buffer 0/1!
        layers.get_mut(&OverlayId::SwfParty).unwrap().visible = false;
        layers.get_mut(&OverlayId::SwfParty).unwrap().pixmap = None;
        let plan4 = plan_monitor_canvas(&layers, pref_mon).expect("plan4");
        host.sync_and_present(
            &layers,
            plan4.rect,
            &plan4.dcomp_ids,
            &[DirtyRect { x: ox + 40, y: oy + 40, w: 80, h: 80 }],
            true,
        )
        .expect("frame 5 unoverlap");
        if host.supports_dirty_present {
            // Buffer from Frame 4 (just rotated to GetBuffer(0)) must show exact SrcOver blend of
            // 50% green SwfParty over red Map (200,30,40) at (ox+60, oy+60) and untouched Map at (ox+25, oy+25)!
            assert_eq!(px_at(&host, ox + 25, oy + 25), [40, 30, 200, 255], "unoverlapped Map corner");
            let blended = px_at(&host, ox + 60, oy + 60);
            assert_eq!(blended[3], 255, "SrcOver opaque alpha");
            assert!(blended[1] >= 140 && blended[2] <= 105, "SrcOver green+red blend: {blended:?}");
        }
        // Frame 6: verify Frame 5 unoverlapped pixel restored Map completely!
        host.sync_and_present(
            &layers,
            plan4.rect,
            &plan4.dcomp_ids,
            &[DirtyRect { x: ox + 300, y: oy + 20, w: 160, h: 70 }],
            false,
        )
        .expect("frame 6 verify");
        if host.supports_dirty_present {
            assert_eq!(
                px_at(&host, ox + 60, oy + 60),
                [40, 30, 200, 255],
                "hiding overlapping top layer must restore underlying Map pixel-exact"
            );
            assert_eq!(px_at(&host, ox + 50, oy + 260), [0, 0, 0, 0], "Perks stayed cleared");
        }
        if host.supports_dirty_present {
            assert_eq!(px_at(&host, ox + 340, oy + 40), [240, 240, 240, 255], "Pablo white on buf1");
            assert_eq!(px_at(&host, ox + 50, oy + 260), [0, 0, 0, 0], "Perks cleared to zero on buf1 (no ghost!)");
        }

        // Capture exclusion toggle + hide VRAM reclaim
        let _ = host.set_exclude_capture(true);
        let _ = host.set_exclude_capture(false);
        host.hide();
        assert!(!host.is_visible());
        assert_eq!((host.swap_w, host.swap_h), (2, 2));
    }

    #[test]
    fn same_monitor_tab_show_hide_uses_dirty_present_without_force_full() {
        let mut host = match UnifiedDCompHost::create() {
            Ok(h) => h,
            Err(_) => return,
        };
        let mut layers: HashMap<OverlayId, LayerState> = HashMap::new();
        let (ox, oy) = (160, 120);
        layers.insert(
            OverlayId::Map,
            LayerState {
                visible: true,
                x: ox + 20,
                y: oy + 20,
                w: 120,
                h: 120,
                opacity: 255,
                pixmap: Some(solid_premul_pixmap(120, 120, 40, 120, 220, 255)),
                ..Default::default()
            },
        );
        layers.insert(
            OverlayId::TeammatePerks,
            LayerState {
                visible: true,
                x: ox + 20,
                y: oy + 220,
                w: 240,
                h: 200,
                opacity: 255,
                pixmap: Some(solid_premul_pixmap(240, 200, 180, 70, 210, 255)),
                ..Default::default()
            },
        );
        let plan_with = plan_monitor_canvas(&layers, 0).expect("plan_with");
        host.sync_and_present(&layers, plan_with.rect, &plan_with.dcomp_ids, &[], true)
            .expect("initial full frame");
        assert!(host.is_visible());
        // Seed second flip buffer so `full_clear_frames == 0` (steady state).
        host.sync_and_present(
            &layers,
            plan_with.rect,
            &plan_with.dcomp_ids,
            &[DirtyRect { x: ox + 20, y: oy + 20, w: 120, h: 120 }],
            false,
        )
        .expect("second flip buffer");

        // Tab press hides TeammatePerks with `force_full = false` (only Perks rect dirty, Map untouched!).
        let prev_rect = layers.get(&OverlayId::TeammatePerks).unwrap().screen_rect().unwrap();
        layers.get_mut(&OverlayId::TeammatePerks).unwrap().visible = false;
        layers.get_mut(&OverlayId::TeammatePerks).unwrap().pixmap = None;
        let plan_without = plan_monitor_canvas(&layers, 0).expect("plan_without");
        assert_eq!(plan_without.rect, plan_with.rect);
        host.sync_and_present(&layers, plan_without.rect, &plan_without.dcomp_ids, &[prev_rect], false)
            .expect("tab hide dirty present");
        assert_eq!(host.full_present_remaining, 0, "Tab hide on same monitor must NOT trigger full_present_remaining!");

        // Tab release re-shows TeammatePerks with `force_full = false`!
        layers.get_mut(&OverlayId::TeammatePerks).unwrap().visible = true;
        layers.get_mut(&OverlayId::TeammatePerks).unwrap().pixmap =
            Some(solid_premul_pixmap(240, 200, 180, 70, 210, 255));
        let plan_back = plan_monitor_canvas(&layers, 0).expect("plan_back");
        host.sync_and_present(&layers, plan_back.rect, &plan_back.dcomp_ids, &[prev_rect], false)
            .expect("tab show dirty present");
        assert_eq!(host.full_present_remaining, 0, "Tab show on same monitor must NOT trigger full_present_remaining!");

        // Setting opacity = 0 on an existing layer must clear its pixels cleanly without leaking scratch data.
        layers.get_mut(&OverlayId::TeammatePerks).unwrap().opacity = 0;
        host.sync_and_present(&layers, plan_back.rect, &plan_back.dcomp_ids, &[prev_rect], false)
            .expect("opacity=0 dirty present");
        // Advance one more dirty present on Map so the opacity=0 frame rotates to GetBuffer(0).
        let map_rect = layers.get(&OverlayId::Map).unwrap().screen_rect().unwrap();
        host.sync_and_present(&layers, plan_back.rect, &plan_back.dcomp_ids, &[map_rect], false)
            .expect("rotate opacity=0 buffer");
        if host.supports_dirty_present {
            let lx = (prev_rect.x - plan_back.rect.x + 20) as u32;
            let ly = (prev_rect.y - plan_back.rect.y + 20) as u32;
            assert_eq!(
                read_backbuffer_pixel(&host, lx, ly),
                [0, 0, 0, 0],
                "opacity=0 layer must clear to transparent on GPU backbuffer"
            );
        }
        // While occluded with pending `hwnd_bounds_dirty`, `needs_os_reconcile` MUST return false
        // so `OverlayHost` never spams `BoundsReconciled` every 250ms while occluded!
        host.present_occluded = true;
        host.hwnd_bounds_dirty = true;
        assert!(
            !host.needs_os_reconcile(plan_back.rect),
            "needs_os_reconcile must suppress reconciliation loops while DXGI is occluded"
        );
        host.full_present_remaining = host.buffer_count as u8;
        assert!(
            host.probe_occlusion_cleared().expect("DXGI_PRESENT_TEST probe"),
            "active desktop must clear occluded flag via DXGI_PRESENT_TEST"
        );
        assert!(!host.is_occluded());
        assert!(
            host.needs_os_reconcile(plan_back.rect),
            "pending hwnd_bounds_dirty must remain armed once occlusion clears"
        );
        host.sync_and_present(&layers, plan_back.rect, &plan_back.dcomp_ids, &[], true)
            .expect("post-occlusion full recovery present");

        host.hide();
    }

    #[test]
    fn dcomp_wnd_proc_treats_dwm_composition_changed_as_display_reset() {
        assert!(is_display_or_dwm_reset_msg(WM_DISPLAYCHANGE));
        assert!(is_display_or_dwm_reset_msg(WM_DWMCOMPOSITIONCHANGED));
        assert!(!is_display_or_dwm_reset_msg(WM_NCHITTEST));
        assert!(!is_display_or_dwm_reset_msg(WM_DPICHANGED));

        // bump_display_change_generation advances generation WITHOUT setting DCOMP_DISPLAY_CHANGED
        let _ = take_display_changed();
        let before = display_change_generation();
        bump_display_change_generation();
        assert!(display_change_generation() > before);
        assert!(
            !take_display_changed(),
            "bump_display_change_generation must not re-arm take_display_changed"
        );
    }
}
