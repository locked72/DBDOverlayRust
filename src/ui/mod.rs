use crate::sync_util::{CondvarExt, MutexExt, RwLockExt};
mod engine;
mod app_shell;
mod feature_search;
mod hotkeys;
mod ot_shell;
mod overlays;
mod pages;
mod runtime;
mod workers;

#[cfg(test)]
mod tests;

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex, RwLock};
use std::time::{Duration, Instant};

use eframe::egui;
use egui::{Color32, ColorImage, CornerRadius, RichText, Stroke, TextureHandle, Vec2};

use crate::bloodweb::{
    choose_next_node, project_scan_to_viewport, render_bloodweb_preview_lang, BloodwebController,
    BloodwebDetector, BloodwebPreview, BwNodeState, BwScanSummary, CatalogItem, IconCatalog,
    normalize_catalog_search,
};
use crate::capture::{
    centered_16x9_rect, crosshair_target_bounds, find_dbd_window, game_bounds, is_dbd_foreground,
    is_non_16x9_rect, is_window_borderless_or_popup_style, virtual_screen_bounds, Frame,
    GameViewport, ScreenCapturer, WindowRect,
};
use crate::config::{
    AppUiScale, Config, GameViewportMode, ModeProfileId, ModeProfileSnapshot, ObsCaptureMode,
    OverlayPosSlot, StreakCycleMode, StreakMode, StreakPortraitSet, UiLang, UiTheme, HOTKEY_LIST,
};
use crate::diag_log::{DiagLog, TabDiagEntry, TabOutcome};
use crate::ds_tracker::{DsTracker, HudGlyphDetector, SurvivorHudStatus};
use crate::hex_tracker::{hex_notice_region, hex_overlay_position, hex_strip_width, usable_hex_strip, HexDetector, HexSignal, HexTracker};
use crate::input::{
    is_alt_down, is_any_modifier_other_than_ctrl_down, is_ctrl_down, is_ctrl_z_only_down,
    is_lmb_down, poll_tab_state, HotkeyPoller, KeyCombo,
};
use crate::map_overlay::{is_endgame_ocr, render_map_overlay_ex, LoadedMapImage, MapCatalog, MapEntry};
#[cfg(test)]
use crate::map_overlay::render_map_overlay;
use crate::memes::{ChaseDetector, ChaseEvent, ChaseTimerState};
#[cfg(test)]
use crate::memes::render_chase_timer_overlay;
use crate::onevone::{
    is_lobby_play_button_bar, is_menu_esc_bar, is_post_match_continue_bar, killer_match_hud_visible,
    render_timer_overlay, AutoStartGate, OneVOneLogic, OneVOneState, OT_TIMER_THEMES,
};
use crate::match_state::{
    HudObservation, LobbyReason, LobbyTransition, MatchState,
};
use crate::overlay::{OverlayHost, OverlayId, OverlayUpdate};
use crate::small_overlays::{
    decode_crosshair_preset, encode_crosshair_preset, render_crosshair_in_bounds,
    render_streak_overlay, render_streak_overlay_ex, streak_characters_for_role, StreakPortrait,
    OT_STREAK_THEMES,
};
use crate::teammate_perks::{
    TabReadAnalysis, TeammatePerksState,
};
#[cfg(test)]
use crate::teammate_perks::analyze_tab_scoreboard;
use crate::ui_kit::{
    accent_swatch_grid_2x14, auto_badge, clean_slider, compact_segmented, configure_theme,
    configured_theme, current_lang, danger_button, draw_brand_emblem, filter_chip, font_medium,
    font_semibold, gradient_label, kbd, list_box, list_item_row, ot_card_heading,
    ot_outlined_button, ot_subcard, overlay_tools_hero_card, page_header, paint_gradient_text,
    primary_button, recommended_badge, reset_default_button, reset_value_button, row_divider,
    search_input, secondary_button, section_label, segmented, segmented_str, set_lang,
    set_show_recommendations, setting_row, setting_row_recommended, setting_toggle_row,
    setting_toggle_row_recommended, setting_toggle_row_recommended_reset, setting_toggle_row_reset,
    settings_group,
    show_recommendations, sidebar_nav_grouped, status_dot, stepper_button, styled_text_input,
    surface_card, sync_frame_font_weights, text_medium, text_semibold, theme_palette,
    toggle_switch, topbar_ghost_button, topbar_pill_button, topbar_reset_button, ui_palette,
    NavIcon, SidebarBtnTone, SidebarNavItem, UiPalette, OT_HEADER_BG, OT_HEADER_BORDER,
    OT_RECESSED_INPUT, OT_SIDEBAR_CARD, R_CARD, R_CONTAINER, R_CONTROL, R_MICRO, R_NAV, R_OT_CARD,
};
#[cfg(test)]
use crate::ui_kit::current_theme;
use crate::vision::WinOcr;


