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
    DwmSetWindowAttribute, DWMSBT_NONE, DWMWA_CAPTION_COLOR, DWMWA_CLOAK, DWMWA_CLOAKED,
    DWMWA_EXTENDED_FRAME_BOUNDS, DWMWA_SYSTEMBACKDROP_TYPE, DWMWA_USE_IMMERSIVE_DARK_MODE,
    DWMWA_WINDOW_CORNER_PREFERENCE, DWMWCP_ROUND, DWM_BB_BLURREGION, DWM_BB_ENABLE, DWM_BLURBEHIND,
};
use windows::Win32::Graphics::Gdi::{
    CreateRectRgn, DeleteObject, GetMonitorInfoW, InvalidateRect, MonitorFromPoint,
    MonitorFromRect, MonitorFromWindow, HMONITOR, MONITORINFO, MONITOR_DEFAULTTONEAREST,
    MONITOR_DEFAULTTONULL, MONITOR_DEFAULTTOPRIMARY,
};
use windows::Win32::System::LibraryLoader::{GetModuleHandleW, GetProcAddress};
use windows::Win32::UI::Controls::MARGINS;
use windows::Win32::UI::HiDpi::{
    AdjustWindowRectExForDpi, GetDpiForMonitor, GetDpiForSystem, MDT_EFFECTIVE_DPI,
};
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
static MENU_DWM_GLASS_APPLIED: AtomicI8 = AtomicI8::new(-1);
static MENU_THEME_CODE: std::sync::atomic::AtomicU8 = std::sync::atomic::AtomicU8::new(0);
static MENU_SUBCLASSED: AtomicBool = AtomicBool::new(false);
static PREV_MENU_WNDPROC: AtomicIsize = AtomicIsize::new(0);
static MENU_IN_MOVESIZE: AtomicBool = AtomicBool::new(false);
static MENU_TOUCHED_TOP_SNAP: AtomicBool = AtomicBool::new(false);
static MENU_SNAP_PAUSED: AtomicBool = AtomicBool::new(false);
static MENU_BG_OCCLUDED: AtomicBool = AtomicBool::new(false);
static MENU_RECT_CACHE: Mutex<Option<RECT>> = Mutex::new(None);
static MENU_RECT_EPOCH: AtomicU64 = AtomicU64::new(0);
#[derive(Clone, Copy, Debug, PartialEq)]
struct PendingStartupPlacement {
    x: i32,
    y: i32,
    inner_w_pt: f32,
    inner_h_pt: f32,
    zoom: f32,
    maximized: bool,
}

static LAST_NORMAL_WINDOW: Mutex<Option<WindowPlacementState>> = Mutex::new(None);
static WINDOW_STATE_DIRTY: AtomicBool = AtomicBool::new(false);
static PENDING_MIXED_DPI_POS: Mutex<Option<PendingStartupPlacement>> = Mutex::new(None);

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

pub const DEFAULT_WINDOW_INNER_W: f32 = 1060.0;
pub const DEFAULT_WINDOW_INNER_H: f32 = 710.0;
pub const MIN_WINDOW_INNER_W: f32 = 860.0;
pub const MIN_WINDOW_INNER_H: f32 = 580.0;
pub const WINDOW_CHROME_PAD_W: f32 = 16.0;
pub const WINDOW_CHROME_PAD_H: f32 = 44.0;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct MonitorMetrics {
    pub work: RECT,
    pub native_dpi: f32,
}

impl MonitorMetrics {
    #[inline]
    pub fn effective_dpi(self) -> f32 {
        if self.native_dpi.is_finite() && (0.5..=4.0).contains(&self.native_dpi) {
            self.native_dpi
        } else {
            1.0
        }
    }

    #[inline]
    pub fn logical_work_size(self) -> (f32, f32) {
        let dpi = self.effective_dpi();
        let w = (self.work.right - self.work.left).max(0) as f32 / dpi;
        let h = (self.work.bottom - self.work.top).max(0) as f32 / dpi;
        (w, h)
    }

    /// Maximum UI zoom factor at which `MIN_WINDOW_INNER_W × MIN_WINDOW_INNER_H` plus native
    /// window chrome still fits cleanly inside this monitor's work area without clipping.
    #[inline]
    pub fn max_fit_zoom(self) -> f32 {
        let (lw, lh) = self.logical_work_size();
        let avail_w = (lw - WINDOW_CHROME_PAD_W).max(1.0);
        let avail_h = (lh - WINDOW_CHROME_PAD_H).max(1.0);
        (avail_w / MIN_WINDOW_INNER_W).min(avail_h / MIN_WINDOW_INNER_H)
    }

    #[inline]
    pub fn max_inner_points(self, zoom: f32) -> (f32, f32) {
        let z = if zoom.is_finite() { zoom.clamp(0.5, 3.0) } else { 1.0 };
        let (lw, lh) = self.logical_work_size();
        let max_w = ((lw - WINDOW_CHROME_PAD_W) / z).max(MIN_WINDOW_INNER_W);
        let max_h = ((lh - WINDOW_CHROME_PAD_H) / z).max(MIN_WINDOW_INNER_H);
        (max_w, max_h)
    }

    #[inline]
    pub fn key(self) -> (i32, i32, i32, i32, u32) {
        (
            self.work.left,
            self.work.top,
            self.work.right,
            self.work.bottom,
            (self.effective_dpi() * 1000.0).round() as u32,
        )
    }
}

/// Computes an adaptive in-app zoom factor from the active monitor's DPI-scaled logical work area.
/// Keeps 1080p, 1200p, 2560×1080 ultrawide, portrait, and 2K monitors at 125–150% Windows scaling
/// strictly at `1.00`, while smoothly scaling up 2K (`1.25`) and 4K (`1.50`) monitors at 100% DPI.
pub fn auto_zoom_for_logical_work(logical_w: f32, logical_h: f32) -> f32 {
    if !logical_w.is_finite() || !logical_h.is_finite() || logical_w <= 0.0 || logical_h <= 0.0 {
        return 1.0;
    }
    let ratio = (logical_w / 1920.0).min(logical_h / 1032.0);
    if ratio < 1.15 {
        return 1.0;
    }
    let raw = (1.0 + (ratio - 1.0) * 0.75).clamp(1.0, 1.5);
    ((raw * 20.0).round() / 20.0).clamp(1.0, 1.5)
}

/// Resolves the effective in-app `egui` zoom factor for `scale` on `metrics`, clamping against
/// `max_fit_zoom` so the minimum inner window size always fits cleanly inside the work area.
pub fn resolve_ui_zoom(scale: crate::config::AppUiScale, metrics: Option<MonitorMetrics>) -> f32 {
    let desired = match scale.fixed_zoom() {
        Some(z) => z,
        None => metrics.map_or(1.0, |m| {
            let (lw, lh) = m.logical_work_size();
            auto_zoom_for_logical_work(lw, lh)
        }),
    };
    if desired <= 1.0 {
        return desired.clamp(0.9, 1.0);
    }
    let Some(m) = metrics else {
        return desired.clamp(1.0, 1.5);
    };
    let cap = m.max_fit_zoom().max(1.0);
    if desired <= cap {
        desired.clamp(1.0, 1.5)
    } else {
        ((cap * 100.0).floor() / 100.0).clamp(1.0, 1.5)
    }
}

/// Clamps a physical outer window origin `(px, py)` so a window with `inner_pt` egui points at
/// `zoom` stays completely inside `metrics.work` (never extending behind the taskbar).
pub fn clamp_outer_origin_for_inner_points(
    origin_px: (i32, i32),
    inner_pt: egui::Vec2,
    zoom: f32,
    metrics: MonitorMetrics,
) -> (i32, i32) {
    let dpi = metrics.effective_dpi();
    let z = if zoom.is_finite() { zoom.clamp(0.5, 3.0) } else { 1.0 };
    let outer_w_phys = (inner_pt.x.max(MIN_WINDOW_INNER_W) * dpi * z + WINDOW_CHROME_PAD_W * dpi).ceil() as i32;
    let outer_h_phys = (inner_pt.y.max(MIN_WINDOW_INNER_H) * dpi * z + WINDOW_CHROME_PAD_H * dpi).ceil() as i32;
    let max_px = (metrics.work.right - outer_w_phys).max(metrics.work.left);
    let max_py = (metrics.work.bottom - outer_h_phys).max(metrics.work.top);
    (
        origin_px.0.clamp(metrics.work.left, max_px),
        origin_px.1.clamp(metrics.work.top, max_py),
    )
}

