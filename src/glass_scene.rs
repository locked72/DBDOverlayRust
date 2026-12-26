//! Physical geometry reported by native overlay painters, plus native Windows DWM Acrylic
//! backdrop management for the main settings window (0 ms startup blur, 0 px drag lag).
use serde::{Deserialize, Serialize};
use std::cell::{Cell, RefCell};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicI8, AtomicIsize, AtomicU64, Ordering};
use std::sync::{Mutex, OnceLock};
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Dwm::{
    DwmEnableBlurBehindWindow, DwmExtendFrameIntoClientArea, DwmGetWindowAttribute,
    DwmSetWindowAttribute, DWMSBT_NONE, DWMWA_CAPTION_COLOR, DWMWA_CLOAKED,
    DWMWA_EXTENDED_FRAME_BOUNDS, DWMWA_SYSTEMBACKDROP_TYPE, DWMWA_USE_IMMERSIVE_DARK_MODE,
    DWMWA_WINDOW_CORNER_PREFERENCE, DWMWCP_ROUND, DWM_BB_BLURREGION, DWM_BB_ENABLE, DWM_BLURBEHIND,
};
use windows::Win32::Graphics::Gdi::{
    CreateRectRgn, DeleteObject, GetMonitorInfoW, InvalidateRect, MonitorFromPoint,
    MonitorFromWindow, HMONITOR, MONITORINFO, MONITOR_DEFAULTTONEAREST, MONITOR_DEFAULTTONULL,
    MONITOR_DEFAULTTOPRIMARY,
};
use windows::Win32::System::LibraryLoader::{GetModuleHandleW, GetProcAddress};
use windows::Win32::UI::Controls::MARGINS;
use windows::Win32::UI::HiDpi::{GetDpiForMonitor, GetDpiForSystem, MDT_EFFECTIVE_DPI};
use windows::Win32::UI::WindowsAndMessaging::*;

#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize)]
pub struct Surface {
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
    pub r: i32,
}
impl Surface {
    pub fn intersects(&self, x: i32, y: i32, w: i32, h: i32) -> bool {
        self.x < x + w && x < self.x + self.w && self.y < y + h && y < self.y + self.h
    }
    pub fn contained_in(&self, x: i32, y: i32, w: i32, h: i32) -> bool {
        let tol = 2;
        self.x >= x - tol
            && self.y >= y - tol
            && self.x + self.w <= x + w + tol
            && self.y + self.h <= y + h + tol
    }
    pub fn translated(mut self, x: i32, y: i32) -> Self {
        self.x += x;
        self.y += y;
        self
    }
}
thread_local! {
    static DRAW: RefCell<Option<Vec<Surface>>> = const { RefCell::new(None) };
    static OPTICAL_ACTIVE: Cell<bool> = const { Cell::new(false) };
}
pub fn begin() {
    DRAW.with(|v| *v.borrow_mut() = Some(Vec::new()));
}
pub fn finish() -> Vec<Surface> {
    DRAW.with(|v| v.borrow_mut().take().unwrap_or_default())
}
pub fn is_optical_active() -> bool {
    OPTICAL_ACTIVE.with(Cell::get)
}
#[cfg(test)]
pub fn collect<T>(paint: impl FnOnce() -> T) -> (T, Vec<Surface>) {
    collect_optical(false, paint)
}
pub fn collect_optical<T>(optical: bool, paint: impl FnOnce() -> T) -> (T, Vec<Surface>) {
    let prev = OPTICAL_ACTIVE.with(|c| c.replace(optical));
    begin();
    let result = paint();
    let surfaces = finish();
    OPTICAL_ACTIVE.with(|c| c.set(prev));
    (result, surfaces)
}
pub fn plate(x: f32, y: f32, w: f32, h: f32, r: f32) {
    DRAW.with(|v| {
        if let Some(list) = v.borrow_mut().as_mut() {
            let s = Surface {
                x: x.round() as i32,
                y: y.round() as i32,
                w: w.round() as i32,
                h: h.round() as i32,
                r: r.round() as i32,
            };
            if s.w > 1 && s.h > 1 {
                list.push(s);
            }
        }
    });
}
pub fn control(ui: &egui::Ui, rect: egui::Rect, radius: f32) {
    if ui.clip_rect().contains_rect(rect) {
        let p = ui.ctx().pixels_per_point();
        plate(
            rect.left() * p,
            rect.top() * p,
            rect.width() * p,
            rect.height() * p,
            radius * p,
        );
    }
}
static MENU_HWND: AtomicIsize = AtomicIsize::new(0);
static MENU_AFFINITY: AtomicI8 = AtomicI8::new(-1);
static MENU_DESIRED_EXCLUDED: AtomicI8 = AtomicI8::new(-1);
static MENU_WAS_MINIMIZED: AtomicBool = AtomicBool::new(false);
static MENU_GLASS_ACTIVE: AtomicBool = AtomicBool::new(false);
static MENU_SUBCLASSED: AtomicBool = AtomicBool::new(false);
static PREV_MENU_WNDPROC: AtomicIsize = AtomicIsize::new(0);
static MENU_IN_MOVESIZE: AtomicBool = AtomicBool::new(false);
static MENU_TOUCHED_TOP_SNAP: AtomicBool = AtomicBool::new(false);
static MENU_SNAP_PAUSED: AtomicBool = AtomicBool::new(false);
static MENU_BG_OCCLUDED: AtomicBool = AtomicBool::new(false);
static MENU_RECT_CACHE: Mutex<Option<RECT>> = Mutex::new(None);
static MENU_RECT_EPOCH: AtomicU64 = AtomicU64::new(0);
static LAST_NORMAL_WINDOW: Mutex<Option<WindowPlacementState>> = Mutex::new(None);
static WINDOW_STATE_DIRTY: AtomicBool = AtomicBool::new(false);
static PENDING_MIXED_DPI_POS: Mutex<Option<(i32, i32)>> = Mutex::new(None);

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct WindowPlacementState {
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
    pub maximized: bool,
    #[serde(default = "default_window_dpi_scale")]
    pub dpi_scale: f32,
    /// Physical desktop pixel origin of the window outer rect (independent of per-monitor DPI),
    /// preventing mixed-DPI dual-monitor drift and off-screen launches after DPI changes.
    #[serde(default)]
    pub phys_x: Option<i32>,
    #[serde(default)]
    pub phys_y: Option<i32>,
}

fn default_window_dpi_scale() -> f32 {
    1.0
}

impl WindowPlacementState {
    pub fn effective_dpi_scale(&self) -> f32 {
        if self.dpi_scale.is_finite() && (0.5..=4.0).contains(&self.dpi_scale) {
            self.dpi_scale
        } else {
            1.0
        }
    }

    pub fn effective_phys_origin(&self) -> (i32, i32) {
        let scale = self.effective_dpi_scale();
        (
            self.phys_x.unwrap_or_else(|| (self.x * scale).round() as i32),
            self.phys_y.unwrap_or_else(|| (self.y * scale).round() as i32),
        )
    }

    pub fn is_valid_size(&self) -> bool {
        self.width.is_finite()
            && self.height.is_finite()
            && self.width >= 860.0
            && self.height >= 580.0
            && self.width <= 7680.0
            && self.height <= 4320.0
    }

    pub fn is_valid_position(&self) -> bool {
        let (px, py) = self.effective_phys_origin();
        self.x.is_finite()
            && self.y.is_finite()
            && self.x > -10_000.0
            && self.y > -10_000.0
            && self.x < 16_000.0
            && self.y < 16_000.0
            && (-20_000..=32_000).contains(&px)
            && (-20_000..=32_000).contains(&py)
    }

    pub fn active_monitor(&self) -> Option<HMONITOR> {
        if !self.is_valid_position() {
            return None;
        }
        let (px, py) = self.effective_phys_origin();
        let probe = POINT {
            x: px.saturating_add(48),
            y: py.saturating_add(24),
        };
        let mon = unsafe { MonitorFromPoint(probe, MONITOR_DEFAULTTONULL) };
        (!mon.is_invalid()).then_some(mon)
    }
}

fn monitor_work_and_dpi(mon: HMONITOR) -> Option<(RECT, f32)> {
    if mon.is_invalid() {
        return None;
    }
    let mut mi = MONITORINFO {
        cbSize: std::mem::size_of::<MONITORINFO>() as u32,
        ..Default::default()
    };
    if !unsafe { GetMonitorInfoW(mon, &mut mi).as_bool() } {
        return None;
    }
    let mut dpi_x = 0u32;
    let mut dpi_y = 0u32;
    let dpi = if unsafe { GetDpiForMonitor(mon, MDT_EFFECTIVE_DPI, &mut dpi_x, &mut dpi_y) }.is_ok()
        && dpi_x >= 48
    {
        dpi_x as f32
    } else {
        unsafe { GetDpiForSystem() as f32 }
    };
    let scale = (dpi / 96.0).clamp(0.5, 4.0);
    Some((mi.rcWork, scale))
}

