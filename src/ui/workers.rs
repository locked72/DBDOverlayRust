use super::*;

pub(in crate::ui) fn hud_capture_width(window_width: i32, window_height: i32) -> i32 {
    // HUD name detection reaches x=398 at 1080p, and scales up to 115%.
    ((460.0 * window_height as f32 / 1080.0).ceil().max(160.0) as i32).min(window_width)
}

pub(in crate::ui) enum OcrJob {
    Map {
        frame: Frame,
        lang_mode: i32,
        generation_before: u64,
        match_epoch: u64,
        vision_revision: u64,
        force_ocr: bool,
    },
    Endgame {
        frame: Frame,
        lang_mode: i32,
        match_epoch: u64,
        #[allow(dead_code)]
        vision_revision: u64,
    },
}

pub(in crate::ui) fn queue_map_ocr(
    tx: &std::sync::mpsc::SyncSender<OcrJob>,
    frame: Frame,
    lang_mode: i32,
    generation_before: u64,
    (match_epoch, vision_revision): (u64, u64),
    manual_pending: &mut bool,
) -> Result<bool, ()> {
    let job = OcrJob::Map { frame, lang_mode, generation_before, match_epoch, vision_revision, force_ocr: *manual_pending };
    match tx.try_send(job) {
        Ok(()) => {
            *manual_pending = false;
            Ok(true)
        }
        Err(std::sync::mpsc::TrySendError::Full(_)) => Ok(false),
        Err(std::sync::mpsc::TrySendError::Disconnected(_)) => {
            *manual_pending = false;
            return Err(());
        }
    }
}

pub(in crate::ui) fn should_hide_map_at_end(cfg: &Config, has_map_selection: bool) -> bool {
    cfg.map_auto_hide_endgame && cfg.map.enabled && !cfg.map_hidden && has_map_selection
}

pub(in crate::ui) fn needs_endgame_ocr(hide_map: bool, clear_perks: bool, end_chase: bool) -> bool {
    hide_map || clear_perks || end_chase
}

pub(in crate::ui) fn queue_endgame_sample(
    tx: &std::sync::mpsc::SyncSender<OcrJob>,
    frame: Frame,
    lang_mode: i32,
    (match_epoch, vision_revision): (u64, u64),
) {
    let _ = tx.try_send(OcrJob::Endgame {
        frame,
        lang_mode,
        match_epoch,
        vision_revision,
    });
}

#[cfg(test)]
pub(in crate::ui) fn queue_endgame_ocr(
    tx: &std::sync::mpsc::SyncSender<OcrJob>,
    shared: &Arc<RwLock<SharedRuntime>>,
    frame: Frame,
    lang_mode: i32,
) {
    let s = shared.read_or_recover();
    queue_endgame_sample(tx, frame, lang_mode, (s.match_state.epoch, s.vision_revision));
}

pub(in crate::ui) fn spawn_ocr_worker(
    shared: Arc<RwLock<SharedRuntime>>,
    egui_ctx: egui::Context,
) -> std::sync::mpsc::SyncSender<OcrJob> {
    spawn_ocr_worker_with(shared, egui_ctx, |shared, egui_ctx| {
        let win_ocr = WinOcr::new();
        {
            let mut s = shared.write_or_recover();
            s.ocr_languages = win_ocr.installed_languages();
            s.ocr_status = if s.ocr_languages.is_empty() {
                "Внимание: не найдены языковые пакеты Windows OCR".into()
            } else {
                format!("Готов (WinRT OCR: {})", s.ocr_languages.join(", "))
            };
        }
        egui_ctx.request_repaint();
        move |frame: &Frame, lang_mode: i32| win_ocr.recognize_frame_with_mode(frame, lang_mode)
    })
}

