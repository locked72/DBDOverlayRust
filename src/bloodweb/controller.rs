use super::*;

#[derive(Debug, Clone)]
pub struct BloodwebStatus {
    pub running: bool,
    pub paused: bool,
    pub status_text: String,
    pub nodes_bought: u32,
    pub webs_completed: u32,
    pub last_detected_nodes: usize,
    pub last_available_nodes: usize,
    pub last_preview: Option<BloodwebPreview>,
}

impl Default for BloodwebStatus {
    fn default() -> Self {
        Self {
            running: false,
            paused: false,
            status_text: "Готов — откройте паутину крови в DBD".into(),
            nodes_bought: 0,
            webs_completed: 0,
            last_detected_nodes: 0,
            last_available_nodes: 0,
            last_preview: None,
        }
    }
}

pub struct BloodwebController {
    pub(super) closing: bool,
    pub(super) stop_flag: Arc<AtomicBool>,
    pub status: Arc<Mutex<BloodwebStatus>>,
    pub(super) worker: Option<std::thread::JoinHandle<()>>,
}

impl BloodwebController {
    pub fn new() -> Self {
        Self {
            closing: false,
            stop_flag: Arc::new(AtomicBool::new(false)),
            status: Arc::new(Mutex::new(BloodwebStatus::default())),
            worker: None,
        }
    }

    pub fn is_running(&self) -> bool {
        self.status.lock().map(|s| s.running).unwrap_or(false)
    }

    pub fn stop(&mut self, reason: &str) {
        self.stop_flag.store(true, Ordering::SeqCst);
        if let Ok(mut s) = self.status.lock() {
            s.running = false;
            s.paused = false;
            s.status_text = reason.to_string();
        }
    }

    pub fn shutdown(&mut self) {
        self.closing = true;
        self.stop("Завершение работы");
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
    }

