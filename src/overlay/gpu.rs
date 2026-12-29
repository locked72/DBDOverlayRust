//! Shared D3D11 + DXGI + DirectComposition infrastructure used by both the gameplay overlay
//! compositor (`UnifiedDCompHost`) and the Liquid Glass optical plane (`NativeOpticalRenderer`).
//!
//! Centralizing monitor-adapter lookup, `FLIP_SEQUENTIAL` swapchain creation, `ClearView` probing,
//! `WS_EX_NOREDIRECTIONBITMAP` window creation, Windows 10 capture-affinity re-application, and
//! `DXGI_STATUS_OCCLUDED` / device-lost classification eliminates behavioral drift between planes.

use std::sync::OnceLock;

use windows::core::{Interface, HRESULT, PCWSTR};
use windows::Win32::Foundation::{
    COLORREF, DXGI_STATUS_OCCLUDED, HINSTANCE, HWND, LPARAM, LRESULT, LUID, RECT, WPARAM,
};
use windows::Win32::Graphics::Direct3D::{
    D3D_DRIVER_TYPE_HARDWARE, D3D_DRIVER_TYPE_UNKNOWN, D3D_FEATURE_LEVEL_10_0,
    D3D_FEATURE_LEVEL_10_1, D3D_FEATURE_LEVEL_11_0,
};
use windows::Win32::Graphics::Direct3D11::{
    D3D11CreateDevice, ID3D11Device, ID3D11DeviceContext, ID3D11DeviceContext1, ID3D11Multithread,
    D3D11_CREATE_DEVICE_BGRA_SUPPORT, D3D11_FEATURE_D3D11_OPTIONS,
    D3D11_FEATURE_DATA_D3D11_OPTIONS, D3D11_SDK_VERSION,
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
    DXGI_PRESENT, DXGI_PRESENT_PARAMETERS, DXGI_PRESENT_TEST, DXGI_SCALING_STRETCH,
    DXGI_SWAP_CHAIN_DESC1, DXGI_SWAP_CHAIN_FLAG, DXGI_SWAP_EFFECT_FLIP_DISCARD,
    DXGI_SWAP_EFFECT_FLIP_SEQUENTIAL, DXGI_USAGE_RENDER_TARGET_OUTPUT,
};
use windows::Win32::Graphics::Gdi::HMONITOR;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, RegisterClassW, SetLayeredWindowAttributes, SetWindowDisplayAffinity,
    LWA_ALPHA, WDA_EXCLUDEFROMCAPTURE, WNDCLASSW, WS_EX_LAYERED, WS_EX_NOACTIVATE,
    WS_EX_NOREDIRECTIONBITMAP, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_EX_TRANSPARENT, WS_POPUP,
};

/// Maximum single-surface DComp canvas dimension allocated in VRAM (covers up to dual-4K spans).
pub(crate) const MAX_DCOMP_CANVAS_DIM: i32 = 8192;

#[inline]
pub(crate) fn luid_key(luid: LUID) -> i64 {
    ((luid.HighPart as i64) << 32) | (luid.LowPart as i64 & 0xFFFF_FFFF)
}

/// Finds the DXGI adapter physically scanning out `target_mon` (ignoring detached phantom outputs)
/// so on Optimus / AMD Hybrid laptops and multi-GPU desktops DirectComposition swapchains stay on
/// the exact display GPU (mandatory for hardware MPO and zero cross-adapter PCIe copies).
pub(crate) fn find_adapter_for_monitor(target_mon: HMONITOR) -> Option<(IDXGIAdapter1, i64)> {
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
                    if desc.AttachedToDesktop.as_bool() && desc.Monitor == target_mon {
                        let key = adapter.GetDesc1().map_or(0, |d| luid_key(d.AdapterLuid));
                        return Some((adapter, key));
                    }
                }
            }
        }
        None
    }
}

/// Returns `true` when `adapter_luid` already drives `mon` (or monitor/LUID cannot be resolved),
/// caching the verified `HMONITOR` in `last_monitor` until invalidated on `WM_DISPLAYCHANGE`.
pub(crate) fn adapter_matches_monitor(
    adapter_luid: i64,
    last_monitor: &mut isize,
    mon: HMONITOR,
) -> bool {
    let raw = mon.0 as isize;
    if raw == 0 || (*last_monitor == raw && adapter_luid != 0) {
        return true;
    }
    let ok = match find_adapter_for_monitor(mon) {
        Some((_, luid)) if luid != 0 && adapter_luid != 0 => luid == adapter_luid,
        _ => true,
    };
    if ok {
        *last_monitor = raw;
    }
    ok
}

