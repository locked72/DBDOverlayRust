use super::super::*;

pub(in crate::ui) struct HexJob {
    pub(in crate::ui) revision: (u64, u64, u64),
    pub(in crate::ui) frame: Frame,
    pub(in crate::ui) vp: GameViewport,
    pub(in crate::ui) scale: i32,
    pub(in crate::ui) match_hud_recent: bool,
    pub(in crate::ui) verified_hud: bool,
    pub(in crate::ui) masked_rects: Vec<(i32, i32, i32, i32)>,
}
pub(super) type BwPreviewJob = (u64, Frame, GameViewport, Config);
pub(super) type BwPreviewResult = (u64, Option<BloodwebPreview>);

#[inline]
fn rects_intersect(a: (i32, i32, i32, i32), b: (i32, i32, i32, i32)) -> bool {
    a.0 < b.0 + b.2 && a.0 + a.2 > b.0 && a.1 < b.1 + b.3 && a.1 + a.3 > b.1
}

pub(in crate::ui) trait HexOcrBackend {
    fn reset(&mut self);
    /// Lazily initializes OCR; returns `true` when cold-starting from uninitialized state.
    fn ensure_ready(&mut self) -> bool;
    fn is_using_builtin(&self) -> bool;
    fn recognize_stage1(
        &mut self,
        roi: &Frame,
        mask_only: bool,
        on_page: &mut dyn FnMut(&[crate::vision::OcrLine]) -> bool,
    ) -> Vec<Vec<crate::vision::OcrLine>>;
    fn recognize_stage2(
        &mut self,
        crop: &Frame,
        on_page: &mut dyn FnMut(&[crate::vision::OcrLine]) -> bool,
    ) -> Vec<Vec<crate::vision::OcrLine>>;
}

#[derive(Default)]
struct LiveHexOcrBackend {
    ocr: Option<WinOcr>,
}

impl HexOcrBackend for LiveHexOcrBackend {
    fn reset(&mut self) {
        self.ocr = None;
    }

    fn ensure_ready(&mut self) -> bool {
        let cold = self.ocr.is_none();
        if cold {
            self.ocr = Some(WinOcr::new());
        }
        cold
    }

    fn is_using_builtin(&self) -> bool {
        self.ocr.as_ref().is_some_and(WinOcr::is_using_builtin)
    }

    fn recognize_stage1(
        &mut self,
        roi: &Frame,
        mask_only: bool,
        on_page: &mut dyn FnMut(&[crate::vision::OcrLine]) -> bool,
    ) -> Vec<Vec<crate::vision::OcrLine>> {
        let ocr_eng = self.ocr.get_or_insert_with(WinOcr::new);
        let ocr_t0 = crate::perf_diag::start();
        let lines = ocr_eng.recognize_positioned_until_opt(roi, false, false, mask_only, on_page);
        crate::perf_diag::record(crate::perf_diag::PerfMetric::Ocr, ocr_t0);
        lines
    }

    fn recognize_stage2(
        &mut self,
        crop: &Frame,
        on_page: &mut dyn FnMut(&[crate::vision::OcrLine]) -> bool,
    ) -> Vec<Vec<crate::vision::OcrLine>> {
        let ocr_eng = self.ocr.get_or_insert_with(WinOcr::new);
        let ocr_t1 = crate::perf_diag::start();
        let lines = ocr_eng.recognize_prepared_positioned_until(crop, false, on_page);
        crate::perf_diag::record(crate::perf_diag::PerfMetric::Ocr, ocr_t1);
        lines
    }
}

#[derive(Default, Clone, Copy, PartialEq, Eq)]
enum CrimsonRetry {
    #[default]
    None,
    Pending(Instant),
    Spent,
}

#[derive(Default)]
pub(in crate::ui) struct HexWorkerState {
    seen_ocr_reload_gen: u64,
    last_frame: Option<((u64, u64, u64), Instant)>,
    last_notice_read: Option<((u64, u64, u64), Instant)>,
    last_notice_sig: Option<u64>,
    prev_has_crimson: bool,
    crimson_pending: bool,
    crimson_retry: CrimsonRetry,
    empty_white_ocr_streak: u8,
    stale_ocr_retries: u8,
    last_revision: Option<(u64, u64, u64)>,
    prev_visible: bool,
    last_icon_rect: Option<(i32, i32, i32, i32)>,
    needs_name_since: Option<Instant>,
    last_ocr_elapsed: Duration,
}

