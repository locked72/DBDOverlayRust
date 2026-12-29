use std::fs;
use std::io::Write;
use std::path::PathBuf;
use std::time::{Duration, Instant};

use crate::config::Config;

pub const DEFAULT_MAX_DIAG_BYTES: usize = 128 * 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TabOutcome {
    Assigned,
    PendingPortraits,
    UnchangedPerks,
    CaptureInvalid,
    KillerBandRejected,
    InsufficientBands,
    NoScoreboardFit,
    ZeroPerkTiles,
    StaleMatchIgnored,
}

impl TabOutcome {
    pub fn as_code(self) -> &'static str {
        match self {
            Self::Assigned => "assigned",
            Self::PendingPortraits => "pending_portraits",
            Self::UnchangedPerks => "unchanged_perks",
            Self::CaptureInvalid => "capture_invalid",
            Self::KillerBandRejected => "killer_band_rejected",
            Self::InsufficientBands => "insufficient_bands",
            Self::NoScoreboardFit => "no_scoreboard_fit",
            Self::ZeroPerkTiles => "zero_perk_tiles",
            Self::StaleMatchIgnored => "stale_match_ignored",
        }
    }
}

#[derive(Debug, Clone, Copy)]
pub struct TabDiagEntry {
    pub match_epoch: u64,
    pub since_press_ms: u64,
    pub read_ms: u64,
    pub frame_w: u32,
    pub frame_h: u32,
    pub ui_scale_pct: i32,
    pub fitted_scale: Option<f32>,
    pub read_perks: usize,
    pub assigned_perks: usize,
    pub assigned_teammates: usize,
    pub hud_known_slots: u8,
    pub outcome: TabOutcome,
}

pub struct CaptureGeometry {
    pub client: crate::capture::WindowRect,
    pub viewport: crate::capture::WindowRect,
    pub dpi: u32,
    pub hud_pct: i32,
    pub ui_pct: i32,
    pub left_hud_width: i32,
    pub right_hud_width: i32,
    pub map_region: (i32, i32, i32, i32),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PabloOutcome {
    Started,
    Continuing,
    EndedHornsLost,
    EndedHudHidden,
    EndedDown,
    RejectedInvalidFrame,
    RejectedMissingTemplates,
    RejectedHudHidden,
    RejectedUnalignedHorns,
    RejectedLowHornScore,
    RejectedStaticHorns,
    RejectedSurvivorState,
    WaitingMoreHits,
}

impl PabloOutcome {
    pub fn as_code(self) -> &'static str {
        match self {
            Self::Started => "started",
            Self::Continuing => "continuing",
            Self::EndedHornsLost => "ended_horns_lost",
            Self::EndedHudHidden => "ended_hud_hidden",
            Self::EndedDown => "ended_down",
            Self::RejectedInvalidFrame => "rejected_invalid_frame",
            Self::RejectedMissingTemplates => "rejected_missing_templates",
            Self::RejectedHudHidden => "rejected_hud_hidden",
            Self::RejectedUnalignedHorns => "rejected_unaligned_horns",
            Self::RejectedLowHornScore => "rejected_low_horn_score",
            Self::RejectedStaticHorns => "rejected_static_horns",
            Self::RejectedSurvivorState => "rejected_survivor_state",
            Self::WaitingMoreHits => "waiting_more_hits",
        }
    }

    pub fn is_transition(self) -> bool {
        matches!(self, Self::Started | Self::EndedHornsLost | Self::EndedHudHidden | Self::EndedDown)
    }
}

#[derive(Debug, Clone, Copy)]
pub struct PabloDiagSample {
    pub hud_visible: bool,
    pub in_chase: bool,
    pub left_ncc: f32,
    pub right_ncc: f32,
    pub aligned: bool,
    pub active_white: u32,
    pub motion_frac: f32,
    pub moving_hits: usize,
    pub outcome: PabloOutcome,
}

pub struct DiagLog {
    path: PathBuf,
    max_bytes: usize,
    started_at: Instant,
    last_pablo_write: Option<Instant>,
    last_pablo_outcome: Option<PabloOutcome>,
    #[cfg(test)]
    dir_created: bool,
    #[cfg(test)]
    cached_len: Option<usize>,
    #[cfg(not(test))]
    writer_tx: Option<std::sync::mpsc::SyncSender<String>>,
}

impl DiagLog {
    pub fn default_path() -> PathBuf {
        Config::app_dir().join("recognition_diag.log")
    }

