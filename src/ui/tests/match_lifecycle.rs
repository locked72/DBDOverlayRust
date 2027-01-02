use super::super::*;

#[test]
fn confirmed_endgame_cancels_only_an_unfinished_automatic_round() {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
    for automatic in [true, false] {
        let mut cfg = Config { timer_auto_mode: true, ..Config::default() };
        cfg.timer.enabled = true;
        let mut s = SharedRuntime::new(cfg, root, MapCatalog::load(root), None);
        s.timer.main_toggle(false, 0);
        s.timer.stop(false, 0, "previous_round");
        if automatic {
            s.timer.arm();
            assert!(s.timer.trigger_auto_start_at(Instant::now()));
            s.timer.pause();
        } else {
            s.timer.main_toggle(false, 0);
        }
        assert_eq!(s.timer.auto_round_in_progress(), automatic);
        let epoch = s.match_state.epoch;
        let shared = Arc::new(RwLock::new(s));
        let tx = spawn_ocr_worker_with(shared.clone(), egui::Context::default(), |_, _| {
            |_: &Frame, _: i32| vec!["CONTINUE".into()]
        });
        queue_endgame_ocr(&tx, &shared, Frame::empty(), 0);
        let deadline = Instant::now() + Duration::from_secs(3);
        loop {
            let s = shared.read_or_recover();
            if s.match_state.is_confirmed_lobby() {
                if automatic {
                    assert_ne!(s.match_state.epoch, epoch);
                }
                assert_eq!(s.timer.state, if automatic { OneVOneState::Idle } else { OneVOneState::Running });
                assert_eq!(s.timer.rounds.len(), 1);
                assert_eq!(s.timer.survivor, 1);
                break;
            }
            drop(s);
            assert!(Instant::now() < deadline, "endgame OCR did not complete");
            std::thread::sleep(Duration::from_millis(10));
        }
    }
}

#[test]
fn repeated_map_reopens_without_a_delay_or_a_duplicate_download() {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
    let catalog = MapCatalog::load(root);
    let entry = catalog.entries.iter().find(|e| e.name_en == "Midwich Elementary School" && e.creator == "Hens333").unwrap().clone();
    let mut cfg = Config::default();
    cfg.map.enabled = true;
    cfg.map_last_key.clone_from(&entry.file_path);
    let mut s = SharedRuntime::new(cfg, root, catalog, None);
    assert!(!s.match_state.map_read_for_match, "a saved selection is not evidence about the running match");
    s.dbd_running = true;
    s.loaded_map = Some(LoadedMapImage {
        file_path: entry.file_path.clone(), md5: None, creator: entry.creator, title: entry.name_en,
        picture: image::RgbaImage::new(16, 16).into(),
    });
    let shared = Arc::new(RwLock::new(s));
    let tx = spawn_ocr_worker_with(shared.clone(), egui::Context::default(), |_, _| {
        |_: &Frame, _: i32| vec!["MIDWICH ELEMENTARY SCHOOL".into()]
    });
    for _ in 0..2 {
        let (generation, epoch, revision) = {
            let mut s = shared.write_or_recover();
            s.advance_match();
            s.cfg.map_hidden = true;
            s.match_state.hidden_by_endgame_at = Some(Instant::now());
            (s.map_requests.generation, s.match_state.epoch, s.vision_revision)
        };
        queue_map_ocr(&tx, Frame::from_bgra(16, 16, vec![255; 16 * 16 * 4]), 0,
            generation, (epoch, revision), &mut false).unwrap();
        let deadline = Instant::now() + Duration::from_secs(3);
        loop {
            let s = shared.read_or_recover();
            if s.match_state.map_read_for_match {
                assert!(!s.cfg.map_hidden);
                assert_eq!(s.map_requests.generation, generation);
                assert_eq!(s.loaded_map.as_ref().unwrap().file_path, entry.file_path);
                break;
            }
            drop(s);
            assert!(Instant::now() < deadline, "the current match never reopened its map");
            std::thread::sleep(Duration::from_millis(10));
        }
    }
}

#[test]
fn intro_capture_survives_only_its_own_confirmed_endgame() {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
    let mut s = SharedRuntime::new(Config::default(), root, MapCatalog::load(root), None);
    let now = Instant::now();
    let frame_at = |at| Frame::from_bgra_at(4, 4, vec![255; 64], 0, 0, at);
    for _ in 0..2 {
        let old_epoch = s.match_state.epoch;
        let old_gameplay = frame_at(now - Duration::from_secs(5));
        let new_title = frame_at(now - Duration::from_millis(100));
        s.advance_match();
        let ep = s.match_state.epoch;
        s.match_state.set_prev_epoch_map_grace(ep, now - Duration::from_secs(4));
        s.note_hud_visibility(true, now);
        assert!(s.accepts_map_capture(old_epoch, &new_title, false));
        assert!(!s.accepts_map_capture(old_epoch, &old_gameplay, false));
        assert!(!s.accepts_map_capture(old_epoch, &new_title, true));
        s.advance_match();
        assert!(!s.accepts_map_capture(old_epoch, &new_title, false));
        assert!(!s.match_state.map_read_for_match);
    }
}

#[test]
fn pending_manual_map_ocr_expires_without_the_game_in_foreground() {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
    let mut runtime = SharedRuntime::new(Config::default(), root, MapCatalog::load(root), None);
    let now = Instant::now();
    runtime.request_manual_ocr(now);
    assert!(!runtime.force_ocr_now);
    runtime.dbd_running = true;
    runtime.request_manual_ocr(now);
    assert!(runtime.force_ocr_now && runtime.ocr_status.contains("Переключитесь в DBD"));
    runtime.expire_manual_ocr(now + Duration::from_secs(14));
    assert!(runtime.force_ocr_now);
    runtime.expire_manual_ocr(now + Duration::from_secs(15));
    assert!(!runtime.force_ocr_now);
}

#[test]
fn manual_ocr_survives_full_queue() {
    let (tx, rx) = std::sync::mpsc::sync_channel(1);
    let mut manual = false;
    assert!(queue_map_ocr(&tx, Frame::empty(), 0, 0, (0, 0), &mut manual).unwrap());
    manual = true;
    assert!(!queue_map_ocr(&tx, Frame::empty(), 0, 1, (7, 0), &mut manual).unwrap());
    assert!(manual);
    rx.recv().unwrap();
    assert!(queue_map_ocr(&tx, Frame::empty(), 0, 1, (7, 0), &mut manual).unwrap());
    assert!(!manual);
    assert!(matches!(rx.recv().unwrap(), OcrJob::Map { force_ocr: true, generation_before: 1, match_epoch: 7, .. }));
}

#[test]
fn endgame_perk_cleanup_is_independent_of_map_visibility() {
    let mut cfg = Config::default();
    for (enabled, hidden, auto_hide, loaded) in [
        (false, false, true, true), (true, true, true, true),
        (true, false, false, true), (true, false, true, false),
    ] {
        cfg.map.enabled = enabled;
        cfg.map_hidden = hidden;
        cfg.map_auto_hide_endgame = auto_hide;
        let hide = should_hide_map_at_end(&cfg, loaded);
        assert!(!hide);
        assert!(needs_endgame_ocr(hide, true, false));
        assert!(!needs_endgame_ocr(hide, false, false));
    }
}

#[test]
fn old_map_completion_cannot_replace_new_selection() {
    let mut requests = MapRequests::default();
    let first = requests.begin();
    let second = requests.begin();
    assert!(!requests.finish(first));
    assert!(requests.pending);
    assert!(requests.finish(second));
    assert!(!requests.finish(first));
}

#[test]
fn delayed_endgame_ocr_from_match_a_leaves_match_b_intact() {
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

    let mut cfg = Config::default();
    cfg.map.enabled = true;
    cfg.map_auto_hide_endgame = true;
    cfg.map_hidden = false;
    cfg.tp_enabled = true;
    cfg.timer.enabled = false;
    cfg.chase_timer.enabled = true;
    cfg.pablo_auto_timer = true;

    let shared = Arc::new(RwLock::new(SharedRuntime::new(
        cfg,
        root,
        MapCatalog::load(root),
        None,
    )));

    let (started_tx, started_rx) = std::sync::mpsc::channel::<u32>();
    let (reply_tx, reply_rx) = std::sync::mpsc::channel::<Vec<String>>();
    let (done_tx, done_rx) = std::sync::mpsc::channel::<u32>();
    let call_idx = Arc::new(AtomicUsize::new(0));
    let call_idx_bg = call_idx.clone();
    let ocr_tx = spawn_ocr_worker_with(shared.clone(), egui::Context::default(), move |_, _| {
        move |_frame: &Frame, _lang_mode: i32| {
            let n = call_idx_bg.fetch_add(1, Ordering::SeqCst) as u32 + 1;
            if started_tx.send(n).is_err() {
                return Vec::new();
            }
            let Ok(out) = reply_rx.recv() else {
                return Vec::new();
            };
            let _ = done_tx.send(n);
            out
        }
    });

    // 1. Current endgame OCR result properly finishes Match A1.
    {
        let mut s = shared.write_or_recover();
        s.loaded_map = Some(LoadedMapImage {
            file_path: "Hens333/CoalTower.png".into(),
            md5: None,
            creator: "Hens333".into(),
            title: "Coal Tower".into(),
            picture: image::RgbaImage::new(16, 16).into(),
        });
        s.cfg.map_hidden = false;
        s.tp.update_hud_portraits(&frame_a, 100, [false; 4]);
        assert!(s.tp.try_read_tab_scoreboard(&frame_a, 100));
        s.chase_detector.in_chase = true;
        assert!(s.chase_timer.on_chase_started());
    }
    queue_endgame_ocr(&ocr_tx, &shared, Frame::empty(), 0);
    assert_eq!(started_rx.recv_timeout(Duration::from_secs(2)).unwrap(), 1);
    reply_tx.send(vec!["CONTINUE".into()]).unwrap();
    assert_eq!(done_rx.recv_timeout(Duration::from_secs(2)).unwrap(), 1);
    // Send a barrier non-endgame job so we know job #1's state mutation finished before inspecting `shared`.
    queue_endgame_ocr(&ocr_tx, &shared, Frame::empty(), 0);
    assert_eq!(started_rx.recv_timeout(Duration::from_secs(2)).unwrap(), 2);
    reply_tx.send(Vec::new()).unwrap();
    assert_eq!(done_rx.recv_timeout(Duration::from_secs(2)).unwrap(), 2);

    {
        let s = shared.read_or_recover();
        assert!(s.cfg.map_hidden, "current endgame result must hide Match A1 map");
        assert!(!s.tp.has_match_perks(), "current endgame result must clear Match A1 perks");
        assert!(!s.chase_detector.in_chase, "current endgame result must reset Match A1 detector");
        assert!(!s.chase_timer.running, "current endgame result must stop Match A1 Pablo timer");
    }

    // 2. Match A2 queues endgame OCR, which is delayed until Match B has already started.
    let t0 = Instant::now();
    {
        let mut s = shared.write_or_recover();
        s.note_hud_visibility(true, t0);
        s.loaded_map = Some(LoadedMapImage {
            file_path: "Hens333/CoalTower.png".into(),
            md5: None,
            creator: "Hens333".into(),
            title: "Coal Tower".into(),
            picture: image::RgbaImage::new(16, 16).into(),
        });
        s.cfg.map_hidden = false;
        s.tp.update_hud_portraits(&frame_a, 100, [false; 4]);
        assert!(s.tp.try_read_tab_scoreboard(&frame_a, 100));
        s.chase_detector.in_chase = true;
        assert!(s.chase_timer.on_chase_started());
        s.note_hud_visibility(false, t0 + Duration::from_secs(1));
    }
    queue_endgame_ocr(&ocr_tx, &shared, Frame::empty(), 0);
    assert_eq!(started_rx.recv_timeout(Duration::from_secs(2)).unwrap(), 3);

    // Match A2 ends (HUD disappears in lobby/loading) and Match B begins while job #3 is still in flight!
    {
        let mut s = shared.write_or_recover();
        s.tp.clear_if_match_ended();
        s.chase_detector.reset();
        s.chase_timer.on_chase_ended();
        s.note_hud_visibility(true, t0 + Duration::from_secs(5));
        s.loaded_map = Some(LoadedMapImage {
            file_path: "Hens333/SuffocationPit.png".into(),
            md5: None,
            creator: "Hens333".into(),
            title: "Suffocation Pit".into(),
            picture: image::RgbaImage::new(16, 16).into(),
        });
        s.cfg.map_hidden = false;
        s.tp.update_hud_portraits(&frame_b, 100, [false; 4]);
        assert!(s.tp.try_read_tab_scoreboard(&frame_b, 100));
        s.chase_detector.in_chase = true;
        assert!(s.chase_timer.on_chase_started());
    }

    // Now Match A2's delayed endgame OCR finishes with "CONTINUE".
    reply_tx.send(vec!["CONTINUE".into()]).unwrap();
    assert_eq!(done_rx.recv_timeout(Duration::from_secs(2)).unwrap(), 3);
    // Barrier job #4 to ensure job #3's post-OCR lock section has completed.
    queue_endgame_ocr(&ocr_tx, &shared, Frame::empty(), 0);
    assert_eq!(started_rx.recv_timeout(Duration::from_secs(2)).unwrap(), 4);
    reply_tx.send(Vec::new()).unwrap();
    assert_eq!(done_rx.recv_timeout(Duration::from_secs(2)).unwrap(), 4);

    let s = shared.read_or_recover();
    assert!(!s.cfg.map_hidden, "stale Match A endgame OCR must NOT hide Match B map");
    assert!(s.tp.has_match_perks() && s.tp.any_assigned(), "stale Match A endgame OCR must NOT clear Match B perks");
    assert!(s.chase_detector.in_chase && s.chase_timer.running, "stale Match A endgame OCR must NOT stop Match B Pablo");
}

#[test]
fn pablo_tab_displays_chase_breakdown_for_first_hit_and_down() {
    let ctx = egui::Context::default();
    configure_theme(&ctx, UiTheme::Graphite);
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let mut cfg = Config::default();
    cfg.timer_show_ms = false;
    let shared = Arc::new(RwLock::new(SharedRuntime::new(cfg, &root, MapCatalog::load(&root), None)));
    let mut app = DbdSuiteApp {
        bw_catalog: Arc::new(IconCatalog::load(&root)),
        bw_detector: Arc::new(BloodwebDetector::load(&root)),
        bw_ctrl: Arc::new(Mutex::new(BloodwebController::new())),
        root,
        tab: Tab::Pablo,
        shared: shared.clone(),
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
        updater: crate::updater::Updater::new(crate::updater::Status::Idle),
        update_startup: None,
        update_prompt_deferred: false,
        update_modal_downloading: false,
        confirm_profile_reset: None,
        tutorial: TutorialState::inactive(),
        ui_scale: crate::ui::app_shell::UiScaleController::default(),
        topbar_tools: TopbarToolsState::default(),
    };
    let mut frame = eframe::Frame::_new_kittest();

    for (result, expected_text) in [
        (
            crate::memes::ChaseResult {
                total_sec: 55.0,
                breakdown: Some(crate::memes::ChaseBreakdown::FirstHit { before_sec: 38.0, after_sec: 17.0 }),
            },
            Some("До удара 0:38 · После удара 0:17"),
        ),
        (
            crate::memes::ChaseResult {
                total_sec: 29.0,
                breakdown: Some(crate::memes::ChaseBreakdown::Down),
            },
            Some("До падения 0:29"),
        ),
        (
            crate::memes::ChaseResult {
                total_sec: 42.0,
                breakdown: None,
            },
            None,
        ),
    ] {
        {
            let mut s = shared.write_or_recover();
            assert!(s.chase_timer.on_chase_started());
            assert!(s.chase_timer.on_chase_ended_after(result));
        }
        let input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(860.0, 580.0))),
            ..Default::default()
        };
        let output = ctx.run(input, |ctx| eframe::App::update(&mut app, ctx, &mut frame));
        let labels: Vec<_> = output.shapes.iter().filter_map(|s| match &s.shape {
            egui::Shape::Text(t) => Some(t.galley.job.text.as_str()),
            _ => None,
        }).collect();
        match expected_text {
            Some(txt) => assert!(labels.iter().any(|l| l.contains(txt)), "missing '{txt}' in Pablo tab: {labels:?}"),
            None => assert!(
                !labels.iter().any(|l| l.contains("До удара") || l.contains("До падения")),
                "uncertain chase must show total duration only in Pablo tab: {labels:?}"
            ),
        }
    }
}

#[test]
fn lobby_and_endgame_ocr_plus_new_match_map_intro_clean_up_map_and_perks() {
    for matched in [
        &["CONTINUE"][..],
        &["(RONTINUE"][..],
        &["VAONTINUE"][..],
        &["ПРОДОЛЖИТЬ"][..],
        &["MATCH", "BLOODPOINTS EARNED"][..],
        &["PLAY"][..],
        &["READY"][..],
        &["CANCEL"][..],
        &["ИГРАТЬ"][..],
        &["ГОТОВ"][..],
        &["ОТМЕНА"][..],
    ] {
        let lines: Vec<String> = matched.iter().map(|s| (*s).to_string()).collect();
        assert!(is_endgame_ocr(&lines), "expected post-match/lobby OCR match on {lines:?}");
    }
    for non_matched in [
        &["Hold Shift during gameplay to sprint"][..],
        &["Coldwind Farm"][..],
        &["Disturbed Ward"][..],
        &["Get ready to repair generators"][..],
        &["TAB MATCH DETAILS"][..],
        &["ПОДРОБНОСТИ МАТЧА"][..],
        &["Continue repairing the generator"][..],
    ] {
        let lines: Vec<String> = non_matched.iter().map(|s| (*s).to_string()).collect();
        assert!(!is_endgame_ocr(&lines), "must NOT match loading tip or map title {lines:?}");
    }

    // Verify that if the player skipped endgame/lobby (e.g. via Alt+Tab) so Match A perks remained,
    // auto-detecting Match B's map intro (`force_ocr = false`) clears Match A perks and unhides the map,
    // while manual `Ctrl+F8` (`force_ocr = true`) mid-match preserves current match perks!
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
    let image = image::open(root.join("tests/fixtures/teammate-perks/pair02.png"))
        .unwrap()
        .to_rgba8();
    let mut bgra = image.into_raw();
    for p in bgra.chunks_exact_mut(4) {
        p.swap(0, 2);
    }
    let frame_a = Frame::from_bgra(1920, 1080, bgra);

    let mut cfg = Config::default();
    cfg.map.enabled = true;
    cfg.map_auto_detect = true;
    cfg.map_auto_show_on_detect = true;
    cfg.map_auto_hide_endgame = true;
    cfg.tp_enabled = true;

    let shared = Arc::new(RwLock::new(SharedRuntime::new(
        cfg,
        root,
        MapCatalog::load(root),
        None,
    )));

    let (done_tx, done_rx) = std::sync::mpsc::channel::<()>();
    let ocr_tx = spawn_ocr_worker_with(shared.clone(), egui::Context::default(), move |_, _| {
        move |frame: &Frame, lang_mode: i32| {
            // Verify endgame OCR receives lang_mode == 0 even when map OCR uses EN-only (2).
            let out = if frame.width == 11 {
                assert_eq!(lang_mode, 0);
                vec!["ПРОДОЛЖИТЬ".into()]
            } else {
                vec!["DISTURBED WARD".into(), "CROTUS PRENN ASYLUM".into()]
            };
            let _ = done_tx.send(());
            out
        }
    });

    // 1. Russian endgame button hides map & clears perks even when `map_ocr_lang_mode == 2` (EN-only).
    {
        let mut s = shared.write_or_recover();
        s.cfg.map_ocr_lang_mode = 2;
        s.loaded_map = Some(LoadedMapImage {
            file_path: "maps/Hens333/MacMillan/Coal Tower.webp".into(),
            md5: None,
            creator: "Hens333".into(),
            title: "Coal Tower".into(),
            picture: image::RgbaImage::new(16, 16).into(),
        });
        s.cfg.map_hidden = false;
        s.tp.update_hud_portraits(&frame_a, 100, [false; 4]);
        assert!(s.tp.try_read_tab_scoreboard(&frame_a, 100));
    }
    queue_endgame_ocr(&ocr_tx, &shared, Frame::from_bgra(11, 11, vec![255; 11 * 11 * 4]), 0);
    done_rx.recv_timeout(Duration::from_secs(2)).unwrap();
    // Barrier job to ensure lock section completed
    let mut dummy_force = false;
    queue_map_ocr(&ocr_tx, Frame::from_bgra(13, 13, vec![0; 13 * 13 * 4]), 2, 999, (0, 0), &mut dummy_force).unwrap();
    done_rx.recv_timeout(Duration::from_secs(2)).unwrap();
    {
        let s = shared.read_or_recover();
        assert!(s.cfg.map_hidden, "endgame must auto-hide map");
        assert!(!s.tp.has_match_perks(), "endgame must clear teammate perks");
    }

    // 2. Simulate stale perks surviving Alt+Tab into Match B's map intro (`force_ocr = false`):
    let (gen_before, match_epoch) = {
        let mut s = shared.write_or_recover();
        let now = Instant::now();
        s.advance_match();
        s.note_hud_visibility(true, now - Duration::from_secs(8));
        s.note_hud_visibility(false, now - Duration::from_secs(5));
        s.tp.update_hud_portraits(&frame_a, 100, [false; 4]);
        assert!(s.tp.try_read_tab_scoreboard(&frame_a, 100));
        assert!(s.tp.has_match_perks());
        (s.map_requests.generation, s.match_state.epoch)
    };
    let mut manual = false;
    queue_map_ocr(&ocr_tx, Frame::from_bgra(16, 16, vec![255; 16 * 16 * 4]), 2, gen_before, (match_epoch, 0), &mut manual).unwrap();
    done_rx.recv_timeout(Duration::from_secs(2)).unwrap();
    queue_map_ocr(&ocr_tx, Frame::from_bgra(13, 13, vec![0; 13 * 13 * 4]), 2, 999_999, (0, 0), &mut dummy_force).unwrap();
    done_rx.recv_timeout(Duration::from_secs(2)).unwrap();
    {
        let s = shared.read_or_recover();
        assert!(!s.cfg.map_hidden, "new match map intro must auto-show map");
        assert!(!s.tp.has_match_perks(), "new match map intro must wipe leftover Match A perks");
    }
}