pub(in crate::ui) use engine::run_engine_loop;
pub(crate) use feature_search::{
    search_text_matches_with_layout, swap_en_to_ru, swap_ru_to_en,
};
pub(in crate::ui) use feature_search::{
    search_features_with_config, surrender_topbar_search_focus, FeatureEntry, PendingPositionReset,
    TopbarToolsState,
};
#[cfg(test)]
pub(in crate::ui) use feature_search::{search_features, search_features_for_theme};
pub(in crate::ui) use hotkeys::{
    find_hotkey_conflicts, format_conflict_labels, handle_hotkey, should_dispatch_hotkey,
};
pub(in crate::ui) use overlays::{
    build_ds_overlay, build_teammate_perks_overlay, push_all_overlays, push_chase_timer_only,
    push_map_overlay, push_ot_suite_only, push_swf_party_only, push_timer_only,
    OverlayRenderCaches,
};
#[cfg(test)]
pub(in crate::ui) use overlays::{build_ot_suite_overlay_updates, timer_position};
pub(in crate::ui) use pages::{catalog_thumbnail, TutorialAnchors, TutorialState};
#[cfg(test)]
pub(in crate::ui) use pages::{reorder_priority_item, TutorialStage, TUTORIAL_STEP_COUNT};
pub(in crate::ui) use runtime::{
    refresh_map_index, reload_portrait_async, request_map, select_map_creator, BulkDownloadState,
    MapRenderKey, SharedRuntime,
};
#[cfg(test)]
pub(in crate::ui) use runtime::MapRequests;
pub(in crate::ui) use workers::{
    hud_capture_width, needs_endgame_ocr, pablo_capture_width, queue_endgame_sample, queue_map_ocr, set_preview_route,
    should_hide_map_at_end, spawn_ocr_worker, LazyHudNameJob, TabCapture, TabJob, TabRevision,
    TabWorker,
};
#[cfg(test)]
pub(in crate::ui) use workers::{
    apply_tab_map, queue_endgame_ocr, should_defer_slow_ocr, spawn_ocr_worker_with, OcrJob,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tab {
    Bloodweb,
    Timer1v1,
    Map,
    Ds,
    TeammatePerks,
    Swf,
    StreakCrosshair,
    Pablo,
    Settings,
    EventTimers,
    SpinWheels,
    WinLoss,
    Scoreboard,
    Scrims,
    Tournament,
    Broadcast,
    EventCountdown,
    Ladder,
}

impl Tab {
    pub(in crate::ui) const fn as_key(self) -> &'static str {
        match self {
            Self::Bloodweb => "bloodweb",
            Self::Timer1v1 => "timer_1v1",
            Self::Map => "map",
            Self::Ds => "ds",
            Self::TeammatePerks => "teammate_perks",
            Self::Swf => "swf",
            Self::StreakCrosshair => "streak_crosshair",
            Self::Pablo => "pablo",
            Self::Settings => "settings",
            Self::EventTimers => "event_timers",
            Self::SpinWheels => "spin_wheels",
            Self::WinLoss => "win_loss",
            Self::Scoreboard => "scoreboard",
            Self::Scrims => "scrims",
            Self::Tournament => "tournament",
            Self::Broadcast => "broadcast",
            Self::EventCountdown => "event_countdown",
            Self::Ladder => "ladder",
        }
    }

    pub(in crate::ui) fn from_key(key: &str) -> Option<Self> {
        match key.trim() {
            "bloodweb" => Some(Self::Bloodweb),
            "timer_1v1" => Some(Self::Timer1v1),
            "map" => Some(Self::Map),
            "ds" => Some(Self::Ds),
            "teammate_perks" => Some(Self::TeammatePerks),
            "swf" => Some(Self::Swf),
            "streak_crosshair" => Some(Self::StreakCrosshair),
            "pablo" => Some(Self::Pablo),
            "settings" => Some(Self::Settings),
            "event_timers" => Some(Self::EventTimers),
            "spin_wheels" => Some(Self::SpinWheels),
            "win_loss" => Some(Self::WinLoss),
            "scoreboard" => Some(Self::Scoreboard),
            "scrims" => Some(Self::Scrims),
            "tournament" => Some(Self::Tournament),
            "broadcast" => Some(Self::Broadcast),
            "event_countdown" => Some(Self::EventCountdown),
            "ladder" => Some(Self::Ladder),
            _ => None,
        }
    }

    pub(in crate::ui) fn resolve_for_startup(cfg: &Config, after_update_startup: bool) -> Self {
        if after_update_startup {
            return Self::Settings;
        }
        let restored = Self::from_key(&cfg.last_tab).unwrap_or(Self::Bloodweb);
        if !cfg.ui_theme.is_overlay_tools() && restored.is_overlay_tools_exclusive() {
            Self::Timer1v1
        } else {
            restored
        }
    }

    #[inline]
    pub(in crate::ui) const fn is_overlay_tools_exclusive(self) -> bool {
        matches!(
            self,
            Self::EventTimers
                | Self::SpinWheels
                | Self::WinLoss
                | Self::Scoreboard
                | Self::Scrims
                | Self::Tournament
                | Self::Broadcast
                | Self::EventCountdown
                | Self::Ladder
        )
    }

    pub(in crate::ui) fn is_recommended_for_profile(self, profile: ModeProfileId) -> bool {
        match profile {
            ModeProfileId::PublicSurvivor => {
                matches!(self, Self::Pablo | Self::Map | Self::TeammatePerks | Self::Swf)
            }
            ModeProfileId::PublicKiller => matches!(self, Self::Ds | Self::StreakCrosshair),
            ModeProfileId::OneVOne => matches!(self, Self::Timer1v1),
        }
    }
}