    pub fn new() -> Self {
        Self::with_path_and_limit(Self::default_path(), DEFAULT_MAX_DIAG_BYTES)
    }

    pub fn with_path_and_limit(path: PathBuf, max_bytes: usize) -> Self {
        Self {
            path,
            max_bytes: max_bytes.max(256),
            started_at: Instant::now(),
            last_pablo_write: None,
            last_pablo_outcome: None,
            #[cfg(test)]
            dir_created: false,
            #[cfg(test)]
            cached_len: None,
            #[cfg(not(test))]
            writer_tx: None,
        }
    }

    pub fn record_tab(&mut self, enabled: bool, entry: TabDiagEntry) {
        if !enabled {
            return;
        }
        let elapsed_ms = self.started_at.elapsed().as_millis() as u64;
        let fit_str = match entry.fitted_scale {
            Some(s) => format!("{s:.2}"),
            None => "none".to_string(),
        };
        let line = format!(
            "[+{elapsed_ms}ms] match={} TAB since_press_ms={} read_ms={} res={}x{} ui_pct={} fit={} read_perks={} assigned_perks={} teammates={} hud_slots={} outcome={}\n",
            entry.match_epoch,
            entry.since_press_ms,
            entry.read_ms,
            entry.frame_w,
            entry.frame_h,
            entry.ui_scale_pct,
            fit_str,
            entry.read_perks,
            entry.assigned_perks,
            entry.assigned_teammates,
            entry.hud_known_slots,
            entry.outcome.as_code(),
        );
        self.append_bounded(&line);
    }

    pub fn record_perf_summaries(&mut self, enabled: bool, summaries: &[crate::perf_diag::PerfSummary]) {
        if !enabled || summaries.is_empty() {
            return;
        }
        let elapsed_ms = self.started_at.elapsed().as_millis() as u64;
        let mut chunk = String::with_capacity(summaries.len() * 88);
        for s in summaries {
            chunk.push_str(&crate::perf_diag::format_summary_line(elapsed_ms, s));
        }
        self.append_bounded(&chunk);
    }

    pub fn record_geometry(&mut self, geometry: CaptureGeometry) {
        let CaptureGeometry { client, viewport, dpi, hud_pct, ui_pct, left_hud_width,
            right_hud_width, map_region: (mx, my, mw, mh) } = geometry;
        let elapsed_ms = self.started_at.elapsed().as_millis();
        let (vx, vy, vw, vh) = crate::capture::virtual_screen_bounds();
        self.append_bounded(&format!(
            "[+{elapsed_ms}ms] GEOMETRY desktop={vx},{vy},{vw},{vh} client={},{},{},{} viewport={},{},{},{} dpi={dpi} hud_pct={hud_pct} ui_pct={ui_pct} hud_left={}x{} hud_right={}x{} map={mx},{my},{mw},{mh}\n",
            client.x, client.y, client.width, client.height,
            viewport.x, viewport.y, viewport.width, viewport.height,
            left_hud_width, viewport.height, right_hud_width, viewport.height,
        ));
    }

    /// Privacy-safe structured ASCII SWF sync trace (no nicknames, IPs, or room codes).
    pub fn record_swf(
        &mut self,
        enabled: bool,
        match_epoch: u64,
        dir: &str,
        kind: &str,
        outcome: &str,
        count: usize,
    ) {
        if !enabled {
            return;
        }
        let elapsed_ms = self.started_at.elapsed().as_millis() as u64;
        let line = format!(
            "[+{elapsed_ms}ms] match={match_epoch} SWF dir={dir} kind={kind} count={count} outcome={outcome}\n"
        );
        self.append_bounded(&line);
    }

    #[cfg(test)]
    pub fn record_pablo(&mut self, enabled: bool, match_epoch: u64, sample: PabloDiagSample) {
        if !enabled {
            return;
        }
        let now = Instant::now();
        self.write_pablo_line(now, match_epoch, sample);
    }

    pub fn record_pablo_throttled(
        &mut self,
        enabled: bool,
        now: Instant,
        match_epoch: u64,
        sample: PabloDiagSample,
    ) {
        if !enabled {
            return;
        }
        // Never treat normal 3D camera motion (`motion_frac >= 0.10`) as a chase near-miss;
        // only genuine horn correlation (`>= 0.28`) or active chase warrants higher cadence.
        let near_miss = sample.left_ncc >= 0.28
            || sample.right_ncc >= 0.28
            || sample.in_chase;
        let min_gap = if sample.outcome.is_transition() || self.last_pablo_outcome != Some(sample.outcome) {
            Duration::ZERO
        } else if near_miss {
            Duration::from_millis(500)
        } else {
            Duration::from_millis(3_000)
        };
        if self
            .last_pablo_write
            .is_some_and(|prev| now.saturating_duration_since(prev) < min_gap)
        {
            return;
        }
        self.write_pablo_line(now, match_epoch, sample);
    }