pub(in crate::ui) fn spawn_ocr_worker_with<Init, Rec>(
    shared: Arc<RwLock<SharedRuntime>>,
    egui_ctx: egui::Context,
    init: Init,
) -> std::sync::mpsc::SyncSender<OcrJob>
where
    Init: FnOnce(&Arc<RwLock<SharedRuntime>>, &egui::Context) -> Rec + Send + 'static,
    Rec: Fn(&Frame, i32) -> Vec<String>,
{
    let (tx, rx) = std::sync::mpsc::sync_channel::<OcrJob>(8);
    std::thread::spawn(move || {
        let recognize = init(&shared, &egui_ctx);
        // Bounded 3-slot coalescing queue: zero unbounded frame accumulation while keeping
        // manual Ctrl+F8 top priority and alternating Endgame <-> Auto-Map so neither starves the other!
        let mut pending_manual: Option<OcrJob> = None;
        let mut pending_endgame: Option<OcrJob> = None;
        let mut pending_auto_map: Option<OcrJob> = None;
        let mut last_was_endgame = false;

        let ingest = |job: OcrJob,
                          pending_manual: &mut Option<OcrJob>,
                          pending_endgame: &mut Option<OcrJob>,
                          pending_auto_map: &mut Option<OcrJob>| match job {
            OcrJob::Map { force_ocr: true, .. } => *pending_manual = Some(job),
            OcrJob::Endgame { .. } => *pending_endgame = Some(job),
            OcrJob::Map { force_ocr: false, .. } => *pending_auto_map = Some(job),
        };

        loop {
            if pending_manual.is_none() && pending_endgame.is_none() && pending_auto_map.is_none() {
                match rx.recv() {
                    Ok(job) => ingest(job, &mut pending_manual, &mut pending_endgame, &mut pending_auto_map),
                    Err(_) => break,
                }
            }
            while let Ok(job) = rx.try_recv() {
                ingest(job, &mut pending_manual, &mut pending_endgame, &mut pending_auto_map);
            }
            // Priority:
            // 1. Manual Ctrl+F8 Map ALWAYS runs first.
            // 2. When both Endgame and Auto-Map are queued, Endgame runs first (fast match-end cleanup),
            //    and if the previous job was already Endgame, Auto-Map gets a fair turn so multi-language
            //    Endgame OCR can NEVER starve a 3-second Map Intro banner!
            let job = if let Some(j) = pending_manual.take() {
                last_was_endgame = false;
                j
            } else if last_was_endgame && pending_auto_map.is_some() {
                last_was_endgame = false;
                pending_auto_map.take().unwrap()
            } else if let Some(j) = pending_endgame.take() {
                last_was_endgame = true;
                j
            } else if let Some(j) = pending_auto_map.take() {
                last_was_endgame = false;
                j
            } else {
                continue;
            };
            match job {
                OcrJob::Map {
                    frame,
                    lang_mode,
                    generation_before,
                    match_epoch,
                    vision_revision,
                    force_ocr,
                } => {
                    let lines = recognize(&frame, lang_mode);
                    let (pref, allowed, primary) = {
                        let mut s = shared.write_or_recover();
                        let wants_map = s.cfg.map.enabled && s.cfg.map_auto_detect;
                        if generation_before != s.map_requests.generation {
                            // Re-arm manual Ctrl+F8 if a map load/selection bumped generation mid-OCR
                            // instead of silently dropping the user's manual detection request!
                            s.force_ocr_now |= force_ocr;
                            continue;
                        }
                        if (!force_ocr && s.dbd_running && !wants_map && !s.needs_intro_cleanup_probe())
                            || (!force_ocr && s.match_state.map_observed_at.is_some_and(|at| frame.captured_at < at))
                            || !s.accepts_map_capture(match_epoch, &frame, force_ocr) {
                            s.force_ocr_now |= force_ocr;
                            continue;
                        }
                        if vision_revision != s.vision_revision {
                            s.force_ocr_now |= force_ocr;
                            continue;
                        }
                        let pref = &s.cfg.map_creator;
                        let allowed = &s.cfg.map_autodetect_creators;
                        let primary = s.map_catalog.match_ocr_filtered(&lines, pref, allowed).cloned();
                        (pref.clone(), allowed.clone(), primary)
                    };
                    let fallback_lines = if primary.is_none() {
                        let intro = crate::map_overlay::dim_map_intro_frame(&frame);
                        if intro.is_valid() { recognize(&intro, lang_mode) } else { Vec::new() }
                    } else {
                        Vec::new()
                    };
                    let mut s = shared.write_or_recover();
                    let wants_map = s.cfg.map.enabled && s.cfg.map_auto_detect;
                    let cleanup_only = !force_ocr && !wants_map;
                    if generation_before != s.map_requests.generation {
                        s.force_ocr_now |= force_ocr;
                        continue;
                    }
                    if (!force_ocr && s.dbd_running && !wants_map && !s.needs_intro_cleanup_probe())
                        || (!force_ocr && s.match_state.map_observed_at.is_some_and(|at| frame.captured_at < at))
                        || !s.accepts_map_capture(match_epoch, &frame, force_ocr)
                        || pref != s.cfg.map_creator || allowed != s.cfg.map_autodetect_creators
                    {
                        s.force_ocr_now |= force_ocr;
                        continue;
                    }
                    if vision_revision != s.vision_revision {
                        s.force_ocr_now |= force_ocr;
                        continue;
                    }
                    let entry = primary.or_else(|| s.map_catalog.match_ocr_filtered(&fallback_lines, &pref, &allowed)
                        .or_else(|| s.map_catalog.match_intro_realm(&fallback_lines, &pref, &allowed))
                        .or_else(|| s.map_catalog.match_intro_realm(&lines, &pref, &allowed)).cloned());
                    let entry_found = entry.is_some();
                    if cleanup_only {
                        let recognized_intro = entry.is_some()
                            || s.map_catalog.match_ocr_name(&lines).is_some()
                            || s.map_catalog.match_ocr_name(&fallback_lines).is_some();
                        if recognized_intro && s.is_new_match_intro(frame.captured_at) {
                            s.confirm_new_map_intro(frame.captured_at);
                            s.overlays_dirty = true;
                        }
                    } else if let Some(e) = entry {
                        s.ocr_status = format!("OCR: найдена карта {} ({})", e.display_title(), e.creator);
                        let is_new = !map_already_selected(&s, &e);
                        let next_after_end = s.match_state.hidden_by_endgame_at.is_some_and(|ended| frame.captured_at >= ended)
                            || s.cfg.map_auto_hidden;
                        let unhide_same = (force_ocr && (!s.cfg.map.enabled || s.cfg.map_hidden))
                            || (s.cfg.map_hidden && s.cfg.map_auto_show_on_detect && next_after_end);
                        if !force_ocr && s.is_new_match_intro(frame.captured_at) {
                            s.confirm_new_map_intro(frame.captured_at);
                        }
                        s.match_state.map_observed_at = Some(frame.captured_at);
                        s.match_state.map_read_for_match = true;
                        if is_new {
                            s.match_state.hidden_by_endgame_at = None;
                            if s.cfg.map_auto_show_on_detect || force_ocr {
                                s.cfg.map.enabled = true;
                                s.cfg.map_hidden = false;
                                s.cfg.map_auto_hidden = false;
                            }
                            // Preserve user's preferred `s.cfg.map_creator` even when fallback creator matched!
                            request_map(&shared, &mut s, e);
                            s.save_config();
                        } else if unhide_same {
                            s.match_state.hidden_by_endgame_at = None;
                            s.cfg.map.enabled = true;
                            s.cfg.map_hidden = false;
                            s.cfg.map_auto_hidden = false;
                            s.overlays_dirty = true;
                            s.save_config();
                        }
                    } else if let Some(name) = s.map_catalog.match_ocr_name(&lines)
                        .or_else(|| s.map_catalog.match_ocr_name(&fallback_lines)).map(str::to_owned) {
                        if !force_ocr && s.is_new_match_intro(frame.captured_at) {
                            s.confirm_new_map_intro(frame.captured_at);
                        }
                        s.match_state.map_observed_at = Some(frame.captured_at);
                        s.show_map_unavailable(&name);
                        s.match_state.map_read_for_match = true;
                    } else if force_ocr {
                        let preview_txt = if lines.is_empty() {
                            "текст не распознан".to_string()
                        } else {
                            lines.iter().take(3).cloned().collect::<Vec<_>>().join(" | ")
                        };
                        s.ocr_status = format!("OCR: карта не найдена ({})", preview_txt);
                    }
                    let should_repaint = force_ocr || entry_found;
                    drop(s);
                    if should_repaint {
                        crate::ui::request_ui_repaint_if_visible(&egui_ctx);
                    }
                }
                OcrJob::Endgame {
                    frame,
                    lang_mode,
                    match_epoch,
                    vision_revision: _,
                } => {
                    let lines = recognize(&frame, lang_mode);
                    if is_endgame_ocr(&lines) {
                        let mut s = shared.write_or_recover();
                        if !s.match_state.accepts_endgame_ocr(match_epoch, frame.captured_at) {
                            continue;
                        }
                        let cleaned = s.enter_lobby_and_cleanup(
                            frame.captured_at,
                            LobbyReason::EndgameOcr,
                            "Обнаружен конец матча",
                        );
                        drop(s);
                        if cleaned {
                            crate::ui::request_ui_repaint_if_visible(&egui_ctx);
                        }
                    } else {
                        let mut s = shared.write_or_recover();
                        s.match_state.note_lobby_ocr_clear(match_epoch, frame.captured_at);
                    }
                }
            }
        }
    });
    tx
}

