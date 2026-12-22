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
//!   DMA when Pablo ticks), runs at lowest WDDM GPU priority (`-7`) with `MaxFrameLatency(1)`,
//!   and never resizes/moves/shows/hides HWNDs when Tab toggles Teammate Perks or Hex/DS appear.

use std::collections::HashMap;
use std::sync::{Arc, OnceLock};

use tiny_skia::Pixmap;
use windows::core::{Interface, PCWSTR};
use windows::Win32::Foundation::{COLORREF, HINSTANCE, HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows::Win32::Graphics::Direct3D::{
    D3D_DRIVER_TYPE_HARDWARE, D3D_FEATURE_LEVEL_10_0, D3D_FEATURE_LEVEL_10_1,
    D3D_FEATURE_LEVEL_11_0,
};
use windows::Win32::Graphics::Direct3D11::{
    D3D11CreateDevice, ID3D11Device, ID3D11DeviceContext, ID3D11DeviceContext1,
    ID3D11RenderTargetView, ID3D11Texture2D, D3D11_BOX, D3D11_CREATE_DEVICE_BGRA_SUPPORT,
    D3D11_SDK_VERSION,
};
use windows::Win32::Graphics::DirectComposition::{
    DCompositionCreateDevice, IDCompositionDevice, IDCompositionTarget, IDCompositionVisual,
};
use windows::Win32::Graphics::Dxgi::Common::{
    DXGI_ALPHA_MODE_PREMULTIPLIED, DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_SAMPLE_DESC,
};
use windows::Win32::Graphics::Dxgi::{
    IDXGIDevice, IDXGIDevice1, IDXGIFactory2, IDXGISwapChain1, DXGI_ERROR_DEVICE_REMOVED,
    DXGI_ERROR_DEVICE_RESET, DXGI_PRESENT, DXGI_PRESENT_PARAMETERS, DXGI_SCALING_STRETCH,
    DXGI_SWAP_CHAIN_DESC1, DXGI_SWAP_CHAIN_FLAG, DXGI_SWAP_EFFECT_FLIP_DISCARD,
    DXGI_SWAP_EFFECT_FLIP_SEQUENTIAL, DXGI_USAGE_RENDER_TARGET_OUTPUT,
};
use windows::Win32::Graphics::Gdi::{
    GetMonitorInfoW, MonitorFromRect, MONITORINFO, MONITOR_DEFAULTTONEAREST,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, RegisterClassW, SetLayeredWindowAttributes,
    SetWindowDisplayAffinity, SetWindowPos, ShowWindow, HWND_TOPMOST, LWA_ALPHA, SWP_NOACTIVATE,
    SWP_NOZORDER, SWP_SHOWWINDOW, SW_HIDE, SW_SHOWNOACTIVATE, WDA_EXCLUDEFROMCAPTURE, WDA_NONE,
    WM_DPICHANGED, WNDCLASSW, WS_EX_LAYERED, WS_EX_NOACTIVATE, WS_EX_NOREDIRECTIONBITMAP,
    WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_EX_TRANSPARENT, WS_POPUP,
};

use super::OverlayId;

/// Deterministic bottom-to-top draw order for all gameplay overlays inside the unified DComp canvas.
/// (`BloodwebPreview` stays isolated on its own capture-excluded Lobby slot so it never forces
/// `WDA_EXCLUDEFROMCAPTURE` onto OBS-visible gameplay overlays.)
pub(super) const GAMEPLAY_Z_ORDER: [OverlayId; 9] = [
    OverlayId::Map,
    OverlayId::Streak,
    OverlayId::TeammatePerks,
    OverlayId::Ds,
    OverlayId::HexTracker,
    OverlayId::SwfParty,
    OverlayId::Timer,
    OverlayId::ChaseTimer,
    OverlayId::Crosshair,
];

/// Maximum single-surface canvas dimension we will allocate in VRAM (covers up to dual-4K spans).
const MAX_CANVAS_DIM: i32 = 8192;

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
        self.x + self.w
    }

    #[inline]
    pub(super) fn bottom(self) -> i32 {
        self.y + self.h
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
            && self.x <= other.right() + pad
            && other.x <= self.right() + pad
            && self.y <= other.bottom() + pad
            && other.y <= self.bottom() + pad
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
            let r = (u32::from(s[0]) * sc + 127) / 255;
            let g = (u32::from(s[1]) * sc + 127) / 255;
            let b = (u32::from(s[2]) * sc + 127) / 255;
            let a = (u32::from(s[3]) * sc + 127) / 255;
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
    if opacity == 0 || dst_w <= 0 || dst_h <= 0 {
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
                    let ob = (u32::from(s[2]) + (db * inv + 127) / 255).min(255);
                    let og = (u32::from(s[1]) + (dg * inv + 127) / 255).min(255);
                    let or = (u32::from(s[0]) + (dr * inv + 127) / 255).min(255);
                    let oa = (u32::from(sa) + (da * inv + 127) / 255).min(255);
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
                let sr = (u32::from(s[0]) * sc + 127) / 255;
                let sg = (u32::from(s[1]) * sc + 127) / 255;
                let sb = (u32::from(s[2]) * sc + 127) / 255;
                let inv = 255 - sa;
                let prev = *d;
                let db = prev & 0xFF;
                let dg = (prev >> 8) & 0xFF;
                let dr = (prev >> 16) & 0xFF;
                let da = prev >> 24;
                let ob = (sb + (db * inv + 127) / 255).min(255);
                let og = (sg + (dg * inv + 127) / 255).min(255);
                let or = (sr + (dr * inv + 127) / 255).min(255);
                let oa = (sa + (da * inv + 127) / 255).min(255);
                *d = ob | (og << 8) | (or << 16) | (oa << 24);
            }
        }
    }
}

