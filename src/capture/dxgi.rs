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
    IDXGIOutput5, IDXGIOutputDuplication, DXGI_ERROR_ACCESS_LOST, DXGI_ERROR_INVALID_CALL,
    DXGI_ERROR_WAIT_TIMEOUT, DXGI_ERROR_WAS_STILL_DRAWING, DXGI_OUTDUPL_FRAME_INFO,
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

#[link(name = "kernel32")]
extern "system" {
    fn QueryPerformanceCounter(lpPerformanceCount: *mut i64) -> i32;
}

/// Current Windows high-resolution QPC tick (same clock domain as
/// `DXGI_OUTDUPL_FRAME_INFO::LastPresentTime` for exact post-Tab freshness verification).
#[inline]
pub fn query_qpc() -> i64 {
    let mut counter = 0i64;
    unsafe {
        let _ = QueryPerformanceCounter(&mut counter);
    }
    counter
}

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
struct PendingHudAsync {
    rois: [Option<(u32, u32, u32, u32)>; 4],
    desktop: RECT,
    fmt: DXGI_FORMAT,
    captured_at: Instant,
    seq: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AsyncEnqueueResult {
    /// GPU `CopySubresourceRegion` + `Flush()` queued (<50 µs); DXGI frame ownership is retained
    /// until the next `AcquireNextFrame` so DWM tracks dirty rects instead of copying intermediate frames.
    Enqueued,
    /// Healthy DXGI had no new desktop present yet (`WAIT_TIMEOUT` / pointer-only); retry without blocking.
    NoNewFrame,
    /// DXGI unavailable or ROI outside a single monitor; caller may fall back to GDI.
    FallbackGdi,
}

pub struct AsyncHudBatch {
    pub left: Frame,
    pub right: Option<Frame>,
    pub end_roi: Option<Frame>,
    pub map_roi: Option<Frame>,
}

pub enum AsyncHudReadback {
    Ready(Box<AsyncHudBatch>),
    Pending,
    None,
}

#[derive(Clone, Copy)]
struct PendingTabAsync {
    roi: (u32, u32, u32, u32),
    desktop: RECT,
    fmt: DXGI_FORMAT,
    captured_at: Instant,
    seq: u64,
    token: u64,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct CaptureDiagSnapshot {
    pub using_dxgi: bool,
    pub client_needs_gdi: bool,
    pub dxgi_init_failures: u32,
    pub dxgi_access_lost_streak: u32,
    pub watchdog_resets: u32,
    pub consecutive_timeouts: u32,
    pub last_live_frame_age_ms: Option<u64>,
}

pub enum AsyncTabReadback {
    Ready { frame: Frame, token: u64 },
    Pending,
    None,
}

/// DXGI Desktop Duplication capturer (works in DX12 Fullscreen & Borderless Fullscreen)
/// with seamless GDI BitBlt fallback, self-healing timeout watchdog, unified zero-stall async
/// staging batch for periodic HUD/Pablo/Hex/Endgame/Map polling + async Tab ring buffer,
/// and zero-VirtualAlloc BGRA pooling.
pub struct ScreenCapturer {
    pub(super) device: Option<ID3D11Device>,
    pub(super) context: Option<ID3D11DeviceContext>,
    pub(super) device_monitor: Option<HMONITOR>,
    pub(super) dupl: Option<IDXGIOutputDuplication>,
    /// True while we hold ownership of the latest DXGI duplication frame.
    /// Released immediately BEFORE the next `AcquireNextFrame` (Microsoft's recommended pattern)
    /// so Windows DWM tracks dirty rects instead of copying every intermediate game present
    /// into the duplication surface during our 65–105 ms polling gaps.
    pub(super) frame_acquired: bool,
    /// Short startup probes after a fresh duplication session or Alt+Tab.
    pub(super) dupl_init_grace_probes: u8,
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
    /// Unified non-blocking (`D3D11_MAP_FLAG_DO_NOT_WAIT`) staging slots:
    /// `[0]=Left HUD/Pablo, [1]=Right Hex, [2]=Bottom-Right Endgame/Lobby, [3]=Bottom-Left Map Intro`.
    pub(super) hud_async_slots: [Option<(u32, u32, u32, ID3D11Texture2D)>; 4],
    hud_async_pending: Option<PendingHudAsync>,
    /// 2-slot non-blocking (`D3D11_MAP_FLAG_DO_NOT_WAIT`) staging ring for Tab scoreboard captures.
    pub(super) tab_async_slots: [Option<(u32, u32, u32, ID3D11Texture2D)>; 2],
    tab_async_ring: [Option<PendingTabAsync>; 2],
    tab_async_next_slot: usize,
    /// Reusable BGRA pixel buffers split into full-screen (max 4) and ROI (max 10) buckets so
    /// 4K multi-ROI batches + background workers never trigger `VirtualAlloc` / TLB shootdowns.
    pub(super) full_bgra_pool: Vec<Arc<Vec<u8>>>,
    pub(super) roi_bgra_pool: Vec<Arc<Vec<u8>>>,
    pub(super) last_frame: Option<Frame>,
    pub(super) output: Option<(HMONITOR, RECT)>,
    pub(super) client_needs_gdi: bool,
    pub(super) last_dxgi_retry: Instant,
    pub(super) dxgi_defer_until: Option<Instant>,
    pub(super) post_focus_awaiting_present_since: Option<Instant>,
    pub(super) zero_timeout_stall_since: Option<Instant>,
    pub(super) zero_timeout_probe_count: u32,
    pub(super) tab_recovery_reset_occurred: bool,
    pub(super) dxgi_init_failures: u32,
    pub(super) dxgi_access_lost_streak: u32,
    pub using_dxgi: bool,
}

impl Drop for ScreenCapturer {
    fn drop(&mut self) {
        let _ = self.release_acquired_frame();
    }
}

impl ScreenCapturer {
    const SHADOW_MAX_STALE: Duration = Duration::from_millis(2500);
    const WATCHDOG_TIMEOUT_COUNT: u32 = 12;
    const WATCHDOG_STALL_AGE: Duration = Duration::from_millis(2500);
    const WATCHDOG_COOLDOWN: Duration = Duration::from_secs(4);
    pub(super) const TAB_ZERO_TIMEOUT_MIN_PROBES: u32 = 6;
    pub(super) const TAB_ZERO_TIMEOUT_RECOVERY_AGE: Duration = Duration::from_millis(900);
    pub(super) const POST_FOCUS_AWAITING_PRESENT_WINDOW: Duration = Duration::from_millis(2500);

