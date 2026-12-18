use std::sync::Arc;
use std::time::{Duration, Instant};

use windows::core::Interface;
use windows::Win32::Foundation::RECT;
use windows::Win32::Graphics::Direct3D::D3D_DRIVER_TYPE_UNKNOWN;
use windows::Win32::Graphics::Direct3D11::{
    D3D11CreateDevice, ID3D11Device, ID3D11DeviceContext, ID3D11Texture2D, D3D11_BOX,
    D3D11_CPU_ACCESS_READ, D3D11_CREATE_DEVICE_BGRA_SUPPORT, D3D11_MAP_FLAG_DO_NOT_WAIT,
    D3D11_MAP_READ, D3D11_MAPPED_SUBRESOURCE, D3D11_SDK_VERSION, D3D11_TEXTURE2D_DESC,
    D3D11_USAGE_DEFAULT, D3D11_USAGE_STAGING,
};
use windows::Win32::Graphics::Dxgi::{
    CreateDXGIFactory1, IDXGIAdapter, IDXGIDevice, IDXGIDevice1, IDXGIFactory1, IDXGIOutput1,
    IDXGIOutput5, IDXGIOutputDuplication, DXGI_ERROR_ACCESS_LOST, DXGI_ERROR_WAIT_TIMEOUT,
    DXGI_ERROR_WAS_STILL_DRAWING, DXGI_OUTDUPL_FRAME_INFO,
};
use windows::Win32::Graphics::Dxgi::Common::{
    DXGI_FORMAT, DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_FORMAT_B8G8R8A8_UNORM_SRGB,
    DXGI_FORMAT_R10G10B10A2_UNORM, DXGI_FORMAT_R16G16B16A16_FLOAT, DXGI_FORMAT_R8G8B8A8_UNORM,
    DXGI_FORMAT_R8G8B8A8_UNORM_SRGB,
};
use windows::Win32::Graphics::Gdi::{
    BitBlt, GetDIBits, GetMonitorInfoW, MonitorFromRect, BITMAPINFO, BITMAPINFOHEADER,
    BI_RGB, DIB_RGB_COLORS, HMONITOR, MONITORINFO, MONITOR_DEFAULTTONULL, SRCCOPY,
};

#[cfg(test)]
use super::primary_screen_size;
use super::{Frame, WindowRect};

fn contains_rect(outer: RECT, inner: RECT) -> bool {
    inner.left >= outer.left && inner.top >= outer.top
        && inner.right <= outer.right && inner.bottom <= outer.bottom
}

fn monitor_for_rect(region: RECT) -> Option<(HMONITOR, RECT)> {
    let monitor = unsafe { MonitorFromRect(&region, MONITOR_DEFAULTTONULL) };
    let mut info = MONITORINFO { cbSize: std::mem::size_of::<MONITORINFO>() as u32, ..Default::default() };
    if monitor.0.is_null() || !unsafe { GetMonitorInfoW(monitor, &mut info) }.as_bool()
        || !contains_rect(info.rcMonitor, region)
    {
        return None;
    }
    Some((monitor, info.rcMonitor))
}

fn recent_roi_within(frame: &Frame, x: i32, y: i32, w: i32, h: i32, max_age: Duration) -> Option<Frame> {
    let (dx, dy) = (x - frame.origin_x, y - frame.origin_y);
    (frame.is_valid() && frame.captured_at.elapsed() < max_age
        && dx >= 0 && dy >= 0 && dx + w <= frame.width as i32 && dy + h <= frame.height as i32)
        .then(|| frame.crop(dx, dy, w, h))
}