/// Computes the optimal physical screen rect `(x, y, w, h)` for the unified DirectComposition canvas:
/// - If all visible overlays sit within a single monitor, returns that exact monitor's rect so the
///   HWND aligns 1:1 with the hardware MPO plane and NEVER resizes/moves when Perks/Hex/DS toggle!
/// - If overlays span multiple monitors, returns their tight union rect (or `None` if > MAX_CANVAS_DIM).
pub(super) fn resolve_canvas_bounds(visible_rects: &[DirtyRect]) -> Option<DirtyRect> {
    let mut iter = visible_rects.iter().copied().filter(|r| r.is_valid());
    let first = iter.next()?;
    let union = iter.fold(first, |acc, r| acc.union(r));
    let win_rc = RECT {
        left: union.x,
        top: union.y,
        right: union.right(),
        bottom: union.bottom(),
    };
    let mon = unsafe { MonitorFromRect(&win_rc, MONITOR_DEFAULTTONEAREST) };
    if !mon.is_invalid() {
        let mut info = MONITORINFO {
            cbSize: std::mem::size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        if unsafe { GetMonitorInfoW(mon, &mut info).as_bool() } {
            let m = info.rcMonitor;
            let mw = m.right - m.left;
            let mh = m.bottom - m.top;
            if union.x >= m.left
                && union.y >= m.top
                && union.right() <= m.right
                && union.bottom() <= m.bottom
                && mw > 0
                && mh > 0
                && mw <= MAX_CANVAS_DIM
                && mh <= MAX_CANVAS_DIM
            {
                return Some(DirtyRect {
                    x: m.left,
                    y: m.top,
                    w: mw,
                    h: mh,
                });
            }
        }
    }
    (union.w <= MAX_CANVAS_DIM && union.h <= MAX_CANVAS_DIM).then_some(union)
}

static DCOMP_CLASS_REGISTERED: OnceLock<()> = OnceLock::new();

unsafe extern "system" fn dcomp_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    if msg == WM_DPICHANGED {
        return LRESULT(0);
    }
    DefWindowProcW(hwnd, msg, wparam, lparam)
}