    pub fn new() -> Self {
        Self {
            device: None,
            context: None,
            device_monitor: None,
            dupl: None,
            frame_acquired: false,
            dupl_init_grace_probes: 0,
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
            hud_async_slots: Default::default(),
            hud_async_pending: None,
            tab_async_slots: Default::default(),
            tab_async_ring: Default::default(),
            tab_async_next_slot: 0,
            full_bgra_pool: Vec::with_capacity(Self::FULL_POOL_CAP),
            roi_bgra_pool: Vec::with_capacity(Self::ROI_POOL_CAP),
            last_frame: None,
            output: None,
            client_needs_gdi: false,
            last_dxgi_retry: Instant::now() - Duration::from_secs(10),
            dxgi_defer_until: None,
            post_focus_awaiting_present_since: None,
            zero_timeout_stall_since: None,
            zero_timeout_probe_count: 0,
            tab_recovery_reset_occurred: false,
            dxgi_init_failures: 0,
            dxgi_access_lost_streak: 0,
            using_dxgi: false,
        }
    }

    #[inline]
    fn note_live_present(&mut self, now: Instant) {
        self.last_live_present_at = Some(now);
        self.post_focus_awaiting_present_since = None;
        self.zero_timeout_stall_since = None;
        self.zero_timeout_probe_count = 0;
        self.consecutive_timeouts = 0;
        self.watchdog_resets = 0;
        self.dupl_init_grace_probes = 0;
    }

    fn release_acquired_frame(&mut self) -> Result<(), windows::core::HRESULT> {
        if !self.frame_acquired {
            return Ok(());
        }
        self.frame_acquired = false;
        if let Some(dupl) = self.dupl.as_ref() {
            if let Err(e) = unsafe { dupl.ReleaseFrame() } {
                if e.code() != DXGI_ERROR_INVALID_CALL {
                    return Err(e.code());
                }
            }
        }
        Ok(())
    }

    /// Releases only `IDXGIOutputDuplication` and in-flight frame state while keeping the
    /// `ID3D11Device`, `ID3D11DeviceContext`, and staging textures alive for fast (~1-3ms)
    /// `ACCESS_LOST` recovery after Alt+Tab / fullscreen mode switches!
    fn clear_duplication_only(&mut self) {
        let _ = self.release_acquired_frame();
        self.dupl_init_grace_probes = 0;
        self.last_frame = None;
        self.gpu_shadow = None;
        self.gpu_shadow_at = None;
        self.gpu_shadow_verified_at = None;
        self.gpu_shadow_seq = 0;
        self.consecutive_timeouts = 0;
        self.zero_timeout_stall_since = None;
        self.zero_timeout_probe_count = 0;
        self.bounds_mismatch_streak = 0;
        self.hud_async_pending = None;
        self.tab_async_ring = Default::default();
        self.dupl = None;
        self.using_dxgi = false;
    }

    fn clear_dxgi_objects(&mut self) {
        self.clear_duplication_only();
        self.staging = None;
        self.hud_staging = None;
        self.hud_staging_b = None;
        self.hud_async_slots = Default::default();
        self.tab_async_slots = Default::default();
        self.context = None;
        self.device = None;
        self.device_monitor = None;
        self.staging_w = 0;
        self.staging_h = 0;
        self.staging_fmt = 0;
    }

    pub fn reset_dxgi(&mut self) {
        self.clear_dxgi_objects();
        self.dxgi_init_failures = 0;
        self.dxgi_access_lost_streak = 0;
        self.dxgi_defer_until = None;
        // Allow immediate re-init on the very next capture call (only `handle_dxgi_error` / failed `init_dxgi` sets a backoff).
        self.last_dxgi_retry = Instant::now() - Duration::from_secs(10);
    }

    pub fn defer_dxgi_init(&mut self, delay: Duration) {
        self.dxgi_defer_until = Some(Instant::now() + delay);
    }

    /// Marks that DXGI is recovering after returning focus and has not yet delivered its first
    /// live desktop present, keeping `is_in_transient_dxgi_retry()` true even after `dupl` init
    /// succeeds until a real live present lands (or the bounded recovery window expires).
    pub fn mark_post_focus_recovery(&mut self) {
        self.post_focus_awaiting_present_since = Some(Instant::now());
    }

    pub fn clear_post_focus_recovery(&mut self) {
        self.post_focus_awaiting_present_since = None;
    }

    pub fn take_tab_recovery_reset(&mut self) -> bool {
        std::mem::take(&mut self.tab_recovery_reset_occurred)
    }

    pub fn note_watchdog_reset(&mut self) {
        self.watchdog_resets = self.watchdog_resets.saturating_add(1);
    }

    pub(super) fn is_in_transient_dxgi_retry_at(&self, now: Instant, has_dupl: bool) -> bool {
        if self.client_needs_gdi {
            return false;
        }
        if has_dupl {
            return self.post_focus_awaiting_present_since.is_some_and(|since| {
                now.saturating_duration_since(since) < Self::POST_FOCUS_AWAITING_PRESENT_WINDOW
                    && !self.has_live_present_since(since)
            });
        }
        if self.dxgi_defer_until.is_some_and(|until| now < until) {
            return true;
        }
        (self.dxgi_init_failures > 0 && self.dxgi_init_failures <= 3)
            || (self.dxgi_access_lost_streak > 0 && self.dxgi_access_lost_streak <= 2)
    }

    /// True during brief post-Alt+Tab / mode-switch transient DXGI recovery (including after `dupl`
    /// init succeeds while still awaiting the first live desktop present) so TabCapture stays
    /// alive across verification resets and callers skip all-black GDI `BitBlt` fallback.
    pub fn is_in_transient_dxgi_retry(&self) -> bool {
        self.is_in_transient_dxgi_retry_at(Instant::now(), self.dupl.is_some())
    }

    pub(super) fn note_zero_timeout_tab_miss_at(&mut self, now: Instant, has_dupl: bool) -> bool {
        if !has_dupl {
            self.zero_timeout_stall_since = None;
            self.zero_timeout_probe_count = 0;
            return false;
        }
        let since = *self.zero_timeout_stall_since.get_or_insert(now);
        self.zero_timeout_probe_count = self.zero_timeout_probe_count.saturating_add(1);
        self.zero_timeout_probe_count >= Self::TAB_ZERO_TIMEOUT_MIN_PROBES
            && now.saturating_duration_since(since) >= Self::TAB_ZERO_TIMEOUT_RECOVERY_AGE
            && self
                .last_live_present_at
                .is_none_or(|t| now.saturating_duration_since(t) >= Self::TAB_ZERO_TIMEOUT_RECOVERY_AGE)
            && now.saturating_duration_since(self.last_watchdog_reset) >= Self::WATCHDOG_COOLDOWN
    }

