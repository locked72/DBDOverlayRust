use super::super::*;

// Debug inference with the CPU OCR backend can take much longer than release.
// Functional assertions below still require the recognized map and perks.
const TAB_OCR_TIMEOUT: Duration = Duration::from_secs(if cfg!(debug_assertions) { 120 } else { 8 });

#[test]
fn tab_restores_an_automatically_hidden_map_and_clears_it_for_an_unavailable_one() {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
    let mut catalog = MapCatalog::load(root);
    catalog.entries.retain(|entry| !entry.name_en.contains("Hartshorne"));
    let entry = catalog.entries.iter().find(|entry| {
        entry.creator == "Hens333" && entry.name_en == "Nostromo Wreckage"
    }).unwrap().clone();
    let mut cfg = Config { map_hidden: true, map_auto_show_on_detect: true, ..Config::default() };
    cfg.map.enabled = true;
    let mut s = SharedRuntime::new(cfg, root, catalog, None);
    s.match_state.hidden_by_endgame_at = Some(Instant::now());
    s.cfg.map_last_key = entry.file_path.clone();
    s.loaded_map = Some(LoadedMapImage {
        file_path: entry.file_path,
        creator: entry.creator,
        title: entry.name_en,
        md5: entry.md5,
        picture: image::RgbaImage::new(16, 16).into(),
    });
    let mut job = TabJob {
        revision: s.tab_revision(),
        map_generation: Some(s.map_requests.generation),
        map_ocr_lang_mode: 0,
        press_seq: 1,
        since_press_ms: 100,
        ui_scale_pct: 100,
        frame: Frame::empty(),
    };
    s.overlays_dirty = false;
    let shared = Arc::new(RwLock::new(s));
    let nostromo = ["DVARKA DEEPWOOD - NOSTROMO WRECKAGE".into()];
    assert!(apply_tab_map(&shared, &job, &nostromo));
    {
        let mut s = shared.write_or_recover();
        assert!(!s.cfg.map_hidden && s.overlays_dirty);
        assert!(s.match_state.hidden_by_endgame_at.is_none());
        assert_eq!(Some(s.map_requests.generation), job.map_generation);
        assert!(!s.map_requests.pending);
        s.cfg.map_hidden = true; // A manually hidden map stays hidden.
    }
    assert!(apply_tab_map(&shared, &job, &nostromo));
    {
        let mut s = shared.write_or_recover();
        assert!(s.cfg.map_hidden);
        s.cfg.map_hidden = false;
        job.map_generation = Some(s.map_requests.begin());
    }
    assert!(!apply_tab_map(&shared, &job, &["THE SUBDIVISIONS - ???".into()]));
    assert!(apply_tab_map(&shared, &job, &["THE SUBDIVISIONS - HARTSHORNE MALL".into()]));
    let mut s = shared.write_or_recover();
    assert!(s.loaded_map.is_none());
    assert!(s.ocr_status.contains("Hartshorne Mall"));
    assert!(!s.map_requests.finish(job.map_generation.unwrap()), "discard the earlier download");
}

#[test]
fn tab_map_keeps_the_existing_scheme_and_rejects_a_stale_read() {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
    let catalog = MapCatalog::load(root);
    let current = catalog.entries.iter().find(|entry| {
        entry.creator == "Hens333" && entry.name_en == "Nostromo Wreckage"
    }).unwrap().clone();
    let mut cfg = Config { map_creator: current.creator.clone(), ..Config::default() };
    cfg.map.enabled = true;
    let mut runtime = SharedRuntime::new(cfg, root, catalog, None);
    runtime.loaded_map = Some(LoadedMapImage {
        file_path: current.file_path.clone(),
        md5: None,
        creator: current.creator,
        title: current.name_en,
        picture: image::RgbaImage::new(16, 16).into(),
    });
    let mut job = TabJob {
        revision: runtime.tab_revision(),
        map_generation: Some(runtime.map_requests.generation),
        map_ocr_lang_mode: 0,
        press_seq: 1,
        since_press_ms: 150,
        ui_scale_pct: 100,
        frame: Frame::empty(),
    };
    let shared = Arc::new(RwLock::new(runtime));
    assert!(apply_tab_map(&shared, &job, &["DVARKA DEEPWOOD - NOSTROMO WRECKAGE".into()]));
    {
        let mut s = shared.write_or_recover();
        assert_eq!(s.map_requests.generation, job.map_generation.unwrap());
        assert_eq!(s.loaded_map.as_ref().unwrap().file_path, current.file_path);
        s.advance_match();
    }
    let other = ["DVARKA DEEPWOOD - TOBA LANDING".into()];
    assert!(!apply_tab_map(&shared, &job, &other));
    {
        let mut s = shared.write_or_recover();
        job.revision = s.tab_revision();
        s.map_requests.begin();
    }
    assert!(!apply_tab_map(&shared, &job, &other));
    assert_eq!(shared.read_or_recover().loaded_map.as_ref().unwrap().file_path, current.file_path);
}

#[test]
fn tab_after_clear_has_a_new_press_id_and_requires_a_new_press() {
    let start = Instant::now();
    let ms = |value| start + Duration::from_millis(value);
    let mut capture = TabCapture::default();
    capture.poll_elapsed(ms(0), true);
    let completed_press = capture.press_seq;
    capture.cancel(true);
    assert!(capture.poll_elapsed(ms(40), true).is_none());
    assert!(capture.poll_elapsed(ms(60), false).is_none());
    assert!(capture.poll_elapsed(ms(80), true).is_none());
    assert_ne!(completed_press, capture.press_seq);
    assert!(capture.poll_elapsed(ms(120), false).is_some());
}

#[test]
fn quick_tab_tap_still_probes_after_release_and_stops_after_a_read() {
    let start = Instant::now();
    let mut capture = TabCapture::default();
    let ms = |t| start + Duration::from_millis(t);
    assert!(!capture.poll(ms(0), true));
    assert!(!capture.poll(ms(24), false));
    assert!(capture.poll(ms(40), false));
    assert!(!capture.poll(ms(120), false));
    assert!(capture.poll(ms(140), false));
    capture.accepted();
    assert!(!capture.poll(ms(440), false));
    assert!(!capture.poll(ms(500), true));
    assert!(capture.poll(ms(550), true));
    assert!(capture.poll(ms(2_000), true));
    assert!(!capture.poll(ms(2_250), true));
    assert!(capture.poll(ms(2_300), true));
    assert!(!capture.poll(ms(2_305), false));
    assert!(!capture.poll(ms(2_490), false));
}

#[test]
fn held_tab_restarts_after_match_or_viewport_changes_but_respects_manual_clear() {
    let start = Instant::now();
    let ms = |value| start + Duration::from_millis(value);
    let lobby = TabRevision { match_epoch: 0, perk_generation: 0, vision_revision: 0 };
    let loading = TabRevision { match_epoch: 1, perk_generation: 1, ..lobby };
    let resized = TabRevision { vision_revision: 1, ..loading };
    let cleared = TabRevision { perk_generation: 2, ..resized };
    let mut capture = TabCapture::default();
    assert!(!capture.poll(ms(0), true));
    assert!(capture.poll(ms(40), true));
    let lobby_press = capture.press_seq;
    capture.change_context(Some(lobby), loading, true);
    assert!(!capture.poll(ms(4000), true));
    assert!(capture.poll(ms(4040), true));
    assert_ne!(capture.press_seq, lobby_press);
    capture.change_context(Some(loading), resized, true);
    assert!(!capture.poll(ms(5000), true));
    assert!(capture.poll(ms(5040), true));
    capture.change_context(Some(resized), cleared, true);
    assert!(!capture.poll(ms(6000), true));
    assert!(!capture.poll(ms(6100), false));
    assert!(!capture.poll(ms(6200), true));
    assert!(capture.poll(ms(6240), true));
}

#[test]
fn tab_worker_recovers_after_loading_frame_with_key_still_held() {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
    let image = image::open(root.join("tests/fixtures/teammate-perks/pair02.png"))
        .unwrap()
        .into_rgba8();
    let (w, h) = image.dimensions();
    let mut pixels = image.into_raw();
    for pixel in pixels.chunks_exact_mut(4) {
        pixel.swap(0, 2);
    }
    let ready = Frame::from_bgra(w, h, pixels);
    let cfg = Config { tp_enabled: true, ..Config::default() };
    let shared = Arc::new(RwLock::new(SharedRuntime::new(cfg, root, MapCatalog::load(root), None)));
    let worker = TabWorker::spawn(shared.clone(), egui::Context::default());
    let start = Instant::now();
    let mut capture = TabCapture::default();
    assert!(capture.poll_elapsed(start, true).is_none());
    let elapsed = capture.poll_elapsed(start + Duration::from_millis(40), true).unwrap();
    worker.submit_test_frame(Frame::from_bgra(w, h, vec![0; (w * h * 4) as usize]),
        100, elapsed, capture.press_seq, true);
    assert!(worker.wait_until_idle(TAB_OCR_TIMEOUT));
    assert!(!shared.read_or_recover().tp.has_match_perks());
    worker.sync_completed(&mut capture);
    let elapsed = capture.poll_elapsed(start + Duration::from_secs(9), true).unwrap();
    worker.submit_test_frame(ready.clone(), 100, elapsed, capture.press_seq, true);
    assert!(worker.wait_until_idle(TAB_OCR_TIMEOUT));

    let mut s = shared.write_or_recover();
    assert!(!s.tp.any_assigned(), "the loading sequence did not supply HUD portraits");
    s.tp.update_hud_portraits(&ready, 100, [false; 4]);
    assert!(s.tp.any_assigned(), "the queued reads must bind once the portraits are available");
}

#[test]
fn temporary_hud_loss_preserves_match_perks_and_queued_tab() {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
    let mut s = SharedRuntime::new(Config::default(), root, MapCatalog::load(root), None);
    let image = image::open(root.join("tests/fixtures/teammate-perks/pair02.png")).unwrap().to_rgba8();
    let (width, height) = image.dimensions();
    let mut bgra = image.into_raw();
    for pixel in bgra.chunks_exact_mut(4) { pixel.swap(0, 2); }
    let frame = Frame::from_bgra(width, height, bgra);
    let t0 = frame.captured_at;
    s.note_hud_visibility(true, t0);
    s.tp.update_hud_portraits(&frame, 100, [false; 4]);
    assert!(s.tp.try_read_tab_scoreboard(&frame, 100));
    let tab = s.tab_revision();
    s.note_hud_visibility(false, t0 + Duration::from_secs(1));
    s.note_hud_visibility(false, t0 + Duration::from_secs(17));
    s.note_hud_visibility(true, t0 + Duration::from_secs(18));
    assert!(s.tab_revision() == tab);
    assert!(s.tp.any_assigned());
    assert!(s.is_new_match_intro(t0 + Duration::from_secs(17)));
    s.confirm_new_map_intro(t0 + Duration::from_secs(17));
    assert!(s.tab_revision() != tab);
    assert!(!s.tp.has_match_perks());
    assert!(!s.is_new_match_intro(t0 + Duration::from_secs(17)));
}

#[test]
fn a_same_map_tab_read_defeats_older_intro_without_needing_a_new_download() {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
    let catalog = MapCatalog::load(root);
    let entry = catalog.entries.iter().find(|e| {
        e.creator == "Hens333" && e.name_en == "Nostromo Wreckage"
    }).unwrap().clone();
    let mut cfg = Config { map_creator: entry.creator.clone(), ..Config::default() };
    cfg.map.enabled = true;
    cfg.map_auto_detect = true;
    cfg.map_detect_on_tab = true;
    let mut s = SharedRuntime::new(cfg, root, catalog, None);
    s.loaded_map = Some(LoadedMapImage {
        file_path: entry.file_path.clone(),
        md5: None,
        creator: entry.creator,
        title: entry.name_en,
        picture: image::RgbaImage::new(4, 4).into(),
    });
    let now = Instant::now();
    let old = Frame::from_bgra_at(4, 4, vec![255; 64], 0, 0, now - Duration::from_millis(100));
    let tab = TabJob {
        revision: s.tab_revision(),
        map_generation: Some(s.map_requests.generation),
        map_ocr_lang_mode: 0,
        press_seq: 1,
        since_press_ms: 150,
        ui_scale_pct: 100,
        frame: Frame::from_bgra_at(4, 4, vec![255; 64], 0, 0, now),
    };
    let shared = Arc::new(RwLock::new(s));
    let (ack_tx, ack_rx) = std::sync::mpsc::channel();
    let worker = spawn_ocr_worker_with(shared.clone(), egui::Context::default(), move |_, _| {
        move |_: &Frame, _| {
            let _ = ack_tx.send(());
            vec!["MIDWICH ELEMENTARY SCHOOL".into()]
        }
    });
    assert!(apply_tab_map(&shared, &tab, &["DVARKA DEEPWOOD - NOSTROMO WRECKAGE".into()]));
    let mut manual = false;
    assert!(queue_map_ocr(&worker, old, 2, tab.map_generation.unwrap(), (tab.revision.match_epoch, tab.revision.vision_revision), &mut manual).unwrap());
    ack_rx.recv_timeout(Duration::from_secs(2)).unwrap();
    queue_endgame_sample(&worker, Frame::empty(), 0, (tab.revision.match_epoch, tab.revision.vision_revision));
    ack_rx.recv_timeout(Duration::from_secs(2)).unwrap();
    let s = shared.read_or_recover();
    assert_eq!(s.map_requests.generation, tab.map_generation.unwrap());
    assert_eq!(s.loaded_map.as_ref().unwrap().file_path, entry.file_path);
}

