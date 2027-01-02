use super::*;

#[derive(Clone)]
pub struct BulkDownloadState {
    pub run_id: u64,
    pub active: bool,
    pub creator: String,
    pub done: Arc<AtomicUsize>,
    pub errors: Arc<AtomicUsize>,
    pub total: usize,
    pub cancel: Arc<AtomicBool>,
}

impl Default for BulkDownloadState {
    fn default() -> Self {
        Self {
            run_id: 0,
            active: false,
            creator: String::new(),
            done: Arc::new(AtomicUsize::new(0)),
            errors: Arc::new(AtomicUsize::new(0)),
            total: 0,
            cancel: Arc::new(AtomicBool::new(false)),
        }
    }
}

#[derive(Default)]
pub(in crate::ui) struct MapRequests {
    pub(in crate::ui) generation: u64,
    pub(in crate::ui) pending: bool,
}

#[derive(Clone, PartialEq, Eq)]
pub(in crate::ui) struct MapBaseRenderKey {
    pub(in crate::ui) theme: UiTheme,
    pub(in crate::ui) lang: UiLang,
    pub(in crate::ui) optical: bool,
    pub(in crate::ui) studio: bool,
    pub(in crate::ui) enabled: bool,
    pub(in crate::ui) game: Option<WindowRect>,
    pub(in crate::ui) desktop: (i32, i32, i32, i32),
    pub(in crate::ui) selection: u64,
    pub(in crate::ui) loaded: Option<(String, Option<String>)>,
    pub(in crate::ui) position: (i32, i32, i32),
    pub(in crate::ui) scale: i32,
    pub(in crate::ui) rotation: i32,
    pub(in crate::ui) transparent_style: bool,
    pub(in crate::ui) editing: bool,
}

#[derive(PartialEq, Eq)]
pub(in crate::ui) struct MapRenderKey {
    pub(in crate::ui) base: MapBaseRenderKey,
    pub(in crate::ui) show_pins_mini: bool,
    pub(in crate::ui) pins_sig: u64,
}

#[derive(PartialEq, Eq)]
pub(in crate::ui) struct StreakRenderKey {
    pub(in crate::ui) theme: UiTheme,
    pub(in crate::ui) lang: UiLang,
    pub(in crate::ui) optical: bool,
    pub(in crate::ui) studio: bool,
    pub(in crate::ui) edit_mode: bool,
    pub(in crate::ui) enabled: bool,
    pub(in crate::ui) streak_theme: i32,
    pub(in crate::ui) streak_mode: crate::config::StreakMode,
    pub(in crate::ui) all_killers_count: usize,
    pub(in crate::ui) all_killers_best: i32,
    pub(in crate::ui) all_killers_runs: i32,
    pub(in crate::ui) streak_compact: bool,
    pub(in crate::ui) character: String,
    pub(in crate::ui) title: String,
    pub(in crate::ui) solo_heading: String,
    pub(in crate::ui) current: i32,
    pub(in crate::ui) best: i32,
    pub(in crate::ui) world_record: i32,
    pub(in crate::ui) wins: i32,
    pub(in crate::ui) losses: i32,
    pub(in crate::ui) accent_index: usize,
    pub(in crate::ui) use_square_font: bool,
    pub(in crate::ui) pos: (i32, i32, i32, bool, i32),
    pub(in crate::ui) game: Option<WindowRect>,
    pub(in crate::ui) desktop: (i32, i32, i32, i32),
    pub(in crate::ui) portrait_gen: u64,
}

#[derive(PartialEq, Eq)]
pub(in crate::ui) struct CrosshairRenderKey {
    pub(in crate::ui) style: i32,
    pub(in crate::ui) size: i32,
    pub(in crate::ui) thickness: i32,
    pub(in crate::ui) gap: i32,
    pub(in crate::ui) center_dot: bool,
    pub(in crate::ui) outline: bool,
    pub(in crate::ui) color: [u8; 4],
    pub(in crate::ui) bounds: (i32, i32, i32, i32),
}

#[derive(PartialEq, Eq)]
pub(in crate::ui) struct TimerRenderKey {
    pub(in crate::ui) theme: UiTheme,
    pub(in crate::ui) lang: UiLang,
    pub(in crate::ui) optical: bool,
    pub(in crate::ui) studio: bool,
    pub(in crate::ui) edit_mode: bool,
    pub(in crate::ui) enabled: bool,
    pub(in crate::ui) style: i32,
    pub(in crate::ui) accent_index: usize,
    pub(in crate::ui) use_square_font: bool,
    pub(in crate::ui) show_ms: bool,
    pub(in crate::ui) state: OneVOneState,
    pub(in crate::ui) survivor: usize,
    pub(in crate::ui) warn: u8,
    pub(in crate::ui) score: [i32; 2],
    pub(in crate::ui) times_bucket: [u64; 2],
    pub(in crate::ui) player1: String,
    pub(in crate::ui) player2: String,
    pub(in crate::ui) pos: (i32, i32, i32),
    pub(in crate::ui) game: Option<WindowRect>,
    pub(in crate::ui) desktop: (i32, i32, i32, i32),
}

#[derive(PartialEq, Eq)]
pub(in crate::ui) struct DsRenderKey {
    pub(in crate::ui) theme: UiTheme,
    pub(in crate::ui) lang: UiLang,
    pub(in crate::ui) optical: bool,
    pub(in crate::ui) studio: bool,
    pub(in crate::ui) enabled: bool,
    pub(in crate::ui) edit_ds: bool,
    pub(in crate::ui) use_square_font: bool,
    pub(in crate::ui) always_show_ds: bool,
    pub(in crate::ui) ds_style: i32,
    pub(in crate::ui) ds_position_mode: i32,
    pub(in crate::ui) pos: (i32, i32, i32),
    pub(in crate::ui) game: Option<GameViewport>,
    pub(in crate::ui) desktop: (i32, i32, i32, i32),
    pub(in crate::ui) hud_scale: i32,
    pub(in crate::ui) slots: [(bool, bool, bool, u8, u16, u16); 4],
}

#[derive(PartialEq, Eq)]
pub(in crate::ui) struct HexRenderKey {
    pub(in crate::ui) theme: UiTheme,
    pub(in crate::ui) lang: UiLang,
    pub(in crate::ui) optical: bool,
    pub(in crate::ui) studio: bool,
    pub(in crate::ui) preview: bool,
    pub(in crate::ui) enabled: bool,
    pub(in crate::ui) font_style: crate::config::HexFontStyle,
    pub(in crate::ui) pos: (i32, i32),
    pub(in crate::ui) bounds: (i32, i32, i32, i32),
    pub(in crate::ui) desktop: (i32, i32, i32, i32),
    pub(in crate::ui) hud_scale: i32,
    pub(in crate::ui) hex_sig: u64,
}

#[derive(PartialEq, Eq, Clone)]
pub(in crate::ui) struct PabloBackdropKey {
    pub(in crate::ui) theme: UiTheme,
    pub(in crate::ui) lang: UiLang,
    pub(in crate::ui) optical: bool,
    pub(in crate::ui) edit_mode: bool,
    pub(in crate::ui) preview: bool,
    pub(in crate::ui) dim_idle: bool,
    pub(in crate::ui) accent_index: usize,
    pub(in crate::ui) use_square_font: bool,
    pub(in crate::ui) scale: i32,
    pub(in crate::ui) show_ms: bool,
    pub(in crate::ui) running: bool,
    pub(in crate::ui) showing_latest: bool,
    pub(in crate::ui) breakdown: Option<String>,
    pub(in crate::ui) history_secs: [Option<u64>; 3],
}

#[derive(PartialEq, Eq)]
pub(in crate::ui) struct PabloRenderKey {
    pub(in crate::ui) backdrop: PabloBackdropKey,
    pub(in crate::ui) studio: bool,
    pub(in crate::ui) enabled: bool,
    pub(in crate::ui) time_text: String,
    pub(in crate::ui) pos: (i32, i32),
    pub(in crate::ui) game: Option<WindowRect>,
    pub(in crate::ui) desktop: (i32, i32, i32, i32),
    pub(in crate::ui) timer_default_pos: bool,
}

#[derive(PartialEq, Eq)]
pub(in crate::ui) struct SwfPartyRenderKey {
    pub(in crate::ui) theme: UiTheme,
    pub(in crate::ui) lang: UiLang,
    pub(in crate::ui) optical: bool,
    pub(in crate::ui) studio: bool,
    pub(in crate::ui) edit_mode: bool,
    pub(in crate::ui) preview: bool,
    pub(in crate::ui) enabled: bool,
    pub(in crate::ui) pos: (i32, i32, i32),
    pub(in crate::ui) game: Option<WindowRect>,
    pub(in crate::ui) desktop: (i32, i32, i32, i32),
    pub(in crate::ui) swf_sig: u64,
}

#[derive(PartialEq, Eq)]
pub(in crate::ui) struct TpRenderKey {
    pub(in crate::ui) theme: UiTheme,
    pub(in crate::ui) lang: UiLang,
    pub(in crate::ui) optical: bool,
    pub(in crate::ui) studio: bool,
    pub(in crate::ui) enabled: bool,
    pub(in crate::ui) edit_override: bool,
    pub(in crate::ui) size_mode: i32,
    pub(in crate::ui) position_mode: i32,
    pub(in crate::ui) pos: (i32, i32, i32),
    pub(in crate::ui) game: Option<GameViewport>,
    pub(in crate::ui) desktop: (i32, i32, i32, i32),
    pub(in crate::ui) hud_scale: i32,
    pub(in crate::ui) excl: bool,
    pub(in crate::ui) tp_sig: u64,
}

impl MapRequests {
    pub(in crate::ui) fn begin(&mut self) -> u64 {
        self.generation += 1;
        self.pending = true;
        self.generation
    }

    pub(in crate::ui) fn finish(&mut self, generation: u64) -> bool {
        if self.generation != generation || !self.pending {
            return false;
        }
        self.pending = false;
        true
    }

    pub(in crate::ui) fn invalidate(&mut self) {
        self.generation += 1;
        self.pending = false;
    }
}

/// Non-blocking coalescing background config writer so `SharedRuntime::save_config()` NEVER holds
/// the global `shared` mutex across double-`fsync` or Windows Defender retry sleeps (~50-450ms),
/// while `io_lock` strictly serializes disk writes between the background thread and `flush_sync`!
pub(in crate::ui) struct ConfigSaverInner {
    pub(in crate::ui) pending: Option<Config>,
    pub(in crate::ui) last_err: Option<String>,
    pub(in crate::ui) shutdown: bool,
    pub(in crate::ui) in_flight: bool,
}

#[derive(Clone)]
pub(in crate::ui) struct ConfigSaver {
    pub(in crate::ui) state: Arc<(Mutex<ConfigSaverInner>, Condvar)>,
    pub(in crate::ui) io_lock: Arc<Mutex<()>>,
}

impl ConfigSaver {
    pub(in crate::ui) fn new() -> Self {
        let state = Arc::new((
            Mutex::new(ConfigSaverInner {
                pending: None,
                last_err: None,
                shutdown: false,
                in_flight: false,
            }),
            Condvar::new(),
        ));
        let io_lock = Arc::new(Mutex::new(()));
        let saver = Self { state, io_lock };
        #[cfg(not(test))]
        {
            let worker = saver.clone();
            std::thread::spawn(move || {
                crate::set_background_thread_priority(true);
                let (lock, cvar) = &*worker.state;
                loop {
                    let mut g = lock.lock().unwrap_or_else(|e| e.into_inner());
                    while g.pending.is_none() && !g.shutdown {
                        g = cvar.wait(g).unwrap_or_else(|e| e.into_inner());
                    }
                    if g.pending.is_none() && g.shutdown {
                        break;
                    }
                    // Never wait for io_lock while holding the state lock.
                    drop(g);
                    if worker.write_pending_with(|cfg| cfg.save()) {
                        crate::ui::notify_ui_repaint_if_visible();
                    }
                }
            });
        }
        saver
    }

    fn write_pending_with(&self, save: impl FnOnce(Config) -> Result<(), String>) -> bool {
        // Take the snapshot only under the same lock as flush_sync. A wakeup is
        // advisory: a final flush may already have superseded the queued value.
        let _io = self.io_lock.lock().unwrap_or_else(|e| e.into_inner());
        let (lock, cvar) = &*self.state;
        let cfg = {
            let mut g = lock.lock().unwrap_or_else(|e| e.into_inner());
            let Some(cfg) = g.pending.take() else { return false };
            g.in_flight = true;
            cfg
        };
        let err = save(cfg).err();
        let mut g = lock.lock().unwrap_or_else(|e| e.into_inner());
        let changed = g.last_err != err;
        g.last_err = err;
        g.in_flight = false;
        cvar.notify_all();
        changed
    }

    pub(in crate::ui) fn seed_error(&self, err: Option<String>) {
        if let Ok(mut g) = self.state.0.lock() {
            g.last_err = err;
        }
    }

    pub(in crate::ui) fn has_pending_or_inflight(&self) -> bool {
        self.state
            .0
            .lock()
            .ok()
            .is_some_and(|g| g.pending.is_some() || g.in_flight)
    }

    pub(in crate::ui) fn enqueue(&self, mut cfg: Config) -> Option<String> {
        cfg.sync_active_profile_snapshot();
        #[cfg(test)]
        {
            let _io = self.io_lock.lock().unwrap_or_else(|e| e.into_inner());
            let err = cfg.save().err();
            if let Ok(mut g) = self.state.0.lock() {
                g.last_err = err.clone();
            }
            return err;
        }
        #[cfg(not(test))]
        {
            let (lock, cvar) = &*self.state;
            let mut g = lock.lock().unwrap_or_else(|e| e.into_inner());
            if g.shutdown {
                return g.last_err.clone();
            }
            g.pending = Some(cfg);
            let prev_err = g.last_err.clone();
            cvar.notify_one();
            prev_err
        }
    }

    pub(in crate::ui) fn last_error(&self) -> Option<String> {
        self.state.0.lock().ok().and_then(|g| g.last_err.clone())
    }

    pub(in crate::ui) fn wait_idle(&self, shutdown: bool) {
        let (lock, cvar) = &*self.state;
        let mut g = lock.lock().unwrap_or_else(|e| e.into_inner());
        if shutdown {
            g.shutdown = true;
            cvar.notify_all();
        }
        while g.pending.is_some() || g.in_flight {
            g = cvar.wait(g).unwrap_or_else(|e| e.into_inner());
        }
        drop(g);
        drop(self.io_lock.lock().unwrap_or_else(|e| e.into_inner()));
    }

    pub(in crate::ui) fn flush_sync(&self, cfg: Config, shutdown: bool) -> Result<(), String> {
        self.flush_with(cfg, shutdown, |cfg| cfg.save())
    }