    fn maybe_recover_zero_timeout_tab_stall(&mut self) -> bool {
        let now = Instant::now();
        if !self.note_zero_timeout_tab_miss_at(now, self.dupl.is_some()) {
            return false;
        }
        let probes = self.zero_timeout_probe_count;
        self.last_watchdog_reset = now;
        self.watchdog_resets = self.watchdog_resets.saturating_add(1);
        crate::log_step(&format!(
            "DXGI zero-timeout Tab watchdog: resetting wedged duplication session after {} probes (attempt #{})",
            probes, self.watchdog_resets
        ));
        self.reset_dxgi();
        self.post_focus_awaiting_present_since = Some(now);
        let _ = self.init_dxgi();
        self.tab_recovery_reset_occurred = true;
        true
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

    pub fn clear_watchdog_counter(&mut self) {
        self.watchdog_resets = 0;
    }

    pub fn diag_snapshot(&self) -> CaptureDiagSnapshot {
        CaptureDiagSnapshot {
            using_dxgi: self.using_dxgi,
            client_needs_gdi: self.client_needs_gdi,
            dxgi_init_failures: self.dxgi_init_failures,
            dxgi_access_lost_streak: self.dxgi_access_lost_streak,
            watchdog_resets: self.watchdog_resets,
            consecutive_timeouts: self.consecutive_timeouts,
            last_live_frame_age_ms: self
                .last_live_present_at
                .map(|t| t.elapsed().as_millis().min(u64::MAX as u128) as u64),
        }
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

    /// Threshold separating ROI strips (<= 10 MiB, incl. 4K HUD/Hex/Map strips & 1080p full)
    /// from large 1440p/4K full-screen captures (> 10 MiB).
    pub(super) const FULL_POOL_THRESHOLD: usize = 10 * 1024 * 1024;
    pub(super) const FULL_POOL_CAP: usize = 4;
    pub(super) const ROI_POOL_CAP: usize = 10;

    /// Checkout a recycled BGRA buffer from bucketed pools (0 `VirtualAlloc`/`VirtualFree` syscalls
    /// and 0 cross-core TLB shootdowns during steady-state polling!).
    /// Full-screen captures (max 4) and ROI strips (max 10) never cross-contaminate each other.
    pub(super) fn checkout_bgra_buf(&mut self, len: usize) -> Arc<Vec<u8>> {
        let is_full = len > Self::FULL_POOL_THRESHOLD;
        let (pool, cap_limit) = if is_full {
            (&mut self.full_bgra_pool, Self::FULL_POOL_CAP)
        } else {
            (&mut self.roi_bgra_pool, Self::ROI_POOL_CAP)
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
            (&mut self.full_bgra_pool, Self::FULL_POOL_CAP)
        } else {
            (&mut self.roi_bgra_pool, Self::ROI_POOL_CAP)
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
            match self.dxgi_init_failures {
                1 => Duration::from_millis(150),
                2 => Duration::from_millis(350),
                3 => Duration::from_millis(750),
                4 => Duration::from_secs(2),
                5 => Duration::from_secs(5),
                _ => Duration::from_secs(10),
            }
        } else if self.dxgi_access_lost_streak > 0 {
            match self.dxgi_access_lost_streak {
                1 => Duration::from_millis(150),
                2 => Duration::from_millis(450),
                _ => Duration::from_secs(2),
            }
        } else {
            Duration::from_secs(2)
        }
    }

    pub(super) fn ensure_dxgi(&mut self) {
        if self.dupl.is_some() {
            return;
        }
        if self.dxgi_defer_until.is_some_and(|until| Instant::now() < until) {
            return;
        }
        self.dxgi_defer_until = None;
        if self.last_dxgi_retry.elapsed() >= self.dxgi_retry_cooldown() {
            self.last_dxgi_retry = Instant::now();
            if self.init_dxgi().is_err() {
                self.dxgi_init_failures = self.dxgi_init_failures.saturating_add(1);
                self.last_dxgi_retry = Instant::now();
            }
        }
    }

    fn handle_dxgi_error(&mut self, code: windows::core::HRESULT) {
        if code == DXGI_ERROR_ACCESS_LOST {
            // Keep `ID3D11Device` + staging textures alive on `ACCESS_LOST` so Alt+Tab /
            // fullscreen transitions re-attach duplication in ~1-3ms without full device rebuild!
            self.clear_duplication_only();
            self.output = None;
            self.dxgi_init_failures = 0;
            self.dxgi_access_lost_streak = self.dxgi_access_lost_streak.saturating_add(1);
        } else {
            self.clear_dxgi_objects();
            self.dxgi_init_failures = self.dxgi_init_failures.saturating_add(1);
        }
        self.last_dxgi_retry = Instant::now();
    }

    #[inline]
    pub(super) fn should_prefer_legacy_dupl(&self) -> bool {
        // Alternate to legacy `IDXGIOutput1::DuplicateOutput` starting on the VERY FIRST watchdog
        // reset (`watchdog_resets >= 1 && odd`) to immediately escape GPU-driver bugs where
        // `DuplicateOutput1` silently wedges after DX12 Alt-Tab!
        self.watchdog_resets >= 1 && (self.watchdog_resets % 2 == 1)
    }

    #[inline]
    pub(super) fn should_count_hud_timeout(&self, timeout_ms: u32) -> bool {
        // Count active/grace timeouts (`timeout_ms != 1`), AND also count cold `1ms` probes once
        // `!frame_acquired` with zero live presents for >= 1s (otherwise `dupl_init_grace_probes`
        // hits 0 at `consecutive_timeouts == 3`, `hud_acquire_timeout_ms()` returns `1`, and the
        // wedged-DXGI watchdog deadlocks permanently after Alt-Tab!).
        timeout_ms != 1
            || (!self.frame_acquired
                && self
                    .last_live_present_at
                    .is_none_or(|t| t.elapsed() >= Duration::from_secs(1)))
    }

    unsafe fn create_duplication_for_output(
        &self,
        device: &ID3D11Device,
        output: &windows::Win32::Graphics::Dxgi::IDXGIOutput,
    ) -> Result<IDXGIOutputDuplication, windows::core::Error> {
        let prefer_legacy = self.should_prefer_legacy_dupl();
        if !prefer_legacy {
            if let Ok(output5) = output.cast::<IDXGIOutput5>() {
                let formats = [
                    DXGI_FORMAT_B8G8R8A8_UNORM,
                    DXGI_FORMAT_R8G8B8A8_UNORM,
                    DXGI_FORMAT_R10G10B10A2_UNORM,
                    DXGI_FORMAT_R16G16B16A16_FLOAT,
                ];
                match output5.DuplicateOutput1(device, 0, &formats) {
                    Ok(d) => return Ok(d),
                    Err(_) => {
                        let output1: IDXGIOutput1 = output.cast()?;
                        return output1.DuplicateOutput(device);
                    }
                }
            }
        }
        let output1: IDXGIOutput1 = output.cast()?;
        output1.DuplicateOutput(device)
    }

    fn init_dxgi(&mut self) -> Result<(), windows::core::Error> {
        // Never wipe `last_dxgi_retry` or failure streaks here: if init fails (e.g. rotated monitor,
        // hybrid GPU, UAC/RDP), `ensure_dxgi` must honor escalating cooldowns instead of thrashing at 60 Hz!
        self.clear_duplication_only();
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

            // Fast path: reuse healthy `ID3D11Device` + staging textures on same-monitor `ACCESS_LOST`
            // (cuts Alt+Tab DXGI reattach from ~20-40ms to ~1-3ms!).
            let can_reuse_device = self.device_monitor == Some(monitor)
                && self.context.is_some()
                && self
                    .device
                    .as_ref()
                    .is_some_and(|d| d.GetDeviceRemovedReason().is_ok());
            if can_reuse_device {
                if let Some(existing_dev) = self.device.as_ref() {
                    if let Ok(dupl) = self.create_duplication_for_output(existing_dev, &output) {
                        self.dupl = Some(dupl);
                        self.dupl_init_grace_probes = 3;
                        self.dxgi_init_failures = 0;
                        self.dxgi_access_lost_streak = 0;
                        self.using_dxgi = true;
                        return Ok(());
                    }
                }
            }

            // Full device rebuild fallback (first startup, monitor switch, or TDR device removal).
            self.clear_dxgi_objects();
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

            let dupl = self.create_duplication_for_output(&device, &output)?;
            self.device = Some(device);
            self.context = Some(context);
            self.device_monitor = Some(monitor);
            self.dupl = Some(dupl);
            self.dupl_init_grace_probes = 3;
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
            // Only reset DXGI when switching between two concrete monitors/bounds.
            // When `self.output` is `None` (after `ACCESS_LOST` or `reset_dxgi_and_output` +
            // `defer_dxgi_init`), preserve the kept `ID3D11Device`, retry cooldown, and deferral!
            if self.output.is_some() {
                self.reset_dxgi();
                self.last_dxgi_retry = Instant::now() - Duration::from_secs(3);
            }
            self.output = Some(output);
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
                            Ok(f) if f.is_valid() => return f,
                            Ok(_) => return Frame::empty(),
                            Err(code) => self.handle_dxgi_error(code),
                        }
                    } else {
                        // On static screens where DXGI either has no shadow yet OR async HUD scans
                        // advanced `present_seq` without copying full `gpu_shadow`, return a one-shot
                        // GDI snapshot without tearing down `self.dupl` or returning `Frame::empty()`.
                        let _ = self.maybe_recover_wedged_dxgi();
                        return capture_gdi_rect(x, y, w, h);
                    }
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

    /// DXGI-preferred capture for `view_probe` (16:10 / 21:9 / 4:3 black-bar auto-detection):
    /// NEVER falls back to GDI BitBlt on a healthy DXGI `NoChangeTimeout` (since GDI returns an
    /// all-black image on DX12 fullscreen/MPO and would falsely fail `into_game_view_masked`).
    pub fn capture_rect_for_view_probe(&mut self, x: i32, y: i32, w: i32, h: i32) -> Frame {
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
                            Ok(f) if f.is_valid() => return f,
                            Ok(_) => return Frame::empty(),
                            Err(code) => self.handle_dxgi_error(code),
                        }
                    } else {
                        let _ = self.maybe_recover_wedged_dxgi();
                        return Frame::empty();
                    }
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
            // but only when NO live present has arrived for `SHADOW_MAX_STALE` (never thrash healthy DXGI!).
            let live_recent = self
                .last_live_present_at
                .is_some_and(|at| at.elapsed() <= Self::SHADOW_MAX_STALE);
            if matches!(acquired, Ok(AcquireOutcome::NoChangeTimeout)) && !live_recent {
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
                            Ok(f) if f.is_valid() => return f,
                            Ok(_) => return Frame::empty(),
                            Err(code) => {
                                self.handle_dxgi_error(code);
                                if min_fresh_after.is_some() {
                                    return Frame::empty();
                                }
                            }
                        }
                    } else if min_fresh_after.is_none() {
                        // On static screens where `min_fresh_after` is unconstrained (e.g. manual Ctrl+F8 /
                        // Bloodweb) and async HUD scans advanced `present_seq` without updating `gpu_shadow`,
                        // one-shot GDI keeps captures working cleanly. When `min_fresh_after.is_some()`
                        // (e.g. Tab press), never fall back to an unverified pre-Tab GDI snapshot!
                        return capture_gdi_rect(x, y, w, h);
                    } else {
                        return Frame::empty();
                    }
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
            // Non-blocking tight-ROI fast path (`timeout_ms == 0`, e.g. Bloodweb reactive hold):
            // copy the tight ROI directly from `&tex` into `hud_staging` without a full-desktop
            // `CopyResource` into `gpu_shadow`!
            if timeout_ms == 0 {
                match unsafe { self.acquire_dxgi_texture_with_info(0) } {
                    Ok(Ok((tex, _info))) => unsafe {
                        let now = Instant::now();
                        self.note_live_present(now);
                        self.present_seq = self.present_seq.wrapping_add(1).max(1);
                        self.last_frame = None;
                        self.gpu_shadow_verified_at = None;
                        let mut desc = D3D11_TEXTURE2D_DESC::default();
                        tex.GetDesc(&mut desc);
                        let res = self.readback_texture_region(
                            &tex,
                            desc,
                            Some(roi),
                            bounds,
                            now,
                            self.present_seq,
                        );
                        drop(tex);
                        match res {
                            Ok(f) => return f,
                            Err(code) => {
                                self.handle_dxgi_error(code);
                                return Frame::empty();
                            }
                        }
                    },
                    Ok(Err(AcquireOutcome::NoChangeTimeout)) => {
                        let shadow_ok = self.shadow_matches_latest_present()
                            && min_fresh_after
                                .is_some_and(|after| self.gpu_shadow_at.is_some_and(|at| at >= after));
                        if shadow_ok {
                            match self.readback_shadow_region(Some(roi), true) {
                                Ok(f) => return f,
                                Err(code) => self.handle_dxgi_error(code),
                            }
                        }
                        return Frame::empty();
                    }
                    Ok(Err(AcquireOutcome::Exhausted | AcquireOutcome::NewFrame)) => return Frame::empty(),
                    Err(code) => {
                        self.handle_dxgi_error(code);
                        return Frame::empty();
                    }
                }
            }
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