pub(super) struct UnifiedDCompHost {
    hwnd: HWND,
    device: ID3D11Device,
    ctx: ID3D11DeviceContext,
    ctx1: Option<ID3D11DeviceContext1>,
    dcomp: IDCompositionDevice,
    _target: IDCompositionTarget,
    _visual: IDCompositionVisual,
    swap_chain: IDXGISwapChain1,
    swap_flags: DXGI_SWAP_CHAIN_FLAG,
    buffer_count: u32,
    supports_dirty_present: bool,
    back_tex: Option<ID3D11Texture2D>,
    rtv: Option<ID3D11RenderTargetView>,
    visible: bool,
    exclude_capture: bool,
    canvas: DirtyRect,
    swap_w: u32,
    swap_h: u32,
    /// Number of full-frame `Present(0, 0)` calls remaining to prime all `FLIP_SEQUENTIAL` buffers
    /// after creation or resize (required before `Present1` dirty rects may be used).
    full_present_remaining: u8,
    /// Dirty rects from the previous frame (in canvas-local coords) that must also be refreshed into
    /// the alternating `FLIP_SEQUENTIAL` backbuffer on the next present.
    prev_frame_dirty: Vec<DirtyRect>,
    /// Reusable CPU pixel staging buffer for dirty-rect swizzle / overlap compositing.
    scratch_bgra: Vec<u32>,
}