    fn flush_with(
        &self,
        mut cfg: Config,
        shutdown: bool,
        save: impl FnOnce(Config) -> Result<(), String>,
    ) -> Result<(), String> {
        cfg.sync_active_profile_snapshot();
        // Serialize against any in-flight background `cfg.save()` via `io_lock` so an older
        // snapshot can NEVER race with or overwrite this final write!
        let _io = self.io_lock.lock().unwrap_or_else(|e| e.into_inner());
        if let Ok(mut g) = self.state.0.lock() {
            g.pending = None;
            g.shutdown |= shutdown;
            self.state.1.notify_all();
        }
        let res = save(cfg);
        if let Ok(mut g) = self.state.0.lock() {
            g.last_err = res.as_ref().err().cloned();
        }
        res
    }
}

pub(in crate::ui) struct RecoveredPabloHistory {
    pub(in crate::ui) op_seq: u64,
    pub(in crate::ui) history: crate::memes::PabloMatchHistory,
    pub(in crate::ui) local_to_disk_ids: HashMap<u64, u64>,
}

#[derive(Default)]
pub(in crate::ui) struct PabloHistorySaverInner {
    pub(in crate::ui) pending: Option<crate::memes::PabloMatchHistory>,
    pub(in crate::ui) pending_rev: u64,
    pub(in crate::ui) rev: u64,
    pub(in crate::ui) last_written_rev: u64,
    pub(in crate::ui) last_err: Option<String>,
    pub(in crate::ui) shutdown: bool,
    pub(in crate::ui) in_flight: bool,
    pub(in crate::ui) recovered_op_seq: u64,
    pub(in crate::ui) recovered_id_map: HashMap<u64, u64>,
    pub(in crate::ui) recovered_snapshot: Option<RecoveredPabloHistory>,
}

#[derive(Clone)]
pub(in crate::ui) struct PabloHistorySaver {
    pub(in crate::ui) state: Arc<(Mutex<PabloHistorySaverInner>, Condvar)>,
    pub(in crate::ui) io_lock: Arc<Mutex<()>>,
}

impl PabloHistorySaver {
    pub(in crate::ui) fn new() -> Self {
        let state = Arc::new((Mutex::new(PabloHistorySaverInner::default()), Condvar::new()));
        let io_lock = Arc::new(Mutex::new(()));
        let saver = Self { state, io_lock };
        #[cfg(not(test))]
        {
            let saver_for_io = saver.clone();
            Self::spawn_worker(saver.clone(), move |hist| {
                saver_for_io.save_with_recovery(hist, None)
            });
        }
        saver
    }

    fn spawn_worker(
        worker: Self,
        save: impl Fn(crate::memes::PabloMatchHistory) -> Result<(), String> + Send + 'static,
    ) {
        std::thread::spawn(move || {
            crate::set_background_thread_priority(true);
            let (lock, cvar) = &*worker.state;
            loop {
                let mut g = lock.lock().unwrap_or_else(|e| e.into_inner());
                while g.pending.is_none() && !g.shutdown {
                    g = cvar.wait(g).unwrap_or_else(|e| e.into_inner());
                }
                if g.pending.is_none() && g.shutdown {
                    break;
                }
                drop(g);
                if worker.write_pending_with(&save) {
                    crate::ui::notify_ui_repaint_if_visible();
                }
            }
        });
    }

    #[cfg(test)]
    pub(in crate::ui) fn new_with_worker(
        save: impl Fn(crate::memes::PabloMatchHistory) -> Result<(), String> + Send + 'static,
    ) -> Self {
        let state = Arc::new((Mutex::new(PabloHistorySaverInner::default()), Condvar::new()));
        let io_lock = Arc::new(Mutex::new(()));
        let saver = Self { state, io_lock };
        Self::spawn_worker(saver.clone(), save);
        saver
    }

    fn save_with_recovery(
        &self,
        hist: crate::memes::PabloMatchHistory,
        custom_path: Option<&std::path::Path>,
    ) -> Result<(), String> {
        let path = custom_path
            .map(PathBuf::from)
            .unwrap_or_else(crate::memes::PabloMatchHistory::file_path);
        if hist.save_inhibited_read_error {
            let (min_op_seq, mut next_id_map) = self
                .state
                .0
                .lock()
                .map(|g| (g.recovered_op_seq, g.recovered_id_map.clone()))
                .unwrap_or_default();
            let op_seq = hist.last_recovery_op_seq();
            let reconciled = hist.reconcile_inhibited_for_save_since_with_map(
                &path,
                min_op_seq,
                &mut next_id_map,
            )?;
            reconciled.save_to(&path)?;
            if let Ok(mut g) = self.state.0.lock() {
                g.recovered_op_seq = g.recovered_op_seq.max(op_seq);
                g.recovered_id_map = next_id_map.clone();
                g.recovered_snapshot = Some(RecoveredPabloHistory {
                    op_seq: g.recovered_op_seq,
                    history: reconciled,
                    local_to_disk_ids: next_id_map,
                });
            }
            Ok(())
        } else {
            hist.save_to(&path)
        }
    }

    fn write_pending_with(
        &self,
        save: impl FnOnce(crate::memes::PabloMatchHistory) -> Result<(), String>,
    ) -> bool {
        let _io = self.io_lock.lock().unwrap_or_else(|e| e.into_inner());
        let (lock, cvar) = &*self.state;
        let (hist, pending_rev) = {
            let mut g = lock.lock().unwrap_or_else(|e| e.into_inner());
            let Some(hist) = g.pending.take() else { return false };
            let rev = g.pending_rev;
            g.in_flight = true;
            (hist, rev)
        };
        let had_recovered_before = self.has_recovered_snapshot();
        let err = save(hist).err();
        let mut g = lock.lock().unwrap_or_else(|e| e.into_inner());
        let changed = g.last_err != err || (!had_recovered_before && g.recovered_snapshot.is_some());
        g.last_err = err;
        if g.last_err.is_none() {
            g.last_written_rev = g.last_written_rev.max(pending_rev);
        }
        g.in_flight = false;
        cvar.notify_all();
        changed
    }

    pub(in crate::ui) fn current_rev(&self) -> u64 {
        self.state.0.lock().map(|g| g.rev).unwrap_or(0)
    }

    pub(in crate::ui) fn has_recovered_snapshot(&self) -> bool {
        self.state
            .0
            .lock()
            .ok()
            .is_some_and(|g| g.recovered_snapshot.is_some())
    }

    pub(in crate::ui) fn take_recovered_snapshot(&self) -> Option<RecoveredPabloHistory> {
        self.state
            .0
            .lock()
            .ok()
            .and_then(|mut g| g.recovered_snapshot.take())
    }

    pub(in crate::ui) fn has_pending_or_inflight(&self) -> bool {
        self.state
            .0
            .lock()
            .ok()
            .is_some_and(|g| g.pending.is_some() || g.in_flight)
    }

    pub(in crate::ui) fn last_error(&self) -> Option<String> {
        self.state.0.lock().ok().and_then(|g| g.last_err.clone())
    }

    pub(in crate::ui) fn enqueue(&self, hist: crate::memes::PabloMatchHistory) -> Option<String> {
        let (lock, cvar) = &*self.state;
        let mut g = lock.lock().unwrap_or_else(|e| e.into_inner());
        if g.shutdown {
            return g.last_err.clone();
        }
        g.rev = g.rev.wrapping_add(1).max(1);
        g.pending_rev = g.rev;
        g.pending = Some(hist);
        let prev_err = g.last_err.clone();
        cvar.notify_one();
        prev_err
    }

    #[cfg(test)]
    pub(in crate::ui) fn enqueue_to(
        &self,
        hist: crate::memes::PabloMatchHistory,
        path: Option<&std::path::Path>,
    ) -> Option<String> {
        let path = path?;
        let _io = self.io_lock.lock().unwrap_or_else(|e| e.into_inner());
        let write_rev = {
            let mut g = self.state.0.lock().unwrap_or_else(|e| e.into_inner());
            g.rev = g.rev.wrapping_add(1).max(1);
            g.rev
        };
        let err = self.save_with_recovery(hist, Some(path)).err();
        if let Ok(mut g) = self.state.0.lock() {
            g.last_err = err.clone();
            if err.is_none() {
                g.last_written_rev = g.last_written_rev.max(write_rev);
            }
        }
        err
    }

    pub(in crate::ui) fn wait_idle(&self, shutdown: bool) {
        let (lock, cvar) = &*self.state;
        let mut g = lock.lock().unwrap_or_else(|e| e.into_inner());
        if shutdown {
            g.shutdown = true;
            cvar.notify_all();
        }
        while g.pending.is_some() || g.in_flight {
            g = cvar.wait(g).unwrap_or_else(|e| e.into_inner());
        }
        drop(g);
        drop(self.io_lock.lock().unwrap_or_else(|e| e.into_inner()));
    }

    pub(in crate::ui) fn flush_sync_rev(
        &self,
        hist: crate::memes::PabloMatchHistory,
        expected_rev: u64,
        shutdown: bool,
        custom_path: Option<&std::path::Path>,
    ) -> Result<(), String> {
        self.flush_with_rev(hist, expected_rev, shutdown, |h| {
            self.save_with_recovery(h, custom_path)
        })
    }

    #[cfg(test)]
    fn flush_with(
        &self,
        hist: crate::memes::PabloMatchHistory,
        shutdown: bool,
        save: impl FnOnce(crate::memes::PabloMatchHistory) -> Result<(), String>,
    ) -> Result<(), String> {
        self.flush_with_rev(hist, self.current_rev(), shutdown, save)
    }