    pub fn clear_hud_async_pending(&mut self) {
        self.hud_async_pending = None;
    }

    pub fn has_tab_async_pending(&self) -> bool {
        self.tab_async_ring.iter().any(Option::is_some)
    }

    pub fn clear_tab_async_pending(&mut self) {
        self.tab_async_ring = Default::default();
    }

    /// Non-blocking (`0 ms` acquire + direct `&tex` `CopySubresourceRegion` + `DO_NOT_WAIT` 2-slot
    /// staging ring) Tab scoreboard capture phase 1:
    /// eliminates two 16ms `AcquireNextFrame` waits, eliminates the full-desktop `gpu_shadow`
    /// copy, rejects pre-Tab frames via exact `DXGI_OUTDUPL_FRAME_INFO::LastPresentTime` QPC,
    /// and never stalls the engine/hotkey thread!
    pub fn enqueue_tab_async(
        &mut self,
        x: i32,
        y: i32,
        w: i32,
        h: i32,
        min_present_qpc: Option<i64>,
        token: u64,
    ) -> AsyncEnqueueResult {
        let t0 = crate::perf_diag::start();
        if w <= 0 || h <= 0 || self.client_needs_gdi {
            return AsyncEnqueueResult::FallbackGdi;
        }
        let Some(bounds) = self.output_for(x, y, w, h) else {
            return AsyncEnqueueResult::FallbackGdi;
        };
        self.ensure_dxgi();
        if self.dupl.is_none() {
            return if self.is_in_transient_dxgi_retry() {
                AsyncEnqueueResult::NoNewFrame
            } else {
                AsyncEnqueueResult::FallbackGdi
            };
        }
        let free_slot = (0..2)
            .map(|offset| (self.tab_async_next_slot + offset) % 2)
            .find(|&idx| self.tab_async_ring[idx].is_none());
        let Some(slot) = free_slot else {
            return AsyncEnqueueResult::NoNewFrame;
        };
        let roi = (
            (x - bounds.left) as u32,
            (y - bounds.top) as u32,
            w as u32,
            h as u32,
        );
        // Zero-timeout acquire so Tab polling NEVER blocks the engine/hotkey thread!
        let acquired = unsafe { self.acquire_dxgi_texture_with_info(0) };
        match acquired {
            Ok(Ok((tex, info))) => unsafe {
                let missing = windows::Win32::Foundation::E_FAIL;
                let now = Instant::now();
                self.note_live_present(now);

                // Reject a pre-Tab GPU present whose QPC timestamp strictly predates `VK_TAB` press!
                if let Some(min_qpc) = min_present_qpc {
                    if info.LastPresentTime > 0 && info.LastPresentTime < min_qpc {
                        drop(tex);
                        crate::perf_diag::record(crate::perf_diag::PerfMetric::TabCapture, t0);
                        return AsyncEnqueueResult::NoNewFrame;
                    }
                }

                let mut desc = D3D11_TEXTURE2D_DESC::default();
                tex.GetDesc(&mut desc);
                if roi.2 == 0
                    || roi.3 == 0
                    || roi.0.saturating_add(roi.2) > desc.Width
                    || roi.1.saturating_add(roi.3) > desc.Height
                {
                    drop(tex);
                    self.bounds_mismatch_streak = self.bounds_mismatch_streak.saturating_add(1);
                    if self.bounds_mismatch_streak >= 3 {
                        self.handle_dxgi_error(DXGI_ERROR_ACCESS_LOST);
                    }
                    return AsyncEnqueueResult::NoNewFrame;
                }
                self.bounds_mismatch_streak = 0;

                let res = (|| -> Result<(), windows::core::HRESULT> {
                    let dev = self.device.as_ref().ok_or(missing)?.clone();
                    let stg = Self::ensure_staging_slot(
                        &dev,
                        &mut self.tab_async_slots[slot],
                        desc,
                        roi.2,
                        roi.3,
                        desc.Width,
                        desc.Height,
                    )?;
                    let ctx = self.context.as_ref().ok_or(missing)?;
                    if roi.0 == 0 && roi.1 == 0 && roi.2 == desc.Width && roi.3 == desc.Height
                        && self.tab_async_slots[slot]
                            .as_ref()
                            .is_some_and(|(sw, sh, _, _)| *sw == desc.Width && *sh == desc.Height)
                    {
                        ctx.CopyResource(&stg, &tex);
                    } else {
                        let b = D3D11_BOX {
                            left: roi.0,
                            top: roi.1,
                            front: 0,
                            right: roi.0 + roi.2,
                            bottom: roi.1 + roi.3,
                            back: 1,
                        };
                        ctx.CopySubresourceRegion(&stg, 0, 0, 0, 0, &tex, 0, Some(&b));
                    }
                    ctx.Flush();
                    Ok(())
                })();
                drop(tex);
                if let Err(code) = res {
                    self.handle_dxgi_error(code);
                    return AsyncEnqueueResult::NoNewFrame;
                }

                self.present_seq = self.present_seq.wrapping_add(1).max(1);
                self.last_frame = None;
                self.gpu_shadow_verified_at = None;
                self.tab_async_ring[slot] = Some(PendingTabAsync {
                    roi,
                    desktop: bounds,
                    fmt: desc.Format,
                    captured_at: now,
                    seq: self.present_seq,
                    token,
                });
                self.tab_async_next_slot = (slot + 1) % 2;
                crate::perf_diag::record(crate::perf_diag::PerfMetric::TabCapture, t0);
                AsyncEnqueueResult::Enqueued
            },
            Ok(Err(_)) => {
                let _ = self.maybe_recover_zero_timeout_tab_stall();
                crate::perf_diag::record(crate::perf_diag::PerfMetric::TabCapture, t0);
                AsyncEnqueueResult::NoNewFrame
            }
            Err(code) => {
                self.handle_dxgi_error(code);
                crate::perf_diag::record(crate::perf_diag::PerfMetric::TabCapture, t0);
                AsyncEnqueueResult::NoNewFrame
            }
        }
    }