impl HexWorkerState {
    pub(in crate::ui) fn process_job(
        &mut self,
        job: HexJob,
        detector: &HexDetector,
        backend: &mut impl HexOcrBackend,
        shared: &Arc<RwLock<SharedRuntime>>,
        egui_ctx: &egui::Context,
    ) {
        self.process_job_with_clock(job, detector, backend, shared, egui_ctx, Instant::now);
    }

    pub(in crate::ui) fn process_job_with_clock(
        &mut self,
        job: HexJob,
        detector: &HexDetector,
        backend: &mut impl HexOcrBackend,
        shared: &Arc<RwLock<SharedRuntime>>,
        egui_ctx: &egui::Context,
        mut now_fn: impl FnMut() -> Instant,
    ) {
        let HexJob {
            revision,
            frame,
            vp,
            scale,
            match_hud_recent,
            verified_hud,
            masked_rects,
        } = job;
        if self.last_frame == Some((revision, frame.captured_at))
            || now_fn().saturating_duration_since(frame.captured_at) > Duration::from_millis(500)
        {
            return;
        }
        if self.last_revision != Some(revision) {
            self.last_revision = Some(revision);
            self.prev_visible = false;
            self.prev_has_crimson = false;
            self.crimson_pending = false;
            self.crimson_retry = CrimsonRetry::None;
            self.empty_white_ocr_streak = 0;
            self.stale_ocr_retries = 0;
            self.last_notice_sig = None;
            self.last_icon_rect = None;
            self.needs_name_since = None;
            self.last_ocr_elapsed = Duration::ZERO;
        }
        let cur_reload = shared.read_or_recover().ocr_reload_gen;
        if cur_reload != self.seen_ocr_reload_gen {
            self.seen_ocr_reload_gen = cur_reload;
            backend.reset();
            self.last_notice_sig = None;
            self.last_notice_read = None;
            self.crimson_retry = CrimsonRetry::None;
            self.empty_white_ocr_streak = 0;
            self.stale_ocr_retries = 0;
            self.last_ocr_elapsed = Duration::ZERO;
        }
        self.last_frame = Some((revision, frame.captured_at));

        // Normalize stretched right-strip ROI on the EcoQoS worker thread (zero-copy when unstretched)
        // so 4K Stretched bilinear resize never stalls the 16ms engine/hotkey thread!
        let strip_w = hex_strip_width(vp.logical_w, vp.logical_h);
        let strip_lx = vp.logical_w - strip_w;
        let mut frame = vp.normalize_roi_frame(frame, strip_lx, 0, strip_w, vp.logical_h);
        if !frame.is_valid() {
            return;
        }

        // Mask ALL capture-included overlays intersecting the right strip (HexTracker, SwfParty,
        // Winstreak, Map, etc.) so our own UI never triggers false crimson/OCR storms or self-reads!
        for &rect in &masked_rects {
            crate::hex_tracker::mask_screen_rect_in_frame(&mut frame, rect);
        }
        let located = (verified_hud || match_hud_recent)
            .then(|| detector.locate(&frame, scale))
            .flatten();
        let visible = located.is_some();
        let icon_occluded = !visible
            && self
                .last_icon_rect
                .is_some_and(|ir| masked_rects.iter().any(|&mr| rects_intersect(ir, mr)));
        let current = |s: &SharedRuntime| {
            (s.match_state.epoch, s.vision_revision, s.hex_revision) == revision
                && s.cfg.pablo_hex_tracker
                && s.dbd_foreground
        };
        let signal = if visible {
            HexSignal::Present
        } else if verified_hud && !icon_occluded {
            HexSignal::AbsentWithHud
        } else {
            HexSignal::Unavailable
        };
        let notice_roi = if visible || match_hud_recent {
            Some(hex_notice_region(&frame))
        } else {
            None
        };
        let notice_profile = notice_roi
            .as_ref()
            .map_or_else(Default::default, crate::hex_tracker::hex_notice_toast_profile_ex);
        let has_toast_text = notice_profile.has_toast_text;
        let has_crimson_accent = notice_profile.has_crimson_accent;
        let has_status_toast = notice_profile.has_status_toast_geometry;

        // 1. Commit fast icon presence IMMEDIATELY before running slow multi-language WinRT OCR
        //    and read fresh local `needs_name` / `local_names` right after `observe_positioned`!
        let empty_pages: [Vec<crate::vision::OcrLine>; 0] = [];
        let cleared_toast = (notice_roi.is_some() && !has_toast_text).then_some(&empty_pages[..]);
        let streak_gap =
            Duration::from_millis(1500) + self.last_ocr_elapsed.min(Duration::from_secs(7));
        self.last_ocr_elapsed = Duration::ZERO;
        let job_state = {
            let mut s = shared.write_or_recover();
            if current(&s)
                && now_fn().saturating_duration_since(frame.captured_at) <= Duration::from_millis(1200)
            {
                if s.hex.observe_positioned_with_gap(
                    frame.captured_at,
                    signal,
                    cleared_toast,
                    streak_gap,
                ) {
                    s.overlays_dirty = true;
                    request_ui_repaint_if_visible(egui_ctx);
                }
                if !visible && !s.hex.is_locally_active() {
                    self.last_icon_rect = None;
                }
                let economy_personal_only = s.cfg.swf_economy_mode
                    && s.cfg.swf_sync_hex
                    && s.swf.has_remote_hex_scanner();
                Some((
                    s.hex.local_needs_name(),
                    s.hex.has_pending_local_icon(),
                    s.hex.local_names_slice().to_vec(),
                    economy_personal_only,
                ))
            } else {
                None
            }
        };
        // If focus dropped, match epoch bumped, or Hex Tracker was turned off in flight, stop
        // here without mutating `needs_name_since` / `prev_visible` or running wasted OCR!
        let Some((needs_name, local_pending_icon, mut known_local_names, economy_personal_only)) =
            job_state
        else {
            return;
        };
        if let Some(icon_rect) = located {
            self.last_icon_rect = Some(icon_rect);
        }
        let rising_edge = visible && !self.prev_visible;
        if !visible {
            self.prev_visible = false;
        }

        // Bound aggressive unnamed-Hex polling to an 8s burst window from activation so a missed
        // 3s reveal toast never spins into a 5-15 minute 1-4 Hz Stage 1 + Stage 2 OCR storm!
        let needs_name_burst = if needs_name {
            let since = *self.needs_name_since.get_or_insert(frame.captured_at);
            frame.captured_at.saturating_duration_since(since) <= Duration::from_secs(8)
        } else {
            self.needs_name_since = None;
            false
        };
        if has_crimson_accent && !self.prev_has_crimson {
            // Keep rising-edge priority latched until OCR actually runs (never lose it on a
            // <250ms throttled frame right after a `+1250` gen / `+1000` totem white toast!).
            self.crimson_pending = true;
            self.crimson_retry = CrimsonRetry::None;
        } else if !has_crimson_accent {
            self.crimson_pending = false;
            if !has_status_toast {
                self.crimson_retry = CrimsonRetry::None;
            }
        }
        self.prev_has_crimson = has_crimson_accent;
        if !has_toast_text || needs_name_burst || has_crimson_accent || has_status_toast {
            self.empty_white_ocr_streak = 0;
        }
        let notice_sig = if has_toast_text {
            notice_roi.as_ref().map(crate::hex_tracker::hex_notice_signature)
        } else {
            self.last_notice_sig = None;
            self.crimson_retry = CrimsonRetry::None;
            self.stale_ocr_retries = 0;
            None
        };
        let toast_changed = notice_sig.is_none_or(|sig| self.last_notice_sig != Some(sig));
        let crimson_retry_ready = (has_crimson_accent || has_status_toast)
            && !toast_changed
            && matches!(self.crimson_retry, CrimsonRetry::Pending(due) if frame.captured_at >= due);
        // Fast 240-250ms OCR during initial 8s unnamed burst or rising crimson status accents;
        // back-to-back changed crimson toasts re-check at 500ms; changed white/gold status toasts
        // check at 650ms; one bounded delayed retry on an unresolved crimson toast fires at ~850ms;
        // pure-white score/Tome popups back off cleanly (1600 -> 2600 -> 3500ms) with mask_only!
        let using_builtin_hint = backend.is_using_builtin();
        let throttle_ms = if needs_name_burst || local_pending_icon {
            240
        } else if self.crimson_pending {
            250
        } else if has_crimson_accent && toast_changed {
            500
        } else if has_status_toast && toast_changed {
            650
        } else if crimson_retry_ready {
            800
        } else if has_crimson_accent {
            1500
        } else if using_builtin_hint {
            match self.empty_white_ocr_streak {
                0 => 4000,
                1 => 6500,
                _ => 10_000,
            }
        } else {
            match self.empty_white_ocr_streak {
                0 => 1600,
                1 => 2600,
                _ => 3500,
            }
        };
        let throttle_ok = self.last_notice_read.is_none_or(|(previous_revision, at)| {
            revision != previous_revision
                || frame.captured_at.saturating_duration_since(at)
                    >= Duration::from_millis(throttle_ms)
        });
        let slow_name_fallback_ok = visible
            && needs_name_burst
            && self.last_notice_read.is_none_or(|(previous_revision, at)| {
                revision != previous_revision
                    || frame.captured_at.saturating_duration_since(at) >= Duration::from_millis(1200)
            });
        // Gate steady-state OCR on `has_toast_text` AND frame-diff signature (preventing
        // continuous OCR storms on unchanged map geometry or static `(M1)` prompts!).
        // In SWF Economy Mode with an active remote scanner, skip single-row pure-white BP toasts
        // completely (0% idle OCR) while still running OCR on local Cursed icon rising edges,
        // unnamed local Hex bursts, crimson status headers, and changed white/gold status toasts!
        let eco_hex_trigger = rising_edge
            || needs_name_burst
            || local_pending_icon
            || has_crimson_accent
            || self.crimson_pending
            || has_status_toast;
        let should_ocr = rising_edge
            || (has_toast_text
                && (visible || match_hud_recent)
                && (!economy_personal_only || eco_hex_trigger)
                && throttle_ok
                && (needs_name_burst
                    || self.crimson_pending
                    || crimson_retry_ready
                    || toast_changed))
            || slow_name_fallback_ok;
        if !should_ocr {
            return;
        }
        let Some(ref roi) = notice_roi else {
            return;
        };
        // Lazy `WinOcr::new()`: if cold-start initialization itself took >1800ms, skip OCR on this
        // already-stale frame and leave `crimson_pending`/`last_notice_sig` intact so the very next
        // fresh frame runs warm OCR immediately without dropping the 1st Hex toast!
        let ocr_started_at = now_fn();
        let cold_start = backend.ensure_ready();
        if cold_start
            && (now_fn().saturating_duration_since(frame.captured_at) > Duration::from_millis(1800)
                || !current(&shared.read_or_recover()))
        {
            self.last_ocr_elapsed = now_fn().saturating_duration_since(ocr_started_at);
            return;
        }
        let using_builtin = backend.is_using_builtin();
        // Built-in RTen PaddleOCR on EcoQoS takes ~2.5-5.0s under heavy 3D game load (vs ~60ms
        // for native WinRT OCR); widen staleness budgets for Built-in while keeping WinRT tight!
        let stage1_max_age = Duration::from_millis(if using_builtin { 7500 } else { 2400 });
        let stage2_start_max_age = Duration::from_millis(if using_builtin { 5500 } else { 2000 });
        let stage2_crop_max_age = Duration::from_millis(if using_builtin { 6800 } else { 2300 });
        // Keep Pass 2 (raw BGRA) + Built-in supplement active on crimson status accents, white/gold
        // status toasts, icon rising edge, and the 8s initial unnamed burst; use `mask_only` on
        // low-priority single-row white score/Tome popups once named or past 8s.
        let mask_only = !needs_name_burst
            && !local_pending_icon
            && !rising_edge
            && !has_crimson_accent
            && !has_status_toast;
        let lines = backend.recognize_stage1(roi, mask_only, &mut |page| {
            crate::hex_tracker::HexTracker::page_resolves_new_hex_name(
                signal,
                page,
                &known_local_names,
            )
        });
        let (in_scope, mut applied, committed, hex_has_local_names) = {
            let mut s = shared.write_or_recover();
            if !current(&s) {
                (false, false, false, false)
            } else if now_fn().saturating_duration_since(frame.captured_at) <= stage1_max_age {
                let app = s.hex.apply_ocr_lines(signal, &lines);
                if app {
                    s.overlays_dirty = true;
                }
                known_local_names = s.hex.local_names_slice().to_vec();
                (true, app, true, s.hex.has_local_names())
            } else {
                (true, false, false, s.hex.has_local_names())
            }
        };
        if !in_scope {
            self.last_ocr_elapsed = now_fn().saturating_duration_since(ocr_started_at);
            return;
        }
        // Compute unresolved status headers BEFORE checking Stage 2's deadline so slow Stage 1 OCR
        // that resolves Toast 1 and skips Stage 2 still preserves the bounded retry for Toast 2!
        let has_unresolved_headers =
            committed && crate::hex_tracker::has_unresolved_hex_status_header(&lines);
        let mut unresolved_stage2_remained = false;
        // Stage 2 bright-background fallback (Rotten Fields hay, sunlit grass, Ormond snow):
        // Checks unresolved status-header bands EVEN when Stage 1 resolved another stacked toast
        // (`hex_toast_fallback_crops_for_engine` returns 0 crops when all headers resolved!).
        if committed && now_fn().saturating_duration_since(frame.captured_at) <= stage2_start_max_age
        {
            let still_needs = !applied
                && (needs_name_burst
                    || local_pending_icon
                    || (has_crimson_accent
                        && (self.crimson_pending || crimson_retry_ready || toast_changed))
                    || (has_status_toast && toast_changed)
                    || (rising_edge && visible && !hex_has_local_names));
            let crops = crate::hex_tracker::hex_toast_fallback_crops_for_engine(
                roi,
                &lines,
                still_needs,
                using_builtin,
            );
            for crop in crops {
                if now_fn().saturating_duration_since(frame.captured_at) > stage2_crop_max_age {
                    unresolved_stage2_remained = true;
                    break;
                }
                let crop_lines = backend.recognize_stage2(&crop, &mut |page| {
                    crate::hex_tracker::HexTracker::page_resolves_new_hex_name(
                        signal,
                        page,
                        &known_local_names,
                    )
                });
                let (in_scope, crop_applied) = {
                    let mut s = shared.write_or_recover();
                    if current(&s) {
                        let merged = s.hex.merge_fallback_ocr_lines(signal, &crop_lines);
                        if merged {
                            s.overlays_dirty = true;
                            known_local_names = s.hex.local_names_slice().to_vec();
                            applied = true;
                        }
                        (true, merged)
                    } else {
                        (false, false)
                    }
                };
                if !crop_applied {
                    unresolved_stage2_remained = true;
                }
                if !in_scope {
                    self.last_ocr_elapsed = now_fn().saturating_duration_since(ocr_started_at);
                    if applied {
                        self.empty_white_ocr_streak = 0;
                        request_ui_repaint_if_visible(egui_ctx);
                    }
                    return;
                }
            }
        } else if has_unresolved_headers {
            unresolved_stage2_remained = true;
        }
        self.last_ocr_elapsed = now_fn().saturating_duration_since(ocr_started_at);
        // Always stamp `last_notice_read` after warm OCR so slow CPUs respect throttle instead of
        // spinning at 0ms, while allowing 1 fresh retry if a brief spike pushed OCR past 2400ms.
        let was_crimson_pending = self.crimson_pending;
        self.prev_visible = visible;
        self.last_notice_read = Some((revision, frame.captured_at));
        if committed || self.stale_ocr_retries >= 1 {
            self.crimson_pending = false;
            self.last_notice_sig = notice_sig;
            self.stale_ocr_retries = 0;
            if !committed && crimson_retry_ready {
                self.crimson_retry = CrimsonRetry::Spent;
            }
        } else {
            self.stale_ocr_retries = self.stale_ocr_retries.saturating_add(1);
        }
        if applied {
            self.empty_white_ocr_streak = 0;
            request_ui_repaint_if_visible(egui_ctx);
        }
        if applied && !unresolved_stage2_remained {
            self.crimson_retry = CrimsonRetry::None;
        } else if committed {
            if has_crimson_accent || (has_status_toast && has_unresolved_headers) {
                if crimson_retry_ready {
                    self.crimson_retry = CrimsonRetry::Spent;
                } else if was_crimson_pending
                    || toast_changed
                    || self.crimson_retry == CrimsonRetry::None
                {
                    // Permit ONE bounded delayed retry (~850ms) after an unresolved crimson toast
                    // OR an unresolved white/gold Hex status header (including stacked EXPOSED
                    // whose Stage 2 was skipped by slow Stage 1 OCR) in case its muted silver
                    // subtitle finishes fading in on a subsequent frame.
                    self.crimson_retry =
                        CrimsonRetry::Pending(frame.captured_at + Duration::from_millis(850));
                }
            } else {
                self.crimson_retry = CrimsonRetry::None;
            }
            if !applied && mask_only {
                self.empty_white_ocr_streak = self.empty_white_ocr_streak.saturating_add(1);
            }
        }
    }
}

