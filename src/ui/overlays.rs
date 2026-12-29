use super::*;
use crate::ui::runtime::{
    CrosshairRenderKey, DsRenderKey, HexRenderKey, PabloBackdropKey, PabloRenderKey,
    StreakRenderKey, SwfPartyRenderKey, TimerRenderKey, TpRenderKey,
};

type ScreenRect = (i32, i32, i32, i32);
type MapFrameCacheEntry = (Arc<tiny_skia::Pixmap>, i32, i32, Vec<crate::glass_scene::Surface>);
type MapCacheEntry = (MapRenderKey, usize, Vec<Option<MapFrameCacheEntry>>);
type PabloBackdropCacheEntry = (PabloBackdropKey, tiny_skia::Pixmap, Vec<crate::glass_scene::Surface>);
type PabloRenderCacheEntry = (PabloRenderKey, Arc<tiny_skia::Pixmap>, i32, i32, Vec<crate::glass_scene::Surface>);
type TimerCacheEntry = (TimerRenderKey, Arc<tiny_skia::Pixmap>, i32, i32, Vec<crate::glass_scene::Surface>);
type DsCacheEntry = (DsRenderKey, Option<(Arc<tiny_skia::Pixmap>, i32, i32, Vec<crate::glass_scene::Surface>)>);
type StreakCacheEntry = (StreakRenderKey, Arc<tiny_skia::Pixmap>, i32, i32, Vec<crate::glass_scene::Surface>);
type CrosshairCacheEntry = (CrosshairRenderKey, Arc<tiny_skia::Pixmap>, i32, i32);
type HexCacheEntry = (HexRenderKey, Option<Arc<tiny_skia::Pixmap>>, i32, i32, Vec<crate::glass_scene::Surface>);
type SwfPartyCacheEntry = (SwfPartyRenderKey, Option<Arc<tiny_skia::Pixmap>>, i32, i32, Vec<crate::glass_scene::Surface>);
type TpRenderedEntry = (Arc<tiny_skia::Pixmap>, i32, i32, Vec<crate::glass_scene::Surface>, Vec<ScreenRect>);
type TpCacheEntry = (TpRenderKey, Option<TpRenderedEntry>);
type DsPushResult = (Option<Vec<ScreenRect>>, u8);

/// Engine-thread-only overlay rasterization caches.
/// Keeping these outside `SharedRuntime` eliminates write-lock contention during
/// software (`tiny_skia`) rendering so UI, TabWorker, and Bloodweb can read concurrently.
#[derive(Default)]
pub(in crate::ui) struct OverlayRenderCaches {
    pub(in crate::ui) ds_rects_cache_key: Option<(u8, i32, i32, u32, u32, i32, bool)>,
    pub(in crate::ui) map_render_cache: Option<MapCacheEntry>,
    pub(in crate::ui) pablo_backdrop_cache: Option<PabloBackdropCacheEntry>,
    pub(in crate::ui) pablo_render_cache: Option<PabloRenderCacheEntry>,
    pub(in crate::ui) timer_render_cache: Option<TimerCacheEntry>,
    pub(in crate::ui) ds_render_cache: Option<DsCacheEntry>,
    pub(in crate::ui) streak_render_cache: Option<StreakCacheEntry>,
    pub(in crate::ui) crosshair_render_cache: Option<CrosshairCacheEntry>,
    pub(in crate::ui) hex_render_cache: Option<HexCacheEntry>,
    pub(in crate::ui) swf_party_render_cache: Option<SwfPartyCacheEntry>,
    pub(in crate::ui) tp_render_cache: Option<TpCacheEntry>,
    pub(in crate::ui) ot_suite_cache: HashMap<OverlayId, (u64, Option<Arc<tiny_skia::Pixmap>>, i32, i32)>,
}

impl OverlayRenderCaches {
    /// Clears all rasterized overlay & resolved-position caches so display topology switches,
    /// Windowed↔Fullscreen transitions, and manual restarts always re-evaluate physical monitor placement.
    pub(in crate::ui) fn clear_all(&mut self) {
        self.ds_rects_cache_key = None;
        self.map_render_cache = None;
        self.pablo_backdrop_cache = None;
        self.pablo_render_cache = None;
        self.timer_render_cache = None;
        self.ds_render_cache = None;
        self.streak_render_cache = None;
        self.crosshair_render_cache = None;
        self.hex_render_cache = None;
        self.swf_party_render_cache = None;
        self.tp_render_cache = None;
        self.ot_suite_cache.clear();
    }
}

fn ot_suite_hash_common<H: std::hash::Hash>(
    id: OverlayId,
    pos: &crate::config::OverlayPos,
    studio: bool,
    edit: bool,
    lang: UiLang,
    game: Option<WindowRect>,
    desktop: (i32, i32, i32, i32),
    extra: H,
) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    id.hash(&mut h);
    (pos.x, pos.y, pos.scale, pos.enabled).hash(&mut h);
    studio.hash(&mut h);
    edit.hash(&mut h);
    lang.hash(&mut h);
    game.map(|g| (g.x, g.y, g.width, g.height)).hash(&mut h);
    desktop.hash(&mut h);
    extra.hash(&mut h);
    h.finish()
}

/// Builds OverlayUpdate entries for all 9 Wave 2 OverlayTools-exclusive overlays.
/// Clean Theme Isolation: whenever `cfg.ui_theme != UiTheme::OverlayTools`, ALL 9 overlays are
/// unconditionally forced hidden (`visible: false, pixmap: None`), even in HUD Editor / Move HUD!
pub(in crate::ui) fn build_ot_suite_overlay_updates(
    s: &SharedRuntime,
    caches: &mut OverlayRenderCaches,
    allow_vis: bool,
    game: Option<WindowRect>,
    now: Instant,
    now_unix: i64,
) -> Vec<OverlayUpdate> {
    build_ot_suite_overlay_updates_with_desktop(
        s,
        caches,
        allow_vis,
        game,
        virtual_screen_bounds(),
        now,
        now_unix,
    )
}