fn resolve_saved_window_geometry_for_monitor(
    mut vb: egui::ViewportBuilder,
    saved: Option<WindowPlacementState>,
    target_work: Option<(RECT, f32)>,
    primary_dpi: f32,
    on_active_monitor: bool,
) -> (egui::ViewportBuilder, Option<(i32, i32)>) {
    let valid = saved.filter(WindowPlacementState::is_valid_size);
    let primary_scale = if primary_dpi.is_finite() && (0.5..=4.0).contains(&primary_dpi) {
        primary_dpi
    } else {
        1.0
    };
    let (mut w, mut h) = valid.map_or((1060.0, 710.0), |s| (s.width, s.height));
    if let Some((work, target_dpi)) = target_work {
        let t_scale = target_dpi.clamp(0.5, 4.0);
        let max_w = ((work.right - work.left) as f32 / t_scale - 16.0).max(860.0);
        let max_h = ((work.bottom - work.top) as f32 / t_scale - 44.0).max(580.0);
        w = w.clamp(860.0, max_w);
        h = h.clamp(580.0, max_h);
    }
    let maximized = valid.is_some_and(|s| s.maximized);
    vb = vb
        .with_inner_size([w, h])
        .with_min_inner_size([860.0, 580.0])
        .with_fullscreen(false)
        .with_maximized(maximized);

    let mut pending_mixed_dpi = None;
    vb.position = if let Some(s) = valid.filter(|_| on_active_monitor) {
        let (mut px, mut py) = s.effective_phys_origin();
        let target_dpi = if let Some((work, tdpi)) = target_work {
            let t_scale = tdpi.clamp(0.5, 4.0);
            let outer_w_phys = ((w + 16.0) * t_scale).ceil() as i32;
            let outer_h_phys = ((h + 44.0) * t_scale).ceil() as i32;
            let max_px = (work.right - outer_w_phys).max(work.left);
            let max_py = (work.bottom - outer_h_phys).max(work.top);
            px = px.clamp(work.left, max_px);
            py = py.clamp(work.top, max_py);
            t_scale
        } else {
            primary_scale
        };
        if (target_dpi - primary_scale).abs() > 0.01 && !maximized {
            pending_mixed_dpi = Some((px, py));
        }
        Some(egui::pos2(
            px as f32 / primary_scale,
            py as f32 / primary_scale,
        ))
    } else {
        None
    };
    (vb, pending_mixed_dpi)
}

fn window_state_path() -> Option<PathBuf> {
    #[cfg(test)]
    {
        None
    }
    #[cfg(not(test))]
    {
        std::env::var_os("APPDATA")
            .map(PathBuf::from)
            .filter(|p| p.is_absolute())
            .map(|p| p.join("DBD Overlay Suite/data/window.json"))
    }
}

pub fn load_normal_window_geometry() -> Option<WindowPlacementState> {
    let path = window_state_path()?;
    let state = load_normal_window_geometry_from(&path)?;
    if let Ok(mut guard) = LAST_NORMAL_WINDOW.lock() {
        *guard = Some(state);
    }
    Some(state)
}

pub fn menu_rect_epoch() -> u64 {
    MENU_RECT_EPOCH.load(Ordering::Acquire)
}

pub(crate) fn load_normal_window_geometry_from(path: &Path) -> Option<WindowPlacementState> {
    let raw = std::fs::read_to_string(path).ok()?;
    let state: WindowPlacementState = serde_json::from_str(raw.trim_start_matches('\u{FEFF}')).ok()?;
    state.is_valid_size().then_some(state)
}

/// Applies our validated `window.json` placement (or clean `1060×710` defaults) to an
/// `egui::ViewportBuilder`, clamped to the active monitor's logical work area and converted via
/// live monitor DPI so DPI changes or mixed-DPI multi-monitor layouts never place the window
/// off-screen or oversized. Invoked from `NativeOptions::window_builder` so it runs **after**
/// `eframe`'s `load_window_settings(storage)`, overriding any legacy/corrupt `app.ron` `"window"`.
pub fn apply_saved_window_geometry(
    vb: egui::ViewportBuilder,
    saved: Option<WindowPlacementState>,
) -> egui::ViewportBuilder {
    let primary_mon = unsafe { MonitorFromPoint(POINT { x: 0, y: 0 }, MONITOR_DEFAULTTOPRIMARY) };
    let primary_info = monitor_work_and_dpi(primary_mon);
    let primary_dpi = primary_info.map_or_else(
        || (unsafe { GetDpiForSystem() } as f32 / 96.0).clamp(0.5, 4.0),
        |(_, d)| d,
    );
    let valid = saved.filter(WindowPlacementState::is_valid_size);
    let (on_active_monitor, target_work) = if let Some(mon) = valid.and_then(|s| s.active_monitor()) {
        (true, monitor_work_and_dpi(mon).or(primary_info))
    } else {
        (false, primary_info)
    };
    let (vb, pending_mixed) = resolve_saved_window_geometry_for_monitor(
        vb,
        valid,
        target_work,
        primary_dpi,
        on_active_monitor,
    );
    if let Ok(mut guard) = PENDING_MIXED_DPI_POS.lock() {
        *guard = pending_mixed;
    }
    vb
}

pub fn record_normal_window_geometry(
    inner: egui::Rect,
    outer: egui::Rect,
    maximized: bool,
    dpi_scale: f32,
) {
    let w = inner.width();
    let h = inner.height();
    let x = outer.min.x;
    let y = outer.min.y;
    let scale = if dpi_scale.is_finite() && (0.5..=4.0).contains(&dpi_scale) {
        dpi_scale
    } else {
        1.0
    };
    let phys_x = (x * scale).round() as i32;
    let phys_y = (y * scale).round() as i32;
    let candidate = WindowPlacementState {
        x,
        y,
        width: w,
        height: h,
        maximized,
        dpi_scale: scale,
        phys_x: Some(phys_x),
        phys_y: Some(phys_y),
    };
    if !candidate.is_valid_size() || !candidate.is_valid_position() {
        return;
    }
    if let Ok(mut guard) = LAST_NORMAL_WINDOW.lock() {
        let next = if maximized {
            if let Some(prev) = *guard {
                // Keep `prev`'s exact normal coordinates AND its matching `dpi_scale` / `phys_x/y`
                // intact when maximizing (even onto a different-DPI monitor via Win+Shift+Arrow)!
                WindowPlacementState {
                    maximized: true,
                    ..prev
                }
            } else {
                WindowPlacementState {
                    x,
                    y,
                    width: 1060.0,
                    height: 710.0,
                    maximized: true,
                    dpi_scale: scale,
                    phys_x: Some(phys_x),
                    phys_y: Some(phys_y),
                }
            }
        } else {
            candidate
        };
        if *guard != Some(next) {
            *guard = Some(next);
            WINDOW_STATE_DIRTY.store(true, Ordering::Relaxed);
        }
    }
}

pub fn save_normal_window_geometry_if_dirty() {
    if !WINDOW_STATE_DIRTY.swap(false, Ordering::AcqRel) {
        return;
    }
    let Some(path) = window_state_path() else {
        return;
    };
    let state = LAST_NORMAL_WINDOW.lock().ok().and_then(|g| *g);
    if let Some(state) = state {
        let _ = save_normal_window_geometry_to(&path, state);
    }
}

pub(crate) fn save_normal_window_geometry_to(
    path: &Path,
    state: WindowPlacementState,
) -> std::io::Result<()> {
    if !state.is_valid_size() {
        return Ok(());
    }
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let body = serde_json::to_string(&state)
        .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e))?;
    let tmp = path.with_extension("json.tmp");
    std::fs::write(&tmp, body)?;
    if std::fs::rename(&tmp, path).is_err() {
        let _ = std::fs::remove_file(path);
        std::fs::rename(&tmp, path)?;
    }
    Ok(())
}
static WCA_STATE_LOCK: Mutex<Option<bool>> = Mutex::new(None);
static OPTICAL_WAKE_EVENT: OnceLock<Mutex<Option<std::sync::Arc<crate::optical_native::WakeEvent>>>> = OnceLock::new();
static OPTICAL_WAKE_ACTIVE: AtomicBool = AtomicBool::new(false);

pub fn register_optical_wake(event: Option<std::sync::Arc<crate::optical_native::WakeEvent>>) {
    OPTICAL_WAKE_ACTIVE.store(event.is_some(), Ordering::Release);
    let lock = OPTICAL_WAKE_EVENT.get_or_init(|| Mutex::new(None));
    if let Ok(mut guard) = lock.lock() {
        *guard = event;
    }
}

pub fn signal_optical_wake() {
    crate::optical_native::mark_scene_dirty();
    if !OPTICAL_WAKE_ACTIVE.load(Ordering::Acquire) {
        return;
    }
    if let Some(lock) = OPTICAL_WAKE_EVENT.get() {
        let ev = lock.lock().ok().and_then(|g| g.clone());
        if let Some(ev) = ev {
            ev.signal();
        }
    }
}

pub fn is_menu_snap_paused() -> bool {
    MENU_SNAP_PAUSED.load(Ordering::Relaxed)
}

pub fn is_menu_source(source: &Source) -> bool {
    if source.kind != SourceKind::Window {
        return false;
    }
    let Some(m) = menu_hwnd() else {
        return false;
    };
    source.id.parse::<isize>().ok() == Some(m.0 as isize)
}

