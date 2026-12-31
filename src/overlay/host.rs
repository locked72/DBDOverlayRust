use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicIsize, AtomicU64, AtomicU8, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::thread;
use std::time::{Duration, Instant};

use tiny_skia::Pixmap;
use windows::core::PCWSTR;
use windows::Win32::Foundation::{
    CloseHandle, COLORREF, HANDLE, HINSTANCE, HWND, LPARAM, LRESULT, POINT, RECT, SIZE, WPARAM,
};
use windows::Win32::Graphics::Gdi::{AC_SRC_ALPHA, AC_SRC_OVER, BLENDFUNCTION};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Threading::{CreateEventW, SetEvent};
use windows::Win32::UI::Input::KeyboardAndMouse::ReleaseCapture;
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, GetForegroundWindow,
    GetTopWindow, GetWindow, GetWindowLongPtrW, GetWindowRect, IsWindow, IsWindowVisible,
    LoadCursorW, MsgWaitForMultipleObjectsEx, PeekMessageW, RegisterClassW, SendMessageW,
    SetWindowDisplayAffinity, SetWindowLongPtrW, SetWindowPos, ShowWindow, TranslateMessage,
    UpdateLayeredWindow, GWL_EXSTYLE, GW_HWNDNEXT, GW_HWNDPREV, HTCAPTION, HWND_TOPMOST, IDC_ARROW,
    MSG,
    MWMO_INPUTAVAILABLE, PM_REMOVE, QS_ALLINPUT, SWP_FRAMECHANGED, SWP_NOACTIVATE, SWP_NOMOVE,
    SWP_NOREDRAW, SWP_NOSIZE, SWP_NOZORDER, SWP_SHOWWINDOW, SW_HIDE, SW_SHOWNOACTIVATE, ULW_ALPHA,
    WDA_EXCLUDEFROMCAPTURE, WDA_NONE, WINDOWPOS, WM_DPICHANGED, WM_ENTERSIZEMOVE, WM_EXITSIZEMOVE,
    WM_LBUTTONDOWN, WM_MOVING, WM_NCHITTEST, WM_NCLBUTTONDOWN, WM_NCRBUTTONUP, WM_RBUTTONUP,
    WM_WINDOWPOSCHANGED, WM_WINDOWPOSCHANGING, WNDCLASSW, WS_EX_LAYERED, WS_EX_NOACTIVATE,
    WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_EX_TRANSPARENT, WS_POPUP,
};

use super::dcomp::{
    bump_display_change_generation, display_change_generation, is_display_or_dwm_reset_msg,
    live_monitor_rect, monitor_handle_for_rect, note_display_changed, plan_monitor_canvas,
    take_display_changed, DirtyRect, LayerState, UnifiedDCompHost, GAMEPLAY_Z_ORDER,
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
    DiagTest,
}

impl OverlayId {
    pub const ALL: [Self; 11] = [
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
        Self::DiagTest,
    ];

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
            Self::DiagTest => "DBDOverlaySuite - Diagnostics Test",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OverlayBackendKind {
    UnifiedDComp,
    LegacyLayeredObs,
    LegacyLayeredCompat,
    LegacyLayeredFallback,
    LegacyLayeredEdit,
}

impl OverlayBackendKind {
    pub fn label(self, lang: crate::config::UiLang) -> &'static str {
        match self {
            Self::UnifiedDComp => "DirectComposition (GPU)",
            Self::LegacyLayeredObs => lang.t("Layered (OBS)", "Layered (OBS)"),
            Self::LegacyLayeredCompat => lang.t("Layered (совместимость)", "Layered (Compat)"),
            Self::LegacyLayeredFallback => lang.t("Layered (авто-резерв)", "Layered (Auto-Fallback)"),
            Self::LegacyLayeredEdit => lang.t("Layered (режим правки)", "Layered (Edit Mode)"),
        }
    }

