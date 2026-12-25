//! Single click-through GPU optical material plane dedicated strictly to topmost HUD overlays.
//! Powered 100% natively in-process by Direct3D 11 + DirectComposition + zero-copy WGC (`optical_native`).
//! The main settings window uses native DWM blur (`glass_scene::caption`), so dragging or focusing
//! the settings menu never interferes with overlay optics or Z-order.

use crate::sync_util::MutexExt;
use crate::glass_scene::{
    collect_backing_layers, covers_surfaces, find_backing_window, Source, SourceKind, Surface,
};
use crate::optical_native::{run_native_loop, NativeScene, NativeWake, OpticalMaterial};
use crate::overlay::OverlayId;
use std::collections::BTreeMap;
use std::sync::atomic::{AtomicBool, AtomicIsize, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use windows::Win32::Foundation::{HWND, RECT};
use windows::Win32::UI::WindowsAndMessaging::*;

#[derive(Default)]
struct Request {
    enabled: bool,
    excluded: bool,
    game: Option<crate::capture::WindowRect>,
    changed: bool,
    params_epoch: u64,
    scene: Option<NativeScene>,
    material: OpticalMaterial,
    started: bool,
    failed: bool,
    last_shapes_gen: u64,
    last_fg: isize,
    last_screen_safe: bool,
    last_display_gen: u64,
    last_build_at: Option<Instant>,
}

type OverlayShapeMap = BTreeMap<OverlayId, (Vec<Surface>, i32, i32)>;

#[derive(Default)]
struct DesktopLayerCache {
    fg: isize,
    fg_rect: [i32; 4],
    top_hwnd: isize,
    monitor_rect: Option<[i32; 4]>,
    surfaces: Vec<Surface>,
    layers: Vec<Source>,
    at: Option<Instant>,
}

#[derive(Default)]
pub struct OpticalHost {
    /// Stores `(local_surfaces, last_pushed_x, last_pushed_y)` per visible overlay.
    shapes: Mutex<OverlayShapeMap>,
    shapes_gen: AtomicU64,
    shapes_count: AtomicUsize,
    overlay_hwnds: Mutex<BTreeMap<OverlayId, isize>>,
    /// Single unified DirectComposition gameplay overlay HWND (when active, replaces the 9
    /// separate layered HWNDs so hardware MPO planes never overflow).
    unified_hwnd: AtomicIsize,
    /// HWNDs that Windows.Graphics.Capture could not capture (e.g. elevated/protected windows),
    /// skipped temporarily until expiry so optics fall back cleanly without retrying in a loop.
    uncapturable: Mutex<BTreeMap<isize, Instant>>,
    desktop_cache: Mutex<DesktopLayerCache>,
    last_dbd_fg: Mutex<Option<(isize, Instant)>>,
    request: Mutex<Request>,
    wake: NativeWake,
    handle: AtomicIsize,
    excluded_unsupported: AtomicBool,
    overlays_excluded_confirmed: AtomicBool,
    active_flag: AtomicBool,
    pub error: Mutex<Option<String>>,
    pub status: Mutex<String>,
}

impl OpticalHost {
    pub fn set_overlays_excluded_confirmed(&self, ok: bool) -> bool {
        self.overlays_excluded_confirmed.swap(ok, Ordering::AcqRel) != ok
    }

    pub fn mark_excluded_unsupported(&self) -> bool {
        !self.excluded_unsupported.swap(true, Ordering::AcqRel)
    }

    fn screen_capture_safe(&self, excluded: bool) -> bool {
        excluded
            && !self.excluded_unsupported.load(Ordering::Acquire)
            && self.overlays_excluded_confirmed.load(Ordering::Acquire)
    }
}

fn desktop_fallback_source(
    surfaces: &[Surface],
    monitor_rect: Option<[i32; 4]>,
    excluded: bool,
) -> Option<Source> {
    let screen = || {
        monitor_rect
            .and_then(crate::desktop_wallpaper::screen_source_for_monitor)
            .or_else(|| crate::desktop_wallpaper::screen_source(surfaces))
    };
    let wallpaper = || {
        monitor_rect
            .and_then(crate::desktop_wallpaper::wallpaper_source_for_monitor)
            .or_else(|| crate::desktop_wallpaper::wallpaper_source(surfaces))
    };
    if excluded {
        screen().or_else(wallpaper)
    } else {
        wallpaper().or_else(screen)
    }
}

/// Steady-state scene rebuild cadence for `OpticalHost::update`: uses 1000 ms ONLY when capture
/// is genuinely single-source (`screen_capture_safe` or foreground DBD), keeping 80 ms tracking
/// for multi-layer desktop mode (including Win10 <2004 when `excluded == true` is unsupported!).
fn optical_update_refresh_period(screen_capture_safe: bool, game_is_fg: bool) -> Duration {
    if screen_capture_safe || game_is_fg {
        Duration::from_millis(1000)
    } else {
        Duration::from_millis(80)
    }
}

/// Pure Z-order decision helper: given the windows encountered while walking `GW_HWNDNEXT`
/// downward from `anchor_hwnd` as `(hwnd, visible_non_cloaked_overlapping_plane)`, returns `true`
/// ONLY if `plane` is reached BEFORE any visible overlapping window (such as fullscreen DBD
/// promoted into the topmost band on click/Alt-Tab!).
fn z_chain_has_plane_cleanly_below(
    plane: isize,
    chain_below_anchor: impl IntoIterator<Item = (isize, bool)>,
) -> bool {
    for (hwnd, blocks_plane) in chain_below_anchor {
        if hwnd == plane {
            return true;
        }
        if blocks_plane {
            return false;
        }
    }
    false
}

/// Checks whether `plane` is `WS_EX_TOPMOST` AND sits beneath `anchor_hwnd` with NO visible
/// non-cloaked window overlapping `plane` sandwiched between `anchor_hwnd` and `plane`.
unsafe fn plane_is_cleanly_below(plane: HWND, anchor_hwnd: HWND) -> bool {
    let is_topmost = (GetWindowLongPtrW(plane, GWL_EXSTYLE) as u32 & WS_EX_TOPMOST.0) != 0;
    if !is_topmost {
        return false;
    }
    let mut plane_rect = RECT::default();
    let has_plane_rect = GetWindowRect(plane, &mut plane_rect).is_ok()
        && plane_rect.right > plane_rect.left
        && plane_rect.bottom > plane_rect.top;
    let mut chain = Vec::with_capacity(8);
    let mut cur = anchor_hwnd;
    for _ in 0..64 {
        let Ok(next) = GetWindow(cur, GW_HWNDNEXT) else {
            break;
        };
        if next == plane {
            chain.push((next.0 as isize, false));
            break;
        }
        let mut blocks_plane = false;
        if IsWindowVisible(next).as_bool() {
            let mut cloaked = 0u32;
            let _ = windows::Win32::Graphics::Dwm::DwmGetWindowAttribute(
                next,
                windows::Win32::Graphics::Dwm::DWMWA_CLOAKED,
                (&mut cloaked as *mut u32).cast(),
                std::mem::size_of::<u32>() as u32,
            );
            if cloaked == 0 {
                let mut r = RECT::default();
                if GetWindowRect(next, &mut r).is_ok() && r.right > r.left && r.bottom > r.top {
                    blocks_plane = !has_plane_rect
                        || (r.left < plane_rect.right
                            && r.right > plane_rect.left
                            && r.top < plane_rect.bottom
                            && r.bottom > plane_rect.top);
                }
            }
        }
        chain.push((next.0 as isize, blocks_plane));
        if blocks_plane {
            break;
        }
        cur = next;
    }
    z_chain_has_plane_cleanly_below(plane.0 as isize, chain)
}

impl OpticalHost {
    /// Initializes the native D3D11 + DirectComposition render thread immediately at app boot
    /// in parallel with catalog loading (~20 ms startup, zero external processes).
    pub fn prewarm(self: &Arc<Self>) {
        self.active_flag.store(true, Ordering::Release);
        let mut r = self.request.lock_or_recover();
        if !r.started {
            r.enabled = true;
            r.started = true;
            let host = self.clone();
            std::thread::spawn(move || host.run());
        }
    }

    pub fn register_hwnd(&self, id: OverlayId, hwnd: isize) {
        if let Ok(mut map) = self.overlay_hwnds.lock() {
            map.insert(id, hwnd);
        }
    }

    pub fn register_unified_hwnd(&self, hwnd: isize) {
        self.unified_hwnd.store(hwnd, Ordering::Release);
    }

    pub fn plane_hwnd(&self) -> isize {
        self.handle.load(Ordering::Acquire)
    }

    pub fn record(&self, id: OverlayId, shapes: &[Surface], x: i32, y: i32, visible: bool) -> bool {
        // Lock-free fast path when optical glass is disabled and no residual shapes exist.
        if !self.active_flag.load(Ordering::Relaxed)
            && (shapes.is_empty() || !visible)
            && self.shapes_count.load(Ordering::Relaxed) == 0
        {
            return false;
        }
        let mut map = self.shapes.lock_or_recover();
        let changed = if visible && !shapes.is_empty() {
            let next = (shapes.to_vec(), x, y);
            if map.get(&id) == Some(&next) {
                false
            } else {
                map.insert(id, next);
                true
            }
        } else {
            map.remove(&id).is_some()
        };
        if changed {
            self.shapes_count.store(map.len(), Ordering::Release);
            self.shapes_gen.fetch_add(1, Ordering::Release);
        }
        changed
    }

    fn active_skip_hwnds(&self) -> Vec<isize> {
        let now = Instant::now();
        let mut map = self.uncapturable.lock_or_recover();
        map.retain(|_, until| *until > now);
        map.keys().copied().collect()
    }

    pub fn signal_z_sync(&self) {
        crate::optical_native::mark_scene_dirty();
        self.wake.signal();
    }

    /// Finds the lowest visible overlay HWND in the actual Win32 Z-order so `plane`
    /// always sits strictly beneath every single visible overlay.
    fn lowest_visible_overlay(visible: &[HWND]) -> Option<HWND> {
        if visible.is_empty() {
            return None;
        }
        if visible.len() == 1 {
            return Some(visible[0]);
        }
        unsafe {
            let mut cur = GetTopWindow(None).ok()?;
            let mut last = None;
            let mut seen = 0usize;
            for _ in 0..512 {
                if visible.contains(&cur) {
                    last = Some(cur);
                    seen += 1;
                    if seen >= visible.len() {
                        break;
                    }
                }
                let Ok(next) = GetWindow(cur, GW_HWNDNEXT) else {
                    break;
                };
                cur = next;
            }
            last.or_else(|| visible.last().copied())
        }
    }

    /// Collects current physical screen-space surfaces of all visible overlays,
    /// querying live `GetWindowRect` so Edit Mode dragging updates optics smoothly.
    /// IMPORTANT: `visible_hwnds` includes ALL visible overlays (including non-glass overlays like
    /// TeammatePerks, Map, Crosshair, and DS) so the opaque DirectComposition optical plane can
    /// NEVER slip above TeammatePerks or Map and cause flickering!
    fn active_overlay_surfaces(&self) -> (Vec<Surface>, Option<HWND>) {
        let (out, visible_hwnds) = {
            let shapes = self.shapes.lock_or_recover();
            if shapes.is_empty() {
                return (Vec::new(), None);
            }
            let hwnds = self.overlay_hwnds.lock_or_recover();
            let mut out = Vec::new();
            let mut visible_hwnds = Vec::new();
            let unified_raw = self.unified_hwnd.load(Ordering::Acquire);
            if unified_raw != 0 {
                let uhwnd = HWND(unified_raw as *mut _);
                if unsafe { IsWindowVisible(uhwnd).as_bool() } {
                    visible_hwnds.push(uhwnd);
                }
            }
            for &raw in hwnds.values() {
                let hwnd = HWND(raw as *mut _);
                if !hwnd.0.is_null() && unsafe { IsWindowVisible(hwnd).as_bool() } {
                    visible_hwnds.push(hwnd);
                }
            }
            for (&id, (local, px, py)) in shapes.iter() {
                let (mut x, mut y) = (*px, *py);
                if let Some(&raw) = hwnds.get(&id) {
                    let hwnd = HWND(raw as *mut _);
                    if !hwnd.0.is_null() {
                        let mut r = RECT::default();
                        if unsafe {
                            IsWindowVisible(hwnd).as_bool() && GetWindowRect(hwnd, &mut r).is_ok()
                        } {
                            x = r.left;
                            y = r.top;
                        }
                    }
                }
                for s in local {
                    out.push(s.translated(x, y));
                }
            }
            (out, visible_hwnds)
        };
        // Walk up to 512 Win32 windows strictly AFTER releasing `shapes` & `overlay_hwnds` locks!
        (out, Self::lowest_visible_overlay(&visible_hwnds))
    }

    /// Pins the optical plane in the TOPMOST band strictly beneath our lowest visible overlay.
    /// Only calls `SetWindowPos` if `plane` lost TOPMOST or actually sits ABOVE `lowest_overlay`,
    /// avoiding redundant Z-order churn that causes periodic overlay flicker!
    fn keep_below_overlays(plane: HWND, lowest_overlay: Option<HWND>) {
        if plane.0.is_null() {
            return;
        }
        unsafe {
            let is_topmost = (GetWindowLongPtrW(plane, GWL_EXSTYLE) as u32 & WS_EX_TOPMOST.0) != 0;
            let Some(anchor_hwnd) = lowest_overlay else {
                if !is_topmost {
                    let _ = SetWindowPos(
                        plane,
                        HWND_TOPMOST,
                        0,
                        0,
                        0,
                        0,
                        SWP_NOACTIVATE | SWP_NOMOVE | SWP_NOSIZE | SWP_NOREDRAW,
                    );
                }
                return;
            };
            // Verify anchor is still visible and in the TOPMOST band before pinning below it!
            let anchor_visible = IsWindowVisible(anchor_hwnd).as_bool();
            let anchor_topmost = anchor_visible
                && (GetWindowLongPtrW(anchor_hwnd, GWL_EXSTYLE) as u32 & WS_EX_TOPMOST.0) != 0;
            if !anchor_topmost {
                if !is_topmost {
                    let _ = SetWindowPos(
                        plane,
                        HWND_TOPMOST,
                        0,
                        0,
                        0,
                        0,
                        SWP_NOACTIVATE | SWP_NOMOVE | SWP_NOSIZE | SWP_NOREDRAW,
                    );
                }
                return;
            }
            // Check that `plane` is TOPMOST AND sits cleanly beneath `anchor_hwnd` with NO visible
            // overlapping window (such as fullscreen DX12 DBD promoted on focus!) sandwiched in between.
            if !plane_is_cleanly_below(plane, anchor_hwnd) {
                if !is_topmost {
                    let _ = SetWindowPos(
                        plane,
                        HWND_TOPMOST,
                        0,
                        0,
                        0,
                        0,
                        SWP_NOACTIVATE | SWP_NOMOVE | SWP_NOSIZE | SWP_NOREDRAW,
                    );
                }
                let _ = SetWindowPos(
                    plane,
                    anchor_hwnd,
                    0,
                    0,
                    0,
                    0,
                    SWP_NOACTIVATE | SWP_NOMOVE | SWP_NOSIZE | SWP_NOREDRAW,
                );
                // On Windows 10/11 fullscreen borderless focus transitions, moving `plane` back
                // above an elevated DX12 game window can require an explicit HWND_TOPMOST promotion
                // immediately followed by pinning directly beneath `anchor_hwnd` (within <50 us).
                if !plane_is_cleanly_below(plane, anchor_hwnd) {
                    let _ = SetWindowPos(
                        plane,
                        HWND_TOPMOST,
                        0,
                        0,
                        0,
                        0,
                        SWP_NOACTIVATE | SWP_NOMOVE | SWP_NOSIZE | SWP_NOREDRAW,
                    );
                    let _ = SetWindowPos(
                        plane,
                        anchor_hwnd,
                        0,
                        0,
                        0,
                        0,
                        SWP_NOACTIVATE | SWP_NOMOVE | SWP_NOSIZE | SWP_NOREDRAW,
                    );
                }
            }
        }
    }

    fn build_scene(
        &self,
        excluded: bool,
        game: Option<crate::capture::WindowRect>,
        force_fresh_desktop: bool,
    ) -> Option<NativeScene> {
        let plane = HWND(self.handle.load(Ordering::Acquire) as *mut _);
        let fg = unsafe { GetForegroundWindow() };
        let skip = self.active_skip_hwnds();
        let (mut surfaces, low_ov) = self.active_overlay_surfaces();

        if surfaces.is_empty() {
            return None;
        }
        // Bridge transient 1-frame `GetForegroundWindow() == NULL` during DWM/ReShade focus switches
        // (400ms grace matching `capture::is_dbd_foreground`) so Liquid Glass never flashes to wallpaper!
        let dbd_is_fg = {
            let mut last = self.last_dbd_fg.lock_or_recover();
            if let Some(g) = game {
                if !fg.0.is_null() && g.hwnd == fg.0 as isize {
                    *last = Some((g.hwnd, Instant::now()));
                    true
                } else if fg.0.is_null() {
                    last.is_some_and(|(h, t)| h == g.hwnd && t.elapsed() <= Duration::from_millis(400))
                } else {
                    *last = None;
                    false
                }
            } else {
                *last = None;
                false
            }
        };

        // Pick the gaming monitor when foreground DBD hosts overlays, else the monitor with largest overlay area.
        let monitor_rect = crate::desktop_wallpaper::monitor_rect_for_game_or_surfaces(
            dbd_is_fg.then_some(game).flatten(),
            &surfaces,
        );
        if let Some([mx, my, mw, mh]) = monitor_rect {
            surfaces.retain(|s| s.intersects(mx, my, mw, mh));
        }
        if surfaces.is_empty() {
            return None;
        }
        // Only allow Screen monitor capture when WDA_EXCLUDEFROMCAPTURE is confirmed active
        // on BOTH the optical plane and all visible overlays (prevents hall-of-mirrors self-capture).
        let can_screen_capture = self.screen_capture_safe(excluded);

        let layers: Vec<Source> = if let Some(dbd) = game.filter(|g| dbd_is_fg && !skip.contains(&g.hwnd))
        {
            // Case 1: DBD is active foreground -> live game window refraction.
            // If DBD is windowed and overlays extend outside DBD's rect, prepend desktop base beneath DBD!
            if let Some(dbd_src) = Source::window(dbd) {
                if covers_surfaces(&dbd_src, &surfaces) {
                    vec![dbd_src]
                } else {
                    let mut list = Vec::with_capacity(2);
                    if let Some(base) = desktop_fallback_source(&surfaces, monitor_rect, can_screen_capture) {
                        list.push(base);
                    }
                    list.push(dbd_src);
                    list
                }
            } else {
                desktop_fallback_source(&surfaces, monitor_rect, can_screen_capture)
                    .into_iter()
                    .collect()
            }
        } else if can_screen_capture {
            // Case 2: Overlays are confirmed hidden from capture ("Hide from OBS" ON) ->
            // live zero-copy monitor capture refracts ALL windows, taskbar, icons & Wallpaper Engine!
            monitor_rect
                .and_then(crate::desktop_wallpaper::screen_source_for_monitor)
                .or_else(|| crate::desktop_wallpaper::screen_source(&surfaces))
                .or_else(|| find_backing_window(plane, &surfaces, &skip))
                .or_else(|| {
                    monitor_rect
                        .and_then(crate::desktop_wallpaper::wallpaper_source_for_monitor)
                        .or_else(|| crate::desktop_wallpaper::wallpaper_source(&surfaces))
                })
                .into_iter()
                .collect()
        } else {
            // Case 3: Desktop / multi-app mode (OBS-visible):
            // Validate fg HWND + live fg rect + top HWND + live cached layer rects (~0.003 ms)
            // without holding `desktop_cache` across `collect_backing_layers` / Explorer COM RPCs!
            let fg_raw = fg.0 as isize;
            let fg_rect = if !fg.0.is_null() {
                let mut r = RECT::default();
                if unsafe { GetWindowRect(fg, &mut r) }.is_ok() {
                    [r.left, r.top, r.right - r.left, r.bottom - r.top]
                } else {
                    [0; 4]
                }
            } else {
                [0; 4]
            };
            let top_raw = unsafe { GetTopWindow(None) }.map_or(0, |h| h.0 as isize);
            let cached_hit = if !force_fresh_desktop && skip.is_empty() {
                let cache = self.desktop_cache.lock_or_recover();
                let valid = cache.at.is_some_and(|t| t.elapsed() < Duration::from_millis(250))
                    && cache.fg == fg_raw
                    && cache.fg_rect == fg_rect
                    && cache.top_hwnd == top_raw
                    && cache.monitor_rect == monitor_rect
                    && cache.surfaces == surfaces
                    && cache.layers.iter().all(|s| {
                        if s.kind != SourceKind::Window {
                            return true;
                        }
                        let Ok(raw) = s.id.parse::<isize>() else { return false };
                        let mut r = RECT::default();
                        unsafe { GetWindowRect(HWND(raw as *mut _), &mut r) }.is_ok()
                            && [r.left, r.top, r.right - r.left, r.bottom - r.top] == s.win_rect
                    });
                valid.then(|| cache.layers.clone())
            } else {
                None
            };
            if let Some(layers) = cached_hit {
                layers
            } else {
                let collected = collect_backing_layers(plane, &surfaces, &skip, monitor_rect);
                let mut cache = self.desktop_cache.lock_or_recover();
                cache.fg = fg_raw;
                cache.fg_rect = fg_rect;
                cache.top_hwnd = top_raw;
                cache.monitor_rect = monitor_rect;
                cache.surfaces = surfaces.clone();
                cache.layers = collected.clone();
                cache.at = Some(Instant::now());
                collected
            }
        };

        if layers.is_empty() || surfaces.is_empty() {
            return None;
        }
        let effective_excluded =
            excluded || layers.iter().any(|s| s.kind == SourceKind::Screen);
        let mon = monitor_rect.unwrap_or_else(|| {
            let base = &layers[0];
            [base.x, base.y, base.w, base.h]
        });
        Some(NativeScene {
            layers,
            monitor: mon,
            surfaces,
            excluded: effective_excluded,
            lowest_overlay: low_ov.map_or(0, |h| h.0 as isize),
        })
    }

    pub fn update(
        self: &Arc<Self>,
        enabled: bool,
        excluded: bool,
        game: Option<crate::capture::WindowRect>,
        material: OpticalMaterial,
    ) {
        // Fast path when optical glass is disabled (e.g. Graphite theme): zero locks & zero Win32 calls at 60 Hz!
        if !enabled {
            if !self.active_flag.load(Ordering::Relaxed) {
                return;
            }
            let mut r = self.request.lock_or_recover();
            if !r.enabled && r.scene.is_none() {
                self.active_flag.store(false, Ordering::Release);
                return;
            }
            r.enabled = false;
            r.excluded = excluded;
            r.game = game;
            r.scene = None;
            r.material = material;
            r.params_epoch = r.params_epoch.wrapping_add(1);
            r.changed = true;
            drop(r);
            self.active_flag.store(false, Ordering::Release);
            self.wake.signal();
            return;
        }
        self.active_flag.store(true, Ordering::Release);

        let cur_gen = self.shapes_gen.load(Ordering::Acquire);
        let has_shapes = self.shapes_count.load(Ordering::Acquire) > 0;
        let screen_safe = self.screen_capture_safe(excluded);
        let display_gen = crate::overlay::display_change_generation();
        let fg_raw = if has_shapes {
            unsafe { GetForegroundWindow().0 as isize }
        } else {
            0
        };
        let display_changed = {
            let r = self.request.lock_or_recover();
            let display_changed = r.last_display_gen != display_gen;
            let params_same = r.enabled == enabled
                && r.excluded == excluded
                && r.game == game
                && r.last_screen_safe == screen_safe
                && !display_changed;
            if params_same && r.material == material && r.started && !r.failed && r.last_shapes_gen == cur_gen {
                if !has_shapes && r.scene.is_none() {
                    return;
                }
                if has_shapes && r.last_fg == fg_raw {
                    let refresh_period = optical_update_refresh_period(
                        screen_safe,
                        game.is_some_and(|g| g.hwnd == fg_raw),
                    );
                    if r.last_build_at.is_some_and(|t| t.elapsed() < refresh_period) {
                        return;
                    }
                }
            }
            display_changed
        };

        let scene = if has_shapes {
            self.build_scene(excluded, game, display_changed)
        } else {
            None
        };

        let mut r = self.request.lock_or_recover();
        r.last_shapes_gen = cur_gen;
        r.last_fg = fg_raw;
        r.last_screen_safe = screen_safe;
        r.last_display_gen = display_gen;
        r.last_build_at = Some(Instant::now());
        let params_changed = r.enabled != enabled || r.excluded != excluded || r.game != game;
        if params_changed || r.scene != scene || r.material != material {
            r.enabled = enabled;
            r.excluded = excluded;
            r.game = game;
            r.scene = scene;
            r.material = material;
            r.params_epoch = r.params_epoch.wrapping_add(1);
            r.changed = true;
            if enabled && params_changed {
                r.failed = false;
            }
            if enabled && !r.started && !r.failed {
                r.started = true;
                let host = self.clone();
                std::thread::spawn(move || host.run());
            }
            drop(r);
            self.wake.signal();
        }
    }

    fn run(self: Arc<Self>) {
        crate::set_background_thread_priority(false);
        // RAII guard ensures `r.started` is cleared ONLY AFTER `run_native_loop` completes full
        // teardown (`handle.store(0)`, `drop(renderer)`, `wake.set_event(None)`), eliminating
        // dual-thread races when Liquid Glass is toggled off and back on rapidly.
        struct RunGuard(Arc<OpticalHost>);
        impl Drop for RunGuard {
            fn drop(&mut self) {
                let respawn = {
                    let mut r = self.0.request.lock_or_recover();
                    if r.enabled && !r.failed {
                        // Re-enabled while tearing down: keep `started = true` and spawn cleanly now.
                        true
                    } else {
                        r.started = false;
                        false
                    }
                };
                if respawn {
                    let host = Arc::clone(&self.0);
                    std::thread::spawn(move || host.run());
                }
            }
        }
        let _guard = RunGuard(Arc::clone(&self));

        run_native_loop(
            &self.handle,
            &self.wake,
            |win_event_dirty| {
                let (enabled, excluded, game, material, changed, epoch, existing_scene) = {
                    let mut r = self.request.lock_or_recover();
                    if !r.enabled {
                        return (false, None, r.material, false);
                    }
                    let changed = r.changed;
                    r.changed = false;
                    (
                        r.enabled,
                        r.excluded,
                        r.game,
                        r.material,
                        changed,
                        r.params_epoch,
                        r.scene.clone(),
                    )
                };
                if win_event_dirty {
                    let fresh_scene = self.build_scene(excluded, game, true);
                    let scene_changed = fresh_scene != existing_scene;
                    if scene_changed {
                        if let Ok(mut r) = self.request.lock() {
                            if r.enabled && r.params_epoch == epoch && !r.changed {
                                r.scene = fresh_scene.clone();
                            }
                        }
                    }
                    return (enabled, fresh_scene, material, changed || scene_changed);
                }
                (enabled, existing_scene, material, changed)
            },
            |status| {
                *self.status.lock_or_recover() = status.clone();
                crate::log_step(&format!("Liquid Glass: {status}"));
            },
            |err| {
                *self.error.lock_or_recover() = Some(err);
                if let Ok(mut r) = self.request.lock() {
                    r.failed = true;
                }
            },
            |miss_hwnd, transient| {
                let ttl = if transient {
                    Duration::from_secs(1)
                } else {
                    Duration::from_secs(15)
                };
                if let Ok(mut map) = self.uncapturable.lock() {
                    map.insert(miss_hwnd, Instant::now() + ttl);
                }
                crate::optical_native::mark_scene_dirty();
            },
            || {
                if self.mark_excluded_unsupported() {
                    crate::optical_native::mark_scene_dirty();
                }
            },
            Self::keep_below_overlays,
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn desktop_fallback_selects_wallpaper_when_visible_and_screen_when_excluded() {
        let surface = Surface {
            x: 80,
            y: 80,
            w: 320,
            h: 140,
            r: 14,
        };
        let visible_src = desktop_fallback_source(&[surface], None, false).expect("wallpaper fallback");
        assert_eq!(visible_src.kind, SourceKind::Wallpaper);
        assert!(visible_src.wallpaper.is_some());

        let excluded_src = desktop_fallback_source(&[surface], None, true).expect("screen fallback");
        assert_eq!(excluded_src.kind, SourceKind::Screen);
        assert!(excluded_src.wallpaper.is_none());

        // Explicit monitor_rect must keep desktop fallback locked to Monitor 1 even when a surface
        // overhangs past Monitor 1's right edge with midpoint on Monitor 2!
        let mon1 = [0, 0, 1920, 1080];
        let overhang = Surface {
            x: 1850,
            y: 120,
            w: 240,
            h: 100,
            r: 12,
        };
        let pinned_screen =
            desktop_fallback_source(&[overhang], Some(mon1), true).expect("pinned screen");
        assert_eq!([pinned_screen.x, pinned_screen.y, pinned_screen.w, pinned_screen.h], mon1);
        let pinned_wall =
            desktop_fallback_source(&[overhang], Some(mon1), false).expect("pinned wallpaper");
        assert_eq!([pinned_wall.x, pinned_wall.y, pinned_wall.w, pinned_wall.h], mon1);
    }

    #[test]
    fn optical_update_refresh_period_uses_80ms_when_screen_capture_not_confirmed() {
        // When `excluded == true` on Win10 <2004 (or unconfirmed), `screen_capture_safe` is false -> 80ms!
        assert_eq!(optical_update_refresh_period(false, false), Duration::from_millis(80));
        // Confirmed screen capture OR foreground DBD -> 1000ms steady-state cadence!
        assert_eq!(optical_update_refresh_period(true, false), Duration::from_millis(1000));
        assert_eq!(optical_update_refresh_period(false, true), Duration::from_millis(1000));
    }

    #[test]
    fn z_chain_detects_fullscreen_game_sandwiched_between_overlay_and_optical_plane() {
        let plane = 0x2000isize;
        let dbd = 0x3000isize;
        let hidden_helper = 0x4000isize;
        let distant_fps = 0x5000isize;

        // Cleanly immediately below anchor (or only invisible / non-overlapping windows in between) -> true
        assert!(z_chain_has_plane_cleanly_below(plane, [(plane, false)]));
        assert!(z_chain_has_plane_cleanly_below(
            plane,
            [(hidden_helper, false), (distant_fps, false), (plane, false)]
        ));

        // Fullscreen DBD sandwiched between our lowest overlay and the optical plane -> MUST be false!
        assert!(!z_chain_has_plane_cleanly_below(
            plane,
            [(dbd, true), (plane, false)]
        ));

        // Optical plane sits ABOVE anchor (not present below anchor) -> MUST be false!
        assert!(!z_chain_has_plane_cleanly_below(plane, [(hidden_helper, false)]));
    }
}