#[test]
fn hud_capture_covers_names_without_reading_the_center_of_the_screen() {
    for (width, height) in [(1280, 720), (1920, 1080), (3440, 1440)] {
        let strip = hud_capture_width(width, height);
        assert!(strip as f32 >= 398.0 * 1.15 * height as f32 / 1080.0);
        assert!(strip < width / 2);
    }
}

#[test]
fn tab_recognition_does_not_block_hotkeys_bounds_queue_and_ignores_stale_match() {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
    let load_fixture = |name: &str| -> Frame {
        let image = image::open(root.join(format!("tests/fixtures/teammate-perks/{name}.png")))
            .unwrap()
            .to_rgba8();
        let mut bgra = image.into_raw();
        for p in bgra.chunks_exact_mut(4) {
            p.swap(0, 2);
        }
        Frame::from_bgra(1920, 1080, bgra)
    };
    let frame_a = load_fixture("pair02");
    let frame_b = load_fixture("pair03");

    let tmp = tempfile::tempdir().unwrap();
    let log_path = tmp.path().join("tab_async_diag.log");

    let mut cfg = Config::default();
    cfg.tp_enabled = true;
    cfg.diag_log_enabled = true;
    cfg.crosshair.enabled = false;

    let mut rt = SharedRuntime::new(cfg, root, MapCatalog::load(root), None);
    rt.diag_log = DiagLog::with_path_and_limit(log_path.clone(), 64 * 1024);
    rt.tp.update_hud_portraits(&frame_a, 100, [false; 4]);
    let shared = Arc::new(RwLock::new(rt));
    let bw_cat = Arc::new(IconCatalog::load(root));
    let bw_det = Arc::new(BloodwebDetector::load(root));
    let bw_ctrl = Arc::new(Mutex::new(BloodwebController::new()));

    let runs = Arc::new(AtomicUsize::new(0));
    let runs_bg = runs.clone();
    let (started_tx, started_rx) = std::sync::mpsc::channel();
    let (resume_tx, resume_rx) = std::sync::mpsc::channel();
    let tab_worker = TabWorker::spawn_with(shared.clone(), egui::Context::default(), move |f, scale| {
        runs_bg.fetch_add(1, Ordering::SeqCst);
        started_tx.send(()).unwrap();
        resume_rx.recv_timeout(Duration::from_secs(5))
            .expect("recognition must not block the input thread");
        analyze_tab_scoreboard(f, scale)
    });

    // A short tap captures a frame while the input thread can still handle hotkeys.
    let start = Instant::now();
    let mut tab_capture = TabCapture::default();
    assert!(tab_capture.poll_elapsed(start, true).is_none());
    assert!(tab_capture.poll_elapsed(start + Duration::from_millis(15), false).is_none());
    let since_ms = tab_capture
        .poll_elapsed(start + Duration::from_millis(40), false)
        .expect("quick tap must still probe at +40ms");

    tab_worker.submit_test_frame(frame_a.clone(), 100, since_ms, tab_capture.press_seq, false);
    started_rx.recv_timeout(Duration::from_secs(2)).unwrap();
    handle_hotkey("c_toggle", &shared, &bw_cat, &bw_det, &bw_ctrl);
    assert!(shared.read_or_recover().cfg.crosshair.enabled, "hotkey must apply immediately");

    // Keep the worker occupied while rapid Tab presses replace the pending job.
    for i in 0..20u64 {
        let t = start + Duration::from_millis(50 + i * 2);
        let _ = tab_capture.poll_elapsed(t, true);
        if let Some(el) = tab_capture.poll_elapsed(t + Duration::from_millis(36), true) {
            tab_worker.submit_test_frame(frame_a.clone(), 100, el, tab_capture.press_seq, true);
            assert!(
                tab_worker.queued_len() <= 1,
                "rapid Tab presses grew queue beyond 1: {}",
                tab_worker.queued_len()
            );
        }
        let _ = tab_capture.poll_elapsed(t + Duration::from_millis(37), false);
    }

    for _ in 0..=tab_worker.queued_len() {
        resume_tx.send(()).unwrap();
    }
    assert!(tab_worker.wait_until_idle(Duration::from_secs(4)));
    started_rx.try_iter().for_each(drop);
    assert!(
        runs.load(Ordering::SeqCst) <= 2,
        "expected bounded queue to run at most 2 recognitions, ran {}",
        runs.load(Ordering::SeqCst)
    );
    tab_worker.sync_completed(&mut tab_capture);
    assert!(
        tab_capture.pending_since.is_none(),
        "TabCapture must stop probing once full scoreboard read completes"
    );

    // 3. Stale Tab recognition from Match A finishing after Match B starts must NOT touch Match B's perks!
    let m_t0 = Instant::now();
    {
        let mut s = shared.write_or_recover();
        s.note_hud_visibility(true, m_t0);
    }
    // Submit Match A (`pair02`, 12 perks) right before Match A ends
    tab_worker.submit_test_frame(frame_a.clone(), 100, 45, 99, true);
    started_rx.recv_timeout(Duration::from_secs(2)).unwrap();

    // Match B has an empty perk slot while the old Match A read is still in flight.
    {
        let mut s = shared.write_or_recover();
        s.note_hud_visibility(false, m_t0 + Duration::from_secs(1));
        s.tp.clear_if_match_ended();
        s.note_hud_visibility(true, m_t0 + Duration::from_secs(5));
        s.tp.update_hud_portraits(&frame_b, 100, [false; 4]);
        assert!(s.tp.try_read_tab_scoreboard(&frame_b, 100));
        assert!(s.tp.slots[2].as_ref().unwrap().tiles[3].is_none());
    }

    resume_tx.send(()).unwrap();
    assert!(tab_worker.wait_until_idle(Duration::from_secs(4)));

    {
        let s = shared.read_or_recover();
        assert!(
            s.tp.slots[2].as_ref().unwrap().tiles[3].is_none(),
            "stale Match A Tab result overwrote Match B perks!"
        );
    }
    let log_txt = std::fs::read_to_string(&log_path).unwrap_or_default();
    assert!(
        log_txt.contains("outcome=stale_match_ignored"),
        "diagnostic log should record stale_match_ignored, got:\n{log_txt}"
    );
}

#[test]
fn stale_tab_capture_never_reaches_the_recognizer() {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
    let mut cfg = Config::default();
    cfg.tp_enabled = true;
    let shared = Arc::new(RwLock::new(SharedRuntime::new(cfg, root, MapCatalog::load(root), None)));
    let tab_worker = TabWorker::spawn_with(shared.clone(), egui::Context::default(), |_, _| {
        panic!("stale frame reached the recognizer");
    });
    let revision = shared.read_or_recover().tab_revision();
    let mut frame = Frame::from_bgra(2, 2, vec![0; 16]);
    frame.captured_at = Instant::now() - Duration::from_secs(1);
    tab_worker.submit(TabJob {
        revision, map_generation: None, map_ocr_lang_mode: 0, press_seq: 1, since_press_ms: 40,
        ui_scale_pct: 100, frame,
    }, true);
    assert!(tab_worker.wait_until_idle(Duration::from_secs(1)));
    assert!(shared.read_or_recover().tp.status.contains("Не удалось захватить"));
}

#[test]
fn manual_perk_clear_blocks_in_flight_tab_worker_and_pending_probes() {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
    let image = image::open(root.join("tests/fixtures/teammate-perks/pair02.png"))
        .unwrap()
        .to_rgba8();
    let mut bgra = image.into_raw();
    for p in bgra.chunks_exact_mut(4) {
        p.swap(0, 2);
    }
    let frame = Frame::from_bgra(1920, 1080, bgra);

    let mut cfg = Config::default();
    cfg.tp_enabled = true;
    let mut rt = SharedRuntime::new(cfg, root, MapCatalog::load(root), None);
    rt.tp.update_hud_portraits(&frame, 100, [false; 4]);
    let shared = Arc::new(RwLock::new(rt));

    let (started_tx, started_rx) = std::sync::mpsc::channel::<()>();
    let (release_tx, release_rx) = std::sync::mpsc::channel::<()>();
    let tab_worker = TabWorker::spawn_with(shared.clone(), egui::Context::default(), move |f, scale| {
        let _ = started_tx.send(());
        let _ = release_rx.recv();
        analyze_tab_scoreboard(f, scale)
    });

    let now = Instant::now();
    let mut tab_capture = TabCapture::default();
    let _ = tab_capture.poll_elapsed(now, true);
    let since_ms = tab_capture.poll_elapsed(now + Duration::from_millis(40), false).unwrap();
    tab_worker.submit_test_frame(frame.clone(), 100, since_ms, tab_capture.press_seq, false);
    started_rx.recv_timeout(Duration::from_secs(2)).unwrap();

    // User clicks "Очистить текущий матч" while background Tab recognition is still running!
    {
        let mut s = shared.write_or_recover();
        s.tp.clear();
        s.overlays_dirty = true;
    }

    // Background Tab recognition finishes and subsequent HUD portrait scan runs.
    release_tx.send(()).unwrap();
    assert!(tab_worker.wait_until_idle(Duration::from_secs(3)));
    {
        let mut s = shared.write_or_recover();
        s.tp.update_hud_portraits(&frame, 100, [false; 4]);
        assert!(
            !s.tp.any_assigned() && !s.tp.has_match_perks(),
            "background Tab restored perks after manual clear!"
        );
    }

    // Capture began before Clear, but the frame arrived at the queue afterward.
    let old_revision = {
        let mut s = shared.write_or_recover();
        let revision = s.tab_revision();
        s.tp.clear();
        s.tp.update_hud_portraits(&frame, 100, [false; 4]);
        revision
    };
    let mut fresh_frame = frame.clone();
    fresh_frame.captured_at = Instant::now();
    tab_worker.submit(TabJob {
        revision: old_revision,
        map_generation: None,
        map_ocr_lang_mode: 0,
        press_seq: 2,
        since_press_ms: 40,
        ui_scale_pct: 100,
        frame: fresh_frame,
    }, false);
    started_rx.recv_timeout(Duration::from_secs(2)).unwrap();
    release_tx.send(()).unwrap();
    assert!(tab_worker.wait_until_idle(Duration::from_secs(3)));
    assert!(!shared.read_or_recover().tp.has_match_perks());

    // Also verify disabling `tp_enabled` (e.g. Ctrl+F9) while TabWorker is in flight drops the result,
    // and `clear_pending()` flushes any queued frame.
    {
        let mut s = shared.write_or_recover();
        s.tp.update_hud_portraits(&frame, 100, [false; 4]);
    }
    tab_worker.submit_test_frame(frame.clone(), 100, 40, 3, true);
    started_rx.recv_timeout(Duration::from_secs(2)).unwrap();
    tab_worker.submit_test_frame(frame.clone(), 100, 140, 3, true);
    assert_eq!(tab_worker.queued_len(), 1);
    {
        let mut s = shared.write_or_recover();
        s.cfg.tp_enabled = false;
        s.tp.bump_generation();
    }
    tab_worker.clear_pending();
    assert_eq!(tab_worker.queued_len(), 0);
    release_tx.send(()).unwrap();
    assert!(tab_worker.wait_until_idle(Duration::from_secs(3)));
    {
        let mut s = shared.write_or_recover();
        s.tp.update_hud_portraits(&frame, 100, [false; 4]);
        assert!(!s.tp.any_assigned() && !s.tp.has_match_perks());
    }
}