#[test]
fn delayed_map_ocr_from_previous_match_preserves_current_match() {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
    let image = image::open(root.join("tests/fixtures/teammate-perks/pair03.png"))
        .unwrap().to_rgba8();
    let (width, height) = image.dimensions();
    let mut bgra = image.into_raw();
    for pixel in bgra.chunks_exact_mut(4) {
        pixel.swap(0, 2);
    }
    let frame = Frame::from_bgra(width, height, bgra);

    for manual in [false, true] {
        let mut catalog = MapCatalog::load(root);
        let entry = catalog.entries.iter().find(|e| e.name_en == "Coal Tower").unwrap().clone();
        let file_path = entry.file_path.clone();
        let mut cfg = Config::default();
        cfg.tp_enabled = true;
        cfg.map.enabled = true;
        cfg.map_hidden = true;
        cfg.map_auto_show_on_detect = true;
        cfg.map_creator = entry.creator.clone();
        cfg.chase_timer.enabled = true;
        catalog.entries = vec![entry];
        let shared = Arc::new(RwLock::new(SharedRuntime::new(cfg, root, catalog, None)));
        let (generation_before, match_epoch) = {
            let mut s = shared.write_or_recover();
            s.loaded_map = Some(LoadedMapImage {
                file_path: file_path.clone(),
                md5: None,
                creator: s.cfg.map_creator.clone(),
                title: "Coal Tower".into(),
                picture: image::RgbaImage::new(16, 16).into(),
            });
            s.match_state.hidden_by_endgame_at = Some(Instant::now() - Duration::from_secs(9));
            (s.map_requests.generation, s.match_state.epoch)
        };
        let (started_tx, started_rx) = std::sync::mpsc::channel();
        let (reply_tx, reply_rx) = std::sync::mpsc::channel();
        let (barrier_tx, barrier_rx) = std::sync::mpsc::channel();
        let ocr_tx = spawn_ocr_worker_with(shared.clone(), egui::Context::default(), move |_, _| {
            move |frame: &Frame, _: i32| {
                if frame.width == 16 {
                    started_tx.send(()).unwrap();
                    reply_rx.recv().unwrap()
                } else {
                    barrier_tx.send(()).unwrap();
                    Vec::new()
                }
            }
        });
        let mut force = manual;
        queue_map_ocr(&ocr_tx, Frame::from_bgra(16, 16, vec![255; 16 * 16 * 4]),
            0, generation_before, (match_epoch, 0), &mut force).unwrap();
        started_rx.recv_timeout(Duration::from_secs(2)).unwrap();

        // The next match starts and acquires its own perks while old OCR is in flight.
        let current_epoch = {
            let mut s = shared.write_or_recover();
            s.advance_match();
            s.tp.update_hud_portraits(&frame, 100, [false; 4]);
            assert!(s.tp.try_read_tab_scoreboard(&frame, 100));
            assert!(s.tp.has_match_perks());
            s.chase_detector.in_chase = true;
            s.chase_detector.chase_started_at = Some(Instant::now());
            assert!(s.chase_timer.on_chase_started());
            s.ocr_status = "Current match".into();
            s.match_state.epoch
        };
        reply_tx.send(vec!["COAL TOWER".into(), "MACMILLAN ESTATE".into()]).unwrap();
        queue_endgame_ocr(&ocr_tx, &shared, Frame::empty(), 0);
        barrier_rx.recv_timeout(Duration::from_secs(2)).unwrap();

        let s = shared.read_or_recover();
        assert_eq!(s.match_state.epoch, current_epoch, "stale map OCR advanced match, manual={manual}");
        assert!(s.tp.has_match_perks() && s.tp.any_assigned(), "stale map OCR cleared perks, manual={manual}");
        assert!(s.chase_detector.in_chase && s.chase_timer.running, "stale map OCR stopped Pablo, manual={manual}");
        assert!(s.cfg.map_hidden, "stale map OCR changed visibility, manual={manual}");
        assert_eq!(s.loaded_map.as_ref().unwrap().file_path, file_path);
        assert_eq!(s.ocr_status, "Current match");
    }
}

#[test]
fn pablo_history_auto_clears_20s_after_match_end_and_flushes_safely_on_early_new_match() {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
    let image = image::open(root.join("tests/fixtures/teammate-perks/pair02.png"))
        .unwrap()
        .to_rgba8();
    let mut bgra = image.into_raw();
    for p in bgra.chunks_exact_mut(4) {
        p.swap(0, 2);
    }
    let frame_a = Frame::from_bgra(1920, 1080, bgra);

    let mut cfg = Config::default();
    cfg.map.enabled = true;
    cfg.map_auto_hide_endgame = true;
    cfg.tp_enabled = true;
    cfg.chase_timer.enabled = true;

    let shared = Arc::new(RwLock::new(SharedRuntime::new(
        cfg,
        root,
        MapCatalog::load(root),
        None,
    )));

    let (done_tx, done_rx) = std::sync::mpsc::channel::<()>();
    let ocr_tx = spawn_ocr_worker_with(shared.clone(), egui::Context::default(), move |_, _| {
        move |frame: &Frame, _: i32| {
            let out = if frame.width == 11 {
                vec!["CONTINUE".into()]
            } else {
                Vec::new()
            };
            let _ = done_tx.send(());
            out
        }
    });

    // 1. Populate map, teammate perks, and two recorded Pablo chases in Match A.
    let t0 = Instant::now();
    {
        let mut s = shared.write_or_recover();
        s.loaded_map = Some(LoadedMapImage {
            file_path: "maps/Hens333/MacMillan/Coal Tower.webp".into(),
            md5: None,
            creator: "Hens333".into(),
            title: "Coal Tower".into(),
            picture: image::RgbaImage::new(16, 16).into(),
        });
        s.cfg.map_hidden = false;
        s.tp.update_hud_portraits(&frame_a, 100, [false; 4]);
        assert!(s.tp.try_read_tab_scoreboard(&frame_a, 100));
        assert!(s.chase_timer.on_chase_started_at(t0));
        assert!(s.chase_timer.on_chase_ended_after(crate::memes::ChaseResult {
            total_sec: 44.0,
            breakdown: Some(crate::memes::ChaseBreakdown::FirstHit { before_sec: 27.0, after_sec: 17.0 }),
        }));
        assert!(s.chase_timer.has_recorded_data());
    }

    // Trigger endgame cleanup (map hides & teammate perks clear immediately; Pablo history scheduled for +20s).
    queue_endgame_ocr(&ocr_tx, &shared, Frame::from_bgra(11, 11, vec![255; 11 * 11 * 4]), 0);
    done_rx.recv_timeout(Duration::from_secs(2)).unwrap();
    let mut dummy_force = false;
    queue_map_ocr(&ocr_tx, Frame::from_bgra(13, 13, vec![0; 13 * 13 * 4]), 0, 999, (0, 0), &mut dummy_force).unwrap();
    done_rx.recv_timeout(Duration::from_secs(2)).unwrap();

    let due_at = {
        let mut s = shared.write_or_recover();
        assert!(s.cfg.map_hidden, "map must hide at match end");
        assert!(!s.tp.has_match_perks(), "teammate perks must clear at match end");
        let due = s.match_state.pablo_clear_due_at.expect("20s Pablo clear timer must be scheduled at match end");
        // At +19.5s, chase timer & history must STILL be visible!
        assert!(!s.poll_pablo_post_match_clear(due - Duration::from_millis(500)));
        assert_eq!(s.chase_timer.current_sec(), 44.0);
        assert_eq!(s.chase_timer.history.len(), 1);
        assert!(s.chase_timer.last_breakdown_label(false).is_some());
        due
    };

    // At +20.0s, chase timer, breakdown, and history auto-clear!
    {
        let mut s = shared.write_or_recover();
        s.overlays_dirty = false;
        assert!(s.poll_pablo_post_match_clear(due_at));
        assert!(s.overlays_dirty, "overlay must be marked dirty when history clears");
        assert_eq!(s.chase_timer.current_sec(), 0.0);
        assert!(s.chase_timer.history.is_empty());
        assert_eq!(s.chase_timer.last_breakdown_label(false), None);
        assert!(s.match_state.pablo_clear_due_at.is_none());
    }

    // 2. Early new-match safety: if Match B begins at +8s (before +20s), old history flushes at +8s
    //    and a new chase in Match B is NEVER wiped when +20s arrives!
    {
        let mut s = shared.write_or_recover();
        let end_a = Instant::now();
        assert!(s.chase_timer.on_chase_started_at(end_a));
        assert!(s.chase_timer.on_chase_ended_after(crate::memes::ChaseResult {
            total_sec: 19.0,
            breakdown: Some(crate::memes::ChaseBreakdown::Down),
        }));
        s.note_hud_visibility(true, end_a);
        s.note_hud_visibility(false, end_a + Duration::from_secs(1));
        s.schedule_pablo_post_match_clear(end_a + Duration::from_secs(1));
        assert!(s.match_state.pablo_clear_due_at.is_some());

        // Match B HUD appears 8s later: old Match A history flushes immediately, disarming timer.
        s.note_hud_visibility(true, end_a + Duration::from_secs(9));
        assert!(s.match_state.pablo_clear_due_at.is_none());
        assert!(s.chase_timer.history.is_empty());

        // Match B records a fresh 31s chase at +15s; polling at +25s leaves Match B's chase intact!
        assert!(s.chase_timer.on_chase_started_at(end_a + Duration::from_secs(10)));
        assert!(s.chase_timer.on_chase_ended_after(crate::memes::ChaseResult {
            total_sec: 31.0,
            breakdown: None,
        }));
        assert!(!s.poll_pablo_post_match_clear(end_a + Duration::from_secs(25)));
        assert_eq!(s.chase_timer.history.len(), 1);
        assert_eq!(s.chase_timer.current_sec(), 31.0);
    }
}

#[test]
fn starting_pablo_manually_consumes_the_previous_match_clear() {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
    let mut s = SharedRuntime::new(Config::default(), root, MapCatalog::load(root), None);
    assert!(s.chase_timer.on_chase_started());
    assert!(s.chase_timer.on_chase_ended_after(crate::memes::ChaseResult {
        total_sec: 19.0,
        breakdown: None,
    }));
    s.schedule_pablo_post_match_clear(Instant::now());
    let due = s.match_state.pablo_clear_due_at.unwrap();

    s.toggle_pablo_manual();
    assert!(s.chase_timer.running);
    assert!(s.chase_timer.history.is_empty());
    s.toggle_pablo_manual();
    assert!(!s.chase_timer.running);
    assert!(!s.poll_pablo_post_match_clear(due));
    assert!(s.match_state.pablo_clear_due_at.is_none());

    // Starting again during the same match keeps already recorded runs.
    assert!(s.chase_timer.on_chase_started());
    assert!(s.chase_timer.on_chase_ended_after(crate::memes::ChaseResult {
        total_sec: 12.0,
        breakdown: None,
    }));
    s.toggle_pablo_manual();
    assert_eq!(s.chase_timer.history[0].total_sec, 12.0);
}

#[test]
fn missing_generic_hud_does_not_end_an_active_pablo_chase() {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
    let mut s = SharedRuntime::new(Config::default(), root, MapCatalog::load(root), None);
    let start = Instant::now();
    s.note_hud_visibility(true, start);
    s.chase_detector.in_chase = true;
    assert!(s.chase_timer.on_chase_started_at(start));

    s.note_hud_visibility(false, start + Duration::from_secs(1));
    s.note_hud_visibility(false, start + Duration::from_secs(15));
    assert!(s.chase_detector.in_chase && s.chase_timer.running);
    assert!(s.match_state.pablo_clear_due_at.is_none());

    s.chase_detector.reset();
    assert!(s.chase_timer.on_chase_ended_after(crate::memes::ChaseResult {
        total_sec: 15.0,
        breakdown: None,
    }));
    let after_chase = start + Duration::from_secs(16);
    s.note_hud_visibility(false, after_chase);
    s.note_hud_visibility(true, after_chase + Duration::from_secs(2));
    assert!(s.match_state.pablo_clear_due_at.is_none());
    assert_eq!(s.chase_timer.history[0].total_sec, 15.0);
}

#[test]
fn disabled_map_overlay_still_cleans_up_previous_match_on_new_map_intro() {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
    let cfg = Config {
        map: crate::config::OverlayPos { enabled: false, ..Config::default().map },
        map_auto_detect: true,
        ..Config::default()
    };
    let mut s = SharedRuntime::new(cfg, root, MapCatalog::load(root), None);
    let t0 = Instant::now();
    s.note_hud_visibility(true, t0);
    s.ds.trigger_manual(0);
    assert!(s.chase_timer.on_chase_started_at(t0));
    assert!(s.chase_timer.on_chase_ended_after(crate::memes::ChaseResult {
        total_sec: 18.0,
        breakdown: None,
    }));
    assert!(!s.needs_intro_cleanup_probe());

    s.note_hud_visibility(false, t0 + Duration::from_secs(1));
    assert!(s.needs_intro_cleanup_probe());
    let intro_at = t0 + Duration::from_secs(5);
    assert!(s.is_new_match_intro(intro_at));

    s.confirm_new_map_intro(intro_at);
    assert!(!s.cfg.map.enabled);
    assert!(!s.ds.any_active());
    assert!(!s.chase_timer.has_recorded_data());
    assert!(!s.needs_intro_cleanup_probe());
}

#[test]
fn missed_endgame_still_probes_and_recognizes_next_match_after_hud_returns() {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
    let mut cfg = Config::default();
    cfg.map.enabled = true;
    cfg.map_auto_detect = true;
    let mut s = SharedRuntime::new(cfg, root, MapCatalog::load(root), None);
    let t0 = Instant::now();

    // Match 1: HUD visible and map detected; endgame OCR never fires.
    s.note_hud_visibility(true, t0);
    s.match_state.map_observed_at = Some(t0);
    s.match_state.map_read_for_match = true;
    assert!(!s.has_recent_new_match_gap(t0 + Duration::from_secs(1)));

    // Lobby + loading screen between Match 1 and Match 2 (HUD absent for 40s).
    s.note_hud_visibility(false, t0 + Duration::from_secs(2));
    // Match 2 starts: 4-survivor HUD appears BEFORE intro title finishes fading out.
    let hud_back = t0 + Duration::from_secs(42);
    s.note_hud_visibility(true, hud_back);
    assert!(s.match_state.hud_absent_since().is_none());

    // 3s after HUD appeared, map intro banner is still visible on screen.
    let intro_at = hud_back + Duration::from_secs(3);
    assert!(s.has_recent_new_match_gap(intro_at), "must keep probing map intro after HUD gap");
    assert!(s.is_new_match_intro(intro_at), "must classify post-gap intro as a new match");

    // Once Match 2 intro is confirmed, probing stops immediately.
    s.confirm_new_map_intro(intro_at);
    s.match_state.map_observed_at = Some(intro_at);
    s.match_state.map_read_for_match = true;
    assert!(!s.has_recent_new_match_gap(intro_at + Duration::from_secs(1)));
    assert!(!s.is_new_match_intro(intro_at + Duration::from_secs(1)));
}

#[test]
fn mode_profile_runtime_switch_pauses_timers_clears_hex_and_cycles_via_hotkey() {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
    let mut s = SharedRuntime::new(Config::default(), root, MapCatalog::load(root), None);
    // Start actively running 1v1 timer, then switch to PublicSurvivor -> 1v1 must pause cleanly.
    s.apply_mode_profile(ModeProfileId::OneVOne);
    s.timer.main_toggle(false, 0);
    assert_eq!(s.timer.state, OneVOneState::Running);

    s.apply_mode_profile(ModeProfileId::PublicSurvivor);
    assert_eq!(s.cfg.active_profile, Some(ModeProfileId::PublicSurvivor));
    assert_eq!(s.timer.state, OneVOneState::Paused);
    assert!(!s.cfg.timer.enabled && s.cfg.chase_timer.enabled && s.cfg.tp_enabled && s.cfg.pablo_hex_tracker);

    // Activate Pablo chase and verify cycling via next_mode_profile_id -> PublicKiller stops Pablo & bumps tp gen.
    s.chase_timer.toggle_manual();
    assert!(s.chase_timer.running);
    let tp_gen_before = s.tp.generation();
    let next = s.cfg.next_mode_profile_id();
    assert_eq!(next, ModeProfileId::PublicKiller);
    s.apply_mode_profile(next);
    assert!(!s.chase_timer.running);
    assert!(!s.cfg.chase_timer.enabled && !s.cfg.tp_enabled && s.cfg.streak.enabled && s.cfg.crosshair.enabled);
    assert!(s.tp.generation() > tp_gen_before);

    // Cycle through OneVOne -> back to PublicSurvivor.
    let next = s.cfg.next_mode_profile_id();
    assert_eq!(next, ModeProfileId::OneVOne);
    s.apply_mode_profile(next);
    assert!(s.cfg.timer.enabled && s.cfg.map.enabled && !s.cfg.chase_timer.enabled && !s.cfg.tp_enabled);
    assert_eq!(s.cfg.next_mode_profile_id(), ModeProfileId::PublicSurvivor);
}

#[test]
fn endgame_multi_button_ocr_priority_queue_lobby_bloodweb_and_early_tab_perks() {
    // 1. Multi-word endgame/lobby OCR lines must match cleanly while sentences stay rejected.
    for hit in [
        "SPECTATE   CONTINUE",
        "НАБЛЮДАТЬ ПРОДОЛЖИТЬ",
        "ГОТОВО",
        "ОТМЕНИТЬ",
        "BLOODWEB",
        "КРОВАВАЯ ПАУТИНА",
        "НАЙТИ МАТЧ",
        "FIND MATCH",
    ] {
        assert!(is_endgame_ocr(&[hit.into()]), "expected endgame/lobby match for {hit:?}");
    }
    for miss in [
        "Continue repairing the generator",
        "Ready to rescue survivor",
        "MacMillan Estate",
        "LEAVE MATCH",
        "ПОКИНУТЬ МАТЧ",
        "[ESC] LEAVE MATCH",
    ] {
        assert!(!is_endgame_ocr(&[miss.into()]), "must not false-match {miss:?}");
    }

    // 2. Priority OCR worker must execute Endgame ahead of queued Map probes (no starvation!).
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
    let mut cfg = Config::default();
    cfg.map.enabled = true;
    cfg.map_auto_hide_endgame = true;
    cfg.map_hidden = false;
    cfg.tp_enabled = true;
    let mut rt = SharedRuntime::new(cfg, root, MapCatalog::load(root), None);
    rt.loaded_map = Some(LoadedMapImage {
        file_path: "maps/Hens333/MacMillan/Coal Tower.webp".into(),
        md5: None,
        creator: "Hens333".into(),
        title: "Coal Tower".into(),
        picture: image::RgbaImage::new(8, 8).into(),
    });
    let img = image::open(root.join("tests/fixtures/teammate-perks/pair02.png")).unwrap().to_rgba8();
    let mut bgra = img.into_raw();
    for p in bgra.chunks_exact_mut(4) { p.swap(0, 2); }
    let frame_a = Frame::from_bgra(1920, 1080, bgra);
    rt.tp.update_hud_portraits(&frame_a, 100, [false; 4]);
    assert!(rt.tp.try_read_tab_scoreboard(&frame_a, 100));
    let shared = Arc::new(RwLock::new(rt));

    let (block_tx, block_rx) = std::sync::mpsc::channel::<()>();
    let (order_tx, order_rx) = std::sync::mpsc::channel::<u32>();
    let ocr_tx = spawn_ocr_worker_with(shared.clone(), egui::Context::default(), move |_, _| {
        move |f: &Frame, _| {
            if f.width == 10 {
                let _ = order_tx.send(10);
                let _ = block_rx.recv();
                Vec::new()
            } else if f.width == 11 {
                let _ = order_tx.send(11);
                vec!["НАБЛЮДАТЬ ПРОДОЛЖИТЬ".into()]
            } else {
                let _ = order_tx.send(f.width);
                Vec::new()
            }
        }
    });
    let mut force = false;
    let epoch = { let s = shared.read_or_recover(); (s.match_state.epoch, s.vision_revision) };
    // Job 1 (width 10) blocks worker while we enqueue Map (width 12) BEFORE Endgame (width 11).
    assert!(queue_map_ocr(&ocr_tx, Frame::from_bgra(10, 10, vec![0; 400]), 0, 0, epoch, &mut force).unwrap());
    assert_eq!(order_rx.recv_timeout(Duration::from_secs(2)).unwrap(), 10);
    assert!(queue_map_ocr(&ocr_tx, Frame::from_bgra(12, 12, vec![0; 576]), 0, 0, epoch, &mut force).unwrap());
    queue_endgame_sample(&ocr_tx, Frame::from_bgra(11, 11, vec![0; 484]), 0, epoch);
    block_tx.send(()).unwrap();
    // Endgame (width 11) MUST run ahead of queued Map (width 12)!
    assert_eq!(order_rx.recv_timeout(Duration::from_secs(2)).unwrap(), 11);
    assert_eq!(order_rx.recv_timeout(Duration::from_secs(2)).unwrap(), 12);
    {
        let s = shared.read_or_recover();
        assert!(s.cfg.map_hidden, "Endgame OCR must hide map even when Map probes were queued ahead of it");
        assert!(!s.tp.has_match_perks(), "Endgame OCR must clear teammate perks");
    }

    // 3. Lobby Bloodweb cleanup clears lingering map & perks immediately!
    {
        let mut s = shared.write_or_recover();
        s.cfg.map_hidden = false;
        s.tp.update_hud_portraits(&frame_a, 100, [false; 4]);
        assert!(s.tp.try_read_tab_scoreboard(&frame_a, 100));
        assert!(s.cleanup_for_lobby_or_endgame(Instant::now(), "Обнаружено лобби (Кровавая паутина)"));
        assert!(s.cfg.map_hidden && !s.tp.has_match_perks());
    }

    // 4. `confirm_new_map_intro` preserves perks read AFTER the intro timestamp!
    {
        let mut s = shared.write_or_recover();
        let t_intro = Instant::now();
        s.tp.update_hud_portraits(&frame_a, 100, [false; 4]);
        assert!(s.tp.try_read_tab_scoreboard(&frame_a, 100));
        s.match_state.tp_last_tab_at = Some(t_intro + Duration::from_millis(500));
        s.confirm_new_map_intro(t_intro);
        assert!(
            s.tp.has_match_perks(),
            "perks read AFTER new match intro must NOT be wiped by delayed map intro OCR!"
        );
    }
}