const NAV_TABS: &[(Option<(&str, &str)>, Tab, &str, &str, NavIcon)] = &[
    (Some(("АВТОМАТИЗАЦИЯ", "AUTOMATION")), Tab::Bloodweb, "Auto Bloodweb", "Auto Bloodweb", NavIcon::Network),
    (None, Tab::Pablo, "Pablo", "Pablo", NavIcon::Activity),
    (None, Tab::Map, "Карта и коллауты", "Map & Callouts", NavIcon::Map),
    (Some(("ИГРОВЫЕ МОДУЛИ", "GAME MODULES")), Tab::Ds, "Decisive Strike", "Decisive Strike", NavIcon::Shield),
    (None, Tab::TeammatePerks, "Перки тиммейтов", "Teammate Perks", NavIcon::People),
    (None, Tab::Swf, "SWF Пати", "SWF Party", NavIcon::Party),
    (None, Tab::Timer1v1, "1v1 Таймер", "1v1 Timer", NavIcon::Timer),
    (None, Tab::StreakCrosshair, "Винстрик и прицел", "Streak & Crosshair", NavIcon::Flame),
    (Some(("СИСТЕМА", "SYSTEM")), Tab::Settings, "Настройки и бинды", "Settings & Binds", NavIcon::Settings),
];

static UI_VISIBLE_FOR_REPAINT: AtomicBool = AtomicBool::new(true);
static UI_CTX: std::sync::OnceLock<Mutex<Option<egui::Context>>> = std::sync::OnceLock::new();

pub(in crate::ui) fn register_ui_ctx(ctx: &egui::Context) {
    if let Ok(mut guard) = UI_CTX.get_or_init(|| Mutex::new(None)).lock() {
        *guard = Some(ctx.clone());
    }
}

pub(in crate::ui) fn ui_visible_for_repaint() -> bool {
    UI_VISIBLE_FOR_REPAINT.load(Ordering::Relaxed)
}

pub(in crate::ui) fn set_ui_visible_for_repaint(visible: bool) {
    UI_VISIBLE_FOR_REPAINT.store(visible, Ordering::Relaxed);
}

pub(in crate::ui) fn request_ui_repaint_if_visible(ctx: &egui::Context) {
    if UI_VISIBLE_FOR_REPAINT.load(Ordering::Relaxed) {
        ctx.request_repaint();
    }
}

pub(crate) fn notify_ui_repaint_if_visible() {
    if !UI_VISIBLE_FOR_REPAINT.load(Ordering::Relaxed) {
        return;
    }
    if let Some(lock) = UI_CTX.get() {
        if let Ok(guard) = lock.lock() {
            if let Some(ctx) = guard.as_ref() {
                ctx.request_repaint();
            }
        }
    }
}