pub(super) fn spawn_hex_worker(
    shared: Arc<RwLock<SharedRuntime>>,
    egui_ctx: egui::Context,
) -> (std::sync::mpsc::SyncSender<HexJob>, Arc<AtomicBool>) {
    let (hex_tx, hex_rx) = std::sync::mpsc::sync_channel::<HexJob>(1);
    let hex_busy = Arc::new(AtomicBool::new(false));
    let hex_busy_bg = Arc::clone(&hex_busy);
    std::thread::spawn(move || {
        crate::set_background_thread_priority(true);
        struct BusyGuard<'a>(&'a AtomicBool);
        impl Drop for BusyGuard<'_> {
            fn drop(&mut self) {
                self.0.store(false, Ordering::Release);
            }
        }
        let detector = HexDetector::new();
        let mut backend = LiveHexOcrBackend::default();
        let mut state = HexWorkerState::default();
        for job in hex_rx {
            hex_busy_bg.store(true, Ordering::Release);
            let _guard = BusyGuard(&hex_busy_bg);
            state.process_job(job, &detector, &mut backend, &shared, &egui_ctx);
        }
    });
    (hex_tx, hex_busy)
}

pub(super) fn spawn_bw_preview_worker(
    bw_detector: Arc<BloodwebDetector>,
    bw_catalog: Arc<IconCatalog>,
) -> (
    std::sync::mpsc::SyncSender<BwPreviewJob>,
    std::sync::mpsc::Receiver<BwPreviewResult>,
) {
    // One scan in flight. The input/timer loop can still process F9 while vision is busy.
    let (preview_tx, jobs) = std::sync::mpsc::sync_channel::<BwPreviewJob>(1);
    let (results, preview_rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        crate::set_background_thread_priority(true);
        let mut cached_gen = u64::MAX;
        let mut center_hint: Option<(i32, i32, i32)> = None;
        let mut center_layout: Option<crate::bloodweb::WebLayout> = None;
        while let Ok((generation, raw_frame, vp, cfg)) = jobs.recv() {
            if generation != cached_gen {
                cached_gen = generation;
                center_hint = None;
                center_layout = None;
            }
            let frame = vp.normalize_full_frame(raw_frame);
            if !frame.is_valid() {
                if results.send((generation, None)).is_err() {
                    break;
                }
                continue;
            }
            let (mut scan, lay) = bw_detector.scan_with_layout_hint(
                &frame,
                &bw_catalog,
                &cfg.bw_role,
                &cfg.bw_character,
                center_hint,
                center_layout,
                cfg.ui_scale_pct,
            );
            center_hint = scan.center;
            if lay.is_some() {
                center_layout = lay;
            }
            let preview = scan.center.map(|_| {
                set_preview_route(&mut scan, &cfg);
                let projected = project_scan_to_viewport(&scan, vp);
                Arc::new((
                    vp.phys.x,
                    vp.phys.y,
                    vp.phys.width,
                    vp.phys.height,
                    projected,
                ))
            });
            if results.send((generation, preview)).is_err() {
                break;
            }
        }
    });
    (preview_tx, preview_rx)
}