#[test]
fn lobby_cleanup_clears_all_overlays_and_marks_confirmed_lobby() {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
    let mut s = SharedRuntime::new(Config::default(), root, MapCatalog::load(root), None);
    s.cfg.map.enabled = true;
    s.cfg.map_auto_hide_endgame = true;
    s.cfg.map_hidden = false;
    s.cfg.ds.enabled = true;
    s.cfg.ds_always_show_slots = true;
    s.cfg.chase_timer.enabled = true;
    s.cfg.timer.enabled = true;
    s.cfg.timer_auto_mode = true;
    s.loaded_map = Some(LoadedMapImage {
        file_path: "ormond.png".into(),
        creator: "Hens333".into(),
        title: "Mount Ormond Resort".into(),
        md5: None,
        picture: image::RgbaImage::new(16, 16).into(),
    });
    let now = Instant::now();
    s.note_hud_visibility(true, now);
    assert!(!s.match_state.is_confirmed_lobby());
    assert!(s.timer.auto_arm_if_ready(now));
    s.ds.trigger_manual(0);
    assert!(s.ds.has_visible_state());
    assert!(s.chase_timer.on_chase_started());
    assert!(s.chase_timer.on_chase_ended_after(crate::memes::ChaseResult {
        total_sec: 22.5,
        breakdown: None,
    }));

    // Lobby/endgame cleanup must clear DS, 1v1 auto-round, map, and set confirmed_lobby = true
    assert!(s.cleanup_for_lobby_or_endgame(now + Duration::from_secs(5), "Матч завершён (HUD скрыт)"));
    assert!(s.match_state.is_confirmed_lobby());
    assert!(!s.is_lobby_ocr_clear_for_1v1());
    assert!(s.cfg.map_hidden && s.cfg.map_auto_hidden);
    assert!(!s.ds.has_visible_state());
    assert_eq!(s.timer.state, OneVOneState::Idle);
    assert!(s.match_state.pablo_clear_due_at.is_some());
}

#[test]
fn lobby_ocr_clear_gate_blocks_1v1_until_verified_and_clears_on_lobby_button() {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
    let mut cfg = Config::default();
    cfg.timer.enabled = true;
    cfg.timer_auto_mode = true;
    let s = SharedRuntime::new(cfg, root, MapCatalog::load(root), None);
    // Frame 0 in DBD (before bottom-right Lobby OCR has confirmed non-lobby): MUST NOT be clear!
    assert!(!s.is_lobby_ocr_clear_for_1v1());
    let shared = Arc::new(RwLock::new(s));

    let (done_tx, done_rx) = std::sync::mpsc::channel::<u32>();
    let ocr_tx = spawn_ocr_worker_with(shared.clone(), egui::Context::default(), move |_, _| {
        move |f: &Frame, _| {
            let out = match f.width {
                10 => vec!["PLAY +100%".into()],
                11 => vec!["ИГРАТЬ".into()],
                12 => vec!["40".into()], // in-match perk cooldown digit — NOT a lobby button!
                _ => Vec::new(),
            };
            let _ = done_tx.send(f.width);
            out
        }
    });

    // 1. Killer Lobby with incentive badge ("PLAY +100%"): sets confirmed_lobby, cancels Armed, NOT clear!
    {
        let mut s = shared.write_or_recover();
        s.timer.arm();
        assert_eq!(s.timer.state, OneVOneState::Armed);
    }
    let epoch0 = { let s = shared.read_or_recover(); (s.match_state.epoch, s.vision_revision) };
    queue_endgame_sample(&ocr_tx, Frame::from_bgra(10, 10, vec![0; 400]), 0, epoch0);
    assert_eq!(done_rx.recv_timeout(Duration::from_secs(2)).unwrap(), 10);
    std::thread::sleep(Duration::from_millis(20));
    let epoch_after_lobby1 = {
        let s = shared.read_or_recover();
        assert!(s.match_state.is_confirmed_lobby());
        assert!(!s.is_lobby_ocr_clear_for_1v1());
        assert_eq!(s.timer.state, OneVOneState::Idle, "Lobby PLAY button must disarm 1v1");
        assert_ne!(s.match_state.epoch, epoch0.0);
        (s.match_state.epoch, s.vision_revision)
    };

    // 2. Repeated idle Lobby tick ("ИГРАТЬ") must NOT spam match_epoch once already confirmed_lobby!
    queue_endgame_sample(&ocr_tx, Frame::from_bgra(11, 11, vec![0; 484]), 0, epoch_after_lobby1);
    assert_eq!(done_rx.recv_timeout(Duration::from_secs(2)).unwrap(), 11);
    std::thread::sleep(Duration::from_millis(20));
    {
        let s = shared.read_or_recover();
        assert!(s.match_state.is_confirmed_lobby());
        assert!(!s.is_lobby_ocr_clear_for_1v1());
        assert_eq!(s.match_state.epoch, epoch_after_lobby1.0, "idle Lobby ticks must not spam advance_match");
    }

    // 2b. Negative OCR while still in confirmed Lobby (e.g. Bloodweb/Store) MUST NOT clear gate!
    queue_endgame_sample(&ocr_tx, Frame::from_bgra(12, 12, vec![0; 576]), 0, epoch_after_lobby1);
    assert_eq!(done_rx.recv_timeout(Duration::from_secs(2)).unwrap(), 12);
    std::thread::sleep(Duration::from_millis(20));
    {
        let mut s = shared.write_or_recover();
        assert!(!s.is_lobby_ocr_clear_for_1v1(), "negative OCR in confirmed Lobby must NOT allow 1v1");
        // Match HUD loads -> exits Lobby into InMatch!
        s.note_hud_visibility(true, Instant::now());
    }

    // 3. In-match bottom-right frame (perk cooldown "40", no lobby words): verifies clear for 1v1!
    queue_endgame_sample(&ocr_tx, Frame::from_bgra(12, 12, vec![0; 576]), 0, epoch_after_lobby1);
    assert_eq!(done_rx.recv_timeout(Duration::from_secs(2)).unwrap(), 12);
    std::thread::sleep(Duration::from_millis(20));
    {
        let mut s = shared.write_or_recover();
        assert!(s.is_lobby_ocr_clear_for_1v1(), "non-lobby bottom-right OCR must allow 1v1");
        s.advance_match();
        assert!(!s.is_lobby_ocr_clear_for_1v1(), "advance_match must invalidate prior match lobby-clear stamp");
    }
}

#[test]
fn match_c_missed_endgame_intro_cleans_up_after_match_b_endgame() {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
    let mut cfg = Config::default();
    cfg.map.enabled = true;
    cfg.map_auto_detect = true;
    cfg.map_auto_hide_endgame = true;
    cfg.ds.enabled = true;
    let mut s = SharedRuntime::new(cfg, root, MapCatalog::load(root), None);
    let t0 = Instant::now();

    // Match A -> clean Endgame OCR into Lobby (sets prev_epoch_map_grace)
    s.note_hud_visibility(true, t0);
    s.ds.trigger_manual(0);
    assert!(s.enter_lobby_and_cleanup(t0 + Duration::from_secs(10), LobbyReason::EndgameOcr, "End A"));
    assert!(s.match_state.is_confirmed_lobby());
    let ep_b = s.match_state.epoch;

    // Match B starts -> HUD visible -> DS active -> Match B endgame is MISSED!
    s.note_hud_visibility(true, t0 + Duration::from_secs(20));
    s.ds.trigger_manual(1);
    s.match_state.map_observed_at = Some(t0 + Duration::from_secs(19));
    s.match_state.map_read_for_match = true;

    // HUD absent for 5s -> Match C intro arrives
    s.note_hud_visibility(false, t0 + Duration::from_secs(90));
    let intro_c = t0 + Duration::from_secs(95);
    assert!(s.is_new_match_intro(intro_c), "Bug 1 regression: Match C intro MUST be detected!");
    s.confirm_new_map_intro(intro_c);
    assert_eq!(s.match_state.epoch, ep_b + 1);
    assert!(!s.ds.has_any_match_state(), "Match B DS must be cleared on Match C intro");
}

#[test]
fn lobby_cleanup_wipes_ds_used_and_portraits_and_profile_switch_disarms_1v1() {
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
    cfg.timer.enabled = true;
    cfg.timer_auto_mode = true;
    cfg.pablo_hex_tracker = true;
    let mut s = SharedRuntime::new(cfg, root, MapCatalog::load(root), None);
    // Populate ONLY spent `ds_used` + cached HUD portraits (no active DS timer, no Tab perks)
    s.ds.mark_ds_used_for_test(2);
    s.tp.update_hud_portraits(&frame, 100, [false; 4]);
    assert!(s.ds.has_any_match_state());
    assert!(s.tp.has_any_match_state());

    assert!(s.enter_lobby_and_cleanup(Instant::now(), LobbyReason::EndgameOcr, "Lobby"));
    assert!(!s.ds.has_any_match_state(), "Bug 5 regression: spent ds_used must clear in Lobby");
    assert!(!s.tp.has_any_match_state(), "Bug 5 regression: cached hud_portraits must clear in Lobby");

    // Profile switch disabling 1v1 + Hex must disarm OneVOneState::Armed AND bump hex_revision
    s.cfg.timer.enabled = true;
    s.cfg.pablo_hex_tracker = true;
    s.timer.arm();
    assert_eq!(s.timer.state, OneVOneState::Armed);
    let prev_hex_rev = s.hex_revision;
    s.cfg.timer.enabled = false;
    s.cfg.pablo_hex_tracker = false;
    s.sync_runtime_after_profile_change(false, true, false, true);
    assert_eq!(s.timer.state, OneVOneState::Idle, "Bug 8 regression: profile switch must disarm Armed 1v1");
    assert_ne!(s.hex_revision, prev_hex_rev, "Bug 8 regression: profile switch must bump hex_revision");
}

#[test]
fn manual_ocr_rearms_on_generation_change_and_auto_map_jobs_coalesce() {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
    let mut cfg = Config::default();
    cfg.map.enabled = true;
    cfg.map_auto_detect = true;
    let s = SharedRuntime::new(cfg, root, MapCatalog::load(root), None);
    let gen0 = s.map_requests.generation;
    let epoch0 = (s.match_state.epoch, s.vision_revision);
    let shared = Arc::new(RwLock::new(s));

    let (seen_tx, seen_rx) = std::sync::mpsc::channel::<u32>();
    let (block_tx, block_rx) = std::sync::mpsc::channel::<()>();
    let ocr_tx = spawn_ocr_worker_with(shared.clone(), egui::Context::default(), move |_, _| {
        move |f: &Frame, _| {
            let _ = seen_tx.send(f.width);
            if f.width == 10 {
                let _ = block_rx.recv();
            }
            Vec::new()
        }
    });

    // 1. Block worker on manual Ctrl+F8 (width 10); bump map_requests.generation while OCR runs -> must re-arm force_ocr_now!
    let mut manual = true;
    assert!(queue_map_ocr(&ocr_tx, Frame::from_bgra(10, 10, vec![0; 400]), 0, gen0, epoch0, &mut manual).unwrap());
    assert_eq!(seen_rx.recv_timeout(Duration::from_secs(2)).unwrap(), 10);
    // Queue 3 automatic Map probes (widths 11, 12, 13) while worker is blocked -> must coalesce to width 13 only!
    let mut auto = false;
    assert!(queue_map_ocr(&ocr_tx, Frame::from_bgra(11, 11, vec![0; 484]), 0, gen0, epoch0, &mut auto).unwrap());
    assert!(queue_map_ocr(&ocr_tx, Frame::from_bgra(12, 12, vec![0; 576]), 0, gen0, epoch0, &mut auto).unwrap());
    assert!(queue_map_ocr(&ocr_tx, Frame::from_bgra(13, 13, vec![0; 676]), 0, gen0, epoch0, &mut auto).unwrap());
    shared.write_or_recover().map_requests.begin();
    block_tx.send(()).unwrap();

    assert_eq!(
        seen_rx.recv_timeout(Duration::from_secs(2)).unwrap(),
        13,
        "Bug 8 regression: queued automatic Map probes must coalesce to freshest frame (13)!"
    );
    std::thread::sleep(Duration::from_millis(30));
    assert!(
        shared.read_or_recover().force_ocr_now,
        "Bug 8 regression: manual Ctrl+F8 must re-arm force_ocr_now when generation changes mid-OCR!"
    );
}

#[test]
fn toggle_pablo_manual_resets_chase_detector_when_stopping_active_chase() {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
    let mut s = SharedRuntime::new(Config::default(), root, MapCatalog::load(root), None);
    s.chase_timer.on_chase_started();
    s.chase_detector.in_chase = true;
    assert!(s.chase_timer.running && s.chase_detector.in_chase);
    s.toggle_pablo_manual();
    assert!(!s.chase_timer.running);
    assert!(
        !s.chase_detector.in_chase,
        "manual Pablo stop must reset ChaseDetector so it cannot later record a duplicate auto-stop"
    );

    // Stopping a real 3.5s accidental automatic chase sitting 8s into horn-loss grace must use
    // ChaseDetector's measured 3.5s horn-evidence duration (and reject it), NOT 11.5s wall-clock elapsed time!
    let now = Instant::now();
    let t0 = now - Duration::from_millis(11_500);
    let horns = ["left", "right"].map(|side| {
        let png = image::open(root.join(format!("assets/ui/hud/chase_horn_{side}.png")))
            .unwrap()
            .to_luma8();
        let data = png.pixels().flat_map(|p| [112 + p[0] / 2; 4]).collect();
        Frame::from_bgra(png.width(), png.height(), data)
    });
    let with_horns = |shift: usize| {
        let mut frame = Frame::from_bgra(1920, 1080, vec![110; 1920 * 1080 * 4]);
        let stride = frame.width as usize * 4;
        for (patch, (px, py)) in [(&horns[0], (69 - shift, 448usize)), (&horns[1], (158 + shift, 448usize))] {
            let bgra = frame.bgra_mut();
            for (dy, row) in patch.rows().enumerate() {
                let start = (py + dy) * stride + px * 4;
                bgra[start..start + row.len()].copy_from_slice(row);
            }
        }
        frame
    };
    let _ = s.chase_detector.update_with_health(&with_horns(0), 100, true, crate::ds_tracker::SurvivorHudStatus::Other, t0);
    let _ = s.chase_detector.update_with_health(&with_horns(4), 100, true, crate::ds_tracker::SurvivorHudStatus::Other, t0 + Duration::from_millis(80));
    let (ev, _) = s.chase_detector.update_with_health(&with_horns(0), 100, true, crate::ds_tracker::SurvivorHudStatus::Other, t0 + Duration::from_millis(160));
    assert_eq!(ev, crate::memes::ChaseEvent::Started);
    assert!(s.chase_timer.on_chase_started_at(s.chase_detector.chase_started_at.unwrap()));
    // Last horn evidence at +3.5s, then 8s of horn-loss grace (wall-clock elapsed = 11.5s):
    let _ = s.chase_detector.update_with_health(&with_horns(4), 100, true, crate::ds_tracker::SurvivorHudStatus::Other, t0 + Duration::from_millis(3_500));
    s.toggle_pablo_manual();
    assert!(!s.chase_timer.running);
    assert!(!s.chase_detector.in_chase);
    assert!(
        s.chase_timer.history.is_empty(),
        "manual Stop of a 3.5s accidental auto-chase must use 3.5s measured duration and reject it"
    );

    // Quiet Graphite backdrop cache must invalidate when a rejected false chase resets last_result
    // while prior history remains (switching from compact/latest readout to `prev 0:44` subline).
    s.cfg.ui_theme = crate::config::UiTheme::QuietGraphite;
    s.cfg.pablo_dim_idle = true;
    s.cfg.chase_timer.enabled = true;
    let mut caches = OverlayRenderCaches::default();
    assert!(s.chase_timer.on_chase_started());
    assert!(s.chase_timer.on_chase_ended_after(crate::memes::ChaseResult {
        total_sec: 44.0,
        breakdown: None,
    }));
    let before = crate::ui::overlays::pablo_overlay_update(&s, &mut caches, None);
    let before_h = before.pixmap.as_ref().unwrap().height();
    assert_eq!(
        before_h, 64,
        "single accepted chase without breakdown uses compact Quiet Graphite pill, got {before_h}"
    );
    // Now reject a 3.5s false chase WITHOUT rendering the intermediate running state:
    assert!(s.chase_timer.on_chase_started());
    assert!(s.chase_timer.on_chase_ended_after(crate::memes::ChaseResult {
        total_sec: 3.5,
        breakdown: None,
    }));
    let after = crate::ui::overlays::pablo_overlay_update(&s, &mut caches, None);
    let after_h = after.pixmap.as_ref().unwrap().height();
    assert!(
        after_h >= 84 && after_h > before_h,
        "Quiet Graphite backdrop cache must invalidate and render subline (`пред. 0:44`) after rejected chase, got {after_h}"
    );

    // Astra #13: Switching profiles from Pablo auto-on to Pablo enabled + auto-off must finalize
    // the active automatic chase instead of leaving it running indefinitely!
    s.chase_timer.clear_history();
    s.cfg.chase_timer.enabled = true;
    s.cfg.pablo_auto_timer = true;
    assert!(s.chase_timer.on_chase_started_at(Instant::now() - Duration::from_secs(3)));
    assert!(s.chase_timer.is_automatic());
    s.cfg.pablo_auto_timer = false;
    s.sync_runtime_after_profile_change(true, false, false, false);
    assert!(
        !s.chase_timer.running && !s.chase_detector.in_chase,
        "profile switch disabling pablo_auto_timer while Pablo stays enabled must finalize the active automatic chase"
    );
    assert!(
        s.chase_timer.history.is_empty(),
        "3s finalized auto-chase without contact must be rejected on profile switch"
    );
}

#[test]
fn auto_chase_start_blocked_in_unknown_lobby_and_endgame_ocr_vetoed_under_strong_4v1() {
    let t0 = Instant::now();
    // 1. Fresh app startup in Party Lobby (`MatchPhase::Unknown`, never saw in-match HUD yet):
    //    `should_block_auto_chase_start` MUST block fresh chases so campfire / winter event VFX
    //    cannot flash bogus 0:00-0:01 chases into SWF Party!
    let mut ms = MatchState::new(None);
    assert!(
        crate::ui::engine::should_block_auto_chase_start(false, false, &ms, t0),
        "MatchPhase::Unknown without live HUD must block automatic chase start"
    );
    assert!(
        crate::ui::engine::should_block_auto_chase_start(true, true, &ms, t0),
        "menu/lobby bar must always block automatic chase start"
    );

    // 2. Confirmed InMatch with live HUD -> allowed!
    ms.observe_hud(Some(HudObservation::strong_4v1()), false, t0 + Duration::from_secs(1));
    assert!(
        !crate::ui::engine::should_block_auto_chase_start(
            false,
            true,
            &ms,
            t0 + Duration::from_secs(2)
        ),
        "live InMatch HUD must allow automatic chase start"
    );
    // Brief <850ms HUD flicker while InMatch -> still allowed; >=850ms HudAbsent -> blocked!
    ms.observe_hud(None, false, t0 + Duration::from_secs(3));
    assert!(
        !crate::ui::engine::should_block_auto_chase_start(
            false,
            false,
            &ms,
            t0 + Duration::from_millis(3400)
        )
    );
    assert!(
        crate::ui::engine::should_block_auto_chase_start(
            false,
            false,
            &ms,
            t0 + Duration::from_millis(4000)
        ),
        "sustained >=850ms HUD absence must block fresh automatic chase starts"
    );

    // 3. Confirmed Lobby -> always blocked even if pablo_hud_vis glitches true.
    ms.enter_lobby(t0 + Duration::from_secs(5), LobbyReason::EndgameOcr, false);
    assert!(crate::ui::engine::should_block_auto_chase_start(
        false,
        true,
        &ms,
        t0 + Duration::from_secs(6)
    ));

    // 4. Bug 4 regression: spurious Endgame OCR result arriving while live `StrongFourSurv` HUD is
    //    active MUST be rejected by `ocr_worker` so mid-match map pins & Pablo timer are never wiped!
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
    let mut cfg = Config::default();
    cfg.map.enabled = true;
    cfg.map_auto_hide_endgame = true;
    let mut s = SharedRuntime::new(cfg, root, MapCatalog::load(root), None);
    let now = Instant::now();
    s.match_state.observe_hud(Some(HudObservation::strong_4v1()), false, now);
    let _ = s.map_pins.add_local_pin(
        "me",
        "Professional",
        crate::swf::SwfMapPinKind::Killer,
        0.5,
        0.5,
        15,
        1,
        1,
        "crotus prenn asylum|father campbells chapel",
        "chapel",
        now,
        &["me"],
    );
    assert_eq!(s.map_pins.active_count(now), 1);
    let epoch = s.match_state.epoch;
    let vis = s.vision_revision;
    let shared = Arc::new(RwLock::new(s));
    let (done_tx, done_rx) = std::sync::mpsc::channel();
    let ocr_tx = spawn_ocr_worker_with(shared.clone(), egui::Context::default(), move |_, _| {
        move |_f: &Frame, _lang: i32| {
            let _ = done_tx.send(());
            vec!["CONTINUE".to_string(), "SCOREBOARD".to_string()]
        }
    });
    let dummy = Frame::from_bgra(16, 16, vec![255; 16 * 16 * 4]);
    queue_endgame_sample(&ocr_tx, dummy, 0, (epoch, vis));
    assert!(done_rx.recv_timeout(Duration::from_secs(3)).is_ok());
    // Allow worker to complete its post-OCR state check after returning lines.
    std::thread::sleep(Duration::from_millis(40));
    drop(ocr_tx);
    let sr = shared.read_or_recover();
    assert!(
        !sr.match_state.is_confirmed_lobby(),
        "spurious Endgame OCR during live StrongFourSurv HUD must NEVER transition to Lobby"
    );
    assert_eq!(
        sr.map_pins.active_count(Instant::now()),
        1,
        "spurious Endgame OCR during live StrongFourSurv HUD must NEVER wipe active map pins"
    );
}

