use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicU8, Ordering};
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
    WDA_EXCLUDEFROMCAPTURE, WDA_NONE, WINDOWPOS, WM_DPICHANGED, WM_ENTERSIZEMOVE, WM_EXITSIZEMOVE,
    WM_LBUTTONDOWN, WM_MOVING, WM_NCHITTEST, WM_NCLBUTTONDOWN, WM_NCRBUTTONUP, WM_RBUTTONUP,
    WM_WINDOWPOSCHANGED, WM_WINDOWPOSCHANGING, WNDCLASSW, WS_EX_LAYERED, WS_EX_NOACTIVATE,
    WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_EX_TRANSPARENT, WS_POPUP,
};

use super::dcomp::{
    display_change_generation, is_display_or_dwm_reset_msg, note_display_changed,
    plan_monitor_canvas, take_display_changed, DirtyRect, LayerState, UnifiedDCompHost,
    GAMEPLAY_Z_ORDER,
};
use super::gpu::reapply_exclude_capture_if_active;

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
    EventTimers,
    SpinWheel,
    WinLoss,
    Scoreboard,
    Scrims,
    Tournament,
    Broadcast,
    EventCountdown,
    Ladder,
}

impl OverlayId {
    pub const ALL: [Self; 19] = [
        Self::Timer,
        Self::Map,
        Self::Ds,
        Self::TeammatePerks,
        Self::Streak,
        Self::Crosshair,
        Self::ChaseTimer,
        Self::HexTracker,
        Self::BloodwebPreview,
        Self::SwfParty,
        Self::EventTimers,
        Self::SpinWheel,
        Self::WinLoss,
        Self::Scoreboard,
        Self::Scrims,
        Self::Tournament,
        Self::Broadcast,
        Self::EventCountdown,
        Self::Ladder,
    ];

    /// OverlayTools v2.0 Wave 2 exclusive overlays (auto-hidden when `ui_theme != OverlayTools`).
    #[cfg(test)]
    #[inline]
    pub const fn is_overlay_tools_exclusive(self) -> bool {
        matches!(
            self,
            Self::EventTimers
                | Self::SpinWheel
                | Self::WinLoss
                | Self::Scoreboard
                | Self::Scrims
                | Self::Tournament
                | Self::Broadcast
                | Self::EventCountdown
                | Self::Ladder
        )
    }

    /// Human-readable Win32 window title shown in OBS Window Capture pickers.
    pub const fn window_title(self) -> &'static str {
        match self {
            Self::Timer => "DBDOverlaySuite - 1v1 Timer",
            Self::ChaseTimer => "DBDOverlaySuite - Pablo Chase Timer",
            Self::HexTracker => "DBDOverlaySuite - Hex Tracker",
            Self::Map => "DBDOverlaySuite - Map Callouts",
            Self::Ds => "DBDOverlaySuite - Decisive Strike",
            Self::TeammatePerks => "DBDOverlaySuite - Teammate Perks",
            Self::Streak => "DBDOverlaySuite - Winstreak",
            Self::Crosshair => "DBDOverlaySuite - Crosshair",
            Self::BloodwebPreview => "DBDOverlaySuite - Bloodweb Preview",
            Self::SwfParty => "DBDOverlaySuite - SWF Party",
            Self::EventTimers => "DBDOverlaySuite - Event Timers",
            Self::SpinWheel => "DBDOverlaySuite - Spin Wheel",
            Self::WinLoss => "DBDOverlaySuite - Win/Loss Counter",
            Self::Scoreboard => "DBDOverlaySuite - Scoreboard",
            Self::Scrims => "DBDOverlaySuite - Scrims",
            Self::Tournament => "DBDOverlaySuite - Tournament",
            Self::Broadcast => "DBDOverlaySuite - Broadcast Match",
            Self::EventCountdown => "DBDOverlaySuite - Event Countdown",
            Self::Ladder => "DBDOverlaySuite - DBDLeague Ladder",
        }
    }
}

fn obs_mode_to_u8(mode: crate::config::ObsCaptureMode) -> u8 {
    match mode {
        crate::config::ObsCaptureMode::Standard => 0,
        crate::config::ObsCaptureMode::WindowCapture => 1,
        crate::config::ObsCaptureMode::MaxVisibility => 2,
    }
}

fn obs_mode_from_u8(code: u8) -> crate::config::ObsCaptureMode {
    match code {
        1 => crate::config::ObsCaptureMode::WindowCapture,
        2 => crate::config::ObsCaptureMode::MaxVisibility,
        _ => crate::config::ObsCaptureMode::Standard,
    }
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
    snap_ctx: Arc<Mutex<(crate::config::UiLang, Option<super::snap::SnapRect>)>>,
    obs_mode: Arc<AtomicU8>,
    moved: Arc<Mutex<HashMap<OverlayId, (i32, i32)>>>,
    toggled: Arc<Mutex<Vec<OverlayId>>>,
    error: Arc<Mutex<Option<String>>>,
    wake: Option<Arc<OverlayWake>>,
    shutdown: Arc<AtomicBool>,
    worker: Option<thread::JoinHandle<()>>,
}

