use std::ffi::OsString;
use std::os::windows::ffi::OsStringExt;
use std::time::{Duration, Instant};

use windows::Win32::Foundation::{
    GetLastError, SetLastError, BOOL, ERROR_SUCCESS, HWND, LPARAM, POINT, RECT,
};
use windows::Win32::Graphics::Dwm::{
    DwmGetWindowAttribute, DWMWA_CLOAKED, DWMWA_EXTENDED_FRAME_BOUNDS,
};
use windows::Win32::Graphics::Gdi::{
    ClientToScreen, EnumDisplayMonitors, GetMonitorInfoW, MonitorFromWindow, HDC, HMONITOR,
    MONITORINFO, MONITOR_DEFAULTTONEAREST,
};
use windows::Win32::System::Diagnostics::ToolHelp::{
    CreateToolhelp32Snapshot, Process32FirstW, Process32NextW, PROCESSENTRY32W, TH32CS_SNAPPROCESS,
};
use windows::Win32::System::Threading::{
    OpenProcess, QueryFullProcessImageNameW, PROCESS_NAME_FORMAT, PROCESS_QUERY_LIMITED_INFORMATION,
};
use windows::Win32::UI::HiDpi::{GetDpiForMonitor, GetDpiForWindow, MDT_EFFECTIVE_DPI};
use windows::Win32::UI::WindowsAndMessaging::{
    EnumWindows, GetClientRect, GetForegroundWindow, GetSystemMetrics, GetWindowLongW,
    GetWindowThreadProcessId, IsIconic, IsWindowVisible, SetForegroundWindow, GWL_STYLE,
    SM_CXSCREEN, SM_CXVIRTUALSCREEN, SM_CYSCREEN, SM_CYVIRTUALSCREEN, SM_XVIRTUALSCREEN,
    SM_YVIRTUALSCREEN, WS_CAPTION,
};

use super::Frame;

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
        unsafe { GetDpiForWindow(HWND(self.hwnd as *mut _)) }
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

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MonitorSnap {
    pub x: i32,
    pub y: i32,
    pub width: i32,
    pub height: i32,
    pub dpi_x: u32,
    pub primary: bool,
}

const MONITORINFOF_PRIMARY_FLAG: u32 = 1;