pub(super) fn recent_roi(frame: &Frame, x: i32, y: i32, w: i32, h: i32) -> Option<Frame> {
    recent_roi_within(frame, x, y, w, h, Duration::from_millis(25))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum AcquireOutcome {
    /// A brand-new GPU desktop present was acquired.
    NewFrame,
    /// `DXGI_ERROR_WAIT_TIMEOUT`: healthy duplication confirmed zero desktop pixels changed.
    NoChangeTimeout,
    /// Pointer-only updates exhausted the budget before a desktop present or timeout arrived.
    Exhausted,
}

#[derive(Clone, Copy)]
struct PendingPollReadback {
    roi: (u32, u32, u32, u32),
    desktop: RECT,
    fmt: DXGI_FORMAT,
    captured_at: Instant,
    seq: u64,
}

#[derive(Default)]
pub(super) struct PollStagingSlot {
    tex: Option<(u32, u32, u32, ID3D11Texture2D)>,
    pending: Option<PendingPollReadback>,
}

#[derive(Clone, Copy)]
struct PendingHudAsync {
    roi_a: (u32, u32, u32, u32),
    roi_b: Option<(u32, u32, u32, u32)>,
    desktop: RECT,
    fmt: DXGI_FORMAT,
    captured_at: Instant,
    seq: u64,
}

pub enum AsyncHudReadback {
    Ready(Frame, Option<Frame>),
    Pending,
    None,
}

/// DXGI Desktop Duplication capturer (works in DX12 Fullscreen & Borderless Fullscreen)
/// with seamless GDI BitBlt fallback, self-healing timeout watchdog, zero-stall async staging
/// ring for periodic HUD/Pablo polling, and zero-VirtualAlloc BGRA buffer pooling.
pub struct ScreenCapturer {
    pub(super) device: Option<ID3D11Device>,
    pub(super) context: Option<ID3D11DeviceContext>,
    pub(super) dupl: Option<IDXGIOutputDuplication>,
    /// VRAM-only shadow copy of the latest DXGI desktop present (~0.1ms GPU CopyResource, 0 PCIe).
    pub(super) gpu_shadow: Option<(u32, u32, DXGI_FORMAT, ID3D11Texture2D)>,
    /// Exact timestamp when `gpu_shadow` pixels were captured from a real GPU desktop present.
    pub(super) gpu_shadow_at: Option<Instant>,
    /// Last time a blocking DXGI call (`timeout_ms > 0`) verified `gpu_shadow` was still live/unchanged.
    pub(super) gpu_shadow_verified_at: Option<Instant>,
    /// Sequence number of the desktop present currently stored in `gpu_shadow`.
    pub(super) gpu_shadow_seq: u64,
    /// Last time ANY real DXGI desktop present arrived (drives the wedged-duplication watchdog).
    pub(super) last_live_present_at: Option<Instant>,
    pub(super) consecutive_timeouts: u32,
    pub(super) watchdog_resets: u32,
    pub(super) bounds_mismatch_streak: u8,
    pub(super) last_watchdog_reset: Instant,
    pub(super) present_seq: u64,
    pub(super) staging: Option<ID3D11Texture2D>,
    pub(super) staging_w: u32,
    pub(super) staging_h: u32,
    pub(super) staging_fmt: u32,
    pub(super) hud_staging: Option<(u32, u32, u32, ID3D11Texture2D)>,
    /// Second staging texture so `capture_hud_strips_pair` batches both GPU ROI copies before mapping.
    pub(super) hud_staging_b: Option<(u32, u32, u32, ID3D11Texture2D)>,
    /// Double-buffered non-blocking (`D3D11_MAP_FLAG_DO_NOT_WAIT`) staging ring for 65ms Pablo polls.
    pub(super) poll_ring: [PollStagingSlot; 2],
    pub(super) poll_write_idx: usize,
    /// Non-blocking (`D3D11_MAP_FLAG_DO_NOT_WAIT`) staging slots for 4 Hz Left HUD (+ optional Right Hex) scans.
    pub(super) hud_async_a: Option<(u32, u32, u32, ID3D11Texture2D)>,
    pub(super) hud_async_b: Option<(u32, u32, u32, ID3D11Texture2D)>,
    hud_async_pending: Option<PendingHudAsync>,
    /// Reusable BGRA pixel buffers split into full-screen (max 2) and ROI (max 4) buckets so
    /// ROI slots can never be monotonically promoted into 33 MB 4K full-screen buffers.
    pub(super) full_bgra_pool: Vec<Arc<Vec<u8>>>,
    pub(super) roi_bgra_pool: Vec<Arc<Vec<u8>>>,
    pub(super) last_frame: Option<Frame>,
    pub(super) output: Option<(HMONITOR, RECT)>,
    pub(super) client_needs_gdi: bool,
    pub(super) last_dxgi_retry: Instant,
    pub(super) dxgi_init_failures: u32,
    pub(super) dxgi_access_lost_streak: u32,
    pub using_dxgi: bool,
}

impl ScreenCapturer {
    const SHADOW_MAX_STALE: Duration = Duration::from_millis(2500);
    const WATCHDOG_TIMEOUT_COUNT: u32 = 12;
    const WATCHDOG_STALL_AGE: Duration = Duration::from_millis(2500);
    const WATCHDOG_COOLDOWN: Duration = Duration::from_secs(4);

    pub fn new() -> Self {
        Self {
            device: None,
            context: None,
            dupl: None,
            gpu_shadow: None,
            gpu_shadow_at: None,
            gpu_shadow_verified_at: None,
            gpu_shadow_seq: 0,
            last_live_present_at: None,
            consecutive_timeouts: 0,
            watchdog_resets: 0,
            bounds_mismatch_streak: 0,
            last_watchdog_reset: Instant::now() - Duration::from_secs(30),
            present_seq: 0,
            staging: None,
            staging_w: 0,
            staging_h: 0,
            staging_fmt: 0,
            hud_staging: None,
            hud_staging_b: None,
            poll_ring: Default::default(),
            poll_write_idx: 0,
            hud_async_a: None,
            hud_async_b: None,
            hud_async_pending: None,
            full_bgra_pool: Vec::with_capacity(2),
            roi_bgra_pool: Vec::with_capacity(4),
            last_frame: None,
            output: None,
            client_needs_gdi: false,
            last_dxgi_retry: Instant::now() - Duration::from_secs(10),
            dxgi_init_failures: 0,
            dxgi_access_lost_streak: 0,
            using_dxgi: false,
        }
    }

    fn clear_dxgi_objects(&mut self) {
        self.last_frame = None;
        self.gpu_shadow = None;
        self.gpu_shadow_at = None;
        self.gpu_shadow_verified_at = None;
        self.gpu_shadow_seq = 0;
        self.consecutive_timeouts = 0;
        self.bounds_mismatch_streak = 0;
        self.staging = None;
        self.hud_staging = None;
        self.hud_staging_b = None;
        self.poll_ring = Default::default();
        self.poll_write_idx = 0;
        self.hud_async_a = None;
        self.hud_async_b = None;
        self.hud_async_pending = None;
        self.dupl = None;
        self.context = None;
        self.device = None;
        self.staging_w = 0;
        self.staging_h = 0;
        self.staging_fmt = 0;
        self.using_dxgi = false;
    }

    pub fn reset_dxgi(&mut self) {
        self.clear_dxgi_objects();
        self.dxgi_init_failures = 0;
        self.dxgi_access_lost_streak = 0;
        // Allow immediate re-init on the very next capture call (only `handle_dxgi_error` / failed `init_dxgi` sets a backoff).
        self.last_dxgi_retry = Instant::now() - Duration::from_secs(10);
    }

    pub fn clear_pool(&mut self) {
        self.full_bgra_pool.clear();
        self.roi_bgra_pool.clear();
        self.last_frame = None;
    }

    /// Resets DXGI AND drops the cached monitor output rect so the next capture re-queries
    /// Windows monitor bounds/DPI (used after returning from a long Alt-Tab or resolution switch).
    pub fn reset_dxgi_and_output(&mut self) {
        self.reset_dxgi();
        self.output = None;
    }

    /// Returns `true` if a real live DXGI desktop present has been acquired since `since`.
    pub fn has_live_present_since(&self, since: Instant) -> bool {
        self.last_live_present_at.is_some_and(|at| at >= since)
    }

    /// Recovers a silently wedged `IDXGIOutputDuplication` that keeps returning `WAIT_TIMEOUT`
    /// or pointer-only `Exhausted` after Alt-Tab, DX12 flip-model switches, or concurrent WGC
    /// contention without requiring the user to restart the overlay.
    fn maybe_recover_wedged_dxgi(&mut self) -> bool {
        if self.dupl.is_none()
            || self.consecutive_timeouts < Self::WATCHDOG_TIMEOUT_COUNT
            || self.last_watchdog_reset.elapsed() < Self::WATCHDOG_COOLDOWN
        {
            return false;
        }
        let stalled = self
            .last_live_present_at
            .is_none_or(|t| t.elapsed() >= Self::WATCHDOG_STALL_AGE);
        if !stalled {
            return false;
        }
        self.last_watchdog_reset = Instant::now();
        self.watchdog_resets = self.watchdog_resets.saturating_add(1);
        crate::log_step(&format!(
            "DXGI watchdog: resetting wedged duplication session after {} stalls (attempt #{})",
            self.consecutive_timeouts, self.watchdog_resets
        ));
        self.reset_dxgi();
        let _ = self.init_dxgi();
        self.dupl.is_some()
    }

    /// Threshold separating ROI strips (<= 4 MiB) from full-screen captures (> 4 MiB).
    pub(super) const FULL_POOL_THRESHOLD: usize = 4 * 1024 * 1024;

    /// Checkout a recycled BGRA buffer from bucketed pools (0 `VirtualAlloc`/`VirtualFree` syscalls
    /// and 0 cross-core TLB shootdowns during steady-state polling!).
    /// Full-screen captures (max 2) and ROI strips (max 4) never cross-contaminate each other.
    pub(super) fn checkout_bgra_buf(&mut self, len: usize) -> Arc<Vec<u8>> {
        let is_full = len > Self::FULL_POOL_THRESHOLD;
        let (pool, cap_limit) = if is_full {
            (&mut self.full_bgra_pool, 2usize)
        } else {
            (&mut self.roi_bgra_pool, 4usize)
        };
        let max_cap = len.saturating_mul(2).max(len + 65_536);
        if let Some(idx) = pool.iter().position(|buf| {
            Arc::strong_count(buf) == 1 && buf.capacity() >= len && buf.capacity() <= max_cap
        }) {
            return pool.swap_remove(idx);
        }
        if pool.len() >= cap_limit {
            if let Some(idx) = pool.iter().position(|buf| {
                Arc::strong_count(buf) == 1 && buf.capacity() <= max_cap
            }) {
                return pool.swap_remove(idx);
            }
        }
        Arc::new(Vec::with_capacity(len))
    }

    pub(super) fn checkin_bgra_buf(&mut self, buf: Arc<Vec<u8>>) {
        let is_full = buf.capacity() > Self::FULL_POOL_THRESHOLD;
        let (pool, cap_limit) = if is_full {
            (&mut self.full_bgra_pool, 2usize)
        } else {
            (&mut self.roi_bgra_pool, 4usize)
        };
        if pool.len() < cap_limit {
            pool.push(buf);
        } else if let Some(slot) = pool.iter_mut().find(|b| Arc::strong_count(b) > 1) {
            *slot = buf;
        }
    }

    fn shadow_is_fresh(&self) -> bool {
        self.gpu_shadow.is_some()
            && self.gpu_shadow_at.is_some_and(|at| at.elapsed() <= Self::SHADOW_MAX_STALE)
    }

    /// True ONLY when `gpu_shadow` is fresh AND no newer live desktop present was consumed
    /// (e.g. by a direct 65ms ROI poll) since `gpu_shadow` was populated.
    pub(super) fn shadow_matches_latest_present(&self) -> bool {
        self.shadow_is_fresh() && self.gpu_shadow_seq == self.present_seq
    }

    pub(super) fn dxgi_retry_cooldown(&self) -> Duration {
        if self.dxgi_init_failures > 0 {
            let secs = (2u64 << (self.dxgi_init_failures.saturating_sub(1)).min(3)).min(10);
            Duration::from_secs(secs)
        } else if self.dxgi_access_lost_streak > 0 {
            match self.dxgi_access_lost_streak {
                1 => Duration::from_millis(150),
                2 => Duration::from_millis(500),
                _ => Duration::from_secs(2),
            }
        } else {
            Duration::from_secs(2)
        }
    }

    pub(super) fn ensure_dxgi(&mut self) {
        if self.dupl.is_none() && self.last_dxgi_retry.elapsed() >= self.dxgi_retry_cooldown() {
            self.last_dxgi_retry = Instant::now();
            if self.init_dxgi().is_err() {
                self.dxgi_init_failures = self.dxgi_init_failures.saturating_add(1);
                self.last_dxgi_retry = Instant::now();
            }
        }
    }

    fn handle_dxgi_error(&mut self, code: windows::core::HRESULT) {
        self.clear_dxgi_objects();
        if code == DXGI_ERROR_ACCESS_LOST {
            self.output = None;
            self.dxgi_init_failures = 0;
            self.dxgi_access_lost_streak = self.dxgi_access_lost_streak.saturating_add(1);
        } else {
            self.dxgi_init_failures = self.dxgi_init_failures.saturating_add(1);
        }
        self.last_dxgi_retry = Instant::now();
    }

    fn init_dxgi(&mut self) -> Result<(), windows::core::Error> {
        // Never wipe `last_dxgi_retry` or failure streaks here: if init fails (e.g. rotated monitor,
        // hybrid GPU, UAC/RDP), `ensure_dxgi` must honor escalating cooldowns instead of thrashing at 60 Hz!
        self.clear_dxgi_objects();
        unsafe {
            let (monitor, _) = self.output.ok_or(windows::Win32::Foundation::E_FAIL)?;
            let factory: IDXGIFactory1 = CreateDXGIFactory1()?;
            let mut selected = None;
            let mut adapter_index = 0;
            while let Ok(adapter) = factory.EnumAdapters1(adapter_index) {
                adapter_index += 1;
                let mut output_index = 0;
                while let Ok(output) = adapter.EnumOutputs(output_index) {
                    output_index += 1;
                    let Ok(desc) = output.GetDesc() else { continue };
                    if desc.AttachedToDesktop.as_bool() && desc.Monitor == monitor
                        && desc.Rotation == windows::Win32::Graphics::Dxgi::Common::DXGI_MODE_ROTATION_IDENTITY
                    {
                        selected = Some((adapter.clone(), output));
                        break;
                    }
                }
                if selected.is_some() {
                    break;
                }
            }
            let (adapter, output) = selected.ok_or(windows::Win32::Foundation::E_FAIL)?;
            let adapter: IDXGIAdapter = adapter.cast()?;
            let mut device = None;
            let mut context = None;
            D3D11CreateDevice(
                &adapter,
                D3D_DRIVER_TYPE_UNKNOWN,
                None,
                D3D11_CREATE_DEVICE_BGRA_SUPPORT,
                None,
                D3D11_SDK_VERSION,
                Some(&mut device),
                None,
                Some(&mut context),
            )?;
            let device = device.ok_or(windows::Win32::Foundation::E_FAIL)?;
            let context = context.ok_or(windows::Win32::Foundation::E_FAIL)?;
            // Run background HUD capture at lowest WDDM GPU context priority (-7) with max latency 1
            // so overlay readbacks NEVER preempt or delay DBD's DX12 render/flip queue!
            if let Ok(dxgi_dev) = device.cast::<IDXGIDevice>() {
                let _ = dxgi_dev.SetGPUThreadPriority(-7);
                if let Ok(dxgi1) = dxgi_dev.cast::<IDXGIDevice1>() {
                    let _ = dxgi1.SetMaximumFrameLatency(1);
                }
            }

            // Prefer IDXGIOutput5::DuplicateOutput1 requesting BGRA8 explicitly so Windows HDR /
            // 10-bit pipelines deliver clean 8-bit SDR BGRA. On odd repeated watchdog recovery attempts
            // (`watchdog_resets >= 2 && odd`), alternate to legacy `IDXGIOutput1::DuplicateOutput`
            // to escape GPU-driver bugs where `DuplicateOutput1` silently wedges after DX12 Alt-Tab!
            let prefer_legacy = self.watchdog_resets >= 2 && (self.watchdog_resets % 2 == 1);
            let dupl = if !prefer_legacy {
                if let Ok(output5) = output.cast::<IDXGIOutput5>() {
                    let formats = [
                        DXGI_FORMAT_B8G8R8A8_UNORM,
                        DXGI_FORMAT_R8G8B8A8_UNORM,
                        DXGI_FORMAT_R10G10B10A2_UNORM,
                        DXGI_FORMAT_R16G16B16A16_FLOAT,
                    ];
                    match output5.DuplicateOutput1(&device, 0, &formats) {
                        Ok(d) => d,
                        Err(_) => {
                            let output1: IDXGIOutput1 = output.cast()?;
                            output1.DuplicateOutput(&device)?
                        }
                    }
                } else {
                    let output1: IDXGIOutput1 = output.cast()?;
                    output1.DuplicateOutput(&device)?
                }
            } else {
                let output1: IDXGIOutput1 = output.cast()?;
                output1.DuplicateOutput(&device)?
            };

            self.device = Some(device);
            self.context = Some(context);
            self.dupl = Some(dupl);
            self.dxgi_init_failures = 0;
            self.dxgi_access_lost_streak = 0;
            self.using_dxgi = true;
            Ok(())
        }
    }

    pub(super) fn cache_dxgi_frame(&mut self, frame: Frame) -> Frame {
        self.last_frame = Some(frame.clone());
        frame
    }

    #[cfg(test)]
    pub(super) fn reuse_cached_dxgi_frame(&self) -> Option<Frame> {
        let f = self.last_frame.as_ref()?;
        (f.captured_at.elapsed() < Duration::from_millis(2500)).then(|| f.clone())
    }

    fn output_for(&mut self, x: i32, y: i32, w: i32, h: i32) -> Option<RECT> {
        let region = RECT { left: x, top: y, right: x.saturating_add(w), bottom: y.saturating_add(h) };
        let output = monitor_for_rect(region)?;
        if self.output != Some(output) {
            self.reset_dxgi();
            self.output = Some(output);
            self.last_dxgi_retry = Instant::now() - Duration::from_secs(3);
        }
        Some(output.1)
    }

    /// Keep all regions of a spanning client on the same capture backend.
    pub fn set_game_client(&mut self, game: Option<WindowRect>) {
        let needs_gdi = game.is_some_and(|win| monitor_for_rect(RECT {
            left: win.x, top: win.y,
            right: win.x.saturating_add(win.width), bottom: win.y.saturating_add(win.height),
        }).is_none());
        if self.client_needs_gdi != needs_gdi {
            self.reset_dxgi();
            self.output = None;
            self.client_needs_gdi = needs_gdi;
        }
    }

    #[cfg(test)]
    pub fn capture_desktop(&mut self) -> Frame {
        let (sw, sh) = primary_screen_size();
        self.capture_rect(0, 0, sw, sh)
    }

    /// Captures a specific screen rectangle (e.g., DBD client area or HUD column).
    /// Reuses an ultra-fresh cached desktop frame (< 25ms old) so multiple ROI reads in the same
    /// engine tick share ONE desktop capture instead of allocating 3× full-screen buffers!
    pub fn capture_rect(&mut self, x: i32, y: i32, w: i32, h: i32) -> Frame {
        if w <= 0 || h <= 0 {
            return Frame::empty();
        }
        if self.client_needs_gdi {
            return capture_gdi_rect(x, y, w, h);
        }
        // Fast ROI reuse within the same tick (<25ms)
        if let Some(ref cached) = self.last_frame {
            if let Some(roi) = recent_roi(cached, x, y, w, h) {
                return roi;
            }
        }
        let Some(bounds) = self.output_for(x, y, w, h) else {
            return capture_gdi_rect(x, y, w, h);
        };
        self.ensure_dxgi();
        if self.dupl.is_some() {
            match self.acquire_into_gpu_shadow(12) {
                Ok(AcquireOutcome::NewFrame) => match self.readback_shadow_region(None, true) {
                    Ok(full) => {
                        let full = self.cache_dxgi_frame(full);
                        let (dx, dy) = (x - full.origin_x, y - full.origin_y);
                        if full.is_valid()
                            && dx >= 0
                            && dy >= 0
                            && dx + w <= full.width as i32
                            && dy + h <= full.height as i32
                        {
                            return full.crop(dx, dy, w, h);
                        }
                    }
                    Err(code) => self.handle_dxgi_error(code),
                },
                Ok(AcquireOutcome::NoChangeTimeout) => {
                    if self.shadow_matches_latest_present() {
                        let roi = ((x - bounds.left) as u32, (y - bounds.top) as u32, w as u32, h as u32);
                        match self.readback_shadow_region(Some(roi), true) {
                            Ok(f) => return f,
                            Err(code) => self.handle_dxgi_error(code),
                        }
                    } else if self.gpu_shadow.is_none() {
                        // Fresh DXGI session on a completely static desktop has no initial present yet:
                        // return a one-shot GDI snapshot without tearing down `self.dupl`.
                        return capture_gdi_rect(x, y, w, h);
                    }
                    let _ = self.maybe_recover_wedged_dxgi();
                    return Frame::empty();
                }
                Ok(AcquireOutcome::Exhausted) => {
                    let _ = self.maybe_recover_wedged_dxgi();
                    return Frame::empty();
                }
                Err(code) => self.handle_dxgi_error(code),
            }
        }
        capture_gdi_rect(x, y, w, h)
    }

    /// Forces a guaranteed live capture (bypasses the 25ms CPU cache).
    /// On a live DXGI duplication session, `DXGI_ERROR_WAIT_TIMEOUT` proves zero desktop pixels
    /// changed since `gpu_shadow_at` ONLY while `gpu_shadow_at` is within `SHADOW_MAX_STALE` (2.5s);
    /// if the duplication session silently wedged beyond 2.5s, this resets DXGI and re-acquires
    /// immediately so Tab & Bloodweb NEVER receive a frozen old lobby frame!
    pub fn capture_rect_fresh(&mut self, x: i32, y: i32, w: i32, h: i32) -> Frame {
        self.capture_rect_fresh_after(x, y, w, h, None)
    }

    /// Variant of `capture_rect_fresh` that refuses to serve a cached `gpu_shadow` frame
    /// captured strictly before `min_fresh_after` (e.g. a pre-Tab gameplay frame when `VK_TAB`
    /// was just pressed). Retries DXGI once and returns `Frame::empty()` if no post-press frame
    /// has been presented yet so callers can retry cleanly instead of OCR'ing a stale frame.
    pub fn capture_rect_fresh_after(
        &mut self,
        x: i32,
        y: i32,
        w: i32,
        h: i32,
        min_fresh_after: Option<Instant>,
    ) -> Frame {
        if w <= 0 || h <= 0 {
            return Frame::empty();
        }
        if self.client_needs_gdi {
            return capture_gdi_rect(x, y, w, h);
        }
        let Some(bounds) = self.output_for(x, y, w, h) else {
            return capture_gdi_rect(x, y, w, h);
        };
        self.ensure_dxgi();
        if self.dupl.is_some() {
            let mut acquired = self.acquire_into_gpu_shadow(16);
            // Skip redundant 2nd 16ms wait on static Bloodweb screens if shadow was verified <120ms ago;
            // still retry once on pointer-exhausted, >120ms shadow, or when shadow predates `min_fresh_after`!
            let shadow_before_min = min_fresh_after
                .is_some_and(|since| self.gpu_shadow_at.is_none_or(|at| at < since));
            let needs_retry = matches!(acquired, Ok(AcquireOutcome::Exhausted))
                || (matches!(acquired, Ok(AcquireOutcome::NoChangeTimeout))
                    && (shadow_before_min
                        || self.gpu_shadow_at.is_none_or(|at| at.elapsed() > Duration::from_millis(120))));
            if needs_retry {
                acquired = self.acquire_into_gpu_shadow(16);
            }
            // Self-heal silently wedged DXGI duplication immediately on fresh-frame demand (e.g. Tab press),
            // but only when `gpu_shadow` is actually stale/missing (never thrash DXGI on healthy high-Hz pointer drains!).
            if !matches!(acquired, Ok(AcquireOutcome::NewFrame)) && !self.shadow_is_fresh() {
                if self.last_watchdog_reset.elapsed() >= Duration::from_secs(2) {
                    self.last_watchdog_reset = Instant::now();
                    self.watchdog_resets = self.watchdog_resets.saturating_add(1);
                    crate::log_step(&format!(
                        "DXGI fresh capture: resetting stale/wedged duplication session (attempt #{})",
                        self.watchdog_resets
                    ));
                    self.reset_dxgi();
                    if self.init_dxgi().is_ok() {
                        acquired = self.acquire_into_gpu_shadow(24);
                    } else {
                        acquired = Err(windows::Win32::Foundation::E_FAIL);
                    }
                }
            }
            match acquired {
                Ok(AcquireOutcome::NewFrame) => {
                    let roi = ((x - bounds.left) as u32, (y - bounds.top) as u32, w as u32, h as u32);
                    match self.readback_shadow_region(Some(roi), true) {
                        Ok(f) => return f,
                        Err(code) => self.handle_dxgi_error(code),
                    }
                }
                Ok(AcquireOutcome::NoChangeTimeout) => {
                    let shadow_ok = self.shadow_matches_latest_present()
                        && min_fresh_after.is_none_or(|since| self.gpu_shadow_at.is_some_and(|at| at >= since));
                    if shadow_ok {
                        let roi = ((x - bounds.left) as u32, (y - bounds.top) as u32, w as u32, h as u32);
                        match self.readback_shadow_region(Some(roi), true) {
                            Ok(f) => return f,
                            Err(code) => self.handle_dxgi_error(code),
                        }
                    } else if self.gpu_shadow.is_none() {
                        return capture_gdi_rect(x, y, w, h);
                    }
                    return Frame::empty();
                }
                Ok(AcquireOutcome::Exhausted) => {
                    return Frame::empty();
                }
                Err(code) => self.handle_dxgi_error(code),
            }
        }
        capture_gdi_rect(x, y, w, h)
    }

    /// Lightweight live ROI capture using VRAM `gpu_shadow` + `CopySubresourceRegion` instead of
    /// copying the entire 1080p/1440p/4K desktop (100x less PCIe bandwidth on Bloodweb polls!).
    pub fn capture_roi_fresh(
        &mut self,
        x: i32,
        y: i32,
        w: i32,
        h: i32,
        min_fresh_after: Option<Instant>,
    ) -> Frame {
        self.capture_roi_with_timeout(x, y, w, h, min_fresh_after, 16)
    }

    /// Non-blocking (`0 ms` DXGI timeout) tight-ROI probe safe to call inside an active
    /// `MOUSEEVENTF_LEFTDOWN` reactive hold loop without starving F9 / Alt-Tab / mouse-abort checks!
    pub fn capture_roi_nonblocking(
        &mut self,
        x: i32,
        y: i32,
        w: i32,
        h: i32,
        min_fresh_after: Option<Instant>,
    ) -> Frame {
        self.capture_roi_with_timeout(x, y, w, h, min_fresh_after, 0)
    }

    fn capture_roi_with_timeout(
        &mut self,
        x: i32,
        y: i32,
        w: i32,
        h: i32,
        min_fresh_after: Option<Instant>,
        timeout_ms: u32,
    ) -> Frame {
        if w <= 0 || h <= 0 {
            return Frame::empty();
        }
        if self.client_needs_gdi {
            return capture_gdi_rect(x, y, w, h);
        }
        let Some(bounds) = self.output_for(x, y, w, h) else {
            return capture_gdi_rect(x, y, w, h);
        };
        // Never run synchronous D3D11/DXGI init or watchdog recovery inside a non-blocking
        // (`timeout_ms == 0`) LMB-held reactive Bloodweb poll (avoids 30-150ms stalls during hold!).
        if timeout_ms > 0 {
            self.ensure_dxgi();
        }
        if self.dupl.is_some() {
            let roi = ((x - bounds.left) as u32, (y - bounds.top) as u32, w as u32, h as u32);
            match self.acquire_into_gpu_shadow(timeout_ms) {
                Ok(AcquireOutcome::NewFrame) => match self.readback_shadow_region(Some(roi), true) {
                    Ok(f) => return f,
                    Err(code) => self.handle_dxgi_error(code),
                },
                Ok(AcquireOutcome::NoChangeTimeout) => {
                    // For blocking `timeout_ms > 0` probes (e.g. Bloodweb pre-click confirm after
                    // an >80ms L49-50 scan), `gpu_shadow_verified_at` confirms DXGI saw zero desktop
                    // changes right now; for `timeout_ms == 0` nonblocking probes, keep strict `gpu_shadow_at`.
                    let fresh_ts = if timeout_ms > 0 {
                        self.gpu_shadow_verified_at
                    } else {
                        self.gpu_shadow_at
                    };
                    let shadow_ok = self.shadow_matches_latest_present()
                        && min_fresh_after.is_some_and(|after| fresh_ts.is_some_and(|at| at >= after));
                    if shadow_ok {
                        match self.readback_shadow_region(Some(roi), true) {
                            Ok(f) => return f,
                            Err(code) => self.handle_dxgi_error(code),
                        }
                    }
                    if timeout_ms > 0 {
                        if self.gpu_shadow.is_none() {
                            return capture_gdi_rect(x, y, w, h);
                        }
                        let _ = self.maybe_recover_wedged_dxgi();
                    }
                    return Frame::empty();
                }
                Ok(AcquireOutcome::Exhausted) => {
                    if timeout_ms > 0 {
                        if self.gpu_shadow.is_none() {
                            return capture_gdi_rect(x, y, w, h);
                        }
                        let _ = self.maybe_recover_wedged_dxgi();
                    }
                    return Frame::empty();
                }
                Err(code) => self.handle_dxgi_error(code),
            }
        }
        capture_gdi_rect(x, y, w, h)
    }

    /// Ultra-lightweight single-ROI poll (e.g. 65ms Pablo chase slot-0 horn check):
    /// copies ONLY the tiny requested `D3D11_BOX` directly from the DXGI desktop texture into
    /// `hud_staging` — skipping the full 1080p/1440p/4K `CopyResource(shadow, &tex)` VRAM copy!
    pub fn capture_single_roi_poll(&mut self, x: i32, y: i32, w: i32, h: i32) -> Frame {
        if w <= 0 || h <= 0 {
            return Frame::empty();
        }
        if self.client_needs_gdi {
            return capture_gdi_rect(x, y, w, h);
        }
        if let Some(roi) = self.last_frame.as_ref().and_then(|f| recent_roi(f, x, y, w, h)) {
            return roi;
        }
        let Some(bounds) = self.output_for(x, y, w, h) else {
            return capture_gdi_rect(x, y, w, h);
        };
        self.ensure_dxgi();
        if self.dupl.is_some() {
            let roi = ((x - bounds.left) as u32, (y - bounds.top) as u32, w as u32, h as u32);
            // Non-blocking 0ms poll while live presents are arriving (<250ms), falling back to a 1ms
            // probe only if presents pause so the wedged-duplication watchdog still triggers cleanly!
            let timeout_ms = if self
                .last_live_present_at
                .is_some_and(|at| at.elapsed() < Duration::from_millis(250))
            {
                0
            } else {
                1
            };
            match self.acquire_direct_roi(roi, timeout_ms) {
                Ok(Some(f)) => return f,
                Ok(None) => {
                    let _ = self.maybe_recover_wedged_dxgi();
                    return Frame::empty();
                }
                Err(code) => self.handle_dxgi_error(code),
            }
        }
        capture_gdi_rect(x, y, w, h)
    }

    pub fn clear_hud_async_pending(&mut self) {
        self.hud_async_pending = None;
    }

    /// Non-blocking 4 Hz HUD (+ optional Right Hex) capture phase 1:
    /// acquires the next DXGI desktop present, enqueues tight `CopySubresourceRegion` copies into
    /// `hud_async_a` (and `hud_async_b` if paired), optionally refreshes `gpu_shadow` ONLY when
    /// `update_shadow == true`, calls `Flush()`, and IMMEDIATELY releases `dupl.ReleaseFrame()` (<50 µs!).
    /// Never stalls the engine thread or DBD's DX12 queue on a synchronous `ctx.Map(0)`!
    pub fn enqueue_hud_strips_async(
        &mut self,
        a: (i32, i32, i32, i32),
        b: Option<(i32, i32, i32, i32)>,
        update_shadow: bool,
    ) -> bool {
        if self.client_needs_gdi
            || a.2 <= 0
            || a.3 <= 0
            || b.is_some_and(|r| r.2 <= 0 || r.3 <= 0)
        {
            return false;
        }
        let (ux, uy, uw, uh) = if let Some(rb) = b {
            let x0 = a.0.min(rb.0);
            let y0 = a.1.min(rb.1);
            let x1 = (a.0 + a.2).max(rb.0 + rb.2);
            let y1 = (a.1 + a.3).max(rb.1 + rb.3);
            (x0, y0, x1 - x0, y1 - y0)
        } else {
            a
        };
        let Some(bounds) = self.output_for(ux, uy, uw, uh) else {
            return false;
        };
        self.ensure_dxgi();
        if self.dupl.is_none() {
            return false;
        }
        let ra = ((a.0 - bounds.left) as u32, (a.1 - bounds.top) as u32, a.2 as u32, a.3 as u32);
        let rb = b.map(|r| ((r.0 - bounds.left) as u32, (r.1 - bounds.top) as u32, r.2 as u32, r.3 as u32));
        let timeout_ms = if self
            .last_live_present_at
            .is_some_and(|at| at.elapsed() < Duration::from_millis(250))
        {
            0
        } else {
            1
        };
        let acquired = unsafe { self.acquire_dxgi_texture(timeout_ms) };
        match acquired {
            Ok(Ok(tex)) => unsafe {
                let missing = windows::Win32::Foundation::E_FAIL;
                let now = Instant::now();
                self.last_live_present_at = Some(now);
                self.consecutive_timeouts = 0;
                self.watchdog_resets = 0;

                let mut desc = D3D11_TEXTURE2D_DESC::default();
                tex.GetDesc(&mut desc);
                let valid_box = |r: (u32, u32, u32, u32)| {
                    r.2 > 0
                        && r.3 > 0
                        && r.0.saturating_add(r.2) <= desc.Width
                        && r.1.saturating_add(r.3) <= desc.Height
                };
                if !valid_box(ra) || rb.is_some_and(|r| !valid_box(r)) {
                    drop(tex);
                    if let Some(dupl) = self.dupl.as_ref() {
                        let _ = dupl.ReleaseFrame();
                    }
                    self.bounds_mismatch_streak = self.bounds_mismatch_streak.saturating_add(1);
                    if self.bounds_mismatch_streak >= 3 {
                        self.handle_dxgi_error(DXGI_ERROR_ACCESS_LOST);
                    }
                    return false;
                }
                self.bounds_mismatch_streak = 0;

                let res = (|| -> Result<(), windows::core::HRESULT> {
                    let dev = self.device.as_ref().ok_or(missing)?.clone();
                    if update_shadow {
                        let needs_new_shadow = self.gpu_shadow.as_ref().is_none_or(|(w, h, fmt, _)| {
                            *w != desc.Width || *h != desc.Height || *fmt != desc.Format
                        });
                        if needs_new_shadow {
                            let mut sdesc = desc;
                            sdesc.Usage = D3D11_USAGE_DEFAULT;
                            sdesc.BindFlags = 0;
                            sdesc.CPUAccessFlags = 0;
                            sdesc.MiscFlags = 0;
                            let mut sh = None;
                            dev.CreateTexture2D(&sdesc, None, Some(&mut sh))
                                .map_err(|e| e.code())?;
                            self.gpu_shadow = sh.map(|t| (desc.Width, desc.Height, desc.Format, t));
                        }
                    }
                    let stg_a = Self::ensure_staging_slot(
                        &dev,
                        &mut self.hud_async_a,
                        desc,
                        ra.2,
                        ra.3,
                        desc.Width,
                        desc.Height,
                    )?;
                    let stg_b = if let Some(r) = rb {
                        Some(Self::ensure_staging_slot(
                            &dev,
                            &mut self.hud_async_b,
                            desc,
                            r.2,
                            r.3,
                            desc.Width,
                            desc.Height,
                        )?)
                    } else {
                        None
                    };
                    let ctx = self.context.as_ref().ok_or(missing)?;
                    if update_shadow {
                        if let Some((_, _, _, shadow)) = self.gpu_shadow.as_ref() {
                            ctx.CopyResource(shadow, &tex);
                        }
                    }
                    let box_a = D3D11_BOX {
                        left: ra.0,
                        top: ra.1,
                        front: 0,
                        right: ra.0 + ra.2,
                        bottom: ra.1 + ra.3,
                        back: 1,
                    };
                    ctx.CopySubresourceRegion(&stg_a, 0, 0, 0, 0, &tex, 0, Some(&box_a));
                    if let (Some(r), Some(sb)) = (rb, stg_b.as_ref()) {
                        let box_b = D3D11_BOX {
                            left: r.0,
                            top: r.1,
                            front: 0,
                            right: r.0 + r.2,
                            bottom: r.1 + r.3,
                            back: 1,
                        };
                        ctx.CopySubresourceRegion(sb, 0, 0, 0, 0, &tex, 0, Some(&box_b));
                    }
                    ctx.Flush();
                    Ok(())
                })();
                // Release the DXGI desktop surface IMMEDIATELY after queueing async GPU copies!
                drop(tex);
                if let Some(dupl) = self.dupl.as_ref() {
                    let _ = dupl.ReleaseFrame();
                }
                if let Err(code) = res {
                    self.handle_dxgi_error(code);
                    return false;
                }

                self.present_seq = self.present_seq.wrapping_add(1).max(1);
                self.last_frame = None;
                if update_shadow {
                    self.gpu_shadow_at = Some(now);
                    self.gpu_shadow_verified_at = Some(now);
                    self.gpu_shadow_seq = self.present_seq;
                } else {
                    self.gpu_shadow_verified_at = None;
                }
                self.hud_async_pending = Some(PendingHudAsync {
                    roi_a: ra,
                    roi_b: rb,
                    desktop: bounds,
                    fmt: desc.Format,
                    captured_at: now,
                    seq: self.present_seq,
                });
                true
            },
            Ok(Err(_)) => {
                let _ = self.maybe_recover_wedged_dxgi();
                false
            }
            Err(code) => {
                self.handle_dxgi_error(code);
                false
            }
        }
    }

    /// Non-blocking 4 Hz HUD (+ optional Right Hex) capture phase 2:
    /// maps the completed staging texture(s) with `D3D11_MAP_FLAG_DO_NOT_WAIT` (0 ms GPU stall!).
    pub fn try_read_hud_strips_async(&mut self) -> AsyncHudReadback {
        let Some(pending) = self.hud_async_pending else {
            return AsyncHudReadback::None;
        };
        if pending.captured_at.elapsed() > Duration::from_millis(260) {
            self.hud_async_pending = None;
            return AsyncHudReadback::None;
        }
        let Some(ctx) = self.context.clone() else {
            self.hud_async_pending = None;
            return AsyncHudReadback::None;
        };
        let Some(stg_a) = self.hud_async_a.as_ref().map(|t| t.3.clone()) else {
            self.hud_async_pending = None;
            return AsyncHudReadback::None;
        };
        let stg_b = if pending.roi_b.is_some() {
            match self.hud_async_b.as_ref().map(|t| t.3.clone()) {
                Some(t) => Some(t),
                None => {
                    self.hud_async_pending = None;
                    return AsyncHudReadback::None;
                }
            }
        } else {
            None
        };
        unsafe {
            // Check `stg_b` FIRST when paired: because `CopySubresourceRegion(stg_b)` was enqueued
            // after `stg_a` on the immediate FIFO context, `stg_b` ready implies `stg_a` is ready!
            let fb = if let (Some(rb), Some(sb)) = (pending.roi_b, stg_b.as_ref()) {
                let mut mapped_b = D3D11_MAPPED_SUBRESOURCE::default();
                match ctx.Map(
                    sb,
                    0,
                    D3D11_MAP_READ,
                    D3D11_MAP_FLAG_DO_NOT_WAIT.0 as u32,
                    Some(&mut mapped_b),
                ) {
                    Ok(()) => {
                        let res = self.unpack_mapped_surface(
                            &mapped_b,
                            pending.fmt,
                            rb.2,
                            rb.3,
                            pending.desktop.left + rb.0 as i32,
                            pending.desktop.top + rb.1 as i32,
                            pending.captured_at,
                            pending.seq,
                        );
                        ctx.Unmap(sb, 0);
                        match res {
                            Ok(f) => Some(f),
                            Err(code) => {
                                self.hud_async_pending = None;
                                self.handle_dxgi_error(code);
                                return AsyncHudReadback::None;
                            }
                        }
                    }
                    Err(e) if e.code() == DXGI_ERROR_WAS_STILL_DRAWING => {
                        return AsyncHudReadback::Pending;
                    }
                    Err(e) => {
                        self.hud_async_pending = None;
                        self.handle_dxgi_error(e.code());
                        return AsyncHudReadback::None;
                    }
                }
            } else {
                None
            };

            let mut mapped_a = D3D11_MAPPED_SUBRESOURCE::default();
            match ctx.Map(
                &stg_a,
                0,
                D3D11_MAP_READ,
                D3D11_MAP_FLAG_DO_NOT_WAIT.0 as u32,
                Some(&mut mapped_a),
            ) {
                Ok(()) => {
                    let res = self.unpack_mapped_surface(
                        &mapped_a,
                        pending.fmt,
                        pending.roi_a.2,
                        pending.roi_a.3,
                        pending.desktop.left + pending.roi_a.0 as i32,
                        pending.desktop.top + pending.roi_a.1 as i32,
                        pending.captured_at,
                        pending.seq,
                    );
                    ctx.Unmap(&stg_a, 0);
                    self.hud_async_pending = None;
                    match res {
                        Ok(fa) => AsyncHudReadback::Ready(fa, fb),
                        Err(code) => {
                            self.handle_dxgi_error(code);
                            AsyncHudReadback::None
                        }
                    }
                }
                Err(e) if e.code() == DXGI_ERROR_WAS_STILL_DRAWING => AsyncHudReadback::Pending,
                Err(e) => {
                    self.hud_async_pending = None;
                    self.handle_dxgi_error(e.code());
                    AsyncHudReadback::None
                }
            }
        }
    }

    /// Captures two screen strips (e.g., Left HUD + Right Hex) from ONE DXGI acquire using TWO
    /// tight GPU `CopySubresourceRegion` readbacks — avoiding full-4K union copies (~75% less PCIe
    /// bandwidth) and never falling back to black GDI on a healthy DXGI WAIT_TIMEOUT!
    pub fn capture_hud_strips_pair(
        &mut self,
        a: (i32, i32, i32, i32),
        b: (i32, i32, i32, i32),
    ) -> (Frame, Frame) {
        if a.2 <= 0 || a.3 <= 0 || b.2 <= 0 || b.3 <= 0 {
            return (Frame::empty(), Frame::empty());
        }
        if self.client_needs_gdi {
            return (
                capture_gdi_rect(a.0, a.1, a.2, a.3),
                capture_gdi_rect(b.0, b.1, b.2, b.3),
            );
        }
        if let Some(ref cached) = self.last_frame {
            if let (Some(fa), Some(fb)) = (
                recent_roi(cached, a.0, a.1, a.2, a.3),
                recent_roi(cached, b.0, b.1, b.2, b.3),
            ) {
                return (fa, fb);
            }
        }
        let ux = a.0.min(b.0);
        let uy = a.1.min(b.1);
        let ur = (a.0 + a.2).max(b.0 + b.2);
        let ub = (a.1 + a.3).max(b.1 + b.3);
        let Some(bounds) = self.output_for(ux, uy, ur - ux, ub - uy) else {
            return (
                capture_gdi_rect(a.0, a.1, a.2, a.3),
                capture_gdi_rect(b.0, b.1, b.2, b.3),
            );
        };
        self.ensure_dxgi();
        if self.dupl.is_some() {
            let ra = ((a.0 - bounds.left) as u32, (a.1 - bounds.top) as u32, a.2 as u32, a.3 as u32);
            let rb = ((b.0 - bounds.left) as u32, (b.1 - bounds.top) as u32, b.2 as u32, b.3 as u32);
            match self.acquire_into_gpu_shadow(2) {
                Ok(AcquireOutcome::NewFrame) => match self.readback_shadow_pair(ra, rb) {
                    Ok((fa, fb)) => return (fa, fb),
                    Err(code) => self.handle_dxgi_error(code),
                },
                Ok(AcquireOutcome::NoChangeTimeout) => {
                    if self.shadow_matches_latest_present()
                        && self.gpu_shadow_at.is_some_and(|at| at.elapsed() <= Duration::from_millis(300))
                    {
                        match self.readback_shadow_pair(ra, rb) {
                            Ok((fa, fb)) => return (fa, fb),
                            Err(code) => self.handle_dxgi_error(code),
                        }
                    }
                    let _ = self.maybe_recover_wedged_dxgi();
                    return (Frame::empty(), Frame::empty());
                }
                Ok(AcquireOutcome::Exhausted) => {
                    let _ = self.maybe_recover_wedged_dxgi();
                    return (Frame::empty(), Frame::empty());
                }
                Err(code) => self.handle_dxgi_error(code),
            }
        }
        (
            capture_gdi_rect(a.0, a.1, a.2, a.3),
            capture_gdi_rect(b.0, b.1, b.2, b.3),
        )
    }

    /// Reads a tight ROI straight from the already-acquired VRAM `gpu_shadow` (~0.15ms, zero extra
    /// `AcquireNextFrame` wait!) preserving the REAL `gpu_shadow_at` timestamp so callers (Map intro
    /// dedup, Endgame epoch guards) never mistake an unchanged shadow for a brand-new capture!
    pub fn read_last_shadow_roi(&mut self, x: i32, y: i32, w: i32, h: i32) -> Frame {
        if w <= 0 || h <= 0 {
            return Frame::empty();
        }
        if self.client_needs_gdi {
            return capture_gdi_rect(x, y, w, h);
        }
        if let Some(ref cached) = self.last_frame {
            if let Some(roi) = recent_roi(cached, x, y, w, h) {
                return roi;
            }
        }
        let Some(bounds) = self.output_for(x, y, w, h) else {
            return capture_gdi_rect(x, y, w, h);
        };
        if self.dupl.is_some()
            && self.gpu_shadow.is_some()
            && self.gpu_shadow_at.is_some_and(|at| at.elapsed() <= Duration::from_millis(450))
        {
            let roi = ((x - bounds.left) as u32, (y - bounds.top) as u32, w as u32, h as u32);
            if let Ok(f) = self.readback_shadow_region(Some(roi), false) {
                return f;
            }
        }
        let fresh = self.capture_hud_strip(x, y, w, h);
        if fresh.is_valid() {
            return fresh;
        }
        // Static loading/lobby/endgame screens can legitimately time out DXGI past 450ms;
        // read back only the tight ROI from fresh VRAM shadow (or one-shot GDI on cold start)
        // instead of stalling on an empty frame or allocating a full-desktop 8-33 MiB buffer.
        if self.shadow_is_fresh() {
            let roi = ((x - bounds.left) as u32, (y - bounds.top) as u32, w as u32, h as u32);
            if let Ok(f) = self.readback_shadow_region(Some(roi), false) {
                return f;
            }
        } else if self.gpu_shadow.is_none() {
            return capture_gdi_rect(x, y, w, h);
        }
        fresh
    }

    /// Reads back only the HUD strip into its own staging texture while keeping the full desktop
    /// fresh in VRAM `gpu_shadow` for any subsequent Tab, Endgame, or Map capture!
    pub fn capture_hud_strip(&mut self, x: i32, y: i32, w: i32, h: i32) -> Frame {
        if w <= 0 || h <= 0 {
            return Frame::empty();
        }
        if self.client_needs_gdi {
            return capture_gdi_rect(x, y, w, h);
        }
        if let Some(roi) = self.last_frame.as_ref().and_then(|frame| recent_roi(frame, x, y, w, h)) {
            return roi;
        }
        let Some(bounds) = self.output_for(x, y, w, h) else {
            return capture_gdi_rect(x, y, w, h);
        };
        self.ensure_dxgi();
        if self.dupl.is_some() {
            let roi = ((x - bounds.left) as u32, (y - bounds.top) as u32, w as u32, h as u32);
            // Use 8ms on the very first acquire after a fresh DXGI reset/Alt-Tab so initial desktop
            // metadata + next VSync present is caught cleanly; keep steady-state polling at 2ms.
            let poll_ms = if self.gpu_shadow.is_none() { 8 } else { 2 };
            match self.acquire_into_gpu_shadow(poll_ms) {
                Ok(AcquireOutcome::NewFrame) => match self.readback_shadow_region(Some(roi), false) {
                    Ok(f) => return f,
                    Err(code) => self.handle_dxgi_error(code),
                },
                Ok(AcquireOutcome::NoChangeTimeout) => {
                    let _ = self.maybe_recover_wedged_dxgi();
                    return Frame::empty();
                }
                Ok(AcquireOutcome::Exhausted) => {
                    let _ = self.maybe_recover_wedged_dxgi();
                    return Frame::empty();
                }
                Err(code) => self.handle_dxgi_error(code),
            }
        }
        capture_gdi_rect(x, y, w, h)
    }

    /// Acquires the next DXGI desktop present, draining pointer-only gaming-mouse updates
    /// (`LastPresentTime == 0 && AccumulatedFrames == 0`) up to the time budget without dropping frames.
    unsafe fn acquire_dxgi_texture(
        &mut self,
        timeout_ms: u32,
    ) -> Result<Result<ID3D11Texture2D, AcquireOutcome>, windows::core::HRESULT> {
        let missing = windows::Win32::Foundation::E_FAIL;
        let dupl = self.dupl.as_ref().ok_or(missing)?;
        let deadline = Instant::now() + Duration::from_millis(timeout_ms as u64);
        // High-polling (500–8000 Hz) mice emit many cursor-only packets per frame; drain them
        // cleanly without premature exhaustion even on 0ms non-blocking polls!
        let max_tries = if timeout_ms == 0 { 64 } else { 256 };
        let mut resource = None;
        let mut got_frame = false;
        for _ in 0..max_tries {
            let rem_ms = if timeout_ms == 0 {
                0
            } else {
                deadline
                    .saturating_duration_since(Instant::now())
                    .as_millis()
                    .min(timeout_ms as u128) as u32
            };
            let mut info = DXGI_OUTDUPL_FRAME_INFO::default();
            resource = None;
            match dupl.AcquireNextFrame(rem_ms, &mut info, &mut resource) {
                Ok(()) => {}
                Err(e) => {
                    if e.code() == DXGI_ERROR_WAIT_TIMEOUT {
                        if timeout_ms > 0 {
                            self.consecutive_timeouts = self.consecutive_timeouts.saturating_add(1);
                            if self.shadow_is_fresh() {
                                self.gpu_shadow_verified_at = Some(Instant::now());
                            }
                        }
                        return Ok(Err(AcquireOutcome::NoChangeTimeout));
                    }
                    return Err(e.code());
                }
            }
            if info.LastPresentTime == 0 && info.AccumulatedFrames == 0 {
                let _ = dupl.ReleaseFrame();
                if timeout_ms > 0 && Instant::now() >= deadline {
                    self.consecutive_timeouts = self.consecutive_timeouts.saturating_add(1);
                    return Ok(Err(AcquireOutcome::Exhausted));
                }
                continue;
            }
            got_frame = true;
            break;
        }
        if !got_frame {
            if timeout_ms > 0 {
                self.consecutive_timeouts = self.consecutive_timeouts.saturating_add(1);
            }
            return Ok(Err(AcquireOutcome::Exhausted));
        }
        let tex: ID3D11Texture2D = match resource.ok_or(missing).and_then(|r| r.cast().map_err(|e| e.code())) {
            Ok(t) => t,
            Err(code) => {
                let _ = dupl.ReleaseFrame();
                return Err(code);
            }
        };
        Ok(Ok(tex))
    }

    /// Acquires the next DXGI desktop present and copies it VRAM-to-VRAM into `self.gpu_shadow`
    /// before releasing the DXGI frame.
    fn acquire_into_gpu_shadow(&mut self, timeout_ms: u32) -> Result<AcquireOutcome, windows::core::HRESULT> {
        unsafe {
            let missing = windows::Win32::Foundation::E_FAIL;
            let tex = match self.acquire_dxgi_texture(timeout_ms)? {
                Ok(t) => t,
                Err(outcome) => return Ok(outcome),
            };
            let res = (|| -> Result<(), windows::core::HRESULT> {
                let mut desc = D3D11_TEXTURE2D_DESC::default();
                tex.GetDesc(&mut desc);
                let needs_new_shadow = self.gpu_shadow.as_ref().is_none_or(|(w, h, fmt, _)| {
                    *w != desc.Width || *h != desc.Height || *fmt != desc.Format
                });
                if needs_new_shadow {
                    let mut sdesc = desc;
                    sdesc.Usage = D3D11_USAGE_DEFAULT;
                    sdesc.BindFlags = 0;
                    sdesc.CPUAccessFlags = 0;
                    sdesc.MiscFlags = 0;
                    let mut sh = None;
                    self.device
                        .as_ref()
                        .ok_or(missing)?
                        .CreateTexture2D(&sdesc, None, Some(&mut sh))
                        .map_err(|e| e.code())?;
                    self.gpu_shadow = sh.map(|t| (desc.Width, desc.Height, desc.Format, t));
                }
                let (_, _, _, shadow) = self.gpu_shadow.as_ref().ok_or(missing)?;
                let ctx = self.context.as_ref().ok_or(missing)?;
                ctx.CopyResource(shadow, &tex);
                let now = Instant::now();
                self.gpu_shadow_at = Some(now);
                self.gpu_shadow_verified_at = Some(now);
                self.last_live_present_at = Some(now);
                self.consecutive_timeouts = 0;
                self.watchdog_resets = 0;
                self.present_seq = self.present_seq.wrapping_add(1).max(1);
                self.gpu_shadow_seq = self.present_seq;
                self.last_frame = None;
                Ok(())
            })();
            drop(tex);
            if let Some(dupl) = self.dupl.as_ref() {
                let _ = dupl.ReleaseFrame();
            }
            res.map(|()| AcquireOutcome::NewFrame)
        }
    }

    /// Zero-stall double-buffered async ROI poll (used by 65ms Pablo chase scanning):
    /// 1. Acquires the next DXGI desktop present, enqueues ONLY `CopySubresourceRegion(roi)` into
    /// `poll_ring[write_idx]`, calls `Flush()`, and IMMEDIATELY releases `dupl.ReleaseFrame()` (<50 µs!).
    /// 2. Reads back the PREVIOUS slot via `D3D11_MAP_FLAG_DO_NOT_WAIT` (0 ms GPU pipeline stall!).
    /// Never holds `IDXGIOutputDuplication` locked across `ctx.Map` or stalls DBD's DX12 queue!
    fn acquire_direct_roi(
        &mut self,
        roi: (u32, u32, u32, u32),
        timeout_ms: u32,
    ) -> Result<Option<Frame>, windows::core::HRESULT> {
        let (_, desktop) = self.output.ok_or(windows::Win32::Foundation::E_FAIL)?;
        unsafe {
            let missing = windows::Win32::Foundation::E_FAIL;
            let acquired = self.acquire_dxgi_texture(timeout_ms)?;

            let mut wrote_new = false;
            if let Ok(tex) = acquired {
                let now = Instant::now();
                self.last_live_present_at = Some(now);
                self.consecutive_timeouts = 0;
                self.watchdog_resets = 0;

                let mut desc = D3D11_TEXTURE2D_DESC::default();
                tex.GetDesc(&mut desc);
                let (rx, ry, rw, rh) = roi;
                let out_of_bounds = rw == 0
                    || rh == 0
                    || rx.saturating_add(rw) > desc.Width
                    || ry.saturating_add(rh) > desc.Height;
                if out_of_bounds {
                    drop(tex);
                    if let Some(dupl) = self.dupl.as_ref() {
                        let _ = dupl.ReleaseFrame();
                    }
                    self.bounds_mismatch_streak = self.bounds_mismatch_streak.saturating_add(1);
                    if self.bounds_mismatch_streak >= 3 {
                        return Err(DXGI_ERROR_ACCESS_LOST);
                    }
                    return Ok(None);
                }
                self.bounds_mismatch_streak = 0;

                let write_idx = self.poll_write_idx;
                let dev = self.device.as_ref().ok_or(missing)?.clone();
                let copy_res = Self::ensure_staging_slot(
                    &dev,
                    &mut self.poll_ring[write_idx].tex,
                    desc,
                    rw,
                    rh,
                    desc.Width,
                    desc.Height,
                )
                .and_then(|dst| {
                    let ctx = self.context.as_ref().ok_or(missing)?;
                    let bounds = D3D11_BOX {
                        left: rx,
                        top: ry,
                        front: 0,
                        right: rx + rw,
                        bottom: ry + rh,
                        back: 1,
                    };
                    ctx.CopySubresourceRegion(&dst, 0, 0, 0, 0, &tex, 0, Some(&bounds));
                    ctx.Flush();
                    Ok(())
                });
                // Release the DXGI desktop surface IMMEDIATELY after queueing the async GPU copy!
                drop(tex);
                if let Some(dupl) = self.dupl.as_ref() {
                    let _ = dupl.ReleaseFrame();
                }
                copy_res?;

                self.present_seq = self.present_seq.wrapping_add(1).max(1);
                // Preserve `gpu_shadow_at` for Map/Endgame shadow reuse while advancing `present_seq`
                // and clearing `gpu_shadow_verified_at` so Tab/Bloodweb `NoChangeTimeout` guards stay strict.
                self.gpu_shadow_verified_at = None;
                self.last_frame = None;
                self.poll_ring[write_idx].pending = Some(PendingPollReadback {
                    roi,
                    desktop,
                    fmt: desc.Format,
                    captured_at: now,
                    seq: self.present_seq,
                });
                self.poll_write_idx = 1 - write_idx;
                wrote_new = true;
            }

            // Read back the older completed ring slot with DO_NOT_WAIT (zero GPU stall!).
            let read_idx = if wrote_new {
                self.poll_write_idx
            } else {
                1 - self.poll_write_idx
            };
            let Some(pending) = self.poll_ring[read_idx].pending else {
                return Ok(None);
            };
            if pending.roi != roi
                || pending.seq < self.gpu_shadow_seq
                || pending.captured_at.elapsed() > Duration::from_millis(260)
            {
                self.poll_ring[read_idx].pending = None;
                return Ok(None);
            }
            let Some((_, _, _, stg)) = self.poll_ring[read_idx].tex.as_ref().map(|t| (t.0, t.1, t.2, t.3.clone())) else {
                self.poll_ring[read_idx].pending = None;
                return Ok(None);
            };
            let ctx = self.context.as_ref().ok_or(missing)?.clone();
            let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
            match ctx.Map(
                &stg,
                0,
                D3D11_MAP_READ,
                D3D11_MAP_FLAG_DO_NOT_WAIT.0 as u32,
                Some(&mut mapped),
            ) {
                Ok(()) => {
                    let frame_res = self.unpack_mapped_surface(
                        &mapped,
                        pending.fmt,
                        pending.roi.2,
                        pending.roi.3,
                        pending.desktop.left + pending.roi.0 as i32,
                        pending.desktop.top + pending.roi.1 as i32,
                        pending.captured_at,
                        pending.seq,
                    );
                    ctx.Unmap(&stg, 0);
                    self.poll_ring[read_idx].pending = None;
                    frame_res.map(Some)
                }
                Err(e) if e.code() == DXGI_ERROR_WAS_STILL_DRAWING => Ok(None),
                Err(e) => {
                    self.poll_ring[read_idx].pending = None;
                    Err(e.code())
                }
            }
        }
    }

    /// Batches two GPU ROI copies (`hud_staging` + `hud_staging_b`) from `self.gpu_shadow`
    /// before mapping either texture, halving GPU synchronization round-trips on paired Left+Right HUD scans.
    fn readback_shadow_pair(
        &mut self,
        ra: (u32, u32, u32, u32),
        rb: (u32, u32, u32, u32),
    ) -> Result<(Frame, Frame), windows::core::HRESULT> {
        let (_, desktop) = self.output.ok_or(windows::Win32::Foundation::E_FAIL)?;
        unsafe {
            let missing = windows::Win32::Foundation::E_FAIL;
            let shadow = self
                .gpu_shadow
                .as_ref()
                .map(|(_, _, _, t)| t.clone())
                .ok_or(missing)?;
            let captured_at = self.gpu_shadow_at.unwrap_or_else(Instant::now);
            let seq = self.gpu_shadow_seq;
            let mut desc = D3D11_TEXTURE2D_DESC::default();
            shadow.GetDesc(&mut desc);
            let sw = desc.Width;
            let sh = desc.Height;
            let valid_box = |r: (u32, u32, u32, u32)| {
                r.2 > 0 && r.3 > 0 && r.0.saturating_add(r.2) <= sw && r.1.saturating_add(r.3) <= sh
            };
            if !valid_box(ra) || !valid_box(rb) {
                self.bounds_mismatch_streak = self.bounds_mismatch_streak.saturating_add(1);
                if self.bounds_mismatch_streak >= 3 {
                    return Err(DXGI_ERROR_ACCESS_LOST);
                }
                return Ok((Frame::empty(), Frame::empty()));
            }
            self.bounds_mismatch_streak = 0;

            let dev = self.device.as_ref().ok_or(missing)?.clone();
            let stg_a = Self::ensure_staging_slot(&dev, &mut self.hud_staging, desc, ra.2, ra.3, sw, sh)?;
            let stg_b = Self::ensure_staging_slot(&dev, &mut self.hud_staging_b, desc, rb.2, rb.3, sw, sh)?;
            let ctx = self.context.as_ref().ok_or(missing)?.clone();
            let box_a = D3D11_BOX { left: ra.0, top: ra.1, front: 0, right: ra.0 + ra.2, bottom: ra.1 + ra.3, back: 1 };
            let box_b = D3D11_BOX { left: rb.0, top: rb.1, front: 0, right: rb.0 + rb.2, bottom: rb.1 + rb.3, back: 1 };
            ctx.CopySubresourceRegion(&stg_a, 0, 0, 0, 0, &shadow, 0, Some(&box_a));
            ctx.CopySubresourceRegion(&stg_b, 0, 0, 0, 0, &shadow, 0, Some(&box_b));

            let mut mapped_a = D3D11_MAPPED_SUBRESOURCE::default();
            ctx.Map(&stg_a, 0, D3D11_MAP_READ, 0, Some(&mut mapped_a))
                .map_err(|e| e.code())?;
            let fa = self.unpack_mapped_surface(
                &mapped_a,
                desc.Format,
                ra.2,
                ra.3,
                desktop.left + ra.0 as i32,
                desktop.top + ra.1 as i32,
                captured_at,
                seq,
            );
            ctx.Unmap(&stg_a, 0);
            let fa = fa?;

            let mut mapped_b = D3D11_MAPPED_SUBRESOURCE::default();
            ctx.Map(&stg_b, 0, D3D11_MAP_READ, 0, Some(&mut mapped_b))
                .map_err(|e| e.code())?;
            let fb = self.unpack_mapped_surface(
                &mapped_b,
                desc.Format,
                rb.2,
                rb.3,
                desktop.left + rb.0 as i32,
                desktop.top + rb.1 as i32,
                captured_at,
                seq,
            );
            ctx.Unmap(&stg_b, 0);
            let fb = fb?;
            Ok((fa, fb))
        }
    }

    unsafe fn ensure_staging_slot(
        device: &ID3D11Device,
        slot: &mut Option<(u32, u32, u32, ID3D11Texture2D)>,
        desc: D3D11_TEXTURE2D_DESC,
        width: u32,
        height: u32,
        max_w: u32,
        max_h: u32,
    ) -> Result<ID3D11Texture2D, windows::core::HRESULT> {
        let fmt_raw = desc.Format.0 as u32;
        if slot.as_ref().is_none_or(|(w, h, f, _)| *w < width || *h < height || *f != fmt_raw) {
            let (alloc_w, alloc_h) = match slot.as_ref() {
                Some((pw, ph, pf, _)) if *pf == fmt_raw => ((*pw).max(width).min(max_w), (*ph).max(height).min(max_h)),
                _ => (width, height),
            };
            let mut sdesc = desc;
            sdesc.Width = alloc_w;
            sdesc.Height = alloc_h;
            sdesc.Usage = D3D11_USAGE_STAGING;
            sdesc.BindFlags = 0;
            sdesc.CPUAccessFlags = D3D11_CPU_ACCESS_READ.0 as u32;
            sdesc.MiscFlags = 0;
            let mut stg = None;
            device
                .CreateTexture2D(&sdesc, None, Some(&mut stg))
                .map_err(|e| e.code())?;
            let stg = stg.ok_or(windows::Win32::Foundation::E_FAIL)?;
            *slot = Some((alloc_w, alloc_h, fmt_raw, stg));
        }
        slot.as_ref()
            .map(|(_, _, _, t)| t.clone())
            .ok_or(windows::Win32::Foundation::E_FAIL)
    }

    /// Reads back either the full desktop (`region == None`) or a tight subregion (`region == Some`)
    /// from VRAM `self.gpu_shadow`, recycling BGRA buffers to eliminate `VirtualAlloc` / TLB churn.
    fn readback_shadow_region(
        &mut self,
        region: Option<(u32, u32, u32, u32)>,
        verified_live_now: bool,
    ) -> Result<Frame, windows::core::HRESULT> {
        let (_, desktop) = self.output.ok_or(windows::Win32::Foundation::E_FAIL)?;
        unsafe {
            let missing = windows::Win32::Foundation::E_FAIL;
            let shadow = self
                .gpu_shadow
                .as_ref()
                .map(|(_, _, _, t)| t.clone())
                .ok_or(missing)?;
            let captured_at = if verified_live_now {
                Instant::now()
            } else {
                self.gpu_shadow_at.unwrap_or_else(Instant::now)
            };
            let seq = self.gpu_shadow_seq;
            let mut desc = D3D11_TEXTURE2D_DESC::default();
            shadow.GetDesc(&mut desc);
            self.readback_texture_region(&shadow, desc, region, desktop, captured_at, seq)
        }
    }

    unsafe fn readback_texture_region(
        &mut self,
        source: &ID3D11Texture2D,
        desc: D3D11_TEXTURE2D_DESC,
        region: Option<(u32, u32, u32, u32)>,
        desktop: RECT,
        captured_at: Instant,
        seq: u64,
    ) -> Result<Frame, windows::core::HRESULT> {
        let missing = windows::Win32::Foundation::E_FAIL;
        let sw = desc.Width;
        let sh = desc.Height;
        let fmt = desc.Format;
        let fmt_raw = fmt.0 as u32;

        // Full-monitor sub-regions reuse `self.staging` instead of allocating a duplicate
        // full-screen staging texture in `self.hud_staging`.
        let region = region.filter(|&(rx, ry, rw, rh)| !(rx == 0 && ry == 0 && rw == sw && rh == sh));
        let (x, y, width, height) = region.unwrap_or((0, 0, sw, sh));
        if width == 0 || height == 0 || x.saturating_add(width) > sw || y.saturating_add(height) > sh {
            // Allow 2 transient mode/DPI mismatch frames without thrashing D3D11, then force a clean
            // DXGI + output rebuild so post-Alt-Tab resolution/DPI shifts can NEVER stick returning empty!
            self.bounds_mismatch_streak = self.bounds_mismatch_streak.saturating_add(1);
            if self.bounds_mismatch_streak >= 3 {
                return Err(DXGI_ERROR_ACCESS_LOST);
            }
            return Ok(Frame::empty());
        }
        self.bounds_mismatch_streak = 0;

        let stg = if region.is_some() {
            let dev = self.device.as_ref().ok_or(missing)?.clone();
            let stg = Self::ensure_staging_slot(&dev, &mut self.hud_staging, desc, width, height, sw, sh)?;
            let ctx = self.context.as_ref().ok_or(missing)?;
            let bounds = D3D11_BOX {
                left: x,
                top: y,
                front: 0,
                right: x + width,
                bottom: y + height,
                back: 1,
            };
            ctx.CopySubresourceRegion(&stg, 0, 0, 0, 0, source, 0, Some(&bounds));
            stg
        } else {
            if self.staging.is_none()
                || self.staging_w != sw
                || self.staging_h != sh
                || self.staging_fmt != fmt_raw
            {
                let mut sdesc = desc;
                sdesc.Usage = D3D11_USAGE_STAGING;
                sdesc.BindFlags = 0;
                sdesc.CPUAccessFlags = D3D11_CPU_ACCESS_READ.0 as u32;
                sdesc.MiscFlags = 0;
                let mut stg = None;
                self.device
                    .as_ref()
                    .ok_or(missing)?
                    .CreateTexture2D(&sdesc, None, Some(&mut stg))
                    .map_err(|e| e.code())?;
                self.staging = stg;
                self.staging_w = sw;
                self.staging_h = sh;
                self.staging_fmt = fmt_raw;
            }
            let stg = self.staging.as_ref().ok_or(missing)?.clone();
            let ctx = self.context.as_ref().ok_or(missing)?;
            ctx.CopyResource(&stg, source);
            stg
        };

        let ctx = self.context.as_ref().ok_or(missing)?.clone();
        let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
        ctx.Map(&stg, 0, D3D11_MAP_READ, 0, Some(&mut mapped))
            .map_err(|e| e.code())?;
        let out = self.unpack_mapped_surface(
            &mapped,
            fmt,
            width,
            height,
            desktop.left + x as i32,
            desktop.top + y as i32,
            captured_at,
            seq,
        );
        ctx.Unmap(&stg, 0);
        out
    }

    unsafe fn unpack_mapped_surface(
        &mut self,
        mapped: &D3D11_MAPPED_SUBRESOURCE,
        fmt: DXGI_FORMAT,
        width: u32,
        height: u32,
        origin_x: i32,
        origin_y: i32,
        captured_at: Instant,
        seq: u64,
    ) -> Result<Frame, windows::core::HRESULT> {
        let w = width as usize;
        let h = height as usize;
        let needed = w * h * 4;
        let pitch = mapped.RowPitch as usize;
        if mapped.pData.is_null() {
            return Err(windows::Win32::Foundation::E_FAIL);
        }
        let mut buf_arc = self.checkout_bgra_buf(needed);
        let src_base = mapped.pData as *const u8;
        let out_vec = Arc::make_mut(&mut buf_arc);
        out_vec.clear();
        let copy_ok: Result<(), windows::core::HRESULT> = match fmt {
            DXGI_FORMAT_B8G8R8A8_UNORM | DXGI_FORMAT_B8G8R8A8_UNORM_SRGB => {
                let row_bytes = w * 4;
                if pitch < row_bytes {
                    Err(windows::Win32::Foundation::E_FAIL)
                } else {
                    if out_vec.capacity() < needed {
                        out_vec.reserve(needed - out_vec.len());
                    }
                    if pitch == row_bytes {
                        out_vec.extend_from_slice(std::slice::from_raw_parts(src_base, needed));
                    } else {
                        for row in 0..h {
                            out_vec.extend_from_slice(std::slice::from_raw_parts(
                                src_base.add(row * pitch),
                                row_bytes,
                            ));
                        }
                    }
                    Ok(())
                }
            }
            DXGI_FORMAT_R8G8B8A8_UNORM | DXGI_FORMAT_R8G8B8A8_UNORM_SRGB => {
                let row_bytes = w * 4;
                if pitch < row_bytes {
                    Err(windows::Win32::Foundation::E_FAIL)
                } else {
                    out_vec.resize(needed, 0);
                    for row in 0..h {
                        let srow = std::slice::from_raw_parts(src_base.add(row * pitch), row_bytes);
                        let drow = &mut out_vec[row * row_bytes..(row + 1) * row_bytes];
                        for (s, d) in srow.chunks_exact(4).zip(drow.chunks_exact_mut(4)) {
                            d[0] = s[2];
                            d[1] = s[1];
                            d[2] = s[0];
                            d[3] = 255;
                        }
                    }
                    Ok(())
                }
            }
            DXGI_FORMAT_R10G10B10A2_UNORM => {
                let row_bytes = w * 4;
                if pitch < row_bytes {
                    Err(windows::Win32::Foundation::E_FAIL)
                } else {
                    out_vec.resize(needed, 0);
                    for row in 0..h {
                        let srow = std::slice::from_raw_parts(src_base.add(row * pitch), row_bytes);
                        let drow = &mut out_vec[row * row_bytes..(row + 1) * row_bytes];
                        for (s, d) in srow.chunks_exact(4).zip(drow.chunks_exact_mut(4)) {
                            let v = u32::from_le_bytes([s[0], s[1], s[2], s[3]]);
                            let r10 = v & 0x3FF;
                            let g10 = (v >> 10) & 0x3FF;
                            let b10 = (v >> 20) & 0x3FF;
                            d[0] = ((b10 * 255 + 511) / 1023) as u8;
                            d[1] = ((g10 * 255 + 511) / 1023) as u8;
                            d[2] = ((r10 * 255 + 511) / 1023) as u8;
                            d[3] = 255;
                        }
                    }
                    Ok(())
                }
            }
            DXGI_FORMAT_R16G16B16A16_FLOAT => {
                let src_row_bytes = w * 8;
                if pitch < src_row_bytes {
                    Err(windows::Win32::Foundation::E_FAIL)
                } else {
                    let lut = f16_to_srgb_lut();
                    out_vec.resize(needed, 0);
                    for row in 0..h {
                        let srow = std::slice::from_raw_parts(src_base.add(row * pitch), src_row_bytes);
                        let drow = &mut out_vec[row * w * 4..(row + 1) * w * 4];
                        for (s, d) in srow.chunks_exact(8).zip(drow.chunks_exact_mut(4)) {
                            d[0] = lut[u16::from_le_bytes([s[4], s[5]]) as usize];
                            d[1] = lut[u16::from_le_bytes([s[2], s[3]]) as usize];
                            d[2] = lut[u16::from_le_bytes([s[0], s[1]]) as usize];
                            d[3] = 255;
                        }
                    }
                    Ok(())
                }
            }
            _ => Err(windows::Win32::Foundation::E_FAIL),
        };
        if let Err(code) = copy_ok {
            self.checkin_bgra_buf(buf_arc);
            return Err(code);
        }

        let mut out = Frame::from_arc_bgra_at(
            width,
            height,
            Arc::clone(&buf_arc),
            origin_x,
            origin_y,
            captured_at,
        );
        out.present_seq = seq;
        self.checkin_bgra_buf(buf_arc);
        Ok(out)
    }
}

/// 64 KB lookup table converting IEEE-754 half-precision linear scRGB (1.0 = SDR white) to 8-bit sRGB.
/// Replaces 23–90M `powf()` calls/sec on HDR displays with a single O(1) L1/L2 table lookup.
fn f16_to_srgb_lut() -> &'static [u8; 65536] {
    static LUT: std::sync::OnceLock<Box<[u8; 65536]>> = std::sync::OnceLock::new();
    LUT.get_or_init(|| {
        let mut table = vec![0u8; 65536].into_boxed_slice();
        for bits in 0u32..65536 {
            table[bits as usize] = f16_to_srgb_u8(bits as u16);
        }
        table.try_into().unwrap()
    })
}

