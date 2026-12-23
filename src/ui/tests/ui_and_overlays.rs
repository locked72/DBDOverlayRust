use super::super::*;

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
            picture: crate::map_overlay::decode_map(include_bytes!("../../../tests/fixtures/map-ocr/hens-midwich.webp")).unwrap(),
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
            (Tab::TeammatePerks, "Считывает иконки"), (Tab::Swf, "SWF Пати"),
            (Tab::StreakCrosshair, "Винстрик и прицел"),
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
            (Tab::TeammatePerks, "Reads perk icons"), (Tab::Swf, "SWF Party"),
            (Tab::StreakCrosshair, "Streak & Crosshair"),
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

    let notes = concat!(
        "## 🇷🇺 Что нового в v4.6.2\n",
        "### Auto Bloodweb\n",
        "- **Нет ложного Престижа** — белый вихрь анимации перехода в DBD 10.3.x больше не принимается за медальон Престижа, добавлена проверка диска и подтверждение `320 мс` без лишних зажатий.\n",
        "• **Без спама кликов по центру** — автодобор спокойно дожидается конца прокачки.\n",
        "---\n",
        "## 🇬🇧 What's New in v4.6.2\n",
        "### Auto Bloodweb\n",
        "- **No false Prestige triggers** — level-up swirl animations in DBD 10.3.x no longer trigger wasted 1.4 s center holds or stops when Auto-Prestige is disabled.\n",
        "---\n",
        "### 📦 Installation / Установка\n",
        "1. Download zip.\n",
        "SHA-256: E5740D343650D0C3FD5BFAA243AC6633BC967F3497867F0A6E7023576874DB21"
    );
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
            assert!(
                dismiss_rect.left() >= 180.0 && dl_rect.right() <= 780.0 && (dl_rect.right() - dismiss_rect.left()) <= 500.0,
                "long bullet release notes stretched update modal off-screen ({theme:?}/{lang:?}): dismiss={dismiss_rect:?}, dl={dl_rect:?}"
            );
            let (want_snippet, hide_snippet) = match lang {
                UiLang::Ru => ("Нет ложного Престижа", "No false Prestige triggers"),
                UiLang::En => ("No false Prestige triggers", "Нет ложного Престижа"),
            };
            let long_bullet_rect = labels
                .iter()
                .find(|(t, _)| t.contains(want_snippet))
                .unwrap_or_else(|| panic!("expected {want_snippet:?} for {lang:?}"))
                .1;
            assert!(
                long_bullet_rect.width() <= 465.0 && long_bullet_rect.height() >= 28.0,
                "long bullet line must wrap inside modal width instead of extending horizontally: {long_bullet_rect:?}"
            );
            assert!(
                !labels.iter().any(|(t, _)| t.contains(hide_snippet) || t.contains("SHA-256") || t.contains("**")),
                "bilingual modal must filter out other language, SHA-256 footer, and raw ** markers ({lang:?})"
            );
        }
    }

    // Verify subsection headings containing "Установка"/"Installation", curly apostrophe "What’s New",
    // and empty-EN fallback work without silently discarding release bullets.
    let edge_notes = concat!(
        "## 🇷🇺 Что нового в v4.6.4\n",
        "### Установка обновлений\n",
        "- **Исправлен апдейтер** — секция после подзаголовка не пропадает.\n",
        "---\n",
        "## What\u{2019}s New in v4.6.4\n",
        "### Update Installation Fixes\n",
        "- **Updater fixed** — bullets after installation-worded subheadings stay visible.\n",
        "---\n",
        "### 📦 Installation / Установка\n",
        "1. Unzip and run.\n",
        "SHA-256: ABCD\n"
    );
    let ru_filtered = crate::ui::pages::select_update_notes_for_lang(edge_notes, UiLang::Ru);
    let en_filtered = crate::ui::pages::select_update_notes_for_lang(edge_notes, UiLang::En);
    assert!(ru_filtered.contains("Исправлен апдейтер"));
    assert!(!ru_filtered.contains("Unzip and run"));
    assert!(en_filtered.contains("Updater fixed"));
    assert!(!en_filtered.contains("Unzip and run"));
    assert!(!en_filtered.contains("Исправлен апдейтер"));

    let empty_en_notes = "## 🇷🇺 Что нового\n- **Русский пункт**\n---\n## 🇬🇧 What's New\n";
    assert!(
        crate::ui::pages::select_update_notes_for_lang(empty_en_notes, UiLang::En).contains("Русский пункт"),
        "empty English section must fall back to non-empty Russian notes instead of blank output"
    );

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
fn settings_viewport_section_renders_cleanly_in_ru_and_en_across_modes() {
    let ctx = egui::Context::default();
    let mut cfg = Config::default();
    cfg.game_viewport_mode = GameViewportMode::Stretched;
    cfg.game_render_width = 1440;
    cfg.game_render_height = 1080;
    cfg.fix();
    assert_eq!(cfg.game_render_width, 1440);
    assert_eq!(cfg.game_render_height, 1080);

    // Verify serde round-trip preserves new global viewport fields and defaults missing fields cleanly.
    let json = serde_json::to_string(&cfg).unwrap();
    let parsed: Config = serde_json::from_str(&json).unwrap();
    assert_eq!(parsed.game_viewport_mode, GameViewportMode::Stretched);
    assert_eq!((parsed.game_render_width, parsed.game_render_height), (1440, 1080));
    let legacy: Config = serde_json::from_str("{}").unwrap();
    assert_eq!(legacy.game_viewport_mode, GameViewportMode::Auto);

    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    configure_theme(&ctx, UiTheme::Graphite);
    let mut shared = SharedRuntime::new(cfg, &root, MapCatalog::load(&root), None);
    shared.last_dbd_window = Some(WindowRect { hwnd: 1, pid: 2, x: 0, y: 0, width: 1920, height: 1200 });
    let shared = Arc::new(RwLock::new(shared));
    let mut app = DbdSuiteApp {
        root: root.clone(),
        tab: Tab::Settings,
        shared: shared.clone(),
        bw_catalog: Arc::new(IconCatalog::load(&root)),
        bw_detector: Arc::new(BloodwebDetector::load(&root)),
        bw_ctrl: Arc::new(Mutex::new(BloodwebController::new())),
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
    let size = egui::vec2(860.0, 580.0);
    for lang in [UiLang::Ru, UiLang::En] {
        for theme in [UiTheme::Graphite, UiTheme::LiquidGlass] {
            for mode in [
                GameViewportMode::Auto,
                GameViewportMode::Force16x9Bars,
                GameViewportMode::NativeFull,
                GameViewportMode::Stretched,
                GameViewportMode::Custom,
            ] {
                {
                    let mut s = shared.write_or_recover();
                    s.cfg.ui_lang = lang;
                    s.cfg.ui_theme = theme;
                    s.cfg.game_viewport_mode = mode;
                }
                let input = egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, size)),
                    ..Default::default()
                };
                let out = ctx.run(input, |ctx| eframe::App::update(&mut app, ctx, &mut frame));
                assert!(!out.shapes.is_empty());
            }
        }
    }
}