impl UnifiedDCompHost {
    pub(super) fn create() -> Result<Self, String> {
        unsafe {
            let hinst: HINSTANCE = GetModuleHandleW(None).unwrap_or_default().into();
            let class_name: Vec<u16> = "DBDOverlaySuiteUnifiedDCompClass\0"
                .encode_utf16()
                .collect();
            DCOMP_CLASS_REGISTERED.get_or_init(|| {
                let wc = WNDCLASSW {
                    lpfnWndProc: Some(dcomp_wnd_proc),
                    hInstance: hinst,
                    lpszClassName: PCWSTR(class_name.as_ptr()),
                    ..Default::default()
                };
                let _ = RegisterClassW(&wc);
            });
            let ex = WS_EX_NOREDIRECTIONBITMAP
                | WS_EX_LAYERED
                | WS_EX_TRANSPARENT
                | WS_EX_TOPMOST
                | WS_EX_TOOLWINDOW
                | WS_EX_NOACTIVATE;
            let hwnd = CreateWindowExW(
                ex,
                PCWSTR(class_name.as_ptr()),
                PCWSTR(class_name.as_ptr()),
                WS_POPUP,
                0,
                0,
                2,
                2,
                None,
                None,
                hinst,
                None,
            )
            .map_err(|e| format!("CreateWindowExW unified dcomp: {e}"))?;
            // Keep kernel cross-process WS_EX_TRANSPARENT click-through active with full DComp alpha.
            let _ = SetLayeredWindowAttributes(hwnd, COLORREF(0), 255, LWA_ALPHA);

            let feature_levels = [
                D3D_FEATURE_LEVEL_11_0,
                D3D_FEATURE_LEVEL_10_1,
                D3D_FEATURE_LEVEL_10_0,
            ];
            let mut device = None;
            let mut ctx = None;
            if let Err(e) = D3D11CreateDevice(
                None,
                D3D_DRIVER_TYPE_HARDWARE,
                None,
                D3D11_CREATE_DEVICE_BGRA_SUPPORT,
                Some(&feature_levels),
                D3D11_SDK_VERSION,
                Some(&mut device),
                None,
                Some(&mut ctx),
            ) {
                let _ = DestroyWindow(hwnd);
                return Err(format!("D3D11CreateDevice unified dcomp: {e}"));
            }
            let (Some(device), Some(ctx)) = (device, ctx) else {
                let _ = DestroyWindow(hwnd);
                return Err("null D3D11 device/context".into());
            };
            let ctx1 = ctx.cast::<ID3D11DeviceContext1>().ok();
            let dxgi_dev: IDXGIDevice = match device.cast() {
                Ok(d) => d,
                Err(e) => {
                    let _ = DestroyWindow(hwnd);
                    return Err(format!("IDXGIDevice: {e}"));
                }
            };
            // Lowest GPU priority (-7) + max frame latency 1 so overlay uploads NEVER preempt DBD!
            let _ = dxgi_dev.SetGPUThreadPriority(-7);
            if let Ok(dxgi1) = dxgi_dev.cast::<IDXGIDevice1>() {
                let _ = dxgi1.SetMaximumFrameLatency(1);
            }
            let adapter = match dxgi_dev.GetAdapter() {
                Ok(a) => a,
                Err(e) => {
                    let _ = DestroyWindow(hwnd);
                    return Err(format!("GetAdapter: {e}"));
                }
            };
            let factory: IDXGIFactory2 = match adapter.GetParent() {
                Ok(f) => f,
                Err(e) => {
                    let _ = DestroyWindow(hwnd);
                    return Err(format!("GetParent IDXGIFactory2: {e}"));
                }
            };
            let sc_desc_seq = DXGI_SWAP_CHAIN_DESC1 {
                Width: 2,
                Height: 2,
                Format: DXGI_FORMAT_B8G8R8A8_UNORM,
                Stereo: false.into(),
                SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
                BufferUsage: DXGI_USAGE_RENDER_TARGET_OUTPUT,
                BufferCount: 2,
                Scaling: DXGI_SCALING_STRETCH,
                SwapEffect: DXGI_SWAP_EFFECT_FLIP_SEQUENTIAL,
                AlphaMode: DXGI_ALPHA_MODE_PREMULTIPLIED,
                Flags: 0,
            };
            let (swap_chain, swap_flags, buffer_count, supports_dirty_present) =
                match factory.CreateSwapChainForComposition(&device, &sc_desc_seq, None) {
                    Ok(sc) => (sc, DXGI_SWAP_CHAIN_FLAG(0), 2u32, true),
                    Err(_) => {
                        let sc_desc_discard = DXGI_SWAP_CHAIN_DESC1 {
                            SwapEffect: DXGI_SWAP_EFFECT_FLIP_DISCARD,
                            ..sc_desc_seq
                        };
                        match factory.CreateSwapChainForComposition(&device, &sc_desc_discard, None) {
                            Ok(sc) => (sc, DXGI_SWAP_CHAIN_FLAG(0), 2u32, false),
                            Err(e) => {
                                let _ = DestroyWindow(hwnd);
                                return Err(format!("CreateSwapChainForComposition: {e}"));
                            }
                        }
                    }
                };
            let dcomp: IDCompositionDevice = match DCompositionCreateDevice(&dxgi_dev) {
                Ok(d) => d,
                Err(e) => {
                    let _ = DestroyWindow(hwnd);
                    return Err(format!("DCompositionCreateDevice: {e}"));
                }
            };
            let target = match dcomp.CreateTargetForHwnd(hwnd, true) {
                Ok(t) => t,
                Err(e) => {
                    let _ = DestroyWindow(hwnd);
                    return Err(format!("CreateTargetForHwnd: {e}"));
                }
            };
            let visual = match dcomp.CreateVisual() {
                Ok(v) => v,
                Err(e) => {
                    let _ = DestroyWindow(hwnd);
                    return Err(format!("CreateVisual: {e}"));
                }
            };
            if let Err(e) = visual
                .SetContent(&swap_chain)
                .and_then(|()| target.SetRoot(&visual))
                .and_then(|()| dcomp.Commit())
            {
                let _ = DestroyWindow(hwnd);
                return Err(format!("DirectComposition bind/commit: {e}"));
            }

            let mut host = Self {
                hwnd,
                device,
                ctx,
                ctx1,
                dcomp,
                _target: target,
                _visual: visual,
                swap_chain,
                swap_flags,
                buffer_count,
                supports_dirty_present,
                back_tex: None,
                rtv: None,
                visible: false,
                exclude_capture: false,
                canvas: DirtyRect { x: 0, y: 0, w: 2, h: 2 },
                swap_w: 2,
                swap_h: 2,
                full_present_remaining: buffer_count as u8,
                prev_frame_dirty: Vec::with_capacity(8),
                scratch_bgra: Vec::new(),
            };
            host.rebuild_backbuffer()?;
            Ok(host)
        }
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
    }