unsafe fn is_win11_snap_bar_visible(mon: RECT) -> bool {
    let Ok(mut cur) = GetTopWindow(None) else {
        return false;
    };
    let mut buf = [0u16; 64];
    for _ in 0..48 {
        if IsWindowVisible(cur).as_bool() {
            let len = GetClassNameW(cur, &mut buf);
            if len > 0 {
                let wide = &buf[..len as usize];
                if utf16_eq_ascii(wide, "XamlExplorerHostIslandWindow")
                    || utf16_eq_ascii(wide, "Shell_LightDismissOverlay")
                {
                    let mut cloaked = 0u32;
                    let _ = DwmGetWindowAttribute(
                        cur,
                        DWMWA_CLOAKED,
                        (&mut cloaked as *mut u32).cast(),
                        4,
                    );
                    let mut r = RECT::default();
                    if cloaked == 0
                        && GetWindowRect(cur, &mut r).is_ok()
                        && r.top >= mon.top - 12
                        && r.top <= mon.top + 64
                        && r.bottom <= mon.top + 220
                        && (r.right - r.left) >= 240
                        && (r.bottom - r.top) >= 40
                    {
                        return true;
                    }
                }
            }
        }
        let Ok(next) = GetWindow(cur, GW_HWNDNEXT) else {
            break;
        };
        cur = next;
    }
    false
}

unsafe fn sync_menu_snap_blur(hwnd: HWND) {
    if !MENU_GLASS_ACTIVE.load(Ordering::Relaxed) || !MENU_IN_MOVESIZE.load(Ordering::Relaxed) {
        return;
    }
    let mut pt = POINT::default();
    if GetCursorPos(&mut pt).is_err() {
        return;
    }
    let hmon = MonitorFromPoint(pt, MONITOR_DEFAULTTONEAREST);
    let mut mi = MONITORINFO {
        cbSize: std::mem::size_of::<MONITORINFO>() as u32,
        ..Default::default()
    };
    if !GetMonitorInfoW(hmon, &mut mi).as_bool() {
        return;
    }
    let mon = mi.rcMonitor;
    if pt.y <= mon.top + 14 {
        MENU_TOUCHED_TOP_SNAP.store(true, Ordering::Relaxed);
    }
    let snap_win = is_win11_snap_bar_visible(mon);
    let mut cloaked = 0u32;
    let _ = DwmGetWindowAttribute(hwnd, DWMWA_CLOAKED, (&mut cloaked as *mut u32).cast(), 4);
    if MENU_TOUCHED_TOP_SNAP.load(Ordering::Relaxed)
        && pt.y > mon.top + 240
        && !snap_win
        && cloaked == 0
    {
        MENU_TOUCHED_TOP_SNAP.store(false, Ordering::Relaxed);
    }
    let should_pause = snap_win || cloaked != 0 || MENU_TOUCHED_TOP_SNAP.load(Ordering::Relaxed);
    if should_pause {
        if !MENU_SNAP_PAUSED.swap(true, Ordering::Relaxed) {
            apply_wca_blur(hwnd, false);
        }
    } else if MENU_SNAP_PAUSED.swap(false, Ordering::Relaxed) {
        apply_wca_blur(hwnd, true);
    }
}

unsafe extern "system" fn menu_snap_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    // Keep ACCENT_ENABLE_ACRYLICBLURBEHIND active continuously during normal dragging,
    // resizing, maximizing, and restoring — ONLY suppress it while Windows 11's top Snap Bar
    // shrinks the dragged window thumbnail, which otherwise detaches the legacy WCA Acrylic quad
    // as a giant empty blurred ghost sheet behind the window.
    let mut reapply_affinity = false;
    match msg {
        WM_ENTERSIZEMOVE => {
            MENU_IN_MOVESIZE.store(true, Ordering::Relaxed);
            MENU_TOUCHED_TOP_SNAP.store(false, Ordering::Relaxed);
        }
        WM_MOVING => {
            sync_menu_snap_blur(hwnd);
            if OPTICAL_WAKE_ACTIVE.load(Ordering::Relaxed) {
                signal_optical_wake();
            }
        }
        WM_WINDOWPOSCHANGING => {
            sync_menu_snap_blur(hwnd);
            if OPTICAL_WAKE_ACTIVE.load(Ordering::Relaxed) && lparam.0 != 0 {
                let wp = &*(lparam.0 as *const WINDOWPOS);
                let unchanged = SWP_NOMOVE.0 | SWP_NOSIZE.0 | SWP_NOZORDER.0;
                if (wp.flags.0 & unchanged) != unchanged {
                    signal_optical_wake();
                }
            }
        }
        WM_WINDOWPOSCHANGED => {
            MENU_RECT_EPOCH.fetch_add(1, Ordering::AcqRel);
            if let Ok(mut cache) = MENU_RECT_CACHE.lock() {
                *cache = None;
            }
            if OPTICAL_WAKE_ACTIVE.load(Ordering::Relaxed) && lparam.0 != 0 {
                let wp = &*(lparam.0 as *const WINDOWPOS);
                let unchanged = SWP_NOMOVE.0 | SWP_NOSIZE.0 | SWP_NOZORDER.0;
                if (wp.flags.0 & unchanged) != unchanged {
                    signal_optical_wake();
                }
            }
        }
        WM_EXITSIZEMOVE => {
            MENU_IN_MOVESIZE.store(false, Ordering::Relaxed);
            MENU_TOUCHED_TOP_SNAP.store(false, Ordering::Relaxed);
            MENU_SNAP_PAUSED.store(false, Ordering::Relaxed);
            MENU_RECT_EPOCH.fetch_add(1, Ordering::AcqRel);
            if let Ok(mut cache) = MENU_RECT_CACHE.lock() {
                *cache = None;
            }
            // Converge WCA Acrylic to the exact desired state unconditionally (catches cases
            // where `MENU_BG_OCCLUDED` cleared while `MENU_IN_MOVESIZE` deferred WCA updates!).
            sync_menu_wca_state(hwnd, true);
            if OPTICAL_WAKE_ACTIVE.load(Ordering::Relaxed) {
                signal_optical_wake();
            }
        }
        WM_SIZE => {
            if wparam.0 == SIZE_MINIMIZED as usize {
                MENU_WAS_MINIMIZED.store(true, Ordering::Relaxed);
                MENU_IN_MOVESIZE.store(false, Ordering::Relaxed);
            } else if wparam.0 == SIZE_RESTORED as usize || wparam.0 == SIZE_MAXIMIZED as usize {
                if MENU_WAS_MINIMIZED.swap(false, Ordering::Relaxed) {
                    MENU_BG_OCCLUDED.store(false, Ordering::Relaxed);
                    // Force capture affinity & WCA Acrylic re-application after taskbar
                    // minimize -> restore (Win32 sends `WM_SIZE`, not `WM_SHOWWINDOW`).
                    MENU_AFFINITY.store(-1, Ordering::Relaxed);
                    MENU_SNAP_PAUSED.store(false, Ordering::Relaxed);
                    if let Ok(mut guard) = WCA_STATE_LOCK.lock() {
                        *guard = None;
                    }
                    reapply_affinity = true;
                    if !MENU_IN_MOVESIZE.load(Ordering::Relaxed) {
                        sync_menu_wca_state(hwnd, true);
                    }
                } else if !MENU_IN_MOVESIZE.load(Ordering::Relaxed)
                    && MENU_SNAP_PAUSED.swap(false, Ordering::Relaxed)
                {
                    sync_menu_wca_state(hwnd, false);
                }
            }
        }
        WM_ACTIVATE if (wparam.0 & 0xFFFF) != 0 => {
            MENU_BG_OCCLUDED.store(false, Ordering::Relaxed);
            if !MENU_IN_MOVESIZE.load(Ordering::Relaxed) {
                sync_menu_wca_state(hwnd, true);
            }
        }
        WM_SHOWWINDOW if wparam.0 != 0 => {
            MENU_WAS_MINIMIZED.store(false, Ordering::Relaxed);
            MENU_BG_OCCLUDED.store(false, Ordering::Relaxed);
            // Force capture affinity & WCA Acrylic re-application after hidden -> shown so
            // Windows 10 2004-22H2 never drops menu exclusion or DWM Acrylic on restore.
            MENU_AFFINITY.store(-1, Ordering::Relaxed);
            if let Ok(mut guard) = WCA_STATE_LOCK.lock() {
                *guard = None;
            }
            reapply_affinity = true;
            if !MENU_IN_MOVESIZE.load(Ordering::Relaxed) {
                sync_menu_wca_state(hwnd, true);
            }
        }
        WM_DWMCOMPOSITIONCHANGED => {
            // DWM restart / TDR drops cached WCA Acrylic policy, frame margins, and capture affinity:
            // invalidate our caches and re-apply the active theme's full DWM caption/backdrop state.
            if let Ok(mut guard) = WCA_STATE_LOCK.lock() {
                *guard = None;
            }
            MENU_AFFINITY.store(-1, Ordering::Relaxed);
            reapply_affinity = true;
            let theme = if MENU_GLASS_ACTIVE.load(Ordering::Relaxed) {
                crate::config::UiTheme::LiquidGlass
            } else {
                crate::config::UiTheme::Graphite
            };
            caption(theme);
            let _ = InvalidateRect(hwnd, None, false);
        }
        WM_DISPLAYCHANGE => {
            MENU_RECT_EPOCH.fetch_add(1, Ordering::AcqRel);
            if let Ok(mut cache) = MENU_RECT_CACHE.lock() {
                *cache = None;
            }
            crate::overlay::note_display_changed();
        }
        _ => {}
    }
    let prev = PREV_MENU_WNDPROC.load(Ordering::Acquire);
    let res = if prev != 0 {
        let prev_proc: WNDPROC = std::mem::transmute(prev);
        CallWindowProcW(prev_proc, hwnd, msg, wparam, lparam)
    } else {
        DefWindowProcW(hwnd, msg, wparam, lparam)
    };
    if reapply_affinity && !hwnd.0.is_null() {
        let desired = MENU_DESIRED_EXCLUDED.load(Ordering::Relaxed);
        if desired >= 0 {
            sync_menu_capture_affinity(desired != 0);
        }
    }
    res
}