    fn flush_with_rev(
        &self,
        hist: crate::memes::PabloMatchHistory,
        expected_rev: u64,
        shutdown: bool,
        save: impl FnOnce(crate::memes::PabloMatchHistory) -> Result<(), String>,
    ) -> Result<(), String> {
        let _io = self.io_lock.lock().unwrap_or_else(|e| e.into_inner());
        let to_write = {
            let mut g = self.state.0.lock().unwrap_or_else(|e| e.into_inner());
            g.shutdown |= shutdown;
            self.state.1.notify_all();
            if g.pending.is_some() && g.pending_rev > expected_rev {
                // A strictly newer revision was enqueued after the caller cloned `hist`:
                // never clobber it with the stale snapshot; persist the newer pending revision.
                let newer = g.pending.take().unwrap();
                g.in_flight = true;
                Some((g.pending_rev, newer))
            } else if g.pending.is_some() {
                g.pending = None;
                let write_rev = expected_rev.max(g.rev);
                g.rev = write_rev;
                g.in_flight = true;
                Some((write_rev, hist))
            } else if g.last_written_rev > expected_rev
                || (expected_rev > 0 && g.last_written_rev == expected_rev && g.last_err.is_none())
            {
                // Background worker already persisted this or a strictly newer revision cleanly.
                None
            } else {
                let write_rev = expected_rev.max(g.rev);
                g.rev = write_rev;
                g.in_flight = true;
                Some((write_rev, hist))
            }
        };
        let Some((write_rev, hist_to_save)) = to_write else {
            let g = self.state.0.lock().unwrap_or_else(|e| e.into_inner());
            return match g.last_err.clone() {
                Some(err) => Err(err),
                None => Ok(()),
            };
        };
        let res = save(hist_to_save);
        if let Ok(mut g) = self.state.0.lock() {
            g.last_err = res.as_ref().err().cloned();
            if res.is_ok() {
                g.last_written_rev = g.last_written_rev.max(write_rev);
            }
            g.in_flight = false;
            self.state.1.notify_all();
        }
        res
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(in crate::ui) enum MatchMapSource {
    /// Confirmed current-match map from local Intro/manual OCR, Tab scoreboard OCR, or SWF `from_intro: true`.
    Confirmed,
    /// Unconfirmed SWF map update (`from_intro: false` manual pick / SyncReq reply or welcome snapshot).
    SwfUnconfirmed,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(in crate::ui) enum PositionUndoKind {
    Move,
    Reset,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(in crate::ui) enum PositionUndoPayload {
    Move(Vec<crate::config::SingleOverlayPosState>),
    Reset {
        target: super::feature_search::PendingPositionReset,
        snapshot: crate::config::OverlayPositionsSnapshot,
    },
}

#[derive(Debug, Clone)]
pub(in crate::ui) struct PositionUndoRecord {
    pub(in crate::ui) profile: Option<ModeProfileId>,
    pub(in crate::ui) payload: PositionUndoPayload,
}

pub struct SharedRuntime {
    pub cfg: Config,
    pub(in crate::ui) config_saver: ConfigSaver,
    pub timer: OneVOneLogic,
    pub chase_timer: ChaseTimerState,
    pub pablo_history: crate::memes::PabloMatchHistory,
    pub(in crate::ui) pablo_history_saver: PabloHistorySaver,
    pub(in crate::ui) pablo_history_save_error: Option<String>,
    pub(in crate::ui) current_match_map: Option<crate::memes::MatchMapName>,
    pub(in crate::ui) current_match_map_source: Option<MatchMapSource>,
    pub(in crate::ui) current_match_started_unix: Option<u64>,
    #[cfg(test)]
    pub(in crate::ui) pablo_history_path: Option<PathBuf>,
    pub(in crate::ui) hex: HexTracker,
    pub ds: DsTracker,
    pub tp: TeammatePerksState,
    pub(in crate::ui) latest_tp_hud: Option<(TabRevision, Frame, i32, Vec<(i32, i32, i32, i32)>)>,
    pub(in crate::ui) tp_overlay_rects: Vec<(i32, i32, i32, i32)>,
    pub(in crate::ui) ds_overlay_rects: Vec<(i32, i32, i32, i32)>,
    pub(in crate::ui) hex_overlay_rect: Option<(i32, i32, i32, i32)>,
    pub(in crate::ui) swf_overlay_rect: Option<(i32, i32, i32, i32)>,
    pub(in crate::ui) bar_overlay_rects: Vec<(i32, i32, i32, i32)>,
    pub chase_detector: ChaseDetector,
    pub diag_log: DiagLog,
    pub map_catalog: MapCatalog,
    pub(in crate::ui) map_index_refreshing: bool,
    pub(in crate::ui) map_index_status: Option<String>,
    pub(in crate::ui) config_save_error: Option<String>,
    pub(in crate::ui) overlay_error: Option<String>,
    pub(in crate::ui) optical_status: String,
    pub loaded_map: Option<LoadedMapImage>,
    pub(in crate::ui) unavailable_map_name: Option<String>,
    pub(in crate::ui) map_from_startup: bool,
    pub(in crate::ui) map_from_intro: bool,
    pub(in crate::ui) map_requests: MapRequests,
    pub(in crate::ui) loaded_portrait: Option<StreakPortrait>,
    pub(in crate::ui) portrait_gen: u64,
    pub(in crate::ui) portrait_status: String,
    pub bw_preview: Option<BloodwebPreview>,
    pub bulk_dl: BulkDownloadState,
    pub(in crate::ui) hud_view: Option<WindowRect>,
    pub(in crate::ui) last_dbd_window: Option<WindowRect>,
    pub(in crate::ui) detected_hud_scale_pct: Option<i32>,
    pub(in crate::ui) vision_revision: u64,
    pub(in crate::ui) hex_revision: u64,
    pub using_dxgi: bool,
    pub dbd_running: bool,
    pub dbd_foreground: bool,
    pub(in crate::ui) dbd_unfocused_since: Option<Instant>,
    pub ocr_languages: Vec<String>,
    pub ocr_native_languages: Vec<String>,
    pub ocr_initialized: bool,
    pub ocr_using_builtin: bool,
    pub ocr_builtin_supplement: bool,
    pub ocr_builtin_status: crate::vision::BuiltinOcrStatus,
    pub ocr_reload_gen: u64,
    pub ocr_status: String,
    pub force_ocr_now: bool,
    pub(in crate::ui) manual_ocr_at: Option<Instant>,
    pub match_state: MatchState,
    pub swf: crate::swf::SwfManager,
    pub map_pins: crate::swf::MapPinStore,
    pub preview_map_pins: crate::swf::MapPinStore,
    pub(in crate::ui) swf_room_map_gen: u64,
    pub(in crate::ui) pending_pin_removes: Vec<String>,
    pub(in crate::ui) pending_pin_republish: bool,
    pub tactical_pin_kind: crate::swf::SwfMapPinKind,
    pub(in crate::ui) tactical_map_open: bool,
    pub(in crate::ui) tactical_map_open_preview: bool,
    pub(in crate::ui) tactical_map_request_open: Option<bool>,
    pub(in crate::ui) tactical_map_request_close: bool,
    pub hotkey_editing: bool,
    pub tutorial_open: bool,
    pub ui_search_open: bool,
    pub layout_studio_mode: bool,
    pub(in crate::ui) desktop_shortcut_status: Option<crate::desktop_shortcut::ShortcutStatus>,
    pub(in crate::ui) desktop_shortcut_syncing: bool,
    pub(in crate::ui) desktop_shortcut_note: Option<(bool, String)>,
    pub crosshair_bounds: (i32, i32, i32, i32),
    pub crosshair_hold_active: bool,
    pub streak_screenshot_requested: bool,
    pub streak_screenshots: Vec<PathBuf>,
    pub last_streak_screenshot: Option<PathBuf>,
    pub streak_screenshot_status: String,
    pub(in crate::ui) diag_force_recover_seq: u64,
    pub(in crate::ui) diag_force_dxgi_reset_seq: u64,
    pub(in crate::ui) diag_compat_legacy_mode: bool,
    pub(in crate::ui) diag_test_overlay_until: Option<Instant>,
    pub(in crate::ui) diag_host_telemetry: crate::overlay::OverlayHostTelemetry,
    pub(in crate::ui) diag_capture: crate::capture::CaptureDiagSnapshot,
    pub(in crate::ui) tab_hides_perks: bool,
    pub(in crate::ui) hud_self_occluded: bool,
    pub(in crate::ui) last_tab_capture_failed: bool,
    pub(in crate::ui) position_undo_stack: Vec<PositionUndoRecord>,
    pub overlays_dirty: bool,
    pub(in crate::ui) tp_dirty: bool,
}

impl SharedRuntime {
    pub const PABLO_POST_MATCH_CLEAR_DELAY: Duration = MatchState::PABLO_POST_MATCH_CLEAR_DELAY;

    pub(in crate::ui) fn new(
        cfg: Config,
        root: &std::path::Path,
        map_catalog: MapCatalog,
        loaded_portrait: Option<StreakPortrait>,
    ) -> Self {
        let hidden_by_endgame_at = (cfg.map_hidden && cfg.map_auto_hidden).then(Instant::now);
        let mut ds = DsTracker::new();
        ds.set_duration_sec(cfg.ds_duration_sec);
        let initial_screenshots = scan_recent_streak_screenshots();
        let last_screenshot = initial_screenshots.first().cloned();
        #[cfg(not(test))]
        let pablo_history = crate::memes::PabloMatchHistory::load();
        #[cfg(test)]
        let pablo_history = crate::memes::PabloMatchHistory::new();
        Self {
            cfg,
            config_saver: ConfigSaver::new(),
            timer: OneVOneLogic::new(),
            chase_timer: ChaseTimerState::new(),
            pablo_history,
            pablo_history_saver: PabloHistorySaver::new(),
            pablo_history_save_error: None,
            current_match_map: None,
            current_match_map_source: None,
            current_match_started_unix: None,
            #[cfg(test)]
            pablo_history_path: None,
            hex: HexTracker::default(),
            ds,
            tp: TeammatePerksState::new(),
            latest_tp_hud: None,
            tp_overlay_rects: Vec::new(),
            ds_overlay_rects: Vec::new(),
            hex_overlay_rect: None,
            swf_overlay_rect: None,
            bar_overlay_rects: Vec::new(),
            chase_detector: ChaseDetector::load(root),
            diag_log: DiagLog::new(),
            map_catalog,
            map_index_refreshing: false,
            map_index_status: None,
            config_save_error: None,
            overlay_error: None,
            optical_status: String::new(),
            loaded_map: None,
            unavailable_map_name: None,
            map_from_startup: false,
            map_from_intro: false,
            map_requests: MapRequests::default(),
            loaded_portrait,
            portrait_gen: 0,
            portrait_status: String::new(),
            bw_preview: None,
            bulk_dl: BulkDownloadState::default(),
            hud_view: None,
            last_dbd_window: None,
            detected_hud_scale_pct: None,
            vision_revision: 0,
            hex_revision: 0,
            using_dxgi: false,
            dbd_running: false,
            dbd_foreground: false,
            dbd_unfocused_since: None,
            ocr_languages: Vec::new(),
            ocr_native_languages: Vec::new(),
            ocr_initialized: false,
            ocr_using_builtin: false,
            ocr_builtin_supplement: false,
            ocr_builtin_status: crate::vision::BuiltinOcrStatus::Idle,
            ocr_reload_gen: 0,
            ocr_status: "Готов (Windows WinRT OCR)".into(),
            force_ocr_now: false,
            manual_ocr_at: None,
            match_state: MatchState::new(hidden_by_endgame_at),
            swf: crate::swf::SwfManager::new(),
            map_pins: crate::swf::MapPinStore::new(),
            preview_map_pins: crate::swf::MapPinStore::new(),
            swf_room_map_gen: 0,
            pending_pin_removes: Vec::new(),
            pending_pin_republish: false,
            tactical_pin_kind: crate::swf::SwfMapPinKind::Killer,
            tactical_map_open: false,
            tactical_map_open_preview: false,
            tactical_map_request_open: None,
            tactical_map_request_close: false,
            hotkey_editing: false,
            tutorial_open: false,
            ui_search_open: false,
            layout_studio_mode: false,
            desktop_shortcut_status: None,
            desktop_shortcut_syncing: false,
            desktop_shortcut_note: None,
            crosshair_bounds: crosshair_target_bounds(None, 0),
            crosshair_hold_active: false,
            streak_screenshot_requested: false,
            streak_screenshots: initial_screenshots,
            last_streak_screenshot: last_screenshot,
            streak_screenshot_status: String::new(),
            diag_force_recover_seq: 0,
            diag_force_dxgi_reset_seq: 0,
            diag_compat_legacy_mode: false,
            diag_test_overlay_until: None,
            diag_host_telemetry: crate::overlay::OverlayHostTelemetry::default(),
            diag_capture: crate::capture::CaptureDiagSnapshot::default(),
            tab_hides_perks: false,
            hud_self_occluded: false,
            last_tab_capture_failed: false,
            position_undo_stack: Vec::new(),
            overlays_dirty: true,
            tp_dirty: false,
        }
    }

    pub(in crate::ui) fn wants_map_acquisition(&self) -> bool {
        self.cfg.map.enabled || (self.cfg.swf_sync_pins && self.swf.is_connected())
    }

    pub(in crate::ui) fn has_confirmed_current_match_map(&self) -> bool {
        self.current_match_map.is_some()
            && self.current_match_map_source == Some(MatchMapSource::Confirmed)
    }

    /// True when Pablo is enabled without the Map overlay and still needs a confirmed match map
    /// name (or has an active missed-endgame gap) for Match History without loading diagrams.
    pub(in crate::ui) fn wants_pablo_map_name_ocr_at(&self, at: Instant) -> bool {
        self.cfg.chase_timer.enabled
            && self.cfg.map_auto_detect
            && (!self.has_confirmed_current_match_map()
                || self.match_state.hud_absent_since().is_some()
                || self.has_recent_new_match_gap(at)
                || self.is_new_match_intro(at))
    }

    #[cfg(test)]
    pub(in crate::ui) fn wants_pablo_map_name_ocr(&self) -> bool {
        self.wants_pablo_map_name_ocr_at(Instant::now())
    }

    pub(in crate::ui) fn pablo_needs_endgame_cleanup(&self) -> bool {
        (self.cfg.chase_timer.enabled
            && self.chase_timer.has_recorded_data()
            && self.match_state.pablo_clear_due_at.is_none())
            || self.chase_timer.has_unfinalized_match_chases()
            || self.chase_timer.records_for_match()
    }

    pub(in crate::ui) fn unix_sec_for_instant(at: Instant) -> u64 {
        let now_unix = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_secs());
        now_unix.saturating_sub(at.elapsed().as_secs())
    }

    pub(in crate::ui) fn ensure_current_match_started(&mut self) {
        let now_unix = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_secs());
        self.ensure_current_match_started_at(now_unix);
    }

    pub(in crate::ui) fn ensure_current_match_started_at(&mut self, unix_sec: u64) {
        if unix_sec > 0 {
            self.current_match_started_unix.get_or_insert(unix_sec);
        }
    }

    pub(in crate::ui) fn on_live_match_hud_confirmed(&mut self, at: Instant) {
        if self.match_state.in_match_hud_visible() {
            self.ensure_current_match_started_at(Self::unix_sec_for_instant(at));
            if self.dbd_running && self.chase_timer.promote_manual_for_match() {
                if let Some(chase_unix) = self.chase_timer.started_unix_sec() {
                    if chase_unix > 0 {
                        self.current_match_started_unix = Some(
                            self.current_match_started_unix
                                .map_or(chase_unix, |cur| cur.min(chase_unix)),
                        );
                    }
                }
                self.overlays_dirty = true;
            }
        }
    }

    #[cfg(test)]
    pub(in crate::ui) fn set_current_match_map(&mut self, map: Option<crate::memes::MatchMapName>) {
        let _ = self.set_current_match_map_with_source(map, MatchMapSource::Confirmed);
    }

    pub(in crate::ui) fn set_current_match_map_with_source(
        &mut self,
        map: Option<crate::memes::MatchMapName>,
        source: MatchMapSource,
    ) -> bool {
        let Some(map) = map else {
            return false;
        };
        if source == MatchMapSource::SwfUnconfirmed && self.has_confirmed_current_match_map() {
            return false;
        }
        self.current_match_map = Some(map);
        self.current_match_map_source = Some(source);
        if source == MatchMapSource::Confirmed || self.match_state.in_match_hud_visible() {
            self.ensure_current_match_started();
        }
        true
    }

    pub(in crate::ui) fn sync_recovered_pablo_history(&mut self) -> bool {
        self.sync_recovered_pablo_history_with_map().is_some()
    }

    fn sync_recovered_pablo_history_with_map(&mut self) -> Option<HashMap<u64, u64>> {
        let RecoveredPabloHistory {
            op_seq,
            mut history,
            mut local_to_disk_ids,
        } = self.pablo_history_saver.take_recovered_snapshot()?;
        if self.pablo_history.save_inhibited_read_error {
            self.pablo_history.replay_ops_since_with_map(
                &mut history,
                op_seq,
                &mut local_to_disk_ids,
            );
            self.pablo_history = history;
            self.pablo_history_save_error = self.pablo_history_saver.last_error();
            return Some(local_to_disk_ids);
        }
        None
    }

    pub(in crate::ui) fn save_pablo_history(&mut self) {
        #[cfg(not(test))]
        {
            self.pablo_history_save_error = self
                .pablo_history_saver
                .enqueue(self.pablo_history.clone());
        }
        #[cfg(test)]
        {
            self.pablo_history_save_error = self
                .pablo_history_saver
                .enqueue_to(self.pablo_history.clone(), self.pablo_history_path.as_deref());
            self.sync_recovered_pablo_history();
        }
    }

    fn finalize_pablo_match_with(
        &mut self,
        chases: Vec<crate::memes::ChaseResult>,
        earliest_chase_unix: Option<u64>,
    ) -> bool {
        self.sync_recovered_pablo_history();
        let map = self.current_match_map.take();
        self.current_match_map_source = None;
        let started_unix = self.current_match_started_unix.take();
        if chases.is_empty() {
            return false;
        }
        let played_at = started_unix
            .or(earliest_chase_unix)
            .unwrap_or_else(|| {
                std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .map_or(0, |d| d.as_secs())
            });
        if self
            .pablo_history
            .record_match_at(played_at, map, &chases)
            .is_some()
        {
            self.save_pablo_history();
            return true;
        }
        false
    }

    /// Finalizes the current match's accepted Pablo chases into persistent Match History and
    /// resets the per-match map/chase buffer. Matches with zero accepted chases are not stored.
    pub(in crate::ui) fn finalize_current_pablo_match(&mut self) -> bool {
        let (chases, earliest_chase_unix) = self.chase_timer.take_match_chases_with_start_unix();
        self.finalize_pablo_match_with(chases, earliest_chase_unix)
    }

    pub(in crate::ui) fn delete_pablo_match(&mut self, id: u64) -> bool {
        let was_inhibited = self.pablo_history.save_inhibited_read_error;
        let effective_id = if was_inhibited {
            self.sync_recovered_pablo_history_with_map()
                .and_then(|id_map| id_map.get(&id).copied())
                .unwrap_or(id)
        } else {
            self.sync_recovered_pablo_history();
            id
        };
        if self.pablo_history.remove_match(effective_id) {
            self.save_pablo_history();
            true
        } else {
            false
        }
    }

    pub(in crate::ui) fn clear_pablo_match_history(&mut self) -> bool {
        self.sync_recovered_pablo_history();
        if self.pablo_history.clear() {
            self.save_pablo_history();
            true
        } else {
            false
        }
    }

    pub(in crate::ui) fn clone_pablo_history_saver_and_state(
        &self,
    ) -> (
        PabloHistorySaver,
        crate::memes::PabloMatchHistory,
        Option<PathBuf>,
        u64,
    ) {
        #[cfg(test)]
        let path = self.pablo_history_path.clone();
        #[cfg(not(test))]
        let path = None;
        (
            self.pablo_history_saver.clone(),
            self.pablo_history.clone(),
            path,
            self.pablo_history_saver.current_rev(),
        )
    }

    pub(in crate::ui) fn loaded_diagram_key(&self) -> String {
        self.loaded_map
            .as_ref()
            .map_or_else(String::new, crate::map_overlay::diagram_key_for_loaded_map)
    }

    pub(in crate::ui) fn loaded_map_pin_context(&self) -> Option<(String, String)> {
        let m = self.loaded_map.as_ref()?;
        let entry = self.map_catalog.by_file_path(&m.file_path);
        let name_en = entry.map_or(m.title.as_str(), |e| e.name_en.as_str());
        let realm = entry.map_or("", |e| e.realm.as_str());
        let map_id = crate::swf::canonical_pin_map_id(realm, name_en);
        let diagram_key = crate::map_overlay::diagram_key_for_loaded_map(m);
        Some((map_id, diagram_key))
    }

    pub(in crate::ui) fn enqueue_pin_remove_retry(&mut self, pin_id: String) {
        if pin_id.is_empty() {
            self.pending_pin_removes.clear();
            self.pending_pin_removes.push(String::new());
            return;
        }
        if self.pending_pin_removes.iter().any(|p| p.is_empty() || p == &pin_id) {
            return;
        }
        if self.pending_pin_removes.len() >= 32 {
            self.pending_pin_removes.remove(0);
        }
        self.pending_pin_removes.push(pin_id);
    }

    pub(in crate::ui) fn swf_roster_ids_and_legend(&self) -> (Vec<String>, Vec<(String, [u8; 3])>) {
        let snap = self.swf.snapshot();
        if (snap.is_connected() || snap.state == crate::swf::SwfConnState::Reconnecting)
            && !snap.members.is_empty()
        {
            let ids: Vec<String> = snap.members.iter().map(|m| m.peer_id.clone()).collect();
            let refs: Vec<&str> = ids.iter().map(String::as_str).collect();
            let legend = snap
                .members
                .iter()
                .map(|m| {
                    (
                        m.nick.clone(),
                        crate::swf::player_color_for_peer(&m.peer_id, &refs),
                    )
                })
                .collect();
            (ids, legend)
        } else {
            let nick = crate::swf::sanitize_nick(&self.cfg.swf_nick);
            (
                Vec::new(),
                vec![(nick, crate::swf::player_color_for_peer("", &[]))],
            )
        }
    }

    pub(in crate::ui) fn flush_pending_pin_removes(&mut self) {
        if !self.swf.is_connected() {
            return;
        }
        while let Some(next_id) = self.pending_pin_removes.first().cloned() {
            if self.swf.publish_map_pin_remove(next_id) {
                self.pending_pin_removes.remove(0);
            } else {
                break;
            }
        }
    }

    #[cfg(test)]
    pub(in crate::ui) fn place_local_map_pin(
        &mut self,
        kind: crate::swf::SwfMapPinKind,
        x: f32,
        y: f32,
        now: Instant,
    ) {
        let from_preview = self.tactical_map_open_preview;
        self.place_local_map_pin_for(kind, x, y, now, from_preview);
    }

    pub(in crate::ui) fn place_local_map_pin_for(
        &mut self,
        kind: crate::swf::SwfMapPinKind,
        x: f32,
        y: f32,
        now: Instant,
        from_preview: bool,
    ) {
        self.tactical_pin_kind = kind;
        let nick = crate::swf::sanitize_nick(&self.cfg.swf_nick);
        let ttl_sec = if self.cfg.swf_map_ping_permanent {
            crate::swf::PERMANENT_MAP_PIN_TTL_SEC
        } else {
            self.cfg.swf_map_ping_ttl_sec.clamp(
                i32::from(crate::swf::MIN_MAP_PIN_TTL_SEC),
                i32::from(crate::swf::MAX_MAP_PIN_TTL_SEC),
            ) as u16
        };
        // Findings #5 & #7: Preview sessions and fictitious placeholder grids (no real loaded map)
        // MUST stay strictly isolated in `preview_map_pins` and NEVER enter live SWF sync!
        let live_map_ctx = if from_preview {
            None
        } else {
            self.loaded_map_pin_context()
        };
        let Some((map_id, diagram_key)) = live_map_ctx else {
            let _ = self.preview_map_pins.add_local_pin(
                crate::swf::LOCAL_PREVIEW_PEER_ID,
                &nick,
                kind,
                x,
                y,
                ttl_sec,
                0,
                0,
                "",
                "",
                now,
                &[],
            );
            return;
        };
        let (roster_ids, _) = self.swf_roster_ids_and_legend();
        let roster_refs: Vec<&str> = roster_ids.iter().map(String::as_str).collect();
        let connected = self.swf.is_connected();
        let reconnecting = !connected && self.swf.is_reconnecting();
        let in_room_session = connected || reconnecting;
        let local_pid = if in_room_session {
            self.swf.local_peer_id()
        } else {
            String::new()
        };
        let session_id = if in_room_session {
            self.swf.session_id()
        } else {
            0
        };
        let pin_gen = if in_room_session {
            self.swf_room_map_gen.max(1)
        } else {
            0
        };
        let (_, wire) = self.map_pins.add_local_pin(
            &local_pid,
            &nick,
            kind,
            x,
            y,
            ttl_sec,
            session_id,
            pin_gen,
            &map_id,
            &diagram_key,
            now,
            &roster_refs,
        );
        if self.cfg.swf_sync_pins {
            if connected {
                // Drain any queued removals (especially a wildcard clear-all) BEFORE publishing
                // this newer pin so delayed removals never erase newer placements remotely.
                self.flush_pending_pin_removes();
                if self.pending_pin_removes.iter().any(String::is_empty)
                    || !self.swf.publish_map_pin(wire)
                {
                    self.pending_pin_republish = true;
                }
            } else if reconnecting {
                self.pending_pin_republish = true;
            }
        }
        self.overlays_dirty = true;
    }

    #[cfg(test)]
    pub(in crate::ui) fn remove_local_map_pin(&mut self, pin_id: &str) -> bool {
        let from_preview = self.tactical_map_open_preview;
        self.remove_local_map_pin_for(pin_id, from_preview)
    }

    pub(in crate::ui) fn remove_local_map_pin_for(
        &mut self,
        pin_id: &str,
        from_preview: bool,
    ) -> bool {
        if from_preview {
            return self.preview_map_pins.remove_local_pin(pin_id).is_some();
        }
        if self.loaded_map.is_none() && self.preview_map_pins.remove_local_pin(pin_id).is_some() {
            return true;
        }
        if let Some(removed_id) = self.map_pins.remove_local_pin(pin_id) {
            if self.cfg.swf_sync_pins
                && (self.swf.is_connected() || self.swf.is_connecting_or_reconnecting())
                && (!self.swf.is_connected() || !self.swf.publish_map_pin_remove(removed_id.clone()))
            {
                self.enqueue_pin_remove_retry(removed_id);
            }
            self.overlays_dirty = true;
            true
        } else {
            self.preview_map_pins.remove_local_pin(pin_id).is_some()
        }
    }

    #[cfg(test)]
    pub(in crate::ui) fn clear_local_map_pins_for_tactical(&mut self) -> bool {
        let from_preview = self.tactical_map_open_preview;
        self.clear_local_map_pins_for_tactical_ctx(from_preview)
    }

    pub(in crate::ui) fn clear_local_map_pins_for_tactical_ctx(
        &mut self,
        from_preview: bool,
    ) -> bool {
        if from_preview || self.loaded_map.is_none() {
            return self.preview_map_pins.clear_local_pins();
        }
        let cleared_live = self.map_pins.clear_local_pins();
        if cleared_live {
            if self.cfg.swf_sync_pins
                && (self.swf.is_connected() || self.swf.is_connecting_or_reconnecting())
                && (!self.swf.is_connected() || !self.swf.publish_map_pin_remove(String::new()))
            {
                self.enqueue_pin_remove_retry(String::new());
            }
            self.overlays_dirty = true;
        }
        cleared_live
    }

    pub(in crate::ui) fn clear_local_map_pins(&mut self) -> bool {
        let cleared_preview = self.preview_map_pins.clear_local_pins();
        let cleared_live = self.map_pins.clear_local_pins();
        if cleared_live {
            if self.cfg.swf_sync_pins
                && (self.swf.is_connected() || self.swf.is_connecting_or_reconnecting())
                && (!self.swf.is_connected() || !self.swf.publish_map_pin_remove(String::new()))
            {
                self.enqueue_pin_remove_retry(String::new());
            }
            self.overlays_dirty = true;
        }
        cleared_preview || cleared_live
    }

    pub(in crate::ui) fn build_tactical_map_state(
        &self,
        now: Instant,
        game: Option<WindowRect>,
        opened_over_dbd: bool,
        opened_from_preview: bool,
    ) -> TacticalMapState {
        let active_game = self.hud_window(game);
        let menu_raw = crate::glass_scene::menu_hwnd().map_or(0, |h| h.0 as isize);
        let target_bounds = if active_game.is_some() {
            game_bounds(active_game)
        } else {
            crosshair_target_bounds(None, menu_raw)
        };
        let map_frame = self
            .loaded_map
            .as_ref()
            .map_or(0, |m| m.picture.playback(now).0);
        let map_title = self
            .loaded_map
            .as_ref()
            .map(|m| {
                self.map_catalog
                    .by_file_path(&m.file_path)
                    .map(|e| e.overlay_title_for(self.cfg.ui_lang))
                    .unwrap_or_else(|| m.title.clone())
            })
            .unwrap_or_else(|| {
                if opened_from_preview {
                    self.cfg
                        .ui_lang
                        .t("Предпросмотр карты", "Map Preview")
                        .to_string()
                } else {
                    self.cfg
                        .ui_lang
                        .t("Карта не выбрана", "No Map Loaded")
                        .to_string()
                }
            });
        let hotkey_label = self
            .cfg
            .hotkey("swf_map_ping")
            .unwrap_or("")
            .to_string();
        let hotkey_combo = if hotkey_label.is_empty() {
            None
        } else {
            KeyCombo::parse(&hotkey_label)
        };
        let (_, party_legend) = self.swf_roster_ids_and_legend();
        let use_preview_store = opened_from_preview || self.loaded_map.is_none();
        let (pins, incompatible_pin_count, own_pin_count) = if use_preview_store {
            (
                self.preview_map_pins.active_pins(now),
                0,
                self.preview_map_pins.own_active_count(now),
            )
        } else {
            let local_diag = self.loaded_diagram_key();
            let (views, incompat) = self.map_pins.active_pins_for_diagram(now, &local_diag);
            (views, incompat, self.map_pins.own_active_count(now))
        };

        TacticalMapState {
            theme: self.cfg.ui_theme,
            lang: self.cfg.ui_lang,
            map_title,
            map_image: self.loaded_map.clone(),
            map_frame,
            rotation: self.cfg.map_rotation,
            transparent_style: self.cfg.map_transparent_style,
            height_pct: self.cfg.swf_map_ping_height_pct,
            opacity_pct: self.cfg.swf_map_ping_opacity,
            hold_mode: self.cfg.swf_map_ping_hold_mode,
            pin_ttl_sec: self.cfg.swf_map_ping_ttl_sec.clamp(
                i32::from(crate::swf::MIN_MAP_PIN_TTL_SEC),
                i32::from(crate::swf::MAX_MAP_PIN_TTL_SEC),
            ) as u16,
            pin_permanent: self.cfg.swf_map_ping_permanent,
            close_on_place: self.cfg.swf_map_ping_close_on_place,
            clear_on_open: self.cfg.swf_map_ping_clear_on_open,
            opened_from_preview,
            hotkey_label,
            hotkey_combo,
            selected_kind: self.tactical_pin_kind,
            pins,
            own_pin_count,
            incompatible_pin_count,
            party_legend,
            target_bounds,
            opened_over_dbd,
            expected_dbd: opened_over_dbd.then(|| game.map(|w| (w.hwnd, w.pid))).flatten(),
            exclude_from_capture: self.cfg.exclude_from_capture,
        }
    }

    pub(in crate::ui) fn prepare_tactical_map_open(
        &mut self,
        now: Instant,
        game: Option<WindowRect>,
        opened_over_dbd: bool,
        opened_from_preview: bool,
    ) -> TacticalMapState {
        self.tactical_map_open = true;
        self.tactical_map_open_preview = opened_from_preview;
        self.build_tactical_map_state(now, game, opened_over_dbd, opened_from_preview)
    }

    pub(in crate::ui) fn request_overlay_recovery(&mut self) {
        self.diag_force_recover_seq = self.diag_force_recover_seq.wrapping_add(1);
        self.diag_force_dxgi_reset_seq = self.diag_force_dxgi_reset_seq.wrapping_add(1);
        self.last_tab_capture_failed = false;
        self.overlays_dirty = true;
    }

    pub(in crate::ui) fn trigger_diag_test_overlay(&mut self, duration: Duration) {
        self.diag_test_overlay_until = Some(Instant::now() + duration);
        self.overlays_dirty = true;
    }

    pub(in crate::ui) fn set_diag_compat_legacy_mode(&mut self, enabled: bool) {
        if self.diag_compat_legacy_mode != enabled {
            self.diag_compat_legacy_mode = enabled;
            self.overlays_dirty = true;
        }
    }

    pub(in crate::ui) fn refresh_streak_screenshots(&mut self) {
        self.streak_screenshots = scan_recent_streak_screenshots();
        if self.last_streak_screenshot.as_ref().is_none_or(|p| !p.is_file()) {
            self.last_streak_screenshot = self.streak_screenshots.first().cloned();
        }
    }

    pub(in crate::ui) fn optical_active(&self) -> bool {
        self.cfg.ui_theme.is_glass() && self.cfg.optical_streak
    }

    pub(in crate::ui) fn any_edit_mode(&self) -> bool {
        self.cfg.edit_mode || self.layout_studio_mode
    }

    /// Applies dragged overlay coordinates from HUD Editor / Move HUD, recording ONLY the
    /// affected widgets' pre-move state onto the unified `position_undo_stack` so Ctrl+Z never
    /// overwrites unrelated widgets or reverses off-screen recovery on other overlays.
    pub(in crate::ui) fn apply_overlay_moves(&mut self, moved: &[(OverlayId, i32, i32)]) -> bool {
        if moved.is_empty() {
            return false;
        }
        let mut before_slots: Vec<crate::config::SingleOverlayPosState> = Vec::new();
        for &(id, _, _) in moved {
            if let Some(slot) = crate::config::OverlayPosSlot::from_overlay_id(id) {
                if !before_slots.iter().any(|s| s.slot == slot) {
                    before_slots.push(self.cfg.capture_overlay_pos_slot(slot));
                }
            }
        }
        let safe_coord = |v: i32| if v == -1 { -2 } else { v };
        for &(id, x, y) in moved {
            let (sx, sy) = (safe_coord(x), safe_coord(y));
            match id {
                OverlayId::Timer => { self.cfg.timer.x = sx; self.cfg.timer.y = sy; }
                OverlayId::ChaseTimer => { self.cfg.chase_timer.x = sx; self.cfg.chase_timer.y = sy; }
                OverlayId::Map => { self.cfg.map.x = sx; self.cfg.map.y = sy; self.cfg.map_corner_preset = 0; }
                OverlayId::Ds => { self.cfg.ds.x = sx; self.cfg.ds.y = sy; self.cfg.ds_position_mode = 2; }
                OverlayId::TeammatePerks => { self.cfg.teammate_perks.x = sx; self.cfg.teammate_perks.y = sy; }
                OverlayId::Streak => { self.cfg.streak.x = sx; self.cfg.streak.y = sy; self.cfg.streak_anchor_right = false; }
                OverlayId::HexTracker => { self.cfg.hex_x = sx; self.cfg.hex_y = sy; }
                OverlayId::SwfParty => { self.cfg.swf_party.x = sx; self.cfg.swf_party.y = sy; }
                OverlayId::Crosshair | OverlayId::BloodwebPreview | OverlayId::DiagTest => {}
            }
        }
        before_slots.retain(|prev| self.cfg.capture_overlay_pos_slot(prev.slot) != *prev);
        if before_slots.is_empty() {
            return false;
        }
        self.push_position_undo(PositionUndoPayload::Move(before_slots));
        self.cfg.sync_active_profile_snapshot();
        crate::overlay::placement::invalidate_recorded_placements();
        self.overlays_dirty = true;
        self.save_config();
        true
    }

    fn push_position_undo(&mut self, payload: PositionUndoPayload) {
        const MAX_POSITION_UNDO: usize = 32;
        self.position_undo_stack.push(PositionUndoRecord {
            profile: self.cfg.active_profile,
            payload,
        });
        if self.position_undo_stack.len() > MAX_POSITION_UNDO {
            let drop_n = self.position_undo_stack.len() - MAX_POSITION_UNDO;
            self.position_undo_stack.drain(0..drop_n);
        }
    }

    pub(in crate::ui) fn push_reset_undo(
        &mut self,
        target: super::feature_search::PendingPositionReset,
        snapshot: crate::config::OverlayPositionsSnapshot,
    ) {
        self.push_position_undo(PositionUndoPayload::Reset { target, snapshot });
    }

    pub(in crate::ui) fn has_hud_move_undo(&self) -> bool {
        self.position_undo_stack
            .iter()
            .any(|r| r.profile == self.cfg.active_profile)
    }

    pub(in crate::ui) fn has_reset_undo_for(&self, profile: Option<ModeProfileId>) -> bool {
        self.position_undo_stack.iter().any(|r| {
            r.profile == profile && matches!(r.payload, PositionUndoPayload::Reset { .. })
        })
    }

    pub(in crate::ui) fn reset_undo_restores_slot(
        &self,
        profile: Option<ModeProfileId>,
        slot: crate::config::OverlayPosSlot,
    ) -> bool {
        self.position_undo_stack
            .iter()
            .rev()
            .find_map(|r| match (&r.payload, r.profile == profile) {
                (PositionUndoPayload::Reset { target, snapshot }, true) => Some((target, snapshot)),
                _ => None,
            })
            .is_some_and(|(target, snapshot)| {
                *target == super::feature_search::PendingPositionReset::Single(slot)
                    || snapshot.differs_on_slot(&self.cfg, slot)
            })
    }

    pub(in crate::ui) fn undo_last_position_action(&mut self) -> Option<PositionUndoKind> {
        #[cfg(not(test))]
        let monitors = crate::overlay::placement::cached_monitor_rects();
        #[cfg(test)]
        let monitors: Vec<crate::capture::MonitorSnap> = Vec::new();
        let target_rect = game_bounds(self.last_dbd_window);
        self.undo_last_position_action_with_monitors(&monitors, target_rect)
    }

    pub(in crate::ui) fn undo_last_position_action_with_monitors(
        &mut self,
        monitors: &[crate::capture::MonitorSnap],
        target_rect: (i32, i32, i32, i32),
    ) -> Option<PositionUndoKind> {
        let active = self.cfg.active_profile;
        while let Some(idx) = self
            .position_undo_stack
            .iter()
            .rposition(|r| r.profile == active)
        {
            let record = self.position_undo_stack.remove(idx);
            match record.payload {
                PositionUndoPayload::Move(states) => {
                    let mut changed = false;
                    let mut slots: Vec<crate::config::OverlayPosSlot> = Vec::with_capacity(states.len());
                    for st in &states {
                        if self.cfg.restore_overlay_pos_slot(st) {
                            changed = true;
                            slots.push(st.slot);
                        }
                    }
                    if changed {
                        if !monitors.is_empty() {
                            let recorded = crate::overlay::placement::recorded_placements_snapshot();
                            let _ = crate::overlay::placement::recover_offscreen_overlay_positions_for_slots(
                                &mut self.cfg,
                                monitors,
                                target_rect,
                                &recorded,
                                Some(&slots),
                            );
                        }
                        self.cfg.sync_active_profile_snapshot();
                        crate::overlay::placement::invalidate_recorded_placements();
                        self.overlays_dirty = true;
                        self.save_config();
                        return Some(PositionUndoKind::Move);
                    }
                }
                PositionUndoPayload::Reset { snapshot, .. } => {
                    if self.cfg.restore_overlay_positions(&snapshot) {
                        if !monitors.is_empty() {
                            let recorded = crate::overlay::placement::recorded_placements_snapshot();
                            let _ = crate::overlay::placement::recover_offscreen_overlay_positions_with_recorded(
                                &mut self.cfg,
                                monitors,
                                target_rect,
                                &recorded,
                            );
                        }
                        self.cfg.sync_active_profile_snapshot();
                        crate::overlay::placement::invalidate_recorded_placements();
                        self.overlays_dirty = true;
                        self.save_config();
                        return Some(PositionUndoKind::Reset);
                    }
                }
            }
        }
        None
    }

    /// Restores the most recent confirmed Reset Positions snapshot for the active profile
    /// (removing that Reset entry and any later moves stacked above it for the same profile).
    pub(in crate::ui) fn restore_last_reset_positions(&mut self) -> bool {
        #[cfg(not(test))]
        let monitors = crate::overlay::placement::cached_monitor_rects();
        #[cfg(test)]
        let monitors: Vec<crate::capture::MonitorSnap> = Vec::new();
        let target_rect = game_bounds(self.last_dbd_window);
        self.restore_last_reset_positions_with_monitors(&monitors, target_rect)
    }

    pub(in crate::ui) fn restore_last_reset_positions_with_monitors(
        &mut self,
        monitors: &[crate::capture::MonitorSnap],
        target_rect: (i32, i32, i32, i32),
    ) -> bool {
        let active = self.cfg.active_profile;
        while let Some(idx) = self.position_undo_stack.iter().rposition(|r| {
            r.profile == active && matches!(r.payload, PositionUndoPayload::Reset { .. })
        }) {
            let record = self.position_undo_stack.remove(idx);
            let mut i = idx;
            while i < self.position_undo_stack.len() {
                if self.position_undo_stack[i].profile == active {
                    self.position_undo_stack.remove(i);
                } else {
                    i += 1;
                }
            }
            if let PositionUndoPayload::Reset { snapshot, .. } = record.payload {
                if self.cfg.restore_overlay_positions(&snapshot) {
                    if !monitors.is_empty() {
                        let recorded = crate::overlay::placement::recorded_placements_snapshot();
                        let _ = crate::overlay::placement::recover_offscreen_overlay_positions_with_recorded(
                            &mut self.cfg,
                            monitors,
                            target_rect,
                            &recorded,
                        );
                    }
                    self.cfg.sync_active_profile_snapshot();
                    crate::overlay::placement::invalidate_recorded_placements();
                    self.overlays_dirty = true;
                    self.save_config();
                    return true;
                }
            }
        }
        false
    }

    pub(in crate::ui) fn clear_position_undo_for(&mut self, profile: Option<ModeProfileId>) {
        self.position_undo_stack.retain(|r| r.profile != profile);
    }

    pub(in crate::ui) fn schedule_pablo_post_match_clear(&mut self, now: Instant) {
        if self.chase_timer.has_recorded_data() {
            self.match_state
                .pablo_clear_due_at
                .get_or_insert(now + Self::PABLO_POST_MATCH_CLEAR_DELAY);
        }
    }

    pub(in crate::ui) fn flush_pending_pablo_clear_for_new_match(&mut self) -> bool {
        if self.match_state.pablo_clear_due_at.take().is_some() && !self.chase_timer.running {
            self.chase_timer.clear_live_display();
            self.overlays_dirty = true;
            return true;
        }
        false
    }

    pub(in crate::ui) fn poll_pablo_post_match_clear(&mut self, now: Instant) -> bool {
        if self.match_state.pablo_clear_due_at.is_some_and(|due| now >= due) {
            self.match_state.pablo_clear_due_at = None;
            if !self.chase_timer.running && self.chase_timer.has_recorded_data() {
                self.chase_timer.clear_live_display();
                self.overlays_dirty = true;
                return true;
            }
        }
        false
    }

    pub(in crate::ui) fn toggle_pablo_manual(&mut self) {
        let was_running = self.chase_timer.running;
        if !was_running {
            self.flush_pending_pablo_clear_for_new_match();
            let record_for_match = (self.dbd_running || self.match_state.in_match_hud_visible())
                && !self.match_state.is_confirmed_lobby();
            let promotable_for_match = self.dbd_running;
            self.chase_timer
                .toggle_manual_for_match_with_promote(record_for_match, promotable_for_match);
            if record_for_match {
                self.ensure_current_match_started();
            }
        } else if self.chase_timer.is_automatic() {
            let _ = self.stop_pablo_detection();
        } else {
            self.chase_timer
                .toggle_manual_for_match_with_promote(false, false);
            let _ = self.chase_detector.reset();
        }
        self.overlays_dirty = true;
    }

    #[cfg(test)]
    pub(in crate::ui) fn advance_match(&mut self) {
        self.overlays_dirty |= self.hex.clear();
        self.hex_revision = self.hex_revision.wrapping_add(1);
        self.match_state.advance_match();
        self.unavailable_map_name = None;
        self.current_match_map = None;
        self.current_match_map_source = None;
        self.current_match_started_unix = None;
        self.map_from_intro = false;
        self.latest_tp_hud = None;
        self.detected_hud_scale_pct = None;
    }

    pub(in crate::ui) fn show_map_unavailable(&mut self, name: &str) {
        self.ocr_status = format!("Карта {name} · схема среди выбранных авторов пока недоступна");
        self.unavailable_map_name = Some(name.to_string());
        self.map_from_intro = false;
        let had_map = self.loaded_map.take().is_some();
        if self.map_requests.pending || had_map {
            self.map_requests.invalidate();
        }
        self.overlays_dirty |= had_map;
    }

    #[cfg(test)]
    pub(in crate::ui) fn note_hud_visibility(&mut self, hud_vis: bool, now: Instant) {
        let obs = hud_vis.then(HudObservation::strong_4v1);
        let tr = self.match_state.observe_hud(obs, false, now);
        if tr.flush_pablo {
            self.flush_pending_pablo_clear_for_new_match();
        }
        if self.match_state.in_match_hud_visible() {
            self.on_live_match_hud_confirmed(now);
        }
    }

    pub(in crate::ui) fn has_non_hex_stale_match_state_for_intro(&self) -> bool {
        self.tp.has_any_match_state()
            || self.ds.has_any_match_state()
            || self.timer.auto_round_in_progress()
            || self.chase_detector.in_chase
            || self.chase_timer.has_unfinalized_match_chases()
            || self.chase_timer.records_for_match()
            || (self.current_match_map.is_some() && self.match_state.saw_hud_in_match())
            || (self.cfg.chase_timer.enabled && self.chase_timer.has_recorded_data())
    }

    pub(in crate::ui) fn has_stale_match_state_for_intro(&self) -> bool {
        self.has_non_hex_stale_match_state_for_intro() || self.hex.is_active()
    }

    pub(in crate::ui) fn needs_intro_cleanup_probe(&self) -> bool {
        self.match_state.needs_intro_cleanup_probe(
            self.cfg.map.enabled,
            self.has_stale_match_state_for_intro(),
            Instant::now(),
        )
    }

    pub(in crate::ui) fn has_recent_new_match_gap(&self, now: Instant) -> bool {
        self.match_state.has_recent_new_match_gap(now)
    }

    pub(in crate::ui) fn is_new_match_intro(&self, at: Instant) -> bool {
        self.match_state.is_new_match_intro(at)
    }

    pub(in crate::ui) fn confirm_new_map_intro(&mut self, at: Instant) {
        let tr = self.match_state.confirm_new_map_intro(at);
        // Only preserve post-floor pre-map Hexes when live Match B HUD is already visible;
        // missed-endgame cleanup from `HudAbsent >= 6s` / `Lobby` clears stale Match 1 Hexes.
        if tr.preserved_live_hud {
            self.overlays_dirty |= self.hex.clear_for_new_match_intro(tr.match_b_floor);
        } else {
            self.overlays_dirty |= self.hex.clear();
        }
        self.hex_revision = self.hex_revision.wrapping_add(1);
        // Never wipe perks that were read AFTER this new match's intro frame (e.g. player tapped Tab
        // immediately on spawn while map intro OCR was still running)!
        if !tr.preserve_tp {
            self.tp.clear_perks_for_new_match_intro(tr.preserved_live_hud);
        }
        self.ds.clear();
        self.overlays_dirty |= self.map_pins.clear_all();
        self.pending_pin_removes.clear();
        self.timer.cancel_auto_round_on_match_end();
        if tr.preserved_live_hud {
            let active_chase_is_match_b = self.chase_timer.running
                && self
                    .chase_timer
                    .started_at()
                    .is_some_and(|st| st >= tr.match_b_floor);
            let detector_chase_is_match_b = self.chase_detector.in_chase
                && self
                    .chase_detector
                    .chase_started_at
                    .is_some_and(|st| st >= tr.match_b_floor);
            if self.chase_timer.running && !active_chase_is_match_b {
                if self.chase_timer.is_automatic() && !detector_chase_is_match_b {
                    self.stop_pablo_detection();
                }
                self.chase_timer.finish();
            }
            if !detector_chase_is_match_b && self.chase_detector.in_chase {
                let _ = self.chase_detector.reset();
            }
            let (match_a_chases, match_a_unix, match_b_unix) =
                self.chase_timer.take_match_chases_before(tr.match_b_floor);
            self.finalize_pablo_match_with(match_a_chases, match_a_unix);
            let match_b_entered_at = match self.match_state.phase {
                crate::match_state::MatchPhase::InMatch { entered_at, .. } => entered_at.min(at),
                _ => at,
            };
            self.current_match_started_unix = match_b_unix
                .or_else(|| {
                    active_chase_is_match_b
                        .then(|| self.chase_timer.started_unix_sec())
                        .flatten()
                })
                .or_else(|| Some(Self::unix_sec_for_instant(match_b_entered_at)));
            if !active_chase_is_match_b && !self.chase_timer.has_unfinalized_match_chases() {
                self.schedule_pablo_post_match_clear(at);
                self.flush_pending_pablo_clear_for_new_match();
            } else {
                self.match_state.pablo_clear_due_at = None;
                self.chase_timer.rebuild_live_display_from_match_chases();
                self.overlays_dirty = true;
            }
        } else {
            self.stop_pablo_detection();
            self.chase_timer.finish();
            self.finalize_current_pablo_match();
            self.schedule_pablo_post_match_clear(at);
            self.flush_pending_pablo_clear_for_new_match();
        }
        self.unavailable_map_name = None;
        self.latest_tp_hud = None;
        self.detected_hud_scale_pct = None;
        self.last_tab_capture_failed = false;
    }

    pub(in crate::ui) fn cleanup_for_lobby_or_endgame(&mut self, at: Instant, status_msg: &str) -> bool {
        self.enter_lobby_and_cleanup(at, LobbyReason::Bloodweb, status_msg)
    }

    pub(in crate::ui) fn is_lobby_ocr_clear_for_1v1(&self) -> bool {
        self.match_state.is_lobby_ocr_clear_for_1v1(Instant::now())
    }

    pub(in crate::ui) fn enter_lobby_and_cleanup(
        &mut self,
        at: Instant,
        reason: LobbyReason,
        status_msg: &str,
    ) -> bool {
        let hide_map = should_hide_map_at_end(
            &self.cfg,
            self.loaded_map.is_some() || self.map_requests.pending,
        );
        let pablo_pending = self.pablo_needs_endgame_cleanup();
        let has_artifacts = hide_map
            || self.tp.has_any_match_state()
            || self.ds.has_any_match_state()
            || self.timer.auto_round_in_progress()
            || self.timer.state == OneVOneState::Armed
            || self.chase_detector.in_chase
            || pablo_pending
            || self.hex.is_active()
            || self.map_pins.active_count(at) > 0;
        match self.match_state.enter_lobby(at, reason, has_artifacts) {
            LobbyTransition::AlreadyInLobby => false,
            LobbyTransition::EnteredQuietly => {
                // Mark any leftover previous-match map as stale for SWF sync so entering Lobby
                // with `map_auto_hide_endgame == false` never re-broadcasts Match 1's map while
                // still allowing Match 2 (even on the exact same map!) to broadcast cleanly.
                self.map_from_startup = true;
                self.map_from_intro = false;
                self.unavailable_map_name = None;
                self.current_match_map = None;
                self.current_match_map_source = None;
                self.current_match_started_unix = None;
                self.last_tab_capture_failed = false;
                self.tab_hides_perks = false;
                self.hud_self_occluded = false;
                self.overlays_dirty |= self.map_pins.clear_all();
                self.pending_pin_removes.clear();
                false
            }
            LobbyTransition::CleanedUp { persist_map_hide } => {
                let ended_at = Instant::now();
                self.map_from_startup = true;
                self.map_from_intro = false;
                self.unavailable_map_name = None;
                self.last_tab_capture_failed = false;
                self.tab_hides_perks = false;
                self.hud_self_occluded = false;
                if hide_map {
                    self.match_state.hidden_by_endgame_at = Some(at);
                    self.cfg.map_hidden = true;
                    self.cfg.map_auto_hidden = true;
                    if persist_map_hide {
                        self.save_config();
                    }
                }
                self.overlays_dirty |= self.hex.clear();
                self.hex_revision = self.hex_revision.wrapping_add(1);
                self.tp.clear_if_match_ended();
                self.ds.clear_if_match_ended();
                self.overlays_dirty |= self.map_pins.clear_all();
                self.pending_pin_removes.clear();
                self.timer.cancel_auto_round_on_match_end();
                self.stop_pablo_detection();
                self.chase_timer.finish();
                self.finalize_current_pablo_match();
                self.schedule_pablo_post_match_clear(ended_at);
                self.latest_tp_hud = None;
                self.detected_hud_scale_pct = None;
                if !status_msg.is_empty() {
                    self.ocr_status = status_msg.into();
                }
                self.overlays_dirty = true;
                true
            }
        }
    }

    pub(in crate::ui) fn accepts_map_capture(&self, epoch: u64, frame: &Frame, manual: bool) -> bool {
        self.match_state
            .accepts_map_capture(epoch, frame.captured_at, manual, Instant::now())
    }

    pub(in crate::ui) fn tab_revision(&self) -> TabRevision {
        TabRevision {
            match_epoch: self.match_state.epoch,
            perk_generation: self.tp.generation(),
            vision_revision: self.vision_revision,
        }
    }

    pub(in crate::ui) fn accepts_tab_revision(&self, rev: TabRevision, captured_at: Instant) -> bool {
        self.match_state.accepts_tab_epoch(rev.match_epoch, captured_at)
            && self.tp.generation() == rev.perk_generation
            && self.vision_revision == rev.vision_revision
    }

    pub(in crate::ui) fn resolve_viewport(&self, game: Option<WindowRect>) -> Option<GameViewport> {
        game.map(|w| {
            let auto_view = self.hud_view.filter(|view| {
                view.hwnd == w.hwnd
                    && view.pid == w.pid
                    && view.x >= w.x
                    && view.y >= w.y
                    && view.x + view.width <= w.x + w.width
                    && view.y + view.height <= w.y + w.height
            });
            GameViewport::resolve(w, &self.cfg, auto_view)
        })
    }

    pub(in crate::ui) fn hud_window(&self, game: Option<WindowRect>) -> Option<WindowRect> {
        self.resolve_viewport(game).map(|vp| vp.phys)
    }

    /// Returns screen rectangles of ALL currently visible capture-included overlays (Timer, Pablo,
    /// Map, Winstreak, DS, Teammate Perks, Hex) so black-bar `view_probe` never deadlocks on our own UI!
    pub(in crate::ui) fn all_capture_included_overlay_rects(&self) -> Vec<(i32, i32, i32, i32)> {
        if self.cfg.exclude_from_capture {
            return Vec::new();
        }
        let mut out = Vec::with_capacity(
            self.bar_overlay_rects.len()
                + self.tp_overlay_rects.len()
                + self.ds_overlay_rects.len()
                + usize::from(self.hex_overlay_rect.is_some())
                + usize::from(self.swf_overlay_rect.is_some()),
        );
        out.extend_from_slice(&self.bar_overlay_rects);
        out.extend_from_slice(&self.tp_overlay_rects);
        out.extend_from_slice(&self.ds_overlay_rects);
        if let Some(hr) = self.hex_overlay_rect {
            out.push(hr);
        }
        if let Some(sr) = self.swf_overlay_rect {
            out.push(sr);
        }
        out
    }

    /// Returns frame-local padded rects of our own currently visible capture-included HUD overlays
    /// (Teammate Perks & DS) so HUD scanning, portrait sampling, and nickname OCR never read our own UI!
    pub(in crate::ui) fn own_hud_occluders_for(&self, frame: &Frame, vp: Option<GameViewport>) -> Vec<(i32, i32, i32, i32)> {
        if self.cfg.exclude_from_capture || !frame.is_valid() {
            return Vec::new();
        }
        let mut out = Vec::with_capacity(self.tp_overlay_rects.len() + self.ds_overlay_rects.len());
        let fw = frame.width as i32;
        let fh = frame.height as i32;
        for &raw_rect in self.tp_overlay_rects.iter().chain(self.ds_overlay_rects.iter()) {
            let rect = vp.map_or(raw_rect, |v| {
                v.phys_rect_to_logical_screen(raw_rect.0, raw_rect.1, raw_rect.2, raw_rect.3)
            });
            let x0 = (rect.0 - frame.origin_x - 2).clamp(0, fw);
            let y0 = (rect.1 - frame.origin_y - 2).clamp(0, fh);
            let x1 = (rect.0 + rect.2 - frame.origin_x + 2).clamp(0, fw);
            let y1 = (rect.1 + rect.3 - frame.origin_y + 2).clamp(0, fh);
            if x1 > x0 && y1 > y0 {
                out.push((x0, y0, x1 - x0, y1 - y0));
            }
        }
        out
    }

    pub(in crate::ui) fn log_capture_geometry(&mut self, client: WindowRect, dpi: u32) {
        if self.cfg.diag_log_enabled {
            let vp = self
                .resolve_viewport(Some(client))
                .unwrap_or_else(|| GameViewport::unstretched(client));
            self.diag_log.record_geometry(crate::diag_log::CaptureGeometry {
                client,
                viewport: vp.phys,
                dpi,
                hud_pct: self.cfg.hud_scale_pct,
                ui_pct: self.cfg.ui_scale_pct,
                left_hud_width: hud_capture_width(vp.logical_w, vp.logical_h),
                right_hud_width: hex_strip_width(vp.logical_w, vp.logical_h),
                map_region: crate::map_overlay::map_intro_region(vp.logical_w, vp.logical_h),
            });
        }
    }

    pub(in crate::ui) fn effective_hud_scale(&self) -> i32 {
        self.detected_hud_scale_pct.unwrap_or(self.cfg.hud_scale_pct)
    }

    pub(in crate::ui) fn invalidate_vision(&mut self) {
        self.vision_revision = self.vision_revision.wrapping_add(1);
        self.latest_tp_hud = None;
        self.detected_hud_scale_pct = None;
        self.bw_preview = None;
        self.overlays_dirty = true;
    }

    pub(in crate::ui) fn save_config(&mut self) {
        crate::overlay::placement::invalidate_recorded_placements();
        self.config_save_error = self.config_saver.enqueue(self.cfg.clone());
    }

    pub(in crate::ui) fn clone_saver_and_cfg(&self) -> (ConfigSaver, Config) {
        (
            self.config_saver.clone(),
            self.cfg.clone(),
        )
    }

    pub(in crate::ui) fn effective_native_ocr_languages(&self) -> &[String] {
        if !self.ocr_native_languages.is_empty() {
            &self.ocr_native_languages
        } else if !self.ocr_using_builtin {
            &self.ocr_languages
        } else {
            &[]
        }
    }

    pub(in crate::ui) fn is_generic_ocr_status(status: &str) -> bool {
        let s = status.trim();
        s.is_empty()
            || s == "Готов (Windows WinRT OCR)"
            || s == "Перепроверяю пакеты Windows OCR..."
            || s == "Внимание: не найдены языковые пакеты Windows OCR"
            || s.starts_with("Готов (WinRT")
            || s.starts_with("Готов (Встроенный OCR")
            || s.starts_with("Загрузка встроенного OCR")
            || s.starts_with("Ошибка загрузки встроенного OCR")
    }

    pub(in crate::ui) fn request_ocr_reload(&mut self) {
        self.ocr_reload_gen = self.ocr_reload_gen.wrapping_add(1);
        self.ocr_initialized = false;
        self.ocr_status = "Перепроверяю пакеты Windows OCR...".into();
    }

    pub(in crate::ui) fn apply_builtin_ocr_status(
        &mut self,
        status: crate::vision::BuiltinOcrStatus,
    ) {
        self.ocr_builtin_status = status.clone();
        let native_snapshot: Vec<String> = self.effective_native_ocr_languages().to_vec();
        let had_native = !native_snapshot.is_empty();
        let generic_status = Self::is_generic_ocr_status(&self.ocr_status);
        match status {
            crate::vision::BuiltinOcrStatus::Downloading { done_bytes, total_bytes } => {
                if !had_native && generic_status {
                    let done_mb = done_bytes as f64 / (1024.0 * 1024.0);
                    let total_mb = total_bytes.max(1) as f64 / (1024.0 * 1024.0);
                    self.ocr_status = format!(
                        "Загрузка встроенного OCR (RU+EN): {:.1} / {:.1} МБ…",
                        done_mb, total_mb
                    );
                }
            }
            crate::vision::BuiltinOcrStatus::Ready => {
                self.ocr_using_builtin = !had_native;
                self.ocr_reload_gen = self.ocr_reload_gen.wrapping_add(1);
                if had_native {
                    if self.ocr_native_languages.is_empty() {
                        self.ocr_native_languages = native_snapshot.clone();
                    }
                    let has_ru = native_snapshot
                        .iter()
                        .any(|t| t.to_ascii_lowercase().starts_with("ru"));
                    let has_en = native_snapshot
                        .iter()
                        .any(|t| t.to_ascii_lowercase().starts_with("en"));
                    if !has_ru || !has_en {
                        self.ocr_builtin_supplement = true;
                        for tag in ["ru-RU", "en-US"] {
                            let prefix = &tag[..2];
                            if !self
                                .ocr_languages
                                .iter()
                                .any(|t| t.to_ascii_lowercase().starts_with(prefix))
                            {
                                self.ocr_languages.push(tag.to_string());
                            }
                        }
                        if generic_status {
                            self.ocr_status = format!(
                                "Готов (WinRT [{}] + Встроенный [ru, en])",
                                self.ocr_native_languages.join(", ")
                            );
                        }
                    }
                } else if generic_status {
                    self.ocr_status = "Готов (Встроенный OCR: RU + EN)".into();
                }
            }
            crate::vision::BuiltinOcrStatus::Failed(ref err) => {
                if !had_native && generic_status {
                    self.ocr_status = format!("Ошибка загрузки встроенного OCR: {err}");
                }
            }
            crate::vision::BuiltinOcrStatus::Idle => {}
        }
    }

    pub(in crate::ui) fn start_builtin_ocr_download_bg(
        shared: &Arc<RwLock<SharedRuntime>>,
        egui_ctx: &egui::Context,
        force_retry: bool,
    ) {
        let shared_cb = Arc::clone(shared);
        let ctx_cb = egui_ctx.clone();
        crate::vision::start_builtin_ocr_download(force_retry, move |status| {
            shared_cb.write_or_recover().apply_builtin_ocr_status(status);
            ctx_cb.request_repaint();
        });
    }

    pub(in crate::ui) fn request_manual_ocr(&mut self, now: Instant) {
        if !self.dbd_running {
            self.ocr_status = "Окно DBD не найдено. Запустите игру.".into();
            return;
        }
        self.force_ocr_now = true;
        self.manual_ocr_at = Some(now);
        self.ocr_status = if self.dbd_foreground {
            "Ожидаю кадр для распознавания карты…".into()
        } else {
            "Переключитесь в DBD в течение 15 секунд для распознавания карты.".into()
        };
    }

    pub(in crate::ui) fn expire_manual_ocr(&mut self, now: Instant) {
        if self.force_ocr_now && self.manual_ocr_at.is_some_and(|at| now.saturating_duration_since(at) >= Duration::from_secs(15)) {
            self.force_ocr_now = false;
            self.manual_ocr_at = None;
            self.ocr_status = "Запрос распознавания истёк. Нажмите «Считать сейчас» ещё раз.".into();
        }
    }

    pub(in crate::ui) fn set_1v1_enabled(&mut self, enabled: bool) {
        if enabled && self.cfg.chase_timer.enabled {
            self.set_pablo_enabled(false);
        }
        self.cfg.timer.enabled = enabled;
        self.overlays_dirty = true;
    }

    pub(in crate::ui) fn finish_auto_chase(&mut self, result: crate::memes::ChaseResult) -> bool {
        let had_hit_or_down = self.chase_detector.last_ended_had_hit_or_down();
        self.chase_timer.on_chase_ended_with_contact(result, had_hit_or_down)
    }

    pub(in crate::ui) fn stop_pablo_detection(&mut self) -> bool {
        if let Some(result) = self.chase_detector.reset() {
            self.finish_auto_chase(result)
        } else {
            self.chase_timer.on_chase_ended()
        }
    }

    pub(in crate::ui) fn set_pablo_enabled(&mut self, enabled: bool) {
        self.stop_pablo_detection();
        if enabled {
            self.cfg.timer.enabled = false;
            if self.timer.state == OneVOneState::Running {
                self.timer.pause();
            }
        } else {
            self.chase_timer.finish();
        }
        self.cfg.chase_timer.enabled = enabled;
        self.overlays_dirty = true;
    }

    /// Returns true if the caller must reload the portrait after releasing the runtime lock.
    pub(in crate::ui) fn apply_mode_profile(&mut self, target: ModeProfileId) -> bool {
        let role = self.cfg.streak_role();
        let was_pablo = self.cfg.chase_timer.enabled;
        let was_1v1 = self.cfg.timer.enabled;
        let was_tp = self.cfg.tp_enabled;
        let was_hex = self.cfg.pablo_hex_tracker;

        self.cfg.switch_mode_profile(target);
        #[cfg(not(test))]
        {
            let monitors = crate::capture::all_monitor_rects();
            if !monitors.is_empty() {
                if crate::overlay::placement::recover_offscreen_overlay_positions(
                    &mut self.cfg,
                    &monitors,
                    game_bounds(self.last_dbd_window),
                ) > 0
                {
                    crate::overlay::placement::invalidate_recorded_placements();
                }
            }
        }
        self.sync_runtime_after_profile_change(was_pablo, was_1v1, was_tp, was_hex);
        let role_changed = role != self.cfg.streak_role();
        if role_changed {
            self.loaded_portrait = None;
            self.portrait_status.clear();
        }
        role_changed
    }

    pub(in crate::ui) fn reset_mode_profile(&mut self, target: ModeProfileId) {
        let was_pablo = self.cfg.chase_timer.enabled;
        let was_1v1 = self.cfg.timer.enabled;
        let was_tp = self.cfg.tp_enabled;
        let was_hex = self.cfg.pablo_hex_tracker;

        self.cfg.reset_mode_profile(target);
        self.clear_position_undo_for(Some(target));
        if self.cfg.active_profile == Some(target) {
            self.sync_runtime_after_profile_change(was_pablo, was_1v1, was_tp, was_hex);
        }
    }

    pub(in crate::ui) fn sync_runtime_after_profile_change(
        &mut self,
        was_pablo: bool,
        was_1v1: bool,
        was_tp: bool,
        was_hex: bool,
    ) {
        if was_pablo && !self.cfg.chase_timer.enabled {
            self.stop_pablo_detection();
            self.chase_timer.finish();
        } else if !self.cfg.pablo_auto_timer
            && (self.chase_detector.in_chase || self.chase_timer.is_automatic())
        {
            self.stop_pablo_detection();
        }
        if was_1v1 && !self.cfg.timer.enabled || self.cfg.chase_timer.enabled {
            if self.timer.state == OneVOneState::Running {
                self.timer.pause();
            } else if self.timer.state == OneVOneState::Armed {
                self.timer.cancel_auto_round_on_match_end();
            }
        }
        if was_tp && !self.cfg.tp_enabled {
            self.tp.bump_generation();
        }
        if was_hex && !self.cfg.pablo_hex_tracker {
            self.hex.clear();
            self.hex_revision = self.hex_revision.wrapping_add(1);
        }
        self.match_state.hidden_by_endgame_at =
            (self.cfg.map.enabled && self.cfg.map_hidden && self.cfg.map_auto_hidden).then(Instant::now);
        self.overlay_error = None;
        self.overlays_dirty = true;
    }
}

pub(in crate::ui) fn refresh_map_index(shared: &Arc<RwLock<SharedRuntime>>, show_status: bool) {
    let base_catalog = {
        let mut s = shared.write_or_recover();
        if s.map_index_refreshing { return; }
        s.map_index_refreshing = true;
        s.map_catalog.clone()
    };
    let shared = Arc::clone(shared);
    std::thread::spawn(move || {
        crate::set_background_thread_priority(true);
        let result = MapCatalog::fetch_remote_sources();
        // Build the updated MapCatalog (JSON parse + Levenshtein matching + disk cache scan)
        // OUTSIDE `shared` write lock so the UI and engine loop never stall on network refresh!
        let prepared = result.map(|sources| {
            let mut next_catalog = base_catalog;
            next_catalog.apply_remote_sources(&sources);
            let sync_note = match (sources.luca_json.is_some(), sources.hens_items.is_some()) {
                (true, true) => "Индекс схем обновлён (Luca + hens333.com)",
                (false, true) => "Индекс схем обновлён (hens333.com)",
                _ => "Индекс схем обновлён (LucaFontanot)",
            };
            (next_catalog, sync_note)
        });
        let mut s = shared.write_or_recover();
        s.map_index_refreshing = false;
        match prepared {
            Ok((next_catalog, sync_note)) => {
                let pending_revision = s.map_requests.pending.then(|| {
                    s.map_catalog.by_file_path(&s.cfg.map_last_key).and_then(|e| e.revision_tag())
                });
                s.map_catalog = next_catalog;
                s.map_index_status = Some(sync_note.into());
                if show_status {
                    s.ocr_status = format!("Обновлено: {}", s.map_catalog.status);
                }
                if let Some(entry) = s.map_catalog.by_file_path(&s.cfg.map_last_key).cloned() {
                    let rev = entry.revision_tag();
                    let outdated = if let Some(old) = pending_revision {
                        old != rev
                    } else {
                        s.loaded_map.as_ref().is_some_and(|map| {
                            map.file_path == entry.file_path && map.md5 != rev
                        })
                    };
                    if outdated {
                        let was_startup = s.map_from_startup;
                        request_map(&shared, &mut s, entry);
                        s.map_from_startup = was_startup;
                    }
                }
            }
            Err(e) => {
                let message = format!("Индекс схем не обновился: {e}");
                if show_status {
                    s.ocr_status = message.clone();
                }
                s.map_index_status = Some(message);
            }
        }
        drop(s);
        crate::ui::notify_ui_repaint_if_visible();
    });
}

struct MapFetchJob {
    shared: Arc<RwLock<SharedRuntime>>,
    generation: u64,
    entry: MapEntry,
}

fn map_fetch_queue() -> &'static (Mutex<Vec<MapFetchJob>>, Condvar) {
    static QUEUE: std::sync::OnceLock<(Mutex<Vec<MapFetchJob>>, Condvar)> = std::sync::OnceLock::new();
    QUEUE.get_or_init(|| {
        let pair = (Mutex::new(Vec::<MapFetchJob>::new()), Condvar::new());
        // Spawn one persistent coalescing worker thread instead of an unbounded OS thread per click.
        std::thread::spawn(|| {
            crate::set_background_thread_priority(true);
            let (lock, cvar) = map_fetch_queue();
            loop {
                let job = {
                    let mut q = lock.lock_or_recover();
                    while q.is_empty() {
                        q = cvar.wait_or_recover(q);
                    }
                    q.remove(0)
                };
                // Skip superseded downloads before touching network/disk.
                if job.shared.read_or_recover().map_requests.generation != job.generation {
                    continue;
                }
                let result = MapCatalog::download_or_cached_map(&job.entry);
                // Scan cached map counts outside the global write lock to avoid blocking the 16ms engine loop.
                let cached_files = result.as_ref().ok().map(|_| MapCatalog::scan_cached_map_files());
                let mut should_repaint = false;
                {
                    let mut s = job.shared.write_or_recover();
                    if s.map_requests.finish(job.generation) {
                        match result {
                            Ok((picture, md5)) => {
                                let title = job.entry.overlay_title_for(s.cfg.ui_lang);
                                s.ocr_status = if md5 != job.entry.revision_tag() {
                                    format!("Карта из кэша: {title} ({}) · свежая схема пока недоступна", job.entry.creator)
                                } else {
                                    format!("Загружена карта: {title} ({})", job.entry.creator)
                                };
                                s.loaded_map = Some(LoadedMapImage {
                                    file_path: job.entry.file_path,
                                    md5,
                                    creator: job.entry.creator,
                                    title,
                                    picture,
                                });
                                if let Some(ref files) = cached_files {
                                    s.map_catalog.apply_cached_map_files(files);
                                }
                                s.overlays_dirty = true;
                            }
                            Err(err) => {
                                s.match_state.map_read_for_match = false;
                                s.ocr_status = format!("Ошибка загрузки карты: {err}");
                            }
                        }
                        should_repaint = true;
                    }
                }
                if should_repaint {
                    crate::ui::notify_ui_repaint_if_visible();
                }
            }
        });
        pair
    })
}

pub(in crate::ui) fn request_map(shared: &Arc<RwLock<SharedRuntime>>, s: &mut SharedRuntime, entry: MapEntry) {
    s.map_from_startup = false;
    s.map_from_intro = false;
    s.unavailable_map_name = None;
    let target_map_id = crate::swf::canonical_pin_map_id(&entry.realm, &entry.name_en);
    let changing_map_identity = s.loaded_map.as_ref().is_some_and(|loaded| {
        let old_e = s.map_catalog.by_file_path(&loaded.file_path);
        let old_name = old_e.map_or(loaded.title.as_str(), |e| e.name_en.as_str());
        let old_realm = old_e.map_or("", |e| e.realm.as_str());
        !crate::swf::pin_map_ids_compatible(
            &crate::swf::canonical_pin_map_id(old_realm, old_name),
            &target_map_id,
        )
    });
    if changing_map_identity {
        s.map_pins.clear_all();
        s.pending_pin_removes.clear();
    } else {
        let (_, removed_local) = s.map_pins.retain_compatible_map(&target_map_id);
        if removed_local {
            s.pending_pin_removes.clear();
        }
    }
    if s.loaded_map.as_ref().is_some_and(|loaded| loaded.file_path != entry.file_path) {
        s.loaded_map = None;
    }
    let generation = s.map_requests.begin();
    s.cfg.map_last_key = entry.file_path.clone();
    s.ocr_status = format!("Загружаю схему: {} ({})...", entry.display_title(), entry.creator);
    s.overlays_dirty = true;
    let (lock, cvar) = map_fetch_queue();
    let mut q = lock.lock_or_recover();
    if let Some(existing) = q.iter_mut().find(|j| Arc::ptr_eq(&j.shared, shared)) {
        existing.generation = generation;
        existing.entry = entry;
    } else {
        q.push(MapFetchJob {
            shared: Arc::clone(shared),
            generation,
            entry,
        });
    }
    cvar.notify_one();
}

pub(in crate::ui) fn reload_portrait_async(shared: &Arc<RwLock<SharedRuntime>>, root: PathBuf) {
    static PORTRAIT_REQ_SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let seq = PORTRAIT_REQ_SEQ.fetch_add(1, Ordering::AcqRel).wrapping_add(1);
    let cfg = shared.read_or_recover().cfg.clone();
    let shared = Arc::clone(shared);
    std::thread::spawn(move || {
        crate::set_background_thread_priority(true);
        let loaded = crate::portrait_assets::load(&root, &cfg);
        if PORTRAIT_REQ_SEQ.load(Ordering::Acquire) != seq {
            return;
        }
        {
            let mut s = shared.write_or_recover();
            if PORTRAIT_REQ_SEQ.load(Ordering::Acquire) != seq
                || s.cfg.streak_character != cfg.streak_character
                || s.cfg.streak_portrait_path != cfg.streak_portrait_path
                || s.cfg.streak_portrait_set != cfg.streak_portrait_set
            {
                return;
            }
            s.loaded_portrait = loaded.image;
            s.portrait_gen = s.portrait_gen.wrapping_add(1);
            s.portrait_status = loaded.status;
            s.overlays_dirty = true;
        }
        crate::ui::notify_ui_repaint_if_visible();
    });
}

pub(in crate::ui) fn select_map_creator(shared: &Arc<RwLock<SharedRuntime>>, s: &mut SharedRuntime, creator: String) {
    if s.cfg.map_creator == creator { return; }
    let entry = s.map_catalog.find_same_map_for_creator(&s.cfg.map_last_key, &creator).cloned();
    s.cfg.map_creator = creator;
    if let Some(entry) = entry {
        let was_startup = s.map_from_startup;
        request_map(shared, s, entry);
        s.map_from_startup = was_startup;
    } else {
        s.map_requests.invalidate();
        s.loaded_map = None;
        s.overlays_dirty = true;
        if !s.cfg.map_last_key.is_empty() {
            s.ocr_status = format!("У автора {} нет схемы этой карты", s.cfg.map_creator);
        }
    }
}


pub(in crate::ui) fn streak_screenshots_dir() -> PathBuf {
    Config::app_dir().join("screenshots")
}

pub(in crate::ui) fn scan_recent_streak_screenshots() -> Vec<PathBuf> {
    let dir = streak_screenshots_dir();
    let Ok(rd) = std::fs::read_dir(&dir) else {
        return Vec::new();
    };
    let mut items: Vec<(std::time::SystemTime, PathBuf)> = rd
        .flatten()
        .map(|e| e.path())
        .filter(|p| {
            p.is_file()
                && p.extension()
                    .and_then(|e| e.to_str())
                    .is_some_and(|ext| ext.eq_ignore_ascii_case("png"))
        })
        .map(|p| {
            let mtime = std::fs::metadata(&p)
                .and_then(|m| m.modified())
                .unwrap_or(std::time::SystemTime::UNIX_EPOCH);
            (mtime, p)
        })
        .collect();
    items.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| b.1.cmp(&a.1)));
    items.into_iter().take(24).map(|(_, p)| p).collect()
}

