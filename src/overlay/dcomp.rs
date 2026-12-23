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
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, OnceLock};

use tiny_skia::Pixmap;
use windows::core::{Interface, PCSTR, PCWSTR};
use windows::Win32::Foundation::{
    COLORREF, E_NOTIMPL, HINSTANCE, HWND, LPARAM, LRESULT, POINT, RECT, WPARAM,
};
use windows::Win32::Graphics::Direct3D::{
    D3D_DRIVER_TYPE_HARDWARE, D3D_DRIVER_TYPE_UNKNOWN, D3D_FEATURE_LEVEL_10_0,
    D3D_FEATURE_LEVEL_10_1, D3D_FEATURE_LEVEL_11_0,
};
use windows::Win32::Graphics::Direct3D11::{
    D3D11CreateDevice, ID3D11Device, ID3D11DeviceContext, ID3D11DeviceContext1,
    ID3D11RenderTargetView, ID3D11Texture2D, D3D11_BOX, D3D11_CREATE_DEVICE_BGRA_SUPPORT,
    D3D11_FEATURE_D3D11_OPTIONS, D3D11_FEATURE_DATA_D3D11_OPTIONS, D3D11_SDK_VERSION,
};
use windows::Win32::Graphics::DirectComposition::{
    DCompositionCreateDevice, IDCompositionDevice, IDCompositionTarget, IDCompositionVisual,
};
use windows::Win32::Graphics::Dxgi::Common::{
    DXGI_ALPHA_MODE_PREMULTIPLIED, DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_SAMPLE_DESC,
};
use windows::Win32::Graphics::Dxgi::{
    CreateDXGIFactory1, IDXGIAdapter, IDXGIAdapter1, IDXGIDevice, IDXGIDevice1, IDXGIFactory1,
    IDXGIFactory2, IDXGISwapChain1, DXGI_ERROR_DEVICE_REMOVED, DXGI_ERROR_DEVICE_RESET,
    DXGI_PRESENT, DXGI_PRESENT_PARAMETERS, DXGI_SCALING_STRETCH, DXGI_SWAP_CHAIN_DESC1,
    DXGI_SWAP_CHAIN_FLAG, DXGI_SWAP_EFFECT_FLIP_DISCARD, DXGI_SWAP_EFFECT_FLIP_SEQUENTIAL,
    DXGI_USAGE_RENDER_TARGET_OUTPUT,
};
use windows::Win32::Graphics::Gdi::{
    GetMonitorInfoW, MonitorFromPoint, HMONITOR, MONITORINFO, MONITOR_DEFAULTTONEAREST,
};
use windows::Win32::System::LibraryLoader::{GetModuleHandleW, GetProcAddress};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, RegisterClassW, SetLayeredWindowAttributes,
    SetWindowDisplayAffinity, SetWindowPos, ShowWindow, HTTRANSPARENT, HWND_TOPMOST, LWA_ALPHA,
    SWP_NOACTIVATE, SWP_NOZORDER, SWP_SHOWWINDOW, SW_HIDE, SW_SHOWNOACTIVATE,
    WDA_EXCLUDEFROMCAPTURE, WDA_NONE, WM_DISPLAYCHANGE, WM_DPICHANGED, WM_ERASEBKGND,
    WM_NCHITTEST, WNDCLASSW, WS_EX_LAYERED, WS_EX_NOACTIVATE, WS_EX_NOREDIRECTIONBITMAP,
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
pub(super) fn windows_build_number() -> u32 {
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

#[inline]
fn luid_key(luid: windows::Win32::Foundation::LUID) -> i64 {
    ((luid.HighPart as i64) << 32) | (luid.LowPart as i64 & 0xFFFF_FFFF)
}

/// Finds the DXGI adapter that physically drives `target_mon` so on Optimus / AMD Hybrid laptops
/// and multi-GPU desktops the DirectComposition swapchain lives on the exact GPU scanning out the
/// gaming monitor (mandatory for hardware MPO and zero cross-adapter PCIe copies!).
fn find_adapter_for_monitor(target_mon: HMONITOR) -> Option<(IDXGIAdapter1, i64)> {
    if target_mon.is_invalid() {
        return None;
    }
    unsafe {
        let factory: IDXGIFactory1 = CreateDXGIFactory1().ok()?;
        let mut ai = 0u32;
        while let Ok(adapter) = factory.EnumAdapters1(ai) {
            ai += 1;
            let mut oi = 0u32;
            while let Ok(output) = adapter.EnumOutputs(oi) {
                oi += 1;
                if let Ok(desc) = output.GetDesc() {
                    if desc.Monitor == target_mon {
                        let key = adapter.GetDesc1().map_or(0, |d| luid_key(d.AdapterLuid));
                        return Some((adapter, key));
                    }
                }
            }
        }
        None
    }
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
/// layers. Even if an overlay slightly overhangs a monitor edge (e.g. `x = -4` or `bottom = 1084`),
/// its center still resolves to the monitor rect so the swapchain NEVER resizes mid-match!
pub(super) fn plan_monitor_canvas(
    layers: &HashMap<OverlayId, LayerState>,
    preferred_mon: isize,
) -> Option<MonitorCanvasPlan> {
    let mut entries: Vec<(OverlayId, isize, DirtyRect)> = Vec::with_capacity(GAMEPLAY_Z_ORDER.len());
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
        }
    }
    let (primary_raw, primary_rect, overflow_ids) =
        partition_monitor_overlays(&entries, preferred_mon)?;
    let dcomp_ids: Vec<OverlayId> = entries
        .iter()
        .filter(|&&(_, mon, _)| mon == primary_raw)
        .map(|&(id, _, _)| id)
        .collect();
    Some(MonitorCanvasPlan {
        monitor: HMONITOR(primary_raw as *mut _),
        rect: primary_rect,
        dcomp_ids,
        overflow_ids,
    })
}