unsafe fn ensure_menu_subclass(hwnd: HWND) {
    if !MENU_SUBCLASSED.swap(true, Ordering::AcqRel) {
        let prev = SetWindowLongPtrW(hwnd, GWLP_WNDPROC, menu_snap_wnd_proc as *const () as isize);
        if prev != 0 {
            PREV_MENU_WNDPROC.store(prev, Ordering::Release);
            MENU_WAS_MINIMIZED.store(IsIconic(hwnd).as_bool(), Ordering::Relaxed);
        } else {
            MENU_SUBCLASSED.store(false, Ordering::Release);
        }
    }
}

/// Computes an adjusted outer `(x, y, w, h)` so the window's visible DWM frame stays inside
/// the monitor work area (never overlapping the Windows taskbar on startup/restore).
fn clamp_outer_rect_to_work_area(
    outer: RECT,
    visible: RECT,
    work: RECT,
) -> Option<(i32, i32, i32, i32)> {
    let outer_w = outer.right - outer.left;
    let outer_h = outer.bottom - outer.top;
    let work_w = work.right - work.left;
    let work_h = work.bottom - work.top;
    if outer_w <= 0 || outer_h <= 0 || work_w <= 0 || work_h <= 0 {
        return None;
    }
    let pad_l = (visible.left - outer.left).clamp(0, 32);
    let pad_t = (visible.top - outer.top).clamp(0, 32);
    let pad_r = (outer.right - visible.right).clamp(0, 32);
    let pad_b = (outer.bottom - visible.bottom).clamp(0, 32);

    let vis_w = (outer_w - pad_l - pad_r).max(1);
    let vis_h = (outer_h - pad_t - pad_b).max(1);
    let new_vis_w = vis_w.min(work_w);
    let new_vis_h = vis_h.min(work_h);

    let mut new_vis_l = visible.left;
    let mut new_vis_t = visible.top;
    if new_vis_l + new_vis_w > work.right {
        new_vis_l = work.right - new_vis_w;
    }
    if new_vis_l < work.left {
        new_vis_l = work.left;
    }
    if new_vis_t + new_vis_h > work.bottom {
        new_vis_t = work.bottom - new_vis_h;
    }
    if new_vis_t < work.top {
        new_vis_t = work.top;
    }

    let new_x = new_vis_l - pad_l;
    let new_y = new_vis_t - pad_t;
    let new_w = new_vis_w + pad_l + pad_r;
    let new_h = new_vis_h + pad_t + pad_b;
    ((new_x, new_y, new_w, new_h) != (outer.left, outer.top, outer_w, outer_h))
        .then_some((new_x, new_y, new_w, new_h))
}

unsafe fn clamp_menu_window_to_work_area(hwnd: HWND) {
    if IsZoomed(hwnd).as_bool() || IsIconic(hwnd).as_bool() {
        return;
    }
    let mon = MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST);
    let mut mi = MONITORINFO {
        cbSize: std::mem::size_of::<MONITORINFO>() as u32,
        ..Default::default()
    };
    if mon.is_invalid() || !GetMonitorInfoW(mon, &mut mi).as_bool() {
        return;
    }
    let mut outer = RECT::default();
    if GetWindowRect(hwnd, &mut outer).is_err() {
        return;
    }
    let mut visible = RECT::default();
    let visible = if DwmGetWindowAttribute(
        hwnd,
        DWMWA_EXTENDED_FRAME_BOUNDS,
        (&mut visible as *mut RECT).cast(),
        std::mem::size_of::<RECT>() as u32,
    )
    .is_ok()
        && visible.right > visible.left
        && visible.bottom > visible.top
    {
        visible
    } else {
        outer
    };
    if let Some((nx, ny, nw, nh)) = clamp_outer_rect_to_work_area(outer, visible, mi.rcWork) {
        let mut flags = SWP_NOZORDER | SWP_NOACTIVATE;
        if nw == outer.right - outer.left && nh == outer.bottom - outer.top {
            flags |= SWP_NOSIZE;
        }
        let _ = SetWindowPos(hwnd, None, nx, ny, nw, nh, flags);
        if let Ok(mut cache) = MENU_RECT_CACHE.lock() {
            *cache = None;
        }
    }
}

pub fn menu_window(hwnd: isize) {
    if MENU_HWND.swap(hwnd, Ordering::AcqRel) != hwnd {
        MENU_AFFINITY.store(-1, Ordering::Relaxed);
    }
    if let Ok(mut cache) = MENU_RECT_CACHE.lock() {
        *cache = None;
    }
    if hwnd != 0 {
        let hwnd_win = HWND(hwnd as *mut _);
        unsafe {
            ensure_menu_subclass(hwnd_win);
            if let Some((px, py)) = PENDING_MIXED_DPI_POS.lock().ok().and_then(|mut g| g.take()) {
                if !IsZoomed(hwnd_win).as_bool() && !IsIconic(hwnd_win).as_bool() {
                    let _ = SetWindowPos(
                        hwnd_win,
                        None,
                        px,
                        py,
                        0,
                        0,
                        SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE,
                    );
                }
            }
            clamp_menu_window_to_work_area(hwnd_win);
        }
    }
}
pub fn menu_hwnd() -> Option<HWND> {
    let raw = MENU_HWND.load(Ordering::Acquire);
    (raw != 0).then_some(HWND(raw as *mut _))
}
#[inline]
pub(crate) fn effective_menu_capture_excluded(excluded: bool, os_supported: bool) -> bool {
    excluded && os_supported
}

pub fn sync_menu_capture_affinity(excluded: bool) {
    MENU_DESIRED_EXCLUDED.store(i8::from(excluded), Ordering::Relaxed);
    // On Windows 10 <2004 (build <19041), WDA_EXCLUDEFROMCAPTURE degrades to WDA_MONITOR and
    // turns the settings menu into a solid black box in OBS/Discord — gate with OS check!
    let effective = effective_menu_capture_excluded(
        excluded,
        crate::overlay::supports_exclude_from_capture_os(),
    );
    let target = i8::from(effective);
    if MENU_AFFINITY.load(Ordering::Relaxed) == target {
        return;
    }
    let Some(hwnd) = menu_hwnd() else { return };
    let aff = if effective {
        WDA_EXCLUDEFROMCAPTURE
    } else {
        WDA_NONE
    };
    if unsafe { SetWindowDisplayAffinity(hwnd, aff) }.is_ok() {
        MENU_AFFINITY.store(target, Ordering::Relaxed);
    }
}

unsafe fn cached_menu_rect(hwnd: HWND) -> Option<RECT> {
    let cached_r = MENU_RECT_CACHE.lock().ok().and_then(|g| *g);
    cached_r.or_else(|| {
        let epoch_before = MENU_RECT_EPOCH.load(Ordering::Acquire);
        let mut r = RECT::default();
        let ok = DwmGetWindowAttribute(
            hwnd,
            DWMWA_EXTENDED_FRAME_BOUNDS,
            (&mut r as *mut RECT).cast(),
            std::mem::size_of::<RECT>() as u32,
        )
        .is_ok()
            || GetWindowRect(hwnd, &mut r).is_ok();
        if ok && r.right > r.left && r.bottom > r.top {
            if MENU_RECT_EPOCH.load(Ordering::Acquire) == epoch_before {
                if let Ok(mut cache) = MENU_RECT_CACHE.lock() {
                    if MENU_RECT_EPOCH.load(Ordering::Acquire) == epoch_before {
                        *cache = Some(r);
                    }
                }
            }
            Some(r)
        } else {
            None
        }
    })
}

unsafe fn menu_on_fullscreen_game_monitor(
    hwnd: HWND,
    game: crate::capture::WindowRect,
    rect_opt: Option<RECT>,
) -> bool {
    let mon = MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST);
    let mut mi = MONITORINFO {
        cbSize: std::mem::size_of::<MONITORINFO>() as u32,
        ..Default::default()
    };
    !mon.is_invalid()
        && GetMonitorInfoW(mon, &mut mi).as_bool()
        && game.x <= mi.rcMonitor.left + 8
        && game.y <= mi.rcMonitor.top + 8
        && game.x + game.width >= mi.rcMonitor.right - 8
        && game.y + game.height >= mi.rcMonitor.bottom - 8
        && rect_opt.is_none_or(|r| {
            r.left >= mi.rcMonitor.left - 24
                && r.top >= mi.rcMonitor.top - 24
                && r.right <= mi.rcMonitor.right + 24
                && r.bottom <= mi.rcMonitor.bottom + 24
        })
}

/// Asynchronously minimizes the main settings window without activating it (`SW_SHOWMINNOACTIVE`)
/// when the user switches into fullscreen DBD covering the monitor that hosts the settings window.
/// Never minimizes when DBD runs in the background, windowed, on another monitor, or while the
/// settings window itself has focus or is being dragged.
pub fn minimize_menu_if_covered_by_fullscreen(dbd_win: Option<crate::capture::WindowRect>) -> bool {
    let (Some(hwnd), Some(game)) = (menu_hwnd(), dbd_win) else {
        return false;
    };
    if MENU_IN_MOVESIZE.load(Ordering::Relaxed) {
        return false;
    }
    unsafe {
        if IsIconic(hwnd).as_bool() || !IsWindowVisible(hwnd).as_bool() {
            return false;
        }
        if GetForegroundWindow() == hwnd {
            return false;
        }
        let rect_opt = cached_menu_rect(hwnd);
        if !menu_on_fullscreen_game_monitor(hwnd, game, rect_opt) {
            return false;
        }
        ShowWindowAsync(hwnd, SW_SHOWMINNOACTIVE).as_bool()
    }
}

