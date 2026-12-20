use super::*;

mod fsm;
mod worker;

pub(in crate::bloodweb) use fsm::ControllerSession;
#[cfg(test)]
pub(in crate::bloodweb) use fsm::{BloodwebPhase, ClickErrorAction, LevelTransition};
#[cfg(test)]
pub(in crate::bloodweb) use worker::should_abort_purchase_wait;
use worker::BwWorkerCtx;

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
    pub(in crate::bloodweb) closing: bool,
    pub(in crate::bloodweb) stop_flag: Arc<AtomicBool>,
    pub status: Arc<Mutex<BloodwebStatus>>,
    pub(in crate::bloodweb) worker: Option<std::thread::JoinHandle<()>>,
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

    #[cfg_attr(not(test), allow(dead_code))]
    pub fn start(
        &mut self,
        cfg_provider: Arc<dyn Fn() -> Config + Send + Sync>,
        catalog: Arc<IconCatalog>,
        detector: Arc<BloodwebDetector>,
    ) {
        self.start_with_view_hint(cfg_provider, None, catalog, detector);
    }

    pub fn start_with_view_hint(
        &mut self,
        cfg_provider: Arc<dyn Fn() -> Config + Send + Sync>,
        view_hint: Option<Arc<dyn Fn(WindowRect) -> Option<WindowRect> + Send + Sync>>,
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

            let already_focused = is_dbd_foreground();
            if !already_focused {
                let _ = focus_dbd_window();
            }
            let init_cfg = cfg_provider();
            let startup_ms = if already_focused { 80u64 } else { 220u64 };
            let startup_deadline = Instant::now() + Duration::from_millis(startup_ms);

            let mut ctx = BwWorkerCtx {
                stop: stop.clone(),
                status: status.clone(),
                catalog,
                detector,
                capturer: ScreenCapturer::new(),
                mouse: PhysicalMouse::new(),
                win_ocr: None,
                session: ControllerSession::new(Instant::now()),
                view_hint,
                auto_hud_view: None,
                last_vp: None,
            };
            ctx.set_status("Готовлю скан паутины (F9 = СТОП)...");

            // Warm icon catalog features during the tiny focus-settle window so scan #1 has zero cold-load stall!
            let _ = ctx
                .catalog
                .prepare_features(&init_cfg.bw_role, &init_cfg.bw_character);
            if let Some(rem) = startup_deadline.checked_duration_since(Instant::now()) {
                if !rem.is_zero() && ctx.sleep_stop(rem.as_millis() as u64) {
                    ctx.stop_with("Остановлено");
                    return;
                }
            }
            if ctx.stop.load(Ordering::Relaxed) {
                ctx.stop_with("Остановлено");
                return;
            }

            ctx.run_loop(&cfg_provider);

            let _ = ctx.mouse.release();
            if let Ok(mut s) = status.lock() {
                s.running = false;
            }
        }));
    }
}