pub(in crate::ui) fn build_ot_suite_overlay_updates_with_desktop(
    s: &SharedRuntime,
    caches: &mut OverlayRenderCaches,
    allow_vis: bool,
    game: Option<WindowRect>,
    desktop: (i32, i32, i32, i32),
    now: Instant,
    now_unix: i64,
) -> Vec<OverlayUpdate> {
    const OT_IDS: [OverlayId; 9] = [
        OverlayId::EventTimers,
        OverlayId::SpinWheel,
        OverlayId::WinLoss,
        OverlayId::Scoreboard,
        OverlayId::Scrims,
        OverlayId::Tournament,
        OverlayId::Broadcast,
        OverlayId::EventCountdown,
        OverlayId::Ladder,
    ];
    let excl = s.cfg.exclude_from_capture;
    let edit = s.any_edit_mode();
    let studio = s.layout_studio_mode;

    if !s.cfg.ui_theme.is_overlay_tools() {
        caches.ot_suite_cache.clear();
        return OT_IDS
            .into_iter()
            .map(|id| OverlayUpdate {
                id,
                visible: false,
                x: 0,
                y: 0,
                opacity: 255,
                edit_mode: false,
                exclude_from_capture: excl,
                surfaces: Vec::new(),
                pixmap: None,
            })
            .collect();
    }

    let active_game = s.hud_window(game);
    let bounds = game_bounds(active_game);
    let root = crate::resolve_project_root();
    let mut out = Vec::with_capacity(OT_IDS.len());

    let mut push_one = |id: OverlayId,
                        pos: &crate::config::OverlayPos,
                        title_ru: &str,
                        title_en: &str,
                        default_xy: (i32, i32),
                        sig: u64,
                        render_fn: &mut dyn FnMut() -> Option<tiny_skia::Pixmap>| {
        let want = allow_vis && (pos.enabled || studio);
        if !want {
            caches.ot_suite_cache.remove(&id);
            out.push(OverlayUpdate {
                id,
                visible: false,
                x: 0,
                y: 0,
                opacity: 255,
                edit_mode: edit,
                exclude_from_capture: excl,
                surfaces: Vec::new(),
                pixmap: None,
            });
            return;
        }
        let cache_key = ot_suite_hash_common(id, pos, studio, edit, s.cfg.ui_lang, active_game, desktop, sig);
        if caches.ot_suite_cache.get(&id).is_none_or(|(k, ..)| *k != cache_key) {
            let rendered = render_fn().map(|pm| {
                if studio {
                    crate::overlay::decorate_layout_studio(
                        pm,
                        s.cfg.ui_lang.t(title_ru, title_en),
                        pos.enabled,
                        false,
                        s.cfg.ui_lang,
                    )
                } else {
                    pm
                }
            });
            let (ox, oy) = rendered.as_ref().map_or((0, 0), |pm| {
                crate::overlay_tools::resolve_ot_overlay_position(
                    id,
                    pos,
                    (pm.width() as i32, pm.height() as i32),
                    bounds,
                    active_game,
                    default_xy,
                    edit,
                )
            });
            caches
                .ot_suite_cache
                .insert(id, (cache_key, rendered.map(Arc::new), ox, oy));
        }
        let (_, pm, ox, oy) = caches.ot_suite_cache.get(&id).unwrap();
        out.push(OverlayUpdate {
            id,
            visible: pm.is_some(),
            x: *ox,
            y: *oy,
            opacity: (pos.opacity.clamp(25, 100) * 255 / 100) as u8,
            edit_mode: edit,
            exclude_from_capture: excl,
            surfaces: Vec::new(),
            pixmap: pm.as_ref().map(Arc::clone),
        });
    };

    // 1. Event Timers
    {
        let pos = &s.cfg.ot_suite.event_timers.pos;
        let preview = edit || studio;
        let sig = s.event_timers.render_signature(&s.cfg, now, preview);
        let mut rfn = || crate::overlay_tools::render_event_timers_overlay(&s.cfg, &s.event_timers, now, preview);
        push_one(OverlayId::EventTimers, pos, "Таймеры событий", "Event Timers", (28, 220), sig, &mut rfn);
    }

    // 2. Spin Wheel
    {
        let pos = &s.cfg.ot_suite.spin_wheel.pos;
        let sig = s.spin_wheel.render_signature(&s.cfg, now);
        let mut rfn = || Some(crate::overlay_tools::render_spin_wheel(&root, &s.cfg, &s.spin_wheel, now, edit || studio));
        push_one(
            OverlayId::SpinWheel,
            pos,
            "Колесо персонажей",
            "Spin Wheel",
            ((bounds.2 - 430) / 2, (bounds.3 - 496) / 2),
            sig,
            &mut rfn,
        );
    }

    // 3. Win/Loss Counter
    {
        let wl = &s.cfg.ot_suite.win_loss;
        let sig = {
            use std::hash::{Hash, Hasher};
            let mut h = std::collections::hash_map::DefaultHasher::new();
            (wl.style, &wl.title, wl.wins, wl.losses, wl.show_winrate, s.cfg.accent_index, s.cfg.use_square_font).hash(&mut h);
            h.finish()
        };
        let mut rfn = || Some(crate::overlay_tools::render_win_loss_overlay(&s.cfg));
        push_one(OverlayId::WinLoss, &wl.pos, "Счётчик Win/Loss", "Win/Loss", (bounds.2 - 332, 170), sig, &mut rfn);
    }

    // 4. Scoreboard
    {
        let sb = &s.cfg.ot_suite.scoreboard;
        let sig = {
            use std::hash::{Hash, Hasher};
            let mut h = std::collections::hash_map::DefaultHasher::new();
            (sb.style, &sb.header, &sb.win_condition, &sb.player1, &sb.player2, sb.score1, sb.score2, s.cfg.use_square_font).hash(&mut h);
            h.finish()
        };
        let mut rfn = || Some(crate::overlay_tools::render_scoreboard_overlay(&s.cfg));
        let default_xy = if studio {
            (bounds.2 - 486, bounds.3 - 118)
        } else {
            ((bounds.2 - 462) / 2, 18)
        };
        push_one(OverlayId::Scoreboard, &sb.pos, "Табло матча", "Scoreboard", default_xy, sig, &mut rfn);
    }

    // 5. Scrims
    {
        let sc = &s.cfg.ot_suite.scrims;
        let sig = {
            use std::hash::{Hash, Hasher};
            let mut h = std::collections::hash_map::DefaultHasher::new();
            (sc.theme, sc.side_survivor, &sc.character, &sc.opponent, sc.show_ruleset, &sc.ruleset, s.cfg.accent_index).hash(&mut h);
            h.finish()
        };
        let mut rfn = || Some(crate::overlay_tools::render_scrims_overlay(&root, &s.cfg));
        push_one(OverlayId::Scrims, &sc.pos, "Скримы", "Scrims", (bounds.2 - 392, 274), sig, &mut rfn);
    }

    // 6. Tournament
    {
        let tm = &s.cfg.ot_suite.tournament;
        let sig = {
            use std::hash::{Hash, Hasher};
            let mut h = std::collections::hash_map::DefaultHasher::new();
            (tm.theme, tm.best_of, tm.current_set, &tm.title, &tm.team_a, &tm.team_b).hash(&mut h);
            (tm.team_a_color, tm.team_b_color, tm.score_a, tm.score_b, tm.killer_side_team_b, &tm.killer_character, s.cfg.use_square_font).hash(&mut h);
            for r in &tm.rounds {
                (&r.killer, &r.player, &r.map, &r.result).hash(&mut h);
            }
            h.finish()
        };
        let mut rfn = || Some(crate::overlay_tools::render_tournament_overlay(&root, &s.cfg));
        let default_xy = if studio {
            (bounds.2 - 572, 428)
        } else {
            ((bounds.2 - 548) / 2, 92)
        };
        push_one(OverlayId::Tournament, &tm.pos, "Турнир", "Tournament", default_xy, sig, &mut rfn);
    }

    // 7. Broadcast Match
    {
        let bm = &s.cfg.ot_suite.broadcast;
        let sig = {
            use std::hash::{Hash, Hasher};
            let mut h = std::collections::hash_map::DefaultHasher::new();
            (bm.theme, bm.best_of, bm.current_set, &bm.stage_label, &bm.prev_result, &bm.team_a, &bm.team_b).hash(&mut h);
            (bm.team_a_color, bm.team_b_color, bm.team_a_emblem, bm.team_b_emblem, bm.score_a, bm.score_b).hash(&mut h);
            (bm.first_hooks_a, bm.total_hooks_a, bm.gens_a, bm.first_hooks_b, bm.total_hooks_b, bm.gens_b, s.cfg.use_square_font).hash(&mut h);
            h.finish()
        };
        let mut rfn = || Some(crate::overlay_tools::render_broadcast_overlay(&s.cfg));
        let default_xy = if studio {
            (bounds.2 - 644, 578)
        } else {
            ((bounds.2 - 624) / 2, 18)
        };
        push_one(OverlayId::Broadcast, &bm.pos, "Трансляция матча", "Broadcast Match", default_xy, sig, &mut rfn);
    }

    // 8. Event Countdown
    {
        let cd = &s.cfg.ot_suite.countdown;
        let rem = cd.remaining_sec(now_unix);
        let sig = {
            use std::hash::{Hash, Hasher};
            let mut h = std::collections::hash_map::DefaultHasher::new();
            (cd.theme, &cd.tag, &cd.title, &cd.subtitle, &cd.live_message, cd.accent_rgb, rem, cd.total_span_sec, s.cfg.use_square_font).hash(&mut h);
            h.finish()
        };
        let mut rfn = || Some(crate::overlay_tools::render_countdown_overlay(&s.cfg, now_unix));
        push_one(OverlayId::EventCountdown, &cd.pos, "Обратный отсчёт", "Event Countdown", (28, bounds.3 - 168), sig, &mut rfn);
    }

    // 9. DBDLeague Ladder
    {
        let ld = &s.cfg.ot_suite.ladder;
        let sig = {
            use std::hash::{Hash, Hasher};
            let mut h = std::collections::hash_map::DefaultHasher::new();
            (ld.theme, &ld.player_name, ld.rank, ld.elo, ld.use_pts_label, ld.winrate_pct, ld.matches, ld.streak).hash(&mut h);
            (&ld.recent_results, ld.show_opponent, &ld.opponent_name, ld.opponent_rank, s.cfg.use_square_font).hash(&mut h);
            h.finish()
        };
        let mut rfn = || Some(crate::overlay_tools::render_ladder_overlay(&s.cfg));
        push_one(OverlayId::Ladder, &ld.pos, "Ладдер (DBDLeague)", "DBDLeague Ladder", ((bounds.2 - 648) / 2, bounds.3 - 96), sig, &mut rfn);
    }

    out
}

pub(in crate::ui) fn push_ot_suite_only(
    shared: &Arc<RwLock<SharedRuntime>>,
    caches: &mut OverlayRenderCaches,
    host: &OverlayHost,
    dbd_fg: bool,
    game: Option<WindowRect>,
) {
    let updates = {
        let s = shared.read_or_recover();
        let allow_vis = !s.cfg.only_when_dbd_active || dbd_fg || s.any_edit_mode();
        build_ot_suite_overlay_updates(
            &s,
            caches,
            allow_vis,
            game,
            Instant::now(),
            crate::overlay_tools::now_unix_sec(),
        )
    };
    host.push_batch(updates);
}