#[test]
fn astra_findings_6_7_and_10_lobby_cleanup_pause_clock_and_self_occlusion() {
    use crate::ui::engine::{step_hud_match_observation, step_visual_lobby_bars, HudMatchAction};

    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));

    // 1. Finding #6: Genuine Lobby (BACK/ESC + PLAY/READY) MUST clean up even when
    //    `tab_hides_perks` is still true and `MatchPhase` retained `StrongFourSurv`!
    let mut lobby_streak = 0u8;
    let mut continue_streak = 0u8;
    let (l1, c1) = step_visual_lobby_bars(&mut lobby_streak, &mut continue_streak, true, false, true, false);
    assert!(!l1 && !c1 && lobby_streak == 1);
    let (l2, c2) = step_visual_lobby_bars(&mut lobby_streak, &mut continue_streak, true, false, true, false);
    assert!(l2 && !c2 && lobby_streak == 2);
    assert_eq!(
        step_hud_match_observation(l2, c2, /*tab_hides_perks=*/ true, false, true, false, true),
        HudMatchAction::CleanupVisual { is_lobby: true },
        "positive Lobby PLAY/READY + BACK/ESC must trigger cleanup even when tab_hides_perks is set"
    );

    // Endgame OCR must ALSO run & succeed when `StrongFourSurv` is retained behind
    // `tab_hides_perks` (Finding #6) or `hud_self_occluded` (Finding #10)!
    for (tab_hidden, self_occ) in [(true, false), (false, true)] {
        let mut cfg = Config::default();
        cfg.map.enabled = true;
        cfg.map_auto_hide_endgame = true;
        let mut s = SharedRuntime::new(cfg, root, MapCatalog::load(root), None);
        let now = Instant::now();
        s.match_state.observe_hud(Some(HudObservation::strong_4v1()), false, now);
        s.tab_hides_perks = tab_hidden;
        s.hud_self_occluded = self_occ;
        let _ = s.map_pins.add_local_pin(
            "me",
            "Me",
            crate::swf::SwfMapPinKind::Killer,
            0.5,
            0.5,
            15,
            1,
            1,
            "macmillan estate|coal tower",
            "coal",
            now,
            &["me"],
        );
        let epoch = s.match_state.epoch;
        let vis = s.vision_revision;
        let shared = Arc::new(RwLock::new(s));
        let (done_tx, done_rx) = std::sync::mpsc::channel();
        let ocr_tx = spawn_ocr_worker_with(shared.clone(), egui::Context::default(), move |_, _| {
            move |_f: &Frame, _lang: i32| {
                let _ = done_tx.send(());
                vec!["PLAY".to_string(), "READY".to_string()]
            }
        });
        queue_endgame_sample(&ocr_tx, Frame::from_bgra(16, 16, vec![255; 16 * 16 * 4]), 0, (epoch, vis));
        assert!(done_rx.recv_timeout(Duration::from_secs(3)).is_ok());
        std::thread::sleep(Duration::from_millis(40));
        drop(ocr_tx);
        let sr = shared.read_or_recover();
        assert!(
            sr.match_state.is_confirmed_lobby(),
            "Endgame/Lobby OCR must clear retained StrongFourSurv when tab_hides_perks={tab_hidden}, hud_self_occluded={self_occ}"
        );
        assert_eq!(sr.map_pins.active_count(Instant::now()), 0);
        assert!(!sr.tab_hides_perks && !sr.hud_self_occluded);
    }

    // 2. Finding #7: Returning from Alt+Tab into an already-open pause menu for >= 9s and then
    //    resuming with generic portrait-backed or SingleSurv1v1 HUD must NEVER wipe match state!
    let t0 = Instant::now();
    let mut ms = MatchState::new(None);
    ms.observe_hud(Some(HudObservation::strong_4v1()), false, t0);
    // Sample 1 of visual pause menu (before 2-sample hide threshold) starts HudAbsent.
    let tr1 = ms.observe_hud(None, false, t0 + Duration::from_secs(1));
    assert!(!tr1.sustained_absence_due);
    // Sample 2 confirms pause menu -> PauseForMenu freezes the absence clock!
    assert_eq!(
        step_hud_match_observation(false, false, true, false, true, false, false),
        HudMatchAction::PauseForMenu
    );
    ms.set_menu_absence_paused(true, t0 + Duration::from_millis(1240));
    // Stay in pause menu for 15 seconds (> 9s SUSTAINED_ABSENCE_CLEANUP!).
    let t_resume = t0 + Duration::from_secs(16);
    assert!(
        !ms.hud_absent_for(MatchState::SUSTAINED_ABSENCE_CLEANUP, t_resume),
        "absence clock must stay frozen during confirmed pause menu"
    );
    // Resume gameplay with SingleSurv1v1 (needs 3-frame confirmation) -> MUST NOT fire cleanup!
    let single_surv_obs = HudObservation {
        strong_4v1: false,
        generic_4v1: false,
        generic_4v1_portraits: false,
        killer_1v1: false,
        single_surv_1v1: true,
    };
    let tr_res = ms.observe_hud(Some(single_surv_obs), false, t_resume);
    assert!(
        !tr_res.sustained_absence_due,
        "resuming from a 15s pause with valid single-survivor HUD must never trigger cleanup"
    );
    // Belt-and-suspenders: even an unpaused >=9s HudAbsent NEVER fires sustained-absence cleanup
    // on a frame that contains valid generic portrait-backed gameplay HUD!
    let mut ms2 = MatchState::new(None);
    ms2.observe_hud(Some(HudObservation::strong_4v1()), false, t0);
    ms2.observe_hud(None, false, t0 + Duration::from_secs(1));
    let generic_portrait_obs = HudObservation {
        strong_4v1: false,
        generic_4v1: true,
        generic_4v1_portraits: true,
        killer_1v1: false,
        single_surv_1v1: false,
    };
    let tr_unpaused = ms2.observe_hud(
        Some(generic_portrait_obs),
        false,
        t0 + Duration::from_secs(12),
    );
    assert!(
        !tr_unpaused.sustained_absence_due,
        "sustained-absence cleanup must NEVER fire on a frame containing live gameplay HUD"
    );

    // 3. Finding #10: At 1080p 100% HUD scale, placing large capture-included perk clusters around
    //    x=133 over 3 portraits & short nicknames marks `hud_occluded_inconclusive == true` and
    //    preserves the previous InMatch HUD state without starting a 1.5s blink loop!
    let hud_det = crate::ds_tracker::HudGlyphDetector::load(&root.join("assets"));
    let blank_1080p = Frame::from_bgra(1920, 1080, vec![28u8; 1920 * 1080 * 4]);
    // Large perk clusters placed at x=133 covering portraits (x=128±26) and short names (x=178..245)
    // across 3 survivor slots (y ~ 454, 543, 630).
    let custom_perk_occluders = vec![
        (133, 424, 130, 62),
        (133, 513, 130, 62),
        (133, 600, 130, 62),
    ];
    let (_st, _sc, slot_occ, hud_vis, _strong, _portraits, occluded_inconclusive) =
        hud_det.scan_frame_with_occlusion_masked_ex(
            &blank_1080p,
            100,
            &custom_perk_occluders,
            [false; 4],
        );
    assert!(!hud_vis);
    assert!(
        slot_occ.iter().filter(|&&o| o).count() >= 3,
        "custom perk cluster at x=133 must mark >=3 portrait cores occluded"
    );
    assert!(
        occluded_inconclusive,
        "insufficient HUD evidence caused by >=2 overlay-occluded slots must report hud_occluded_inconclusive"
    );
    assert_eq!(
        step_hud_match_observation(false, false, false, false, false, occluded_inconclusive, true),
        HudMatchAction::PreserveSelfOccluded,
        "self-occluded inconclusive scan must preserve previous InMatch HUD state (preventing 1.5s blink loop)"
    );
    // Independent Lobby bar detection STILL cleans up while self-occluded!
    assert_eq!(
        step_hud_match_observation(true, false, false, false, true, occluded_inconclusive, true),
        HudMatchAction::CleanupVisual { is_lobby: true }
    );
}

#[test]
fn four_surv_match_never_hijacks_pablo_onto_slot3_teammate_while_preserving_1v1_slot3() {
    use crate::ds_tracker::{HudGlyphDetector, SurvivorHudStatus, REF_PORTRAIT_X, REF_PORTRAIT_Y};
    use crate::ui::engine::resolve_pablo_slot;

    let t0 = Instant::now();
    let mut ms = MatchState::new(None);
    assert!(!ms.is_four_surv_match());

    // 1. Confirmed 4v1 match sets `is_four_surv_match() == true` for the entire epoch.
    ms.observe_hud(Some(HudObservation::strong_4v1()), false, t0);
    assert!(ms.is_four_surv_match());
    // Even if 4v1 HUD dips briefly (bright map / snow / gen), `resolve_pablo_slot` MUST stay locked on slot 0
    // and NEVER hijack Teammate #4's chase at slot 3!
    assert_eq!(
        resolve_pablo_slot(
            0,
            false,
            true,
            ms.is_confirmed_lobby(),
            ms.is_four_surv_match(),
            false,
            0,
            [SurvivorHudStatus::Other; 4],
            Some(3),
        ),
        (0, false),
        "4v1 match must never hijack prev_pablo_slot to Teammate #4 (slot 3) on transient HUD dip"
    );
    // Even if Teammate #4 in slot 3 gets downed/hooked while `portrait_slots <= 1`, stay on slot 0 in 4v1!
    assert_eq!(
        resolve_pablo_slot(
            0,
            false,
            false,
            ms.is_confirmed_lobby(),
            ms.is_four_surv_match(),
            true,
            1,
            [
                SurvivorHudStatus::Other,
                SurvivorHudStatus::Other,
                SurvivorHudStatus::Other,
                SurvivorHudStatus::Dying,
            ],
            None,
        ),
        (0, false),
        "4v1 match must not jump to slot 3 when Teammate #4 is downed"
    );

    // 2. Returning to Lobby resets `is_four_surv_match()`, so a subsequent 1v1 Survivor match
    //    anchored at bottom slot 3 works cleanly (including Dying glyph preservation)!
    ms.enter_lobby(t0 + Duration::from_secs(10), LobbyReason::EndgameOcr, true);
    assert!(!ms.is_four_surv_match());
    assert_eq!(
        resolve_pablo_slot(
            0,
            false,
            false,
            false,
            ms.is_four_surv_match(),
            false,
            0,
            [SurvivorHudStatus::Other; 4],
            Some(3),
        ),
        (3, true),
        "genuine 1v1 Survivor match anchored at slot 3 must track slot 3"
    );
    assert_eq!(
        resolve_pablo_slot(
            3,
            true,
            true,
            false,
            ms.is_four_surv_match(),
            true,
            1,
            [
                SurvivorHudStatus::Other,
                SurvivorHudStatus::Other,
                SurvivorHudStatus::Other,
                SurvivorHudStatus::Dying,
            ],
            None,
        ),
        (3, true),
        "1v1 Survivor Down at slot 3 must stay on slot 3"
    );

    // 3. `single_survivor_hud_slot` checks slot 0 before slot 3, so a 4v1 frame with BOTH slot 0
    //    and slot 3 visible ALWAYS resolves to slot 0 (local survivor), never Teammate #4 (slot 3)!
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
    let glyphs = HudGlyphDetector::load(&root.join("assets"));
    let mut frame_4v1 = Frame::from_bgra(460, 1080, vec![35u8; 460 * 1080 * 4]);
    {
        let raw = frame_4v1.bgra_mut();
        for &py_f in &[REF_PORTRAIT_Y[0], REF_PORTRAIT_Y[3]] {
            let py = py_f as i32;
            for dy in -28..=28 {
                for dx in -28..=28 {
                    let r2 = dx * dx + dy * dy;
                    if r2 <= 28 * 28 {
                        let x = (REF_PORTRAIT_X as i32 + dx) as usize;
                        let y = (py + dy) as usize;
                        let off = (y * 460 + x) * 4;
                        let v = if r2 >= 24 * 24 { 28 } else if dx > 0 { 170 } else { 76 };
                        raw[off..off + 3].fill(v);
                    }
                }
            }
            let ny = py + 13;
            for x in (188..258).step_by(3) {
                for dy in -2i32..=2 {
                    let off = ((ny + dy) as usize * 460 + x as usize) * 4;
                    let v = if dy == 0 { 238 } else { 30 };
                    raw[off..off + 3].fill(v);
                }
            }
        }
        for y in (812..844usize).step_by(6) {
            for x in (80..170usize).step_by(3) {
                let off = (y * 460 + x) * 4;
                raw[off..off + 3].fill(215);
            }
        }
    }
    assert_eq!(
        glyphs.single_survivor_hud_slot(&frame_4v1, 100, &[]),
        Some(0),
        "when both slot 0 and slot 3 have portraits, single_survivor_hud_slot must pick slot 0 (local survivor)"
    );

    // 4. A single rejected weak `generic_4v1` frame while STILL in Lobby MUST NOT poison
    //    `is_four_surv_match()` for the upcoming 1v1 Survivor match at slot 3!
    ms.enter_lobby(t0 + Duration::from_secs(20), LobbyReason::EndgameOcr, true);
    assert!(ms.is_confirmed_lobby());
    assert!(!ms.is_four_surv_match());
    ms.observe_hud(
        Some(HudObservation {
            strong_4v1: false,
            generic_4v1: true,
            generic_4v1_portraits: true,
            killer_1v1: false,
            single_surv_1v1: false,
        }),
        false,
        t0 + Duration::from_secs(21),
    );
    assert!(ms.is_confirmed_lobby(), "single weak frame must stay in Lobby");
    assert!(
        !ms.is_four_surv_match(),
        "rejected Lobby noise frame must NOT poison is_four_surv_match() and break 1v1 slot-3 tracking!"
    );

    // 5. Snowy Ormond 1v1: noisy bright snow across empty slots 0..2 can set weak `hud_vis=true`
    //    while `portrait_slots=1`, `is_four_surv_match=false`, and `one_surv_slot_for_1v1=Some(3)`.
    //    `resolve_pablo_slot` MUST still track slot 3 instead of resetting to empty slot 0!
    assert_eq!(
        resolve_pablo_slot(
            0,
            false,
            false,
            false,
            false,
            true,
            1,
            [SurvivorHudStatus::Other; 4],
            Some(3),
        ),
        (3, true),
        "1v1 Ormond frame with weak snow hud_vis=true, portrait_slots=1, and one_surv_slot_for_1v1=Some(3) must track slot 3"
    );
    // Once anchored at slot 3 in 1v1, a 1-frame bright-snow dip (`portrait_slots=0`, `one_surv=None`)
    // OR an isolated snowy `portrait_slots=2` glitch (`one_surv != Some(0)`, `statuses[0] == Other`)
    // MUST stay on `(3, true)` instead of flapping `3 -> 0 -> 3` mid-chase!
    assert_eq!(
        resolve_pablo_slot(
            3,
            true,
            true,
            false,
            false,
            true,
            0,
            [SurvivorHudStatus::Other; 4],
            None,
        ),
        (3, true),
        "established 1v1 slot 3 must survive transient 1-frame snow dip without flapping to slot 0"
    );
    assert_eq!(
        resolve_pablo_slot(
            3,
            true,
            true,
            false,
            false,
            true,
            2,
            [SurvivorHudStatus::Other; 4],
            Some(3),
        ),
        (3, true),
        "established 1v1 slot 3 must survive isolated snowy portrait_slots=2 frame mid-chase"
    );

    // 6. Confirmed 1v1 Survivor match (`SingleSurv1v1`) receiving 1-2 isolated Alt-Tab/snow
    //    `strong_4v1` or `generic_4v1_portraits` glitch frames MUST NOT permanently poison
    //    `is_four_surv_match()`; 3 consecutive genuine 4v1 frames STILL promote cleanly!
    let mut ms_1v1 = MatchState::new(None);
    let solo_obs = HudObservation {
        strong_4v1: false,
        generic_4v1: false,
        generic_4v1_portraits: false,
        killer_1v1: false,
        single_surv_1v1: true,
    };
    ms_1v1.observe_hud(Some(solo_obs), false, t0);
    ms_1v1.observe_hud(Some(solo_obs), false, t0 + Duration::from_millis(250));
    assert!(!ms_1v1.is_four_surv_match());
    // Isolated 1-frame snow glitch (`strong_4v1 = true`), followed by normal 1v1 frame:
    ms_1v1.observe_hud(Some(HudObservation::strong_4v1()), false, t0 + Duration::from_millis(500));
    assert!(
        !ms_1v1.is_four_surv_match(),
        "single isolated strong_4v1 snow glitch during confirmed 1v1 must NOT poison is_four_surv_match()"
    );
    ms_1v1.observe_hud(Some(solo_obs), false, t0 + Duration::from_millis(750));
    // 2 consecutive weak Alt-Tab transition frames also must NOT poison:
    let weak_alt = HudObservation {
        strong_4v1: false,
        generic_4v1: true,
        generic_4v1_portraits: true,
        killer_1v1: false,
        single_surv_1v1: false,
    };
    ms_1v1.observe_hud(Some(weak_alt), false, t0 + Duration::from_millis(1000));
    ms_1v1.observe_hud(Some(weak_alt), false, t0 + Duration::from_millis(1250));
    assert!(
        !ms_1v1.is_four_surv_match(),
        "2 weak Alt-Tab transition frames must NOT poison is_four_surv_match()"
    );
    // 3rd consecutive 4v1 frame confirms genuine 4v1 match cleanly:
    ms_1v1.observe_hud(Some(HudObservation::strong_4v1()), false, t0 + Duration::from_millis(1500));
    assert!(
        ms_1v1.is_four_surv_match(),
        "3 consecutive genuine 4v1 frames must still promote is_four_surv_match()"
    );
}