    pub fn code(self) -> &'static str {
        match self {
            Self::UnifiedDComp => "dcomp",
            Self::LegacyLayeredObs => "layered_obs",
            Self::LegacyLayeredCompat => "layered_compat",
            Self::LegacyLayeredFallback => "layered_fallback",
            Self::LegacyLayeredEdit => "layered_edit",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RepairKind {
    ZOrderReasserted,
    BoundsReconciled,
    MonitorCanvasUpdated,
    DCompVisualRebound,
    DCompRebuilt,
    DCompRecoveredAfterFallback,
    FellBackToLegacy,
    OcclusionRecovered,
    ManualRestart,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AutoRepairEvent {
    pub uptime_sec: u64,
    pub kind: RepairKind,
    pub detail_ru: String,
    pub detail_en: String,
}

#[derive(Debug, Clone)]
pub struct OverlayHostTelemetry {
    pub backend: OverlayBackendKind,
    pub compat_legacy_active: bool,
    pub dcomp_healthy: bool,
    pub dcomp_occluded: bool,
    pub occluded_for_ms: u64,
    pub last_present_hr: i32,
    pub visible_gameplay_count: usize,
    pub tp_layer_visible: bool,
    pub overflow_count: usize,
    pub canvas_rect: Option<(i32, i32, i32, i32)>,
    pub os_hwnd_visible: bool,
    pub os_hwnd_cloaked: bool,
    pub os_hwnd_topmost: bool,
    pub unhealthy_hwnd_count: usize,
    pub z_reassert_count: u64,
    pub dcomp_rebuild_count: u64,
    pub display_change_count: u64,
    pub recent_repairs: Vec<AutoRepairEvent>,
}

impl Default for OverlayHostTelemetry {
    fn default() -> Self {
        Self {
            backend: OverlayBackendKind::UnifiedDComp,
            compat_legacy_active: false,
            dcomp_healthy: true,
            dcomp_occluded: false,
            occluded_for_ms: 0,
            last_present_hr: 0,
            visible_gameplay_count: 0,
            tp_layer_visible: false,
            overflow_count: 0,
            canvas_rect: None,
            os_hwnd_visible: false,
            os_hwnd_cloaked: false,
            os_hwnd_topmost: false,
            unhealthy_hwnd_count: 0,
            z_reassert_count: 0,
            dcomp_rebuild_count: 0,
            display_change_count: 0,
            recent_repairs: Vec::new(),
        }
    }
}

const MAX_REPAIR_EVENTS: usize = 32;

fn push_repair_event(
    events: &mut Vec<AutoRepairEvent>,
    started_at: Instant,
    kind: RepairKind,
    detail_ru: impl Into<String>,
    detail_en: impl Into<String>,
) {
    let uptime_sec = started_at.elapsed().as_secs();
    let detail_ru = detail_ru.into();
    let detail_en = detail_en.into();
    if let Some(last) = events.last_mut() {
        if last.kind == kind && uptime_sec.saturating_sub(last.uptime_sec) <= 2 {
            last.uptime_sec = uptime_sec;
            last.detail_ru = detail_ru;
            last.detail_en = detail_en;
            return;
        }
    }
    if events.len() >= MAX_REPAIR_EVENTS {
        events.remove(0);
    }
    events.push(AutoRepairEvent {
        uptime_sec,
        kind,
        detail_ru,
        detail_en,
    });
}

/// Coalesced post-transition Z-order & bounds verification schedule (in ms from trigger).
/// Covers immediate t=0ms switch, DX12 fullscreen swapchain creation (120..800ms),
/// and late driver / Windows FSO settle (1.6s..3.0s).
pub(super) const TRANSITION_BURST_OFFSETS_MS: [u64; 6] = [0, 120, 350, 800, 1600, 3000];

#[derive(Debug, Default)]
pub(super) struct TransitionBurst {
    started_at: Option<Instant>,
    next_index: usize,
}

impl TransitionBurst {
    pub(super) fn arm(&mut self, now: Instant) {
        self.started_at = Some(now);
        self.next_index = 0;
    }

    pub(super) fn next_deadline(&self) -> Option<Instant> {
        let start = self.started_at?;
        let ms = *TRANSITION_BURST_OFFSETS_MS.get(self.next_index)?;
        Some(start + Duration::from_millis(ms))
    }

    pub(super) fn poll_due(&mut self, now: Instant) -> bool {
        let Some(deadline) = self.next_deadline() else {
            return false;
        };
        if now >= deadline {
            while let Some(d) = self.next_deadline() {
                if now >= d {
                    self.next_index += 1;
                } else {
                    break;
                }
            }
            if self.next_index >= TRANSITION_BURST_OFFSETS_MS.len() {
                self.started_at = None;
            }
            true
        } else {
            false
        }
    }

    pub(super) fn is_active(&self) -> bool {
        self.next_deadline().is_some()
    }
}

/// Bounded rate-limiter for recovering DWM-cloaked overlay HWNDs (e.g. after switching Windows
/// Virtual Desktops) so a persistently cloaked secure/lock desktop never causes a recreate loop.
#[derive(Debug, Default)]
pub(super) struct CloakRecoveryGuard {
    attempts: u8,
    last_attempt: Option<Instant>,
}

impl CloakRecoveryGuard {
    pub(super) fn reset(&mut self) {
        self.attempts = 0;
        self.last_attempt = None;
    }

    pub(super) fn try_consume(&mut self, now: Instant) -> Option<u8> {
        if self.attempts >= 3 {
            return None;
        }
        if self
            .last_attempt
            .is_some_and(|t| now.saturating_duration_since(t) < Duration::from_secs(3))
        {
            return None;
        }
        let attempt = self.attempts;
        self.attempts = self.attempts.saturating_add(1);
        self.last_attempt = Some(now);
        Some(attempt)
    }
}

pub(super) fn compute_next_wait_ms(
    now: Instant,
    any_visible: bool,
    dcomp_occluded: bool,
    steady_z_clean: bool,
    burst_deadline: Option<Instant>,
    dcomp_retry_after: Option<Instant>,
) -> u32 {
    let mut base_ms: u32 = if dcomp_occluded {
        250
    } else if !any_visible {
        2000
    } else if steady_z_clean {
        1000
    } else {
        300
    };
    for dl in [burst_deadline, dcomp_retry_after].into_iter().flatten() {
        let rem = dl.saturating_duration_since(now);
        let rem_ms = (rem.as_millis().min(u32::MAX as u128) as u32).max(1);
        base_ms = base_ms.min(rem_ms);
    }
    base_ms.clamp(1, 2000)
}

pub(super) fn next_dcomp_retry_backoff_ms(cur_ms: u64) -> u64 {
    match cur_ms {
        0..=5_000 => 15_000,
        5_001..=15_000 => 30_000,
        _ => 60_000,
    }
}

/// Pure retry-deadline gate: exposes `dcomp_retry_after` to `MsgWaitForMultipleObjectsEx` ONLY
/// when DComp recovery is actually eligible, preventing a 1ms busy-poll loop when expired while
/// in compatibility mode, Edit Mode, or OBS layered capture mode.
pub(super) fn effective_dcomp_retry_deadline(
    has_dcomp: bool,
    any_gameplay_edit: bool,
    compat_legacy: bool,
    force_legacy_for_obs: bool,
    dcomp_retry_after: Option<Instant>,
) -> Option<Instant> {
    if !has_dcomp && !any_gameplay_edit && !compat_legacy && !force_legacy_for_obs {
        dcomp_retry_after
    } else {
        None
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
    compat_legacy: Arc<AtomicBool>,
    force_recover_seq: Arc<AtomicU64>,
    tactical_hwnd: Arc<AtomicIsize>,
    game_ctx: Arc<Mutex<(Option<(i32, i32, i32, i32)>, bool, u64)>>,
    telemetry: Arc<Mutex<OverlayHostTelemetry>>,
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
        let compat_legacy = Arc::new(AtomicBool::new(false));
        let force_recover_seq = Arc::new(AtomicU64::new(0));
        let tactical_hwnd = Arc::new(AtomicIsize::new(0));
        let game_ctx = Arc::new(Mutex::new((None, false, 0u64)));
        let telemetry = Arc::new(Mutex::new(OverlayHostTelemetry::default()));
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
        let compat_legacy_bg = compat_legacy.clone();
        let force_recover_bg = force_recover_seq.clone();
        let tactical_hwnd_bg = tactical_hwnd.clone();
        let game_ctx_bg = game_ctx.clone();
        let telemetry_bg = telemetry.clone();
        let worker = thread::spawn(move || {
            run_overlay_thread(
                pending_bg,
                snap_ctx_bg,
                obs_mode_bg,
                compat_legacy_bg,
                force_recover_bg,
                tactical_hwnd_bg,
                game_ctx_bg,
                telemetry_bg,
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
            compat_legacy,
            force_recover_seq,
            tactical_hwnd,
            game_ctx,
            telemetry,
            moved,
            toggled,
            error,
            optical,
            wake,
            shutdown,
            worker: Some(worker),
        }
    }

    /// Monotonically incremented whenever Windows sends `WM_DISPLAYCHANGE` / `WM_DPICHANGED`
    /// so the engine can re-layout overlays & re-center Crosshair.
    pub fn display_change_generation(&self) -> u64 {
        display_change_generation()
    }

    /// Forces an immediate full overlay host recovery (rebuilds DComp or refreshes layered windows,
    /// clears retry backoff, invalidates cached monitor plan, and runs the post-transition Z-order burst).
    pub fn force_recover(&self) {
        self.force_recover_seq.fetch_add(1, Ordering::AcqRel);
        if let Some(ref wake) = self.wake {
            wake.signal();
        }
    }

    /// Session-local compatibility toggle forcing classic layered windows without touching `settings.json`.
    pub fn set_force_legacy_compat(&self, enabled: bool) {
        if self.compat_legacy.swap(enabled, Ordering::AcqRel) != enabled {
            if let Some(ref wake) = self.wake {
                wake.signal();
            }
        }
    }

    /// Publishes the interactive Tactical Map HWND so Z-order repair never classifies it as a
    /// foreign foreground app or promotes ordinary HUD layers above the tactical map's controls.
    pub fn set_tactical_hwnd(&self, hwnd: isize) {
        if self.tactical_hwnd.swap(hwnd, Ordering::AcqRel) != hwnd {
            if let Some(ref wake) = self.wake {
                wake.signal();
            }
        }
    }

    /// Notifies the overlay thread whenever DBD's client rect or foreground status changes so
    /// post-mode-switch / Alt-Tab Z-order verification bursts run immediately even when layers are static.
    pub fn set_game_context(&self, rect: Option<(i32, i32, i32, i32)>, dbd_fg: bool) {
        let mut changed = false;
        if let Ok(mut guard) = self.game_ctx.lock() {
            if guard.0 != rect || guard.1 != dbd_fg {
                guard.0 = rect;
                guard.1 = dbd_fg;
                guard.2 = guard.2.wrapping_add(1);
                changed = true;
            }
        }
        if changed {
            if let Some(ref wake) = self.wake {
                wake.signal();
            }
        }
    }

    /// Returns a privacy-safe live snapshot of compositor backend health, Z-order state, and recent auto-repairs.
    pub fn telemetry(&self) -> OverlayHostTelemetry {
        self.telemetry
            .lock()
            .map(|g| g.clone())
            .unwrap_or_default()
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

/// Returns `true` if any visible HUD overlay HWND sits strictly ABOVE `target_hwnd` (e.g. the
/// interactive tactical map) in the top-to-bottom Z-order walk.
pub(super) fn is_any_overlay_above_window(
    active_hwnds: &[isize],
    target_hwnd: isize,
    top_to_bottom: impl IntoIterator<Item = isize>,
) -> bool {
    if active_hwnds.is_empty() || target_hwnd == 0 {
        return false;
    }
    let mut saw_overlay = false;
    for cur in top_to_bottom {
        if cur == target_hwnd {
            return saw_overlay;
        }
        if active_hwnds.contains(&cur) {
            saw_overlay = true;
        }
    }
    false
}

const MAX_LEGACY_SLOT_RETRIES: u8 = 8;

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
    /// Set when `UpdateLayeredWindow` / `SetWindowPos` failed while attempting to display this slot.
    apply_failed: bool,
    /// Per-slot bounded consecutive retry count for failed layered displays.
    retry_attempts: u8,
    /// Per-slot scheduled retry deadline (never cleared or re-armed by unrelated slots' updates).
    retry_after: Option<Instant>,
    /// Per-slot bounded count of consecutive OS-drift reconciliations.
    drift_reconcile_attempts: u8,
}

fn record_legacy_slot_result(slot: &mut WinSlot, desired_visible: bool, ok: bool, now: Instant) {
    if !desired_visible || ok {
        slot.apply_failed = false;
        slot.retry_attempts = 0;
        slot.retry_after = None;
        return;
    }
    slot.apply_failed = true;
    let exp = slot.retry_attempts.min(3);
    slot.retry_attempts = slot.retry_attempts.saturating_add(1).min(MAX_LEGACY_SLOT_RETRIES);
    if slot.retry_attempts < MAX_LEGACY_SLOT_RETRIES {
        let delay_ms = (250u64 << exp).min(2000);
        slot.retry_after = Some(now + Duration::from_millis(delay_ms));
    } else {
        slot.retry_after = None;
    }
}

#[inline]
fn slot_retry_exhausted(slot: &WinSlot) -> bool {
    slot.apply_failed && slot.retry_attempts >= MAX_LEGACY_SLOT_RETRIES
}

#[inline]
fn reset_slot_retry(slot: &mut WinSlot) {
    slot.retry_attempts = 0;
    slot.retry_after = None;
    slot.drift_reconcile_attempts = 0;
}

fn record_ensure_slot_failure(
    failures: &mut HashMap<OverlayId, (u8, Option<Instant>)>,
    id: OverlayId,
    now: Instant,
) {
    let entry = failures.entry(id).or_insert((0, None));
    let exp = entry.0.min(3);
    entry.0 = entry.0.saturating_add(1).min(MAX_LEGACY_SLOT_RETRIES);
    if entry.0 < MAX_LEGACY_SLOT_RETRIES {
        let delay_ms = (250u64 << exp).min(2000);
        entry.1 = Some(now + Duration::from_millis(delay_ms));
    } else {
        entry.1 = None;
    }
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
                apply_failed: false,
                retry_attempts: 0,
                retry_after: None,
                drift_reconcile_attempts: 0,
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

unsafe fn legacy_slot_os_drifted(
    slot: &WinSlot,
    expected_x: i32,
    expected_y: i32,
    expected_w: i32,
    expected_h: i32,
) -> bool {
    if !IsWindowVisible(slot.hwnd).as_bool() {
        return true;
    }
    let mut rc = RECT::default();
    if GetWindowRect(slot.hwnd, &mut rc).is_err() {
        return true;
    }
    (rc.left, rc.top, rc.right - rc.left, rc.bottom - rc.top)
        != (expected_x, expected_y, expected_w, expected_h)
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
    force_refresh: bool,
    pixmap: Option<Arc<Pixmap>>,
    surfaces: &[crate::glass_scene::Surface],
    last_error: &Arc<Mutex<Option<String>>>,
    optical: &crate::optical_host::OpticalHost,
    optical_dirty: &mut bool,
    promoted_any: &mut bool,
) -> bool {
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
        return true;
    }

    let mut must_reassert = force_refresh;
    if let Some(pm) = pixmap {
        let nw = pm.width() as i32;
        let nh = pm.height() as i32;
        let os_drifted = slot.visible && legacy_slot_os_drifted(slot, slot.x, slot.y, slot.w, slot.h);
        let must_redraw_layered = force_refresh || os_drifted;
        must_reassert |= must_redraw_layered;
        let pixels_same = slot
            .cached_dib
            .as_ref()
            .is_some_and(|d| d.width() == nw && d.height() == nh)
            && slot
                .last_pixmap
                .as_ref()
                .is_some_and(|prev| Arc::ptr_eq(prev, &pm) || prev.data() == pm.data());
        let unchanged = slot.visible
            && !must_redraw_layered
            && pixels_same
            && slot.x == eff_x
            && slot.y == eff_y
            && slot.w == nw
            && slot.h == nh
            && slot.last_opacity == opacity;
        if !unchanged {
            if slot.visible && !must_redraw_layered && pixels_same && slot.last_opacity == opacity {
                // Position-only move: SetWindowPos avoids UpdateLayeredWindow overhead.
                if SetWindowPos(
                    slot.hwnd,
                    HWND::default(),
                    eff_x,
                    eff_y,
                    0,
                    0,
                    SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE,
                )
                .is_err()
                {
                    return false;
                }
            } else if let Err(err) = push_pixmap_to_layered_window(
                slot,
                &pm,
                eff_x,
                eff_y,
                opacity,
                !pixels_same || must_redraw_layered,
            ) {
                if let Ok(mut state) = last_error.lock() {
                    *state = Some(format!("Ошибка отрисовки оверлея ({})", err.code()));
                }
                return false;
            }
            slot.x = eff_x;
            slot.y = eff_y;
            slot.w = nw;
            slot.h = nh;
            slot.last_opacity = opacity;
            slot.last_pixmap = Some(pm);
        }
    }

    if !slot.visible || must_reassert {
        let _ = ShowWindow(slot.hwnd, SW_SHOWNOACTIVATE);
        let swp_ok = if must_reassert && slot.w > 0 && slot.h > 0 {
            SetWindowPos(
                slot.hwnd,
                HWND_TOPMOST,
                eff_x,
                eff_y,
                slot.w,
                slot.h,
                SWP_NOACTIVATE | SWP_SHOWWINDOW,
            )
            .is_ok()
        } else {
            SetWindowPos(
                slot.hwnd,
                HWND_TOPMOST,
                0,
                0,
                0,
                0,
                SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_SHOWWINDOW,
            )
            .is_ok()
        };
        if !swp_ok {
            return false;
        }
        // Re-apply WDA_EXCLUDEFROMCAPTURE after hidden->visible ShowWindow or forced refresh so
        // Win10 2004-22H2 never silently drops exclusion on restored layered windows.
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
    true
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
            // across heterogeneous-DPI monitors while triggering display reconciliation immediately.
            note_display_changed();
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
    compat_legacy_atomic: Arc<AtomicBool>,
    force_recover_atomic: Arc<AtomicU64>,
    tactical_hwnd_atomic: Arc<AtomicIsize>,
    game_ctx_mutex: Arc<Mutex<(Option<(i32, i32, i32, i32)>, bool, u64)>>,
    telemetry_out: Arc<Mutex<OverlayHostTelemetry>>,
    moved_cb: Arc<Mutex<HashMap<OverlayId, (i32, i32)>>>,
    toggled_cb: Arc<Mutex<Vec<OverlayId>>>,
    last_error: Arc<Mutex<Option<String>>>,
    optical: Arc<crate::optical_host::OpticalHost>,
    wake: Option<Arc<OverlayWake>>,
    shutdown: Arc<AtomicBool>,
) {
    unsafe {
        let host_started = Instant::now();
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
        let mut prev_compat_legacy = compat_legacy_atomic.load(Ordering::Acquire);
        let mut seen_recover_seq = force_recover_atomic.load(Ordering::Acquire);
        let mut seen_game_ctx_seq = 0u64;
        let mut last_game_rect: Option<(i32, i32, i32, i32)> = None;
        let mut game_is_fg = false;
        let mut dcomp_retry_after: Option<Instant> = None;
        let mut dcomp_retry_backoff_ms: u64 = 5_000;
        let mut ensure_slot_failures: HashMap<OverlayId, (u8, Option<Instant>)> = HashMap::new();
        let mut cloak_guard = CloakRecoveryGuard::default();
        let mut last_failure_hr: i32 = 0;
        let mut force_dcomp_escalation = false;
        let mut occluded_since: Option<Instant> = None;
        let mut transition_burst = TransitionBurst::default();
        let mut z_reassert_count = 0u64;
        let mut dcomp_rebuild_count = 0u64;
        let mut display_change_count = 0u64;
        let mut recent_repairs: Vec<AutoRepairEvent> = Vec::with_capacity(MAX_REPAIR_EVENTS);

        let mut last_z_pulse = Instant::now();
        let mut steady_z_clean = false;
        let mut prev_tac_topmost_visible = false;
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
            let mut changed_gameplay_ids: Vec<OverlayId> = Vec::new();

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
                    reset_slot_retry(slot);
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
                            let _ = apply_legacy_slot_update(
                                slot,
                                upd.id,
                                upd.visible,
                                eff_x,
                                eff_y,
                                upd.opacity,
                                upd.edit_mode,
                                upd.exclude_from_capture,
                                false,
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
                let style_changed =
                    entry.edit_mode != upd.edit_mode || entry.exclude_capture != upd.exclude_from_capture;
                entry.edit_mode = upd.edit_mode;
                entry.exclude_capture = upd.exclude_from_capture;
                let mut slot_state_changed = style_changed || actual_pos.is_some();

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
                        slot_state_changed = true;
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
                        slot_state_changed = true;
                    }
                    entry.surfaces = upd.surfaces;
                }
                if slot_state_changed {
                    changed_gameplay_ids.push(upd.id);
                    ensure_slot_failures.remove(&upd.id);
                    if let Some(slot) = windows_map.get_mut(&upd.id) {
                        reset_slot_retry(slot);
                    }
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
            let now_loop = Instant::now();
            let display_changed = take_display_changed();
            if display_changed {
                display_change_count = display_change_count.saturating_add(1);
                plan_dirty = true;
                cloak_guard.reset();
                transition_burst.arm(now_loop);
                if dcomp_retry_after.is_some() {
                    // Display topology / mode switch changed -> retry DirectComposition immediately!
                    dcomp_retry_after = Some(now_loop);
                    dcomp_retry_backoff_ms = 5_000;
                }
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

            let mut game_rect_changed = false;
            if let Ok(guard) = game_ctx_mutex.lock() {
                if guard.2 != seen_game_ctx_seq {
                    seen_game_ctx_seq = guard.2;
                    let rect_diff = guard.0 != last_game_rect;
                    let gained_fg = guard.1 && !game_is_fg;
                    last_game_rect = guard.0;
                    game_is_fg = guard.1;
                    if rect_diff {
                        game_rect_changed = true;
                        plan_dirty = true;
                        transition_burst.arm(now_loop);
                    } else if gained_fg {
                        transition_burst.arm(now_loop);
                    }
                }
            }

            let cur_obs_mode = obs_mode_from_u8(obs_mode_atomic.load(Ordering::Acquire));
            let obs_mode_changed = cur_obs_mode != prev_obs_mode;
            prev_obs_mode = cur_obs_mode;
            let force_legacy_for_obs = cur_obs_mode != crate::config::ObsCaptureMode::Standard;
            let max_obs_vis = cur_obs_mode == crate::config::ObsCaptureMode::MaxVisibility;

            let cur_compat_legacy = compat_legacy_atomic.load(Ordering::Acquire);
            let compat_mode_changed = cur_compat_legacy != prev_compat_legacy;
            prev_compat_legacy = cur_compat_legacy;

            let preferred_mon = last_game_rect
                .map(monitor_handle_for_rect)
                .filter(|&m| m != 0)
                .unwrap_or(prev_dcomp_monitor);

            let cur_recover_seq = force_recover_atomic.load(Ordering::Acquire);
            let manual_recover = cur_recover_seq != seen_recover_seq;
            if display_changed || game_rect_changed || obs_mode_changed || compat_mode_changed || manual_recover {
                ensure_slot_failures.clear();
                for slot in windows_map.values_mut() {
                    reset_slot_retry(slot);
                    if manual_recover {
                        slot.apply_failed = false;
                    }
                }
            }
            if manual_recover {
                seen_recover_seq = cur_recover_seq;
                plan_dirty = true;
                cached_plan = None;
                dcomp_retry_after = None;
                dcomp_retry_backoff_ms = 5_000;
                cloak_guard.reset();
                force_dcomp_escalation = false;
                transition_burst.arm(now_loop);
                if !cur_compat_legacy && !force_legacy_for_obs && !any_gameplay_edit {
                    let target_mon = plan_monitor_canvas(&layers, preferred_mon).map(|p| p.monitor);
                    unified_dcomp = None;
                    optical.register_unified_hwnd(0);
                    match UnifiedDCompHost::create_for_monitor(target_mon) {
                        Ok(u) => {
                            optical.register_unified_hwnd(u.hwnd().0 as isize);
                            unified_dcomp = Some(u);
                            last_failure_hr = 0;
                            dcomp_rebuild_count = dcomp_rebuild_count.saturating_add(1);
                            push_repair_event(
                                &mut recent_repairs,
                                host_started,
                                RepairKind::ManualRestart,
                                "Перезапуск оверлеев (DirectComposition) выполнен",
                                "Overlay compositor (DirectComposition) restarted",
                            );
                        }
                        Err(_) => {
                            dcomp_retry_after = Some(now_loop + Duration::from_millis(dcomp_retry_backoff_ms));
                            push_repair_event(
                                &mut recent_repairs,
                                host_started,
                                RepairKind::FellBackToLegacy,
                                "После перезапуска DirectComposition недоступен — активен режим слоёв",
                                "DirectComposition unavailable after restart — layered fallback active",
                            );
                        }
                    }
                } else {
                    push_repair_event(
                        &mut recent_repairs,
                        host_started,
                        RepairKind::ManualRestart,
                        "Перезапуск окон оверлеев выполнен",
                        "Layered overlay windows refreshed",
                    );
                }
            }

            // Whenever returning to a DComp-eligible mode with a missing DComp host (including
            // after a manual restart in compat mode!), schedule immediate recreation.
            let dcomp_retry_eligible = unified_dcomp.is_none()
                && !any_gameplay_edit
                && !cur_compat_legacy
                && !force_legacy_for_obs;
            if dcomp_retry_eligible && dcomp_retry_after.is_none() {
                dcomp_retry_after = Some(now_loop);
            }

            // Recover unified DirectComposition after a GPU TDR / driver reset instead of staying
            // permanently downgraded to separate legacy layered HWNDs for the rest of the session.
            if dcomp_retry_eligible && dcomp_retry_after.is_some_and(|at| now_loop >= at) {
                let target_mon = plan_monitor_canvas(&layers, preferred_mon).map(|p| p.monitor);
                match UnifiedDCompHost::create_for_monitor(target_mon) {
                    Ok(u) => {
                        optical.register_unified_hwnd(u.hwnd().0 as isize);
                        crate::log_step("Overlay host: DirectComposition recovered after fallback");
                        unified_dcomp = Some(u);
                        last_failure_hr = 0;
                        dcomp_retry_after = None;
                        dcomp_retry_backoff_ms = 5_000;
                        plan_dirty = true;
                        push_repair_event(
                            &mut recent_repairs,
                            host_started,
                            RepairKind::DCompRecoveredAfterFallback,
                            "DirectComposition автоматически восстановлен",
                            "DirectComposition automatically restored",
                        );
                    }
                    Err(_) => {
                        dcomp_retry_backoff_ms = next_dcomp_retry_backoff_ms(dcomp_retry_backoff_ms);
                        dcomp_retry_after = Some(now_loop + Duration::from_millis(dcomp_retry_backoff_ms));
                    }
                }
            }

            let mut use_unified_now = !any_gameplay_edit
                && !force_legacy_for_obs
                && !cur_compat_legacy
                && unified_dcomp.is_some();
            let mut occluded_recovered = false;
            let mut dcomp_device_unhealthy = std::mem::take(&mut force_dcomp_escalation);
            if use_unified_now {
                if let Some(ref mut u) = unified_dcomp {
                    if u.is_occluded() {
                        occluded_since.get_or_insert(now_loop);
                        match u.probe_occlusion_cleared() {
                            Ok(true) => {
                                occluded_recovered = true;
                                plan_dirty = true;
                                occluded_since = None;
                                transition_burst.arm(now_loop);
                                push_repair_event(
                                    &mut recent_repairs,
                                    host_started,
                                    RepairKind::OcclusionRecovered,
                                    "Восстановление оверлея после выхода из полноэкранного режима",
                                    "Recovered overlay after fullscreen/desktop occlusion",
                                );
                            }
                            Err(_) => {
                                last_failure_hr = u.last_present_hr();
                                dcomp_device_unhealthy = true;
                                plan_dirty = true;
                                occluded_since = None;
                            }
                            Ok(false) => {}
                        }
                    } else {
                        occluded_since = None;
                    }
                }
            } else {
                occluded_since = None;
            }

            // Detect silent OS monitor rect drift / monitor removal (e.g. 1920x1080 -> 1280x720
            // or unplugged monitor with missed WM_DISPLAYCHANGE) and actual HWND/DComp health!
            let mut monitor_rect_drifted = false;
            let mut os_reconcile_needed = false;
            if use_unified_now && prev_using_unified {
                if let Some(ref plan) = cached_plan {
                    match live_monitor_rect(plan.monitor) {
                        None => {
                            monitor_rect_drifted = true;
                            plan_dirty = true;
                            cached_plan = None;
                            bump_display_change_generation();
                            if let Some(ref mut u) = unified_dcomp {
                                u.invalidate_monitor_cache();
                            }
                            transition_burst.arm(now_loop);
                            push_repair_event(
                                &mut recent_repairs,
                                host_started,
                                RepairKind::MonitorCanvasUpdated,
                                "Монитор изменился или отключён — перестроение области оверлея",
                                "Display monitor invalidated — rebuilding overlay canvas",
                            );
                        }
                        Some(live_rect) if live_rect != plan.rect => {
                            let old_rect = plan.rect;
                            monitor_rect_drifted = true;
                            plan_dirty = true;
                            cached_plan = None;
                            bump_display_change_generation();
                            transition_burst.arm(now_loop);
                            push_repair_event(
                                &mut recent_repairs,
                                host_started,
                                RepairKind::MonitorCanvasUpdated,
                                format!(
                                    "Обновлена область экрана: {}×{} → {}×{}",
                                    old_rect.w, old_rect.h, live_rect.w, live_rect.h
                                ),
                                format!(
                                    "Display canvas updated: {}×{} → {}×{}",
                                    old_rect.w, old_rect.h, live_rect.w, live_rect.h
                                ),
                            );
                        }
                        Some(_) => {}
                    }
                    if let Some(ref u) = unified_dcomp {
                        if !u.check_device_valid() {
                            dcomp_device_unhealthy = true;
                        } else if let Some(ref p) = cached_plan {
                            if u.needs_os_reconcile(p.rect) {
                                os_reconcile_needed = true;
                            }
                        }
                    }
                }
            }
            // Collect strictly per-slot due retries so a ticking timer NEVER resets or triggers
            // retries for an unrelated failing static overlay!
            let mut due_retry_ids: Vec<OverlayId> = Vec::new();
            for (&id, slot) in windows_map.iter_mut() {
                if slot.apply_failed && slot.retry_after.is_some_and(|at| now_loop >= at) {
                    slot.retry_after = None;
                    due_retry_ids.push(id);
                }
            }
            for (&id, (_, at_opt)) in ensure_slot_failures.iter_mut() {
                if at_opt.is_some_and(|at| now_loop >= at) {
                    *at_opt = None;
                    if !due_retry_ids.contains(&id) {
                        due_retry_ids.push(id);
                    }
                }
            }

            // Detect DWM-cloaked overlay HWNDs (e.g. after switching Windows Virtual Desktops)
            // and apply bounded auto-recovery: first hide/re-show on active desktop, then recreate
            // fresh HWND on active desktop if still cloaked (rate-limited by `cloak_guard`).
            let dcomp_cloaked = use_unified_now
                && unified_dcomp.as_ref().is_some_and(UnifiedDCompHost::is_cloaked);
            let mut cloaked_legacy_ids: Vec<OverlayId> = Vec::new();
            for &id in &GAMEPLAY_Z_ORDER {
                if layers.get(&id).is_some_and(|l| l.screen_rect().is_some())
                    && windows_map
                        .get(&id)
                        .filter(|s| s.visible)
                        .is_some_and(|s| crate::capture::is_window_cloaked(s.hwnd))
                {
                    cloaked_legacy_ids.push(id);
                }
            }
            let mut recreated_cloaked_ids: Vec<OverlayId> = Vec::new();
            let any_hwnd_cloaked = dcomp_cloaked || !cloaked_legacy_ids.is_empty();
            if !any_hwnd_cloaked {
                cloak_guard.reset();
            } else if let Some(attempt) = cloak_guard.try_consume(now_loop) {
                let mut uncloaked_in_place = false;
                if dcomp_cloaked {
                    if attempt == 0 {
                        if let Some(ref mut u) = unified_dcomp {
                            if u.try_uncloak_in_place() {
                                uncloaked_in_place = true;
                                os_reconcile_needed = true;
                                transition_burst.arm(now_loop);
                            } else {
                                dcomp_device_unhealthy = true;
                                plan_dirty = true;
                            }
                        }
                    } else {
                        dcomp_device_unhealthy = true;
                        plan_dirty = true;
                    }
                }
                for id in cloaked_legacy_ids {
                    let mut still_cloaked = false;
                    if let Some(slot) = windows_map.get_mut(&id) {
                        if attempt == 0 {
                            let _ = ShowWindow(slot.hwnd, SW_HIDE);
                            let _ = ShowWindow(slot.hwnd, SW_SHOWNOACTIVATE);
                            let _ = SetWindowPos(
                                slot.hwnd,
                                HWND_TOPMOST,
                                slot.x,
                                slot.y,
                                slot.w,
                                slot.h,
                                SWP_NOACTIVATE | SWP_SHOWWINDOW,
                            );
                            reapply_exclude_capture_if_active(slot.hwnd, &mut slot.exclude_capture);
                            still_cloaked = crate::capture::is_window_cloaked(slot.hwnd);
                            if !still_cloaked {
                                uncloaked_in_place = true;
                                reset_slot_retry(slot);
                                recreated_cloaked_ids.push(id);
                            }
                        } else {
                            still_cloaked = true;
                        }
                    }
                    if still_cloaked {
                        if let Some(old) = windows_map.remove(&id) {
                            if let Some(flags) = OVERLAY_EDIT_FLAGS.get() {
                                if let Ok(mut map) = flags.lock() {
                                    map.remove(&(old.hwnd.0 as isize));
                                }
                            }
                            let _ = DestroyWindow(old.hwnd);
                            ensure_slot_failures.remove(&id);
                            recreated_cloaked_ids.push(id);
                            plan_dirty = true;
                        }
                    }
                }
                if uncloaked_in_place {
                    push_repair_event(
                        &mut recent_repairs,
                        host_started,
                        RepairKind::BoundsReconciled,
                        "Окно оверлея возвращено на активный рабочий стол",
                        "Restored cloaked overlay window onto active desktop",
                    );
                }
            }

            // Detect OS visibility or bounds drift per legacy slot while honoring the same retry
            // budget so persistent geometry drift can NEVER loop indefinitely once exhausted.
            let mut legacy_drifted_ids: Vec<OverlayId> = Vec::new();
            for &id in &GAMEPLAY_Z_ORDER {
                if layers.get(&id).is_some_and(|l| l.screen_rect().is_some()) {
                    if let Some(slot) = windows_map.get_mut(&id).filter(|s| s.visible) {
                        if legacy_slot_os_drifted(slot, slot.x, slot.y, slot.w, slot.h) {
                            if !slot_retry_exhausted(slot)
                                && slot.retry_after.is_none()
                                && slot.drift_reconcile_attempts < MAX_LEGACY_SLOT_RETRIES
                            {
                                slot.drift_reconcile_attempts =
                                    slot.drift_reconcile_attempts.saturating_add(1);
                                legacy_drifted_ids.push(id);
                            }
                        } else {
                            slot.drift_reconcile_attempts = 0;
                        }
                    }
                }
            }

            let force_legacy_global = manual_recover
                || display_changed
                || compat_mode_changed
                || obs_mode_changed
                || game_rect_changed;
            let legacy_targeted_needed = !due_retry_ids.is_empty()
                || !legacy_drifted_ids.is_empty()
                || !recreated_cloaked_ids.is_empty();

            let recovery_needed = display_changed
                || occluded_recovered
                || monitor_rect_drifted
                || os_reconcile_needed
                || dcomp_device_unhealthy
                || manual_recover
                || compat_mode_changed
                || game_rect_changed;

            if use_unified_now
                && (!updated_gameplay_ids.is_empty()
                    || !prev_using_unified
                    || recovery_needed
                    || legacy_targeted_needed)
            {
                let any_gameplay_visible = GAMEPLAY_Z_ORDER
                    .iter()
                    .any(|id| layers.get(id).is_some_and(|l| l.screen_rect().is_some()));
                if plan_dirty || !prev_using_unified || cached_plan.is_none() {
                    cached_plan = plan_monitor_canvas(&layers, preferred_mon);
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
                        display_changed
                            || occluded_recovered
                            || monitor_rect_drifted
                            || os_reconcile_needed
                            || manual_recover
                            || compat_mode_changed,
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
                                dcomp_device_unhealthy = false;
                                dcomp_retry_after = None;
                                dcomp_retry_backoff_ms = 5_000;
                                dcomp_rebuild_count = dcomp_rebuild_count.saturating_add(1);
                                force_full = true;
                            } else {
                                dcomp_retry_after = Some(now_loop + Duration::from_millis(dcomp_retry_backoff_ms));
                            }
                        }
                    }

                    if exclude_err_reported_for != Some(gameplay_excl) {
                        exclude_err_reported_for = None;
                    }
                    let sync_res = if dcomp_device_unhealthy {
                        Err(true)
                    } else if let Some(ref mut u) = unified_dcomp {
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
                            last_failure_hr = 0;
                            if os_reconcile_needed && unified_dcomp.as_ref().is_some_and(|u| !u.is_occluded()) {
                                push_repair_event(
                                    &mut recent_repairs,
                                    host_started,
                                    RepairKind::BoundsReconciled,
                                    "Восстановлены геометрия и видимость окна оверлея",
                                    "Reconciled overlay window bounds & visibility",
                                );
                            }
                            if became_visible || force_full {
                                promoted_any = true;
                                if became_visible {
                                    transition_burst.arm(now_loop);
                                }
                            }
                            true
                        }
                        Err(device_lost) => {
                            if let Some(ref u) = unified_dcomp {
                                let hr = u.last_present_hr();
                                if hr != 0 {
                                    last_failure_hr = hr;
                                }
                            }
                            // Graduated recovery: Level 3 visual rebind (when device is not lost)
                            // -> Level 4 full DComp rebuild -> Level 5 temporary Legacy fallback.
                            let mut rebound_ok = false;
                            if !device_lost {
                                if let Some(ref mut u) = unified_dcomp {
                                    if u.rebind_visual_tree() {
                                        if let Ok(became_visible) = u.sync_and_present(
                                            &layers,
                                            plan.rect,
                                            &plan.dcomp_ids,
                                            &[],
                                            true,
                                        ) {
                                            last_failure_hr = 0;
                                            if became_visible {
                                                promoted_any = true;
                                                transition_burst.arm(now_loop);
                                            }
                                            rebound_ok = true;
                                            push_repair_event(
                                                &mut recent_repairs,
                                                host_started,
                                                RepairKind::DCompVisualRebound,
                                                "Перепривязано DirectComposition-дерево оверлея",
                                                "Rebound DirectComposition visual tree",
                                            );
                                        }
                                    }
                                }
                            }
                            if rebound_ok {
                                true
                            } else {
                                crate::log_step(&format!(
                                    "Overlay host: DirectComposition present failed (device_lost={device_lost}, hr=0x{:08X}), rebuilding",
                                    last_failure_hr as u32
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
                                                last_failure_hr = 0;
                                                if became_visible {
                                                    promoted_any = true;
                                                    transition_burst.arm(now_loop);
                                                }
                                                dcomp_rebuild_count = dcomp_rebuild_count.saturating_add(1);
                                                unified_dcomp = Some(rebuilt);
                                                push_repair_event(
                                                    &mut recent_repairs,
                                                    host_started,
                                                    RepairKind::DCompRebuilt,
                                                    "Пересобран DirectComposition после сброса видеодрайвера/DWM",
                                                    "Rebuilt DirectComposition after driver/DWM reset",
                                                );
                                                true
                                            }
                                            Err(_) => {
                                                if rebuilt.last_present_hr() != 0 {
                                                    last_failure_hr = rebuilt.last_present_hr();
                                                }
                                                optical.register_unified_hwnd(0);
                                                dcomp_retry_after = Some(now_loop + Duration::from_millis(dcomp_retry_backoff_ms));
                                                push_repair_event(
                                                    &mut recent_repairs,
                                                    host_started,
                                                    RepairKind::FellBackToLegacy,
                                                    "Включён резервный режим слоёв (DirectComposition недоступен)",
                                                    "Switched to temporary layered fallback (DirectComposition failed)",
                                                );
                                                false
                                            }
                                        }
                                    }
                                    Err(_) => {
                                        dcomp_retry_after = Some(now_loop + Duration::from_millis(dcomp_retry_backoff_ms));
                                        push_repair_event(
                                            &mut recent_repairs,
                                            host_started,
                                            RepairKind::FellBackToLegacy,
                                            "Включён резервный режим слоёв (ошибка инициализации DirectComposition)",
                                            "Switched to temporary layered fallback (DirectComposition init failed)",
                                        );
                                        false
                                    }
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
                                let slot_changed = changed_gameplay_ids.contains(&id);
                                let slot_due = due_retry_ids.contains(&id);
                                let slot_drifted = legacy_drifted_ids.contains(&id);
                                let slot_recreated = recreated_cloaked_ids.contains(&id);
                                let slot_targeted = force_legacy_global
                                    || !prev_using_unified
                                    || !prev_overflow_ids.contains(&id)
                                    || slot_changed
                                    || slot_due
                                    || slot_drifted
                                    || slot_recreated;
                                if !slot_targeted {
                                    continue;
                                }
                                let allow_exhausted =
                                    force_legacy_global || slot_changed || !prev_using_unified;
                                if !allow_exhausted
                                    && (windows_map
                                        .get(&id)
                                        .is_some_and(slot_retry_exhausted)
                                        || ensure_slot_failures
                                            .get(&id)
                                            .is_some_and(|&(n, _)| n >= MAX_LEGACY_SLOT_RETRIES))
                                {
                                    continue;
                                }
                                if let Some(ls) = layers.get(&id) {
                                    if let Some(slot) = ensure_legacy_slot(
                                        &mut windows_map,
                                        id,
                                        &class_name,
                                        hinst,
                                        &optical,
                                    ) {
                                        ensure_slot_failures.remove(&id);
                                        let slot_force = force_legacy_global
                                            || slot_due
                                            || slot_drifted
                                            || slot_recreated
                                            || slot.apply_failed;
                                        let ok = apply_legacy_slot_update(
                                            slot,
                                            id,
                                            ls.visible,
                                            ls.x,
                                            ls.y,
                                            ls.opacity,
                                            ls.edit_mode,
                                            ls.exclude_capture,
                                            max_obs_vis,
                                            slot_force,
                                            ls.pixmap.clone(),
                                            &ls.surfaces,
                                            &last_error,
                                            &optical,
                                            &mut optical_dirty,
                                            &mut promoted_any,
                                        );
                                        record_legacy_slot_result(slot, ls.visible, ok, now_loop);
                                    } else if ls.visible {
                                        record_ensure_slot_failure(
                                            &mut ensure_slot_failures,
                                            id,
                                            now_loop,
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
                                slot.apply_failed = false;
                                reset_slot_retry(slot);
                                slot.free_dib();
                                slot.last_pixmap = None;
                            }
                            ensure_slot_failures.remove(&id);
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

            if !use_unified_now
                && (!updated_gameplay_ids.is_empty()
                    || prev_using_unified
                    || obs_mode_changed
                    || recovery_needed
                    || legacy_targeted_needed)
            {
                let full_legacy_sync =
                    prev_using_unified || force_legacy_global || recovery_needed;
                let ids_to_sync: Vec<OverlayId> = if full_legacy_sync {
                    GAMEPLAY_Z_ORDER.to_vec()
                } else {
                    let mut targeted = Vec::with_capacity(
                        updated_gameplay_ids.len()
                            + due_retry_ids.len()
                            + legacy_drifted_ids.len()
                            + recreated_cloaked_ids.len(),
                    );
                    for id in updated_gameplay_ids
                        .iter()
                        .chain(due_retry_ids.iter())
                        .chain(legacy_drifted_ids.iter())
                        .chain(recreated_cloaked_ids.iter())
                        .copied()
                    {
                        if !targeted.contains(&id) {
                            targeted.push(id);
                        }
                    }
                    targeted
                };
                let mut legacy_reconciled_any = false;
                for id in ids_to_sync {
                    let slot_changed = changed_gameplay_ids.contains(&id);
                    let slot_due = due_retry_ids.contains(&id);
                    let slot_drifted = legacy_drifted_ids.contains(&id);
                    let slot_recreated = recreated_cloaked_ids.contains(&id);
                    let allow_exhausted =
                        force_legacy_global || slot_changed || prev_using_unified;
                    if !allow_exhausted
                        && (windows_map.get(&id).is_some_and(slot_retry_exhausted)
                            || ensure_slot_failures
                                .get(&id)
                                .is_some_and(|&(n, _)| n >= MAX_LEGACY_SLOT_RETRIES))
                    {
                        continue;
                    }
                    if let Some(ls) = layers.get(&id) {
                        if ls.visible || windows_map.contains_key(&id) {
                            if let Some(slot) =
                                ensure_legacy_slot(&mut windows_map, id, &class_name, hinst, &optical)
                            {
                                ensure_slot_failures.remove(&id);
                                let was_failed = slot.apply_failed;
                                let slot_force = force_legacy_global
                                    || slot_due
                                    || slot_drifted
                                    || slot_recreated
                                    || was_failed;
                                let ok = apply_legacy_slot_update(
                                    slot,
                                    id,
                                    ls.visible,
                                    ls.x,
                                    ls.y,
                                    ls.opacity,
                                    ls.edit_mode,
                                    ls.exclude_capture,
                                    max_obs_vis,
                                    slot_force,
                                    ls.pixmap.clone(),
                                    &ls.surfaces,
                                    &last_error,
                                    &optical,
                                    &mut optical_dirty,
                                    &mut promoted_any,
                                );
                                record_legacy_slot_result(slot, ls.visible, ok, now_loop);
                                if ok && ls.visible && (slot_drifted || was_failed) {
                                    legacy_reconciled_any = true;
                                }
                            } else if ls.visible {
                                record_ensure_slot_failure(
                                    &mut ensure_slot_failures,
                                    id,
                                    now_loop,
                                );
                            }
                        } else if optical.record(id, &[], 0, 0, false) {
                            optical_dirty = true;
                        }
                    }
                }
                if legacy_reconciled_any {
                    push_repair_event(
                        &mut recent_repairs,
                        host_started,
                        RepairKind::BoundsReconciled,
                        "Восстановлены геометрия и видимость окон оверлея",
                        "Reconciled layered overlay window bounds & visibility",
                    );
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
            let tac_raw = tactical_hwnd_atomic.load(Ordering::Acquire);
            let tac_hwnd = HWND(tac_raw as *mut _);
            let tac_topmost_visible = tac_raw != 0
                && IsWindow(tac_hwnd).as_bool()
                && IsWindowVisible(tac_hwnd).as_bool()
                && (GetWindowLongPtrW(tac_hwnd, GWL_EXSTYLE) as u32 & WS_EX_TOPMOST.0) != 0;
            let tac_became_visible = tac_topmost_visible && !prev_tac_topmost_visible;
            prev_tac_topmost_visible = tac_topmost_visible;
            let cur_fg = GetForegroundWindow();
            let fg_switched = !cur_fg.0.is_null() && cur_fg != last_fg;
            if !cur_fg.0.is_null() {
                last_fg = cur_fg;
            }
            if fg_switched {
                cloak_guard.reset();
                transition_burst.arm(now_loop);
            }
            if fg_switched || tac_became_visible || promoted_any || !any_visible {
                steady_z_clean = false;
            }

            // Re-assert HWND_TOPMOST ONLY when an overlay genuinely lost WS_EX_TOPMOST / visibility,
            // or when the foreground app (e.g. ReShade/DX12 swapchain) or optical plane actually slipped
            // ABOVE any of our visible overlays! Uses coalesced transition bursts ([0, 120, 350, 800,
            // 1600, 3000] ms) after focus/resolution switches to catch DX12 fullscreen swapchain creation,
            // then drops to an O(1) steady check every 2.0s.
            let burst_due = transition_burst.poll_due(now_loop);
            let z_pulse_interval = if steady_z_clean {
                Duration::from_millis(2000)
            } else {
                Duration::from_millis(750)
            };
            let mut need_demote_below_tactical = false;
            if any_visible
                && (fg_switched
                    || tac_became_visible
                    || burst_due
                    || last_z_pulse.elapsed() >= z_pulse_interval)
            {
                last_z_pulse = now_loop;
                let plane_raw = optical.plane_hwnd();
                let plane_hwnd = HWND(plane_raw as *mut _);
                let cur_fg_is_ours = cur_fg.0.is_null()
                    || cur_fg == plane_hwnd
                    || (tac_raw != 0 && cur_fg == tac_hwnd)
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
                    let top_order: Vec<isize> = std::iter::successors(
                        GetTopWindow(None).ok(),
                        |&cur| GetWindow(cur, GW_HWNDNEXT).ok(),
                    )
                    .take(256)
                    .map(|h| h.0 as isize)
                    .collect();
                    let decision = decide_z_order_from_walk(
                        &active_raw,
                        plane_raw,
                        plane_visible,
                        cur_fg.0 as isize,
                        cur_fg_is_ours,
                        top_order.iter().copied(),
                    );
                    need_promote = decision.need_promote;
                    optical_dirty |= decision.optical_dirty;
                    if !need_promote && tac_topmost_visible {
                        need_demote_below_tactical = is_any_overlay_above_window(
                            &active_raw,
                            tac_raw,
                            top_order.iter().copied(),
                        ) || std::iter::successors(GetWindow(tac_hwnd, GW_HWNDPREV).ok(), |&cur| {
                            GetWindow(cur, GW_HWNDPREV).ok()
                        })
                        .take(64)
                        .any(|h| active_raw.contains(&(h.0 as isize)));
                    }
                }
                if need_promote {
                    z_reassert_count = z_reassert_count.saturating_add(1);
                    let mut promoted_on_z = false;
                    if let Some(ref mut u) = unified_dcomp {
                        match u.reassert_topmost() {
                            Ok(true) => {
                                promoted_any = true;
                                promoted_on_z = true;
                            }
                            Ok(false) => {}
                            Err(_) => {
                                last_failure_hr = u.last_present_hr();
                                force_dcomp_escalation = true;
                                transition_burst.arm(now_loop);
                            }
                        }
                    }
                    for id in all_ids {
                        if let Some(slot) = windows_map.get_mut(&id) {
                            if slot.visible {
                                let was_hidden = !IsWindowVisible(slot.hwnd).as_bool();
                                if was_hidden {
                                    let _ = ShowWindow(slot.hwnd, SW_SHOWNOACTIVATE);
                                }
                                match SetWindowPos(
                                    slot.hwnd,
                                    HWND_TOPMOST,
                                    0,
                                    0,
                                    0,
                                    0,
                                    SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_NOREDRAW,
                                ) {
                                    Ok(()) => {
                                        if was_hidden {
                                            reapply_exclude_capture_if_active(
                                                slot.hwnd,
                                                &mut slot.exclude_capture,
                                            );
                                        }
                                        promoted_any = true;
                                        promoted_on_z = true;
                                    }
                                    Err(err) => {
                                        last_failure_hr = err.code().0;
                                    }
                                }
                            }
                        }
                    }
                    if promoted_on_z {
                        push_repair_event(
                            &mut recent_repairs,
                            host_started,
                            RepairKind::ZOrderReasserted,
                            "Оверлей автоматически поднят поверх окна игры",
                            "Re-promoted overlay above game window",
                        );
                    }
                }
                if !need_promote
                    && !promoted_any
                    && !need_demote_below_tactical
                    && !optical_dirty
                    && !fg_switched
                    && !transition_burst.is_active()
                {
                    steady_z_clean = true;
                }
            }

            // Keep the interactive Tactical Map strictly above ordinary HUD layers whenever it is
            // visible & topmost, inserting ONLY our own thread's HUD HWNDs immediately below
            // `tac_hwnd` in their existing relative order (zero cross-thread SendMessage).
            if any_visible && tac_topmost_visible && (promoted_any || need_demote_below_tactical) {
                let mut insert_after = tac_hwnd;
                for &hud_hwnd in &active_hwnds {
                    if hud_hwnd != tac_hwnd {
                        let _ = SetWindowPos(
                            hud_hwnd,
                            insert_after,
                            0,
                            0,
                            0,
                            0,
                            SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_NOREDRAW,
                        );
                        insert_after = hud_hwnd;
                    }
                }
                optical_dirty = true;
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

            // Publish live privacy-safe compositor telemetry strictly for the ACTIVE backend
            // (never inspecting a retained hidden DComp HWND when OBS/compat/edit layered mode is active!).
            let visible_gameplay_count = GAMEPLAY_Z_ORDER
                .iter()
                .filter(|id| layers.get(id).is_some_and(|l| l.screen_rect().is_some()))
                .count();
            let tp_layer_visible = layers
                .get(&OverlayId::TeammatePerks)
                .is_some_and(|l| l.screen_rect().is_some());
            let backend = if any_gameplay_edit {
                OverlayBackendKind::LegacyLayeredEdit
            } else if cur_compat_legacy {
                OverlayBackendKind::LegacyLayeredCompat
            } else if force_legacy_for_obs {
                OverlayBackendKind::LegacyLayeredObs
            } else if use_unified_now && prev_using_unified {
                OverlayBackendKind::UnifiedDComp
            } else {
                OverlayBackendKind::LegacyLayeredFallback
            };
            let inspect_layered_slot = |hwnd: HWND| -> (bool, bool, bool) {
                let vis = IsWindowVisible(hwnd).as_bool();
                let cloaked = crate::capture::is_window_cloaked(hwnd);
                let top = (GetWindowLongPtrW(hwnd, GWL_EXSTYLE) as u32 & WS_EX_TOPMOST.0) != 0;
                (vis, cloaked, top)
            };
            let (
                dcomp_healthy,
                dcomp_occluded,
                last_present_hr,
                os_vis,
                os_cloaked,
                os_topmost,
                unhealthy_hwnd_count,
            ) = if backend == OverlayBackendKind::UnifiedDComp {
                if let Some(ref u) = unified_dcomp {
                    let mut unhealthy = 0usize;
                    let (mut all_vis, mut any_cloaked, mut all_top) = (true, false, true);
                    if !prev_dcomp_ids.is_empty() {
                        let (v, c, _) = u.actual_hwnd_state();
                        let tm = (GetWindowLongPtrW(u.hwnd(), GWL_EXSTYLE) as u32 & WS_EX_TOPMOST.0) != 0;
                        all_vis &= v;
                        any_cloaked |= c;
                        all_top &= tm;
                        if !v || c || !tm {
                            unhealthy += 1;
                        }
                    }
                    for &ov_id in &prev_overflow_ids {
                        if let Some(slot) = windows_map.get(&ov_id).filter(|s| s.visible) {
                            let (v, c, tm) = inspect_layered_slot(slot.hwnd);
                            all_vis &= v;
                            any_cloaked |= c;
                            all_top &= tm;
                            if !v || c || !tm {
                                unhealthy += 1;
                            }
                        } else {
                            all_vis = false;
                            all_top = false;
                            unhealthy += 1;
                        }
                    }
                    let hr = if u.last_present_hr() != 0 {
                        u.last_present_hr()
                    } else {
                        last_failure_hr
                    };
                    (
                        u.check_device_valid(),
                        u.is_occluded(),
                        hr,
                        if visible_gameplay_count == 0 { false } else { all_vis },
                        any_cloaked,
                        if visible_gameplay_count == 0 { false } else { all_top },
                        unhealthy,
                    )
                } else {
                    (false, false, last_failure_hr, false, false, false, visible_gameplay_count)
                }
            } else {
                let mut unhealthy = 0usize;
                let mut inspected = 0usize;
                let mut all_vis = true;
                let mut any_cloaked = false;
                let mut all_top = true;
                for id in GAMEPLAY_Z_ORDER {
                    if layers.get(&id).is_some_and(|l| l.screen_rect().is_some()) {
                        inspected += 1;
                        if let Some(slot) = windows_map.get(&id).filter(|s| s.visible) {
                            let (v, c, tm) = inspect_layered_slot(slot.hwnd);
                            all_vis &= v;
                            any_cloaked |= c;
                            all_top &= tm;
                            if !v || c || !tm {
                                unhealthy += 1;
                            }
                        } else {
                            all_vis = false;
                            all_top = false;
                            unhealthy += 1;
                        }
                    }
                }
                (
                    unified_dcomp.as_ref().is_some_and(UnifiedDCompHost::check_device_valid),
                    false,
                    last_failure_hr,
                    inspected > 0 && all_vis,
                    any_cloaked,
                    inspected > 0 && all_top,
                    unhealthy,
                )
            };
            let occluded_for_ms = if dcomp_occluded && game_is_fg {
                occluded_since
                    .map(|t| now_loop.saturating_duration_since(t).as_millis() as u64)
                    .unwrap_or(0)
            } else {
                0
            };
            if let Ok(mut out) = telemetry_out.lock() {
                *out = OverlayHostTelemetry {
                    backend,
                    compat_legacy_active: cur_compat_legacy,
                    dcomp_healthy,
                    dcomp_occluded,
                    occluded_for_ms,
                    last_present_hr,
                    visible_gameplay_count,
                    tp_layer_visible,
                    overflow_count: prev_overflow_ids.len(),
                    canvas_rect: cached_plan.as_ref().map(|p| (p.rect.x, p.rect.y, p.rect.w, p.rect.h)),
                    os_hwnd_visible: os_vis,
                    os_hwnd_cloaked: os_cloaked,
                    os_hwnd_topmost: os_topmost,
                    unhealthy_hwnd_count,
                    z_reassert_count,
                    dcomp_rebuild_count,
                    display_change_count,
                    recent_repairs: recent_repairs.clone(),
                };
            }

            if shutdown.load(Ordering::Acquire) {
                break;
            }

            if let Some(ref w) = wake {
                let handles = [w.0];
                let dcomp_deadline = effective_dcomp_retry_deadline(
                    unified_dcomp.is_some(),
                    any_gameplay_edit,
                    cur_compat_legacy,
                    force_legacy_for_obs,
                    dcomp_retry_after,
                );
                let legacy_retry_after = windows_map
                    .values()
                    .filter_map(|s| s.retry_after)
                    .chain(ensure_slot_failures.values().filter_map(|&(_, at)| at))
                    .min();
                let retry_deadline = match (dcomp_deadline, legacy_retry_after) {
                    (Some(a), Some(b)) => Some(a.min(b)),
                    (Some(a), None) => Some(a),
                    (None, Some(b)) => Some(b),
                    (None, None) => None,
                };
                let timeout_ms = compute_next_wait_ms(
                    Instant::now(),
                    any_visible,
                    dcomp_occluded,
                    steady_z_clean,
                    transition_burst.next_deadline(),
                    retry_deadline,
                );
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

        // Tactical Map HWND foreground (`cur_fg_is_ours = true`) above HUD overlays:
        // must NOT promote ordinary HUD overlays above the tactical map, and `is_any_overlay_above_window`
        // detects when a HUD overlay slipped above the tactical map!
        let tac = 0x400isize;
        assert_eq!(
            decide_z_order_from_walk(&[ov1, ov2], plane, true, tac, true, [tac, ov1, ov2, plane, game]),
            ZOrderDecision {
                need_promote: false,
                optical_dirty: false,
            }
        );
        assert!(
            !is_any_overlay_above_window(&[ov1, ov2], tac, [tac, ov1, ov2, plane, game]),
            "tactical map already above all HUD overlays"
        );
        assert!(
            is_any_overlay_above_window(&[ov1, ov2], tac, [ov1, tac, ov2, plane, game]),
            "HUD overlay above tactical map must be detected for demotion below tactical HWND"
        );
        assert!(
            !is_any_overlay_above_window(&[ov1], tac, [ov1, plane, game]),
            "missing/non-topmost target must not falsely request demotion"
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

    #[test]
    fn transition_burst_coalesces_steps_and_computes_exact_wait_deadlines() {
        let t0 = Instant::now();
        let mut burst = TransitionBurst::default();
        assert!(!burst.is_active());
        assert!(!burst.poll_due(t0));

        burst.arm(t0);
        assert!(burst.is_active());
        assert_eq!(burst.next_deadline(), Some(t0));
        assert!(burst.poll_due(t0)); // consumes t=0ms
        assert_eq!(burst.next_deadline(), Some(t0 + Duration::from_millis(120)));
        assert!(!burst.poll_due(t0 + Duration::from_millis(80)));

        // Coalesces 120ms and 350ms into a single wakeup if delayed to 400ms
        assert!(burst.poll_due(t0 + Duration::from_millis(400)));
        assert_eq!(burst.next_deadline(), Some(t0 + Duration::from_millis(800)));

        // Wait calculation respects earliest burst deadline
        let wait = compute_next_wait_ms(
            t0 + Duration::from_millis(750),
            true,
            false,
            true,
            burst.next_deadline(),
            None,
        );
        assert_eq!(wait, 50);

        // Final step clears active burst
        assert!(burst.poll_due(t0 + Duration::from_millis(3100)));
        assert!(!burst.is_active());
        assert_eq!(burst.next_deadline(), None);

        // Backoff progression: 5s -> 15s -> 30s -> 60s capped
        assert_eq!(next_dcomp_retry_backoff_ms(5_000), 15_000);
        assert_eq!(next_dcomp_retry_backoff_ms(15_000), 30_000);
        assert_eq!(next_dcomp_retry_backoff_ms(30_000), 60_000);
        assert_eq!(next_dcomp_retry_backoff_ms(60_000), 60_000);

        // H3: Expired retry deadline MUST NOT cause 1ms busy-polling while compat/edit/OBS is active!
        let past_dl = Some(t0 - Duration::from_secs(10));
        assert_eq!(effective_dcomp_retry_deadline(false, false, true, false, past_dl), None);
        assert_eq!(effective_dcomp_retry_deadline(false, true, false, false, past_dl), None);
        assert_eq!(effective_dcomp_retry_deadline(false, false, false, true, past_dl), None);
        assert_eq!(effective_dcomp_retry_deadline(true, false, false, false, past_dl), None);
        assert_eq!(effective_dcomp_retry_deadline(false, false, false, false, past_dl), past_dl);
        assert_eq!(
            compute_next_wait_ms(t0, true, false, true, None, effective_dcomp_retry_deadline(false, false, true, false, past_dl)),
            1000
        );
    }

    #[test]
    fn obs_mode_with_retained_dcomp_and_manual_restart_during_compat_report_healthy_telemetry() {
        let wait_until = |host: &OverlayHost, pred: &dyn Fn(&OverlayHostTelemetry) -> bool| -> OverlayHostTelemetry {
            let started = Instant::now();
            loop {
                let tel = host.telemetry();
                if pred(&tel) || started.elapsed() >= Duration::from_secs(3) {
                    return tel;
                }
                std::thread::sleep(Duration::from_millis(20));
            }
        };

        let host = OverlayHost::spawn();
        let pm = Arc::new(Pixmap::new(64, 32).expect("pixmap"));
        host.push(OverlayUpdate {
            id: OverlayId::DiagTest,
            visible: true,
            x: 120,
            y: 120,
            opacity: 255,
            edit_mode: false,
            exclude_from_capture: false,
            pixmap: Some(Arc::clone(&pm)),
            surfaces: Vec::new(),
        });
        let _ = wait_until(&host, &|t| t.visible_gameplay_count == 1);

        // M5: OBS WindowCapture mode hides DComp HWND — telemetry must inspect layered slot and report 0 unhealthy!
        host.set_obs_capture_mode(crate::config::ObsCaptureMode::WindowCapture);
        let obs_t = wait_until(&host, &|t| t.backend == OverlayBackendKind::LegacyLayeredObs && t.os_hwnd_visible);
        assert_eq!(obs_t.backend, OverlayBackendKind::LegacyLayeredObs);
        assert!(obs_t.os_hwnd_visible && obs_t.os_hwnd_topmost);
        assert_eq!(obs_t.unhealthy_hwnd_count, 0);

        // H4: Switch back to Standard, enable Compat, trigger manual restart, then disable Compat -> DComp active!
        host.set_obs_capture_mode(crate::config::ObsCaptureMode::Standard);
        host.set_force_legacy_compat(true);
        let _ = wait_until(&host, &|t| t.backend == OverlayBackendKind::LegacyLayeredCompat);
        host.force_recover();
        let _ = wait_until(&host, &|t| t.recent_repairs.iter().any(|e| e.kind == RepairKind::ManualRestart));
        host.set_force_legacy_compat(false);
        let recovered_t = wait_until(&host, &|t| !t.compat_legacy_active && t.backend == OverlayBackendKind::UnifiedDComp);
        assert_eq!(recovered_t.backend, OverlayBackendKind::UnifiedDComp);
        assert_eq!(recovered_t.unhealthy_hwnd_count, 0);
        drop(host);
    }

    #[test]
    fn overlay_host_compat_mode_and_force_recover_update_telemetry_cleanly() {
        let wait_until = |host: &OverlayHost, pred: &dyn Fn(&OverlayHostTelemetry) -> bool| -> OverlayHostTelemetry {
            let started = Instant::now();
            loop {
                let tel = host.telemetry();
                if pred(&tel) || started.elapsed() >= Duration::from_secs(3) {
                    return tel;
                }
                std::thread::sleep(Duration::from_millis(20));
            }
        };

        let host = OverlayHost::spawn();
        let pm = Arc::new(Pixmap::new(64, 32).expect("pixmap"));
        host.set_game_context(Some((0, 0, 1280, 720)), true);
        host.push(OverlayUpdate {
            id: OverlayId::DiagTest,
            visible: true,
            x: 100,
            y: 100,
            opacity: 255,
            edit_mode: false,
            exclude_from_capture: false,
            pixmap: Some(Arc::clone(&pm)),
            surfaces: Vec::new(),
        });
        let t1 = wait_until(&host, &|t| t.visible_gameplay_count == 1);
        assert_eq!(t1.visible_gameplay_count, 1);

        host.set_force_legacy_compat(true);
        let t2 = wait_until(&host, &|t| t.compat_legacy_active && t.backend == OverlayBackendKind::LegacyLayeredCompat);
        assert!(t2.compat_legacy_active);
        assert_eq!(t2.backend, OverlayBackendKind::LegacyLayeredCompat);

        host.set_force_legacy_compat(false);
        host.force_recover();
        let t3 = wait_until(&host, &|t| {
            !t.compat_legacy_active
                && t.recent_repairs
                    .iter()
                    .any(|e| e.kind == RepairKind::ManualRestart)
        });
        assert!(!t3.compat_legacy_active);
        assert!(t3
            .recent_repairs
            .iter()
            .any(|e| e.kind == RepairKind::ManualRestart));
        drop(host);
    }

    #[test]
    fn cloak_recovery_guard_and_legacy_slot_retry_are_strictly_bounded() {
        let t0 = Instant::now();
        let mut guard = CloakRecoveryGuard::default();
        // Attempt 0 allowed immediately; rate-limited for 3s; capped at 3 total attempts.
        assert_eq!(guard.try_consume(t0), Some(0));
        assert_eq!(guard.try_consume(t0 + Duration::from_secs(1)), None);
        assert_eq!(guard.try_consume(t0 + Duration::from_secs(3)), Some(1));
        assert_eq!(guard.try_consume(t0 + Duration::from_secs(6)), Some(2));
        assert_eq!(guard.try_consume(t0 + Duration::from_secs(12)), None);
        // Reset (e.g. after uncloaking or focus/display change) restores attempt budget.
        guard.reset();
        assert_eq!(guard.try_consume(t0 + Duration::from_secs(13)), Some(0));

        // Failed layered slot schedules strictly per-slot bounded exponential retries and wakes
        // idle thread even when any_visible=false; unrelated slots NEVER reset its retry budget!
        let make_slot = || WinSlot {
            hwnd: HWND::default(),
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
            apply_failed: false,
            retry_attempts: 0,
            retry_after: None,
            drift_reconcile_attempts: 0,
        };
        let mut map_slot = make_slot();
        let mut timer_slot = make_slot();
        record_legacy_slot_result(&mut map_slot, true, false, t0);
        assert!(map_slot.apply_failed);
        assert_eq!(map_slot.retry_attempts, 1);
        let first_dl = map_slot.retry_after.expect("failed display must schedule retry");
        assert_eq!(first_dl.duration_since(t0), Duration::from_millis(250));
        let wait_ms = compute_next_wait_ms(t0, false, false, false, None, map_slot.retry_after);
        assert_eq!(wait_ms, 250, "idle thread must wake at legacy retry deadline even when any_visible=false");

        // Updating and resetting an unrelated Timer slot MUST NOT touch Map's retry budget!
        reset_slot_retry(&mut timer_slot);
        record_legacy_slot_result(&mut timer_slot, true, true, t0);
        assert_eq!(map_slot.retry_attempts, 1);
        assert_eq!(map_slot.retry_after, Some(first_dl));

        for _ in 0..12 {
            record_legacy_slot_result(&mut map_slot, true, false, t0);
        }
        assert_eq!(map_slot.retry_attempts, MAX_LEGACY_SLOT_RETRIES, "retry attempts must cap cleanly at 8");
        assert!(slot_retry_exhausted(&map_slot));
        assert!(map_slot.retry_after.is_none(), "no further retries scheduled once cap is reached");

        // Per-slot CreateWindowExW failure cap is also strictly bounded and isolated per OverlayId.
        let mut ensure_failures = HashMap::new();
        for _ in 0..12 {
            record_ensure_slot_failure(&mut ensure_failures, OverlayId::Map, t0);
        }
        assert_eq!(ensure_failures.get(&OverlayId::Map).unwrap().0, MAX_LEGACY_SLOT_RETRIES);
        assert!(ensure_failures.get(&OverlayId::Map).unwrap().1.is_none());
        assert!(!ensure_failures.contains_key(&OverlayId::Timer));

        // Successful apply clears failed state & attempt counter.
        record_legacy_slot_result(&mut map_slot, true, true, t0);
        assert!(!map_slot.apply_failed);
        assert!(!slot_retry_exhausted(&map_slot));
        assert_eq!(map_slot.retry_attempts, 0);
        assert!(map_slot.retry_after.is_none());
    }

    #[test]
    fn tactical_hwnd_stays_above_hud_overlay_after_hud_promotion() {
        let host = OverlayHost::spawn();
        host.set_force_legacy_compat(true);

        unsafe extern "system" fn test_tac_wnd_proc(
            hwnd: HWND,
            msg: u32,
            wparam: WPARAM,
            lparam: LPARAM,
        ) -> LRESULT {
            DefWindowProcW(hwnd, msg, wparam, lparam)
        }
        // Create a real topmost layered tactical HWND offscreen to test real Win32 Z-order repair.
        let tac_hwnd = unsafe {
            let hinst: HINSTANCE = GetModuleHandleW(None).unwrap_or_default().into();
            let cls: Vec<u16> = "DBDOverlayTestTacZOrder\0".encode_utf16().collect();
            let wc = WNDCLASSW {
                lpfnWndProc: Some(test_tac_wnd_proc),
                hInstance: hinst,
                lpszClassName: PCWSTR(cls.as_ptr()),
                ..Default::default()
            };
            let _ = RegisterClassW(&wc);
            let h = CreateWindowExW(
                WS_EX_LAYERED | WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
                PCWSTR(cls.as_ptr()),
                PCWSTR::null(),
                WS_POPUP,
                -3500,
                -3500,
                64,
                64,
                None,
                None,
                hinst,
                None,
            )
            .expect("create test tactical hwnd");
            let _ = ShowWindow(h, SW_SHOWNOACTIVATE);
            let _ = SetWindowPos(
                h,
                HWND_TOPMOST,
                -3500,
                -3500,
                64,
                64,
                SWP_NOACTIVATE | SWP_SHOWWINDOW,
            );
            h
        };
        host.set_tactical_hwnd(tac_hwnd.0 as isize);

        let mut pm = Pixmap::new(120, 48).expect("pixmap");
        pm.fill(tiny_skia::Color::from_rgba8(24, 28, 36, 220));
        let pm = Arc::new(pm);
        host.push(OverlayUpdate {
            id: OverlayId::Timer,
            visible: true,
            x: -3500,
            y: -3500,
            opacity: 255,
            edit_mode: false,
            exclude_from_capture: false,
            pixmap: Some(Arc::clone(&pm)),
            surfaces: Vec::new(),
        });
        let wait_vis = Instant::now();
        while wait_vis.elapsed() < Duration::from_secs(3) {
            let t = host.telemetry();
            if t.backend == OverlayBackendKind::LegacyLayeredCompat && t.os_hwnd_visible {
                break;
            }
            thread::sleep(Duration::from_millis(20));
        }
        // Trigger an explicit HUD promotion/recovery while tactical HWND is visible & topmost,
        // and wait until the worker thread actually processed ManualRestart before checking Z-order!
        let prev_restarts = host
            .telemetry()
            .recent_repairs
            .iter()
            .filter(|e| e.kind == RepairKind::ManualRestart)
            .count();
        host.force_recover();
        let wait_recover = Instant::now();
        while wait_recover.elapsed() < Duration::from_secs(2) {
            let cur_restarts = host
                .telemetry()
                .recent_repairs
                .iter()
                .filter(|e| e.kind == RepairKind::ManualRestart)
                .count();
            if cur_restarts > prev_restarts {
                break;
            }
            thread::sleep(Duration::from_millis(15));
        }
        let wait_z = Instant::now();
        let mut tac_above_all_huds = false;
        let mut last_diag = String::new();
        while wait_z.elapsed() < Duration::from_secs(2) {
            let hud_hwnds: Vec<isize> = OVERLAY_EDIT_FLAGS
                .get()
                .and_then(|m| m.lock().ok())
                .map(|m| {
                    m.iter()
                        .filter_map(|(&h, &(id, _))| {
                            (id == OverlayId::Timer
                                && unsafe { IsWindowVisible(HWND(h as *mut _)).as_bool() })
                            .then_some(h)
                        })
                        .collect()
                })
                .unwrap_or_default();
            // Walk directly from our own `tac_hwnd` (works cleanly even under AppContainer UIPI
            // where `GetTopWindow(None)` stops at higher-integrity shell windows):
            // - Every Timer HUD HWND must appear strictly BELOW `tac_hwnd` (`GW_HWNDNEXT`)
            // - ZERO Timer HUD HWNDs may appear ABOVE `tac_hwnd` (`GW_HWNDPREV`)!
            let below_tac: Vec<isize> = unsafe {
                std::iter::successors(GetWindow(tac_hwnd, GW_HWNDNEXT).ok(), |&cur| {
                    GetWindow(cur, GW_HWNDNEXT).ok()
                })
                .take(128)
                .map(|h| h.0 as isize)
                .collect()
            };
            let above_tac: Vec<isize> = unsafe {
                std::iter::successors(GetWindow(tac_hwnd, GW_HWNDPREV).ok(), |&cur| {
                    GetWindow(cur, GW_HWNDPREV).ok()
                })
                .take(128)
                .map(|h| h.0 as isize)
                .collect()
            };
            let all_below = !hud_hwnds.is_empty() && hud_hwnds.iter().all(|h| below_tac.contains(h));
            let none_above = hud_hwnds.iter().all(|h| !above_tac.contains(h));
            last_diag = format!(
                "tac={:#x} huds={hud_hwnds:?} all_below={all_below} none_above={none_above} below_len={} above_len={}",
                tac_hwnd.0 as isize,
                below_tac.len(),
                above_tac.len()
            );
            if all_below && none_above {
                tac_above_all_huds = true;
                break;
            }
            thread::sleep(Duration::from_millis(20));
        }
        unsafe {
            let _ = DestroyWindow(tac_hwnd);
        }
        drop(host);
        assert!(
            tac_above_all_huds,
            "published topmost tactical HWND must stay strictly above HUD Timer overlay even after HUD promotion ({last_diag})"
        );
    }
}