pub(in crate::ui) fn build_swf_party_overlay(
    s: &SharedRuntime,
    caches: &mut OverlayRenderCaches,
    allow_vis: bool,
    game: Option<WindowRect>,
) -> (OverlayUpdate, Option<ScreenRect>) {
    let optical = s.optical_active();
    let studio = s.layout_studio_mode;
    let edit = s.any_edit_mode();
    let excl = s.cfg.exclude_from_capture;
    let enabled = s.cfg.swf_party.enabled;
    let preview = edit || studio;
    let snap = s.swf.snapshot();
    let active_visible = allow_vis && (studio || (enabled && (snap.is_connected() || edit)));
    if !active_visible {
        caches.swf_party_render_cache = None;
        return (
            OverlayUpdate {
                id: OverlayId::SwfParty,
                visible: false,
                x: 0,
                y: 0,
                opacity: 255,
                edit_mode: edit,
                exclude_from_capture: excl,
                surfaces: Vec::new(),
                pixmap: None,
            },
            None,
        );
    }

    let now = Instant::now();
    let active_game = s.hud_window(game);
    let desktop = virtual_screen_bounds();
    let swf_sig = snap.render_signature(
        now,
        s.cfg.swf_party_only_in_chase,
        s.cfg.chase_timer.enabled,
        preview,
    );
    let key = SwfPartyRenderKey {
        theme: s.cfg.ui_theme,
        lang: s.cfg.ui_lang,
        optical,
        studio,
        edit_mode: s.cfg.edit_mode,
        preview,
        enabled,
        only_in_chase: s.cfg.swf_party_only_in_chase,
        pos: (s.cfg.swf_party.x, s.cfg.swf_party.y, s.cfg.swf_party.scale),
        game: active_game,
        desktop,
        swf_sig,
    };
    if caches
        .swf_party_render_cache
        .as_ref()
        .is_none_or(|(cached, ..)| *cached != key)
    {
        let rt0 = crate::perf_diag::start();
        let (rendered, surfaces) = crate::glass_scene::collect_optical(optical, || {
            crate::swf::render_swf_party_overlay(&s.cfg, &snap, now, preview)
        });
        let rendered = rendered.map(|pm| {
            if studio {
                crate::overlay::decorate_layout_studio(
                    pm,
                    s.cfg.ui_lang.t("SWF Пати", "SWF Party"),
                    enabled,
                    s.cfg.ui_theme.is_glass(),
                    s.cfg.ui_lang,
                )
            } else {
                pm
            }
        });
        let (sx, sy) = rendered.as_ref().map_or((0, 0), |pm| {
            let (pw, ph) = (pm.width() as i32, pm.height() as i32);
            let bounds = game_bounds(active_game);
            let (dx, dy) = crate::swf::swf_party_default_position(bounds, (pw, ph));
            if s.cfg.swf_party.x != -1 || s.cfg.swf_party.y != -1 {
                let saved_x = if s.cfg.swf_party.x != -1 { s.cfg.swf_party.x } else { dx };
                let saved_y = if s.cfg.swf_party.y != -1 { s.cfg.swf_party.y } else { dy };
                let res = crate::overlay::resolve_custom_overlay_position_live(
                    Some(OverlayId::SwfParty),
                    (saved_x, saved_y),
                    (pw, ph),
                    crate::overlay::overlay_size_signature(&s.cfg, OverlayId::SwfParty),
                    bounds,
                    active_game,
                    edit,
                );
                (res.x, res.y)
            } else {
                crate::overlay::clear_overlay_placement(OverlayId::SwfParty);
                crate::overlay::resolve_default_overlay_position((dx, dy), (pw, ph), bounds)
            }
        });
        crate::perf_diag::record(crate::perf_diag::PerfMetric::Render, rt0);
        caches.swf_party_render_cache = Some((key, rendered.map(Arc::new), sx, sy, surfaces));
    }
    let (_, pm, sx, sy, surfaces) = caches.swf_party_render_cache.as_ref().unwrap();
    let rect = (!excl)
        .then(|| pm.as_ref().map(|p| (*sx, *sy, p.width() as i32, p.height() as i32)))
        .flatten();
    (
        OverlayUpdate {
            id: OverlayId::SwfParty,
            visible: pm.is_some(),
            x: *sx,
            y: *sy,
            opacity: (s.cfg.swf_party.opacity.clamp(35, 100) * 255 / 100) as u8,
            edit_mode: edit,
            exclude_from_capture: excl,
            surfaces: surfaces.clone(),
            pixmap: pm.as_ref().map(Arc::clone),
        },
        rect,
    )
}

pub(in crate::ui) fn push_swf_party_overlay(
    s: &SharedRuntime,
    caches: &mut OverlayRenderCaches,
    host: &OverlayHost,
    allow_vis: bool,
    game: Option<WindowRect>,
) -> Option<ScreenRect> {
    let (upd, rect) = build_swf_party_overlay(s, caches, allow_vis, game);
    host.push(upd);
    rect
}

pub(in crate::ui) fn push_swf_party_only(
    shared: &Arc<RwLock<SharedRuntime>>,
    caches: &mut OverlayRenderCaches,
    host: &OverlayHost,
    dbd_fg: bool,
    game: Option<WindowRect>,
) {
    let rect_upd = {
        let s = shared.read_or_recover();
        let allow_vis = !s.cfg.only_when_dbd_active || dbd_fg || s.any_edit_mode();
        let rect = push_swf_party_overlay(&s, caches, host, allow_vis, game);
        (rect != s.swf_overlay_rect).then_some(rect)
    };
    if let Some(rect) = rect_upd {
        shared.write_or_recover().swf_overlay_rect = rect;
    }
}

pub(in crate::ui) fn push_chase_timer_only(
    shared: &Arc<RwLock<SharedRuntime>>,
    caches: &mut OverlayRenderCaches,
    host: &OverlayHost,
    dbd_fg: bool,
    game: Option<crate::capture::WindowRect>,
) {
    let s = shared.read_or_recover();
    let allow_vis = !s.cfg.only_when_dbd_active || dbd_fg || s.any_edit_mode();
    if allow_vis && (s.cfg.chase_timer.enabled || s.layout_studio_mode) {
        host.push(pablo_overlay_update(&s, caches, game));
    }
}

#[cfg(test)]
pub(in crate::ui) fn timer_position(configured: (i32, i32), size: (i32, i32), game: (i32, i32, i32, i32),
                  desktop: (i32, i32, i32, i32), top: i32) -> (i32, i32) {
    let (gx, gy, gw, _) = game;
    let (vx, vy, vw, vh) = desktop;
    let x = if configured.0 == -1 { gx + (gw - size.0) / 2 } else { configured.0 };
    let y = if configured.1 == -1 { gy + top } else { configured.1 };
    (x.clamp(vx, (vx + vw - size.0).max(vx)), y.clamp(vy, (vy + vh - size.1).max(vy)))
}

fn timer_position_live(
    id: OverlayId,
    configured: (i32, i32),
    size: (i32, i32),
    size_sig: u32,
    game: (i32, i32, i32, i32),
    game_win: Option<WindowRect>,
    top: i32,
    allow_outside_game: bool,
) -> (i32, i32) {
    let (gx, gy, gw, _) = game;
    let def_x = gx + (gw - size.0) / 2;
    let def_y = gy + top;
    if configured.0 != -1 || configured.1 != -1 {
        let saved_x = if configured.0 == -1 { def_x } else { configured.0 };
        let saved_y = if configured.1 == -1 { def_y } else { configured.1 };
        let res = crate::overlay::resolve_custom_overlay_position_live(
            Some(id),
            (saved_x, saved_y),
            size,
            size_sig,
            game,
            game_win,
            allow_outside_game,
        );
        (res.x, res.y)
    } else {
        crate::overlay::clear_overlay_placement(id);
        crate::overlay::resolve_default_overlay_position((def_x, def_y), size, game)
    }
}

pub(in crate::ui) fn pablo_overlay_update(
    s: &SharedRuntime,
    caches: &mut OverlayRenderCaches,
    game: Option<WindowRect>,
) -> OverlayUpdate {
    let optical = s.optical_active();
    let studio = s.layout_studio_mode;
    let preview = s.any_edit_mode();
    let pos = &s.cfg.chase_timer;
    // Quiet Graphite idle behavior (`2 давай`): cleanly hide Pablo when completely idle
    // (not in a chase & no recorded chase yet) unless user disabled dim/hide or is in HUD Editor / Move HUD.
    let hide_idle = s.cfg.ui_theme.is_quiet()
        && s.cfg.pablo_dim_idle
        && !preview
        && !s.chase_timer.running
        && !s.chase_timer.has_recorded_data();
    if hide_idle {
        return OverlayUpdate {
            id: OverlayId::ChaseTimer,
            visible: false,
            x: 0,
            y: 0,
            opacity: 255,
            edit_mode: preview,
            exclude_from_capture: s.cfg.exclude_from_capture,
            surfaces: Vec::new(),
            pixmap: None,
        };
    }
    let hud_game = s.hud_window(game);
    let desktop = virtual_screen_bounds();
    let breakdown = s.chase_timer.last_breakdown_label_lang(s.cfg.timer_show_ms, s.cfg.ui_lang);
    let history_secs = std::array::from_fn(|i| s.chase_timer.history.get(i).map(|r| r.total_sec.to_bits()));
    let backdrop_key = PabloBackdropKey {
        theme: s.cfg.ui_theme,
        lang: s.cfg.ui_lang,
        optical,
        edit_mode: s.cfg.edit_mode,
        preview,
        dim_idle: s.cfg.pablo_dim_idle,
        accent_index: s.cfg.accent_index,
        use_square_font: s.cfg.use_square_font,
        scale: pos.scale,
        show_ms: s.cfg.timer_show_ms,
        running: s.chase_timer.running,
        breakdown,
        history_secs,
    };
    let time_text = OneVOneLogic::format_time(s.chase_timer.current_sec(), s.cfg.timer_show_ms);
    let timer_default_pos = s.cfg.timer.x == -1 && s.cfg.timer.y == -1;
    let render_key = PabloRenderKey {
        backdrop: backdrop_key.clone(),
        studio,
        enabled: pos.enabled,
        time_text: time_text.clone(),
        pos: (pos.x, pos.y),
        game: hud_game,
        desktop,
        timer_default_pos,
    };
    if caches.pablo_render_cache.as_ref().is_none_or(|(cached, ..)| *cached != render_key) {
        if caches.pablo_backdrop_cache.as_ref().is_none_or(|(cached, ..)| *cached != backdrop_key) {
            let (bg_pm, surfaces) = crate::glass_scene::collect_optical(optical, || {
                crate::memes::render_chase_timer_backdrop_ex(&s.cfg, &s.chase_timer, preview)
            });
            caches.pablo_backdrop_cache = Some((backdrop_key, bg_pm, surfaces));
        }
        let (_, bg_pm, surfaces) = caches.pablo_backdrop_cache.as_ref().expect("pablo backdrop cached");
        let mut pm = bg_pm.clone();
        crate::memes::draw_chase_timer_digits_ex(
            &mut pm,
            &s.cfg,
            s.chase_timer.running,
            render_key.backdrop.breakdown.is_some(),
            &time_text,
            preview,
        );
        if studio {
            pm = crate::overlay::decorate_layout_studio(
                pm,
                s.cfg.ui_lang.t("Pablo таймер", "Pablo Timer"),
                pos.enabled,
                s.cfg.ui_theme.is_glass(),
                s.cfg.ui_lang,
            );
        }
        let default_top = if studio && pos.x == -1 && pos.y == -1 && timer_default_pos {
            142
        } else {
            32
        };
        let (x, y) = timer_position_live(
            OverlayId::ChaseTimer,
            (pos.x, pos.y),
            (pm.width() as i32, pm.height() as i32),
            crate::overlay::overlay_size_signature(&s.cfg, OverlayId::ChaseTimer),
            game_bounds(hud_game),
            hud_game,
            default_top,
            preview,
        );
        caches.pablo_render_cache = Some((render_key, Arc::new(pm), x, y, surfaces.clone()));
    }
    let (_, pm, x, y, surfaces) = caches.pablo_render_cache.as_ref().expect("pablo render cached");
    OverlayUpdate {
        id: OverlayId::ChaseTimer,
        visible: true,
        x: *x,
        y: *y,
        opacity: (pos.opacity.clamp(35, 100) * 255 / 100) as u8,
        edit_mode: s.any_edit_mode(),
        exclude_from_capture: s.cfg.exclude_from_capture,
        surfaces: surfaces.clone(),
        pixmap: Some(Arc::clone(pm)),
    }
}