    fn write_pablo_line(&mut self, now: Instant, match_epoch: u64, sample: PabloDiagSample) {
        self.last_pablo_write = Some(now);
        self.last_pablo_outcome = Some(sample.outcome);
        let elapsed_ms = now.saturating_duration_since(self.started_at).as_millis() as u64;
        let line = format!(
            "[+{elapsed_ms}ms] match={match_epoch} PABLO hud={} chase={} left_ncc={:.3} right_ncc={:.3} aligned={} white={} motion={:.3} hits={} outcome={}\n",
            u8::from(sample.hud_visible),
            u8::from(sample.in_chase),
            sample.left_ncc,
            sample.right_ncc,
            u8::from(sample.aligned),
            sample.active_white,
            sample.motion_frac,
            sample.moving_hits,
            sample.outcome.as_code(),
        );
        self.append_bounded(&line);
    }

    fn append_bounded(&mut self, line: &str) {
        if line.is_empty() {
            return;
        }
        #[cfg(test)]
        {
            Self::write_chunk_bounded(
                &self.path,
                self.max_bytes,
                &mut self.dir_created,
                &mut self.cached_len,
                line,
            );
        }
        #[cfg(not(test))]
        {
            let path = &self.path;
            let max_bytes = self.max_bytes;
            let tx = self.writer_tx.get_or_insert_with(|| {
                let (tx, rx) = std::sync::mpsc::sync_channel::<String>(64);
                let bg_path = path.clone();
                std::thread::spawn(move || {
                    crate::set_background_thread_priority(true);
                    let mut dir_created = false;
                    let mut cached_len: Option<usize> = None;
                    while let Ok(first) = rx.recv() {
                        let mut batch = first;
                        let coalesce_deadline = Instant::now() + Duration::from_millis(250);
                        while batch.len() < 4096 {
                            let rem = coalesce_deadline.saturating_duration_since(Instant::now());
                            if rem.is_zero() {
                                break;
                            }
                            match rx.recv_timeout(rem) {
                                Ok(more) => batch.push_str(&more),
                                Err(_) => break,
                            }
                        }
                        while let Ok(more) = rx.try_recv() {
                            batch.push_str(&more);
                        }
                        Self::write_chunk_bounded(
                            &bg_path,
                            max_bytes,
                            &mut dir_created,
                            &mut cached_len,
                            &batch,
                        );
                    }
                });
                tx
            });
            // Non-blocking enqueue (<1 us): never stalls `shared.write()` or the engine loop on disk/Defender I/O!
            let _ = tx.try_send(line.to_string());
        }
    }