pub(in crate::ui) fn set_preview_route(scan: &mut BwScanSummary, cfg: &Config) {
    if scan.nodes.first().is_some_and(|n| n.state == BwNodeState::Prestige) {
        if !cfg.bw_auto_prestige {
            scan.chosen_id = None;
            scan.route.clear();
            scan.reason = "Престиж доступен, авто-престиж выключен".into();
        }
    } else if let Some((id, route, reason)) = choose_next_node(scan, cfg, &HashSet::new()) {
        scan.chosen_id = Some(id);
        scan.route = route;
        scan.reason = reason;
    } else if cfg.bw_use_center_node && cfg.bw_priority_mode != 2
        && scan.nodes.iter().any(|n| n.state == BwNodeState::Available)
    {
        scan.chosen_id = Some(0);
        scan.route = vec![0];
        scan.reason = "Авто-покупка через центр".into();
    }
}

#[derive(Default)]
pub(in crate::ui) struct TabCapture {
    pub(in crate::ui) down: bool,
    pub(in crate::ui) press_seq: u64,
    pub(in crate::ui) pending_since: Option<Instant>,
    pub(in crate::ui) next_probe: Option<Instant>,
    pub(in crate::ui) released_at: Option<Instant>,
    pub(in crate::ui) probed_while_held: bool,
    pub(in crate::ui) valid_probes_while_held: u32,
}

impl TabCapture {
    #[cfg(test)]
    pub(in crate::ui) fn poll(&mut self, now: Instant, down: bool) -> bool {
        self.poll_elapsed(now, down).is_some()
    }

    pub(in crate::ui) fn poll_elapsed(&mut self, now: Instant, down: bool) -> Option<u64> {
        let pressed = down && !self.down;
        if self.down && !down {
            self.released_at = Some(now);
            // If we already captured >= 1 live frame while Tab was held, stop immediately on release
            // so we NEVER capture a post-release closed-Tab gameplay frame and overwrite/starve Tab OCR!
            // Quick taps (< 35ms) where `probed_while_held == false` keep the 180ms post-release grace.
            if self.probed_while_held {
                self.accepted();
                self.down = false;
                return None;
            }
        }
        self.down = down;
        if pressed {
            self.press_seq = self.press_seq.wrapping_add(1).max(1);
            self.pending_since = Some(now);
            self.next_probe = Some(now + Duration::from_millis(35));
            self.released_at = None;
            self.probed_while_held = false;
            self.valid_probes_while_held = 0;
        }
        if self
            .released_at
            .is_some_and(|at| now.saturating_duration_since(at) >= Duration::from_millis(180))
        {
            self.accepted();
        }
        let since = now.saturating_duration_since(self.pending_since?);
        let next = self.next_probe?;
        if now >= next {
            if down {
                self.probed_while_held = true;
            }
            // Probe tightly during the first 220ms (35 -> 90 -> 145 -> 200ms) so quick ~95-130ms
            // first Tab checks ALWAYS capture a post-fade full-opacity scoreboard before release,
            // then back off to 100ms (and 300ms during long loading screens).
            let interval = if down && since >= Duration::from_millis(1500) {
                300
            } else if down && since < Duration::from_millis(220) {
                55
            } else {
                100
            };
            self.next_probe = Some(now + Duration::from_millis(interval));
            return Some(since.as_millis() as u64);
        }
        None
    }