#[test]
fn swf_cross_player_perks_hex_and_map_sync_preserve_local_preferences() {
    use crate::capture::Frame;
    use crate::swf::{base64_encode, SwfPerkRowWire, SwfPerksWire};
    use crate::teammate_perks::PortraitFeature;

    // Build 4 visually distinct synthetic 64x64 survivor portraits (different spatial color gradients)
    // so Lab cosine similarity cleanly distinguishes all 4 players after int8 quantization!
    let make_portrait_bgra = |seed: usize| -> Vec<u8> {
        let (w, h) = (64u32, 64u32);
        let mut bgra = vec![0u8; (w * h * 4) as usize];
        for y in 0..h {
            for x in 0..w {
                let off = ((y * w + x) * 4) as usize;
                let (r, g, b) = match seed {
                    0 => (((x * 4) % 255) as u8, 40, ((y * 3) % 255) as u8),
                    1 => (220 - ((y * 3) % 200) as u8, ((x * 4) % 255) as u8, 40),
                    2 => (50, 220 - ((x * 3) % 200) as u8, ((x + y) * 2 % 255) as u8),
                    _ => (
                        (((x as i32 - 32).abs() * 7) % 255) as u8,
                        (((y as i32 - 32).abs() * 7) % 255) as u8,
                        210,
                    ),
                };
                bgra[off] = b;
                bgra[off + 1] = g;
                bgra[off + 2] = r;
                bgra[off + 3] = 255;
            }
        }
        bgra
    };
    let make_portrait = |seed: usize| -> PortraitFeature {
        let frame = Frame::from_bgra(64, 64, make_portrait_bgra(seed));
        PortraitFeature::extract(&frame, 32, 32, 30).expect("extract portrait")
    };

    let p0 = make_portrait(0);
    let p1 = make_portrait(1);
    let p2 = make_portrait(2);
    let p3 = make_portrait(3);

    // 1. Verify quantized portrait round-trip preserves > 0.995 cosine similarity!
    for p in [&p0, &p1, &p2, &p3] {
        let q = p.to_quantized_bytes();
        let dec = PortraitFeature::from_quantized_bytes(&q).expect("decode quantized portrait");
        assert!(
            p.similarity(&dec) > 0.995,
            "quantized portrait similarity dropped to {}",
            p.similarity(&dec)
        );
    }

    // 2. Player A broadcasts all 4 rows (including A's own perks).
    // Player B is survivor `p1` (HUD slot 0 = p1, slots 1..3 = p0, p2, p3).
    // Player B must auto-exclude `p1` and bind `p0 -> slot 1`, `p2 -> slot 2`, `p3 -> slot 3`!
    let wire = SwfPerksWire {
        rows: vec![
            SwfPerkRowWire {
                portrait_q: Some(base64_encode(&p0.to_quantized_bytes())),
                perk_ids: [Some("perk_survivor_dead_hard".into()), Some("perk_survivor_decisive_strike".into()), None, None],
                perk_bgs: [[82, 52, 100]; 4],
                tab_names: vec!["Alice".into()],
                is_obsession: false,
            },
            SwfPerkRowWire {
                portrait_q: Some(base64_encode(&p1.to_quantized_bytes())),
                perk_ids: [Some("perk_survivor_adrenaline".into()), Some("perk_survivor_unbreakable".into()), None, None],
                perk_bgs: [[82, 52, 100]; 4],
                tab_names: vec!["Bob".into()],
                is_obsession: false,
            },
            SwfPerkRowWire {
                portrait_q: Some(base64_encode(&p2.to_quantized_bytes())),
                perk_ids: [Some("perk_survivor_sprint_burst".into()), Some("perk_survivor_deliverance".into()), None, None],
                perk_bgs: [[82, 52, 100]; 4],
                tab_names: vec!["Charlie".into()],
                is_obsession: false,
            },
            SwfPerkRowWire {
                portrait_q: Some(base64_encode(&p3.to_quantized_bytes())),
                perk_ids: [Some("perk_survivor_lithe".into()), Some("perk_survivor_windows_of_opportunity".into()), None, None],
                perk_bgs: [[82, 52, 100]; 4],
                tab_names: vec!["Dana".into()],
                is_obsession: false,
            },
        ],
        sent_ms: 100,
    };

    // Build a synthetic 1920x1080 HUD frame for Player B where slot 0 = p1 (Bob),
    // slot 1 = p0 (Alice), slot 2 = p2 (Charlie), slot 3 = p3 (Dana) and assert exact remapping!
    let mut hud_b = Frame::from_bgra(1920, 1080, vec![20u8; 1920 * 1080 * 4]);
    let hud_ys = [454i32, 543, 630, 719];
    for (slot, seed) in [1usize, 0, 2, 3].into_iter().enumerate() {
        let patch = make_portrait_bgra(seed);
        let cx = 128i32;
        let cy = hud_ys[slot];
        let raw = hud_b.bgra_mut();
        for py in 0..64i32 {
            let dy = cy - 32 + py;
            for px in 0..64i32 {
                let dx = cx - 32 + px;
                let soff = ((py * 64 + px) * 4) as usize;
                let doff = ((dy * 1920 + dx) * 4) as usize;
                raw[doff..doff + 4].copy_from_slice(&patch[soff..soff + 4]);
            }
        }
    }
    let mut tp_b = TeammatePerksState::new();
    let _ = tp_b.update_hud_portraits(&hud_b, 100, [false; 4]);
    assert!(tp_b.apply_swf_perks(&wire, "Alice"));
    assert!(tp_b.slots[0].is_none(), "Player B's own slot 0 (Bob) must be excluded");
    assert_eq!(
        tp_b.slots[1].as_ref().unwrap().tiles[0].as_ref().unwrap().catalog_id,
        Some("perk_survivor_dead_hard"),
        "HUD slot 1 must receive Alice's (p0) perks"
    );
    assert_eq!(
        tp_b.slots[2].as_ref().unwrap().tiles[0].as_ref().unwrap().catalog_id,
        Some("perk_survivor_sprint_burst"),
        "HUD slot 2 must receive Charlie's (p2) perks"
    );
    assert_eq!(
        tp_b.slots[3].as_ref().unwrap().tiles[0].as_ref().unwrap().catalog_id,
        Some("perk_survivor_lithe"),
        "HUD slot 3 must receive Dana's (p3) perks"
    );
    let exported = tp_b.export_swf_perks().expect("exported swf perks");
    assert_eq!(exported.1.rows.len(), 4);
    assert!(exported.1.rows[0].perk_ids[0].is_some());

    // 3. Verify Hex remote merge & local-icon protection (personal Hex never wiped by remote clear!).
    let mut hex_guest = HexTracker::default();
    assert!(hex_guest.apply_remote_hex_state(true, &["Ruin".into(), "Погибель (Ruin)".into()]));
    assert!(hex_guest.is_active());
    assert_eq!(hex_guest.names_snapshot(), vec!["Погибель (Ruin)"]);
    // Guest without local icon clears cleanly when host cleanses Ruin.
    assert!(hex_guest.apply_remote_hex_state(false, &[]));
    assert!(!hex_guest.is_active());

    // Player with local Cursed icon keeps their personal Hex even if a teammate broadcasts cleared.
    let mut hex_local = HexTracker::default();
    let t0 = Instant::now();
    assert!(hex_local.observe_positioned(t0, HexSignal::Present, Some(&[vec![
        crate::vision::OcrLine { text: "HEX: PLAYTHING".into(), bounds: (0.0, 0.0, 120.0, 20.0) }
    ]])));
    assert!(!hex_local.apply_remote_hex_state(false, &[]));
    assert!(hex_local.is_active());

    // 4. Verify SWF Map resolution opens the map using receiver's own preferred creator!
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let cat = MapCatalog::load(&root);
    let m = cat
        .match_swf_map(
            "Coal Tower",
            "Угольная башня",
            "The MacMillan Estate",
            "",
            "Hens333",
            &[],
        )
        .expect("SWF map resolves Coal Tower for Hens333");
    assert!(m.name_en.to_ascii_lowercase().contains("coal tower"));
    assert_eq!(m.creator, "Hens333");
}

