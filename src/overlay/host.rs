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
        let mut windows_map: HashMap<OverlayId, WinSlot> = HashMap::new();
        for id in all_ids {
            let ex = WS_EX_LAYERED | WS_EX_TRANSPARENT | WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE;
            if let Ok(hwnd) = CreateWindowExW(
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
            ) {
                optical.register_hwnd(id, hwnd.0 as isize);
                if let Some(flags) = OVERLAY_EDIT_FLAGS.get() {
                    if let Ok(mut f) = flags.lock() {
                        f.insert(hwnd.0 as isize, (id, false));
                    }
                }
                windows_map.insert(
                    id,
                    WinSlot {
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
                    },
                );
            }
        }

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
            for upd in updates {
                if let Some(slot) = windows_map.get_mut(&upd.id) {
                    if slot.edit_mode != upd.edit_mode {
                        slot.edit_mode = upd.edit_mode;
                        let mut ex = GetWindowLongPtrW(slot.hwnd, GWL_EXSTYLE);
                        if upd.edit_mode {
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
                                f.insert(slot.hwnd.0 as isize, (upd.id, upd.edit_mode));
                            }
                        }
                    }

                    if slot.exclude_capture != upd.exclude_from_capture {
                        let aff = if upd.exclude_from_capture { WDA_EXCLUDEFROMCAPTURE } else { WDA_NONE };
                        match SetWindowDisplayAffinity(slot.hwnd, aff) {
                            Ok(()) => slot.exclude_capture = upd.exclude_from_capture,
                            Err(err) if upd.id != OverlayId::BloodwebPreview => {
                                if let Ok(mut state) = last_error.lock() {
                                    *state = Some(format!("Не удалось изменить видимость в записи ({})", err.code()));
                                }
                            }
                            Err(_) => {}
                        }
                    }

                    // Sync real HWND coordinates after an Edit Mode drag so edge-clamping back
                    // to the pre-drag position is NEVER skipped as `unchanged`!
                    if let Some(actual_pos) = OVERLAY_ACTUAL_POS
                        .get()
                        .and_then(|m| m.lock().ok())
                        .and_then(|mut m| m.remove(&upd.id))
                    {
                        slot.x = actual_pos.0;
                        slot.y = actual_pos.1;
                    }

                    if !upd.visible {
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
                        if optical.record(upd.id, &[], 0, 0, false) {
                            optical_dirty = true;
                        }
                        continue;
                    }

                    // Prevent post-drag snap-back flicker: if the user just dragged this window and
                    // the engine hasn't consumed `moved` yet, honor the freshly dropped (x, y)!
                    let (eff_x, eff_y) = OVERLAY_MOVED_CB
                        .get()
                        .and_then(|m| m.lock().ok())
                        .and_then(|m| m.get(&upd.id).copied())
                        .unwrap_or((upd.x, upd.y));

                    if let Some(pm) = upd.pixmap {
                        let nw = pm.width() as i32;
                        let nh = pm.height() as i32;
                        let pixels_same = slot
                            .cached_dib
                            .as_ref()
                            .is_some_and(|d| d.width() == nw && d.height() == nh)
                            && slot.last_pixmap.as_ref().is_some_and(|prev| {
                                Arc::ptr_eq(prev, &pm) || prev.data() == pm.data()
                            });
                        let unchanged = slot.visible
                            && pixels_same
                            && slot.x == eff_x
                            && slot.y == eff_y
                            && slot.w == nw
                            && slot.h == nh
                            && slot.last_opacity == upd.opacity;
                        if !unchanged {
                            if slot.visible && pixels_same && slot.last_opacity == upd.opacity {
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
                                upd.opacity,
                                !pixels_same,
                            ) {
                                if let Ok(mut state) = last_error.lock() {
                                    *state = Some(format!("Ошибка отрисовки оверлея ({})", err.code()));
                                }
                                continue;
                            }
                            slot.x = eff_x;
                            slot.y = eff_y;
                            slot.w = nw;
                            slot.h = nh;
                            slot.last_opacity = upd.opacity;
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
                        promoted_any = true;
                    }
                    // Record optical glass surfaces AFTER the layered window is actually drawn & shown,
                    // so the glass plane NEVER flashes on screen 1 frame before the overlay text/icons!
                    if optical.record(upd.id, &upd.surfaces, eff_x, eff_y, true) {
                        optical_dirty = true;
                    }
                }
            }

            let any_visible = windows_map.values().any(|s| s.visible);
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
            // ABOVE any of our visible overlays! Once verified steady with unchanged foreground,
            // relax the 256-window walk from 1.5s to 4.0s to eliminate periodic Win32 jitter in-match.
            let z_pulse_interval = if steady_z_clean {
                Duration::from_millis(4000)
            } else {
                Duration::from_millis(1500)
            };
            if any_visible && (fg_switched || last_z_pulse.elapsed() >= z_pulse_interval) {
                last_z_pulse = Instant::now();
                let visible_count = windows_map.values().filter(|s| s.visible).count();
                let plane_raw = optical.plane_hwnd();
                let plane_hwnd = HWND(plane_raw as *mut _);
                let cur_fg_is_ours = cur_fg.0.is_null()
                    || cur_fg == plane_hwnd
                    || windows_map.values().any(|s| s.hwnd == cur_fg);
                let plane_visible = plane_raw != 0 && IsWindowVisible(plane_hwnd).as_bool();
                if fg_switched && plane_raw != 0 {
                    // Always re-verify optical plane Z-order on focus switches (e.g. clicking into
                    // fullscreen DBD can elevate the game strictly between our overlays and the glass plane!).
                    optical_dirty = true;
                }
                let mut need_promote = false;
                for slot in windows_map.values() {
                    if slot.visible {
                        let lost_topmost = (GetWindowLongPtrW(slot.hwnd, GWL_EXSTYLE) as u32 & WS_EX_TOPMOST.0) == 0;
                        if lost_topmost || !IsWindowVisible(slot.hwnd).as_bool() {
                            need_promote = true;
                            break;
                        }
                    }
                }
                if !need_promote {
                    let mut seen_ours = 0usize;
                    if let Ok(mut cur) = GetTopWindow(None) {
                        for _ in 0..256 {
                            if windows_map.values().any(|s| s.visible && s.hwnd == cur) {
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

            let all_visible_excluded = windows_map
                .values()
                .filter(|slot| slot.visible)
                .all(|slot| slot.exclude_capture);
            optical.set_overlays_excluded_confirmed(all_visible_excluded);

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
        for slot in windows_map.values_mut() {
            slot.free_dib();
            let _ = DestroyWindow(slot.hwnd);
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