pub(in crate::ui) fn glass_section(ui: &mut egui::Ui, key: &'static str) {
    if ui.ctx().data_mut(|data| {
        let id = egui::Id::new("glass-section-request");
        if data.get_temp::<&'static str>(id) != Some(key) {
            return false;
        }
        data.remove::<&'static str>(id);
        true
    }) {
        ui.scroll_to_cursor(Some(egui::Align::TOP));
    }
}

pub(in crate::ui) enum IconTexLookup<'a> {
    Ready(&'a TextureHandle),
    Pending,
    Missing,
}

static ICON_FRAME_SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);

pub struct DbdSuiteApp {
    root: PathBuf,
    tab: Tab,
    shared: Arc<RwLock<SharedRuntime>>,
    bw_catalog: Arc<IconCatalog>,
    bw_detector: Arc<BloodwebDetector>,
    bw_ctrl: Arc<Mutex<BloodwebController>>,
    bw_search: String,
    bw_killer_search: String,
    bw_cat_filter: String,
    bw_drag_idx: Option<usize>,
    map_search: String,
    streak_char_search: String,
    icon_textures: HashMap<String, (Option<TextureHandle>, u64)>,
    icon_decodes_this_frame: usize,
    map_preview_tex: Option<(String, Option<String>, i32, usize, TextureHandle)>,
    editing_hotkey: Option<String>,
    hotkey_buf: String,
    hotkey_just_opened: bool,
    last_save: Instant,
    dirty_cfg: bool,
    save_err_retries: u8,
    updater: crate::updater::Updater,
    update_startup: Option<crate::updater::Startup>,
    update_prompt_deferred: bool,
    update_modal_downloading: bool,
    confirm_profile_reset: Option<(ModeProfileId, Instant)>,
    tutorial: TutorialState,
    ui_scale: app_shell::UiScaleController,
    topbar_tools: TopbarToolsState,
}

// Registers the Win32 menu HWND before `glass_scene::caption(cfg.ui_theme)` applies the
// theme-appropriate DWM frame/backdrop mode (opaque titlebar in Graphite, sheet-of-glass +
// Acrylic blur in Liquid Glass).
fn register_menu_window_handle(cc: &eframe::CreationContext<'_>) {
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};
    let Ok(handle) = cc.window_handle() else { return };
    if let RawWindowHandle::Win32(win) = handle.as_raw() {
        crate::glass_scene::menu_window(win.hwnd.get());
    }
}