static OVERLAY_EDIT_FLAGS: OnceLock<Mutex<HashMap<isize, (OverlayId, bool)>>> = OnceLock::new();
static OVERLAY_MOVED_CB: OnceLock<Mutex<Option<Arc<Mutex<HashMap<OverlayId, (i32, i32)>>>>>> =
    OnceLock::new();
static OVERLAY_ACTUAL_POS: OnceLock<Mutex<HashMap<OverlayId, (i32, i32)>>> = OnceLock::new();
static OVERLAY_TOGGLED_CB: OnceLock<Mutex<Option<Arc<Mutex<Vec<OverlayId>>>>>> = OnceLock::new();

impl OverlayHost {
    pub fn spawn() -> Self {
        let pending = Arc::new(Mutex::new(HashMap::new()));
        let snap_ctx = Arc::new(Mutex::new((crate::config::UiLang::Ru, None)));
        let obs_mode = Arc::new(AtomicU8::new(0));
        let moved = Arc::new(Mutex::new(HashMap::new()));
        let toggled = Arc::new(Mutex::new(Vec::new()));
        if let Ok(mut cb) = OVERLAY_MOVED_CB.get_or_init(|| Mutex::new(None)).lock() {
            *cb = Some(moved.clone());
        }
        if let Ok(mut cb) = OVERLAY_TOGGLED_CB.get_or_init(|| Mutex::new(None)).lock() {
            *cb = Some(toggled.clone());
        }
        let pending_bg = pending.clone();
        let snap_ctx_bg = snap_ctx.clone();
        let error = Arc::new(Mutex::new(None));
        let error_bg = error.clone();
        let wake = OverlayWake::create().map(Arc::new);
        let wake_bg = wake.clone();
        let shutdown = Arc::new(AtomicBool::new(false));
        let shutdown_bg = shutdown.clone();

        let optical: Arc<crate::optical_host::OpticalHost> = Default::default();
        let optical_bg = optical.clone();

        let moved_bg = moved.clone();
        let toggled_bg = toggled.clone();
        let obs_mode_bg = obs_mode.clone();
        let worker = thread::spawn(move || {
            run_overlay_thread(
                pending_bg,
                snap_ctx_bg,
                obs_mode_bg,
                moved_bg,
                toggled_bg,
                error_bg,
                optical_bg,
                wake_bg,
                shutdown_bg,
            );
        });

        Self {
            pending,
            snap_ctx,
            obs_mode,
            moved,
            toggled,
            error,
            optical,
            wake,
            shutdown,
            worker: Some(worker),
        }
    }

    /// Monotonically incremented whenever Windows sends `WM_DISPLAYCHANGE` (resolution, DPI,
    /// or monitor topology change) so the engine can re-layout overlays & re-center Crosshair.
    pub fn display_change_generation(&self) -> u64 {
        display_change_generation()
    }

    /// Updates 3-way OBS capture compatibility mode (`Standard` DComp vs `WindowCapture` / `MaxVisibility`).
    pub fn set_obs_capture_mode(&self, mode: crate::config::ObsCaptureMode) {
        let next = obs_mode_to_u8(mode);
        if self.obs_mode.swap(next, Ordering::AcqRel) != next {
            if let Some(ref wake) = self.wake {
                wake.signal();
            }
        }
    }