/// Creates a click-through topmost `WS_EX_NOREDIRECTIONBITMAP` HWND for DirectComposition.
/// Keeps `WS_EX_LAYERED | WS_EX_TRANSPARENT` + `SetLayeredWindowAttributes(255)` so kernel
/// cross-process click-through works cleanly with full DirectComposition premultiplied alpha.
pub(crate) fn create_dcomp_overlay_hwnd(
    class_name_nul: &str,
    class_registered: &OnceLock<()>,
    wnd_proc: unsafe extern "system" fn(HWND, u32, WPARAM, LPARAM) -> LRESULT,
    init_w: i32,
    init_h: i32,
) -> Result<HWND, String> {
    unsafe {
        let hinst: HINSTANCE = GetModuleHandleW(None).unwrap_or_default().into();
        let class_w: Vec<u16> = class_name_nul.encode_utf16().collect();
        class_registered.get_or_init(|| {
            let wc = WNDCLASSW {
                lpfnWndProc: Some(wnd_proc),
                hInstance: hinst,
                lpszClassName: PCWSTR(class_w.as_ptr()),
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
            PCWSTR(class_w.as_ptr()),
            PCWSTR(class_w.as_ptr()),
            WS_POPUP,
            0,
            0,
            init_w.max(1),
            init_h.max(1),
            None,
            None,
            hinst,
            None,
        )
        .map_err(|e| format!("CreateWindowExW dcomp: {e}"))?;
        let _ = SetLayeredWindowAttributes(hwnd, COLORREF(0), 255, LWA_ALPHA);
        Ok(hwnd)
    }
}

/// Re-applies `WDA_EXCLUDEFROMCAPTURE` after hidden->visible transitions or DComp commits so
/// Windows 10 (2004–22H2) never drops capture exclusion on restored targets.
/// Returns `true` if exclusion remains confirmed active (or was not requested); returns `false`
/// and clears `*exclude_capture` if re-application failed or OS lacks `WDA_EXCLUDEFROMCAPTURE`.
pub(crate) fn reapply_exclude_capture_if_active(hwnd: HWND, exclude_capture: &mut bool) -> bool {
    if !*exclude_capture {
        return true;
    }
    if !super::supports_exclude_from_capture_os()
        || unsafe { SetWindowDisplayAffinity(hwnd, WDA_EXCLUDEFROMCAPTURE) }.is_err()
    {
        *exclude_capture = false;
        return false;
    }
    true
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum PresentOutcome {
    Presented,
    Occluded,
    DirtyRejected,
    DeviceLost,
    Failed,
}

/// Classifies a DXGI `Present` / `Present1` HRESULT cleanly:
/// - `DXGI_STATUS_OCCLUDED` has `is_ok() == true` in Win32 yet did NOT rotate flip buffers, so
///   callers MUST NOT advance flip-chain priming or dirty-rect history when occluded!
pub(crate) fn classify_present_hr(
    hr: HRESULT,
    device_lost: bool,
    dirty_present: bool,
) -> PresentOutcome {
    if hr == DXGI_STATUS_OCCLUDED {
        return PresentOutcome::Occluded;
    }
    if hr.is_ok() {
        return PresentOutcome::Presented;
    }
    if matches!(hr, DXGI_ERROR_DEVICE_REMOVED | DXGI_ERROR_DEVICE_RESET) || device_lost {
        return PresentOutcome::DeviceLost;
    }
    if dirty_present {
        PresentOutcome::DirtyRejected
    } else {
        PresentOutcome::Failed
    }
}

pub(crate) fn present_full_hr(swap_chain: &IDXGISwapChain1, device: &ID3D11Device) -> (PresentOutcome, i32) {
    let t0 = crate::perf_diag::start();
    let hr = unsafe { swap_chain.Present(0, DXGI_PRESENT(0)) };
    crate::perf_diag::record(crate::perf_diag::PerfMetric::Present, t0);
    let lost = hr.is_err() && unsafe { device.GetDeviceRemovedReason().is_err() };
    (classify_present_hr(hr, lost, false), hr.0)
}

pub(crate) fn present_full(swap_chain: &IDXGISwapChain1, device: &ID3D11Device) -> PresentOutcome {
    present_full_hr(swap_chain, device).0
}

/// Zero-GPU-work DXGI occlusion probe (`DXGI_PRESENT_TEST`): returns `Presented` once the desktop
/// un-occludes after UAC / Lock Screen / exclusive fullscreen, `Occluded` while still hidden, or
/// `DeviceLost` on TDR — without rotating flip buffers or triggering DWM composition.
pub(crate) fn present_test_hr(swap_chain: &IDXGISwapChain1, device: &ID3D11Device) -> (PresentOutcome, i32) {
    let hr = unsafe { swap_chain.Present(0, DXGI_PRESENT_TEST) };
    let lost = hr.is_err() && unsafe { device.GetDeviceRemovedReason().is_err() };
    (classify_present_hr(hr, lost, false), hr.0)
}

pub(crate) fn present_test(swap_chain: &IDXGISwapChain1, device: &ID3D11Device) -> PresentOutcome {
    present_test_hr(swap_chain, device).0
}

pub(crate) fn present_dirty_hr(
    swap_chain: &IDXGISwapChain1,
    device: &ID3D11Device,
    dirty_rects: &[RECT],
) -> (PresentOutcome, i32) {
    let params = DXGI_PRESENT_PARAMETERS {
        DirtyRectsCount: dirty_rects.len() as u32,
        pDirtyRects: dirty_rects.as_ptr() as *mut RECT,
        pScrollRect: std::ptr::null_mut(),
        pScrollOffset: std::ptr::null_mut(),
    };
    let t0 = crate::perf_diag::start();
    let hr = unsafe { swap_chain.Present1(0, DXGI_PRESENT(0), &params) };
    crate::perf_diag::record(crate::perf_diag::PerfMetric::Present, t0);
    let lost = hr.is_err() && unsafe { device.GetDeviceRemovedReason().is_err() };
    (classify_present_hr(hr, lost, true), hr.0)
}

pub(crate) fn present_dirty(
    swap_chain: &IDXGISwapChain1,
    device: &ID3D11Device,
    dirty_rects: &[RECT],
) -> PresentOutcome {
    present_dirty_hr(swap_chain, device, dirty_rects).0
}

pub(crate) struct DCompCore {
    pub(crate) device: ID3D11Device,
    pub(crate) ctx: ID3D11DeviceContext,
    pub(crate) ctx1: Option<ID3D11DeviceContext1>,
    pub(crate) supports_clear_view: bool,
    pub(crate) dxgi_device: IDXGIDevice,
    pub(crate) adapter_luid: i64,
    pub(crate) dcomp: IDCompositionDevice,
    pub(crate) target: IDCompositionTarget,
    pub(crate) visual: IDCompositionVisual,
    pub(crate) swap_chain: IDXGISwapChain1,
    pub(crate) swap_flags: DXGI_SWAP_CHAIN_FLAG,
    pub(crate) buffer_count: u32,
    pub(crate) supports_dirty_present: bool,
}

impl DCompCore {
    pub(crate) fn create(
        hwnd: HWND,
        target_mon: Option<HMONITOR>,
        multithread_protected: bool,
    ) -> Result<Self, String> {
        unsafe {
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
                D3D11CreateDevice(
                    None,
                    D3D_DRIVER_TYPE_HARDWARE,
                    None,
                    D3D11_CREATE_DEVICE_BGRA_SUPPORT,
                    Some(&feature_levels),
                    D3D11_SDK_VERSION,
                    Some(&mut device),
                    None,
                    Some(&mut ctx),
                )
                .map_err(|e| format!("D3D11CreateDevice: {e}"))?;
            }
            let (Some(device), Some(ctx)) = (device, ctx) else {
                return Err("null D3D11 device/context".into());
            };
            let ctx1 = ctx.cast::<ID3D11DeviceContext1>().ok();
            // Explicitly verify D3D11.1 ClearView support so FL10/older Intel/AMD drivers never
            // silently drop partial clears and leave ghost pixels behind.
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
            if multithread_protected {
                if let Ok(mt) = device.cast::<ID3D11Multithread>() {
                    let _ = mt.SetMultithreadProtected(true);
                }
            }

            let dxgi_device: IDXGIDevice = device.cast().map_err(|e| format!("IDXGIDevice: {e}"))?;
            // Keep max frame latency at 1 without lowering GPU priority (-7), which triggers
            // 2-buffer FLIP_SEQUENTIAL spin-waits under HAGS when DBD runs at 99% GPU load.
            if let Ok(dxgi1) = dxgi_device.cast::<IDXGIDevice1>() {
                let _ = dxgi1.SetMaximumFrameLatency(1);
            }
            let adapter = dxgi_device.GetAdapter().map_err(|e| format!("GetAdapter: {e}"))?;
            let adapter_luid = adapter.GetDesc().map_or(0, |d| luid_key(d.AdapterLuid));
            let factory: IDXGIFactory2 =
                adapter.GetParent().map_err(|e| format!("GetParent IDXGIFactory2: {e}"))?;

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
                        let sc = factory
                            .CreateSwapChainForComposition(&device, &sc_desc_discard, None)
                            .map_err(|e| format!("CreateSwapChainForComposition: {e}"))?;
                        (sc, DXGI_SWAP_CHAIN_FLAG(0), 2u32, false)
                    }
                };

            let dcomp: IDCompositionDevice = DCompositionCreateDevice(&dxgi_device)
                .map_err(|e| format!("DCompositionCreateDevice: {e}"))?;
            let target = dcomp
                .CreateTargetForHwnd(hwnd, true)
                .map_err(|e| format!("CreateTargetForHwnd: {e}"))?;
            let visual = dcomp
                .CreateVisual()
                .map_err(|e| format!("CreateVisual: {e}"))?;
            visual
                .SetContent(&swap_chain)
                .and_then(|()| target.SetRoot(&visual))
                .and_then(|()| dcomp.Commit())
                .map_err(|e| format!("DirectComposition bind/commit: {e}"))?;

            Ok(Self {
                device,
                ctx,
                ctx1,
                supports_clear_view,
                dxgi_device,
                adapter_luid,
                dcomp,
                target,
                visual,
                swap_chain,
                swap_flags,
                buffer_count,
                supports_dirty_present,
            })
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows::Win32::Foundation::{E_INVALIDARG, S_OK};

    #[test]
    fn classify_present_hr_distinguishes_occluded_device_lost_and_dirty_rejection() {
        assert_eq!(classify_present_hr(S_OK, false, false), PresentOutcome::Presented);
        assert_eq!(classify_present_hr(S_OK, false, true), PresentOutcome::Presented);
        // DXGI_STATUS_OCCLUDED has is_ok() == true, yet MUST be classified as Occluded!
        assert!(DXGI_STATUS_OCCLUDED.is_ok());
        assert_eq!(
            classify_present_hr(DXGI_STATUS_OCCLUDED, false, false),
            PresentOutcome::Occluded
        );
        assert_eq!(
            classify_present_hr(DXGI_STATUS_OCCLUDED, false, true),
            PresentOutcome::Occluded
        );
        assert_eq!(
            classify_present_hr(DXGI_ERROR_DEVICE_REMOVED, false, true),
            PresentOutcome::DeviceLost
        );
        assert_eq!(
            classify_present_hr(DXGI_ERROR_DEVICE_RESET, false, false),
            PresentOutcome::DeviceLost
        );
        assert_eq!(
            classify_present_hr(E_INVALIDARG, true, true),
            PresentOutcome::DeviceLost
        );
        assert_eq!(
            classify_present_hr(E_INVALIDARG, false, true),
            PresentOutcome::DirtyRejected
        );
        assert_eq!(
            classify_present_hr(E_INVALIDARG, false, false),
            PresentOutcome::Failed
        );
    }

    #[test]
    fn luid_key_packs_high_and_low_parts_without_sign_corruption() {
        let luid = LUID {
            LowPart: 0xFFFF_1234,
            HighPart: 0x0000_0005,
        };
        assert_eq!(luid_key(luid), 0x0000_0005_FFFF_1234_i64);
    }
}