#[test]
fn astra_audit_slot0_occupancy_1v1_glyph_debounce_and_partial_4v1_recovery() {
    use crate::ds_tracker::{HudGlyphDetector, REF_PORTRAIT_X, REF_PORTRAIT_Y};
    use crate::ui::engine::step_pablo_slot;

    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
    let glyphs = HudGlyphDetector::load(&root.join("assets"));
    let t0 = Instant::now();

    let draw_portrait_and_name = |raw: &mut [u8], w: usize, slot: usize| {
        let py = REF_PORTRAIT_Y[slot] as i32;
        for dy in -28..=28 {
            for dx in -28..=28 {
                let r2 = dx * dx + dy * dy;
                if r2 <= 28 * 28 {
                    let x = (REF_PORTRAIT_X as i32 + dx) as usize;
                    let y = (py + dy) as usize;
                    let off = (y * w + x) * 4;
                    let v = if r2 >= 24 * 24 { 26 } else if dx > 0 { 168 } else { 78 };
                    raw[off..off + 3].fill(v);
                }
            }
        }
        let ny = py + 13;
        for x in (188..258).step_by(3) {
            for dy in -2i32..=2 {
                let off = ((ny + dy) as usize * w + x as usize) * 4;
                let v = if dy == 0 { 242 } else { 28 };
                raw[off..off + 3].fill(v);
            }
        }
    };
    let draw_gen_counter = |raw: &mut [u8], w: usize| {
        for y in (812..844usize).step_by(8) {
            for x in (80..170usize).step_by(3) {
                for dy in -3i32..=3 {
                    let off = ((y as i32 + dy) as usize * w + x) * 4;
                    let v = if dy == 0 { 242 } else { 32 };
                    raw[off..off + 3].fill(v);
                }
            }
        }
    };

    // Bug 1: 3 consecutive frames where ONLY empty slot 1 + real slot 3 look like portraits
    // (slot 0 is empty!) MUST NOT set `multi_surv_4v1` / `strong_4v1`, MUST NOT latch 4v1,
    // and MUST keep Pablo on slot 3!
    let mut slot1_and_3_frame = Frame::from_bgra(460, 1080, vec![35u8; 460 * 1080 * 4]);
    {
        let raw = slot1_and_3_frame.bgra_mut();
        draw_portrait_and_name(raw, 460, 1);
        draw_portrait_and_name(raw, 460, 3);
        draw_gen_counter(raw, 460);
    }
    let scan13 = glyphs.scan_frame_detailed(&slot1_and_3_frame, 100, &[], [false; 4]);
    assert!(
        !scan13.multi_surv_4v1 && !scan13.strong_4v1,
        "Bug 1: slot 1 + slot 3 without slot 0 must NOT report multi_surv_4v1 or strong_4v1: {scan13:?}"
    );
    let solo_mask13 = glyphs.single_survivor_hud_slot_mask(&slot1_and_3_frame, 100, &[]);
    assert_eq!(solo_mask13, 1 << 3, "Bug 1: solo detector must still find real slot 3");
    let mut ms1 = MatchState::new(None);
    let mut slot = 3usize;
    let mut single = true;
    let mut streak = 0u8;
    for i in 0..5u64 {
        let obs = HudObservation {
            strong_4v1: scan13.strong_4v1,
            generic_4v1: scan13.hud_visible,
            generic_4v1_portraits: scan13.multi_surv_4v1,
            killer_1v1: false,
            single_surv_1v1: solo_mask13 != 0,
        };
        ms1.observe_hud(Some(obs), false, t0 + Duration::from_millis(i * 233));
        (slot, single) = step_pablo_slot(
            slot,
            single,
            &mut streak,
            true,
            ms1.is_confirmed_lobby(),
            ms1.is_four_surv_match(),
            scan13.hud_visible,
            scan13.portrait_slots,
            scan13.occupied_mask,
            scan13.statuses,
            solo_mask13,
        );
    }
    assert!(!ms1.is_four_surv_match(), "Bug 1: empty slot 0 + slot 1 + slot 3 must NEVER latch 4v1");
    assert_eq!((slot, single), (3, true), "Bug 1: Pablo must stay on slot 3");

    // Bug 2: Genuine 1v1 match where slot 3 displays Dying, Carried, or Hooked for 4+ full scans
    // MUST keep `InMatch` + `has_strong_match_hud()`, MUST NEVER promote to 4v1, and MUST stay
    // on slot 3 both during the down/carry/hook AND after recovery!
    for glyph_name in ["dying", "carried", "hooked"] {
        let glyph_png = image::open(root.join(format!("assets/ui/killer_hud/{glyph_name}.png")))
            .unwrap()
            .to_luma8();
        let mut f_glyph = Frame::from_bgra(460, 1080, vec![35u8; 460 * 1080 * 4]);
        {
            let raw = f_glyph.bgra_mut();
            let py = REF_PORTRAIT_Y[3] as i32;
            let x0 = REF_PORTRAIT_X as i32 - glyph_png.width() as i32 / 2;
            let y0 = py - glyph_png.height() as i32 / 2;
            for (gx, gy, p) in glyph_png.enumerate_pixels() {
                if p[0] != 0 {
                    let off = ((y0 + gy as i32) as usize * 460 + (x0 + gx as i32) as usize) * 4;
                    raw[off..off + 3].fill(255);
                }
            }
        }
        let sc_g = glyphs.scan_frame_detailed(&f_glyph, 100, &[], [false; 4]);
        assert!(sc_g.hud_visible && sc_g.strong_hud, "Bug 2 ({glyph_name}): slot 3 glyph must keep strong_hud");
        assert!(
            !sc_g.multi_surv_4v1 && !sc_g.strong_4v1,
            "Bug 2 ({glyph_name}): single slot-3 glyph must NEVER set multi_surv_4v1 or strong_4v1: {sc_g:?}"
        );
        let mut ms2 = MatchState::new(None);
        let solo_obs = HudObservation { single_surv_1v1: true, ..Default::default() };
        ms2.observe_hud(Some(solo_obs), false, t0);
        ms2.observe_hud(Some(solo_obs), false, t0 + Duration::from_millis(233));
        let mut s2_slot = 3usize;
        let mut s2_single = true;
        let mut s2_streak = 0u8;
        for step in 1..=5u64 {
            let solo_glyph = sc_g.is_solo_glyph_1v1();
            let obs = HudObservation {
                strong_4v1: sc_g.strong_4v1,
                generic_4v1: sc_g.hud_visible,
                generic_4v1_portraits: sc_g.multi_surv_4v1,
                killer_1v1: false,
                single_surv_1v1: solo_glyph,
            };
            ms2.observe_hud(Some(obs), false, t0 + Duration::from_millis(233 + step * 233));
            assert!(ms2.in_match_hud_visible() && ms2.has_strong_match_hud());
            (s2_slot, s2_single) = step_pablo_slot(
                s2_slot,
                s2_single,
                &mut s2_streak,
                true,
                ms2.is_confirmed_lobby(),
                ms2.is_four_surv_match(),
                sc_g.hud_visible,
                sc_g.portrait_slots,
                sc_g.occupied_mask,
                sc_g.statuses,
                0,
            );
            assert_eq!((s2_slot, s2_single), (3, true), "Bug 2 ({glyph_name}): must stay on slot 3 at step {step}");
        }
        assert!(
            !ms2.is_four_surv_match(),
            "Bug 2 ({glyph_name}): 5 scans of 1v1 slot-3 glyph must NEVER promote match to 4v1"
        );
    }

    // Bug 4: Isolated false slot-0 portrait while real slot 3 remains visible MUST NOT displace
    // established slot 3 (even BEFORE epoch confirms SingleSurv1v1!), while Bug 5: 3 consecutive
    // genuine scans with BOTH slot 0 and slot 3 occupied MUST promote to 4v1 slot 0!
    let mut slot0_and_3_frame = Frame::from_bgra(460, 1080, vec![35u8; 460 * 1080 * 4]);
    {
        let raw = slot0_and_3_frame.bgra_mut();
        draw_portrait_and_name(raw, 460, 0);
        draw_portrait_and_name(raw, 460, 3);
        draw_gen_counter(raw, 460);
    }
    let scan03 = glyphs.scan_frame_detailed(&slot0_and_3_frame, 100, &[], [false; 4]);
    let solo_mask03 = glyphs.single_survivor_hud_slot_mask(&slot0_and_3_frame, 100, &[]);
    assert!(scan03.multi_surv_4v1, "Bug 5: slots 0 & 3 occupied must set multi_surv_4v1");
    assert_eq!(solo_mask03, (1 << 0) | (1 << 3), "Bug 4: solo mask must report BOTH slot 0 and slot 3");

    // Isolated 1-frame glitch right after 1 single frame of slot 3 (BEFORE epoch confirmation!):
    let mut ms4 = MatchState::new(None);
    let mut s4_slot = 3usize;
    let mut s4_single = true;
    let mut s4_streak = 0u8;
    ms4.observe_hud(Some(HudObservation { single_surv_1v1: true, ..Default::default() }), false, t0);
    let obs03 = HudObservation {
        strong_4v1: scan03.strong_4v1,
        generic_4v1: scan03.hud_visible,
        generic_4v1_portraits: scan03.multi_surv_4v1,
        killer_1v1: false,
        single_surv_1v1: solo_mask03 != 0,
    };
    ms4.observe_hud(Some(obs03), false, t0 + Duration::from_millis(233));
    (s4_slot, s4_single) = step_pablo_slot(
        s4_slot,
        s4_single,
        &mut s4_streak,
        true,
        ms4.is_confirmed_lobby(),
        ms4.is_four_surv_match(),
        scan03.hud_visible,
        scan03.portrait_slots,
        scan03.occupied_mask,
        scan03.statuses,
        solo_mask03,
    );
    assert!(!ms4.is_four_surv_match(), "Bug 4: 1 isolated slot-0+3 frame must not latch 4v1 before epoch confirmation");
    assert_eq!((s4_slot, s4_single), (3, true), "Bug 4: 1 isolated slot-0 glitch must NOT displace established slot 3");

    // Now feed 2 more consecutive genuine slot-0+3 scans (total 3 consecutive) -> Bug 5 promotes cleanly!
    for step in 2..=3u64 {
        ms4.observe_hud(Some(obs03), false, t0 + Duration::from_millis(step * 233));
        (s4_slot, s4_single) = step_pablo_slot(
            s4_slot,
            s4_single,
            &mut s4_streak,
            true,
            ms4.is_confirmed_lobby(),
            ms4.is_four_surv_match(),
            scan03.hud_visible,
            scan03.portrait_slots,
            scan03.occupied_mask,
            scan03.statuses,
            solo_mask03,
        );
    }
    assert!(ms4.is_four_surv_match(), "Bug 5: 3 consecutive scans with slots 0 & 3 occupied must latch 4v1");
    assert_eq!((s4_slot, s4_single), (0, false), "Bug 5: confirmed 4v1 must move Pablo cleanly to slot 0");
}

#[test]
fn review_audit_slot12_glyphs_and_slot3_glyph_plus_slot0_flash_not_immediate_strong_4v1() {
    use crate::ds_tracker::{HudGlyphDetector, REF_PORTRAIT_X, REF_PORTRAIT_Y};

    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
    let glyphs = HudGlyphDetector::load(&root.join("assets"));
    let hooked_png = image::open(root.join("assets/ui/killer_hud/hooked.png"))
        .unwrap()
        .to_luma8();

    let stamp_hooked = |raw: &mut [u8], w: usize, slot: usize| {
        let py = REF_PORTRAIT_Y[slot] as i32;
        let x0 = REF_PORTRAIT_X as i32 - hooked_png.width() as i32 / 2;
        let y0 = py - hooked_png.height() as i32 / 2;
        for (gx, gy, p) in hooked_png.enumerate_pixels() {
            if p[0] != 0 {
                let off = ((y0 + gy as i32) as usize * w + (x0 + gx as i32) as usize) * 4;
                raw[off..off + 3].fill(255);
            }
        }
    };
    let draw_portrait_and_name = |raw: &mut [u8], w: usize, slot: usize| {
        let py = REF_PORTRAIT_Y[slot] as i32;
        for dy in -28..=28 {
            for dx in -28..=28 {
                let r2 = dx * dx + dy * dy;
                if r2 <= 28 * 28 {
                    let x = (REF_PORTRAIT_X as i32 + dx) as usize;
                    let y = (py + dy) as usize;
                    let off = (y * w + x) * 4;
                    let v = if r2 >= 24 * 24 { 26 } else if dx > 0 { 168 } else { 78 };
                    raw[off..off + 3].fill(v);
                }
            }
        }
        let ny = py + 13;
        for x in (188..258).step_by(3) {
            for dy in -2i32..=2 {
                let off = ((ny + dy) as usize * w + x as usize) * 4;
                let v = if dy == 0 { 242 } else { 28 };
                raw[off..off + 3].fill(v);
            }
        }
    };

    // Case B1: Two Hooked teammates on slots 1 & 2 (slot 0 obscured) MUST set multi_surv_4v1 & strong_4v1!
    let mut f_hook12 = Frame::from_bgra(460, 1080, vec![35u8; 460 * 1080 * 4]);
    {
        let raw = f_hook12.bgra_mut();
        stamp_hooked(raw, 460, 1);
        stamp_hooked(raw, 460, 2);
    }
    let sc12 = glyphs.scan_frame_detailed(&f_hook12, 100, &[], [false; 4]);
    assert!(
        sc12.multi_surv_4v1 && sc12.strong_4v1 && !sc12.is_solo_glyph_1v1(),
        "2 Hooked glyphs on slots 1 & 2 must be classified as confirmed multi_surv_4v1 & strong_4v1: {sc12:?}"
    );

    // Case B1b: Single Hooked teammate on slot 1 alone (slot 0 snow-obscured) MUST NOT set
    // `is_solo_glyph_1v1()` because 1v1 solo survivor never occupies slot 1 or slot 2!
    let mut f_hook1 = Frame::from_bgra(460, 1080, vec![35u8; 460 * 1080 * 4]);
    stamp_hooked(f_hook1.bgra_mut(), 460, 1);
    let sc1 = glyphs.scan_frame_detailed(&f_hook1, 100, &[], [false; 4]);
    assert!(sc1.strong_hud && !sc1.multi_surv_4v1);
    assert!(
        !sc1.is_solo_glyph_1v1(),
        "single Hooked glyph on slot 1 must NOT be classified as 1v1 solo glyph: {sc1:?}"
    );

    // Case B2: 1v1 slot 3 Hooked + 1 isolated snow portrait+name flash on empty slot 0
    // MUST keep strong_hud & multi_surv_4v1, while strong_4v1 stays FALSE (requiring 3 consecutive scans)!
    let mut f_slot3_hook_slot0_flash = Frame::from_bgra(460, 1080, vec![35u8; 460 * 1080 * 4]);
    {
        let raw = f_slot3_hook_slot0_flash.bgra_mut();
        draw_portrait_and_name(raw, 460, 0);
        stamp_hooked(raw, 460, 3);
    }
    let sc03 = glyphs.scan_frame_detailed(&f_slot3_hook_slot0_flash, 100, &[], [false; 4]);
    assert!(sc03.strong_hud && sc03.multi_surv_4v1, "expected strong_hud & multi_surv_4v1: {sc03:?}");
    assert!(
        !sc03.strong_4v1,
        "1v1 slot-3 glyph + single slot-0 portrait flash (non_glyph_portraits=1) must NOT set 1-frame strong_4v1: {sc03:?}"
    );
}

#[test]
fn pablo_match_history_records_full_match_stats_filters_false_chases_and_persists_across_restarts() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let dir = tempfile::tempdir().unwrap();
    let hist_path = dir.path().join("pablo_history.json");

    let mut cfg = Config::default();
    cfg.chase_timer.enabled = true;
    cfg.map.enabled = true;
    cfg.map_auto_detect = true;
    let mut rt = SharedRuntime::new(cfg, &root, MapCatalog::load(&root), None);
    rt.pablo_history_path = Some(hist_path.clone());
    rt.dbd_running = true;

    let shared = Arc::new(RwLock::new(rt));
    let ocr_tx = spawn_ocr_worker_with(shared.clone(), egui::Context::default(), |_, _| {
        |f: &Frame, _| match f.width {
            16 => vec!["MIDWICH ELEMENTARY SCHOOL".into()],
            11 => vec!["CONTINUE".into()],
            _ => Vec::new(),
        }
    });

    // Detect Match 1 map via OCR.
    let t0 = Instant::now();
    {
        let mut s = shared.write_or_recover();
        s.note_hud_visibility(true, t0);
    }
    let (gen0, ep0, rev0) = {
        let s = shared.read_or_recover();
        (s.map_requests.generation, s.match_state.epoch, s.vision_revision)
    };
    queue_map_ocr(
        &ocr_tx,
        Frame::from_bgra(16, 16, vec![255; 16 * 16 * 4]),
        0,
        gen0,
        (ep0, rev0),
        &mut false,
    )
    .unwrap();
    let deadline = Instant::now() + Duration::from_secs(3);
    loop {
        if shared.read_or_recover().match_state.map_read_for_match {
            break;
        }
        assert!(Instant::now() < deadline, "Midwich OCR did not complete");
        std::thread::sleep(Duration::from_millis(10));
    }

    // Play 4 real chases (>3 live overlay cap!) + 2 false drive-by chases (<5s without hit/down).
    {
        let mut s = shared.write_or_recover();
        let chases = [
            crate::memes::ChaseResult {
                total_sec: 44.0,
                breakdown: Some(crate::memes::ChaseBreakdown::FirstHit {
                    before_sec: 26.0,
                    after_sec: 18.0,
                }),
            },
            crate::memes::ChaseResult { total_sec: 16.0, breakdown: Some(crate::memes::ChaseBreakdown::Down) },
            crate::memes::ChaseResult { total_sec: 60.0, breakdown: None },
            crate::memes::ChaseResult {
                total_sec: 20.0,
                breakdown: Some(crate::memes::ChaseBreakdown::FirstHit {
                    before_sec: 12.0,
                    after_sec: 8.0,
                }),
            },
        ];
        for (i, ch) in chases.into_iter().enumerate() {
            assert!(s.chase_timer.on_chase_started());
            assert!(s.chase_timer.on_chase_ended_after(crate::memes::ChaseResult {
                total_sec: 2.5 + i as f64 * 0.4,
                breakdown: None,
            }));
            assert!(s.chase_timer.on_chase_started());
            assert!(s.chase_timer.on_chase_ended_after(ch));
        }
        assert_eq!(s.chase_timer.history.len(), 3, "overlay history stays capped at 3");
        assert_eq!(s.chase_timer.match_chases().len(), 4, "all 4 real chases kept for match history");
        // HUD fades out before post-match CONTINUE tally screen appears.
        s.note_hud_visibility(false, t0 + Duration::from_secs(180));
    }

    // Trigger endgame OCR -> Match 1 finalized and written to disk!
    queue_endgame_ocr(&ocr_tx, &shared, Frame::from_bgra(11, 11, vec![255; 11 * 11 * 4]), 0);
    let deadline = Instant::now() + Duration::from_secs(3);
    loop {
        if shared.read_or_recover().match_state.is_confirmed_lobby() {
            break;
        }
        assert!(Instant::now() < deadline, "endgame OCR did not complete");
        std::thread::sleep(Duration::from_millis(10));
    }

    {
        let mut s = shared.write_or_recover();
        assert_eq!(s.pablo_history.matches.len(), 1);
        let rec = &s.pablo_history.matches[0];
        assert_eq!(rec.map_display(UiLang::En), Some("Midwich Elementary School"));
        assert_eq!(rec.map_display(UiLang::Ru), Some("Начальная школа Мидвича"));
        assert_eq!(rec.chase_count, 4);
        assert_eq!(rec.total_chase_sec, 140.0);
        assert_eq!(rec.avg_chase_sec, 35.0);
        assert_eq!(rec.longest_chase_sec, 60.0);
        assert_eq!(rec.chases[0].duration_sec, 44.0);
        assert_eq!(rec.chases[0].before_first_hit_sec, Some(26.0));
        assert_eq!(rec.chases[0].after_first_hit_sec, Some(18.0));
        assert!(rec.chases[1].ended_in_down);
        assert_eq!(rec.chases[2].duration_sec, 60.0);
        assert_eq!(rec.chases[3].before_first_hit_sec, Some(12.0));
        assert_eq!(rec.chases[3].after_first_hit_sec, Some(8.0));

        // Live post-match overlay stays visible for the 6s grace; clearing it does NOT duplicate history!
        assert!(s.chase_timer.has_recorded_data());
        let due = s.match_state.pablo_clear_due_at.expect("post-match clear timer armed");
        assert!(s.poll_pablo_post_match_clear(due));
        assert!(!s.chase_timer.has_recorded_data());
        assert_eq!(s.pablo_history.matches.len(), 1);

        // Repeated Lobby cleanup must NOT create a duplicate match.
        assert!(!s.enter_lobby_and_cleanup(Instant::now(), LobbyReason::EndgameOcr, "Lobby"));
        assert_eq!(s.pablo_history.matches.len(), 1);
    }

    // Verify persistence across simulated app restart.
    let reloaded = crate::memes::PabloMatchHistory::load_from(&hist_path);
    assert_eq!(reloaded.matches.len(), 1);
    assert_eq!(reloaded.matches[0].map_display(UiLang::En), Some("Midwich Elementary School"));
    assert_eq!(reloaded.matches[0].chase_count, 4);
    assert_eq!(reloaded.matches[0].total_chase_sec, 140.0);
    assert_eq!(reloaded.matches[0].longest_chase_sec, 60.0);
}

#[test]
fn pablo_match_history_skips_false_only_matches_ignores_stale_startup_map_and_handles_missed_endgame() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let mut cfg = Config::default();
    cfg.chase_timer.enabled = true;
    cfg.map.enabled = false;
    cfg.map_auto_detect = true;
    let mut s = SharedRuntime::new(cfg, &root, MapCatalog::load(&root), None);
    // Simulate a leftover startup-loaded map diagram that was NOT detected in this match.
    s.loaded_map = Some(LoadedMapImage {
        file_path: "maps/Hens333/Silent Hill/Midwich Elementary School.webp".into(),
        md5: None,
        creator: "Hens333".into(),
        title: "Midwich Elementary School".into(),
        picture: image::RgbaImage::new(16, 16).into(),
    });
    s.map_from_startup = true;

    let t0 = Instant::now();
    s.note_hud_visibility(true, t0);
    // Match A: ONLY false short drive-by chases -> must NOT be saved!
    assert!(s.chase_timer.on_chase_started());
    assert!(s.chase_timer.on_chase_ended_after(crate::memes::ChaseResult {
        total_sec: 3.8,
        breakdown: None,
    }));
    assert!(s.enter_lobby_and_cleanup(t0 + Duration::from_secs(5), LobbyReason::EndgameOcr, "End"));
    assert!(s.pablo_history.matches.is_empty(), "match with only false chases must not enter history");

    // Match B: real chases with NO map detected -> saved with map = None (never uses stale startup map!).
    let t1 = t0 + Duration::from_secs(10);
    s.note_hud_visibility(true, t1);
    assert!(s.chase_timer.on_chase_started());
    assert!(s.chase_timer.on_chase_ended_after(crate::memes::ChaseResult {
        total_sec: 22.0,
        breakdown: None,
    }));
    assert!(s.enter_lobby_and_cleanup(t1 + Duration::from_secs(20), LobbyReason::EndgameOcr, "End B"));
    assert_eq!(s.pablo_history.matches.len(), 1);
    assert_eq!(s.pablo_history.matches[0].map_display(UiLang::Ru), None);
    assert_eq!(s.pablo_history.matches[0].map_display(UiLang::En), None);

    // Match C -> missed endgame -> Match D map intro (`confirm_new_map_intro`):
    // Match C must be finalized with Match C's map BEFORE Match D's map is assigned!
    let t2 = t1 + Duration::from_secs(30);
    s.note_hud_visibility(true, t2);
    let midwich = s.map_catalog.match_map_name_from_key("Midwich Elementary School");
    s.set_current_match_map(midwich);
    assert!(s.chase_timer.on_chase_started());
    assert!(s.chase_timer.on_chase_ended_after(crate::memes::ChaseResult {
        total_sec: 35.0,
        breakdown: Some(crate::memes::ChaseBreakdown::FirstHit {
            before_sec: 20.0,
            after_sec: 15.0,
        }),
    }));
    // Missed endgame: HUD hides then Match D intro arrives.
    s.note_hud_visibility(false, t2 + Duration::from_secs(2));
    s.confirm_new_map_intro(t2 + Duration::from_secs(8));
    let coal = s.map_catalog.match_map_name_from_key("Coal Tower");
    s.set_current_match_map(coal);
    assert_eq!(s.pablo_history.matches.len(), 2);
    assert_eq!(s.pablo_history.matches[0].map_display(UiLang::En), Some("Midwich Elementary School"));
    assert_eq!(s.pablo_history.matches[0].total_chase_sec, 35.0);

    // Match D chase + normal end -> newest entry is Coal Tower!
    assert!(s.chase_timer.on_chase_started());
    assert!(s.chase_timer.on_chase_ended_after(crate::memes::ChaseResult {
        total_sec: 48.0,
        breakdown: None,
    }));
    assert!(s.enter_lobby_and_cleanup(t2 + Duration::from_secs(40), LobbyReason::EndgameOcr, "End D"));
    assert_eq!(s.pablo_history.matches.len(), 3);
    assert_eq!(s.pablo_history.matches[0].map_display(UiLang::En), Some("Coal Tower"));
    assert_eq!(s.pablo_history.matches[0].map_display(UiLang::Ru), Some("Угольная Башня"));
    assert_eq!(s.pablo_history.matches[1].map_display(UiLang::En), Some("Midwich Elementary School"));
    assert_eq!(s.pablo_history.matches[2].map_display(UiLang::En), None);
}

