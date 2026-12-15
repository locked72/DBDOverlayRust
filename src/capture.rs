use std::borrow::Cow;
use std::ffi::OsString;
use std::os::windows::ffi::OsStringExt;
use std::sync::Arc;
use std::time::{Duration, Instant};

use windows::core::Interface;
use windows::Win32::Foundation::{HWND, POINT, RECT};
use windows::Win32::Graphics::Direct3D::D3D_DRIVER_TYPE_UNKNOWN;
use windows::Win32::Graphics::Direct3D11::{
    D3D11CreateDevice, ID3D11Device, ID3D11DeviceContext, ID3D11Texture2D, D3D11_BOX,
    D3D11_CPU_ACCESS_READ, D3D11_CREATE_DEVICE_BGRA_SUPPORT, D3D11_MAP_READ,
    D3D11_MAPPED_SUBRESOURCE, D3D11_SDK_VERSION, D3D11_TEXTURE2D_DESC, D3D11_USAGE_DEFAULT,
    D3D11_USAGE_STAGING,
};
use windows::Win32::Graphics::Dxgi::{
    CreateDXGIFactory1, IDXGIAdapter, IDXGIFactory1, IDXGIOutput1, IDXGIOutput5,
    IDXGIOutputDuplication, DXGI_ERROR_ACCESS_LOST, DXGI_ERROR_WAIT_TIMEOUT,
    DXGI_OUTDUPL_FRAME_INFO,
};
use windows::Win32::Graphics::Dxgi::Common::{
    DXGI_FORMAT, DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_FORMAT_B8G8R8A8_UNORM_SRGB,
    DXGI_FORMAT_R10G10B10A2_UNORM, DXGI_FORMAT_R16G16B16A16_FLOAT, DXGI_FORMAT_R8G8B8A8_UNORM,
    DXGI_FORMAT_R8G8B8A8_UNORM_SRGB,
};
use windows::Win32::Graphics::Gdi::{
    BitBlt, ClientToScreen, GetDIBits, GetMonitorInfoW, MonitorFromRect, MonitorFromWindow,
    BITMAPINFO, BITMAPINFOHEADER, BI_RGB, DIB_RGB_COLORS, HMONITOR, MONITORINFO,
    MONITOR_DEFAULTTONEAREST, MONITOR_DEFAULTTONULL, SRCCOPY,
};
use windows::Win32::System::Diagnostics::ToolHelp::{
    CreateToolhelp32Snapshot, Process32FirstW, Process32NextW, PROCESSENTRY32W, TH32CS_SNAPPROCESS,
};
use windows::Win32::System::Threading::{
    OpenProcess, QueryFullProcessImageNameW, PROCESS_NAME_FORMAT, PROCESS_QUERY_LIMITED_INFORMATION,
};
use windows::Win32::UI::WindowsAndMessaging::{
    EnumWindows, GetClientRect, GetForegroundWindow, GetSystemMetrics,
    GetWindowThreadProcessId, IsWindowVisible, SetForegroundWindow, SM_CXSCREEN,
    SM_CXVIRTUALSCREEN, SM_CYSCREEN, SM_CYVIRTUALSCREEN, SM_XVIRTUALSCREEN, SM_YVIRTUALSCREEN,
};

#[derive(Debug, Clone)]
pub struct Frame {
    pub width: u32,
    pub height: u32,
    /// Shared BGRA8 pixel storage (full desktop or standalone image; sub-ROIs share this via stride + offset)
    bgra: Arc<Vec<u8>>,
    stride_bytes: usize,
    offset_bytes: usize,
    pub origin_x: i32,
    pub origin_y: i32,
    pub captured_at: Instant,
    /// Monotonic DXGI desktop-present sequence number (0 for GDI/synthetic frames).
    /// Allows callers (e.g. Bloodweb settle & reactive hold probes) to distinguish genuine new
    /// GPU presents from unchanged `WAIT_TIMEOUT` shadow reads while keeping `captured_at` live!
    pub present_seq: u64,
}

impl Frame {
    pub fn empty() -> Self {
        Self {
            width: 0,
            height: 0,
            bgra: Arc::new(Vec::new()),
            stride_bytes: 0,
            offset_bytes: 0,
            origin_x: 0,
            origin_y: 0,
            captured_at: Instant::now(),
            present_seq: 0,
        }
    }

    #[cfg(test)]
    pub fn from_bgra(width: u32, height: u32, bgra: Vec<u8>) -> Self {
        Self::from_bgra_at(width, height, bgra, 0, 0, Instant::now())
    }

    pub fn from_bgra_at(
        width: u32,
        height: u32,
        bgra: Vec<u8>,
        origin_x: i32,
        origin_y: i32,
        captured_at: Instant,
    ) -> Self {
        Self::from_arc_bgra_at(width, height, Arc::new(bgra), origin_x, origin_y, captured_at)
    }

    pub fn from_arc_bgra_at(
        width: u32,
        height: u32,
        bgra: Arc<Vec<u8>>,
        origin_x: i32,
        origin_y: i32,
        captured_at: Instant,
    ) -> Self {
        let stride_bytes = (width as usize).saturating_mul(4);
        Self {
            width,
            height,
            bgra,
            stride_bytes,
            offset_bytes: 0,
            origin_x,
            origin_y,
            captured_at,
            present_seq: 0,
        }
    }

    pub fn is_valid(&self) -> bool {
        if self.width == 0 || self.height == 0 {
            return false;
        }
        let Some(row_bytes) = (self.width as usize).checked_mul(4) else {
            return false;
        };
        if self.stride_bytes < row_bytes {
            return false;
        }
        let Some(last_row_off) = (self.height as usize - 1).checked_mul(self.stride_bytes) else {
            return false;
        };
        self.offset_bytes
            .checked_add(last_row_off)
            .and_then(|o| o.checked_add(row_bytes))
            .is_some_and(|end| end <= self.bgra.len())
    }

    #[cfg(test)]
    pub fn shares_pixel_buffer(&self, other: &Self) -> bool {
        !self.bgra.is_empty() && Arc::ptr_eq(&self.bgra, &other.bgra)
    }

    #[inline]
    pub fn row_bytes(&self, y: u32) -> &[u8] {
        let start = self.offset_bytes + (y as usize) * self.stride_bytes;
        &self.bgra[start..start + (self.width as usize) * 4]
    }

    #[inline]
    pub fn rows(&self) -> impl Iterator<Item = &[u8]> {
        (0..self.height).map(move |y| self.row_bytes(y))
    }

    /// Returns a standalone compact `Frame` (`offset == 0`, `stride == width * 4`, exact backing size),
    /// returning `self` zero-copy when already compact instead of cloning multi-megabyte buffers!
    pub fn into_compact(self) -> Self {
        if !self.is_valid() {
            return Frame::empty();
        }
        let row_bytes = (self.width as usize) * 4;
        let expected_len = row_bytes.saturating_mul(self.height as usize);
        let max_compact_cap = expected_len.saturating_mul(2).max(expected_len + 65_536);
        if self.offset_bytes == 0
            && self.stride_bytes == row_bytes
            && self.bgra.len() == expected_len
            && self.bgra.capacity() <= max_compact_cap
        {
            return self;
        }
        let mut out = Self::from_bgra_at(
            self.width,
            self.height,
            self.contiguous_bgra().into_owned(),
            self.origin_x,
            self.origin_y,
            self.captured_at,
        );
        out.present_seq = self.present_seq;
        out
    }

