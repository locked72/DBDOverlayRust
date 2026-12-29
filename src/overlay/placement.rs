use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use crate::capture::{
    all_monitor_rects, is_game_window_fullscreen_like, MonitorSnap, WindowRect,
};
use crate::config::OverlayPosSlot;
use crate::overlay::OverlayId;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PlacementStatus {
    /// Positioned cleanly inside the active game window (or default anchored).
    Normal,
    /// Saved custom coordinates fell outside all physical monitors (or hung off-screen into dead space);
    /// temporarily contained inside the visible area without modifying `settings.json`.
    RecoveredFromOffScreen,
    /// Saved custom coordinates lay outside a single-monitor fullscreen-like game window
    /// (e.g., 1920x1080 coordinates while playing at 1280x720); temporarily contained inside
    /// `game_bounds` without modifying `settings.json`.
    RecoveredOutsideGame,
    /// Saved custom coordinates lie visibly on another connected monitor (or desktop beside windowed DBD).
    /// Respected automatically; Diagnostics offers a 1-click "Bring into game window" action.
    OnOtherMonitorOrOutsideGame,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ResolvedPos {
    pub x: i32,
    pub y: i32,
    pub status: PlacementStatus,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RecordedPlacement {
    pub id: OverlayId,
    pub status: PlacementStatus,
    pub saved_xy: (i32, i32),
    pub resolved_xy: (i32, i32),
    pub size: (i32, i32),
    /// Non-zero scale/layout signature from the active config when recorded (0 = unspecified).
    pub size_sig: u32,
}

/// Compact non-zero signature of config fields that change an overlay's rendered dimensions.
pub fn overlay_size_signature(cfg: &crate::config::Config, id: OverlayId) -> u32 {
    match id {
        OverlayId::Map => {
            ((cfg.map.scale.clamp(1, 1000) as u32)
                | ((cfg.map_show_title as u32) << 12)
                | ((((cfg.map_rotation.rem_euclid(360) / 90) & 3) as u32) << 13))
                .max(1)
        }
        OverlayId::Timer => (cfg.timer.scale.clamp(1, 1000) as u32).max(1),
        OverlayId::ChaseTimer => (cfg.chase_timer.scale.clamp(1, 1000) as u32).max(1),
        OverlayId::Ds => (cfg.ds.scale.clamp(1, 1000) as u32).max(1),
        OverlayId::TeammatePerks => (cfg.tp_size_mode.clamp(0, 16) as u32) + 1,
        OverlayId::Streak => {
            ((cfg.streak.scale.clamp(1, 1000) as u32) | ((cfg.streak_compact as u32) << 12)).max(1)
        }
        OverlayId::HexTracker => (cfg.hud_scale_pct.clamp(1, 1000) as u32).max(1),
        OverlayId::SwfParty => (cfg.swf_party.scale.clamp(1, 1000) as u32).max(1),
        OverlayId::EventTimers => (cfg.ot_suite.event_timers.pos.scale.clamp(1, 1000) as u32).max(1),
        OverlayId::SpinWheel => (cfg.ot_suite.spin_wheel.pos.scale.clamp(1, 1000) as u32).max(1),
        OverlayId::WinLoss => (cfg.ot_suite.win_loss.pos.scale.clamp(1, 1000) as u32).max(1),
        OverlayId::Scoreboard => (cfg.ot_suite.scoreboard.pos.scale.clamp(1, 1000) as u32).max(1),
        OverlayId::Scrims => (cfg.ot_suite.scrims.pos.scale.clamp(1, 1000) as u32).max(1),
        OverlayId::Tournament => (cfg.ot_suite.tournament.pos.scale.clamp(1, 1000) as u32).max(1),
        OverlayId::Broadcast => (cfg.ot_suite.broadcast.pos.scale.clamp(1, 1000) as u32).max(1),
        OverlayId::EventCountdown => (cfg.ot_suite.countdown.pos.scale.clamp(1, 1000) as u32).max(1),
        OverlayId::Ladder => (cfg.ot_suite.ladder.pos.scale.clamp(1, 1000) as u32).max(1),
        OverlayId::Crosshair | OverlayId::BloodwebPreview | OverlayId::DiagTest => 1,
    }
}

struct MonitorCache {
    gen: u64,
    fetched_at: Instant,
    monitors: Vec<MonitorSnap>,
}

static MONITOR_CACHE: Mutex<Option<MonitorCache>> = Mutex::new(None);
static LAST_PLACEMENTS: Mutex<Vec<RecordedPlacement>> = Mutex::new(Vec::new());
static RECORDED_PLACEMENTS_SEQ: AtomicU64 = AtomicU64::new(0);

#[inline]
pub fn recorded_placements_seq() -> u64 {
    RECORDED_PLACEMENTS_SEQ.load(Ordering::Acquire)
}

/// Returns connected physical monitors, refreshed immediately on display/DPI change
/// and otherwise cached for 2 seconds to avoid redundant `EnumDisplayMonitors` calls.
pub fn cached_monitor_rects() -> Vec<MonitorSnap> {
    let gen = crate::overlay::display_change_generation();
    if let Ok(guard) = MONITOR_CACHE.lock() {
        if let Some(cache) = guard.as_ref() {
            if cache.gen == gen && cache.fetched_at.elapsed() < Duration::from_secs(2) {
                return cache.monitors.clone();
            }
        }
    }
    let monitors = all_monitor_rects();
    if let Ok(mut guard) = MONITOR_CACHE.lock() {
        *guard = Some(MonitorCache {
            gen,
            fetched_at: Instant::now(),
            monitors: monitors.clone(),
        });
    }
    monitors
}

/// Immediately refreshes the cached physical monitor list (called on live topology changes).
pub fn refresh_monitor_cache(monitors: Vec<MonitorSnap>) {
    let gen = crate::overlay::display_change_generation();
    if let Ok(mut guard) = MONITOR_CACHE.lock() {
        *guard = Some(MonitorCache {
            gen,
            fetched_at: Instant::now(),
            monitors,
        });
    }
}

pub fn record_overlay_placement(
    id: OverlayId,
    status: PlacementStatus,
    saved_xy: (i32, i32),
    resolved_xy: (i32, i32),
    size: (i32, i32),
    size_sig: u32,
) {
    let entry = RecordedPlacement {
        id,
        status,
        saved_xy,
        resolved_xy,
        size,
        size_sig,
    };
    if let Ok(mut list) = LAST_PLACEMENTS.lock() {
        let changed = if let Some(existing) = list.iter_mut().find(|e| e.id == id) {
            let diff = *existing != entry;
            *existing = entry;
            diff
        } else {
            list.push(entry);
            true
        };
        if changed {
            RECORDED_PLACEMENTS_SEQ.fetch_add(1, Ordering::Release);
        }
    }
}

pub fn clear_overlay_placement(id: OverlayId) {
    if let Ok(mut list) = LAST_PLACEMENTS.lock() {
        list.retain(|e| e.id != id);
    }
}

pub fn recorded_placements_snapshot() -> Vec<RecordedPlacement> {
    LAST_PLACEMENTS
        .lock()
        .map(|g| g.clone())
        .unwrap_or_default()
}

/// Clears cached live overlay dimensions when configuration changes (e.g. map/timer scale edits
/// while gameplay rendering is suppressed) so Diagnostics never reuses stale pre-resize dimensions.
pub fn invalidate_recorded_placements() {
    if let Ok(mut list) = LAST_PLACEMENTS.lock() {
        list.clear();
    }
}

/// Computes the visible intersection between `game` and connected physical `monitors`, so off-screen
/// recovery and 1-click "Move Into Game Window" NEVER clamp an overlay onto a hidden off-monitor
/// portion of a partially off-screen windowed game (e.g. `(400, 40, 1280, 720)` on a `1280×720` monitor).
pub fn visible_game_rect(
    game: (i32, i32, i32, i32),
    monitors: &[MonitorSnap],
) -> (i32, i32, i32, i32) {
    if monitors.is_empty() {
        return game;
    }
    let mut best: Option<(i64, (i32, i32, i32, i32))> = None;
    for m in monitors {
        let x0 = game.0.max(m.x);
        let y0 = game.1.max(m.y);
        let x1 = (game.0 + game.2.max(1)).min(m.x + m.width);
        let y1 = (game.1 + game.3.max(1)).min(m.y + m.height);
        let iw = (x1 - x0).max(0);
        let ih = (y1 - y0).max(0);
        if iw >= 32 && ih >= 32 {
            let area = i64::from(iw) * i64::from(ih);
            if best.is_none_or(|(ba, _)| area > ba) {
                best = Some((area, (x0, y0, iw, ih)));
            }
        }
    }
    if let Some((_, rect)) = best {
        return rect;
    }
    let fallback = monitors
        .iter()
        .find(|m| m.primary)
        .or_else(|| monitors.first())
        .copied();
    fallback.map_or(game, |m| (m.x, m.y, m.width, m.height))
}

/// Clamps `(pos, size)` into `target_visible_game` and guarantees full visibility on the hosting
/// physical monitor even when the visible game sliver is narrower/shorter than `size`.
pub fn clamp_into_visible_game(
    pos: (i32, i32),
    size: (i32, i32),
    game: (i32, i32, i32, i32),
    monitors: &[MonitorSnap],
) -> (i32, i32) {
    let vis_game = visible_game_rect(game, monitors);
    let clamped = clamp_into_rect(pos, size, vis_game);
    if monitors.is_empty() || all_corners_on_monitors(clamped, size, monitors) {
        return clamped;
    }
    if let Some(mon) = best_overlapping_monitor((vis_game.0, vis_game.1), (vis_game.2, vis_game.3), monitors)
        .or_else(|| monitors.iter().find(|m| m.primary).copied())
        .or_else(|| monitors.first().copied())
    {
        return clamp_into_rect(clamped, size, (mon.x, mon.y, mon.width, mon.height));
    }
    clamped
}

pub fn clamp_into_rect(pos: (i32, i32), size: (i32, i32), rect: (i32, i32, i32, i32)) -> (i32, i32) {
    let (rx, ry, rw, rh) = rect;
    let w = size.0.max(1);
    let h = size.1.max(1);
    let max_x = (rx + rw - w).max(rx);
    let max_y = (ry + rh - h).max(ry);
    (pos.0.clamp(rx, max_x), pos.1.clamp(ry, max_y))
}

fn intersection_dims(
    a: (i32, i32, i32, i32),
    b: (i32, i32, i32, i32),
) -> (i32, i32) {
    let x0 = a.0.max(b.0);
    let y0 = a.1.max(b.1);
    let x1 = (a.0 + a.2).min(b.0 + b.2);
    let y1 = (a.1 + a.3).min(b.1 + b.3);
    ((x1 - x0).max(0), (y1 - y0).max(0))
}

fn rect_visibly_overlaps(pos: (i32, i32), size: (i32, i32), target: (i32, i32, i32, i32)) -> bool {
    let w = size.0.max(1);
    let h = size.1.max(1);
    let (iw, ih) = intersection_dims((pos.0, pos.1, w, h), target);
    let min_w = (w / 4).clamp(1, 32).min(w);
    let min_h = (h / 4).clamp(1, 32).min(h);
    iw >= min_w && ih >= min_h
}

fn point_in_any_monitor(px: i32, py: i32, monitors: &[MonitorSnap]) -> bool {
    monitors.iter().any(|m| {
        px >= m.x && px < m.x + m.width && py >= m.y && py < m.y + m.height
    })
}

fn all_corners_on_monitors(pos: (i32, i32), size: (i32, i32), monitors: &[MonitorSnap]) -> bool {
    let w = size.0.max(1);
    let h = size.1.max(1);
    let x1 = pos.0 + w - 1;
    let y1 = pos.1 + h - 1;
    point_in_any_monitor(pos.0, pos.1, monitors)
        && point_in_any_monitor(x1, pos.1, monitors)
        && point_in_any_monitor(pos.0, y1, monitors)
        && point_in_any_monitor(x1, y1, monitors)
}

fn best_overlapping_monitor(
    pos: (i32, i32),
    size: (i32, i32),
    monitors: &[MonitorSnap],
) -> Option<MonitorSnap> {
    let w = size.0.max(1);
    let h = size.1.max(1);
    monitors
        .iter()
        .copied()
        .filter_map(|m| {
            let (iw, ih) = intersection_dims((pos.0, pos.1, w, h), (m.x, m.y, m.width, m.height));
            let area = i64::from(iw) * i64::from(ih);
            (area > 0).then_some((area, m))
        })
        .max_by_key(|&(area, _)| area)
        .map(|(_, m)| m)
}

/// Resolves a default (non-custom) overlay position cleanly inside `game_bounds`.
pub fn resolve_default_overlay_position(
    desired: (i32, i32),
    size: (i32, i32),
    game: (i32, i32, i32, i32),
) -> (i32, i32) {
    clamp_into_rect(desired, size, game)
}

/// Resolves a user-saved custom overlay position against actual connected physical monitors
/// and active `game_bounds`, automatically recovering off-screen / dead-space / same-monitor
/// fullscreen-mismatch positions WITHOUT mutating saved user settings.
pub fn resolve_custom_overlay_position(
    saved: (i32, i32),
    size: (i32, i32),
    game: (i32, i32, i32, i32),
    game_is_fullscreen_like: bool,
    allow_outside_game: bool,
    monitors: &[MonitorSnap],
) -> ResolvedPos {
    let w = size.0.max(1);
    let h = size.1.max(1);
    if monitors.is_empty() {
        let (x, y) = clamp_into_rect(saved, (w, h), game);
        let recovered = (x - saved.0).abs() > 4 || (y - saved.1).abs() > 4;
        return ResolvedPos {
            x,
            y,
            status: if recovered {
                PlacementStatus::RecoveredFromOffScreen
            } else {
                PlacementStatus::Normal
            },
        };
    }

    let on_any_monitor = monitors
        .iter()
        .any(|m| rect_visibly_overlaps(saved, (w, h), (m.x, m.y, m.width, m.height)));
    let vis_game = visible_game_rect(game, monitors);

    // 1. Saved rect does not visibly intersect ANY real connected physical monitor
    //    (e.g., 1920x1080 coords after switching to 1280x720, disconnected monitor, or staggered
    //    dual-monitor dead space). Temporarily contain inside the visible game/monitor area.
    if !on_any_monitor {
        let (x, y) = clamp_into_visible_game(saved, (w, h), game, monitors);
        return ResolvedPos {
            x,
            y,
            status: PlacementStatus::RecoveredFromOffScreen,
        };
    }

    // 2. Fullscreen-like game on the SAME monitor as the saved overlay (works on BOTH single-monitor
    //    AND multi-monitor setups!): require full containment inside `vis_game` (recovering both totally
    //    outside coords like (1500,820) AND partially clipped coords like (1248,690) on 720p),
    //    while preserving overlays intentionally placed on a DIFFERENT physical monitor!
    let game_mon = best_overlapping_monitor((vis_game.0, vis_game.1), (vis_game.2.max(1), vis_game.3.max(1)), monitors);
    let overlay_mon = best_overlapping_monitor(saved, (w, h), monitors);
    let on_game_monitor = game_mon.is_some() && overlay_mon == game_mon;
    if !allow_outside_game && game_is_fullscreen_like && on_game_monitor {
        let (cx, cy) = clamp_into_visible_game(saved, (w, h), game, monitors);
        if (cx - saved.0).abs() > 4 || (cy - saved.1).abs() > 4 {
            let status = if all_corners_on_monitors(saved, (w, h), monitors) {
                PlacementStatus::RecoveredOutsideGame
            } else {
                PlacementStatus::RecoveredFromOffScreen
            };
            return ResolvedPos { x: cx, y: cy, status };
        }
        return ResolvedPos {
            x: cx,
            y: cy,
            status: PlacementStatus::Normal,
        };
    }

    // 3. Ensure no corner hangs off into dead space outside all physical monitors.
    let (final_x, final_y, nudged_from_void) = if all_corners_on_monitors(saved, (w, h), monitors) {
        (saved.0, saved.1, false)
    } else if let Some(best) = overlay_mon {
        let target_rect = if !allow_outside_game && game_is_fullscreen_like && Some(best) == game_mon {
            vis_game
        } else {
            (best.x, best.y, best.width, best.height)
        };
        let (cx, cy) = clamp_into_rect(saved, (w, h), target_rect);
        let moved = (cx - saved.0).abs() > 4 || (cy - saved.1).abs() > 4;
        (cx, cy, moved)
    } else {
        let (cx, cy) = clamp_into_visible_game(saved, (w, h), game, monitors);
        (cx, cy, true)
    };

    // 4. Classify final placement relative to visible `vis_game`.
    let status = if nudged_from_void {
        PlacementStatus::RecoveredFromOffScreen
    } else if rect_visibly_overlaps((final_x, final_y), (w, h), vis_game) {
        PlacementStatus::Normal
    } else {
        PlacementStatus::OnOtherMonitorOrOutsideGame
    };

    ResolvedPos {
        x: final_x,
        y: final_y,
        status,
    }
}

/// Live helper for overlay renderers: resolves custom position against real monitors and
/// optionally records the result for automatic diagnostics.
pub fn resolve_custom_overlay_position_live(
    id: Option<OverlayId>,
    saved: (i32, i32),
    size: (i32, i32),
    size_sig: u32,
    game: (i32, i32, i32, i32),
    game_win: Option<WindowRect>,
    allow_outside_game: bool,
) -> ResolvedPos {
    let monitors = cached_monitor_rects();
    let fs_like = game_win.is_some_and(|w| is_game_window_fullscreen_like(w, &monitors));
    let resolved = resolve_custom_overlay_position(
        saved,
        size,
        game,
        fs_like,
        allow_outside_game,
        &monitors,
    );
    if let Some(overlay_id) = id {
        record_overlay_placement(
            overlay_id,
            resolved.status,
            saved,
            (resolved.x, resolved.y),
            size,
            size_sig,
        );
    }
    resolved
}

/// Automatically pulls ONLY off-screen / barely-peeking custom widget positions back
/// into the visible physical monitor area after a resolution change or monitor disconnect,
/// while preserving the exact positions of every widget that is already visible on any
/// connected monitor (and preserving `-1` automatic default sentinels).
/// Returns the number of widgets recovered.
pub fn recover_offscreen_overlay_positions(
    cfg: &mut crate::config::Config,
    monitors: &[MonitorSnap],
    target_rect: (i32, i32, i32, i32),
) -> usize {
    recover_offscreen_overlay_positions_for_slots(cfg, monitors, target_rect, &[], None)
}

/// Live variant of `recover_offscreen_overlay_positions` that uses fresh rendered overlay
/// dimensions (when `size_sig` matches the current config) for exact clipping checks.
pub fn recover_offscreen_overlay_positions_live(
    cfg: &mut crate::config::Config,
    monitors: &[MonitorSnap],
    target_rect: (i32, i32, i32, i32),
) -> usize {
    let recorded = recorded_placements_snapshot();
    recover_offscreen_overlay_positions_for_slots(cfg, monitors, target_rect, &recorded, None)
}

pub fn recover_offscreen_overlay_positions_with_recorded(
    cfg: &mut crate::config::Config,
    monitors: &[MonitorSnap],
    target_rect: (i32, i32, i32, i32),
    recorded: &[RecordedPlacement],
) -> usize {
    recover_offscreen_overlay_positions_for_slots(cfg, monitors, target_rect, recorded, None)
}

/// Reconciles ONLY overlays whose actual rendered dimensions are now known (`recorded` with matching
/// `overlay_size_signature`). Rescues widgets that were severely clipped at cold start / profile
/// switch (when the conservative cold-start check couldn't know their exact rendered size yet)
/// without ever shifting unrendered or legitimately placed near-edge widgets.
pub fn reconcile_recorded_clipped_placements(
    cfg: &mut crate::config::Config,
    monitors: &[MonitorSnap],
    target_rect: (i32, i32, i32, i32),
    recorded: &[RecordedPlacement],
) -> usize {
    let mut slots: Vec<OverlayPosSlot> = Vec::new();
    for rec in recorded {
        if rec.size.0 >= 16
            && rec.size.1 >= 16
            && rec.size_sig != 0
            && rec.size_sig == overlay_size_signature(cfg, rec.id)
        {
            if let Some(slot) = OverlayPosSlot::from_overlay_id(rec.id) {
                if !slots.contains(&slot) {
                    slots.push(slot);
                }
            }
        }
    }
    if slots.is_empty() {
        return 0;
    }
    recover_offscreen_overlay_positions_for_slots(cfg, monitors, target_rect, recorded, Some(&slots))
}

pub fn recover_offscreen_overlay_positions_for_slots(
    cfg: &mut crate::config::Config,
    monitors: &[MonitorSnap],
    target_rect: (i32, i32, i32, i32),
    recorded: &[RecordedPlacement],
    only_slots: Option<&[OverlayPosSlot]>,
) -> usize {
    let allow_slot = |slot: OverlayPosSlot| -> bool {
        only_slots.is_none_or(|list| list.contains(&slot))
    };
    let valid_monitors: Vec<MonitorSnap> = monitors
        .iter()
        .copied()
        .filter(|m| m.width > 0 && m.height > 0)
        .collect();
    if valid_monitors.is_empty() {
        return 0;
    }

    let vis_target = visible_game_rect(target_rect, &valid_monitors);
    let (gx, gy, gw, gh) = vis_target;
    let safe_coord = |v: i32| if v == -1 { -2 } else { v };
    let mut moved = 0usize;

    // Precompute `(visibility_check_size, clamp_size)` before taking mutable borrows on fields.
    // When fresh live rendered dimensions exist for the current config signature, check exact
    // containment; otherwise use a conservative anchor footprint so legitimately placed near-edge
    // widgets narrower/shorter than worst-case estimates are NEVER falsely shifted.
    let size_entry = |id: OverlayId| -> (OverlayId, (i32, i32), (i32, i32)) {
        let est = crate::diagnostics::estimated_overlay_size(cfg, id);
        let est = (est.0.max(16), est.1.max(16));
        let sig = overlay_size_signature(cfg, id);
        if let Some(rec) = recorded.iter().find(|r| r.id == id && r.size_sig == sig) {
            if rec.size.0 >= 16 && rec.size.1 >= 16 {
                return (id, rec.size, rec.size);
            }
        }
        let check = (
            (est.0 / 2).clamp(48, 96).min(est.0),
            (est.1 / 2).clamp(32, 64).min(est.1),
        );
        (id, check, est)
    };
    let sizes: [(OverlayId, (i32, i32), (i32, i32)); 17] = [
        size_entry(OverlayId::Map),
        size_entry(OverlayId::Timer),
        size_entry(OverlayId::ChaseTimer),
        size_entry(OverlayId::Ds),
        size_entry(OverlayId::TeammatePerks),
        size_entry(OverlayId::Streak),
        size_entry(OverlayId::HexTracker),
        size_entry(OverlayId::SwfParty),
        size_entry(OverlayId::EventTimers),
        size_entry(OverlayId::SpinWheel),
        size_entry(OverlayId::WinLoss),
        size_entry(OverlayId::Scoreboard),
        size_entry(OverlayId::Scrims),
        size_entry(OverlayId::Tournament),
        size_entry(OverlayId::Broadcast),
        size_entry(OverlayId::EventCountdown),
        size_entry(OverlayId::Ladder),
    ];
    let size_of = |id: OverlayId| -> ((i32, i32), (i32, i32)) {
        sizes
            .iter()
            .find(|(sid, _, _)| *sid == id)
            .map_or(((96, 50), (240, 100)), |(_, chk, cl)| (*chk, *cl))
    };

    let recover_pair = |x_ref: &mut i32,
                        y_ref: &mut i32,
                        check_size: (i32, i32),
                        clamp_size: (i32, i32),
                        default_xy: (i32, i32),
                        moved: &mut usize| {
        if *x_ref == -1 && *y_ref == -1 {
            return;
        }
        let sx = if *x_ref != -1 { *x_ref } else { default_xy.0 };
        let sy = if *y_ref != -1 { *y_ref } else { default_xy.1 };
        if all_corners_on_monitors((sx, sy), check_size, &valid_monitors) {
            return;
        }
        let (nx, ny) =
            if let Some(mon) = best_overlapping_monitor((sx, sy), clamp_size, &valid_monitors) {
                clamp_into_rect((sx, sy), clamp_size, (mon.x, mon.y, mon.width, mon.height))
            } else {
                clamp_into_visible_game((sx, sy), clamp_size, vis_target, &valid_monitors)
            };
        let mut slot_changed = false;
        if *x_ref != -1 {
            let cx = safe_coord(nx);
            if *x_ref != cx {
                *x_ref = cx;
                slot_changed = true;
            }
        }
        if *y_ref != -1 {
            let cy = safe_coord(ny);
            if *y_ref != cy {
                *y_ref = cy;
                slot_changed = true;
            }
        }
        if slot_changed {
            *moved += 1;
        }
    };

    if allow_slot(OverlayPosSlot::Map) && cfg.map_corner_preset == 0 {
        let (chk, sz) = size_of(OverlayId::Map);
        recover_pair(&mut cfg.map.x, &mut cfg.map.y, chk, sz, (gx, gy), &mut moved);
    }
    if allow_slot(OverlayPosSlot::Timer) {
        let (chk, sz) = size_of(OverlayId::Timer);
        recover_pair(
            &mut cfg.timer.x,
            &mut cfg.timer.y,
            chk,
            sz,
            (gx + (gw - sz.0) / 2, gy + 14),
            &mut moved,
        );
    }
    if allow_slot(OverlayPosSlot::ChaseTimer) {
        let (chk, sz) = size_of(OverlayId::ChaseTimer);
        recover_pair(
            &mut cfg.chase_timer.x,
            &mut cfg.chase_timer.y,
            chk,
            sz,
            (gx + (gw - sz.0) / 2, gy + 32),
            &mut moved,
        );
    }
    if allow_slot(OverlayPosSlot::Ds) && cfg.ds_position_mode == 2 {
        let (chk, sz) = size_of(OverlayId::Ds);
        recover_pair(
            &mut cfg.ds.x,
            &mut cfg.ds.y,
            chk,
            sz,
            (gx + 16, gy + gh / 3),
            &mut moved,
        );
    }
    if allow_slot(OverlayPosSlot::TeammatePerks) {
        let (chk, sz) = size_of(OverlayId::TeammatePerks);
        recover_pair(
            &mut cfg.teammate_perks.x,
            &mut cfg.teammate_perks.y,
            chk,
            sz,
            (gx + 180, gy + gh / 3),
            &mut moved,
        );
    }
    if allow_slot(OverlayPosSlot::Streak) {
        let (chk, sz) = size_of(OverlayId::Streak);
        if !cfg.streak_anchor_right {
            recover_pair(
                &mut cfg.streak.x,
                &mut cfg.streak.y,
                chk,
                sz,
                (gx + (gw - sz.0 - 16).max(0), gy + 16),
                &mut moved,
            );
        } else if cfg.streak.y != -1 {
            // Right-anchored streak uses target X automatically, but a custom Y can still drift off-screen.
            let anchored_x = gx + (gw - sz.0 - cfg.streak_right_margin).max(0);
            if !all_corners_on_monitors((anchored_x, cfg.streak.y), chk, &valid_monitors) {
                let (_, ny) = clamp_into_visible_game(
                    (anchored_x, cfg.streak.y),
                    sz,
                    vis_target,
                    &valid_monitors,
                );
                let cy = safe_coord(ny);
                if cfg.streak.y != cy {
                    cfg.streak.y = cy;
                    moved += 1;
                }
            }
        }
    }
    if allow_slot(OverlayPosSlot::HexTracker) {
        let (chk, sz) = size_of(OverlayId::HexTracker);
        recover_pair(
            &mut cfg.hex_x,
            &mut cfg.hex_y,
            chk,
            sz,
            (gx + (gw - sz.0 - 16).max(0), gy + gh / 3),
            &mut moved,
        );
    }
    if allow_slot(OverlayPosSlot::SwfParty) {
        let (chk, sz) = size_of(OverlayId::SwfParty);
        recover_pair(
            &mut cfg.swf_party.x,
            &mut cfg.swf_party.y,
            chk,
            sz,
            (gx + 16, gy + 16),
            &mut moved,
        );
    }
    if allow_slot(OverlayPosSlot::EventTimers) {
        let (chk, sz) = size_of(OverlayId::EventTimers);
        recover_pair(
            &mut cfg.ot_suite.event_timers.pos.x,
            &mut cfg.ot_suite.event_timers.pos.y,
            chk,
            sz,
            (gx + 28, gy + 220),
            &mut moved,
        );
    }
    if allow_slot(OverlayPosSlot::SpinWheel) {
        let (chk, sz) = size_of(OverlayId::SpinWheel);
        recover_pair(
            &mut cfg.ot_suite.spin_wheel.pos.x,
            &mut cfg.ot_suite.spin_wheel.pos.y,
            chk,
            sz,
            (gx + (gw - sz.0) / 2, gy + (gh - sz.1) / 2),
            &mut moved,
        );
    }
    if allow_slot(OverlayPosSlot::WinLoss) {
        let (chk, sz) = size_of(OverlayId::WinLoss);
        recover_pair(
            &mut cfg.ot_suite.win_loss.pos.x,
            &mut cfg.ot_suite.win_loss.pos.y,
            chk,
            sz,
            (gx + (gw - sz.0 - 16).max(0), gy + 170),
            &mut moved,
        );
    }
    if allow_slot(OverlayPosSlot::Scoreboard) {
        let (chk, sz) = size_of(OverlayId::Scoreboard);
        recover_pair(
            &mut cfg.ot_suite.scoreboard.pos.x,
            &mut cfg.ot_suite.scoreboard.pos.y,
            chk,
            sz,
            (gx + (gw - sz.0) / 2, gy + 18),
            &mut moved,
        );
    }
    if allow_slot(OverlayPosSlot::Scrims) {
        let (chk, sz) = size_of(OverlayId::Scrims);
        recover_pair(
            &mut cfg.ot_suite.scrims.pos.x,
            &mut cfg.ot_suite.scrims.pos.y,
            chk,
            sz,
            (gx + (gw - sz.0 - 16).max(0), gy + 274),
            &mut moved,
        );
    }
    if allow_slot(OverlayPosSlot::Tournament) {
        let (chk, sz) = size_of(OverlayId::Tournament);
        recover_pair(
            &mut cfg.ot_suite.tournament.pos.x,
            &mut cfg.ot_suite.tournament.pos.y,
            chk,
            sz,
            (gx + (gw - sz.0) / 2, gy + 92),
            &mut moved,
        );
    }
    if allow_slot(OverlayPosSlot::Broadcast) {
        let (chk, sz) = size_of(OverlayId::Broadcast);
        recover_pair(
            &mut cfg.ot_suite.broadcast.pos.x,
            &mut cfg.ot_suite.broadcast.pos.y,
            chk,
            sz,
            (gx + (gw - sz.0) / 2, gy + 18),
            &mut moved,
        );
    }
    if allow_slot(OverlayPosSlot::EventCountdown) {
        let (chk, sz) = size_of(OverlayId::EventCountdown);
        recover_pair(
            &mut cfg.ot_suite.countdown.pos.x,
            &mut cfg.ot_suite.countdown.pos.y,
            chk,
            sz,
            (gx + 28, gy + (gh - sz.1 - 16).max(0)),
            &mut moved,
        );
    }
    if allow_slot(OverlayPosSlot::Ladder) {
        let (chk, sz) = size_of(OverlayId::Ladder);
        recover_pair(
            &mut cfg.ot_suite.ladder.pos.x,
            &mut cfg.ot_suite.ladder.pos.y,
            chk,
            sz,
            (gx + (gw - sz.0 - 16).max(0), gy + 120),
            &mut moved,
        );
    }

    if moved > 0 {
        cfg.sync_active_profile_snapshot();
    }
    moved
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mon(x: i32, y: i32, width: i32, height: i32, primary: bool) -> MonitorSnap {
        MonitorSnap { x, y, width, height, dpi_x: 96, primary }
    }

    #[test]
    fn single_monitor_720p_recovers_1080p_custom_position_into_game_bounds() {
        let monitors = [mon(0, 0, 1280, 720, true)];
        let game = (0, 0, 1280, 720);
        let res = resolve_custom_overlay_position(
            (1500, 820),
            (300, 120),
            game,
            true,
            false,
            &monitors,
        );
        assert_eq!(res.status, PlacementStatus::RecoveredFromOffScreen);
        assert_eq!((res.x, res.y), (980, 600));
    }

    #[test]
    fn single_monitor_1080p_with_720p_fullscreen_game_recovers_outside_game() {
        let monitors = [mon(0, 0, 1920, 1080, true)];
        let game = (0, 0, 1280, 720);
        let res = resolve_custom_overlay_position(
            (1500, 820),
            (300, 120),
            game,
            true,
            false,
            &monitors,
        );
        assert_eq!(res.status, PlacementStatus::RecoveredOutsideGame);
        assert_eq!((res.x, res.y), (980, 600));

        // Same setup with windowed DBD (`game_is_fullscreen_like = false`) respects desktop placement.
        let win_res = resolve_custom_overlay_position(
            (1500, 820),
            (300, 120),
            (100, 100, 1280, 720),
            false,
            false,
            &monitors,
        );
        assert_eq!(win_res.status, PlacementStatus::OnOtherMonitorOrOutsideGame);
        assert_eq!((win_res.x, win_res.y), (1500, 820));
    }

    #[test]
    fn staggered_dual_monitor_recovers_dead_space_but_preserves_second_monitor() {
        // Primary monitor shrank to 1280x720 beside a 1920x1080 secondary monitor.
        let monitors = [
            mon(0, 0, 1280, 720, true),
            mon(1280, 0, 1920, 1080, false),
        ];
        let game = (0, 0, 1280, 720);

        // (200, 900) lies inside the virtual screen bounding box (0..3200 x 0..1080)
        // yet is in invisible dead space below Monitor 1!
        let dead = resolve_custom_overlay_position(
            (200, 900),
            (300, 120),
            game,
            true,
            false,
            &monitors,
        );
        assert_eq!(dead.status, PlacementStatus::RecoveredFromOffScreen);
        assert_eq!((dead.x, dead.y), (200, 600));

        // (1500, 820) sits cleanly on Monitor 2 -> preserved, flagged for Diagnostics 1-click bring-in.
        let m2 = resolve_custom_overlay_position(
            (1500, 820),
            (300, 120),
            game,
            true,
            false,
            &monitors,
        );
        assert_eq!(m2.status, PlacementStatus::OnOtherMonitorOrOutsideGame);
        assert_eq!((m2.x, m2.y), (1500, 820));
    }

    #[test]
    fn negative_left_monitor_coordinates_are_preserved_cleanly() {
        let monitors = [
            mon(-1920, 0, 1920, 1080, false),
            mon(0, 0, 1920, 1080, true),
        ];
        let game_left = (-1920, 0, 1920, 1080);
        let inside = resolve_custom_overlay_position(
            (-1800, 100),
            (280, 120),
            game_left,
            true,
            false,
            &monitors,
        );
        assert_eq!(inside.status, PlacementStatus::Normal);
        assert_eq!((inside.x, inside.y), (-1800, 100));

        let game_right = (0, 0, 1920, 1080);
        let on_other = resolve_custom_overlay_position(
            (-1800, 100),
            (280, 120),
            game_right,
            true,
            false,
            &monitors,
        );
        assert_eq!(on_other.status, PlacementStatus::OnOtherMonitorOrOutsideGame);
        assert_eq!((on_other.x, on_other.y), (-1800, 100));
    }

    #[test]
    fn partially_clipped_overlay_is_nudged_fully_onto_monitor() {
        let monitors = [mon(0, 0, 1280, 720, true)];
        let game = (0, 0, 1280, 720);
        let clipped = resolve_custom_overlay_position(
            (1100, 650),
            (300, 120),
            game,
            true,
            false,
            &monitors,
        );
        assert_eq!(clipped.status, PlacementStatus::RecoveredFromOffScreen);
        assert_eq!((clipped.x, clipped.y), (980, 600));
    }

    #[test]
    fn edit_mode_does_not_force_snap_visible_overlay_back_into_game() {
        let monitors = [mon(0, 0, 1920, 1080, true)];
        let game = (0, 0, 1280, 720);
        let res = resolve_custom_overlay_position(
            (1500, 820),
            (300, 120),
            game,
            true,
            true,
            &monitors,
        );
        assert_eq!((res.x, res.y), (1500, 820));
        assert_eq!(res.status, PlacementStatus::OnOtherMonitorOrOutsideGame);
    }

    #[test]
    fn partial_720p_clip_and_dual_monitor_same_monitor_fullscreen_are_both_contained() {
        // H6: 1080p desktop, 720p fullscreen-like game, overlay (320x76) at (1248, 690)
        // only overlaps game by 32x30px -> MUST be fully contained inside (0,0,1280,720)!
        let single = [mon(0, 0, 1920, 1080, true)];
        let game720 = (0, 0, 1280, 720);
        let partial = resolve_custom_overlay_position(
            (1248, 690),
            (320, 76),
            game720,
            true,
            false,
            &single,
        );
        assert_eq!(partial.status, PlacementStatus::RecoveredOutsideGame);
        assert_eq!((partial.x, partial.y), (960, 644));

        // H7: Same 720p game on primary 1080p monitor WITH a secondary monitor on the left!
        let dual = [
            mon(-1920, 0, 1920, 1080, false),
            mon(0, 0, 1920, 1080, true),
        ];
        // Overlay on SAME primary monitor outside 720p game -> recovered cleanly into 720p game!
        let same_mon = resolve_custom_overlay_position(
            (1500, 820),
            (320, 76),
            game720,
            true,
            false,
            &dual,
        );
        assert_eq!(same_mon.status, PlacementStatus::RecoveredOutsideGame);
        assert_eq!((same_mon.x, same_mon.y), (960, 644));

        // Overlay intentionally placed on SECONDARY left monitor -> preserved untouched!
        let sec_mon = resolve_custom_overlay_position(
            (-1800, 120),
            (320, 76),
            game720,
            true,
            false,
            &dual,
        );
        assert_eq!(sec_mon.status, PlacementStatus::OnOtherMonitorOrOutsideGame);
        assert_eq!((sec_mon.x, sec_mon.y), (-1800, 120));
    }

    #[test]
    fn partially_offscreen_windowed_game_recovery_stays_inside_physical_monitor() {
        let monitors = [mon(0, 0, 1280, 720, true)];
        // Windowed DBD dragged partially off-screen right/bottom on a 1280x720 monitor.
        let game = (400, 40, 1280, 720);
        let res = resolve_custom_overlay_position(
            (1500, 820),
            (300, 120),
            game,
            false,
            false,
            &monitors,
        );
        assert_eq!(res.status, PlacementStatus::RecoveredFromOffScreen);
        assert!(res.x >= 400 && res.x + 300 <= 1280, "x={} must lie inside visible monitor", res.x);
        assert!(res.y >= 40 && res.y + 120 <= 720, "y={} must lie inside visible monitor", res.y);
        assert_eq!((res.x, res.y), (980, 600));

        // Narrow 100px visible sliver of game window: overlay wider than sliver MUST still stay inside monitor!
        let sliver_game = (1180, 100, 1280, 720);
        let sliver_res = resolve_custom_overlay_position(
            (1600, 820),
            (300, 120),
            sliver_game,
            false,
            false,
            &monitors,
        );
        assert!(sliver_res.x >= 0 && sliver_res.x + 300 <= 1280);
        assert!(sliver_res.y >= 0 && sliver_res.y + 120 <= 720);
    }

    #[test]
    fn recover_offscreen_overlay_positions_returns_lost_widgets_and_preserves_visible_ones() {
        let mut cfg = crate::config::Config::default();
        // Widget 1: Map on secondary monitor (2200, 140) -> off-screen after disconnect!
        cfg.map_corner_preset = 0;
        cfg.map.x = 2200;
        cfg.map.y = 140;
        // Widget 2: Timer safely inside primary 1280x720 -> MUST stay untouched!
        cfg.timer.x = 120;
        cfg.timer.y = 48;
        // Widget 3: Hex on negative left monitor (-1700, 200) -> off-screen after disconnect!
        cfg.hex_x = -1700;
        cfg.hex_y = 200;
        // Widget 4: Right-anchored Streak with Y=1200 after 1440p -> 720p shrink!
        cfg.streak_anchor_right = true;
        cfg.streak.y = 1200;
        // Widget 5: Pablo at default sentinel (-1, -1) -> MUST stay (-1, -1)!
        cfg.chase_timer.x = -1;
        cfg.chase_timer.y = -1;

        // While all 3 monitors exist, nothing moves.
        let three_mons = [
            mon(-1920, 0, 1920, 1080, false),
            mon(0, 0, 2560, 1440, true),
            mon(2560, 0, 1920, 1080, false),
        ];
        // Map at 2200+348=2548<=2560, Streak at 1200+120=1320<=1440, Hex on left monitor.
        assert_eq!(
            recover_offscreen_overlay_positions(&mut cfg, &three_mons, (0, 0, 2560, 1440)),
            0
        );

        // Empty monitor list (e.g. standby/TDR) MUST never touch saved positions.
        assert_eq!(
            recover_offscreen_overlay_positions(&mut cfg, &[], (0, 0, 1280, 720)),
            0
        );
        assert_eq!((cfg.map.x, cfg.map.y), (2200, 140));

        // Disconnect side monitors AND shrink primary to 1280x720!
        let single_720 = [mon(0, 0, 1280, 720, true)];
        let recovered =
            recover_offscreen_overlay_positions(&mut cfg, &single_720, (0, 0, 1280, 720));
        assert_eq!(recovered, 3, "expected Map, Hex, and Streak Y to be recovered");

        // Lost widgets are now cleanly inside 1280x720:
        assert!(cfg.map.x >= 0 && cfg.map.x + 320 <= 1280, "map.x={}", cfg.map.x);
        assert!(cfg.map.y >= 0 && cfg.map.y + 348 <= 720, "map.y={}", cfg.map.y);
        assert!(cfg.hex_x >= 0 && cfg.hex_x + 240 <= 1280, "hex_x={}", cfg.hex_x);
        assert!(cfg.hex_y >= 0 && cfg.hex_y + 160 <= 720, "hex_y={}", cfg.hex_y);
        assert!(cfg.streak.y >= 0 && cfg.streak.y + 120 <= 720, "streak.y={}", cfg.streak.y);
        assert!(cfg.streak_anchor_right, "right-anchor mode must be preserved");

        // Healthy on-screen widget & automatic sentinel widget are 100% preserved:
        assert_eq!((cfg.timer.x, cfg.timer.y), (120, 48));
        assert_eq!((cfg.chase_timer.x, cfg.chase_timer.y), (-1, -1));

        // Second pass is idempotent (0 moved).
        assert_eq!(
            recover_offscreen_overlay_positions(&mut cfg, &single_720, (0, 0, 1280, 720)),
            0
        );
    }

    #[test]
    fn recover_offscreen_preserves_near_edge_visible_widgets_and_uses_live_recorded_sizes() {
        let mon_1080 = [mon(0, 0, 1920, 1080, true)];
        let mut cfg = crate::config::Config::default();
        // Legitimate near-edge placements for widgets narrower/shorter than worst-case estimates:
        // e.g. 240x240 map at (1660, 820), 220x76 Nano timer at (1680, 100), 80px streak at y=980.
        cfg.map_corner_preset = 0;
        cfg.map.x = 1660;
        cfg.map.y = 820;
        cfg.timer.x = 1680;
        cfg.timer.y = 100;
        cfg.streak_anchor_right = true;
        cfg.streak.y = 980;
        // Barely-peeking / ungrabbable Hex widget on right edge (only 10px visible) MUST be rescued!
        cfg.hex_x = 1910;
        cfg.hex_y = 500;

        let moved = recover_offscreen_overlay_positions(&mut cfg, &mon_1080, (0, 0, 1920, 1080));
        assert_eq!(moved, 1, "only barely-peeking Hex should move, preserving near-edge visible widgets");
        assert_eq!((cfg.map.x, cfg.map.y), (1660, 820));
        assert_eq!((cfg.timer.x, cfg.timer.y), (1680, 100));
        assert_eq!(cfg.streak.y, 980);
        assert!(cfg.hex_x >= 0 && cfg.hex_x + 240 <= 1920, "hex_x={}", cfg.hex_x);

        // When exact live rendered dimensions are recorded (220x76 Timer), (1680, 100) stays untouched
        // while a genuinely clipped (1800, 100) timer is nudged cleanly to (1700, 100).
        let sig = overlay_size_signature(&cfg, OverlayId::Timer);
        let rec = [RecordedPlacement {
            id: OverlayId::Timer,
            status: PlacementStatus::Normal,
            saved_xy: (1680, 100),
            resolved_xy: (1680, 100),
            size: (220, 76),
            size_sig: sig,
        }];
        assert_eq!(
            recover_offscreen_overlay_positions_with_recorded(&mut cfg, &mon_1080, (0, 0, 1920, 1080), &rec),
            0
        );
        cfg.timer.x = 1800;
        assert_eq!(
            recover_offscreen_overlay_positions_with_recorded(&mut cfg, &mon_1080, (0, 0, 1920, 1080), &rec),
            1
        );
        assert_eq!((cfg.timer.x, cfg.timer.y), (1700, 100));
    }
}