pub(in crate::ui) fn timer_overlay_update(
    s: &SharedRuntime,
    caches: &mut OverlayRenderCaches,
    game: Option<WindowRect>,
) -> OverlayUpdate {
    let optical = s.optical_active();
    let studio = s.layout_studio_mode;
    let active_game = s.hud_window(game);
    let desktop = virtual_screen_bounds();
    let (times, warn) = s.timer.shown();
    let mult = if s.cfg.timer_show_ms { 100.0 } else { 1.0 };
    let key = TimerRenderKey {
        theme: s.cfg.ui_theme,
        lang: s.cfg.ui_lang,
        optical,
        studio,
        edit_mode: s.cfg.edit_mode,
        enabled: s.cfg.timer.enabled,
        style: s.cfg.timer_style,
        ot_timer_theme: s.cfg.ot_timer_theme,
        timer_name_bg: s.cfg.timer_name_bg,
        sub60_compact: s.cfg.timer_sub60_compact,
        show_history: s.cfg.timer_show_history,
        rounds_sig: s.timer.rounds_signature(),
        accent_index: s.cfg.accent_index,
        use_square_font: s.cfg.use_square_font,
        show_ms: s.cfg.timer_show_ms,
        state: s.timer.state,
        survivor: s.timer.survivor,
        warn,
        score: s.timer.score,
        times_bucket: [
            (times[0].max(0.0) * mult).floor() as u64,
            (times[1].max(0.0) * mult).floor() as u64,
        ],
        player1: s.cfg.player1.clone(),
        player2: s.cfg.player2.clone(),
        pos: (s.cfg.timer.x, s.cfg.timer.y, s.cfg.timer.scale),
        game: active_game,
        desktop,
    };
    if caches
        .timer_render_cache
        .as_ref()
        .is_none_or(|(cached, ..)| *cached != key)
    {
        let rt0 = crate::perf_diag::start();
        let (mut pm, surfaces) = crate::glass_scene::collect_optical(optical, || {
            render_timer_overlay(&s.cfg, &s.timer)
        });
        if studio {
            pm = crate::overlay::decorate_layout_studio(
                pm,
                s.cfg.ui_lang.t("1v1 Таймер", "1v1 Timer"),
                s.cfg.timer.enabled,
                s.cfg.ui_theme.is_glass(),
                s.cfg.ui_lang,
            );
        }
        let pos = &s.cfg.timer;
        let (x, y) = timer_position_live(
            OverlayId::Timer,
            (pos.x, pos.y),
            (pm.width() as i32, pm.height() as i32),
            crate::overlay::overlay_size_signature(&s.cfg, OverlayId::Timer),
            game_bounds(active_game),
            active_game,
            14,
            s.any_edit_mode(),
        );
        crate::perf_diag::record(crate::perf_diag::PerfMetric::Render, rt0);
        caches.timer_render_cache = Some((key, Arc::new(pm), x, y, surfaces));
    }
    let (_, pm, x, y, surfaces) = caches.timer_render_cache.as_ref().expect("timer render cached");
    OverlayUpdate {
        id: OverlayId::Timer,
        visible: true,
        x: *x,
        y: *y,
        opacity: (s.cfg.timer.opacity.clamp(25, 100) * 255 / 100) as u8,
        edit_mode: s.any_edit_mode(),
        exclude_from_capture: s.cfg.exclude_from_capture,
        surfaces: surfaces.clone(),
        pixmap: Some(Arc::clone(pm)),
    }
}

pub(in crate::ui) fn push_timer_only(
    shared: &Arc<RwLock<SharedRuntime>>,
    caches: &mut OverlayRenderCaches,
    host: &OverlayHost,
    dbd_fg: bool,
    game: Option<WindowRect>,
) {
    let s = shared.read_or_recover();
    if (s.cfg.timer.enabled || s.layout_studio_mode) && (!s.cfg.only_when_dbd_active || dbd_fg || s.any_edit_mode()) {
        host.push(timer_overlay_update(&s, caches, game));
    }
}