    /// Records whether a triggered Tab probe actually captured a fresh post-Tab frame.
    /// If DXGI returned an empty frame because DBD hasn't presented the Tab scoreboard yet,
    /// clears `probed_while_held` (until at least 1 valid post-Tab frame is seen) and retries in 25ms.
    pub(in crate::ui) fn note_probe_result(&mut self, now: Instant, valid: bool, down: bool) {
        if valid {
            if down {
                self.valid_probes_while_held = self.valid_probes_while_held.saturating_add(1);
            }
        } else if self.pending_since.is_some() {
            if self.valid_probes_while_held == 0 {
                self.probed_while_held = false;
            }
            self.next_probe = Some(now + Duration::from_millis(25));
        }
    }

    pub(in crate::ui) fn cancel(&mut self, key_down: bool) {
        self.down = key_down;
        self.accepted();
    }

    pub(in crate::ui) fn accepted(&mut self) {
        self.pending_since = None;
        self.next_probe = None;
        self.released_at = None;
        self.probed_while_held = false;
        self.valid_probes_while_held = 0;
    }

    pub(in crate::ui) fn change_context(&mut self, previous: Option<TabRevision>, next: TabRevision, down: bool) {
        let explicitly_cleared = previous.is_some_and(|old| {
            old.match_epoch == next.match_epoch
                && old.vision_revision == next.vision_revision
                && old.perk_generation != next.perk_generation
        });
        // Explicit clearing requires a new key press. On a changed match,
        // viewport or focus, treat a held key as the first press in the new context.
        self.cancel(down && explicitly_cleared);
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(in crate::ui) struct TabRevision {
    pub(in crate::ui) match_epoch: u64,
    pub(in crate::ui) perk_generation: u64,
    pub(in crate::ui) vision_revision: u64,
}

pub(in crate::ui) struct TabJob {
    pub(in crate::ui) revision: TabRevision,
    pub(in crate::ui) map_generation: Option<u64>,
    pub(in crate::ui) map_ocr_lang_mode: i32,
    pub(in crate::ui) press_seq: u64,
    pub(in crate::ui) since_press_ms: u64,
    pub(in crate::ui) ui_scale_pct: i32,
    pub(in crate::ui) frame: Frame,
}

pub(in crate::ui) fn map_already_selected(s: &SharedRuntime, entry: &MapEntry) -> bool {
    let selected_path = if s.map_requests.pending {
        Some(s.cfg.map_last_key.as_str())
    } else {
        s.loaded_map.as_ref().map(|map| map.file_path.as_str())
    };
    selected_path.is_some_and(|path| {
        path == entry.file_path || s.map_catalog.by_file_path(path).is_some_and(|map| {
            map.same_map(entry) && (map.creator == entry.creator || entry.creator != s.cfg.map_creator)
        })
    })
}

pub(in crate::ui) fn apply_tab_map(
    shared: &Arc<RwLock<SharedRuntime>>,
    job: &TabJob,
    lines: &[String],
) -> bool {
    let mut s = shared.write_or_recover();
    if !s.cfg.map.enabled || !s.cfg.map_detect_on_tab
        || !s.match_state.accepts_tab_epoch(job.revision.match_epoch, job.frame.captured_at)
        || s.vision_revision != job.revision.vision_revision
        || job.map_generation != Some(s.map_requests.generation)
        || s.match_state.map_observed_at.is_some_and(|at| job.frame.captured_at < at)
    {
        return false;
    }
    let entry = s.map_catalog.match_tab_map(
        lines, &s.cfg.map_creator, &s.cfg.map_autodetect_creators,
    ).cloned();
    let already_selected = match &entry {
        Some(entry) => map_already_selected(&s, entry),
        None => false,
    };
    if entry.is_none() && !already_selected {
        let Some(name) = s.map_catalog.match_tab_map_name(lines).map(str::to_owned) else { return false };
        s.match_state.map_observed_at = Some(job.frame.captured_at);
        s.show_map_unavailable(&name);
        s.match_state.map_read_for_match = true;
        return true;
    }
    let should_unhide = s.cfg.map_auto_show_on_detect
        && (!already_selected || s.match_state.hidden_by_endgame_at.is_some() || s.cfg.map_auto_hidden);
    let mut cfg_unhidden = false;
    if should_unhide {
        s.match_state.hidden_by_endgame_at = None;
        if s.cfg.map_auto_hidden || s.cfg.map_hidden {
            s.cfg.map_auto_hidden = false;
            if s.cfg.map_hidden {
                s.cfg.map_hidden = false;
                s.overlays_dirty = true;
            }
            cfg_unhidden = true;
        }
    }
    if let Some(entry) = entry.filter(|_| !already_selected) {
        request_map(shared, &mut s, entry);
        s.save_config();
    } else if cfg_unhidden {
        s.save_config();
    }
    s.match_state.map_observed_at = Some(job.frame.captured_at);
    s.match_state.map_read_for_match = true;
    true
}

pub(in crate::ui) struct LazyHudNameJob {
    pub(in crate::ui) revision: TabRevision,
    pub(in crate::ui) hud: Frame,
    pub(in crate::ui) hud_scale: i32,
    pub(in crate::ui) tab_names: Vec<Vec<String>>,
    pub(in crate::ui) row_mask: [bool; 4],
    pub(in crate::ui) taken_hud_slots: u8,
    pub(in crate::ui) excluded_rects: Vec<(i32, i32, i32, i32)>,
}

struct TabQueueState {
    pending: Option<TabJob>,
    lazy_hud: Option<LazyHudNameJob>,
    in_flight: bool,
    closed: bool,
}

pub(in crate::ui) struct TabWorker {
    shared: Arc<RwLock<SharedRuntime>>,
    queue: Arc<(Mutex<TabQueueState>, std::sync::Condvar)>,
    completed_press_seq: Arc<std::sync::atomic::AtomicU64>,
}

impl Drop for TabWorker {
    fn drop(&mut self) {
        let (lock, cvar) = &*self.queue;
        if let Ok(mut q) = lock.lock() {
            q.pending = None;
            q.lazy_hud = None;
            q.closed = true;
            cvar.notify_all();
        }
    }
}

impl TabWorker {
    pub(in crate::ui) fn spawn(shared: Arc<RwLock<SharedRuntime>>, egui_ctx: egui::Context) -> Self {
        // Defer background prewarm of bundled perk artwork + WinRT OCR until 1.2s after launch so
        // app startup stays instant (~20ms) while the very first Tab press in a match has 0ms cold-start stall!
        Self::spawn_inner(shared, egui_ctx, true, true, crate::teammate_perks::analyze_tab_for_overlay)
    }

    #[cfg(test)]
    pub(in crate::ui) fn spawn_with<F>(shared: Arc<RwLock<SharedRuntime>>, egui_ctx: egui::Context, recognize: F) -> Self
    where
        F: Fn(&Frame, i32) -> TabReadAnalysis + Send + 'static,
    {
        Self::spawn_inner(shared, egui_ctx, false, false, recognize)
    }

    pub(in crate::ui) fn spawn_inner<F>(
        shared: Arc<RwLock<SharedRuntime>>,
        egui_ctx: egui::Context,
        prewarm_ocr: bool,
        skip_complete_match: bool,
        recognize: F,
    ) -> Self
    where
        F: Fn(&Frame, i32) -> TabReadAnalysis + Send + 'static,
    {
        let queue = Arc::new((
            Mutex::new(TabQueueState {
                pending: None,
                lazy_hud: None,
                in_flight: false,
                closed: false,
            }),
            std::sync::Condvar::new(),
        ));
        let completed_press_seq = Arc::new(std::sync::atomic::AtomicU64::new(0));

        let shared_bg = Arc::clone(&shared);
        let queue_bg = Arc::clone(&queue);
        let completed_bg = Arc::clone(&completed_press_seq);
        std::thread::spawn(move || {
            let (lock, cvar) = &*queue_bg;
            let mut ocr: Option<WinOcr> = None;
            let mut prewarm_pending = prewarm_ocr;
            let prewarm_at = Instant::now() + Duration::from_millis(1200);
            let mut map_press_seq = None;
            let mut map_attempt_at = 0;
            let mut map_done = false;
            let mut map_bonus_used = false;
            let mut perks_press_seq = None;
            let mut perks_done_seq = false;
            loop {
                enum WorkItem {
                    Tab(TabJob),
                    LazyHud(LazyHudNameJob),
                }
                let item = {
                    let mut q = lock.lock_or_recover();
                    loop {
                        if q.pending.is_some() || q.lazy_hud.is_some() || q.closed {
                            break;
                        }
                        if prewarm_pending {
                            if let Some(rem) = prewarm_at.checked_duration_since(Instant::now()) {
                                let (next_q, _) = cvar.wait_timeout_or_recover(q, rem);
                                q = next_q;
                                continue;
                            }
                            prewarm_pending = false;
                            drop(q);
                            // Warm up perk artwork descriptors & WinRT OCR while idle so the first Tab
                            // press never stalls 1-1.3s on PNG decode + COM/WinRT initialization!
                            crate::perk_artwork::prewarm();
                            let _ = ocr.get_or_insert_with(WinOcr::new);
                            q = lock.lock_or_recover();
                            continue;
                        }
                        q = cvar.wait_or_recover(q);
                    }
                    if q.closed && q.pending.is_none() {
                        break;
                    }
                    prewarm_pending = false;
                    q.in_flight = true;
                    if let Some(job) = q.pending.take() {
                        WorkItem::Tab(job)
                    } else {
                        WorkItem::LazyHud(q.lazy_hud.take().unwrap())
                    }
                };

                struct InFlightGuard<'a> {
                    lock: &'a Mutex<TabQueueState>,
                    cvar: &'a Condvar,
                }
                impl Drop for InFlightGuard<'_> {
                    fn drop(&mut self) {
                        if let Ok(mut q) = self.lock.lock() {
                            q.in_flight = false;
                            self.cvar.notify_all();
                        }
                    }
                }
                let _in_flight_guard = InFlightGuard { lock, cvar };

                let job = match item {
                    WorkItem::Tab(job) => job,
                    WorkItem::LazyHud(lazy) => {
                        if lazy.hud.captured_at.elapsed() <= Duration::from_millis(1200) {
                            let matched = crate::teammate_perks::resolve_cached_tab_names_against_hud(
                                &lazy.tab_names,
                                &lazy.hud,
                                lazy.hud_scale,
                                ocr.get_or_insert_with(WinOcr::new),
                                lazy.row_mask,
                                lazy.taken_hud_slots,
                                &lazy.excluded_rects,
                            );
                            if matched.iter().any(Option::is_some) {
                                let mut repaint_lazy = false;
                                {
                                    let mut s = shared_bg.write_or_recover();
                                    if s.cfg.tp_enabled && s.accepts_tab_revision(lazy.revision, lazy.hud.captured_at) {
                                        if s.tp.apply_lazy_name_slots(matched) {
                                            s.overlays_dirty = true;
                                            repaint_lazy = true;
                                        }
                                    }
                                }
                                if repaint_lazy {
                                    crate::ui::request_ui_repaint_if_visible(&egui_ctx);
                                }
                            }
                        }
                        continue;
                    }
                };

                let mut repaint = false;
                if map_press_seq != Some(job.press_seq) {
                    map_press_seq = Some(job.press_seq);
                    map_attempt_at = 0;
                    map_done = false;
                    map_bonus_used = false;
                }
                if perks_press_seq != Some(job.press_seq) {
                    perks_press_seq = Some(job.press_seq);
                    perks_done_seq = false;
                }

                // 1. Run Teammate Perks fast visual analysis (~15-35ms) and IMMEDIATELY publish
                //    portrait-matched teammates (and store pending_rows even if HUD isn't warm yet)
                //    BEFORE running any WinRT OCR (~120-500ms) for Tab Map or duplicate nicknames!
                let (read_perks, already_complete_match) = {
                    let s = shared_bg.read_or_recover();
                    let skip_done = skip_complete_match
                        && s.accepts_tab_revision(job.revision, job.frame.captured_at)
                        && s.tp.has_all_twelve_perks()
                        && s.tp.scoreboard_read_complete();
                    (s.cfg.tp_enabled, skip_done)
                };
                let mut perks_done = !read_perks || perks_done_seq || already_complete_match;
                let mut pending_name_ocr: Option<TabReadAnalysis> = None;
                let mut read_perks_this_job = 0usize;

                if read_perks && !perks_done {
                    let analysis = recognize(&job.frame, job.ui_scale_pct);
                    read_perks_this_job = analysis.read_perks;
                    let needs_name_ocr = {
                        let s = shared_bg.read_or_recover();
                        s.cfg.tp_enabled
                            && s.accepts_tab_revision(job.revision, job.frame.captured_at)
                            && s.tp.unresolved_row_mask_and_taken(&analysis).0.iter().any(|&b| b)
                    };
                    if needs_name_ocr {
                        // Publish confident portrait matches AND store `pending_rows` immediately
                        // (~15-30ms) even when `latest_tp_hud` isn't warm yet!
                        let mut preview_changed = false;
                        {
                            let mut s = shared_bg.write_or_recover();
                            if s.cfg.tp_enabled && s.accepts_tab_revision(job.revision, job.frame.captured_at) {
                                let preview_summary = s.tp.apply_tab_analysis(analysis.clone());
                                let exited_hidden = if preview_summary.read_perks >= 4 {
                                    s.match_state.note_tab_match_confirmed(job.frame.captured_at)
                                } else {
                                    if preview_summary.changed {
                                        s.match_state.tp_last_tab_at = Some(job.frame.captured_at);
                                    }
                                    false
                                };
                                if preview_summary.changed || (exited_hidden && s.tp.has_match_perks()) {
                                    s.overlays_dirty = true;
                                    preview_changed = true;
                                }
                            }
                        }
                        if preview_changed {
                            crate::ui::request_ui_repaint_if_visible(&egui_ctx);
                        }
                        // Defer slow multi-row nickname OCR until AFTER fast Tab Map footer OCR!
                        pending_name_ocr = Some(analysis);
                    } else {
                        // Zero nickname OCR needed (all rows resolved by portrait / Obsession / 2-of-3 pigeonhole!)
                        let mut s = shared_bg.write_or_recover();
                        if !s.cfg.tp_enabled || !s.accepts_tab_revision(job.revision, job.frame.captured_at) {
                            let log_on = s.cfg.diag_log_enabled;
                            let (assigned_perks, assigned_teammates, hud_known_slots) = s.tp.hud_summary();
                            s.diag_log.record_tab(
                                log_on,
                                TabDiagEntry {
                                    match_epoch: job.revision.match_epoch,
                                    since_press_ms: job.since_press_ms,
                                    read_ms: analysis.read_ms,
                                    frame_w: analysis.frame_w,
                                    frame_h: analysis.frame_h,
                                    ui_scale_pct: analysis.ui_scale_pct,
                                    fitted_scale: analysis.fitted_scale,
                                    read_perks: analysis.read_perks,
                                    assigned_perks,
                                    assigned_teammates,
                                    hud_known_slots,
                                    outcome: TabOutcome::StaleMatchIgnored,
                                },
                            );
                        } else {
                            let summary = s.tp.apply_tab_analysis(analysis);
                            let exited_hidden = if summary.read_perks >= 4 {
                                s.match_state.note_tab_match_confirmed(job.frame.captured_at)
                            } else {
                                if summary.changed {
                                    s.match_state.tp_last_tab_at = Some(job.frame.captured_at);
                                }
                                false
                            };
                            if summary.changed || (exited_hidden && s.tp.has_match_perks()) {
                                s.overlays_dirty = true;
                                repaint = true;
                            }
                            if s.tp.has_all_twelve_perks()
                                || (s.tp.scoreboard_read_complete() && job.since_press_ms >= 150)
                            {
                                perks_done = true;
                                perks_done_seq = true;
                            }
                            let log_on = s.cfg.diag_log_enabled;
                            let epoch = s.match_state.epoch;
                            s.diag_log.record_tab(
                                log_on,
                                TabDiagEntry {
                                    match_epoch: epoch,
                                    since_press_ms: job.since_press_ms,
                                    read_ms: summary.read_ms,
                                    frame_w: summary.frame_w,
                                    frame_h: summary.frame_h,
                                    ui_scale_pct: summary.ui_scale_pct,
                                    fitted_scale: summary.fitted_scale,
                                    read_perks: summary.read_perks,
                                    assigned_perks: summary.assigned_perks,
                                    assigned_teammates: summary.assigned_teammates,
                                    hud_known_slots: summary.hud_known_slots,
                                    outcome: summary.outcome,
                                },
                            );
                        }
                        drop(s);
                        if repaint {
                            crate::ui::request_ui_repaint_if_visible(&egui_ctx);
                            repaint = false;
                        }
                    }
                }

                // 2. Run Tab Map footer OCR IMMEDIATELY after fast visual perks (~120-180ms total)
                //    so Map callouts NEVER wait 1.5-3s behind slow duplicate/occluded nickname OCR!
                let map_bonus = !map_bonus_used && map_attempt_at > 0 && read_perks_this_job >= 4;
                if job.map_generation.is_some()
                    && !map_done
                    && (job.since_press_ms >= map_attempt_at || map_bonus)
                    && job.frame.captured_at.elapsed() <= Duration::from_millis(3500)
                {
                    if map_bonus && job.since_press_ms < map_attempt_at {
                        map_bonus_used = true;
                    }
                    map_attempt_at = job.since_press_ms + if job.since_press_ms < 600 { 120 } else { 300 };
                    let footer = crate::map_overlay::tab_map_footer_frame(&job.frame);
                    let ocr = ocr.get_or_insert_with(WinOcr::new);
                    let lines = ocr.recognize_frame_with_mode(&footer, job.map_ocr_lang_mode);
                    map_done = apply_tab_map(&shared_bg, &job, &lines);
                    if !map_done {
                        let enhanced = crate::map_overlay::boost_map_text(&footer);
                        let lines = ocr.recognize_frame_with_mode(&enhanced, job.map_ocr_lang_mode);
                        map_done = apply_tab_map(&shared_bg, &job, &lines);
                    }
                    if map_done {
                        crate::ui::request_ui_repaint_if_visible(&egui_ctx);
                    }
                }

                // 3. Finish slow nickname OCR ONLY for rows that are STILL unresolved after Map OCR!
                if let Some(mut analysis) = pending_name_ocr {
                    // Re-check live HUD portraits in case the engine loop populated them during Map OCR!
                    let (mask_for_names, hud_and_mask) = {
                        let s = shared_bg.read_or_recover();
                        if !s.cfg.tp_enabled || !s.accepts_tab_revision(job.revision, job.frame.captured_at) {
                            ([false; 4], None)
                        } else {
                            let (fresh_mask, fresh_taken) = s.tp.unresolved_row_mask_and_taken(&analysis);
                            if !fresh_mask.iter().any(|&b| b) {
                                ([false; 4], None)
                            } else {
                                let hud = s
                                    .latest_tp_hud
                                    .as_ref()
                                    .filter(|(revision, _, _, _)| {
                                        *revision == job.revision
                                            || s.accepts_tab_revision(*revision, job.frame.captured_at)
                                    })
                                    .map(|(_, frame, scale, occ)| {
                                        (frame.clone(), *scale, fresh_mask, fresh_taken, occ.clone())
                                    });
                                (fresh_mask, hud)
                            }
                        }
                    };
                    if let Some((hud, scale, mask, taken, occ)) = hud_and_mask {
                        analysis.resolve_names_for_rows_masked(
                            &hud,
                            scale,
                            ocr.get_or_insert_with(WinOcr::new),
                            mask,
                            taken,
                            &occ,
                        );
                    } else if mask_for_names.iter().any(|&b| b) {
                        // No HUD snapshot yet (e.g. Tab pressed during match intro): still cache Tab
                        // nicknames so lazy HUD OCR resolves duplicate portraits automatically later!
                        analysis.extract_unresolved_tab_names(
                            ocr.get_or_insert_with(WinOcr::new),
                            mask_for_names,
                        );
                    }

                    {
                        let mut s = shared_bg.write_or_recover();
                        if !s.cfg.tp_enabled || !s.accepts_tab_revision(job.revision, job.frame.captured_at) {
                            let log_on = s.cfg.diag_log_enabled;
                            let (assigned_perks, assigned_teammates, hud_known_slots) = s.tp.hud_summary();
                            s.diag_log.record_tab(
                                log_on,
                                TabDiagEntry {
                                    match_epoch: job.revision.match_epoch,
                                    since_press_ms: job.since_press_ms,
                                    read_ms: analysis.read_ms,
                                    frame_w: analysis.frame_w,
                                    frame_h: analysis.frame_h,
                                    ui_scale_pct: analysis.ui_scale_pct,
                                    fitted_scale: analysis.fitted_scale,
                                    read_perks: analysis.read_perks,
                                    assigned_perks,
                                    assigned_teammates,
                                    hud_known_slots,
                                    outcome: TabOutcome::StaleMatchIgnored,
                                },
                            );
                        } else {
                            let summary = s.tp.apply_tab_analysis(analysis);
                            let exited_hidden = if summary.read_perks >= 4 {
                                s.match_state.note_tab_match_confirmed(job.frame.captured_at)
                            } else {
                                if summary.changed {
                                    s.match_state.tp_last_tab_at = Some(job.frame.captured_at);
                                }
                                false
                            };
                            if summary.changed || (exited_hidden && s.tp.has_match_perks()) {
                                s.overlays_dirty = true;
                                repaint = true;
                            }
                            if s.tp.has_all_twelve_perks()
                                || (s.tp.scoreboard_read_complete() && job.since_press_ms >= 150)
                            {
                                perks_done = true;
                                perks_done_seq = true;
                            }
                            let log_on = s.cfg.diag_log_enabled;
                            let epoch = s.match_state.epoch;
                            s.diag_log.record_tab(
                                log_on,
                                TabDiagEntry {
                                    match_epoch: epoch,
                                    since_press_ms: job.since_press_ms,
                                    read_ms: summary.read_ms,
                                    frame_w: summary.frame_w,
                                    frame_h: summary.frame_h,
                                    ui_scale_pct: summary.ui_scale_pct,
                                    fitted_scale: summary.fitted_scale,
                                    read_perks: summary.read_perks,
                                    assigned_perks: summary.assigned_perks,
                                    assigned_teammates: summary.assigned_teammates,
                                    hud_known_slots: summary.hud_known_slots,
                                    outcome: summary.outcome,
                                },
                            );
                        }
                    }
                    if repaint {
                        crate::ui::request_ui_repaint_if_visible(&egui_ctx);
                        repaint = false;
                    }
                }

                if perks_done && (job.map_generation.is_none() || map_done) {
                    completed_bg.store(job.press_seq, Ordering::Release);
                }
                if repaint {
                    crate::ui::request_ui_repaint_if_visible(&egui_ctx);
                }
            }
        });

        Self {
            shared,
            queue,
            completed_press_seq,
        }
    }