#[test]
fn pablo_records_detected_map_name_even_when_map_overlay_is_disabled() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let mut cfg = Config::default();
    cfg.map.enabled = false;
    cfg.map_auto_detect = true;
    cfg.map_detect_on_tab = true;
    cfg.chase_timer.enabled = true;
    let mut rt = SharedRuntime::new(cfg, &root, MapCatalog::load(&root), None);
    rt.dbd_running = true;
    assert!(rt.wants_pablo_map_name_ocr());

    let shared = Arc::new(RwLock::new(rt));
    let ocr_tx = spawn_ocr_worker_with(shared.clone(), egui::Context::default(), |_, _| {
        |_: &Frame, _| vec!["COAL TOWER".into()]
    });
    let (gen0, ep0, rev0) = {
        let s = shared.read_or_recover();
        (s.map_requests.generation, s.match_state.epoch, s.vision_revision)
    };
    queue_map_ocr(
        &ocr_tx,
        Frame::from_bgra(16, 16, vec![255; 16 * 16 * 4]),
        0,
        gen0,
        (ep0, rev0),
        &mut false,
    )
    .unwrap();
    let deadline = Instant::now() + Duration::from_secs(3);
    loop {
        if shared.read_or_recover().current_match_map.is_some() {
            break;
        }
        assert!(Instant::now() < deadline, "silent map OCR for Pablo did not resolve");
        std::thread::sleep(Duration::from_millis(10));
    }

    {
        let mut s = shared.write_or_recover();
        assert!(!s.cfg.map.enabled, "map overlay must remain disabled");
        assert!(s.loaded_map.is_none(), "must not load map diagram when map overlay is disabled");
        assert_eq!(
            s.current_match_map.as_ref().map(|m| m.display(UiLang::En)),
            Some("Coal Tower")
        );
        // Also verify Tab map OCR silently captures map when map overlay is disabled!
        s.advance_match();
        assert!(s.current_match_map.is_none());
    }

    let tab_job = {
        let s = shared.read_or_recover();
        TabJob {
            revision: s.tab_revision(),
            map_generation: Some(s.map_requests.generation),
            map_ocr_lang_mode: 0,
            press_seq: 1,
            since_press_ms: 80,
            ui_scale_pct: 100,
            frame: Frame::from_bgra(16, 16, vec![0; 16 * 16 * 4]),
        }
    };
    assert!(apply_tab_map(
        &shared,
        &tab_job,
        &["SILENT HILL - MIDWICH ELEMENTARY SCHOOL".into()]
    ));
    let s = shared.read_or_recover();
    assert!(!s.cfg.map.enabled);
    assert!(s.loaded_map.is_none());
    assert_eq!(
        s.current_match_map.as_ref().map(|m| m.display(UiLang::Ru)),
        Some("Начальная школа Мидвича")
    );
}

#[test]
fn pablo_tab_renders_match_history_and_details_in_all_themes_and_languages() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    for theme in [UiTheme::QuietGraphite, UiTheme::LiquidGlass, UiTheme::Graphite] {
        for lang in [UiLang::Ru, UiLang::En] {
            let ctx = egui::Context::default();
            configure_theme(&ctx, theme);
            set_lang(&ctx, lang);
            let mut cfg = Config {
                ui_theme: theme,
                ui_lang: lang,
                timer_show_ms: false,
                ..Default::default()
            };
            cfg.chase_timer.enabled = true;
            let mut rt = SharedRuntime::new(cfg, &root, MapCatalog::load(&root), None);
            let map = rt.map_catalog.match_map_name_from_key("Midwich Elementary School");
            let rec_id = rt
                .pablo_history
                .record_match_at(
                    1_770_000_000,
                    map,
                    &[
                        crate::memes::ChaseResult {
                            total_sec: 42.0,
                            breakdown: Some(crate::memes::ChaseBreakdown::FirstHit {
                                before_sec: 24.0,
                                after_sec: 18.0,
                            }),
                        },
                        crate::memes::ChaseResult {
                            total_sec: 18.0,
                            breakdown: Some(crate::memes::ChaseBreakdown::Down),
                        },
                    ],
                )
                .unwrap()
                .id;
            rt.pablo_history.record_match_at(
                1_770_003_600,
                None,
                &[crate::memes::ChaseResult { total_sec: 25.0, breakdown: None }],
            );
            // Expand the Midwich match so we verify both collapsed and expanded detail drawer text!
            ctx.data_mut(|d| {
                d.insert_temp(egui::Id::new("pablo_match_history_expanded_id"), Some(rec_id));
            });

            let mut app = DbdSuiteApp {
                bw_catalog: Arc::new(IconCatalog::load(&root)),
                bw_detector: Arc::new(BloodwebDetector::load(&root)),
                bw_ctrl: Arc::new(Mutex::new(BloodwebController::new())),
                root: root.clone(),
                tab: Tab::Pablo,
                shared: Arc::new(RwLock::new(rt)),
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
                updater: crate::updater::Updater::new(crate::updater::Status::Idle),
                update_startup: None,
                update_prompt_deferred: false,
                update_modal_downloading: false,
                confirm_profile_reset: None,
                tutorial: TutorialState::inactive(),
                ui_scale: crate::ui::app_shell::UiScaleController::default(),
                topbar_tools: TopbarToolsState::default(),
            };
            let mut frame = eframe::Frame::_new_kittest();
            let input = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(960.0, 1400.0),
                )),
                ..Default::default()
            };
            let output = ctx.run(input, |ctx| eframe::App::update(&mut app, ctx, &mut frame));
            let labels: Vec<&str> = output
                .shapes
                .iter()
                .filter_map(|s| match &s.shape {
                    egui::Shape::Text(t) => Some(t.galley.job.text.as_str()),
                    _ => None,
                })
                .collect();

            let expected_section = lang.t("ИСТОРИЯ МАТЧЕЙ", "MATCH HISTORY");
            let expected_map = lang.t("Начальная школа Мидвича", "Midwich Elementary School");
            let expected_unknown = lang.t("Карта не определена", "Map not detected");
            let expected_hit = lang.t("До 1-го хита 0:24 · После 0:18", "Before 1st hit 0:24 · After 0:18");
            let expected_down = lang.t("До падения", "To down");
            for needle in [expected_section, expected_map, expected_unknown, expected_hit, expected_down, "1:00", "0:30", "0:42"] {
                assert!(
                    labels.iter().any(|l| l.contains(needle)),
                    "theme={theme:?} lang={lang:?} missing '{needle}' in Pablo UI: {labels:?}"
                );
            }
        }
    }
}

#[test]
fn pablo_match_history_flushes_unfinalized_match_on_app_exit_and_paginates_beyond_five() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let dir = tempfile::tempdir().unwrap();
    let hist_path = dir.path().join("pablo_history.json");

    let mut cfg = Config {
        ui_theme: UiTheme::QuietGraphite,
        ui_lang: UiLang::Ru,
        ..Default::default()
    };
    cfg.chase_timer.enabled = true;
    let mut rt = SharedRuntime::new(cfg, &root, MapCatalog::load(&root), None);
    rt.pablo_history_path = Some(hist_path.clone());
    // Seed 6 completed matches to test pagination beyond 5.
    for i in 0..6u64 {
        rt.pablo_history.record_match_at(
            1_770_000_000 + i * 600,
            crate::memes::MatchMapName::new(format!("Test Map {}", i + 1), None),
            &[crate::memes::ChaseResult { total_sec: 15.0 + i as f64, breakdown: None }],
        );
    }
    // Also record an unfinalized live match (e.g. player closed app before Endgame OCR ran).
    let map = rt.map_catalog.match_map_name_from_key("Coal Tower");
    rt.set_current_match_map(map);
    assert!(rt.chase_timer.on_chase_started());
    assert!(rt.chase_timer.on_chase_ended_after(crate::memes::ChaseResult {
        total_sec: 33.0,
        breakdown: Some(crate::memes::ChaseBreakdown::FirstHit {
            before_sec: 19.0,
            after_sec: 14.0,
        }),
    }));

    let mut app = DbdSuiteApp {
        bw_catalog: Arc::new(IconCatalog::load(&root)),
        bw_detector: Arc::new(BloodwebDetector::load(&root)),
        bw_ctrl: Arc::new(Mutex::new(BloodwebController::new())),
        root: root.clone(),
        tab: Tab::Pablo,
        shared: Arc::new(RwLock::new(rt)),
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
        updater: crate::updater::Updater::new(crate::updater::Status::Idle),
        update_startup: None,
        update_prompt_deferred: false,
        update_modal_downloading: false,
        confirm_profile_reset: None,
        tutorial: TutorialState::inactive(),
        ui_scale: crate::ui::app_shell::UiScaleController::default(),
        topbar_tools: TopbarToolsState::default(),
    };

    // Render with 6 matches: compact mode shows 5 and offers "Показать все (6)".
    let ctx = egui::Context::default();
    configure_theme(&ctx, UiTheme::QuietGraphite);
    set_lang(&ctx, UiLang::Ru);
    let mut frame = eframe::Frame::_new_kittest();
    let out = ctx.run(
        egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(960.0, 1400.0))),
            ..Default::default()
        },
        |ctx| eframe::App::update(&mut app, ctx, &mut frame),
    );
    let labels: Vec<&str> = out
        .shapes
        .iter()
        .filter_map(|s| match &s.shape {
            egui::Shape::Text(t) => Some(t.galley.job.text.as_str()),
            _ => None,
        })
        .collect();
    assert!(labels.iter().any(|l| l.contains("Показать все (6)")));
    assert!(labels.iter().any(|l| l.contains("Test Map 6")));
    assert!(!labels.iter().any(|l| l.contains("Test Map 1")), "oldest 6th match hidden in compact 5-row mode");

    // Simulate app exit -> unfinalized Coal Tower match MUST be finalized and persisted to disk!
    eframe::App::on_exit(&mut app, None);
    let reloaded = crate::memes::PabloMatchHistory::load_from(&hist_path);
    assert_eq!(reloaded.matches.len(), 7);
    assert_eq!(reloaded.matches[0].map_display(UiLang::En), Some("Coal Tower"));
    assert_eq!(reloaded.matches[0].total_chase_sec, 33.0);
    assert_eq!(reloaded.matches[0].chases[0].before_first_hit_sec, Some(19.0));
    assert_eq!(reloaded.matches[0].chases[0].after_first_hit_sec, Some(14.0));
}

#[test]
fn pablo_catalog_resolves_canonical_bilingual_names_for_floor_variants_and_creator_aliases() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let catalog = MapCatalog::load(&root);

    let cases = [
        (
            "maps/KaiserAleex/Gideon Meat Plant/The Game 1 (Upper Floor).png",
            "The Game",
            "Игра",
        ),
        (
            "maps/KaiserAleex/Silent Hill/Midwich (Upper Floor).png",
            "Midwich Elementary School",
            "Начальная школа Мидвича",
        ),
        (
            "maps/SamoelColt/Silent Hill/Midwich  Elementary  School (Lower Floor).jpg",
            "Midwich Elementary School",
            "Начальная школа Мидвича",
        ),
        (
            "maps/KaiserAleex/Raccoon City/Raccoon City East (Lower Floor).png",
            "Raccoon City Police Station East Wing",
            "Восточное крыло полицейского участка Раккун-Сити",
        ),
    ];
    for (file_path, expected_en, expected_ru) in cases {
        let entry = catalog
            .by_file_path(file_path)
            .unwrap_or_else(|| panic!("missing catalog entry {file_path}"));
        let resolved = catalog
            .match_map_name_from_entry(entry)
            .unwrap_or_else(|| panic!("failed to resolve {file_path}"));
        assert_eq!(resolved.display(UiLang::En), expected_en, "EN mismatch for {file_path}");
        assert_eq!(resolved.display(UiLang::Ru), expected_ru, "RU mismatch for {file_path}");
    }

    // Raw floor-variant key (e.g. from SWF wire) must also resolve to canonical EN + RU!
    let from_key = catalog
        .match_map_name_from_key("Midwich (Upper Floor)")
        .expect("floor-variant key should resolve");
    assert_eq!(from_key.display(UiLang::En), "Midwich Elementary School");
    assert_eq!(from_key.display(UiLang::Ru), "Начальная школа Мидвича");
}

#[test]
fn pablo_silent_map_ocr_updates_match_2_map_after_missed_endgame_when_match_1_had_zero_chases() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let mut cfg = Config::default();
    cfg.map.enabled = false;
    cfg.map_auto_detect = true;
    cfg.chase_timer.enabled = true;
    let mut rt = SharedRuntime::new(cfg, &root, MapCatalog::load(&root), None);
    rt.dbd_running = true;

    let shared = Arc::new(RwLock::new(rt));
    let ocr_tx = spawn_ocr_worker_with(shared.clone(), egui::Context::default(), |_, _| {
        |f: &Frame, _| match f.width {
            16 => vec!["MIDWICH ELEMENTARY SCHOOL".into()],
            20 => vec!["COAL TOWER".into()],
            _ => Vec::new(),
        }
    });

    // Match 1 on Midwich (0 chases).
    let t0 = Instant::now();
    shared.write_or_recover().note_hud_visibility(true, t0);
    let (gen1, ep1, rev1) = {
        let s = shared.read_or_recover();
        (s.map_requests.generation, s.match_state.epoch, s.vision_revision)
    };
    queue_map_ocr(
        &ocr_tx,
        Frame::from_bgra(16, 16, vec![255; 16 * 16 * 4]),
        0,
        gen1,
        (ep1, rev1),
        &mut false,
    )
    .unwrap();
    let deadline = Instant::now() + Duration::from_secs(3);
    loop {
        if shared.read_or_recover().current_match_map.is_some() {
            break;
        }
        assert!(Instant::now() < deadline, "Match 1 silent map OCR timed out");
        std::thread::sleep(Duration::from_millis(10));
    }

    // Missed endgame: HUD hides for 5s (no Endgame OCR, <9s sustained absence), Match 1 had 0 chases!
    {
        let mut s = shared.write_or_recover();
        s.note_hud_visibility(false, t0 + Duration::from_secs(2));
        // Backdate absent_since and map_observed_at so `Frame::from_bgra` (captured at Instant::now())
        // is >= 3s after HUD disappeared, representing Match 2's intro banner!
        let old = Instant::now() - Duration::from_secs(5);
        s.match_state.phase = crate::match_state::MatchPhase::HudAbsent {
            absent_since: old,
            last_hud_entered_at: old - Duration::from_secs(60),
        };
        s.match_state.map_observed_at = Some(old - Duration::from_secs(55));
    }

    // Match 2 Map Intro OCR arrives for Coal Tower!
    let (gen2, ep2, rev2) = {
        let s = shared.read_or_recover();
        (s.map_requests.generation, s.match_state.epoch, s.vision_revision)
    };
    queue_map_ocr(
        &ocr_tx,
        Frame::from_bgra(20, 20, vec![255; 20 * 20 * 4]),
        0,
        gen2,
        (ep2, rev2),
        &mut false,
    )
    .unwrap();
    let deadline = Instant::now() + Duration::from_secs(3);
    loop {
        if shared
            .read_or_recover()
            .current_match_map
            .as_ref()
            .is_some_and(|m| m.display(UiLang::En) == "Coal Tower")
        {
            break;
        }
        assert!(
            Instant::now() < deadline,
            "Match 2 Coal Tower silent OCR was dropped! current_match_map={:?}",
            shared.read_or_recover().current_match_map
        );
        std::thread::sleep(Duration::from_millis(10));
    }
}

#[test]
fn pablo_swf_economy_mode_finalizes_match_1_on_missed_endgame_resolves_floors_and_ignores_lobby_picks() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let mut cfg = Config::default();
    cfg.map.enabled = false;
    cfg.chase_timer.enabled = true;
    cfg.swf_sync_map = true;
    cfg.swf_sync_pins = false;
    cfg.swf_economy_mode = true;
    let mut rt = SharedRuntime::new(cfg, &root, MapCatalog::load(&root), None);
    rt.dbd_running = true;
    let _qrx = rt.swf.attach_test_connected_queue(16);
    let shared = Arc::new(RwLock::new(rt));
    let ctx = egui::Context::default();
    let mut tracker = crate::ui::engine::SwfSyncTracker::default();
    tracker.tick(&shared, &ctx);

    // 1. In Confirmed Lobby, a teammate's manual non-intro map click must NOT poison current_match_map!
    {
        let mut s = shared.write_or_recover();
        let _ = s.enter_lobby_and_cleanup(Instant::now(), LobbyReason::EndgameOcr, "Lobby");
        assert!(s.match_state.is_confirmed_lobby());
        s.swf.push_test_inbound(crate::swf::SwfInboundEvent::Map {
            from_nick: "Mate".into(),
            data: crate::swf::SwfMapWire {
                name_en: "Badham Preschool".into(),
                name_ru: String::new(),
                realm: "Springwood".into(),
                file_path: String::new(),
                unavailable_name: None,
                sent_ms: 1_000,
                from_intro: false,
                match_gen: 1,
            },
            from_snapshot: false,
        });
    }
    tracker.tick(&shared, &ctx);
    assert!(
        shared.read_or_recover().current_match_map.is_none(),
        "manual Lobby map click from teammate must NOT set current_match_map"
    );

    // 2. Match 1 starts via SWF floor-variant Map Intro -> resolves canonical EN + RU!
    {
        let s = shared.read_or_recover();
        s.swf.push_test_inbound(crate::swf::SwfInboundEvent::Map {
            from_nick: "Mate".into(),
            data: crate::swf::SwfMapWire {
                name_en: "Midwich (Upper Floor)".into(),
                name_ru: "Начальная школа Мидвича".into(),
                realm: "Silent Hill".into(),
                file_path: "maps/KaiserAleex/Silent Hill/Midwich (Upper Floor).png".into(),
                unavailable_name: None,
                sent_ms: 2_000,
                from_intro: true,
                match_gen: 2,
            },
            from_snapshot: false,
        });
    }
    tracker.tick(&shared, &ctx);
    {
        let mut s = shared.write_or_recover();
        assert_eq!(
            s.current_match_map.as_ref().map(|m| m.display(UiLang::En)),
            Some("Midwich Elementary School")
        );
        assert_eq!(
            s.current_match_map.as_ref().map(|m| m.display(UiLang::Ru)),
            Some("Начальная школа Мидвича")
        );
        // Play a 30s chase in Match 1, then simulate missed endgame (HUD absent >= 7s).
        let old = Instant::now() - Duration::from_secs(60);
        s.note_hud_visibility(true, old);
        assert!(s.chase_timer.on_chase_started());
        assert!(s.chase_timer.on_chase_ended_after(crate::memes::ChaseResult {
            total_sec: 30.0,
            breakdown: None,
        }));
        s.match_state.phase = crate::match_state::MatchPhase::HudAbsent {
            absent_since: Instant::now() - Duration::from_secs(7),
            last_hud_entered_at: old,
        };
        // Match 2 starts via SWF Map Intro for Coal Tower!
        s.swf.push_test_inbound(crate::swf::SwfInboundEvent::Map {
            from_nick: "Mate".into(),
            data: crate::swf::SwfMapWire {
                name_en: "Coal Tower".into(),
                name_ru: "Угольная Башня".into(),
                realm: "The MacMillan Estate".into(),
                file_path: String::new(),
                unavailable_name: None,
                sent_ms: 3_000,
                from_intro: true,
                match_gen: 3,
            },
            from_snapshot: false,
        });
    }
    tracker.tick(&shared, &ctx);
    {
        let s = shared.read_or_recover();
        assert_eq!(
            s.pablo_history.matches.len(),
            1,
            "Match 1 must be finalized before Match 2 map is applied"
        );
        assert_eq!(
            s.pablo_history.matches[0].map_display(UiLang::En),
            Some("Midwich Elementary School")
        );
        assert_eq!(s.pablo_history.matches[0].total_chase_sec, 30.0);
        assert_eq!(
            s.current_match_map.as_ref().map(|m| m.display(UiLang::En)),
            Some("Coal Tower"),
            "Match 2 map must be captured without bleeding Match 1's map"
        );
        assert!(!s.chase_timer.has_unfinalized_match_chases());
    }
}

#[test]
fn pablo_manual_chase_in_lobby_does_not_pollute_history_while_active_in_match_manual_chase_finalizes() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let mut cfg = Config::default();
    cfg.chase_timer.enabled = true;
    cfg.pablo_auto_timer = false;
    let mut s = SharedRuntime::new(cfg, &root, MapCatalog::load(&root), None);
    let t0 = Instant::now();
    let _ = s.enter_lobby_and_cleanup(t0, LobbyReason::EndgameOcr, "Lobby");
    assert!(s.match_state.is_confirmed_lobby());

    // 1. Manual Start/Stop preview in Confirmed Lobby updates live readout, NOT match_chases or history!
    s.toggle_pablo_manual();
    assert!(s.chase_timer.running);
    s.chase_timer.set_test_started_ago(Duration::from_secs(3));
    s.toggle_pablo_manual();
    assert!(!s.chase_timer.running);
    assert_eq!(s.chase_timer.history.len(), 1, "live preview still works in Lobby");
    assert!(
        !s.chase_timer.has_unfinalized_match_chases(),
        "Lobby manual test run must NOT enter match_chases"
    );
    assert!(!s.finalize_current_pablo_match());
    assert!(s.pablo_history.matches.is_empty());

    // 2. Active manual chase started DURING a match must be stopped and saved when match ends!
    let t1 = t0 + Duration::from_secs(10);
    s.note_hud_visibility(true, t1);
    let coal = s.map_catalog.match_map_name_from_key("Coal Tower");
    s.set_current_match_map(coal);
    s.toggle_pablo_manual();
    assert!(s.chase_timer.running);
    s.chase_timer.set_test_started_ago(Duration::from_secs(24));
    // Match ends while manual timer is STILL running!
    assert!(s.enter_lobby_and_cleanup(t1 + Duration::from_secs(30), LobbyReason::EndgameOcr, "End"));
    assert!(
        !s.chase_timer.running,
        "match end must stop an active manual chase so it does not keep ticking into Match 2"
    );
    assert_eq!(s.pablo_history.matches.len(), 1);
    assert_eq!(s.pablo_history.matches[0].map_display(UiLang::En), Some("Coal Tower"));
    assert!(s.pablo_history.matches[0].total_chase_sec >= 23.9);
}