    pub(super) fn set_exclude_capture(&mut self, exclude: bool) -> windows::core::Result<()> {
        if self.exclude_capture == exclude {
            return Ok(());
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

    /// Synchronizes all visible gameplay overlays into the single DirectComposition swapchain.
    /// Returns `Ok(true)` if the HWND transitioned from hidden -> visible (caller should signal Z-sync),
    /// or `Err(device_lost)` if the GPU device was removed/reset and should be rebuilt.
    pub(super) fn sync_and_present(
        &mut self,
        layers: &HashMap<OverlayId, LayerState>,
        changed_screen_rects: &[DirtyRect],
        force_full: bool,
    ) -> Result<bool, bool> {
        let mut visible_rects = Vec::with_capacity(GAMEPLAY_Z_ORDER.len());
        for id in GAMEPLAY_Z_ORDER {
            if let Some(r) = layers.get(&id).and_then(LayerState::screen_rect) {
                visible_rects.push(r);
            }
        }
        let Some(target_canvas) = resolve_canvas_bounds(&visible_rects) else {
            self.hide();
            return Ok(false);
        };

        let bounds_changed = !self.visible || self.canvas != target_canvas;
        if bounds_changed {
            self.canvas = target_canvas;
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

        // If nothing changed and the window is already visible & primed, do ZERO GPU/DWM work!
        // `self.prev_frame_dirty` stays preserved until the next actual change arrives, keeping the
        // 2-buffer FLIP_SEQUENTIAL invariant exact with 0 Hz idle presents.
        let needs_present = bounds_changed
            || force_full
            || !cur_local_dirty.is_empty()
            || self.full_present_remaining > 0;
        if !needs_present {
            return Ok(false);
        }

        let do_full_frame = !self.supports_dirty_present
            || self.full_present_remaining > 0
            || bounds_changed
            || force_full;

        if do_full_frame {
            // Prime all FLIP_SEQUENTIAL buffers on initial show/resize/force_full so subsequent
            // Present1 dirty-rect updates start from two identical, clean buffers.
            let passes = if !self.supports_dirty_present {
                self.full_present_remaining = 0;
                1
            } else if bounds_changed || force_full {
                self.full_present_remaining = self.buffer_count as u8;
                self.buffer_count
            } else {
                1
            };
            for _ in 0..passes {
                self.draw_full_frame(layers, target_canvas)?;
                self.present_full()?;
                self.full_present_remaining = self.full_present_remaining.saturating_sub(1);
            }
            self.prev_frame_dirty.clear();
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
                self.draw_full_frame(layers, target_canvas)?;
                self.present_full()?;
                // After full present on FLIP_SEQUENTIAL, the new backbuffer is the previous frontbuffer,
                // which only differs from the new state in `cur_local_dirty`.
                self.prev_frame_dirty = cur_local_dirty;
            } else {
                self.draw_dirty_rects(layers, target_canvas, &draw_rects)?;
                self.present_dirty(&draw_rects)?;
                self.prev_frame_dirty = cur_local_dirty;
            }
        }

        let mut became_visible = false;
        if !self.visible {
            unsafe {
                let _ = ShowWindow(self.hwnd, SW_SHOWNOACTIVATE);
                let _ = SetWindowPos(
                    self.hwnd,
                    HWND_TOPMOST,
                    target_canvas.x,
                    target_canvas.y,
                    target_canvas.w,
                    target_canvas.h,
                    SWP_NOACTIVATE | SWP_SHOWWINDOW,
                );
                let _ = self.dcomp.Commit();
            }
            self.visible = true;
            became_visible = true;
        } else if bounds_changed {
            unsafe {
                let _ = SetWindowPos(
                    self.hwnd,
                    HWND::default(),
                    target_canvas.x,
                    target_canvas.y,
                    target_canvas.w,
                    target_canvas.h,
                    SWP_NOZORDER | SWP_NOACTIVATE,
                );
                let _ = self.dcomp.Commit();
            }
        }
        Ok(became_visible)
    }

    fn draw_full_frame(
        &mut self,
        layers: &HashMap<OverlayId, LayerState>,
        canvas: DirtyRect,
    ) -> Result<(), bool> {
        let Some(rtv) = self.rtv.as_ref() else {
            return Err(self.is_device_lost());
        };
        unsafe {
            self.ctx.ClearRenderTargetView(rtv, &[0.0, 0.0, 0.0, 0.0]);
        }
        let mut rects = Vec::with_capacity(GAMEPLAY_Z_ORDER.len());
        for id in GAMEPLAY_Z_ORDER {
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
        self.upload_composited_rects(layers, canvas, &merged, false)
    }

    fn draw_dirty_rects(
        &mut self,
        layers: &HashMap<OverlayId, LayerState>,
        canvas: DirtyRect,
        dirty_rects: &[DirtyRect],
    ) -> Result<(), bool> {
        self.upload_composited_rects(layers, canvas, dirty_rects, true)
    }

    fn upload_composited_rects(
        &mut self,
        layers: &HashMap<OverlayId, LayerState>,
        canvas: DirtyRect,
        dirty_rects: &[DirtyRect],
        clear_empty_rects: bool,
    ) -> Result<(), bool> {
        let Some(back) = self.back_tex.clone() else {
            return Err(self.is_device_lost());
        };
        for &dr in dirty_rects {
            if !dr.is_valid() {
                continue;
            }
            // Collect all visible layers whose canvas-local rect intersects `dr` in Z-order.
            let mut hitting: [Option<(i32, i32, u8, &Pixmap)>; 9] = [None; 9];
            let mut hit_count = 0usize;
            for id in GAMEPLAY_Z_ORDER {
                if let Some(ls) = layers.get(&id) {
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
                    } else {
                        let needed = (dr.w as usize) * (dr.h as usize);
                        self.scratch_bgra.clear();
                        self.scratch_bgra.resize(needed, 0);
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
                }
                continue;
            }

            let needed = (dr.w as usize) * (dr.h as usize);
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
        Ok(())
    }

    fn present_full(&mut self) -> Result<(), bool> {
        let hr = unsafe { self.swap_chain.Present(0, DXGI_PRESENT(0)) };
        if hr.is_err() {
            let lost = matches!(hr, DXGI_ERROR_DEVICE_REMOVED | DXGI_ERROR_DEVICE_RESET)
                || self.is_device_lost();
            return Err(lost);
        }
        Ok(())
    }

    fn present_dirty(&mut self, dirty_rects: &[DirtyRect]) -> Result<(), bool> {
        let mut win_rects: Vec<RECT> = dirty_rects
            .iter()
            .map(|r| RECT {
                left: r.x,
                top: r.y,
                right: r.right(),
                bottom: r.bottom(),
            })
            .collect();
        let params = DXGI_PRESENT_PARAMETERS {
            DirtyRectsCount: win_rects.len() as u32,
            pDirtyRects: win_rects.as_mut_ptr(),
            pScrollRect: std::ptr::null_mut(),
            pScrollOffset: std::ptr::null_mut(),
        };
        let hr = unsafe { self.swap_chain.Present1(0, DXGI_PRESENT(0), &params) };
        if hr.is_err() {
            if matches!(hr, DXGI_ERROR_DEVICE_REMOVED | DXGI_ERROR_DEVICE_RESET)
                || self.is_device_lost()
            {
                return Err(true);
            }
            // If Present1 fails for a non-device-lost reason, fall back cleanly to full Present!
            self.supports_dirty_present = false;
            return self.present_full();
        }
        Ok(())
    }
}

impl Drop for UnifiedDCompHost {
    fn drop(&mut self) {
        unsafe {
            let _ = ShowWindow(self.hwnd, SW_HIDE);
            let _ = DestroyWindow(self.hwnd);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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
    fn resolve_canvas_bounds_snaps_to_monitor_and_rejects_empty() {
        assert_eq!(resolve_canvas_bounds(&[]), None);
        let r = resolve_canvas_bounds(&[DirtyRect { x: 40, y: 40, w: 200, h: 120 }])
            .expect("primary monitor canvas");
        assert!(r.w >= 200 && r.h >= 120);
        assert!(r.x <= 40 && r.y <= 40 && r.right() >= 240 && r.bottom() >= 160);
    }

    #[test]
    fn unified_dcomp_host_lifecycle_dirty_present_clear_and_hide() {
        let Ok(mut host) = UnifiedDCompHost::create() else {
            // Headless / software VM without D3D11 hardware device: skip cleanly.
            return;
        };
        let mut layers: HashMap<OverlayId, LayerState> = HashMap::new();
        let map_pm = solid_premul_pixmap(220, 220, 30, 40, 80, 220);
        let pablo_pm = solid_premul_pixmap(260, 90, 20, 24, 34, 230);
        let perks_pm = solid_premul_pixmap(240, 320, 50, 20, 90, 200);

        // 1. Initial show with Map + Pablo (primes both FLIP_SEQUENTIAL buffers)
        layers.insert(
            OverlayId::Map,
            LayerState {
                visible: true,
                x: 20,
                y: 20,
                w: 220,
                h: 220,
                opacity: 255,
                pixmap: Some(map_pm),
                ..Default::default()
            },
        );
        layers.insert(
            OverlayId::ChaseTimer,
            LayerState {
                visible: true,
                x: 400,
                y: 20,
                w: 260,
                h: 90,
                opacity: 255,
                pixmap: Some(pablo_pm),
                ..Default::default()
            },
        );
        let became_vis = host
            .sync_and_present(
                &layers,
                &[
                    DirtyRect { x: 20, y: 20, w: 220, h: 220 },
                    DirtyRect { x: 400, y: 20, w: 260, h: 90 },
                ],
                false,
            )
            .expect("initial unified DComp present");
        assert!(became_vis);
        assert!(host.is_visible());

        // 2. Idle tick (zero dirty rects) -> no-op present
        assert!(!host.sync_and_present(&layers, &[], false).expect("idle no-op"));

        // 3. Teammate Perks appears (3rd widget in the SAME single DComp plane -> dirty Present1)
        layers.insert(
            OverlayId::TeammatePerks,
            LayerState {
                visible: true,
                x: 20,
                y: 360,
                w: 240,
                h: 320,
                opacity: 220,
                pixmap: Some(perks_pm),
                ..Default::default()
            },
        );
        assert!(!host
            .sync_and_present(
                &layers,
                &[DirtyRect { x: 20, y: 360, w: 240, h: 320 }],
                false,
            )
            .expect("3rd overlay dirty present"));

        // 4. Pablo ticks (single-layer exact swizzle dirty Present1) + Perks hides (ClearView!)
        let pablo_pm2 = solid_premul_pixmap(260, 90, 22, 28, 40, 235);
        layers.get_mut(&OverlayId::ChaseTimer).unwrap().pixmap = Some(pablo_pm2);
        layers.get_mut(&OverlayId::TeammatePerks).unwrap().visible = false;
        layers.get_mut(&OverlayId::TeammatePerks).unwrap().pixmap = None;
        assert!(!host
            .sync_and_present(
                &layers,
                &[
                    DirtyRect { x: 400, y: 20, w: 260, h: 90 },
                    DirtyRect { x: 20, y: 360, w: 240, h: 320 },
                ],
                false,
            )
            .expect("dirty update + ClearView"));

        // 5. Capture exclusion toggle + hide VRAM reclaim
        let _ = host.set_exclude_capture(true);
        let _ = host.set_exclude_capture(false);
        host.hide();
        assert!(!host.is_visible());
        assert_eq!((host.swap_w, host.swap_h), (2, 2));
    }
}