    pub(in crate::ui) fn submit(&self, job: TabJob, tab_down: bool) {
        if !job.frame.is_valid() || job.frame.captured_at.elapsed() > Duration::from_millis(500) {
            let mut s = self.shared.write_or_recover();
            if !s.cfg.tp_enabled || s.tab_revision() != job.revision {
                return;
            }
            s.tp.status = "Не удалось захватить окно DBD для чтения таблицы".into();
            let log_on = s.cfg.diag_log_enabled;
            let (assigned_perks, assigned_teammates, hud_known_slots) = s.tp.hud_summary();
            s.diag_log.record_tab(
                log_on,
                TabDiagEntry {
                    match_epoch: job.revision.match_epoch,
                    since_press_ms: job.since_press_ms,
                    read_ms: 0,
                    frame_w: job.frame.width,
                    frame_h: job.frame.height,
                    ui_scale_pct: job.ui_scale_pct,
                    fitted_scale: None,
                    read_perks: 0,
                    assigned_perks,
                    assigned_teammates,
                    hud_known_slots,
                    outcome: TabOutcome::CaptureInvalid,
                },
            );
            return;
        }
        let (lock, cvar) = &*self.queue;
        let mut q = lock.lock_or_recover();
        if !q.closed && q.pending.as_ref().is_none_or(|pending| tab_down || pending.press_seq != job.press_seq) {
            q.pending = Some(job);
            cvar.notify_one();
        }
    }