    /// Non-blocking Tab capture phase 2: maps the oldest pending Tab staging slot with
    /// `D3D11_MAP_FLAG_DO_NOT_WAIT` (0 ms GPU stall on the hotkey/engine thread!).
    pub fn try_read_tab_async(&mut self) -> AsyncTabReadback {
        // Expire stale ring entries (>320ms) and pick the oldest pending slot first.
        let mut order: Vec<(usize, Instant)> = Vec::with_capacity(2);
        for slot in 0..2 {
            if let Some(p) = self.tab_async_ring[slot] {
                if p.captured_at.elapsed() > Duration::from_millis(320) {
                    self.tab_async_ring[slot] = None;
                } else {
                    order.push((slot, p.captured_at));
                }
            }
        }
        if order.is_empty() {
            return AsyncTabReadback::None;
        }
        order.sort_by_key(|&(_, at)| at);
        let Some(ctx) = self.context.clone() else {
            self.tab_async_ring = Default::default();
            return AsyncTabReadback::None;
        };
        let mut any_pending = false;
        for (slot, _) in order {
            let Some(pending) = self.tab_async_ring[slot] else {
                continue;
            };
            let Some(stg) = self.tab_async_slots[slot].as_ref().map(|t| t.3.clone()) else {
                self.tab_async_ring[slot] = None;
                continue;
            };
            let t0 = crate::perf_diag::start();
            let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
            unsafe {
                match ctx.Map(
                    &stg,
                    0,
                    D3D11_MAP_READ,
                    D3D11_MAP_FLAG_DO_NOT_WAIT.0 as u32,
                    Some(&mut mapped),
                ) {
                    Ok(()) => {
                        let res = self.unpack_mapped_surface(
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
                        self.tab_async_ring[slot] = None;
                        crate::perf_diag::record(crate::perf_diag::PerfMetric::TabCapture, t0);
                        match res {
                            Ok(frame) => {
                                return AsyncTabReadback::Ready {
                                    frame,
                                    token: pending.token,
                                };
                            }
                            Err(code) => {
                                self.handle_dxgi_error(code);
                                return AsyncTabReadback::None;
                            }
                        }
                    }
                    Err(e) if e.code() == DXGI_ERROR_WAS_STILL_DRAWING => {
                        any_pending = true;
                    }
                    Err(e) => {
                        self.tab_async_ring[slot] = None;
                        self.handle_dxgi_error(e.code());
                        return AsyncTabReadback::None;
                    }
                }
            }
        }
        if any_pending {
            AsyncTabReadback::Pending
        } else {
            AsyncTabReadback::None
        }
    }

    pub(super) fn hud_acquire_timeout_ms(&self) -> u32 {
        if self.dupl_init_grace_probes > 0 {
            2
        } else if self.frame_acquired
            || self.last_live_present_at.is_some_and(|at| at.elapsed() < Duration::from_millis(250))
        {
            0
        } else {
            1
        }
    }

    /// Unified periodic capture phase 1 (65–105ms Pablo, 4 Hz HUD, Hex, Endgame, Map Intro):
    /// releases the previously held DXGI frame just before acquiring ONE new desktop present (per
    /// Microsoft's `IDXGIOutputDuplication::ReleaseFrame` guidance so DWM only tracks dirty rects
    /// during idle polling gaps), enqueues tight `CopySubresourceRegion` copies for up to 4 requested
    /// ROIs directly from `&tex`, calls `Flush()`, drops `tex`, and retains frame ownership until the next poll.
    /// Never stalls the engine thread or DBD's DX12 queue on a synchronous `ctx.Map(0)`!
    pub fn enqueue_hud_batch_async(
        &mut self,
        left: (i32, i32, i32, i32),
        right: Option<(i32, i32, i32, i32)>,
        end_roi: Option<(i32, i32, i32, i32)>,
        map_roi: Option<(i32, i32, i32, i32)>,
    ) -> AsyncEnqueueResult {
        let t0 = crate::perf_diag::start();
        let reqs = [Some(left), right, end_roi, map_roi];
        if self.client_needs_gdi || reqs.iter().flatten().any(|r| r.2 <= 0 || r.3 <= 0) {
            return AsyncEnqueueResult::FallbackGdi;
        }
        let mut x0 = left.0;
        let mut y0 = left.1;
        let mut x1 = left.0 + left.2;
        let mut y1 = left.1 + left.3;
        for r in reqs.iter().skip(1).flatten() {
            x0 = x0.min(r.0);
            y0 = y0.min(r.1);
            x1 = x1.max(r.0 + r.2);
            y1 = y1.max(r.1 + r.3);
        }
        let Some(bounds) = self.output_for(x0, y0, x1 - x0, y1 - y0) else {
            return AsyncEnqueueResult::FallbackGdi;
        };
        self.ensure_dxgi();
        if self.dupl.is_none() {
            return if self.is_in_transient_dxgi_retry() {
                AsyncEnqueueResult::NoNewFrame
            } else {
                AsyncEnqueueResult::FallbackGdi
            };
        }
        let mut rois: [Option<(u32, u32, u32, u32)>; 4] = [None; 4];
        for (i, req) in reqs.into_iter().enumerate() {
            if let Some(r) = req {
                rois[i] = Some((
                    (r.0 - bounds.left) as u32,
                    (r.1 - bounds.top) as u32,
                    r.2 as u32,
                    r.3 as u32,
                ));
            }
        }
        // Return control to the input loop if DWM has not presented yet. The
        // engine retries on a subsequent tick without spinning on this thread.
        let timeout_ms = self.hud_acquire_timeout_ms();
        let acquire_start = crate::perf_diag::start();
        let acquired = unsafe { self.acquire_dxgi_texture_with_info(timeout_ms) };
        crate::perf_diag::record(crate::perf_diag::PerfMetric::HudAcquire, acquire_start);
        match acquired {
            Ok(Ok((tex, _info))) => unsafe {
                let missing = windows::Win32::Foundation::E_FAIL;
                let now = Instant::now();
                self.note_live_present(now);

                let mut desc = D3D11_TEXTURE2D_DESC::default();
                tex.GetDesc(&mut desc);
                let valid_box = |r: (u32, u32, u32, u32)| {
                    r.2 > 0
                        && r.3 > 0
                        && r.0.saturating_add(r.2) <= desc.Width
                        && r.1.saturating_add(r.3) <= desc.Height
                };
                if rois.iter().flatten().any(|&r| !valid_box(r)) {
                    drop(tex);
                    self.bounds_mismatch_streak = self.bounds_mismatch_streak.saturating_add(1);
                    if self.bounds_mismatch_streak >= 3 {
                        self.handle_dxgi_error(DXGI_ERROR_ACCESS_LOST);
                    }
                    return AsyncEnqueueResult::NoNewFrame;
                }
                self.bounds_mismatch_streak = 0;

                let res = (|| -> Result<(), windows::core::HRESULT> {
                    let dev = self.device.as_ref().ok_or(missing)?.clone();
                    let mut stg_handles: [Option<ID3D11Texture2D>; 4] = [None, None, None, None];
                    for (i, roi_opt) in rois.into_iter().enumerate() {
                        if let Some(r) = roi_opt {
                            stg_handles[i] = Some(Self::ensure_staging_slot(
                                &dev,
                                &mut self.hud_async_slots[i],
                                desc,
                                r.2,
                                r.3,
                                desc.Width,
                                desc.Height,
                            )?);
                        }
                    }
                    let ctx = self.context.as_ref().ok_or(missing)?;
                    for i in 0..4 {
                        if let (Some(r), Some(stg)) = (rois[i], stg_handles[i].as_ref()) {
                            let b = D3D11_BOX {
                                left: r.0,
                                top: r.1,
                                front: 0,
                                right: r.0 + r.2,
                                bottom: r.1 + r.3,
                                back: 1,
                            };
                            ctx.CopySubresourceRegion(stg, 0, 0, 0, 0, &tex, 0, Some(&b));
                        }
                    }
                    ctx.Flush();
                    Ok(())
                })();
                // Drop our COM texture handle right after queueing the async GPU copies, but
                // intentionally defer `dupl.ReleaseFrame()` until just before the next
                // `AcquireNextFrame` so Windows DWM skips copying intermediate frames while we sleep!
                drop(tex);
                if let Err(code) = res {
                    self.handle_dxgi_error(code);
                    return AsyncEnqueueResult::NoNewFrame;
                }

                self.present_seq = self.present_seq.wrapping_add(1).max(1);
                self.last_frame = None;
                self.gpu_shadow_verified_at = None;
                self.hud_async_pending = Some(PendingHudAsync {
                    rois,
                    desktop: bounds,
                    fmt: desc.Format,
                    captured_at: now,
                    seq: self.present_seq,
                });
                crate::perf_diag::record(crate::perf_diag::PerfMetric::Capture, t0);
                AsyncEnqueueResult::Enqueued
            },
            Ok(Err(_)) => {
                if self.should_count_hud_timeout(timeout_ms) {
                    self.consecutive_timeouts = self.consecutive_timeouts.saturating_add(1);
                }
                self.dupl_init_grace_probes = self.dupl_init_grace_probes.saturating_sub(1);
                let _ = self.maybe_recover_wedged_dxgi();
                crate::perf_diag::record(crate::perf_diag::PerfMetric::Capture, t0);
                AsyncEnqueueResult::NoNewFrame
            }
            Err(code) => {
                self.handle_dxgi_error(code);
                crate::perf_diag::record(crate::perf_diag::PerfMetric::Capture, t0);
                AsyncEnqueueResult::NoNewFrame
            }
        }
    }

    /// Unified non-blocking periodic capture phase 2:
    /// maps all enqueued staging textures with `D3D11_MAP_FLAG_DO_NOT_WAIT` (0 ms GPU stall!).
    pub fn try_read_hud_batch_async(&mut self) -> AsyncHudReadback {
        let Some(pending) = self.hud_async_pending else {
            return AsyncHudReadback::None;
        };
        let t0 = crate::perf_diag::start();
        if pending.captured_at.elapsed() > Duration::from_millis(260) {
            self.hud_async_pending = None;
            return AsyncHudReadback::None;
        }
        let Some(ctx) = self.context.clone() else {
            self.hud_async_pending = None;
            return AsyncHudReadback::None;
        };
        let mut textures: [Option<ID3D11Texture2D>; 4] = [None, None, None, None];
        let mut last_idx = 0usize;
        for i in 0..4 {
            if pending.rois[i].is_some() {
                match self.hud_async_slots[i].as_ref().map(|t| t.3.clone()) {
                    Some(t) => {
                        textures[i] = Some(t);
                        last_idx = i;
                    }
                    None => {
                        self.hud_async_pending = None;
                        return AsyncHudReadback::None;
                    }
                }
            }
        }
        // Probe the LAST enqueued slot first: because `CopySubresourceRegion` is FIFO on the
        // immediate context, `last_idx` ready implies all earlier copies in the batch are ready!
        let mut frames: [Option<Frame>; 4] = [None, None, None, None];
        for i in (0..=last_idx).rev() {
            let (Some(roi), Some(stg)) = (pending.rois[i], textures[i].as_ref()) else {
                continue;
            };
            let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
            unsafe {
                match ctx.Map(
                    stg,
                    0,
                    D3D11_MAP_READ,
                    D3D11_MAP_FLAG_DO_NOT_WAIT.0 as u32,
                    Some(&mut mapped),
                ) {
                    Ok(()) => {
                        let res = self.unpack_mapped_surface(
                            &mapped,
                            pending.fmt,
                            roi.2,
                            roi.3,
                            pending.desktop.left + roi.0 as i32,
                            pending.desktop.top + roi.1 as i32,
                            pending.captured_at,
                            pending.seq,
                        );
                        ctx.Unmap(stg, 0);
                        match res {
                            Ok(f) => frames[i] = Some(f),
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
            }
        }
        self.hud_async_pending = None;
        let Some(left) = frames[0].take() else {
            return AsyncHudReadback::None;
        };
        crate::perf_diag::record(crate::perf_diag::PerfMetric::Capture, t0);
        AsyncHudReadback::Ready(Box::new(AsyncHudBatch {
            left,
            right: frames[1].take(),
            end_roi: frames[2].take(),
            map_roi: frames[3].take(),
        }))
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
                            Ok((fa, fb)) if fa.is_valid() && fb.is_valid() => return (fa, fb),
                            Ok(_) => return (Frame::empty(), Frame::empty()),
                            Err(code) => self.handle_dxgi_error(code),
                        }
                    } else {
                        let _ = self.maybe_recover_wedged_dxgi();
                        return (Frame::empty(), Frame::empty());
                    }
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
            && self.shadow_matches_latest_present()
            && self.gpu_shadow_at.is_some_and(|at| at.elapsed() <= Duration::from_millis(450))
        {
            let roi = ((x - bounds.left) as u32, (y - bounds.top) as u32, w as u32, h as u32);
            if let Ok(f) = self.readback_shadow_region(Some(roi), false) {
                if f.is_valid() {
                    return f;
                }
            }
        }
        let fresh = self.capture_hud_strip(x, y, w, h);
        if fresh.is_valid() {
            return fresh;
        }
        // Static loading/lobby/endgame screens can legitimately time out DXGI past 450ms;
        // read back only the tight ROI from verified VRAM shadow (or one-shot GDI if shadow is
        // stale/older than async HUD presents) instead of returning `Frame::empty()`!
        if self.shadow_matches_latest_present() {
            let roi = ((x - bounds.left) as u32, (y - bounds.top) as u32, w as u32, h as u32);
            if let Ok(f) = self.readback_shadow_region(Some(roi), false) {
                if f.is_valid() {
                    return f;
                }
            }
        } else {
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

    /// Releases any previously held DXGI frame just before acquiring the next desktop present,
    /// draining pointer-only gaming-mouse updates (`LastPresentTime == 0 && AccumulatedFrames == 0`)
    /// up to the time budget without dropping frames. Returns `(tex, info)` with `self.frame_acquired = true`.
    unsafe fn acquire_dxgi_texture_with_info(
        &mut self,
        timeout_ms: u32,
    ) -> Result<Result<(ID3D11Texture2D, DXGI_OUTDUPL_FRAME_INFO), AcquireOutcome>, windows::core::HRESULT> {
        let missing = windows::Win32::Foundation::E_FAIL;
        if self.dupl.is_none() {
            return Err(missing);
        }
        self.release_acquired_frame()?;
        let dupl = self.dupl.as_ref().ok_or(missing)?.clone();
        let deadline = Instant::now() + Duration::from_millis(timeout_ms as u64);
        // High-polling (500–8000 Hz) mice emit many cursor-only packets per frame; drain them
        // cleanly without premature exhaustion even on 0ms non-blocking polls!
        let max_tries = if timeout_ms == 0 { 64 } else { 256 };
        let mut resource = None;
        let mut last_info = DXGI_OUTDUPL_FRAME_INFO::default();
        let mut got_frame = false;
        for attempt in 0..max_tries {
            let rem_ms = if timeout_ms == 0 {
                0
            } else {
                let rem = deadline.saturating_duration_since(Instant::now());
                if rem.is_zero() {
                    0
                } else {
                    // Ceiling sub-millisecond remainders to 1 ms so we never drop into a 0ms wait
                    // while budget still remains.
                    rem.as_millis().max(1).min(timeout_ms as u128) as u32
                }
            };
            let mut info = DXGI_OUTDUPL_FRAME_INFO::default();
            resource = None;
            match dupl.AcquireNextFrame(rem_ms, &mut info, &mut resource) {
                Ok(()) => {
                    self.frame_acquired = true;
                }
                Err(e) => {
                    if e.code() == DXGI_ERROR_WAIT_TIMEOUT {
                        // Only count full-frame timeouts (`>= 8ms`) toward wedged-session watchdog
                        // so 1ms static-screen idle probes never trigger false 4s watchdog resets!
                        if timeout_ms >= 8 {
                            self.consecutive_timeouts = self.consecutive_timeouts.saturating_add(1);
                        }
                        if timeout_ms > 0 && self.shadow_matches_latest_present() {
                            self.gpu_shadow_verified_at = Some(Instant::now());
                        }
                        return Ok(Err(AcquireOutcome::NoChangeTimeout));
                    }
                    return Err(e.code());
                }
            }
            if info.LastPresentTime == 0 && info.AccumulatedFrames == 0 {
                // Always drop the COM resource interface BEFORE releasing (or returning with)
                // the acquired frame per IDXGIOutputDuplication::ReleaseFrame contract.
                drop(resource.take());
                let hit_budget = attempt + 1 >= max_tries
                    || (timeout_ms > 0 && Instant::now() >= deadline);
                if hit_budget {
                    // Retain `self.frame_acquired = true` instead of releasing right before a
                    // retry sleep so Windows DWM stays in dirty-rect-only mode until the next poll!
                    if timeout_ms >= 8 {
                        self.consecutive_timeouts = self.consecutive_timeouts.saturating_add(1);
                    }
                    return Ok(Err(AcquireOutcome::Exhausted));
                }
                let _ = dupl.ReleaseFrame();
                self.frame_acquired = false;
                continue;
            }
            last_info = info;
            got_frame = true;
            break;
        }
        if !got_frame {
            if timeout_ms >= 8 {
                self.consecutive_timeouts = self.consecutive_timeouts.saturating_add(1);
            }
            return Ok(Err(AcquireOutcome::Exhausted));
        }
        let tex: ID3D11Texture2D = match resource
            .take()
            .ok_or(missing)
            .and_then(|r| r.cast().map_err(|e| e.code()))
        {
            Ok(t) => t,
            Err(code) => {
                let _ = dupl.ReleaseFrame();
                self.frame_acquired = false;
                return Err(code);
            }
        };
        Ok(Ok((tex, last_info)))
    }

    unsafe fn acquire_dxgi_texture(
        &mut self,
        timeout_ms: u32,
    ) -> Result<Result<ID3D11Texture2D, AcquireOutcome>, windows::core::HRESULT> {
        match self.acquire_dxgi_texture_with_info(timeout_ms)? {
            Ok((tex, _)) => Ok(Ok(tex)),
            Err(outcome) => Ok(Err(outcome)),
        }
    }

    /// Acquires the next DXGI desktop present and copies it VRAM-to-VRAM into `self.gpu_shadow`,
    /// deferring `ReleaseFrame()` until just before the next `AcquireNextFrame`.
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
                self.note_live_present(now);
                self.present_seq = self.present_seq.wrapping_add(1).max(1);
                self.gpu_shadow_seq = self.present_seq;
                self.last_frame = None;
                Ok(())
            })();
            drop(tex);
            if res.is_err() {
                let _ = self.release_acquired_frame();
            }
            res.map(|()| AcquireOutcome::NewFrame)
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
                        out_vec.reserve(needed);
                    }
                    let dst_base = out_vec.as_mut_ptr();
                    if pitch == row_bytes {
                        std::ptr::copy_nonoverlapping(src_base, dst_base, needed);
                    } else {
                        for row in 0..h {
                            std::ptr::copy_nonoverlapping(
                                src_base.add(row * pitch),
                                dst_base.add(row * row_bytes),
                                row_bytes,
                            );
                        }
                    }
                    out_vec.set_len(needed);
                    Ok(())
                }
            }
            DXGI_FORMAT_R8G8B8A8_UNORM | DXGI_FORMAT_R8G8B8A8_UNORM_SRGB => {
                let row_bytes = w * 4;
                if pitch < row_bytes {
                    Err(windows::Win32::Foundation::E_FAIL)
                } else {
                    if out_vec.capacity() < needed {
                        out_vec.reserve(needed);
                    }
                    let spare = &mut out_vec.spare_capacity_mut()[..needed];
                    for row in 0..h {
                        let srow = std::slice::from_raw_parts(src_base.add(row * pitch), row_bytes);
                        let drow = &mut spare[row * row_bytes..(row + 1) * row_bytes];
                        for (s, d) in srow.chunks_exact(4).zip(drow.chunks_exact_mut(4)) {
                            d[0].write(s[2]);
                            d[1].write(s[1]);
                            d[2].write(s[0]);
                            d[3].write(255);
                        }
                    }
                    out_vec.set_len(needed);
                    Ok(())
                }
            }
            DXGI_FORMAT_R10G10B10A2_UNORM => {
                let row_bytes = w * 4;
                if pitch < row_bytes {
                    Err(windows::Win32::Foundation::E_FAIL)
                } else {
                    if out_vec.capacity() < needed {
                        out_vec.reserve(needed);
                    }
                    let spare = &mut out_vec.spare_capacity_mut()[..needed];
                    for row in 0..h {
                        let srow = std::slice::from_raw_parts(src_base.add(row * pitch), row_bytes);
                        let drow = &mut spare[row * row_bytes..(row + 1) * row_bytes];
                        for (s, d) in srow.chunks_exact(4).zip(drow.chunks_exact_mut(4)) {
                            let v = u32::from_le_bytes([s[0], s[1], s[2], s[3]]);
                            let r10 = v & 0x3FF;
                            let g10 = (v >> 10) & 0x3FF;
                            let b10 = (v >> 20) & 0x3FF;
                            d[0].write(((b10 * 255 + 511) / 1023) as u8);
                            d[1].write(((g10 * 255 + 511) / 1023) as u8);
                            d[2].write(((r10 * 255 + 511) / 1023) as u8);
                            d[3].write(255);
                        }
                    }
                    out_vec.set_len(needed);
                    Ok(())
                }
            }
            DXGI_FORMAT_R16G16B16A16_FLOAT => {
                let src_row_bytes = w * 8;
                if pitch < src_row_bytes {
                    Err(windows::Win32::Foundation::E_FAIL)
                } else {
                    let lut = f16_to_srgb_lut();
                    if out_vec.capacity() < needed {
                        out_vec.reserve(needed);
                    }
                    let dst_row_bytes = w * 4;
                    let spare = &mut out_vec.spare_capacity_mut()[..needed];
                    for row in 0..h {
                        let srow = std::slice::from_raw_parts(src_base.add(row * pitch), src_row_bytes);
                        let drow = &mut spare[row * dst_row_bytes..(row + 1) * dst_row_bytes];
                        for (s, d) in srow.chunks_exact(8).zip(drow.chunks_exact_mut(4)) {
                            d[0].write(lut[u16::from_le_bytes([s[4], s[5]]) as usize]);
                            d[1].write(lut[u16::from_le_bytes([s[2], s[3]]) as usize]);
                            d[2].write(lut[u16::from_le_bytes([s[0], s[1]]) as usize]);
                            d[3].write(255);
                        }
                    }
                    out_vec.set_len(needed);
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