/// Pauses DWM Acrylic backdrop composition on the settings window while it is minimized
/// or completely hidden behind fullscreen DBD on the same monitor, eliminating hidden-window
/// DWM Acrylic GPU blur work during gameplay, and restores it immediately upon focus/return.
/// Returns `true` when the settings window is currently occluded or minimized.
pub fn sync_menu_background_occlusion(dbd_fg: bool, dbd_win: Option<crate::capture::WindowRect>) -> bool {
    let Some(hwnd) = menu_hwnd() else { return false };
    let occluded = unsafe {
        if IsIconic(hwnd).as_bool() || !IsWindowVisible(hwnd).as_bool() {
            true
        } else if dbd_fg {
            if let Some(game) = dbd_win {
                let fg = GetForegroundWindow();
                if fg == hwnd {
                    false
                } else {
                    let rect_opt = cached_menu_rect(hwnd);
                    let covered_directly = rect_opt.is_some_and(|r| {
                        r.left >= game.x - 8
                            && r.top >= game.y - 8
                            && r.right <= game.x + game.width + 8
                            && r.bottom <= game.y + game.height + 8
                    });
                    // Also treat the settings window as occluded if it sits on a monitor fully
                    // covered by fullscreen DBD (e.g. maximized menu with -8px Win11 border or
                    // dragged slightly off-edge on a single-monitor laptop) so WCA Acrylic blur
                    // and OpenGL SwapBuffers NEVER stay active behind fullscreen gameplay!
                    covered_directly || menu_on_fullscreen_game_monitor(hwnd, game, rect_opt)
                }
            } else {
                false
            }
        } else {
            false
        }
    };
    MENU_BG_OCCLUDED.store(occluded, Ordering::Relaxed);
    if !MENU_IN_MOVESIZE.load(Ordering::Relaxed) {
        unsafe {
            sync_menu_wca_state(hwnd, true);
        }
    }
    occluded
}

#[inline]
pub(crate) fn desired_menu_wca_blur(glass_active: bool, snap_paused: bool, bg_occluded: bool) -> bool {
    glass_active && !snap_paused && !bg_occluded
}

/// Converges the main window's WCA Acrylic state to `desired_menu_wca_blur(...)`.
/// Idempotent via `WCA_STATE_LOCK`: emits zero syscalls when already in the target state, and
/// invalidates the window when transitioning into enabled Acrylic so DWM repaints immediately.
unsafe fn sync_menu_wca_state(hwnd: HWND, invalidate_on_enable: bool) {
    let desired = desired_menu_wca_blur(
        MENU_GLASS_ACTIVE.load(Ordering::Relaxed),
        MENU_SNAP_PAUSED.load(Ordering::Relaxed),
        MENU_BG_OCCLUDED.load(Ordering::Relaxed),
    );
    let changed = apply_wca_blur(hwnd, desired);
    if changed && desired && invalidate_on_enable {
        let _ = InvalidateRect(hwnd, None, false);
    }
}

/// Applies persistent native hardware DWM blur behind a transparent WGL (`eframe/glow`) window
/// via `SetWindowCompositionAttribute(WCA_ACCENT_POLICY)`.
/// Uses `ACCENT_ENABLE_ACRYLICBLURBEHIND` (4) with an ultra-light 8% dark tint so blur stays active
/// continuously (including during dragging, resizing, maximizing, and when unfocused) without the
/// Windows 11 Solitaire drag-trail artifacts of legacy state 3, falling back to state 3 on Win10 <1803.
unsafe fn apply_wca_blur(hwnd: HWND, enable: bool) -> bool {
    if hwnd.0.is_null() {
        return false;
    }
    #[repr(C)]
    struct AccentPolicy {
        accent_state: u32,
        accent_flags: u32,
        gradient_color: u32,
        animation_id: u32,
    }
    #[repr(C)]
    struct WindowCompositionAttribData {
        attrib: u32,
        pv_data: *mut core::ffi::c_void,
        cb_data: usize,
    }
    type SetWcaFn = unsafe extern "system" fn(HWND, *mut WindowCompositionAttribData) -> i32;

    static SET_WCA: OnceLock<Option<SetWcaFn>> = OnceLock::new();
    let Some(set_wca) = *SET_WCA.get_or_init(|| {
        let user32: [u16; 11] = [
            b'u' as u16, b's' as u16, b'e' as u16, b'r' as u16, b'3' as u16, b'2' as u16,
            b'.' as u16, b'd' as u16, b'l' as u16, b'l' as u16, 0,
        ];
        let module = GetModuleHandleW(windows::core::PCWSTR(user32.as_ptr())).ok()?;
        let proc = GetProcAddress(module, windows::core::s!("SetWindowCompositionAttribute"))?;
        Some(std::mem::transmute::<unsafe extern "system" fn() -> isize, SetWcaFn>(proc))
    }) else {
        return false;
    };
    let Ok(mut state_guard) = WCA_STATE_LOCK.lock() else {
        return false;
    };
    if *state_guard == Some(enable) {
        return false;
    }
    let mut policy = if enable {
        AccentPolicy {
            accent_state: 4,             // ACCENT_ENABLE_ACRYLICBLURBEHIND (Win10 1803+ & all Win11)
            accent_flags: 2,             // required so gradient_color alpha is respected
            gradient_color: 0x14_14_11_0e, // ABGR: ~8% dark tint so background stays clearly visible
            animation_id: 0,
        }
    } else {
        AccentPolicy {
            accent_state: 0, // ACCENT_DISABLED
            accent_flags: 0,
            gradient_color: 0,
            animation_id: 0,
        }
    };
    let mut data = WindowCompositionAttribData {
        attrib: 19, // WCA_ACCENT_POLICY
        pv_data: (&mut policy as *mut AccentPolicy).cast(),
        cb_data: std::mem::size_of::<AccentPolicy>(),
    };
    let mut ok = set_wca(hwnd, &mut data);
    if enable && ok == 0 {
        // Fallback for older Windows 10 builds (< 1803) without Acrylic policy.
        let mut fallback = AccentPolicy {
            accent_state: 3, // ACCENT_ENABLE_BLURBEHIND
            accent_flags: 0,
            gradient_color: 0,
            animation_id: 0,
        };
        data.pv_data = (&mut fallback as *mut AccentPolicy).cast();
        ok = set_wca(hwnd, &mut data);
    }
    if ok != 0 {
        *state_guard = Some(enable);
        true
    } else {
        false
    }
}

pub fn is_menu_glass_active() -> bool {
    MENU_GLASS_ACTIVE.load(Ordering::Relaxed)
}

/// Applies native see-through DWM blur to the main settings window in Liquid Glass mode
/// while preserving `winit`/`eframe` WGL per-pixel alpha transparency, or restores a clean
/// 100% solid opaque Win11 titlebar matching `BG_SIDEBAR` (`#12151B`) in Graphite mode.
pub fn caption(theme: crate::config::UiTheme) {
    let glass = theme.is_glass();
    MENU_GLASS_ACTIVE.store(glass, Ordering::Relaxed);
    if !glass {
        MENU_SNAP_PAUSED.store(false, Ordering::Relaxed);
        MENU_BG_OCCLUDED.store(false, Ordering::Relaxed);
    }
    let Some(hwnd) = menu_hwnd() else { return };
    let dark: i32 = 1;
    let backdrop = DWMSBT_NONE;
    let corners = DWMWCP_ROUND;
    // Exact BGR match for `ui_kit::BG_SIDEBAR` = RGB(18, 21, 27) -> 0x001B1512
    let caption_bgr: u32 = 0x001b_1512;
    unsafe {
        ensure_menu_subclass(hwnd);
        if glass {
            // Re-enable winit's empty-region blur-behind (required for WGL client alpha on Win11)
            // and extend the DWM sheet-of-glass so WCA Acrylic blurs seamlessly behind the window.
            let empty_rgn = CreateRectRgn(0, 0, -1, -1);
            let bb = DWM_BLURBEHIND {
                dwFlags: DWM_BB_ENABLE | DWM_BB_BLURREGION,
                fEnable: true.into(),
                hRgnBlur: empty_rgn,
                fTransitionOnMaximized: false.into(),
            };
            let _ = DwmEnableBlurBehindWindow(hwnd, &bb);
            if !empty_rgn.is_invalid() {
                let _ = DeleteObject(empty_rgn);
            }
            let margins = MARGINS {
                cxLeftWidth: -1,
                cxRightWidth: -1,
                cyTopHeight: -1,
                cyBottomHeight: -1,
            };
            if let Err(error) = DwmExtendFrameIntoClientArea(hwnd, &margins) {
                crate::log_step(&format!("DWM glass margins: {error}"));
            }
        } else {
            // In solid Graphite mode, disable sheet-of-glass and blur-behind so DWM paints a
            // 100% opaque dark native title bar (`DWMWA_CAPTION_COLOR`) instead of leaving the
            // caption strip see-through over desktop windows behind it!
            let bb = DWM_BLURBEHIND {
                dwFlags: DWM_BB_ENABLE,
                fEnable: false.into(),
                hRgnBlur: Default::default(),
                fTransitionOnMaximized: false.into(),
            };
            let _ = DwmEnableBlurBehindWindow(hwnd, &bb);
            let margins = MARGINS {
                cxLeftWidth: 0,
                cxRightWidth: 0,
                cyTopHeight: 0,
                cyBottomHeight: 0,
            };
            let _ = DwmExtendFrameIntoClientArea(hwnd, &margins);
        }
        let _ = DwmSetWindowAttribute(
            hwnd,
            DWMWA_USE_IMMERSIVE_DARK_MODE,
            (&dark as *const i32).cast(),
            std::mem::size_of::<i32>() as u32,
        );
        let _ = DwmSetWindowAttribute(
            hwnd,
            DWMWA_WINDOW_CORNER_PREFERENCE,
            std::ptr::from_ref(&corners).cast(),
            std::mem::size_of_val(&corners) as u32,
        );
        let _ = DwmSetWindowAttribute(
            hwnd,
            DWMWA_CAPTION_COLOR,
            std::ptr::from_ref(&caption_bgr).cast(),
            std::mem::size_of_val(&caption_bgr) as u32,
        );
        let _ = DwmSetWindowAttribute(
            hwnd,
            DWMWA_SYSTEMBACKDROP_TYPE,
            std::ptr::from_ref(&backdrop).cast(),
            std::mem::size_of_val(&backdrop) as u32,
        );
        sync_menu_wca_state(hwnd, false);
        let _ = SetWindowPos(
            hwnd,
            None,
            0,
            0,
            0,
            0,
            SWP_FRAMECHANGED | SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE,
        );
    }
}