#[test]
fn tab_unhides_new_map_and_restarted_auto_hidden_map_while_respecting_manual_hide() {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
    let catalog = MapCatalog::load(root);
    let nostromo = catalog.entries.iter().find(|e| {
        e.creator == "Hens333" && e.name_en == "Nostromo Wreckage"
    }).unwrap().clone();
    let toba = catalog.entries.iter().find(|e| {
        e.creator == "Hens333" && e.name_en == "Toba Landing"
    }).unwrap().clone();

    // Case 1: App restarted after endgame auto-hide (`map_hidden = true, map_auto_hidden = true`).
    // Even the exact same map must unhide immediately when detected via Tab.
    let mut cfg = Config {
        map_hidden: true,
        map_auto_hidden: true,
        map_auto_show_on_detect: true,
        map_last_key: nostromo.file_path.clone(),
        ..Config::default()
    };
    cfg.map.enabled = true;
    let mut s = SharedRuntime::new(cfg, root, MapCatalog::load(root), None);
    assert!(s.match_state.hidden_by_endgame_at.is_some(), "restart must restore auto-hidden marker");
    s.loaded_map = Some(LoadedMapImage {
        file_path: nostromo.file_path.clone(),
        md5: nostromo.md5.clone(),
        creator: nostromo.creator.clone(),
        title: nostromo.name_en.clone(),
        picture: image::RgbaImage::new(8, 8).into(),
    });
    let job = TabJob {
        revision: s.tab_revision(),
        map_generation: Some(s.map_requests.generation),
        map_ocr_lang_mode: 0,
        press_seq: 1,
        since_press_ms: 120,
        ui_scale_pct: 100,
        frame: Frame::empty(),
    };
    let shared = Arc::new(RwLock::new(s));
    assert!(apply_tab_map(&shared, &job, &["DVARKA DEEPWOOD - NOSTROMO WRECKAGE".into()]));
    {
        let mut s = shared.write_or_recover();
        assert!(!s.cfg.map_hidden && !s.cfg.map_auto_hidden, "same map after auto-hide restart must unhide");
        // Manual hide during the same match must stay hidden when Tab reads the same map again.
        s.cfg.map_hidden = true;
        s.cfg.map_auto_hidden = false;
        s.match_state.hidden_by_endgame_at = None;
    }
    assert!(apply_tab_map(&shared, &job, &["DVARKA DEEPWOOD - NOSTROMO WRECKAGE".into()]));
    assert!(shared.read_or_recover().cfg.map_hidden, "manual hide on same map must stay hidden");

    // Case 2: Detecting a DIFFERENT map via Tab while `map_hidden = true` and `hidden_by_endgame_at = None`
    // (e.g. legacy settings.json or new match) must unhide automatically when `map_auto_show_on_detect` is ON.
    let next_job = {
        let s = shared.read_or_recover();
        TabJob {
            revision: s.tab_revision(),
            map_generation: Some(s.map_requests.generation),
            map_ocr_lang_mode: 0,
            press_seq: 2,
            since_press_ms: 120,
            ui_scale_pct: 100,
            frame: Frame::empty(),
        }
    };
    assert!(apply_tab_map(&shared, &next_job, &["DVARKA DEEPWOOD - TOBA LANDING".into()]));
    let s = shared.read_or_recover();
    assert!(!s.cfg.map_hidden, "different map detected via Tab must unhide");
    assert_eq!(s.cfg.map_last_key, toba.file_path);
}

#[test]
fn early_spawn_tab_ocr_commits_across_delayed_map_intro_epoch() {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
    let image = image::open(root.join("tests/fixtures/teammate-perks/pair02.png"))
        .unwrap()
        .to_rgba8();
    let (w, h) = image.dimensions();
    let mut bgra = image.into_raw();
    for px in bgra.chunks_exact_mut(4) {
        px.swap(0, 2);
    }
    let frame = Frame::from_bgra(w, h, bgra);

    let mut cfg = Config::default();
    cfg.tp_enabled = true;
    let mut s = SharedRuntime::new(cfg, root, MapCatalog::load(root), None);
    let t0 = Instant::now();
    s.note_hud_visibility(true, t0 - Duration::from_secs(40));
    s.note_hud_visibility(false, t0 - Duration::from_secs(10));
    s.note_hud_visibility(true, t0 - Duration::from_secs(1));
    s.tp.update_hud_portraits(&frame, 100, [false; 4]);
    let pre_intro_rev = s.tab_revision();
    let shared = Arc::new(RwLock::new(s));

    let (started_tx, started_rx) = std::sync::mpsc::channel();
    let (release_tx, release_rx) = std::sync::mpsc::channel();
    let worker = TabWorker::spawn_with(shared.clone(), egui::Context::default(), move |f, scale| {
        let _ = started_tx.send(());
        let _ = release_rx.recv();
        crate::teammate_perks::analyze_tab_for_overlay(f, scale)
    });

    let mut tab_frame = frame.clone();
    tab_frame.captured_at = Instant::now();
    let intro_at = tab_frame.captured_at - Duration::from_millis(200);
    worker.submit(
        TabJob {
            revision: pre_intro_rev,
            map_generation: None,
            map_ocr_lang_mode: 0,
            press_seq: 1,
            since_press_ms: 80,
            ui_scale_pct: 100,
            frame: tab_frame,
        },
        true,
    );
    started_rx.recv_timeout(Duration::from_secs(2)).unwrap();

    // While Tab OCR is in flight, delayed map intro OCR confirms Match B and bumps epoch!
    {
        let mut s = shared.write_or_recover();
        s.confirm_new_map_intro(intro_at);
        assert_eq!(s.match_state.epoch, pre_intro_rev.match_epoch + 1);
        assert!(s.match_state.in_match_hud_visible(), "live Match B HUD must be preserved");
    }
    release_tx.send(()).unwrap();
    assert!(worker.wait_until_idle(Duration::from_secs(15)));

    let s = shared.read_or_recover();
    assert!(
        s.tp.has_match_perks() && s.tp.any_assigned(),
        "Bug 4 regression: early-spawn Tab OCR must commit across confirm_new_map_intro epoch bump!"
    );
}

#[test]
fn tab_capture_stops_probing_after_held_release_and_manual_ocr_beats_endgame() {
    // 1. Long Tab hold (>= 380ms) with held probes stops immediately on release,
    //    while a short DBD toggle-Tab tap (~45-150ms) keeps probing post-release through
    //    the 420ms grace window so first-open UE5 fade-in/texture streaming still completes
    //    on the VERY FIRST Tab press!
    let t0 = Instant::now();
    let mut cap = TabCapture::default();
    assert_eq!(cap.poll_elapsed(t0, true), None);
    assert!(cap.poll_elapsed(t0 + Duration::from_millis(45), true).is_some());
    assert!(
        cap.poll_elapsed(t0 + Duration::from_millis(400), true).is_some(),
        "long hold probes while held"
    );
    assert_eq!(
        cap.poll_elapsed(t0 + Duration::from_millis(420), false),
        None,
        "releasing Tab after a long >=380ms hold with held probes must stop probing immediately"
    );

    // Short ~90ms toggle-Tab tap (held probe at 45ms, released at 90ms): MUST continue probing
    // post-release at ~120ms/220ms until completed or 420ms post-release grace expires!
    let t_tap = t0 + Duration::from_secs(1);
    assert_eq!(cap.poll_elapsed(t_tap, true), None);
    assert_eq!(cap.poll_elapsed(t_tap + Duration::from_millis(45), true), Some(45));
    assert_eq!(cap.poll_elapsed(t_tap + Duration::from_millis(75), true), Some(75));
    assert_eq!(cap.poll_elapsed(t_tap + Duration::from_millis(90), false), None);
    assert_eq!(
        cap.poll_elapsed(t_tap + Duration::from_millis(105), false),
        Some(105),
        "short toggle-Tab tap must continue probing post-release while Match Details finishes fading in"
    );
    assert_eq!(
        cap.poll_elapsed(t_tap + Duration::from_millis(210), false),
        Some(210),
        "short toggle-Tab tap must keep 100ms follow-up cadence post-release"
    );
    assert_eq!(
        cap.poll_elapsed(t_tap + Duration::from_millis(520), false),
        None,
        "post-release grace must expire cleanly after 420ms"
    );

    // Ultra-short <35ms tap with zero held probes ALSO probes cleanly post-release!
    let t1 = t0 + Duration::from_secs(3);
    assert_eq!(cap.poll_elapsed(t1, true), None);
    assert!(
        cap.poll_elapsed(t1 + Duration::from_millis(45), false).is_some(),
        "quick <35ms Tab tap with zero held probes must still probe within post-release grace"
    );

    // 2. Manual Ctrl+F8 Map OCR (`force_ocr = true`) runs AHEAD of queued Endgame OCR!
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let rt = SharedRuntime::new(Config::default(), &root, MapCatalog::load(&root), None);
    let shared = Arc::new(RwLock::new(rt));
    let (block_tx, block_rx) = std::sync::mpsc::channel::<()>();
    let (order_tx, order_rx) = std::sync::mpsc::channel::<u32>();
    let ocr_tx = spawn_ocr_worker_with(shared.clone(), egui::Context::default(), move |_, _| {
        move |f: &Frame, _| {
            if f.width == 10 {
                let _ = order_tx.send(10);
                let _ = block_rx.recv();
            } else {
                let _ = order_tx.send(f.width);
            }
            Vec::new()
        }
    });
    let epoch = { let s = shared.read_or_recover(); (s.match_state.epoch, s.vision_revision) };
    let mut f_bg = false;
    assert!(queue_map_ocr(&ocr_tx, Frame::from_bgra(10, 10, vec![0; 400]), 0, 0, epoch, &mut f_bg).unwrap());
    assert_eq!(order_rx.recv_timeout(Duration::from_secs(2)).unwrap(), 10);
    // Queue Endgame (width 11) BEFORE Manual Map (width 13, force_ocr = true)
    queue_endgame_sample(&ocr_tx, Frame::from_bgra(11, 11, vec![0; 484]), 0, epoch);
    let mut f_manual = true;
    assert!(queue_map_ocr(&ocr_tx, Frame::from_bgra(13, 13, vec![0; 676]), 0, 0, epoch, &mut f_manual).unwrap());
    block_tx.send(()).unwrap();
    assert_eq!(order_rx.recv_timeout(Duration::from_secs(2)).unwrap(), 13);
    assert_eq!(order_rx.recv_timeout(Duration::from_secs(2)).unwrap(), 11);
}

#[test]
fn tab_capture_quick_first_press_gets_second_probe_and_retries_empty_pre_tab_frame() {
    let t0 = Instant::now();
    // 1. Quick 95ms first Tab hold gets BOTH 35ms and 90ms probes BEFORE release!
    let mut cap = TabCapture::default();
    assert_eq!(cap.poll_elapsed(t0, true), None);
    assert_eq!(cap.poll_elapsed(t0 + Duration::from_millis(35), true), Some(35));
    cap.note_probe_result(t0 + Duration::from_millis(35), true, true);
    assert_eq!(
        cap.poll_elapsed(t0 + Duration::from_millis(90), true),
        Some(90),
        "2nd probe must fire at 90ms (55ms cadence) so quick ~95-130ms first Tab presses read a post-fade scoreboard"
    );
    cap.note_probe_result(t0 + Duration::from_millis(90), true, true);
    assert_eq!(cap.poll_elapsed(t0 + Duration::from_millis(95), false), None);
    // Toggle-Tab follow-up: because the key was only held 95ms (< 380ms), the next post-release
    // probe still fires at 120ms+ if TabWorker hasn't finished all 12 perks yet!
    assert_eq!(cap.poll_elapsed(t0 + Duration::from_millis(125), false), Some(125));

    // 2. If probe #1 at 35ms returns Frame::empty() because DXGI hadn't seen a post-Tab frame yet,
    //    note_probe_result clears probed_while_held and retries 25ms later (even if released shortly after)!
    let mut cap2 = TabCapture::default();
    assert_eq!(cap2.poll_elapsed(t0, true), None);
    assert_eq!(cap2.poll_elapsed(t0 + Duration::from_millis(35), true), Some(35));
    cap2.note_probe_result(t0 + Duration::from_millis(35), false, true);
    assert!(
        !cap2.probed_while_held,
        "empty pre-Tab capture must NOT mark probed_while_held and abort on release"
    );
    assert_eq!(
        cap2.poll_elapsed(t0 + Duration::from_millis(60), false),
        Some(60),
        "25ms retry after empty pre-Tab capture must still fire on quick release"
    );
}

#[test]
fn first_tab_exiting_lobby_marks_overlays_dirty_even_when_perks_were_already_pending() {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
    let image = image::open(root.join("tests/fixtures/teammate-perks/pair02.png"))
        .unwrap()
        .to_rgba8();
    let (w, h) = image.dimensions();
    let mut bgra = image.into_raw();
    for px in bgra.chunks_exact_mut(4) {
        px.swap(0, 2);
    }
    let frame = Frame::from_bgra(w, h, bgra);

    let mut cfg = Config::default();
    cfg.tp_enabled = true;
    let mut s = SharedRuntime::new(cfg, root, MapCatalog::load(root), None);
    let t0 = Instant::now();
    s.tp.update_hud_portraits(&frame, 100, [false; 4]);
    assert!(s.tp.try_read_tab_scoreboard(&frame, 100));
    // Simulate lingering Confirmed Lobby phase right when perks exist and Tab confirms InMatch:
    s.match_state.enter_lobby(t0, LobbyReason::EndgameOcr, false);
    assert!(s.match_state.is_confirmed_lobby());
    s.overlays_dirty = false;
    let shared = Arc::new(RwLock::new(s));

    let worker = TabWorker::spawn_with(shared.clone(), egui::Context::default(), |f, scale| {
        crate::teammate_perks::analyze_tab_for_overlay(f, scale)
    });
    worker.submit_test_frame(frame, 100, 90, 1, true);
    assert!(worker.wait_until_idle(Duration::from_secs(10)));

    let s = shared.read_or_recover();
    assert!(!s.match_state.is_confirmed_lobby(), "Tab read must exit Lobby");
    assert!(
        s.overlays_dirty,
        "exiting Lobby via Tab must set overlays_dirty even when perks were unchanged"
    );
}