#[test]
fn swf_engine_tick_never_deadlocks_on_connect_or_leave() {
    // Regression test for the RwLock read->write self-deadlock on `just_connected` in `tick_swf_sync`!
    // Creating a Direct host -> running `tick` -> calling `swf.leave()` -> running `tick`
    // must complete instantaneously without blocking either the Engine or UI thread.
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let cfg = Config::default();
    let shared = Arc::new(RwLock::new(SharedRuntime::new(
        cfg,
        &root,
        MapCatalog::load(&root),
        None,
    )));
    let egui_ctx = egui::Context::default();
    let mut tracker = crate::ui::engine::SwfSyncTracker::default();

    // 1. Create room (transitions `is_connected`: false -> true).
    {
        let mut s = shared.write_or_recover();
        let inv = s
            .swf
            .start_direct_host("127.0.0.1", "127.0.0.1", 0, "Host".into(), Some("NOFREE".into()))
            .unwrap();
        assert!(inv.contains("NOFREE"));
    }
    // 2. Engine tick on `just_connected` (previously self-deadlocked the RwLock!).
    tracker.tick(&shared, &egui_ctx);
    // 3. UI thread acquires write lock to click "Leave" (previously froze UI forever!).
    {
        let mut s = shared.write_or_recover();
        s.swf.leave();
    }
    tracker.tick(&shared, &egui_ctx);
    assert!(!shared.read_or_recover().swf.is_connected());
}

