//! 100% Native Rust GPU Optical Liquid Glass renderer:
//! Direct3D 11 + DirectComposition (premultiplied-alpha flip-model swapchain)
//! + Zero-Copy Windows.Graphics.Capture (window & monitor) + Desktop Wallpaper GPU fallback.
//!
//! Runs completely in-process with ~1-frame (4-8 ms at 144/240 Hz) latency, native resolution,
//! 0% idle CPU, ~15 MB RAM, and zero Electron/Chromium runtime overhead.

use crate::desktop_wallpaper::Wallpaper;
use crate::glass_scene::{is_menu_source, register_optical_wake, Source, SourceKind, Surface};
use crate::overlay::gpu::{
    adapter_matches_monitor, create_dcomp_overlay_hwnd, present_dirty, present_full, present_test,
    reapply_exclude_capture_if_active, DCompCore, PresentOutcome, MAX_DCOMP_CANVAS_DIM,
};
use std::collections::BTreeMap;
use std::sync::atomic::{AtomicBool, AtomicIsize, Ordering};
use std::sync::{Arc, OnceLock};
use std::time::{Duration, Instant};
use windows::core::{s, Interface, PCSTR, PCWSTR};
use windows::Foundation::{EventRegistrationToken, TimeSpan, TypedEventHandler};
use windows::Graphics::Capture::{
    Direct3D11CaptureFrame, Direct3D11CaptureFramePool, GraphicsCaptureItem,
    GraphicsCaptureSession,
};
use windows::Graphics::DirectX::Direct3D11::IDirect3DDevice;
use windows::Graphics::DirectX::DirectXPixelFormat;
use windows::Graphics::SizeInt32;
use windows::Win32::Foundation::{
    CloseHandle, HANDLE, HWND, LPARAM, LRESULT, POINT, RECT, WPARAM,
};
use windows::Win32::Graphics::Direct3D::Fxc::{D3DCompile, D3DCOMPILE_OPTIMIZATION_LEVEL3};
use windows::Win32::Graphics::Direct3D::{
    ID3DBlob, D3D_PRIMITIVE_TOPOLOGY_TRIANGLELIST, D3D_PRIMITIVE_TOPOLOGY_TRIANGLESTRIP,
};
use windows::Win32::Graphics::Direct3D11::{
    ID3D11BlendState, ID3D11Buffer, ID3D11DepthStencilState, ID3D11Device, ID3D11DeviceContext,
    ID3D11DeviceContext1, ID3D11InputLayout, ID3D11PixelShader, ID3D11RasterizerState,
    ID3D11RenderTargetView, ID3D11SamplerState, ID3D11ShaderResourceView, ID3D11Texture2D,
    ID3D11VertexShader, D3D11_BIND_CONSTANT_BUFFER, D3D11_BIND_RENDER_TARGET,
    D3D11_BIND_SHADER_RESOURCE, D3D11_BIND_VERTEX_BUFFER, D3D11_BLEND_DESC,
    D3D11_BLEND_INV_SRC_ALPHA, D3D11_BLEND_ONE, D3D11_BLEND_OP_ADD, D3D11_BOX, D3D11_BUFFER_DESC,
    D3D11_COLOR_WRITE_ENABLE_ALL, D3D11_CPU_ACCESS_WRITE, D3D11_CULL_NONE,
    D3D11_DEPTH_STENCIL_DESC, D3D11_FILL_SOLID, D3D11_FILTER_MIN_MAG_MIP_LINEAR,
    D3D11_INPUT_ELEMENT_DESC, D3D11_INPUT_PER_INSTANCE_DATA, D3D11_MAPPED_SUBRESOURCE,
    D3D11_MAP_WRITE_DISCARD, D3D11_RASTERIZER_DESC, D3D11_RENDER_TARGET_BLEND_DESC,
    D3D11_SAMPLER_DESC, D3D11_SUBRESOURCE_DATA, D3D11_TEXTURE2D_DESC, D3D11_TEXTURE_ADDRESS_CLAMP,
    D3D11_USAGE_DEFAULT, D3D11_USAGE_DYNAMIC, D3D11_VIEWPORT,
};
use windows::Win32::Graphics::DirectComposition::{
    IDCompositionDevice, IDCompositionTarget, IDCompositionVisual,
};
use windows::Win32::Graphics::Dwm::{DwmGetWindowAttribute, DWMWA_EXTENDED_FRAME_BOUNDS};
use windows::Win32::Graphics::Dxgi::Common::{
    DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_FORMAT_R32G32B32A32_FLOAT, DXGI_SAMPLE_DESC,
};
use windows::Win32::Graphics::Dxgi::{IDXGISwapChain1, DXGI_SWAP_CHAIN_FLAG};
use windows::Win32::Graphics::Gdi::{
    ClientToScreen, MonitorFromPoint, HMONITOR, MONITOR_DEFAULTTONEAREST,
};
use windows::Win32::System::Threading::{CreateEventW, SetEvent};
use windows::Win32::System::WinRT::Direct3D11::{
    CreateDirect3D11DeviceFromDXGIDevice, IDirect3DDxgiInterfaceAccess,
};
use windows::Win32::System::WinRT::Graphics::Capture::IGraphicsCaptureItemInterop;
use windows::Win32::System::WinRT::{RoInitialize, RoUninitialize, RO_INIT_MULTITHREADED};
use windows::Win32::UI::HiDpi::GetDpiForWindow;
use windows::Win32::UI::WindowsAndMessaging::{
    DefWindowProcW, DestroyWindow, DispatchMessageW, GetClientRect, GetCursorPos, GetWindowRect,
    IsWindowVisible, MsgWaitForMultipleObjectsEx, PeekMessageW, SetWindowDisplayAffinity,
    SetWindowPos, ShowWindow, TranslateMessage, HTTRANSPARENT, MSG, MWMO_INPUTAVAILABLE, PM_REMOVE,
    QS_ALLINPUT, SWP_NOACTIVATE, SWP_NOZORDER, SW_HIDE, SW_SHOWNOACTIVATE, WDA_EXCLUDEFROMCAPTURE,
    WDA_NONE, WM_DISPLAYCHANGE, WM_DPICHANGED, WM_DWMCOMPOSITIONCHANGED, WM_ERASEBKGND,
    WM_NCHITTEST,
};
#[cfg(test)]
use windows::Win32::Foundation::COLORREF;
#[cfg(test)]
use windows::Win32::Graphics::Dxgi::DXGI_SWAP_EFFECT_FLIP_SEQUENTIAL;
#[cfg(test)]
use windows::Win32::UI::WindowsAndMessaging::{SetLayeredWindowAttributes, LWA_ALPHA};