#[test]
fn first_tab_burst_cadence_and_partial_frame_upgrade_on_same_press() {
    // 1. Tight 30ms early burst (35 -> 65 -> 95 -> 125ms) guarantees quick ~75-105ms first Tab
    //    holds capture a mature post-fade frame before release.
    let t0 = Instant::now();
    let mut cap = TabCapture::default();
    assert_eq!(cap.poll_elapsed(t0, true), None);
    assert_eq!(cap.poll_elapsed(t0 + Duration::from_millis(35), true), Some(35));
    cap.note_probe_result(t0 + Duration::from_millis(35), true, true);
    assert_eq!(cap.poll_elapsed(t0 + Duration::from_millis(65), true), Some(65));
    cap.note_probe_result(t0 + Duration::from_millis(65), true, true);
    assert_eq!(cap.poll_elapsed(t0 + Duration::from_millis(95), true), Some(95));
    cap.note_probe_result(t0 + Duration::from_millis(95), true, true);
    assert_eq!(cap.poll_elapsed(t0 + Duration::from_millis(125), true), Some(125));

    // 2. Partial first-Tab read (3 + 1 + 1 = 5 perks at 160ms) must NOT prematurely latch
    //    `perks_done_seq`, and a follow-up full 12-perk frame on the SAME press must upgrade cleanly!
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
    let image = image::open(root.join("tests/fixtures/teammate-perks/pair02.png"))
        .unwrap()
        .to_rgba8();
    let (w, h) = image.dimensions();
    let mut bgra = image.into_raw();
    for px in bgra.chunks_exact_mut(4) {
        px.swap(0, 2);
    }
    let full_frame = Frame::from_bgra(w, h, bgra);
    let full_analysis = crate::teammate_perks::analyze_tab_for_overlay(&full_frame, 100);
    assert_eq!(full_analysis.read_perks, 12);

    // Mask out 1..3 perk diamonds per teammate row on a real Tab frame to simulate partial first-Tab loading
    // (still leaving >= 1 perk on every teammate row so `scoreboard_read_complete()` becomes true).
    let mut partial_frame = full_frame.clone();
    let blank_diamond = |frame: &mut Frame, cx: usize, cy: usize| {
        let fw = frame.width as usize;
        let fh = frame.height as usize;
        let stride = fw * 4;
        let raw = frame.bgra_mut();
        for y in cy.saturating_sub(24)..=(cy + 24).min(fh - 1) {
            for x in cx.saturating_sub(24)..=(cx + 24).min(fw - 1) {
                let off = y * stride + x * 4;
                raw[off] = 28;
                raw[off + 1] = 26;
                raw[off + 2] = 24;
                raw[off + 3] = 255;
            }
        }
    };
    for &ry in &[255usize, 368, 482, 596] {
        blank_diamond(&mut partial_frame, 852, ry);
        blank_diamond(&mut partial_frame, 906, ry);
    }
    let partial_analysis = crate::teammate_perks::analyze_tab_for_overlay(&partial_frame, 100);
    assert_eq!(partial_analysis.read_perks, 6, "masked first-Tab frame should yield 2 perks per teammate (6 total)");

    let mut cfg = Config::default();
    cfg.tp_enabled = true;
    let mut rt = SharedRuntime::new(cfg, root, MapCatalog::load(root), None);
    rt.tp.update_hud_portraits(&full_frame, 100, [false; 4]);
    let shared = Arc::new(RwLock::new(rt));

    let calls = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let calls_bg = Arc::clone(&calls);
    let partial_bg = partial_analysis.clone();
    let full_bg = full_analysis.clone();
    let worker = TabWorker::spawn_with(shared.clone(), egui::Context::default(), move |_, _| {
        let n = calls_bg.fetch_add(1, Ordering::AcqRel);
        if n == 0 {
            partial_bg.clone()
        } else {
            full_bg.clone()
        }
    });

    let mut press_cap = TabCapture::default();
    press_cap.press_seq = 1;
    // Probe 1 at 160ms returns 6 perks (all 3 rows >= 1 -> `scoreboard_read_complete == true`).
    worker.submit_test_frame(partial_frame, 100, 160, 1, true);
    assert!(worker.wait_until_idle(Duration::from_secs(5)));
    worker.sync_completed(&mut press_cap);
    assert_eq!(
        shared.read_or_recover().tp.hud_summary().0,
        6,
        "partial preview must publish immediately"
    );
    assert!(
        !shared.read_or_recover().tp.has_all_twelve_perks(),
        "only 6 perks read so far"
    );

    // Probe 2 at 220ms on the SAME `press_seq == 1` must NOT be ignored and must upgrade to all 12!
    worker.submit_test_frame(full_frame, 100, 220, 1, true);
    assert!(worker.wait_until_idle(Duration::from_secs(5)));
    assert_eq!(
        calls.load(Ordering::Acquire),
        2,
        "partial <12-perk read at 160ms must NOT lock out Probe 2 on the same Tab press"
    );
    let s = shared.read_or_recover();
    assert_eq!(s.tp.hud_summary().0, 12, "follow-up probe on 1st Tab press must upgrade to all 12 perks");
    assert!(s.tp.has_all_twelve_perks());

    // 3. Also verify a post-release mature frame (>= 120ms, tab_down = false) replaces an early
    //    < 120ms mid-fade frame sitting in `q.pending` on the same `press_seq`!
    let (blk_tx, blk_rx) = std::sync::mpsc::channel::<()>();
    let (go_tx, go_rx) = std::sync::mpsc::channel::<()>();
    let seen_ms = Arc::new(Mutex::new(Vec::<u64>::new()));
    let seen_bg = Arc::clone(&seen_ms);
    let empty_a = crate::teammate_perks::analyze_tab_for_overlay(&Frame::empty(), 100);
    let rt2 = SharedRuntime::new(Config { tp_enabled: true, ..Config::default() }, root, MapCatalog::load(root), None);
    let shared2 = Arc::new(RwLock::new(rt2));
    let worker2 = TabWorker::spawn_with(shared2, egui::Context::default(), move |f, _| {
        let _ = blk_tx.send(());
        let _ = go_rx.recv();
        seen_bg.lock_or_recover().push(u64::from(f.width));
        empty_a.clone()
    });
    // Job 1 (48ms, held) is popped and blocks worker2
    worker2.submit_test_frame(Frame::from_bgra(10, 10, vec![0; 400]), 100, 48, 7, true);
    blk_rx.recv_timeout(Duration::from_secs(2)).unwrap();
    // Job 2 (84ms, held mid-fade) queues in `q.pending`
    worker2.submit_test_frame(Frame::from_bgra(11, 11, vec![0; 484]), 100, 84, 7, true);
    // Job 3 (140ms, post-release toggle-Tab full-opacity!) MUST replace early <120ms Job 2!
    worker2.submit_test_frame(Frame::from_bgra(12, 12, vec![0; 576]), 100, 140, 7, false);
    // Job 4 (240ms, post-release) must NOT clobber mature >=120ms Job 3 while worker2 is busy;
    // it queues as a bounded follow-up so Job 3 always runs first and Job 4 only runs if Job 3
    // did not complete (e.g. partial 140ms read or empty frame).
    worker2.submit_test_frame(Frame::from_bgra(13, 13, vec![0; 676]), 100, 240, 7, false);
    // Job 5 (340ms, post-release) replaces Job 4 in the bounded follow-up slot without clobbering Job 3!
    worker2.submit_test_frame(Frame::from_bgra(14, 14, vec![0; 784]), 100, 340, 7, false);
    go_tx.send(()).unwrap();
    blk_rx.recv_timeout(Duration::from_secs(2)).unwrap();
    go_tx.send(()).unwrap();
    blk_rx.recv_timeout(Duration::from_secs(2)).unwrap();
    go_tx.send(()).unwrap();
    assert!(worker2.wait_until_idle(Duration::from_secs(3)));
    assert_eq!(
        *seen_ms.lock_or_recover(),
        vec![10, 12, 14],
        "mature post-release >=120ms anchor (12) must replace early <120ms frame (11) and run before newest follow-up (14) without being clobbered"
    );
}

#[test]
fn tab_worker_does_not_defer_map_ocr_on_second_toggle_tab_press_or_killer_scoreboard() {
    let rev = TabRevision {
        match_epoch: 1,
        perk_generation: 0,
        vision_revision: 0,
    };
    // Same-press early (<220ms) partial survivor frame with a fresher same-press probe queued -> defer.
    assert!(should_defer_slow_ocr(6, false, 65, 1, rev, Some((1, rev))));
    // Press #2 (closing Toggle-Tab!) on the same revision MUST NEVER defer Press #1!
    assert!(!should_defer_slow_ocr(8, false, 65, 1, rev, Some((2, rev))));
    // Killer scoreboard (0 survivor perks) MUST NEVER defer Map OCR!
    assert!(!should_defer_slow_ocr(0, true, 65, 1, rev, Some((1, rev))));
    // Mature >=220ms frame or full 12-perk frame MUST NEVER defer!
    assert!(!should_defer_slow_ocr(11, false, 220, 1, rev, Some((1, rev))));
    assert!(!should_defer_slow_ocr(12, false, 65, 1, rev, Some((1, rev))));

    // End-to-end TabWorker check with Midwich tab fixture whenever Windows OCR packs are available.
    if crate::vision::WinOcr::new().installed_languages().is_empty() {
        return;
    }
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
    let mut cfg = Config::default();
    cfg.tp_enabled = true;
    cfg.map.enabled = true;
    cfg.map_detect_on_tab = true;
    let rt = SharedRuntime::new(cfg, root, MapCatalog::load(root), None);
    let shared = Arc::new(RwLock::new(rt));

    let mut screen = image::open(root.join("tests/fixtures/teammate-perks/pair02.png"))
        .unwrap()
        .into_rgba8();
    let footer = image::open(root.join("tests/fixtures/map-ocr/midwich-tab.png"))
        .unwrap()
        .into_rgba8();
    image::imageops::replace(&mut screen, &footer, 740, 863);
    let (w, h) = screen.dimensions();
    let mut bgra = screen.into_raw();
    for px in bgra.chunks_exact_mut(4) {
        px.swap(0, 2);
    }
    let real_tab = Frame::from_bgra(w, h, bgra);
    let blank = Frame::from_bgra(1920, 1080, vec![12u8; 1920 * 1080 * 4]);

    let (blk_tx, blk_rx) = std::sync::mpsc::channel();
    let (go_tx, go_rx) = std::sync::mpsc::channel();
    let calls = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let calls_bg = Arc::clone(&calls);

    let dbg_no_sb = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let dbg_no_sb_bg = Arc::clone(&dbg_no_sb);
    let worker = TabWorker::spawn_with(shared.clone(), egui::Context::default(), move |f, sc| {
        let n = calls_bg.fetch_add(1, Ordering::SeqCst);
        if n == 0 {
            let _ = blk_tx.send(());
            let _ = go_rx.recv_timeout(Duration::from_secs(2));
            let mut a = crate::teammate_perks::analyze_tab_for_overlay(f, sc);
            dbg_no_sb_bg.store(a.is_no_scoreboard(), Ordering::SeqCst);
            a.read_perks = 8;
            a
        } else {
            crate::teammate_perks::analyze_tab_for_overlay(f, sc)
        }
    });

    let (rev, gen_id) = {
        let s = shared.read_or_recover();
        (s.tab_revision(), s.map_requests.generation)
    };
    let mut tab_open = real_tab;
    tab_open.captured_at = Instant::now();
    worker.submit(
        TabJob {
            revision: rev,
            map_generation: Some(gen_id),
            map_ocr_lang_mode: 0,
            press_seq: 1,
            since_press_ms: 65,
            ui_scale_pct: 100,
            frame: tab_open,
        },
        true,
    );
    blk_rx.recv_timeout(Duration::from_secs(2)).unwrap();
    let mut tab_close = blank;
    tab_close.captured_at = Instant::now();
    worker.submit(
        TabJob {
            revision: rev,
            map_generation: Some(gen_id),
            map_ocr_lang_mode: 0,
            press_seq: 2,
            since_press_ms: 35,
            ui_scale_pct: 100,
            frame: tab_close,
        },
        false,
    );
    go_tx.send(()).unwrap();
    assert!(worker.wait_until_idle(TAB_OCR_TIMEOUT));
    let s_chk = shared.read_or_recover();
    assert!(
        s_chk.match_state.map_observed_at.is_some()
            && (s_chk.match_state.map_read_for_match || s_chk.map_requests.generation > gen_id),
        "Press #1 open-scoreboard Map OCR must NOT be deferred/dropped when Press #2 closes Toggle-Tab (no_sb={} calls={} status={:?} gen={} map_obs={:?})",
        dbg_no_sb.load(Ordering::SeqCst),
        calls.load(Ordering::SeqCst),
        s_chk.ocr_status,
        s_chk.map_requests.generation,
        s_chk.match_state.map_observed_at.is_some(),
    );
}

