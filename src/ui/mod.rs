use crate::sync_util::{CondvarExt, MutexExt, RwLockExt};
mod engine;
mod hotkeys;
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
    choose_next_node, render_bloodweb_preview_lang, BloodwebController, BloodwebDetector, BloodwebPreview,
    BwNodeState, BwScanSummary, CatalogItem, IconCatalog, normalize_catalog_search,
};
use crate::capture::{
    crosshair_target_bounds, find_dbd_window, game_bounds, is_dbd_foreground,
    virtual_screen_bounds, Frame, ScreenCapturer, WindowRect,
};
use crate::config::{Config, ModeProfileId, ModeProfileSnapshot, StreakPortraitSet, UiLang, UiTheme, HOTKEY_LIST};
use crate::diag_log::{DiagLog, TabDiagEntry, TabOutcome};
use crate::ds_tracker::{DsTracker, HudGlyphDetector, SurvivorHudStatus};
use crate::hex_tracker::{hex_notice_region, hex_overlay_position, hex_strip_width, usable_hex_strip, HexDetector, HexSignal, HexTracker};
use crate::input::{
    is_alt_down, is_any_modifier_other_than_ctrl_down, is_ctrl_down, is_lmb_down, poll_tab_state,
    HotkeyPoller, KeyCombo,
};
use crate::map_overlay::{is_endgame_ocr, render_map_overlay, LoadedMapImage, MapCatalog, MapEntry};
use crate::memes::{
    render_chase_timer_overlay, ChaseDetector, ChaseEvent, ChaseTimerState,
};
use crate::onevone::{
    is_lobby_play_button_bar, is_menu_esc_bar, killer_match_hud_visible, render_timer_overlay,
    AutoStartGate, OneVOneLogic, OneVOneState, PALETTE,
};
use crate::match_state::{
    HudObservation, LobbyReason, LobbyTransition, MatchState,
};
use crate::overlay::{OverlayHost, OverlayId, OverlayUpdate};
use crate::small_overlays::{
    render_crosshair_in_bounds, render_streak_overlay, StreakPortrait, POPULAR_CHARACTERS,
};
use crate::teammate_perks::{
    TabReadAnalysis, TeammatePerksState,
};
#[cfg(test)]
use crate::teammate_perks::analyze_tab_scoreboard;
use crate::ui_kit::{
    clean_slider, configure_theme, configured_theme,
    current_lang, danger_button, draw_brand_emblem, filter_chip, font_medium, kbd, list_box,
    list_item_row, page_header, primary_button, row_divider, search_input, secondary_button,
    section_label, segmented, segmented_str, set_lang, setting_row, setting_toggle_row,
    sidebar_nav_grouped, status_dot, surface_card, sync_frame_font_weights,
    text_medium, text_semibold, theme_palette, topbar_pill_button, ui_palette, NavIcon,
    SidebarBtnTone, DANGER_TEXT, R_CARD, R_CONTAINER, R_CONTROL, R_MICRO, R_NAV, STATUS_IDLE,
    STATUS_OK, STATUS_WARN, SUCCESS_BG, SUCCESS_BORDER, SUCCESS_TEXT, UiPalette,
};
#[cfg(test)]
use crate::ui_kit::current_theme;
use crate::vision::WinOcr;