#[test]
fn pablo_bug1_and_bug6_manual_pablo_monitors_endgame_and_lobby_exit_and_promotes_running_chase() {
    use crate::ui::engine::{compute_hud_watch_plan, want_endgame_cleanup_for};

    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let mut cfg = Config::default();
    cfg.chase_timer.enabled = true;
    cfg.pablo_auto_timer = false;
    cfg.map.enabled = false;
    cfg.map_auto_detect = false;
    cfg.tp_enabled = false;
    cfg.ds.enabled = false;
    cfg.pablo_hex_tracker = false;
    cfg.timer.enabled = false;
    let mut s = SharedRuntime::new(cfg, &root, MapCatalog::load(&root), None);
    s.dbd_running = true;

    // 1. Bug 1: Running manual chase (first chase, no prior recorded data, auto detector OFF)
    //    MUST activate endgame cleanup and endgame OCR once HUD fades!
    let t0 = Instant::now();
    s.note_hud_visibility(true, t0);
    s.toggle_pablo_manual();
    assert!(s.chase_timer.running && s.chase_timer.records_for_match());
    assert!(!s.chase_timer.has_recorded_data());
    assert!(!s.chase_timer.has_unfinalized_match_chases());
    assert!(!s.chase_detector.in_chase);
    assert!(want_endgame_cleanup_for(&s, false));

    let plan_in_match = compute_hud_watch_plan(&s, true, false, false, t0);
    assert!(plan_in_match.want_endgame_cleanup);
    assert!(plan_in_match.end_watch);
    assert!(!plan_in_match.chase_detect_on, "manual Pablo must NOT enable 60ms auto chase ticks");

    // HUD disappears for Post-Match Tally -> Endgame OCR MUST activate!
    s.note_hud_visibility(false, t0 + Duration::from_secs(20));
    let plan_end = compute_hud_watch_plan(&s, true, false, false, t0 + Duration::from_secs(21));
    assert!(plan_end.end_ocr_now, "running manual chase must trigger endgame OCR when HUD disappears");

    s.chase_timer.set_test_started_ago(Duration::from_secs(18));
    assert!(s.enter_lobby_and_cleanup(t0 + Duration::from_secs(22), LobbyReason::EndgameOcr, "End"));
    assert!(!s.chase_timer.running);
    assert_eq!(s.pablo_history.matches.len(), 1);
    assert!(s.pablo_history.matches[0].total_chase_sec >= 17.9);

    // Clear post-match live readout so Lobby has zero residual artifacts.
    let due = s.match_state.pablo_clear_due_at.unwrap();
    assert!(s.poll_pablo_post_match_clear(due));
    assert!(s.match_state.is_confirmed_lobby());

    // 2. Bug 6: In confirmed Lobby with ONLY manual Pablo enabled, lightweight FullHud watching
    //    MUST stay active (`end_watch == true`) without 60ms auto ticks or idle Endgame OCR spam!
    let plan_lobby = compute_hud_watch_plan(&s, true, false, false, t0 + Duration::from_secs(40));
    assert!(plan_lobby.end_watch, "manual Pablo must keep lightweight FullHud transition watch active in Lobby");
    assert!(!plan_lobby.chase_detect_on, "manual Pablo must NOT enable PabloOnly fast polling");
    assert!(!plan_lobby.want_endgame_cleanup, "clean Lobby must NOT spam WinRT Endgame OCR");
    assert!(!plan_lobby.end_ocr_now);

    // A manual preview that finishes while still in Lobby MUST NOT be recorded or promoted!
    s.toggle_pablo_manual();
    s.chase_timer.set_test_started_ago(Duration::from_secs(3));
    s.toggle_pablo_manual();
    assert!(!s.chase_timer.has_unfinalized_match_chases());

    // Starting a manual chase while `dbd_running == true` right before Lobby->InMatch settles
    // starts with `records_for_match == false`, then gets promoted when live Match 2 HUD arrives!
    s.toggle_pablo_manual();
    assert!(s.chase_timer.running);
    assert!(!s.chase_timer.records_for_match(), "still in Lobby before HUD confirms");
    s.note_hud_visibility(true, t0 + Duration::from_secs(50));
    assert!(
        s.chase_timer.records_for_match(),
        "still-running manual chase started with dbd_running must promote on live InMatch HUD"
    );
    s.chase_timer.set_test_started_ago(Duration::from_secs(16));
    s.toggle_pablo_manual();
    assert_eq!(s.chase_timer.match_chases().len(), 1);
    assert!(s.enter_lobby_and_cleanup(t0 + Duration::from_secs(70), LobbyReason::EndgameOcr, "End 2"));
    assert_eq!(s.pablo_history.matches.len(), 2);
    assert!(s.pablo_history.matches[0].total_chase_sec >= 15.9);
}

#[test]
fn pablo_bug2_live_clear_button_preserves_ongoing_match_chases() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let mut cfg = Config::default();
    cfg.chase_timer.enabled = true;
    cfg.ui_lang = UiLang::Ru;
    let mut s = SharedRuntime::new(cfg, &root, MapCatalog::load(&root), None);
    s.dbd_running = true;
    s.note_hud_visibility(true, Instant::now());
    let map = s.map_catalog.match_map_name_from_key("Midwich Elementary School");
    s.set_current_match_map(map);

    for dur in [15.0, 22.0, 31.0, 40.0] {
        assert!(s.chase_timer.on_chase_started());
        assert!(s.chase_timer.on_chase_ended_after(crate::memes::ChaseResult {
            total_sec: dur,
            breakdown: None,
        }));
    }
    assert_eq!(s.chase_timer.history.len(), 3);
    assert_eq!(s.chase_timer.match_chases().len(), 4);

    // Render `pablo_controls` and locate the "Очистить" button rect, then click it!
    let ctx = egui::Context::default();
    configure_theme(&ctx, UiTheme::QuietGraphite);
    set_lang(&ctx, UiLang::Ru);
    let mut clear_center = None;
    let _ = ctx.run(
        egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(500.0, 120.0))),
            ..Default::default()
        },
        |ctx| {
            egui::CentralPanel::default().show(ctx, |ui| {
                ui.horizontal(|ui| {
                    let _ = crate::ui::pages::pablo_controls(ui, &mut s, UiLang::Ru);
                });
            });
        },
    );
    let out1 = ctx.run(
        egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(500.0, 120.0))),
            ..Default::default()
        },
        |ctx| {
            egui::CentralPanel::default().show(ctx, |ui| {
                ui.horizontal(|ui| {
                    let _ = crate::ui::pages::pablo_controls(ui, &mut s, UiLang::Ru);
                });
            });
        },
    );
    for sh in &out1.shapes {
        if let egui::Shape::Text(t) = &sh.shape {
            if t.galley.job.text == "Очистить" {
                clear_center = Some(sh.shape.visual_bounding_rect().center());
            }
        }
    }
    let pos = clear_center.expect("Clear button must render in pablo_controls");
    // Press + release on "Очистить"
    for pressed in [true, false] {
        let _ = ctx.run(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(500.0, 120.0))),
                events: vec![
                    egui::Event::PointerMoved(pos),
                    egui::Event::PointerButton {
                        pos,
                        button: egui::PointerButton::Primary,
                        pressed,
                        modifiers: egui::Modifiers::NONE,
                    },
                ],
                ..Default::default()
            },
            |ctx| {
                egui::CentralPanel::default().show(ctx, |ui| {
                    ui.horizontal(|ui| {
                        let _ = crate::ui::pages::pablo_controls(ui, &mut s, UiLang::Ru);
                    });
                });
            },
        );
    }

    assert!(s.chase_timer.history.is_empty(), "live readout must be cleared by Clear button");
    assert!(
        !s.chase_timer.has_recorded_data(),
        "live display data must be cleared by Clear button"
    );
    assert_eq!(
        s.chase_timer.match_chases().len(),
        4,
        "pressing Clear next to live timer MUST NOT wipe ongoing match_chases!"
    );
    assert!(s.enter_lobby_and_cleanup(Instant::now(), LobbyReason::EndgameOcr, "End"));
    assert_eq!(s.pablo_history.matches.len(), 1);
    assert_eq!(s.pablo_history.matches[0].chase_count, 4);
    assert_eq!(s.pablo_history.matches[0].total_chase_sec, 108.0);
}

#[test]
fn pablo_bug3_early_tab_and_swf_map_after_missed_endgame_finalize_match_1_before_match_2() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));

    // --- Part A: Early Tab map detection while Match 2 HUD is already visible ---
    {
        let mut cfg = Config::default();
        cfg.chase_timer.enabled = true;
        cfg.map.enabled = false;
        cfg.map_detect_on_tab = true;
        let mut rt = SharedRuntime::new(cfg, &root, MapCatalog::load(&root), None);
        rt.dbd_running = true;

        let now = Instant::now();
        let m1_start = now - Duration::from_secs(90);
        let gap_start = now - Duration::from_secs(12);
        let m2_hud_at = now - Duration::from_secs(2);
        rt.note_hud_visibility(true, m1_start);
        let midwich = rt.map_catalog.match_map_name_from_key("Midwich Elementary School");
        rt.set_current_match_map(midwich);
        rt.match_state.map_observed_at = Some(m1_start + Duration::from_secs(2));
        assert!(rt.chase_timer.on_chase_started_at(m1_start + Duration::from_secs(20)));
        assert!(rt.chase_timer.on_chase_ended_after(crate::memes::ChaseResult {
            total_sec: 30.0,
            breakdown: None,
        }));
        // Missed endgame: HUD absent for 10s, then Match 2 HUD is ALREADY visible!
        rt.note_hud_visibility(false, gap_start);
        rt.note_hud_visibility(true, m2_hud_at);
        assert!(rt.match_state.in_match_hud_visible());
        assert!(rt.is_new_match_intro(now));

        let shared = Arc::new(RwLock::new(rt));
        let tab_job = {
            let s = shared.read_or_recover();
            TabJob {
                revision: s.tab_revision(),
                map_generation: Some(s.map_requests.generation),
                map_ocr_lang_mode: 0,
                press_seq: 1,
                since_press_ms: 80,
                ui_scale_pct: 100,
                frame: Frame::from_bgra(16, 16, vec![0; 16 * 16 * 4]),
            }
        };
        assert!(apply_tab_map(
            &shared,
            &tab_job,
            &["THE MACMILLAN ESTATE - COAL TOWER".into()]
        ));
        let s = shared.read_or_recover();
        assert_eq!(s.pablo_history.matches.len(), 1, "Match 1 must finalize before Match 2 Tab map applies");
        assert_eq!(s.pablo_history.matches[0].map_display(UiLang::En), Some("Midwich Elementary School"));
        assert_eq!(s.pablo_history.matches[0].total_chase_sec, 30.0);
        assert_eq!(
            s.current_match_map.as_ref().map(|m| m.display(UiLang::En)),
            Some("Coal Tower")
        );
        assert!(!s.chase_timer.has_unfinalized_match_chases());
        assert!(!s.match_state.map_read_for_match, "Pablo-only Tab must not set map_read_for_match");
    }

    // --- Part A2: Negative case — same-map Tab after mid-match Alt+Tab MUST NOT split Match 1 ---
    {
        let mut cfg = Config::default();
        cfg.chase_timer.enabled = true;
        cfg.map.enabled = false;
        cfg.map_detect_on_tab = true;
        let mut rt = SharedRuntime::new(cfg, &root, MapCatalog::load(&root), None);
        rt.dbd_running = true;
        let now = Instant::now();
        let m1_start = now - Duration::from_secs(40);
        rt.note_hud_visibility(true, m1_start);
        let midwich = rt.map_catalog.match_map_name_from_key("Midwich Elementary School");
        rt.set_current_match_map(midwich);
        rt.match_state.map_observed_at = Some(m1_start + Duration::from_secs(2));
        assert!(rt.chase_timer.on_chase_started_at(m1_start + Duration::from_secs(10)));
        assert!(rt.chase_timer.on_chase_ended_after(crate::memes::ChaseResult {
            total_sec: 20.0,
            breakdown: None,
        }));
        rt.match_state.on_focus_change(false, now - Duration::from_secs(10));
        rt.match_state.on_focus_change(true, now - Duration::from_secs(2));
        assert!(rt.is_new_match_intro(now));

        let shared = Arc::new(RwLock::new(rt));
        let tab_job = {
            let s = shared.read_or_recover();
            TabJob {
                revision: s.tab_revision(),
                map_generation: Some(s.map_requests.generation),
                map_ocr_lang_mode: 0,
                press_seq: 1,
                since_press_ms: 80,
                ui_scale_pct: 100,
                frame: Frame::from_bgra(16, 16, vec![0; 16 * 16 * 4]),
            }
        };
        assert!(apply_tab_map(
            &shared,
            &tab_job,
            &["SILENT HILL - MIDWICH ELEMENTARY SCHOOL".into()]
        ));
        let s = shared.read_or_recover();
        assert!(s.pablo_history.matches.is_empty(), "same-map Tab after mid-match Alt+Tab must NOT split Match 1");
        assert_eq!(s.chase_timer.match_chases().len(), 1);
    }

    // --- Part B: Early SWF `from_intro: true` while Match 2 HUD is ALREADY visible ---
    for map_enabled in [true, false] {
        let mut cfg = Config::default();
        cfg.map.enabled = map_enabled;
        cfg.chase_timer.enabled = true;
        cfg.swf_sync_map = true;
        cfg.swf_sync_pins = false;
        let mut rt = SharedRuntime::new(cfg, &root, MapCatalog::load(&root), None);
        rt.dbd_running = true;
        let _qrx = rt.swf.attach_test_connected_queue(16);
        let shared = Arc::new(RwLock::new(rt));
        let ctx = egui::Context::default();
        let mut tracker = crate::ui::engine::SwfSyncTracker::default();
        tracker.tick(&shared, &ctx);

        {
            let mut s = shared.write_or_recover();
            let now = Instant::now();
            let m1_start = now - Duration::from_secs(90);
            s.note_hud_visibility(true, m1_start);
            let midwich = s.map_catalog.match_map_name_from_key("Midwich Elementary School");
            s.set_current_match_map(midwich);
            s.match_state.map_observed_at = Some(m1_start + Duration::from_secs(2));
            if map_enabled {
                s.match_state.map_read_for_match = true;
            }
            assert!(s.chase_timer.on_chase_started_at(m1_start + Duration::from_secs(20)));
            assert!(s.chase_timer.on_chase_ended_after(crate::memes::ChaseResult {
                total_sec: 30.0,
                breakdown: None,
            }));
            // Missed endgame during HUD absence, user already sees Match 2 HUD!
            s.note_hud_visibility(false, now - Duration::from_secs(10));
            s.note_hud_visibility(true, now - Duration::from_secs(2));
            assert!(s.match_state.in_match_hud_visible());
            assert!(s.is_new_match_intro(now));

            s.swf.push_test_inbound(crate::swf::SwfInboundEvent::Map {
                from_nick: "Mate".into(),
                data: crate::swf::SwfMapWire {
                    name_en: "Coal Tower".into(),
                    name_ru: "Угольная Башня".into(),
                    realm: "The MacMillan Estate".into(),
                    file_path: String::new(),
                    unavailable_name: None,
                    sent_ms: 5_000,
                    from_intro: true,
                    match_gen: 2,
                },
                from_snapshot: false,
            });
        }
        tracker.tick(&shared, &ctx);
        let s = shared.read_or_recover();
        assert_eq!(
            s.pablo_history.matches.len(),
            1,
            "map_enabled={map_enabled}: Match 1 must finalize before SWF Match 2 intro even with live Match 2 HUD"
        );
        assert_eq!(s.pablo_history.matches[0].map_display(UiLang::En), Some("Midwich Elementary School"));
        assert_eq!(s.pablo_history.matches[0].total_chase_sec, 30.0);
        assert_eq!(
            s.current_match_map.as_ref().map(|m| m.display(UiLang::En)),
            Some("Coal Tower")
        );
        assert!(!s.chase_timer.has_unfinalized_match_chases());
        assert_eq!(
            s.match_state.map_read_for_match, map_enabled,
            "Pablo-only SWF must not set map_read_for_match"
        );
    }
}

#[test]
fn pablo_bug5_offline_manual_previews_never_create_phantom_matches() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let dir = tempfile::tempdir().unwrap();
    let hist_path = dir.path().join("pablo_history.json");

    let mut cfg = Config::default();
    cfg.chase_timer.enabled = true;
    cfg.pablo_auto_timer = false;
    let mut rt = SharedRuntime::new(cfg, &root, MapCatalog::load(&root), None);
    rt.pablo_history_path = Some(hist_path.clone());
    assert!(!rt.dbd_running);
    assert!(matches!(rt.match_state.phase, crate::match_state::MatchPhase::Unknown));

    // 1. Offline Start -> 4s -> Stop preview updates live readout only, NOT match_chases.
    rt.toggle_pablo_manual();
    assert!(rt.chase_timer.running);
    assert!(!rt.chase_timer.records_for_match());
    rt.chase_timer.set_test_started_ago(Duration::from_secs(4));
    rt.toggle_pablo_manual();
    assert!(!rt.chase_timer.running);
    assert_eq!(rt.chase_timer.history.len(), 1);
    assert!(!rt.chase_timer.has_unfinalized_match_chases());

    // 2. Offline Start left running until app exit -> on_exit must NOT persist a phantom match!
    rt.toggle_pablo_manual();
    rt.chase_timer.set_test_started_ago(Duration::from_secs(5));
    // Even if DBD HUD later appears while `!dbd_running` timer is running, it must not promote!
    rt.on_live_match_hud_confirmed(Instant::now());
    assert!(!rt.chase_timer.records_for_match());

    let mut app = DbdSuiteApp {
        bw_catalog: Arc::new(IconCatalog::load(&root)),
        bw_detector: Arc::new(BloodwebDetector::load(&root)),
        bw_ctrl: Arc::new(Mutex::new(BloodwebController::new())),
        root: root.clone(),
        tab: Tab::Pablo,
        shared: Arc::new(RwLock::new(rt)),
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
        updater: crate::updater::Updater::new(crate::updater::Status::Idle),
        update_startup: None,
        update_prompt_deferred: false,
        update_modal_downloading: false,
        confirm_profile_reset: None,
        tutorial: TutorialState::inactive(),
        ui_scale: crate::ui::app_shell::UiScaleController::default(),
        topbar_tools: TopbarToolsState::default(),
    };
    eframe::App::on_exit(&mut app, None);
    assert!(app.shared.read_or_recover().pablo_history.matches.is_empty());
    assert!(crate::memes::PabloMatchHistory::load_from(&hist_path).matches.is_empty());
}

#[test]
fn pablo_bug7_and_bug11_delayed_intro_partitions_match_b_chases_and_preserves_match_timestamps() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let mut cfg = Config::default();
    cfg.chase_timer.enabled = true;
    let mut s = SharedRuntime::new(cfg, &root, MapCatalog::load(&root), None);
    s.dbd_running = true;

    let now = Instant::now();
    let t_match_a_start = now - Duration::from_secs(120);
    let t_gap_start = now - Duration::from_secs(20);
    let t_match_b_hud = now - Duration::from_secs(10);
    let match_a_unix = 1_700_000_000_u64; // e.g. previous night

    // Match A on Midwich: starts at `match_a_unix`, plays a 25s chase before gap.
    s.note_hud_visibility(true, t_match_a_start);
    s.current_match_started_unix = Some(match_a_unix);
    let midwich = s.map_catalog.match_map_name_from_key("Midwich Elementary School");
    s.set_current_match_map(midwich);
    s.match_state.map_observed_at = Some(t_match_a_start + Duration::from_secs(2));
    assert!(s.chase_timer.on_chase_started_at(t_match_a_start + Duration::from_secs(30)));
    assert!(s.chase_timer.on_chase_ended_after(crate::memes::ChaseResult {
        total_sec: 25.0,
        breakdown: None,
    }));

    // Missed endgame: HUD absent >= 3s, then Match B HUD is already visible (`match_b_floor = t_gap_start + 3s`).
    s.note_hud_visibility(false, t_gap_start);
    s.note_hud_visibility(true, t_match_b_hud);
    assert!(s.match_state.in_match_hud_visible());

    // Early Match B chase #1 completes BEFORE delayed intro OCR finishes!
    let t_b_chase1 = t_match_b_hud + Duration::from_secs(2);
    assert!(s.chase_timer.on_chase_started_at(t_b_chase1));
    assert!(s.chase_timer.on_chase_ended_after(crate::memes::ChaseResult {
        total_sec: 14.0,
        breakdown: Some(crate::memes::ChaseBreakdown::Down),
    }));
    // Early Match B chase #2 is STILL RUNNING when delayed intro OCR finishes!
    let t_b_chase2 = t_match_b_hud + Duration::from_secs(6);
    assert!(s.chase_timer.on_chase_started_at(t_b_chase2));
    assert!(s.chase_timer.running);

    // Delayed Match B intro OCR completes!
    s.confirm_new_map_intro(now);
    let coal = s.map_catalog.match_map_name_from_key("Coal Tower");
    s.set_current_match_map(coal);

    // Match A MUST contain ONLY Match A's 25s chase, Midwich, and Match A's timestamp (`match_a_unix`)!
    assert_eq!(s.pablo_history.matches.len(), 1);
    assert_eq!(s.pablo_history.matches[0].map_display(UiLang::En), Some("Midwich Elementary School"));
    assert_eq!(s.pablo_history.matches[0].chase_count, 1);
    assert_eq!(s.pablo_history.matches[0].total_chase_sec, 25.0);
    assert_eq!(
        s.pablo_history.matches[0].played_at_unix_sec,
        match_a_unix,
        "delayed finalization must preserve Match A's start timestamp, not SystemTime::now()"
    );

    // Match B MUST preserve BOTH completed early chase #1 AND still-running chase #2, plus its own timestamp!
    assert!(s.chase_timer.running, "active Match B chase must NOT be stopped by delayed intro OCR");
    assert_eq!(s.chase_timer.match_chases().len(), 1);
    assert_eq!(s.chase_timer.match_chases()[0].total_sec, 14.0);
    assert_eq!(s.chase_timer.history.len(), 1, "live overlay must drop Match A chase and keep Match B chase #1");
    assert_eq!(s.chase_timer.history[0].total_sec, 14.0);
    let match_b_unix = s.current_match_started_unix.expect("Match B must have its own start timestamp");
    assert!(
        match_b_unix > match_a_unix + 1000,
        "Match B timestamp ({match_b_unix}) must NOT inherit Match A's old timestamp ({match_a_unix})"
    );

    // Match B chase #2 ends, then Match B ends later -> Match B saves with BOTH chases & Match B timestamp!
    assert!(s.chase_timer.on_chase_ended_after(crate::memes::ChaseResult {
        total_sec: 26.0,
        breakdown: None,
    }));
    assert!(s.enter_lobby_and_cleanup(now + Duration::from_secs(30), LobbyReason::EndgameOcr, "End B"));
    assert_eq!(s.pablo_history.matches.len(), 2);
    assert_eq!(s.pablo_history.matches[0].map_display(UiLang::En), Some("Coal Tower"));
    assert_eq!(s.pablo_history.matches[0].chase_count, 2);
    assert_eq!(s.pablo_history.matches[0].total_chase_sec, 40.0);
    assert_eq!(s.pablo_history.matches[0].played_at_unix_sec, match_b_unix);
}