#[test]
fn killer_scoreboard_latches_perks_done_immediately_without_extra_polling() {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
    let mut cfg = Config::default();
    cfg.tp_enabled = true;
    cfg.map.enabled = false;
    let rt = SharedRuntime::new(cfg, root, MapCatalog::load(root), None);
    let shared = Arc::new(RwLock::new(rt));

    // Build a real 1920x1080 Killer scoreboard (4 blue survivor rows + crimson row 4 with perk diamond).
    let pair_img = image::open(root.join("tests/fixtures/teammate-perks/pair02.png"))
        .unwrap()
        .into_rgba8();
    let mut raw = vec![28u8; 1920 * 1080 * 4];
    for &ry in &[255i32, 368, 482, 596] {
        for y in (ry - 45)..(ry + 25) {
            for x in 595..715 {
                let off = (y as usize * 1920 + x as usize) * 4;
                raw[off] = 118;
                raw[off + 1] = 84;
                raw[off + 2] = 52;
                raw[off + 3] = 255;
            }
        }
    }
    for y in (710 - 45)..(710 + 25) {
        for x in 595..715 {
            let off = (y as usize * 1920 + x as usize) * 4;
            raw[off] = 22;
            raw[off + 1] = 22;
            raw[off + 2] = 155;
            raw[off + 3] = 255;
        }
    }
    for dy in -26i32..26 {
        for dx in -26i32..26 {
            let p = pair_img.get_pixel((744 + dx) as u32, (255 + dy) as u32).0;
            let off = ((710 + dy) as usize * 1920 + (744 + dx) as usize) * 4;
            raw[off] = p[2];
            raw[off + 1] = p[1];
            raw[off + 2] = p[0];
            raw[off + 3] = 255;
        }
    }
    let killer_frame = Frame::from_bgra(1920, 1080, raw);

    let worker = TabWorker::spawn_with(
        shared.clone(),
        egui::Context::default(),
        crate::teammate_perks::analyze_tab_scoreboard,
    );
    let mut capture = TabCapture::default();
    let t0 = Instant::now();
    let _ = capture.poll_elapsed(t0, true);
    let _ = capture.poll_elapsed(t0 + Duration::from_millis(40), true);
    let rev = shared.read_or_recover().tab_revision();
    let mut frame = killer_frame;
    frame.captured_at = Instant::now();
    worker.submit(
        TabJob {
            revision: rev,
            map_generation: None,
            map_ocr_lang_mode: 0,
            press_seq: capture.press_seq,
            since_press_ms: 40,
            ui_scale_pct: 100,
            frame,
        },
        true,
    );
    assert!(worker.wait_until_idle(Duration::from_secs(3)));
    worker.sync_completed(&mut capture);
    assert!(
        capture.pending_since.is_none(),
        "KillerBandRejected must latch perks_done and stop Tab polling immediately"
    );
}

#[test]
fn swf_connected_tab_worker_continues_probing_until_own_row_reaches_four_perks() {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
    let img = image::open(root.join("tests/fixtures/teammate-perks/pair02.png"))
        .unwrap()
        .to_rgba8();
    let mut bgra = img.into_raw();
    for p in bgra.chunks_exact_mut(4) {
        p.swap(0, 2);
    }
    let frame = Frame::from_bgra(1920, 1080, bgra);
    // Find the gold local-player row on `pair02` and paint its bottom-perk slot (x=744) dark slate
    // so Probe 1 genuinely resolves 12 teammate perks + 3 own perks through `analyze_tab_for_overlay`.
    let own_ry = [255i32, 368, 482, 596]
        .into_iter()
        .max_by_key(|&ry| {
            let (b, _g, r) = frame.pixel_bgr(610, ry as u32);
            i32::from(r) - i32::from(b)
        })
        .unwrap();
    let mut partial_own_frame = frame.clone();
    for dy in -24i32..=24 {
        for dx in -24i32..=24 {
            let off = (((own_ry + dy) as usize * 1920) + (744 + dx) as usize) * 4;
            partial_own_frame.bgra_mut()[off..off + 4].copy_from_slice(&[48, 48, 48, 255]);
        }
    }

    let mut cfg = Config::default();
    cfg.tp_enabled = true;
    cfg.map.enabled = false;
    cfg.swf_sync_perks = true;
    let mut rt = SharedRuntime::new(cfg, root, MapCatalog::load(root), None);
    rt.tp.update_hud_portraits(&frame, 100, [false; 4]);
    rt.swf
        .start_direct_host("127.0.0.1", "127.0.0.1", 0, "Alice".into(), None)
        .unwrap();
    let shared = Arc::new(RwLock::new(rt));

    let worker = TabWorker::spawn_with(
        shared.clone(),
        egui::Context::default(),
        crate::teammate_perks::analyze_tab_for_overlay,
    );

    let mut capture = TabCapture::default();
    let t0 = Instant::now();
    let _ = capture.poll_elapsed(t0, true);
    let _ = capture.poll_elapsed(t0 + Duration::from_millis(40), true);
    let rev = shared.read_or_recover().tab_revision();
    let mut f1 = partial_own_frame;
    f1.captured_at = Instant::now();
    worker.submit(
        TabJob {
            revision: rev,
            map_generation: None,
            map_ocr_lang_mode: 0,
            press_seq: capture.press_seq,
            since_press_ms: 40,
            ui_scale_pct: 100,
            frame: f1,
        },
        true,
    );
    assert!(worker.wait_until_idle(TAB_OCR_TIMEOUT));
    worker.sync_completed(&mut capture);
    assert!(
        capture.pending_since.is_some(),
        "SWF-connected TabWorker must NOT stop probing at +40ms while own_row is only 3/4"
    );
    assert!(!shared.read_or_recover().tp.has_complete_own_perks());

    // Probe 2 at +120ms delivers the missing own_row.tiles[0] -> reaches 4/4 and stops probing!
    let mut f2 = frame;
    f2.captured_at = Instant::now();
    worker.submit(
        TabJob {
            revision: rev,
            map_generation: None,
            map_ocr_lang_mode: 0,
            press_seq: capture.press_seq,
            since_press_ms: 120,
            ui_scale_pct: 100,
            frame: f2,
        },
        true,
    );
    assert!(worker.wait_until_idle(TAB_OCR_TIMEOUT));
    worker.sync_completed(&mut capture);
    assert!(shared.read_or_recover().tp.has_complete_own_perks());
    assert!(
        capture.pending_since.is_none(),
        "TabWorker must stop probing once both 12 teammate perks and 4 own perks are complete"
    );
    shared.write_or_recover().swf.leave();
}

#[test]
fn tab_capture_preserved_across_map_intro_grace_and_extended_during_dxgi_retry() {
    // 1. Bug 1: Opening Match Details (Tab/Esc) during Match Intro while Map Intro OCR finishes
    //    and bumps `match_epoch` via `confirm_new_map_intro` MUST preserve the in-flight capture!
    let t0 = Instant::now();
    let mut ms = MatchState::new(None);
    ms.observe_hud(Some(HudObservation::strong_4v1()), false, t0);
    ms.observe_hud(None, false, t0 + Duration::from_secs(10));
    let ep_before = ms.epoch;
    let rev_before = TabRevision {
        match_epoch: ep_before,
        perk_generation: 3,
        vision_revision: 1,
    };
    assert!(!ms.has_tab_intro_grace_from(ep_before));
    let _ = ms.confirm_new_map_intro(t0 + Duration::from_secs(15));
    assert_eq!(ms.epoch, ep_before + 1);
    assert!(ms.has_tab_intro_grace_from(ep_before));

    let rev_after = TabRevision {
        match_epoch: ms.epoch,
        perk_generation: 3,
        vision_revision: 1,
    };
    assert!(
        !crate::ui::engine::should_cancel_tab_on_revision_change(
            Some(rev_before),
            rev_after,
            ms.has_tab_intro_grace_from(rev_before.match_epoch),
        ),
        "epoch bump under active tab_intro_grace must NOT cancel in-flight Match Details capture"
    );
    // Explicit perk clear (perk_generation bump) or non-grace epoch bump MUST still cancel!
    assert!(crate::ui::engine::should_cancel_tab_on_revision_change(
        Some(rev_before),
        TabRevision { perk_generation: 4, ..rev_after },
        true,
    ));
    assert!(crate::ui::engine::should_cancel_tab_on_revision_change(
        Some(rev_before),
        rev_after,
        false,
    ));

    // 2. Bug 3: Tapping Tab/Esc right after returning from Alt+Tab while DXGI is transiently
    //    re-attaching extends post-release probing past 560ms up to 1.4s so the first open works!
    let mut cap = TabCapture::default();
    assert_eq!(cap.poll_elapsed_with_retry(t0, true, true), None);
    assert_eq!(cap.poll_elapsed_with_retry(t0 + Duration::from_millis(40), false, true), Some(40));
    assert!(
        cap.poll_elapsed_with_retry(t0 + Duration::from_millis(800), false, false).is_some(),
        "post-Alt+Tab DXGI retry must keep Match Details probing alive past 560ms when 0 valid frames landed"
    );
    assert_eq!(
        cap.poll_elapsed_with_retry(t0 + Duration::from_millis(1600), false, false),
        None,
        "extended DXGI retry window must still expire cleanly after 1.5s"
    );
}

#[test]
fn bug7_visual_menu_esc_veto_and_anti_flicker_hysteresis_preserve_bug1_match_details_hide() {
    use crate::ui::engine::{should_veto_menu_esc_bar, step_visual_perks_hide};

    // 1. Live-HUD veto: mid-match live HUD ALWAYS vetoes false `is_menu_esc_bar` hits
    //    (e.g. Visceral red survivor addons / Borgo red wood beside Med-Kit), while real
    //    Match Details / Pause Menu (`live_hud = false`) and confirmed Lobby are NEVER vetoed.
    assert!(should_veto_menu_esc_bar(true, false, true));
    assert!(!should_veto_menu_esc_bar(true, false, false));
    assert!(!should_veto_menu_esc_bar(true, true, true));
    assert!(!should_veto_menu_esc_bar(false, false, true));

    // 2. Bug 7 regression: `PabloOnly` (`is_full_hud = false`) must NEVER visually flip
    //    `tab_hides_perks` from `false -> true`, even if a noisy frame drops `live_strip_hud`,
    //    eliminating the 60ms `PabloOnly` OFF / 220ms `FullHud` ON perk-blinking oscillator!
    let mut tab_hides = false;
    let mut streak = 0u8;
    for _ in 0..5 {
        assert!(!step_visual_perks_hide(&mut tab_hides, &mut streak, false, true, false, false));
        assert!(!tab_hides);
        assert_eq!(streak, 0);
    }

    // 3. Single transient `FullHud` visual `menu_esc_bar` glitch (without a Tab/Esc keypress)
    //    must NOT blink perks off; next live HUD frame resets the streak cleanly.
    assert!(!step_visual_perks_hide(&mut tab_hides, &mut streak, true, true, false, false));
    assert!(!tab_hides);
    assert_eq!(streak, 1);
    assert!(!step_visual_perks_hide(&mut tab_hides, &mut streak, true, false, true, false));
    assert!(!tab_hides);
    assert_eq!(streak, 0);

    // 4. Genuine keyless Pause Menu (e.g. gamepad Start or Alt+Tab back into an open menu):
    //    2 consecutive `FullHud` samples with `menu_esc_bar && !live_hud` hide perks cleanly!
    assert!(!step_visual_perks_hide(&mut tab_hides, &mut streak, true, true, false, false));
    assert!(!tab_hides);
    assert!(step_visual_perks_hide(&mut tab_hides, &mut streak, true, true, false, false));
    assert!(tab_hides);
    assert_eq!(streak, 2);

    // 5. Bug 1 preservation: while Match Details is open (`tab_hides == true` from Esc/Tab
    //    keypress or confirmed pause menu), perks stay hidden across `PabloOnly` and `FullHud`
    //    until live HUD returns AND `tab_covering_hud` clears!
    assert!(!step_visual_perks_hide(&mut tab_hides, &mut streak, false, true, false, false));
    assert!(tab_hides);
    // Live HUD returns while `tab_covering_hud` is still true -> stay hidden until Tab settles
    assert!(!step_visual_perks_hide(&mut tab_hides, &mut streak, false, false, true, true));
    assert!(tab_hides);
    assert_eq!(streak, 0);
    // `tab_covering_hud` clears with live HUD -> unhides immediately!
    assert!(step_visual_perks_hide(&mut tab_hides, &mut streak, false, false, true, false));
    assert!(!tab_hides);
}