    pub fn contiguous_bgra(&self) -> Cow<'_, [u8]> {
        if !self.is_valid() {
            return Cow::Borrowed(&[]);
        }
        let row_bytes = (self.width as usize) * 4;
        if self.stride_bytes == row_bytes {
            let end = self.offset_bytes + row_bytes * (self.height as usize);
            return Cow::Borrowed(&self.bgra[self.offset_bytes..end]);
        }
        let mut out = Vec::with_capacity(row_bytes * self.height as usize);
        for row in self.rows() {
            out.extend_from_slice(row);
        }
        Cow::Owned(out)
    }

    /// Zeroes out a screen-space rectangle inside this frame (only cloning/compacting if the rect
    /// actually overlaps this frame). Used to mask our own visible overlay before OCR/icon scanning.
    pub fn zero_screen_rect(&mut self, rx: i32, ry: i32, rw: i32, rh: i32) {
        if !self.is_valid() || rw <= 0 || rh <= 0 {
            return;
        }
        let lx0 = (rx - self.origin_x).max(0) as u32;
        let ly0 = (ry - self.origin_y).max(0) as u32;
        let lx1 = (rx + rw - self.origin_x).min(self.width as i32).max(0) as u32;
        let ly1 = (ry + rh - self.origin_y).min(self.height as i32).max(0) as u32;
        if lx0 >= lx1 || ly0 >= ly1 {
            return;
        }
        let row_bytes = (self.width as usize) * 4;
        if self.offset_bytes != 0 || self.stride_bytes != row_bytes {
            let owned = self.contiguous_bgra().into_owned();
            self.bgra = Arc::new(owned);
            self.stride_bytes = row_bytes;
            self.offset_bytes = 0;
        }
        let buf = Arc::make_mut(&mut self.bgra).as_mut_slice();
        for y in ly0..ly1 {
            let base = (y as usize) * row_bytes + (lx0 as usize) * 4;
            let end = (y as usize) * row_bytes + (lx1 as usize) * 4;
            buf[base..end].fill(0);
        }
    }

    #[cfg(test)]
    pub fn bgra_mut(&mut self) -> &mut [u8] {
        let row_bytes = (self.width as usize) * 4;
        if self.offset_bytes != 0 || self.stride_bytes != row_bytes {
            let owned = self.contiguous_bgra().into_owned();
            self.bgra = Arc::new(owned);
            self.stride_bytes = row_bytes;
            self.offset_bytes = 0;
        }
        Arc::make_mut(&mut self.bgra).as_mut_slice()
    }

    /// Return the active HUD area when a tall client contains a centered 16:9 image.
    /// The input may be just the left HUD strip, so use the width of the actual client.
    #[cfg(test)]
    pub fn into_hud_view(self, client_width: i32) -> Self {
        if self.width as i32 == client_width {
            return self.into_game_view();
        }
        let active_h = (i64::from(client_width) * 9 + 8) / 16;
        let margin = (i64::from(self.height) - active_h) / 2;
        if !self.is_valid() || active_h <= 0 || margin < 4 {
            return self;
        }
        let top = margin as u32;
        let bottom = top + active_h as u32;
        let line_stats = |y: u32| -> (u8, u8, u8) {
            let mut min_v = 255u8;
            let mut max_v = 0u8;
            let mut sum = 0u32;
            for i in 0..16 {
                let x = (self.width - 1) * i / 15;
                let (b, g, r) = self.pixel_bgr(x, y);
                let v = b.max(g).max(r);
                min_v = min_v.min(v);
                max_v = max_v.max(v);
                sum += u32::from(v);
            }
            (min_v, max_v, (sum / 16) as u8)
        };
        let out_stats: [(u8, u8, u8); 4] = [
            line_stats(top / 2),
            line_stats(top - 2),
            line_stats(bottom + 1),
            line_stats(self.height - 2),
        ];
        let out_min = out_stats.iter().map(|s| s.0).min().unwrap_or(255);
        let out_max = out_stats.iter().map(|s| s.1).max().unwrap_or(255);
        // Pure black bars (<= 8) OR ReShade lifted-black uniform flat bars (<= 38, spread <= 10)
        let outside_is_bar = out_max <= 8 || (out_max <= 38 && out_max.saturating_sub(out_min) <= 10);
        let interior_active = [top + active_h as u32 / 4, top + active_h as u32 / 2, bottom - 1]
            .into_iter()
            .any(|y| {
                let (_, imax, imean) = line_stats(y);
                imax > out_max.saturating_add(14) || imean > out_max.saturating_add(10)
            });
        if outside_is_bar && interior_active {
            self.crop(0, top as i32, self.width as i32, active_h as i32)
        } else {
            self
        }
    }

    /// Remove centered 16:9 bars only when the pixels support that geometry.
    /// Resilient to ReShade Levels/Gamma/Curves presets that lift black bars slightly above 10.
    /// The returned view retains its desktop origin and capture timestamp.
    pub fn into_game_view(self) -> Self {
        if !self.is_valid() {
            return self;
        }
        let (w, h) = (self.width, self.height);
        let fitted_w = (u64::from(h) * 16 + 4) / 9;
        let fitted_h = (u64::from(w) * 9 + 8) / 16;
        let vertical = (w as u64) > fitted_w + 8;
        let (axis, length, fitted) = if vertical {
            (w, h, fitted_w as u32)
        } else if (h as u64) > fitted_h + 8 {
            (h, w, fitted_h as u32)
        } else {
            return self;
        };
        let start = (axis - fitted) / 2;
        let end = start + fitted;
        let sample_line = |at: u32| -> (usize, u8, u8, u8) {
            let mut dark_pure = 0usize;
            let mut min_v = 255u8;
            let mut max_v = 0u8;
            let mut sum = 0u32;
            for i in 0..24 {
                let along = (length - 1) * (2 * i + 1) / 48;
                let (x, y) = if vertical { (at, along) } else { (along, at) };
                let (b, g, r) = self.pixel_bgr(x, y);
                let v = b.max(g).max(r);
                if v <= 10 {
                    dark_pure += 1;
                }
                min_v = min_v.min(v);
                max_v = max_v.max(v);
                sum += u32::from(v);
            }
            (dark_pure, min_v, max_v, (sum / 24) as u8)
        };
        let outside = [start / 2, start - 2, end + 1, axis - 2];
        let inside = [start + fitted / 4, start + fitted / 2, start + fitted * 3 / 4];
        let out_samples: Vec<_> = outside.into_iter().map(sample_line).collect();
        let pure_bars = out_samples.iter().all(|&(dp, _, _, _)| dp >= 22);
        let out_min = out_samples.iter().map(|s| s.1).min().unwrap_or(255);
        let out_max = out_samples.iter().map(|s| s.2).max().unwrap_or(255);
        let flat_lifted_bars = out_max <= 42 && out_max.saturating_sub(out_min) <= 10;
        let inside_distinct = inside
            .into_iter()
            .filter(|&at| {
                let (dp, _, imax, imean) = sample_line(at);
                if pure_bars {
                    dp < 22
                } else {
                    imax > out_max.saturating_add(16) || imean > out_max.saturating_add(10)
                }
            })
            .count() >= 2;
        if (pure_bars || flat_lifted_bars) && inside_distinct {
            if vertical {
                self.crop(start as i32, 0, fitted as i32, h as i32)
            } else {
                self.crop(0, start as i32, w as i32, fitted as i32)
            }
        } else {
            self
        }
    }

    #[inline]
    pub fn pixel_bgr(&self, x: u32, y: u32) -> (u8, u8, u8) {
        let idx = self.offset_bytes + (y as usize) * self.stride_bytes + (x as usize) * 4;
        (self.bgra[idx], self.bgra[idx + 1], self.bgra[idx + 2])
    }

    /// Zero-copy strided sub-view sharing the underlying `Arc<Vec<u8>>` buffer.
    pub fn crop(&self, x: i32, y: i32, w: i32, h: i32) -> Frame {
        if !self.is_valid() || w <= 0 || h <= 0 {
            return Frame::empty();
        }
        let x0 = x.clamp(0, self.width as i32) as u32;
        let y0 = y.clamp(0, self.height as i32) as u32;
        let x1 = x.saturating_add(w).clamp(0, self.width as i32) as u32;
        let y1 = y.saturating_add(h).clamp(0, self.height as i32) as u32;
        if x1 <= x0 || y1 <= y0 {
            return Frame::empty();
        }
        let cw = x1 - x0;
        let ch = y1 - y0;
        let offset_bytes = self.offset_bytes + (y0 as usize) * self.stride_bytes + (x0 as usize) * 4;
        Frame {
            width: cw,
            height: ch,
            bgra: Arc::clone(&self.bgra),
            stride_bytes: self.stride_bytes,
            offset_bytes,
            origin_x: self.origin_x + x0 as i32,
            origin_y: self.origin_y + y0 as i32,
            captured_at: self.captured_at,
            present_seq: self.present_seq,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct WindowRect {
    pub hwnd: isize,
    pub pid: u32,
    pub x: i32,
    pub y: i32,
    pub width: i32,
    pub height: i32,
}

impl WindowRect {
    pub fn dpi(self) -> u32 {
        unsafe {
            windows::Win32::UI::HiDpi::GetDpiForWindow(HWND(self.hwnd as *mut _))
        }
    }

    pub fn with_frame(self, frame: &Frame) -> Self {
        Self {
            x: frame.origin_x,
            y: frame.origin_y,
            width: frame.width as i32,
            height: frame.height as i32,
            ..self
        }
    }

    /// Bounds of the visible window, without the invisible Win32 resize border.
    /// DWM returns physical pixels, including on monitors with different DPI.
    pub fn capture_window_bounds(self) -> Option<(i32, i32, i32, i32)> {
        use windows::Win32::Graphics::Dwm::{DwmGetWindowAttribute, DWMWA_EXTENDED_FRAME_BOUNDS};
        if !window_still_owned(self.hwnd, self.pid) {
            return None;
        }
        let mut rect = RECT::default();
        unsafe {
            DwmGetWindowAttribute(
                HWND(self.hwnd as *mut _),
                DWMWA_EXTENDED_FRAME_BOUNDS,
                (&mut rect as *mut RECT).cast(),
                std::mem::size_of::<RECT>() as u32,
            )
        }
        .ok()?;
        (rect.right > rect.left && rect.bottom > rect.top).then_some((
            rect.left,
            rect.top,
            rect.right - rect.left,
            rect.bottom - rect.top,
        ))
    }
}

pub fn game_bounds(game: Option<WindowRect>) -> (i32, i32, i32, i32) {
    if let Some(w) = game.filter(|w| w.width > 0 && w.height > 0) {
        return (w.x, w.y, w.width, w.height);
    }
    let (w, h) = primary_screen_size();
    (0, 0, w, h)
}

/// Returns the physical pixel bounds `(x, y, width, height)` of the monitor hosting `hwnd`.
/// Works accurately on multi-monitor setups including left/top monitors with negative coordinates
/// and monitors with different Per-Monitor DPI scaling.
pub fn monitor_bounds_for_hwnd(hwnd: isize) -> Option<(i32, i32, i32, i32)> {
    if hwnd == 0 {
        return None;
    }
    unsafe {
        let mon = MonitorFromWindow(HWND(hwnd as *mut _), MONITOR_DEFAULTTONEAREST);
        if mon.is_invalid() {
            return None;
        }
        let mut info = MONITORINFO {
            cbSize: std::mem::size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        if !GetMonitorInfoW(mon, &mut info).as_bool() {
            return None;
        }
        let rc = info.rcMonitor;
        let w = rc.right - rc.left;
        let h = rc.bottom - rc.top;
        (w > 0 && h > 0).then_some((rc.left, rc.top, w, h))
    }
}

/// Resolves exact target pixel bounds for the centered Crosshair overlay:
/// 1. When DBD is running (`game = Some`), always centers strictly inside DBD's active game viewport
///    on whichever monitor hosts the game (supports negative coords, 4K, ultrawide, windowed, borderless).
/// 2. When DBD is not running, centers on the monitor hosting `fallback_hwnd` (the overlay settings window),
///    falling back to the primary monitor.
pub fn crosshair_target_bounds(game: Option<WindowRect>, fallback_hwnd: isize) -> (i32, i32, i32, i32) {
    if let Some(w) = game.filter(|w| w.width > 0 && w.height > 0) {
        return (w.x, w.y, w.width, w.height);
    }
    if let Some(mon) = monitor_bounds_for_hwnd(fallback_hwnd) {
        return mon;
    }
    let (w, h) = primary_screen_size();
    (0, 0, w, h)
}

pub fn primary_screen_size() -> (i32, i32) {
    unsafe { (GetSystemMetrics(SM_CXSCREEN).max(1), GetSystemMetrics(SM_CYSCREEN).max(1)) }
}

/// Returns `(vx, vy, vw, vh)` covering ALL connected monitors (supports left/top monitors with negative coords).
pub fn virtual_screen_bounds() -> (i32, i32, i32, i32) {
    unsafe {
        let vx = GetSystemMetrics(SM_XVIRTUALSCREEN);
        let vy = GetSystemMetrics(SM_YVIRTUALSCREEN);
        let vw = GetSystemMetrics(SM_CXVIRTUALSCREEN);
        let vh = GetSystemMetrics(SM_CYVIRTUALSCREEN);
        if vw > 0 && vh > 0 {
            (vx, vy, vw, vh)
        } else {
            let (sw, sh) = primary_screen_size();
            (0, 0, sw, sh)
        }
    }
}

pub fn is_dbd_process_name(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    let Some(stem) = lower.strip_suffix(".exe") else { return false };
    stem == "deadbydaylight" || stem.strip_prefix("deadbydaylight-")
        .is_some_and(|variant| variant.ends_with("-shipping"))
}

fn process_name_for_pid(target_pid: u32) -> Option<String> {
    unsafe {
        // Fast O(1) lookup via OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION) avoids enumerating
        // every OS process; falls back to ToolHelp snapshot if EAC denies OpenProcess on DBD.
        if let Ok(proc_h) = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, target_pid) {
            let mut buf = [0u16; 520];
            let mut len = buf.len() as u32;
            let ok = QueryFullProcessImageNameW(
                proc_h,
                PROCESS_NAME_FORMAT(0),
                windows::core::PWSTR(buf.as_mut_ptr()),
                &mut len,
            )
            .is_ok();
            let _ = windows::Win32::Foundation::CloseHandle(proc_h);
            if ok && len > 0 {
                let full = OsString::from_wide(&buf[..len as usize]).to_string_lossy().into_owned();
                if let Some(base) = full.rsplit(['\\', '/']).next() {
                    if !base.is_empty() {
                        return Some(base.to_owned());
                    }
                }
            }
        }
        let snap = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0).ok()?;
        let mut entry = PROCESSENTRY32W {
            dwSize: std::mem::size_of::<PROCESSENTRY32W>() as u32,
            ..Default::default()
        };
        let mut found = None;
        if Process32FirstW(snap, &mut entry).is_ok() {
            loop {
                if entry.th32ProcessID == target_pid {
                    let len = entry
                        .szExeFile
                        .iter()
                        .position(|&c| c == 0)
                        .unwrap_or(entry.szExeFile.len());
                    found = Some(OsString::from_wide(&entry.szExeFile[..len]).to_string_lossy().into_owned());
                    break;
                }
                if Process32NextW(snap, &mut entry).is_err() {
                    break;
                }
            }
        }
        let _ = windows::Win32::Foundation::CloseHandle(snap);
        found
    }
}

use std::sync::Mutex;

struct CachedDbdWin {
    hwnd: isize,
    pid: u32,
    last_scan: Instant,
}

static DBD_CACHE: Mutex<Option<CachedDbdWin>> = Mutex::new(None);
/// Fast foreground-PID cache `(pid, is_dbd, checked_at)` with TTL so Alt-Tabbing never triggers
/// 60 Hz process snapshots while still guarding against OS PID reuse.
/// Cached `(pid, is_dbd, checked_at, ttl)` for the foreground window PID.
/// Successful lookups cache for 5s; transient failures (`None`, e.g. elevated/protected process
/// or EAC handle contention) cache for 250ms to prevent 125 Hz OpenProcess/snapshot storms.
static FG_PID_CACHE: Mutex<Option<(u32, bool, Instant, Duration)>> = Mutex::new(None);
/// Timestamp of the last verified foreground DBD tick, used to bridge transient 1-tick `GetForegroundWindow() == NULL`
/// states during Windows DWM / topmost Z-order updates!
static LAST_DBD_FG_AT: Mutex<Option<Instant>> = Mutex::new(None);

pub fn is_dbd_foreground() -> bool {
    unsafe {
        let fg = GetForegroundWindow();
        if fg.0.is_null() {
            // Microsoft docs: GetForegroundWindow() can transiently return NULL during window/Z-order transitions.
            // If DBD was in foreground within the last 400ms and its window is still owned & visible, don't flicker false!
            let recent_fg = LAST_DBD_FG_AT
                .lock()
                .ok()
                .and_then(|g| *g)
                .is_some_and(|t| t.elapsed() < Duration::from_millis(400));
            if recent_fg {
                if let Ok(guard) = DBD_CACHE.lock() {
                    if let Some(c) = guard.as_ref() {
                        if c.hwnd != 0
                            && window_still_owned(c.hwnd, c.pid)
                            && IsWindowVisible(HWND(c.hwnd as *mut _)).as_bool()
                        {
                            return true;
                        }
                    }
                }
            }
            return false;
        }
        let mut pid = 0u32;
        GetWindowThreadProcessId(fg, Some(&mut pid));
        if pid == 0 {
            return false;
        }
        // Fast path 1: matches known DBD PID
        if let Ok(guard) = DBD_CACHE.lock() {
            if let Some(c) = guard.as_ref() {
                if c.hwnd != 0 && c.pid == pid {
                    if let Ok(mut last) = LAST_DBD_FG_AT.lock() {
                        *last = Some(Instant::now());
                    }
                    return true;
                }
            }
        }
        // Fast path 2: foreground PID unchanged within TTL -> zero OS snapshots!
        if let Ok(fg_guard) = FG_PID_CACHE.lock() {
            if let Some((cached_pid, cached_is_dbd, checked_at, ttl)) = *fg_guard {
                if cached_pid == pid && checked_at.elapsed() < ttl {
                    if cached_is_dbd {
                        if let Ok(mut last) = LAST_DBD_FG_AT.lock() {
                            *last = Some(Instant::now());
                        }
                    }
                    return cached_is_dbd;
                }
            }
        }
        let proc_name = process_name_for_pid(pid);
        let is_dbd = proc_name
            .as_deref()
            .map(is_dbd_process_name)
            .unwrap_or(false);
        let ttl = if proc_name.is_some() {
            Duration::from_secs(5)
        } else {
            Duration::from_millis(250)
        };
        if let Ok(mut fg_guard) = FG_PID_CACHE.lock() {
            *fg_guard = Some((pid, is_dbd, Instant::now(), ttl));
        }
        if is_dbd {
            if let Ok(mut last) = LAST_DBD_FG_AT.lock() {
                *last = Some(Instant::now());
            }
            if get_window_client_rect(fg, pid).is_some() {
                if let Ok(mut guard) = DBD_CACHE.lock() {
                    *guard = Some(CachedDbdWin {
                        hwnd: fg.0 as isize,
                        pid,
                        last_scan: Instant::now(),
                    });
                }
            }
        }
        is_dbd
    }
}

pub fn window_still_owned(hwnd: isize, pid: u32) -> bool {
    let mut owner = 0;
    unsafe { GetWindowThreadProcessId(HWND(hwnd as *mut _), Some(&mut owner)); }
    owner != 0 && owner == pid
}

pub fn get_window_client_rect(hwnd: HWND, pid: u32) -> Option<WindowRect> {
    unsafe {
        let mut rc = RECT::default();
        if GetClientRect(hwnd, &mut rc).is_err() {
            return None;
        }
        let w = rc.right - rc.left;
        let h = rc.bottom - rc.top;
        if w < 320 || h < 240 {
            return None;
        }
        let mut pt = POINT { x: 0, y: 0 };
        if !ClientToScreen(hwnd, &mut pt).as_bool() {
            return None;
        }
        Some(WindowRect {
            hwnd: hwnd.0 as isize,
            pid,
            x: pt.x,
            y: pt.y,
            width: w,
            height: h,
        })
    }
}

pub fn find_dbd_window() -> Option<WindowRect> {
    unsafe {
        // Fast path 1: check cached HWND first without taking a system process snapshot!
        let mut neg_cache_fresh = false;
        if let Ok(guard) = DBD_CACHE.lock() {
            if let Some(ref c) = *guard {
                if c.hwnd != 0 {
                    let hwnd = HWND(c.hwnd as *mut _);
                    let mut owner = 0;
                    GetWindowThreadProcessId(hwnd, Some(&mut owner));
                    if owner == c.pid && IsWindowVisible(hwnd).as_bool() {
                        if let Some(wr) = get_window_client_rect(hwnd, c.pid) {
                            return Some(wr);
                        }
                    }
                } else if c.last_scan.elapsed() < Duration::from_millis(3000) {
                    neg_cache_fresh = true;
                }
            }
        }

        // Fast path 2 (runs BEFORE the 1.5s negative cache!): if the user just Alt-Tabbed back into
        // minimized exclusive-fullscreen DBD, detect the foreground DBD window immediately (0ms lag!)
        // instead of returning `None` for 1.5s and breaking `returning_after_long_unfocus` DXGI reset!
        let fg = GetForegroundWindow();
        if !fg.0.is_null() {
            let mut pid = 0u32;
            GetWindowThreadProcessId(fg, Some(&mut pid));
            if pid != 0 {
                let fg_is_dbd = FG_PID_CACHE
                    .lock()
                    .ok()
                    .and_then(|g| *g)
                    .filter(|&(cpid, _, at, ttl)| cpid == pid && at.elapsed() < ttl)
                    .map(|(_, is_d, _, _)| is_d)
                    .unwrap_or_else(|| {
                        let pname = process_name_for_pid(pid);
                        let is_d = pname.as_deref().map(is_dbd_process_name).unwrap_or(false);
                        let ttl = if pname.is_some() {
                            Duration::from_secs(5)
                        } else {
                            Duration::from_millis(250)
                        };
                        if let Ok(mut g) = FG_PID_CACHE.lock() {
                            *g = Some((pid, is_d, Instant::now(), ttl));
                        }
                        is_d
                    });
                if fg_is_dbd {
                    if let Some(wr) = get_window_client_rect(fg, pid) {
                        if let Ok(mut guard) = DBD_CACHE.lock() {
                            *guard = Some(CachedDbdWin {
                                hwnd: wr.hwnd,
                                pid: wr.pid,
                                last_scan: Instant::now(),
                            });
                        }
                        return Some(wr);
                    }
                }
            }
        }
        if neg_cache_fresh {
            // Recently verified DBD is not running (and foreground window is not DBD) -> skip snapshot for 1.5s.
            return None;
        }

        // Collect all DBD PIDs (rate-limited by cache above)
        let mut dbd_pids = Vec::new();
        if let Ok(snap) = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) {
            let mut entry = PROCESSENTRY32W {
                dwSize: std::mem::size_of::<PROCESSENTRY32W>() as u32,
                ..Default::default()
            };
            if Process32FirstW(snap, &mut entry).is_ok() {
                loop {
                    let len = entry
                        .szExeFile
                        .iter()
                        .position(|&c| c == 0)
                        .unwrap_or(entry.szExeFile.len());
                    let name = OsString::from_wide(&entry.szExeFile[..len]).to_string_lossy().into_owned();
                    if is_dbd_process_name(&name) {
                        dbd_pids.push(entry.th32ProcessID);
                    }
                    if Process32NextW(snap, &mut entry).is_err() {
                        break;
                    }
                }
            }
            let _ = windows::Win32::Foundation::CloseHandle(snap);
        }

        if dbd_pids.is_empty() {
            if let Ok(mut guard) = DBD_CACHE.lock() {
                *guard = Some(CachedDbdWin {
                    hwnd: 0,
                    pid: 0,
                    last_scan: Instant::now(),
                });
            }
            return None;
        }

        struct SearchState {
            pids: Vec<u32>,
            found: Option<WindowRect>,
        }

        unsafe extern "system" fn enum_proc(hwnd: HWND, lparam: windows::Win32::Foundation::LPARAM) -> windows::Win32::Foundation::BOOL {
            let state = &mut *(lparam.0 as *mut SearchState);
            if !IsWindowVisible(hwnd).as_bool() {
                return windows::Win32::Foundation::TRUE;
            }
            let mut pid = 0u32;
            GetWindowThreadProcessId(hwnd, Some(&mut pid));
            if state.pids.contains(&pid) {
                if let Some(wr) = get_window_client_rect(hwnd, pid) {
                    if state.found.map(|f| wr.width * wr.height > f.width * f.height).unwrap_or(true) {
                        state.found = Some(wr);
                    }
                }
            }
            windows::Win32::Foundation::TRUE
        }

        let mut state = SearchState {
            pids: dbd_pids,
            found: None,
        };
        let _ = EnumWindows(Some(enum_proc), windows::Win32::Foundation::LPARAM(&mut state as *mut _ as isize));
        if let Ok(mut guard) = DBD_CACHE.lock() {
            if let Some(wr) = state.found {
                *guard = Some(CachedDbdWin {
                    hwnd: wr.hwnd,
                    pid: wr.pid,
                    last_scan: Instant::now(),
                });
            } else {
                *guard = Some(CachedDbdWin {
                    hwnd: 0,
                    pid: 0,
                    last_scan: Instant::now(),
                });
            }
        }
        state.found
    }
}

