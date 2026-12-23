use std::collections::HashMap;
use std::sync::{Arc, Mutex, OnceLock};
use std::thread;
use std::time::{Duration, Instant};

use tiny_skia::Pixmap;
use windows::core::PCWSTR;
use windows::Win32::Foundation::{CloseHandle, COLORREF, HANDLE, HINSTANCE, HWND, LPARAM, LRESULT, POINT, SIZE, WPARAM};
use windows::Win32::Graphics::Gdi::{AC_SRC_ALPHA, AC_SRC_OVER, BLENDFUNCTION};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Threading::{CreateEventW, SetEvent};
use windows::Win32::UI::Input::KeyboardAndMouse::ReleaseCapture;
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, GetForegroundWindow,
    GetTopWindow, GetWindow, GetWindowLongPtrW, IsWindowVisible, LoadCursorW,
    MsgWaitForMultipleObjectsEx, PeekMessageW, RegisterClassW, SendMessageW,
    SetWindowDisplayAffinity, SetWindowLongPtrW, SetWindowPos, ShowWindow, TranslateMessage,
    UpdateLayeredWindow, GWL_EXSTYLE, GW_HWNDNEXT, HTCAPTION, HWND_TOPMOST, IDC_ARROW, MSG,
    MWMO_INPUTAVAILABLE, PM_REMOVE, QS_ALLINPUT, SWP_FRAMECHANGED, SWP_NOACTIVATE, SWP_NOMOVE,
    SWP_NOREDRAW, SWP_NOSIZE, SWP_NOZORDER, SWP_SHOWWINDOW, SW_HIDE, SW_SHOWNOACTIVATE, ULW_ALPHA,
    WDA_EXCLUDEFROMCAPTURE, WDA_NONE, WINDOWPOS, WM_DPICHANGED, WM_EXITSIZEMOVE, WM_LBUTTONDOWN,
    WM_MOVING, WM_NCHITTEST, WM_NCLBUTTONDOWN, WM_NCRBUTTONUP, WM_RBUTTONUP, WM_WINDOWPOSCHANGED,
    WM_WINDOWPOSCHANGING, WNDCLASSW, WS_EX_LAYERED, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW,
    WS_EX_TOPMOST, WS_EX_TRANSPARENT, WS_POPUP,
};