pub(in crate::ui) fn build_ds_overlay(
    s: &SharedRuntime,
    caches: &mut OverlayRenderCaches,
    allow_vis: bool,
    game: Option<WindowRect>,
    perks_visible: bool,
) -> (OverlayUpdate, DsPushResult) {
    let dur = s.cfg.ds_duration_sec;
    let (ds_disp, ds_expired_mask) = s.ds.display_snapshot(dur);
    let optical = s.optical_active();
    let studio = s.layout_studio_mode;
    let edit = s.any_edit_mode();
    let eff_hud_scale = s.effective_hud_scale();
    let now = Instant::now();
    let hud_live = s.ds.hud_visible && !s.match_state.is_confirmed_lobby();
    let edit_ds = s.cfg.edit_mode || studio;
    let always_show_ds = if !edit && !studio && !hud_live {
        false
    } else {
        s.cfg.ds_always_show_slots
    };
    let active_grace = !s.match_state.is_confirmed_lobby()
        && !s.match_state.hud_absent_for(MatchState::ESC_HUD_GRACE, now)
        && !s.ds.hud_hidden_for(MatchState::ESC_HUD_GRACE)
        && s.ds.has_visible_state();
    let manual_or_demo = s.ds.is_manual_or_demo_active();
    let want_render = allow_vis
        && (s.cfg.ds.enabled || studio)
        && (edit || studio || hud_live || active_grace || manual_or_demo);

    if !want_render {
        if !(s.cfg.ds.enabled || studio) || s.match_state.is_confirmed_lobby() {
            caches.ds_render_cache = None;
        }
        caches.ds_rects_cache_key = None;
        let ds_rects_update = (!s.ds_overlay_rects.is_empty()).then(Vec::new);
        return (
            OverlayUpdate {
                id: OverlayId::Ds,
                visible: false,
                x: 0,
                y: 0,
                opacity: 255,
                edit_mode: edit,
                exclude_from_capture: s.cfg.exclude_from_capture,
                surfaces: Vec::new(),
                pixmap: None,
            },
            (ds_rects_update, ds_expired_mask),
        );
    }

    let active_vp = s.resolve_viewport(game);
    let desktop = virtual_screen_bounds();
    let mut slot_keys = [(false, false, false, 0u8, 0u16, 0u16); 4];
    for (i, slot) in ds_disp.iter().enumerate() {
        let status_code = match slot.last_status {
            SurvivorHudStatus::Other => 0,
            SurvivorHudStatus::Hooked => 1,
            SurvivorHudStatus::Carried => 2,
            SurvivorHudStatus::Dying => 3,
            SurvivorHudStatus::Dead => 4,
        };
        slot_keys[i] = (
            slot.active,
            slot.expired,
            slot.ds_used,
            status_code,
            (slot.progress_fraction.clamp(0.0, 1.0) * 500.0).round() as u16,
            slot.remaining_sec.max(0.0).ceil() as u16,
        );
    }
    let key = DsRenderKey {
        theme: s.cfg.ui_theme,
        lang: s.cfg.ui_lang,
        optical,
        studio,
        enabled: s.cfg.ds.enabled,
        edit_ds,
        use_square_font: s.cfg.use_square_font,
        always_show_ds,
        ds_style: s.cfg.ds_style,
        ds_position_mode: s.cfg.ds_position_mode,
        pos: (s.cfg.ds.x, s.cfg.ds.y, s.cfg.ds.scale),
        game: active_vp,
        desktop,
        hud_scale: eff_hud_scale,
        slots: slot_keys,
    };
    if caches
        .ds_render_cache
        .as_ref()
        .is_none_or(|(cached, _)| *cached != key)
    {
        let rt0 = crate::perf_diag::start();
        let (rendered, surfaces) = crate::glass_scene::collect_optical(optical, || {
            crate::ds_tracker::render_ds_overlay_vp(
                &s.cfg,
                &ds_disp,
                active_vp,
                eff_hud_scale,
                edit_ds,
                always_show_ds,
            )
        });
        let cached_entry = rendered.map(|(mut pm, x, y)| {
            if studio {
                pm = crate::overlay::decorate_layout_studio(
                    pm,
                    s.cfg.ui_lang.t("DS (60с)", "DS (60s)"),
                    s.cfg.ds.enabled,
                    s.cfg.ui_theme.is_glass(),
                    s.cfg.ui_lang,
                );
            }
            (Arc::new(pm), x, y, surfaces)
        });
        crate::perf_diag::record(crate::perf_diag::PerfMetric::Render, rt0);
        caches.ds_render_cache = Some((key, cached_entry));
    }

    if let Some((_, Some((pm, base_x, y, surfaces)))) = caches.ds_render_cache.as_ref() {
        let mut x = *base_x;
        let y = *y;
        if perks_visible && (s.cfg.tp_enabled || studio) && s.cfg.ds_position_mode != 2 {
            let tp_enabled_eff = s.cfg.tp_enabled || s.cfg.teammate_perks.enabled || studio;
            let tp_edit_eff = s.cfg.edit_mode || studio;
            let tp_bounds = crate::teammate_perks::teammate_perks_bounds_vp(
                &s.cfg,
                &s.tp,
                active_vp,
                eff_hud_scale,
                tp_enabled_eff,
                tp_edit_eff,
            );
            if let Some((px, py, pw, ph)) = tp_bounds {
                let (gx, _, gw, sh) = game_bounds(active_vp.map(|v| v.phys));
                let (lw, lh) = active_vp.map_or((gw, sh), |v| (v.logical_w, v.logical_h));
                let sx = gw.max(1) as f32 / lw.max(1) as f32;
                let hud_kx = crate::cv_util::ui_ref_scale(lw as f32, lh as f32)
                    * (eff_hud_scale as f32 / 100.0).clamp(0.65, 1.15)
                    * sx;
                let portrait_x0 = gx + (84.0 * hud_kx).round() as i32;
                let portrait_x1 = gx + (174.0 * hud_kx).round() as i32;
                let right_of_names = gx + (crate::ds_tracker::REF_RIGHT_X * hud_kx).round() as i32;
                let (dw, dh) = (pm.width() as i32, pm.height() as i32);
                let mut right = px + pw as i32 + 8;
                // Never shove DS onto the survivor portrait column (`x = 84..174`): jump past portraits+names instead!
                if right < portrait_x1 && right + dw > portrait_x0 {
                    right = right_of_names.max(right);
                }
                let left = px - dw - 8;
                let left_clear = left >= gx && !(left < portrait_x1 && left + dw > portrait_x0);
                if x < px + pw as i32 && x + dw > px && y < py + ph as i32 && y + dh > py {
                    if right + dw <= gx + gw {
                        x = right;
                    } else if left_clear {
                        x = left;
                    }
                }
            }
        }
        let mut ds_rects_update = None;
        if s.cfg.exclude_from_capture {
            caches.ds_rects_cache_key = None;
            if !s.ds_overlay_rects.is_empty() {
                ds_rects_update = Some(Vec::new());
            }
        } else {
            let mut vis_mask = 0u8;
            for (i, slot) in ds_disp.iter().enumerate() {
                let show = always_show_ds || edit_ds || slot.active;
                if show {
                    vis_mask |= 1 << i;
                }
            }
            let cache_key = (vis_mask, x, y, pm.width(), pm.height(), s.cfg.ds_style, studio);
            if caches.ds_rects_cache_key != Some(cache_key) {
                let rects = extract_opaque_band_rects(pm, x, y);
                caches.ds_rects_cache_key = Some(cache_key);
                if rects != s.ds_overlay_rects {
                    ds_rects_update = Some(rects);
                }
            }
        }
        (
            OverlayUpdate {
                id: OverlayId::Ds,
                visible: true,
                x,
                y,
                opacity: (s.cfg.ds.opacity.clamp(25, 100) * 255 / 100) as u8,
                edit_mode: edit,
                exclude_from_capture: s.cfg.exclude_from_capture,
                surfaces: surfaces.clone(),
                pixmap: Some(Arc::clone(pm)),
            },
            (ds_rects_update, ds_expired_mask),
        )
    } else {
        caches.ds_rects_cache_key = None;
        let ds_rects_update = (!s.ds_overlay_rects.is_empty()).then(Vec::new);
        (
            OverlayUpdate {
                id: OverlayId::Ds,
                visible: false,
                x: 0,
                y: 0,
                opacity: 255,
                edit_mode: edit,
                exclude_from_capture: s.cfg.exclude_from_capture,
                surfaces: Vec::new(),
                pixmap: None,
            },
            (ds_rects_update, ds_expired_mask),
        )
    }
}

#[allow(dead_code)]
pub(in crate::ui) fn push_ds(
    s: &SharedRuntime,
    caches: &mut OverlayRenderCaches,
    host: &OverlayHost,
    allow_vis: bool,
    game: Option<WindowRect>,
    perks_visible: bool,
) -> DsPushResult {
    let (upd, res) = build_ds_overlay(s, caches, allow_vis, game, perks_visible);
    host.push(upd);
    res
}

/// Extracts tight screen-space bounding boxes of contiguous opaque vertical bands in an overlay pixmap
/// so transparent padding and undrawn slots NEVER occlude HUD glyph/nickname scanning!
pub(in crate::ui) fn extract_opaque_band_rects(pm: &tiny_skia::Pixmap, ox: i32, oy: i32) -> Vec<(i32, i32, i32, i32)> {
    let w = pm.width() as usize;
    let h = pm.height() as usize;
    let data = pm.data();
    let mut out = Vec::with_capacity(4);
    let mut band: Option<(usize, usize, usize, usize)> = None;
    let mut empty_gap = 0usize;
    for y in 0..h {
        let row = &data[y * w * 4..(y + 1) * w * 4];
        let row_min = (0..w).find(|&x| row[x * 4 + 3] > 18);
        if let Some(rmin) = row_min {
            let rmax = (rmin..w).rev().find(|&x| row[x * 4 + 3] > 18).unwrap_or(rmin);
            match &mut band {
                Some((bx0, _by0, bx1, by1)) if empty_gap <= 4 => {
                    *bx0 = (*bx0).min(rmin);
                    *bx1 = (*bx1).max(rmax);
                    *by1 = y;
                }
                Some((bx0, by0, bx1, by1)) => {
                    out.push((
                        ox + *bx0 as i32,
                        oy + *by0 as i32,
                        (*bx1 - *bx0 + 1) as i32,
                        (*by1 - *by0 + 1) as i32,
                    ));
                    band = Some((rmin, y, rmax, y));
                }
                None => {
                    band = Some((rmin, y, rmax, y));
                }
            }
            empty_gap = 0;
        } else if band.is_some() {
            empty_gap += 1;
        }
    }
    if let Some((bx0, by0, bx1, by1)) = band {
        out.push((
            ox + bx0 as i32,
            oy + by0 as i32,
            (bx1 - bx0 + 1) as i32,
            (by1 - by0 + 1) as i32,
        ));
    }
    out
}