pub fn focus_dbd_window() -> bool {
    if let Some(wr) = find_dbd_window() {
        unsafe {
            let _ = SetForegroundWindow(HWND(wr.hwnd as *mut _));
        }
        true
    } else {
        false
    }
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

fn recent_roi(frame: &Frame, x: i32, y: i32, w: i32, h: i32) -> Option<Frame> {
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

/// DXGI Desktop Duplication capturer (works in DX12 Fullscreen & Borderless Fullscreen)
/// with seamless GDI BitBlt fallback, self-healing timeout watchdog, and zero-VirtualAlloc
/// BGRA buffer pooling.
pub struct ScreenCapturer {
    device: Option<ID3D11Device>,
    context: Option<ID3D11DeviceContext>,
    dupl: Option<IDXGIOutputDuplication>,
    /// VRAM-only shadow copy of the latest DXGI desktop present (~0.1ms GPU CopyResource, 0 PCIe).
    gpu_shadow: Option<(u32, u32, DXGI_FORMAT, ID3D11Texture2D)>,
    /// Exact timestamp when `gpu_shadow` pixels were captured from a real GPU desktop present.
    gpu_shadow_at: Option<Instant>,
    /// Last time a blocking DXGI call (`timeout_ms > 0`) verified `gpu_shadow` was still live/unchanged.
    gpu_shadow_verified_at: Option<Instant>,
    /// Sequence number of the desktop present currently stored in `gpu_shadow`.
    gpu_shadow_seq: u64,
    /// Last time ANY real DXGI desktop present arrived (drives the wedged-duplication watchdog).
    last_live_present_at: Option<Instant>,
    consecutive_timeouts: u32,
    watchdog_resets: u32,
    bounds_mismatch_streak: u8,
    last_watchdog_reset: Instant,
    present_seq: u64,
    staging: Option<ID3D11Texture2D>,
    staging_w: u32,
    staging_h: u32,
    staging_fmt: u32,
    hud_staging: Option<(u32, u32, u32, ID3D11Texture2D)>,
    /// Reusable BGRA pixel buffers split into full-screen (max 2) and ROI (max 4) buckets so
    /// ROI slots can never be monotonically promoted into 33 MB 4K full-screen buffers.
    full_bgra_pool: Vec<Arc<Vec<u8>>>,
    roi_bgra_pool: Vec<Arc<Vec<u8>>>,
    last_frame: Option<Frame>,
    output: Option<(HMONITOR, RECT)>,
    client_needs_gdi: bool,
    last_dxgi_retry: Instant,
    dxgi_init_failures: u32,
    dxgi_access_lost_streak: u32,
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
    const FULL_POOL_THRESHOLD: usize = 4 * 1024 * 1024;

    /// Checkout a recycled BGRA buffer from bucketed pools (0 `VirtualAlloc`/`VirtualFree` syscalls
    /// and 0 cross-core TLB shootdowns during steady-state polling!).
    /// Full-screen captures (max 2) and ROI strips (max 4) never cross-contaminate each other.
    fn checkout_bgra_buf(&mut self, len: usize) -> Arc<Vec<u8>> {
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

    fn checkin_bgra_buf(&mut self, buf: Arc<Vec<u8>>) {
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

    fn dxgi_retry_cooldown(&self) -> Duration {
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

    fn ensure_dxgi(&mut self) {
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

    fn cache_dxgi_frame(&mut self, frame: Frame) -> Frame {
        self.last_frame = Some(frame.clone());
        frame
    }

    #[cfg(test)]
    fn reuse_cached_dxgi_frame(&self) -> Option<Frame> {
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
                    if self.shadow_is_fresh() {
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
                    let shadow_ok = self.shadow_is_fresh()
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
                    let shadow_ok = self.shadow_is_fresh()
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
            match self.acquire_direct_roi(roi, 2) {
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
                Ok(AcquireOutcome::NewFrame) => match (
                    self.readback_shadow_region(Some(ra), false),
                    self.readback_shadow_region(Some(rb), false),
                ) {
                    (Ok(fa), Ok(fb)) => return (fa, fb),
                    (Err(code), _) | (_, Err(code)) => self.handle_dxgi_error(code),
                },
                Ok(AcquireOutcome::NoChangeTimeout) => {
                    if self.gpu_shadow.is_some()
                        && self.gpu_shadow_at.is_some_and(|at| at.elapsed() <= Duration::from_millis(300))
                    {
                        match (
                            self.readback_shadow_region(Some(ra), false),
                            self.readback_shadow_region(Some(rb), false),
                        ) {
                            (Ok(fa), Ok(fb)) => return (fa, fb),
                            (Err(code), _) | (_, Err(code)) => self.handle_dxgi_error(code),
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
        // cleanly until `deadline` (256 cap covers 8 kHz mice over 16ms without premature exhaustion!).
        let max_tries = if timeout_ms == 0 { 4 } else { 256 };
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

    /// Acquires the next DXGI desktop present and copies ONLY `roi` directly to `hud_staging`
    /// without performing a full-desktop `CopyResource` into `gpu_shadow`.
    /// Invalidates `gpu_shadow_at` / `last_frame` because a newer desktop present was consumed,
    /// preserving the DXGI invariant that `NoChangeTimeout` never serves a pre-present shadow!
    fn acquire_direct_roi(
        &mut self,
        roi: (u32, u32, u32, u32),
        timeout_ms: u32,
    ) -> Result<Option<Frame>, windows::core::HRESULT> {
        let (_, desktop) = self.output.ok_or(windows::Win32::Foundation::E_FAIL)?;
        unsafe {
            let tex = match self.acquire_dxgi_texture(timeout_ms)? {
                Ok(t) => t,
                Err(_) => return Ok(None),
            };
            let now = Instant::now();
            self.last_live_present_at = Some(now);
            self.consecutive_timeouts = 0;
            self.watchdog_resets = 0;
            self.present_seq = self.present_seq.wrapping_add(1).max(1);
            // A live present was consumed without updating full-desktop `gpu_shadow`: invalidate shadow
            // timestamps so subsequent Tab/Endgame/Intro captures cannot mistake an older shadow as current!
            self.gpu_shadow_at = None;
            self.gpu_shadow_verified_at = None;
            self.last_frame = None;
            let seq = self.present_seq;
            let mut desc = D3D11_TEXTURE2D_DESC::default();
            tex.GetDesc(&mut desc);
            let res = self.readback_texture_region(&tex, desc, Some(roi), desktop, now, seq);
            drop(tex);
            if let Some(dupl) = self.dupl.as_ref() {
                let _ = dupl.ReleaseFrame();
            }
            res.map(Some)
        }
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

        if region.is_some()
            && self.hud_staging.as_ref().is_none_or(|(w, h, f, _)| {
                *w < width || *h < height || *f != fmt_raw
            })
        {
            let (alloc_w, alloc_h) = match self.hud_staging.as_ref() {
                Some((pw, ph, pf, _)) if *pf == fmt_raw => ((*pw).max(width).min(sw), (*ph).max(height).min(sh)),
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
            self.device
                .as_ref()
                .ok_or(missing)?
                .CreateTexture2D(&sdesc, None, Some(&mut stg))
                .map_err(|e| e.code())?;
            if let Some(stg) = stg {
                self.hud_staging = Some((alloc_w, alloc_h, fmt_raw, stg));
            }
        }
        if region.is_none()
            && (self.staging.is_none()
                || self.staging_w != sw
                || self.staging_h != sh
                || self.staging_fmt != fmt_raw)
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

        let w = width as usize;
        let h = height as usize;
        let needed = w * h * 4;
        let mut buf_arc = self.checkout_bgra_buf(needed);

        let ctx = self.context.as_ref().ok_or(missing)?;
        let stg = if region.is_some() {
            let (_, _, _, stg) = self.hud_staging.as_ref().ok_or(missing)?;
            let bounds = D3D11_BOX {
                left: x,
                top: y,
                front: 0,
                right: x + width,
                bottom: y + height,
                back: 1,
            };
            ctx.CopySubresourceRegion(stg, 0, 0, 0, 0, source, 0, Some(&bounds));
            stg
        } else {
            let stg = self.staging.as_ref().ok_or(missing)?;
            ctx.CopyResource(stg, source);
            stg
        };

        let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
        ctx.Map(stg, 0, D3D11_MAP_READ, 0, Some(&mut mapped))
            .map_err(|e| e.code())?;

        let pitch = mapped.RowPitch as usize;
        if mapped.pData.is_null() {
            ctx.Unmap(stg, 0);
            self.checkin_bgra_buf(buf_arc);
            return Err(windows::Win32::Foundation::E_FAIL);
        }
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
        ctx.Unmap(stg, 0);
        if let Err(code) = copy_ok {
            self.checkin_bgra_buf(buf_arc);
            return Err(code);
        }

        let mut out = Frame::from_arc_bgra_at(
            width,
            height,
            Arc::clone(&buf_arc),
            desktop.left + x as i32,
            desktop.top + y as i32,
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn game_detection_excludes_utilities_whose_names_contain_the_game_title() {
        for game in ["DeadByDaylight.exe", "DeadByDaylight-Win64-Shipping.exe",
                     "DEADBYDAYLIGHT-EGS-SHIPPING.EXE", "DeadByDaylight-WinGDK-Shipping.exe"] {
            assert!(is_dbd_process_name(game));
        }
        for other in ["MyDeadByDaylightOverlay.exe", "DeadByDaylightHelper.exe",
                      "DeadByDaylight-Settings.exe", "DeadByDaylight-Win64-Shipping.exe.bak"] {
            assert!(!is_dbd_process_name(other));
        }
    }

    fn make_patterned_frame(width: u32, height: u32) -> Frame {
        let mut bgra = vec![0u8; (width as usize) * (height as usize) * 4];
        for y in 0..height {
            let row = (y as usize) * (width as usize) * 4;
            for x in 0..width {
                let i = row + (x as usize) * 4;
                bgra[i] = (x & 0xFF) as u8;
                bgra[i + 1] = (y & 0xFF) as u8;
                bgra[i + 2] = ((x.wrapping_mul(3) ^ y.wrapping_mul(7)) & 0xFF) as u8;
                bgra[i + 3] = 255;
            }
        }
        Frame::from_bgra(width, height, bgra)
    }

    #[test]
    fn viewport_removes_confirmed_bars_and_preserves_negative_desktop_origin() {
        let raster = |w, h, left, top, width, height| {
            let mut f = Frame::from_bgra_at(w, h, vec![0; (w * h * 4) as usize], -3440, 120, Instant::now());
            for y in top..top + height {
                for x in left..left + width {
                    f.bgra_mut()[((y * w + x) * 4) as usize] = 48;
                }
            }
            f
        };
        let pillarbox = raster(344, 144, 44, 0, 256, 144).into_game_view();
        assert_eq!((pillarbox.origin_x, pillarbox.origin_y, pillarbox.width, pillarbox.height),
            (-3396, 120, 256, 144));
        let letterbox = raster(160, 120, 0, 15, 160, 90).into_game_view();
        assert_eq!((letterbox.origin_x, letterbox.origin_y, letterbox.width, letterbox.height),
            (-3440, 135, 160, 90));
        let wide_hud = raster(344, 144, 0, 0, 344, 144).into_game_view();
        assert_eq!((wide_hud.width, wide_hud.height), (344, 144));
        let roi = recent_roi(&wide_hud, -3420, 140, 80, 50).unwrap();
        assert_eq!((roi.origin_x, roi.origin_y, roi.width, roi.height), (-3420, 140, 80, 50));
    }

    #[test]
    fn physical_capture_geometry_keeps_rois_inside_each_supported_viewport() {
        for (width, height) in [(1280, 720), (1280, 1024), (1600, 900),
            (1920, 1080), (1920, 1200), (2560, 1440), (2560, 1600),
            (3440, 1440), (3840, 2160)]
        {
            let (fitted_w, fitted_h) = ((height * 16 + 4) / 9, (width * 9 + 8) / 16);
            let active_w = width.min(fitted_w);
            let active_h = height.min(fitted_h);
            let (left, top) = ((width - active_w) / 2, (height - active_h) / 2);
            let mut bgra = vec![0; (width * height * 4) as usize];
            for y in top..top + active_h {
                let offset = ((y * width + left) * 4) as usize;
                bgra[offset..offset + (active_w * 4) as usize].fill(48);
            }
            let frame = Frame::from_bgra_at(width as u32, height as u32, bgra, -3800, 120, Instant::now());
            let view = frame.into_game_view();
            assert_eq!(
                (view.origin_x, view.origin_y, view.width, view.height),
                (-3800 + left, 120 + top, active_w as u32, active_h as u32),
                "{width}×{height}"
            );
            let (x, y, w, h) = crate::map_overlay::map_intro_region(active_w, active_h);
            assert!(view.crop(x, y, w, h).is_valid());
            let hex_width = crate::hex_tracker::hex_strip_width(active_w, active_h);
            assert!(view.crop(active_w - hex_width, 0, hex_width, active_h).is_valid());
        }
    }

    #[test]
    fn cached_dxgi_frame_and_roi_reads_share_buffer_without_full_clones() {
        let mut cap = ScreenCapturer {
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
            last_watchdog_reset: Instant::now(),
            present_seq: 0,
            staging: None,
            staging_w: 0,
            staging_h: 0,
            staging_fmt: 0,
            hud_staging: None,
            full_bgra_pool: Vec::new(),
            roi_bgra_pool: Vec::new(),
            using_dxgi: false,
            last_dxgi_retry: Instant::now(),
            dxgi_init_failures: 0,
            dxgi_access_lost_streak: 0,
            last_frame: None,
            output: None,
            client_needs_gdi: false,
        };
        let mut source = make_patterned_frame(1920, 1080);
        source.present_seq = 42;
        let returned = cap.cache_dxgi_frame(source);
        let reused = cap.reuse_cached_dxgi_frame().expect("cached frame within 2.5s");
        let hud_roi = cap.capture_rect(0, 0, 691, 1080);
        let end_roi = cap.capture_rect(1344, 885, 576, 195);
        let nested_horn = hud_roi.crop(56, 382, 144, 144);
        let full_tab = cap.capture_rect(0, 0, 1920, 1080);
        assert_eq!(nested_horn.present_seq, 42, "Frame::crop must preserve present_seq");

        assert!(
            returned.shares_pixel_buffer(&reused),
            "caching and reusing DXGI frame must share backing pixel buffer without cloning"
        );
        assert!(
            returned.shares_pixel_buffer(&hud_roi)
                && returned.shares_pixel_buffer(&end_roi)
                && returned.shares_pixel_buffer(&nested_horn)
                && returned.shares_pixel_buffer(&full_tab),
            "ROI, nested crop, and full-window reads from cached frame must share backing pixel buffer"
        );
        assert_eq!(end_roi.pixel_bgr(17, 23), returned.pixel_bgr(1344 + 17, 885 + 23));
        assert_eq!(nested_horn.pixel_bgr(11, 29), returned.pixel_bgr(56 + 11, 382 + 29));
        let end_contig = end_roi.contiguous_bgra();
        assert_eq!(end_contig.len(), 576 * 195 * 4);
        let px_off = (23 * 576 + 17) * 4;
        assert_eq!(
            (end_contig[px_off], end_contig[px_off + 1], end_contig[px_off + 2]),
            end_roi.pixel_bgr(17, 23)
        );

        // Verify live GDI fallback + live ScreenCapturer (DXGI or GDI) also return valid frames & ROIs.
        let gdi_roi = capture_gdi_rect(0, 0, 160, 90);
        assert!(gdi_roi.is_valid() && gdi_roi.width == 160 && gdi_roi.height == 90);
        let gdi_sub = gdi_roi.crop(12, 10, 48, 32);
        assert!(gdi_roi.shares_pixel_buffer(&gdi_sub));
        assert_eq!(gdi_sub.pixel_bgr(5, 7), gdi_roi.pixel_bgr(17, 17));

        let mut live = ScreenCapturer::new();
        let live_full = live.capture_desktop();
        assert!(live_full.is_valid());
        let live_roi = live.capture_rect(10, 14, 128, 96);
        assert!(live_roi.is_valid() && live_roi.width == 128 && live_roi.height == 96);
        if live_roi.shares_pixel_buffer(&live_full) {
            assert_eq!(live_roi.pixel_bgr(9, 13), live_full.pixel_bgr(19, 27));
        }
        let mut strips = ScreenCapturer::new();
        let hud = (0..3).find_map(|_| {
            let frame = strips.capture_hud_strip(10, 14, 128, 96);
            frame.is_valid().then_some(frame)
        });
        if let Some(hud) = hud {
            assert_eq!((hud.origin_x, hud.origin_y, hud.width, hud.height), (10, 14, 128, 96));
            assert_eq!(hud.contiguous_bgra().len(), 128 * 96 * 4);
        } else {
            // Some noninteractive Windows sessions produce no DXGI desktop presents.
            assert!(strips.using_dxgi);
        }
    }

    #[test]
    fn benchmark_frame_copy_1080p_and_1440p() {
        use std::hint::black_box;
        for &(label, w, h) in &[("1080p", 1920u32, 1080u32), ("1440p", 2560u32, 1440u32)] {
            let base = make_patterned_frame(w, h);
            let mut cap = ScreenCapturer {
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
                last_watchdog_reset: Instant::now(),
                present_seq: 0,
                staging: None,
                staging_w: 0,
                staging_h: 0,
                staging_fmt: 0,
                hud_staging: None,
                full_bgra_pool: Vec::new(),
                roi_bgra_pool: Vec::new(),
                using_dxgi: false,
                last_dxgi_retry: Instant::now(),
                dxgi_init_failures: 0,
                dxgi_access_lost_streak: 0,
                last_frame: None,
                output: None,
                client_needs_gdi: false,
            };

            let hud_w = ((w as f32 * 0.36).round() as i32).max(320);
            let map_y = (h as f32 * 0.66) as i32;
            let map_w = (w as f32 * 0.56) as i32;
            let map_h = (h as f32 * 0.32) as i32;
            let end_x = (w as f32 * 0.70) as i32;
            let end_y = (h as f32 * 0.82) as i32;
            let end_w = w as i32 - end_x;
            let end_h = h as i32 - end_y;

            // Warmup
            for _ in 0..15 {
                let fresh = Frame { captured_at: Instant::now(), ..base.clone() };
                let out = cap.cache_dxgi_frame(fresh);
                let hud = cap.capture_rect(0, 0, hud_w, h as i32);
                let map = cap.capture_rect(0, map_y, map_w, map_h);
                let end = cap.capture_rect(end_x, end_y, end_w, end_h);
                black_box((out.pixel_bgr(10, 10), hud.pixel_bgr(5, 5), map.pixel_bgr(5, 5), end.pixel_bgr(5, 5)));
            }

            let iters = 200u32;
            // Pre-build fresh input frames outside the timed region so we measure ONLY cache + ROI/reuse overhead!
            let mut tick_us_sum = 0.0f64;
            let mut full_us_sum = 0.0f64;
            let mut reuse_us_sum = 0.0f64;

            for _ in 0..iters {
                let fresh_a = Frame { captured_at: Instant::now(), ..base.clone() };
                let t0 = Instant::now();
                let out = cap.cache_dxgi_frame(fresh_a);
                let hud = cap.capture_rect(0, 0, hud_w, h as i32);
                let map = cap.capture_rect(0, map_y, map_w, map_h);
                let end = cap.capture_rect(end_x, end_y, end_w, end_h);
                let horn = hud.crop(56, 382, 144, 144);
                black_box((
                    out.pixel_bgr(10, 10),
                    hud.pixel_bgr(120, 450),
                    map.pixel_bgr(60, 40),
                    end.pixel_bgr(30, 20),
                    horn.pixel_bgr(72, 72),
                ));
                tick_us_sum += t0.elapsed().as_secs_f64() * 1_000_000.0;

                let fresh_b = Frame { captured_at: Instant::now(), ..base.clone() };
                let t1 = Instant::now();
                let out_b = cap.cache_dxgi_frame(fresh_b);
                let pablo_full = cap.capture_rect(0, 0, w as i32, h as i32);
                let tab_full = cap.capture_rect(0, 0, w as i32, h as i32);
                black_box((
                    out_b.pixel_bgr(0, 0),
                    pablo_full.pixel_bgr(w / 2, h / 2),
                    tab_full.pixel_bgr(744, 255),
                ));
                full_us_sum += t1.elapsed().as_secs_f64() * 1_000_000.0;

                let t2 = Instant::now();
                let reused = cap.reuse_cached_dxgi_frame().unwrap();
                let small = reused.crop(56, 382, 144, 144);
                black_box(small.pixel_bgr(20, 20));
                reuse_us_sum += t2.elapsed().as_secs_f64() * 1_000_000.0;
            }

            println!(
                "BENCH_{label} ({w}x{h}): cache+3ROIs={:.2} us/iter | cache+Pablo+Tab={:.2} us/iter | timeout_reuse+horn={:.2} us/iter",
                tick_us_sum / iters as f64,
                full_us_sum / iters as f64,
                reuse_us_sum / iters as f64,
            );
        }
    }

    #[test]
    fn lifted_reshade_black_bars_are_trimmed_by_into_game_view() {
        // 2560x1080 (21:9) with ReShade lifted-black pillarboxes RGB=(28, 26, 30) around a 1920x1080 gameplay center
        let (w, h) = (2560u32, 1080u32);
        let mut bgra = vec![0u8; (w * h * 4) as usize];
        for y in 0..h {
            for x in 0..w {
                let i = ((y * w + x) * 4) as usize;
                if x < 320 || x >= 2240 {
                    bgra[i] = 30;
                    bgra[i + 1] = 26;
                    bgra[i + 2] = 28;
                    bgra[i + 3] = 255;
                } else {
                    bgra[i] = 70;
                    bgra[i + 1] = 95;
                    bgra[i + 2] = 110;
                    bgra[i + 3] = 255;
                }
            }
        }
        let frame = Frame::from_bgra_at(w, h, bgra, 0, 0, Instant::now());
        let view = frame.into_game_view();
        assert_eq!((view.width, view.height), (1920, 1080));
        assert_eq!((view.origin_x, view.origin_y), (320, 0));
    }

    #[test]
    fn frame_into_compact_is_zero_copy_for_tight_strip_and_compacts_strided_crop() {
        let tight = Frame::from_bgra(64, 32, vec![128u8; 64 * 32 * 4]);
        let ptr_before = Arc::as_ptr(&tight.bgra);
        let compact_tight = tight.into_compact();
        assert_eq!(Arc::as_ptr(&compact_tight.bgra), ptr_before, "already-compact frame must be zero-copy");

        let big = Frame::from_bgra(256, 128, vec![42u8; 256 * 128 * 4]);
        let mut crop = big.crop(16, 8, 64, 32);
        crop.present_seq = 77;
        assert_eq!(crop.bgra.len(), 256 * 128 * 4);
        let compact_crop = crop.into_compact();
        assert_eq!(compact_crop.width, 64);
        assert_eq!(compact_crop.height, 32);
        assert_eq!(compact_crop.stride_bytes, 64 * 4);
        assert_eq!(compact_crop.offset_bytes, 0);
        assert_eq!(compact_crop.bgra.len(), 64 * 32 * 4);
        assert_eq!(compact_crop.present_seq, 77, "into_compact must preserve present_seq");
        assert_eq!(compact_crop.pixel_bgr(0, 0), (42, 42, 42));
    }

    #[test]
    fn dxgi_failed_init_honors_backoff_and_bgra_pool_isolates_roi_from_fullscreen() {
        let mut cap = ScreenCapturer::new();
        // `output` is None, so `init_dxgi` fails immediately — `ensure_dxgi` must escalate backoff instead of resetting it!
        cap.ensure_dxgi();
        assert_eq!(cap.dxgi_init_failures, 1);
        assert!(cap.last_dxgi_retry.elapsed() < Duration::from_secs(1));
        assert!(cap.dxgi_retry_cooldown() >= Duration::from_secs(2));
        // Second call immediately after must be skipped by backoff (no failure increment)
        cap.ensure_dxgi();
        assert_eq!(cap.dxgi_init_failures, 1, "ensure_dxgi must not thrash init_dxgi during cooldown");

        // Bucketed pool: repeated full-screen checkouts must never promote or starve ROI buffers
        let roi_len = 512 * 1024;
        let full_len = 1920 * 1080 * 4;
        for _ in 0..4 {
            let b = cap.checkout_bgra_buf(roi_len);
            cap.checkin_bgra_buf(b);
        }
        let mut held_full = Vec::new();
        for _ in 0..3 {
            held_full.push(cap.checkout_bgra_buf(full_len));
        }
        for b in held_full {
            cap.checkin_bgra_buf(b);
        }
        assert!(cap.full_bgra_pool.len() <= 2);
        assert!(!cap.roi_bgra_pool.is_empty(), "full-screen captures must not steal ROI pool slots");
        assert!(cap.roi_bgra_pool.iter().all(|b| b.capacity() <= ScreenCapturer::FULL_POOL_THRESHOLD));
    }

    #[test]
    fn dxgi_reset_and_live_present_tracking_recover_cleanly_after_alt_tab() {
        let mut cap = ScreenCapturer::new();
        let before = Instant::now();
        assert!(!cap.has_live_present_since(before));
        cap.last_live_present_at = Some(before);
        assert!(cap.has_live_present_since(before));

        // Simulate stale state & error backoff, then verify `reset_dxgi_and_output` clears backoff & output
        cap.consecutive_timeouts = 15;
        cap.bounds_mismatch_streak = 4;
        cap.last_dxgi_retry = Instant::now();
        cap.reset_dxgi_and_output();
        assert_eq!(cap.consecutive_timeouts, 0);
        assert_eq!(cap.bounds_mismatch_streak, 0);
        assert!(cap.output.is_none());
        assert!(
            cap.last_dxgi_retry.elapsed() > Duration::from_secs(2),
            "explicit reset_dxgi_and_output must clear retry backoff for immediate post-Alt-Tab recovery"
        );
    }
}