impl DbdSuiteApp {
    pub fn new(
        cc: &eframe::CreationContext<'_>,
        root: PathBuf,
        mut cfg: Config,
        saved_win: Option<crate::glass_scene::WindowPlacementState>,
    ) -> Self {
        register_menu_window_handle(cc);
        let ui_scale = app_shell::UiScaleController::init_for_startup(
            &cc.egui_ctx,
            cfg.app_ui_scale,
            saved_win,
            crate::glass_scene::menu_monitor_metrics(),
            crate::glass_scene::menu_outer_origin_px(),
        );
        crate::ui_lens_gl::init(cc.gl.as_ref());
        let update_startup = crate::updater::Startup::from_args(&root);
        let update_status = update_startup.as_ref().map_or(crate::updater::Status::Idle, |startup| startup.status());
        configure_theme(&cc.egui_ctx, cfg.ui_theme);
        cc.egui_ctx.send_viewport_cmd(egui::ViewportCommand::SetTheme(egui::SystemTheme::Dark));
        crate::glass_scene::caption(cfg.ui_theme);
        // Spawn overlay windows and prewarm the native D3D11 optical renderer immediately
        // in parallel with catalog loading (~20 ms startup, zero external runtime).
        let host = OverlayHost::spawn();
        if cfg.ui_theme.is_glass() && cfg.optical_streak {
            host.optical.prewarm();
        }
        cc.egui_ctx.data_mut(|data| data.remove_by_type::<egui::scroll_area::State>());
        // Load IconCatalog, BloodwebDetector, and MapCatalog in parallel to cut cold startup time!
        let (bw_catalog, bw_detector, mut map_catalog) = std::thread::scope(|scope| {
            let root_ref = &root;
            let h_cat = scope.spawn(move || Arc::new(IconCatalog::load(root_ref)));
            let h_det = scope.spawn(move || Arc::new(BloodwebDetector::load(root_ref)));
            let h_map = scope.spawn(move || MapCatalog::load(root_ref));
            (
                h_cat.join().unwrap_or_else(|_| Arc::new(IconCatalog::load(root_ref))),
                h_det.join().unwrap_or_else(|_| Arc::new(BloodwebDetector::load(root_ref))),
                h_map.join().unwrap_or_else(|_| MapCatalog::load(root_ref)),
            )
        });
        if !cfg.map_custom_dir.trim().is_empty() {
            let _ = map_catalog.load_custom_folder(std::path::Path::new(cfg.map_custom_dir.trim()));
        }
        // Automatically purge any removed hex-hash / perk / event icon IDs from saved priority queues,
        // but ONLY when the catalog actually loaded (never wipe user queues on missing assets folder!).
        let pruned_priorities = !bw_catalog.items.is_empty()
            && cfg.prune_unknown_priorities(|id| bw_catalog.by_id(id).is_some());
        let after_update = update_startup.as_ref().is_some_and(|s| !s.is_rolled_back());
        let (tutorial, tutorial_migrated) =
            TutorialState::for_startup(&mut cfg, update_startup.is_some());
        // Automatically return any custom-positioned widgets that ended up off all connected
        // monitors (e.g. after unplugging a monitor or lowering resolution) while preserving the rest.
        let startup_monitors = crate::overlay::placement::cached_monitor_rects();
        let recovered_offscreen = crate::overlay::placement::recover_offscreen_overlay_positions(
            &mut cfg,
            &startup_monitors,
            game_bounds(find_dbd_window()),
        ) > 0;
        let initial_tab = Tab::resolve_for_startup(&cfg, update_startup.is_some());
        if cfg.ui_theme.is_overlay_tools() {
            if let Some(family) = ot_shell::OtOverlayFamily::for_tab(initial_tab) {
                ot_shell::set_ot_family_expanded(&cc.egui_ctx, family, true);
            }
        }
        let migration_error =
            if pruned_priorities || tutorial_migrated || (recovered_offscreen && !cfg.save_inhibited_read_error) {
                cfg.save().err()
            } else {
                None
            };
        let bw_ctrl = Arc::new(Mutex::new(BloodwebController::new()));

        let initial_entry = map_catalog.find_same_map_for_creator(&cfg.map_last_key, &cfg.map_creator)
            .or_else(|| map_catalog.by_file_path(&cfg.map_last_key))
            .cloned();

        let mut runtime = SharedRuntime::new(cfg, &root, map_catalog, None);
        runtime.tutorial_open = tutorial.is_open();
        runtime.config_saver.seed_error(migration_error.clone());
        runtime.config_save_error = migration_error;
        let shared = Arc::new(RwLock::new(runtime));

        register_ui_ctx(&cc.egui_ctx);

        // Background threads: load Winstreak portrait, remote map index, and initial map without stalling startup!
        {
            reload_portrait_async(&shared, root.clone());
            if let Some(entry) = initial_entry {
                let mut s = shared.write_or_recover();
                request_map(&shared, &mut s, entry);
                s.map_from_startup = true;
            }
            refresh_map_index(&shared, false);
        }

        // Background master engine thread (DXGI capture + Hotkeys + HUD/DS/1v1/Tab/Pablo/OCR + Overlay push!)
        {
            let sh = shared.clone();
            let root_bg = root.clone();
            let cat_bg = bw_catalog.clone();
            let det_bg = bw_detector.clone();
            let bw_bg = bw_ctrl.clone();
            let ctx_bg = cc.egui_ctx.clone();
            std::thread::spawn(move || {
                run_engine_loop(host, sh, root_bg, cat_bg, det_bg, bw_bg, ctx_bg);
            });
        }

        let mut updater = crate::updater::Updater::new(update_status);
        if update_startup.is_none() {
            updater.check_silent(cc.egui_ctx.clone());
        }
        // Keep an existing desktop shortcut synchronized across both in-place auto-updates
        // and manual portable folder upgrades without stalling cold startup.
        {
            shared.write_or_recover().desktop_shortcut_syncing = true;
            let sh_sc = shared.clone();
            let ctx_sc = cc.egui_ctx.clone();
            std::thread::spawn(move || {
                crate::set_background_thread_priority(true);
                let (status, synced) = crate::desktop_shortcut::sync_on_startup(after_update);
                {
                    let mut s = sh_sc.write_or_recover();
                    s.desktop_shortcut_status = Some(status);
                    s.desktop_shortcut_syncing = false;
                    if synced {
                        s.desktop_shortcut_note = Some((
                            false,
                            format!("Ярлык на рабочем столе обновлён до v{}.", crate::updater::VERSION),
                        ));
                    }
                }
                ctx_sc.request_repaint();
            });
        }

        Self {
            root,
            tab: initial_tab,
            updater,
            update_startup,
            update_prompt_deferred: false,
            update_modal_downloading: false,
            confirm_profile_reset: None,
            tutorial,
            ui_scale,
            topbar_tools: TopbarToolsState::default(),
            shared,
            bw_catalog,
            bw_detector,
            bw_ctrl,
            bw_search: String::new(),
            bw_killer_search: String::new(),
            bw_cat_filter: "all".into(),
            bw_drag_idx: None,
            map_search: String::new(),
            streak_char_search: String::new(),
            icon_textures: HashMap::new(),
            icon_decodes_this_frame: 0,
            map_preview_tex: None,
            editing_hotkey: None,
            hotkey_buf: String::new(),
            hotkey_just_opened: false,
            last_save: Instant::now(),
            dirty_cfg: false,
            save_err_retries: 0,
        }
    }