impl WindowPlacementState {
    pub fn effective_dpi_scale(&self) -> f32 {
        if self.dpi_scale.is_finite() && (0.5..=6.0).contains(&self.dpi_scale) {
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

pub fn menu_monitor_metrics() -> Option<MonitorMetrics> {
    let hwnd = menu_hwnd()?;
    let mon = unsafe { MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST) };
    let (work, native_dpi) = monitor_work_and_dpi(mon)?;
    Some(MonitorMetrics { work, native_dpi })
}

pub fn menu_outer_origin_px() -> Option<(i32, i32)> {
    let hwnd = menu_hwnd()?;
    let mut r = RECT::default();
    if unsafe { GetWindowRect(hwnd, &mut r) }.is_ok() && r.right > r.left && r.bottom > r.top {
        Some((r.left, r.top))
    } else {
        None
    }
}

pub fn is_menu_in_movesize() -> bool {
    MENU_IN_MOVESIZE.load(Ordering::Relaxed)
}

pub fn resolve_startup_ui_zoom(
    scale: crate::config::AppUiScale,
    saved: Option<WindowPlacementState>,
) -> f32 {
    let primary_mon = unsafe { MonitorFromPoint(POINT { x: 0, y: 0 }, MONITOR_DEFAULTTOPRIMARY) };
    let primary_info = monitor_work_and_dpi(primary_mon);
    let valid = saved.filter(WindowPlacementState::is_valid_size);
    let target_info = valid
        .and_then(|s| s.active_monitor())
        .and_then(monitor_work_and_dpi)
        .or(primary_info);
    let metrics = target_info.map(|(work, native_dpi)| MonitorMetrics { work, native_dpi });
    resolve_ui_zoom(scale, metrics)
}

#[cfg(test)]
fn resolve_saved_window_geometry_for_monitor(
    vb: egui::ViewportBuilder,
    saved: Option<WindowPlacementState>,
    target_work: Option<(RECT, f32)>,
    primary_dpi: f32,
    on_active_monitor: bool,
) -> (egui::ViewportBuilder, Option<(i32, i32)>) {
    resolve_saved_window_geometry_for_monitor_with_zoom(
        vb,
        saved,
        target_work,
        primary_dpi,
        on_active_monitor,
        1.0,
    )
}

fn resolve_saved_window_geometry_for_monitor_with_zoom(
    mut vb: egui::ViewportBuilder,
    saved: Option<WindowPlacementState>,
    target_work: Option<(RECT, f32)>,
    primary_dpi: f32,
    on_active_monitor: bool,
    zoom: f32,
) -> (egui::ViewportBuilder, Option<(i32, i32)>) {
    let valid = saved.filter(WindowPlacementState::is_valid_size);
    let primary_scale = if primary_dpi.is_finite() && (0.5..=4.0).contains(&primary_dpi) {
        primary_dpi
    } else {
        1.0
    };
    let z = if zoom.is_finite() { zoom.clamp(0.5, 3.0) } else { 1.0 };
    let (mut w, mut h) = valid.map_or((DEFAULT_WINDOW_INNER_W, DEFAULT_WINDOW_INNER_H), |s| {
        (s.width, s.height)
    });
    if let Some((work, target_dpi)) = target_work {
        let metrics = MonitorMetrics {
            work,
            native_dpi: target_dpi.clamp(0.5, 4.0),
        };
        let (max_w, max_h) = metrics.max_inner_points(z);
        w = w.clamp(MIN_WINDOW_INNER_W, max_w);
        h = h.clamp(MIN_WINDOW_INNER_H, max_h);
    }
    let maximized = valid.is_some_and(|s| s.maximized);
    vb = vb
        .with_inner_size([w, h])
        .with_min_inner_size([MIN_WINDOW_INNER_W, MIN_WINDOW_INNER_H])
        .with_fullscreen(false)
        .with_maximized(maximized);

    let mut pending_mixed_dpi = None;
    vb.position = if let Some(s) = valid.filter(|_| on_active_monitor) {
        let (mut px, mut py) = s.effective_phys_origin();
        let target_dpi = if let Some((work, tdpi)) = target_work {
            let metrics = MonitorMetrics {
                work,
                native_dpi: tdpi.clamp(0.5, 4.0),
            };
            (px, py) = clamp_outer_origin_for_inner_points((px, py), egui::vec2(w, h), z, metrics);
            metrics.effective_dpi()
        } else {
            primary_scale
        };
        // Pin exact physical origin on window creation when crossing mixed DPI OR whenever
        // `(px, py)` is non-zero (since `app.ron`'s persisted `zoom_factor` can differ from `z`
        // in either direction and multiply any non-zero `vb.position` onto the wrong monitor).
        // This applies to maximized windows too: `egui-winit::apply_viewport_builder_to_window`
        // moves `outer_position` right before `set_maximized(true)`, which otherwise pulls a
        // secondary-monitor maximized window onto Monitor 1 under mixed DPI or zoom mismatch.
        if (target_dpi - primary_scale).abs() > 0.01 || px != 0 || py != 0 {
            pending_mixed_dpi = Some((px, py));
        }
        Some(egui::pos2(
            px as f32 / (primary_scale * z),
            py as f32 / (primary_scale * z),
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
#[cfg_attr(not(test), allow(dead_code))]
pub fn apply_saved_window_geometry(
    vb: egui::ViewportBuilder,
    saved: Option<WindowPlacementState>,
) -> egui::ViewportBuilder {
    apply_saved_window_geometry_with_zoom(vb, saved, 1.0)
}

pub fn apply_saved_window_geometry_with_zoom(
    vb: egui::ViewportBuilder,
    saved: Option<WindowPlacementState>,
    zoom: f32,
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
    let (vb, pending_mixed) = resolve_saved_window_geometry_for_monitor_with_zoom(
        vb,
        valid,
        target_work,
        primary_dpi,
        on_active_monitor,
        zoom,
    );
    if let Ok(mut guard) = PENDING_MIXED_DPI_POS.lock() {
        *guard = pending_mixed.map(|(x, y)| {
            let inner = vb.inner_size.unwrap_or(egui::vec2(
                DEFAULT_WINDOW_INNER_W,
                DEFAULT_WINDOW_INNER_H,
            ));
            PendingStartupPlacement {
                x,
                y,
                inner_w_pt: inner.x,
                inner_h_pt: inner.y,
                zoom: if zoom.is_finite() {
                    zoom.clamp(0.5, 3.0)
                } else {
                    1.0
                },
                maximized: vb.maximized == Some(true),
            }
        });
    }
    vb
}

pub fn record_normal_window_geometry(
    inner: egui::Rect,
    outer: egui::Rect,
    maximized: bool,
    dpi_scale: f32,
) {
    // Allow 1pt slack for Win32 integer-pixel rounding of minimum inner size at fractional `ppp`
    // (e.g. `round(580 * 1.5625) / 1.5625 = 579.84pt`), while still rejecting minimized/invalid rects.
    const MIN_SIZE_QUANT_SLACK: f32 = 1.0;
    let raw_w = inner.width();
    let raw_h = inner.height();
    if !raw_w.is_finite()
        || !raw_h.is_finite()
        || raw_w < MIN_WINDOW_INNER_W - MIN_SIZE_QUANT_SLACK
        || raw_h < MIN_WINDOW_INNER_H - MIN_SIZE_QUANT_SLACK
    {
        return;
    }
    let w = raw_w.max(MIN_WINDOW_INNER_W);
    let h = raw_h.max(MIN_WINDOW_INNER_H);
    let x = outer.min.x;
    let y = outer.min.y;
    let scale = if dpi_scale.is_finite() && (0.5..=6.0).contains(&dpi_scale) {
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

#[cfg(test)]
static TEST_DARK_CHROME_REAPPLY_COUNT: std::sync::atomic::AtomicUsize =
    std::sync::atomic::AtomicUsize::new(0);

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
    let mut reapply_dark_chrome = false;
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
            crate::ui::notify_ui_repaint_if_visible();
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
            MENU_DWM_GLASS_APPLIED.store(-1, Ordering::Relaxed);
            MENU_AFFINITY.store(-1, Ordering::Relaxed);
            reapply_affinity = true;
            let theme = match MENU_THEME_CODE.load(Ordering::Relaxed) {
                1 => crate::config::UiTheme::LiquidGlass,
                2 => crate::config::UiTheme::QuietGraphite,
                3 => crate::config::UiTheme::OverlayTools,
                _ => crate::config::UiTheme::Graphite,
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
            crate::ui::notify_ui_repaint_if_visible();
        }
        WM_DPICHANGED => {
            MENU_RECT_EPOCH.fetch_add(1, Ordering::AcqRel);
            if let Ok(mut cache) = MENU_RECT_CACHE.lock() {
                *cache = None;
            }
            crate::ui::notify_ui_repaint_if_visible();
        }
        WM_SETTINGCHANGE | WM_THEMECHANGED => {
            // winit 0.30 handles every WM_SETTINGCHANGE by calling try_theme(hwnd, None) whenever
            // preferred_theme is None (and Windows set_theme() does not persist preferred_theme),
            // which flips WCA_USEDARKMODECOLORS=0 under Windows Light Theme.
            reapply_dark_chrome = true;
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
    if reapply_dark_chrome {
        #[cfg(test)]
        TEST_DARK_CHROME_REAPPLY_COUNT.fetch_add(1, Ordering::Relaxed);
        if !hwnd.0.is_null() {
            apply_dark_nonclient_chrome(hwnd, menu_theme());
        }
    }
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

fn maximized_fast_path_matches(
    normal_pos_workspace: RECT,
    primary_work: RECT,
    primary_monitor: RECT,
    target_work: RECT,
    target_monitor: RECT,
    target_origin_px: (i32, i32),
    target_size_px: Option<(i32, i32)>,
) -> bool {
    let prim_off_x = primary_work.left - primary_monitor.left;
    let prim_off_y = primary_work.top - primary_monitor.top;
    let targ_off_x = target_work.left - target_monitor.left;
    let targ_off_y = target_work.top - target_monitor.top;
    // Only take the fast path when Primary and Target share the same top/left taskbar offset so
    // workspace-to-screen conversion differences can never skip a needed reposition.
    if prim_off_x != targ_off_x || prim_off_y != targ_off_y {
        return false;
    }
    let norm_x = normal_pos_workspace.left.saturating_add(prim_off_x);
    let norm_y = normal_pos_workspace.top.saturating_add(prim_off_y);
    if norm_x != target_origin_px.0 || norm_y != target_origin_px.1 {
        return false;
    }
    let norm_w = normal_pos_workspace.right - normal_pos_workspace.left;
    let norm_h = normal_pos_workspace.bottom - normal_pos_workspace.top;
    target_size_px.is_none_or(|(tw, th)| (norm_w - tw).abs() <= 2 && (norm_h - th).abs() <= 2)
}

unsafe fn target_outer_size_for_monitor(
    hwnd: HWND,
    inner_w_pt: f32,
    inner_h_pt: f32,
    zoom: f32,
    target_mon: HMONITOR,
) -> Option<(i32, i32)> {
    let (work, target_dpi) = monitor_work_and_dpi(target_mon)?;
    let z = if zoom.is_finite() {
        zoom.clamp(0.5, 3.0)
    } else {
        1.0
    };
    let client_w = (inner_w_pt.max(MIN_WINDOW_INNER_W) * target_dpi * z).round() as i32;
    let client_h = (inner_h_pt.max(MIN_WINDOW_INNER_H) * target_dpi * z).round() as i32;
    let mut rect = RECT {
        left: 0,
        top: 0,
        right: client_w,
        bottom: client_h,
    };
    let style = WINDOW_STYLE(
        (GetWindowLongW(hwnd, GWL_STYLE) as u32) & !(WS_MAXIMIZE.0 | WS_MINIMIZE.0),
    );
    let ex_style = WINDOW_EX_STYLE(GetWindowLongW(hwnd, GWL_EXSTYLE) as u32);
    let has_menu = !GetMenu(hwnd).is_invalid();
    let dpi_u32 = (target_dpi * 96.0).round().clamp(48.0, 384.0) as u32;
    let adjusted =
        AdjustWindowRectExForDpi(&mut rect, style, has_menu, ex_style, dpi_u32).is_ok()
            || AdjustWindowRectEx(&mut rect, style, has_menu, ex_style).is_ok();
    let (mut outer_w, mut outer_h) = if adjusted {
        (rect.right - rect.left, rect.bottom - rect.top)
    } else {
        (
            client_w + (WINDOW_CHROME_PAD_W * target_dpi).ceil() as i32,
            client_h + (WINDOW_CHROME_PAD_H * target_dpi).ceil() as i32,
        )
    };
    let work_w = (work.right - work.left).max(1);
    let work_h = (work.bottom - work.top).max(1);
    let border_slack = (WINDOW_CHROME_PAD_W * target_dpi).ceil() as i32;
    outer_w = outer_w.clamp(1, work_w.saturating_add(border_slack));
    outer_h = outer_h.clamp(1, work_h.saturating_add(border_slack));
    Some((outer_w, outer_h))
}

unsafe fn move_normal_window_to_target(
    hwnd: HWND,
    px: i32,
    py: i32,
    target_size_px: Option<(i32, i32)>,
    target_mon: HMONITOR,
) {
    let apply_pos = |x: i32, y: i32, size: Option<(i32, i32)>| {
        let (w, h, flags) = match size {
            Some((w, h)) if w > 0 && h > 0 => (w, h, SWP_NOZORDER | SWP_NOACTIVATE),
            _ => (0, 0, SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE),
        };
        let _ = SetWindowPos(hwnd, None, x, y, w, h, flags);
    };

    apply_pos(px, py, target_size_px);

    // Crossing a mixed-DPI monitor boundary triggers winit's `WM_DPICHANGED`, which moves and
    // resizes the window to Windows' DPI-suggested rect. A second same-DPI `SetWindowPos` pins
    // the exact saved physical origin and target normal size without firing `WM_DPICHANGED` again.
    let mut r = RECT::default();
    let needs_repin = GetWindowRect(hwnd, &mut r).is_ok()
        && (r.left != px
            || r.top != py
            || target_size_px
                .is_some_and(|(tw, th)| (r.right - r.left) != tw || (r.bottom - r.top) != th));
    if needs_repin {
        apply_pos(px, py, target_size_px);
    }

    // If stale `winit` `WM_GETMINMAXINFO` min-track-size still kept the frame wider/taller than
    // `target_mon`'s edge (e.g. left/top secondary monitor while Primary had higher DPI + stale
    // zoom), pull it into `target_mon`'s work area so `MonitorFromWindow` selects `target_mon`
    // (and fires `WM_DPICHANGED`), then re-pin `(px, py)` if it stays on `target_mon`.
    if !target_mon.is_invalid()
        && MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST) != target_mon
    {
        let mut mi = MONITORINFO {
            cbSize: std::mem::size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        let mut outer = RECT::default();
        if GetMonitorInfoW(target_mon, &mut mi).as_bool() && GetWindowRect(hwnd, &mut outer).is_ok()
        {
            if let Some((nx, ny, nw, nh)) = clamp_outer_rect_to_work_area(outer, outer, mi.rcWork)
            {
                let _ = SetWindowPos(hwnd, None, nx, ny, nw, nh, SWP_NOZORDER | SWP_NOACTIVATE);
                if GetWindowRect(hwnd, &mut outer).is_ok() {
                    let actual_w = (outer.right - outer.left).max(1);
                    let actual_h = (outer.bottom - outer.top).max(1);
                    let candidate = RECT {
                        left: px,
                        top: py,
                        right: px.saturating_add(actual_w),
                        bottom: py.saturating_add(actual_h),
                    };
                    if MonitorFromRect(&candidate, MONITOR_DEFAULTTONEAREST) == target_mon {
                        apply_pos(px, py, target_size_px);
                    } else if outer.left != nx || outer.top != ny {
                        let _ =
                            SetWindowPos(hwnd, None, nx, ny, nw, nh, SWP_NOZORDER | SWP_NOACTIVATE);
                    }
                }
            }
        }
    }
}

unsafe fn reposition_maximized_window_to_phys_origin(
    hwnd: HWND,
    px: i32,
    py: i32,
    target_size_px: Option<(i32, i32)>,
) {
    let probe = POINT {
        x: px.saturating_add(48),
        y: py.saturating_add(24),
    };
    let target_mon = MonitorFromPoint(probe, MONITOR_DEFAULTTONEAREST);
    let current_mon = MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST);

    // Fast path: already maximized on the target monitor with matching normal origin & size.
    if IsZoomed(hwnd).as_bool() && !target_mon.is_invalid() && current_mon == target_mon {
        let mut wp = WINDOWPLACEMENT {
            length: std::mem::size_of::<WINDOWPLACEMENT>() as u32,
            ..Default::default()
        };
        let primary_mon = MonitorFromPoint(POINT { x: 0, y: 0 }, MONITOR_DEFAULTTOPRIMARY);
        let mut prim_mi = MONITORINFO {
            cbSize: std::mem::size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        let mut targ_mi = MONITORINFO {
            cbSize: std::mem::size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        if GetWindowPlacement(hwnd, &mut wp).is_ok()
            && GetMonitorInfoW(primary_mon, &mut prim_mi).as_bool()
            && GetMonitorInfoW(target_mon, &mut targ_mi).as_bool()
            && maximized_fast_path_matches(
                wp.rcNormalPosition,
                prim_mi.rcWork,
                prim_mi.rcMonitor,
                targ_mi.rcWork,
                targ_mi.rcMonitor,
                (px, py),
                target_size_px,
            )
        {
            return;
        }
    }

    let was_visible = IsWindowVisible(hwnd).as_bool();
    if !was_visible {
        let cloak: i32 = 1;
        let _ = DwmSetWindowAttribute(
            hwnd,
            DWMWA_CLOAK,
            (&cloak as *const i32).cast(),
            std::mem::size_of::<i32>() as u32,
        );
    }

    if IsZoomed(hwnd).as_bool() {
        let _ = ShowWindow(hwnd, SW_SHOWNOACTIVATE);
        if IsZoomed(hwnd).as_bool() {
            let _ = ShowWindow(hwnd, SW_RESTORE);
        }
    }

    move_normal_window_to_target(hwnd, px, py, target_size_px, target_mon);

    let _ = ShowWindow(hwnd, SW_MAXIMIZE);
    if !was_visible {
        let _ = ShowWindow(hwnd, SW_HIDE);
        let cloak: i32 = 0;
        let _ = DwmSetWindowAttribute(
            hwnd,
            DWMWA_CLOAK,
            (&cloak as *const i32).cast(),
            std::mem::size_of::<i32>() as u32,
        );
    }
}

unsafe fn apply_pending_startup_window_position(hwnd: HWND) {
    let Some(pending) = PENDING_MIXED_DPI_POS.lock().ok().and_then(|mut g| g.take()) else {
        return;
    };
    if IsIconic(hwnd).as_bool() {
        return;
    }
    let probe = POINT {
        x: pending.x.saturating_add(48),
        y: pending.y.saturating_add(24),
    };
    let target_mon = MonitorFromPoint(probe, MONITOR_DEFAULTTONEAREST);
    let target_size_px = target_outer_size_for_monitor(
        hwnd,
        pending.inner_w_pt,
        pending.inner_h_pt,
        pending.zoom,
        target_mon,
    );
    if pending.maximized || IsZoomed(hwnd).as_bool() {
        reposition_maximized_window_to_phys_origin(hwnd, pending.x, pending.y, target_size_px);
    } else {
        move_normal_window_to_target(hwnd, pending.x, pending.y, target_size_px, target_mon);
    }
}

pub fn menu_window(hwnd: isize) {
    if MENU_HWND.swap(hwnd, Ordering::AcqRel) != hwnd {
        MENU_AFFINITY.store(-1, Ordering::Relaxed);
        MENU_DWM_GLASS_APPLIED.store(-1, Ordering::Relaxed);
    }
    if let Ok(mut cache) = MENU_RECT_CACHE.lock() {
        *cache = None;
    }
    if hwnd != 0 {
        let hwnd_win = HWND(hwnd as *mut _);
        unsafe {
            apply_pending_startup_window_position(hwnd_win);
            ensure_menu_subclass(hwnd_win);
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

#[repr(C)]
struct WindowCompositionAttribData {
    attrib: u32,
    pv_data: *mut core::ffi::c_void,
    cb_data: usize,
}
type SetWcaFn = unsafe extern "system" fn(HWND, *mut WindowCompositionAttribData) -> i32;

unsafe fn set_wca_fn() -> Option<SetWcaFn> {
    static SET_WCA: OnceLock<Option<SetWcaFn>> = OnceLock::new();
    *SET_WCA.get_or_init(|| {
        let user32: [u16; 11] = [
            b'u' as u16, b's' as u16, b'e' as u16, b'r' as u16, b'3' as u16, b'2' as u16,
            b'.' as u16, b'd' as u16, b'l' as u16, b'l' as u16, 0,
        ];
        let module = GetModuleHandleW(windows::core::PCWSTR(user32.as_ptr())).ok()?;
        let proc = GetProcAddress(module, windows::core::s!("SetWindowCompositionAttribute"))?;
        Some(std::mem::transmute::<unsafe extern "system" fn() -> isize, SetWcaFn>(proc))
    })
}

/// Keeps Win32 non-client dark mode (`WCA_USEDARKMODECOLORS = 26`) pinned on even under Windows Light Theme.
unsafe fn apply_wca_dark_mode(hwnd: HWND) {
    if hwnd.0.is_null() {
        return;
    }
    let Some(set_wca) = set_wca_fn() else { return };
    let mut dark: i32 = 1;
    let mut data = WindowCompositionAttribData {
        attrib: 26, // WCA_USEDARKMODECOLORS
        pv_data: (&mut dark as *mut i32).cast(),
        cb_data: std::mem::size_of_val(&dark),
    };
    let _ = set_wca(hwnd, &mut data);
}

#[inline]
fn caption_color_bgr(theme: crate::config::UiTheme) -> u32 {
    // Exact BGR match for top bar / sidebar: `#121212` (OverlayTools), `#111214` (Quiet Graphite), `#12151B` (Google UI / Glass)
    if theme.is_overlay_tools() {
        0x0012_1212
    } else if theme.is_quiet() {
        0x0014_1211
    } else {
        0x001b_1512
    }
}

/// Reapplies only the dark-mode Win32 non-client attributes (`DWMWA_USE_IMMERSIVE_DARK_MODE`,
/// `WCA_USEDARKMODECOLORS`, and dark `DWMWA_CAPTION_COLOR` for non-glass themes) without touching
/// DWM blur/frame state or Liquid Glass Acrylic.
unsafe fn apply_dark_nonclient_chrome(hwnd: HWND, theme: crate::config::UiTheme) {
    if hwnd.0.is_null() {
        return;
    }
    let dark: i32 = 1;
    let _ = DwmSetWindowAttribute(
        hwnd,
        DWMWA_USE_IMMERSIVE_DARK_MODE,
        (&dark as *const i32).cast(),
        std::mem::size_of::<i32>() as u32,
    );
    apply_wca_dark_mode(hwnd);
    if !theme.is_glass() {
        let caption_bgr = caption_color_bgr(theme);
        let _ = DwmSetWindowAttribute(
            hwnd,
            DWMWA_CAPTION_COLOR,
            std::ptr::from_ref(&caption_bgr).cast(),
            std::mem::size_of_val(&caption_bgr) as u32,
        );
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
    let Some(set_wca) = set_wca_fn() else {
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

pub fn menu_theme() -> crate::config::UiTheme {
    match MENU_THEME_CODE.load(Ordering::Relaxed) {
        1 => crate::config::UiTheme::LiquidGlass,
        2 => crate::config::UiTheme::QuietGraphite,
        3 => crate::config::UiTheme::OverlayTools,
        _ => crate::config::UiTheme::Graphite,
    }
}

/// Applies native see-through DWM blur to the main settings window in Liquid Glass mode
/// while preserving `winit`/`eframe` WGL per-pixel alpha transparency, or restores a clean
/// 100% solid opaque Win11 titlebar matching the active dark sidebar color.
pub fn caption(theme: crate::config::UiTheme) {
    let glass = theme.is_glass();
    let theme_code = match theme {
        crate::config::UiTheme::Graphite => 0,
        crate::config::UiTheme::LiquidGlass => 1,
        crate::config::UiTheme::QuietGraphite => 2,
        crate::config::UiTheme::OverlayTools => 3,
    };
    MENU_THEME_CODE.store(theme_code, Ordering::Relaxed);
    MENU_GLASS_ACTIVE.store(glass, Ordering::Relaxed);
    if !glass {
        MENU_SNAP_PAUSED.store(false, Ordering::Relaxed);
        MENU_BG_OCCLUDED.store(false, Ordering::Relaxed);
    }
    let Some(hwnd) = menu_hwnd() else { return };
    let dark: i32 = 1;
    let backdrop = DWMSBT_NONE;
    let corners = DWMWCP_ROUND;
    let caption_bgr: u32 = caption_color_bgr(theme);
    unsafe {
        ensure_menu_subclass(hwnd);
        let desired_glass_state = i8::from(glass);
        let glass_mode_changed =
            MENU_DWM_GLASS_APPLIED.swap(desired_glass_state, Ordering::AcqRel) != desired_glass_state;
        if glass_mode_changed {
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
                // In solid themes, disable sheet-of-glass and blur-behind so DWM paints a
                // 100% opaque dark native title bar (`DWMWA_CAPTION_COLOR`).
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
        }
        let _ = DwmSetWindowAttribute(
            hwnd,
            DWMWA_USE_IMMERSIVE_DARK_MODE,
            (&dark as *const i32).cast(),
            std::mem::size_of::<i32>() as u32,
        );
        apply_wca_dark_mode(hwnd);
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
        if glass_mode_changed {
            // Post frame refresh asynchronously so Win32 never re-enters winit's WndProc
            // (`WM_SIZE` -> `glutin.resize()` -> `wglMakeCurrent`) mid-eframe::App::update().
            let _ = SetWindowPos(
                hwnd,
                None,
                0,
                0,
                0,
                0,
                SWP_FRAMECHANGED
                    | SWP_ASYNCWINDOWPOS
                    | SWP_NOMOVE
                    | SWP_NOSIZE
                    | SWP_NOZORDER
                    | SWP_NOACTIVATE,
            );
        }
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
    fn wm_settingchange_and_themechanged_always_reapply_dark_chrome_without_touching_glass_state() {
        let exact: Vec<u16> = "ImmersiveColorSet\0".encode_utf16().collect();
        let unrelated: Vec<u16> = "Environment\0".encode_utf16().collect();
        let intl: Vec<u16> = "intl\0".encode_utf16().collect();
        let glass_before = MENU_DWM_GLASS_APPLIED.load(Ordering::Relaxed);
        let start = TEST_DARK_CHROME_REAPPLY_COUNT.load(Ordering::Relaxed);

        unsafe {
            // Every WM_SETTINGCHANGE broadcast (including unrelated parameters like "Environment" / "intl")
            // and WM_THEMECHANGED must trigger post-prev_wndproc dark-chrome reapplication because
            // winit 0.30 unconditionally runs try_theme(hwnd, None) on every WM_SETTINGCHANGE.
            let _ = menu_snap_wnd_proc(HWND::default(), WM_SETTINGCHANGE, WPARAM(0), LPARAM(0));
            let _ = menu_snap_wnd_proc(
                HWND::default(),
                WM_SETTINGCHANGE,
                WPARAM(0),
                LPARAM(exact.as_ptr() as isize),
            );
            let _ = menu_snap_wnd_proc(
                HWND::default(),
                WM_SETTINGCHANGE,
                WPARAM(0),
                LPARAM(unrelated.as_ptr() as isize),
            );
            let _ = menu_snap_wnd_proc(
                HWND::default(),
                WM_SETTINGCHANGE,
                WPARAM(0),
                LPARAM(intl.as_ptr() as isize),
            );
            let _ = menu_snap_wnd_proc(HWND::default(), WM_THEMECHANGED, WPARAM(0), LPARAM(0));
            // Non-theme messages must NOT trigger dark-chrome reapplication.
            let _ = menu_snap_wnd_proc(HWND::default(), WM_DPICHANGED, WPARAM(0), LPARAM(0));
            // Helper must safely handle null HWND across all themes without panicking.
            for theme in [
                crate::config::UiTheme::Graphite,
                crate::config::UiTheme::LiquidGlass,
                crate::config::UiTheme::QuietGraphite,
                crate::config::UiTheme::OverlayTools,
            ] {
                apply_dark_nonclient_chrome(HWND::default(), theme);
            }
        }

        assert_eq!(
            TEST_DARK_CHROME_REAPPLY_COUNT.load(Ordering::Relaxed) - start,
            5,
            "all 4 WM_SETTINGCHANGE variants + WM_THEMECHANGED (and not WM_DPICHANGED) must trigger dark-chrome reapplication"
        );
        assert_eq!(
            MENU_DWM_GLASS_APPLIED.load(Ordering::Relaxed),
            glass_before,
            "WM_SETTINGCHANGE/WM_THEMECHANGED must not touch DWM glass frame state"
        );
        assert_eq!(caption_color_bgr(crate::config::UiTheme::OverlayTools), 0x0012_1212);
        assert_eq!(caption_color_bgr(crate::config::UiTheme::QuietGraphite), 0x0014_1211);
        assert_eq!(caption_color_bgr(crate::config::UiTheme::Graphite), 0x001b_1512);
        assert_eq!(caption_color_bgr(crate::config::UiTheme::LiquidGlass), 0x001b_1512);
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

    #[test]
    fn auto_ui_zoom_adapts_to_logical_work_area_and_respects_windows_dpi() {
        use crate::config::AppUiScale;

        let mk = |w: i32, h: i32, dpi: f32| MonitorMetrics {
            work: RECT { left: 0, top: 0, right: w, bottom: h },
            native_dpi: dpi,
        };

        // 1080p / 1200p / 1080p-ultrawide / portrait stay strictly at 100%.
        assert_eq!(resolve_ui_zoom(AppUiScale::Auto, Some(mk(1366, 720, 1.0))), 1.0);
        assert_eq!(resolve_ui_zoom(AppUiScale::Auto, Some(mk(1920, 1032, 1.0))), 1.0);
        assert_eq!(resolve_ui_zoom(AppUiScale::Auto, Some(mk(1920, 1152, 1.0))), 1.0);
        assert_eq!(resolve_ui_zoom(AppUiScale::Auto, Some(mk(2560, 1032, 1.0))), 1.0);
        assert_eq!(resolve_ui_zoom(AppUiScale::Auto, Some(mk(1440, 2512, 1.0))), 1.0);

        // 2K (2560x1440) @ 100% Windows DPI smoothly scales to 125%; @ 125%/150% Windows DPI stays at 100%!
        assert_eq!(resolve_ui_zoom(AppUiScale::Auto, Some(mk(2560, 1392, 1.0))), 1.25);
        assert_eq!(resolve_ui_zoom(AppUiScale::Auto, Some(mk(2560, 1552, 1.0))), 1.25);
        assert_eq!(resolve_ui_zoom(AppUiScale::Auto, Some(mk(3440, 1392, 1.0))), 1.25);
        assert_eq!(resolve_ui_zoom(AppUiScale::Auto, Some(mk(2560, 1380, 1.25))), 1.0);
        assert_eq!(resolve_ui_zoom(AppUiScale::Auto, Some(mk(2560, 1368, 1.5))), 1.0);
        assert_eq!(resolve_ui_zoom(AppUiScale::Auto, Some(mk(3440, 1380, 1.25))), 1.0);

        // 4K (3840x2160) @ 100% Windows DPI scales up to 150%; @ 175%/200% stays at 100%.
        assert_eq!(resolve_ui_zoom(AppUiScale::Auto, Some(mk(3840, 2112, 1.0))), 1.5);
        assert_eq!(resolve_ui_zoom(AppUiScale::Auto, Some(mk(3840, 2076, 1.75))), 1.0);
        assert_eq!(resolve_ui_zoom(AppUiScale::Auto, Some(mk(3840, 2064, 2.0))), 1.0);

        // Missing or degenerate metrics safely return 1.0 for Auto and exact preset for manual scales.
        assert_eq!(resolve_ui_zoom(AppUiScale::Auto, None), 1.0);
        assert_eq!(resolve_ui_zoom(AppUiScale::Pct125, None), 1.25);
        assert_eq!(auto_zoom_for_logical_work(0.0, -100.0), 1.0);
        assert_eq!(auto_zoom_for_logical_work(f32::NAN, 1440.0), 1.0);

        // Manual presets return exact value when monitor has enough logical space.
        let m_2k = mk(2560, 1392, 1.0);
        assert_eq!(resolve_ui_zoom(AppUiScale::Pct90, Some(m_2k)), 0.90);
        assert_eq!(resolve_ui_zoom(AppUiScale::Pct100, Some(m_2k)), 1.00);
        assert_eq!(resolve_ui_zoom(AppUiScale::Pct110, Some(m_2k)), 1.10);
        assert_eq!(resolve_ui_zoom(AppUiScale::Pct125, Some(m_2k)), 1.25);
        assert_eq!(resolve_ui_zoom(AppUiScale::Pct140, Some(m_2k)), 1.40);
        assert_eq!(resolve_ui_zoom(AppUiScale::Pct150, Some(m_2k)), 1.50);

        // Cramped high-DPI laptop (1920x1020 @ 150% => logical 1280x680, max_fit_zoom ~ 1.096):
        // manual 150% MUST clamp so minimum inner size 860x580 still fits inside the work area!
        let m_cramped = mk(1920, 1020, 1.5);
        let z_clamped = resolve_ui_zoom(AppUiScale::Pct150, Some(m_cramped));
        assert!(
            z_clamped >= 1.0 && z_clamped <= m_cramped.max_fit_zoom() + 1e-4,
            "clamped manual zoom {z_clamped} must fit cramped monitor (max_fit={})",
            m_cramped.max_fit_zoom()
        );
        assert_eq!(resolve_ui_zoom(AppUiScale::Pct90, Some(m_cramped)), 0.90);
    }

    #[test]
    fn window_geometry_with_zoom_preserves_bounds_clamps_work_area_and_prevents_restart_drift() {
        let work_2k = RECT { left: 0, top: 0, right: 2560, bottom: 1392 };
        let metrics_2k = MonitorMetrics { work: work_2k, native_dpi: 1.0 };

        // 1. Default startup at zoom=1.25 keeps 1060x710 egui points (1325x888 physical px) and 860x580 min.
        let (vb_def, pending_def) = resolve_saved_window_geometry_for_monitor_with_zoom(
            egui::ViewportBuilder::default(),
            None,
            Some((work_2k, 1.0)),
            1.0,
            false,
            1.25,
        );
        assert_eq!(vb_def.inner_size, Some(egui::vec2(1060.0, 710.0)));
        assert_eq!(vb_def.min_inner_size, Some(egui::vec2(860.0, 580.0)));
        assert_eq!(vb_def.position, None);
        assert_eq!(pending_def, None);

        // 2. Saved window at (200, 120) with zoom=1.25 divides vb.position by primary_dpi * zoom
        //    so restart under persisted app.ron zoom_factor=1.25 lands back at exact (200, 120) px!
        let saved_mid = WindowPlacementState {
            x: 160.0,
            y: 96.0,
            width: 1060.0,
            height: 710.0,
            maximized: false,
            dpi_scale: 1.25,
            phys_x: Some(200),
            phys_y: Some(120),
        };
        let (vb_mid, pending_mid) = resolve_saved_window_geometry_for_monitor_with_zoom(
            egui::ViewportBuilder::default(),
            Some(saved_mid),
            Some((work_2k, 1.0)),
            1.0,
            true,
            1.25,
        );
        assert_eq!(vb_mid.position, Some(egui::pos2(160.0, 96.0)));
        assert_eq!(pending_mid, Some((200, 120)), "non-1.0 zoom must pin exact physical origin on first launch");
        assert_eq!(vb_mid.inner_size, Some(egui::vec2(1060.0, 710.0)));

        // 3. Saved window near bottom-right corner at 100% upgraded to 125% must pull back above taskbar.
        let saved_br = WindowPlacementState {
            x: 1480.0,
            y: 630.0,
            width: 1060.0,
            height: 710.0,
            maximized: false,
            dpi_scale: 1.0,
            phys_x: Some(1480),
            phys_y: Some(630),
        };
        let (vb_br, pending_br) = resolve_saved_window_geometry_for_monitor_with_zoom(
            egui::ViewportBuilder::default(),
            Some(saved_br),
            Some((work_2k, 1.0)),
            1.0,
            true,
            1.25,
        );
        let (px, py) = pending_br.expect("clamped physical origin");
        let sz_br = vb_br.inner_size.unwrap();
        let outer_r = px + (sz_br.x * 1.25 + 16.0).ceil() as i32;
        let outer_b = py + (sz_br.y * 1.25 + 44.0).ceil() as i32;
        assert!(outer_r <= work_2k.right, "right {outer_r} exceeded work.right {}", work_2k.right);
        assert!(outer_b <= work_2k.bottom, "bottom {outer_b} exceeded work.bottom {}", work_2k.bottom);

        // 4. Oversized saved window (2400x1300) clamps to max_inner_points(1.25).
        let saved_huge = WindowPlacementState {
            x: 0.0,
            y: 0.0,
            width: 2400.0,
            height: 1300.0,
            maximized: false,
            dpi_scale: 1.0,
            phys_x: Some(0),
            phys_y: Some(0),
        };
        let (vb_huge, _) = resolve_saved_window_geometry_for_monitor_with_zoom(
            egui::ViewportBuilder::default(),
            Some(saved_huge),
            Some((work_2k, 1.0)),
            1.0,
            true,
            1.25,
        );
        let sz_huge = vb_huge.inner_size.unwrap();
        let (max_w, max_h) = metrics_2k.max_inner_points(1.25);
        assert!(sz_huge.x <= max_w + 0.1 && sz_huge.y <= max_h + 0.1, "oversized size {sz_huge:?} must clamp to {max_w}x{max_h}");
        assert!(sz_huge.x >= 860.0 && sz_huge.y >= 580.0);

        // 5. Live clamp_outer_origin_for_inner_points leaves centered origin untouched and shifts overhanging corner.
        assert_eq!(
            clamp_outer_origin_for_inner_points((200, 120), egui::vec2(1060.0, 710.0), 1.25, metrics_2k),
            (200, 120)
        );
        let shifted = clamp_outer_origin_for_inner_points((1480, 630), egui::vec2(1060.0, 710.0), 1.25, metrics_2k);
        assert!(shifted.0 < 1480 && shifted.1 < 630);
        assert!(shifted.0 + (1060.0_f32 * 1.25 + 16.0).ceil() as i32 <= work_2k.right);
        assert!(shifted.1 + (710.0_f32 * 1.25 + 44.0).ceil() as i32 <= work_2k.bottom);
    }

    #[test]
    fn scale_review_regressions_pin_nonzero_origin_tolerate_min_size_rounding_and_keep_100pct_consistent() {
        use crate::config::AppUiScale;

        // 1. Bug 4: Same-DPI startup at zoom=1.0 with non-zero saved origin MUST still pin exact
        //    physical origin so a stale `app.ron` zoom_factor (e.g. 1.50 -> 1.00) cannot multiply
        //    `(1400, 200)` into `(2100, 300)` onto an adjacent monitor!
        let work_1080 = RECT { left: 0, top: 0, right: 1920, bottom: 1032 };
        let saved_right = WindowPlacementState {
            x: 933.3,
            y: 133.3,
            width: 1060.0,
            height: 710.0,
            maximized: false,
            dpi_scale: 1.5,
            phys_x: Some(1400),
            phys_y: Some(200),
        };
        let (_, pending_nonzero) = resolve_saved_window_geometry_for_monitor_with_zoom(
            egui::ViewportBuilder::default(),
            Some(saved_right),
            Some((work_1080, 1.0)),
            1.0,
            true,
            1.0,
        );
        assert!(
            pending_nonzero.is_some(),
            "non-zero saved origin at zoom=1.0 must pin exact physical origin against stale app.ron zoom_factor"
        );

        // 2. Bug 3: Fractional pixels_per_point (125% Win DPI * 125% zoom = 1.5625, or 150% * 109% = 1.635)
        //    quantizes minimum 860x580 window to 1344x906 px => 860.16 x 579.84 pt (< 580.0!).
        //    `record_normal_window_geometry` must NOT silently drop the move/size update!
        {
            let mut g = LAST_NORMAL_WINDOW.lock().unwrap();
            *g = Some(WindowPlacementState {
                x: 100.0,
                y: 100.0,
                width: 1060.0,
                height: 710.0,
                maximized: false,
                dpi_scale: 1.0,
                phys_x: Some(100),
                phys_y: Some(100),
            });
        }
        let ppp = 1.5625_f32;
        let min_quantized = egui::Rect::from_min_size(
            egui::pos2(300.0 / ppp, 150.0 / ppp),
            egui::vec2(1344.0 / ppp, 906.0 / ppp), // 860.16 x 579.84 pt
        );
        let outer_quantized = egui::Rect::from_min_size(
            egui::pos2(292.0 / ppp, 118.0 / ppp),
            egui::vec2(1364.0 / ppp, 960.0 / ppp),
        );
        record_normal_window_geometry(min_quantized, outer_quantized, false, ppp);
        let rec = LAST_NORMAL_WINDOW.lock().unwrap().unwrap();
        assert_eq!(
            (rec.phys_x, rec.phys_y),
            (Some(292), Some(118)),
            "minimum window rounded down by 0.16pt at ppp=1.5625 must still persist moved origin"
        );
        assert!(
            rec.width >= MIN_WINDOW_INNER_W && rec.height >= MIN_WINDOW_INNER_H,
            "persisted quantized min size must clamp cleanly to >= 860x580: {rec:?}"
        );

        // 3. Bug 5: On 1920x1080 @ 175% Windows DPI (logical 1097x576, max_fit_zoom ~ 0.917),
        //    Auto and explicit 100% must behave consistently (100% must not shrink to 91% when Auto stays 100%).
        let m_175 = MonitorMetrics {
            work: RECT { left: 0, top: 0, right: 1920, bottom: 1008 },
            native_dpi: 1.75,
        };
        assert_eq!(resolve_ui_zoom(AppUiScale::Auto, Some(m_175)), 1.0);
        assert_eq!(resolve_ui_zoom(AppUiScale::Pct100, Some(m_175)), 1.0);
        assert_eq!(resolve_ui_zoom(AppUiScale::Pct90, Some(m_175)), 0.9);
        assert_eq!(resolve_ui_zoom(AppUiScale::Pct125, Some(m_175)), 1.0);
    }

    #[test]
    fn maximized_window_on_secondary_monitor_queues_startup_reposition_under_mixed_dpi_and_zoom_mismatch() {
        let work_sec_right = RECT { left: 1920, top: 0, right: 4480, bottom: 1392 };
        let work_sec_left = RECT { left: -2560, top: 0, right: 0, bottom: 1392 };
        let work_primary = RECT { left: 0, top: 0, right: 1920, bottom: 1032 };

        // 1. Mixed-DPI dual monitors (v5.0.0 zoom=1.0): Primary 150% [0..1920], Secondary 100% [1920..4480].
        //    Closed maximized on Secondary with normal origin (2100, 150):
        //    egui-winit applies outer_position using Secondary's 1.0x DPI onto vb.position=(1400,100),
        //    pulling the window onto Primary right before set_maximized(true) unless startup reposition runs!
        let saved_sec_max = WindowPlacementState {
            x: 2100.0,
            y: 150.0,
            width: 1060.0,
            height: 710.0,
            maximized: true,
            dpi_scale: 1.0,
            phys_x: Some(2100),
            phys_y: Some(150),
        };
        let (vb_mixed, pending_mixed) = resolve_saved_window_geometry_for_monitor_with_zoom(
            egui::ViewportBuilder::default(),
            Some(saved_sec_max),
            Some((work_sec_right, 1.0)),
            1.5,
            true,
            1.0,
        );
        assert_eq!(vb_mixed.maximized, Some(true));
        assert_eq!(
            pending_mixed,
            Some((2100, 150)),
            "maximized window on secondary monitor under mixed DPI must queue exact physical reposition"
        );

        // 2. Reversed mixed-DPI (Primary 100%, Secondary 150%) maximized on Secondary:
        let (vb_rev, pending_rev) = resolve_saved_window_geometry_for_monitor_with_zoom(
            egui::ViewportBuilder::default(),
            Some(saved_sec_max),
            Some((work_sec_right, 1.5)),
            1.0,
            true,
            1.0,
        );
        assert_eq!(vb_rev.maximized, Some(true));
        assert_eq!(pending_rev, Some((2100, 150)));

        // 3. Same-DPI dual monitors (both 100%) with Smart Scale zoom=1.25 (Secondary 2K):
        //    if app.ron has stale zoom_factor=1.0, vb.position=(1680,120) moves onto Primary [0..1920]
        //    before set_maximized(true) unless startup reposition pins (2100, 150)!
        let (vb_zoom, pending_zoom) = resolve_saved_window_geometry_for_monitor_with_zoom(
            egui::ViewportBuilder::default(),
            Some(saved_sec_max),
            Some((work_sec_right, 1.0)),
            1.0,
            true,
            1.25,
        );
        assert_eq!(vb_zoom.maximized, Some(true));
        assert_eq!(
            pending_zoom,
            Some((2100, 150)),
            "maximized window on secondary monitor under Smart Scale zoom must queue startup reposition"
        );

        // 4. Secondary monitor to the LEFT of Primary (negative physical X):
        let saved_left_max = WindowPlacementState {
            x: -2300.0,
            y: 150.0,
            width: 1060.0,
            height: 710.0,
            maximized: true,
            dpi_scale: 1.0,
            phys_x: Some(-2300),
            phys_y: Some(150),
        };
        let (vb_left, pending_left) = resolve_saved_window_geometry_for_monitor_with_zoom(
            egui::ViewportBuilder::default(),
            Some(saved_left_max),
            Some((work_sec_left, 1.0)),
            1.0,
            true,
            1.25,
        );
        assert_eq!(vb_left.maximized, Some(true));
        assert_eq!(pending_left, Some((-2300, 150)));

        // 5. Primary monitor origin (0, 0) at matching DPI does not need a startup reposition.
        let saved_prim_zero = WindowPlacementState {
            x: 0.0,
            y: 0.0,
            width: 1060.0,
            height: 710.0,
            maximized: true,
            dpi_scale: 1.0,
            phys_x: Some(0),
            phys_y: Some(0),
        };
        let (vb_prim, pending_prim) = resolve_saved_window_geometry_for_monitor_with_zoom(
            egui::ViewportBuilder::default(),
            Some(saved_prim_zero),
            Some((work_primary, 1.0)),
            1.0,
            true,
            1.0,
        );
        assert_eq!(vb_prim.maximized, Some(true));
        assert_eq!(pending_prim, None);
    }

    #[test]
    fn reposition_maximized_hidden_win32_window_updates_normal_origin_and_keeps_zoomed_hidden() {
        use std::sync::atomic::AtomicBool;
        use std::sync::OnceLock;
        use windows::core::PCWSTR;

        static SIMULATE_DPI_NUDGE: AtomicBool = AtomicBool::new(false);

        struct TestHwnd(HWND);
        impl Drop for TestHwnd {
            fn drop(&mut self) {
                SIMULATE_DPI_NUDGE.store(false, Ordering::SeqCst);
                if !self.0.0.is_null() {
                    unsafe {
                        let _ = DestroyWindow(self.0);
                    }
                }
            }
        }

        unsafe extern "system" fn test_wnd_proc(
            hwnd: HWND,
            msg: u32,
            wparam: WPARAM,
            lparam: LPARAM,
        ) -> LRESULT {
            // Simulate winit's `WM_DPICHANGED` rect nudge on the first move/resize so we prove
            // `move_normal_window_to_target` re-pins the exact saved origin AND target normal size.
            if msg == WM_WINDOWPOSCHANGING && lparam.0 != 0 {
                let wp = &mut *(lparam.0 as *mut WINDOWPOS);
                if (wp.flags.0 & SWP_NOMOVE.0) == 0
                    && SIMULATE_DPI_NUDGE.swap(false, Ordering::SeqCst)
                {
                    wp.x = wp.x.saturating_add(37);
                    wp.y = wp.y.saturating_add(29);
                    if (wp.flags.0 & SWP_NOSIZE.0) == 0 {
                        wp.cx = wp.cx.saturating_add(140);
                        wp.cy = wp.cy.saturating_add(90);
                    }
                }
            }
            DefWindowProcW(hwnd, msg, wparam, lparam)
        }

        static CLASS_NAME: OnceLock<Vec<u16>> = OnceLock::new();
        let class_wide = CLASS_NAME.get_or_init(|| {
            let wide: Vec<u16> = "DbdOverlayTestMaxReposition\0".encode_utf16().collect();
            let hinst = unsafe { GetModuleHandleW(None).unwrap_or_default() };
            let wc = WNDCLASSW {
                lpfnWndProc: Some(test_wnd_proc),
                hInstance: hinst.into(),
                lpszClassName: PCWSTR(wide.as_ptr()),
                ..Default::default()
            };
            unsafe {
                let _ = RegisterClassW(&wc);
            }
            wide
        });

        let primary_mon = unsafe { MonitorFromPoint(POINT { x: 0, y: 0 }, MONITOR_DEFAULTTOPRIMARY) };
        let mut mi = MONITORINFO {
            cbSize: std::mem::size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        assert!(unsafe { GetMonitorInfoW(primary_mon, &mut mi).as_bool() });
        let work = mi.rcWork;
        let target_x = work.left + 120;
        let target_y = work.top + 90;

        // Pure logic check: fast path must reject mismatched primary/secondary top-taskbar offsets
        // and stale-zoom normal size mismatches, while accepting an exact origin + size match.
        let prim_mon = RECT { left: 0, top: 0, right: 1920, bottom: 1080 };
        let prim_work = RECT { left: 0, top: 0, right: 1920, bottom: 1032 };
        let sec_mon = RECT { left: 1920, top: 0, right: 4480, bottom: 1440 };
        let sec_work_top_tb = RECT { left: 1920, top: 48, right: 4480, bottom: 1440 };
        let sec_work_bot_tb = RECT { left: 1920, top: 0, right: 4480, bottom: 1392 };
        assert!(
            !maximized_fast_path_matches(
                RECT { left: 2100, top: 102, right: 3176, bottom: 856 },
                prim_work,
                prim_mon,
                sec_work_top_tb,
                sec_mon,
                (2100, 150),
                Some((1076, 754)),
            ),
            "mismatched primary/secondary top-taskbar offsets must never trigger a false-positive fast-path skip"
        );
        assert!(
            !maximized_fast_path_matches(
                RECT { left: 2100, top: 150, right: 3700, bottom: 1200 },
                prim_work,
                prim_mon,
                sec_work_bot_tb,
                sec_mon,
                (2100, 150),
                Some((1076, 754)),
            ),
            "stale-zoom normal frame size mismatch must not skip repositioning"
        );
        assert!(maximized_fast_path_matches(
            RECT { left: 2100, top: 150, right: 3176, bottom: 904 },
            prim_work,
            prim_mon,
            sec_work_bot_tb,
            sec_mon,
            (2100, 150),
            Some((1076, 754)),
        ));

        let hwnd = unsafe {
            let hinst: windows::Win32::Foundation::HINSTANCE =
                GetModuleHandleW(None).unwrap_or_default().into();
            CreateWindowExW(
                WINDOW_EX_STYLE(0),
                PCWSTR(class_wide.as_ptr()),
                PCWSTR::null(),
                WS_OVERLAPPEDWINDOW,
                work.left + 10,
                work.top + 10,
                1320,
                840,
                None,
                None,
                hinst,
                None,
            )
            .expect("create hidden test overlapped window")
        };
        let _guard = TestHwnd(hwnd);

        // Simulate eframe/winit startup: hidden window maximized at wrong normal origin (work.left+10, work.top+10)
        // AND wrong stale-zoom normal size (1320x840 instead of target 960x660).
        unsafe {
            let _ = ShowWindow(hwnd, SW_MAXIMIZE);
            let _ = ShowWindow(hwnd, SW_HIDE);
            assert!(IsZoomed(hwnd).as_bool(), "precondition: window starts zoomed");
            assert!(!IsWindowVisible(hwnd).as_bool(), "precondition: window starts hidden");

            reposition_maximized_window_to_phys_origin(hwnd, target_x, target_y, Some((960, 660)));

            assert!(
                IsZoomed(hwnd).as_bool(),
                "repositioned startup maximized window must remain zoomed"
            );
            assert!(
                !IsWindowVisible(hwnd).as_bool(),
                "repositioned startup hidden window must remain hidden until Frame 0"
            );
            assert_eq!(
                MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST),
                primary_mon,
                "repositioned maximized window must sit on target monitor"
            );

            let mut wp = WINDOWPLACEMENT {
                length: std::mem::size_of::<WINDOWPLACEMENT>() as u32,
                ..Default::default()
            };
            assert!(GetWindowPlacement(hwnd, &mut wp).is_ok());
            let off_x = mi.rcWork.left - mi.rcMonitor.left;
            let off_y = mi.rcWork.top - mi.rcMonitor.top;
            assert_eq!(
                (wp.rcNormalPosition.left + off_x, wp.rcNormalPosition.top + off_y),
                (target_x, target_y),
                "repositioned maximized window must update rcNormalPosition to target physical origin"
            );
            assert_eq!(
                (
                    wp.rcNormalPosition.right - wp.rcNormalPosition.left,
                    wp.rcNormalPosition.bottom - wp.rcNormalPosition.top,
                ),
                (960, 660),
                "repositioned maximized window must update stale-zoom rcNormalPosition size to target outer size"
            );

            // Also verify the case where WM_DPICHANGED cleared WS_MAXIMIZE before menu_window ran,
            // AND the first SetWindowPos is nudged to a different rect/size by a simulated DPI change:
            // PendingStartupPlacement { maximized: true } must re-pin exact origin + target size AND maximize!
            let _ = ShowWindow(hwnd, SW_SHOWNOACTIVATE);
            let _ = ShowWindow(hwnd, SW_HIDE);
            assert!(!IsZoomed(hwnd).as_bool());
            let target_x2 = work.left + 180;
            let target_y2 = work.top + 130;
            let expected_sz2 = target_outer_size_for_monitor(hwnd, 900.0, 610.0, 1.0, primary_mon)
                .expect("compute expected target outer size on primary monitor");
            SIMULATE_DPI_NUDGE.store(true, Ordering::SeqCst);
            if let Ok(mut g) = PENDING_MIXED_DPI_POS.lock() {
                *g = Some(PendingStartupPlacement {
                    x: target_x2,
                    y: target_y2,
                    inner_w_pt: 900.0,
                    inner_h_pt: 610.0,
                    zoom: 1.0,
                    maximized: true,
                });
            }
            apply_pending_startup_window_position(hwnd);
            assert!(
                !SIMULATE_DPI_NUDGE.load(Ordering::SeqCst),
                "precondition: simulated DPI nudge fired during first SetWindowPos"
            );
            assert!(IsZoomed(hwnd).as_bool(), "pending maximized placement must re-maximize window");
            assert!(!IsWindowVisible(hwnd).as_bool(), "pending placement must preserve hidden state");
            let mut wp2 = WINDOWPLACEMENT {
                length: std::mem::size_of::<WINDOWPLACEMENT>() as u32,
                ..Default::default()
            };
            assert!(GetWindowPlacement(hwnd, &mut wp2).is_ok());
            assert_eq!(
                (wp2.rcNormalPosition.left + off_x, wp2.rcNormalPosition.top + off_y),
                (target_x2, target_y2),
                "re-pin after simulated DPI nudge must restore exact target origin"
            );
            assert_eq!(
                (
                    wp2.rcNormalPosition.right - wp2.rcNormalPosition.left,
                    wp2.rcNormalPosition.bottom - wp2.rcNormalPosition.top,
                ),
                expected_sz2,
                "re-pin after simulated DPI nudge must restore exact target normal outer size"
            );
        }
    }
}