use super::dcomp::{
    plan_monitor_canvas, take_display_changed, DirtyRect, LayerState, UnifiedDCompHost,
    GAMEPLAY_Z_ORDER,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum OverlayId {
    Timer,
    ChaseTimer,
    HexTracker,
    Map,
    Ds,
    TeammatePerks,
    Streak,
    Crosshair,
    BloodwebPreview,
    SwfParty,
}

pub struct OverlayUpdate {
    pub id: OverlayId,
    pub visible: bool,
    pub x: i32,
    pub y: i32,
    pub opacity: u8,
    pub edit_mode: bool,
    pub exclude_from_capture: bool,
    pub pixmap: Option<Arc<Pixmap>>,
    pub surfaces: Vec<crate::glass_scene::Surface>,
}

/// Manages all native Win32 click-through topmost layered overlay windows on a dedicated GUI thread.
/// Actively refreshes HWND_TOPMOST without stealing focus so overlays stay visible over DX12 Fullscreen
/// (Fullscreen Optimizations) and Borderless Fullscreen with zero DWM blur/liquid-glass overhead.
struct OverlayWake(HANDLE);
unsafe impl Send for OverlayWake {}
unsafe impl Sync for OverlayWake {}
impl OverlayWake {
    fn create() -> Option<Self> {
        unsafe { CreateEventW(None, false, false, PCWSTR::null()).ok().map(Self) }
    }
    fn signal(&self) {
        if !self.0.is_invalid() {
            unsafe {
                let _ = SetEvent(self.0);
            }
        }
    }
}
impl Drop for OverlayWake {
    fn drop(&mut self) {
        if !self.0.is_invalid() {
            unsafe {
                let _ = CloseHandle(self.0);
            }
        }
    }
}

pub struct OverlayHost {
    pub optical: Arc<crate::optical_host::OpticalHost>,
    pending: Arc<Mutex<HashMap<OverlayId, OverlayUpdate>>>,
    moved: Arc<Mutex<HashMap<OverlayId, (i32, i32)>>>,
    toggled: Arc<Mutex<Vec<OverlayId>>>,
    error: Arc<Mutex<Option<String>>>,
    wake: Option<Arc<OverlayWake>>,
}

static OVERLAY_EDIT_FLAGS: OnceLock<Mutex<HashMap<isize, (OverlayId, bool)>>> = OnceLock::new();
static OVERLAY_MOVED_CB: OnceLock<Arc<Mutex<HashMap<OverlayId, (i32, i32)>>>> = OnceLock::new();
static OVERLAY_ACTUAL_POS: OnceLock<Mutex<HashMap<OverlayId, (i32, i32)>>> = OnceLock::new();
static OVERLAY_TOGGLED_CB: OnceLock<Arc<Mutex<Vec<OverlayId>>>> = OnceLock::new();

impl OverlayHost {
    pub fn spawn() -> Self {
        let pending = Arc::new(Mutex::new(HashMap::new()));
        let moved = Arc::new(Mutex::new(HashMap::new()));
        let toggled = Arc::new(Mutex::new(Vec::new()));
        let _ = OVERLAY_MOVED_CB.set(moved.clone());
        let _ = OVERLAY_TOGGLED_CB.set(toggled.clone());
        let pending_bg = pending.clone();
        let error = Arc::new(Mutex::new(None));
        let error_bg = error.clone();
        let wake = OverlayWake::create().map(Arc::new);
        let wake_bg = wake.clone();

        let optical: Arc<crate::optical_host::OpticalHost> = Default::default();
        let optical_bg = optical.clone();

        thread::spawn(move || {
            run_overlay_thread(pending_bg, error_bg, optical_bg, wake_bg);
        });

        Self { pending, moved, toggled, error, optical, wake }
    }

    pub fn push(&self, update: OverlayUpdate) {
        if let Ok(mut map) = self.pending.lock() {
            map.insert(update.id, update);
        }
        if let Some(ref wake) = self.wake {
            wake.signal();
        }
    }

    pub fn push_batch(&self, updates: impl IntoIterator<Item = OverlayUpdate>) {
        let mut any = false;
        if let Ok(mut map) = self.pending.lock() {
            for update in updates {
                map.insert(update.id, update);
                any = true;
            }
        }
        if any {
            if let Some(ref wake) = self.wake {
                wake.signal();
            }
        }
    }

    pub fn take_moved(&self) -> Vec<(OverlayId, i32, i32)> {
        if let Ok(mut map) = self.moved.lock() {
            map.drain().map(|(k, (x, y))| (k, x, y)).collect()
        } else {
            Vec::new()
        }
    }

    pub fn take_toggled(&self) -> Vec<OverlayId> {
        if let Ok(mut list) = self.toggled.lock() {
            std::mem::take(&mut *list)
        } else {
            Vec::new()
        }
    }

    pub fn take_error(&self) -> Option<String> {
        self.error.lock().ok()?.take()
    }
}

struct WinSlot {
    hwnd: HWND,
    visible: bool,
    edit_mode: bool,
    exclude_capture: bool,
    x: i32,
    y: i32,
    w: i32,
    h: i32,
    last_opacity: u8,
    last_pixmap: Option<Arc<Pixmap>>,
    // RAII cached GDI DIB section per overlay window (zero per-frame CreateDIBSection / SelectObject churn!)
    cached_dib: Option<crate::win_gdi::CachedDib>,
}

impl WinSlot {
    fn free_dib(&mut self) {
        self.cached_dib = None;
    }
}

#[inline]
fn is_gameplay_overlay(id: OverlayId) -> bool {
    id != OverlayId::BloodwebPreview
}

unsafe fn ensure_legacy_slot<'a>(
    windows_map: &'a mut HashMap<OverlayId, WinSlot>,
    id: OverlayId,
    class_name: &[u16],
    hinst: HINSTANCE,
    optical: &crate::optical_host::OpticalHost,
) -> Option<&'a mut WinSlot> {
    match windows_map.entry(id) {
        std::collections::hash_map::Entry::Occupied(e) => Some(e.into_mut()),
        std::collections::hash_map::Entry::Vacant(e) => {
            let ex = WS_EX_LAYERED | WS_EX_TRANSPARENT | WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE;
            let hwnd = CreateWindowExW(
                ex,
                PCWSTR(class_name.as_ptr()),
                PCWSTR(class_name.as_ptr()),
                WS_POPUP,
                0,
                0,
                64,
                64,
                None,
                None,
                hinst,
                None,
            )
            .ok()?;
            optical.register_hwnd(id, hwnd.0 as isize);
            if let Some(flags) = OVERLAY_EDIT_FLAGS.get() {
                if let Ok(mut f) = flags.lock() {
                    f.insert(hwnd.0 as isize, (id, false));
                }
            }
            Some(e.insert(WinSlot {
                hwnd,
                visible: false,
                edit_mode: false,
                exclude_capture: false,
                x: 0,
                y: 0,
                w: 64,
                h: 64,
                last_opacity: 0,
                last_pixmap: None,
                cached_dib: None,
            }))
        }
    }
}