pub(in crate::ui) fn save_scoreboard_screenshot_frame(
    frame: &Frame,
    character: &str,
    streak_count: i32,
) -> Result<PathBuf, String> {
    if !frame.is_valid() || frame.width < 16 || frame.height < 16 {
        return Err("Не удалось захватить кадр для скриншота".into());
    }
    let dir = streak_screenshots_dir();
    std::fs::create_dir_all(&dir).map_err(|e| format!("Не удалось создать папку скриншотов: {e}"))?;
    let unix_ms = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_millis());
    let slug: String = character
        .split('(')
        .next()
        .unwrap_or(character)
        .chars()
        .filter(|c| c.is_ascii_alphanumeric())
        .take(18)
        .collect();
    let safe_slug = if slug.is_empty() { "streak" } else { slug.as_str() };
    let path = dir.join(format!("scoreboard_{safe_slug}_{streak_count}_{unix_ms}.png"));
    let w = frame.width;
    let h = frame.height;
    let mut rgba = image::RgbaImage::new(w, h);
    let dst = rgba.as_mut();
    for y in 0..h {
        let src_row = frame.row_bytes(y);
        let dst_row = &mut dst[(y as usize) * (w as usize) * 4..((y as usize) + 1) * (w as usize) * 4];
        for (s, d) in src_row.chunks_exact(4).zip(dst_row.chunks_exact_mut(4)) {
            d[0] = s[2];
            d[1] = s[1];
            d[2] = s[0];
            d[3] = 255;
        }
    }
    rgba.save(&path).map_err(|e| format!("Ошибка сохранения PNG: {e}"))?;
    Ok(path)
}