pub(in crate::ui) use engine::run_engine_loop;
pub(in crate::ui) use hotkeys::handle_hotkey;
pub(in crate::ui) use overlays::{
    push_all_overlays, push_chase_timer_only, push_ds, push_map_overlay, push_teammate_perks,
    push_timer_only, OverlayRenderCaches,
};
#[cfg(test)]
pub(in crate::ui) use overlays::timer_position;
pub(in crate::ui) use pages::catalog_thumbnail;
#[cfg(test)]
pub(in crate::ui) use pages::reorder_priority_item;
pub(in crate::ui) use runtime::{
    refresh_map_index, reload_portrait_async, request_map, select_map_creator, BulkDownloadState,
    MapRenderKey, SharedRuntime,
};
#[cfg(test)]
pub(in crate::ui) use runtime::MapRequests;
pub(in crate::ui) use workers::{
    hud_capture_width, needs_endgame_ocr, queue_endgame_sample, queue_map_ocr, set_preview_route,
    should_hide_map_at_end, spawn_ocr_worker, LazyHudNameJob, TabCapture, TabJob, TabRevision,
    TabWorker,
};
#[cfg(test)]
pub(in crate::ui) use workers::{
    apply_tab_map, queue_endgame_ocr, spawn_ocr_worker_with, OcrJob,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tab {
    Bloodweb,
    Timer1v1,
    Map,
    Ds,
    TeammatePerks,
    StreakCrosshair,
    Pablo,
    Settings,
}

const NAV_TABS: &[(Option<(&str, &str)>, Tab, &str, &str, NavIcon)] = &[
    (Some(("АВТОМАТИЗАЦИЯ", "AUTOMATION")), Tab::Bloodweb, "Auto Bloodweb", "Auto Bloodweb", NavIcon::Network),
    (None, Tab::Pablo, "Pablo", "Pablo", NavIcon::Activity),
    (None, Tab::Map, "Карта и коллауты", "Map & Callouts", NavIcon::Map),
    (Some(("ИГРОВЫЕ МОДУЛИ", "GAME MODULES")), Tab::Ds, "Decisive Strike", "Decisive Strike", NavIcon::Shield),
    (None, Tab::TeammatePerks, "Перки тиммейтов", "Teammate Perks", NavIcon::People),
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

pub(in crate::ui) fn notify_ui_repaint_if_visible() {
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
}

// A decorated WGL window needs the DWM frame extended behind its client pixels.
fn enable_desktop_composition(cc: &eframe::CreationContext<'_>) {
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};
    use windows::Win32::{Foundation::HWND, Graphics::Dwm::DwmExtendFrameIntoClientArea, UI::Controls::MARGINS};
    let Ok(handle) = cc.window_handle() else { return };
    if let RawWindowHandle::Win32(win) = handle.as_raw() {
        crate::glass_scene::menu_window(win.hwnd.get());
        let margins = MARGINS {
            cxLeftWidth: -1,
            cxRightWidth: -1,
            cyTopHeight: -1,
            cyBottomHeight: -1,
        };
        if let Err(error) = unsafe { DwmExtendFrameIntoClientArea(HWND(win.hwnd.get() as *mut _), &margins) } {
            crate::log_step(&format!("DWM transparency: {error}"));
        }
    }
}

impl DbdSuiteApp {
    pub fn new(cc: &eframe::CreationContext<'_>, root: PathBuf) -> Self {
        enable_desktop_composition(cc);
        crate::ui_lens_gl::init(cc.gl.as_ref());
        let update_startup = crate::updater::Startup::from_args(&root);
        let update_status = update_startup.as_ref().map_or(crate::updater::Status::Idle, |startup| startup.status());
        let mut cfg = Config::load();
        configure_theme(&cc.egui_ctx, cfg.ui_theme);
        crate::glass_scene::caption(cfg.ui_theme);
        // Spawn overlay windows and prewarm the native D3D11 optical renderer immediately
        // in parallel with catalog loading (~20 ms startup, zero external runtime).
        let host = OverlayHost::spawn();
        if cfg.ui_theme.is_glass() && cfg.optical_streak {
            host.optical.prewarm();
        }
        cc.egui_ctx.data_mut(|data| data.remove_by_type::<egui::scroll_area::State>());
        // Load IconCatalog, BloodwebDetector, and MapCatalog in parallel to cut cold startup time!
        let (bw_catalog, bw_detector, map_catalog) = std::thread::scope(|scope| {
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
        // Automatically purge any removed hex-hash / perk / event icon IDs from saved priority queues,
        // but ONLY when the catalog actually loaded (never wipe user queues on missing assets folder!).
        let migration_error = if !bw_catalog.items.is_empty() && cfg.prune_unknown_priorities(|id| bw_catalog.by_id(id).is_some()) {
            cfg.save().err()
        } else {
            None
        };
        let bw_ctrl = Arc::new(Mutex::new(BloodwebController::new()));

        let initial_entry = map_catalog.find_same_map_for_creator(&cfg.map_last_key, &cfg.map_creator)
            .or_else(|| map_catalog.by_file_path(&cfg.map_last_key))
            .cloned();

        let mut runtime = SharedRuntime::new(cfg, &root, map_catalog, None);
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

        Self {
            root,
            tab: if update_startup.is_some() { Tab::Settings } else { Tab::Bloodweb },
            updater,
            update_startup,
            update_prompt_deferred: false,
            update_modal_downloading: false,
            confirm_profile_reset: None,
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

impl eframe::App for DbdSuiteApp {
    fn clear_color(&self, _: &egui::Visuals) -> [f32; 4] {
        [0.0; 4]
    }

    fn on_exit(&mut self, gl: Option<&eframe::glow::Context>) {
        crate::ui_lens_gl::shutdown(gl);
        self.bw_ctrl.lock_or_recover().shutdown();
        let (saver, cfg, needs_flush) = {
            let s = self.shared.read_or_recover();
            let pending = s.config_saver.has_pending_or_inflight();
            let (saver, cfg) = s.clone_saver_and_cfg();
            let needs_flush = self.dirty_cfg
                || pending
                || s.config_save_error.is_some()
                || s.config_saver.last_error().is_some();
            (saver, cfg, needs_flush)
        };
        if needs_flush {
            let _ = saver.flush_sync(cfg, true);
        } else {
            saver.wait_idle(true);
        }
    }

    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        if let Some(startup) = self.update_startup.take() {
            startup.ready();
        }
        let bg_err_update = {
            let s = self.shared.read_or_recover();
            let bg_err = s.config_saver.last_error();
            (bg_err != s.config_save_error).then_some(bg_err)
        };
        if let Some(bg_err) = bg_err_update {
            self.shared.write_or_recover().config_save_error = bg_err;
        }
        if self.updater.poll(|| {
            let (saver, cfg, needs_flush) = {
                let s = self.shared.read_or_recover();
                let pending = s.config_saver.has_pending_or_inflight();
                let (saver, cfg) = s.clone_saver_and_cfg();
                let needs_flush = self.dirty_cfg
                    || pending
                    || s.config_save_error.is_some()
                    || s.config_saver.last_error().is_some();
                (saver, cfg, needs_flush)
            };
            if needs_flush {
                if let Err(error) = saver.flush_sync(cfg, false) {
                    self.shared.write_or_recover().config_save_error = Some(error.clone());
                    return Err(format!("Обновление отложено до сохранения настроек ({error})."));
                }
                self.shared.write_or_recover().config_save_error = None;
                self.dirty_cfg = false;
                self.save_err_retries = 0;
            } else {
                saver.wait_idle(false);
            }
            Ok(())
        }) {
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            return;
        }
        // Advance LRU frame clock, trim stale off-screen icon textures between frames (never mid-frame!),
        // and reset per-frame decode budget so large Bloodweb grids load progressively without hitches.
        ICON_FRAME_SEQ.fetch_add(1, Ordering::Relaxed);
        self.trim_icon_texture_cache();
        self.icon_decodes_this_frame = 0;
        // Event-driven repaint scheduling: 0 Hz when completely idle or hidden behind DBD/minimized;
        // smooth live ticks only while active timers, downloads, Auto Bloodweb, or debounced saves run!
        let bw_on = self.bw_ctrl.lock().map(|c| c.is_running()).unwrap_or(false);
        let dl_update = matches!(self.updater.status, crate::updater::Status::Downloading(..));
        let (fast_ui, dbd_fg_now, theme, lang, has_save_err) = {
            let s = self.shared.read_or_recover();
            let live_1v1 = s.cfg.timer.enabled && s.timer.state == OneVOneState::Running && self.tab == Tab::Timer1v1;
            let live_pablo = s.cfg.chase_timer.enabled && s.chase_timer.running && self.tab == Tab::Pablo;
            let live_ds = s.cfg.ds.enabled && s.ds.any_active_for(s.cfg.ds_duration_sec) && self.tab == Tab::Ds;
            (
                live_1v1
                    || live_pablo
                    || live_ds
                    || s.bulk_dl.active
                    || dl_update
                    || bw_on,
                s.dbd_foreground,
                s.cfg.ui_theme,
                s.cfg.ui_lang,
                s.config_save_error.is_some(),
            )
        };
        if configured_theme(ctx) != Some(theme) {
            configure_theme(ctx, theme);
            crate::glass_scene::caption(theme);
        }
        sync_frame_font_weights(ctx);
        if current_lang(ctx) != lang {
            set_lang(ctx, lang);
        }
        let palette = theme_palette(theme);
        let ui_visible = UI_VISIBLE_FOR_REPAINT.load(Ordering::Relaxed);
        let minimized = ctx.input(|i| i.viewport().minimized == Some(true));

        if !has_save_err {
            self.save_err_retries = 0;
        }
        let can_retry_err = has_save_err && self.save_err_retries < 3;
        let retry_after = if can_retry_err {
            Duration::from_secs(3)
        } else {
            Duration::from_millis(450)
        };
        if (self.dirty_cfg || can_retry_err) && self.last_save.elapsed() > retry_after {
            let was_err_retry = !self.dirty_cfg && can_retry_err;
            {
                let mut s = self.shared.write_or_recover();
                s.save_config();
                self.dirty_cfg = false;
                if was_err_retry {
                    self.save_err_retries = self.save_err_retries.saturating_add(1);
                }
            }
            self.last_save = Instant::now();
        }
        let next_repaint_ms = if self.dirty_cfg {
            Some(460u64)
        } else if can_retry_err {
            Some(3000)
        } else if minimized || !ui_visible {
            None
        } else if fast_ui {
            Some(if dbd_fg_now { 600 } else { 120 })
        } else if self.confirm_profile_reset.is_some() {
            Some(500)
        } else {
            None
        };
        if let Some(delay_ms) = next_repaint_ms {
            ctx.request_repaint_after(Duration::from_millis(delay_ms));
        }
        let unfocused = ctx.input(|i| i.focused == false);
        if (minimized || unfocused) && self.editing_hotkey.is_some() {
            self.editing_hotkey = None;
            self.hotkey_just_opened = false;
            self.shared.write_or_recover().hotkey_editing = false;
        }
        if minimized {
            if self.dirty_cfg {
                self.shared.write_or_recover().save_config();
                self.dirty_cfg = false;
                self.last_save = Instant::now();
            }
            return;
        }

        if palette.glass {
            crate::glass_scene::begin();
            let bounds = ctx.screen_rect();
            let p = ctx.pixels_per_point();
            crate::glass_scene::plate(bounds.left() * p, bounds.top() * p, bounds.width() * p, bounds.height() * p, 10.0 * p);
        }

        // Unified Top Command Bar (Brand + 1-click Mode Profiles + Quick Utility Pills)
        let mut topbar_changed = false;
        let topbar_resp = egui::TopBottomPanel::top("top_command_bar")
            .resizable(false)
            .exact_height(46.0)
            .show_separator_line(false)
            .frame(
                egui::Frame::new()
                    .fill(palette.sidebar)
                    .stroke(Stroke::NONE)
                    .inner_margin(egui::Margin::symmetric(14, 7)),
            )
            .show(ctx, |ui| {
                let full_w = ui.available_width();
                let compact = full_w < 980.0;
                ui.allocate_ui_with_layout(
                    Vec2::new(full_w, 32.0),
                    egui::Layout::left_to_right(egui::Align::Center),
                    |ui| {
                        // Left: Brand emblem + title + version badge
                        ui.spacing_mut().item_spacing.x = 7.0;
                        let (emblem_rect, _) = ui.allocate_exact_size(Vec2::splat(22.0), egui::Sense::hover());
                        if ui.is_rect_visible(emblem_rect) {
                            draw_brand_emblem(ui.painter(), emblem_rect.center(), 22.0, palette);
                        }
                        ui.label(text_semibold("DBD Overlay", 14.5, palette.text));
                        let version = crate::updater::VERSION.split('-').next().unwrap_or(crate::updater::VERSION);
                        egui::Frame::new()
                            .fill(palette.track)
                            .corner_radius(CornerRadius::same(R_MICRO))
                            .inner_margin(egui::Margin::symmetric(5, 1))
                            .show(ui, |ui| {
                                ui.label(RichText::new(format!("v{version}")).monospace().size(10.0).color(palette.muted))
                                    .on_hover_text(crate::updater::VERSION);
                            });

                        let center_gap = ((full_w - 860.0) * 0.25).clamp(12.0, 56.0);
                        ui.add_space(center_gap);

                        // Center: 1-click Mode Profile Switcher pill (Public Surv / Public Killer / 1v1 / Stream)
                        let (active_prof, prof_hk, summaries) = {
                            let s = self.shared.read_or_recover();
                            let summaries: [String; 4] = ModeProfileId::ALL.map(|id| {
                                let snap = if s.cfg.active_profile == Some(id) {
                                    ModeProfileSnapshot::from_config(&s.cfg)
                                } else {
                                    s.cfg.mode_profiles.get(&id).cloned()
                                        .unwrap_or_else(|| ModeProfileSnapshot::preset(id))
                                };
                                snap.summary(lang)
                            });
                            (s.cfg.active_profile, s.cfg.hotkey("profile_next").map(str::to_owned), summaries)
                        };
                        if self.confirm_profile_reset.is_some_and(|(_, at)| at.elapsed() >= Duration::from_secs(3)) {
                            self.confirm_profile_reset = None;
                        }
                        let mut switch_to: Option<ModeProfileId> = None;
                        let mut reset_id: Option<ModeProfileId> = None;
                        egui::Frame::new()
                            .fill(palette.track)
                            .stroke(Stroke::new(1.0_f32, palette.border))
                            .corner_radius(CornerRadius::same(R_CONTAINER))
                            .inner_margin(egui::Margin::same(2))
                            .show(ui, |ui| {
                                ui.spacing_mut().item_spacing.x = 2.0;
                                ui.spacing_mut().button_padding = Vec2::new(if compact { 8.0 } else { 10.0 }, 3.0);
                                ui.horizontal(|ui| {
                                    for (idx, id) in ModeProfileId::ALL.into_iter().enumerate() {
                                        let selected = active_prof == Some(id);
                                        let armed_reset = self.confirm_profile_reset.is_some_and(|(rid, _)| rid == id);
                                        let label_txt = if armed_reset {
                                            lang.t("Сбросить?", "Reset?")
                                        } else if compact {
                                            id.short_label(lang)
                                        } else {
                                            id.full_label(lang)
                                        };
                                        let label_rt = if armed_reset {
                                            text_medium(label_txt, 11.4, DANGER_TEXT)
                                        } else if selected {
                                            text_medium(label_txt, 11.4, palette.accent_on_container)
                                        } else {
                                            RichText::new(label_txt).size(11.4).color(palette.secondary)
                                        };
                                        let btn = egui::Button::new(label_rt)
                                            .fill(if armed_reset {
                                                crate::ui_kit::DANGER_BG
                                            } else if selected {
                                                palette.active
                                            } else {
                                                Color32::TRANSPARENT
                                            })
                                            .stroke(if armed_reset {
                                                Stroke::new(1.0_f32, crate::ui_kit::DANGER_BORDER)
                                            } else {
                                                Stroke::NONE
                                            })
                                            .corner_radius(CornerRadius::same(R_CONTROL))
                                            .min_size(Vec2::new(0.0, 22.0));
                                        let hk_line = prof_hk
                                            .as_deref()
                                            .map(|k| format!("\n{}: {k}", lang.t("Хоткей переключения", "Cycle hotkey")))
                                            .unwrap_or_default();
                                        let tip = format!(
                                            "{}\n{}{}\n{}",
                                            id.full_label(lang),
                                            summaries[idx],
                                            hk_line,
                                            if armed_reset {
                                                lang.t("ПКМ ещё раз — подтвердить сброс профиля", "Right-click again to confirm profile reset")
                                            } else {
                                                lang.t("ПКМ дважды — сбросить по умолчанию", "Right-click twice to reset to default")
                                            },
                                        );
                                        let resp = ui.add(btn)
                                            .on_hover_cursor(egui::CursorIcon::PointingHand)
                                            .on_hover_text(tip);
                                        if palette.glass {
                                            crate::glass_scene::control(ui, resp.rect, f32::from(R_CONTROL));
                                            if selected {
                                                ui.painter().add(crate::ui_kit::glass_surface(ui, resp.rect, f32::from(R_CONTROL)));
                                            }
                                        }
                                        if resp.clicked() {
                                            self.confirm_profile_reset = None;
                                            switch_to = Some(id);
                                        } else if resp.secondary_clicked() {
                                            if armed_reset {
                                                self.confirm_profile_reset = None;
                                                reset_id = Some(id);
                                            } else {
                                                self.confirm_profile_reset = Some((id, Instant::now()));
                                            }
                                        }
                                    }
                                });
                            });
                        if let Some(id) = switch_to {
                            self.shared.write_or_recover().apply_mode_profile(id);
                            topbar_changed = true;
                            ctx.request_repaint();
                        } else if let Some(id) = reset_id {
                            self.shared.write_or_recover().reset_mode_profile(id);
                            topbar_changed = true;
                            ctx.request_repaint();
                        }

                        // Right: Quick utility pills (RU/EN, OBS, DBD Only, Move Overlays, Layout HUD)
                        // Snapshot under a short shared read lock; only take a write lock if a pill is clicked.
                        let (cur_lang_en, cur_excl, cur_dbd_only, cur_edit, cur_studio, edit_hk) = {
                            let s = self.shared.read_or_recover();
                            (
                                s.cfg.ui_lang.is_en(),
                                s.cfg.exclude_from_capture,
                                s.cfg.only_when_dbd_active,
                                s.cfg.edit_mode,
                                s.layout_studio_mode,
                                s.cfg.hotkey("edit").map(str::to_owned),
                            )
                        };
                        let mut toggle_lang = false;
                        let mut toggle_obs = false;
                        let mut toggle_dbd_only = false;
                        let mut toggle_edit = false;
                        let mut toggle_studio = false;
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            ui.spacing_mut().item_spacing.x = 6.0;

                            // 1. Language toggle pill (RU / EN)
                            let lang_code = if cur_lang_en { "EN" } else { "RU" };
                            if topbar_pill_button(ui, lang_code, SidebarBtnTone::Neutral, 26.0, true)
                                .on_hover_text(lang.t(
                                    "Переключить язык интерфейса (RU / EN)",
                                    "Switch interface language (RU / EN)",
                                ))
                                .clicked()
                            {
                                toggle_lang = true;
                            }

                            // 2. Hide from OBS toggle pill
                            let obs_tone = if cur_excl {
                                SidebarBtnTone::ActiveOk
                            } else {
                                SidebarBtnTone::Neutral
                            };
                            if topbar_pill_button(ui, "OBS", obs_tone, 26.0, false)
                                .on_hover_text(if cur_excl {
                                    lang.t("Скрытие от OBS / Discord: ВКЛ (нажмите, чтобы показать)", "Hide from OBS / Discord: ON (click to disable)")
                                } else {
                                    lang.t("Скрыть оверлеи от OBS / Discord (сейчас видны)", "Hide overlays from OBS / Discord (currently visible)")
                                })
                                .clicked()
                            {
                                toggle_obs = true;
                            }

                            // 3. Only when DBD is active toggle pill
                            let dbd_only_lbl = if compact {
                                "DBD"
                            } else {
                                lang.t("Только DBD", "DBD Only")
                            };
                            let dbd_only_tone = if cur_dbd_only {
                                SidebarBtnTone::ActiveAccent
                            } else {
                                SidebarBtnTone::Neutral
                            };
                            if topbar_pill_button(ui, dbd_only_lbl, dbd_only_tone, 26.0, false)
                                .on_hover_text(if cur_dbd_only {
                                    lang.t("Показывать оверлеи только в DBD: ВКЛ", "Show overlays only while DBD is focused: ON")
                                } else {
                                    lang.t("Показывать оверлеи только в DBD: ВЫКЛ (видны поверх рабочего стола)", "Show overlays only while DBD is focused: OFF")
                                })
                                .clicked()
                            {
                                toggle_dbd_only = true;
                            }

                            // 4. Move Overlays toggle pill
                            let edit_lbl = if compact {
                                lang.t("Двигать", "Move")
                            } else {
                                lang.t("Перемещение", "Move")
                            };
                            let edit_tone = if cur_edit {
                                SidebarBtnTone::ActiveWarn
                            } else {
                                SidebarBtnTone::Neutral
                            };
                            let edit_tip = format!(
                                "{}{}",
                                lang.t(
                                    "Разрешить перетаскивание включённых оверлеев прямо поверх игры",
                                    "Allow dragging currently active overlays directly over the game",
                                ),
                                edit_hk
                                    .as_deref()
                                    .map(|k| format!(" ({k})"))
                                    .unwrap_or_default(),
                            );
                            if topbar_pill_button(ui, edit_lbl, edit_tone, 26.0, false)
                                .on_hover_text(edit_tip)
                                .clicked()
                            {
                                toggle_edit = true;
                            }

                            // 5. Layout Studio (Макет HUD) toggle pill
                            let studio_lbl = if compact {
                                lang.t("Макет", "Layout")
                            } else {
                                lang.t("Макет HUD", "HUD Layout")
                            };
                            let studio_tone = if cur_studio {
                                SidebarBtnTone::ActiveOk
                            } else {
                                SidebarBtnTone::Neutral
                            };
                            if topbar_pill_button(ui, studio_lbl, studio_tone, 26.0, false)
                                .on_hover_text(lang.t(
                                    "Показать все оверлеи на экране сразу — двигайте ЛКМ и включайте/выключайте ПКМ",
                                    "Preview all overlays on screen at once — LMB to drag, RMB to toggle ON/OFF",
                                ))
                                .clicked()
                            {
                                toggle_studio = true;
                            }
                        });
                        if toggle_lang || toggle_obs || toggle_dbd_only || toggle_edit || toggle_studio {
                            let mut s = self.shared.write_or_recover();
                            if toggle_lang {
                                s.cfg.ui_lang = if s.cfg.ui_lang.is_en() { UiLang::Ru } else { UiLang::En };
                                let new_lang = s.cfg.ui_lang;
                                let refreshed_title = s.loaded_map.as_ref().and_then(|map| {
                                    s.map_catalog.entries.iter()
                                        .find(|e| e.file_path == map.file_path)
                                        .map(|entry| entry.overlay_title_for(new_lang))
                                });
                                if let (Some(map), Some(title)) = (s.loaded_map.as_mut(), refreshed_title) {
                                    map.title = title;
                                }
                                s.overlays_dirty = true;
                                topbar_changed = true;
                                ctx.request_repaint();
                            }
                            if toggle_obs {
                                s.cfg.exclude_from_capture = !s.cfg.exclude_from_capture;
                                s.overlay_error = None;
                                topbar_changed = true;
                            }
                            if toggle_dbd_only {
                                s.cfg.only_when_dbd_active = !s.cfg.only_when_dbd_active;
                                topbar_changed = true;
                            }
                            if toggle_edit {
                                s.cfg.edit_mode = !s.cfg.edit_mode;
                                if s.cfg.edit_mode {
                                    s.layout_studio_mode = false;
                                }
                                topbar_changed = true;
                            }
                            if toggle_studio {
                                s.layout_studio_mode = !s.layout_studio_mode;
                                if s.layout_studio_mode {
                                    s.cfg.edit_mode = false;
                                }
                                s.overlays_dirty = true;
                            }
                        }
                    },
                );
            });
        {
            let tr = topbar_resp.response.rect;
            ctx.layer_painter(topbar_resp.response.layer_id).line_segment(
                [egui::Pos2::new(tr.left(), tr.bottom() - 0.5), egui::Pos2::new(tr.right(), tr.bottom() - 0.5)],
                Stroke::new(1.0_f32, palette.divider),
            );
            if palette.glass {
                let p = ctx.pixels_per_point();
                crate::glass_scene::plate(tr.left() * p, tr.top() * p, tr.width() * p, tr.height() * p, 10.0 * p);
            }
        }

        // Contextual Layout Studio bar (only shown while Layout Studio is active)
        let layout_studio_active = self.shared.read_or_recover().layout_studio_mode;
        if layout_studio_active {
            egui::TopBottomPanel::top("layout_studio_banner")
                .resizable(false)
                .exact_height(34.0)
                .show_separator_line(false)
                .frame(
                    egui::Frame::new()
                        .fill(SUCCESS_BG)
                        .stroke(Stroke::new(1.0_f32, SUCCESS_BORDER))
                        .inner_margin(egui::Margin::symmetric(14, 5)),
                )
                .show(ctx, |ui| {
                    ui.horizontal_centered(|ui| {
                        status_dot(ui, STATUS_OK);
                        ui.label(text_medium(
                            lang.t(
                                "Свободный макет активен · ЛКМ — перетаскивать оверлеи · ПКМ — вкл/выкл",
                                "Layout Studio active · LMB to drag overlays · RMB to toggle ON/OFF",
                            ),
                            12.0,
                            SUCCESS_TEXT,
                        ));
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            ui.spacing_mut().item_spacing.x = 6.0;
                            if topbar_pill_button(ui, lang.t("Готово", "Done"), SidebarBtnTone::ActiveOk, 22.0, false).clicked() {
                                let mut s = self.shared.write_or_recover();
                                s.layout_studio_mode = false;
                                s.overlays_dirty = true;
                            }
                            if topbar_pill_button(ui, lang.t("По умолчанию", "Reset Positions"), SidebarBtnTone::Neutral, 22.0, false).clicked() {
                                let mut s = self.shared.write_or_recover();
                                s.cfg.reset_overlay_positions();
                                s.overlays_dirty = true;
                                topbar_changed = true;
                            }
                        });
                    });
                });
        }
        if topbar_changed {
            self.mark_dirty();
        }

        // Clean Breathable Left Navigation Rail (grouped module tabs + compact bottom DBD status card)
        let sidebar_resp = egui::SidePanel::left("sidebar")
            .resizable(false)
            .exact_width(214.0)
            .show_separator_line(false)
            .frame(
                egui::Frame::new()
                    .fill(palette.sidebar)
                    .stroke(Stroke::NONE)
                    .inner_margin(egui::Margin::symmetric(12, 12)),
            )
            .show(ctx, |ui| {
                // Pinned bottom compact live DBD telemetry card (replaces old crammed sidebar footer!)
                egui::TopBottomPanel::bottom("sidebar_status_footer")
                    .frame(egui::Frame::NONE)
                    .show_separator_line(false)
                    .show_inside(ui, |ui| {
                        let (dbd_on, dbd_fg, dxgi, overlay_err, save_err) = {
                            let s = self.shared.read_or_recover();
                            (
                                s.dbd_running,
                                s.dbd_foreground,
                                s.using_dxgi,
                                s.overlay_error.clone(),
                                s.config_save_error.clone(),
                            )
                        };
                        ui.add_space(6.0);
                        let mut glass_slot = None;
                        let card = egui::Frame::new()
                            .fill(palette.card)
                            .stroke(Stroke::new(1.0_f32, palette.border))
                            .corner_radius(CornerRadius::same(R_CONTAINER))
                            .inner_margin(egui::Margin::symmetric(10, 8))
                            .show(ui, |ui| {
                                if palette.glass {
                                    glass_slot = Some(ui.painter().add(egui::Shape::Noop));
                                }
                                ui.set_min_width(ui.available_width());
                                ui.horizontal(|ui| {
                                    let dot_col = if dbd_fg {
                                        STATUS_OK
                                    } else if dbd_on {
                                        STATUS_WARN
                                    } else {
                                        STATUS_IDLE
                                    };
                                    status_dot(ui, dot_col);
                                    let lbl = if dbd_fg {
                                        lang.t("DBD в фокусе", "DBD Focused")
                                    } else if dbd_on {
                                        lang.t("DBD запущен", "DBD Running")
                                    } else {
                                        lang.t("Ожидание DBD", "Waiting DBD")
                                    };
                                    let backend = if dxgi { "DXGI" } else { "GDI" };
                                    ui.label(text_medium(lbl, 12.0, palette.text));
                                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                        ui.label(RichText::new(backend).monospace().size(10.0).color(if dxgi { STATUS_OK } else { palette.muted }));
                                    });
                                });
                                if let Some(error) = overlay_err {
                                    ui.add_space(4.0);
                                    let msg = crate::i18n::localize_status(&error, lang);
                                    ui.label(RichText::new(msg).size(10.5).color(STATUS_WARN));
                                }
                                if let Some(error) = save_err {
                                    ui.add_space(4.0);
                                    let prefix = lang.t("Настройки не сохранены", "Settings not saved");
                                    ui.label(RichText::new(format!("{prefix}: {error}")).size(10.5).color(STATUS_WARN));
                                }
                            });
                        if let Some(slot) = glass_slot {
                            if ui.is_rect_visible(card.response.rect) {
                                ui.painter().set(slot, crate::ui_kit::glass_surface(ui, card.response.rect, f32::from(R_CONTAINER)));
                            }
                        }
                    });

                // Live status dots per module so users immediately see which overlays/tools are ON
                let bw_running = self.bw_ctrl.lock().is_ok_and(|c| c.is_running());
                let (timer_on, map_on, ds_on, tp_on, streak_on, pablo_on) = {
                    let s = self.shared.read_or_recover();
                    (
                        s.cfg.timer.enabled,
                        s.cfg.map.enabled,
                        s.cfg.ds.enabled,
                        s.cfg.tp_enabled,
                        s.cfg.streak.enabled || s.cfg.crosshair.enabled,
                        s.cfg.chase_timer.enabled || s.cfg.pablo_hex_tracker,
                    )
                };

                // Clean grouped icon + label navigation (works identically in Google UI & Liquid Glass!)
                egui::ScrollArea::vertical()
                    .id_salt("sidebar_nav_scroll")
                    .auto_shrink([false; 2])
                    .scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::VisibleWhenNeeded)
                    .show(ui, |ui| {
                        ui.spacing_mut().item_spacing.y = 2.0;
                        let nav_items: Vec<(Option<&str>, Tab, bool, &str, NavIcon)> = NAV_TABS
                            .iter()
                            .map(|&(section, tab, label_ru, label_en, icon)| {
                                let live = match tab {
                                    Tab::Bloodweb => bw_running,
                                    Tab::Timer1v1 => timer_on,
                                    Tab::Map => map_on,
                                    Tab::Ds => ds_on,
                                    Tab::TeammatePerks => tp_on,
                                    Tab::StreakCrosshair => streak_on,
                                    Tab::Pablo => pablo_on,
                                    Tab::Settings => false,
                                };
                                let hdr = section.map(|(ru, en)| lang.t(ru, en));
                                (hdr, tab, live, lang.t(label_ru, label_en), icon)
                            })
                            .collect();
                        if let Some(next_tab) = sidebar_nav_grouped(ui, self.tab, &nav_items) {
                            self.select_tab(ctx, next_tab, palette.glass);
                        }
                    });
            });
        if palette.glass {
            let r = sidebar_resp.response.rect;
            let p = ctx.pixels_per_point();
            crate::glass_scene::plate(r.left() * p, r.top() * p, r.width() * p, r.height() * p, 10.0 * p);
        }

        // Main Content Canvas
        egui::CentralPanel::default()
            .frame(
                egui::Frame::new()
                    .fill(palette.canvas)
                    .inner_margin(egui::Margin::symmetric(20, 16)),
            )
            .show(ctx, |ui| {
                if palette.glass {
                    if let Some(started) = ctx.data(|data| data.get_temp::<Instant>(egui::Id::new("glass-page-transition"))) {
                        let fade = (started.elapsed().as_secs_f32() / 0.18).min(1.0);
                        if fade < 1.0 {
                            ui.multiply_opacity(0.82 + fade * 0.18);
                            ctx.request_repaint();
                        }
                    }
                }
                if self.tab == Tab::Bloodweb {
                    // Bloodweb uses its own full-height 2-pane ScrollAreas (no nested scroll lockup!)
                    self.ui_bloodweb(ctx, ui);
                } else {
                    egui::ScrollArea::vertical()
                        .id_salt(self.tab as u8)
                        .auto_shrink([false; 2])
                        .scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::VisibleWhenNeeded)
                        .show(ui, |ui| match self.tab {
                            Tab::Bloodweb => {}
                            Tab::Timer1v1 => self.ui_timer(ui),
                            Tab::Map => self.ui_map(ctx, ui),
                            Tab::Ds => self.ui_ds(ui),
                            Tab::TeammatePerks => self.ui_teammate_perks(ui),
                            Tab::StreakCrosshair => self.ui_streak_crosshair(ui),
                            Tab::Pablo => self.ui_pablo(ui),
                            Tab::Settings => self.ui_settings(ui),
                        });
                }
            });
        self.ui_update_prompt_modal(ctx, palette, lang);
        crate::glass_scene::publish_menu();
        // Re-check post-interaction state (clicks on switches, sliders, or profile reset buttons
        // set `dirty_cfg` / `confirm_profile_reset` during this frame AFTER the top-of-frame check).
        if self.dirty_cfg {
            ctx.request_repaint_after(Duration::from_millis(460));
        } else if self.confirm_profile_reset.is_some() {
            ctx.request_repaint_after(Duration::from_millis(500));
        }
    }
}

impl DbdSuiteApp {
    pub(in crate::ui) fn select_tab(&mut self, ctx: &egui::Context, tab: Tab, glass: bool) {
        if self.tab == tab {
            return;
        }
        if self.editing_hotkey.take().is_some() {
            self.hotkey_just_opened = false;
            self.shared.write_or_recover().hotkey_editing = false;
        }
        self.tab = tab;
        if glass {
            ctx.data_mut(|data| {
                data.insert_temp(egui::Id::new("glass-page-transition"), Instant::now());
                data.remove::<&'static str>(egui::Id::new("glass-section-selected"));
                data.remove::<&'static str>(egui::Id::new("glass-section-request"));
            });
        }
    }
}