#[allow(clippy::too_many_arguments)]
unsafe fn apply_legacy_slot_update(
    slot: &mut WinSlot,
    id: OverlayId,
    visible: bool,
    eff_x: i32,
    eff_y: i32,
    opacity: u8,
    edit_mode: bool,
    exclude_from_capture: bool,
    pixmap: Option<Arc<Pixmap>>,
    surfaces: &[crate::glass_scene::Surface],
    last_error: &Arc<Mutex<Option<String>>>,
    optical: &crate::optical_host::OpticalHost,
    optical_dirty: &mut bool,
    promoted_any: &mut bool,
) {
    if slot.edit_mode != edit_mode {
        slot.edit_mode = edit_mode;
        let mut ex = GetWindowLongPtrW(slot.hwnd, GWL_EXSTYLE);
        if edit_mode {
            ex &= !(WS_EX_TRANSPARENT.0 as isize);
        } else {
            ex |= WS_EX_TRANSPARENT.0 as isize;
        }
        SetWindowLongPtrW(slot.hwnd, GWL_EXSTYLE, ex);
        let _ = SetWindowPos(
            slot.hwnd,
            None,
            0,
            0,
            0,
            0,
            SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE | SWP_FRAMECHANGED,
        );
        if let Some(flags) = OVERLAY_EDIT_FLAGS.get() {
            if let Ok(mut f) = flags.lock() {
                f.insert(slot.hwnd.0 as isize, (id, edit_mode));
            }
        }
    }

    if slot.exclude_capture != exclude_from_capture {
        let aff = if exclude_from_capture { WDA_EXCLUDEFROMCAPTURE } else { WDA_NONE };
        let res = if exclude_from_capture && !crate::overlay::supports_exclude_from_capture_os() {
            Err(windows::core::Error::from(windows::Win32::Foundation::E_NOTIMPL))
        } else {
            SetWindowDisplayAffinity(slot.hwnd, aff)
        };
        match res {
            Ok(()) => slot.exclude_capture = exclude_from_capture,
            Err(err) if id != OverlayId::BloodwebPreview => {
                if let Ok(mut state) = last_error.lock() {
                    *state = Some(format!("Не удалось изменить видимость в записи ({})", err.code()));
                }
            }
            Err(_) => {}
        }
    }

    if !visible {
        if slot.visible {
            let _ = ShowWindow(slot.hwnd, SW_HIDE);
            slot.visible = false;
        }
        // Reclaim large GDI DIB / RGBA buffers (e.g. 8-33 MB BloodwebPreview / Map) on hide.
        if slot
            .cached_dib
            .as_ref()
            .is_some_and(|d| (d.width() as i64) * (d.height() as i64) >= 256 * 256)
        {
            slot.free_dib();
            slot.last_pixmap = None;
        }
        if optical.record(id, &[], 0, 0, false) {
            *optical_dirty = true;
        }
        return;
    }

    if let Some(pm) = pixmap {
        let nw = pm.width() as i32;
        let nh = pm.height() as i32;
        let pixels_same = slot
            .cached_dib
            .as_ref()
            .is_some_and(|d| d.width() == nw && d.height() == nh)
            && slot
                .last_pixmap
                .as_ref()
                .is_some_and(|prev| Arc::ptr_eq(prev, &pm) || prev.data() == pm.data());
        let unchanged = slot.visible
            && pixels_same
            && slot.x == eff_x
            && slot.y == eff_y
            && slot.w == nw
            && slot.h == nh
            && slot.last_opacity == opacity;
        if !unchanged {
            if slot.visible && pixels_same && slot.last_opacity == opacity {
                // Position-only move: SetWindowPos avoids UpdateLayeredWindow overhead.
                let _ = SetWindowPos(
                    slot.hwnd,
                    HWND::default(),
                    eff_x,
                    eff_y,
                    0,
                    0,
                    SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE,
                );
            } else if let Err(err) = push_pixmap_to_layered_window(
                slot,
                &pm,
                eff_x,
                eff_y,
                opacity,
                !pixels_same,
            ) {
                if let Ok(mut state) = last_error.lock() {
                    *state = Some(format!("Ошибка отрисовки оверлея ({})", err.code()));
                }
                return;
            }
            slot.x = eff_x;
            slot.y = eff_y;
            slot.w = nw;
            slot.h = nh;
            slot.last_opacity = opacity;
            slot.last_pixmap = Some(pm);
        }
    }

    if !slot.visible {
        let _ = ShowWindow(slot.hwnd, SW_SHOWNOACTIVATE);
        let _ = SetWindowPos(
            slot.hwnd,
            HWND_TOPMOST,
            0,
            0,
            0,
            0,
            SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_SHOWWINDOW,
        );
        slot.visible = true;
        *promoted_any = true;
    }
    // Record optical glass surfaces AFTER the layered window is actually drawn & shown,
    // so the glass plane NEVER flashes on screen 1 frame before the overlay text/icons!
    if optical.record(id, surfaces, eff_x, eff_y, true) {
        *optical_dirty = true;
    }
}

unsafe extern "system" fn overlay_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match msg {
        WM_NCHITTEST => {
            let editable = OVERLAY_EDIT_FLAGS
                .get()
                .and_then(|m| m.lock().ok())
                .and_then(|m| m.get(&(hwnd.0 as isize)).map(|x| x.1))
                .unwrap_or(false);
            if editable {
                return LRESULT(HTCAPTION as isize);
            }
            DefWindowProcW(hwnd, msg, wparam, lparam)
        }
        WM_LBUTTONDOWN => {
            let editable = OVERLAY_EDIT_FLAGS
                .get()
                .and_then(|m| m.lock().ok())
                .and_then(|m| m.get(&(hwnd.0 as isize)).map(|x| x.1))
                .unwrap_or(false);
            if editable {
                let _ = ReleaseCapture();
                let _ = SendMessageW(hwnd, WM_NCLBUTTONDOWN, WPARAM(HTCAPTION as usize), LPARAM(0));
                return LRESULT(0);
            }
            DefWindowProcW(hwnd, msg, wparam, lparam)
        }
        WM_NCRBUTTONUP | WM_RBUTTONUP => {
            if let Some((id, true)) = OVERLAY_EDIT_FLAGS
                .get()
                .and_then(|m| m.lock().ok())
                .and_then(|m| m.get(&(hwnd.0 as isize)).copied())
            {
                if let Some(toggled) = OVERLAY_TOGGLED_CB.get() {
                    if let Ok(mut list) = toggled.lock() {
                        list.push(id);
                    }
                }
                return LRESULT(0);
            }
            DefWindowProcW(hwnd, msg, wparam, lparam)
        }
        WM_DPICHANGED => {
            // All overlay positions and pixmaps are computed directly in physical desktop pixels
            // under Per-Monitor V2; ignore OS DPI auto-resize/reposition suggestions when moving
            // across heterogeneous-DPI monitors so crosshairs stay pixel-exact.
            LRESULT(0)
        }
        WM_MOVING => {
            crate::glass_scene::signal_optical_wake();
            DefWindowProcW(hwnd, msg, wparam, lparam)
        }
        WM_WINDOWPOSCHANGING | WM_WINDOWPOSCHANGED => {
            // Only wake the high-priority optical thread when an overlay actually MOVED in Edit Mode;
            // NEVER fire mid-loop on Z-order-only SetWindowPos (which caused optical plane preemption flicker!).
            let wp = if lparam.0 != 0 {
                Some(&*(lparam.0 as *const WINDOWPOS))
            } else {
                None
            };
            let moved = wp.is_some_and(|p| (p.flags.0 & SWP_NOMOVE.0) == 0);
            if moved {
                let editable = OVERLAY_EDIT_FLAGS
                    .get()
                    .and_then(|m| m.lock().ok())
                    .and_then(|m| m.get(&(hwnd.0 as isize)).map(|x| x.1))
                    .unwrap_or(false);
                if editable {
                    crate::glass_scene::signal_optical_wake();
                }
            }
            DefWindowProcW(hwnd, msg, wparam, lparam)
        }
        WM_EXITSIZEMOVE => {
            let mut rc = windows::Win32::Foundation::RECT::default();
            if windows::Win32::UI::WindowsAndMessaging::GetWindowRect(hwnd, &mut rc).is_ok() {
                if let Some(id) = OVERLAY_EDIT_FLAGS
                    .get()
                    .and_then(|m| m.lock().ok())
                    .and_then(|m| m.get(&(hwnd.0 as isize)).map(|x| x.0))
                {
                    if let Some(moved_map) = OVERLAY_MOVED_CB.get() {
                        if let Ok(mut mm) = moved_map.lock() {
                            mm.insert(id, (rc.left, rc.top));
                        }
                    }
                    if let Ok(mut actual) = OVERLAY_ACTUAL_POS.get_or_init(|| Mutex::new(HashMap::new())).lock() {
                        actual.insert(id, (rc.left, rc.top));
                    }
                }
            }
            crate::glass_scene::signal_optical_wake();
            LRESULT(0)
        }
        _ => DefWindowProcW(hwnd, msg, wparam, lparam),
    }
}