static DCOMP_CLASS_REGISTERED: OnceLock<()> = OnceLock::new();
static DCOMP_DISPLAY_CHANGED: AtomicBool = AtomicBool::new(false);

pub(super) fn take_display_changed() -> bool {
    DCOMP_DISPLAY_CHANGED.swap(false, Ordering::AcqRel)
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
        WM_DPICHANGED => return LRESULT(0),
        WM_DISPLAYCHANGE => {
            DCOMP_DISPLAY_CHANGED.store(true, Ordering::Release);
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
    /// Number of full-frame `Present(0, 0)` passes still needed to prime alternating
    /// `FLIP_SEQUENTIAL` buffers (never blocks by double-presenting in the same frame!).
    full_present_remaining: u8,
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
            let mut created = false;
            if let Some((mon_adapter, _)) = target_mon.and_then(find_adapter_for_monitor) {
                if let Ok(base_adapter) = mon_adapter.cast::<IDXGIAdapter>() {
                    if D3D11CreateDevice(
                        Some(&base_adapter),
                        D3D_DRIVER_TYPE_UNKNOWN,
                        None,
                        D3D11_CREATE_DEVICE_BGRA_SUPPORT,
                        Some(&feature_levels),
                        D3D11_SDK_VERSION,
                        Some(&mut device),
                        None,
                        Some(&mut ctx),
                    )
                    .is_ok()
                    {
                        created = true;
                    }
                }
            }
            if !created {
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
            }
            let (Some(device), Some(ctx)) = (device, ctx) else {
                let _ = DestroyWindow(hwnd);
                return Err("null D3D11 device/context".into());
            };
            let ctx1 = ctx.cast::<ID3D11DeviceContext1>().ok();
            // Explicitly query D3D11.1 `ClearView` hardware support so older Intel/AMD/FL10 drivers
            // that expose `ID3D11DeviceContext1` without ClearView never leave stale ghost pixels!
            let mut d3d11_opts = D3D11_FEATURE_DATA_D3D11_OPTIONS::default();
            let supports_clear_view = ctx1.is_some()
                && device
                    .CheckFeatureSupport(
                        D3D11_FEATURE_D3D11_OPTIONS,
                        (&mut d3d11_opts as *mut D3D11_FEATURE_DATA_D3D11_OPTIONS).cast(),
                        std::mem::size_of::<D3D11_FEATURE_DATA_D3D11_OPTIONS>() as u32,
                    )
                    .is_ok()
                && d3d11_opts.ClearView.as_bool();
            let dxgi_dev: IDXGIDevice = match device.cast() {
                Ok(d) => d,
                Err(e) => {
                    let _ = DestroyWindow(hwnd);
                    return Err(format!("IDXGIDevice: {e}"));
                }
            };
            // Keep max frame latency at 1 so overlays never build a >1-frame DWM queue, while
            // intentionally avoiding lowered GPU priority (`-7`), which causes 2-buffer
            // FLIP_SEQUENTIAL spin-waits under HAGS when DBD saturates the GPU at 99%!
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
            let adapter_luid = adapter.GetDesc().map_or(0, |d| luid_key(d.AdapterLuid));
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
                supports_clear_view,
                adapter_luid,
                last_monitor: target_mon.map_or(0, |m| m.0 as isize),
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

    pub(super) fn matches_monitor_adapter(&mut self, mon: HMONITOR) -> bool {
        let raw = mon.0 as isize;
        if raw == 0 || (self.last_monitor == raw && self.adapter_luid != 0) {
            return true;
        }
        let ok = match find_adapter_for_monitor(mon) {
            Some((_, luid)) if luid != 0 && self.adapter_luid != 0 => luid == self.adapter_luid,
            _ => true,
        };
        if ok {
            self.last_monitor = raw;
        }
        ok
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

        // If nothing changed and the window is already visible, do ZERO GPU/DWM work!
        // Both `full_present_remaining` (for buffer 1 priming) and `prev_frame_dirty` stay
        // preserved until the next real change arrives (0 Hz idle presents, zero VBlank stalls!).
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
            self.present_full()?;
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
                self.present_full()?;
                // After full present on FLIP_SEQUENTIAL, the new backbuffer is the previous frontbuffer,
                // which only differs from the new state in `cur_local_dirty`.
                self.prev_frame_dirty = cur_local_dirty;
            } else {
                self.draw_dirty_rects(layers, target_canvas, dcomp_ids, &draw_rects)?;
                if self.try_present_dirty(&draw_rects)? {
                    self.prev_frame_dirty = cur_local_dirty;
                } else {
                    // Present1 rejected dirty rects (non-device-lost): redraw a clean full frame
                    // before Present(0, 0) so we NEVER show stale/partially-drawn backbuffer pixels!
                    self.supports_dirty_present = false;
                    self.draw_full_frame(layers, target_canvas, dcomp_ids)?;
                    self.present_full()?;
                    self.full_present_remaining = 0;
                    self.prev_frame_dirty.clear();
                }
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
                // Re-apply WDA_EXCLUDEFROMCAPTURE after hidden->visible DComp commit so Windows 10
                // (2004-22H2) never drops affinity on restored WS_EX_NOREDIRECTIONBITMAP targets!
                // If re-apply fails, clear `self.exclude_capture` so OpticalHost never self-captures.
                if self.exclude_capture
                    && SetWindowDisplayAffinity(self.hwnd, WDA_EXCLUDEFROMCAPTURE).is_err()
                {
                    self.exclude_capture = false;
                }
            }
            self.visible = true;
            became_visible = true;
        } else if bounds_changed || force_full {
            unsafe {
                if bounds_changed {
                    let _ = SetWindowPos(
                        self.hwnd,
                        HWND::default(),
                        target_canvas.x,
                        target_canvas.y,
                        target_canvas.w,
                        target_canvas.h,
                        SWP_NOZORDER | SWP_NOACTIVATE,
                    );
                }
                let _ = self.dcomp.Commit();
                if self.exclude_capture
                    && SetWindowDisplayAffinity(self.hwnd, WDA_EXCLUDEFROMCAPTURE).is_err()
                {
                    self.exclude_capture = false;
                }
            }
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

    fn present_full(&mut self) -> Result<(), bool> {
        let present_start = crate::perf_diag::start();
        let hr = unsafe { self.swap_chain.Present(0, DXGI_PRESENT(0)) };
        crate::perf_diag::record(crate::perf_diag::PerfMetric::Present, present_start);
        if hr.is_err() {
            let lost = matches!(hr, DXGI_ERROR_DEVICE_REMOVED | DXGI_ERROR_DEVICE_RESET)
                || self.is_device_lost();
            return Err(lost);
        }
        Ok(())
    }

    /// Attempts `Present1` with dirty rects.
    /// Returns `Ok(true)` on success, `Ok(false)` if `Present1` rejected dirty rects for a
    /// non-device-lost reason (caller must redraw full frame before `present_full()`), or
    /// `Err(true)` on device loss.
    fn try_present_dirty(&mut self, dirty_rects: &[DirtyRect]) -> Result<bool, bool> {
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
        let present_start = crate::perf_diag::start();
        let hr = unsafe { self.swap_chain.Present1(0, DXGI_PRESENT(0), &params) };
        crate::perf_diag::record(crate::perf_diag::PerfMetric::Present, present_start);
        if hr.is_err() {
            if matches!(hr, DXGI_ERROR_DEVICE_REMOVED | DXGI_ERROR_DEVICE_RESET)
                || self.is_device_lost()
            {
                return Err(true);
            }
            return Ok(false);
        }
        Ok(true)
    }
}

impl Drop for UnifiedDCompHost {
    fn drop(&mut self) {
        self.rtv = None;
        self.back_tex = None;
        unsafe {
            let _ = self._visual.SetContent(None);
            let _ = self._target.SetRoot(None);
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
        host.hide();
    }
}