#[cfg(test)]
fn order_menu_surfaces(list: &mut [Surface]) {
    // egui resolves a Frame's outer rect after the children have painted.
    list.sort_by_key(|s| std::cmp::Reverse(i64::from(s.w) * i64::from(s.h)));
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum SourceKind {
    Window,
    Wallpaper,
    Screen,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Source {
    pub kind: SourceKind,
    pub id: String,
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
    pub client: [i32; 4],
    pub win_rect: [i32; 4],
    #[serde(skip_serializing_if = "Option::is_none")]
    pub wallpaper: Option<crate::desktop_wallpaper::Wallpaper>,
}
impl Source {
    pub fn window(win: crate::capture::WindowRect) -> Option<Self> {
        let (x, y, w, h) = win.capture_window_bounds()?;
        let mut win_rect = [x, y, w, h];
        let mut wr = RECT::default();
        if unsafe { GetWindowRect(HWND(win.hwnd as *mut _), &mut wr) }.is_ok()
            && wr.right > wr.left
            && wr.bottom > wr.top
        {
            win_rect = [wr.left, wr.top, wr.right - wr.left, wr.bottom - wr.top];
        }
        Some(Self {
            kind: SourceKind::Window,
            id: win.hwnd.to_string(),
            x,
            y,
            w,
            h,
            client: [win.x, win.y, win.width, win.height],
            win_rect,
            wallpaper: None,
        })
    }
}

#[inline]
fn utf16_eq_ascii(wide: &[u16], ascii: &str) -> bool {
    let bytes = ascii.as_bytes();
    wide.len() == bytes.len()
        && wide
            .iter()
            .zip(bytes.iter())
            .all(|(&w, &b)| w == u16::from(b))
}

/// Identifies Windows desktop/shell windows that cannot be captured as standalone WGC window
/// sources by Windows.Graphics.Capture (`CreateForWindow`).
pub fn is_desktop_shell_window(hwnd: HWND) -> bool {
    if hwnd.0.is_null() {
        return true;
    }
    let mut buf = [0u16; 64];
    let len = unsafe { GetClassNameW(hwnd, &mut buf) };
    if len <= 0 {
        return false;
    }
    let wide = &buf[..len as usize];
    const SHELL_CLASSES: [&str; 13] = [
        "Progman",
        "WorkerW",
        "Shell_TrayWnd",
        "Shell_SecondaryTrayWnd",
        "NotifyIconOverflowWindow",
        "TaskListThumbnailWnd",
        "Windows.UI.Core.CoreWindow",
        "ApplicationFrameInputSinkWindow",
        "EdgeUiInputTopWndClass",
        "DummyDWMListenerWindow",
        "MultitaskingViewFrame",
        "XamlExplorerHostIslandWindow",
        "Shell_LightDismissOverlay",
    ];
    SHELL_CLASSES.iter().any(|cls| utf16_eq_ascii(wide, cls))
}

pub fn covers_surfaces(source: &Source, surfaces: &[Surface]) -> bool {
    !surfaces.is_empty()
        && surfaces
            .iter()
            .all(|s| s.contained_in(source.x, source.y, source.w, source.h))
}

fn is_capturable_window(item: HWND, plane: HWND, allow_menu: bool) -> bool {
    if item.0.is_null() || item == plane || is_desktop_shell_window(item) {
        return false;
    }
    let is_our_menu = allow_menu && menu_hwnd().is_some_and(|m| m == item) && !is_menu_snap_paused();
    unsafe {
        if !IsWindowVisible(item).as_bool() || IsIconic(item).as_bool() {
            return false;
        }
        let mut cloaked = 0u32;
        let _ = DwmGetWindowAttribute(item, DWMWA_CLOAKED, (&mut cloaked as *mut u32).cast(), 4);
        if cloaked != 0 {
            return false;
        }
        let ex = GetWindowLongPtrW(item, GWL_EXSTYLE) as u32;
        if (ex & WS_EX_TOOLWINDOW.0) != 0 && (ex & WS_EX_APPWINDOW.0) == 0 {
            return false;
        }
        // Skip transparent click-through overlays (e.g. NVIDIA / Discord / RivaTuner overlays)
        // which WGC window capture cannot capture reliably.
        if (ex & WS_EX_LAYERED.0) != 0 && (ex & WS_EX_TRANSPARENT.0) != 0 {
            return false;
        }
        if GetWindowTextLengthW(item) == 0 {
            return false;
        }
        let mut pid = 0;
        GetWindowThreadProcessId(item, Some(&mut pid));
        if pid == 0 {
            return false;
        }
        if pid == std::process::id() {
            return is_our_menu;
        }
        true
    }
}

/// Returns the visible DWM extended frame bounds (excluding Windows' invisible 7px shadow border),
/// falling back to `GetWindowRect` if DWM bounds aren't available.
unsafe fn visible_window_bounds(hwnd: HWND) -> Option<RECT> {
    let mut r = RECT::default();
    if DwmGetWindowAttribute(
        hwnd,
        DWMWA_EXTENDED_FRAME_BOUNDS,
        (&mut r as *mut RECT).cast(),
        std::mem::size_of::<RECT>() as u32,
    )
    .is_ok()
        && r.right > r.left
        && r.bottom > r.top
    {
        return Some(r);
    }
    GetWindowRect(hwnd, &mut r).ok().map(|()| r)
}

/// Finds the foremost real external non-shell window that **fully contains** every visible
/// glass surface so overlays are never sliced in half by a smaller foreground window.
pub fn find_backing_window(
    plane: HWND,
    surfaces: &[Surface],
    skip_hwnds: &[isize],
) -> Option<Source> {
    if surfaces.is_empty() {
        return None;
    }
    let min_x = surfaces.iter().map(|s| s.x).min()?;
    let min_y = surfaces.iter().map(|s| s.y).min()?;
    let max_x = surfaces.iter().map(|s| s.x + s.w).max()?;
    let max_y = surfaces.iter().map(|s| s.y + s.h).max()?;
    unsafe {
        let mut item = GetTopWindow(None).ok()?;
        for _ in 0..256 {
            let cur = item;
            let next_opt = GetWindow(cur, GW_HWNDNEXT).ok();
            if !skip_hwnds.contains(&(cur.0 as isize))
                && is_capturable_window(cur, plane, false)
            {
                if let Some(r) = visible_window_bounds(cur) {
                    if r.left <= min_x + 16
                        && r.right >= max_x - 16
                        && r.top <= min_y + 16
                        && r.bottom >= max_y - 16
                    {
                        let mut pid = 0;
                        GetWindowThreadProcessId(cur, Some(&mut pid));
                        if let Some(source) =
                            crate::capture::get_window_client_rect(cur, pid).and_then(Source::window)
                        {
                            if covers_surfaces(&source, surfaces) {
                                return Some(source);
                            }
                        }
                    }
                }
            }
            let Some(next) = next_opt else { break };
            item = next;
        }
    }
    None
}

/// Collects the visible desktop Z-order stack (returned **back-to-front**) covering all `surfaces`:
/// starts from a guaranteed full-coverage base (either the foremost opaque external window that
/// fully contains every overlay, or the monitor's Windows Wallpaper), and stacks up to 5 foremost
/// overlapping windows on top (including our own translucent `DBD Overlay Suite` settings menu,
/// Explorer, Chrome, OBS, Discord, etc.) so every overlay refracts the exact real windows behind
/// it without ever losing blur, dropping Chrome/Explorer, or getting sliced in half.
pub fn collect_backing_layers(
    plane: HWND,
    surfaces: &[Surface],
    skip_hwnds: &[isize],
    monitor_rect: Option<[i32; 4]>,
) -> Vec<Source> {
    if surfaces.is_empty() {
        return Vec::new();
    }
    const PAD: i32 = 48;
    const MAX_PARTIAL_LAYERS: usize = 5;
    let mut front_to_back: Vec<Source> = Vec::with_capacity(MAX_PARTIAL_LAYERS + 1);
    let mut has_full_opaque_base = false;
    let menu = menu_hwnd();

    unsafe {
        if let Ok(mut item) = GetTopWindow(None) {
            for _ in 0..256 {
                let cur = item;
                let next_opt = GetWindow(cur, GW_HWNDNEXT).ok();
                if !skip_hwnds.contains(&(cur.0 as isize))
                    && is_capturable_window(cur, plane, true)
                {
                    if let Some(r) = visible_window_bounds(cur) {
                        let rw = r.right - r.left;
                        let rh = r.bottom - r.top;
                        let touches = surfaces.iter().any(|s| {
                            s.intersects(r.left - PAD, r.top - PAD, rw + PAD * 2, rh + PAD * 2)
                        });
                        if touches {
                            let mut pid = 0;
                            GetWindowThreadProcessId(cur, Some(&mut pid));
                            if let Some(source) = crate::capture::get_window_client_rect(cur, pid)
                                .and_then(Source::window)
                            {
                                let is_menu = menu.is_some_and(|m| m == cur);
                                let full_opaque = !is_menu && covers_surfaces(&source, surfaces);
                                if full_opaque {
                                    front_to_back.push(source);
                                    has_full_opaque_base = true;
                                    break;
                                } else if front_to_back.len() < MAX_PARTIAL_LAYERS {
                                    front_to_back.push(source);
                                }
                            }
                        }
                    }
                }
                let Some(next) = next_opt else { break };
                item = next;
            }
        }
    }

    if !has_full_opaque_base {
        if let Some(wp) = monitor_rect
            .and_then(crate::desktop_wallpaper::wallpaper_source_for_monitor)
            .or_else(|| crate::desktop_wallpaper::wallpaper_source(surfaces))
        {
            front_to_back.push(wp);
        }
    }
    front_to_back.reverse();
    front_to_back
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn nested_control_remains_above_its_panel() {
        let (_, mut shapes) = collect(|| {
            plate(27., 14., 16., 16., 8.);
            plate(12., 12., 36., 20., 10.);
            plate(0., 0., 120., 96., 12.);
        });
        order_menu_surfaces(&mut shapes);
        assert_eq!(shapes.iter().map(|s| s.w).collect::<Vec<_>>(), [120, 36, 16]);
    }

    #[test]
    fn partially_overlapping_backdrop_keeps_its_surface() {
        let s = Surface { x: -40, y: 80, w: 600, h: 48, r: 12 };
        assert!(s.intersects(0, 0, 1920, 1080));
        assert!(!s.intersects(560, 0, 1920, 1080));
    }

    #[test]
    fn separate_paints_preserve_physical_origins_and_group_shapes() {
        let (_, v) = collect(|| {
            plate(2., 5., 32., 18., 7.);
            plate(2., 45., 32., 18., 7.);
        });
        assert_eq!(
            v[1].translated(-960, 70),
            Surface {
                x: -958,
                y: 115,
                w: 32,
                h: 18,
                r: 7
            }
        );
        assert!(collect(|| {}).1.is_empty());
    }

    #[test]
    fn covers_surfaces_requires_full_surface_containment() {
        let win = Source {
            kind: SourceKind::Window,
            id: "1".into(),
            x: 420,
            y: 55,
            w: 1401,
            h: 886,
            client: [421, 86, 1399, 854],
            win_rect: [413, 55, 1415, 893],
            wallpaper: None,
        };
        let inside = Surface { x: 710, y: 80, w: 480, h: 100, r: 12 };
        let half_sliced_top = Surface { x: 710, y: 15, w: 480, h: 100, r: 12 };
        let half_sliced_left = Surface { x: 350, y: 80, w: 480, h: 100, r: 12 };
        let outside = Surface { x: 1850, y: 80, w: 300, h: 120, r: 12 };
        assert!(covers_surfaces(&win, &[inside]));
        assert!(!covers_surfaces(&win, &[half_sliced_top]));
        assert!(!covers_surfaces(&win, &[half_sliced_left]));
        assert!(!covers_surfaces(&win, &[inside, outside]));
    }

    #[test]
    fn window_placement_state_rejects_minimized_geometry_and_persists_cleanly() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("window.json");
        let valid = WindowPlacementState {
            x: 240.0,
            y: 120.0,
            width: 1180.0,
            height: 760.0,
            maximized: false,
            dpi_scale: 1.25,
            phys_x: Some(300),
            phys_y: Some(150),
        };
        assert!(valid.is_valid_size() && valid.is_valid_position());
        save_normal_window_geometry_to(&path, valid).unwrap();
        assert_eq!(load_normal_window_geometry_from(&path), Some(valid));

        // Iconic Windows geometry (`0x0` at `-32000, -32000`) must NEVER validate or overwrite saved geometry!
        let minimized = WindowPlacementState {
            x: -32000.0,
            y: -32000.0,
            width: 0.0,
            height: 0.0,
            maximized: false,
            dpi_scale: 1.0,
            phys_x: Some(-32000),
            phys_y: Some(-32000),
        };
        assert!(!minimized.is_valid_size());
        assert!(!minimized.is_valid_position());
        save_normal_window_geometry_to(&path, minimized).unwrap();
        assert_eq!(
            load_normal_window_geometry_from(&path),
            Some(valid),
            "minimized 0x0 geometry must not overwrite previously persisted valid window bounds"
        );

        // Seeding LAST_NORMAL_WINDOW (as load_normal_window_geometry() does on startup) and then
        // recording maximized bounds on a different-DPI monitor must keep normal bounds AND dpi_scale!
        {
            let mut g = LAST_NORMAL_WINDOW.lock().unwrap();
            *g = Some(valid);
        }
        record_normal_window_geometry(
            egui::Rect::from_min_size(egui::pos2(0.0, 0.0), egui::vec2(1920.0, 1080.0)),
            egui::Rect::from_min_size(egui::pos2(-8.0, -8.0), egui::vec2(1936.0, 1096.0)),
            true,
            1.0,
        );
        let saved = LAST_NORMAL_WINDOW.lock().unwrap().unwrap();
        assert!(saved.maximized);
        assert_eq!((saved.x, saved.y, saved.width, saved.height), (240.0, 120.0, 1180.0, 760.0));
        assert_eq!(saved.dpi_scale, 1.25, "maximizing onto 1.0x monitor must not clobber saved normal dpi_scale");
        assert_eq!((saved.phys_x, saved.phys_y), (Some(300), Some(150)));

        // UTF-8 BOM-prefixed window.json (and legacy JSON without phys_x/phys_y) must still load cleanly.
        let bom_path = dir.path().join("window_bom.json");
        std::fs::write(
            &bom_path,
            "\u{FEFF}{\"x\":240.0,\"y\":120.0,\"width\":1180.0,\"height\":760.0,\"maximized\":false,\"dpi_scale\":1.25}",
        )
        .unwrap();
        let loaded_legacy = load_normal_window_geometry_from(&bom_path).unwrap();
        assert_eq!(loaded_legacy.effective_phys_origin(), (300, 150));

        // Poisoned eframe ViewportBuilder (legacy `app.ron` with `0x0` -> clamped `64x64` at `0,0`)
        // must be completely overridden by `apply_saved_window_geometry`!
        let poisoned = egui::ViewportBuilder::default()
            .with_inner_size([64.0, 64.0])
            .with_position([0.0, 0.0])
            .with_fullscreen(true)
            .with_maximized(true);
        let clean_default = apply_saved_window_geometry(poisoned.clone(), None);
        assert_eq!(clean_default.inner_size, Some(egui::vec2(1060.0, 710.0)));
        assert_eq!(clean_default.min_inner_size, Some(egui::vec2(860.0, 580.0)));
        assert_eq!(clean_default.position, None);
        assert_eq!(clean_default.fullscreen, Some(false));
        assert_eq!(clean_default.maximized, Some(false));

        // DPI increase (100% -> 150% on 1920x1080 work area 1920x1032) + oversized 1600x950 window:
        // must clamp size AND pull position back inside the work area so it never hangs off-screen
        // or over the taskbar!
        let big_100 = WindowPlacementState {
            x: 1350.0,
            y: 750.0,
            width: 1600.0,
            height: 950.0,
            maximized: false,
            dpi_scale: 1.0,
            phys_x: Some(1350),
            phys_y: Some(750),
        };
        let work_1080 = RECT { left: 0, top: 0, right: 1920, bottom: 1032 };
        let (vb_hi_dpi, pending_same_dpi) = resolve_saved_window_geometry_for_monitor(
            poisoned.clone(),
            Some(big_100),
            Some((work_1080, 1.5)),
            1.5,
            true,
        );
        assert_eq!(pending_same_dpi, None);
        assert_eq!(vb_hi_dpi.position, Some(egui::pos2(0.0, 0.0)));
        let sz_hi = vb_hi_dpi.inner_size.unwrap();
        assert!(sz_hi.x <= 1264.1 && sz_hi.y <= 644.1, "oversized window must clamp to 150% work area: {sz_hi:?}");

        // Exact Win32 post-create clamp: visible bottom 1166px > work.bottom 1140px shifts up by 26px
        // while preserving invisible 7px Win11 side/bottom shadow borders.
        let clamped = clamp_outer_rect_to_work_area(
            RECT { left: 195, top: 112, right: 1703, bottom: 1173 },
            RECT { left: 202, top: 112, right: 1696, bottom: 1166 },
            RECT { left: 0, top: 0, right: 1920, bottom: 1140 },
        );
        assert_eq!(clamped, Some((195, 86, 1508, 1061)));
        // Already inside work area -> no-op (None).
        assert_eq!(
            clamp_outer_rect_to_work_area(
                RECT { left: 195, top: 60, right: 1703, bottom: 1121 },
                RECT { left: 202, top: 60, right: 1696, bottom: 1114 },
                RECT { left: 0, top: 0, right: 1920, bottom: 1140 },
            ),
            None
        );

        // Mixed-DPI dual monitors: Primary 100% [0..1920], Secondary 150% [1920..4480].
        // Saved physical (2100, 150) must target Secondary via primary_dpi AND queue exact SetWindowPos!
        let sec_150 = WindowPlacementState {
            x: 1400.0,
            y: 100.0,
            width: 1120.0,
            height: 740.0,
            maximized: false,
            dpi_scale: 1.5,
            phys_x: Some(2100),
            phys_y: Some(150),
        };
        let work_sec = RECT { left: 1920, top: 0, right: 4480, bottom: 1392 };
        let (vb_mixed, pending_mixed) = resolve_saved_window_geometry_for_monitor(
            poisoned.clone(),
            Some(sec_150),
            Some((work_sec, 1.5)),
            1.0,
            true,
        );
        assert_eq!(vb_mixed.position, Some(egui::pos2(2100.0, 150.0)));
        assert_eq!(pending_mixed, Some((2100, 150)));
        assert_eq!(vb_mixed.inner_size, Some(egui::vec2(1120.0, 740.0)));

        // Repro: 1920x1200 @ 125% DPI (work area 1920x1140, 60px bottom taskbar) with saved
        // y=112px + height=812 logical (1015px inner + ~50px Win11 frame = 1065px outer -> bottom 1177px).
        // Must shift `y` up so the restored window never overlaps the Windows taskbar!
        let taskbar_repro = WindowPlacementState {
            x: 161.6,
            y: 89.6,
            width: 1195.2,
            height: 812.0,
            maximized: false,
            dpi_scale: 1.25,
            phys_x: Some(202),
            phys_y: Some(112),
        };
        let work_1200 = RECT { left: 0, top: 0, right: 1920, bottom: 1140 };
        let (vb_tb, _) = resolve_saved_window_geometry_for_monitor(
            poisoned,
            Some(taskbar_repro),
            Some((work_1200, 1.25)),
            1.25,
            true,
        );
        let pos_tb = vb_tb.position.unwrap();
        let sz_tb = vb_tb.inner_size.unwrap();
        let bottom_phys = ((pos_tb.y + sz_tb.y + 42.0) * 1.25).round() as i32;
        assert!(
            bottom_phys <= work_1200.bottom,
            "restored window bottom ({bottom_phys}px) must stay strictly above taskbar ({}px), pos={pos_tb:?}, size={sz_tb:?}",
            work_1200.bottom
        );
        assert!(pos_tb.y >= 0.0, "clamped window top must stay >= work.top: {pos_tb:?}");
    }

    #[test]
    fn desired_menu_wca_blur_converges_across_occlusion_snap_and_theme() {
        assert!(!desired_menu_wca_blur(false, false, false), "Graphite never enables WCA blur");
        assert!(desired_menu_wca_blur(true, false, false), "Liquid Glass enables WCA blur when visible");
        assert!(!desired_menu_wca_blur(true, true, false), "Win11 top snap bar pauses WCA blur");
        assert!(!desired_menu_wca_blur(true, false, true), "Background occlusion pauses WCA blur");
        // After un-occlusion during MOVESIZE, exiting MOVESIZE clears snap_paused & converges back to true:
        assert!(desired_menu_wca_blur(true, false, false));
    }

    #[test]
    fn menu_minimize_restore_via_wm_size_invalidates_cached_capture_affinity() {
        // Seed state as if menu is visible with WDA_EXCLUDEFROMCAPTURE cached (= 1).
        MENU_IN_MOVESIZE.store(false, Ordering::Relaxed);
        MENU_WAS_MINIMIZED.store(false, Ordering::Relaxed);
        MENU_AFFINITY.store(1, Ordering::Relaxed);

        // Routine non-minimized resize must NOT needlessly invalidate cached MENU_AFFINITY.
        unsafe {
            let _ = menu_snap_wnd_proc(
                HWND::default(),
                WM_SIZE,
                WPARAM(SIZE_RESTORED as usize),
                LPARAM(0),
            );
        }
        assert_eq!(MENU_AFFINITY.load(Ordering::Relaxed), 1);

        // Simulate taskbar minimize (WM_SIZE / SIZE_MINIMIZED) -> restore (WM_SIZE / SIZE_RESTORED).
        if let Ok(mut guard) = WCA_STATE_LOCK.lock() {
            *guard = Some(true);
        }
        unsafe {
            let _ = menu_snap_wnd_proc(
                HWND::default(),
                WM_SIZE,
                WPARAM(SIZE_MINIMIZED as usize),
                LPARAM(0),
            );
            let _ = menu_snap_wnd_proc(
                HWND::default(),
                WM_SIZE,
                WPARAM(SIZE_RESTORED as usize),
                LPARAM(0),
            );
        }
        assert_eq!(
            MENU_AFFINITY.load(Ordering::Relaxed),
            -1,
            "restoring minimized menu via WM_SIZE(SIZE_RESTORED) must invalidate MENU_AFFINITY"
        );
        assert_eq!(
            *WCA_STATE_LOCK.lock().unwrap(),
            None,
            "restoring minimized menu via WM_SIZE must invalidate cached WCA_STATE_LOCK so Acrylic blur re-applies"
        );

        // Also verify minimize -> direct maximize (WM_SIZE / SIZE_MAXIMIZED) invalidates affinity & WCA.
        MENU_AFFINITY.store(1, Ordering::Relaxed);
        if let Ok(mut guard) = WCA_STATE_LOCK.lock() {
            *guard = Some(true);
        }
        unsafe {
            let _ = menu_snap_wnd_proc(
                HWND::default(),
                WM_SIZE,
                WPARAM(SIZE_MINIMIZED as usize),
                LPARAM(0),
            );
            let _ = menu_snap_wnd_proc(
                HWND::default(),
                WM_SIZE,
                WPARAM(SIZE_MAXIMIZED as usize),
                LPARAM(0),
            );
        }
        assert_eq!(
            MENU_AFFINITY.load(Ordering::Relaxed),
            -1,
            "restoring minimized menu directly to maximized via WM_SIZE(SIZE_MAXIMIZED) must invalidate MENU_AFFINITY"
        );
        assert_eq!(
            *WCA_STATE_LOCK.lock().unwrap(),
            None,
            "restoring minimized menu directly to maximized must invalidate cached WCA_STATE_LOCK"
        );

        // Verify WM_SHOWWINDOW(TRUE) also clears WCA_STATE_LOCK and MENU_AFFINITY cleanly.
        MENU_AFFINITY.store(1, Ordering::Relaxed);
        if let Ok(mut guard) = WCA_STATE_LOCK.lock() {
            *guard = Some(true);
        }
        unsafe {
            let _ = menu_snap_wnd_proc(HWND::default(), WM_SHOWWINDOW, WPARAM(1), LPARAM(0));
        }
        assert_eq!(MENU_AFFINITY.load(Ordering::Relaxed), -1);
        assert_eq!(*WCA_STATE_LOCK.lock().unwrap(), None);
    }

    #[test]
    fn effective_menu_capture_excluded_guards_win10_pre_2004() {
        assert!(
            !effective_menu_capture_excluded(true, false),
            "Win10 <2004 must never request WDA_EXCLUDEFROMCAPTURE on main settings window"
        );
        assert!(effective_menu_capture_excluded(true, true));
        assert!(!effective_menu_capture_excluded(false, true));
        assert!(!effective_menu_capture_excluded(false, false));
    }

    #[test]
    fn collect_backing_layers_pins_wallpaper_to_monitor_rect_for_overhanging_surfaces() {
        // Synthetic virtual-desktop coordinates with zero real windows present:
        // Monitor 1 = [50000, 50000, 1920, 1080] (right edge = 51920),
        // Overhanging surface = [51850, 50100, 300, 120] whose midpoint (52000) sits past Monitor 1!
        let mon1 = [50_000, 50_000, 1920, 1080];
        let overhang = Surface {
            x: 51_850,
            y: 50_100,
            w: 300,
            h: 120,
            r: 12,
        };
        let layers = collect_backing_layers(HWND::default(), &[overhang], &[], Some(mon1));
        assert!(
            !layers.is_empty(),
            "collect_backing_layers must return a wallpaper base layer"
        );
        assert_eq!(layers[0].kind, SourceKind::Wallpaper);
        assert_eq!(
            [layers[0].x, layers[0].y, layers[0].w, layers[0].h],
            mon1,
            "OBS-visible wallpaper base must pin strictly to monitor_rect instead of overhanging surface midpoint"
        );

        // When monitor_rect is None (or invalid), falls back cleanly to wallpaper_source(surfaces).
        let primary_surface = Surface {
            x: 100,
            y: 100,
            w: 300,
            h: 120,
            r: 12,
        };
        let fallback_layers =
            collect_backing_layers(HWND::default(), &[primary_surface], &[], None);
        assert!(!fallback_layers.is_empty());
        assert!(fallback_layers[0].w > 0 && fallback_layers[0].h > 0);
    }
}