fn run_overlay_thread(
    pending: Arc<Mutex<HashMap<OverlayId, OverlayUpdate>>>,
    last_error: Arc<Mutex<Option<String>>>,
    optical: Arc<crate::optical_host::OpticalHost>,
    wake: Option<Arc<OverlayWake>>,
) {
    unsafe {
        let _ = OVERLAY_EDIT_FLAGS.set(Mutex::new(HashMap::new()));
        let hinst: HINSTANCE = GetModuleHandleW(None).unwrap_or_default().into();
        let class_name: Vec<u16> = "DBDOverlaySuiteLayeredClass\0".encode_utf16().collect();
        let wc = WNDCLASSW {
            lpfnWndProc: Some(overlay_wnd_proc),
            hInstance: hinst,
            hCursor: LoadCursorW(None, IDC_ARROW).unwrap_or_default(),
            lpszClassName: PCWSTR(class_name.as_ptr()),
            ..Default::default()
        };
        let _ = RegisterClassW(&wc);

        let all_ids = [
            OverlayId::Timer,
            OverlayId::Map,
            OverlayId::Ds,
            OverlayId::TeammatePerks,
            OverlayId::Streak,
            OverlayId::Crosshair,
            OverlayId::ChaseTimer,
            OverlayId::HexTracker,
            OverlayId::BloodwebPreview,
            OverlayId::SwfParty,
        ];
        // Legacy per-window layered slots are created lazily on demand (Edit Mode, BloodwebPreview,
        // or fallback if DirectComposition is unavailable) so normal gameplay owns ONLY ONE overlay HWND!
        let mut windows_map: HashMap<OverlayId, WinSlot> = HashMap::new();
        let mut unified_dcomp: Option<UnifiedDCompHost> = match UnifiedDCompHost::create() {
            Ok(u) => {
                optical.register_unified_hwnd(u.hwnd().0 as isize);
                crate::log_step("Overlay host: unified DirectComposition compositor active (1 MPO plane)");
                Some(u)
            }
            Err(err) => {
                crate::log_step(&format!("Overlay host: DirectComposition unavailable ({err}), using layered fallback"));
                None
            }
        };
        let mut layers: HashMap<OverlayId, LayerState> = HashMap::with_capacity(GAMEPLAY_Z_ORDER.len());
        let mut gameplay_excl = false;
        let mut exclude_err_reported_for: Option<bool> = None;
        let mut prev_using_unified = unified_dcomp.is_some();
        let mut prev_dcomp_monitor: isize = 0;
        let mut prev_dcomp_ids: Vec<OverlayId> = Vec::new();
        let mut prev_overflow_ids: Vec<OverlayId> = Vec::new();
        let mut cached_plan: Option<super::dcomp::MonitorCanvasPlan> = None;
        let mut plan_dirty = true;
        let mut dcomp_retry_after: Option<Instant> = None;
        let mut dcomp_retry_backoff_ms: u64 = 1000;

        let mut last_z_pulse = Instant::now();
        let mut steady_z_clean = false;
        let mut last_fg = HWND::default();
        let mut msg = MSG::default();

        loop {
            while PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE).as_bool() {
                let _ = TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }

            let updates: Vec<OverlayUpdate> = {
                if let Ok(mut map) = pending.lock() {
                    map.drain().map(|(_, v)| v).collect()
                } else {
                    Vec::new()
                }
            };

            let mut promoted_any = false;
            let mut optical_dirty = false;
            let mut dcomp_changed_rects: Vec<DirtyRect> = Vec::new();
            let mut updated_gameplay_ids: Vec<OverlayId> = Vec::new();

            for upd in updates {
                // Sync real HWND coordinates after an Edit Mode drag so edge-clamping back
                // to the pre-drag position is NEVER skipped as `unchanged`!
                let actual_pos = OVERLAY_ACTUAL_POS
                    .get()
                    .and_then(|m| m.lock().ok())
                    .and_then(|mut m| m.remove(&upd.id));
                if let (Some(pos), Some(slot)) = (actual_pos, windows_map.get_mut(&upd.id)) {
                    slot.x = pos.0;
                    slot.y = pos.1;
                }
                // Prevent post-drag snap-back flicker: if the user just dragged this window and
                // the engine hasn't consumed `moved` yet, honor the freshly dropped (x, y)!
                let (eff_x, eff_y) = OVERLAY_MOVED_CB
                    .get()
                    .and_then(|m| m.lock().ok())
                    .and_then(|m| m.get(&upd.id).copied())
                    .unwrap_or((upd.x, upd.y));

                if !is_gameplay_overlay(upd.id) {
                    // BloodwebPreview stays isolated on its own capture-excluded Lobby slot.
                    if upd.visible || windows_map.contains_key(&upd.id) {
                        if let Some(slot) = ensure_legacy_slot(&mut windows_map, upd.id, &class_name, hinst, &optical) {
                            apply_legacy_slot_update(
                                slot,
                                upd.id,
                                upd.visible,
                                eff_x,
                                eff_y,
                                upd.opacity,
                                upd.edit_mode,
                                upd.exclude_from_capture,
                                upd.pixmap,
                                &upd.surfaces,
                                &last_error,
                                &optical,
                                &mut optical_dirty,
                                &mut promoted_any,
                            );
                        }
                    } else if optical.record(upd.id, &[], 0, 0, false) {
                        optical_dirty = true;
                    }
                    continue;
                }

                gameplay_excl = upd.exclude_from_capture;
                updated_gameplay_ids.push(upd.id);
                let entry = layers.entry(upd.id).or_default();
                let old_rect = entry.screen_rect();
                entry.edit_mode = upd.edit_mode;
                entry.exclude_capture = upd.exclude_from_capture;

                if !upd.visible {
                    if entry.visible || entry.pixmap.is_some() {
                        if let Some(r) = old_rect {
                            dcomp_changed_rects.push(r);
                        }
                        entry.visible = false;
                        entry.w = 0;
                        entry.h = 0;
                        entry.pixmap = None;
                        plan_dirty = true;
                    }
                    entry.surfaces.clear();
                } else {
                    let next_pm = upd.pixmap.or_else(|| entry.pixmap.clone());
                    let pixels_same = match (&entry.pixmap, &next_pm) {
                        (Some(a), Some(b)) => {
                            Arc::ptr_eq(a, b)
                                || (a.width() == b.width()
                                    && a.height() == b.height()
                                    && a.data() == b.data())
                        }
                        (None, None) => true,
                        _ => false,
                    };
                    let nw = next_pm.as_ref().map_or(0, |p| p.width() as i32);
                    let nh = next_pm.as_ref().map_or(0, |p| p.height() as i32);
                    let geom_changed = !entry.visible
                        || entry.x != eff_x
                        || entry.y != eff_y
                        || entry.w != nw
                        || entry.h != nh;
                    let visual_changed = geom_changed
                        || !pixels_same
                        || entry.opacity != upd.opacity;
                    if visual_changed {
                        if let Some(r) = old_rect {
                            dcomp_changed_rects.push(r);
                        }
                        entry.visible = true;
                        entry.x = eff_x;
                        entry.y = eff_y;
                        entry.w = nw;
                        entry.h = nh;
                        entry.opacity = upd.opacity;
                        entry.pixmap = next_pm;
                        if let Some(r) = entry.screen_rect() {
                            dcomp_changed_rects.push(r);
                        }
                        if geom_changed {
                            plan_dirty = true;
                        }
                    }
                    entry.surfaces = upd.surfaces;
                }
            }

            let any_gameplay_edit = GAMEPLAY_Z_ORDER
                .iter()
                .any(|id| layers.get(id).is_some_and(|l| l.edit_mode));
            let display_changed = take_display_changed();
            if display_changed {
                plan_dirty = true;
                if let Some(ref mut u) = unified_dcomp {
                    u.invalidate_monitor_cache();
                }
            }
            // Recover unified DirectComposition after a GPU TDR / driver reset instead of staying
            // permanently downgraded to 9 separate legacy layered HWNDs for the rest of the session.
            if unified_dcomp.is_none()
                && !any_gameplay_edit
                && dcomp_retry_after.is_some_and(|at| Instant::now() >= at)
            {
                let target_mon = plan_monitor_canvas(&layers, prev_dcomp_monitor).map(|p| p.monitor);
                match UnifiedDCompHost::create_for_monitor(target_mon) {
                    Ok(u) => {
                        optical.register_unified_hwnd(u.hwnd().0 as isize);
                        crate::log_step("Overlay host: DirectComposition recovered after TDR");
                        unified_dcomp = Some(u);
                        dcomp_retry_after = None;
                        dcomp_retry_backoff_ms = 1000;
                        plan_dirty = true;
                    }
                    Err(_) => {
                        dcomp_retry_backoff_ms = (dcomp_retry_backoff_ms * 2).min(5000);
                        dcomp_retry_after = Some(Instant::now() + Duration::from_millis(dcomp_retry_backoff_ms));
                    }
                }
            }
            let mut use_unified_now = !any_gameplay_edit && unified_dcomp.is_some();

            if use_unified_now
                && (!updated_gameplay_ids.is_empty() || !prev_using_unified || display_changed)
            {
                let any_gameplay_visible = GAMEPLAY_Z_ORDER
                    .iter()
                    .any(|id| layers.get(id).is_some_and(|l| l.screen_rect().is_some()));
                if plan_dirty || !prev_using_unified || cached_plan.is_none() {
                    cached_plan = plan_monitor_canvas(&layers, prev_dcomp_monitor);
                    plan_dirty = false;
                }
                let plan_opt = cached_plan.clone();
                if let Some(plan) = plan_opt {
                    let membership_changed =
                        plan.dcomp_ids != prev_dcomp_ids || plan.overflow_ids != prev_overflow_ids;
                    let monitor_changed = (plan.monitor.0 as isize) != prev_dcomp_monitor;
                    let overflow_migrated = plan.overflow_ids != prev_overflow_ids;
                    // Routine overlay show/hide on the SAME monitor (e.g. Tab toggling Teammate
                    // Perks & DS, Hex appearing/clearing) updates strictly via dirty-rect Present1
                    // using `dcomp_changed_rects` + `prev_frame_dirty` — NEVER force a full-screen
                    // clear + re-upload of every unaffected overlay!
                    let mut force_full = !prev_using_unified
                        || display_changed
                        || monitor_changed
                        || overflow_migrated;
                    // On Optimus / AMD Hybrid laptops & multi-GPU desktops, ensure the DComp device
                    // lives on the exact GPU scanning out the target gaming monitor!
                    if let Some(ref mut u) = unified_dcomp {
                        if !u.matches_monitor_adapter(plan.monitor) {
                            crate::log_step("Overlay host: monitor GPU changed, migrating DirectComposition device");
                            unified_dcomp = None;
                            optical.register_unified_hwnd(0);
                            if let Ok(migrated) = UnifiedDCompHost::create_for_monitor(Some(plan.monitor)) {
                                optical.register_unified_hwnd(migrated.hwnd().0 as isize);
                                unified_dcomp = Some(migrated);
                                dcomp_retry_after = None;
                                dcomp_retry_backoff_ms = 1000;
                                force_full = true;
                            } else {
                                dcomp_retry_after = Some(Instant::now() + Duration::from_millis(dcomp_retry_backoff_ms));
                            }
                        }
                    }

                    if exclude_err_reported_for != Some(gameplay_excl) {
                        exclude_err_reported_for = None;
                    }
                    let sync_res = if let Some(ref mut u) = unified_dcomp {
                        if let Err(err) = u.set_exclude_capture(gameplay_excl) {
                            if exclude_err_reported_for != Some(gameplay_excl) {
                                exclude_err_reported_for = Some(gameplay_excl);
                                if let Ok(mut state) = last_error.lock() {
                                    *state = Some(format!(
                                        "Не удалось изменить видимость в записи ({})",
                                        err.code()
                                    ));
                                }
                            }
                        } else {
                            exclude_err_reported_for = None;
                        }
                        u.sync_and_present(
                            &layers,
                            plan.rect,
                            &plan.dcomp_ids,
                            &dcomp_changed_rects,
                            force_full,
                        )
                    } else {
                        Err(false)
                    };

                    let unified_ok = match sync_res {
                        Ok(became_visible) => {
                            if became_visible {
                                promoted_any = true;
                            }
                            true
                        }
                        Err(device_lost) => {
                            crate::log_step(&format!(
                                "Overlay host: DirectComposition present failed (device_lost={device_lost}), rebuilding"
                            ));
                            unified_dcomp = None;
                            optical.register_unified_hwnd(0);
                            match UnifiedDCompHost::create_for_monitor(Some(plan.monitor)) {
                                Ok(mut rebuilt) => {
                                    optical.register_unified_hwnd(rebuilt.hwnd().0 as isize);
                                    if let Err(err) = rebuilt.set_exclude_capture(gameplay_excl) {
                                        if exclude_err_reported_for != Some(gameplay_excl) {
                                            exclude_err_reported_for = Some(gameplay_excl);
                                            if let Ok(mut state) = last_error.lock() {
                                                *state = Some(format!(
                                                    "Не удалось изменить видимость в записи ({})",
                                                    err.code()
                                                ));
                                            }
                                        }
                                    }
                                    match rebuilt.sync_and_present(
                                        &layers,
                                        plan.rect,
                                        &plan.dcomp_ids,
                                        &[],
                                        true,
                                    ) {
                                        Ok(became_visible) => {
                                            if became_visible {
                                                promoted_any = true;
                                            }
                                            unified_dcomp = Some(rebuilt);
                                            true
                                        }
                                        Err(_) => {
                                            optical.register_unified_hwnd(0);
                                            dcomp_retry_after = Some(Instant::now() + Duration::from_millis(dcomp_retry_backoff_ms));
                                            false
                                        }
                                    }
                                }
                                Err(_) => {
                                    dcomp_retry_after = Some(Instant::now() + Duration::from_millis(dcomp_retry_backoff_ms));
                                    false
                                }
                            }
                        }
                    };

                    if unified_ok {
                        prev_dcomp_monitor = plan.monitor.0 as isize;
                        // Hide legacy gameplay HWNDs for overlays hosted inside DComp (and reclaim
                        // their GDI DIBs) AFTER DComp is visible (0 flicker!), while routing any
                        // secondary-monitor overflow overlays to dedicated WinSlots so the gaming
                        // monitor's MPO swapchain NEVER stretches across 2 physical displays!
                        for id in GAMEPLAY_Z_ORDER {
                            if plan.overflow_ids.contains(&id) {
                                if let Some(ls) = layers.get(&id) {
                                    if let Some(slot) = ensure_legacy_slot(
                                        &mut windows_map,
                                        id,
                                        &class_name,
                                        hinst,
                                        &optical,
                                    ) {
                                        apply_legacy_slot_update(
                                            slot,
                                            id,
                                            ls.visible,
                                            ls.x,
                                            ls.y,
                                            ls.opacity,
                                            ls.edit_mode,
                                            ls.exclude_capture,
                                            ls.pixmap.clone(),
                                            &ls.surfaces,
                                            &last_error,
                                            &optical,
                                            &mut optical_dirty,
                                            &mut promoted_any,
                                        );
                                    }
                                }
                                continue;
                            }
                            if let Some(slot) = windows_map.get_mut(&id) {
                                if slot.visible {
                                    let _ = ShowWindow(slot.hwnd, SW_HIDE);
                                    slot.visible = false;
                                }
                                slot.free_dib();
                                slot.last_pixmap = None;
                            }
                        }
                        if !prev_using_unified || display_changed || membership_changed {
                            for id in GAMEPLAY_Z_ORDER {
                                if !plan.overflow_ids.contains(&id) {
                                    if let Some(ls) = layers.get(&id) {
                                        if optical.record(id, &ls.surfaces, ls.x, ls.y, ls.visible) {
                                            optical_dirty = true;
                                        }
                                    }
                                }
                            }
                        } else {
                            for &id in &updated_gameplay_ids {
                                if !plan.overflow_ids.contains(&id) {
                                    if let Some(ls) = layers.get(&id) {
                                        if optical.record(id, &ls.surfaces, ls.x, ls.y, ls.visible) {
                                            optical_dirty = true;
                                        }
                                    }
                                }
                            }
                        }
                        prev_dcomp_ids = plan.dcomp_ids;
                        prev_overflow_ids = plan.overflow_ids;
                        prev_using_unified = true;
                    } else {
                        crate::log_step("Overlay host: falling back to legacy layered windows");
                        use_unified_now = false;
                    }
                } else if any_gameplay_visible {
                    // Monitor canvas exceeded MAX_CANVAS_DIM or GetMonitorInfoW failed transiently
                    // during a display switch: fall back to legacy WinSlots so overlays NEVER vanish!
                    use_unified_now = false;
                } else {
                    // No visible gameplay overlays at all: hide unified DComp & any overflow WinSlots.
                    if let Some(ref mut u) = unified_dcomp {
                        u.hide();
                    }
                    for id in GAMEPLAY_Z_ORDER {
                        if let Some(slot) = windows_map.get_mut(&id) {
                            if slot.visible {
                                let _ = ShowWindow(slot.hwnd, SW_HIDE);
                                slot.visible = false;
                            }
                            slot.free_dib();
                            slot.last_pixmap = None;
                        }
                    }
                    for &id in &updated_gameplay_ids {
                        if optical.record(id, &[], 0, 0, false) {
                            optical_dirty = true;
                        }
                    }
                    prev_dcomp_ids.clear();
                    prev_overflow_ids.clear();
                    prev_using_unified = true;
                }
            }

            if !use_unified_now && (!updated_gameplay_ids.is_empty() || prev_using_unified) {
                let ids_to_sync: Vec<OverlayId> = if prev_using_unified {
                    GAMEPLAY_Z_ORDER.to_vec()
                } else {
                    updated_gameplay_ids
                };
                for id in ids_to_sync {
                    if let Some(ls) = layers.get(&id) {
                        if ls.visible || windows_map.contains_key(&id) {
                            if let Some(slot) =
                                ensure_legacy_slot(&mut windows_map, id, &class_name, hinst, &optical)
                            {
                                apply_legacy_slot_update(
                                    slot,
                                    id,
                                    ls.visible,
                                    ls.x,
                                    ls.y,
                                    ls.opacity,
                                    ls.edit_mode,
                                    ls.exclude_capture,
                                    ls.pixmap.clone(),
                                    &ls.surfaces,
                                    &last_error,
                                    &optical,
                                    &mut optical_dirty,
                                    &mut promoted_any,
                                );
                            }
                        } else if optical.record(id, &[], 0, 0, false) {
                            optical_dirty = true;
                        }
                    }
                }
                if prev_using_unified {
                    if let Some(ref mut u) = unified_dcomp {
                        u.hide();
                    }
                    prev_using_unified = false;
                }
            }

            let mut active_hwnds: Vec<HWND> = Vec::with_capacity(11);
            if let Some(ref u) = unified_dcomp {
                if u.is_visible() {
                    active_hwnds.push(u.hwnd());
                }
            }
            for slot in windows_map.values() {
                if slot.visible {
                    active_hwnds.push(slot.hwnd);
                }
            }

            let any_visible = !active_hwnds.is_empty();
            let cur_fg = GetForegroundWindow();
            let fg_switched = !cur_fg.0.is_null() && cur_fg != last_fg;
            if !cur_fg.0.is_null() {
                last_fg = cur_fg;
            }
            if fg_switched || promoted_any || !any_visible {
                steady_z_clean = false;
            }

            // Re-assert HWND_TOPMOST ONLY when an overlay genuinely lost WS_EX_TOPMOST / visibility,
            // or when the foreground app (e.g. ReShade/DX12 swapchain) or optical plane actually slipped
            // ABOVE any of our visible overlays! With unified DirectComposition, `active_hwnds.len() == 1`
            // so the steady walk terminates on Window #1 (O(1)) every 5.0s.
            let z_pulse_interval = if steady_z_clean {
                Duration::from_millis(5000)
            } else {
                Duration::from_millis(1500)
            };
            if any_visible && (fg_switched || last_z_pulse.elapsed() >= z_pulse_interval) {
                last_z_pulse = Instant::now();
                let visible_count = active_hwnds.len();
                let plane_raw = optical.plane_hwnd();
                let plane_hwnd = HWND(plane_raw as *mut _);
                let cur_fg_is_ours = cur_fg.0.is_null()
                    || cur_fg == plane_hwnd
                    || crate::glass_scene::menu_hwnd().is_some_and(|m| m == cur_fg)
                    || unified_dcomp.as_ref().is_some_and(|u| u.hwnd() == cur_fg)
                    || windows_map.values().any(|s| s.hwnd == cur_fg);
                let plane_visible = plane_raw != 0 && IsWindowVisible(plane_hwnd).as_bool();
                if fg_switched && plane_raw != 0 {
                    // Always re-verify optical plane Z-order on focus switches (e.g. clicking into
                    // fullscreen DBD can elevate the game strictly between our overlays and the glass plane!).
                    optical_dirty = true;
                }
                let mut need_promote = false;
                for &hwnd in &active_hwnds {
                    let lost_topmost = (GetWindowLongPtrW(hwnd, GWL_EXSTYLE) as u32 & WS_EX_TOPMOST.0) == 0;
                    if lost_topmost || !IsWindowVisible(hwnd).as_bool() {
                        need_promote = true;
                        break;
                    }
                }
                if !need_promote {
                    let mut seen_ours = 0usize;
                    if let Ok(mut cur) = GetTopWindow(None) {
                        for _ in 0..256 {
                            if active_hwnds.contains(&cur) {
                                seen_ours += 1;
                                if seen_ours >= visible_count && (!plane_visible || cur_fg_is_ours) {
                                    break;
                                }
                            } else if plane_raw != 0 && cur == plane_hwnd {
                                if seen_ours < visible_count {
                                    // Optical glass plane slipped ABOVE at least one visible overlay!
                                    need_promote = true;
                                }
                                // Either plane slipped above overlays, or all overlays are above plane
                                // and plane sits cleanly above `cur_fg` -> done walking!
                                break;
                            } else if !cur_fg_is_ours && cur == cur_fg {
                                if seen_ours < visible_count {
                                    // Foreground app slipped ABOVE at least one visible overlay!
                                    need_promote = true;
                                } else if plane_visible {
                                    // Foreground app (e.g. fullscreen DBD) slipped strictly between our overlays
                                    // and the optical Liquid Glass plane -> wake optical Z-sync immediately!
                                    optical_dirty = true;
                                }
                                break;
                            }
                            let Ok(next) = GetWindow(cur, GW_HWNDNEXT) else {
                                break;
                            };
                            cur = next;
                        }
                    }
                }
                if need_promote {
                    if let Some(ref u) = unified_dcomp {
                        if u.is_visible() {
                            if !IsWindowVisible(u.hwnd()).as_bool() {
                                let _ = ShowWindow(u.hwnd(), SW_SHOWNOACTIVATE);
                            }
                            let _ = SetWindowPos(
                                u.hwnd(),
                                HWND_TOPMOST,
                                0,
                                0,
                                0,
                                0,
                                SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_NOREDRAW,
                            );
                            promoted_any = true;
                        }
                    }
                    for id in all_ids {
                        if let Some(slot) = windows_map.get(&id) {
                            if slot.visible {
                                if !IsWindowVisible(slot.hwnd).as_bool() {
                                    let _ = ShowWindow(slot.hwnd, SW_SHOWNOACTIVATE);
                                }
                                let _ = SetWindowPos(
                                    slot.hwnd,
                                    HWND_TOPMOST,
                                    0,
                                    0,
                                    0,
                                    0,
                                    SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_NOREDRAW,
                                );
                                promoted_any = true;
                            }
                        }
                    }
                }
                if !need_promote && !optical_dirty && !fg_switched {
                    steady_z_clean = true;
                }
            }

            let all_visible_excluded = unified_dcomp
                .as_ref()
                .is_none_or(|u| !u.is_visible() || u.is_excluded())
                && windows_map
                    .values()
                    .filter(|slot| slot.visible)
                    .all(|slot| slot.exclude_capture);
            if optical.set_overlays_excluded_confirmed(all_visible_excluded) {
                optical_dirty = true;
            }

            if promoted_any || optical_dirty {
                optical.signal_z_sync();
            }

            if let Some(ref w) = wake {
                let handles = [w.0];
                let timeout_ms = if !any_visible {
                    2000
                } else if steady_z_clean {
                    1000
                } else {
                    300
                };
                let _ = MsgWaitForMultipleObjectsEx(Some(&handles), timeout_ms, QS_ALLINPUT, MWMO_INPUTAVAILABLE);
            } else {
                thread::sleep(Duration::from_millis(if any_visible { 16 } else { 50 }));
            }
        }

        #[allow(unreachable_code)]
        {
            drop(unified_dcomp);
            for slot in windows_map.values_mut() {
                slot.free_dib();
                let _ = DestroyWindow(slot.hwnd);
            }
        }
    }
}