    #[cfg(test)]
    pub(in crate::ui) fn submit_test_frame(&self, mut frame: Frame, ui_scale_pct: i32, since_press_ms: u64, press_seq: u64, tab_down: bool) {
        frame.captured_at = Instant::now();
        let revision = self.shared.read_or_recover().tab_revision();
        self.submit(TabJob { revision, map_generation: None, map_ocr_lang_mode: 0, press_seq, since_press_ms, ui_scale_pct, frame }, tab_down);
    }

    pub(in crate::ui) fn clear_pending(&self) {
        if let Ok(mut q) = self.queue.0.lock() {
            q.pending = None;
            q.lazy_hud = None;
        }
    }

    pub(in crate::ui) fn submit_lazy_hud_names(&self, job: LazyHudNameJob) {
        let (lock, cvar) = &*self.queue;
        let mut q = lock.lock_or_recover();
        if !q.closed && !q.in_flight && q.pending.is_none() && q.lazy_hud.is_none() {
            q.lazy_hud = Some(job);
            cvar.notify_one();
        }
    }

    pub(in crate::ui) fn sync_completed(&self, tab_capture: &mut TabCapture) {
        if tab_capture.press_seq != 0
            && self.completed_press_seq.load(Ordering::Acquire) == tab_capture.press_seq
        {
            tab_capture.accepted();
        }
    }

    #[cfg(test)]
    pub(in crate::ui) fn queued_len(&self) -> usize {
        usize::from(self.queue.0.lock_or_recover().pending.is_some())
    }

    #[cfg(test)]
    pub(in crate::ui) fn wait_until_idle(&self, timeout: Duration) -> bool {
        let deadline = Instant::now() + timeout;
        let (lock, cvar) = &*self.queue;
        let mut q = lock.lock_or_recover();
        while q.in_flight || q.pending.is_some() {
            let Some(rem) = deadline.checked_duration_since(Instant::now()) else {
                return false;
            };
            let (next_q, res) = cvar.wait_timeout_or_recover(q, rem);
            q = next_q;
            if res.timed_out() && (q.in_flight || q.pending.is_some()) {
                return false;
            }
        }
        true
    }
}