/// Enumerates every connected physical display monitor in physical desktop pixels
/// (supports negative coordinates for monitors positioned left/above the primary display).
pub fn all_monitor_rects() -> Vec<MonitorSnap> {
    let mut monitors = Vec::new();
    unsafe extern "system" fn mon_proc(
        hmon: HMONITOR,
        _hdc: HDC,
        _rc: *mut RECT,
        lparam: LPARAM,
    ) -> BOOL {
        let out = &mut *(lparam.0 as *mut Vec<MonitorSnap>);
        let mut info = MONITORINFO {
            cbSize: std::mem::size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        if GetMonitorInfoW(hmon, &mut info).as_bool() {
            let rc = info.rcMonitor;
            let w = rc.right - rc.left;
            let h = rc.bottom - rc.top;
            if w > 0 && h > 0 {
                let mut dpi_x = 96u32;
                let mut dpi_y = 96u32;
                if GetDpiForMonitor(hmon, MDT_EFFECTIVE_DPI, &mut dpi_x, &mut dpi_y).is_err()
                    || dpi_x == 0
                {
                    dpi_x = 96;
                }
                out.push(MonitorSnap {
                    x: rc.left,
                    y: rc.top,
                    width: w,
                    height: h,
                    dpi_x,
                    primary: (info.dwFlags & MONITORINFOF_PRIMARY_FLAG) != 0,
                });
            }
        }
        BOOL(1)
    }

    unsafe {
        let _ = EnumDisplayMonitors(
            HDC::default(),
            None,
            Some(mon_proc),
            LPARAM(&mut monitors as *mut Vec<MonitorSnap> as isize),
        );
    }
    if monitors.is_empty() {
        let (w, h) = primary_screen_size();
        monitors.push(MonitorSnap {
            x: 0,
            y: 0,
            width: w,
            height: h,
            dpi_x: 96,
            primary: true,
        });
    }
    monitors
}

pub fn is_window_cloaked(hwnd: HWND) -> bool {
    let mut cloaked = 0u32;
    let ok = unsafe {
        DwmGetWindowAttribute(
            hwnd,
            DWMWA_CLOAKED,
            (&mut cloaked as *mut u32).cast(),
            std::mem::size_of::<u32>() as u32,
        )
    }
    .is_ok();
    ok && cloaked != 0
}

pub fn is_valid_window_origin(x: i32, y: i32) -> bool {
    // Reject Win32 minimized sentinel coordinates (-32000, -32000) while preserving
    // legitimate multi-monitor negative desktop coordinates (e.g., -3840, -1920).
    x > -30_000 && y > -30_000
}

pub fn is_window_borderless_or_popup_style(hwnd: isize) -> bool {
    if hwnd == 0 {
        return false;
    }
    unsafe {
        SetLastError(ERROR_SUCCESS);
        let style = GetWindowLongW(HWND(hwnd as *mut _), GWL_STYLE);
        if style == 0 && GetLastError() != ERROR_SUCCESS {
            return false;
        }
        (style & (WS_CAPTION.0 as i32)) == 0
    }
}

pub fn is_rect_filling_monitor(x: i32, y: i32, w: i32, h: i32, monitors: &[MonitorSnap]) -> bool {
    monitors.iter().any(|m| {
        (x - m.x).abs() <= 2
            && (y - m.y).abs() <= 2
            && (w - m.width).abs() <= 2
            && (h - m.height).abs() <= 2
    })
}

pub fn is_game_window_fullscreen_like(win: WindowRect, monitors: &[MonitorSnap]) -> bool {
    if is_rect_filling_monitor(win.x, win.y, win.width, win.height, monitors) {
        return true;
    }
    is_window_borderless_or_popup_style(win.hwnd)
        && monitors.iter().any(|m| {
            (win.x - m.x).abs() <= 2
                && (win.y - m.y).abs() <= 2
                && win.width >= 640
                && win.height >= 480
        })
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

pub fn is_dbd_shipping_process_name(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    let Some(stem) = lower.strip_suffix(".exe") else { return false };
    stem.strip_prefix("deadbydaylight-")
        .is_some_and(|variant| variant.ends_with("-shipping"))
}

pub fn is_dbd_process_name(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    let Some(stem) = lower.strip_suffix(".exe") else { return false };
    stem == "deadbydaylight" || is_dbd_shipping_process_name(name)
}

fn process_full_path_for_pid(target_pid: u32) -> Option<String> {
    unsafe {
        let proc_h = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, target_pid).ok()?;
        let mut buf = [0u16; 1024];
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
            let full = OsString::from_wide(&buf[..len as usize])
                .to_string_lossy()
                .into_owned();
            if !full.is_empty() {
                return Some(full);
            }
        }
    }
    None
}

/// Returns the full executable path of the currently running Shipping DBD process when readable,
/// or falls back to its exact ToolHelp32 base filename (e.g. `DeadByDaylight-EGS-Shipping.exe` vs
/// `DeadByDaylight-Win64-Shipping.exe`) when EAC denies `PROCESS_QUERY_LIMITED_INFORMATION`.
/// Returns `None` only when no Shipping DBD process is running.
pub fn active_dbd_shipping_exe_path() -> Option<String> {
    if let Some((wr, kind)) = find_dbd_window_with_kind() {
        if kind.is_shipping() {
            return process_full_path_for_pid(wr.pid).or_else(|| process_name_for_pid(wr.pid));
        }
    }
    let mut fallback_base: Option<String> = None;
    for (pid, kind) in collect_dbd_pids() {
        if kind.is_shipping() {
            if let Some(p) = process_full_path_for_pid(pid) {
                return Some(p);
            }
            if fallback_base.is_none() {
                fallback_base = process_name_for_pid(pid);
            }
        }
    }
    fallback_base
}