/// Optical glass material parameters (identical semantics to the original WebGL Liquid Glass shader).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct OpticalMaterial {
    pub radius: f32,
    pub bevel_width: f32,
    pub ior: f32,
    pub dispersion: f32,
    pub blur_strength: f32,
    pub specular_intensity: f32,
    pub clarity: f32,
    pub adaptive_contrast: bool,
}

impl Default for OpticalMaterial {
    fn default() -> Self {
        Self {
            radius: 15.0,
            bevel_width: 18.0,
            ior: 1.54,
            dispersion: 0.006,
            blur_strength: 0.78,
            specular_intensity: 0.76,
            clarity: 0.74,
            adaptive_contrast: true,
        }
    }
}

#[derive(Clone, PartialEq, Eq, Debug)]
pub struct NativeScene {
    /// Back-to-front desktop layers (length >= 1). Layer 0 always covers the full overlay span.
    pub layers: Vec<Source>,
    /// Physical monitor bounds `[x, y, w, h]` containing the active overlay surfaces.
    pub monitor: [i32; 4],
    pub surfaces: Vec<Surface>,
    pub excluded: bool,
    pub lowest_overlay: isize,
}

#[repr(C)]
#[derive(Clone, Copy)]
struct CompositeCB {
    dst_rect: [f32; 4], // normalized [x0, y0, w, h] top-down inside composite target
    src_uv: [f32; 4],   // normalized [u0, v0, du, dv] sub-rect inside layerTex
    flags: [f32; 4],    // x: forceOpaque (1.0 = force A=1, 0.0 = smoked acrylic menu window)
}

#[repr(C)]
#[derive(Clone, Copy)]
struct KawaseCB {
    crop: [f32; 4],
    step_uv: [f32; 2],
    up: u32,
    _pad: u32,
}

#[repr(C)]
#[derive(Clone, Copy)]
struct LensCB {
    source_uv: [f32; 4],
    blur_box: [f32; 4],
    viewport: [f32; 2],
    _pad: [f32; 2],
}

#[repr(C)]
#[derive(Clone, Copy)]
struct SurfaceInstance {
    rect: [f32; 4],
    shape: [f32; 4],
    material: [f32; 4],
}


mod renderer;
mod shaders;
mod wgc;
#[cfg(test)]
mod tests;

pub use renderer::NativeOpticalRenderer;

struct ComGuard(bool);
impl ComGuard {
    fn init_mta() -> Self {
        crate::vision::ensure_process_mta();
        let ok = unsafe { RoInitialize(RO_INIT_MULTITHREADED) }.is_ok();
        Self(ok)
    }
}
impl Drop for ComGuard {
    fn drop(&mut self) {
        if self.0 {
            unsafe { RoUninitialize() };
        }
    }
}