unsafe fn push_pixmap_to_layered_window(
    slot: &mut WinSlot,
    pm: &Pixmap,
    x: i32,
    y: i32,
    opacity: u8,
    mut write_pixels: bool,
) -> windows::core::Result<()> {
    let w = pm.width() as i32;
    let h = pm.height() as i32;
    if w <= 0 || h <= 0 {
        return Ok(());
    }

    let Some(screen) = crate::win_gdi::ScreenDc::acquire() else {
        return Err(windows::core::Error::from_win32());
    };

    let needs_realloc = slot
        .cached_dib
        .as_ref()
        .is_none_or(|d| d.width() != w || d.height() != h);
    if needs_realloc {
        slot.free_dib();
        write_pixels = true;
        slot.cached_dib = crate::win_gdi::CachedDib::create(&screen, w, h);
    }

    let Some(dib) = slot.cached_dib.as_mut() else {
        return Err(windows::core::Error::from_win32());
    };
    if write_pixels {
        // tiny-skia stores premultiplied RGBA; Win32 UpdateLayeredWindow expects premultiplied BGRA.
        // 32-bit word swizzle swaps R and B in-place so LLVM auto-vectorizes cleanly.
        let src = pm.data();
        let dst = dib.pixels_u32_mut();
        for (s, d) in src.chunks_exact(4).zip(dst.iter_mut()) {
            let rgba = u32::from_le_bytes([s[0], s[1], s[2], s[3]]);
            *d = (rgba & 0xFF00_FF00) | ((rgba & 0x00FF_0000) >> 16) | ((rgba & 0x0000_00FF) << 16);
        }
    }
    let pt_dst = POINT { x, y };
    let sz = SIZE { cx: w, cy: h };
    let pt_src = POINT { x: 0, y: 0 };
    let blend = BLENDFUNCTION {
        BlendOp: AC_SRC_OVER as u8,
        BlendFlags: 0,
        SourceConstantAlpha: opacity,
        AlphaFormat: AC_SRC_ALPHA as u8,
    };
    UpdateLayeredWindow(
        slot.hwnd,
        screen.raw(),
        Some(&pt_dst),
        Some(&sz),
        dib.dc(),
        Some(&pt_src),
        COLORREF(0),
        Some(&blend),
        ULW_ALPHA,
    )
}