pub(in crate::ui) fn build_teammate_perks_overlay(
    s: &SharedRuntime,
    caches: &mut OverlayRenderCaches,
    allow_vis: bool,
    game: Option<WindowRect>,
) -> (OverlayUpdate, Option<Vec<(i32, i32, i32, i32)>>) {
    let optical = s.optical_active();
    let studio = s.layout_studio_mode;
    let edit = s.any_edit_mode();
    let eff_hud_scale = s.effective_hud_scale();
    let now = Instant::now();
    let hud_gone = !edit
        && !studio
        && !s.tp.is_demo()
        && (s.match_state.is_confirmed_lobby()
            || s.match_state.hud_absent_for(MatchState::ESC_HUD_GRACE, now));
    if !allow_vis || hud_gone || !(s.cfg.tp_enabled || studio) {
        // Keep `tp_render_cache` warm across temporary Tab hides (`!allow_vis`) so releasing Tab
        // reuses the exact cached `Arc<Pixmap>` in 0 ms CPU with zero re-rasterization!
        if hud_gone || !(s.cfg.tp_enabled || studio) {
            caches.tp_render_cache = None;
        }
        let tp_rects_update = (!s.tp_overlay_rects.is_empty()).then(Vec::new);
        return (
            OverlayUpdate {
                id: OverlayId::TeammatePerks,
                visible: false,
                x: 0,
                y: 0,
                opacity: 255,
                edit_mode: edit,
                exclude_from_capture: s.cfg.exclude_from_capture,
                surfaces: Vec::new(),
                pixmap: None,
            },
            tp_rects_update,
        );
    }

    let active_vp = s.resolve_viewport(game);
    let tp_enabled_eff = s.cfg.tp_enabled || s.cfg.teammate_perks.enabled || studio;
    let tp_edit_eff = s.cfg.edit_mode || studio;
    let key = TpRenderKey {
        theme: s.cfg.ui_theme,
        lang: s.cfg.ui_lang,
        optical,
        studio,
        enabled: s.cfg.tp_enabled,
        edit_override: tp_edit_eff,
        layout_mode: s.cfg.tp_layout_mode,
        size_mode: s.cfg.tp_size_mode,
        position_mode: s.cfg.tp_position_mode,
        pos: (s.cfg.teammate_perks.x, s.cfg.teammate_perks.y, s.cfg.teammate_perks.scale),
        game: active_vp,
        desktop: virtual_screen_bounds(),
        hud_scale: eff_hud_scale,
        excl: s.cfg.exclude_from_capture,
        tp_sig: s.tp.render_signature(),
    };
    if caches.tp_render_cache.as_ref().is_none_or(|(cached, _)| *cached != key) {
        let rt0 = crate::perf_diag::start();
        let (rendered, surfaces) = crate::glass_scene::collect_optical(optical, || {
            crate::teammate_perks::render_teammate_perks_overlay_vp(
                &s.cfg,
                &s.tp,
                active_vp,
                eff_hud_scale,
                tp_enabled_eff,
                tp_edit_eff,
            )
        });
        let cached_entry = rendered.map(|(mut pm, x, y)| {
            if studio {
                pm = crate::overlay::decorate_layout_studio(
                    pm,
                    s.cfg.ui_lang.t("Перки", "Perks"),
                    s.cfg.tp_enabled,
                    s.cfg.ui_theme.is_glass(),
                    s.cfg.ui_lang,
                );
            }
            let rects = if s.cfg.exclude_from_capture {
                Vec::new()
            } else {
                extract_opaque_band_rects(&pm, x, y)
            };
            (Arc::new(pm), x, y, surfaces, rects)
        });
        crate::perf_diag::record(crate::perf_diag::PerfMetric::Render, rt0);
        caches.tp_render_cache = Some((key, cached_entry));
    }
    if let Some((_, Some((pm, x, y, surfaces, rects)))) = caches.tp_render_cache.as_ref() {
        let tp_rects_update = (s.tp_overlay_rects != *rects).then(|| rects.clone());
        (
            OverlayUpdate {
                id: OverlayId::TeammatePerks,
                visible: true,
                x: *x,
                y: *y,
                opacity: (s.cfg.teammate_perks.opacity.clamp(25, 100) * 255 / 100) as u8,
                edit_mode: edit,
                exclude_from_capture: s.cfg.exclude_from_capture,
                surfaces: surfaces.clone(),
                pixmap: Some(Arc::clone(pm)),
            },
            tp_rects_update,
        )
    } else {
        let tp_rects_update = (!s.tp_overlay_rects.is_empty()).then(Vec::new);
        (
            OverlayUpdate {
                id: OverlayId::TeammatePerks,
                visible: false,
                x: 0,
                y: 0,
                opacity: 255,
                edit_mode: edit,
                exclude_from_capture: s.cfg.exclude_from_capture,
                surfaces: Vec::new(),
                pixmap: None,
            },
            tp_rects_update,
        )
    }
}

#[allow(dead_code)]
pub(in crate::ui) fn push_teammate_perks(
    s: &SharedRuntime,
    caches: &mut OverlayRenderCaches,
    host: &OverlayHost,
    allow_vis: bool,
    game: Option<WindowRect>,
) -> Option<Vec<(i32, i32, i32, i32)>> {
    let (upd, rects) = build_teammate_perks_overlay(s, caches, allow_vis, game);
    host.push(upd);
    rects
}

pub(in crate::ui) fn build_map_overlay(
    s: &SharedRuntime,
    caches: &mut OverlayRenderCaches,
    allow_vis: bool,
    active_game: Option<WindowRect>,
) -> (OverlayUpdate, Option<ScreenRect>) {
    let studio = s.layout_studio_mode;
    let edit = s.any_edit_mode();
    let optical = s.optical_active();
    let excl = s.cfg.exclude_from_capture;
    let map_active = s.cfg.map.enabled && !s.cfg.map_hidden;
    if allow_vis && (studio || (s.cfg.map.enabled && (!s.cfg.map_hidden || s.cfg.edit_mode))) {
        let frame = s.loaded_map.as_ref().map_or(0, |map| map.picture.playback(Instant::now()).0);
        let key = MapRenderKey {
            theme: s.cfg.ui_theme,
            lang: s.cfg.ui_lang,
            optical,
            studio,
            enabled: map_active,
            game: active_game,
            desktop: virtual_screen_bounds(),
            selection: s.map_requests.generation,
            loaded: s.loaded_map.as_ref().map(|map| (map.file_path.clone(), map.md5.clone())),
            position: (s.cfg.map.x, s.cfg.map.y, s.cfg.map_corner_preset),
            scale: s.cfg.map.scale,
            rotation: s.cfg.map_rotation,
            title: s.cfg.map_show_title,
            transparent_style: s.cfg.map_transparent_style,
            editing: edit,
        };
        const MAX_ANIM_CACHE_FRAMES: usize = 32;
        if caches.map_render_cache.as_ref().is_none_or(|(cached, _, _)| *cached != key) {
            caches.map_render_cache = Some((key, frame, Vec::new()));
        }
        let (_, last_frame, slots) = caches.map_render_cache.as_mut().expect("map cache initialized");
        *last_frame = frame;
        let render_frame = || {
            let rt0 = crate::perf_diag::start();
            let ((mut pixmap, x, y), surfaces) = crate::glass_scene::collect_optical(optical, || {
                render_map_overlay_ex(&s.cfg, s.loaded_map.as_ref(), active_game, frame, edit, true)
            });
            if studio {
                pixmap = crate::overlay::decorate_layout_studio(
                    pixmap,
                    s.cfg.ui_lang.t("Карта", "Map"),
                    map_active,
                    s.cfg.ui_theme.is_glass(),
                    s.cfg.ui_lang,
                );
            }
            crate::perf_diag::record(crate::perf_diag::PerfMetric::Render, rt0);
            (Arc::new(pixmap), x, y, surfaces)
        };
        let owned_uncached;
        let (pm, x, y, surfaces): &MapFrameCacheEntry = if frame < MAX_ANIM_CACHE_FRAMES {
            if slots.len() <= frame {
                slots.resize_with(frame + 1, || None);
            }
            if slots[frame].is_none() {
                slots[frame] = Some(render_frame());
            }
            slots[frame].as_ref().expect("just cached map frame")
        } else {
            owned_uncached = render_frame();
            &owned_uncached
        };
        let rect = (!excl).then_some((*x, *y, pm.width() as i32, pm.height() as i32));
        (
            OverlayUpdate {
                id: OverlayId::Map,
                visible: true,
                x: *x,
                y: *y,
                opacity: (s.cfg.map.opacity.clamp(25, 100) * 255 / 100) as u8,
                edit_mode: edit,
                exclude_from_capture: excl,
                surfaces: surfaces.clone(),
                pixmap: Some(Arc::clone(pm)),
            },
            rect,
        )
    } else {
        caches.map_render_cache = None;
        (
            OverlayUpdate {
                id: OverlayId::Map,
                visible: false,
                x: 0,
                y: 0,
                opacity: 255,
                edit_mode: edit,
                exclude_from_capture: excl,
                surfaces: Vec::new(),
                pixmap: None,
            },
            None,
        )
    }
}

pub(in crate::ui) fn push_map_overlay(
    s: &SharedRuntime,
    caches: &mut OverlayRenderCaches,
    host: &OverlayHost,
    allow_vis: bool,
    active_game: Option<WindowRect>,
) -> Option<ScreenRect> {
    let (upd, rect) = build_map_overlay(s, caches, allow_vis, active_game);
    host.push(upd);
    rect
}