#[test]
fn swf_sync_tracker_protects_mid_match_clears_stuck_chase_and_respects_manual_hide() {
    use crate::swf::{SwfManager, SwfMapWire};

    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let mut cfg = Config::default();
    cfg.map.enabled = false;
    cfg.swf_sync_map = true;
    cfg.swf_sync_chase = true;
    cfg.chase_timer.enabled = true;
    let shared = Arc::new(RwLock::new(SharedRuntime::new(
        cfg,
        &root,
        MapCatalog::load(&root),
        None,
    )));
    let egui_ctx = egui::Context::default();
    let mut tracker = crate::ui::engine::SwfSyncTracker::default();

    // Start local Direct host + remote peer.
    let port = {
        let mut s = shared.write_or_recover();
        let _ = s
            .swf
            .start_direct_host("127.0.0.1", "127.0.0.1", 0, "Alice".into(), Some("GUARD1".into()))
            .unwrap();
        s.swf.snapshot().host_port
    };
    let mut peer = SwfManager::new();
    peer.join_direct("127.0.0.1".into(), port, "GUARD1".into(), "Bob".into());
    let wait = |mut pred: Box<dyn FnMut() -> bool>| {
        let t0 = Instant::now();
        while t0.elapsed() < Duration::from_secs(3) {
            if pred() {
                return true;
            }
            std::thread::sleep(Duration::from_millis(15));
        }
        pred()
    };
    assert!(wait(Box::new(|| {
        peer.is_connected() && shared.read_or_recover().swf.snapshot().members.len() == 2
    })));
    tracker.tick(&shared, &egui_ctx);

    // 1. Bug #2a: When Map overlay is disabled, incoming SWF map is ignored cleanly.
    peer.publish_map(SwfMapWire {
        name_en: "Coal Tower".into(),
        name_ru: "Угольная башня".into(),
        realm: "The MacMillan Estate".into(),
        file_path: String::new(),
        unavailable_name: None,
        sent_ms: 100,
    });
    std::thread::sleep(Duration::from_millis(120));
    tracker.tick(&shared, &egui_ctx);
    assert!(
        shared.read_or_recover().loaded_map.is_none(),
        "disabled map module must not load or trigger download from SWF map event"
    );

    // 2. Bug #2b & #2c: Manual Ctrl+H hide on same map stays hidden, and mid-match strong HUD
    // is NEVER wiped (`confirm_new_map_intro` skipped) by an incoming SWF map!
    {
        let mut s = shared.write_or_recover();
        s.cfg.map.enabled = true;
        s.cfg.map_hidden = true;
        s.cfg.map_auto_hidden = false;
        s.cfg.map_auto_show_on_detect = true;
        let entry = s
            .map_catalog
            .match_tab_map(&["SILENT HILL - MIDWICH ELEMENTARY SCHOOL".into()], "Hens333", &[])
            .unwrap()
            .clone();
        s.loaded_map = Some(LoadedMapImage {
            file_path: entry.file_path,
            md5: entry.md5,
            creator: entry.creator,
            title: entry.name_en,
            picture: crate::map_overlay::decode_map(include_bytes!(
                "../../../tests/fixtures/map-ocr/hens-midwich.webp"
            ))
            .unwrap(),
        });
        // Mark mid-match with active Hex so any accidental confirm_new_map_intro would wipe it!
        s.match_state.phase = crate::match_state::MatchPhase::InMatch {
            entered_at: Instant::now(),
            hud_kind: crate::match_state::MatchHudKind::StrongFourSurv,
            recent_gap: None,
        };
        s.hex.apply_remote_hex_state(true, &["Ruin".into()]);
        assert!(s.match_state.has_strong_match_hud());
        assert!(s.hex.is_active());
    }
    // Same map ("Midwich") must NOT unhide manual Ctrl+H!
    peer.publish_map(SwfMapWire {
        name_en: "Midwich Elementary School".into(),
        name_ru: "Начальная школа Мидвича".into(),
        realm: "Silent Hill".into(),
        file_path: String::new(),
        unavailable_name: None,
        sent_ms: 101,
    });
    std::thread::sleep(Duration::from_millis(120));
    tracker.tick(&shared, &egui_ctx);
    {
        let s = shared.read_or_recover();
        assert!(s.cfg.map_hidden, "manual Ctrl+H hide on same map must be preserved");
        assert!(s.hex.is_active(), "mid-match Hex must not be wiped");
    }
    // Different map ("Coal Tower") during active strong HUD unhides the new map WITHOUT wiping mid-match Hex!
    {
        let mut s = shared.write_or_recover();
        s.match_state.map_read_for_match = false;
    }
    peer.publish_map(SwfMapWire {
        name_en: "Coal Tower".into(),
        name_ru: "Угольная башня".into(),
        realm: "The MacMillan Estate".into(),
        file_path: String::new(),
        unavailable_name: None,
        sent_ms: 102,
    });
    std::thread::sleep(Duration::from_millis(120));
    tracker.tick(&shared, &egui_ctx);
    {
        let s = shared.read_or_recover();
        assert!(!s.cfg.map_hidden, "different map must auto-unhide when map_auto_show_on_detect is enabled");
        assert!(s.hex.is_active(), "mid-match Hex must NOT be wiped by teammate sending a different map");
    }

    // 3. Bug #4: Disabling Pablo mid-chase immediately clears the remote chase indicator!
    {
        let mut s = shared.write_or_recover();
        s.chase_timer.toggle_manual();
        assert!(s.chase_timer.running);
    }
    tracker.tick(&shared, &egui_ctx);
    assert!(
        wait(Box::new(|| peer.any_in_chase())),
        "peer observes Alice's active chase"
    );
    // Now turn Pablo OFF mid-chase -> tracker must publish in_chase = false!
    {
        let mut s = shared.write_or_recover();
        s.cfg.chase_timer.enabled = false;
    }
    tracker.tick(&shared, &egui_ctx);
    assert!(
        wait(Box::new(|| !peer.any_in_chase())),
        "disabling Pablo mid-chase must immediately clear remote chase indicator"
    );

    peer.leave();
    shared.write_or_recover().swf.leave();
}