#[test]
fn astra_findings_2b_3_8_9_and_11_input_gates_esc_lobby_verify_and_tab_recovery() {
    use crate::ui::engine::{
        evaluate_tactical_open_target, should_allow_esc_scoreboard_capture,
        should_restore_perks_after_tab, should_suppress_tactical_hold_reopen, TacticalOpenTarget,
    };

    // 1. Finding #2 (Part B): Defer in-game Tactical Map open when DBD is foreground but its
    //    client window rect/identity is not yet available (never open unhooked over DBD!).
    assert_eq!(
        evaluate_tactical_open_target(false, true, false),
        TacticalOpenTarget::DeferOverDbd
    );
    assert_eq!(
        evaluate_tactical_open_target(false, true, true),
        TacticalOpenTarget::Open { over_dbd: true }
    );
    assert_eq!(
        evaluate_tactical_open_target(true, true, false),
        TacticalOpenTarget::Open { over_dbd: false }
    );
    assert_eq!(
        evaluate_tactical_open_target(false, false, false),
        TacticalOpenTarget::Open { over_dbd: false }
    );

    // 2. Finding #3: Hold dismissal while physical base key remains down (e.g. Ctrl pressed
    //    during Hold Alt+M) must latch suppression so releasing Ctrl does NOT reopen & wipe pins!
    assert!(should_suppress_tactical_hold_reopen(true));
    assert!(!should_suppress_tactical_hold_reopen(false));
    let mut local_sup = false;
    let host_sup = should_suppress_tactical_hold_reopen(true);
    // Tick after Ctrl pressed while M still down: latch stays active.
    assert!(!crate::ui::engine::step_tactical_hold_reopen_latch(
        &mut local_sup,
        host_sup,
        false,
        false,
        true,
        false,
    ));
    assert!(local_sup);
    // Tick when Ctrl released while Alt+M STILL held: MUST stay suppressed (no reopen)!
    assert!(!crate::ui::engine::step_tactical_hold_reopen_latch(
        &mut local_sup,
        host_sup,
        false,
        true,
        true,
        false,
    ));
    assert!(local_sup);
    // Tick when physical M finally released -> clears suppression cleanly!
    assert!(crate::ui::engine::step_tactical_hold_reopen_latch(
        &mut local_sup,
        host_sup,
        false,
        false,
        false,
        false,
    ));
    assert!(!local_sup);

    // 3. Finding #8: Early Esc during Match 2+ intro (stale confirmed Lobby phase) is allowed to
    //    run bounded scoreboard verification, and TabWorker requires actual scoreboard evidence
    //    before committing perks/map or leaving Lobby!
    assert!(should_allow_esc_scoreboard_capture(false, false, false, false));
    assert!(!should_allow_esc_scoreboard_capture(true, false, true, false));
    assert!(!should_allow_esc_scoreboard_capture(false, false, false, true));

    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
    let image = image::open(root.join("tests/fixtures/teammate-perks/pair02.png"))
        .unwrap()
        .to_rgba8();
    let mut bgra = image.into_raw();
    for p in bgra.chunks_exact_mut(4) {
        p.swap(0, 2);
    }
    let scoreboard_frame = Frame::from_bgra(1920, 1080, bgra);
    let non_scoreboard_lobby = Frame::from_bgra(1920, 1080, vec![22u8; 1920 * 1080 * 4]);

    let mut cfg = Config::default();
    cfg.tp_enabled = true;
    let mut rt = SharedRuntime::new(cfg, root, MapCatalog::load(root), None);
    let t0 = Instant::now();
    rt.match_state.enter_lobby(t0, LobbyReason::EndgameOcr, false);
    assert!(rt.match_state.is_confirmed_lobby());
    let shared = Arc::new(RwLock::new(rt));
    let tab_worker = TabWorker::spawn_with(shared.clone(), egui::Context::default(), analyze_tab_scoreboard);

    // 3a. Non-scoreboard frame while in confirmed Lobby -> commits NOTHING and stays in Lobby!
    tab_worker.submit_test_frame(non_scoreboard_lobby, 100, 120, 1, false);
    assert!(tab_worker.wait_until_idle(Duration::from_secs(3)));
    {
        let s = shared.read_or_recover();
        assert!(
            s.match_state.is_confirmed_lobby(),
            "non-scoreboard Esc press in Lobby must NOT exit Lobby"
        );
        assert!(!s.tp.has_match_perks());
    }

    // 3b. Round 2 NEW P1: Red non-scoreboard frame (`KillerBandRejected` with 0 valid rows and
    //     0 perks, NOT verified by `is_killer_scoreboard_at`) MUST NOT exit Lobby or confirm a match!
    let mut red_bgra = vec![0u8; 1920 * 1080 * 4];
    for px in red_bgra.chunks_exact_mut(4) {
        px[0] = 20;
        px[1] = 20;
        px[2] = 210;
        px[3] = 255;
    }
    let red_non_scoreboard = Frame::from_bgra(1920, 1080, red_bgra);
    let red_analysis = analyze_tab_scoreboard(&red_non_scoreboard, 100);
    assert!(
        !red_analysis.is_confirmed_killer_scoreboard(),
        "weak red-band frame with 0 valid rows must NOT be marked confirmed_killer_scoreboard"
    );
    assert!(
        !red_analysis.has_scoreboard_evidence(),
        "weak red-band rejection must NOT count as positive scoreboard evidence"
    );
    tab_worker.submit_test_frame(red_non_scoreboard, 100, 130, 2, false);
    assert!(tab_worker.wait_until_idle(Duration::from_secs(3)));
    {
        let s = shared.read_or_recover();
        assert!(
            s.match_state.is_confirmed_lobby(),
            "weak KillerBandRejected red frame must NOT exit confirmed Lobby"
        );
    }

    // 3c. Round 2 #8: A genuine fitted Survivor scoreboard with < 4 recognized teammate perks
    //     (e.g. 2 teammate perks) MUST still count as scoreboard evidence and exit stale Lobby!
    let mut partial_analysis = analyze_tab_scoreboard(&scoreboard_frame, 100);
    assert!(partial_analysis.fitted_scale.is_some());
    partial_analysis.trim_teammate_perks_for_test(2);
    assert_eq!(partial_analysis.read_perks, 2);
    assert!(
        partial_analysis.has_scoreboard_evidence(),
        "fitted survivor scoreboard with < 4 recognized teammate perks MUST still count as evidence"
    );

    // 3d. Real Match 2 scoreboard frame while stale Lobby persists -> commits perks & exits Lobby!
    tab_worker.submit_test_frame(scoreboard_frame, 100, 140, 3, false);
    assert!(tab_worker.wait_until_idle(Duration::from_secs(3)));
    {
        let s = shared.read_or_recover();
        assert!(
            !s.match_state.is_confirmed_lobby(),
            "confirmed scoreboard evidence during Match 2+ intro Esc must exit stale Lobby"
        );
        assert!(s.tp.has_match_perks());
    }

    // 4. Finding #9: Holding Alt > 650ms after tapping Tab (or seeing non-gameplay frames) MUST
    //    NOT expose perks over Match Details while HUD capture is active!
    assert!(
        !should_restore_perks_after_tab(
            true,
            false,
            false,
            true,
            /*hud_capture_enabled=*/ true,
            /*post_tab_hud_verified=*/ false,
            Some(Duration::from_millis(900)),
        ),
        "holding Alt >650ms after Toggle-Tab must NOT restore perks without positive gameplay HUD"
    );
    assert!(
        !should_restore_perks_after_tab(
            true,
            false,
            false,
            false,
            /*hud_capture_enabled=*/ true,
            /*post_tab_hud_verified=*/ false,
            Some(Duration::from_millis(900)),
        ),
        "active HUD capture must require positive gameplay HUD verification before restoring perks"
    );
    assert!(should_restore_perks_after_tab(
        true,
        false,
        false,
        false,
        /*hud_capture_enabled=*/ true,
        /*post_tab_hud_verified=*/ true,
        Some(Duration::from_millis(160)),
    ));
    // Separate recovery path ONLY when HUD capture is genuinely disabled/unavailable:
    assert!(!should_restore_perks_after_tab(
        true,
        false,
        false,
        true,
        /*hud_capture_enabled=*/ false,
        false,
        Some(Duration::from_millis(900)),
    ));
    assert!(should_restore_perks_after_tab(
        true,
        false,
        false,
        false,
        /*hud_capture_enabled=*/ false,
        false,
        Some(Duration::from_millis(700)),
    ));

    // 5. Finding #11: Pending Toggle-Tab capture tapped 200ms after returning from Alt+Tab stays
    //    alive across the 900ms DXGI verification reset (`note_dxgi_recovery_reset`)!
    let mut cap = TabCapture::default();
    let t_press = t0 + Duration::from_millis(200);
    assert_eq!(cap.poll_elapsed_with_retry(t_press, true, true), None);
    assert_eq!(
        cap.poll_elapsed_with_retry(t_press + Duration::from_millis(60), false, true),
        Some(60)
    );
    // At t0 + 900ms (700ms after press), verification reset fires with 0 valid frames landed so far:
    let t_reset = t0 + Duration::from_millis(900);
    cap.note_dxgi_recovery_reset(t_reset);
    // Capture must remain alive after the 120ms re-init delay (e.g. t_reset + 150ms = 850ms after press)
    // AND even past the 1500ms transient window while the 900ms recovery extension is active!
    assert!(
        cap.poll_elapsed_with_retry(t_reset + Duration::from_millis(150), false, true)
            .is_some(),
        "pending Toggle-Tab capture must survive the 900ms post-Alt+Tab verification reset"
    );
    assert!(
        cap.poll_elapsed_with_retry(t_reset + Duration::from_millis(850), false, false)
            .is_some(),
        "post-reset recovery extension must keep probing until newly attached DXGI presents"
    );
    assert_eq!(
        cap.poll_elapsed_with_retry(t_press + Duration::from_millis(3600), false, false),
        None,
        "hard 3.5s ceiling must still expire stuck captures cleanly"
    );
}