    /// Updates language and active DBD game viewport for Edit-Mode / HUD-Editor smart guides.
    pub fn set_snap_context(
        &self,
        lang: crate::config::UiLang,
        game_viewport: Option<(i32, i32, i32, i32)>,
    ) {
        let vp = game_viewport.map(|(x, y, w, h)| super::snap::SnapRect::new(x, y, w, h));
        if let Ok(mut guard) = self.snap_ctx.lock() {
            *guard = (lang, vp);
        }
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

impl Drop for OverlayHost {
    fn drop(&mut self) {
        self.shutdown.store(true, Ordering::Release);
        if let Some(ref wake) = self.wake {
            wake.signal();
        }
        if let Some(handle) = self.worker.take() {
            let _ = handle.join();
        }
    }
}

/// Pure decision helper: determines whether `UnifiedDCompHost` must force a full-canvas clear
/// and redraw instead of incremental dirty-rect `Present1`.
/// Routine show/hide on the SAME monitor (e.g. Tab toggling Teammate Perks & DS, Hex appearing)
/// AND showing/hiding secondary-monitor overflow overlays (never hosted in `dcomp_ids`) MUST
/// return `false` so unaffected overlays are untouched and zero full-screen clears occur.
#[allow(clippy::too_many_arguments)]
pub(super) fn compute_dcomp_force_full(
    prev_using_unified: bool,
    display_changed: bool,
    prev_monitor: isize,
    next_monitor: isize,
    prev_dcomp: &[OverlayId],
    next_dcomp: &[OverlayId],
    prev_overflow: &[OverlayId],
    next_overflow: &[OverlayId],
) -> bool {
    let migrated_across_overflow = prev_overflow.iter().any(|id| next_dcomp.contains(id))
        || next_overflow.iter().any(|id| prev_dcomp.contains(id));
    !prev_using_unified
        || display_changed
        || next_monitor != prev_monitor
        || migrated_across_overflow
}

/// Filters tagged gameplay dirty rects down to overlays that are currently or were previously
/// hosted inside `UnifiedDCompHost` (`prev_dcomp_ids ∪ cur_dcomp_ids`), so overlays migrating out
/// of DComp still clear their old area while steady seam-straddling overflow overlays trigger zero
/// DComp dirty clears or `Present1` calls.
pub(super) fn filter_dcomp_changed_rects(
    changed: &[(OverlayId, DirtyRect)],
    prev_dcomp_ids: &[OverlayId],
    cur_dcomp_ids: &[OverlayId],
) -> Vec<DirtyRect> {
    changed
        .iter()
        .filter(|(id, _)| prev_dcomp_ids.contains(id) || cur_dcomp_ids.contains(id))
        .map(|&(_, rect)| rect)
        .collect()
}

/// Pure capture-exclusion confirmation invariant: returns `true` ONLY when at least one overlay
/// window is currently visible AND every single visible overlay window has confirmed
/// `WDA_EXCLUDEFROMCAPTURE` active. Returns `false` when no overlays are visible so a newly shown
/// overlay whose affinity fails on Win10 <2004 can never briefly see a stale `confirmed = true`!
pub(super) fn all_visible_overlays_excluded(
    dcomp_vis_and_excl: Option<(bool, bool)>,
    legacy_vis_and_excl: impl IntoIterator<Item = (bool, bool)>,
) -> bool {
    let mut any_visible = false;
    if let Some((vis, excl)) = dcomp_vis_and_excl {
        if vis {
            any_visible = true;
            if !excl {
                return false;
            }
        }
    }
    for (vis, excl) in legacy_vis_and_excl {
        if vis {
            any_visible = true;
            if !excl {
                return false;
            }
        }
    }
    any_visible
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct ZOrderDecision {
    pub(super) need_promote: bool,
    pub(super) optical_dirty: bool,
}

/// Pure top-to-bottom Z-order walk classifier: verifies all visible overlay HWNDs sit above both
/// the optical Liquid Glass plane and the foreground game window, and detects when a fullscreen
/// game slips strictly between our overlays and the optical glass plane.
pub(super) fn decide_z_order_from_walk(
    active_hwnds: &[isize],
    plane_hwnd: isize,
    plane_visible: bool,
    cur_fg: isize,
    cur_fg_is_ours: bool,
    top_to_bottom: impl IntoIterator<Item = isize>,
) -> ZOrderDecision {
    let visible_count = active_hwnds.len();
    if visible_count == 0 {
        return ZOrderDecision {
            need_promote: false,
            optical_dirty: false,
        };
    }
    let mut seen_ours = 0usize;
    let mut need_promote = false;
    let mut optical_dirty = false;
    for cur in top_to_bottom {
        if active_hwnds.contains(&cur) {
            seen_ours += 1;
            if seen_ours >= visible_count && (!plane_visible || cur_fg_is_ours) {
                break;
            }
        } else if plane_hwnd != 0 && cur == plane_hwnd {
            if seen_ours < visible_count {
                // Optical glass plane slipped ABOVE at least one visible overlay!
                need_promote = true;
            }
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
    }
    if !need_promote && seen_ours < visible_count {
        // At least one visible overlay was not found within the top walk window (e.g. buried
        // beneath topmost shell/overlay windows) -> promote overlays back to the top!
        need_promote = true;
    }
    ZOrderDecision {
        need_promote,
        optical_dirty,
    }
}

struct WinSlot {
    hwnd: HWND,
    visible: bool,
    edit_mode: bool,
    exclude_capture: bool,
    max_obs_visibility: bool,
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
            let title_w: Vec<u16> = id
                .window_title()
                .encode_utf16()
                .chain(std::iter::once(0))
                .collect();
            let hwnd = CreateWindowExW(
                ex,
                PCWSTR(class_name.as_ptr()),
                PCWSTR(title_w.as_ptr()),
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
            super::snap::register_slot_hwnd(id, hwnd, false);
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
                max_obs_visibility: false,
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

pub(super) fn compute_legacy_ex_style(base_ex: isize, edit_mode: bool, want_max_vis: bool) -> isize {
    let mut ex = base_ex;
    if edit_mode {
        ex &= !(WS_EX_TRANSPARENT.0 as isize);
    } else {
        ex |= WS_EX_TRANSPARENT.0 as isize;
    }
    if want_max_vis {
        ex &= !(WS_EX_TOOLWINDOW.0 as isize);
    } else {
        ex |= WS_EX_TOOLWINDOW.0 as isize;
    }
    ex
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
    max_obs_visibility: bool,
    pixmap: Option<Arc<Pixmap>>,
    surfaces: &[crate::glass_scene::Surface],
    last_error: &Arc<Mutex<Option<String>>>,
    optical: &crate::optical_host::OpticalHost,
    optical_dirty: &mut bool,
    promoted_any: &mut bool,
) {
    let want_max_vis = max_obs_visibility && id != OverlayId::BloodwebPreview;
    let max_vis_changed = slot.max_obs_visibility != want_max_vis;
    if slot.edit_mode != edit_mode || max_vis_changed {
        // Windows Shell & OBS Window Capture only refresh `WS_EX_TOOLWINDOW` visibility
        // reliably when the window is hidden before changing GWL_EXSTYLE and re-shown after.
        if max_vis_changed && slot.visible {
            let _ = ShowWindow(slot.hwnd, SW_HIDE);
            slot.visible = false;
        }
        slot.edit_mode = edit_mode;
        slot.max_obs_visibility = want_max_vis;
        let ex = compute_legacy_ex_style(
            GetWindowLongPtrW(slot.hwnd, GWL_EXSTYLE),
            edit_mode,
            want_max_vis,
        );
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
        super::snap::register_slot_hwnd(id, slot.hwnd, edit_mode);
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
        // Re-apply WDA_EXCLUDEFROMCAPTURE after hidden->visible ShowWindow so Win10 2004-22H2
        // never silently drops exclusion on restored layered windows (e.g. Edit Mode / overflow).
        if !reapply_exclude_capture_if_active(slot.hwnd, &mut slot.exclude_capture)
            && optical.set_overlays_excluded_confirmed(false)
        {
            *optical_dirty = true;
        }
        slot.visible = true;
        *promoted_any = true;
    }
    // Confirm unexcluded state BEFORE publishing optical shapes so OpticalHost never sees
    // shapes > 0 with a stale `overlays_excluded_confirmed == true` on Win10 <2004 or overflow!
    if !slot.exclude_capture && optical.set_overlays_excluded_confirmed(false) {
        *optical_dirty = true;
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
                if let Some(toggled) = OVERLAY_TOGGLED_CB
                    .get()
                    .and_then(|m| m.lock().ok())
                    .and_then(|g| g.clone())
                {
                    if let Ok(mut list) = toggled.lock() {
                        list.push(id);
                    }
                }
                return LRESULT(0);
            }
            DefWindowProcW(hwnd, msg, wparam, lparam)
        }
        m if is_display_or_dwm_reset_msg(m) => {
            note_display_changed();
            DefWindowProcW(hwnd, msg, wparam, lparam)
        }
        WM_DPICHANGED => {
            // All overlay positions and pixmaps are computed directly in physical desktop pixels
            // under Per-Monitor V2; ignore OS DPI auto-resize/reposition suggestions when moving
            // across heterogeneous-DPI monitors so crosshairs stay pixel-exact.
            LRESULT(0)
        }
        WM_ENTERSIZEMOVE => {
            let editable = OVERLAY_EDIT_FLAGS
                .get()
                .and_then(|m| m.lock().ok())
                .and_then(|m| m.get(&(hwnd.0 as isize)).map(|x| x.1))
                .unwrap_or(false);
            if editable {
                super::snap::on_enter_size_move(hwnd);
            }
            LRESULT(0)
        }
        WM_MOVING => {
            let editable = OVERLAY_EDIT_FLAGS
                .get()
                .and_then(|m| m.lock().ok())
                .and_then(|m| m.get(&(hwnd.0 as isize)).map(|x| x.1))
                .unwrap_or(false);
            if editable && lparam.0 != 0 {
                let rc = &mut *(lparam.0 as *mut windows::Win32::Foundation::RECT);
                super::snap::on_moving(hwnd, rc);
                crate::glass_scene::signal_optical_wake();
                return LRESULT(1);
            }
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
            super::snap::on_exit_size_move(hwnd);
            let mut rc = windows::Win32::Foundation::RECT::default();
            if windows::Win32::UI::WindowsAndMessaging::GetWindowRect(hwnd, &mut rc).is_ok() {
                if let Some(id) = OVERLAY_EDIT_FLAGS
                    .get()
                    .and_then(|m| m.lock().ok())
                    .and_then(|m| m.get(&(hwnd.0 as isize)).map(|x| x.0))
                {
                    if let Some(moved_map) = OVERLAY_MOVED_CB
                        .get()
                        .and_then(|m| m.lock().ok())
                        .and_then(|g| g.clone())
                    {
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

#[allow(clippy::too_many_arguments)]
fn run_overlay_thread(
    pending: Arc<Mutex<HashMap<OverlayId, OverlayUpdate>>>,
    snap_ctx: Arc<Mutex<(crate::config::UiLang, Option<super::snap::SnapRect>)>>,
    obs_mode_atomic: Arc<AtomicU8>,
    moved_cb: Arc<Mutex<HashMap<OverlayId, (i32, i32)>>>,
    toggled_cb: Arc<Mutex<Vec<OverlayId>>>,
    last_error: Arc<Mutex<Option<String>>>,
    optical: Arc<crate::optical_host::OpticalHost>,
    wake: Option<Arc<OverlayWake>>,
    shutdown: Arc<AtomicBool>,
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

        let all_ids = OverlayId::ALL;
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
        let mut prev_obs_mode = obs_mode_from_u8(obs_mode_atomic.load(Ordering::Acquire));
        let mut dcomp_retry_after: Option<Instant> = None;
        let mut dcomp_retry_backoff_ms: u64 = 1000;

        let mut last_z_pulse = Instant::now();
        let mut steady_z_clean = false;
        let mut last_fg = HWND::default();
        let mut msg = MSG::default();

        loop {
            if shutdown.load(Ordering::Acquire) {
                break;
            }
            while PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE).as_bool() {
                let _ = TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
            // Modal Win32 drag loops execute entirely inside DispatchMessageW; once we return here,
            // no drag can be active, so clear any orphaned guide window (e.g. aborted drag without WM_EXITSIZEMOVE).
            super::snap::hide_guides_if_idle();

            let updates: Vec<OverlayUpdate> = {
                if let Ok(mut map) = pending.lock() {
                    map.drain().map(|(_, v)| v).collect()
                } else {
                    Vec::new()
                }
            };

            let mut promoted_any = false;
            let mut optical_dirty = false;
            let mut dcomp_changed_rects: Vec<(OverlayId, DirtyRect)> = Vec::new();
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
                    .and_then(|g| g.clone())
                    .and_then(|m| m.lock().ok().and_then(|mm| mm.get(&upd.id).copied()))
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
                                false,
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
                            dcomp_changed_rects.push((upd.id, r));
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
                            dcomp_changed_rects.push((upd.id, r));
                        }
                        entry.visible = true;
                        entry.x = eff_x;
                        entry.y = eff_y;
                        entry.w = nw;
                        entry.h = nh;
                        entry.opacity = upd.opacity;
                        entry.pixmap = next_pm;
                        if let Some(r) = entry.screen_rect() {
                            dcomp_changed_rects.push((upd.id, r));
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
            if let Ok(guard) = snap_ctx.lock() {
                super::snap::update_snap_context(super::snap::SnapContext {
                    lang: guard.0,
                    game_viewport: guard.1,
                    exclude_from_capture: gameplay_excl,
                });
            }
            if !any_gameplay_edit {
                super::snap::hide_guides_if_idle();
            }
            let display_changed = take_display_changed();
            if display_changed {
                plan_dirty = true;
                if let Some(ref mut u) = unified_dcomp {
                    u.invalidate_monitor_cache();
                }
                // Live DWM restarts (`WM_DWMCOMPOSITIONCHANGED`) can drop WDA_EXCLUDEFROMCAPTURE
                // on visible overflow, BloodwebPreview, Edit Mode, and fallback layered windows too.
                for slot in windows_map.values_mut() {
                    if slot.visible {
                        reapply_exclude_capture_if_active(slot.hwnd, &mut slot.exclude_capture);
                    }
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
            let cur_obs_mode = obs_mode_from_u8(obs_mode_atomic.load(Ordering::Acquire));
            let obs_mode_changed = cur_obs_mode != prev_obs_mode;
            prev_obs_mode = cur_obs_mode;
            let force_legacy_for_obs = cur_obs_mode != crate::config::ObsCaptureMode::Standard;
            let max_obs_vis = cur_obs_mode == crate::config::ObsCaptureMode::MaxVisibility;

            let mut use_unified_now = !any_gameplay_edit && !force_legacy_for_obs && unified_dcomp.is_some();
            let mut occluded_recovered = false;
            if use_unified_now {
                if let Some(ref mut u) = unified_dcomp {
                    if u.is_occluded() {
                        match u.probe_occlusion_cleared() {
                            Ok(true) | Err(_) => occluded_recovered = true,
                            Ok(false) => {}
                        }
                    }
                }
            }

            if use_unified_now
                && (!updated_gameplay_ids.is_empty()
                    || !prev_using_unified
                    || display_changed
                    || occluded_recovered)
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
                    // Routine overlay show/hide on the SAME monitor (e.g. Tab toggling Teammate
                    // Perks & DS, Hex appearing/clearing) updates strictly via dirty-rect Present1
                    // using `dcomp_changed_rects` + `prev_frame_dirty` — NEVER force a full-screen
                    // clear + re-upload of every unaffected overlay!
                    let mut force_full = compute_dcomp_force_full(
                        prev_using_unified,
                        display_changed || occluded_recovered,
                        prev_dcomp_monitor,
                        plan.monitor.0 as isize,
                        &prev_dcomp_ids,
                        &plan.dcomp_ids,
                        &prev_overflow_ids,
                        &plan.overflow_ids,
                    );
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
                        let filtered_dcomp_rects = filter_dcomp_changed_rects(
                            &dcomp_changed_rects,
                            &prev_dcomp_ids,
                            &plan.dcomp_ids,
                        );
                        u.sync_and_present(
                            &layers,
                            plan.rect,
                            &plan.dcomp_ids,
                            &filtered_dcomp_rects,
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
                                            max_obs_vis,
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
                        // Confirm capture-exclusion state BEFORE publishing optical shapes so
                        // OpticalHost never sees shapes > 0 with a stale confirmed = true!
                        let confirmed_now = all_visible_overlays_excluded(
                            unified_dcomp.as_ref().map(|u| (u.is_visible(), u.is_excluded())),
                            windows_map.values().map(|s| (s.visible, s.exclude_capture)),
                        );
                        if optical.set_overlays_excluded_confirmed(confirmed_now) {
                            optical_dirty = true;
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

            if !use_unified_now && (!updated_gameplay_ids.is_empty() || prev_using_unified || obs_mode_changed) {
                let ids_to_sync: Vec<OverlayId> = if prev_using_unified || obs_mode_changed {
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
                                    max_obs_vis,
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
                    let active_raw: Vec<isize> = active_hwnds.iter().map(|h| h.0 as isize).collect();
                    let top_to_bottom = std::iter::successors(
                        GetTopWindow(None).ok(),
                        |&cur| GetWindow(cur, GW_HWNDNEXT).ok(),
                    )
                    .take(256)
                    .map(|h| h.0 as isize);
                    let decision = decide_z_order_from_walk(
                        &active_raw,
                        plane_raw,
                        plane_visible,
                        cur_fg.0 as isize,
                        cur_fg_is_ours,
                        top_to_bottom,
                    );
                    need_promote = decision.need_promote;
                    optical_dirty |= decision.optical_dirty;
                }
                if need_promote {
                    if let Some(ref mut u) = unified_dcomp {
                        if u.reassert_topmost() {
                            promoted_any = true;
                        }
                    }
                    for id in all_ids {
                        if let Some(slot) = windows_map.get_mut(&id) {
                            if slot.visible {
                                let was_hidden = !IsWindowVisible(slot.hwnd).as_bool();
                                if was_hidden {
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
                                if was_hidden {
                                    reapply_exclude_capture_if_active(
                                        slot.hwnd,
                                        &mut slot.exclude_capture,
                                    );
                                }
                                promoted_any = true;
                            }
                        }
                    }
                }
                if !need_promote && !optical_dirty && !fg_switched {
                    steady_z_clean = true;
                }
            }

            let all_visible_excluded = all_visible_overlays_excluded(
                unified_dcomp.as_ref().map(|u| (u.is_visible(), u.is_excluded())),
                windows_map.values().map(|slot| (slot.visible, slot.exclude_capture)),
            );
            if optical.set_overlays_excluded_confirmed(all_visible_excluded) {
                optical_dirty = true;
            }

            if promoted_any || optical_dirty {
                optical.signal_z_sync();
            }

            if shutdown.load(Ordering::Acquire) {
                break;
            }

            let dcomp_occluded = unified_dcomp.as_ref().is_some_and(UnifiedDCompHost::is_occluded);
            if let Some(ref w) = wake {
                let handles = [w.0];
                let timeout_ms = if dcomp_occluded {
                    250
                } else if !any_visible {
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

        optical.register_unified_hwnd(0);
        drop(unified_dcomp);
        if let Some(flags) = OVERLAY_EDIT_FLAGS.get() {
            if let Ok(mut map) = flags.lock() {
                for slot in windows_map.values() {
                    map.remove(&(slot.hwnd.0 as isize));
                }
            }
        }
        if let Some(cb) = OVERLAY_MOVED_CB.get() {
            if let Ok(mut guard) = cb.lock() {
                if guard.as_ref().is_some_and(|cur| Arc::ptr_eq(cur, &moved_cb)) {
                    *guard = None;
                }
            }
        }
        if let Some(cb) = OVERLAY_TOGGLED_CB.get() {
            if let Ok(mut guard) = cb.lock() {
                if guard.as_ref().is_some_and(|cur| Arc::ptr_eq(cur, &toggled_cb)) {
                    *guard = None;
                }
            }
        }
        super::snap::destroy_guides_on_shutdown();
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn compute_dcomp_force_full_avoids_full_redraw_on_same_monitor_tab_toggle() {
        let dcomp_base = [OverlayId::Map, OverlayId::ChaseTimer];
        let dcomp_with_swf = [OverlayId::Map, OverlayId::ChaseTimer, OverlayId::SwfParty];

        // Same monitor, same overflow list (empty), steady unified DComp -> NEVER force_full!
        assert!(!compute_dcomp_force_full(
            true,
            false,
            100,
            100,
            &dcomp_base,
            &dcomp_base,
            &[],
            &[]
        ));

        // Returning from Edit Mode / legacy fallback -> must force_full
        assert!(compute_dcomp_force_full(
            false,
            false,
            100,
            100,
            &dcomp_base,
            &dcomp_base,
            &[],
            &[]
        ));
        // WM_DISPLAYCHANGE / WM_DWMCOMPOSITIONCHANGED -> must force_full
        assert!(compute_dcomp_force_full(
            true,
            true,
            100,
            100,
            &dcomp_base,
            &dcomp_base,
            &[],
            &[]
        ));
        // Primary monitor changed -> must force_full
        assert!(compute_dcomp_force_full(
            true,
            false,
            100,
            200,
            &dcomp_base,
            &dcomp_base,
            &[],
            &[]
        ));
        // Showing or hiding a pure Monitor-2 / seam overflow overlay (never in dcomp_ids) ->
        // MUST NOT force a full-screen DComp clear on Monitor 1!
        assert!(!compute_dcomp_force_full(
            true,
            false,
            100,
            100,
            &dcomp_base,
            &dcomp_base,
            &[],
            &[OverlayId::SwfParty]
        ));
        assert!(!compute_dcomp_force_full(
            true,
            false,
            100,
            100,
            &dcomp_base,
            &dcomp_base,
            &[OverlayId::SwfParty],
            &[]
        ));
        // Overlay genuinely migrating DComp -> overflow or overflow -> DComp -> must force_full!
        assert!(compute_dcomp_force_full(
            true,
            false,
            100,
            100,
            &dcomp_with_swf,
            &dcomp_base,
            &[],
            &[OverlayId::SwfParty]
        ));
        assert!(compute_dcomp_force_full(
            true,
            false,
            100,
            100,
            &dcomp_base,
            &dcomp_with_swf,
            &[OverlayId::SwfParty],
            &[]
        ));
    }

    #[test]
    fn filter_dcomp_changed_rects_skips_steady_overflow_and_preserves_migrations() {
        let r_seam = DirtyRect { x: 1860, y: 120, w: 200, h: 80 };
        let r_pablo = DirtyRect { x: 760, y: 24, w: 400, h: 96 };
        let r_perks = DirtyRect { x: 20, y: 490, w: 120, h: 240 };

        // 1. Steady seam-straddling overflow overlay (neither in prev_dcomp_ids nor cur_dcomp_ids)
        //    must produce ZERO dirty rects for UnifiedDCompHost!
        assert!(
            filter_dcomp_changed_rects(
                &[(OverlayId::SwfParty, r_seam)],
                &[OverlayId::ChaseTimer],
                &[OverlayId::ChaseTimer],
            )
            .is_empty()
        );

        // 2. Mixed batch (steady overflow + steady DComp) forwards ONLY the DComp overlay's rect.
        assert_eq!(
            filter_dcomp_changed_rects(
                &[
                    (OverlayId::SwfParty, r_seam),
                    (OverlayId::ChaseTimer, r_pablo),
                ],
                &[OverlayId::ChaseTimer],
                &[OverlayId::ChaseTimer],
            ),
            vec![r_pablo]
        );

        // 3. Overlay migrating OUT of DComp (into overflow or hidden) MUST keep its old rect
        //    so UnifiedDCompHost clears its previous pixels cleanly!
        assert_eq!(
            filter_dcomp_changed_rects(
                &[(OverlayId::TeammatePerks, r_perks)],
                &[OverlayId::ChaseTimer, OverlayId::TeammatePerks],
                &[OverlayId::ChaseTimer],
            ),
            vec![r_perks]
        );

        // 4. Overlay migrating INTO DComp (from overflow or newly shown) MUST keep its new rect!
        assert_eq!(
            filter_dcomp_changed_rects(
                &[(OverlayId::TeammatePerks, r_perks)],
                &[OverlayId::ChaseTimer],
                &[OverlayId::ChaseTimer, OverlayId::TeammatePerks],
            ),
            vec![r_perks]
        );
    }

    #[test]
    fn all_visible_overlays_excluded_never_vacuously_confirms_when_all_hidden() {
        // All hidden -> MUST be false (prevents 1-tick self-capture race on Win10 <2004!)
        assert!(!all_visible_overlays_excluded(None, []));
        assert!(!all_visible_overlays_excluded(Some((false, false)), [(false, false)]));
        assert!(!all_visible_overlays_excluded(Some((false, true)), [(false, true)]));

        // Visible DComp excluded + hidden non-excluded legacy slot -> confirmed true
        assert!(all_visible_overlays_excluded(Some((true, true)), [(false, false)]));
        // Visible DComp NOT excluded -> false
        assert!(!all_visible_overlays_excluded(Some((true, false)), [(false, true)]));
        // Visible DComp excluded + visible overflow NOT excluded -> false
        assert!(!all_visible_overlays_excluded(Some((true, true)), [(true, false)]));
        // Visible DComp excluded + visible overflow excluded -> true
        assert!(all_visible_overlays_excluded(Some((true, true)), [(true, true)]));
    }

    #[test]
    fn decide_z_order_from_walk_handles_topmost_game_and_optical_plane_slips() {
        let ov1 = 0x100isize;
        let ov2 = 0x101isize;
        let plane = 0x200isize;
        let game = 0x300isize;

        // Clean order: [ov1, plane, game] -> zero Z-order churn!
        assert_eq!(
            decide_z_order_from_walk(&[ov1], plane, true, game, false, [ov1, plane, game]),
            ZOrderDecision {
                need_promote: false,
                optical_dirty: false,
            }
        );

        // Fullscreen game slipped strictly between overlay and optical plane: [ov1, game, plane]
        // -> overlays stay untouched, wake optical plane Z-sync only!
        assert_eq!(
            decide_z_order_from_walk(&[ov1], plane, true, game, false, [ov1, game, plane]),
            ZOrderDecision {
                need_promote: false,
                optical_dirty: true,
            }
        );

        // Fullscreen game slipped ABOVE our overlay: [game, ov1, plane] -> must promote overlays!
        assert_eq!(
            decide_z_order_from_walk(&[ov1], plane, true, game, false, [game, ov1, plane]),
            ZOrderDecision {
                need_promote: true,
                optical_dirty: false,
            }
        );

        // Optical plane slipped ABOVE one of two visible overlays: [ov1, plane, ov2, game]
        // -> must promote overlays!
        assert_eq!(
            decide_z_order_from_walk(&[ov1, ov2], plane, true, game, false, [ov1, plane, ov2, game]),
            ZOrderDecision {
                need_promote: true,
                optical_dirty: false,
            }
        );

        // Own menu/overlay focused (`cur_fg_is_ours = true`): [ov1, plane] -> clean!
        assert_eq!(
            decide_z_order_from_walk(&[ov1], plane, true, 0x999, true, [ov1, plane]),
            ZOrderDecision {
                need_promote: false,
                optical_dirty: false,
            }
        );

        // Visible overlay fell below the walk limit (not seen in top-to-bottom walk at all)
        // -> MUST promote overlays instead of assuming Z-order is healthy!
        assert_eq!(
            decide_z_order_from_walk(&[ov1], plane, true, game, false, [0x901, 0x902]),
            ZOrderDecision {
                need_promote: true,
                optical_dirty: false,
            }
        );
    }

    #[test]
    fn overlay_host_spawns_accepts_batch_and_shuts_down_cleanly() {
        let host = OverlayHost::spawn();
        let before_gen = host.display_change_generation();
        let mut pm = Pixmap::new(32, 32).expect("pixmap");
        pm.fill(tiny_skia::Color::from_rgba8(20, 40, 80, 200));
        host.push_batch([
            OverlayUpdate {
                id: OverlayId::Timer,
                visible: true,
                x: 64,
                y: 64,
                opacity: 240,
                edit_mode: false,
                exclude_from_capture: false,
                pixmap: Some(Arc::new(pm)),
                surfaces: Vec::new(),
            },
            OverlayUpdate {
                id: OverlayId::TeammatePerks,
                visible: false,
                x: 0,
                y: 0,
                opacity: 255,
                edit_mode: false,
                exclude_from_capture: false,
                pixmap: None,
                surfaces: Vec::new(),
            },
        ]);
        std::thread::sleep(Duration::from_millis(60));
        assert_eq!(host.display_change_generation(), before_gen);
        drop(host);
    }

    #[test]
    fn obs_capture_mode_ex_style_and_live_mode_cycling_work_cleanly() {
        let base = (WS_EX_LAYERED | WS_EX_TRANSPARENT | WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE).0 as isize;
        let win_cap = compute_legacy_ex_style(base, false, false);
        assert_ne!(win_cap & (WS_EX_TRANSPARENT.0 as isize), 0);
        assert_ne!(win_cap & (WS_EX_TOOLWINDOW.0 as isize), 0);

        let max_vis = compute_legacy_ex_style(win_cap, false, true);
        assert_ne!(max_vis & (WS_EX_TRANSPARENT.0 as isize), 0);
        assert_eq!(
            max_vis & (WS_EX_TOOLWINDOW.0 as isize),
            0,
            "MaxVisibility must clear WS_EX_TOOLWINDOW"
        );

        let edit_max = compute_legacy_ex_style(max_vis, true, true);
        assert_eq!(edit_max & (WS_EX_TRANSPARENT.0 as isize), 0);
        assert_eq!(edit_max & (WS_EX_TOOLWINDOW.0 as isize), 0);

        let restored = compute_legacy_ex_style(edit_max, false, false);
        assert_ne!(restored & (WS_EX_TRANSPARENT.0 as isize), 0);
        assert_ne!(
            restored & (WS_EX_TOOLWINDOW.0 as isize),
            0,
            "leaving MaxVisibility must restore WS_EX_TOOLWINDOW"
        );

        // Exercise real Win32 OverlayHost across Standard -> WindowCapture -> MaxVisibility -> Standard
        // plus Edit Mode transitions with multiple overlays enabled, verifying zero errors/panics.
        let host = OverlayHost::spawn();
        let mut pm = Pixmap::new(48, 32).expect("pixmap");
        pm.fill(tiny_skia::Color::from_rgba8(24, 24, 32, 220));
        let pm = Arc::new(pm);

        let push_pair = |host: &OverlayHost, edit: bool| {
            host.push_batch([
                OverlayUpdate {
                    id: OverlayId::Timer,
                    visible: true,
                    x: 80,
                    y: 40,
                    opacity: 240,
                    edit_mode: edit,
                    exclude_from_capture: false,
                    pixmap: Some(Arc::clone(&pm)),
                    surfaces: Vec::new(),
                },
                OverlayUpdate {
                    id: OverlayId::Streak,
                    visible: true,
                    x: 200,
                    y: 40,
                    opacity: 240,
                    edit_mode: edit,
                    exclude_from_capture: false,
                    pixmap: Some(Arc::clone(&pm)),
                    surfaces: Vec::new(),
                },
            ]);
        };

        for (mode, edit) in [
            (crate::config::ObsCaptureMode::Standard, false),
            (crate::config::ObsCaptureMode::WindowCapture, false),
            (crate::config::ObsCaptureMode::MaxVisibility, false),
            (crate::config::ObsCaptureMode::MaxVisibility, true),
            (crate::config::ObsCaptureMode::WindowCapture, false),
            (crate::config::ObsCaptureMode::Standard, false),
        ] {
            host.set_obs_capture_mode(mode);
            push_pair(&host, edit);
            std::thread::sleep(Duration::from_millis(35));
        }
        assert_eq!(host.take_error(), None);
        drop(host);
    }
}