pub(in crate::ui) fn push_all_overlays(
    shared: &Arc<RwLock<SharedRuntime>>,
    caches: &mut OverlayRenderCaches,
    host: &OverlayHost,
    dbd_fg: bool,
    game: Option<WindowRect>,
    tab_hides_perks: bool,
) {
    // Clear `overlays_dirty` & `tp_dirty` BEFORE taking the shared read lock so any concurrent writer
    // either finishes before our read (visible to us) or runs after our read (re-sets dirty).
    {
        let mut s = shared.write_or_recover();
        s.overlays_dirty = false;
        s.tp_dirty = false;
    }
    let mut batch: Vec<OverlayUpdate> = Vec::with_capacity(19);
    let (ds_rects_upd, ds_expired_mask, tp_rects_upd, hex_rect_upd, swf_rect_upd, bar_rects_upd, cross_bounds_upd) = {
        let s = shared.read_or_recover();
        let studio = s.layout_studio_mode;
        let edit = s.any_edit_mode();
        let optical = s.optical_active();
        let allow_vis = !s.cfg.only_when_dbd_active || dbd_fg || edit;
        let excl = s.cfg.exclude_from_capture;
        let active_game = s.hud_window(game);
        let bounds = game_bounds(active_game);
        let desktop = virtual_screen_bounds();
        let hex_preview = studio || (s.cfg.edit_mode && s.cfg.pablo_hex_tracker);
        let hex_want = hex_preview || (allow_vis && s.cfg.pablo_hex_tracker);
        let hex_rect_now = if hex_want {
            let hex_key = HexRenderKey {
                theme: s.cfg.ui_theme,
                lang: s.cfg.ui_lang,
                optical,
                studio,
                preview: hex_preview,
                enabled: s.cfg.pablo_hex_tracker,
                font_style: s.cfg.hex_font_style,
                pos: (s.cfg.hex_x, s.cfg.hex_y),
                bounds,
                desktop,
                hud_scale: s.effective_hud_scale(),
                hex_sig: s.hex.render_signature(),
            };
            if caches.hex_render_cache.as_ref().is_none_or(|(cached, ..)| *cached != hex_key) {
                let rt0 = crate::perf_diag::start();
                let (mut hex, surfaces) = crate::glass_scene::collect_optical(optical, || {
                    if hex_preview {
                        s.hex.render_preview_in_lang_styled(
                            s.cfg.ui_theme,
                            s.cfg.ui_lang,
                            s.cfg.hex_font_style,
                            bounds.2.max(0) as u32,
                            bounds.3.max(0) as u32,
                        )
                    } else {
                        s.hex.render_in_lang_styled(
                            s.cfg.ui_theme,
                            s.cfg.ui_lang,
                            s.cfg.hex_font_style,
                            bounds.2.max(0) as u32,
                            bounds.3.max(0) as u32,
                        )
                    }
                });
                if studio {
                    hex = hex.map(|pm| {
                        crate::overlay::decorate_layout_studio(
                            pm,
                            s.cfg.ui_lang.t("Порчи (Hex)", "Hexes"),
                            s.cfg.pablo_hex_tracker,
                            s.cfg.ui_theme.is_glass(),
                            s.cfg.ui_lang,
                        )
                    });
                }
                let (hx, hy) = hex.as_ref().map_or((0, 0), |pm| {
                    let (pw, ph) = (pm.width() as i32, pm.height() as i32);
                    let (dx, dy) = hex_overlay_position(bounds, (pm.width(), pm.height()), s.effective_hud_scale());
                    if s.cfg.hex_x != -1 || s.cfg.hex_y != -1 {
                        let saved_x = if s.cfg.hex_x != -1 { s.cfg.hex_x } else { dx };
                        let saved_y = if s.cfg.hex_y != -1 { s.cfg.hex_y } else { dy };
                        let res = crate::overlay::resolve_custom_overlay_position_live(
                            Some(OverlayId::HexTracker),
                            (saved_x, saved_y),
                            (pw, ph),
                            crate::overlay::overlay_size_signature(&s.cfg, OverlayId::HexTracker),
                            bounds,
                            active_game,
                            edit,
                        );
                        (res.x, res.y)
                    } else {
                        crate::overlay::clear_overlay_placement(OverlayId::HexTracker);
                        crate::overlay::resolve_default_overlay_position((dx, dy), (pw, ph), bounds)
                    }
                });
                crate::perf_diag::record(crate::perf_diag::PerfMetric::Render, rt0);
                caches.hex_render_cache = Some((hex_key, hex.map(Arc::new), hx, hy, surfaces));
            }
            let (_, hex_pm, hx, hy, surfaces) = caches.hex_render_cache.as_ref().unwrap();
            let rect = (!excl)
                .then(|| hex_pm.as_ref().map(|pm| (*hx, *hy, pm.width() as i32, pm.height() as i32)))
                .flatten();
            batch.push(OverlayUpdate {
                id: OverlayId::HexTracker,
                visible: hex_pm.is_some(),
                x: *hx,
                y: *hy,
                opacity: 255,
                edit_mode: edit,
                exclude_from_capture: excl,
                surfaces: surfaces.clone(),
                pixmap: hex_pm.as_ref().map(Arc::clone),
            });
            rect
        } else {
            caches.hex_render_cache = None;
            batch.push(OverlayUpdate {
                id: OverlayId::HexTracker,
                visible: false,
                x: 0,
                y: 0,
                opacity: 255,
                edit_mode: edit,
                exclude_from_capture: excl,
                surfaces: Vec::new(),
                pixmap: None,
            });
            None
        };
        let hex_rect_upd = (hex_rect_now != s.hex_overlay_rect).then_some(hex_rect_now);

        let mut bar_rects: Vec<ScreenRect> = Vec::with_capacity(4);
        if allow_vis && (s.cfg.timer.enabled || studio) {
            let upd = timer_overlay_update(&s, caches, game);
            if !excl {
                if let Some(pm) = upd.pixmap.as_ref() {
                    bar_rects.push((upd.x, upd.y, pm.width() as i32, pm.height() as i32));
                }
            }
            batch.push(upd);
        } else {
            if !(s.cfg.timer.enabled || studio) {
                caches.timer_render_cache = None;
            }
            batch.push(OverlayUpdate { id: OverlayId::Timer, visible: false, x: 0, y: 0, opacity: 255, edit_mode: edit, exclude_from_capture: excl, surfaces: Vec::new(), pixmap: None });
        }

        if allow_vis && (s.cfg.chase_timer.enabled || studio) {
            let upd = pablo_overlay_update(&s, caches, game);
            if upd.visible && !excl {
                if let Some(pm) = upd.pixmap.as_ref() {
                    bar_rects.push((upd.x, upd.y, pm.width() as i32, pm.height() as i32));
                }
            }
            batch.push(upd);
        } else {
            caches.pablo_render_cache = None;
            caches.pablo_backdrop_cache = None;
            batch.push(OverlayUpdate { id: OverlayId::ChaseTimer, visible: false, x: 0, y: 0, opacity: 255, edit_mode: edit, exclude_from_capture: excl, surfaces: Vec::new(), pixmap: None });
        }

        let perks_vis = !tab_hides_perks || studio;
        let (map_upd, map_rect) = build_map_overlay(&s, caches, allow_vis, active_game);
        if let Some(mrect) = map_rect {
            bar_rects.push(mrect);
        }
        batch.push(map_upd);
        let (ds_upd, (ds_rects_upd, ds_expired_mask)) = build_ds_overlay(&s, caches, allow_vis && perks_vis, game, perks_vis);
        batch.push(ds_upd);
        let (tp_upd, tp_rects_upd) = build_teammate_perks_overlay(&s, caches, allow_vis && perks_vis, game);
        batch.push(tp_upd);

        // 5. Winstreak (cached `Arc<Pixmap>` avoids Bicubic portrait scaling on unrelated UI slider ticks)
        if allow_vis && (s.cfg.streak.enabled || studio) {
            let skey = StreakRenderKey {
                theme: s.cfg.ui_theme,
                lang: s.cfg.ui_lang,
                optical,
                studio,
                edit_mode: s.cfg.edit_mode,
                enabled: s.cfg.streak.enabled,
                streak_theme: s.cfg.streak_theme,
                ot_streak_theme: s.cfg.ot_streak_theme,
                streak_mode: s.cfg.streak_mode,
                all_killers_count: s.cfg.all_killers_completed.len(),
                all_killers_best: s.cfg.all_killers_best,
                all_killers_runs: s.cfg.all_killers_runs,
                streak_compact: s.cfg.streak_compact,
                character: s.cfg.streak_character.clone(),
                title: s.cfg.streak_title.clone(),
                solo_heading: s.cfg.streak_solo_heading.clone(),
                current: s.cfg.streak_current,
                best: s.cfg.streak_best,
                world_record: s.cfg.streak_world_record,
                wins: s.cfg.session_wins,
                losses: s.cfg.session_losses,
                accent_index: s.cfg.accent_index,
                use_square_font: s.cfg.use_square_font,
                pos: (
                    s.cfg.streak.x,
                    s.cfg.streak.y,
                    s.cfg.streak.scale,
                    s.cfg.streak_anchor_right,
                    s.cfg.streak_right_margin,
                ),
                game: active_game,
                desktop,
                portrait_gen: s.portrait_gen,
            };
            if caches.streak_render_cache.as_ref().is_none_or(|(cached, ..)| *cached != skey) {
                let rt0 = crate::perf_diag::start();
                let ((mut image, x, y), surfaces) = crate::glass_scene::collect_optical(optical, || {
                    render_streak_overlay_ex(&s.cfg, s.loaded_portrait.as_ref(), active_game, edit, true)
                });
                if studio {
                    image = crate::overlay::decorate_layout_studio(
                        image,
                        s.cfg.ui_lang.t("Винстрик", "Winstreak"),
                        s.cfg.streak.enabled,
                        s.cfg.ui_theme.is_glass(),
                        s.cfg.ui_lang,
                    );
                }
                crate::perf_diag::record(crate::perf_diag::PerfMetric::Render, rt0);
                caches.streak_render_cache = Some((skey, Arc::new(image), x, y, surfaces));
            }
            let (_, pm, sx, sy, surfaces) = caches.streak_render_cache.as_ref().unwrap();
            if !excl {
                bar_rects.push((*sx, *sy, pm.width() as i32, pm.height() as i32));
            }
            batch.push(OverlayUpdate {
                id: OverlayId::Streak,
                visible: true,
                x: *sx,
                y: *sy,
                surfaces: surfaces.clone(),
                edit_mode: edit,
                opacity: (s.cfg.streak.opacity.clamp(25, 100) * 255 / 100) as u8,
                exclude_from_capture: excl,
                pixmap: Some(Arc::clone(pm)),
            });
        } else {
            caches.streak_render_cache = None;
            batch.push(OverlayUpdate { id: OverlayId::Streak, visible: false, x: 0, y: 0, opacity: 255, edit_mode: edit, exclude_from_capture: excl, surfaces: Vec::new(), pixmap: None });
        }

        // 6. Crosshair (pixel-exact centering on active DBD viewport or current monitor, cached by params)
        let mut cross_bounds_upd = None;
        let cross_visible_now = s.cfg.crosshair.enabled
            && (!s.cfg.cross_hold_mode || s.crosshair_hold_active);
        if allow_vis && cross_visible_now {
            let menu_raw = crate::glass_scene::menu_hwnd().map_or(0, |h| h.0 as isize);
            let cross_bounds = crosshair_target_bounds(active_game, menu_raw);
            if cross_bounds != s.crosshair_bounds {
                cross_bounds_upd = Some(cross_bounds);
            }
            let ckey = CrosshairRenderKey {
                style: s.cfg.cross_style,
                size: s.cfg.cross_size,
                thickness: s.cfg.cross_thickness,
                gap: s.cfg.cross_gap,
                center_dot: s.cfg.cross_center_dot,
                outline: s.cfg.cross_outline,
                color: s.cfg.cross_color,
                bounds: cross_bounds,
            };
            if caches.crosshair_render_cache.as_ref().is_none_or(|(cached, ..)| *cached != ckey) {
                let rt0 = crate::perf_diag::start();
                let (pm, cx, cy) = render_crosshair_in_bounds(&s.cfg, cross_bounds);
                crate::perf_diag::record(crate::perf_diag::PerfMetric::Render, rt0);
                caches.crosshair_render_cache = Some((ckey, Arc::new(pm), cx, cy));
            }
            let (_, pm, cx, cy) = caches.crosshair_render_cache.as_ref().unwrap();
            batch.push(OverlayUpdate {
                id: OverlayId::Crosshair,
                visible: true,
                x: *cx,
                y: *cy,
                opacity: (s.cfg.crosshair.opacity.clamp(25, 100) * 255 / 100) as u8,
                edit_mode: false,
                exclude_from_capture: excl,
                surfaces: Vec::new(),
                pixmap: Some(Arc::clone(pm)),
            });
        } else {
            caches.crosshair_render_cache = None;
            batch.push(OverlayUpdate { id: OverlayId::Crosshair, visible: false, x: 0, y: 0, opacity: 255, edit_mode: false, exclude_from_capture: excl, surfaces: Vec::new(), pixmap: None });
        }

        // 7. SWF Party mini-overlay (teammate live chase indicator & room roster)
        let (swf_upd, swf_rect) = build_swf_party_overlay(&s, caches, allow_vis, game);
        batch.push(swf_upd);
        let swf_rect_upd = (swf_rect != s.swf_overlay_rect).then_some(swf_rect);

        // 8. Bloodweb Scanner Debug Preview (always click-through, excluded from screen capture!)
        if dbd_fg && s.cfg.bw_preview_enabled {
            if let Some((wx, wy, ww, wh, scan)) = s.bw_preview.as_deref() {
                if let Some((pm, x, y)) = render_bloodweb_preview_lang(scan, *wx, *wy, *ww, *wh, s.cfg.ui_lang) {
                    batch.push(OverlayUpdate {
                        id: OverlayId::BloodwebPreview,
                        visible: true,
                        x,
                        y,
                        opacity: 235,
                        edit_mode: false,
                        exclude_from_capture: true,
                        surfaces: Vec::new(), pixmap: Some(Arc::new(pm)),
                    });
                } else {
                    batch.push(OverlayUpdate { id: OverlayId::BloodwebPreview, visible: false, x: 0, y: 0, opacity: 255, edit_mode: false, exclude_from_capture: true, surfaces: Vec::new(), pixmap: None });
                }
            } else {
                batch.push(OverlayUpdate { id: OverlayId::BloodwebPreview, visible: false, x: 0, y: 0, opacity: 255, edit_mode: false, exclude_from_capture: true, surfaces: Vec::new(), pixmap: None });
            }
        } else {
            batch.push(OverlayUpdate { id: OverlayId::BloodwebPreview, visible: false, x: 0, y: 0, opacity: 255, edit_mode: false, exclude_from_capture: true, surfaces: Vec::new(), pixmap: None });
        }

        // 9. Wave 2 OverlayTools v2.0 exclusive overlays (strictly auto-hidden whenever ui_theme != OverlayTools)
        batch.extend(build_ot_suite_overlay_updates(
            &s,
            caches,
            allow_vis,
            game,
            Instant::now(),
            crate::overlay_tools::now_unix_sec(),
        ));
        // 10. On-demand Diagnostics Test Overlay (high-contrast banner rendered through the exact
        //     active compositor backend so users can verify physical in-game visibility in 1 click).
        batch.push(build_diag_test_overlay(&s, active_game, Instant::now()));
        let bar_rects_upd = (bar_rects != s.bar_overlay_rects).then_some(bar_rects);
        host.set_obs_capture_mode(s.cfg.obs_capture_mode);
        host.set_snap_context(
            s.cfg.ui_lang,
            active_game.map(|g| (g.x, g.y, g.width, g.height)),
        );
        (ds_rects_upd, ds_expired_mask, tp_rects_upd, hex_rect_upd, swf_rect_upd, bar_rects_upd, cross_bounds_upd)
    };
    // Deliver all overlay updates atomically in ONE mutex lock + ONE SetEvent so DirectComposition
    // composites everything into a single Present1 instead of splitting across 2-3 mid-batch presents!
    host.push_batch(batch);
    if ds_rects_upd.is_some()
        || ds_expired_mask != 0
        || tp_rects_upd.is_some()
        || hex_rect_upd.is_some()
        || swf_rect_upd.is_some()
        || bar_rects_upd.is_some()
        || cross_bounds_upd.is_some()
    {
        let mut s = shared.write_or_recover();
        if let Some(rects) = ds_rects_upd {
            s.ds_overlay_rects = rects;
        }
        if ds_expired_mask != 0 {
            s.ds.clear_expired_slots(ds_expired_mask);
        }
        if let Some(rects) = tp_rects_upd {
            s.tp_overlay_rects = rects;
        }
        if let Some(rect) = hex_rect_upd {
            s.hex_overlay_rect = rect;
        }
        if let Some(rect) = swf_rect_upd {
            s.swf_overlay_rect = rect;
        }
        if let Some(rects) = bar_rects_upd {
            s.bar_overlay_rects = rects;
        }
        if let Some(bounds) = cross_bounds_upd {
            s.crosshair_bounds = bounds;
        }
    }
}