fn process_name_for_pid(target_pid: u32) -> Option<String> {
    unsafe {
        // Fast O(1) lookup via OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION) avoids enumerating
        // every OS process; falls back to ToolHelp snapshot if EAC denies OpenProcess on DBD.
        if let Some(full) = process_full_path_for_pid(target_pid) {
            if let Some(base) = full.rsplit(['\\', '/']).next() {
                if !base.is_empty() {
                    return Some(base.to_owned());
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

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DbdProcessKind {
    None,
    LauncherOnly,
    Shipping,
}

impl DbdProcessKind {
    pub fn is_dbd(self) -> bool {
        !matches!(self, Self::None)
    }

    pub fn is_shipping(self) -> bool {
        matches!(self, Self::Shipping)
    }
}

pub fn dbd_process_kind(name: &str) -> DbdProcessKind {
    if is_dbd_shipping_process_name(name) {
        DbdProcessKind::Shipping
    } else if is_dbd_process_name(name) {
        DbdProcessKind::LauncherOnly
    } else {
        DbdProcessKind::None
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct DbdCandidate {
    pub rect: WindowRect,
    pub is_shipping: bool,
    pub is_foreground: bool,
}

pub(crate) fn pick_best_dbd_candidate(candidates: &[DbdCandidate]) -> Option<DbdCandidate> {
    candidates.iter().copied().max_by_key(|c| {
        let area = i64::from(c.rect.width.max(0)) * i64::from(c.rect.height.max(0));
        (c.is_shipping, c.is_foreground, area)
    })
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DbdWindowTelemetry {
    pub process_kind: DbdProcessKind,
    pub window: Option<WindowRect>,
    pub is_foreground: bool,
    pub is_minimized: bool,
    pub is_cloaked: bool,
    pub is_borderless_or_popup: bool,
    pub fills_monitor: bool,
}

struct CachedDbdWin {
    hwnd: isize,
    pid: u32,
    kind: DbdProcessKind,
    last_scan: Instant,
}

static DBD_CACHE: Mutex<Option<CachedDbdWin>> = Mutex::new(None);
/// Independent timestamp of the last full `EnumWindows` + process snapshot scan so a foreground
/// `DeadByDaylight.exe` launcher splash can NEVER reset the 500ms rescan timer and block discovery
/// of `DeadByDaylight-Win64-Shipping.exe`!
static LAST_FULL_SCAN: Mutex<Option<Instant>> = Mutex::new(None);

pub(crate) fn should_rescan_from_launcher(last_full_scan: Option<Instant>, now: Instant) -> bool {
    last_full_scan.is_none_or(|t| now.saturating_duration_since(t) >= Duration::from_millis(500))
}
/// Cached `(pid, kind, checked_at, ttl)` for the foreground window PID.
/// Successful lookups cache for 5s; transient failures (`None`, e.g. elevated/protected process
/// or EAC handle contention) cache for 250ms to prevent 125 Hz OpenProcess/snapshot storms.
static FG_PID_CACHE: Mutex<Option<(u32, DbdProcessKind, Instant, Duration)>> = Mutex::new(None);
/// Timestamp of the last verified foreground DBD tick, used to bridge transient 1-tick `GetForegroundWindow() == NULL`
/// states during Windows DWM / topmost Z-order updates!
static LAST_DBD_FG_AT: Mutex<Option<Instant>> = Mutex::new(None);

fn lookup_fg_pid_kind(pid: u32) -> DbdProcessKind {
    if let Ok(fg_guard) = FG_PID_CACHE.lock() {
        if let Some((cached_pid, cached_kind, checked_at, ttl)) = *fg_guard {
            if cached_pid == pid && checked_at.elapsed() < ttl {
                return cached_kind;
            }
        }
    }
    let proc_name = process_name_for_pid(pid);
    let kind = proc_name
        .as_deref()
        .map(dbd_process_kind)
        .unwrap_or(DbdProcessKind::None);
    let ttl = if proc_name.is_some() {
        Duration::from_secs(5)
    } else {
        Duration::from_millis(250)
    };
    if let Ok(mut fg_guard) = FG_PID_CACHE.lock() {
        *fg_guard = Some((pid, kind, Instant::now(), ttl));
    }
    kind
}

fn collect_dbd_pids() -> Vec<(u32, DbdProcessKind)> {
    let mut dbd_pids = Vec::new();
    unsafe {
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
                    let name = OsString::from_wide(&entry.szExeFile[..len])
                        .to_string_lossy()
                        .into_owned();
                    let kind = dbd_process_kind(&name);
                    if kind.is_dbd() {
                        dbd_pids.push((entry.th32ProcessID, kind));
                    }
                    if Process32NextW(snap, &mut entry).is_err() {
                        break;
                    }
                }
            }
            let _ = windows::Win32::Foundation::CloseHandle(snap);
        }
    }
    dbd_pids
}

fn cached_shipping_window() -> Option<WindowRect> {
    let c = DBD_CACHE.lock().ok().and_then(|g| {
        g.as_ref().and_then(|c| {
            (c.hwnd != 0 && c.kind.is_shipping()).then_some((c.hwnd, c.pid))
        })
    })?;
    unsafe {
        let hwnd = HWND(c.0 as *mut _);
        let mut owner = 0;
        GetWindowThreadProcessId(hwnd, Some(&mut owner));
        if owner == c.1 && IsWindowVisible(hwnd).as_bool() {
            return get_window_client_rect(hwnd, c.1);
        }
    }
    None
}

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
                        let hwnd = HWND(c.hwnd as *mut _);
                        if c.hwnd != 0
                            && c.kind.is_shipping()
                            && window_still_owned(c.hwnd, c.pid)
                            && IsWindowVisible(hwnd).as_bool()
                            && !IsIconic(hwnd).as_bool()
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
        // Fast path 1: matches known Shipping DBD PID (launcher splash never masquerades as gameplay focus).
        if let Ok(guard) = DBD_CACHE.lock() {
            if let Some(c) = guard.as_ref() {
                if c.hwnd != 0 && c.pid == pid && c.kind.is_shipping() {
                    if let Ok(mut last) = LAST_DBD_FG_AT.lock() {
                        *last = Some(Instant::now());
                    }
                    return true;
                }
            }
        }
        let kind = lookup_fg_pid_kind(pid);
        let is_effective_fg = kind.is_shipping();
        if is_effective_fg {
            if let Ok(mut last) = LAST_DBD_FG_AT.lock() {
                *last = Some(Instant::now());
            }
            if IsWindowVisible(fg).as_bool() && get_window_client_rect(fg, pid).is_some() {
                if let Ok(mut guard) = DBD_CACHE.lock() {
                    *guard = Some(CachedDbdWin {
                        hwnd: fg.0 as isize,
                        pid,
                        kind,
                        last_scan: Instant::now(),
                    });
                }
            }
        }
        is_effective_fg
    }
}

pub fn window_still_owned(hwnd: isize, pid: u32) -> bool {
    let mut owner = 0;
    unsafe { GetWindowThreadProcessId(HWND(hwnd as *mut _), Some(&mut owner)); }
    owner != 0 && owner == pid
}

/// Verifies whether `hwnd` currently belongs to a live Shipping Dead by Daylight process
/// (`DeadByDaylight-Win64-Shipping.exe`) and returns its verified PID if so.
pub fn verified_shipping_dbd_pid(hwnd: HWND) -> Option<u32> {
    if hwnd.0.is_null() {
        return None;
    }
    unsafe {
        let mut pid = 0u32;
        GetWindowThreadProcessId(hwnd, Some(&mut pid));
        if pid == 0 || pid == std::process::id() {
            return None;
        }
        if let Ok(guard) = DBD_CACHE.lock() {
            if let Some(c) = guard.as_ref() {
                if c.hwnd == hwnd.0 as isize && c.pid == pid && c.kind.is_shipping() {
                    return Some(pid);
                }
            }
        }
        lookup_fg_pid_kind(pid).is_shipping().then_some(pid)
    }
}

pub fn get_window_client_rect(hwnd: HWND, pid: u32) -> Option<WindowRect> {
    unsafe {
        if IsIconic(hwnd).as_bool() || is_window_cloaked(hwnd) {
            return None;
        }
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
        if !is_valid_window_origin(pt.x, pt.y) {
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

/// Gameplay DBD window lookup: strictly returns a visible **Shipping** game window so the
/// EAC launcher splash (`DeadByDaylight.exe`) can never hijack capture, overlay placement, or
/// `only_when_dbd_active` visibility. Diagnostics uses `dbd_window_telemetry()` to distinguish
/// `DbdProcessKind::LauncherOnly`.
pub fn find_dbd_window() -> Option<WindowRect> {
    find_dbd_window_with_kind().and_then(|(wr, kind)| kind.is_shipping().then_some(wr))
}

/// Discovers the best visible DBD window alongside its verified `DbdProcessKind` atomically,
/// so callers never have to reconstruct launcher-vs-shipping identity from a separate cache.
pub fn find_dbd_window_with_kind() -> Option<(WindowRect, DbdProcessKind)> {
    unsafe {
        // Fast path 1: inspect foreground window FIRST so switching from the launcher splash
        // (`DeadByDaylight.exe`) to `DeadByDaylight-Win64-Shipping.exe` or Alt-Tabbing back from
        // minimized exclusive fullscreen detects the real game window with 0ms lag!
        // When only the launcher is foreground, keep using `LAST_FULL_SCAN` so we still rescan
        // every 500ms and discover a background `DeadByDaylight-Win64-Shipping.exe` window!
        let now = Instant::now();
        let fg = GetForegroundWindow();
        let mut fallback_launcher: Option<WindowRect> = None;
        if !fg.0.is_null() {
            let mut pid = 0u32;
            GetWindowThreadProcessId(fg, Some(&mut pid));
            if pid != 0 {
                let fg_kind = lookup_fg_pid_kind(pid);
                if fg_kind.is_dbd() && IsWindowVisible(fg).as_bool() {
                    if let Some(wr) = get_window_client_rect(fg, pid) {
                        if fg_kind.is_shipping() {
                            if let Ok(mut guard) = DBD_CACHE.lock() {
                                *guard = Some(CachedDbdWin {
                                    hwnd: wr.hwnd,
                                    pid: wr.pid,
                                    kind: fg_kind,
                                    last_scan: now,
                                });
                            }
                            return Some((wr, DbdProcessKind::Shipping));
                        }
                        if let Some(ship) = cached_shipping_window() {
                            return Some((ship, DbdProcessKind::Shipping));
                        }
                        let last_full = LAST_FULL_SCAN.lock().ok().and_then(|g| *g);
                        if !should_rescan_from_launcher(last_full, now) {
                            return Some((wr, DbdProcessKind::LauncherOnly));
                        }
                        fallback_launcher = Some(wr);
                    }
                }
            }
        }

        // Fast path 2: check cached HWND without taking a system process snapshot.
        let mut neg_cache_fresh = false;
        if fallback_launcher.is_none() {
            if let Ok(guard) = DBD_CACHE.lock() {
                if let Some(ref c) = *guard {
                    if c.hwnd != 0 {
                        let hwnd = HWND(c.hwnd as *mut _);
                        let mut owner = 0;
                        GetWindowThreadProcessId(hwnd, Some(&mut owner));
                        if owner == c.pid && IsWindowVisible(hwnd).as_bool() {
                            if let Some(wr) = get_window_client_rect(hwnd, c.pid) {
                                let last_full = LAST_FULL_SCAN.lock().ok().and_then(|g| *g);
                                if c.kind.is_shipping() || !should_rescan_from_launcher(last_full, now) {
                                    return Some((wr, c.kind));
                                }
                                fallback_launcher = Some(wr);
                            }
                        }
                    } else if c.last_scan.elapsed() < Duration::from_millis(1200) {
                        neg_cache_fresh = true;
                    }
                }
            }
        }

        if neg_cache_fresh {
            return None;
        }

        if let Ok(mut scan_ts) = LAST_FULL_SCAN.lock() {
            *scan_ts = Some(now);
        }

        // Collect all DBD PIDs (rate-limited by cache above)
        let dbd_pids = collect_dbd_pids();
        if dbd_pids.is_empty() {
            if let Ok(mut guard) = DBD_CACHE.lock() {
                *guard = Some(CachedDbdWin {
                    hwnd: 0,
                    pid: 0,
                    kind: DbdProcessKind::None,
                    last_scan: Instant::now(),
                });
            }
            return None;
        }

        struct SearchState {
            pids: Vec<(u32, DbdProcessKind)>,
            fg: HWND,
            candidates: Vec<DbdCandidate>,
        }

        unsafe extern "system" fn enum_proc(hwnd: HWND, lparam: LPARAM) -> BOOL {
            let state = &mut *(lparam.0 as *mut SearchState);
            if !IsWindowVisible(hwnd).as_bool() {
                return windows::Win32::Foundation::TRUE;
            }
            let mut pid = 0u32;
            GetWindowThreadProcessId(hwnd, Some(&mut pid));
            if let Some(&(_, kind)) = state.pids.iter().find(|&&(p, _)| p == pid) {
                if let Some(wr) = get_window_client_rect(hwnd, pid) {
                    state.candidates.push(DbdCandidate {
                        rect: wr,
                        is_shipping: kind.is_shipping(),
                        is_foreground: hwnd == state.fg,
                    });
                }
            }
            windows::Win32::Foundation::TRUE
        }

        let mut state = SearchState {
            pids: dbd_pids,
            fg,
            candidates: Vec::new(),
        };
        let _ = EnumWindows(Some(enum_proc), LPARAM(&mut state as *mut _ as isize));
        let best = pick_best_dbd_candidate(&state.candidates);
        if let Ok(mut guard) = DBD_CACHE.lock() {
            if let Some(cand) = best {
                *guard = Some(CachedDbdWin {
                    hwnd: cand.rect.hwnd,
                    pid: cand.rect.pid,
                    kind: if cand.is_shipping {
                        DbdProcessKind::Shipping
                    } else {
                        DbdProcessKind::LauncherOnly
                    },
                    last_scan: Instant::now(),
                });
            } else {
                *guard = Some(CachedDbdWin {
                    hwnd: 0,
                    pid: 0,
                    kind: DbdProcessKind::None,
                    last_scan: Instant::now(),
                });
            }
        }
        if let Some(cand) = best {
            let kind = if cand.is_shipping {
                DbdProcessKind::Shipping
            } else {
                DbdProcessKind::LauncherOnly
            };
            Some((cand.rect, kind))
        } else {
            fallback_launcher.map(|wr| (wr, DbdProcessKind::LauncherOnly))
        }
    }
}

/// On-demand diagnostics snapshot of DBD process & window state (detects minimized/cloaked/launcher-only states).
pub fn dbd_window_telemetry(monitors: &[MonitorSnap]) -> DbdWindowTelemetry {
    if let Some((wr, kind)) = find_dbd_window_with_kind() {
        return DbdWindowTelemetry {
            process_kind: kind,
            window: Some(wr),
            is_foreground: is_dbd_foreground(),
            is_minimized: false,
            is_cloaked: false,
            is_borderless_or_popup: is_window_borderless_or_popup_style(wr.hwnd),
            fills_monitor: is_rect_filling_monitor(wr.x, wr.y, wr.width, wr.height, monitors),
        };
    }

    let pids = collect_dbd_pids();
    if pids.is_empty() {
        return DbdWindowTelemetry {
            process_kind: DbdProcessKind::None,
            window: None,
            is_foreground: false,
            is_minimized: false,
            is_cloaked: false,
            is_borderless_or_popup: false,
            fills_monitor: false,
        };
    }
    let process_kind = if pids.iter().any(|&(_, k)| k.is_shipping()) {
        DbdProcessKind::Shipping
    } else {
        DbdProcessKind::LauncherOnly
    };

    struct HiddenState {
        pids: Vec<u32>,
        minimized: bool,
        cloaked: bool,
    }
    unsafe extern "system" fn hidden_proc(hwnd: HWND, lparam: LPARAM) -> BOOL {
        let st = &mut *(lparam.0 as *mut HiddenState);
        let mut pid = 0u32;
        GetWindowThreadProcessId(hwnd, Some(&mut pid));
        if st.pids.contains(&pid) {
            if IsIconic(hwnd).as_bool() {
                st.minimized = true;
            }
            if is_window_cloaked(hwnd) {
                st.cloaked = true;
            }
        }
        windows::Win32::Foundation::TRUE
    }
    let mut hidden = HiddenState {
        pids: pids.iter().map(|&(p, _)| p).collect(),
        minimized: false,
        cloaked: false,
    };
    unsafe {
        let _ = EnumWindows(Some(hidden_proc), LPARAM(&mut hidden as *mut _ as isize));
    }

    DbdWindowTelemetry {
        process_kind,
        window: None,
        is_foreground: false,
        is_minimized: hidden.minimized,
        is_cloaked: hidden.cloaked,
        is_borderless_or_popup: false,
        fills_monitor: false,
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