#[test]
fn config_final_flush_supersedes_a_woken_background_writer() {
    for shutdown in [true, false] {
        let saver = ConfigSaver::new();
        let old = Config { streak_current: 11, ..Default::default() };
        let new = Config { streak_current: 22, ..old.clone() };
        saver.state.0.lock().unwrap().pending = Some(old);
        // Pause the writer between its wakeup and I/O lock acquisition.
        let mut written = Vec::new();
        saver.flush_with(new, shutdown, |cfg| {
            written.push(cfg.streak_current);
            Ok(())
        }).unwrap();
        saver.write_pending_with(|cfg| {
            written.push(cfg.streak_current);
            Ok(())
        });
        assert_eq!(written, [22]);
        assert!(!saver.has_pending_or_inflight());
        if !shutdown {
            saver.state.0.lock().unwrap().pending =
                Some(Config { streak_current: 33, ..Default::default() });
            saver.write_pending_with(|cfg| {
                written.push(cfg.streak_current);
                Ok(())
            });
            assert_eq!(written, [22, 33]);
        }
    }
}

#[test]
fn pablo_history_final_flush_supersedes_woken_background_writer_and_worker_persists_cleanly() {
    for shutdown in [true, false] {
        let saver = PabloHistorySaver::new();
        let mut old = crate::memes::PabloMatchHistory::new();
        old.record_match_at(
            1_770_000_000,
            None,
            &[crate::memes::ChaseResult { total_sec: 11.0, breakdown: None }],
        );
        let mut new = old.clone();
        new.record_match_at(
            1_770_000_600,
            None,
            &[crate::memes::ChaseResult { total_sec: 22.0, breakdown: None }],
        );
        saver.state.0.lock().unwrap().pending = Some(old);
        let mut written_counts = Vec::new();
        saver
            .flush_with(new, shutdown, |h| {
                written_counts.push(h.matches.len());
                Ok(())
            })
            .unwrap();
        // Woken background writer acquires io_lock after flush_with and must NOT overwrite newer data!
        saver.write_pending_with(|h| {
            written_counts.push(h.matches.len());
            Ok(())
        });
        assert_eq!(written_counts, [2]);
        assert!(!saver.has_pending_or_inflight());
        if !shutdown {
            let mut later = crate::memes::PabloMatchHistory::new();
            later.record_match_at(
                1_770_001_200,
                None,
                &[crate::memes::ChaseResult { total_sec: 33.0, breakdown: None }],
            );
            saver.state.0.lock().unwrap().pending = Some(later);
            saver.write_pending_with(|h| {
                written_counts.push(h.matches.len());
                Ok(())
            });
            assert_eq!(written_counts, [2, 1]);
        }
    }

    // Real multithreaded background worker test against an isolated temp path!
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("pablo_history.json");
    let path_bg = path.clone();
    let worker_saver = PabloHistorySaver::new_with_worker(move |h| h.save_to(&path_bg));
    let mut h1 = crate::memes::PabloMatchHistory::new();
    h1.record_match_at(
        1_770_000_000,
        crate::memes::MatchMapName::new("Coal Tower", Some("Угольная Башня".into())),
        &[crate::memes::ChaseResult { total_sec: 27.0, breakdown: None }],
    );
    assert!(worker_saver.enqueue(h1.clone()).is_none());
    let mut h2 = h1;
    h2.record_match_at(
        1_770_001_000,
        crate::memes::MatchMapName::new("Midwich Elementary School", None),
        &[crate::memes::ChaseResult { total_sec: 45.0, breakdown: None }],
    );
    assert!(worker_saver.enqueue(h2).is_none());
    worker_saver.wait_idle(true);
    assert!(worker_saver.last_error().is_none());
    let reloaded = crate::memes::PabloMatchHistory::load_from(&path);
    assert_eq!(reloaded.matches.len(), 2);
    assert_eq!(reloaded.matches[0].map_display(UiLang::En), Some("Midwich Elementary School"));
    assert_eq!(reloaded.matches[1].map_display(UiLang::En), Some("Coal Tower"));
}