pub(in crate::ui) fn build_diag_test_overlay(
    s: &SharedRuntime,
    active_game: Option<WindowRect>,
    now: Instant,
) -> OverlayUpdate {
    let excl = s.cfg.exclude_from_capture;
    let Some(until) = s.diag_test_overlay_until.filter(|&u| u > now) else {
        return OverlayUpdate {
            id: OverlayId::DiagTest,
            visible: false,
            x: 0,
            y: 0,
            opacity: 255,
            edit_mode: false,
            exclude_from_capture: excl,
            surfaces: Vec::new(),
            pixmap: None,
        };
    };
    let rem_sec = until.saturating_duration_since(now).as_secs().saturating_add(1);
    let menu_raw = crate::glass_scene::menu_hwnd().map_or(0, |h| h.0 as isize);
    let bounds = crosshair_target_bounds(active_game, menu_raw);
    let backend = s.diag_host_telemetry.backend.label(s.cfg.ui_lang);
    let (pm, x, y) = render_diag_test_banner(s.cfg.ui_lang, backend, bounds, rem_sec);
    OverlayUpdate {
        id: OverlayId::DiagTest,
        visible: true,
        x,
        y,
        opacity: 255,
        edit_mode: false,
        exclude_from_capture: excl,
        surfaces: Vec::new(),
        pixmap: Some(Arc::new(pm)),
    }
}

fn render_diag_test_banner(
    lang: UiLang,
    backend_label: &str,
    bounds: (i32, i32, i32, i32),
    rem_sec: u64,
) -> (tiny_skia::Pixmap, i32, i32) {
    use crate::overlay::{draw_text, fill_round_rect, fonts, stroke_round_rect, TextAlign};
    let (gx, gy, gw, gh) = bounds;
    let w = (gw - 24).clamp(260, 420) as u32;
    let h = 88u32;
    let mut pm = tiny_skia::Pixmap::new(w, h).expect("diag test pixmap");
    fill_round_rect(&mut pm, 2.0, 2.0, w as f32 - 4.0, h as f32 - 4.0, 12.0, [14, 22, 18, 242]);
    stroke_round_rect(&mut pm, 2.0, 2.0, w as f32 - 4.0, h as f32 - 4.0, 12.0, 2.5, [48, 214, 126, 255]);
    fill_round_rect(&mut pm, 14.0, 12.0, 10.0, 10.0, 5.0, [52, 232, 138, 255]);

    let fb = fonts();
    let title = format!(
        "{} · {}s",
        lang.t("ТЕСТ ОВЕРЛЕЯ · ОК", "OVERLAY TEST · OK"),
        rem_sec
    );
    draw_text(&mut pm, &fb.ui_bold, &title, 32.0, 9.0, w as f32 - 44.0, 15.0, [242, 255, 246, 255], TextAlign::Left, false);

    let sub = format!("{backend_label}  ·  {}×{}", gw, gh);
    draw_text(&mut pm, &fb.ui_regular, &sub, 16.0, 34.0, w as f32 - 32.0, 12.5, [186, 236, 206, 255], TextAlign::Left, false);

    let hint = lang.t(
        "Если баннер виден в игре — композитор работает исправно",
        "If visible in-game, overlay compositing is working properly",
    );
    draw_text(&mut pm, &fb.ui_regular, hint, 16.0, 58.0, w as f32 - 32.0, 11.5, [214, 224, 232, 245], TextAlign::Left, false);

    let ox = gx + (gw - w as i32) / 2;
    let oy = gy + (gh / 5).clamp(24, (gh - h as i32 - 16).max(24));
    (pm, ox, oy)
}