#[test]
fn swf_hex_mutual_cleanse_breaks_deadlock_between_two_local_detectors() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let make_runtime = || {
        let mut cfg = Config::default();
        cfg.pablo_hex_tracker = true;
        cfg.swf_sync_hex = true;
        let mut rt = SharedRuntime::new(cfg, &root, MapCatalog::load(&root), None);
        rt.match_state.phase = crate::match_state::MatchPhase::InMatch {
            entered_at: Instant::now(),
            hud_kind: crate::match_state::MatchHudKind::StrongFourSurv,
            recent_gap: None,
        };
        Arc::new(RwLock::new(rt))
    };
    let a = make_runtime();
    let b = make_runtime();
    let ctx = egui::Context::default();
    let mut tr_a = crate::ui::engine::SwfSyncTracker::default();
    let mut tr_b = crate::ui::engine::SwfSyncTracker::default();

    let port = {
        let mut s = a.write_or_recover();
        let _ = s
            .swf
            .start_direct_host("127.0.0.1", "127.0.0.1", 0, "Alice".into(), Some("HEX001".into()))
            .unwrap();
        s.swf.snapshot().host_port
    };
    b.write_or_recover()
        .swf
        .join_direct("127.0.0.1".into(), port, "HEX001".into(), "Bob".into());

    let t_wait = Instant::now();
    while t_wait.elapsed() < Duration::from_secs(3) {
        if b.read_or_recover().swf.is_connected()
            && a.read_or_recover().swf.snapshot().members.len() == 2
        {
            break;
        }
        std::thread::sleep(Duration::from_millis(15));
    }
    assert!(b.read_or_recover().swf.is_connected());
    tr_a.tick(&a, &ctx);
    tr_b.tick(&b, &ctx);

    // Both Alice and Bob detect Hex: Ruin locally and exchange broadcasts -> both hold `local_active && remote_active`.
    let t0 = Instant::now();
    let ruin_page = vec![vec![
        crate::vision::OcrLine { text: "CURSED".into(), bounds: (10.0, 10.0, 120.0, 32.0) },
        crate::vision::OcrLine { text: "HEX: RUIN".into(), bounds: (10.0, 36.0, 180.0, 60.0) },
    ]];
    assert!(a.write_or_recover().hex.observe_positioned(t0, HexSignal::Present, Some(&ruin_page)));
    assert!(b.write_or_recover().hex.observe_positioned(t0, HexSignal::Present, Some(&ruin_page)));
    tr_a.tick(&a, &ctx);
    tr_b.tick(&b, &ctx);
    std::thread::sleep(Duration::from_millis(80));
    tr_a.tick(&a, &ctx);
    tr_b.tick(&b, &ctx);
    assert!(a.read_or_recover().hex.is_active() && b.read_or_recover().hex.is_active());

    // Totem is cleansed: both Alice and Bob see 10 AbsentWithHud ticks over 4s.
    for i in 1..=10u64 {
        let ts = t0 + Duration::from_millis(i * 420);
        let _ = a.write_or_recover().hex.observe_positioned(ts, HexSignal::AbsentWithHud, Some(&[]));
        let _ = b.write_or_recover().hex.observe_positioned(ts, HexSignal::AbsentWithHud, Some(&[]));
    }
    // Pump sync ticks until both peers exchange `Hex { active: false }` and clear cleanly (zero deadlock!).
    let t_clear = Instant::now();
    while t_clear.elapsed() < Duration::from_secs(3) {
        tr_a.tick(&a, &ctx);
        tr_b.tick(&b, &ctx);
        if !a.read_or_recover().hex.is_active() && !b.read_or_recover().hex.is_active() {
            break;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    assert!(!a.read_or_recover().hex.is_active(), "Alice must clear shared Hex after both cleanse");
    assert!(!b.read_or_recover().hex.is_active(), "Bob must clear shared Hex after both cleanse");

    b.write_or_recover().swf.leave();
    a.write_or_recover().swf.leave();
}

#[test]
fn swf_early_lobby_exit_releases_hex_and_inbound_intro_map_does_not_echo() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let make_runtime = || {
        let mut cfg = Config::default();
        cfg.pablo_hex_tracker = true;
        cfg.swf_sync_hex = true;
        cfg.map.enabled = true;
        cfg.swf_sync_map = true;
        cfg.map_creator = "Hens333".into();
        cfg.map_auto_show_on_detect = true;
        let mut rt = SharedRuntime::new(cfg, &root, MapCatalog::load(&root), None);
        rt.match_state.phase = crate::match_state::MatchPhase::InMatch {
            entered_at: Instant::now(),
            hud_kind: crate::match_state::MatchHudKind::StrongFourSurv,
            recent_gap: None,
        };
        Arc::new(RwLock::new(rt))
    };
    let a = make_runtime();
    let b = make_runtime();
    let ctx = egui::Context::default();
    let mut tr_a = crate::ui::engine::SwfSyncTracker::default();
    let mut tr_b = crate::ui::engine::SwfSyncTracker::default();

    let port = {
        let mut s = a.write_or_recover();
        let _ = s
            .swf
            .start_direct_host("127.0.0.1", "127.0.0.1", 0, "Alice".into(), Some("HEX002".into()))
            .unwrap();
        s.swf.snapshot().host_port
    };
    b.write_or_recover()
        .swf
        .join_direct("127.0.0.1".into(), port, "HEX002".into(), "Bob".into());
    let t_wait = Instant::now();
    while t_wait.elapsed() < Duration::from_secs(3) {
        if b.read_or_recover().swf.is_connected()
            && a.read_or_recover().swf.snapshot().members.len() == 2
        {
            break;
        }
        std::thread::sleep(Duration::from_millis(15));
    }
    tr_a.tick(&a, &ctx);
    tr_b.tick(&b, &ctx);

    // 1. Both Alice and Bob detect Ruin locally -> Bob dies and returns to Lobby -> Alice later
    //    cleanses Ruin -> Alice MUST clear completely (zero zombie Bob entry!).
    let t0 = Instant::now();
    let ruin_page = vec![vec![
        crate::vision::OcrLine { text: "CURSED".into(), bounds: (10.0, 10.0, 120.0, 32.0) },
        crate::vision::OcrLine { text: "HEX: RUIN".into(), bounds: (10.0, 36.0, 180.0, 60.0) },
    ]];
    assert!(a.write_or_recover().hex.observe_positioned(t0, HexSignal::Present, Some(&ruin_page)));
    assert!(b.write_or_recover().hex.observe_positioned(t0, HexSignal::Present, Some(&ruin_page)));
    tr_a.tick(&a, &ctx);
    tr_b.tick(&b, &ctx);
    std::thread::sleep(Duration::from_millis(80));
    tr_a.tick(&a, &ctx);
    tr_b.tick(&b, &ctx);

    // Bob exits to Lobby while Alice is still in match.
    assert!(b.write_or_recover().cleanup_for_lobby_or_endgame(t0 + Duration::from_secs(2), "lobby"));
    tr_b.tick(&b, &ctx);
    std::thread::sleep(Duration::from_millis(80));
    tr_a.tick(&a, &ctx);
    assert!(a.read_or_recover().hex.is_active(), "Alice keeps her own active local Ruin when Bob dies");

    // Alice cleanses Ruin -> clears cleanly without waiting on dead Bob!
    for i in 1..=10u64 {
        let ts = t0 + Duration::from_secs(3) + Duration::from_millis(i * 420);
        let _ = a.write_or_recover().hex.observe_positioned(ts, HexSignal::AbsentWithHud, Some(&[]));
    }
    tr_a.tick(&a, &ctx);
    // The Direct reader can spend the full 80 ms in a socket read before it
    // drains the outbound queue. Keep ticking until the release is applied.
    let release_deadline = Instant::now() + Duration::from_secs(3);
    while a.read_or_recover().hex.is_active() && Instant::now() < release_deadline {
        std::thread::sleep(Duration::from_millis(10));
        tr_a.tick(&a, &ctx);
    }
    assert!(!a.read_or_recover().hex.is_active(), "Alice must not keep a zombie Ruin from dead Bob");

    // 2. Inbound SWF Map that triggers `confirm_new_map_intro` on Bob must NOT echo back to Alice!
    {
        let mut s = b.write_or_recover();
        let entry = s
            .map_catalog
            .entries
            .iter()
            .find(|e| e.creator == "Hens333" && e.name_en == "Nostromo Wreckage")
            .unwrap()
            .clone();
        s.cfg.map_hidden = true;
        s.cfg.map_auto_hidden = true;
        s.loaded_map = Some(LoadedMapImage {
            file_path: entry.file_path,
            creator: entry.creator,
            title: entry.name_en,
            md5: entry.md5,
            picture: image::RgbaImage::new(16, 16).into(),
        });
        s.match_state.phase = crate::match_state::MatchPhase::Unknown;
        s.match_state.map_read_for_match = false;
        s.ds.trigger_manual(0);
    }
    tr_b.tick(&b, &ctx);
    let alice_rx_before = a.read_or_recover().swf.snapshot().rx_count;
    a.read_or_recover().swf.publish_map(crate::swf::SwfMapWire {
        name_en: "Nostromo Wreckage".into(),
        name_ru: String::new(),
        realm: "Dvarka Deepwood".into(),
        file_path: String::new(),
        unavailable_name: None,
        sent_ms: 0,
    });
    let t_map = Instant::now();
    while t_map.elapsed() < Duration::from_secs(2) {
        tr_b.tick(&b, &ctx);
        if !b.read_or_recover().cfg.map_hidden {
            break;
        }
        std::thread::sleep(Duration::from_millis(15));
    }
    assert!(!b.read_or_recover().cfg.map_hidden, "Bob must apply and unhide Alice's map");
    tr_b.tick(&b, &ctx);
    std::thread::sleep(Duration::from_millis(80));
    let echoed = a
        .read_or_recover()
        .swf
        .poll_inbound()
        .iter()
        .any(|ev| matches!(ev, crate::swf::SwfInboundEvent::Map { .. }));
    assert!(!echoed, "Bob must NOT echo Alice's map back after confirm_new_map_intro");
    assert_eq!(a.read_or_recover().swf.snapshot().rx_count, alice_rx_before);

    b.write_or_recover().swf.leave();
    a.write_or_recover().swf.leave();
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
    cfg.streak_theme = 3;
    cfg.streak_character = "Surv: Dwight Fairfield (Дуайт)".into();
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
        ("preview_streak.png", UiTheme::Graphite, Tab::StreakCrosshair, 0u8),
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
fn viewport_geometry_recording_never_deadlocks_inside_update_frame() {
    let ctx = egui::Context::default();
    let size = egui::vec2(1060.0, 710.0);
    let mut input = egui::RawInput {
        screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, size)),
        ..Default::default()
    };
    let vp = input.viewports.get_mut(&egui::ViewportId::ROOT).unwrap();
    vp.inner_rect = Some(egui::Rect::from_min_size(egui::pos2(120.0, 80.0), size));
    vp.outer_rect = Some(egui::Rect::from_min_size(
        egui::pos2(112.0, 50.0),
        egui::vec2(1076.0, 748.0),
    ));
    vp.maximized = Some(false);
    vp.native_pixels_per_point = Some(1.25);

    // Must complete cleanly without re-entering egui::Context's write lock!
    let _ = ctx.run(input, |ctx| {
        crate::ui::app_shell::record_viewport_geometry(ctx);
    });
}

