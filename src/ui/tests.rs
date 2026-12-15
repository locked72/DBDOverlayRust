    use super::*;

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
        assert!(worker.wait_until_idle(Duration::from_secs(8)));
        assert!(!shared.read_or_recover().tp.has_match_perks());
        worker.sync_completed(&mut capture);
        let elapsed = capture.poll_elapsed(start + Duration::from_secs(9), true).unwrap();
        worker.submit_test_frame(ready.clone(), 100, elapsed, capture.press_seq, true);
        assert!(worker.wait_until_idle(Duration::from_secs(8)));

        let mut s = shared.write_or_recover();
        assert!(!s.tp.any_assigned(), "the loading sequence did not supply HUD portraits");
        s.tp.update_hud_portraits(&ready, 100, [false; 4]);
        assert!(s.tp.any_assigned(), "the queued reads must bind once the portraits are available");
    }

    #[test]
    fn preview_leaves_center_unselected_without_a_purchasable_node() {
        let cfg = Config { bw_auto_prestige: true, bw_use_center_node: true, ..Config::default() };
        let mut scan = BwScanSummary { center: Some((30, 30, 20)), nodes: Vec::new(), edges: Vec::new(),
            chosen_id: None, route: Vec::new(), reason: String::new() };
        set_preview_route(&mut scan, &cfg);
        assert!(scan.chosen_id.is_none() && scan.route.is_empty());
    }

    #[test]
    fn all_eight_pages_render_at_minimum_window_size_with_rebound_keys() {
        let ctx = egui::Context::default();
        configure_theme(&ctx, UiTheme::Graphite);
        let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
        let mut cfg = Config::default();
        cfg.hotkeys.insert("map_detect_now".into(), "Alt+M".into());
        cfg.hotkeys.insert("t_main".into(), String::new());
        let shared = SharedRuntime::new(cfg, &root, MapCatalog::load(&root), None);
        let mut app = DbdSuiteApp {
            bw_catalog: Arc::new(IconCatalog::load(&root)),
            bw_detector: Arc::new(BloodwebDetector::load(&root)),
            bw_ctrl: Arc::new(Mutex::new(BloodwebController::new())),
            root, tab: Tab::Bloodweb, shared: Arc::new(RwLock::new(shared)),
            bw_search: String::new(), bw_killer_search: String::new(), bw_cat_filter: "all".into(), bw_drag_idx: None, map_search: String::new(),
            streak_char_search: String::new(), icon_textures: HashMap::new(), icon_decodes_this_frame: 0, map_preview_tex: None,
            editing_hotkey: None, hotkey_buf: String::new(), hotkey_just_opened: false,
            last_save: Instant::now(), dirty_cfg: false, save_err_retries: 0,
            updater: crate::updater::Updater::new(crate::updater::Status::Idle),
            update_startup: None,
            update_prompt_deferred: false,
            update_modal_downloading: false,
            confirm_profile_reset: None,
        };
        {
            let mut s = app.shared.write_or_recover();
            let entry = s.map_catalog.match_tab_map(
                &["SILENT HILL - MIDWICH ELEMENTARY SCHOOL".into()], "Hens333", &[],
            ).unwrap().clone();
            s.cfg.map_last_key.clone_from(&entry.file_path);
            s.loaded_map = Some(LoadedMapImage {
                file_path: entry.file_path,
                md5: entry.md5,
                creator: entry.creator,
                title: entry.name_en,
                picture: crate::map_overlay::decode_map(include_bytes!("../../tests/fixtures/map-ocr/hens-midwich.webp")).unwrap(),
            });
        }
        let mut frame = eframe::Frame::_new_kittest();
        let mut render = |app: &mut DbdSuiteApp, events, size: egui::Vec2, dpi| {
            let mut input = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, size)),
                events,
                ..Default::default()
            };
            input.viewports.get_mut(&egui::ViewportId::ROOT).unwrap().native_pixels_per_point = Some(dpi);
            ctx.run(input, |ctx| eframe::App::update(app, ctx, &mut frame))
        };
        let minimum = egui::vec2(860.0, 580.0);
        app.tab = Tab::Settings;
        let output = render(&mut app, vec![], minimum, 1.0);
        let point = output.shapes.iter().find_map(|shape| match &shape.shape {
            egui::Shape::Text(label) if label.galley.job.text == "Liquid Glass" => Some(label.visual_bounding_rect().center()),
            _ => None,
        }).expect("theme selector is visible");
        for pressed in [true, false] {
            render(&mut app, vec![
                egui::Event::PointerMoved(point),
                egui::Event::PointerButton { pos: point, button: egui::PointerButton::Primary, pressed, modifiers: egui::Modifiers::NONE },
            ], minimum, 1.0);
        }
        assert_eq!(app.shared.read_or_recover().cfg.ui_theme, UiTheme::LiquidGlass);
        assert!(app.dirty_cfg);
        // Do not save the test's settings to the user's profile.
        app.dirty_cfg = false;
        for theme in [UiTheme::LiquidGlass, UiTheme::Graphite] {
            app.shared.write_or_recover().cfg.ui_theme = theme;
            for (size, dpi) in [
                (minimum, 1.0),
                (egui::vec2(1024.0, 819.2), 1.25), // 1280×1024
                (egui::vec2(1920.0, 1080.0), 1.0),
                (egui::vec2(2560.0 / 1.5, 960.0), 1.5), // 2560×1440
                (egui::vec2(1920.0, 1080.0), 2.0), // 3840×2160
            ] {
            for (tab, content) in [
                (Tab::Bloodweb, "Запустить"), (Tab::Timer1v1, "1v1 Таймер погони"),
                (Tab::Map, "Считать сейчас (Alt+M)"), (Tab::Ds, "Отсчитывает выбранное время"),
                (Tab::TeammatePerks, "Считывает иконки"), (Tab::StreakCrosshair, "Винстрик и прицел"),
                (Tab::Pablo, "ТАЙМЕР ПОГОНИ"), (Tab::Settings, "Настройки и бинды"),
            ] {
                app.tab = tab;
                let output = render(&mut app, vec![], size, dpi);
                assert_eq!(current_theme(&ctx), theme);
                let labels: Vec<_> = output.shapes.iter().filter_map(|s| match &s.shape {
                    egui::Shape::Text(t) => Some(t.galley.job.text.as_str()),
                    _ => None,
                }).collect();
                assert!(labels.iter().any(|l| l.contains(content)), "missing {content}: {labels:?}");
                if tab == Tab::Bloodweb {
                    for expected in ["Дешёвый престиж", "Поднош."] {
                        let shape = output.shapes.iter().find_map(|s| match &s.shape {
                            egui::Shape::Text(t) if t.galley.job.text == expected => Some(t),
                            _ => None,
                        }).unwrap_or_else(|| panic!("missing {expected}"));
                        assert!(shape.visual_bounding_rect().right() <= size.x, "{expected} falls outside the window");
                    }
                    let cfg = &app.shared.read_or_recover().cfg;
                    let first = app.bw_catalog.filter(&cfg.bw_role, &cfg.bw_character)[0];
                    let texture = app
                        .icon_textures
                        .get(&first.id)
                        .and_then(|(o, _)| o.as_ref())
                        .expect("first icon is loaded")
                        .id();
                    let meshes = ctx.tessellate(output.shapes.clone(), output.pixels_per_point);
                    assert!(meshes.iter().any(|shape| match &shape.primitive {
                        egui::epaint::Primitive::Mesh(mesh) if mesh.texture_id == texture => {
                            mesh.calc_bounds().top() >= shape.clip_rect.top() - 0.5
                        }
                        _ => false,
                    }), "top of the first Bloodweb icon is clipped at {size:?} ({theme:?})");
                }
                if tab == Tab::Timer1v1 {
                    assert!(!labels.iter().any(|l| l.contains("Старт (F5)")));
                }
                if tab == Tab::Map {
                    let (_, _, _, _, tex) = app.map_preview_tex.as_ref().expect("Hens333 GIF preview loads");
                    assert_eq!(tex.size(), [340, 340]);
                }
                if tab == Tab::Settings {
                    assert!(labels.contains(&"Проверить обновления"));
                }
            }
            }
        }
    }

    #[test]
    fn all_eight_pages_render_in_english_for_both_themes() {
        let ctx = egui::Context::default();
        configure_theme(&ctx, UiTheme::Graphite);
        let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
        let mut cfg = Config::default();
        cfg.ui_lang = UiLang::En;
        let shared = SharedRuntime::new(cfg, &root, MapCatalog::load(&root), None);
        let mut app = DbdSuiteApp {
            bw_catalog: Arc::new(IconCatalog::load(&root)),
            bw_detector: Arc::new(BloodwebDetector::load(&root)),
            bw_ctrl: Arc::new(Mutex::new(BloodwebController::new())),
            root, tab: Tab::Bloodweb, shared: Arc::new(RwLock::new(shared)),
            bw_search: String::new(), bw_killer_search: String::new(), bw_cat_filter: "all".into(), bw_drag_idx: None, map_search: String::new(),
            streak_char_search: String::new(), icon_textures: HashMap::new(), icon_decodes_this_frame: 0, map_preview_tex: None,
            editing_hotkey: None, hotkey_buf: String::new(), hotkey_just_opened: false,
            last_save: Instant::now(), dirty_cfg: false, save_err_retries: 0,
            updater: crate::updater::Updater::new(crate::updater::Status::Idle),
            update_startup: None,
            update_prompt_deferred: false,
            update_modal_downloading: false,
            confirm_profile_reset: None,
        };
        let mut frame = eframe::Frame::_new_kittest();
        let size = egui::vec2(960.0, 640.0);
        for theme in [UiTheme::LiquidGlass, UiTheme::Graphite] {
            app.shared.write_or_recover().cfg.ui_theme = theme;
            app.shared.write_or_recover().cfg.ui_lang = UiLang::En;
            for (tab, content) in [
                (Tab::Bloodweb, "Start"), (Tab::Timer1v1, "1v1 Chase Timer"),
                (Tab::Map, "Detect Now"), (Tab::Ds, "Counts down"),
                (Tab::TeammatePerks, "Reads perk icons"), (Tab::StreakCrosshair, "Streak & Crosshair"),
                (Tab::Pablo, "CHASE TIMER"), (Tab::Settings, "Settings & Binds"),
            ] {
                app.tab = tab;
                let mut input = egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, size)),
                    ..Default::default()
                };
                input.viewports.get_mut(&egui::ViewportId::ROOT).unwrap().native_pixels_per_point = Some(1.0);
                let output = ctx.run(input, |ctx| eframe::App::update(&mut app, ctx, &mut frame));
                assert_eq!(current_theme(&ctx), theme);
                assert_eq!(current_lang(&ctx), UiLang::En);
                let labels: Vec<_> = output.shapes.iter().filter_map(|s| match &s.shape {
                    egui::Shape::Text(t) => Some(t.galley.job.text.as_str()),
                    _ => None,
                }).collect();
                assert!(labels.iter().any(|l| l.contains(content)), "missing EN {content} on {tab:?}/{theme:?}: {labels:?}");
            }
        }
    }

    #[test]
    fn sidebar_footer_layout_has_clean_spacing_alignment_and_bottom_margin() {
        let ctx = egui::Context::default();
        configure_theme(&ctx, UiTheme::Graphite);
        let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
        let shared = SharedRuntime::new(Config::default(), &root, MapCatalog::load(&root), None);
        let mut app = DbdSuiteApp {
            bw_catalog: Arc::new(IconCatalog::load(&root)),
            bw_detector: Arc::new(BloodwebDetector::load(&root)),
            bw_ctrl: Arc::new(Mutex::new(BloodwebController::new())),
            root, tab: Tab::Map, shared: Arc::new(RwLock::new(shared)),
            bw_search: String::new(), bw_killer_search: String::new(), bw_cat_filter: "all".into(), bw_drag_idx: None, map_search: String::new(),
            streak_char_search: String::new(), icon_textures: HashMap::new(), icon_decodes_this_frame: 0, map_preview_tex: None,
            editing_hotkey: None, hotkey_buf: String::new(), hotkey_just_opened: false,
            last_save: Instant::now(), dirty_cfg: false, save_err_retries: 0,
            updater: crate::updater::Updater::new(crate::updater::Status::Idle),
            update_startup: None,
            update_prompt_deferred: false,
            update_modal_downloading: false,
            confirm_profile_reset: None,
        };
        let mut frame = eframe::Frame::_new_kittest();
        for theme in [UiTheme::LiquidGlass, UiTheme::Graphite] {
            for lang in [UiLang::Ru, UiLang::En] {
                for size in [egui::vec2(860.0, 580.0), egui::vec2(1060.0, 710.0)] {
                    {
                        let mut s = app.shared.write_or_recover();
                        s.cfg.ui_theme = theme;
                        s.cfg.ui_lang = lang;
                    }
                    // Run 2 frames so egui panel sizing settles cleanly.
                    let mut output = egui::FullOutput::default();
                    for _ in 0..2 {
                        let mut input = egui::RawInput {
                            screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, size)),
                            ..Default::default()
                        };
                        input.viewports.get_mut(&egui::ViewportId::ROOT).unwrap().native_pixels_per_point = Some(1.0);
                        output = ctx.run(input, |ctx| eframe::App::update(&mut app, ctx, &mut frame));
                    }
                    let find_rect = |needle: &str| -> egui::Rect {
                        output.shapes.iter().find_map(|s| match &s.shape {
                            egui::Shape::Text(t) if t.galley.job.text == needle => Some(t.visual_bounding_rect()),
                            _ => None,
                        }).unwrap_or_else(|| panic!("missing layout label {needle:?} for {theme:?}/{lang:?}/{size:?}"))
                    };
                    let compact = (size.x - 28.0) < 980.0;
                    let brand = find_rect("DBD Overlay");
                    let prof_surv = find_rect(if compact { lang.t("Сурв", "Surv") } else { lang.t("Паблик Сурв", "Public Surv") });
                    let prof_stream = find_rect(lang.t("Стрим", "Stream"));
                    let studio = find_rect(if compact { lang.t("Макет", "Layout") } else { lang.t("Макет HUD", "HUD Layout") });
                    let move_btn = find_rect(if compact { lang.t("Двигать", "Move") } else { lang.t("Перемещение", "Move") });
                    let dbd_only = find_rect(if compact { "DBD" } else { lang.t("Только DBD", "DBD Only") });
                    let hide_obs = find_rect("OBS");
                    let lang_btn = find_rect(if lang.is_en() { "EN" } else { "RU" });

                    // Strict left-to-right non-overlapping order across the Top Command Bar
                    assert!(brand.right() < prof_surv.left() - 6.0, "Brand overlaps profiles ({size:?}): {brand:?} vs {prof_surv:?}");
                    assert!(prof_surv.right() < prof_stream.left(), "Profiles misordered: {prof_surv:?} vs {prof_stream:?}");
                    assert!(prof_stream.right() < studio.left() - 6.0, "Profiles overlap utility buttons ({size:?}): {prof_stream:?} vs {studio:?}");
                    assert!(studio.right() < move_btn.left() - 4.0, "Layout overlaps Move: {studio:?} vs {move_btn:?}");
                    assert!(move_btn.right() < dbd_only.left() - 4.0, "Move overlaps DBD-Only: {move_btn:?} vs {dbd_only:?}");
                    assert!(dbd_only.right() < hide_obs.left() - 4.0, "DBD-Only overlaps OBS: {dbd_only:?} vs {hide_obs:?}");
                    assert!(hide_obs.right() < lang_btn.left() - 4.0, "OBS overlaps Lang: {hide_obs:?} vs {lang_btn:?}");
                    assert!(lang_btn.right() <= size.x - 10.0, "Lang button clipped on right ({size:?}): {lang_btn:?}");

                    // All top command bar items share the same single horizontal centerline
                    for (name, r) in [
                        ("prof_surv", prof_surv),
                        ("studio", studio),
                        ("move_btn", move_btn),
                        ("dbd_only", dbd_only),
                        ("hide_obs", hide_obs),
                        ("lang_btn", lang_btn),
                    ] {
                        assert!(
                            (brand.center().y - r.center().y).abs() <= 3.5,
                            "Topbar {name} misaligned vertically ({theme:?}/{size:?}): brand={brand:?} vs {r:?}"
                        );
                    }

                    // Freed left sidebar: grouped section headers in order + compact status card with bottom breathing room
                    let sec_auto = find_rect(lang.t("АВТОМАТИЗАЦИЯ", "AUTOMATION"));
                    let pablo_tab = find_rect("Pablo");
                    let map_tab = find_rect(lang.t("Карта и коллауты", "Map & Callouts"));
                    let sec_mods = find_rect(lang.t("ИГРОВЫЕ МОДУЛИ", "GAME MODULES"));
                    let sec_sys = find_rect(lang.t("СИСТЕМА", "SYSTEM"));
                    let dbd_status = find_rect(lang.t("Ожидание DBD", "Waiting DBD"));
                    assert!(sec_auto.top() > brand.bottom() + 8.0, "Sidebar nav overlaps topbar: {brand:?} vs {sec_auto:?}");
                    assert!(pablo_tab.top() > sec_auto.bottom() && pablo_tab.bottom() < sec_mods.top(), "Pablo must be inside Automation group");
                    assert!(map_tab.top() > pablo_tab.bottom() && map_tab.bottom() < sec_mods.top(), "Map & Callouts must be inside Automation group");
                    assert!(sec_mods.top() > sec_auto.bottom() + 80.0, "Automation/Modules too close: {sec_auto:?} vs {sec_mods:?}");
                    assert!(sec_sys.top() > sec_mods.bottom() + 110.0, "Modules/System too close: {sec_mods:?} vs {sec_sys:?}");
                    assert!(dbd_status.top() > sec_sys.bottom() + 24.0, "Status footer overlaps System nav: {sec_sys:?} vs {dbd_status:?}");
                    assert!(dbd_status.bottom() <= size.y - 16.0, "Sidebar status clipped near bottom ({theme:?}/{size:?}): {dbd_status:?}");
                }
            }
        }
    }

    #[test]
    fn bloodweb_priority_drag_reorder_handles_all_positions() {
        let mut q: Vec<String> = ["a", "b", "c", "d"].into_iter().map(String::from).collect();
        // No-op drops onto own slot or immediate gap after self
        assert!(!reorder_priority_item(&mut q, 0, 0));
        assert!(!reorder_priority_item(&mut q, 0, 1));
        assert_eq!(q, vec!["a", "b", "c", "d"]);

        // Drag bottom item ("d") to very top (gap 0)
        assert!(reorder_priority_item(&mut q, 3, 0));
        assert_eq!(q, vec!["d", "a", "b", "c"]);

        // Drag top item ("d") down between "a" and "b" (gap 2)
        assert!(reorder_priority_item(&mut q, 0, 2));
        assert_eq!(q, vec!["a", "d", "b", "c"]);

        // Drag "a" to very bottom (gap 4)
        assert!(reorder_priority_item(&mut q, 0, 4));
        assert_eq!(q, vec!["d", "b", "c", "a"]);

        // Out-of-bounds index safely returns false
        assert!(!reorder_priority_item(&mut q, 99, 0));

        // End-to-end pointer drag-and-drop test inside live rendered ui_bloodweb
        let ctx = egui::Context::default();
        configure_theme(&ctx, UiTheme::Graphite);
        let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
        let catalog = Arc::new(IconCatalog::load(&root));
        let sample_ids: Vec<String> = catalog.filter("survivor", "").into_iter().take(3).map(|it| it.id.clone()).collect();
        assert_eq!(sample_ids.len(), 3);
        let mut cfg = Config::default();
        cfg.bw_role = "survivor".into();
        let ck = cfg.char_key();
        cfg.bw_priorities_by_char.insert(ck, sample_ids.clone());
        let shared = SharedRuntime::new(cfg, &root, MapCatalog::load(&root), None);
        let mut app = DbdSuiteApp {
            bw_catalog: catalog,
            bw_detector: Arc::new(BloodwebDetector::load(&root)),
            bw_ctrl: Arc::new(Mutex::new(BloodwebController::new())),
            root, tab: Tab::Bloodweb, shared: Arc::new(RwLock::new(shared)),
            bw_search: String::new(), bw_killer_search: String::new(), bw_cat_filter: "all".into(), bw_drag_idx: None, map_search: String::new(),
            streak_char_search: String::new(), icon_textures: HashMap::new(), icon_decodes_this_frame: 0, map_preview_tex: None,
            editing_hotkey: None, hotkey_buf: String::new(), hotkey_just_opened: false,
            last_save: Instant::now(), dirty_cfg: false, save_err_retries: 0,
            updater: crate::updater::Updater::new(crate::updater::Status::Idle),
            update_startup: None,
            update_prompt_deferred: false,
            update_modal_downloading: false,
            confirm_profile_reset: None,
        };
        let mut frame = eframe::Frame::_new_kittest();
        let size = egui::vec2(1060.0, 710.0);
        let mut run = |app: &mut DbdSuiteApp, events: Vec<egui::Event>| {
            let mut input = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, size)),
                events,
                ..Default::default()
            };
            input.viewports.get_mut(&egui::ViewportId::ROOT).unwrap().native_pixels_per_point = Some(1.0);
            ctx.run(input, |ctx| eframe::App::update(app, ctx, &mut frame))
        };
        let out = run(&mut app, vec![]);
        let row_pos = |rank: &str| {
            out.shapes.iter().find_map(|s| match &s.shape {
                egui::Shape::Text(t) if t.galley.job.text == rank => Some(t.visual_bounding_rect().center()),
                _ => None,
            }).unwrap_or_else(|| panic!("missing rank {rank}"))
        };
        let p01 = row_pos("#1");
        let p03 = row_pos("#3");
        // Grab row 03 (start slightly right of rank badge, inside row drag area), drag above row 01, and release
        let start = egui::pos2(p03.x + 60.0, p03.y);
        let target = egui::pos2(p01.x + 60.0, p01.y - 10.0);
        run(&mut app, vec![
            egui::Event::PointerMoved(start),
            egui::Event::PointerButton { pos: start, button: egui::PointerButton::Primary, pressed: true, modifiers: egui::Modifiers::NONE },
        ]);
        run(&mut app, vec![egui::Event::PointerMoved(target)]);
        assert_eq!(app.bw_drag_idx, Some(2), "dragging row 03 should activate bw_drag_idx=2");
        run(&mut app, vec![
            egui::Event::PointerMoved(target),
            egui::Event::PointerButton { pos: target, button: egui::PointerButton::Primary, pressed: false, modifiers: egui::Modifiers::NONE },
        ]);
        assert_eq!(app.bw_drag_idx, None);
        let after = app.shared.read_or_recover().cfg.current_priorities();
        assert_eq!(after, vec![sample_ids[2].clone(), sample_ids[0].clone(), sample_ids[1].clone()]);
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
    fn timers_follow_game_and_fit_small_or_negative_desktops() {
        let game = (-900, 80, 800, 600);
        let bounds = (-1000, 0, 1800, 900);
        assert_eq!(timer_position((-1, -1), (200, 100), game, bounds, 32), (-600, 112));
        assert_eq!(timer_position((-850, 16), (200, 100), game, bounds, 14), (-850, 16));
        assert_eq!(timer_position((40, 40), (550, 110), game, (0, 0, 320, 96), 14), (0, 0));
    }

    #[test]
    fn enabling_either_timer_stops_the_other() {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
        let mut s = SharedRuntime::new(Config::default(), root, MapCatalog::load(root), None);
        s.set_1v1_enabled(true);
        s.timer.main_toggle(false, 0);
        s.set_pablo_enabled(true);
        assert!(s.cfg.chase_timer.enabled && !s.cfg.timer.enabled);
        assert_eq!(s.timer.state, OneVOneState::Paused);
        s.chase_timer.toggle_manual();
        assert!(s.chase_timer.running);
        s.set_1v1_enabled(true);
        assert!(s.cfg.timer.enabled && !s.cfg.chase_timer.enabled);
        assert!(!s.chase_timer.running);
        assert_eq!(s.timer.state, OneVOneState::Paused);
    }

    #[test]
    fn old_timer_settings_keep_1v1_and_move_the_default_pablo_position_up() {
        let mut cfg = Config::default();
        cfg.timer.enabled = true;
        cfg.chase_timer.enabled = true;
        cfg.chase_timer.y = 134;
        cfg.timer.y = 14;
        cfg.streak.y = 16;
        let mut old = serde_json::to_value(&cfg).unwrap();
        old.as_object_mut().unwrap().remove("pablo_auto_timer");
        old["memes_chase_auto_timer"] = false.into();
        let mut cfg: Config = serde_json::from_value(old).unwrap();
        cfg.fix();
        assert!(cfg.timer.enabled && !cfg.chase_timer.enabled);
        assert!(!cfg.pablo_auto_timer);
        assert_eq!((cfg.timer.y, cfg.chase_timer.y, cfg.streak.y), (-1, -1, -1));
        cfg.chase_timer.x = 80;
        cfg.chase_timer.y = 134;
        cfg.fix();
        assert_eq!((cfg.chase_timer.x, cfg.chase_timer.y), (80, 134));
    }

    #[test]
    fn catalog_search_respects_role_and_accepts_both_languages() {
        let catalog = IconCatalog::load(std::path::Path::new(env!("CARGO_MANIFEST_DIR")));
        let lookup = |role, query| {
            let query = normalize_catalog_search(query);
            catalog.filter(role, "hag").into_iter()
                .filter(|it| it.matches_search(&query)).map(|it| it.name.as_str()).collect::<Vec<_>>()
        };
        assert_eq!(lookup("survivor", "  ПОБЕГ   ТОРТ "), ["Escape! Cake"]);
        assert_eq!(lookup("survivor", "escape cake"), ["Escape! Cake"]);
        assert!(lookup("killer", "торт побег").is_empty());
        assert!(lookup("killer", "пудинг").contains(&"Survivor Pudding"));
        assert!(!lookup("survivor", "пудинг").contains(&"Survivor Pudding"));
        assert!(lookup("killer", "крылья стрекозы").contains(&"Dragonfly Wings"));
        assert!(lookup("survivor", "крылья стрекозы").is_empty());
        assert!(!lookup("killer", "ЗЕЛЁНЫЙ аддон").is_empty());
    }

    #[test]
    fn every_catalog_entry_has_a_searchable_russian_name_and_colored_thumbnail() {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
        let catalog = IconCatalog::load(root);
        assert!(catalog.items.len() > 1000);
        for item in &catalog.items {
            assert!(item.name_ru.chars().any(|c| ('А'..='я').contains(&c)), "{}", item.id);
            assert!(item.matches_search(&normalize_catalog_search(&item.name_ru)), "{}", item.id);
            let original = image::open(root.join(&item.image)).unwrap();
            let icon = catalog_thumbnail(&original, &item.rarity);
            let colored = icon.pixels().filter(|p| p[3] >= 100
                && p[0].max(p[1]).max(p[2]) - p[0].min(p[1]).min(p[2]) >= 34).count();
            assert!(colored >= 20, "no visible rarity color on {}", item.name);
        }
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
    fn hud_capture_covers_names_without_reading_the_center_of_the_screen() {
        for (width, height) in [(1280, 720), (1920, 1080), (3440, 1440)] {
            let strip = hud_capture_width(width, height);
            assert!(strip as f32 >= 398.0 * 1.15 * height as f32 / 1080.0);
            assert!(strip < width / 2);
        }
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
    fn unified_optical_glass_coat_applies_to_timers_hex_and_streak() {
        let cfg = Config {
            ui_theme: UiTheme::LiquidGlass,
            optical_streak: true,
            ..Config::default()
        };
        let logic = OneVOneLogic::new();
        let ct = ChaseTimerState::new();
        let hex = HexTracker::default();

        let (timer_opt, timer_surf) = crate::glass_scene::collect_optical(true, || render_timer_overlay(&cfg, &logic));
        let (timer_fb, _) = crate::glass_scene::collect_optical(false, || render_timer_overlay(&cfg, &logic));
        let (pablo_opt, pablo_surf) = crate::glass_scene::collect_optical(true, || render_chase_timer_overlay(&cfg, &ct));
        let (pablo_fb, _) = crate::glass_scene::collect_optical(false, || render_chase_timer_overlay(&cfg, &ct));
        let ((streak_opt, _, _), streak_surf) = crate::glass_scene::collect_optical(true, || render_streak_overlay(&cfg, None, None));
        let (hex_opt, hex_surf) = crate::glass_scene::collect_optical(true, || hex.render_preview_in(cfg.ui_theme, 304, 232));

        assert!(!timer_surf.is_empty() && !pablo_surf.is_empty() && !streak_surf.is_empty() && !hex_surf.is_empty());
        let hex_pm = hex_opt.expect("hex preview renders");

        // Sample an empty background pixel on each glass card: optical mode must be sheer (< 90 alpha)
        // so live D3D11 refraction & blur shines through uniformly on 1v1, Pablo, Winstreak & Hex!
        let alpha_at = |pm: &tiny_skia::Pixmap, x: u32, y: u32| pm.pixel(x, y).unwrap().alpha();
        assert!(alpha_at(&timer_opt, 240, 10) < 90, "1v1 timer optical coat must stay sheer");
        assert!(alpha_at(&timer_fb, 240, 10) > 140, "1v1 timer fallback coat must stay dense");
        assert!(alpha_at(&pablo_opt, 180, 10) < 90, "Pablo timer optical coat must stay sheer");
        assert!(alpha_at(&pablo_fb, 180, 10) > 140, "Pablo timer fallback coat must stay dense");
        assert!(alpha_at(&streak_opt, 280, 10) < 90, "Winstreak optical coat must stay sheer");
        assert!(alpha_at(&hex_pm, 280, 10) < 90, "Hex tracker optical coat must stay sheer");

        // Verify layout studio decorator produces distinct enabled (green) vs disabled (red) badges.
        let on_pm = crate::overlay::decorate_layout_studio(timer_opt.clone(), "1v1 Таймер", true, true, UiLang::Ru);
        let off_pm = crate::overlay::decorate_layout_studio(timer_opt, "1v1 Таймер", false, true, UiLang::Ru);
        assert_ne!(on_pm.data(), off_pm.data());
        // Emerald top border vs coral-red top border at (w/2, 1):
        let on_edge = on_pm.pixel(on_pm.width() / 2, 1).unwrap();
        let off_edge = off_pm.pixel(off_pm.width() / 2, 1).unwrap();
        assert!(on_edge.green() > on_edge.red(), "enabled studio border must be green");
        assert!(off_edge.red() > off_edge.green(), "disabled studio border must be red");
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

        // Cycle through OneVOne -> Stream -> back to PublicSurvivor.
        let next = s.cfg.next_mode_profile_id();
        assert_eq!(next, ModeProfileId::OneVOne);
        s.apply_mode_profile(next);
        let next = s.cfg.next_mode_profile_id();
        assert_eq!(next, ModeProfileId::Stream);
        s.apply_mode_profile(next);
        assert!(!s.cfg.map.enabled && s.cfg.streak.enabled && s.cfg.chase_timer.enabled && !s.cfg.exclude_from_capture);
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
            "[ESC] LEAVE MATCH",
        ] {
            assert!(is_endgame_ocr(&[hit.into()]), "expected endgame/lobby match for {hit:?}");
        }
        for miss in [
            "Continue repairing the generator",
            "Ready to rescue survivor",
            "MacMillan Estate",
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
    fn startup_update_modal_supports_download_later_and_dismiss_per_version() {
        let ctx = egui::Context::default();
        configure_theme(&ctx, UiTheme::Graphite);
        let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
        let make_app = |cfg: Config, status: crate::updater::Status| {
            let shared = SharedRuntime::new(cfg, &root, MapCatalog::load(&root), None);
            DbdSuiteApp {
                bw_catalog: Arc::new(IconCatalog::load(&root)),
                bw_detector: Arc::new(BloodwebDetector::load(&root)),
                bw_ctrl: Arc::new(Mutex::new(BloodwebController::new())),
                root: root.clone(),
                tab: Tab::Bloodweb,
                shared: Arc::new(RwLock::new(shared)),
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
                updater: crate::updater::Updater::new(status),
                update_startup: None,
                update_prompt_deferred: false,
                update_modal_downloading: false,
            confirm_profile_reset: None,
            }
        };

        let notes = "### Что нового\n- Обновлён Competitive пак портретов\n- Новый шрифт для порч";
        let release = crate::updater::test_release("4.6.0", notes, 42 * 1024 * 1024);
        let mut app = make_app(Config::default(), crate::updater::Status::Available(release));
        let mut frame = eframe::Frame::_new_kittest();
        let size = egui::vec2(960.0, 640.0);

        let mut run_frame = |app: &mut DbdSuiteApp, events: Vec<egui::Event>| {
            let mut input = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, size)),
                events,
                ..Default::default()
            };
            input.viewports.get_mut(&egui::ViewportId::ROOT).unwrap().native_pixels_per_point = Some(1.0);
            ctx.run(input, |ctx| eframe::App::update(app, ctx, &mut frame))
        };

        let collect_labels = |shapes: &[egui::epaint::ClippedShape]| -> Vec<(String, egui::Rect)> {
            fn visit(shape: &egui::Shape, out: &mut Vec<(String, egui::Rect)>) {
                match shape {
                    egui::Shape::Text(t) => {
                        out.push((t.galley.job.text.clone(), egui::Rect::from_min_size(t.pos, t.galley.size())));
                    }
                    egui::Shape::Vec(v) => {
                        for s in v {
                            visit(s, out);
                        }
                    }
                    _ => {}
                }
            }
            let mut out = Vec::new();
            for cs in shapes {
                visit(&cs.shape, &mut out);
            }
            out
        };

        // Warmup 1 layout pass so egui::Area::anchor(CENTER_CENTER) measures its exact size
        let _ = run_frame(&mut app, vec![]);

        // 1. Renders cleanly in both themes & both languages with all 3 action buttons visible
        for theme in [UiTheme::Graphite, UiTheme::LiquidGlass] {
            for (lang, title, dl, later, dismiss) in [
                (UiLang::Ru, "Доступно обновление", "Скачать", "Позже", "Больше не показывать"),
                (UiLang::En, "Update Available", "Download", "Later", "Don't show again"),
            ] {
                {
                    let mut s = app.shared.write_or_recover();
                    s.cfg.ui_theme = theme;
                    s.cfg.ui_lang = lang;
                }
                let _ = run_frame(&mut app, vec![]);
                let out = run_frame(&mut app, vec![]);
                let labels = collect_labels(&out.shapes);
                for expected in [title, dl, later, dismiss, "v4.6.0"] {
                    assert!(
                        labels.iter().any(|(txt, _)| txt.contains(expected)),
                        "missing {expected:?} in update modal ({theme:?}/{lang:?})"
                    );
                }
                let dismiss_rect = labels.iter().find(|(t, _)| t == dismiss).unwrap().1;
                let later_rect = labels.iter().find(|(t, _)| t == later).unwrap().1;
                let dl_rect = labels.iter().find(|(t, _)| t == dl).unwrap().1;
                assert!(
                    dismiss_rect.right() < later_rect.left() && later_rect.right() < dl_rect.left(),
                    "update modal footer buttons overlapped ({theme:?}/{lang:?}): dismiss={dismiss_rect:?}, later={later_rect:?}, dl={dl_rect:?}"
                );
            }
        }

        // 2. Clicking "Позже" hides for this session without persisting dismissed_update_version
        {
            let mut s = app.shared.write_or_recover();
            s.cfg.ui_theme = UiTheme::Graphite;
            s.cfg.ui_lang = UiLang::Ru;
        }
        let _ = run_frame(&mut app, vec![]);
        let out = run_frame(&mut app, vec![]);
        let later_pos = collect_labels(&out.shapes)
            .into_iter()
            .find_map(|(t, r)| (t == "Позже").then_some(r.center()))
            .expect("Later button position");
        let _ = run_frame(
            &mut app,
            vec![
                egui::Event::PointerMoved(later_pos),
                egui::Event::PointerButton {
                    pos: later_pos,
                    button: egui::PointerButton::Primary,
                    pressed: true,
                    modifiers: egui::Modifiers::NONE,
                },
                egui::Event::PointerButton {
                    pos: later_pos,
                    button: egui::PointerButton::Primary,
                    pressed: false,
                    modifiers: egui::Modifiers::NONE,
                },
            ],
        );
        assert!(app.update_prompt_deferred);
        assert!(app.shared.read_or_recover().cfg.dismissed_update_version.is_empty());

        // 3. Re-open on simulated next launch, then click "Больше не показывать"
        app.update_prompt_deferred = false;
        let _ = run_frame(&mut app, vec![]);
        let out = run_frame(&mut app, vec![]);
        let dismiss_pos = collect_labels(&out.shapes)
            .into_iter()
            .find_map(|(t, r)| (t == "Больше не показывать").then_some(r.center()))
            .expect("Dismiss button position");
        let _ = run_frame(
            &mut app,
            vec![
                egui::Event::PointerMoved(dismiss_pos),
                egui::Event::PointerButton {
                    pos: dismiss_pos,
                    button: egui::PointerButton::Primary,
                    pressed: true,
                    modifiers: egui::Modifiers::NONE,
                },
                egui::Event::PointerButton {
                    pos: dismiss_pos,
                    button: egui::PointerButton::Primary,
                    pressed: false,
                    modifiers: egui::Modifiers::NONE,
                },
            ],
        );
        assert!(app.dirty_cfg);
        assert_eq!(app.shared.read_or_recover().cfg.dismissed_update_version, "4.6.0");

        // Same version stays suppressed on fresh session; newer version reappears automatically!
        app.update_prompt_deferred = false;
        assert!(!app.should_show_update_modal("4.6.0"));
        app.updater = crate::updater::Updater::new(crate::updater::Status::Available(
            crate::updater::test_release("4.7.0", "Next update", 40 * 1024 * 1024),
        ));
        assert!(app.should_show_update_modal("4.6.0"));

        // 4. Downloading progress state renders smoothly inside modal
        let progress = Arc::new(std::sync::atomic::AtomicU64::new(20 * 1024 * 1024));
        app.updater = crate::updater::Updater::new(crate::updater::Status::Downloading(
            progress,
            40 * 1024 * 1024,
        ));
        app.update_modal_downloading = true;
        let _ = run_frame(&mut app, vec![]);
        let out = run_frame(&mut app, vec![]);
        assert!(collect_labels(&out.shapes).iter().any(|(t, _)| t.contains("50%")));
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
    fn tab_capture_stops_probing_after_held_release_and_manual_ocr_beats_endgame() {
        // 1. Once Tab has been probed while held, releasing Tab stops probing immediately
        //    so closed-Tab gameplay frames never overwrite/cancel a live Tab scoreboard read.
        let t0 = Instant::now();
        let mut cap = TabCapture::default();
        assert_eq!(cap.poll_elapsed(t0, true), None);
        assert!(cap.poll_elapsed(t0 + Duration::from_millis(45), true).is_some());
        assert_eq!(
            cap.poll_elapsed(t0 + Duration::from_millis(90), false),
            None,
            "releasing Tab after >=1 held probe must stop probing immediately!"
        );
        // Contrast: ultra-short <35ms tap that never probed while held STILL gets 180ms grace!
        let t1 = t0 + Duration::from_secs(1);
        assert_eq!(cap.poll_elapsed(t1, true), None);
        assert!(
            cap.poll_elapsed(t1 + Duration::from_millis(45), false).is_some(),
            "quick <35ms Tab tap with zero held probes must still probe once within 180ms grace"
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
    #[ignore = "renders visual UI previews when UI_PREVIEW_DIR is set"]
    fn render_visual_redesign_previews() {
        let out_dir = PathBuf::from(
            std::env::var("UI_PREVIEW_DIR").expect("set UI_PREVIEW_DIR to output folder"),
        );
        std::fs::create_dir_all(&out_dir).unwrap();

        struct TexStore(HashMap<egui::TextureId, (usize, usize, Vec<[f32; 4]>)>);
        impl TexStore {
            fn apply(&mut self, delta: &egui::TexturesDelta) {
                for (id, img_delta) in &delta.set {
                    let (w, h, pixels): (usize, usize, Vec<[f32; 4]>) = match &img_delta.image {
                        egui::ImageData::Color(c) => (
                            c.width(),
                            c.height(),
                            c.pixels.iter().map(|p| {
                                [p.r() as f32 / 255.0, p.g() as f32 / 255.0, p.b() as f32 / 255.0, p.a() as f32 / 255.0]
                            }).collect(),
                        ),
                        egui::ImageData::Font(f) => (
                            f.width(),
                            f.height(),
                            f.srgba_pixels(None).map(|p| {
                                [p.r() as f32 / 255.0, p.g() as f32 / 255.0, p.b() as f32 / 255.0, p.a() as f32 / 255.0]
                            }).collect(),
                        ),
                    };
                    if let Some([ox, oy]) = img_delta.pos {
                        if let Some((tw, _th, dst)) = self.0.get_mut(id) {
                            for y in 0..h {
                                for x in 0..w {
                                    dst[(oy + y) * (*tw) + (ox + x)] = pixels[y * w + x];
                                }
                            }
                        }
                    } else {
                        self.0.insert(*id, (w, h, pixels));
                    }
                }
                for id in &delta.free {
                    self.0.remove(id);
                }
            }
            fn sample(&self, id: egui::TextureId, u: f32, v: f32) -> [f32; 4] {
                let Some((w, h, px)) = self.0.get(&id) else {
                    return [1.0, 1.0, 1.0, 1.0];
                };
                let fx = (u * (*w as f32) - 0.5).clamp(0.0, (*w - 1) as f32);
                let fy = (v * (*h as f32) - 0.5).clamp(0.0, (*h - 1) as f32);
                let x0 = fx.floor() as usize;
                let y0 = fy.floor() as usize;
                let x1 = (x0 + 1).min(w - 1);
                let y1 = (y0 + 1).min(h - 1);
                let tx = fx - x0 as f32;
                let ty = fy - y0 as f32;
                let p00 = px[y0 * w + x0];
                let p10 = px[y0 * w + x1];
                let p01 = px[y1 * w + x0];
                let p11 = px[y1 * w + x1];
                let mut out = [0.0_f32; 4];
                for c in 0..4 {
                    let top = p00[c] + (p10[c] - p00[c]) * tx;
                    let bot = p01[c] + (p11[c] - p01[c]) * tx;
                    out[c] = top + (bot - top) * ty;
                }
                out
            }
        }

        let rasterize = |prims: &[egui::ClippedPrimitive], store: &TexStore, w: u32, h: u32, bg_mode: u8| -> image::RgbaImage {
            let mut buf = vec![[0.0_f32; 3]; (w * h) as usize];
            for y in 0..h {
                for x in 0..w {
                    let u = x as f32 / w as f32;
                    let v = y as f32 / h as f32;
                    buf[(y * w + x) as usize] = match bg_mode {
                        1 => {
                            // Soft atmospheric dark game/wallpaper backdrop behind Liquid Glass
                            let glow1 = (-((u - 0.25).powi(2) + (v - 0.30).powi(2)) * 4.5).exp();
                            let glow2 = (-((u - 0.78).powi(2) + (v - 0.68).powi(2)) * 3.8).exp();
                            [
                                (0.08 + 0.14 * glow1 + 0.16 * glow2).clamp(0.0, 1.0),
                                (0.11 + 0.22 * glow1 + 0.13 * glow2).clamp(0.0, 1.0),
                                (0.16 + 0.30 * glow1 + 0.28 * glow2).clamp(0.0, 1.0),
                            ]
                        }
                        2 => {
                            // Stress-test: bright white/light-blue browser window behind Liquid Glass!
                            [0.86 - 0.08 * v, 0.89 - 0.06 * v, 0.94 - 0.04 * u]
                        }
                        _ => [13.0 / 255.0, 16.0 / 255.0, 21.0 / 255.0],
                    };
                }
            }
            for cp in prims {
                let egui::epaint::Primitive::Mesh(mesh) = &cp.primitive else { continue };
                let cx0 = (cp.clip_rect.min.x.floor() as i32).max(0) as u32;
                let cy0 = (cp.clip_rect.min.y.floor() as i32).max(0) as u32;
                let cx1 = (cp.clip_rect.max.x.ceil() as i32).min(w as i32).max(0) as u32;
                let cy1 = (cp.clip_rect.max.y.ceil() as i32).min(h as i32).max(0) as u32;
                if cx0 >= cx1 || cy0 >= cy1 { continue; }
                for tri in mesh.indices.chunks_exact(3) {
                    let v0 = mesh.vertices[tri[0] as usize];
                    let v1 = mesh.vertices[tri[1] as usize];
                    let v2 = mesh.vertices[tri[2] as usize];
                    let min_x = v0.pos.x.min(v1.pos.x).min(v2.pos.x).floor().max(cx0 as f32) as u32;
                    let max_x = v0.pos.x.max(v1.pos.x).max(v2.pos.x).ceil().min(cx1 as f32) as u32;
                    let min_y = v0.pos.y.min(v1.pos.y).min(v2.pos.y).floor().max(cy0 as f32) as u32;
                    let max_y = v0.pos.y.max(v1.pos.y).max(v2.pos.y).ceil().min(cy1 as f32) as u32;
                    if min_x >= max_x || min_y >= max_y { continue; }
                    let area = (v1.pos.x - v0.pos.x) * (v2.pos.y - v0.pos.y)
                        - (v2.pos.x - v0.pos.x) * (v1.pos.y - v0.pos.y);
                    if area.abs() < 1e-6 { continue; }
                    let inv_area = 1.0 / area;
                    let c0 = [v0.color.r() as f32 / 255.0, v0.color.g() as f32 / 255.0, v0.color.b() as f32 / 255.0, v0.color.a() as f32 / 255.0];
                    let c1 = [v1.color.r() as f32 / 255.0, v1.color.g() as f32 / 255.0, v1.color.b() as f32 / 255.0, v1.color.a() as f32 / 255.0];
                    let c2 = [v2.color.r() as f32 / 255.0, v2.color.g() as f32 / 255.0, v2.color.b() as f32 / 255.0, v2.color.a() as f32 / 255.0];
                    for py in min_y..max_y {
                        let y = py as f32 + 0.5;
                        for px in min_x..max_x {
                            let x = px as f32 + 0.5;
                            let w0 = ((v1.pos.x - x) * (v2.pos.y - y) - (v2.pos.x - x) * (v1.pos.y - y)) * inv_area;
                            let w1 = ((v2.pos.x - x) * (v0.pos.y - y) - (v0.pos.x - x) * (v2.pos.y - y)) * inv_area;
                            let w2 = 1.0 - w0 - w1;
                            if w0 >= -1e-4 && w1 >= -1e-4 && w2 >= -1e-4 {
                                let u = v0.uv.x * w0 + v1.uv.x * w1 + v2.uv.x * w2;
                                let v = v0.uv.y * w0 + v1.uv.y * w1 + v2.uv.y * w2;
                                let tc = store.sample(mesh.texture_id, u, v);
                                let vc = [
                                    c0[0] * w0 + c1[0] * w1 + c2[0] * w2,
                                    c0[1] * w0 + c1[1] * w1 + c2[1] * w2,
                                    c0[2] * w0 + c1[2] * w1 + c2[2] * w2,
                                    c0[3] * w0 + c1[3] * w1 + c2[3] * w2,
                                ];
                                let sr = vc[0] * tc[0];
                                let sg = vc[1] * tc[1];
                                let sb = vc[2] * tc[2];
                                let sa = (vc[3] * tc[3]).clamp(0.0, 1.0);
                                let dst = &mut buf[(py * w + px) as usize];
                                let inv = 1.0 - sa;
                                dst[0] = (sr + dst[0] * inv).clamp(0.0, 1.0);
                                dst[1] = (sg + dst[1] * inv).clamp(0.0, 1.0);
                                dst[2] = (sb + dst[2] * inv).clamp(0.0, 1.0);
                            }
                        }
                    }
                }
            }
            let mut img = image::RgbaImage::new(w, h);
            for y in 0..h {
                for x in 0..w {
                    let c = buf[(y * w + x) as usize];
                    img.put_pixel(x, y, image::Rgba([
                        (c[0] * 255.0).round() as u8,
                        (c[1] * 255.0).round() as u8,
                        (c[2] * 255.0).round() as u8,
                        255,
                    ]));
                }
            }
            img
        };

        let ctx = egui::Context::default();
        configure_theme(&ctx, UiTheme::Graphite);
        let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
        let mut cfg = Config::default();
        cfg.ui_lang = UiLang::Ru;
        cfg.ui_theme = UiTheme::Graphite;
        cfg.bw_role = "survivor".into();
        let catalog = Arc::new(IconCatalog::load(&root));
        let sample_ids: Vec<String> = catalog.filter("survivor", "").into_iter().take(5).map(|i| i.id.clone()).collect();
        let ck = cfg.char_key();
        cfg.bw_priorities_by_char.insert(ck, sample_ids);
        cfg.ds.enabled = true;
        cfg.map.enabled = true;
        cfg.tp_enabled = true;
        configure_theme(&ctx, cfg.ui_theme);

        let shared = SharedRuntime::new(cfg, &root, MapCatalog::load(&root), None);
        let mut app = DbdSuiteApp {
            bw_catalog: catalog,
            bw_detector: Arc::new(BloodwebDetector::load(&root)),
            bw_ctrl: Arc::new(Mutex::new(BloodwebController::new())),
            root, tab: Tab::Bloodweb, shared: Arc::new(RwLock::new(shared)),
            bw_search: String::new(), bw_killer_search: String::new(), bw_cat_filter: "all".into(), bw_drag_idx: None, map_search: String::new(),
            streak_char_search: String::new(), icon_textures: HashMap::new(), icon_decodes_this_frame: 0, map_preview_tex: None,
            editing_hotkey: None, hotkey_buf: String::new(), hotkey_just_opened: false,
            last_save: Instant::now(), dirty_cfg: false, save_err_retries: 0,
            updater: crate::updater::Updater::new(crate::updater::Status::Idle),
            update_startup: None, update_prompt_deferred: false, update_modal_downloading: false,
            confirm_profile_reset: None,
        };
        let mut frame = eframe::Frame::_new_kittest();
        let mut store = TexStore(HashMap::new());
        let w = 1040u32;
        let h = 680u32;
        let size = egui::vec2(w as f32, h as f32);

        for (file, theme, tab, bg_mode) in [
            ("preview_google_bloodweb.png", UiTheme::Graphite, Tab::Bloodweb, 0u8),
            ("preview_google_settings.png", UiTheme::Graphite, Tab::Settings, 0u8),
            ("preview_glass_settings.png", UiTheme::LiquidGlass, Tab::Settings, 1u8),
            ("preview_glass_bright_bg.png", UiTheme::LiquidGlass, Tab::Settings, 2u8),
        ] {
            app.shared.write_or_recover().cfg.ui_theme = theme;
            app.tab = tab;
            let mut last_prims = Vec::new();
            // Run 6 warmup frames so springs settle onto the active tab cleanly
            for step in 0..6 {
                let mut input = egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, size)),
                    time: Some(step as f64 * 0.12),
                    ..Default::default()
                };
                input.viewports.get_mut(&egui::ViewportId::ROOT).unwrap().native_pixels_per_point = Some(1.0);
                let out = ctx.run(input, |ctx| eframe::App::update(&mut app, ctx, &mut frame));
                store.apply(&out.textures_delta);
                last_prims = ctx.tessellate(out.shapes, 1.0);
            }
            let img = rasterize(&last_prims, &store, w, h, bg_mode);
            img.save(out_dir.join(file)).unwrap();
        }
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