#[test]
fn pablo_bug8_swf_manual_map_selections_and_snapshots_do_not_overwrite_confirmed_match_map() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    for map_enabled in [true, false] {
        let mut cfg = Config::default();
        cfg.map.enabled = map_enabled;
        cfg.chase_timer.enabled = true;
        cfg.swf_sync_map = true;
        cfg.swf_sync_pins = false;
        let mut rt = SharedRuntime::new(cfg, &root, MapCatalog::load(&root), None);
        rt.dbd_running = true;
        let _qrx = rt.swf.attach_test_connected_queue(16);
        let shared = Arc::new(RwLock::new(rt));
        let ctx = egui::Context::default();
        let mut tracker = crate::ui::engine::SwfSyncTracker::default();
        tracker.tick(&shared, &ctx);

        {
            let mut s = shared.write_or_recover();
            s.note_hud_visibility(true, Instant::now());
            let midwich = s.map_catalog.match_map_name_from_key("Midwich Elementary School");
            assert!(s.set_current_match_map_with_source(midwich, MatchMapSource::Confirmed));
            assert!(s.chase_timer.on_chase_started());
            assert!(s.chase_timer.on_chase_ended_after(crate::memes::ChaseResult {
                total_sec: 32.0,
                breakdown: None,
            }));
            // Teammate returns to Lobby and manually clicks Coal Tower (`from_intro: false`),
            // and a snapshot with Badham arrives (`from_snapshot: true`).
            s.swf.push_test_inbound(crate::swf::SwfInboundEvent::Map {
                from_nick: "MateLobby".into(),
                data: crate::swf::SwfMapWire {
                    name_en: "Coal Tower".into(),
                    name_ru: "Угольная Башня".into(),
                    realm: "The MacMillan Estate".into(),
                    file_path: String::new(),
                    unavailable_name: None,
                    sent_ms: 2_000,
                    from_intro: false,
                    match_gen: 1,
                },
                from_snapshot: false,
            });
            s.swf.push_test_inbound(crate::swf::SwfInboundEvent::Map {
                from_nick: "MateSnap".into(),
                data: crate::swf::SwfMapWire {
                    name_en: "Badham Preschool".into(),
                    name_ru: String::new(),
                    realm: "Springwood".into(),
                    file_path: String::new(),
                    unavailable_name: None,
                    sent_ms: 2_500,
                    from_intro: true,
                    match_gen: 1,
                },
                from_snapshot: true,
            });
        }
        tracker.tick(&shared, &ctx);
        let mut s = shared.write_or_recover();
        assert_eq!(
            s.current_match_map.as_ref().map(|m| m.display(UiLang::En)),
            Some("Midwich Elementary School"),
            "map_enabled={map_enabled}: manual SWF picks and snapshots must NOT overwrite confirmed Midwich"
        );
        if map_enabled {
            assert!(
                s.map_requests.pending || s.loaded_map.is_some(),
                "tactical/overlay diagram request must still update normally when map overlay is enabled"
            );
        }
        assert!(s.enter_lobby_and_cleanup(Instant::now(), LobbyReason::EndgameOcr, "End"));
        assert_eq!(s.pablo_history.matches.len(), 1);
        assert_eq!(s.pablo_history.matches[0].map_display(UiLang::En), Some("Midwich Elementary School"));
    }
}

#[test]
fn pablo_bug9_silent_pablo_ocr_does_not_suppress_map_overlay_acquisition_when_enabled_mid_match() {
    use crate::ui::engine::compute_hud_watch_plan;

    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let mut cfg = Config::default();
    cfg.map.enabled = false;
    cfg.map_auto_detect = true;
    cfg.map_detect_on_tab = true;
    cfg.chase_timer.enabled = true;
    let mut rt = SharedRuntime::new(cfg, &root, MapCatalog::load(&root), None);
    rt.dbd_running = true;

    let t0 = Instant::now();
    rt.note_hud_visibility(true, t0);
    let shared = Arc::new(RwLock::new(rt));
    let ocr_tx = spawn_ocr_worker_with(shared.clone(), egui::Context::default(), |_, _| {
        |_: &Frame, _| vec!["COAL TOWER".into()]
    });

    // 1. Silent Pablo OCR detects Coal Tower while Map overlay is OFF.
    let (gen0, ep0, rev0) = {
        let s = shared.read_or_recover();
        (s.map_requests.generation, s.match_state.epoch, s.vision_revision)
    };
    queue_map_ocr(
        &ocr_tx,
        Frame::from_bgra(16, 16, vec![255; 16 * 16 * 4]),
        0,
        gen0,
        (ep0, rev0),
        &mut false,
    )
    .unwrap();
    let deadline = Instant::now() + Duration::from_secs(3);
    loop {
        if shared.read_or_recover().current_match_map.is_some() {
            break;
        }
        assert!(Instant::now() < deadline, "silent Pablo OCR timed out");
        std::thread::sleep(Duration::from_millis(10));
    }

    {
        let mut s = shared.write_or_recover();
        assert_eq!(
            s.current_match_map.as_ref().map(|m| m.display(UiLang::En)),
            Some("Coal Tower")
        );
        assert!(
            !s.match_state.map_read_for_match,
            "silent Pablo OCR must NOT set map_read_for_match"
        );
        assert!(s.loaded_map.is_none());

        // Silent Pablo stops probing once it has the confirmed map!
        let plan_pablo_only = compute_hud_watch_plan(&s, true, false, false, t0 + Duration::from_secs(2));
        assert!(plan_pablo_only.map_recognized);
        assert!(!plan_pablo_only.should_probe_title);
        assert!(!s.wants_pablo_map_name_ocr_at(t0 + Duration::from_secs(2)));

        // 2. User enables Map Callouts mid-match -> Map Callouts is NOT suppressed!
        s.cfg.map.enabled = true;
        let plan_map_enabled = compute_hud_watch_plan(&s, true, false, false, t0 + Duration::from_secs(3));
        assert!(!plan_map_enabled.map_recognized, "Map Callouts has NOT acquired its diagram yet");
        assert!(plan_map_enabled.should_probe_title, "Map Callouts must immediately resume auto-detect");
    }

    // Subsequent Tab press loads the Map Callouts diagram cleanly!
    let tab_job = {
        let s = shared.read_or_recover();
        TabJob {
            revision: s.tab_revision(),
            map_generation: Some(s.map_requests.generation),
            map_ocr_lang_mode: 0,
            press_seq: 1,
            since_press_ms: 80,
            ui_scale_pct: 100,
            frame: Frame::from_bgra(16, 16, vec![0; 16 * 16 * 4]),
        }
    };
    assert!(apply_tab_map(
        &shared,
        &tab_job,
        &["THE MACMILLAN ESTATE - COAL TOWER".into()]
    ));
    let s = shared.read_or_recover();
    assert!(s.match_state.map_read_for_match, "real Map overlay acquisition sets map_read_for_match");
    assert!(s.map_requests.pending || s.loaded_map.is_some());
}

#[test]
fn pablo_bug10_updater_deferral_message_localizes_cleanly_in_en() {
    let ru_upd = "Обновление отложено до сохранения истории матчей (disk full).";
    let en_upd = crate::i18n::localize_status(ru_upd, UiLang::En);
    assert!(
        en_upd.contains("Update deferred until match history save")
            && !en_upd.chars().any(|c| matches!(c, 'А'..='я' | 'Ё' | 'ё')),
        "EN update deferral must not leak Cyrillic: '{en_upd}'"
    );
    let ru_rb = "Откат отложен до сохранения истории матчей (disk full).";
    let en_rb = crate::i18n::localize_status(ru_rb, UiLang::En);
    assert!(
        en_rb.contains("Rollback deferred until match history save")
            && !en_rb.chars().any(|c| matches!(c, 'А'..='я' | 'Ё' | 'ё')),
        "EN rollback deferral must not leak Cyrillic: '{en_rb}'"
    );
}

#[test]
fn pablo_updater_poll_defers_on_active_history_error_and_recovers_after_transient_lock_clears() {
    use std::os::windows::fs::OpenOptionsExt;

    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let dir = tempfile::tempdir().unwrap();
    let hist_path = dir.path().join("pablo_history.json");

    // Seed 1 existing match on disk, then lock the file exclusively.
    let mut seed = crate::memes::PabloMatchHistory::new();
    seed.record_match_at(
        1_770_000_000,
        crate::memes::MatchMapName::new("Coal Tower", None),
        &[crate::memes::ChaseResult { total_sec: 20.0, breakdown: None }],
    );
    seed.save_to(&hist_path).unwrap();

    let lock = std::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .share_mode(0)
        .open(&hist_path)
        .unwrap();

    let mut cfg = Config {
        ui_theme: UiTheme::QuietGraphite,
        ui_lang: UiLang::Ru,
        ..Default::default()
    };
    cfg.chase_timer.enabled = true;
    let mut rt = SharedRuntime::new(cfg, &root, MapCatalog::load(&root), None);
    rt.pablo_history = crate::memes::PabloMatchHistory::load_from(&hist_path);
    rt.pablo_history_path = Some(hist_path.clone());
    assert!(rt.pablo_history.save_inhibited_read_error);

    // Record Match 2 while locked -> fails and sets last_error / pablo_history_save_error.
    rt.pablo_history.record_match_at(
        1_770_000_600,
        crate::memes::MatchMapName::new("Midwich Elementary School", None),
        &[crate::memes::ChaseResult { total_sec: 35.0, breakdown: None }],
    );
    rt.save_pablo_history();
    assert!(rt.pablo_history_save_error.is_some());
    assert!(rt.pablo_history_saver.last_error().is_some());

    let mut app = DbdSuiteApp {
        bw_catalog: Arc::new(IconCatalog::load(&root)),
        bw_detector: Arc::new(BloodwebDetector::load(&root)),
        bw_ctrl: Arc::new(Mutex::new(BloodwebController::new())),
        root: root.clone(),
        tab: Tab::Pablo,
        shared: Arc::new(RwLock::new(rt)),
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
        updater: crate::updater::Updater::new(crate::updater::Status::Idle),
        update_startup: None,
        update_prompt_deferred: false,
        update_modal_downloading: false,
        confirm_profile_reset: None,
        tutorial: TutorialState::inactive(),
        ui_scale: crate::ui::app_shell::UiScaleController::default(),
        topbar_tools: TopbarToolsState::default(),
    };

    let ctx = egui::Context::default();
    configure_theme(&ctx, UiTheme::QuietGraphite);
    set_lang(&ctx, UiLang::Ru);
    let mut frame = eframe::Frame::_new_kittest();
    let run_one_frame = |app: &mut DbdSuiteApp, frame: &mut eframe::Frame| {
        let input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(960.0, 900.0),
            )),
            ..Default::default()
        };
        let _ = ctx.run(input, |ctx| eframe::App::update(app, ctx, frame));
    };

    // 1. While OS lock is STILL held, updater.poll MUST defer the update cleanly!
    app.updater
        .arm_test_prepared_op(crate::updater::OperationKind::Update);
    run_one_frame(&mut app, &mut frame);
    assert!(
        matches!(&app.updater.status, crate::updater::Status::Error(msg) if msg.contains("истории матчей")),
        "expected update deferral while history file is locked"
    );

    // 2. Release OS lock (with NO new matches recorded): updater.poll MUST retry, reconcile,
    //    persist both matches, clear save error, and proceed to Restarting!
    drop(lock);
    app.updater
        .arm_test_prepared_op(crate::updater::OperationKind::Update);
    run_one_frame(&mut app, &mut frame);
    assert!(
        matches!(app.updater.status, crate::updater::Status::Restarting),
        "updater.poll must retry stale transient history error once lock clears"
    );
    {
        let s = app.shared.read_or_recover();
        assert!(s.pablo_history_save_error.is_none());
        assert!(!s.pablo_history.save_inhibited_read_error);
        assert_eq!(s.pablo_history.matches.len(), 2);
    }
    let reloaded = crate::memes::PabloMatchHistory::load_from(&hist_path);
    assert_eq!(reloaded.matches.len(), 2);
    assert_eq!(
        reloaded.matches[0].map_display(UiLang::En),
        Some("Midwich Elementary School")
    );
    assert_eq!(reloaded.matches[1].map_display(UiLang::En), Some("Coal Tower"));
}

#[test]
fn pablo_swf_from_intro_after_unfocus_while_hud_absent_finalizes_match_1_and_unconfirmed_swf_is_non_blocking() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));

    // Part A: Match 1 confirmed on Midwich with 30s chase -> user Alt-Tabs for >= 6s (post_unfocus_probe
    // active) and returns during Match 2's camera pan while HUD is still `HudAbsent` (< 6s!) ->
    // SWF `from_intro: true` for Match 2 Coal Tower arrives BEFORE Match 2 HUD spawns!
    for map_enabled in [true, false] {
        let mut cfg = Config {
            swf_sync_map: true,
            swf_sync_pins: false,
            ..Default::default()
        };
        cfg.map.enabled = map_enabled;
        cfg.chase_timer.enabled = true;
        let mut rt = SharedRuntime::new(cfg, &root, MapCatalog::load(&root), None);
        rt.dbd_running = true;
        let _qrx = rt.swf.attach_test_connected_queue(16);
        let shared = Arc::new(RwLock::new(rt));
        let ctx = egui::Context::default();
        let mut tracker = crate::ui::engine::SwfSyncTracker::default();
        tracker.tick(&shared, &ctx);

        {
            let mut s = shared.write_or_recover();
            let now = Instant::now();
            let m1_start = now - Duration::from_secs(60);
            s.note_hud_visibility(true, m1_start);
            let midwich = s.map_catalog.match_map_name_from_key("Midwich Elementary School");
            s.set_current_match_map(midwich);
            s.match_state.map_observed_at = Some(m1_start + Duration::from_secs(2));
            if map_enabled {
                s.match_state.map_read_for_match = true;
            }
            assert!(s.chase_timer.on_chase_started_at(m1_start + Duration::from_secs(15)));
            assert!(s.chase_timer.on_chase_ended_after(crate::memes::ChaseResult {
                total_sec: 30.0,
                breakdown: None,
            }));
            // Missed endgame during long Alt-Tab: returned into Match 2 camera pan (`HudAbsent` < 6s).
            s.note_hud_visibility(false, now - Duration::from_secs(2));
            s.match_state.on_focus_change(false, now - Duration::from_secs(15));
            s.match_state.on_focus_change(true, now - Duration::from_secs(1));
            assert!(s.match_state.hud_absent_since().is_some());
            assert!(!s.match_state.hud_absent_for(Duration::from_secs(6), now));

            s.swf.push_test_inbound(crate::swf::SwfInboundEvent::Map {
                from_nick: "Mate".into(),
                data: crate::swf::SwfMapWire {
                    name_en: "Coal Tower".into(),
                    name_ru: "Угольная Башня".into(),
                    realm: "The MacMillan Estate".into(),
                    file_path: String::new(),
                    unavailable_name: None,
                    sent_ms: 5_000,
                    from_intro: true,
                    match_gen: 2,
                },
                from_snapshot: false,
            });
        }
        tracker.tick(&shared, &ctx);
        let s = shared.read_or_recover();
        assert_eq!(
            s.pablo_history.matches.len(),
            1,
            "map_enabled={map_enabled}: Match 1 must finalize before SWF Match 2 intro arrives after Alt-Tab while still HudAbsent"
        );
        assert_eq!(
            s.pablo_history.matches[0].map_display(UiLang::En),
            Some("Midwich Elementary School")
        );
        assert_eq!(s.pablo_history.matches[0].total_chase_sec, 30.0);
        assert_eq!(
            s.current_match_map.as_ref().map(|m| m.display(UiLang::En)),
            Some("Coal Tower")
        );
    }

    // Part B: Pre-match `SwfUnconfirmed` (manual pick / snapshot in Unknown phase) must NOT stamp
    // `current_match_started_unix` prematurely and in Pablo-only mode must NOT set `map_observed_at`
    // (which would reject an in-flight local Intro OCR frame).
    {
        let mut cfg = Config {
            swf_sync_map: true,
            swf_sync_pins: false,
            ..Default::default()
        };
        cfg.map.enabled = false;
        cfg.chase_timer.enabled = true;
        let mut rt = SharedRuntime::new(cfg, &root, MapCatalog::load(&root), None);
        rt.dbd_running = true;
        let _qrx = rt.swf.attach_test_connected_queue(16);
        let shared = Arc::new(RwLock::new(rt));
        let ctx = egui::Context::default();
        let mut tracker = crate::ui::engine::SwfSyncTracker::default();
        tracker.tick(&shared, &ctx);

        shared.write_or_recover().swf.push_test_inbound(
            crate::swf::SwfInboundEvent::Map {
                from_nick: "MateLobby".into(),
                data: crate::swf::SwfMapWire {
                    name_en: "Coal Tower".into(),
                    name_ru: String::new(),
                    realm: "The MacMillan Estate".into(),
                    file_path: String::new(),
                    unavailable_name: None,
                    sent_ms: 1_000,
                    from_intro: false,
                    match_gen: 1,
                },
                from_snapshot: true,
            },
        );
        tracker.tick(&shared, &ctx);
        let s = shared.read_or_recover();
        assert!(
            s.current_match_started_unix.is_none(),
            "pre-match SwfUnconfirmed snapshot in Unknown phase must NOT stamp current_match_started_unix"
        );
        assert!(
            s.match_state.map_observed_at.is_none(),
            "Pablo-only SwfUnconfirmed must NOT stamp map_observed_at and block in-flight local Intro OCR"
        );
    }
}

#[test]
fn pablo_forgotten_lobby_manual_preview_does_not_promote_into_match_2() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let mut cfg = Config {
        pablo_auto_timer: false,
        ..Default::default()
    };
    cfg.chase_timer.enabled = true;
    let mut s = SharedRuntime::new(cfg, &root, MapCatalog::load(&root), None);
    s.dbd_running = true;

    let t0 = Instant::now();
    let _ = s.enter_lobby_and_cleanup(t0, LobbyReason::EndgameOcr, "Lobby");
    assert!(s.match_state.is_confirmed_lobby());

    // User starts a manual preview in Lobby while queuing and forgets it for 60 seconds!
    s.toggle_pablo_manual();
    assert!(s.chase_timer.running && !s.chase_timer.records_for_match());
    s.chase_timer.set_test_started_ago(Duration::from_secs(60));

    // Match 2 HUD arrives -> stale 60s Lobby preview MUST NOT promote into Match 2!
    s.note_hud_visibility(true, t0 + Duration::from_secs(60));
    assert!(
        !s.chase_timer.records_for_match(),
        "forgotten 60s Lobby manual preview must NOT be promoted into Match 2"
    );
    s.toggle_pablo_manual();
    assert!(!s.chase_timer.has_unfinalized_match_chases());
}

#[test]
fn pablo_delayed_intro_after_long_alt_tab_uses_match_b_hud_time_and_stops_match_a_manual_chase() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let mut cfg = Config::default();
    cfg.chase_timer.enabled = true;
    let mut s = SharedRuntime::new(cfg, &root, MapCatalog::load(&root), None);
    s.dbd_running = true;

    let now = Instant::now();
    let now_unix = SharedRuntime::unix_sec_for_instant(now);
    let m1_start = now - Duration::from_secs(3700);
    let left_at = now - Duration::from_secs(3600); // 1 hour Alt-Tab
    let m2_return = now - Duration::from_secs(5);

    // Match A on Midwich: user leaves via Alt-Tab for 1 hour with a running Match A manual chase.
    s.note_hud_visibility(true, m1_start);
    s.current_match_started_unix = Some(now_unix.saturating_sub(3700));
    let midwich = s.map_catalog.match_map_name_from_key("Midwich Elementary School");
    s.set_current_match_map(midwich);
    s.match_state.map_observed_at = Some(m1_start + Duration::from_secs(2));
    s.toggle_pablo_manual();
    s.chase_timer.set_test_started_ago(Duration::from_secs(3660));

    // Long 1-hour Alt-Tab -> return directly into Match B live HUD; Match B detector starts a chase.
    s.match_state.on_focus_change(false, left_at);
    s.match_state.on_focus_change(true, m2_return);
    s.note_hud_visibility(false, left_at + Duration::from_secs(10));
    s.note_hud_visibility(true, m2_return);
    // Simulate Match B auto detector starting after match_b_floor while Match A manual timer is still running!
    s.chase_detector.in_chase = true;
    s.chase_detector.chase_started_at = Some(m2_return + Duration::from_secs(1));

    // Delayed Match B intro OCR completes!
    s.confirm_new_map_intro(now);

    // Match A's running manual chase MUST have finished and finalized into Match A!
    assert!(
        !s.chase_timer.running,
        "Match A running manual chase must be finished even when Match B detector is active"
    );
    assert!(
        s.chase_detector.in_chase,
        "Match B detector started after match_b_floor must be preserved"
    );
    assert_eq!(s.pablo_history.matches.len(), 1);
    assert_eq!(
        s.pablo_history.matches[0].map_display(UiLang::En),
        Some("Midwich Elementary School")
    );
    // Match B's fallback timestamp MUST be near Match B's HUD entry (~5s ago), NOT 1 hour ago!
    let match_b_unix = s.current_match_started_unix.expect("Match B start unix");
    assert!(
        now_unix.saturating_sub(match_b_unix) < 120,
        "Match B start timestamp ({match_b_unix}) must reflect Match B HUD time (~{now_unix}), not 1h-old Alt-Tab left_at!"
    );
}