#[test]
fn pablo_history_flush_rev_never_overwrites_newer_pending_or_written_snapshot() {
    let make_hist = |count: usize| {
        let mut h = crate::memes::PabloMatchHistory::new();
        for i in 0..count {
            h.record_match_at(
                1_770_000_000 + i as u64 * 600,
                None,
                &[crate::memes::ChaseResult {
                    total_sec: 15.0 + i as f64,
                    breakdown: None,
                }],
            );
        }
        h
    };

    // 1. Concurrent newer `pending` revision arrives after caller cloned `h1` (rev1) and before
    //    `flush_with_rev` acquires `io_lock`: MUST persist `h2` (2 matches), never stale `h1`!
    for shutdown in [false, true] {
        let saver = PabloHistorySaver::new();
        let h1 = make_hist(1);
        let _ = saver.enqueue(h1.clone());
        let rev1 = saver.current_rev();
        let h2 = make_hist(2);
        let _ = saver.enqueue(h2);
        assert!(saver.current_rev() > rev1);

        let mut written_counts = Vec::new();
        saver
            .flush_with_rev(h1, rev1, shutdown, |h| {
                written_counts.push(h.matches.len());
                Ok(())
            })
            .unwrap();
        saver.write_pending_with(|h| {
            written_counts.push(h.matches.len());
            Ok(())
        });
        assert_eq!(
            written_counts,
            [2],
            "shutdown={shutdown}: stale flush must never overwrite a newer pending revision"
        );
    }

    // 2. Background worker ALREADY wrote `rev2` (`pending == None`, `last_written_rev == rev2`)
    //    before stale `flush_with_rev(h1, rev1, ...)` runs: stale `h1` MUST be skipped!
    let saver = PabloHistorySaver::new();
    let h1 = make_hist(1);
    let _ = saver.enqueue(h1.clone());
    let rev1 = saver.current_rev();
    let h2 = make_hist(2);
    let _ = saver.enqueue(h2);
    let mut written_counts = Vec::new();
    saver.write_pending_with(|h| {
        written_counts.push(h.matches.len());
        Ok(())
    });
    saver
        .flush_with_rev(h1, rev1, false, |h| {
            written_counts.push(h.matches.len());
            Ok(())
        })
        .unwrap();
    assert_eq!(
        written_counts,
        [2],
        "stale flush after worker persisted rev2 must NOT overwrite disk with rev1"
    );

    // 3. Background worker recovery from transient OS lock clears inhibit and reconciles without
    //    duplicating ops across subsequent saves!
    use std::os::windows::fs::OpenOptionsExt;
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("pablo_history.json");
    let disk = make_hist(2);
    disk.save_to(&path).unwrap();

    let lock = std::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .share_mode(0)
        .open(&path)
        .unwrap();
    let mut cfg = Config::default();
    cfg.chase_timer.enabled = true;
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let mut rt = SharedRuntime::new(cfg, &root, MapCatalog::load(&root), None);
    rt.pablo_history = crate::memes::PabloMatchHistory::load_from(&path);
    rt.pablo_history_path = Some(path.clone());
    assert!(rt.pablo_history.save_inhibited_read_error);

    // Record Match 3 while still locked -> fails without touching disk.
    rt.pablo_history.record_match_at(
        1_770_010_000,
        crate::memes::MatchMapName::new("Coal Tower", None),
        &[crate::memes::ChaseResult { total_sec: 30.0, breakdown: None }],
    );
    rt.save_pablo_history();
    assert!(rt.pablo_history_save_error.is_some());
    assert!(rt.pablo_history.save_inhibited_read_error);

    // Release lock and record Match 4 -> reconciles disk (2) + Match 3 + Match 4 = 4 total!
    drop(lock);
    rt.pablo_history.record_match_at(
        1_770_020_000,
        crate::memes::MatchMapName::new("Midwich Elementary School", None),
        &[crate::memes::ChaseResult { total_sec: 45.0, breakdown: None }],
    );
    rt.save_pablo_history();
    assert!(rt.pablo_history_save_error.is_none());
    assert!(!rt.pablo_history.save_inhibited_read_error);
    assert_eq!(rt.pablo_history.matches.len(), 4);

    let reloaded = crate::memes::PabloMatchHistory::load_from(&path);
    assert_eq!(reloaded.matches.len(), 4);
    assert_eq!(reloaded.matches[0].map_display(UiLang::En), Some("Midwich Elementary School"));
    assert_eq!(reloaded.matches[1].map_display(UiLang::En), Some("Coal Tower"));
}

