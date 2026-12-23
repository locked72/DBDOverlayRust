use super::super::*;

pub(super) type HexJob = (
    (u64, u64, u64),
    Frame,
    i32,
    bool,
    bool,
    bool,
    Option<(i32, i32, i32, i32)>,
);
pub(super) type BwPreviewJob = (u64, Frame, GameViewport, Config);
pub(super) type BwPreviewResult = (u64, Option<BloodwebPreview>);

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
        // Initialize WinRT OCR lazily on the first Hex toast notice so users without Hex Tracker
        // (or before any Hex appears) pay 0 MB RAM and 0 ms startup cost.
        let mut ocr: Option<WinOcr> = None;
        let mut seen_ocr_reload_gen: u64 = 0;
        let mut last_frame = None;
        let mut last_notice_read: Option<((u64, u64, u64), Instant)> = None;
        let mut last_notice_sig: Option<u64> = None;
        let mut prev_has_crimson = false;
        let mut crimson_pending = false;
        let mut empty_white_ocr_streak: u8 = 0;
        let mut last_revision = None;
        let mut prev_visible = false;
        for (revision, mut frame, scale, match_hud_recent, verified_hud, needs_name, own_hex_rect) in hex_rx {
            hex_busy_bg.store(true, Ordering::Release);
            let _guard = BusyGuard(&hex_busy_bg);
            if last_frame == Some((revision, frame.captured_at))
                || frame.captured_at.elapsed() > Duration::from_millis(500)
            {
                continue;
            }
            if last_revision != Some(revision) {
                last_revision = Some(revision);
                prev_visible = false;
                prev_has_crimson = false;
                crimson_pending = false;
                empty_white_ocr_streak = 0;
                last_notice_sig = None;
            }
            let cur_reload = shared.read_or_recover().ocr_reload_gen;
            if cur_reload != seen_ocr_reload_gen {
                seen_ocr_reload_gen = cur_reload;
                ocr = None;
                last_notice_sig = None;
                last_notice_read = None;
                empty_white_ocr_streak = 0;
            }
            last_frame = Some((revision, frame.captured_at));
            // Mask out our own visible `HexTracker` overlay (OBS-visible mode) so we never self-read
            // our own rendered Hex list or trigger false toast signatures on our own UI!
            if let Some(rect) = own_hex_rect {
                crate::hex_tracker::mask_screen_rect_in_frame(&mut frame, rect);
            }
            let visible = (verified_hud || match_hud_recent) && detector.visible(&frame, scale);
            let rising_edge = visible && !prev_visible;
            prev_visible = visible;
            let current = |s: &SharedRuntime| {
                (s.match_state.epoch, s.vision_revision, s.hex_revision) == revision
                    && s.cfg.pablo_hex_tracker
                    && s.dbd_foreground
            };
            let signal = if visible {
                HexSignal::Present
            } else if verified_hud {
                HexSignal::AbsentWithHud
            } else {
                HexSignal::Unavailable
            };
            let notice_roi = if rising_edge || visible || match_hud_recent {
                Some(hex_notice_region(&frame))
            } else {
                None
            };
            let (has_toast_text, has_crimson_accent) = notice_roi
                .as_ref()
                .map_or((false, false), crate::hex_tracker::hex_notice_toast_profile);
            // 1. Commit fast icon presence IMMEDIATELY before running slow multi-language WinRT OCR
            //    so >850ms OCR latency on `rising_edge` can NEVER break `present_streak`!
            //    When `notice_roi` has no toast text (`!has_toast_text`), pass `Some(&[])` so a
            //    previously toast-revealed Hex clears `last_notice` and starts its 8s cleanse grace!
            let empty_pages: [Vec<crate::vision::OcrLine>; 0] = [];
            let cleared_toast = (notice_roi.is_some() && !has_toast_text).then_some(&empty_pages[..]);
            {
                let mut s = shared.write_or_recover();
                if current(&s)
                    && frame.captured_at.elapsed() <= Duration::from_millis(1200)
                    && s.hex.observe_positioned(frame.captured_at, signal, cleared_toast)
                {
                    s.overlays_dirty = true;
                    drop(s);
                    request_ui_repaint_if_visible(&egui_ctx);
                }
            }
            if has_crimson_accent && !prev_has_crimson {
                // Keep rising-edge priority latched until OCR actually runs (never lose it on a
                // <250ms throttled frame right after a `+1250` gen / `+1000` totem white toast!).
                crimson_pending = true;
            } else if !has_crimson_accent {
                crimson_pending = false;
            }
            prev_has_crimson = has_crimson_accent;
            if !has_toast_text || visible || needs_name || has_crimson_accent {
                empty_white_ocr_streak = 0;
            }
            // When Cursed icon is active/unnamed or a crimson toast accent just appeared, run fast 240-420ms OCR.
            // Steady crimson accents re-check every 1500ms; persistent pure-white prompts (such as
            // `(M1) KILLER'S POWER` in the top-right corner with moving 3D foliage behind them)
            // back off smoothly (1600 -> 2600 -> 3500ms) while crimson Hex toasts immediately fire at 250ms!
            let throttle_ms = if needs_name {
                240
            } else if crimson_pending {
                250
            } else if visible {
                420
            } else if has_crimson_accent {
                1500
            } else {
                match empty_white_ocr_streak {
                    0 => 1600,
                    1 => 2600,
                    _ => 3500,
                }
            };
            let notice_sig = if has_toast_text {
                notice_roi.as_ref().map(crate::hex_tracker::hex_notice_signature)
            } else {
                last_notice_sig = None;
                None
            };
            let toast_changed = notice_sig.is_none_or(|sig| last_notice_sig != Some(sig));
            let throttle_ok = last_notice_read.is_none_or(|(previous_revision, at)| {
                revision != previous_revision
                    || frame.captured_at.saturating_duration_since(at) >= Duration::from_millis(throttle_ms)
            });
            let slow_name_fallback_ok = visible
                && needs_name
                && last_notice_read.is_none_or(|(previous_revision, at)| {
                    revision != previous_revision
                        || frame.captured_at.saturating_duration_since(at) >= Duration::from_millis(1200)
                });
            // Gate steady-state OCR on `has_toast_text` AND frame-diff signature once name is known
            // (eliminating continuous all-language WinRT OCR spam on unchanged map geometry!).
            let should_ocr = rising_edge
                || (has_toast_text
                    && (visible || match_hud_recent)
                    && throttle_ok
                    && (needs_name || crimson_pending || toast_changed))
                || slow_name_fallback_ok;
            if should_ocr {
                if let Some(ref roi) = notice_roi {
                    crimson_pending = false;
                    last_notice_read = Some((revision, frame.captured_at));
                    last_notice_sig = notice_sig;
                    // `ru_en = false` enables ALL installed Windows OCR languages (RU & EN checked first
                    // with immediate early-exit once a Hex name resolves, falling back to DE/FR/ES/JA/KO/ZH/TH!).
                    let ocr_eng = ocr.get_or_insert_with(WinOcr::new);
                    // Keep Pass 2 (raw BGRA) active whenever `has_crimson_accent` is true so bright
                    // maps (Ormond/Eyrie/Dead Sands) never drop a crimson Hex toast if Pass 1 mask is empty!
                    let mask_only = !visible && !needs_name && !has_crimson_accent;
                    let ocr_t0 = crate::perf_diag::start();
                    let lines = ocr_eng.recognize_positioned_until_opt(
                        roi,
                        false,
                        false,
                        mask_only,
                        |page| crate::hex_tracker::HexTracker::page_resolves_hex_name(signal, page),
                    );
                    crate::perf_diag::record(crate::perf_diag::PerfMetric::Ocr, ocr_t0);
                    let (mut applied, hex_has_names) = {
                        let mut s = shared.write_or_recover();
                        let app = if current(&s) && frame.captured_at.elapsed() <= Duration::from_millis(2400) {
                            s.hex.apply_ocr_lines(signal, &lines)
                        } else {
                            false
                        };
                        (app, s.hex.has_names())
                    };
                    // Stage 2 bright-background fallback (Rotten Fields hay, sunlit grass, Ormond snow):
                    // ONLY runs if Stage 1 did not add a Hex name AND either an unresolved status header
                    // was seen or the Cursed icon is visible while still unnamed!
                    if !applied && frame.captured_at.elapsed() <= Duration::from_millis(2000) {
                        let still_needs = needs_name || (visible && !hex_has_names);
                        let crops = crate::hex_tracker::hex_toast_fallback_crops_for_engine(
                            roi,
                            &lines,
                            still_needs,
                            ocr_eng.is_using_builtin(),
                        );
                        for crop in crops {
                            if frame.captured_at.elapsed() > Duration::from_millis(2300) {
                                break;
                            }
                            let ocr_t1 = crate::perf_diag::start();
                            let crop_lines = ocr_eng.recognize_prepared_positioned_until(&crop, false, |page| {
                                crate::hex_tracker::HexTracker::page_resolves_hex_name(signal, page)
                            });
                            crate::perf_diag::record(crate::perf_diag::PerfMetric::Ocr, ocr_t1);
                            let mut s = shared.write_or_recover();
                            if current(&s) && s.hex.merge_fallback_ocr_lines(signal, &crop_lines) {
                                applied = true;
                                break;
                            }
                        }
                    }
                    if applied {
                        empty_white_ocr_streak = 0;
                        {
                            let mut s = shared.write_or_recover();
                            s.overlays_dirty = true;
                        }
                        request_ui_repaint_if_visible(&egui_ctx);
                    } else if mask_only {
                        empty_white_ocr_streak = empty_white_ocr_streak.saturating_add(1);
                    }
                }
            }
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
