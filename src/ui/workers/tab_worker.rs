use super::super::*;
use super::map_already_selected;

#[derive(Default)]
pub(in crate::ui) struct TabCapture {
    pub(in crate::ui) down: bool,
    pub(in crate::ui) press_seq: u64,
    pub(in crate::ui) pending_since: Option<Instant>,
    pub(in crate::ui) press_qpc: Option<i64>,
    pub(in crate::ui) next_probe: Option<Instant>,
    pub(in crate::ui) released_at: Option<Instant>,
    pub(in crate::ui) probed_while_held: bool,
    pub(in crate::ui) valid_probes_while_held: u32,
    pub(in crate::ui) saw_dxgi_retry: bool,
    pub(in crate::ui) dxgi_recovery_extended_until: Option<Instant>,
}

impl TabCapture {
    #[cfg(test)]
    pub(in crate::ui) fn poll(&mut self, now: Instant, down: bool) -> bool {
        self.poll_elapsed(now, down).is_some()
    }

    #[cfg(test)]
    pub(in crate::ui) fn poll_elapsed(&mut self, now: Instant, down: bool) -> Option<u64> {
        self.poll_elapsed_with_retry(now, down, false)
    }

    pub(in crate::ui) fn poll_elapsed_with_retry(
        &mut self,
        now: Instant,
        down: bool,
        dxgi_transient_retry: bool,
    ) -> Option<u64> {
        let pressed = down && !self.down;
        if self.down && !down {
            self.released_at = Some(now);
            // In DBD, Match Details (Tab/Esc) is a toggle UI: a short tap (< 380ms) opens the
            // scoreboard and leaves it on screen while UE5 finishes fading/streaming all 12 perk
            // icons (~90-220ms on first open). Stop immediately on release ONLY after a long hold
            // (>= 380ms with >= 1 held probe); short taps continue probing through the post-release
            // grace window until `TabWorker::sync_completed` confirms the full scoreboard was read.
            let held_for = self
                .pending_since
                .map_or(Duration::ZERO, |start| now.saturating_duration_since(start));
            if self.probed_while_held && held_for >= Duration::from_millis(380) {
                self.accepted();
                self.down = false;
                return None;
            }
        }
        self.down = down;
        if pressed {
            self.press_seq = self.press_seq.wrapping_add(1).max(1);
            self.pending_since = Some(now);
            self.press_qpc = Some(crate::capture::query_qpc());
            self.next_probe = Some(now + Duration::from_millis(35));
            self.released_at = None;
            self.probed_while_held = false;
            self.valid_probes_while_held = 0;
            self.saw_dxgi_retry = false;
            self.dxgi_recovery_extended_until = None;
        }
        if dxgi_transient_retry && self.pending_since.is_some() {
            self.saw_dxgi_retry = true;
        }
        // When the player taps Tab/Esc right after returning from Alt+Tab while DXGI is still
        // transiently re-attaching (including awaiting first live present after init) or across
        // a verification/watchdog reset, keep the pending capture alive until recovery finishes.
        let recovery_ext_active = self.valid_probes_while_held == 0
            && self
                .dxgi_recovery_extended_until
                .is_some_and(|until| now < until);
        let (rel_limit_ms, total_limit_ms) =
            if dxgi_transient_retry || (self.saw_dxgi_retry && self.valid_probes_while_held == 0) {
                (1400_u64, 1500_u64)
            } else {
                (420_u64, 560_u64)
            };
        let hard_expired = self.released_at.is_some()
            && self.pending_since.is_some_and(|start| {
                now.saturating_duration_since(start) >= Duration::from_millis(3500)
            });
        let post_release_expired = hard_expired
            || (!recovery_ext_active
                && self.released_at.is_some_and(|at| {
                    now.saturating_duration_since(at) >= Duration::from_millis(rel_limit_ms)
                        || self.pending_since.is_some_and(|start| {
                            now.saturating_duration_since(start)
                                >= Duration::from_millis(total_limit_ms)
                        })
                }));
        if post_release_expired {
            self.accepted();
        }
        let since = now.saturating_duration_since(self.pending_since?);
        let next = self.next_probe?;
        if now >= next {
            if down {
                self.probed_while_held = true;
            }
            // Probe tightly during the first 130ms (35 -> 65 -> 95 -> 125ms) so quick ~70-115ms
            // first Tab checks ALWAYS capture a post-fade / post-stream full-opacity scoreboard
            // before release, then step down to 55ms -> 100ms -> 300ms during long holds.
            let interval = if down && since >= Duration::from_millis(1500) {
                300
            } else if down && since < Duration::from_millis(130) {
                30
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

    /// Fast retry (16ms = 1 frame @ 60Hz) when non-blocking async Tab capture saw no post-Tab
    /// present yet (`DXGI_ERROR_WAIT_TIMEOUT` or `LastPresentTime < press_qpc`).
    pub(in crate::ui) fn note_async_no_frame(&mut self, now: Instant) {
        if self.pending_since.is_some() {
            if self.valid_probes_while_held == 0 {
                self.probed_while_held = false;
            }
            self.next_probe = Some(now + Duration::from_millis(16));
        }
    }

    /// Preserves an in-flight `TabCapture` across a DXGI verification or zero-timeout recovery
    /// reset when no valid frame has landed yet so the newly re-attached duplication captures the
    /// open scoreboard instead of expiring mid-recovery.
    pub(in crate::ui) fn note_dxgi_recovery_reset(&mut self, now: Instant) {
        if self.pending_since.is_some() {
            self.saw_dxgi_retry = true;
            if self.valid_probes_while_held == 0 {
                self.probed_while_held = false;
                let ext = now + Duration::from_millis(900);
                self.dxgi_recovery_extended_until = Some(
                    self.dxgi_recovery_extended_until
                        .map_or(ext, |prev| prev.max(ext)),
                );
            }
            self.next_probe = Some(now + Duration::from_millis(120));
        }
    }

    pub(in crate::ui) fn cancel(&mut self, key_down: bool) {
        self.down = key_down;
        self.accepted();
    }

    pub(in crate::ui) fn accepted(&mut self) {
        self.pending_since = None;
        self.press_qpc = None;
        self.next_probe = None;
        self.released_at = None;
        self.probed_while_held = false;
        self.valid_probes_while_held = 0;
        self.saw_dxgi_retry = false;
        self.dxgi_recovery_extended_until = None;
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

pub(in crate::ui) fn should_defer_slow_ocr(
    read_perks: usize,
    is_killer_scoreboard: bool,
    since_press_ms: u64,
    job_press_seq: u64,
    job_revision: TabRevision,
    pending: Option<(u64, TabRevision)>,
) -> bool {
    read_perks < 12
        && !is_killer_scoreboard
        && since_press_ms < 220
        && pending.is_some_and(|(p_seq, p_rev)| p_seq == job_press_seq && p_rev == job_revision)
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

#[derive(Clone, Copy, PartialEq, Eq)]
enum TabMapOutcome {
    Applied,
    NoMatch,
    Stale,
}

fn tab_map_job_still_valid(shared: &Arc<RwLock<SharedRuntime>>, job: &TabJob) -> bool {
    let s = shared.read_or_recover();
    (s.wants_map_acquisition() || s.cfg.chase_timer.enabled)
        && s.cfg.map_detect_on_tab
        && s.match_state.accepts_tab_epoch(job.revision.match_epoch, job.frame.captured_at)
        && s.vision_revision == job.revision.vision_revision
        && job.map_generation == Some(s.map_requests.generation)
        && !s.match_state.map_observed_at.is_some_and(|at| job.frame.captured_at < at)
}

fn footer_mean_luma_u8(frame: &Frame) -> u8 {
    if !frame.is_valid() {
        return 255;
    }
    let mut sum = 0u64;
    let mut cnt = 0u64;
    for row in frame.rows().step_by(4) {
        for px in row.chunks_exact(4).step_by(4) {
            sum += (u64::from(px[0]) * 29 + u64::from(px[1]) * 150 + u64::from(px[2]) * 77) >> 8;
            cnt += 1;
        }
    }
    (sum / cnt.max(1)) as u8
}

#[cfg(test)]
pub(in crate::ui) fn apply_tab_map(
    shared: &Arc<RwLock<SharedRuntime>>,
    job: &TabJob,
    lines: &[String],
) -> bool {
    apply_tab_map_outcome(shared, job, lines) == TabMapOutcome::Applied
}

fn maybe_confirm_missed_endgame_on_tab_map(
    s: &mut SharedRuntime,
    detected: &crate::memes::MatchMapName,
    captured_at: Instant,
) -> bool {
    let changed_confirmed_map = s.has_confirmed_current_match_map()
        && s.current_match_map
            .as_ref()
            .is_some_and(|prev| !prev.same_map(detected));
    if changed_confirmed_map && s.is_new_match_intro(captured_at) {
        s.confirm_new_map_intro(captured_at);
        s.overlays_dirty = true;
        true
    } else {
        false
    }
}

fn apply_tab_map_outcome(
    shared: &Arc<RwLock<SharedRuntime>>,
    job: &TabJob,
    lines: &[String],
) -> TabMapOutcome {
    let mut s = shared.write_or_recover();
    let wants_map = s.wants_map_acquisition();
    let pablo_map_only = !wants_map && s.cfg.chase_timer.enabled;
    if (!wants_map && !pablo_map_only) || !s.cfg.map_detect_on_tab
        || !s.match_state.accepts_tab_epoch(job.revision.match_epoch, job.frame.captured_at)
        || s.vision_revision != job.revision.vision_revision
        || job.map_generation != Some(s.map_requests.generation)
        || s.match_state.map_observed_at.is_some_and(|at| job.frame.captured_at < at)
    {
        return TabMapOutcome::Stale;
    }
    let entry = s.map_catalog.match_tab_map(
        lines, &s.cfg.map_creator, &s.cfg.map_autodetect_creators,
    ).cloned();
    if pablo_map_only {
        let detected = entry
            .as_ref()
            .and_then(|e| s.map_catalog.match_map_name_from_entry(e))
            .or_else(|| {
                s.map_catalog
                    .match_tab_map_name(lines)
                    .and_then(|name| s.map_catalog.match_map_name_from_key(name))
            });
        let Some(map_name) = detected else {
            return TabMapOutcome::NoMatch;
        };
        let _ = maybe_confirm_missed_endgame_on_tab_map(&mut s, &map_name, job.frame.captured_at);
        let _ = s.set_current_match_map_with_source(Some(map_name), MatchMapSource::Confirmed);
        s.match_state.map_observed_at = Some(job.frame.captured_at);
        return TabMapOutcome::Applied;
    }
    let already_selected = match &entry {
        Some(entry) => map_already_selected(&s, entry),
        None => false,
    };
    if entry.is_none() && !already_selected {
        let Some(name) = s.map_catalog.match_tab_map_name(lines).map(str::to_owned) else {
            return TabMapOutcome::NoMatch;
        };
        let detected = s.map_catalog.match_map_name_from_key(&name);
        if let Some(ref map_name) = detected {
            let _ = maybe_confirm_missed_endgame_on_tab_map(&mut s, map_name, job.frame.captured_at);
        }
        let _ = s.set_current_match_map_with_source(detected, MatchMapSource::Confirmed);
        s.match_state.map_observed_at = Some(job.frame.captured_at);
        s.show_map_unavailable(&name);
        s.match_state.map_read_for_match = true;
        s.map_from_startup = false;
        return TabMapOutcome::Applied;
    }
    if let Some(ref e) = entry {
        let detected = s.map_catalog.match_map_name_from_entry(e);
        if let Some(ref map_name) = detected {
            let _ = maybe_confirm_missed_endgame_on_tab_map(&mut s, map_name, job.frame.captured_at);
        }
        let _ = s.set_current_match_map_with_source(detected, MatchMapSource::Confirmed);
    }
    let should_unhide = s.cfg.map.enabled
        && s.cfg.map_auto_show_on_detect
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
    s.map_from_startup = false;
    s.map_from_intro = false;
    TabMapOutcome::Applied
}

pub(in crate::ui) struct LazyHudNameJob {
    pub(in crate::ui) revision: TabRevision,
    pub(in crate::ui) swf_rev: u64,
    pub(in crate::ui) hud: Frame,
    pub(in crate::ui) hud_scale: i32,
    pub(in crate::ui) tab_names: Vec<Vec<String>>,
    pub(in crate::ui) row_mask: [bool; 4],
    pub(in crate::ui) taken_hud_slots: u8,
    pub(in crate::ui) excluded_rects: Vec<(i32, i32, i32, i32)>,
    pub(in crate::ui) allow_slot0: bool,
}

struct TabQueueState {
    pending: Option<(TabJob, Option<GameViewport>)>,
    pending_followup: Option<(TabJob, Option<GameViewport>)>,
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
            q.pending_followup = None;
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
                pending_followup: None,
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
            crate::set_background_thread_priority(false);
            let (lock, cvar) = &*queue_bg;
            let mut ocr: Option<WinOcr> = None;
            let mut seen_ocr_reload_gen: u64 = 0;
            let mut prewarm_pending = prewarm_ocr;
            let prewarm_at = Instant::now() + Duration::from_millis(1200);
            let mut map_press_seq = None;
            let mut map_attempt_at = 0;
            let mut map_done = false;
            let mut map_bonus_used = false;
            let mut perks_press_seq = None;
            let mut perks_done_seq = false;
            let mut deferred_name_ocr: Option<(TabRevision, Instant, TabReadAnalysis)> = None;
            let mut deferred_map_frame: Option<(TabRevision, Frame)> = None;
            loop {
                enum WorkItem {
                    Tab(TabJob, Option<GameViewport>),
                    LazyHud(LazyHudNameJob),
                }
                let item = {
                    let mut q = lock.lock_or_recover();
                    loop {
                        if q.pending.is_some()
                            || q.pending_followup.is_some()
                            || q.lazy_hud.is_some()
                            || q.closed
                        {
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
                            // Warm up ONLY the subsystems actually enabled in user config so disabled
                            // Teammate Perks / Tab Map never allocate 12-15 MB RAM or init COM/WinRT at boot!
                            let (want_tp, want_tab_map) = {
                                let s = shared_bg.read_or_recover();
                                (s.cfg.tp_enabled, s.wants_map_acquisition() && s.cfg.map_detect_on_tab)
                            };
                            if want_tp {
                                crate::perk_artwork::prewarm();
                            }
                            if want_tp || want_tab_map {
                                let _ = ocr.get_or_insert_with(WinOcr::new);
                            }
                            q = lock.lock_or_recover();
                            continue;
                        }
                        q = cvar.wait_or_recover(q);
                    }
                    if q.closed && q.pending.is_none() && q.pending_followup.is_none() {
                        break;
                    }
                    prewarm_pending = false;
                    q.in_flight = true;
                    if let Some((job, stretch_vp)) =
                        q.pending.take().or_else(|| q.pending_followup.take())
                    {
                        // Promote any retained post-release followup into `pending` so deferral
                        // checks see it immediately and the queue preserves FIFO anchor -> followup order.
                        if q.pending.is_none() {
                            q.pending = q.pending_followup.take();
                        }
                        WorkItem::Tab(job, stretch_vp)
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
                    WorkItem::Tab(mut job, stretch_vp) => {
                        if let Some(vp) = stretch_vp {
                            job.frame = vp.normalize_full_frame(job.frame);
                        }
                        job
                    }
                    WorkItem::LazyHud(lazy) => {
                        let cur_reload = shared_bg.read_or_recover().ocr_reload_gen;
                        if cur_reload != seen_ocr_reload_gen {
                            seen_ocr_reload_gen = cur_reload;
                            ocr = None;
                        }
                        if lazy.hud.captured_at.elapsed() <= Duration::from_millis(1200) {
                            let ocr_t0 = crate::perf_diag::start();
                            let matched = crate::teammate_perks::resolve_cached_tab_names_against_hud(
                                &lazy.tab_names,
                                &lazy.hud,
                                lazy.hud_scale,
                                ocr.get_or_insert_with(WinOcr::new),
                                lazy.row_mask,
                                lazy.taken_hud_slots,
                                &lazy.excluded_rects,
                                lazy.allow_slot0,
                            );
                            crate::perf_diag::record(crate::perf_diag::PerfMetric::Ocr, ocr_t0);
                            if matched.iter().any(Option::is_some) {
                                let mut repaint_lazy = false;
                                {
                                    let mut s = shared_bg.write_or_recover();
                                    if s.cfg.tp_enabled
                                        && s.accepts_tab_revision(lazy.revision, lazy.hud.captured_at)
                                        && s.tp.apply_lazy_name_slots_checked(
                                            matched,
                                            lazy.swf_rev,
                                            &lazy.tab_names,
                                        )
                                    {
                                        s.tp_dirty = true;
                                        repaint_lazy = true;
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

                let cur_reload = shared_bg.read_or_recover().ocr_reload_gen;
                if cur_reload != seen_ocr_reload_gen {
                    seen_ocr_reload_gen = cur_reload;
                    ocr = None;
                }
                let mut repaint = false;
                if map_press_seq != Some(job.press_seq) {
                    map_press_seq = Some(job.press_seq);
                    map_attempt_at = 0;
                    map_done = false;
                    map_bonus_used = false;
                    // Preserve a fresh same-revision `deferred_map_frame` across a rapid 2nd Toggle-Tab
                    // press closing the scoreboard so Map OCR still rescues the open-scoreboard frame!
                    if deferred_map_frame.as_ref().is_some_and(|(rev, f)| {
                        *rev != job.revision || f.captured_at.elapsed() > Duration::from_millis(3500)
                    }) {
                        deferred_map_frame = None;
                    }
                }
                if perks_press_seq != Some(job.press_seq) {
                    perks_press_seq = Some(job.press_seq);
                    perks_done_seq = false;
                    if deferred_name_ocr.as_ref().is_some_and(|(rev, at, _)| {
                        *rev != job.revision || at.elapsed() > Duration::from_millis(3500)
                    }) {
                        deferred_name_ocr = None;
                    }
                }

                // 1. Run Teammate Perks fast visual analysis (~15-35ms) and IMMEDIATELY publish
                //    portrait-matched teammates (and store pending_rows even if HUD isn't warm yet)
                //    BEFORE running any WinRT OCR (~120-500ms) for Tab Map or duplicate nicknames!
                let (read_perks, already_complete_match) = {
                    let s = shared_bg.read_or_recover();
                    let need_own_for_swf = s.swf.is_connected() && s.cfg.swf_sync_perks;
                    let skip_done = skip_complete_match
                        && s.accepts_tab_revision(job.revision, job.frame.captured_at)
                        && s.tp.has_all_twelve_perks()
                        && s.tp.scoreboard_read_complete()
                        && (!need_own_for_swf || s.tp.has_complete_own_perks());
                    (s.cfg.tp_enabled, skip_done)
                };
                let mut perks_done = !read_perks || perks_done_seq || already_complete_match;
                let mut pending_name_ocr: Option<(TabReadAnalysis, Instant)> = None;
                let mut defer_slow_ocr = false;
                let mut pre_tab_no_scoreboard = false;
                let mut job_no_scoreboard = false;
                let mut ran_scoreboard_check = false;
                let mut saw_scoreboard_evidence = false;

                if read_perks && !perks_done {
                    let analysis = recognize(&job.frame, job.ui_scale_pct);
                    ran_scoreboard_check = true;
                    saw_scoreboard_evidence = analysis.has_scoreboard_evidence();
                    let confirmed_killer = analysis.is_confirmed_killer_scoreboard();
                    let read_perks_this_job = analysis.read_perks;
                    job_no_scoreboard = analysis.is_no_scoreboard();
                    pre_tab_no_scoreboard = job_no_scoreboard && job.since_press_ms < 85;
                    let in_confirmed_lobby = shared_bg
                        .read_or_recover()
                        .match_state
                        .is_confirmed_lobby();
                    // During stale `Lobby` verification (e.g. early Match 2+ Esc press), require
                    // actual scoreboard evidence before committing match data or exiting Lobby.
                    if in_confirmed_lobby && !saw_scoreboard_evidence {
                        // Do not commit noisy partial/non-scoreboard reads while in Lobby.
                    } else {
                    // If this early/partial frame read < 12 perks and a fresher probe from the
                    // SAME Tab press (`p.press_seq == job.press_seq`) is already queued, defer slow
                    // OCR so the fuller frame runs immediately — NEVER defer on a verified Killer
                    // scoreboard (0 survivor perks) or a DIFFERENT press_seq (e.g. 2nd Toggle-Tab)!
                    let pending_meta = lock
                        .lock_or_recover()
                        .pending
                        .as_ref()
                        .map(|(p, _)| (p.press_seq, p.revision));
                    defer_slow_ocr = should_defer_slow_ocr(
                        read_perks_this_job,
                        confirmed_killer,
                        job.since_press_ms,
                        job.press_seq,
                        job.revision,
                        pending_meta,
                    );
                    let needs_name_ocr = {
                        let s = shared_bg.read_or_recover();
                        s.cfg.tp_enabled
                            && s.accepts_tab_revision(job.revision, job.frame.captured_at)
                            && (s.tp.unresolved_row_mask_and_taken(&analysis).0.iter().any(|&b| b)
                                || (s.swf.is_connected()
                                    && s.cfg.swf_sync_perks
                                    && analysis.own_duplicates_teammate()))
                    };
                    if defer_slow_ocr
                        && job.map_generation.is_some()
                        && !map_done
                        && !pre_tab_no_scoreboard
                        && saw_scoreboard_evidence
                    {
                        deferred_map_frame = Some((job.revision, job.frame.clone()));
                    }
                    if needs_name_ocr {
                        // Publish confident portrait matches AND store `pending_rows` immediately
                        // (~15-30ms) even when `latest_tp_hud` isn't warm yet!
                        let mut preview_changed = false;
                        {
                            let mut s = shared_bg.write_or_recover();
                            if s.cfg.tp_enabled
                                && s.accepts_tab_revision(job.revision, job.frame.captured_at)
                                && (!s.match_state.is_confirmed_lobby()
                                    || analysis.has_scoreboard_evidence())
                            {
                                let has_evidence = analysis.has_scoreboard_evidence();
                                let preview_summary = s.tp.apply_tab_analysis(analysis.clone());
                                let exited_hidden = if has_evidence {
                                    let exited = s.match_state.note_tab_match_confirmed(job.frame.captured_at);
                                    s.on_live_match_hud_confirmed(job.frame.captured_at);
                                    exited
                                } else {
                                    if preview_summary.changed {
                                        s.match_state.tp_last_tab_at = Some(job.frame.captured_at);
                                    }
                                    false
                                };
                                if preview_summary.changed || (exited_hidden && s.tp.has_match_perks()) {
                                    if exited_hidden {
                                        s.overlays_dirty = true;
                                    } else {
                                        s.tp_dirty = true;
                                    }
                                    preview_changed = true;
                                }
                                if defer_slow_ocr {
                                    let log_on = s.cfg.diag_log_enabled;
                                    let epoch = s.match_state.epoch;
                                    s.diag_log.record_tab(
                                        log_on,
                                        TabDiagEntry {
                                            match_epoch: epoch,
                                            since_press_ms: job.since_press_ms,
                                            read_ms: preview_summary.read_ms,
                                            frame_w: preview_summary.frame_w,
                                            frame_h: preview_summary.frame_h,
                                            ui_scale_pct: preview_summary.ui_scale_pct,
                                            fitted_scale: preview_summary.fitted_scale,
                                            read_perks: preview_summary.read_perks,
                                            assigned_perks: preview_summary.assigned_perks,
                                            assigned_teammates: preview_summary.assigned_teammates,
                                            hud_known_slots: preview_summary.hud_known_slots,
                                            outcome: preview_summary.outcome,
                                        },
                                    );
                                }
                            }
                        }
                        if preview_changed {
                            crate::ui::request_ui_repaint_if_visible(&egui_ctx);
                        }
                        if defer_slow_ocr {
                            // Keep this valid analysis as a fallback in case the queued probe turns
                            // out to be a closed-scoreboard frame (e.g. Esc or short Hold-Tab release).
                            // On equal perk counts for the same revision, preserve the earlier
                            // sharper anchor instead of overwriting it with a later fading probe.
                            let should_keep = deferred_name_ocr
                                .as_ref()
                                .is_none_or(|(rev, _, prev)| {
                                    *rev != job.revision || analysis.read_perks > prev.read_perks
                                });
                            if should_keep && analysis.read_perks > 0 {
                                deferred_name_ocr = Some((job.revision, job.frame.captured_at, analysis));
                            }
                        } else {
                            // Defer slow multi-row nickname OCR until AFTER fast Tab Map footer OCR!
                            // If this probe caught a fading scoreboard with fewer readable perks than
                            // an earlier same-revision deferred probe, rescue the richer frame instead
                            // of running nickname OCR on degraded semi-transparent crops.
                            let rescue_prev = deferred_name_ocr.as_ref().is_some_and(|(rev, _, prev)| {
                                *rev == job.revision && read_perks_this_job < prev.read_perks
                            });
                            if rescue_prev {
                                if let Some((_, prev_at, prev_analysis)) = deferred_name_ocr.take() {
                                    pending_name_ocr = Some((prev_analysis, prev_at));
                                }
                            } else {
                                // Keep `deferred_name_ocr` available through Step 3 so if OCR on
                                // this equal/richer frame's nickname crops returns empty/unmatched
                                // (e.g. fading/closing Tab), missing rows can still be rescued.
                                pending_name_ocr = Some((analysis, job.frame.captured_at));
                            }
                        }
                    } else {
                        // Zero nickname OCR needed on this frame (either all rows resolved, or this
                        // later probe caught a closed scoreboard after an earlier deferred open frame).
                        if !defer_slow_ocr {
                            let rescue_prev = deferred_name_ocr.as_ref().is_some_and(|(rev, _, prev)| {
                                *rev == job.revision
                                    && (job_no_scoreboard || read_perks_this_job < prev.read_perks)
                            });
                            if rescue_prev {
                                if let Some((_, prev_at, prev_analysis)) = deferred_name_ocr.take() {
                                    pending_name_ocr = Some((prev_analysis, prev_at));
                                }
                            } else if !job_no_scoreboard {
                                deferred_name_ocr = None;
                            }
                        }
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
                        } else if !s.match_state.is_confirmed_lobby()
                            || analysis.has_scoreboard_evidence()
                        {
                            let has_evidence = analysis.has_scoreboard_evidence();
                            let summary = s.tp.apply_tab_analysis(analysis);
                            s.last_tab_capture_failed = summary.outcome == TabOutcome::CaptureInvalid;
                            let exited_hidden = if has_evidence {
                                let exited = s.match_state.note_tab_match_confirmed(job.frame.captured_at);
                                s.on_live_match_hud_confirmed(job.frame.captured_at);
                                exited
                            } else {
                                if summary.changed {
                                    s.match_state.tp_last_tab_at = Some(job.frame.captured_at);
                                }
                                false
                            };
                            if summary.changed || (exited_hidden && s.tp.has_match_perks()) {
                                if exited_hidden {
                                    s.overlays_dirty = true;
                                } else {
                                    s.tp_dirty = true;
                                }
                                repaint = true;
                            }
                            let own_ok = !(s.swf.is_connected() && s.cfg.swf_sync_perks)
                                || s.tp.has_complete_own_perks();
                            if confirmed_killer
                                || (s.tp.has_all_twelve_perks() && own_ok)
                                || (s.tp.scoreboard_read_complete() && job.since_press_ms >= 450)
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
                }

                // 2. Run Tab Map footer OCR IMMEDIATELY after fast visual perks (~120-180ms total)
                //    so Map callouts NEVER wait 1.5-3s behind slow duplicate/occluded nickname OCR!
                //    If a previously deferred open-scoreboard frame was followed by a closed frame,
                //    rescue Map OCR using the carried open-scoreboard frame.
                let rescue_map_frame = if !defer_slow_ocr && job_no_scoreboard {
                    deferred_map_frame
                        .take()
                        .filter(|(rev, f)| *rev == job.revision && f.captured_at.elapsed() <= Duration::from_millis(3500))
                        .map(|(_, f)| f)
                } else {
                    None
                };
                let map_bonus = !map_bonus_used
                    && map_attempt_at > 0
                    && (saw_scoreboard_evidence || rescue_map_frame.is_some());
                let map_frame_for_ocr = rescue_map_frame.as_ref().unwrap_or(&job.frame);
                let map_frame_captured_at = map_frame_for_ocr.captured_at;
                let lobby_requires_scoreboard = shared_bg
                    .read_or_recover()
                    .match_state
                    .is_confirmed_lobby();
                let lobby_scoreboard_verified = if !lobby_requires_scoreboard || rescue_map_frame.is_some() {
                    true
                } else if ran_scoreboard_check {
                    saw_scoreboard_evidence
                } else {
                    recognize(map_frame_for_ocr, job.ui_scale_pct).has_scoreboard_evidence()
                };
                if !defer_slow_ocr
                    && lobby_scoreboard_verified
                    && (!pre_tab_no_scoreboard || rescue_map_frame.is_some())
                    && job.map_generation.is_some()
                    && !map_done
                    && (job.since_press_ms >= map_attempt_at || map_bonus)
                    && map_frame_captured_at.elapsed() <= Duration::from_millis(3500)
                {
                    if map_bonus && job.since_press_ms < map_attempt_at {
                        map_bonus_used = true;
                    }
                    map_attempt_at = job.since_press_ms + if job.since_press_ms < 600 { 120 } else { 300 };
                    let run_map_ocr = |ocr_slot: &mut Option<WinOcr>, target_job: &TabJob| -> TabMapOutcome {
                        if !tab_map_job_still_valid(&shared_bg, target_job) {
                            return TabMapOutcome::Stale;
                        }
                        let footer = crate::map_overlay::tab_map_footer_frame(&target_job.frame);
                        let ocr_eng = ocr_slot.get_or_insert_with(WinOcr::new);
                        let ocr_t0 = crate::perf_diag::start();
                        let lines = ocr_eng.recognize_frame_with_mode(&footer, target_job.map_ocr_lang_mode);
                        crate::perf_diag::record(crate::perf_diag::PerfMetric::Ocr, ocr_t0);
                        match apply_tab_map_outcome(&shared_bg, target_job, &lines) {
                            TabMapOutcome::Applied => return TabMapOutcome::Applied,
                            TabMapOutcome::Stale => return TabMapOutcome::Stale,
                            TabMapOutcome::NoMatch => {}
                        }
                        // Skip Pass 2 contrast boost on bright non-scoreboard frames (`mean_luma >= 120`)
                        // or when the boosted mask contains no ink pixels!
                        if footer_mean_luma_u8(&footer) >= 120 {
                            return TabMapOutcome::NoMatch;
                        }
                        let enhanced = crate::map_overlay::boost_map_text(&footer);
                        if !crate::map_overlay::boosted_frame_has_ink(&enhanced) {
                            return TabMapOutcome::NoMatch;
                        }
                        let ocr_t1 = crate::perf_diag::start();
                        let lines = ocr_eng.recognize_frame_with_mode(&enhanced, target_job.map_ocr_lang_mode);
                        crate::perf_diag::record(crate::perf_diag::PerfMetric::Ocr, ocr_t1);
                        apply_tab_map_outcome(&shared_bg, target_job, &lines)
                    };
                    let mut map_outcome = if let Some(prev_frame) = rescue_map_frame {
                        let prev_job = TabJob {
                            revision: job.revision,
                            map_generation: job.map_generation,
                            map_ocr_lang_mode: job.map_ocr_lang_mode,
                            press_seq: job.press_seq,
                            since_press_ms: job.since_press_ms,
                            ui_scale_pct: job.ui_scale_pct,
                            frame: prev_frame,
                        };
                        run_map_ocr(&mut ocr, &prev_job)
                    } else {
                        let out = run_map_ocr(&mut ocr, &job);
                        if out == TabMapOutcome::NoMatch {
                            if let Some((_, prev_frame)) = deferred_map_frame
                                .take()
                                .filter(|(rev, f)| *rev == job.revision && f.captured_at.elapsed() <= Duration::from_millis(3500))
                            {
                                let prev_job = TabJob {
                                    revision: job.revision,
                                    map_generation: job.map_generation,
                                    map_ocr_lang_mode: job.map_ocr_lang_mode,
                                    press_seq: job.press_seq,
                                    since_press_ms: job.since_press_ms,
                                    ui_scale_pct: job.ui_scale_pct,
                                    frame: prev_frame,
                                };
                                run_map_ocr(&mut ocr, &prev_job)
                            } else {
                                out
                            }
                        } else {
                            deferred_map_frame = None;
                            out
                        }
                    };
                    if matches!(map_outcome, TabMapOutcome::Applied | TabMapOutcome::Stale) {
                        map_done = true;
                        deferred_map_frame = None;
                    }
                    if map_outcome == TabMapOutcome::Applied {
                        if lobby_requires_scoreboard {
                            let mut s = shared_bg.write_or_recover();
                            if s.match_state.is_confirmed_lobby() {
                                let _ = s
                                    .match_state
                                    .note_tab_match_confirmed(map_frame_captured_at);
                                s.on_live_match_hud_confirmed(map_frame_captured_at);
                                s.overlays_dirty = true;
                            }
                        }
                        crate::ui::request_ui_repaint_if_visible(&egui_ctx);
                    }
                    let _ = &mut map_outcome;
                }

                // 3. Finish slow nickname OCR ONLY for rows that are STILL unresolved after Map OCR!
                if let Some((mut analysis, analysis_captured_at)) = pending_name_ocr {
                    let pending_meta_after_map = lock
                        .lock_or_recover()
                        .pending
                        .as_ref()
                        .map(|(p, _)| (p.press_seq, p.revision));
                    if should_defer_slow_ocr(
                        analysis.read_perks,
                        analysis.is_confirmed_killer_scoreboard(),
                        job.since_press_ms,
                        job.press_seq,
                        job.revision,
                        pending_meta_after_map,
                    ) {
                        // A fresher same-press frame arrived while Map OCR was running; preserve
                        // this partial analysis as fallback (keeping an earlier same-revision
                        // anchor on equal perk counts) and let the newer frame run first.
                        let should_keep = deferred_name_ocr.as_ref().is_none_or(|(rev, _, prev)| {
                            *rev != job.revision || analysis.read_perks > prev.read_perks
                        });
                        if should_keep && analysis.read_perks > 0 {
                            deferred_name_ocr = Some((job.revision, analysis_captured_at, analysis));
                        }
                    } else {
                    let backup_name_ocr = deferred_name_ocr
                        .take()
                        .filter(|(rev, at, _)| {
                            *rev == job.revision && at.elapsed() <= Duration::from_millis(3500)
                        })
                        .map(|(_, _, prev)| prev);
                    // Re-check live HUD portraits in case the engine loop populated them during Map OCR!
                    let (mask_for_names, hud_and_mask, swf_own_dup_only) = {
                        let s = shared_bg.read_or_recover();
                        if !s.cfg.tp_enabled || !s.accepts_tab_revision(job.revision, analysis_captured_at) {
                            ([false; 4], None, false)
                        } else {
                            let (fresh_mask, fresh_taken) = s.tp.unresolved_row_mask_and_taken(&analysis);
                            let need_own_dup = s.swf.is_connected()
                                && s.cfg.swf_sync_perks
                                && analysis.own_duplicates_teammate();
                            if !fresh_mask.iter().any(|&b| b) {
                                ([false; 4], None, need_own_dup)
                            } else {
                                let hud = s
                                    .latest_tp_hud
                                    .as_ref()
                                    .filter(|(revision, _, _, _)| {
                                        *revision == job.revision
                                            || s.accepts_tab_revision(*revision, analysis_captured_at)
                                    })
                                    .map(|(_, frame, scale, occ)| {
                                        (frame.clone(), *scale, fresh_mask, fresh_taken, occ.clone())
                                    });
                                (fresh_mask, hud, false)
                            }
                        }
                    };
                    if let Some((hud, scale, mask, taken, occ)) = hud_and_mask {
                        let ocr_t0 = crate::perf_diag::start();
                        let ocr_eng = ocr.get_or_insert_with(WinOcr::new);
                        analysis.resolve_names_for_rows_masked(
                            &hud,
                            scale,
                            ocr_eng,
                            mask,
                            taken,
                            &occ,
                        );
                        if let Some(prev) = backup_name_ocr.as_ref() {
                            analysis.rescue_missing_names_from(
                                prev,
                                Some((&hud, scale, taken, &occ)),
                                ocr_eng,
                                mask,
                            );
                        }
                        crate::perf_diag::record(crate::perf_diag::PerfMetric::Ocr, ocr_t0);
                    } else if mask_for_names.iter().any(|&b| b) {
                        // No HUD snapshot yet (e.g. Tab pressed during match intro): still cache Tab
                        // nicknames so lazy HUD OCR resolves duplicate portraits automatically later!
                        let ocr_t0 = crate::perf_diag::start();
                        let ocr_eng = ocr.get_or_insert_with(WinOcr::new);
                        analysis.extract_unresolved_tab_names(ocr_eng, mask_for_names);
                        if let Some(prev) = backup_name_ocr.as_ref() {
                            analysis.rescue_missing_names_from(prev, None, ocr_eng, mask_for_names);
                        }
                        crate::perf_diag::record(crate::perf_diag::PerfMetric::Ocr, ocr_t0);
                    } else if swf_own_dup_only {
                        // All 3 local teammates resolved visually, but own character duplicates a
                        // teammate's character: cache Tab names for those two rows for SWF friends!
                        let ocr_t0 = crate::perf_diag::start();
                        let ocr_eng = ocr.get_or_insert_with(WinOcr::new);
                        analysis.extract_own_duplicate_tab_name(ocr_eng);
                        if analysis.own_duplicates_teammate() {
                            if let Some(prev) = backup_name_ocr.as_ref() {
                                analysis.rescue_missing_names_from(prev, None, ocr_eng, [false; 4]);
                            }
                        }
                        crate::perf_diag::record(crate::perf_diag::PerfMetric::Ocr, ocr_t0);
                    }

                    {
                        let mut s = shared_bg.write_or_recover();
                        if !s.cfg.tp_enabled || !s.accepts_tab_revision(job.revision, analysis_captured_at) {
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
                            let has_evidence = analysis.has_scoreboard_evidence();
                            let confirmed_killer_ocr = analysis.is_confirmed_killer_scoreboard();
                            let summary = s.tp.apply_tab_analysis(analysis);
                            s.last_tab_capture_failed = summary.outcome == TabOutcome::CaptureInvalid;
                            let exited_hidden = if has_evidence {
                                let exited = s.match_state.note_tab_match_confirmed(analysis_captured_at);
                                s.on_live_match_hud_confirmed(analysis_captured_at);
                                exited
                            } else {
                                if summary.changed {
                                    s.match_state.tp_last_tab_at = Some(analysis_captured_at);
                                }
                                false
                            };
                            if summary.changed || (exited_hidden && s.tp.has_match_perks()) {
                                if exited_hidden {
                                    s.overlays_dirty = true;
                                } else {
                                    s.tp_dirty = true;
                                }
                                repaint = true;
                            }
                            let own_ok = !(s.swf.is_connected() && s.cfg.swf_sync_perks)
                                || s.tp.has_complete_own_perks();
                            if confirmed_killer_ocr
                                || (s.tp.has_all_twelve_perks() && own_ok)
                                || (s.tp.scoreboard_read_complete() && job.since_press_ms >= 450)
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
                }

                if perks_done && (job.map_generation.is_none() || map_done) {
                    completed_bg.store(job.press_seq, Ordering::Release);
                    let mut q = lock.lock_or_recover();
                    if q.pending_followup
                        .as_ref()
                        .is_some_and(|(p, _)| p.press_seq == job.press_seq)
                    {
                        q.pending_followup = None;
                    }
                    if q.pending
                        .as_ref()
                        .is_some_and(|(p, _)| p.press_seq == job.press_seq)
                    {
                        q.pending = q.pending_followup.take();
                    }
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

    #[cfg(test)]
    pub(in crate::ui) fn submit(&self, job: TabJob, tab_down: bool) {
        self.submit_stretched(job, None, tab_down);
    }

    pub(in crate::ui) fn submit_stretched(
        &self,
        job: TabJob,
        stretch_vp: Option<GameViewport>,
        tab_down: bool,
    ) {
        if !job.frame.is_valid() || job.frame.captured_at.elapsed() > Duration::from_millis(500) {
            let mut s = self.shared.write_or_recover();
            if !s.cfg.tp_enabled || s.tab_revision() != job.revision {
                return;
            }
            s.last_tab_capture_failed = true;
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
        if !q.closed {
            let replace_pending = q.pending.as_ref().is_none_or(|(pending, _)| {
                tab_down || pending.press_seq != job.press_seq || pending.since_press_ms < 120
            });
            if replace_pending {
                if tab_down
                    || q.pending
                        .as_ref()
                        .is_some_and(|(pending, _)| pending.press_seq != job.press_seq)
                {
                    q.pending_followup = None;
                }
                q.pending = Some((job, stretch_vp));
                cvar.notify_one();
            } else {
                // Keep the first >=120ms open-Tab anchor in `pending` AND retain the newest
                // post-release candidate in `pending_followup` so a fuller 240ms/340ms capture
                // can upgrade a partial 140ms capture without clobbering the open-Tab anchor.
                q.pending_followup = Some((job, stretch_vp));
                cvar.notify_one();
            }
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
            q.pending_followup = None;
            q.lazy_hud = None;
        }
    }

    pub(in crate::ui) fn submit_lazy_hud_names(&self, job: LazyHudNameJob) -> bool {
        let (lock, cvar) = &*self.queue;
        let mut q = lock.lock_or_recover();
        if !q.closed
            && !q.in_flight
            && q.pending.is_none()
            && q.pending_followup.is_none()
            && q.lazy_hud.is_none()
        {
            q.lazy_hud = Some(job);
            cvar.notify_one();
            true
        } else {
            false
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
        let q = self.queue.0.lock_or_recover();
        usize::from(q.pending.is_some()) + usize::from(q.pending_followup.is_some())
    }

    #[cfg(test)]
    pub(in crate::ui) fn wait_until_idle(&self, timeout: Duration) -> bool {
        let deadline = Instant::now() + timeout;
        let (lock, cvar) = &*self.queue;
        let mut q = lock.lock_or_recover();
        while q.in_flight
            || q.pending.is_some()
            || q.pending_followup.is_some()
            || q.lazy_hud.is_some()
        {
            let Some(rem) = deadline.checked_duration_since(Instant::now()) else {
                return false;
            };
            let (next_q, res) = cvar.wait_timeout_or_recover(q, rem);
            q = next_q;
            if res.timed_out()
                && (q.in_flight
                    || q.pending.is_some()
                    || q.pending_followup.is_some()
                    || q.lazy_hud.is_some())
            {
                return false;
            }
        }
        true
    }
}