    fn write_chunk_bounded(
        path: &PathBuf,
        max_bytes: usize,
        dir_created: &mut bool,
        cached_len: &mut Option<usize>,
        line: &str,
    ) {
        let bytes = line.as_bytes();
        let line_bytes = if bytes.len() <= max_bytes {
            bytes
        } else {
            &bytes[bytes.len() - max_bytes..]
        };

        if !*dir_created {
            if let Some(parent) = path.parent() {
                if !parent.as_os_str().is_empty() {
                    let _ = fs::create_dir_all(parent);
                }
            }
            *dir_created = true;
        }

        let existing_len = match *cached_len {
            Some(len) => len,
            None => fs::metadata(path).map(|m| m.len() as usize).unwrap_or(0),
        };
        if existing_len + line_bytes.len() <= max_bytes {
            if let Ok(mut f) = fs::OpenOptions::new().create(true).append(true).open(path) {
                if f.write_all(line_bytes).is_ok() {
                    *cached_len = Some(existing_len + line_bytes.len());
                }
            }
            return;
        }

        let existing = fs::read(path).unwrap_or_default();
        let budget = max_bytes
            .saturating_sub(line_bytes.len())
            .min((max_bytes * 3) / 5);
        let tail = if budget == 0 || existing.is_empty() {
            &[][..]
        } else if existing.len() <= budget {
            &existing[..]
        } else {
            let slice = &existing[existing.len() - budget..];
            match slice.iter().position(|&b| b == b'\n') {
                Some(nl) if nl + 1 < slice.len() => &slice[nl + 1..],
                Some(_) => &[][..],
                None => slice,
            }
        };

        let mut combined = Vec::with_capacity(tail.len() + line_bytes.len());
        combined.extend_from_slice(tail);
        combined.extend_from_slice(line_bytes);
        let new_len = combined.len();
        if fs::write(path, combined).is_ok() {
            *cached_len = Some(new_len);
        } else {
            *cached_len = None;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;
    use crate::capture::Frame;
    use crate::memes::{ChaseDetector, ChaseEvent};
    use crate::teammate_perks::{analyze_tab_scoreboard, TeammatePerksState};

    fn load_tp_fixture(name: &str) -> Frame {
        let root = Path::new(env!("CARGO_MANIFEST_DIR"));
        let image = image::open(root.join(format!("tests/fixtures/teammate-perks/{name}.png")))
            .unwrap()
            .to_rgba8();
        let mut bgra = image.into_raw();
        for p in bgra.chunks_exact_mut(4) {
            p.swap(0, 2);
        }
        Frame::from_bgra(1920, 1080, bgra)
    }

    #[test]
    fn diagnostic_log_records_tab_and_pablo_without_nicknames_and_caps_file_size() {
        let tmp = tempfile::tempdir().unwrap();
        let log_path = tmp.path().join("recognition_diag.log");
        let mut log = DiagLog::with_path_and_limit(log_path.clone(), 900);

        let root = Path::new(env!("CARGO_MANIFEST_DIR"));
        let mut cfg = Config::default();
        assert!(!cfg.diag_log_enabled, "diagnostic log must be disabled by default");
        cfg.player1 = "SecretNickAlpha".into();
        cfg.player2 = "SecretNickBeta".into();

        // 1. When disabled, nothing is written or created on disk.
        let hud = load_tp_fixture("live-hudslice");
        let tab = load_tp_fixture("live-tabslice");
        let mut tp = TeammatePerksState::new();
        let mut det = ChaseDetector::load(root);

        let (_, pablo_idle) = det.update_diag(&hud, 100, true);
        log.record_pablo(false, 1, pablo_idle);
        let dark = Frame::from_bgra(1920, 1080, vec![20u8; 1920 * 1080 * 4]);
        let early = tp.apply_tab_analysis(analyze_tab_scoreboard(&dark, 100));
        log.record_tab(
            false,
            TabDiagEntry {
                match_epoch: 1,
                since_press_ms: 35,
                read_ms: early.read_ms,
                frame_w: early.frame_w,
                frame_h: early.frame_h,
                ui_scale_pct: early.ui_scale_pct,
                fitted_scale: early.fitted_scale,
                read_perks: early.read_perks,
                assigned_perks: early.assigned_perks,
                assigned_teammates: early.assigned_teammates,
                hud_known_slots: early.hud_known_slots,
                outcome: early.outcome,
            },
        );
        assert!(!log_path.exists(), "disabled log must never touch disk");

        // 2. Enable log and simulate one match with failures + recovery for both Tab and Pablo.
        cfg.diag_log_enabled = true;

        // Tab probe #1 (+35ms fade-in, table not visible yet -> insufficient_bands)
        log.record_tab(
            cfg.diag_log_enabled,
            TabDiagEntry {
                match_epoch: 1,
                since_press_ms: 35,
                read_ms: early.read_ms,
                frame_w: early.frame_w,
                frame_h: early.frame_h,
                ui_scale_pct: early.ui_scale_pct,
                fitted_scale: early.fitted_scale,
                read_perks: early.read_perks,
                assigned_perks: early.assigned_perks,
                assigned_teammates: early.assigned_teammates,
                hud_known_slots: early.hud_known_slots,
                outcome: early.outcome,
            },
        );

        // Tab probe #2 (+140ms, 2 HUD slots occluded -> 12 read, 4 assigned, pending_portraits)
        tp.update_hud_portraits(&hud, 100, [false, true, true, false]);
        let partial = tp.apply_tab_analysis(analyze_tab_scoreboard(&tab, 100));
        assert_eq!(partial.read_perks, 12);
        assert_eq!(partial.assigned_perks, 4);
        assert_eq!(partial.outcome, TabOutcome::PendingPortraits);
        log.record_tab(
            cfg.diag_log_enabled,
            TabDiagEntry {
                match_epoch: 1,
                since_press_ms: 140,
                read_ms: partial.read_ms,
                frame_w: partial.frame_w,
                frame_h: partial.frame_h,
                ui_scale_pct: partial.ui_scale_pct,
                fitted_scale: partial.fitted_scale,
                read_perks: partial.read_perks,
                assigned_perks: partial.assigned_perks,
                assigned_teammates: partial.assigned_teammates,
                hud_known_slots: partial.hud_known_slots,
                outcome: partial.outcome,
            },
        );

        // Pablo idle rejection on real HUD frame (contains real survivor nicknames on screen!)
        let (ev, pablo_sample) = det.update_diag(&hud, 100, true);
        assert_eq!(ev, ChaseEvent::None);
        assert_eq!(pablo_sample.outcome, PabloOutcome::RejectedLowHornScore);
        log.record_pablo(cfg.diag_log_enabled, 1, pablo_sample);

        let contents = fs::read_to_string(&log_path).expect("enabled log must create file");
        assert!(contents.contains("TAB since_press_ms=35"));
        assert!(contents.contains("outcome=insufficient_bands"));
        assert!(contents.contains("TAB since_press_ms=140"));
        assert!(contents.contains("read_perks=12 assigned_perks=4"));
        assert!(contents.contains("outcome=pending_portraits"));
        assert!(contents.contains("PABLO hud=1 chase=0 left_ncc="));
        assert!(contents.contains("outcome=rejected_low_horn_score"));

        // Verify zero nicknames (neither config player names nor real survivor names from live-hudslice/live-tabslice)
        // and zero binary/screenshot data.
        assert!(contents.is_ascii(), "log must contain structured ASCII metrics only");
        for forbidden in ["SecretNickAlpha", "SecretNickBeta", "PNG", "Ash", "Geralt", "Eleven"] {
            assert!(!contents.contains(forbidden), "log leaked {forbidden}");
        }

        // 3. Flood > 5 KB of entries and verify strict size cap (<= 900 bytes) & intact lines.
        for step in 0..45u64 {
            log.record_tab(
                true,
                TabDiagEntry {
                    match_epoch: 2,
                    since_press_ms: 100 + step,
                    read_ms: 11,
                    frame_w: 1920,
                    frame_h: 1080,
                    ui_scale_pct: 100,
                    fitted_scale: Some(1.0),
                    read_perks: 12,
                    assigned_perks: 12,
                    assigned_teammates: 3,
                    hud_known_slots: 4,
                    outcome: TabOutcome::Assigned,
                },
            );
        }
        let meta = fs::metadata(&log_path).unwrap();
        assert!(meta.len() <= 900, "log exceeded max_bytes: {} > 900", meta.len());
        let capped = fs::read_to_string(&log_path).unwrap();
        assert!(capped.contains("since_press_ms=144"), "latest entry must be preserved");
        for line in capped.lines() {
            assert!(line.starts_with("[+"), "rotated log left a torn line: {line}");
        }
    }

    #[test]
    fn pablo_throttling_ignores_camera_motion_spam_while_logging_transitions_immediately() {
        let tmp = tempfile::tempdir().unwrap();
        let log_path = tmp.path().join("pablo_throttle.log");
        let mut log = DiagLog::with_path_and_limit(log_path.clone(), 4096);
        let t0 = Instant::now();
        let idle_motion = PabloDiagSample {
            hud_visible: true,
            in_chase: false,
            left_ncc: 0.05,
            right_ncc: 0.04,
            aligned: false,
            active_white: 5000,
            motion_frac: 1.0,
            moving_hits: 0,
            outcome: PabloOutcome::RejectedLowHornScore,
        };
        // Over 2.5 seconds of 65ms camera movement, only the initial sample must be logged (no 300ms storm!).
        for step in 0..38u64 {
            log.record_pablo_throttled(true, t0 + Duration::from_millis(step * 65), 1, idle_motion);
        }
        let lines_before = fs::read_to_string(&log_path).unwrap().lines().count();
        assert_eq!(lines_before, 1, "camera motion alone must not spam diag log every 300ms");

        // A genuine transition (`Started`) must still log immediately with zero delay.
        let started = PabloDiagSample {
            in_chase: true,
            left_ncc: 0.65,
            right_ncc: 0.62,
            aligned: true,
            outcome: PabloOutcome::Started,
            ..idle_motion
        };
        log.record_pablo_throttled(true, t0 + Duration::from_millis(2500), 1, started);
        let lines_after = fs::read_to_string(&log_path).unwrap().lines().count();
        assert_eq!(lines_after, 2, "chase transitions must still log immediately");
    }
}