    pub fn start(
        &mut self,
        cfg_provider: Arc<dyn Fn() -> Config + Send + Sync>,
        catalog: Arc<IconCatalog>,
        detector: Arc<BloodwebDetector>,
    ) {
        if self.closing || self.is_running() {
            return;
        }
        // Each run owns its cancellation flag and status while the previous run winds down.
        let previous = self.worker.take();
        self.stop_flag = Arc::new(AtomicBool::new(false));
        self.status = Arc::new(Mutex::new(BloodwebStatus::default()));
        let stop = self.stop_flag.clone();
        let status = self.status.clone();

        if let Ok(mut s) = status.lock() {
            s.running = true;
            s.paused = false;
            s.nodes_bought = 0;
            s.webs_completed = 0;
            s.status_text = "Запуск Авто Бладвеба...".into();
        }

        self.worker = Some(std::thread::spawn(move || {
            // Scoped 1ms Windows multimedia timer precision so sleep chunks aren't inflated by 15.6ms!
            #[link(name = "winmm")]
            extern "system" {
                fn timeBeginPeriod(u_period: u32) -> u32;
                fn timeEndPeriod(u_period: u32) -> u32;
            }
            struct HighResTimerGuard(bool);
            impl Drop for HighResTimerGuard {
                fn drop(&mut self) {
                    if self.0 {
                        unsafe {
                            let _ = timeEndPeriod(1);
                        }
                    }
                }
            }
            let _hi_res_timer = HighResTimerGuard(unsafe { timeBeginPeriod(1) == 0 });

            if let Some(previous) = previous {
                let _ = previous.join();
            }
            if stop.load(Ordering::Acquire) {
                return;
            }
            // Deadline-based sleep under 1ms timer resolution for exact low-latency polling.
            let sleep_stop = |ms: u64, stop: &Arc<AtomicBool>| -> bool {
                let deadline = Instant::now() + Duration::from_millis(ms);
                loop {
                    if stop.load(Ordering::Relaxed) {
                        return true;
                    }
                    let Some(rem) = deadline.checked_duration_since(Instant::now()) else {
                        break;
                    };
                    if rem.is_zero() {
                        break;
                    }
                    std::thread::sleep(rem.min(Duration::from_millis(8)));
                }
                stop.load(Ordering::Relaxed)
            };

            let already_focused = is_dbd_foreground();
            if !already_focused {
                let _ = focus_dbd_window();
            }
            let init_cfg = cfg_provider();
            let mut capturer = ScreenCapturer::new();
            let mut mouse = PhysicalMouse::new();
            let startup_ms = if already_focused { 80u64 } else { 220u64 };
            let startup_deadline = Instant::now() + Duration::from_millis(startup_ms);
            if let Ok(mut s) = status.lock() {
                s.status_text = "Готовлю скан паутины (F9 = СТОП)...".into();
            }
            // Warm icon catalog features during the tiny focus-settle window so scan #1 has zero cold-load stall!
            let _ = catalog.prepare_features(&init_cfg.bw_role, &init_cfg.bw_character);
            if let Some(rem) = startup_deadline.checked_duration_since(Instant::now()) {
                if !rem.is_zero() && sleep_stop(rem.as_millis() as u64, &stop) {
                    if let Ok(mut s) = status.lock() {
                        s.running = false;
                        s.status_text = "Остановлено".into();
                    }
                    return;
                }
            }
            if stop.load(Ordering::Relaxed) {
                if let Ok(mut s) = status.lock() {
                    s.running = false;
                    s.status_text = "Остановлено".into();
                }
                return;
            }

            let mut win_ocr: Option<WinOcr> = None;
            let mut center_hint: Option<(i32, i32, i32)> = None;
            let mut center_layout: Option<WebLayout> = None;
            let mut cached_level: Option<BwScanSummary> = None;
            let mut blacklisted: HashSet<(i32, i32)> = HashSet::new();
            let mut watchdog = BwLoopWatchdog::default();
            let mut confirm_stall = 0u32;
            let mut preferred_retry_node: Option<(i32, i32)> = None;
            let mut prestige_retries = 0u32;
            let mut consecutive_failed_passes = 0u32;
            let mut consecutive_input_errors = 0u32;
            let mut center_confirm_misses = 0u32;
            let mut center_autobuy_unavailable = false;
            let mut center_autobuy_permanently_unavailable = false;
            let mut center_unavail_levels = 0u32;
            let mut prev_had_nodes = false;
            let mut web_had_purchases = false;
            let mut pending_final_purchase = false;
            let mut pending_prestige_complete = false;
            let mut prestige_clicked_at: Option<Instant> = None;
            let mut last_reward_ocr_at = Instant::now() - Duration::from_secs(5);
            let mut miss_center_frames = 0u32;
            let mut last_char_key = String::new();

            #[derive(Clone, Copy, PartialEq, Eq)]
            enum ParkOutcome {
                Ok,
                FocusLost,
                Stopped,
            }

            'run: while !stop.load(Ordering::Relaxed) {
                let cfg = cfg_provider();
                let cur_char_key = cfg.char_key();
                if last_char_key != cur_char_key {
                    last_char_key = cur_char_key;
                    blacklisted.clear();
                    center_autobuy_unavailable = false;
                    center_autobuy_permanently_unavailable = false;
                    center_unavail_levels = 0;
                    web_had_purchases = false;
                    pending_final_purchase = false;
                    pending_prestige_complete = false;
                    prestige_clicked_at = None;
                    prev_had_nodes = false;
                    center_hint = None;
                    center_layout = None;
                    cached_level = None;
                    confirm_stall = 0;
                    preferred_retry_node = None;
                    prestige_retries = 0;
                    consecutive_failed_passes = 0;
                    center_confirm_misses = 0;
                    watchdog.reset_all();
                }

                if !is_dbd_foreground() {
                    let _ = mouse.release();
                    if let Ok(mut s) = status.lock() {
                        s.status_text = "Пауза: окно Dead by Daylight не в фокусе".into();
                    }
                    if sleep_stop(250, &stop) {
                        break;
                    }
                    continue;
                }

                let wr = match find_dbd_window() {
                    Some(w) => w,
                    None => {
                        if let Ok(mut s) = status.lock() {
                            s.status_text = "Окно Dead by Daylight не найдено".into();
                        }
                        if sleep_stop(400, &stop) {
                            break;
                        }
                        continue;
                    }
                };
                capturer.set_game_client(Some(wr));
                let dpi = wr.dpi();
                let same_game_window = || is_dbd_foreground()
                    && find_dbd_window().is_some_and(|current| current == wr && current.dpi() == dpi);
                let rest = bloodweb_cursor_rest(wr);
                let park_cursor = |mouse: &mut PhysicalMouse| -> ParkOutcome {
                    if stop.load(Ordering::Relaxed) {
                        return ParkOutcome::Stopped;
                    }
                    if !same_game_window() {
                        let _ = mouse.release();
                        return ParkOutcome::FocusLost;
                    }
                    match mouse.move_to(rest.0, rest.1) {
                        Ok(()) => ParkOutcome::Ok,
                        Err(error) => {
                            if let Ok(mut s) = status.lock() {
                                s.status_text = format!("Остановлено: {error}");
                            }
                            ParkOutcome::Stopped
                        }
                    }
                };

                // Clear any tooltip already open when started or resumed (6px DPI rounding tolerance!).
                if !near_cursor(PhysicalMouse::position(), rest, 6) {
                    match park_cursor(&mut mouse) {
                        ParkOutcome::Ok => {
                            if sleep_stop(60, &stop) {
                                break;
                            }
                        }
                        ParkOutcome::FocusLost => continue,
                        ParkOutcome::Stopped => break,
                    }
                }

                let mut frame = capturer.capture_rect_fresh(wr.x, wr.y, wr.width, wr.height);
                if !frame.is_valid() || frame.captured_at.elapsed() > Duration::from_millis(450) {
                    watchdog.capture_stalls += 1;
                    if watchdog.capture_stalls >= 24 {
                        if let Ok(mut s) = status.lock() {
                            s.status_text = "Остановлено: захват окна игры не возвращает кадры".into();
                        }
                        break;
                    }
                    if sleep_stop(100, &stop) {
                        break;
                    }
                    continue;
                }
                watchdog.on_valid_frame();

                // Fast path (< 1 ms): on a locked-in level, refresh node ring states, prune Entity removals,
                // and unconditionally re-match any Locked -> Available node at full brightness!
                // On a brand-new level (`!prev_had_nodes`), scan geometry ONLY first so fade-in settle doesn't
                // waste full icon-matching passes before running ONE exact icon match on the settled frame!
                let allow_fast_cache = prev_had_nodes
                    && preferred_retry_node.is_none()
                    && consecutive_failed_passes == 0;
                let mut used_fast_cache = false;
                let mut scan_icons_matched = true;
                let mut scan = if allow_fast_cache {
                    if let Some(ref cached) = cached_level {
                        if let Some(fast) = detector.refresh_cached_web_states_with_rematch(
                            &frame,
                            cached,
                            center_layout,
                            cfg.ui_scale_pct,
                            Some((&catalog, &cfg.bw_role, &cfg.bw_character)),
                        ) {
                            used_fast_cache = true;
                            fast
                        } else {
                            cached_level = None;
                            let (full, lay) = detector.scan_with_layout_hint(
                                &frame, &catalog, &cfg.bw_role, &cfg.bw_character,
                                center_hint, center_layout, cfg.ui_scale_pct,
                            );
                            if lay.is_some() {
                                center_layout = lay;
                            }
                            full
                        }
                    } else {
                        let (full, lay) = detector.scan_with_layout_hint(
                            &frame, &catalog, &cfg.bw_role, &cfg.bw_character,
                            center_hint, center_layout, cfg.ui_scale_pct,
                        );
                        if lay.is_some() {
                            center_layout = lay;
                        }
                        full
                    }
                } else {
                    let want_icons_now = prev_had_nodes;
                    scan_icons_matched = want_icons_now;
                    let (full, lay) = detector.scan_with_layout_hint_ex(
                        &frame, &catalog, &cfg.bw_role, &cfg.bw_character,
                        center_hint, center_layout, cfg.ui_scale_pct, want_icons_now,
                    );
                    if lay.is_some() {
                        center_layout = lay;
                    }
                    full
                };
                if used_fast_cache {
                    cached_level = Some(scan.clone());
                }
                let mut avail_cnt = scan.nodes.iter().filter(|n| n.state == BwNodeState::Available).count();
                let mut purch_cnt = scan.nodes.iter().filter(|n| n.state == BwNodeState::Purchased).count();
                if let Ok(mut s) = status.lock() {
                    s.last_detected_nodes = scan.nodes.len();
                    s.last_available_nodes = avail_cnt;
                }

                let mut just_settled = false;
                if let Some(c) = scan.center {
                    miss_center_frames = 0;
                    let is_prestige = scan.nodes.first().map(|n| n.state) == Some(BwNodeState::Prestige);
                    watchdog.on_center_seen(is_prestige, avail_cnt);
                    if !is_prestige && avail_cnt == 0 {
                        cached_level = None;
                        watchdog.no_avail_stalls += 1;
                        let limit = if pending_prestige_complete { 40 } else { 28 };
                        if let Ok(mut s) = status.lock() {
                            s.last_preview = Some(Arc::new((wr.x, wr.y, wr.width, wr.height, scan)));
                            s.status_text = if watchdog.no_avail_stalls >= limit {
                                "Остановлено: нет подтверждённых доступных узлов".into()
                            } else {
                                "Жду подтверждённые доступные узлы".into()
                            };
                        }
                        if watchdog.no_avail_stalls >= limit || sleep_stop(220, &stop) {
                            break;
                        }
                        continue;
                    }
                    if !is_prestige {
                        center_hint = Some(c);
                        prestige_retries = 0;
                        if pending_prestige_complete {
                            pending_prestige_complete = false;
                            web_had_purchases = false;
                            cached_level = None;
                            center_autobuy_permanently_unavailable = false;
                            center_unavail_levels = 0;
                            if let Ok(mut s) = status.lock() {
                                s.webs_completed += 1;
                                if cfg.bw_stop_after_levels > 0 && s.webs_completed >= cfg.bw_stop_after_levels as u32 {
                                    s.running = false;
                                    s.status_text = format!("Готово! Пройдено уровней: {}", s.webs_completed);
                                    break;
                                }
                            }
                        } else if (web_had_purchases || pending_final_purchase) && purch_cnt == 0 {
                            // Fast level-up transition where new web center appeared without >=2 missing frames!
                            web_had_purchases = false;
                            prev_had_nodes = false;
                            cached_level = None;
                            if let Ok(mut s) = status.lock() {
                                s.nodes_bought += u32::from(pending_final_purchase);
                                s.webs_completed += 1;
                                if cfg.bw_stop_after_levels > 0 && s.webs_completed >= cfg.bw_stop_after_levels as u32 {
                                    s.running = false;
                                    s.status_text = format!("Готово! Пройдено уровней: {}", s.webs_completed);
                                    break;
                                }
                            }
                        }
                        pending_final_purchase = false;
                        if purch_cnt > 0 {
                            web_had_purchases = true;
                        }
                        // Reactive new-level stability check: waits until TWO consecutive scans agree
                        // on structure & priority targets so Ring 2/3 items finish fading in quickly!
                        // If nodes are ALREADY purchased (`purch_cnt > 0`), the level is already loaded — skip wait!
                        if !prev_had_nodes {
                            blacklisted.clear();
                            center_autobuy_unavailable = center_autobuy_permanently_unavailable;
                            consecutive_failed_passes = 0;
                            confirm_stall = 0;
                            preferred_retry_node = None;
                            cached_level = None;
                            if purch_cnt > 0 && scan.nodes.len() > 1 && avail_cnt > 0 {
                                if !scan_icons_matched {
                                    BloodwebDetector::match_icons_on_scan(
                                        &frame, &mut scan, center_layout, &catalog, &cfg.bw_role, &cfg.bw_character,
                                    );
                                }
                                prev_had_nodes = true;
                                cached_level = Some(scan.clone());
                            } else {
                                if let Ok(mut s) = status.lock() {
                                    s.status_text = "Новый уровень паутины — жду прогрузку всех колец...".into();
                                }
                                // Split settle: fast geometry + ring + inner-luma stability check (~50-105ms),
                                // requiring a genuinely newer DXGI present (or 2 static timeout polls on an
                                // already-settled web) before running exact full icon matching!
                                let mut prev_settle = scan;
                                let mut prev_luma = mean_nodes_inner_luma(&frame, &prev_settle.nodes);
                                let mut prev_present_seq = frame.present_seq;
                                let mut static_polls = 0u8;
                                let mut settled = false;
                                for wait_ms in [50u64, 55, 70, 90] {
                                    if sleep_stop(wait_ms, &stop) {
                                        break 'run;
                                    }
                                    let sf = capturer.capture_rect_fresh(wr.x, wr.y, wr.width, wr.height);
                                    if !sf.is_valid() {
                                        continue;
                                    }
                                    let is_fresh_present = sf.present_seq == 0 || sf.present_seq != prev_present_seq;
                                    if is_fresh_present {
                                        static_polls = 0;
                                    } else {
                                        static_polls = static_polls.saturating_add(1);
                                        if static_polls < 2 {
                                            // Wait one more poll so a single DXGI WAIT_TIMEOUT on a fading
                                            // frame can never masquerade as a settled static web!
                                            continue;
                                        }
                                    }
                                    let (next_scan, lay) = detector.scan_with_layout_hint_ex(
                                        &sf, &catalog, &cfg.bw_role, &cfg.bw_character,
                                        center_hint, center_layout, cfg.ui_scale_pct, false,
                                    );
                                    if lay.is_some() {
                                        center_layout = lay;
                                    }
                                    let next_luma = mean_nodes_inner_luma(&sf, &next_scan.nodes);
                                    let stable = next_scan.nodes.len() > 1
                                        && next_scan.nodes.iter().any(|n| n.state == BwNodeState::Available)
                                        && geometry_settled_match(&prev_settle, &next_scan)
                                        && (next_luma - prev_luma).abs() <= 6.5;
                                    prev_settle = next_scan;
                                    prev_luma = next_luma;
                                    prev_present_seq = sf.present_seq;
                                    frame = sf;
                                    if stable {
                                        settled = true;
                                        break;
                                    }
                                }
                                scan = prev_settle;
                                avail_cnt = scan.nodes.iter().filter(|n| n.state == BwNodeState::Available).count();
                                purch_cnt = scan.nodes.iter().filter(|n| n.state == BwNodeState::Purchased).count();
                                // Never mark `prev_had_nodes = true` unless the new level actually settled!
                                prev_had_nodes = settled && scan.nodes.len() > 1 && avail_cnt > 0;
                                if !prev_had_nodes {
                                    watchdog.settle_stalls += 1;
                                    if watchdog.settle_stalls >= 24 {
                                        if let Ok(mut s) = status.lock() {
                                            s.status_text = "Остановлено: состояние паутины не стабилизировалось".into();
                                        }
                                        break;
                                    }
                                    if sleep_stop(80, &stop) {
                                        break;
                                    }
                                    continue;
                                }
                                // Run exact icon matching ONCE on the fully settled frame!
                                BloodwebDetector::match_icons_on_scan(
                                    &frame, &mut scan, center_layout, &catalog, &cfg.bw_role, &cfg.bw_character,
                                );
                                just_settled = true;
                                cached_level = Some(scan.clone());
                            }
                        } else {
                            if !scan_icons_matched {
                                BloodwebDetector::match_icons_on_scan(
                                    &frame, &mut scan, center_layout, &catalog, &cfg.bw_role, &cfg.bw_character,
                                );
                            }
                            prev_had_nodes = scan.nodes.len() > 1;
                            if cached_level.is_none() && prev_had_nodes {
                                cached_level = Some(scan.clone());
                            }
                        }
                    } else {
                        // Explicit Level 50 Prestige-ready wreath medallion detected!
                        cached_level = None;
                        if !cfg.bw_auto_prestige {
                            if let Ok(mut s) = status.lock() {
                                s.running = false;
                                s.status_text = "Достигнут Престиж (ур. 50) — включите Авто-Престиж для продолжения".into();
                            }
                            break;
                        }
                        if prestige_retries >= 3 {
                            if let Ok(mut s) = status.lock() {
                                s.running = false;
                                s.status_text = "Остановлено: недостаточно Bloodpoints для Престижа (нужно 20 000 BP)".into();
                            }
                            break;
                        }
                        let fresh = capturer.capture_rect_fresh(wr.x, wr.y, wr.width, wr.height);
                        let confirmed = fresh.is_valid()
                            && fresh.captured_at.elapsed() <= Duration::from_millis(450)
                            && detector.confirm_prestige_normalized(&fresh, c);
                        if !confirmed || fresh.captured_at.elapsed() > Duration::from_millis(1200) {
                            watchdog.prestige_confirm_stalls += 1;
                            if watchdog.prestige_confirm_stalls >= 24 {
                                if let Ok(mut s) = status.lock() {
                                    s.running = false;
                                    s.status_text = "Остановлено: не удалось подтвердить медальон Престижа".into();
                                }
                                break;
                            }
                            if sleep_stop(180, &stop) {
                                break;
                            }
                            continue;
                        }
                        watchdog.prestige_confirm_stalls = 0;
                        if let Ok(mut s) = status.lock() {
                            s.nodes_bought += u32::from(pending_final_purchase);
                            s.last_preview = Some(Arc::new((wr.x, wr.y, wr.width, wr.height, scan.clone())));
                            s.status_text = format!("Повышаю Престиж (ур. 50, попытка {})...", prestige_retries + 1);
                        }
                        let sx = frame.origin_x + c.0;
                        let sy = frame.origin_y + c.1;
                        pending_final_purchase = false;
                        // DBD Level 50 Prestige hold is ~1.4–1.8s (and hovering zooms the medallion up ~1.65x!).
                        // Hold at least 1400ms on attempt 0 (full 2400ms on retry with early release disabled!),
                        // use a generous 3.0x ROI so the hovered 1.65x wreath isn't clipped, and require 3
                        // distinct fresh DXGI frames missing the medallion before early-releasing!
                        let prestige_hold_ms = if prestige_retries == 0 { 1850 } else { 2400 };
                        let prestige_min_hold_ms = if prestige_retries == 0 { 1400 } else { prestige_hold_ms };
                        let hold_started = Instant::now();
                        let mut last_prestige_probe = hold_started;
                        let mut prestige_gone_streak = 0u8;
                        let mut last_prestige_seq = 0u64;
                        let p_half = (c.2 as f32 * 3.0).round().max(110.0) as i32;
                        let p_rx = (sx - p_half).max(wr.x);
                        let p_ry = (sy - p_half).max(wr.y);
                        let p_rw = ((sx + p_half).min(wr.x + wr.width) - p_rx).max(1);
                        let p_rh = ((sy + p_half).min(wr.y + wr.height) - p_ry).max(1);
                        let p_lcx = sx - p_rx;
                        let p_lcy = sy - p_ry;
                        let click_res = mouse.hold_click_reactive(
                            sx,
                            sy,
                            prestige_min_hold_ms,
                            prestige_hold_ms,
                            &stop,
                            same_game_window,
                            || {
                                if last_prestige_probe.elapsed() < Duration::from_millis(80) {
                                    return false;
                                }
                                last_prestige_probe = Instant::now();
                                let pf = capturer.capture_roi_nonblocking(p_rx, p_ry, p_rw, p_rh, None);
                                if !pf.is_valid()
                                    || (pf.present_seq != 0 && pf.present_seq == last_prestige_seq)
                                {
                                    return false;
                                }
                                last_prestige_seq = pf.present_seq;
                                if frame_mean_luma(&pf) > 4.0
                                    && !detector.prestige_present_in_roi(&pf, p_lcx, p_lcy, c.2)
                                {
                                    prestige_gone_streak = prestige_gone_streak.saturating_add(1);
                                    prestige_gone_streak >= 3
                                } else {
                                    prestige_gone_streak = 0;
                                    false
                                }
                            },
                        );
                        let mut prestige_committed_via_recenter = false;
                        if let Err(e) = click_res {
                            if e == "user moved mouse" {
                                // When DBD pops the Prestige reward modal right as the hold completes,
                                // UE5 Slate recenters the cursor to the viewport / game_view center.
                                // Allow ±20px tolerance around both centers and up to 400ms fade-out grace!
                                let vcx = wr.x + wr.width / 2;
                                let vcy = wr.y + wr.height / 2;
                                let gview = frame.clone().into_game_view();
                                let gcx = gview.origin_x + (gview.width as i32) / 2;
                                let gcy = gview.origin_y + (gview.height as i32) / 2;
                                let recentered_to_viewport = PhysicalMouse::position().is_some_and(|(mx, my)| {
                                    ((mx - vcx).abs() <= 20 && (my - vcy).abs() <= 20)
                                        || ((mx - gcx).abs() <= 20 && (my - gcy).abs() <= 20)
                                });
                                if recentered_to_viewport && hold_started.elapsed() >= Duration::from_millis(650) {
                                    for _ in 0..4 {
                                        let pf = capturer.capture_rect_fresh(wr.x, wr.y, wr.width, wr.height);
                                        if pf.is_valid()
                                            && frame_mean_luma(&pf) > 4.0
                                            && !detector.confirm_prestige_normalized(&pf, c)
                                        {
                                            prestige_committed_via_recenter = true;
                                            break;
                                        }
                                        if sleep_stop(100, &stop) {
                                            break 'run;
                                        }
                                    }
                                }
                                if !prestige_committed_via_recenter {
                                    if let Ok(mut s) = status.lock() {
                                        s.running = false;
                                        s.status_text = "Остановлено: обнаружено движение мыши пользователя".into();
                                    }
                                    break;
                                }
                            } else {
                                if e != "cancelled" {
                                    consecutive_input_errors += 1;
                                    if let Ok(mut s) = status.lock() {
                                        s.status_text = format!("Ошибка клика: {}", e);
                                        if consecutive_input_errors >= 4 {
                                            s.running = false;
                                            break;
                                        }
                                    }
                                }
                                if sleep_stop(200, &stop) {
                                    break;
                                }
                                continue;
                            }
                        }
                        consecutive_input_errors = 0;
                        if !prestige_committed_via_recenter {
                            match park_cursor(&mut mouse) {
                                ParkOutcome::Ok => {}
                                ParkOutcome::FocusLost => continue,
                                ParkOutcome::Stopped => break,
                            }
                        }
                        prestige_retries += 1;
                        pending_prestige_complete = true;
                        prestige_clicked_at = Some(Instant::now());
                        web_had_purchases = false;
                        blacklisted.clear();
                        center_autobuy_unavailable = false;
                        center_autobuy_permanently_unavailable = false;
                        center_unavail_levels = 0;
                        prev_had_nodes = false;
                        confirm_stall = 0;
                        preferred_retry_node = None;
                        watchdog.on_prestige_clicked(Instant::now());
                        // Reactively wait up to 2.6s for the Prestige medallion to finish animating out
                        // so slow BHVR backend confirmation doesn't burn a retry on the fading medallion!
                        for _ in 0..10 {
                            if sleep_stop(260, &stop) {
                                break 'run;
                            }
                            let pf = capturer.capture_rect_fresh(wr.x, wr.y, wr.width, wr.height);
                            if pf.is_valid() && !detector.confirm_prestige_normalized(&pf, c) {
                                break;
                            }
                        }
                        continue;
                    }
                } else {
                    cached_level = None;
                    if let Ok(mut s) = status.lock() {
                        s.last_preview = None;
                    }
                    miss_center_frames += 1;
                    // Gate Reward OK modal OCR behind pending prestige or late missing-center frames,
                    // throttled to >= 220ms so post-Prestige animation waits don't hammer WinRT OCR!
                    let should_check_reward = cfg.bw_auto_prestige
                        && last_reward_ocr_at.elapsed() >= Duration::from_millis(220)
                        && (pending_prestige_complete
                            || (miss_center_frames >= 6 && miss_center_frames % 4 == 2));
                    if should_check_reward {
                        last_reward_ocr_at = Instant::now();
                        let ocr = win_ocr.get_or_insert_with(WinOcr::new);
                        // Reuse already-captured frame if <350ms fresh instead of stalling on a duplicate capture!
                        let fresh = if frame.is_valid() && frame.captured_at.elapsed() <= Duration::from_millis(350) {
                            frame.clone()
                        } else {
                            capturer.capture_rect_fresh(wr.x, wr.y, wr.width, wr.height)
                        };
                        let allow_titleless_ok = pending_prestige_complete
                            && prestige_clicked_at.is_some_and(|t| t.elapsed() <= Duration::from_secs(22));
                        if let Some((ok_x, ok_y)) = (fresh.is_valid()
                            && fresh.captured_at.elapsed() <= Duration::from_millis(450))
                            .then(|| {
                                BloodwebDetector::find_reward_ok_button_ex(
                                    &fresh,
                                    ocr,
                                    allow_titleless_ok,
                                )
                            })
                            .flatten()
                            .filter(|_| fresh.captured_at.elapsed() <= Duration::from_millis(3500))
                        {
                            if let Ok(mut s) = status.lock() {
                                s.status_text = "Нажимаю OK на окне награды Престижа...".into();
                            }
                            if let Err(e) = mouse.hold_click(
                                fresh.origin_x + ok_x,
                                fresh.origin_y + ok_y,
                                135,
                                &stop,
                                same_game_window,
                            ) {
                                if e == "user moved mouse" {
                                    if let Ok(mut s) = status.lock() {
                                        s.running = false;
                                        s.status_text = "Остановлено: обнаружено движение мыши пользователя".into();
                                    }
                                    break;
                                }
                                if sleep_stop(240, &stop) {
                                    break;
                                }
                                continue;
                            }
                            match park_cursor(&mut mouse) {
                                ParkOutcome::Ok => {}
                                ParkOutcome::FocusLost => continue,
                                ParkOutcome::Stopped => break,
                            }
                            // Keep `pending_prestige_complete = true` until a normal Level 1 web center
                            // actually appears so multi-modal P1-P9 rewards and fade-in clicks all clear cleanly!
                            let now_ok = Instant::now();
                            prestige_clicked_at = Some(now_ok);
                            watchdog.on_reward_ok_clicked(now_ok);
                            prestige_retries = 0;
                            if sleep_stop(450, &stop) {
                                break;
                            }
                            continue;
                        }
                    }
                    // A missing center can also mean the player left the screen. Count the
                    // level only after a fresh web is recognized.
                    if prev_had_nodes && miss_center_frames >= 2 {
                        prev_had_nodes = false;
                        blacklisted.clear();
                        center_autobuy_unavailable = center_autobuy_permanently_unavailable;
                        consecutive_failed_passes = 0;
                        confirm_stall = 0;
                        preferred_retry_node = None;
                    }
                    watchdog.note_missing_center(Instant::now());
                    if let Ok(mut s) = status.lock() {
                        s.status_text = if pending_prestige_complete {
                            format!(
                                "Жду окно награды / новую паутину после Престижа... ({})",
                                watchdog.missing_center_stalls
                            )
                        } else {
                            format!(
                                "Жду Кровавую Паутину / анимацию уровня... ({})",
                                watchdog.missing_center_stalls
                            )
                        };
                    }
                    if watchdog.missing_center_exceeded(Instant::now()) {
                        if let Ok(mut s) = status.lock() {
                            s.running = false;
                            s.status_text = "Остановлено: Bloodweb не найден на экране".into();
                        }
                        break;
                    }
                    if sleep_stop(if pending_prestige_complete { 100 } else { 55 }, &stop) {
                        break;
                    }
                    continue;
                }
                watchdog.on_level_ready();

                // Pick next target using weighted Dijkstra Priority Planner
                let mut decision = choose_next_node_ex(
                    &scan,
                    &cfg,
                    &blacklisted,
                    !center_autobuy_unavailable && !center_autobuy_permanently_unavailable,
                );

                // If all available nodes were blacklisted (NOT because priorities are gone!), clear blacklist and retry
                // instead of falling through to Center Auto-Buy or looping infinitely at 0 Bloodpoints!
                let all_avail_blacklisted = avail_cnt > 0
                    && !blacklisted.is_empty()
                    && scan.nodes.iter().filter(|n| n.state == BwNodeState::Available).all(|n| {
                        let tol = (n.radius as f32 * 0.38).round().max(10.0) as i32;
                        blacklisted.iter().any(|&(bx, by)| (bx - n.x).abs() <= tol && (by - n.y).abs() <= tol)
                    });
                if decision.is_none() && all_avail_blacklisted {
                    consecutive_failed_passes += 1;
                    cached_level = None;
                    if consecutive_failed_passes >= 2 {
                        if let Ok(mut s) = status.lock() {
                            s.running = false;
                            s.status_text = "Остановлено: не удалось купить узел (закончились Bloodpoints или нет прав администратора)".into();
                        }
                        break;
                    }
                    blacklisted.clear();
                    decision = choose_next_node_ex(&scan, &cfg, &blacklisted, false);
                }

                if let Some((node_id, route, reason)) = decision {
                    center_confirm_misses = 0;
                    let preferred = route.last()
                        .and_then(|&id| scan.nodes.get(id))
                        .is_some_and(|node| is_preferred_target(node, &cfg));
                    scan.chosen_id = Some(node_id);
                    scan.route = route;
                    scan.reason = reason.clone();
                    if let Ok(mut s) = status.lock() {
                        s.last_preview = Some(Arc::new((wr.x, wr.y, wr.width, wr.height, scan.clone())));
                    }
                    let target = &scan.nodes[node_id];
                    let sx = frame.origin_x + target.x;
                    let sy = frame.origin_y + target.y;
                    let half = (target.radius * 2).max(24);
                    let left = (target.x - half).max(0);
                    let top = (target.y - half).max(0);
                    let roi_w = ((target.x + half).min(frame.width as i32) - left).max(1);
                    let roi_h = ((target.y + half).min(frame.height as i32) - top).max(1);
                    let roi_x = frame.origin_x + left;
                    let roi_y = frame.origin_y + top;
                    let local_tx = target.x - left;
                    let local_ty = target.y - top;

                    // Pre-click freshness check: skip redundant GPU readback if `frame` itself is <= 150 ms old
                    // (covers both 1 ms fast-cache scans and ~90 ms L49–50 full scans without `confirm_stall`!).
                    let confirmed_available = if frame.captured_at.elapsed() <= Duration::from_millis(150) {
                        true
                    } else {
                        let sample = capturer.capture_roi_fresh(roi_x, roi_y, roi_w, roi_h, Some(frame.captured_at));
                        sample.is_valid()
                            && sample.captured_at.elapsed() <= Duration::from_millis(250)
                            && {
                                let (red, gold) = BloodwebDetector::ring_fractions(&sample, local_tx, local_ty, target.radius);
                                node_ring_state(red, gold) == BwNodeState::Available
                            }
                    };
                    if !confirmed_available {
                        cached_level = None;
                        confirm_stall += 1;
                        if let Ok(mut s) = status.lock() {
                            s.status_text = if confirm_stall >= 16 {
                                "Остановлено: не удалось подтвердить доступный узел".into()
                            } else {
                                "Жду свежий кадр с доступным узлом".into()
                            };
                        }
                        if confirm_stall >= 16 || sleep_stop(140, &stop) {
                            break;
                        }
                        continue;
                    }
                    confirm_stall = 0;
                    if let Ok(mut s) = status.lock() {
                        s.status_text = format!("Покупаю: {} ({},{})", reason, target.x, target.y);
                    }

                    let retry_tol = (14.0 * (wr.height as f32 / 1080.0)).round().max(14.0) as i32;
                    let is_retry = preferred_retry_node.is_some_and(|(rx, ry)| {
                        (rx - target.x).abs() <= retry_tol && (ry - target.y).abs() <= retry_tol
                    });
                    let hold_max = if is_retry { cfg.bw_hold_ms + 160 } else { cfg.bw_hold_ms };
                    // Allow early release as soon as the full 360-degree crimson (or shrunk purchased) ring
                    // is confirmed twice after `hold_min`, while always holding full `hold_max` on retry!
                    let hold_min = if is_retry {
                        hold_max
                    } else {
                        (hold_max * 62 / 100).max(185).min(hold_max)
                    };
                    let mut hold_red_streak = 0u8;
                    let mut last_probe_seq = 0u64;
                    let click_res = mouse.hold_click_reactive(
                        sx,
                        sy,
                        hold_min,
                        hold_max,
                        &stop,
                        same_game_window,
                        || {
                            let probe = capturer.capture_roi_nonblocking(roi_x, roi_y, roi_w, roi_h, None);
                            // Ignore empty WAIT_TIMEOUT frames and identical DXGI presents so `hold_red_streak`
                            // ONLY evaluates genuinely distinct live frames (never resetting between 60Hz presents
                            // and never double-counting the same frame twice!).
                            if !probe.is_valid()
                                || (probe.present_seq != 0 && probe.present_seq == last_probe_seq)
                            {
                                return false;
                            }
                            last_probe_seq = probe.present_seq;
                            // Strict 360-degree crimson completion check (red >= 0.86, opposite >= 26, gold <= 0.12)
                            // so DBD's 62.5% hold-progress arc NEVER triggers premature LMB release!
                            if BloodwebDetector::purchase_ring_complete_roi(&probe, local_tx, local_ty, target.radius) {
                                hold_red_streak = hold_red_streak.saturating_add(1);
                                hold_red_streak >= 2
                            } else {
                                hold_red_streak = 0;
                                false
                            }
                        },
                    );
                    let early_confirmed = match click_res {
                        Ok(flag) => flag,
                        Err(e) => {
                            if e == "user moved mouse" {
                                if let Ok(mut s) = status.lock() {
                                    s.running = false;
                                    s.status_text = "Остановлено: обнаружено движение мыши пользователя".into();
                                }
                                break;
                            }
                            if e != "cancelled" {
                                consecutive_input_errors += 1;
                                if let Ok(mut s) = status.lock() {
                                    s.status_text = format!("Ошибка клика: {}", e);
                                    if consecutive_input_errors >= 4 {
                                        s.running = false;
                                        break;
                                    }
                                }
                            }
                            if sleep_stop(150, &stop) {
                                break;
                            }
                            continue;
                        }
                    };
                    consecutive_input_errors = 0;

                    let click_done_at = Instant::now();
                    match park_cursor(&mut mouse) {
                        ParkOutcome::Ok => {}
                        ParkOutcome::FocusLost => continue,
                        ParkOutcome::Stopped => break,
                    }

                    // Fast subregion ROI purchase confirmation: verifies in 22-65ms on normal frames
                    // (including shrunk purchased rings!), exits early on level-up fade, tolerates server lag,
                    // and reads the live VRAM shadow on static post-purchase frames (zero false aborts!).
                    let mut confirmed = false;
                    let mut any_valid_roi = false;
                    let mut ring_vanished_streak = 0u8;
                    let delays: &[u64] = if early_confirmed {
                        &[22, 42, 70, 110, 180]
                    } else {
                        &[25, 45, 70, 105, 150, 210]
                    };
                    for (probe_i, &delay) in delays.iter().enumerate() {
                        if sleep_stop(delay, &stop) {
                            break 'run;
                        }
                        if !same_game_window() {
                            continue 'run;
                        }
                        let mut after_roi = capturer.capture_roi_fresh(roi_x, roi_y, roi_w, roi_h, Some(click_done_at));
                        if !after_roi.is_valid() && probe_i + 1 == delays.len() && !any_valid_roi {
                            after_roi = capturer.read_last_shadow_roi(roi_x, roi_y, roi_w, roi_h);
                        }
                        if after_roi.is_valid() {
                            any_valid_roi = true;
                            if BloodwebDetector::purchase_confirmed_roi(&after_roi, local_tx, local_ty, target.radius) {
                                confirmed = true;
                                break;
                            }
                            let (red, gold) = BloodwebDetector::ring_fractions(&after_roi, local_tx, local_ty, target.radius);
                            let st = node_ring_state(red, gold);
                            if st != BwNodeState::Available && probe_i >= 1 {
                                // Neither gold nor red -> web is likely already fading out for level-up!
                                ring_vanished_streak += 1;
                                if ring_vanished_streak >= 2 {
                                    break;
                                }
                            } else {
                                ring_vanished_streak = 0;
                            }
                        }
                    }
                    if !any_valid_roi {
                        if preferred {
                            if let Ok(mut s) = status.lock() {
                                s.status_text = format!("Остановлено: не удалось проверить покупку. {reason}");
                            }
                            break;
                        }
                        continue;
                    }
                    pending_final_purchase = false;
                    // Check for level completion / Entity eating the last 1..3 nodes on ANY unconfirmed click!
                    if !confirmed {
                        let after_frame = capturer.capture_rect_fresh(wr.x, wr.y, wr.width, wr.height);
                        if after_frame.is_valid() {
                            let (next, lay) = detector.scan_with_layout_hint_ex(
                                &after_frame, &catalog, &cfg.bw_role, &cfg.bw_character,
                                center_hint, center_layout, cfg.ui_scale_pct, false,
                            );
                            if lay.is_some() {
                                center_layout = lay;
                            }
                            // The new web may already be visible before the first verification frame,
                            // or the Entity may have consumed the remaining node(s) on this purchase!
                            let fresh_web = purch_cnt > 0
                                && next.nodes.iter().any(|n| n.state == BwNodeState::Available)
                                && !next.nodes.iter().any(|n| n.state == BwNodeState::Purchased)
                                && !same_bloodweb_nodes(&scan, &next);
                            pending_final_purchase = next.center.is_none()
                                || fresh_web
                                || next.nodes.first().is_some_and(|n| n.state == BwNodeState::Prestige);
                            if pending_final_purchase {
                                cached_level = None;
                            }
                        }
                    }
                    if confirmed {
                        if let Ok(mut s) = status.lock() {
                            s.nodes_bought += 1;
                        }
                        web_had_purchases = true;
                        blacklisted.clear();
                        consecutive_failed_passes = 0;
                        preferred_retry_node = None;
                    } else if !pending_final_purchase {
                        cached_level = None;
                        if preferred {
                            if !is_retry {
                                // Never skip a priority/route node on a single lag spike: retry ONCE with full +160ms hold!
                                preferred_retry_node = Some((target.x, target.y));
                                if let Ok(mut s) = status.lock() {
                                    s.status_text = format!("Повторная попытка покупки: {reason}");
                                }
                                continue;
                            }
                            if let Ok(mut s) = status.lock() {
                                s.status_text = format!("Остановлено: покупка по маршруту не подтверждена. {reason}");
                            }
                            break;
                        }
                        blacklisted.insert((target.x, target.y));
                    }
                } else if avail_cnt > 0
                    && cfg.bw_use_center_node
                    && !center_autobuy_unavailable
                    && !center_autobuy_permanently_unavailable
                    && cfg.bw_priority_mode != 2
                {
                    // Click/hold verified Center node (Auto-Buy remaining web — NEVER for Prestige, which has its own branch!)
                    let (cx, cy, _) = scan.center.unwrap();

                    // Mandatory fresh full-scan double-check before clicking Center Auto-Buy whenever user has
                    // priorities/prefs (even right after split settle, since settle only runs 1 icon match!).
                    let has_priorities = !cfg.current_priorities().is_empty()
                        || cfg.bw_prefer_events
                        || cfg.bw_prefer_any_perk;
                    let _ = just_settled;
                    if has_priorities {
                        if sleep_stop(25, &stop) {
                            break;
                        }
                        if !near_cursor(PhysicalMouse::position(), rest, 6) || !same_game_window() {
                            continue;
                        }
                        let confirm_frame = capturer.capture_rect_fresh(wr.x, wr.y, wr.width, wr.height);
                        let (confirm_scan, lay) = detector.scan_with_layout_hint(
                            &confirm_frame, &catalog, &cfg.bw_role, &cfg.bw_character,
                            center_hint, center_layout, cfg.ui_scale_pct,
                        );
                        if lay.is_some() {
                            center_layout = lay;
                        }
                        if !center_autobuy_safe_match(&scan, &confirm_scan, &cfg)
                            || !confirm_scan.nodes.iter().any(|n| n.state == BwNodeState::Available)
                            || choose_next_node_ex(&confirm_scan, &cfg, &blacklisted, true).is_some()
                        {
                            cached_level = None;
                            center_confirm_misses += 1;
                            if center_confirm_misses >= 24 {
                                if let Ok(mut s) = status.lock() {
                                    s.status_text = "Остановлено: повторная проверка паутины не прошла".into();
                                }
                                break;
                            }
                            continue;
                        }
                    }
                    center_confirm_misses = 0;

                    scan.chosen_id = Some(0);
                    scan.route = vec![0];
                    scan.reason = "Центр: Авто-добор паутины".into();
                    if let Ok(mut s) = status.lock() {
                        s.last_preview = Some(Arc::new((wr.x, wr.y, wr.width, wr.height, scan.clone())));
                        s.status_text = "Нажимаю центр (Авто-покупка остатка паутины)...".into();
                    }
                    let sx = frame.origin_x + cx;
                    let sy = frame.origin_y + cy;
                    let center_info = scan.center.unwrap();
                    let hold_max = cfg.bw_hold_ms.clamp(240, 420);
                    let center_hold_started = Instant::now();
                    let mut last_center_probe = center_hold_started;
                    // Tight non-blocking ROI around center medallion (~0.3ms, 0ms DXGI wait) so F9 / Alt-Tab /
                    // mouse-move aborts inside `hold_click_reactive` stay responsive every <= 4ms!
                    let c_half = (center_info.2 as f32 * 1.85).round().max(64.0) as i32;
                    let c_rx = (sx - c_half).max(wr.x);
                    let c_ry = (sy - c_half).max(wr.y);
                    let c_rw = ((sx + c_half).min(wr.x + wr.width) - c_rx).max(1);
                    let c_rh = ((sy + c_half).min(wr.y + wr.height) - c_ry).max(1);
                    let game_view = frame.clone().into_game_view();
                    let (view_w, view_h) = (game_view.width.max(1), game_view.height.max(1));
                    let click_res = mouse.hold_click_reactive(
                        sx,
                        sy,
                        140,
                        hold_max,
                        &stop,
                        same_game_window,
                        || {
                            if last_center_probe.elapsed() < Duration::from_millis(35) {
                                return false;
                            }
                            last_center_probe = Instant::now();
                            let pf = capturer.capture_roi_nonblocking(c_rx, c_ry, c_rw, c_rh, Some(center_hold_started));
                            pf.is_valid()
                                && !detector.center_present_in_roi(
                                    &pf,
                                    center_info.2,
                                    view_w,
                                    view_h,
                                    center_layout,
                                    cfg.ui_scale_pct,
                                )
                        },
                    );
                    if let Err(e) = click_res {
                        if e == "user moved mouse" {
                            if let Ok(mut s) = status.lock() {
                                s.running = false;
                                s.status_text = "Остановлено: обнаружено движение мыши пользователя".into();
                            }
                            break;
                        }
                        if e != "cancelled" {
                            consecutive_input_errors += 1;
                            if let Ok(mut s) = status.lock() {
                                s.status_text = format!("Ошибка клика: {}", e);
                                if consecutive_input_errors >= 4 {
                                    s.running = false;
                                    break;
                                }
                            }
                        }
                        if sleep_stop(160, &stop) {
                            break;
                        }
                        continue;
                    }
                    consecutive_input_errors = 0;
                    match park_cursor(&mut mouse) {
                        ParkOutcome::Ok => {}
                        ParkOutcome::FocusLost => continue,
                        ParkOutcome::Stopped => break,
                    }
                    // Reactive Center Auto-Buy confirmation: exits in ~100ms on fast level-ups while
                    // still tolerating up to 1.1s+ server lag!
                    let mut center_changed = false;
                    let mut center_gone = false;
                    for (poll_i, wait_ms) in [100u64, 90, 110, 140, 180, 220, 260].into_iter().enumerate() {
                        if sleep_stop(wait_ms, &stop) {
                            break 'run;
                        }
                        let check_frame = capturer.capture_rect_fresh(wr.x, wr.y, wr.width, wr.height);
                        if !check_frame.is_valid() {
                            continue;
                        }
                        // Fast path: verify center + ring states in <1ms without redoing full Hough + icon matching!
                        if let Some(fast_post) = detector.refresh_cached_web_states(
                            &check_frame,
                            &scan,
                            center_layout,
                            cfg.ui_scale_pct,
                        ) {
                            let post_avail = fast_post.nodes.iter().filter(|n| n.state == BwNodeState::Available).count();
                            let post_purch = fast_post.nodes.iter().filter(|n| n.state == BwNodeState::Purchased).count();
                            if fast_post.nodes.len() != scan.nodes.len()
                                || post_avail != avail_cnt
                                || post_purch != purch_cnt
                            {
                                center_changed = true;
                                break;
                            }
                        } else if !detector.center_present_at_hint(
                            &check_frame,
                            scan.center.unwrap(),
                            center_layout,
                            cfg.ui_scale_pct,
                        ) {
                            center_changed = true;
                            center_gone = true;
                            break;
                        } else if poll_i >= 2 {
                            let (post, lay) = detector.scan_with_layout_hint_ex(
                                &check_frame, &catalog, &cfg.bw_role, &cfg.bw_character,
                                center_hint, center_layout, cfg.ui_scale_pct, false,
                            );
                            if lay.is_some() {
                                center_layout = lay;
                            }
                            if post.center.is_none() {
                                center_changed = true;
                                center_gone = true;
                                break;
                            }
                            let post_avail = post.nodes.iter().filter(|n| n.state == BwNodeState::Available).count();
                            let post_purch = post.nodes.iter().filter(|n| n.state == BwNodeState::Purchased).count();
                            if post.nodes.len() != scan.nodes.len()
                                || post_avail != avail_cnt
                                || post_purch != purch_cnt
                            {
                                center_changed = true;
                                break;
                            }
                        }
                    }
                    // If Center Auto-Buy started sweeping a large Level 49–50 web (which takes 2.5–4.5s!)
                    // and the center is still visible, wait out the sweep with ultra-lightweight ~1ms checks
                    // instead of thrashing 24 pairs of full 28-node scans and tripping `center_confirm_misses >= 24`!
                    if center_changed && !center_gone {
                        let sweep_start = Instant::now();
                        let mut last_progress = sweep_start;
                        let mut sweep_scan = scan.clone();
                        let mut last_sig = (sweep_scan.nodes.len(), avail_cnt, purch_cnt);
                        while sweep_start.elapsed() < Duration::from_secs(6) {
                            if sleep_stop(100, &stop) {
                                break 'run;
                            }
                            if !same_game_window() {
                                break;
                            }
                            let sf = capturer.capture_rect_fresh(wr.x, wr.y, wr.width, wr.height);
                            if !sf.is_valid() {
                                continue;
                            }
                            if let Some(fast_post) = detector.refresh_cached_web_states(
                                &sf,
                                &sweep_scan,
                                center_layout,
                                cfg.ui_scale_pct,
                            ) {
                                let pa = fast_post.nodes.iter().filter(|n| n.state == BwNodeState::Available).count();
                                let pp = fast_post.nodes.iter().filter(|n| n.state == BwNodeState::Purchased).count();
                                let sig = (fast_post.nodes.len(), pa, pp);
                                sweep_scan = fast_post;
                                if sig != last_sig {
                                    last_sig = sig;
                                    last_progress = Instant::now();
                                } else if last_progress.elapsed() >= Duration::from_millis(750) {
                                    break;
                                }
                            } else {
                                center_gone = true;
                                break;
                            }
                        }
                    }
                    cached_level = None;
                    if !center_changed {
                        // Center click had zero effect -> Center Auto-Buy not unlocked on this level/prestige yet!
                        center_autobuy_unavailable = true;
                        center_unavail_levels = center_unavail_levels.saturating_add(1);
                        if center_unavail_levels >= 2 {
                            // Prestige 0 character: stop wasting 2s per level until character switches or Prestige completes!
                            center_autobuy_permanently_unavailable = true;
                        }
                        if let Ok(mut s) = status.lock() {
                            s.status_text = "Авто-покупка через центр недоступна на этом уровне — докачиваю по узлам...".into();
                        }
                    } else {
                        center_unavail_levels = 0;
                        blacklisted.clear();
                        consecutive_failed_passes = 0;
                        web_had_purchases = true;
                        if center_gone {
                            prev_had_nodes = false;
                        } else if sleep_stop(45, &stop) {
                            break;
                        }
                    }
                } else {
                    if sleep_stop(220, &stop) {
                        break;
                    }
                }
            }

            let _ = mouse.release();
            if let Ok(mut s) = status.lock() {
                s.running = false;
            }
        }));
    }
}