/// Converts IEEE-754 half-precision linear scRGB (1.0 = SDR white) to 8-bit sRGB for HDR/ReShade capture.
#[inline]
fn f16_to_srgb_u8(bits: u16) -> u8 {
    let sign = (bits >> 15) & 1;
    if sign != 0 {
        return 0;
    }
    let exp = ((bits >> 10) & 0x1F) as i32;
    let mant = (bits & 0x3FF) as u32;
    let lin = if exp == 0 {
        (mant as f32) * (1.0 / 16_777_216.0)
    } else if exp == 31 {
        1.0
    } else {
        let f_bits = (((exp - 15 + 127) as u32) << 23) | (mant << 13);
        f32::from_bits(f_bits)
    };
    let c = lin.clamp(0.0, 1.0);
    let srgb = if c <= 0.003_130_8 {
        c * 12.92
    } else {
        1.055 * c.powf(1.0 / 2.4) - 0.055
    };
    (srgb * 255.0 + 0.5).clamp(0.0, 255.0) as u8
}

pub fn capture_gdi_rect(x: i32, y: i32, w: i32, h: i32) -> Frame {
    if w <= 0 || h <= 0 {
        return Frame::empty();
    }
    let Some(screen) = crate::win_gdi::ScreenDc::acquire() else {
        return Frame::empty();
    };
    let Some(mem) = crate::win_gdi::MemDc::create_compatible(&screen) else {
        return Frame::empty();
    };
    let Some(bmp) = crate::win_gdi::OwnedBitmap::create_compatible(&screen, w, h) else {
        return Frame::empty();
    };
    let copied = {
        let _sel = crate::win_gdi::SelectedObj::select_bitmap(&mem, &bmp);
        unsafe { BitBlt(mem.raw(), 0, 0, w, h, screen.raw(), x, y, SRCCOPY).is_ok() }
    };
    if !copied {
        return Frame::empty();
    }

    let mut bgra = vec![0u8; (w as usize) * (h as usize) * 4];
    let mut bi = BITMAPINFO::default();
    bi.bmiHeader.biSize = std::mem::size_of::<BITMAPINFOHEADER>() as u32;
    bi.bmiHeader.biWidth = w;
    bi.bmiHeader.biHeight = -h; // top-down
    bi.bmiHeader.biPlanes = 1;
    bi.bmiHeader.biBitCount = 32;
    bi.bmiHeader.biCompression = BI_RGB.0;
    let lines = unsafe {
        GetDIBits(
            screen.raw(),
            bmp.raw(),
            0,
            h as u32,
            Some(bgra.as_mut_ptr() as *mut _),
            &mut bi,
            DIB_RGB_COLORS,
        )
    };
    if lines != h {
        return Frame::empty();
    }
    Frame::from_bgra_at(w as u32, h as u32, bgra, x, y, Instant::now())
}