    pub(in crate::ui) fn load_icon_texture_state(&mut self, ctx: &egui::Context, item: &CatalogItem) -> IconTexLookup<'_> {
        const MAX_DECODES_PER_FRAME: usize = 24;
        let frame_seq = ICON_FRAME_SEQ.load(Ordering::Relaxed);
        if !self.icon_textures.contains_key(&item.id) {
            if self.icon_decodes_this_frame >= MAX_DECODES_PER_FRAME {
                ctx.request_repaint();
                return IconTexLookup::Pending;
            }
            self.icon_decodes_this_frame += 1;
            let full = self.root.join(&item.image);
            let loaded = image::open(&full).ok().map(|img| {
                let small = catalog_thumbnail(&img, &item.rarity);
                let ci = ColorImage::from_rgba_unmultiplied(
                    [small.width() as usize, small.height() as usize],
                    small.as_raw(),
                );
                ctx.load_texture(&item.id, ci, egui::TextureOptions::LINEAR)
            });
            // Negative-cache missing/corrupt icon paths as `None` so we never hit disk every frame.
            self.icon_textures.insert(item.id.clone(), (loaded, frame_seq));
        }
        if let Some((opt, last_used)) = self.icon_textures.get_mut(&item.id) {
            *last_used = frame_seq;
            match opt.as_ref() {
                Some(tex) => IconTexLookup::Ready(tex),
                None => IconTexLookup::Missing,
            }
        } else {
            IconTexLookup::Missing
        }
    }

    pub(in crate::ui) fn load_icon_texture(&mut self, ctx: &egui::Context, item: &CatalogItem) -> Option<&TextureHandle> {
        match self.load_icon_texture_state(ctx, item) {
            IconTexLookup::Ready(tex) => Some(tex),
            IconTexLookup::Pending | IconTexLookup::Missing => None,
        }
    }

    fn trim_icon_texture_cache(&mut self) {
        const HIGH_WATER: usize = 320;
        const LOW_WATER: usize = 220;
        if self.icon_textures.len() <= HIGH_WATER {
            return;
        }
        let mut by_age: Vec<(u64, String)> = self
            .icon_textures
            .iter()
            .map(|(k, (_, seq))| (*seq, k.clone()))
            .collect();
        by_age.sort_unstable_by_key(|(seq, _)| *seq);
        let to_drop = self.icon_textures.len().saturating_sub(LOW_WATER);
        for (_, k) in by_age.into_iter().take(to_drop) {
            self.icon_textures.remove(&k);
        }
    }

    pub(in crate::ui) fn mark_dirty(&mut self) {
        self.dirty_cfg = true;
        self.save_err_retries = 0;
        crate::overlay::placement::invalidate_recorded_placements();
        self.shared.write_or_recover().overlays_dirty = true;
    }

    pub(in crate::ui) fn select_map_async(&self, file_path: String) {
        let mut s = self.shared.write_or_recover();
        if let Some(entry) = s.map_catalog.by_file_path(&file_path).cloned() {
            s.cfg.map.enabled = true;
            s.cfg.map_hidden = false;
            s.cfg.map_auto_hidden = false;
            s.match_state.hidden_by_endgame_at = None;
            s.cfg.map_creator = entry.creator.clone();
            request_map(&self.shared, &mut s, entry);
            s.save_config();
        }
    }
}