#[test]
fn tab_hide_show_preserves_tp_render_cache_and_ds_cache_hits_zero_copy() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let mut cfg = Config::default();
    cfg.tp_enabled = true;
    cfg.teammate_perks.enabled = true;
    cfg.ds.enabled = true;
    cfg.ds_always_show_slots = true;
    let mut s = SharedRuntime::new(cfg, &root, MapCatalog::load(&root), None);
    s.tp.toggle_demo();
    s.ds.hud_visible = true;
    let mut caches = OverlayRenderCaches::default();
    let game = Some(WindowRect { hwnd: 1, pid: 1, x: 0, y: 0, width: 1920, height: 1080 });

    // 1. Render Teammate Perks & DS while visible -> populates both caches.
    let (tp_vis_1, _) = build_teammate_perks_overlay(&s, &mut caches, true, game);
    let pm_tp_1 = tp_vis_1.pixmap.as_ref().expect("demo perks rendered").clone();
    let (ds_vis_1, _) = build_ds_overlay(&s, &mut caches, true, game, true);
    let pm_ds_1 = ds_vis_1.pixmap.as_ref().expect("static ds rendered").clone();

    // 2. Temporary Tab hide (`allow_vis = false`) MUST keep `tp_render_cache` warm!
    let (tp_hid, _) = build_teammate_perks_overlay(&s, &mut caches, false, game);
    assert!(!tp_hid.visible && tp_hid.pixmap.is_none());
    assert!(
        caches.tp_render_cache.is_some(),
        "temporary Tab hide must NOT discard tp_render_cache!"
    );

    // 3. Tab release (`allow_vis = true`) MUST reuse the exact cached `Arc<Pixmap>` (0 ms raster)!
    let (tp_vis_2, _) = build_teammate_perks_overlay(&s, &mut caches, true, game);
    let pm_tp_2 = tp_vis_2.pixmap.as_ref().expect("cached perks reused");
    assert!(
        Arc::ptr_eq(&pm_tp_1, pm_tp_2),
        "Tab release must reuse cached TeammatePerks Arc<Pixmap> via ptr_eq"
    );

    // 4. Unchanged DS tick MUST reuse cached `Arc<Pixmap>` via ptr_eq!
    let (ds_vis_2, _) = build_ds_overlay(&s, &mut caches, true, game, true);
    let pm_ds_2 = ds_vis_2.pixmap.as_ref().expect("cached ds reused");
    assert!(
        Arc::ptr_eq(&pm_ds_1, pm_ds_2),
        "unchanged DS render must hit DsRenderKey cache via ptr_eq"
    );
}