#[test]
fn tab_worker_lazy_hud_returns_false_while_busy_and_defers_step3_for_fresher_frame() {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
    let img = image::open(root.join("tests/fixtures/teammate-perks/pair02.png"))
        .unwrap()
        .to_rgba8();
    let mut bgra = img.into_raw();
    for p in bgra.chunks_exact_mut(4) {
        p.swap(0, 2);
    }
    let full_frame = Frame::from_bgra(1920, 1080, bgra);

    let mut cfg = Config::default();
    cfg.tp_enabled = true;
    cfg.map.enabled = true;
    cfg.map_auto_detect = true;
    cfg.map_detect_on_tab = true;
    let rt = SharedRuntime::new(cfg, root, MapCatalog::load(root), None);
    let rev = rt.tab_revision();
    let map_gen = rt.map_requests.generation;
    let shared = Arc::new(RwLock::new(rt));

    // 1. Unit check: post-Map-OCR deferral predicate defers partial <12-perk early frame when a
    //    same-press same-revision frame is queued, and NEVER defers 12-perk, killer, or cross-press.
    assert!(should_defer_slow_ocr(9, false, 55, 1, rev, Some((1, rev))));
    assert!(!should_defer_slow_ocr(12, false, 55, 1, rev, Some((1, rev))));
    assert!(!should_defer_slow_ocr(0, true, 55, 1, rev, Some((1, rev))));
    assert!(!should_defer_slow_ocr(9, false, 55, 1, rev, Some((2, rev))));

    // 2. End-to-end TabWorker check:
    //    - `submit_lazy_hud_names` returns `false` while `in_flight` and `true` when idle.
    //    - A fresher same-press 12-perk frame submitted after Step 1 upgrades an early 9-perk
    //      frame instead of getting blocked behind Step 3 nickname OCR on the stale early frame.
    let call_idx = Arc::new(AtomicUsize::new(0));
    let call_idx_bg = call_idx.clone();
    let (started_tx, started_rx) = std::sync::mpsc::channel();
    let (release_tx, release_rx) = std::sync::mpsc::channel();
    let worker = TabWorker::spawn_with(shared.clone(), egui::Context::default(), move |f, scale| {
        let n = call_idx_bg.fetch_add(1, Ordering::SeqCst);
        let mut ana = analyze_tab_scoreboard(f, scale);
        if n == 0 {
            let _ = started_tx.send(());
            let _ = release_rx.recv_timeout(Duration::from_secs(5));
            ana.trim_teammate_perks_for_test(9);
        }
        ana
    });

    let mut frame_early = full_frame.clone();
    frame_early.captured_at = Instant::now();
    worker.submit(
        TabJob {
            revision: rev,
            map_generation: Some(map_gen),
            map_ocr_lang_mode: 0,
            press_seq: 1,
            since_press_ms: 55,
            ui_scale_pct: 100,
            frame: frame_early,
        },
        true,
    );
    started_rx.recv_timeout(Duration::from_secs(2)).unwrap();

    // While worker is actively processing a Tab job (`in_flight == true`), lazy HUD OCR must
    // return `false` so caller does not burn retry attempts or escalate backoff.
    let make_lazy = || LazyHudNameJob {
        revision: rev,
        swf_rev: 0,
        hud: Frame::empty(),
        hud_scale: 100,
        tab_names: Default::default(),
        row_mask: [false; 4],
        taken_hud_slots: 0,
        excluded_rects: Vec::new(),
        allow_slot0: false,
    };
    assert!(
        !worker.submit_lazy_hud_names(make_lazy()),
        "submit_lazy_hud_names must return false while TabWorker is busy"
    );

    // Let Step 1 finish on the 9-perk frame; as soon as Step 1 publishes preview perks and
    // enters Step 2 Map OCR, queue the full 12-perk same-press frame.
    release_tx.send(()).unwrap();
    let deadline = Instant::now() + Duration::from_secs(3);
    while !shared.read_or_recover().tp.has_match_perks() && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(2));
    }
    let mut frame_full = full_frame.clone();
    frame_full.captured_at = Instant::now();
    worker.submit(
        TabJob {
            revision: rev,
            map_generation: Some(map_gen),
            map_ocr_lang_mode: 0,
            press_seq: 1,
            since_press_ms: 220,
            ui_scale_pct: 100,
            frame: frame_full,
        },
        true,
    );
    assert!(worker.wait_until_idle(TAB_OCR_TIMEOUT));
    assert_eq!(call_idx.load(Ordering::SeqCst), 2);
    {
        let mut s = shared.write_or_recover();
        s.tp.update_hud_portraits(&full_frame, 100, [false; 4]);
        let (assigned_perks, assigned_teammates, _) = s.tp.hud_summary();
        assert_eq!(assigned_teammates, 3);
        assert_eq!(assigned_perks, 12);
    }

    // Once idle, `submit_lazy_hud_names` must accept and return `true`.
    assert!(
        worker.submit_lazy_hud_names(make_lazy()),
        "submit_lazy_hud_names must return true when TabWorker is idle"
    );
    assert!(worker.wait_until_idle(Duration::from_secs(3)));

    // 3. Post-Map-OCR Step 3 deferral rescued by a closed-scoreboard Frame 2:
    //    Frame 1 (9 perks, since_press_ms=55) defers Step 3 when Frame 2 arrives during Map OCR;
    //    when Frame 2 turns out to be a closed scoreboard (`NoScoreboardFit`), `deferred_name_ocr`
    //    must rescue Frame 1's 9-perk analysis and still run Step 3 cleanly!
    let tmp = tempfile::tempdir().unwrap();
    let log_path = tmp.path().join("tab_step3_closed_rescue.log");
    let mut cfg2 = Config::default();
    cfg2.tp_enabled = true;
    cfg2.diag_log_enabled = true;
    cfg2.map.enabled = true;
    cfg2.map_auto_detect = true;
    cfg2.map_detect_on_tab = true;
    let mut rt2 = SharedRuntime::new(cfg2, root, MapCatalog::load(root), None);
    rt2.diag_log = DiagLog::with_path_and_limit(log_path.clone(), 64 * 1024);
    let rev2 = rt2.tab_revision();
    let map_gen2 = rt2.map_requests.generation;
    let shared2 = Arc::new(RwLock::new(rt2));

    let call_idx2 = Arc::new(AtomicUsize::new(0));
    let call_idx2_bg = call_idx2.clone();
    let (started2_tx, started2_rx) = std::sync::mpsc::channel();
    let (release2_tx, release2_rx) = std::sync::mpsc::channel();
    let worker2 = TabWorker::spawn_with(shared2.clone(), egui::Context::default(), move |f, scale| {
        let n = call_idx2_bg.fetch_add(1, Ordering::SeqCst);
        let mut ana = analyze_tab_scoreboard(f, scale);
        if n == 0 {
            let _ = started2_tx.send(());
            let _ = release2_rx.recv_timeout(Duration::from_secs(5));
            ana.trim_teammate_perks_for_test(9);
        }
        ana
    });

    let mut frame_early2 = full_frame.clone();
    frame_early2.captured_at = Instant::now();
    worker2.submit(
        TabJob {
            revision: rev2,
            map_generation: Some(map_gen2),
            map_ocr_lang_mode: 0,
            press_seq: 1,
            since_press_ms: 55,
            ui_scale_pct: 100,
            frame: frame_early2,
        },
        true,
    );
    started2_rx.recv_timeout(Duration::from_secs(2)).unwrap();
    release2_tx.send(()).unwrap();
    let deadline2 = Instant::now() + Duration::from_secs(3);
    while !shared2.read_or_recover().tp.has_match_perks() && Instant::now() < deadline2 {
        std::thread::sleep(Duration::from_millis(2));
    }
    let mut closed_frame = Frame::from_bgra(1920, 1080, vec![24u8; 1920 * 1080 * 4]);
    closed_frame.captured_at = Instant::now();
    worker2.submit(
        TabJob {
            revision: rev2,
            map_generation: Some(map_gen2),
            map_ocr_lang_mode: 0,
            press_seq: 1,
            since_press_ms: 220,
            ui_scale_pct: 100,
            frame: closed_frame,
        },
        false,
    );
    assert!(worker2.wait_until_idle(TAB_OCR_TIMEOUT));
    assert_eq!(call_idx2.load(Ordering::SeqCst), 2);
    {
        let mut s = shared2.write_or_recover();
        s.tp.update_hud_portraits(&full_frame, 100, [false; 4]);
        let (assigned_perks, assigned_teammates, _) = s.tp.hud_summary();
        assert_eq!(assigned_teammates, 3, "closed-scoreboard Frame 2 must preserve and rescue Frame 1");
        assert_eq!(assigned_perks, 9, "rescued Frame 1 must keep all 9 perks");
    }
    let diag_text = std::fs::read_to_string(&log_path).unwrap_or_default();
    assert!(
        diag_text.contains("read_perks=9"),
        "Step 3 must run on the rescued 9-perk deferred frame after closed Frame 2 (diag={diag_text})"
    );
}

#[test]
fn quick_tap_followup_upgrades_partial_140ms_and_protects_open_anchor_against_closed_frame() {
    // Regression (Bug 6): when TabWorker is busy through a short Tab tap:
    // A. A partial 140ms capture in `pending` followed by complete 240ms / 340ms post-release
    //    captures MUST upgrade to all 12 perks (never stuck at partial 140ms!).
    // B. A complete 140ms open-Tab capture followed by a closed 240ms post-release frame MUST
    //    keep all 12 perks and skip the redundant closed follow-up!
    // C. A partial 140ms open-Tab capture followed by a closed 240ms post-release frame MUST
    //    preserve the 140ms partial perks without losing them to the closed frame!
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
    let img = image::open(root.join("tests/fixtures/teammate-perks/pair02.png"))
        .unwrap()
        .to_rgba8();
    let mut bgra = img.into_raw();
    for p in bgra.chunks_exact_mut(4) {
        p.swap(0, 2);
    }
    let full_frame = Frame::from_bgra(1920, 1080, bgra);
    let full_ana = crate::teammate_perks::analyze_tab_for_overlay(&full_frame, 100);
    assert_eq!(full_ana.read_perks, 12);
    let mut partial6 = full_ana.clone();
    partial6.trim_teammate_perks_for_test(6);
    let mut partial8 = full_ana.clone();
    partial8.trim_teammate_perks_for_test(8);
    let closed_ana = crate::teammate_perks::analyze_tab_for_overlay(
        &Frame::from_bgra(1920, 1080, vec![24u8; 1920 * 1080 * 4]),
        100,
    );

    // Subtest A: busy on 48ms; 140ms (6 perks) -> 240ms (8 perks) -> 340ms (12 perks) => 12 perks!
    {
        let mut cfg = Config::default();
        cfg.tp_enabled = true;
        let mut rt = SharedRuntime::new(cfg, root, MapCatalog::load(root), None);
        rt.tp.update_hud_portraits(&full_frame, 100, [false; 4]);
        let shared = Arc::new(RwLock::new(rt));
        let (blk_tx, blk_rx) = std::sync::mpsc::channel();
        let (go_tx, go_rx) = std::sync::mpsc::channel();
        let p6 = partial6.clone();
        let p8 = partial8.clone();
        let full = full_ana.clone();
        let closed = closed_ana.clone();
        let worker = TabWorker::spawn_with(shared.clone(), egui::Context::default(), move |f, _| {
            match f.width {
                10 => {
                    let _ = blk_tx.send(());
                    let _ = go_rx.recv_timeout(Duration::from_secs(3));
                    closed.clone()
                }
                12 => p6.clone(),
                13 => p8.clone(),
                14 => full.clone(),
                _ => closed.clone(),
            }
        });
        worker.submit_test_frame(Frame::from_bgra(10, 10, vec![0; 400]), 100, 48, 1, true);
        blk_rx.recv_timeout(Duration::from_secs(2)).unwrap();
        worker.submit_test_frame(Frame::from_bgra(12, 12, vec![0; 576]), 100, 140, 1, false);
        worker.submit_test_frame(Frame::from_bgra(13, 13, vec![0; 676]), 100, 240, 1, false);
        worker.submit_test_frame(Frame::from_bgra(14, 14, vec![0; 784]), 100, 340, 1, false);
        go_tx.send(()).unwrap();
        assert!(worker.wait_until_idle(Duration::from_secs(5)));
        let (perks, teammates, _) = shared.read_or_recover().tp.hud_summary();
        assert_eq!((perks, teammates), (12, 3), "340ms complete follow-up must upgrade partial 140ms capture to 12/12");
    }

    // Subtest B: busy on 48ms; 140ms (12 perks open) -> 240ms (closed) => 12 perks & closed skipped!
    {
        let mut cfg = Config::default();
        cfg.tp_enabled = true;
        let mut rt = SharedRuntime::new(cfg, root, MapCatalog::load(root), None);
        rt.tp.update_hud_portraits(&full_frame, 100, [false; 4]);
        let shared = Arc::new(RwLock::new(rt));
        let (blk_tx, blk_rx) = std::sync::mpsc::channel();
        let (go_tx, go_rx) = std::sync::mpsc::channel();
        let seen = Arc::new(Mutex::new(Vec::<u32>::new()));
        let seen_bg = seen.clone();
        let full = full_ana.clone();
        let closed = closed_ana.clone();
        let worker = TabWorker::spawn_with(shared.clone(), egui::Context::default(), move |f, _| {
            seen_bg.lock_or_recover().push(f.width);
            if f.width == 10 {
                let _ = blk_tx.send(());
                let _ = go_rx.recv_timeout(Duration::from_secs(3));
                closed.clone()
            } else if f.width == 12 {
                full.clone()
            } else {
                closed.clone()
            }
        });
        worker.submit_test_frame(Frame::from_bgra(10, 10, vec![0; 400]), 100, 48, 2, true);
        blk_rx.recv_timeout(Duration::from_secs(2)).unwrap();
        worker.submit_test_frame(Frame::from_bgra(12, 12, vec![0; 576]), 100, 140, 2, false);
        worker.submit_test_frame(Frame::from_bgra(13, 13, vec![0; 676]), 100, 240, 2, false);
        go_tx.send(()).unwrap();
        assert!(worker.wait_until_idle(Duration::from_secs(5)));
        let (perks, teammates, _) = shared.read_or_recover().tp.hud_summary();
        assert_eq!((perks, teammates), (12, 3), "140ms open-Tab capture must not be lost to later closed 240ms frame");
        assert_eq!(*seen.lock_or_recover(), vec![10, 12], "complete 140ms read must cancel redundant same-press follow-up");
    }

    // Subtest C: busy on 48ms; 140ms (6 perks open) -> 240ms (closed) => preserves 6 perks!
    {
        let mut cfg = Config::default();
        cfg.tp_enabled = true;
        let mut rt = SharedRuntime::new(cfg, root, MapCatalog::load(root), None);
        rt.tp.update_hud_portraits(&full_frame, 100, [false; 4]);
        let shared = Arc::new(RwLock::new(rt));
        let (blk_tx, blk_rx) = std::sync::mpsc::channel();
        let (go_tx, go_rx) = std::sync::mpsc::channel();
        let p6 = partial6.clone();
        let closed = closed_ana.clone();
        let worker = TabWorker::spawn_with(shared.clone(), egui::Context::default(), move |f, _| {
            if f.width == 10 {
                let _ = blk_tx.send(());
                let _ = go_rx.recv_timeout(Duration::from_secs(3));
                closed.clone()
            } else if f.width == 12 {
                p6.clone()
            } else {
                closed.clone()
            }
        });
        worker.submit_test_frame(Frame::from_bgra(10, 10, vec![0; 400]), 100, 48, 3, true);
        blk_rx.recv_timeout(Duration::from_secs(2)).unwrap();
        worker.submit_test_frame(Frame::from_bgra(12, 12, vec![0; 576]), 100, 140, 3, false);
        worker.submit_test_frame(Frame::from_bgra(13, 13, vec![0; 676]), 100, 240, 3, false);
        go_tx.send(()).unwrap();
        assert!(worker.wait_until_idle(Duration::from_secs(5)));
        let (perks, teammates, _) = shared.read_or_recover().tp.hud_summary();
        assert_eq!((perks, teammates), (6, 2), "partial 140ms open-Tab capture must survive a closed 240ms follow-up");
    }
}