#[test]
fn transient_lock_recovery_delete_local_match_never_resurrects_or_deletes_wrong_disk_match() {
    use std::os::windows::fs::OpenOptionsExt;

    let setup_locked_with_m3 = |dir: &tempfile::TempDir| -> (PathBuf, SharedRuntime, u64) {
        let path = dir.path().join("pablo_history.json");
        // Primary has [M2(id=2, Midwich), M1(id=1, Coal Tower)]; .bak has [M1(id=1, Coal Tower)].
        let mut disk = crate::memes::PabloMatchHistory::new();
        disk.record_match_at(
            1_770_000_100,
            crate::memes::MatchMapName::new("Coal Tower", None),
            &[crate::memes::ChaseResult { total_sec: 15.0, breakdown: None }],
        );
        disk.save_to(&path).unwrap();
        disk.record_match_at(
            1_770_000_200,
            crate::memes::MatchMapName::new("Midwich Elementary School", None),
            &[crate::memes::ChaseResult { total_sec: 25.0, breakdown: None }],
        );
        disk.save_to(&path).unwrap();

        let lock = std::fs::OpenOptions::new()
            .read(true)
            .write(true)
            .share_mode(0)
            .open(&path)
            .unwrap();
        let mut cfg = Config::default();
        cfg.chase_timer.enabled = true;
        let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
        let mut rt = SharedRuntime::new(cfg, &root, MapCatalog::load(&root), None);
        rt.pablo_history = crate::memes::PabloMatchHistory::load_from(&path);
        rt.pablo_history_path = Some(path.clone());
        assert!(rt.pablo_history.save_inhibited_read_error);
        assert_eq!(rt.pablo_history.matches.len(), 1); // .bak M1(id=1)

        // Record M3 while locked -> gets local temp id=2 colliding with disk M2(id=2)!
        let m3_local_id = rt
            .pablo_history
            .record_match_at(
                1_770_000_300,
                crate::memes::MatchMapName::new("The Game", None),
                &[crate::memes::ChaseResult { total_sec: 40.0, breakdown: None }],
            )
            .unwrap()
            .id;
        assert_eq!(m3_local_id, 2);
        drop(lock);
        (path, rt, m3_local_id)
    };

    // Subcase A: Background worker recovers S1 (assigning M3 -> disk id=3) BEFORE UI calls
    // `sync_recovered_pablo_history()`, and user deletes M3 using its pre-sync local id=2!
    {
        let dir = tempfile::tempdir().unwrap();
        let (path, mut rt, m3_local_id) = setup_locked_with_m3(&dir);
        let s1 = rt.pablo_history.clone();
        rt.pablo_history_saver.save_with_recovery(s1, Some(&path)).unwrap();
        assert!(rt.pablo_history.save_inhibited_read_error);
        assert!(rt.pablo_history_saver.has_recovered_snapshot());

        assert!(rt.delete_pablo_match(m3_local_id));
        let reloaded = crate::memes::PabloMatchHistory::load_from(&path);
        let maps: Vec<Option<&str>> = reloaded
            .matches
            .iter()
            .map(|m| m.map_display(UiLang::En))
            .collect();
        assert_eq!(
            maps,
            vec![Some("Midwich Elementary School"), Some("Coal Tower")],
            "Subcase A: deleting local M3 after bg recovery must delete M3 (not zombie it and not delete disk M2!)"
        );
    }

    // Subcase B: User deletes local M3 WHILE S1 is still in-flight (so inhibited `remove_match`
    // runs BEFORE S1 finishes recovery), then S1 finishes, then S2 persists!
    {
        let dir = tempfile::tempdir().unwrap();
        let (path, mut rt, m3_local_id) = setup_locked_with_m3(&dir);
        let s1 = rt.pablo_history.clone();
        // Delete happens while S1 is in flight (no recovered_snapshot yet).
        assert!(rt.pablo_history.remove_match(m3_local_id));
        let s2 = rt.pablo_history.clone();

        // Now S1 finishes on disk, followed by S2!
        rt.pablo_history_saver.save_with_recovery(s1, Some(&path)).unwrap();
        rt.pablo_history_saver.save_with_recovery(s2, Some(&path)).unwrap();
        rt.sync_recovered_pablo_history();

        let reloaded = crate::memes::PabloMatchHistory::load_from(&path);
        let maps: Vec<Option<&str>> = reloaded
            .matches
            .iter()
            .map(|m| m.map_display(UiLang::En))
            .collect();
        assert_eq!(
            maps,
            vec![Some("Midwich Elementary School"), Some("Coal Tower")],
            "Subcase B: deleting local M3 while S1 is in-flight must NOT resurrect M3 as a zombie!"
        );
        assert_eq!(rt.pablo_history.matches.len(), 2);
    }
}
