use std::ffi::OsString;
use std::os::windows::ffi::OsStringExt;
use std::time::{Duration, Instant};

use windows::Win32::Foundation::{HWND, POINT, RECT};
use windows::Win32::Graphics::Gdi::{
    ClientToScreen, GetMonitorInfoW, MonitorFromWindow, MONITORINFO, MONITOR_DEFAULTTONEAREST,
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