#[test]
fn deferred_name_ocr_rescues_equal_perk_frame_and_swf_updates_reset_lazy_retries() {
    // Regression (Bug 8): after 8 failed lazy OCR attempts, an SWF update that bumps `swf_rev`
    // without changing `(tab_revision, tp_last_tab_at)` MUST reset lazy OCR retries back to 0!
    let rev = TabRevision {
        match_epoch: 3,
        perk_generation: 1,
        vision_revision: 0,
    };
    let tab_at = Some(Instant::now());
    let exhausted_state = Some(((rev, tab_at, 10u64), 8u8));
    assert_eq!(
        engine::lazy_tp_ocr_attempts_for(exhausted_state, (rev, tab_at, 10)),
        8
    );
    assert_eq!(engine::lazy_tp_ocr_backoff_ms(8), None, "8 failed attempts must exhaust retries for unchanged swf_rev");
    let reset_attempts = engine::lazy_tp_ocr_attempts_for(exhausted_state, (rev, tab_at, 11));
    assert_eq!(reset_attempts, 0, "fresh SWF update bumping swf_rev must reset exhausted lazy OCR attempts to 0");
    assert_eq!(
        engine::lazy_tp_ocr_backoff_ms(reset_attempts),
        Some(1200),
        "reset attempts must resume lazy OCR backoff immediately"
    );

    // Regression (Bug 4 & Bug 5) end-to-end TabWorker checks whenever OCR is available:
    // Frame A (11 perks, sharp duplicate names) defers Step 3 when equal-perk Frame B (11 perks,
    // blanked-out fading nickname strips!) arrives during Map OCR. Frame B must rescue Frame A's
    // readable duplicate names instead of discarding Frame A and leaving zero cached names!
    if crate::vision::WinOcr::new().installed_languages().is_empty() {
        return;
    }
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
    let load_png = |rel: &str| {
        let im = image::open(root.join(rel)).unwrap().to_rgba8();
        let (w, h) = im.dimensions();
        let mut bgra = im.into_raw();
        for p in bgra.chunks_exact_mut(4) {
            p.swap(0, 2);
        }
        Frame::from_bgra(w, h, bgra)
    };
    let tab_sharp = load_png("tests/fixtures/teammate-perks/10_3_duplicate_portraits_tab.png");
    let hud_frame = load_png("tests/fixtures/teammate-perks/10_3_duplicate_portraits_hud.png");
    // Blank out all Tab nickname strips (`x = 700..1300`, `y = ry - 74..ry - 28`) on Frame B so
    // OCR on Frame B's own nickname strips returns completely empty while its 11 perks match Frame A!
    let mut tab_blank_names = tab_sharp.clone();
    for &ry in &[255i32, 368, 482, 596] {
        for y in (ry - 74).max(0)..(ry - 28).min(1080) {
            for x in 700..1300 {
                let off = (y as usize * 1920 + x as usize) * 4;
                tab_blank_names.bgra_mut()[off..off + 4].copy_from_slice(&[38, 38, 38, 255]);
            }
        }
    }

    let mut cfg = Config::default();
    cfg.tp_enabled = true;
    cfg.map.enabled = true;
    cfg.map_auto_detect = true;
    cfg.map_detect_on_tab = true;
    let mut rt = SharedRuntime::new(cfg, root, MapCatalog::load(root), None);
    let rev_live = rt.tab_revision();
    let map_gen = rt.map_requests.generation;
    rt.tp.update_hud_portraits(&hud_frame, 100, [false; 4]);
    let shared = Arc::new(RwLock::new(rt));

    let call_idx = Arc::new(AtomicUsize::new(0));
    let call_idx_bg = call_idx.clone();
    let (started_tx, started_rx) = std::sync::mpsc::channel();
    let (release_tx, release_rx) = std::sync::mpsc::channel();
    let worker = TabWorker::spawn_with(shared.clone(), egui::Context::default(), move |f, sc| {
        let n = call_idx_bg.fetch_add(1, Ordering::SeqCst);
        let mut ana = crate::teammate_perks::analyze_tab_for_overlay(f, sc);
        ana.trim_teammate_perks_for_test(11);
        if n == 0 {
            let _ = started_tx.send(());
            let _ = release_rx.recv_timeout(TAB_OCR_TIMEOUT);
        }
        ana
    });

    // Submit Frame A (11 perks, sharp names, since_press_ms = 55) with NO `latest_tp_hud` yet
    // (simulating Tab pressed before HUD warm -> must cache readable Tab names for lazy retries!).
    let mut fa = tab_sharp.clone();
    fa.captured_at = Instant::now();
    worker.submit(
        TabJob {
            revision: rev_live,
            map_generation: Some(map_gen),
            map_ocr_lang_mode: 0,
            press_seq: 1,
            since_press_ms: 55,
            ui_scale_pct: 100,
            frame: fa,
        },
        true,
    );
    started_rx.recv_timeout(TAB_OCR_TIMEOUT).unwrap();
    release_tx.send(()).unwrap();
    let deadline = Instant::now() + TAB_OCR_TIMEOUT;
    while !shared.read_or_recover().tp.has_match_perks() && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(2));
    }
    // Frame B arrives during Map OCR with EQUAL perk count (11) but blanked-out nickname strips!
    let mut fb = tab_blank_names.clone();
    fb.captured_at = Instant::now();
    worker.submit(
        TabJob {
            revision: rev_live,
            map_generation: Some(map_gen),
            map_ocr_lang_mode: 0,
            press_seq: 1,
            since_press_ms: 220,
            ui_scale_pct: 100,
            frame: fb,
        },
        false,
    );
    assert!(worker.wait_until_idle(TAB_OCR_TIMEOUT));
    assert_eq!(call_idx.load(Ordering::SeqCst), 2);

    // Frame B must have rescued Frame A's readable duplicate names into `pending_rows` so lazy HUD
    // OCR still has populated `tab_names`!
    let (cached_names, row_mask, taken, allow_slot0) = shared
        .read_or_recover()
        .tp
        .pending_lazy_name_ocr_spec()
        .expect("Step 3 on equal-perk Frame B with blank names must rescue Frame A's readable duplicate names!");
    let rescued_count = cached_names
        .iter()
        .enumerate()
        .filter(|&(i, names)| row_mask[i] && !names.is_empty())
        .count();
    assert_eq!(
        rescued_count, 2,
        "both duplicate rows must retain rescued Tab nicknames from Frame A (got {cached_names:?})"
    );

    // Now test Bug 5 end-to-end through `TabWorker::submit_lazy_hud_names`:
    // Dispatch a lazy HUD job with a STALE `swf_rev` (as if an SWF update reordered rows while
    // OCR was in flight) and verify `TabWorker` refuses to apply the stale mapping!
    let real_swf_rev = shared.read_or_recover().tp.swf_revision();
    let mut hud_fresh = hud_frame.clone();
    hud_fresh.captured_at = Instant::now();
    assert!(worker.submit_lazy_hud_names(LazyHudNameJob {
        revision: rev_live,
        swf_rev: real_swf_rev.wrapping_add(1), // stale/mismatched swf_rev!
        hud: hud_fresh,
        hud_scale: 100,
        tab_names: cached_names.clone(),
        row_mask,
        taken_hud_slots: taken,
        excluded_rects: Vec::new(),
        allow_slot0,
    }));
    assert!(worker.wait_until_idle(TAB_OCR_TIMEOUT));
    assert_eq!(
        shared.read_or_recover().tp.hud_summary().1,
        1,
        "lazy HUD OCR job with mismatched swf_rev must NOT bind or swap duplicate rows"
    );

    // Submitting with the CURRENT `swf_rev` resolves all 3 teammates cleanly!
    let mut hud_ok = hud_frame.clone();
    hud_ok.captured_at = Instant::now();
    assert!(worker.submit_lazy_hud_names(LazyHudNameJob {
        revision: rev_live,
        swf_rev: real_swf_rev,
        hud: hud_ok,
        hud_scale: 100,
        tab_names: cached_names,
        row_mask,
        taken_hud_slots: taken,
        excluded_rects: Vec::new(),
        allow_slot0,
    }));
    assert!(worker.wait_until_idle(TAB_OCR_TIMEOUT));
    assert_eq!(
        shared.read_or_recover().tp.hud_summary().1,
        3,
        "lazy HUD OCR job with matching swf_rev must resolve all 3 teammates"
    );

    // 3-frame cascade regression (Bug 4A): Frame A (11 perks, sharp names, 55ms) defers into
    // `deferred_name_ocr`; Frame B (11 perks, blank names, 140ms) also defers when Frame C (11
    // perks, blank names, 220ms) is queued. Sharp Frame A MUST NOT be overwritten by equal-perk
    // blank Frame B, so Frame C still rescues Frame A's readable duplicate names!
    let mut cfg3 = Config::default();
    cfg3.tp_enabled = true;
    cfg3.map.enabled = true;
    cfg3.map_auto_detect = true;
    cfg3.map_detect_on_tab = true;
    let mut rt3 = SharedRuntime::new(cfg3, root, MapCatalog::load(root), None);
    let rev3 = rt3.tab_revision();
    let map_gen3 = rt3.map_requests.generation;
    rt3.tp.update_hud_portraits(&hud_frame, 100, [false; 4]);
    let shared3 = Arc::new(RwLock::new(rt3));

    let call3 = Arc::new(AtomicUsize::new(0));
    let call3_bg = call3.clone();
    let (s0_tx, s0_rx) = std::sync::mpsc::channel();
    let (g0_tx, g0_rx) = std::sync::mpsc::channel();
    let (s1_tx, s1_rx) = std::sync::mpsc::channel();
    let (g1_tx, g1_rx) = std::sync::mpsc::channel();
    let worker3 = TabWorker::spawn_with(shared3.clone(), egui::Context::default(), move |f, sc| {
        let n = call3_bg.fetch_add(1, Ordering::SeqCst);
        let mut ana = crate::teammate_perks::analyze_tab_for_overlay(f, sc);
        ana.trim_teammate_perks_for_test(11);
        if n == 0 {
            let _ = s0_tx.send(());
            let _ = g0_rx.recv_timeout(TAB_OCR_TIMEOUT);
        } else if n == 1 {
            let _ = s1_tx.send(());
            let _ = g1_rx.recv_timeout(TAB_OCR_TIMEOUT);
        }
        ana
    });

    let mut fa3 = tab_sharp;
    fa3.captured_at = Instant::now();
    worker3.submit(
        TabJob {
            revision: rev3,
            map_generation: Some(map_gen3),
            map_ocr_lang_mode: 0,
            press_seq: 1,
            since_press_ms: 55,
            ui_scale_pct: 100,
            frame: fa3,
        },
        true,
    );
    s0_rx.recv_timeout(TAB_OCR_TIMEOUT).unwrap();
    // Queue equal-perk blank Frame B (140ms) while Frame A is still in Step 1 -> Frame A defers!
    let mut fb3 = tab_blank_names.clone();
    fb3.captured_at = Instant::now();
    worker3.submit(
        TabJob {
            revision: rev3,
            map_generation: Some(map_gen3),
            map_ocr_lang_mode: 0,
            press_seq: 1,
            since_press_ms: 140,
            ui_scale_pct: 100,
            frame: fb3,
        },
        true,
    );
    g0_tx.send(()).unwrap();
    s1_rx.recv_timeout(TAB_OCR_TIMEOUT).unwrap();
    // Queue equal-perk blank Frame C (220ms) while Frame B is in Step 1 -> Frame B also defers!
    let mut fc3 = tab_blank_names;
    fc3.captured_at = Instant::now();
    worker3.submit(
        TabJob {
            revision: rev3,
            map_generation: Some(map_gen3),
            map_ocr_lang_mode: 0,
            press_seq: 1,
            since_press_ms: 220,
            ui_scale_pct: 100,
            frame: fc3,
        },
        false,
    );
    g1_tx.send(()).unwrap();
    assert!(worker3.wait_until_idle(TAB_OCR_TIMEOUT));
    assert_eq!(call3.load(Ordering::SeqCst), 3);
    let (names3, mask3, _, _) = shared3
        .read_or_recover()
        .tp
        .pending_lazy_name_ocr_spec()
        .expect("3-frame cascade A(sharp)->B(blank)->C(blank) must preserve and rescue Frame A's names!");
    let rescued3 = names3
        .iter()
        .enumerate()
        .filter(|&(i, ns)| mask3[i] && !ns.is_empty())
        .count();
    assert_eq!(
        rescued3, 2,
        "equal-perk blank Frame B must NOT overwrite sharp Frame A in deferred_name_ocr (got {names3:?})"
    );
}