pub struct WakeEvent(HANDLE);
unsafe impl Send for WakeEvent {}
unsafe impl Sync for WakeEvent {}
impl WakeEvent {
    fn create() -> Result<Self, String> {
        let h = unsafe { CreateEventW(None, false, false, PCWSTR::null()) }
            .map_err(|e| format!("CreateEventW: {e}"))?;
        Ok(Self(h))
    }
    pub fn signal(&self) {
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

static OPTICAL_DISPLAY_CHANGED: AtomicBool = AtomicBool::new(false);

unsafe extern "system" fn optical_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match msg {
        WM_NCHITTEST => LRESULT(HTTRANSPARENT as isize),
        WM_ERASEBKGND => LRESULT(1),
        // All optical plane coordinates are physical desktop pixels under Per-Monitor V2;
        // never let Windows auto-resize/reposition the DComp HWND on heterogeneous-DPI monitors,
        // while still waking the optical thread to reconcile display geometry immediately.
        WM_DPICHANGED => {
            OPTICAL_DISPLAY_CHANGED.store(true, Ordering::Release);
            mark_scene_dirty();
            LRESULT(0)
        }
        WM_DISPLAYCHANGE | WM_DWMCOMPOSITIONCHANGED => {
            OPTICAL_DISPLAY_CHANGED.store(true, Ordering::Release);
            mark_scene_dirty();
            DefWindowProcW(hwnd, msg, wparam, lparam)
        }
        _ => DefWindowProcW(hwnd, msg, wparam, lparam),
    }
}

static OPTICAL_CLASS_REGISTERED: OnceLock<()> = OnceLock::new();

/// Shared wakeup handle so `OpticalHost::update()` can wake the native render loop immediately
/// without ever racing with `CloseHandle`.
#[derive(Default)]
pub struct NativeWake {
    event: std::sync::Mutex<Option<Arc<WakeEvent>>>,
}

impl NativeWake {
    fn set_event(&self, ev: Option<Arc<WakeEvent>>) {
        if let Ok(mut guard) = self.event.lock() {
            *guard = ev;
        }
    }
    pub fn signal(&self) {
        let ev = self.event.lock().ok().and_then(|g| g.clone());
        if let Some(ev) = ev {
            ev.signal();
        }
    }
}

// Targeted dirty flag set ONLY by our own overlay/menu drag handlers (never by system-wide hooks),
// so gameplay and scrolling frames run with 0 Win32 window-walk overhead on the optical thread.
static SCENE_DIRTY: AtomicBool = AtomicBool::new(false);

pub fn mark_scene_dirty() {
    SCENE_DIRTY.store(true, Ordering::Release);
}

/// Computes the exact `MsgWaitForMultipleObjectsEx` timeout (in ms) for `run_native_loop`.
/// While occluded (`DXGI_STATUS_OCCLUDED`), paces probes strictly off `last_occlusion_probe_at`
/// (~250 ms / 4 Hz) regardless of `last_present_at` (which may be `None` on first-frame occlusion
/// or arbitrarily stale during UAC / Lock Screen / exclusive fullscreen).
pub(super) fn compute_loop_wait_ms(
    pending_present: bool,
    present_occluded: bool,
    stale_wait_active: bool,
    pending_present_interval_ms: u32,
    last_present_at: Option<Instant>,
    last_occlusion_probe_at: Option<Instant>,
    now: Instant,
) -> u32 {
    if !pending_present {
        return 250;
    }
    if present_occluded {
        let target = Duration::from_millis(u64::from(pending_present_interval_ms.max(250)));
        return match last_occlusion_probe_at {
            Some(t) => {
                let rem = target.saturating_sub(now.saturating_duration_since(t));
                let ms = rem.as_micros().saturating_add(999) / 1000;
                (ms as u32).clamp(1, 250)
            }
            None => 250,
        };
    }
    if stale_wait_active {
        return 4;
    }
    let target = Duration::from_millis(u64::from(pending_present_interval_ms));
    let rem = last_present_at
        .map(|t| target.saturating_sub(now.saturating_duration_since(t)))
        .unwrap_or(Duration::ZERO);
    let ms = rem.as_micros().saturating_add(999) / 1000;
    (ms as u32).clamp(1, 250)
}

/// Runs the dedicated native GPU optical loop until `poll_state` returns `enabled == false`.
pub fn run_native_loop(
    handle_out: &AtomicIsize,
    wake_bridge: &NativeWake,
    mut poll_state: impl FnMut(bool) -> (bool, Option<NativeScene>, OpticalMaterial, bool),
    mut on_status: impl FnMut(String),
    mut on_error: impl FnMut(String),
    mut on_uncapturable: impl FnMut(isize, bool),
    mut on_excluded_unsupported: impl FnMut(),
    keep_below_fn: impl Fn(HWND, Option<HWND>),
) {
    let _com = ComGuard::init_mta();
    // Normal thread priority so Liquid Glass NEVER preempts DBD's input/render threads!
    let wake_event = match WakeEvent::create() {
        Ok(e) => Arc::new(e),
        Err(e) => {
            on_error(format!("Liquid Glass · {e}"));
            return;
        }
    };
    wake_bridge.set_event(Some(Arc::clone(&wake_event)));
    register_optical_wake(Some(Arc::clone(&wake_event)));

    let mut renderer: Option<NativeOpticalRenderer> = None;
    let mut consecutive_init_failures = 0u32;

    loop {
        // Pump any queued Win32 messages for our DirectComposition window.
        unsafe {
            let mut msg = MSG::default();
            while PeekMessageW(&mut msg, HWND::default(), 0, 0, PM_REMOVE).as_bool() {
                let _ = TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
        }

        let display_changed = OPTICAL_DISPLAY_CHANGED.swap(false, Ordering::AcqRel);
        let scene_dirty = SCENE_DIRTY.swap(false, Ordering::AcqRel) || display_changed;
        let (enabled, scene, material, state_changed) = poll_state(scene_dirty);
        if !enabled {
            // Clear published HWND before destroying window so other threads never touch a dead handle.
            handle_out.store(0, Ordering::Release);
            drop(renderer.take());
            wake_bridge.set_event(None);
            register_optical_wake(None);
            return;
        }

        let target_mon = scene.as_ref().map(|sc| unsafe {
            MonitorFromPoint(
                POINT {
                    x: sc.monitor[0].saturating_add(sc.monitor[2] / 2),
                    y: sc.monitor[1].saturating_add(sc.monitor[3] / 2),
                },
                MONITOR_DEFAULTTONEAREST,
            )
        });
        if display_changed {
            if let Some(r) = renderer.as_mut() {
                r.invalidate_monitor_cache();
                r.force_dcomp_recommit();
            }
        }
        // Optimus / multi-GPU safety: if the active gaming monitor is scanned out by a different
        // DXGI adapter than the one used at startup/prewarm, migrate the optical D3D11 device so
        // WGC captures and DirectComposition stay zero-copy on the target monitor's exact GPU!
        if let (Some(mon), Some(r)) = (target_mon, renderer.as_mut()) {
            if !r.matches_monitor_adapter(mon) {
                crate::log_step("Liquid Glass: monitor GPU changed, migrating optical D3D11 device");
                handle_out.store(0, Ordering::Release);
                drop(renderer.take());
            }
        }

        if renderer.is_none() {
            match NativeOpticalRenderer::create_for_monitor(target_mon) {
                Ok(r) => {
                    handle_out.store(r.hwnd().0 as isize, Ordering::Release);
                    consecutive_init_failures = 0;
                    crate::log_step("Liquid Glass: нативный D3D11 + DirectComposition готов");
                    renderer = Some(r);
                }
                Err(e) => {
                    consecutive_init_failures += 1;
                    crate::log_step(&format!("Native optical init error: {e}"));
                    if consecutive_init_failures >= 3 {
                        on_error(format!("Liquid Glass · {e}"));
                        wake_bridge.set_event(None);
                        register_optical_wake(None);
                        return;
                    }
                }
            }
        }

        if let Some(r) = renderer.as_mut() {
            let (status_change, miss_hwnd, device_lost) = r.step(
                scene.as_ref(),
                material,
                state_changed || display_changed,
                scene_dirty || state_changed,
                &wake_event,
                &keep_below_fn,
            );
            if let Some(st) = status_change {
                on_status(st);
            }
            if let Some((miss, transient)) = miss_hwnd {
                on_uncapturable(miss, transient);
            }
            if r.excluded_failed {
                r.excluded_failed = false;
                on_excluded_unsupported();
            }
            if device_lost {
                handle_out.store(0, Ordering::Release);
                drop(renderer.take());
                wake_event.signal();
                continue;
            }
        }

        if SCENE_DIRTY.load(Ordering::Acquire) {
            continue;
        }
        // Sleep with 0% CPU until WGC delivers a new GPU frame, OpticalHost pushes a scene change,
        // or a Win32 message arrives (MWMO_INPUTAVAILABLE ensures queued Win32 messages wake immediately!).
        let wait_ms = renderer
            .as_ref()
            .map(|r| {
                compute_loop_wait_ms(
                    r.pending_present,
                    r.present_occluded,
                    r.stale_refresh_wait_since.is_some(),
                    r.pending_present_interval_ms,
                    r.last_present_at,
                    r.last_occlusion_probe_at,
                    Instant::now(),
                )
            })
            .unwrap_or(250);
        let handles = [wake_event.0];
        unsafe {
            let _ = MsgWaitForMultipleObjectsEx(Some(&handles), wait_ms, QS_ALLINPUT, MWMO_INPUTAVAILABLE);
        }
    }
}

